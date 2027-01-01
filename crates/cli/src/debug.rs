use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::Duration;

use crate::lsp::JsonValue;
use syntra_runtime::{
    create_debug_channel, DebugCommand, DebugEvent, Interpreter, PauseReason, Value,
};
use syntra_syntax::ast::{Block, ClassMember, Expr, Item, MatchArmBody, Stmt};

fn lock_unpoison<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn parse_break_target(target: &str, current_file: &str) -> Result<(String, usize), String> {
    if let Some((file, line_str)) = target.rsplit_once(':') {
        let line_num: usize = line_str
            .parse()
            .map_err(|_| format!("Invalid breakpoint line number '{line_str}'"))?;
        if line_num == 0 {
            return Err("Breakpoint line number must be >= 1".to_string());
        }
        let f = if file.is_empty() { current_file } else { file };
        Ok((f.to_string(), line_num))
    } else {
        let line_num: usize = target
            .parse()
            .map_err(|_| format!("Invalid breakpoint line number '{target}'"))?;
        if line_num == 0 {
            return Err("Breakpoint line number must be >= 1".to_string());
        }
        Ok((current_file.to_string(), line_num))
    }
}

/// Runs an interactive terminal debugging session (syn debug file.syn)
pub fn run_cli_debugger(file_path: &str, args: Vec<String>) -> Result<(), String> {
    run_cli_debugger_with_policy(file_path, args, false)
}

/// Runs an interactive terminal debugging session with explicit FFI capability policy.
pub fn run_cli_debugger_with_policy(
    file_path: &str,
    args: Vec<String>,
    allow_ffi: bool,
) -> Result<(), String> {
    println!("===============================================================");
    println!(
        "          Syntra Interactive Debugger (syn-dbg) v{}        ",
        env!("CARGO_PKG_VERSION")
    );
    println!("===============================================================");
    println!("Target Source: {file_path}");
    println!("Type 'help' or 'h' for a list of debugger commands.");
    println!("===============================================================");

    let path = Path::new(file_path);
    let loaded_manifest = match crate::package::load_verified_package_manifest(path) {
        Ok(manifest) => manifest,
        Err(errors) => {
            let mut err = String::from(
                "Dependency verification failed at debugger consumption time (package manifest and lockfile checks):\n",
            );
            for error in errors {
                err.push_str(&format!("   • {error}\n"));
            }
            err.push_str("\nRefusing to debug until package metadata and locks verify.");
            return Err(err);
        }
    };
    let mut loader = match loaded_manifest.as_ref() {
        Some((manifest_path, manifest)) => syntra_frontend::loader::ModuleLoader::new()
            .with_package_manifest(manifest_path.clone(), manifest.clone()),
        None => syntra_frontend::loader::ModuleLoader::new(),
    };
    let program = loader
        .load_program(path)
        .map_err(|diags| format!("Failed to load program: {diags:?}"))?;
    crate::check_ffi_capability(
        &program,
        loaded_manifest.as_ref().map(|(_, m)| m),
        allow_ffi,
    )?;
    let strict_domains = loaded_manifest
        .as_ref()
        .is_some_and(|(_, m)| m.strict_memory_domains());
    syntra_frontend::check_with_domains(&program, strict_domains).map_err(|diags| {
        let msgs: Vec<String> = diags
            .into_iter()
            .map(|d| format!("[{}] {}", d.code, d.message))
            .collect();
        format!("Semantic/type check failed:\n{}", msgs.join("\n"))
    })?;
    if strict_domains {
        let sir_module = syntra_sir::lower_and_verify(&program).map_err(|diags| {
            let msgs: Vec<String> = diags
                .into_iter()
                .map(|d| format!("[{}] {}", d.code, d.message))
                .collect();
            format!("SIR verification failed:\n{}", msgs.join("\n"))
        })?;
        syntra_analysis::EscapeAnalyzer::verify_strict_domains(&sir_module).map_err(|errs| {
            format!(
                "Strict SIR memory-domain check failed:\n{}",
                errs.join("\n")
            )
        })?;
    }

    let mut sources: HashMap<String, String> = HashMap::new();
    for (p, src) in &loader.sources {
        sources.insert(p.display().to_string(), src.clone());
        if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            sources.insert(name.to_string(), src.clone());
        }
    }
    if let Ok(src) = std::fs::read_to_string(file_path) {
        sources.insert(file_path.to_string(), src.clone());
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            sources.insert(name.to_string(), src);
        }
    }

    let (debug_state, handle) = create_debug_channel();
    let cli_quit_flag = Arc::clone(&lock_unpoison(&debug_state).quit_requested);

    let sources_worker = sources.clone();
    let file_worker = file_path.to_string();
    let prog_worker = program;
    let args_worker = args;

    let worker = thread::Builder::new()
        .name("syn-debug-worker".to_string())
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let mut interp = Interpreter::new();
            interp.set_args(args_worker);
            interp.attach_debugger(debug_state);
            for (f, s) in sources_worker {
                interp.set_source(&f, &s);
            }
            interp.current_file = file_worker;
            interp.run_program(&prog_worker)
        })
        .map_err(|e| format!("Failed to spawn debugger worker thread: {e}"))?;

    let stdin = io::stdin();
    let mut stdin_lock = stdin.lock();

    // Wait for initial entry pause
    let (mut current_file, mut current_line, mut is_running) = match handle.recv_event() {
        Ok(DebugEvent::Paused {
            reason,
            file,
            line,
            fn_name,
        }) => {
            print_pause_banner(&reason, &file, line, &fn_name, &sources);
            (file, line, true)
        }
        Ok(DebugEvent::Terminated { exit_code }) => {
            println!("\n[Program exited immediately with code: {exit_code}]");
            (file_path.to_string(), 1, false)
        }
        _ => (file_path.to_string(), 1, true),
    };

    let mut line_buf = String::new();

    while is_running {
        print!("(syn-dbg) ");
        let _ = io::stdout().flush();
        line_buf.clear();

        if stdin_lock.read_line(&mut line_buf).unwrap_or(0) == 0 {
            cli_quit_flag.store(true, Ordering::Relaxed);
            let _ = handle.send(DebugCommand::Quit);
            break;
        }

        let trimmed = line_buf.trim();
        if trimmed.is_empty() {
            continue;
        }

        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        let cmd = parts[0];

        match cmd {
            "h" | "help" => {
                print_help();
            }
            "b" | "break" => {
                if parts.len() < 2 {
                    println!("Usage: break <line> or break <file>:<line>");
                    continue;
                }
                let (f, l) = match parse_break_target(parts[1], &current_file) {
                    Ok(pair) => pair,
                    Err(msg) => {
                        println!("{msg}");
                        continue;
                    }
                };

                let _ = handle.send(DebugCommand::SetBreakpoint {
                    file: f.clone(),
                    line: l,
                });
                println!("Breakpoint set at {f}:{l}");
            }
            "d" | "delete" | "clear" => {
                if parts.len() < 2 {
                    println!("Usage: delete <line> or delete <file>:<line>");
                    continue;
                }
                let (f, l) = match parse_break_target(parts[1], &current_file) {
                    Ok(pair) => pair,
                    Err(msg) => {
                        println!("{msg}");
                        continue;
                    }
                };

                let _ = handle.send(DebugCommand::RemoveBreakpoint {
                    file: f.clone(),
                    line: l,
                });
                println!("Breakpoint removed from {f}:{l}");
            }
            "c" | "continue" => {
                let _ = handle.send(DebugCommand::Continue);
                match handle.recv_event() {
                    Ok(DebugEvent::Paused {
                        reason,
                        file,
                        line,
                        fn_name,
                    }) => {
                        current_file = file;
                        current_line = line;
                        print_pause_banner(
                            &reason,
                            &current_file,
                            current_line,
                            &fn_name,
                            &sources,
                        );
                    }
                    Ok(DebugEvent::Terminated { exit_code }) => {
                        println!("\n[Process finished with exit code: {exit_code}]");
                        is_running = false;
                    }
                    _ => break,
                }
            }
            "s" | "step" => {
                let _ = handle.send(DebugCommand::StepInto);
                match handle.recv_event() {
                    Ok(DebugEvent::Paused {
                        reason,
                        file,
                        line,
                        fn_name,
                    }) => {
                        current_file = file;
                        current_line = line;
                        print_pause_banner(
                            &reason,
                            &current_file,
                            current_line,
                            &fn_name,
                            &sources,
                        );
                    }
                    Ok(DebugEvent::Terminated { exit_code }) => {
                        println!("\n[Process finished with exit code: {exit_code}]");
                        is_running = false;
                    }
                    _ => break,
                }
            }
            "n" | "next" => {
                let _ = handle.send(DebugCommand::StepOver);
                match handle.recv_event() {
                    Ok(DebugEvent::Paused {
                        reason,
                        file,
                        line,
                        fn_name,
                    }) => {
                        current_file = file;
                        current_line = line;
                        print_pause_banner(
                            &reason,
                            &current_file,
                            current_line,
                            &fn_name,
                            &sources,
                        );
                    }
                    Ok(DebugEvent::Terminated { exit_code }) => {
                        println!("\n[Process finished with exit code: {exit_code}]");
                        is_running = false;
                    }
                    _ => break,
                }
            }
            "fin" | "finish" => {
                let _ = handle.send(DebugCommand::StepOut);
                match handle.recv_event() {
                    Ok(DebugEvent::Paused {
                        reason,
                        file,
                        line,
                        fn_name,
                    }) => {
                        current_file = file;
                        current_line = line;
                        print_pause_banner(
                            &reason,
                            &current_file,
                            current_line,
                            &fn_name,
                            &sources,
                        );
                    }
                    Ok(DebugEvent::Terminated { exit_code }) => {
                        println!("\n[Process finished with exit code: {exit_code}]");
                        is_running = false;
                    }
                    _ => break,
                }
            }
            "l" | "list" => {
                let count: usize = parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(5);
                print_source_context(&current_file, current_line, count, &sources);
            }
            "bt" | "backtrace" => {
                let (reply_tx, reply_rx) = mpsc::channel();
                let _ = handle.send(DebugCommand::GetStackTrace(reply_tx));
                if let Ok(frames) = reply_rx.recv() {
                    println!("Call stack (most recent frame first):");
                    for f in frames {
                        println!("  #{} {}() at {}:{}", f.id, f.fn_name, f.file, f.line);
                    }
                }
            }
            "locals" => {
                let (reply_tx, reply_rx) = mpsc::channel();
                let _ = handle.send(DebugCommand::GetVariables {
                    frame_id: 0,
                    reply: reply_tx,
                });
                if let Ok(vars) = reply_rx.recv() {
                    println!("Local variables in scope:");
                    let mut sorted: Vec<(String, Value)> = vars.into_iter().collect();
                    sorted.sort_by(|a, b| a.0.cmp(&b.0));
                    for (k, v) in sorted {
                        println!("  {k} = {v}");
                    }
                }
            }
            "p" | "print" => {
                if parts.len() < 2 {
                    println!("Usage: print <expression>");
                    continue;
                }
                let expr = trimmed[parts[0].len()..].trim();
                let (reply_tx, reply_rx) = mpsc::channel();
                let _ = handle.send(DebugCommand::Evaluate {
                    expr: expr.to_string(),
                    frame_id: 0,
                    reply: reply_tx,
                });
                match reply_rx.recv() {
                    Ok(Ok(val)) => println!("$ = {val}"),
                    Ok(Err(err)) => println!("Evaluation error: {err}"),
                    Err(_) => println!("Error receiving evaluation result"),
                }
            }
            "q" | "quit" => {
                cli_quit_flag.store(true, Ordering::Relaxed);
                let _ = handle.send(DebugCommand::Quit);
                break;
            }
            other => {
                println!("Unknown command: '{other}'. Type 'help' for options.");
            }
        }
    }

    cli_quit_flag.store(true, Ordering::Relaxed);
    let _ = handle.send(DebugCommand::Quit);
    drop(handle);
    let _ = worker.join();
    Ok(())
}

fn print_help() {
    println!("\nSyntra Debugger Commands:");
    println!("  b, break <line> | <file:line>  Set a breakpoint at line number");
    println!("  d, delete <line>                Delete a breakpoint");
    println!("  c, continue                     Continue execution until next breakpoint");
    println!("  s, step                         Step into next statement/function");
    println!("  n, next                         Step over next statement");
    println!("  fin, finish                     Step out of current function");
    println!("  l, list [n]                     List source lines around current instruction");
    println!("  bt, backtrace                   Print the call stack frames");
    println!("  locals                          Print all variables in current local scope");
    println!("  p, print <expr>                 Evaluate expression in current scope");
    println!("  h, help                         Display this help menu");
    println!("  q, quit                         Exit the debugger session\n");
}

fn print_pause_banner(
    reason: &PauseReason,
    file: &str,
    line: usize,
    fn_name: &str,
    sources: &HashMap<String, String>,
) {
    let reason_str = match reason {
        PauseReason::Entry => "Paused at entry".to_string(),
        PauseReason::Breakpoint { .. } => "Breakpoint hit".to_string(),
        PauseReason::Step => "Stepped".to_string(),
        PauseReason::Exception(err) => format!("Exception caught: {err}"),
    };

    println!("\n[*] {reason_str} in {fn_name}() ({file}:{line})");
    print_source_context(file, line, 2, sources);
}

fn print_source_context(
    file: &str,
    current_line: usize,
    radius: usize,
    sources: &HashMap<String, String>,
) {
    let base_name = Path::new(file)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(file);

    let content = sources.get(file).or_else(|| sources.get(base_name));
    if let Some(src) = content {
        let lines: Vec<&str> = src.lines().collect();
        let start = if current_line > radius {
            current_line - radius
        } else {
            1
        };
        let end = current_line.saturating_add(radius).min(lines.len());

        for l in start..=end {
            let marker = if l == current_line { "->" } else { "  " };
            let line_text = lines.get(l - 1).unwrap_or(&"");
            println!("  {marker} {l:4} | {line_text}");
        }
    }
}

fn offset_to_line_in_source(src: &str, offset: usize) -> usize {
    let mut line = 1usize;
    for (idx, ch) in src.char_indices() {
        if idx >= offset {
            break;
        }
        if ch == '\n' {
            line += 1;
        }
    }
    line
}

fn collect_expr_lines(expr: &Expr, src: &str, out: &mut HashSet<usize>) {
    match expr {
        Expr::Lambda {
            body_expr,
            body_block,
            span,
            ..
        } => {
            out.insert(offset_to_line_in_source(src, span.start));
            if let Some(e) = body_expr {
                collect_expr_lines(e, src, out);
            }
            if let Some(blk) = body_block {
                collect_block_lines(blk, src, out);
            }
        }
        Expr::Binary { left, right, .. } | Expr::NullCoalesce { left, right, .. } => {
            collect_expr_lines(left, src, out);
            collect_expr_lines(right, src, out);
        }
        Expr::Await { expr, .. }
        | Expr::Unary { expr, .. }
        | Expr::NonNullAssert { expr, .. }
        | Expr::MemberAccess { object: expr, .. }
        | Expr::SafeMemberAccess { object: expr, .. } => collect_expr_lines(expr, src, out),
        Expr::Call { callee, args, .. } => {
            collect_expr_lines(callee, src, out);
            for a in args {
                collect_expr_lines(a, src, out);
            }
        }
        Expr::SafeCall { object, args, .. } => {
            collect_expr_lines(object, src, out);
            for a in args {
                collect_expr_lines(a, src, out);
            }
        }
        Expr::New { args, .. } | Expr::ArrayLit { elements: args, .. } => {
            for a in args {
                collect_expr_lines(a, src, out);
            }
        }
        Expr::Index { array, index, .. } | Expr::SafeIndex { array, index, .. } => {
            collect_expr_lines(array, src, out);
            collect_expr_lines(index, src, out);
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            collect_expr_lines(scrutinee, src, out);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    collect_expr_lines(g, src, out);
                }
                match &arm.body {
                    MatchArmBody::Expr(e) => collect_expr_lines(e, src, out),
                    MatchArmBody::Block {
                        stmts, tail_expr, ..
                    } => {
                        for s in stmts {
                            collect_stmt_lines(s, src, out);
                        }
                        if let Some(te) = tail_expr {
                            collect_expr_lines(te, src, out);
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

fn collect_stmt_lines(stmt: &Stmt, src: &str, out: &mut HashSet<usize>) {
    out.insert(offset_to_line_in_source(src, stmt.span().start));
    match stmt {
        Stmt::VarDecl { init, .. } => collect_expr_lines(init, src, out),
        Stmt::Assignment { target, value, .. } | Stmt::CompoundAssign { target, value, .. } => {
            collect_expr_lines(target, src, out);
            collect_expr_lines(value, src, out);
        }
        Stmt::Break { .. } | Stmt::Continue { .. } => {}
        Stmt::If {
            condition,
            then_branch,
            else_branch,
            ..
        } => {
            collect_expr_lines(condition, src, out);
            collect_block_lines(then_branch, src, out);
            if let Some(eb) = else_branch {
                collect_block_lines(eb, src, out);
            }
        }
        Stmt::While {
            condition, body, ..
        } => {
            collect_expr_lines(condition, src, out);
            collect_block_lines(body, src, out);
        }
        Stmt::For {
            init,
            condition,
            update,
            body,
            ..
        } => {
            if let Some(i) = init {
                collect_stmt_lines(i, src, out);
            }
            if let Some(c) = condition {
                collect_expr_lines(c, src, out);
            }
            if let Some(u) = update {
                collect_stmt_lines(u, src, out);
            }
            collect_block_lines(body, src, out);
        }
        Stmt::ForIn { iterable, body, .. } => {
            collect_expr_lines(iterable, src, out);
            collect_block_lines(body, src, out);
        }
        Stmt::Return { value, .. } => {
            if let Some(v) = value {
                collect_expr_lines(v, src, out);
            }
        }
        Stmt::TryCatch {
            try_block,
            catches,
            finally_block,
            ..
        } => {
            collect_block_lines(try_block, src, out);
            for clause in catches {
                collect_block_lines(&clause.body, src, out);
            }
            if let Some(fb) = finally_block {
                collect_block_lines(fb, src, out);
            }
        }
        Stmt::Throw { expr, .. } => {
            if let Some(e) = expr {
                collect_expr_lines(e, src, out);
            }
        }
        Stmt::Match {
            scrutinee, arms, ..
        } => {
            collect_expr_lines(scrutinee, src, out);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    collect_expr_lines(g, src, out);
                }
                match &arm.body {
                    MatchArmBody::Expr(e) => collect_expr_lines(e, src, out),
                    MatchArmBody::Block {
                        stmts, tail_expr, ..
                    } => {
                        for s in stmts {
                            collect_stmt_lines(s, src, out);
                        }
                        if let Some(te) = tail_expr {
                            collect_expr_lines(te, src, out);
                        }
                    }
                }
            }
        }
        Stmt::Expr { expr, .. } => collect_expr_lines(expr, src, out),
    }
}

fn collect_block_lines(block: &Block, src: &str, out: &mut HashSet<usize>) {
    for stmt in &block.statements {
        collect_stmt_lines(stmt, src, out);
    }
}

fn collect_item_lines(item: &Item, src: &str, lines: &mut HashSet<usize>) {
    match item {
        Item::Function(f) => collect_block_lines(&f.body, src, lines),
        Item::Class(c) => {
            for member in &c.members {
                match member {
                    ClassMember::Constructor(ctor) => collect_block_lines(&ctor.body, src, lines),
                    ClassMember::Method(m) => collect_block_lines(&m.func.body, src, lines),
                    ClassMember::Field(_) => {}
                }
            }
        }
        Item::Enum(en) => {
            for m in &en.methods {
                collect_block_lines(&m.func.body, src, lines);
            }
        }
        Item::Namespace(ns) => {
            for inner in &ns.items {
                collect_item_lines(inner, src, lines);
            }
        }
        _ => {}
    }
}

fn collect_executable_lines(src: &str) -> HashSet<usize> {
    let mut lines = HashSet::new();
    if let Ok(prog) = syntra_syntax::parse(src) {
        for item in &prog.items {
            collect_item_lines(item, src, &mut lines);
        }
    }
    lines
}

fn lookup_executable_lines<'a>(
    cache: &'a HashMap<String, HashSet<usize>>,
    path_str: &str,
) -> Option<&'a HashSet<usize>> {
    if let Some(found) = cache.get(path_str) {
        return Some(found);
    }
    let req_canon = std::fs::canonicalize(path_str).ok();
    let req_base = Path::new(path_str).file_name().and_then(|n| n.to_str());
    for (k, v) in cache {
        if let Some(ref rc) = req_canon {
            if std::fs::canonicalize(k).ok().as_ref() == Some(rc) {
                return Some(v);
            }
        }
        if let (Some(rb), Some(kb)) = (req_base, Path::new(k).file_name().and_then(|n| n.to_str()))
        {
            if rb == kb {
                return Some(v);
            }
        }
    }
    None
}

struct DapTransport {
    seq: i64,
}

impl DapTransport {
    fn new() -> Self {
        Self { seq: 1 }
    }

    fn write_frame(json_text: &str) {
        let msg = format!("Content-Length: {}\r\n\r\n{}", json_text.len(), json_text);
        let stdout = io::stdout();
        let mut guard = stdout.lock();
        let _ = guard.write_all(msg.as_bytes());
        let _ = guard.flush();
    }

    fn send_response(
        &mut self,
        request_seq: i64,
        command: &str,
        success: bool,
        message: Option<&str>,
        body: Option<JsonValue>,
    ) {
        let mut map = HashMap::new();
        map.insert("seq".to_string(), JsonValue::Number(self.seq as f64));
        map.insert(
            "type".to_string(),
            JsonValue::String("response".to_string()),
        );
        map.insert(
            "request_seq".to_string(),
            JsonValue::Number(request_seq as f64),
        );
        map.insert(
            "command".to_string(),
            JsonValue::String(command.to_string()),
        );
        map.insert("success".to_string(), JsonValue::Bool(success));
        if let Some(msg) = message {
            map.insert("message".to_string(), JsonValue::String(msg.to_string()));
        }
        if let Some(b) = body {
            map.insert("body".to_string(), b);
        }
        self.seq += 1;
        Self::write_frame(&JsonValue::Object(map).to_json_string());
    }

    fn send_event(&mut self, event: &str, body: Option<JsonValue>) {
        let mut map = HashMap::new();
        map.insert("seq".to_string(), JsonValue::Number(self.seq as f64));
        map.insert("type".to_string(), JsonValue::String("event".to_string()));
        map.insert("event".to_string(), JsonValue::String(event.to_string()));
        if let Some(b) = body {
            map.insert("body".to_string(), b);
        }
        self.seq += 1;
        Self::write_frame(&JsonValue::Object(map).to_json_string());
    }
}

/// Runs the official Debug Adapter Protocol (DAP) JSON-RPC server on stdin/stdout
pub fn run_dap_server() {
    run_dap_server_with_policy(false);
}

/// Runs the official Debug Adapter Protocol (DAP) JSON-RPC server with explicit FFI capability policy.
pub fn run_dap_server_with_policy(cli_allow_ffi: bool) {
    const DAP_REPLY_TIMEOUT: Duration = Duration::from_secs(5);
    let stdin = io::stdin();
    let mut reader = stdin.lock();

    type SharedLiveBreakpoints = Arc<RwLock<HashMap<String, HashSet<usize>>>>;

    let transport = Arc::new(Mutex::new(DapTransport::new()));
    let mut cmd_tx: Option<Sender<DebugCommand>> = None;
    let mut pause_flag: Option<Arc<AtomicBool>> = None;
    let mut quit_flag: Option<Arc<AtomicBool>> = None;
    let mut is_paused_flag: Option<Arc<AtomicBool>> = None;
    let mut live_bps_shared: Option<SharedLiveBreakpoints> = None;
    let mut fn_bps_shared: Option<Arc<Mutex<HashSet<String>>>> = None;
    let mut worker_thread: Option<thread::JoinHandle<Result<Value, syntra_runtime::RuntimeError>>> =
        None;
    let mut event_thread: Option<thread::JoinHandle<()>> = None;

    let mut sources_cache: HashMap<String, String> = HashMap::new();
    let mut executable_lines_cache: HashMap<String, HashSet<usize>> = HashMap::new();
    let mut pending_breakpoints: HashMap<String, Vec<usize>> = HashMap::new();
    let mut pending_fn_breakpoints: Vec<String> = Vec::new();
    let mut stop_on_entry_flag = false;

    loop {
        let req = match crate::lsp::read_jsonrpc_frame(&mut reader) {
            Ok(Some(request)) => request,
            Ok(None) => break,
            Err(error) => {
                eprintln!("DAP transport rejected an invalid frame: {error}");
                break;
            }
        };

        let req_seq = req.get("seq").and_then(|v| v.as_i64()).unwrap_or(0);
        let command = req.get("command").and_then(|v| v.as_str()).unwrap_or("");
        let args = req.get("arguments").cloned().unwrap_or(JsonValue::Null);

        match command {
            "initialize" => {
                let mut caps = HashMap::new();
                caps.insert(
                    "supportsConfigurationDoneRequest".to_string(),
                    JsonValue::Bool(true),
                );
                caps.insert(
                    "supportsFunctionBreakpoints".to_string(),
                    JsonValue::Bool(true),
                );
                caps.insert(
                    "supportsEvaluateForHovers".to_string(),
                    JsonValue::Bool(true),
                );
                caps.insert(
                    "supportsTerminateRequest".to_string(),
                    JsonValue::Bool(true),
                );
                caps.insert("supportsStepBack".to_string(), JsonValue::Bool(false));

                let mut t = lock_unpoison(&transport);
                t.send_response(req_seq, command, true, None, Some(JsonValue::Object(caps)));
                t.send_event("initialized", None);
            }
            "launch" => {
                // Cleanly tear down any prior active debug session before re-launching.
                if let Some(ref flag) = quit_flag {
                    flag.store(true, Ordering::Relaxed);
                }
                if let Some(tx) = cmd_tx.take() {
                    let _ = tx.send(DebugCommand::Quit);
                    drop(tx);
                }
                if let Some(w) = worker_thread.take() {
                    let _ = w.join();
                }
                if let Some(ev) = event_thread.take() {
                    let _ = ev.join();
                }
                pause_flag = None;
                quit_flag = None;
                is_paused_flag = None;
                live_bps_shared = None;
                fn_bps_shared = None;

                let raw_program = args.get("program").and_then(|v| v.as_str()).unwrap_or("");
                if raw_program.is_empty() {
                    lock_unpoison(&transport).send_response(
                        req_seq,
                        command,
                        false,
                        Some("Missing required 'program' path in launch configuration"),
                        None,
                    );
                    continue;
                }
                if let Some(cwd_str) = args.get("cwd").and_then(|v| v.as_str()) {
                    let trimmed_cwd = cwd_str.trim();
                    if !trimmed_cwd.is_empty() {
                        let cwd_path = Path::new(trimmed_cwd);
                        if !cwd_path.is_dir() {
                            lock_unpoison(&transport).send_response(
                                req_seq,
                                command,
                                false,
                                Some(&format!(
                                    "Launch 'cwd' does not exist or is not a directory: '{trimmed_cwd}'"
                                )),
                                None,
                            );
                            continue;
                        }
                        if let Err(e) = std::env::set_current_dir(cwd_path) {
                            lock_unpoison(&transport).send_response(
                                req_seq,
                                command,
                                false,
                                Some(&format!("Failed to set launch 'cwd' '{trimmed_cwd}': {e}")),
                                None,
                            );
                            continue;
                        }
                    }
                }

                let program_path = raw_program;
                let path = Path::new(program_path);

                let loaded_manifest = match crate::package::load_verified_package_manifest(path) {
                    Ok(manifest) => manifest,
                    Err(mismatches) => {
                        let summary =
                            format!("Package verification failed: {}", mismatches.join("; "));
                        lock_unpoison(&transport).send_response(
                            req_seq,
                            command,
                            false,
                            Some(&summary),
                            None,
                        );
                        continue;
                    }
                };

                let mut cmd_args = Vec::new();
                if let Some(arr) = args.get("args").and_then(|v| v.as_array()) {
                    for a in arr {
                        if let Some(s) = a.as_str() {
                            cmd_args.push(s.to_string());
                        }
                    }
                }

                let mut loader = match loaded_manifest.as_ref() {
                    Some((manifest_path, manifest)) => syntra_frontend::loader::ModuleLoader::new()
                        .with_package_manifest(manifest_path.clone(), manifest.clone()),
                    None => syntra_frontend::loader::ModuleLoader::new(),
                };
                match loader.load_program(path) {
                    Ok(prog) => {
                        // Never allow untrusted DAP launch JSON ("allowFfi": true) to escalate
                        // past the CLI adapter's explicit `--allow-ffi` policy.
                        if let Err(ffi_err) = crate::check_ffi_capability(
                            &prog,
                            loaded_manifest.as_ref().map(|(_, m)| m),
                            cli_allow_ffi,
                        ) {
                            lock_unpoison(&transport).send_response(
                                req_seq,
                                command,
                                false,
                                Some(&ffi_err),
                                None,
                            );
                            continue;
                        }
                        let strict_domains = loaded_manifest
                            .as_ref()
                            .is_some_and(|(_, m)| m.strict_memory_domains());
                        if let Err(diags) =
                            syntra_frontend::check_with_domains(&prog, strict_domains)
                        {
                            let summary = diags
                                .into_iter()
                                .take(5)
                                .map(|d| format!("[{}] {}", d.code, d.message))
                                .collect::<Vec<_>>()
                                .join("; ");
                            lock_unpoison(&transport).send_response(
                                req_seq,
                                command,
                                false,
                                Some(&format!("Semantic/type check failed: {summary}")),
                                None,
                            );
                            continue;
                        }
                        if strict_domains {
                            let domain_ok =
                                syntra_sir::lower_and_verify(&prog).is_ok_and(|sir_module| {
                                    syntra_analysis::EscapeAnalyzer::verify_strict_domains(
                                        &sir_module,
                                    )
                                    .is_ok()
                                });
                            if !domain_ok {
                                lock_unpoison(&transport).send_response(
                                    req_seq,
                                    command,
                                    false,
                                    Some("Strict memory-domain verification failed"),
                                    None,
                                );
                                continue;
                            }
                        }

                        sources_cache.clear();
                        executable_lines_cache.clear();
                        for (p, src) in &loader.sources {
                            let key = p.display().to_string();
                            executable_lines_cache
                                .insert(key.clone(), collect_executable_lines(src));
                            sources_cache.insert(key, src.clone());
                        }
                        if let Ok(src) = std::fs::read_to_string(program_path) {
                            executable_lines_cache
                                .insert(program_path.to_string(), collect_executable_lines(&src));
                            sources_cache.insert(program_path.to_string(), src);
                        }

                        let (debug_state, handle) = create_debug_channel();
                        let mut reverify_events: Vec<(String, usize, bool)> = Vec::new();
                        let (p_flag, q_flag, paused_arc, active_tid_arc, live_bps_arc, fb_arc) = {
                            let mut st = lock_unpoison(&debug_state);
                            st.capture_output.store(true, Ordering::Relaxed);
                            let live_arc = Arc::clone(&st.live_breakpoints);
                            if let Ok(mut live) = live_arc.write() {
                                for (bp_file, lines) in &pending_breakpoints {
                                    let exec =
                                        lookup_executable_lines(&executable_lines_cache, bp_file);
                                    let entry = live.entry(bp_file.clone()).or_default();
                                    let legacy_entry =
                                        st.breakpoints.entry(bp_file.clone()).or_default();
                                    for &line in lines {
                                        let valid =
                                            line > 0 && exec.is_some_and(|e| e.contains(&line));
                                        if valid {
                                            entry.insert(line);
                                            legacy_entry.insert(line);
                                        }
                                        reverify_events.push((bp_file.clone(), line, valid));
                                    }
                                }
                            }
                            if let Ok(mut fbs) = st.function_breakpoints.lock() {
                                for fn_name in &pending_fn_breakpoints {
                                    fbs.insert(fn_name.clone());
                                }
                            }
                            (
                                Arc::clone(&st.pause_requested),
                                Arc::clone(&st.quit_requested),
                                Arc::clone(&st.is_paused),
                                Arc::clone(&st.active_thread_id),
                                live_arc,
                                Arc::clone(&st.function_breakpoints),
                            )
                        };

                        let sources_w = sources_cache.clone();
                        let file_w = program_path.to_string();
                        let state_for_worker = Arc::clone(&debug_state);

                        let spawned_worker = match thread::Builder::new()
                            .name("syn-debug-worker".to_string())
                            .stack_size(16 * 1024 * 1024)
                            .spawn(move || {
                                let mut interp = Interpreter::new();
                                interp.set_disable_stdin(true);
                                interp.set_args(cmd_args);
                                interp.attach_debugger(state_for_worker);
                                for (f, s) in sources_w {
                                    interp.set_source(&f, &s);
                                }
                                interp.current_file = file_w;
                                interp.run_program(&prog)
                            }) {
                            Ok(handle_w) => handle_w,
                            Err(err) => {
                                lock_unpoison(&transport).send_response(
                                    req_seq,
                                    command,
                                    false,
                                    Some(&format!("Failed to spawn debugger worker thread: {err}")),
                                    None,
                                );
                                continue;
                            }
                        };

                        stop_on_entry_flag = args
                            .get("stopOnEntry")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);

                        // Bounded wait for initial entry pause so a spinning debuggee never freezes DAP.
                        let mut entry_paused = false;
                        let mut terminated_immediately = false;
                        let mut early_outputs = Vec::new();
                        let entry_deadline = std::time::Instant::now() + DAP_REPLY_TIMEOUT;
                        loop {
                            let remaining =
                                entry_deadline.saturating_duration_since(std::time::Instant::now());
                            if remaining.is_zero() {
                                break;
                            }
                            match handle.event_rx.recv_timeout(remaining) {
                                Ok(DebugEvent::Output(text)) => early_outputs.push(text),
                                Ok(DebugEvent::Paused { .. }) => {
                                    entry_paused = true;
                                    break;
                                }
                                Ok(DebugEvent::Terminated { .. })
                                | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                                    terminated_immediately = true;
                                    break;
                                }
                                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                                    break;
                                }
                            }
                        }

                        let tx_clone = handle.cmd_tx.clone();
                        let event_rx = handle.event_rx;
                        let transport_ev = Arc::clone(&transport);
                        let active_tid_ev: Arc<AtomicU64> = Arc::clone(&active_tid_arc);
                        let spawned_ev = match thread::Builder::new()
                            .name("syn-dap-events".to_string())
                            .spawn(move || {
                                while let Ok(ev) = event_rx.recv() {
                                    match ev {
                                        DebugEvent::Output(text) => {
                                            let mut body = HashMap::new();
                                            body.insert(
                                                "category".to_string(),
                                                JsonValue::String("stdout".to_string()),
                                            );
                                            body.insert(
                                                "output".to_string(),
                                                JsonValue::String(text),
                                            );
                                            lock_unpoison(&transport_ev).send_event(
                                                "output",
                                                Some(JsonValue::Object(body)),
                                            );
                                        }
                                        DebugEvent::Paused { reason, .. } => {
                                            let reason_str = match reason {
                                                PauseReason::Breakpoint { .. } => "breakpoint",
                                                PauseReason::Step => "step",
                                                PauseReason::Entry => "entry",
                                                PauseReason::Exception(_) => "exception",
                                            };
                                            let active_tid = active_tid_ev.load(Ordering::Acquire);
                                            let mut body = HashMap::new();
                                            body.insert(
                                                "reason".to_string(),
                                                JsonValue::String(reason_str.to_string()),
                                            );
                                            body.insert(
                                                "threadId".to_string(),
                                                JsonValue::Number(active_tid as f64),
                                            );
                                            body.insert(
                                                "allThreadsStopped".to_string(),
                                                JsonValue::Bool(true),
                                            );
                                            lock_unpoison(&transport_ev).send_event(
                                                "stopped",
                                                Some(JsonValue::Object(body)),
                                            );
                                        }
                                        DebugEvent::Terminated { .. } => {
                                            lock_unpoison(&transport_ev)
                                                .send_event("terminated", None);
                                            break;
                                        }
                                    }
                                }
                            }) {
                            Ok(ev_h) => ev_h,
                            Err(err) => {
                                q_flag.store(true, Ordering::Relaxed);
                                let _ = tx_clone.send(DebugCommand::Quit);
                                drop(tx_clone);
                                let _ = spawned_worker.join();
                                lock_unpoison(&transport).send_response(
                                    req_seq,
                                    command,
                                    false,
                                    Some(&format!("Failed to spawn DAP event forwarder: {err}")),
                                    None,
                                );
                                continue;
                            }
                        };

                        worker_thread = Some(spawned_worker);
                        event_thread = Some(spawned_ev);
                        cmd_tx = Some(tx_clone);
                        pause_flag = Some(p_flag);
                        quit_flag = Some(q_flag);
                        is_paused_flag = Some(paused_arc);
                        live_bps_shared = Some(live_bps_arc);
                        fn_bps_shared = Some(fb_arc);

                        let mut t = lock_unpoison(&transport);
                        t.send_response(req_seq, command, true, None, None);
                        for (bp_file, line, valid) in reverify_events {
                            let mut src_obj = HashMap::new();
                            src_obj.insert("path".to_string(), JsonValue::String(bp_file));
                            let mut bp_obj = HashMap::new();
                            bp_obj.insert("verified".to_string(), JsonValue::Bool(valid));
                            bp_obj.insert("line".to_string(), JsonValue::Number(line as f64));
                            bp_obj.insert("source".to_string(), JsonValue::Object(src_obj));
                            let mut body = HashMap::new();
                            body.insert(
                                "reason".to_string(),
                                JsonValue::String("changed".to_string()),
                            );
                            body.insert("breakpoint".to_string(), JsonValue::Object(bp_obj));
                            t.send_event("breakpoint", Some(JsonValue::Object(body)));
                        }
                        for text in early_outputs {
                            let mut body = HashMap::new();
                            body.insert(
                                "category".to_string(),
                                JsonValue::String("stdout".to_string()),
                            );
                            body.insert("output".to_string(), JsonValue::String(text));
                            t.send_event("output", Some(JsonValue::Object(body)));
                        }
                        if entry_paused && stop_on_entry_flag {
                            let mut body = HashMap::new();
                            body.insert(
                                "reason".to_string(),
                                JsonValue::String("entry".to_string()),
                            );
                            body.insert("threadId".to_string(), JsonValue::Number(1.0));
                            body.insert("allThreadsStopped".to_string(), JsonValue::Bool(true));
                            t.send_event("stopped", Some(JsonValue::Object(body)));
                        } else if terminated_immediately {
                            t.send_event("terminated", None);
                        }
                    }
                    Err(err) => {
                        lock_unpoison(&transport).send_response(
                            req_seq,
                            command,
                            false,
                            Some(&format!("Failed to load '{program_path}': {err:?}")),
                            None,
                        );
                    }
                }
            }
            "setBreakpoints" => {
                let source_path = args
                    .get("source")
                    .and_then(|s| s.get("path"))
                    .and_then(|p| p.as_str())
                    .unwrap_or("");
                let exec_lines = lookup_executable_lines(&executable_lines_cache, source_path);
                let mut verified_bps = Vec::new();
                let mut requested_lines = Vec::new();
                let mut active_lines = HashSet::new();

                if let Some(bps) = args.get("breakpoints").and_then(|b| b.as_array()) {
                    for bp in bps {
                        let raw_line = bp.get("line").and_then(|l| l.as_i64()).unwrap_or(0);
                        let line_opt = usize::try_from(raw_line).ok().filter(|&l| l > 0);
                        if let Some(line) = line_opt {
                            requested_lines.push(line);
                        }
                        let is_valid = line_opt.is_some_and(|line| {
                            exec_lines.is_some_and(|lines| lines.contains(&line))
                        });
                        let mut bp_obj = HashMap::new();
                        if let Some(line) = line_opt {
                            if is_valid {
                                active_lines.insert(line);
                                bp_obj.insert("verified".to_string(), JsonValue::Bool(true));
                            } else {
                                bp_obj.insert("verified".to_string(), JsonValue::Bool(false));
                                bp_obj.insert(
                                    "message".to_string(),
                                    JsonValue::String(
                                        "No executable statement at requested source line"
                                            .to_string(),
                                    ),
                                );
                            }
                            bp_obj.insert("line".to_string(), JsonValue::Number(line as f64));
                        } else {
                            bp_obj.insert("verified".to_string(), JsonValue::Bool(false));
                            bp_obj.insert(
                                "message".to_string(),
                                JsonValue::String(
                                    "Breakpoint line number must be a positive integer".to_string(),
                                ),
                            );
                            bp_obj.insert("line".to_string(), JsonValue::Number(raw_line as f64));
                        }
                        verified_bps.push(JsonValue::Object(bp_obj));
                    }
                }
                // Update shared live_breakpoints immediately without blocking on debuggee pause.
                // Key by canonical path (when resolvable) so `a/utils.syn` and `b/utils.syn` never collide.
                let canonical_bp_key = std::fs::canonicalize(source_path)
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|_| source_path.to_string());
                if let Some(ref live_bps) = live_bps_shared {
                    if let Ok(mut map) = live_bps.write() {
                        map.retain(|k, _| {
                            let k_canon = std::fs::canonicalize(k)
                                .map(|p| p.display().to_string())
                                .unwrap_or_else(|_| k.clone());
                            k != source_path && k_canon != canonical_bp_key
                        });
                        if !active_lines.is_empty() {
                            map.insert(source_path.to_string(), active_lines.clone());
                        }
                    }
                }
                if is_paused_flag
                    .as_ref()
                    .is_some_and(|p| p.load(Ordering::Acquire))
                {
                    if let Some(ref tx) = cmd_tx {
                        let _ = tx.send(DebugCommand::ClearBreakpoints {
                            file: source_path.to_string(),
                        });
                        for line in &active_lines {
                            let _ = tx.send(DebugCommand::SetBreakpoint {
                                file: source_path.to_string(),
                                line: *line,
                            });
                        }
                    }
                }
                pending_breakpoints.insert(source_path.to_string(), requested_lines);

                let mut body = HashMap::new();
                body.insert("breakpoints".to_string(), JsonValue::Array(verified_bps));
                lock_unpoison(&transport).send_response(
                    req_seq,
                    command,
                    true,
                    None,
                    Some(JsonValue::Object(body)),
                );
            }
            "setFunctionBreakpoints" => {
                let mut verified_bps = Vec::new();
                let mut fn_names = Vec::new();
                if let Some(bps) = args.get("breakpoints").and_then(|b| b.as_array()) {
                    for bp in bps {
                        if let Some(name) = bp.get("name").and_then(|n| n.as_str()) {
                            let trimmed = name.trim();
                            if !trimmed.is_empty() {
                                fn_names.push(trimmed.to_string());
                                let mut obj = HashMap::new();
                                obj.insert("verified".to_string(), JsonValue::Bool(true));
                                verified_bps.push(JsonValue::Object(obj));
                            }
                        }
                    }
                }
                pending_fn_breakpoints = fn_names.clone();
                if let Some(ref fbs) = fn_bps_shared {
                    if let Ok(mut guard) = fbs.lock() {
                        *guard = fn_names.into_iter().collect();
                    }
                }
                let mut body = HashMap::new();
                body.insert("breakpoints".to_string(), JsonValue::Array(verified_bps));
                lock_unpoison(&transport).send_response(
                    req_seq,
                    command,
                    true,
                    None,
                    Some(JsonValue::Object(body)),
                );
            }
            "configurationDone" => {
                lock_unpoison(&transport).send_response(req_seq, command, true, None, None);
                if !stop_on_entry_flag {
                    if let Some(ref tx) = cmd_tx {
                        let _ = tx.send(DebugCommand::Continue);
                    }
                }
            }
            "pause" => {
                if let Some(ref flag) = pause_flag {
                    flag.store(true, Ordering::Relaxed);
                    lock_unpoison(&transport).send_response(req_seq, command, true, None, None);
                } else {
                    lock_unpoison(&transport).send_response(
                        req_seq,
                        command,
                        false,
                        Some("No active debug session to pause"),
                        None,
                    );
                }
            }
            "threads" => {
                let mut threads_arr = Vec::new();
                let paused_now = is_paused_flag
                    .as_ref()
                    .is_some_and(|p| p.load(Ordering::Acquire));
                if paused_now {
                    if let Some(ref tx) = cmd_tx {
                        let (reply_tx, reply_rx) = mpsc::channel();
                        if tx.send(DebugCommand::GetThreads(reply_tx)).is_ok() {
                            if let Ok(list) = reply_rx.recv_timeout(DAP_REPLY_TIMEOUT) {
                                for t in list {
                                    let mut obj = HashMap::new();
                                    obj.insert("id".to_string(), JsonValue::Number(t.id as f64));
                                    obj.insert("name".to_string(), JsonValue::String(t.name));
                                    threads_arr.push(JsonValue::Object(obj));
                                }
                            }
                        }
                    }
                }
                if threads_arr.is_empty() {
                    let mut thread_obj = HashMap::new();
                    thread_obj.insert("id".to_string(), JsonValue::Number(1.0));
                    thread_obj.insert("name".to_string(), JsonValue::String("main".to_string()));
                    threads_arr.push(JsonValue::Object(thread_obj));
                }

                let mut body = HashMap::new();
                body.insert("threads".to_string(), JsonValue::Array(threads_arr));
                lock_unpoison(&transport).send_response(
                    req_seq,
                    command,
                    true,
                    None,
                    Some(JsonValue::Object(body)),
                );
            }
            "stackTrace" => {
                let paused_now = is_paused_flag
                    .as_ref()
                    .is_some_and(|p| p.load(Ordering::Acquire));
                if !paused_now {
                    lock_unpoison(&transport).send_response(
                        req_seq,
                        command,
                        false,
                        Some("Debuggee is currently running; pause before inspecting stackTrace"),
                        None,
                    );
                    continue;
                }
                let mut frames_arr = Vec::new();
                let req_thread_id = args
                    .get("threadId")
                    .and_then(JsonValue::as_i64)
                    .and_then(|v| u64::try_from(v).ok());
                if let Some(ref tx) = cmd_tx {
                    let (reply_tx, reply_rx) = mpsc::channel();
                    let cmd = match req_thread_id {
                        Some(thread_id) => DebugCommand::GetStackTraceForThread {
                            thread_id,
                            reply: reply_tx,
                        },
                        None => DebugCommand::GetStackTrace(reply_tx),
                    };
                    let _ = tx.send(cmd);
                    if let Ok(frames) = reply_rx.recv_timeout(DAP_REPLY_TIMEOUT) {
                        for f in frames {
                            let mut frame = HashMap::new();
                            frame.insert("id".to_string(), JsonValue::Number(f.id as f64));
                            frame.insert("name".to_string(), JsonValue::String(f.fn_name));
                            frame.insert("line".to_string(), JsonValue::Number(f.line as f64));
                            frame.insert("column".to_string(), JsonValue::Number(1.0));

                            let mut src_obj = HashMap::new();
                            src_obj.insert("path".to_string(), JsonValue::String(f.file));
                            frame.insert("source".to_string(), JsonValue::Object(src_obj));

                            frames_arr.push(JsonValue::Object(frame));
                        }
                    }
                }

                let mut body = HashMap::new();
                body.insert("stackFrames".to_string(), JsonValue::Array(frames_arr));
                lock_unpoison(&transport).send_response(
                    req_seq,
                    command,
                    true,
                    None,
                    Some(JsonValue::Object(body)),
                );
            }
            "scopes" => {
                let mut scopes = Vec::new();
                if let Some(frame_id) = args
                    .get("frameId")
                    .and_then(JsonValue::as_i64)
                    .and_then(|id| usize::try_from(id).ok())
                {
                    let mut scope = HashMap::new();
                    scope.insert("name".to_string(), JsonValue::String("Locals".to_string()));
                    scope.insert(
                        "variablesReference".to_string(),
                        JsonValue::Number((frame_id as f64) + 1.0),
                    );
                    scope.insert("expensive".to_string(), JsonValue::Bool(false));
                    scopes.push(JsonValue::Object(scope));
                }
                let mut body = HashMap::new();
                body.insert("scopes".to_string(), JsonValue::Array(scopes));
                lock_unpoison(&transport).send_response(
                    req_seq,
                    command,
                    true,
                    None,
                    Some(JsonValue::Object(body)),
                );
            }
            "variables" => {
                let paused_now = is_paused_flag
                    .as_ref()
                    .is_some_and(|p| p.load(Ordering::Acquire));
                if !paused_now {
                    lock_unpoison(&transport).send_response(
                        req_seq,
                        command,
                        false,
                        Some("Debuggee is currently running; pause before inspecting variables"),
                        None,
                    );
                    continue;
                }
                let mut vars_arr = Vec::new();
                let frame_id = args
                    .get("variablesReference")
                    .and_then(JsonValue::as_i64)
                    .filter(|reference| *reference > 0)
                    .and_then(|reference| usize::try_from(reference - 1).ok());
                if let (Some(ref tx), Some(frame_id)) = (&cmd_tx, frame_id) {
                    let (reply_tx, reply_rx) = mpsc::channel();
                    let _ = tx.send(DebugCommand::GetVariables {
                        frame_id,
                        reply: reply_tx,
                    });
                    if let Ok(vars) = reply_rx.recv_timeout(DAP_REPLY_TIMEOUT) {
                        let mut sorted: Vec<(String, Value)> = vars.into_iter().collect();
                        sorted.sort_by(|a, b| a.0.cmp(&b.0));
                        for (k, v) in sorted {
                            let mut var_obj = HashMap::new();
                            var_obj.insert("name".to_string(), JsonValue::String(k));
                            var_obj.insert("value".to_string(), JsonValue::String(v.to_string()));
                            var_obj
                                .insert("variablesReference".to_string(), JsonValue::Number(0.0));
                            vars_arr.push(JsonValue::Object(var_obj));
                        }
                    }
                }

                let mut body = HashMap::new();
                body.insert("variables".to_string(), JsonValue::Array(vars_arr));
                lock_unpoison(&transport).send_response(
                    req_seq,
                    command,
                    true,
                    None,
                    Some(JsonValue::Object(body)),
                );
            }
            "continue" => {
                if let Some(ref tx) = cmd_tx {
                    let mut body = HashMap::new();
                    body.insert("allThreadsContinued".to_string(), JsonValue::Bool(true));
                    lock_unpoison(&transport).send_response(
                        req_seq,
                        command,
                        true,
                        None,
                        Some(JsonValue::Object(body)),
                    );
                    let _ = tx.send(DebugCommand::Continue);
                } else {
                    lock_unpoison(&transport).send_response(
                        req_seq,
                        command,
                        false,
                        Some("No active debug session"),
                        None,
                    );
                }
            }
            "next" => {
                if let Some(ref tx) = cmd_tx {
                    lock_unpoison(&transport).send_response(req_seq, command, true, None, None);
                    let _ = tx.send(DebugCommand::StepOver);
                } else {
                    lock_unpoison(&transport).send_response(
                        req_seq,
                        command,
                        false,
                        Some("No active debug session"),
                        None,
                    );
                }
            }
            "stepIn" => {
                if let Some(ref tx) = cmd_tx {
                    lock_unpoison(&transport).send_response(req_seq, command, true, None, None);
                    let _ = tx.send(DebugCommand::StepInto);
                } else {
                    lock_unpoison(&transport).send_response(
                        req_seq,
                        command,
                        false,
                        Some("No active debug session"),
                        None,
                    );
                }
            }
            "stepOut" => {
                if let Some(ref tx) = cmd_tx {
                    lock_unpoison(&transport).send_response(req_seq, command, true, None, None);
                    let _ = tx.send(DebugCommand::StepOut);
                } else {
                    lock_unpoison(&transport).send_response(
                        req_seq,
                        command,
                        false,
                        Some("No active debug session"),
                        None,
                    );
                }
            }
            "evaluate" => {
                let paused_now = is_paused_flag
                    .as_ref()
                    .is_some_and(|p| p.load(Ordering::Acquire));
                if !paused_now {
                    lock_unpoison(&transport).send_response(
                        req_seq,
                        command,
                        false,
                        Some("Debuggee is currently running; pause before evaluating expressions"),
                        None,
                    );
                    continue;
                }
                let expr = args
                    .get("expression")
                    .and_then(|e| e.as_str())
                    .unwrap_or("");
                let frame_id = match args.get("frameId") {
                    Some(value) => value
                        .as_i64()
                        .and_then(|id| usize::try_from(id).ok())
                        .unwrap_or(usize::MAX),
                    None => 0,
                };
                if let Some(ref tx) = cmd_tx {
                    let (reply_tx, reply_rx) = mpsc::channel();
                    let _ = tx.send(DebugCommand::Evaluate {
                        expr: expr.to_string(),
                        frame_id,
                        reply: reply_tx,
                    });
                    match reply_rx.recv_timeout(DAP_REPLY_TIMEOUT) {
                        Ok(Ok(v)) => {
                            let mut body = HashMap::new();
                            body.insert("result".to_string(), JsonValue::String(v.to_string()));
                            body.insert("variablesReference".to_string(), JsonValue::Number(0.0));
                            lock_unpoison(&transport).send_response(
                                req_seq,
                                command,
                                true,
                                None,
                                Some(JsonValue::Object(body)),
                            );
                        }
                        Ok(Err(err)) => {
                            lock_unpoison(&transport).send_response(
                                req_seq,
                                command,
                                false,
                                Some(&err),
                                None,
                            );
                        }
                        Err(_) => {
                            lock_unpoison(&transport).send_response(
                                req_seq,
                                command,
                                false,
                                Some("Evaluation timed out waiting for paused debuggee"),
                                None,
                            );
                        }
                    }
                } else {
                    lock_unpoison(&transport).send_response(
                        req_seq,
                        command,
                        false,
                        Some("No active debug session"),
                        None,
                    );
                }
            }
            "terminate" | "disconnect" => {
                if let Some(ref flag) = quit_flag {
                    flag.store(true, Ordering::Relaxed);
                }
                if let Some(ref tx) = cmd_tx {
                    let _ = tx.send(DebugCommand::Quit);
                }
                lock_unpoison(&transport).send_response(req_seq, command, true, None, None);
                if command == "disconnect" {
                    break;
                }
            }
            _ => {
                lock_unpoison(&transport).send_response(req_seq, command, true, None, None);
            }
        }
    }

    if let Some(ref flag) = quit_flag {
        flag.store(true, Ordering::Relaxed);
    }
    if let Some(tx) = cmd_tx.take() {
        let _ = tx.send(DebugCommand::Quit);
        drop(tx);
    }
    if let Some(w) = worker_thread {
        let _ = w.join();
    }
    if let Some(ev) = event_thread {
        let _ = ev.join();
    }
}
