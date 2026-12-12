use crate::value::{Instance, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;
use syntra_diagnostics::Span;
use syntra_syntax::ast::*;
use thiserror::Error;

static NEXT_DEBUG_TASK_ID: AtomicU64 = AtomicU64::new(2);

struct DebugTaskDropGuard {
    debug_state: Option<Arc<Mutex<crate::debug::DebugHookState>>>,
    task_id: u64,
}

impl Drop for DebugTaskDropGuard {
    fn drop(&mut self) {
        if let Some(ref dbg) = self.debug_state {
            if let Ok(mut state) = dbg.lock() {
                state.task_stacks.remove(&self.task_id);
                if state.active_paused_task == Some(self.task_id) {
                    state.active_paused_task = None;
                }
                if state.step_target_task == Some(self.task_id) {
                    state.step_target_task = None;
                }
            }
        }
    }
}

fn debug_scopes_for_frame(
    scopes: &[HashMap<String, Value>],
    call_frames_top_first: &[crate::debug::DebugCallFrame],
    frame_id: usize,
) -> Option<Vec<HashMap<String, Value>>> {
    let frame = call_frames_top_first.get(frame_id)?;
    let start = frame.scope_start.min(scopes.len());
    let end = if frame_id == 0 {
        scopes.len()
    } else {
        call_frames_top_first
            .get(frame_id - 1)?
            .scope_start
            .min(scopes.len())
    };
    if end < start {
        return None;
    }

    let mut frame_scopes = Vec::with_capacity(end - start + 1);
    if let Some(globals) = scopes.first() {
        frame_scopes.push(globals.clone());
    }
    frame_scopes.extend(scopes.get(start..end)?.iter().cloned());
    Some(frame_scopes)
}

fn debug_variables_for_frame(
    scopes: &[HashMap<String, Value>],
    call_frames_top_first: &[crate::debug::DebugCallFrame],
    frame_id: usize,
) -> Option<HashMap<String, Value>> {
    let frame_scopes = debug_scopes_for_frame(scopes, call_frames_top_first, frame_id)?;
    let mut variables = HashMap::new();
    for scope in frame_scopes {
        variables.extend(scope);
    }
    Some(variables)
}

fn value_as_f64(v: &Value) -> f64 {
    match v {
        Value::Float(f) => *f,
        Value::Int(i) => *i as f64,
        _ => 0.0,
    }
}

fn f64_min_ieee(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == 0.0 && b == 0.0 {
        if a.is_sign_negative() {
            a
        } else {
            b
        }
    } else if a < b {
        a
    } else {
        b
    }
}

fn f64_max_ieee(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == 0.0 && b == 0.0 {
        if a.is_sign_negative() {
            b
        } else {
            a
        }
    } else if a > b {
        a
    } else {
        b
    }
}

fn eval_math_min(evaluated_args: &[Value]) -> Value {
    if evaluated_args.len() == 1 {
        match &evaluated_args[0] {
            Value::Array(arr) => {
                let b = arr.lock().unwrap();
                if b.is_empty() {
                    return Value::Int(0);
                }
                if b.iter().any(|e| matches!(e, Value::Float(_))) {
                    let mut m = value_as_f64(&b[0]);
                    for elem in &b[1..] {
                        m = f64_min_ieee(m, value_as_f64(elem));
                    }
                    return Value::Float(m);
                }
                let mut m = match &b[0] {
                    Value::Int(v) => *v,
                    _ => 0,
                };
                for elem in &b[1..] {
                    if let Value::Int(v) = elem {
                        if *v < m {
                            m = *v;
                        }
                    }
                }
                return Value::Int(m);
            }
            Value::Float(v) => return Value::Float(*v),
            Value::Int(v) => return Value::Int(*v),
            _ => return Value::Int(0),
        }
    } else if evaluated_args.len() >= 2 {
        if evaluated_args.iter().any(|e| matches!(e, Value::Float(_))) {
            let mut m = value_as_f64(&evaluated_args[0]);
            for arg in &evaluated_args[1..] {
                m = f64_min_ieee(m, value_as_f64(arg));
            }
            return Value::Float(m);
        }
        let mut m = match &evaluated_args[0] {
            Value::Int(v) => *v,
            _ => 0,
        };
        for arg in &evaluated_args[1..] {
            if let Value::Int(v) = arg {
                if *v < m {
                    m = *v;
                }
            }
        }
        return Value::Int(m);
    }
    Value::Int(0)
}

fn eval_math_max(evaluated_args: &[Value]) -> Value {
    if evaluated_args.len() == 1 {
        match &evaluated_args[0] {
            Value::Array(arr) => {
                let b = arr.lock().unwrap();
                if b.is_empty() {
                    return Value::Int(0);
                }
                if b.iter().any(|e| matches!(e, Value::Float(_))) {
                    let mut m = value_as_f64(&b[0]);
                    for elem in &b[1..] {
                        m = f64_max_ieee(m, value_as_f64(elem));
                    }
                    return Value::Float(m);
                }
                let mut m = match &b[0] {
                    Value::Int(v) => *v,
                    _ => 0,
                };
                for elem in &b[1..] {
                    if let Value::Int(v) = elem {
                        if *v > m {
                            m = *v;
                        }
                    }
                }
                return Value::Int(m);
            }
            Value::Float(v) => return Value::Float(*v),
            Value::Int(v) => return Value::Int(*v),
            _ => return Value::Int(0),
        }
    } else if evaluated_args.len() >= 2 {
        if evaluated_args.iter().any(|e| matches!(e, Value::Float(_))) {
            let mut m = value_as_f64(&evaluated_args[0]);
            for arg in &evaluated_args[1..] {
                m = f64_max_ieee(m, value_as_f64(arg));
            }
            return Value::Float(m);
        }
        let mut m = match &evaluated_args[0] {
            Value::Int(v) => *v,
            _ => 0,
        };
        for arg in &evaluated_args[1..] {
            if let Value::Int(v) = arg {
                if *v > m {
                    m = *v;
                }
            }
        }
        return Value::Int(m);
    }
    Value::Int(0)
}

#[derive(Error, Debug)]
pub enum RuntimeError {
    #[error("Runtime error at span {span:?}: {message}")]
    General { message: String, span: Span },
}

enum ControlFlow {
    Return(Value),
    Error(RuntimeError),
}

#[derive(Clone)]
pub struct Interpreter {
    classes: HashMap<String, ClassDecl>,
    functions: HashMap<String, FunctionDecl>,
    pub(crate) scopes: Vec<HashMap<String, Value>>,
    current_instance: Option<Arc<Mutex<Instance>>>,
    args: Vec<String>,
    pub profiler: crate::profile::SharedProfileCollector,
    pub debug_state: Option<Arc<Mutex<crate::debug::DebugHookState>>>,
    pub debug_task_id: u64,
    pub is_evaluating_debug_expr: bool,
    pub sources: HashMap<String, String>,
    pub current_file: String,
    pub current_fn: String,
    pub sar: Option<crate::sar::SharedSarEngine>,
}

impl Default for Interpreter {
    fn default() -> Self {
        Self::new()
    }
}

impl Interpreter {
    pub fn new() -> Self {
        Self {
            classes: HashMap::new(),
            functions: HashMap::new(),
            scopes: vec![HashMap::new()],
            current_instance: None,
            args: Vec::new(),
            profiler: crate::profile::SharedProfileCollector::new(),
            debug_state: None,
            debug_task_id: 1,
            is_evaluating_debug_expr: false,
            sources: HashMap::new(),
            current_file: String::new(),
            current_fn: String::new(),
            sar: None,
        }
    }

    fn emit_stdout(&self, text: &str) {
        if let Some(ref dbg) = self.debug_state {
            if let Ok(state) = dbg.lock() {
                if state
                    .capture_output
                    .load(std::sync::atomic::Ordering::Relaxed)
                {
                    let _ = state
                        .event_tx
                        .send(crate::debug::DebugEvent::Output(text.to_string()));
                    return;
                }
            }
        }
        print!("{text}");
        use std::io::Write;
        let _ = std::io::stdout().flush();
    }

    fn spawn_worker_interpreter(&mut self, task_name: String) -> (Self, DebugTaskDropGuard) {
        let mut sub_interp = self.clone();
        if let Some(ref dbg) = self.debug_state {
            let task_id = NEXT_DEBUG_TASK_ID.fetch_add(1, Ordering::Relaxed);
            sub_interp.debug_task_id = task_id;
            if let Ok(mut state) = dbg.lock() {
                if let Some(caller_task) = state.task_stacks.get_mut(&self.debug_task_id) {
                    caller_task.paused_scopes = Some(self.scopes.clone());
                }
                state.task_stacks.insert(
                    task_id,
                    crate::debug::DebugTaskState {
                        name: task_name,
                        call_stack: Vec::new(),
                        paused_scopes: None,
                    },
                );
            }
            let guard = DebugTaskDropGuard {
                debug_state: Some(Arc::clone(dbg)),
                task_id,
            };
            (sub_interp, guard)
        } else {
            (
                sub_interp,
                DebugTaskDropGuard {
                    debug_state: None,
                    task_id: self.debug_task_id,
                },
            )
        }
    }

    pub fn attach_debugger(&mut self, state: Arc<Mutex<crate::debug::DebugHookState>>) {
        self.debug_state = Some(state);
    }

    pub fn bind_global(&mut self, name: impl Into<String>, value: Value) {
        if let Some(root) = self.scopes.first_mut() {
            root.insert(name.into(), value);
        }
    }

    pub fn set_source(&mut self, file: &str, content: &str) {
        self.sources.insert(file.to_string(), content.to_string());
        if self.current_file.is_empty() {
            self.current_file = file.to_string();
        }
    }

    pub fn offset_to_line(&self, offset: usize) -> usize {
        let text = self
            .sources
            .get(&self.current_file)
            .or_else(|| self.sources.values().next());
        if let Some(src) = text {
            let mut line = 1;
            for (i, c) in src.char_indices() {
                if i >= offset {
                    break;
                }
                if c == '\n' {
                    line += 1;
                }
            }
            line
        } else {
            1
        }
    }

    fn record_fn_enter(&mut self, name: &str) {
        self.current_fn = name.to_string();
        if let Some(ref dbg) = self.debug_state {
            let frame = crate::debug::DebugCallFrame {
                fn_name: name.to_string(),
                file: self.current_file.clone(),
                line: 1,
                scope_start: self.scopes.len(),
            };
            let mut state = dbg.lock().unwrap();
            if self.debug_task_id == 1 {
                state.call_stack.push(frame.clone());
            }
            let task = state
                .task_stacks
                .entry(self.debug_task_id)
                .or_insert_with(|| crate::debug::DebugTaskState {
                    name: if self.debug_task_id == 1 {
                        "main".to_string()
                    } else {
                        format!("task #{}", self.debug_task_id)
                    },
                    call_stack: Vec::new(),
                    paused_scopes: None,
                });
            task.call_stack.push(frame);
        }
    }

    fn record_fn_exit(&mut self, _name: &str) {
        if let Some(ref dbg) = self.debug_state {
            let mut state = dbg.lock().unwrap();
            if self.debug_task_id == 1 {
                state.call_stack.pop();
            }
            if let Some(task) = state.task_stacks.get_mut(&self.debug_task_id) {
                task.call_stack.pop();
                if let Some(top) = task.call_stack.last() {
                    self.current_fn = top.fn_name.clone();
                } else {
                    self.current_fn.clear();
                }
            } else if let Some(top) = state.call_stack.last() {
                self.current_fn = top.fn_name.clone();
            } else {
                self.current_fn.clear();
            }
        }
    }

    pub fn eval_expr_str(&mut self, expr_str: &str) -> Result<Value, String> {
        let trimmed = expr_str.trim();
        // 1. Direct variable lookup
        if let Some(val) = self.get_variable(trimmed) {
            return Ok(val);
        }
        // 2. Parse and evaluate expression
        let code = format!("func __dbg_eval() {{ return {trimmed}; }}");
        if let Ok(prog) = syntra_syntax::parse(&code) {
            for item in &prog.items {
                if let syntra_syntax::ast::Item::Function(f) = item {
                    if let Some(syntra_syntax::ast::Stmt::Return { value: Some(e), .. }) =
                        f.body.statements.first()
                    {
                        return self.eval_expr(e).map_err(|err| format!("{err:?}"));
                    }
                }
            }
        }
        Err(format!("Could not evaluate expression '{expr_str}'"))
    }

    fn check_debug_hook(&mut self, stmt: &Stmt) -> Result<(), ControlFlow> {
        if self.is_evaluating_debug_expr {
            return Ok(());
        }
        let debug_state_arc = match &self.debug_state {
            Some(s) => s.clone(),
            None => return Ok(()),
        };

        let span = stmt.span();
        let line = self.offset_to_line(span.start);
        let cur_file = self.current_file.clone();
        let cur_fn = self.current_fn.clone();
        let cur_depth = self.scopes.len();

        let mut should_pause = false;
        let mut pause_reason = crate::debug::PauseReason::Step;

        let pause_gate = {
            let mut state = debug_state_arc.lock().unwrap();
            if self.debug_task_id == 1 {
                if let Some(top) = state.call_stack.last_mut() {
                    top.line = line;
                }
            }
            if let Some(task) = state.task_stacks.get_mut(&self.debug_task_id) {
                if let Some(top) = task.call_stack.last_mut() {
                    top.line = line;
                }
            }

            if state
                .quit_requested
                .load(std::sync::atomic::Ordering::Relaxed)
            {
                return Err(ControlFlow::Error(RuntimeError::General {
                    message: "Debugger terminated".to_string(),
                    span,
                }));
            }

            // 1. Check if breakpoint hit
            let base_file = std::path::Path::new(&cur_file)
                .file_name()
                .and_then(|f| f.to_str())
                .unwrap_or(&cur_file);

            let hit_bp = state
                .breakpoints
                .iter()
                .any(|(f, lines)| (f == &cur_file || f == base_file) && lines.contains(&line));

            let hit_fn_bp = !self.current_fn.is_empty()
                && state
                    .function_breakpoints
                    .lock()
                    .is_ok_and(|fbs| fbs.contains(&self.current_fn));

            if state
                .pause_requested
                .swap(false, std::sync::atomic::Ordering::Relaxed)
            {
                should_pause = true;
                pause_reason = crate::debug::PauseReason::Step;
            } else if hit_bp || hit_fn_bp {
                should_pause = true;
                pause_reason = crate::debug::PauseReason::Breakpoint {
                    file: cur_file.clone(),
                    line,
                };
            } else if state.step_target_task.is_none()
                || state.step_target_task == Some(self.debug_task_id)
            {
                // 2. Check step mode for the active stepping task
                match state.step_mode {
                    crate::debug::StepMode::Continue => {}
                    crate::debug::StepMode::StepInto => {
                        should_pause = true;
                        pause_reason = crate::debug::PauseReason::Step;
                    }
                    crate::debug::StepMode::StepOver(target_depth) => {
                        if cur_depth <= target_depth {
                            should_pause = true;
                            pause_reason = crate::debug::PauseReason::Step;
                        }
                    }
                    crate::debug::StepMode::StepOut(target_depth) => {
                        if cur_depth < target_depth {
                            should_pause = true;
                            pause_reason = crate::debug::PauseReason::Step;
                        }
                    }
                }
            }
            Arc::clone(&state.pause_gate)
        };

        if !should_pause {
            return Ok(());
        }

        let _pause_guard = pause_gate.lock().unwrap();

        // Record active paused task + send Paused event
        {
            let mut state = debug_state_arc.lock().unwrap();
            state.active_paused_task = Some(self.debug_task_id);
            if let Some(task) = state.task_stacks.get_mut(&self.debug_task_id) {
                task.paused_scopes = Some(self.scopes.clone());
            }
            let _ = state.event_tx.send(crate::debug::DebugEvent::Paused {
                reason: pause_reason,
                file: cur_file.clone(),
                line,
                fn_name: cur_fn.clone(),
            });
        }

        // Wait for user/DAP commands while paused
        loop {
            let cmd = {
                let state = debug_state_arc.lock().unwrap();
                state.cmd_rx.recv().map_err(|_| {
                    ControlFlow::Error(RuntimeError::General {
                        message: "Debug connection closed".to_string(),
                        span,
                    })
                })?
            };

            match cmd {
                crate::debug::DebugCommand::Continue => {
                    let mut state = debug_state_arc.lock().unwrap();
                    state.step_mode = crate::debug::StepMode::Continue;
                    state.step_target_task = None;
                    state.active_paused_task = None;
                    if let Some(task) = state.task_stacks.get_mut(&self.debug_task_id) {
                        task.paused_scopes = None;
                    }
                    break;
                }
                crate::debug::DebugCommand::StepInto => {
                    let mut state = debug_state_arc.lock().unwrap();
                    state.step_mode = crate::debug::StepMode::StepInto;
                    state.step_target_task = Some(self.debug_task_id);
                    state.active_paused_task = None;
                    if let Some(task) = state.task_stacks.get_mut(&self.debug_task_id) {
                        task.paused_scopes = None;
                    }
                    break;
                }
                crate::debug::DebugCommand::StepOver => {
                    let mut state = debug_state_arc.lock().unwrap();
                    state.step_mode = crate::debug::StepMode::StepOver(cur_depth);
                    state.step_target_task = Some(self.debug_task_id);
                    state.active_paused_task = None;
                    if let Some(task) = state.task_stacks.get_mut(&self.debug_task_id) {
                        task.paused_scopes = None;
                    }
                    break;
                }
                crate::debug::DebugCommand::StepOut => {
                    let mut state = debug_state_arc.lock().unwrap();
                    state.step_mode = crate::debug::StepMode::StepOut(cur_depth);
                    state.step_target_task = Some(self.debug_task_id);
                    state.active_paused_task = None;
                    if let Some(task) = state.task_stacks.get_mut(&self.debug_task_id) {
                        task.paused_scopes = None;
                    }
                    break;
                }
                crate::debug::DebugCommand::SetBreakpoint { file, line } => {
                    let mut state = debug_state_arc.lock().unwrap();
                    state.breakpoints.entry(file).or_default().insert(line);
                }
                crate::debug::DebugCommand::RemoveBreakpoint { file, line } => {
                    let mut state = debug_state_arc.lock().unwrap();
                    if let Some(lines) = state.breakpoints.get_mut(&file) {
                        lines.remove(&line);
                    }
                }
                crate::debug::DebugCommand::ClearBreakpoints { file } => {
                    let mut state = debug_state_arc.lock().unwrap();
                    let target_base = std::path::Path::new(&file)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(&file);
                    state.breakpoints.retain(|k, _| {
                        let kb = std::path::Path::new(k)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(k);
                        k != &file && kb != target_base
                    });
                }
                crate::debug::DebugCommand::GetThreads(reply) => {
                    let state = debug_state_arc.lock().unwrap();
                    let threads: Vec<crate::debug::DebugThreadInfo> = state
                        .task_stacks
                        .iter()
                        .map(|(&id, task)| crate::debug::DebugThreadInfo {
                            id,
                            name: task.name.clone(),
                        })
                        .collect();
                    let _ = reply.send(threads);
                }
                crate::debug::DebugCommand::GetActiveThread(reply) => {
                    let state = debug_state_arc.lock().unwrap();
                    let active = state.active_paused_task.unwrap_or(self.debug_task_id);
                    let _ = reply.send(active);
                }
                crate::debug::DebugCommand::GetStackTrace(reply) => {
                    let state = debug_state_arc.lock().unwrap();
                    let call_frames: Vec<_> = state
                        .task_stacks
                        .get(&self.debug_task_id)
                        .map(|t| t.call_stack.iter().rev().cloned().collect())
                        .unwrap_or_else(|| state.call_stack.iter().rev().cloned().collect());
                    drop(state);
                    let frames = call_frames
                        .iter()
                        .enumerate()
                        .map(|(frame_id, call_frame)| crate::debug::StackFrame {
                            id: frame_id,
                            fn_name: call_frame.fn_name.clone(),
                            file: call_frame.file.clone(),
                            line: call_frame.line,
                            variables: debug_variables_for_frame(
                                &self.scopes,
                                &call_frames,
                                frame_id,
                            )
                            .unwrap_or_default(),
                        })
                        .collect();
                    let _ = reply.send(frames);
                }
                crate::debug::DebugCommand::GetStackTraceForThread { thread_id, reply } => {
                    let state = debug_state_arc.lock().unwrap();
                    let (call_frames, task_scopes) =
                        if let Some(task) = state.task_stacks.get(&thread_id) {
                            (
                                task.call_stack.iter().rev().cloned().collect::<Vec<_>>(),
                                task.paused_scopes.clone(),
                            )
                        } else if thread_id == self.debug_task_id {
                            (state.call_stack.iter().rev().cloned().collect(), None)
                        } else {
                            (Vec::new(), None)
                        };
                    drop(state);
                    let scopes_ref = if thread_id == self.debug_task_id {
                        &self.scopes
                    } else if let Some(ref snap) = task_scopes {
                        snap
                    } else {
                        &self.scopes
                    };
                    let frames = call_frames
                        .iter()
                        .enumerate()
                        .map(|(frame_id, call_frame)| crate::debug::StackFrame {
                            id: frame_id,
                            fn_name: call_frame.fn_name.clone(),
                            file: call_frame.file.clone(),
                            line: call_frame.line,
                            variables: debug_variables_for_frame(
                                scopes_ref,
                                &call_frames,
                                frame_id,
                            )
                            .unwrap_or_default(),
                        })
                        .collect();
                    let _ = reply.send(frames);
                }
                crate::debug::DebugCommand::GetVariables { frame_id, reply } => {
                    let state = debug_state_arc.lock().unwrap();
                    let call_frames: Vec<_> = state
                        .task_stacks
                        .get(&self.debug_task_id)
                        .map(|t| t.call_stack.iter().rev().cloned().collect())
                        .unwrap_or_else(|| state.call_stack.iter().rev().cloned().collect());
                    drop(state);
                    let vars = debug_variables_for_frame(&self.scopes, &call_frames, frame_id)
                        .unwrap_or_default();
                    let _ = reply.send(vars);
                }
                crate::debug::DebugCommand::Evaluate {
                    expr,
                    frame_id,
                    reply,
                } => {
                    let state = debug_state_arc.lock().unwrap();
                    let call_frames: Vec<_> = state
                        .task_stacks
                        .get(&self.debug_task_id)
                        .map(|t| t.call_stack.iter().rev().cloned().collect())
                        .unwrap_or_else(|| state.call_stack.iter().rev().cloned().collect());
                    drop(state);
                    let res = match debug_scopes_for_frame(&self.scopes, &call_frames, frame_id) {
                        Some(frame_scopes) => {
                            let previous = std::mem::replace(&mut self.scopes, frame_scopes);
                            self.is_evaluating_debug_expr = true;
                            let result = self.eval_expr_str(&expr);
                            self.is_evaluating_debug_expr = false;
                            self.scopes = previous;
                            result
                        }
                        None => Err(format!("No debugger stack frame with id {frame_id}")),
                    };
                    let _ = reply.send(res);
                }
                crate::debug::DebugCommand::Quit => {
                    let mut state = debug_state_arc.lock().unwrap();
                    state.active_paused_task = None;
                    return Err(ControlFlow::Error(RuntimeError::General {
                        message: "Debugger aborted execution".to_string(),
                        span,
                    }));
                }
            }
        }

        Ok(())
    }

    pub fn set_args(&mut self, args: Vec<String>) {
        self.args = args;
    }

    pub fn generate_class_schema(&self, class_name: &str) -> String {
        let cls = match self.classes.get(class_name) {
            Some(c) => c,
            None => return "{\"type\":\"object\",\"properties\":{}}".to_string(),
        };

        let mut prop_entries = Vec::new();
        let mut required = Vec::new();

        for m in &cls.members {
            if let ClassMember::Field(f) = m {
                let ty_schema = match f.ty.name.as_str() {
                    "int" => "{\"type\":\"integer\",\"format\":\"int64\"}".to_string(),
                    "float" => "{\"type\":\"number\",\"format\":\"double\"}".to_string(),
                    "bool" => "{\"type\":\"boolean\"}".to_string(),
                    "string" => "{\"type\":\"string\"}".to_string(),
                    other => {
                        if f.ty.is_array {
                            let item_ty = match other {
                                "int" => "{\"type\":\"integer\"}".to_string(),
                                "float" => "{\"type\":\"number\"}".to_string(),
                                "bool" => "{\"type\":\"boolean\"}".to_string(),
                                "string" => "{\"type\":\"string\"}".to_string(),
                                custom => {
                                    format!("{{\"$ref\":\"#/components/schemas/{custom}\"}}")
                                }
                            };
                            format!("{{\"type\":\"array\",\"items\":{item_ty}}}")
                        } else {
                            format!("{{\"$ref\":\"#/components/schemas/{other}\"}}")
                        }
                    }
                };

                prop_entries.push(format!("\"{}\": {}", f.name, ty_schema));
                required.push(format!("\"{}\"", f.name));
            }
        }

        prop_entries.sort();
        required.sort();

        format!(
            "{{\"type\":\"object\",\"properties\":{{{}}},\"required\":[{}]}}",
            prop_entries.join(", "),
            required.join(", ")
        )
    }

    pub fn run_program(&mut self, program: &Program) -> Result<Value, RuntimeError> {
        // Register top-level items
        for item in &program.items {
            self.register_item(item);
        }

        // Look for main function
        let main_func =
            self.functions
                .get("main")
                .cloned()
                .ok_or_else(|| RuntimeError::General {
                    message: "No 'main' function found in program".to_string(),
                    span: Span::default(),
                })?;

        let result = match self.call_function(&main_func, Vec::new()) {
            Ok(val) => Ok(val),
            Err(ControlFlow::Return(val)) => Ok(val),
            Err(ControlFlow::Error(err)) => Err(err),
        };

        if let Some(ref dbg) = self.debug_state {
            let code = match &result {
                Ok(Value::Int(c)) => *c,
                Ok(_) => 0,
                Err(_) => 1,
            };
            let _ = dbg
                .lock()
                .unwrap()
                .event_tx
                .send(crate::debug::DebugEvent::Terminated { exit_code: code });
        }

        result
    }

    fn register_item(&mut self, item: &Item) {
        match item {
            Item::Function(f) => {
                self.functions.insert(f.name.clone(), f.clone());
            }
            Item::Class(c) => {
                self.classes.insert(c.name.clone(), c.clone());
            }
            Item::Namespace(ns) => {
                for sub in &ns.items {
                    match sub {
                        Item::Function(f) => {
                            let mut namespaced = f.clone();
                            namespaced.name = format!("{}_{}", ns.name, f.name);
                            self.functions.insert(namespaced.name.clone(), namespaced);
                        }
                        Item::Class(c) => {
                            let mut namespaced = c.clone();
                            namespaced.name = format!("{}_{}", ns.name, c.name);
                            self.classes.insert(namespaced.name.clone(), namespaced);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn enter_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn exit_scope(&mut self) {
        if self.scopes.len() > 1 {
            self.scopes.pop();
        }
    }

    fn define_variable(&mut self, name: &str, val: Value) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), val);
        }
    }

    fn set_variable(&mut self, name: &str, val: Value) {
        for scope in self.scopes.iter_mut().rev() {
            if scope.contains_key(name) {
                scope.insert(name.to_string(), val);
                return;
            }
        }
        // If not found in outer scopes, insert into innermost scope
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), val);
        }
    }

    fn get_variable(&self, name: &str) -> Option<Value> {
        for scope in self.scopes.iter().rev() {
            if let Some(val) = scope.get(name) {
                return Some(val.clone());
            }
        }
        None
    }

    fn call_function(
        &mut self,
        func: &FunctionDecl,
        args: Vec<Value>,
    ) -> Result<Value, ControlFlow> {
        if func.is_async {
            let (mut sub_interp, task_guard) =
                self.spawn_worker_interpreter(format!("async {}", func.name));
            let func_clone = func.clone();
            let shared: Arc<(Mutex<Option<crate::value::TaskResult>>, Condvar)> =
                Arc::new((Mutex::new(None), Condvar::new()));
            let shared_clone = Arc::clone(&shared);
            let job = Box::new(move || {
                let _task_guard = task_guard;
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let _profile_call = sub_interp.profiler.scoped_call(&func_clone.name);
                    sub_interp.record_fn_enter(&func_clone.name);
                    sub_interp.enter_scope();
                    for (param, arg) in func_clone.params.iter().zip(args) {
                        sub_interp.define_variable(&param.name, arg);
                    }
                    let execution = sub_interp.execute_block(&func_clone.body);
                    sub_interp.exit_scope();
                    sub_interp.record_fn_exit(&func_clone.name);
                    match execution {
                        Ok(()) => Ok(Value::Void),
                        Err(ControlFlow::Return(val)) => Ok(val),
                        Err(ControlFlow::Error(err)) => Err(err.to_string()),
                    }
                }))
                .unwrap_or_else(|_| Err("Task execution panicked".to_string()));
                crate::value::publish_task_result(&shared_clone, result);
            });
            let executor = crate::value::default_task_executor().map_err(|message| {
                ControlFlow::Error(RuntimeError::General {
                    message,
                    span: Span::default(),
                })
            })?;
            executor.try_submit(job).map_err(|message| {
                ControlFlow::Error(RuntimeError::General {
                    message,
                    span: Span::default(),
                })
            })?;
            return Ok(Value::Task(crate::value::TaskHandle::new_pool(
                shared, executor,
            )));
        }

        let _profile_call = self.profiler.scoped_call(&func.name);
        if self.debug_state.is_none() {
            let jit_val = self.sar.as_ref().and_then(|sar_arc| {
                crate::sar::SarEngine::execute_or_specialise_shared(sar_arc, func, &args)
            });
            if let Some(val) = jit_val {
                return Ok(val);
            }
        }
        self.record_fn_enter(&func.name);

        self.enter_scope();

        for (param, arg) in func.params.iter().zip(args) {
            self.define_variable(&param.name, arg);
        }

        let res = self.execute_block(&func.body);
        self.exit_scope();
        self.record_fn_exit(&func.name);

        match res {
            Ok(()) => Ok(Value::Void),
            Err(ControlFlow::Return(val)) => Ok(val),
            Err(err) => Err(err),
        }
    }

    pub fn invoke_lambda(
        &mut self,
        lambda: &Value,
        args: Vec<Value>,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        if let Value::Lambda {
            params,
            body_expr,
            body_block,
            captured_scopes,
        } = lambda
        {
            let mut run_scopes = captured_scopes.clone();
            let mut call_scope = HashMap::new();
            for (param, arg) in params.iter().zip(args) {
                call_scope.insert(param.clone(), arg);
            }
            run_scopes.push(call_scope);
            let captured_this = captured_scopes
                .iter()
                .rev()
                .find_map(|s| match s.get("this") {
                    Some(Value::Object(inst)) => Some(inst.clone()),
                    _ => None,
                });
            let prev_instance = captured_this.map(|inst| self.current_instance.replace(inst));
            let prev_scopes = std::mem::replace(&mut self.scopes, run_scopes);

            let res = if let Some(expr) = body_expr {
                self.eval_expr(expr)
            } else if let Some(block) = body_block {
                match self.execute_block(block) {
                    Ok(()) => Ok(Value::Void),
                    Err(ControlFlow::Return(v)) => Ok(v),
                    Err(ControlFlow::Error(e)) => Err(e),
                }
            } else {
                Ok(Value::Void)
            };

            let executed_scopes = std::mem::replace(&mut self.scopes, prev_scopes);
            if let Some(prev_inst) = prev_instance {
                self.current_instance = prev_inst;
            }
            for (idx, scope) in executed_scopes.into_iter().enumerate() {
                if idx < self.scopes.len() {
                    for (k, v) in scope {
                        if self.scopes[idx].contains_key(&k) {
                            self.scopes[idx].insert(k, v);
                        }
                    }
                }
            }
            res
        } else {
            Err(RuntimeError::General {
                message: format!("Attempted to invoke non-lambda value '{lambda}'"),
                span,
            })
        }
    }

    fn execute_block(&mut self, block: &Block) -> Result<(), ControlFlow> {
        for stmt in &block.statements {
            self.execute_statement(stmt)?;
        }
        Ok(())
    }

    fn execute_statement(&mut self, stmt: &Stmt) -> Result<(), ControlFlow> {
        self.check_debug_hook(stmt)?;
        match stmt {
            Stmt::VarDecl { name, init, .. } => {
                let val = self.eval_expr(init).map_err(ControlFlow::Error)?;
                if let Some(scope) = self.scopes.last_mut() {
                    scope.insert(name.clone(), val);
                }
            }
            Stmt::Assignment {
                target,
                value,
                span,
            } => {
                let val = self.eval_expr(value).map_err(ControlFlow::Error)?;
                match target {
                    Expr::Variable(name, _) => {
                        self.set_variable(name, val);
                    }
                    Expr::MemberAccess { object, member, .. } => {
                        let obj_val = self.eval_expr(object).map_err(ControlFlow::Error)?;
                        if let Value::Object(inst) = obj_val {
                            inst.lock().unwrap().fields.insert(member.clone(), val);
                        } else {
                            return Err(ControlFlow::Error(RuntimeError::General {
                                message: format!("Cannot set property '{member}' on non-object"),
                                span: *span,
                            }));
                        }
                    }
                    Expr::Index {
                        array,
                        index,
                        span: idx_span,
                    } => {
                        let arr_val = self.eval_expr(array).map_err(ControlFlow::Error)?;
                        let idx_val = self.eval_expr(index).map_err(ControlFlow::Error)?;
                        if let (Value::Array(arr), Value::Int(i)) = (&arr_val, &idx_val) {
                            let mut borrowed = arr.lock().unwrap();
                            if *i < 0 || (*i as usize) >= borrowed.len() {
                                return Err(ControlFlow::Error(RuntimeError::General {
                                    message: format!(
                                        "Array index out of bounds: index {} for length {}",
                                        i,
                                        borrowed.len()
                                    ),
                                    span: *idx_span,
                                }));
                            }
                            borrowed[*i as usize] = val;
                        } else if let Value::Map(map) = &arr_val {
                            let k = match idx_val {
                                Value::String(s) => s,
                                other => other.to_string(),
                            };
                            map.lock().unwrap().insert(k, val);
                        } else {
                            return Err(ControlFlow::Error(RuntimeError::General {
                                message: "Cannot assign index on non-array / non-map".to_string(),
                                span: *span,
                            }));
                        }
                    }
                    _ => {
                        return Err(ControlFlow::Error(RuntimeError::General {
                            message: "Invalid assignment target".to_string(),
                            span: *span,
                        }));
                    }
                }
            }
            Stmt::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                let cond_val = self.eval_expr(condition).map_err(ControlFlow::Error)?;
                if cond_val.is_truthy() {
                    self.enter_scope();
                    let res = self.execute_block(then_branch);
                    self.exit_scope();
                    res?;
                } else if let Some(else_b) = else_branch {
                    self.enter_scope();
                    let res = self.execute_block(else_b);
                    self.exit_scope();
                    res?;
                }
            }
            Stmt::While {
                condition, body, ..
            } => {
                while self
                    .eval_expr(condition)
                    .map_err(ControlFlow::Error)?
                    .is_truthy()
                {
                    self.enter_scope();
                    let res = self.execute_block(body);
                    self.exit_scope();
                    res?;
                }
            }
            Stmt::For {
                init,
                condition,
                update,
                body,
                ..
            } => {
                self.enter_scope();
                let loop_result = (|| {
                    if let Some(i) = init {
                        self.execute_statement(i)?;
                    }
                    loop {
                        if let Some(c) = condition {
                            if !self.eval_expr(c).map_err(ControlFlow::Error)?.is_truthy() {
                                break;
                            }
                        }
                        self.enter_scope();
                        let res = self.execute_block(body);
                        self.exit_scope();
                        res?;

                        if let Some(u) = update {
                            self.execute_statement(u)?;
                        }
                    }
                    Ok(())
                })();
                self.exit_scope();
                loop_result?;
            }
            Stmt::ForIn {
                item_name,
                iterable,
                body,
                span,
            } => {
                let iter_val = self.eval_expr(iterable).map_err(ControlFlow::Error)?;
                match iter_val {
                    Value::Array(arr) => {
                        let initial_len = arr.lock().unwrap().len();
                        for idx in 0..initial_len {
                            let Some(item) = ({
                                let guard = arr.lock().unwrap();
                                guard.get(idx).cloned()
                            }) else {
                                break;
                            };
                            self.enter_scope();
                            if let Some(scope) = self.scopes.last_mut() {
                                scope.insert(item_name.clone(), item);
                            }
                            let res = self.execute_block(body);
                            self.exit_scope();
                            res?;
                        }
                    }
                    Value::Map(map) => {
                        let keys: Vec<String> = map.lock().unwrap().keys().cloned().collect();
                        for k in keys {
                            self.enter_scope();
                            if let Some(scope) = self.scopes.last_mut() {
                                scope.insert(item_name.clone(), Value::String(k));
                            }
                            let res = self.execute_block(body);
                            self.exit_scope();
                            res?;
                        }
                    }
                    Value::String(s) => {
                        for ch in s.chars() {
                            self.enter_scope();
                            if let Some(scope) = self.scopes.last_mut() {
                                scope.insert(item_name.clone(), Value::String(ch.to_string()));
                            }
                            let res = self.execute_block(body);
                            self.exit_scope();
                            res?;
                        }
                    }
                    _ => {
                        return Err(ControlFlow::Error(RuntimeError::General {
                            message: format!(
                                "'for..in' loop requires iterable, found '{iter_val}'"
                            ),
                            span: *span,
                        }));
                    }
                }
            }
            Stmt::Return { value, .. } => {
                let ret_val = if let Some(v) = value {
                    self.eval_expr(v).map_err(ControlFlow::Error)?
                } else {
                    Value::Void
                };
                return Err(ControlFlow::Return(ret_val));
            }
            Stmt::Expr { expr, .. } => {
                self.eval_expr(expr).map_err(ControlFlow::Error)?;
            }
            Stmt::Throw { expr, span } => {
                let val = self.eval_expr(expr).map_err(ControlFlow::Error)?;
                let msg = format!("{val}");
                return Err(ControlFlow::Error(RuntimeError::General {
                    message: msg,
                    span: *span,
                }));
            }
            Stmt::TryCatch {
                try_block,
                catch_param,
                catch_block,
                finally_block,
                ..
            } => {
                self.enter_scope();
                let try_res = self.execute_block(try_block);
                self.exit_scope();

                let mut outcome = match try_res {
                    Ok(()) => Ok(()),
                    Err(ControlFlow::Error(err)) => {
                        if let Some(cb) = catch_block {
                            self.enter_scope();
                            if let Some(p) = catch_param {
                                let msg = match &err {
                                    RuntimeError::General { message, .. } => message.clone(),
                                };
                                self.define_variable(p, Value::String(msg));
                            }
                            let c_res = self.execute_block(cb);
                            self.exit_scope();
                            c_res
                        } else {
                            Err(ControlFlow::Error(err))
                        }
                    }
                    Err(ControlFlow::Return(v)) => Err(ControlFlow::Return(v)),
                };

                // Finally block MUST execute unconditionally
                if let Some(fb) = finally_block {
                    self.enter_scope();
                    let fin_res = self.execute_block(fb);
                    self.exit_scope();
                    if fin_res.is_err() {
                        outcome = fin_res;
                    }
                }

                outcome?;
            }
        }
        Ok(())
    }

    fn eval_expr(&mut self, expr: &Expr) -> Result<Value, RuntimeError> {
        match expr {
            Expr::Integer(i, _) => Ok(Value::Int(*i)),
            Expr::Float(f, _) => Ok(Value::Float(*f)),
            Expr::StringLit(s, _) => Ok(Value::String(s.clone())),
            Expr::BoolLit(b, _) => Ok(Value::Bool(*b)),
            Expr::This(span) => {
                if let Some(inst) = &self.current_instance {
                    Ok(Value::Object(inst.clone()))
                } else {
                    Err(RuntimeError::General {
                        message: "'this' used outside of an instance method".to_string(),
                        span: *span,
                    })
                }
            }
            Expr::Variable(name, span) => {
                if let Some(val) = self.get_variable(name) {
                    Ok(val)
                } else if let Some(val) = self
                    .current_instance
                    .as_ref()
                    .and_then(|inst| inst.lock().unwrap().fields.get(name).cloned())
                {
                    Ok(val)
                } else if let Some(func) = self.functions.get(name).cloned() {
                    Ok(Value::Lambda {
                        params: func.params.iter().map(|p| p.name.clone()).collect(),
                        body_expr: None,
                        body_block: Some(func.body.clone()),
                        captured_scopes: vec![],
                    })
                } else if self.classes.contains_key(name) {
                    Ok(Value::String(name.clone()))
                } else if self.current_instance.is_some() {
                    Err(RuntimeError::General {
                        message: format!("Undefined variable or field '{name}'"),
                        span: *span,
                    })
                } else {
                    Err(RuntimeError::General {
                        message: format!("Undefined variable '{name}'"),
                        span: *span,
                    })
                }
            }
            Expr::Binary {
                op,
                left,
                right,
                span,
            } => {
                if matches!(op, BinaryOp::And | BinaryOp::Or) {
                    let l_val = self.eval_expr(left)?;
                    match (op, l_val) {
                        (BinaryOp::And, Value::Bool(false)) => return Ok(Value::Bool(false)),
                        (BinaryOp::And, Value::Bool(true)) => {
                            let r_val = self.eval_expr(right)?;
                            return match r_val {
                                Value::Bool(r) => Ok(Value::Bool(r)),
                                _ => Err(RuntimeError::General {
                                    message: "'&&' requires booleans".to_string(),
                                    span: *span,
                                }),
                            };
                        }
                        (BinaryOp::Or, Value::Bool(true)) => return Ok(Value::Bool(true)),
                        (BinaryOp::Or, Value::Bool(false)) => {
                            let r_val = self.eval_expr(right)?;
                            return match r_val {
                                Value::Bool(r) => Ok(Value::Bool(r)),
                                _ => Err(RuntimeError::General {
                                    message: "'||' requires booleans".to_string(),
                                    span: *span,
                                }),
                            };
                        }
                        (BinaryOp::And, _) => {
                            return Err(RuntimeError::General {
                                message: "'&&' requires booleans".to_string(),
                                span: *span,
                            });
                        }
                        _ => {
                            return Err(RuntimeError::General {
                                message: "'||' requires booleans".to_string(),
                                span: *span,
                            });
                        }
                    }
                }

                let l_val = self.eval_expr(left)?;
                let r_val = self.eval_expr(right)?;

                match op {
                    BinaryOp::Add => match (l_val, r_val) {
                        (Value::Int(l), Value::Int(r)) => Ok(Value::Int(l.wrapping_add(r))),
                        (Value::Float(l), Value::Float(r)) => Ok(Value::Float(l + r)),
                        (l, r) => Ok(Value::String(format!("{l}{r}"))),
                    },
                    BinaryOp::Sub => match (l_val, r_val) {
                        (Value::Int(l), Value::Int(r)) => Ok(Value::Int(l.wrapping_sub(r))),
                        (Value::Float(l), Value::Float(r)) => Ok(Value::Float(l - r)),
                        _ => Err(RuntimeError::General {
                            message: "Cannot subtract non-numeric values".to_string(),
                            span: *span,
                        }),
                    },
                    BinaryOp::Mul => match (l_val, r_val) {
                        (Value::Int(l), Value::Int(r)) => Ok(Value::Int(l.wrapping_mul(r))),
                        (Value::Float(l), Value::Float(r)) => Ok(Value::Float(l * r)),
                        _ => Err(RuntimeError::General {
                            message: "Cannot multiply non-numeric values".to_string(),
                            span: *span,
                        }),
                    },
                    BinaryOp::Div => match (l_val, r_val) {
                        (Value::Int(l), Value::Int(r)) => {
                            if r == 0 {
                                Err(RuntimeError::General {
                                    message: "Division by zero".to_string(),
                                    span: *span,
                                })
                            } else {
                                Ok(Value::Int(l.wrapping_div(r)))
                            }
                        }
                        (Value::Float(l), Value::Float(r)) => Ok(Value::Float(l / r)),
                        _ => Err(RuntimeError::General {
                            message: "Cannot divide non-numeric values".to_string(),
                            span: *span,
                        }),
                    },
                    BinaryOp::EqualEqual => match (l_val, r_val) {
                        (Value::Int(l), Value::Int(r)) => Ok(Value::Bool(l == r)),
                        (Value::Float(l), Value::Float(r)) => Ok(Value::Bool(l == r)),
                        (Value::Bool(l), Value::Bool(r)) => Ok(Value::Bool(l == r)),
                        (Value::String(l), Value::String(r)) => Ok(Value::Bool(l == r)),
                        _ => Ok(Value::Bool(false)),
                    },
                    BinaryOp::NotEqual => match (l_val, r_val) {
                        (Value::Int(l), Value::Int(r)) => Ok(Value::Bool(l != r)),
                        (Value::Float(l), Value::Float(r)) => Ok(Value::Bool(l != r)),
                        (Value::Bool(l), Value::Bool(r)) => Ok(Value::Bool(l != r)),
                        (Value::String(l), Value::String(r)) => Ok(Value::Bool(l != r)),
                        _ => Ok(Value::Bool(true)),
                    },
                    BinaryOp::Less => match (l_val, r_val) {
                        (Value::Int(l), Value::Int(r)) => Ok(Value::Bool(l < r)),
                        (Value::Float(l), Value::Float(r)) => Ok(Value::Bool(l < r)),
                        _ => Err(RuntimeError::General {
                            message: "'<' requires numbers".to_string(),
                            span: *span,
                        }),
                    },
                    BinaryOp::LessEqual => match (l_val, r_val) {
                        (Value::Int(l), Value::Int(r)) => Ok(Value::Bool(l <= r)),
                        (Value::Float(l), Value::Float(r)) => Ok(Value::Bool(l <= r)),
                        _ => Err(RuntimeError::General {
                            message: "'<=' requires numbers".to_string(),
                            span: *span,
                        }),
                    },
                    BinaryOp::Greater => match (l_val, r_val) {
                        (Value::Int(l), Value::Int(r)) => Ok(Value::Bool(l > r)),
                        (Value::Float(l), Value::Float(r)) => Ok(Value::Bool(l > r)),
                        _ => Err(RuntimeError::General {
                            message: "'>' requires numbers".to_string(),
                            span: *span,
                        }),
                    },
                    BinaryOp::GreaterEqual => match (l_val, r_val) {
                        (Value::Int(l), Value::Int(r)) => Ok(Value::Bool(l >= r)),
                        (Value::Float(l), Value::Float(r)) => Ok(Value::Bool(l >= r)),
                        _ => Err(RuntimeError::General {
                            message: "'>=' requires numbers".to_string(),
                            span: *span,
                        }),
                    },
                    BinaryOp::And | BinaryOp::Or => unreachable!(),
                    BinaryOp::Mod => match (l_val, r_val) {
                        (Value::Int(l), Value::Int(r)) => {
                            if r == 0 {
                                Err(RuntimeError::General {
                                    message: "Modulo by zero".to_string(),
                                    span: *span,
                                })
                            } else {
                                Ok(Value::Int(l.wrapping_rem(r)))
                            }
                        }
                        _ => Err(RuntimeError::General {
                            message: "'%' requires integers".to_string(),
                            span: *span,
                        }),
                    },
                    BinaryOp::BitwiseAnd => match (l_val, r_val) {
                        (Value::Int(l), Value::Int(r)) => Ok(Value::Int(l & r)),
                        (Value::Bool(l), Value::Bool(r)) => Ok(Value::Bool(l && r)),
                        _ => Err(RuntimeError::General {
                            message: "'&' requires integers".to_string(),
                            span: *span,
                        }),
                    },
                    BinaryOp::BitwiseOr => match (l_val, r_val) {
                        (Value::Int(l), Value::Int(r)) => Ok(Value::Int(l | r)),
                        (Value::Bool(l), Value::Bool(r)) => Ok(Value::Bool(l || r)),
                        _ => Err(RuntimeError::General {
                            message: "'|' requires integers".to_string(),
                            span: *span,
                        }),
                    },
                    BinaryOp::BitwiseXor => match (l_val, r_val) {
                        (Value::Int(l), Value::Int(r)) => Ok(Value::Int(l ^ r)),
                        (Value::Bool(l), Value::Bool(r)) => Ok(Value::Bool(l ^ r)),
                        _ => Err(RuntimeError::General {
                            message: "'^' requires integers".to_string(),
                            span: *span,
                        }),
                    },
                    BinaryOp::Shl => match (l_val, r_val) {
                        (Value::Int(l), Value::Int(r)) => Ok(Value::Int(l << (r & 63))),
                        _ => Err(RuntimeError::General {
                            message: "'<<' requires integers".to_string(),
                            span: *span,
                        }),
                    },
                    BinaryOp::Shr => match (l_val, r_val) {
                        (Value::Int(l), Value::Int(r)) => {
                            Ok(Value::Int(((l as u64) >> (r & 63)) as i64))
                        }
                        _ => Err(RuntimeError::General {
                            message: "'>>' requires integers".to_string(),
                            span: *span,
                        }),
                    },
                }
            }
            Expr::Call { callee, args, span } => {
                let mut evaluated_args = Vec::new();
                for arg in args {
                    evaluated_args.push(self.eval_expr(arg)?);
                }

                match callee.as_ref() {
                    Expr::Variable(fn_name, _) => {
                        // Check built-in functions
                        if fn_name == "println" {
                            if let Some(first) = evaluated_args.first() {
                                self.emit_stdout(&format!("{first}\n"));
                            } else {
                                self.emit_stdout("\n");
                            }
                            return Ok(Value::Void);
                        } else if fn_name == "print" {
                            if let Some(first) = evaluated_args.first() {
                                self.emit_stdout(&format!("{first}"));
                            }
                            return Ok(Value::Void);
                        } else if fn_name == "readln" {
                            let mut input = String::new();
                            let _ = std::io::stdin().read_line(&mut input);
                            return Ok(Value::String(
                                input.trim_end_matches(['\r', '\n']).to_string(),
                            ));
                        } else if fn_name == "abs" {
                            return match evaluated_args.first() {
                                Some(Value::Int(i)) => Ok(Value::Int(i.wrapping_abs())),
                                Some(Value::Float(f)) => Ok(Value::Float(f.abs())),
                                _ => Ok(Value::Int(0)),
                            };
                        } else if fn_name == "min" {
                            return Ok(eval_math_min(&evaluated_args));
                        } else if fn_name == "max" {
                            return Ok(eval_math_max(&evaluated_args));
                        }

                        // User-defined function call
                        if let Some(func) = self.functions.get(fn_name).cloned() {
                            match self.call_function(&func, evaluated_args) {
                                Ok(val) => Ok(val),
                                Err(ControlFlow::Return(val)) => Ok(val),
                                Err(ControlFlow::Error(err)) => Err(err),
                            }
                        } else if let Some(val) = self.get_variable(fn_name) {
                            if matches!(val, Value::Lambda { .. }) {
                                return self.invoke_lambda(&val, evaluated_args, *span);
                            }
                            Err(RuntimeError::General {
                                message: format!("'{fn_name}' is not a function"),
                                span: *span,
                            })
                        } else {
                            Err(RuntimeError::General {
                                message: format!("Call to undefined function '{fn_name}'"),
                                span: *span,
                            })
                        }
                    }
                    Expr::MemberAccess { object, member, .. } => {
                        // Check for static Math namespace calls
                        if let Expr::Variable(obj_name, _) = object.as_ref() {
                            if obj_name == "Math" {
                                if member == "min" {
                                    return Ok(eval_math_min(&evaluated_args));
                                }
                                if member == "max" {
                                    return Ok(eval_math_max(&evaluated_args));
                                }
                                if member == "abs" {
                                    return match evaluated_args.first() {
                                        Some(Value::Int(v)) => Ok(Value::Int(v.wrapping_abs())),
                                        Some(Value::Float(v)) => Ok(Value::Float(v.abs())),
                                        _ => Ok(Value::Int(0)),
                                    };
                                }
                                if member == "clamp" {
                                    if evaluated_args.len() >= 3 {
                                        let any_float = evaluated_args[..3]
                                            .iter()
                                            .any(|v| matches!(v, Value::Float(_)));
                                        if any_float {
                                            let val = value_as_f64(&evaluated_args[0]);
                                            let low = value_as_f64(&evaluated_args[1]);
                                            let high = value_as_f64(&evaluated_args[2]);
                                            let c = if val.is_nan() || low.is_nan() || high.is_nan()
                                            {
                                                f64::NAN
                                            } else if val < low {
                                                low
                                            } else if val > high {
                                                high
                                            } else {
                                                val
                                            };
                                            return Ok(Value::Float(c));
                                        }
                                        if let (
                                            Value::Int(val),
                                            Value::Int(low),
                                            Value::Int(high),
                                        ) = (
                                            &evaluated_args[0],
                                            &evaluated_args[1],
                                            &evaluated_args[2],
                                        ) {
                                            let c = if *val < *low {
                                                *low
                                            } else if *val > *high {
                                                *high
                                            } else {
                                                *val
                                            };
                                            return Ok(Value::Int(c));
                                        }
                                    }
                                    return Ok(Value::Int(0));
                                }
                                if member == "pow" {
                                    if evaluated_args.len() >= 2 {
                                        let any_float = evaluated_args[..2]
                                            .iter()
                                            .any(|v| matches!(v, Value::Float(_)));
                                        if any_float {
                                            let base = value_as_f64(&evaluated_args[0]);
                                            let exp = value_as_f64(&evaluated_args[1]);
                                            return Ok(Value::Float(base.powf(exp)));
                                        }
                                        if let (Value::Int(base), Value::Int(exp)) =
                                            (&evaluated_args[0], &evaluated_args[1])
                                        {
                                            if *exp >= 0 {
                                                let mut exponent = *exp;
                                                let mut factor = *base;
                                                let mut result = 1i64;
                                                while exponent > 0 {
                                                    if exponent & 1 == 1 {
                                                        result = result.wrapping_mul(factor);
                                                    }
                                                    factor = factor.wrapping_mul(factor);
                                                    exponent >>= 1;
                                                }
                                                return Ok(Value::Int(result));
                                            }
                                        }
                                    }
                                    return Ok(Value::Int(0));
                                }
                                if member == "sqrt" {
                                    match evaluated_args.first() {
                                        Some(Value::Float(v)) => return Ok(Value::Float(v.sqrt())),
                                        Some(Value::Int(v)) => {
                                            if *v >= 0 {
                                                let r = (*v as f64).sqrt() as i64;
                                                return Ok(Value::Int(r));
                                            }
                                            return Ok(Value::Int(0));
                                        }
                                        _ => return Ok(Value::Int(0)),
                                    }
                                }
                                return Err(RuntimeError::General {
                                    message: format!("Unknown method 'Math.{member}'"),
                                    span: *span,
                                });
                            }

                            // Check for static File namespace calls
                            if obj_name == "File" {
                                match member.as_str() {
                                    "readText" => {
                                        let path = evaluated_args
                                            .first()
                                            .map(|a| a.to_string())
                                            .unwrap_or_default();
                                        let content =
                                            std::fs::read_to_string(&path).map_err(|err| {
                                                RuntimeError::General {
                                                    message: format!(
                                                        "File.readText failed for '{path}': {err}"
                                                    ),
                                                    span: *span,
                                                }
                                            })?;
                                        return Ok(Value::String(content));
                                    }
                                    "writeText" => {
                                        let path = evaluated_args
                                            .first()
                                            .map(|a| a.to_string())
                                            .unwrap_or_default();
                                        let content = evaluated_args
                                            .get(1)
                                            .map(|a| a.to_string())
                                            .unwrap_or_default();
                                        let ok = std::fs::write(&path, content).is_ok();
                                        return Ok(Value::Bool(ok));
                                    }
                                    "appendText" => {
                                        let path = evaluated_args
                                            .first()
                                            .map(|a| a.to_string())
                                            .unwrap_or_default();
                                        let content = evaluated_args
                                            .get(1)
                                            .map(|a| a.to_string())
                                            .unwrap_or_default();
                                        let ok = std::fs::OpenOptions::new()
                                            .create(true)
                                            .append(true)
                                            .open(&path)
                                            .and_then(|mut f| {
                                                std::io::Write::write_all(
                                                    &mut f,
                                                    content.as_bytes(),
                                                )
                                            })
                                            .is_ok();
                                        return Ok(Value::Bool(ok));
                                    }
                                    "exists" => {
                                        let path = evaluated_args
                                            .first()
                                            .map(|a| a.to_string())
                                            .unwrap_or_default();
                                        let ok = std::path::Path::new(&path).exists();
                                        return Ok(Value::Bool(ok));
                                    }
                                    "canonicalPath" => {
                                        let path = evaluated_args
                                            .first()
                                            .map(|a| a.to_string())
                                            .unwrap_or_default();
                                        let canon = std::fs::canonicalize(&path)
                                            .map(|p| p.to_string_lossy().into_owned())
                                            .unwrap_or_default();
                                        return Ok(Value::String(canon));
                                    }
                                    "delete" => {
                                        let path = evaluated_args
                                            .first()
                                            .map(|a| a.to_string())
                                            .unwrap_or_default();
                                        let ok = std::fs::remove_file(&path).is_ok();
                                        return Ok(Value::Bool(ok));
                                    }
                                    "size" => {
                                        let path = evaluated_args
                                            .first()
                                            .map(|a| a.to_string())
                                            .unwrap_or_default();
                                        let sz = std::fs::metadata(&path)
                                            .map(|m| m.len() as i64)
                                            .unwrap_or(-1);
                                        return Ok(Value::Int(sz));
                                    }
                                    "readLines" => {
                                        let path = evaluated_args
                                            .first()
                                            .map(|a| a.to_string())
                                            .unwrap_or_default();
                                        let content =
                                            std::fs::read_to_string(&path).map_err(|err| {
                                                RuntimeError::General {
                                                    message: format!(
                                                        "File.readLines failed for '{path}': {err}"
                                                    ),
                                                    span: *span,
                                                }
                                            })?;
                                        let lines: Vec<Value> = content
                                            .split('\n')
                                            .map(|l| Value::String(l.to_string()))
                                            .collect();
                                        return Ok(Value::Array(Arc::new(Mutex::new(lines))));
                                    }
                                    _ => {
                                        return Err(RuntimeError::General {
                                            message: format!("Unknown method 'File.{member}'"),
                                            span: *span,
                                        });
                                    }
                                }
                            }

                            if obj_name == "String" && member == "fromCharCode" {
                                let code = match evaluated_args.first() {
                                    Some(Value::Int(i)) => u32::try_from(*i)
                                        .ok()
                                        .and_then(char::from_u32)
                                        .ok_or_else(|| RuntimeError::General {
                                            message:
                                                "String.fromCharCode expects a Unicode scalar value"
                                                    .to_string(),
                                            span: *span,
                                        })?,
                                    _ => {
                                        return Err(RuntimeError::General {
                                            message:
                                                "String.fromCharCode expects an integer code point"
                                                    .to_string(),
                                            span: *span,
                                        });
                                    }
                                };
                                return Ok(Value::String(code.to_string()));
                            }

                            if obj_name == "SecureRandom" {
                                if member != "bytes" && member != "hex" {
                                    return Err(RuntimeError::General {
                                        message: format!("Unknown method 'SecureRandom.{member}'"),
                                        span: *span,
                                    });
                                }
                                let count = match evaluated_args.first() {
                                    Some(Value::Int(count)) if *count >= 0 => {
                                        usize::try_from(*count).map_err(|_| {
                                            RuntimeError::General {
                                                message: "SecureRandom request is out of range"
                                                    .to_string(),
                                                span: *span,
                                            }
                                        })?
                                    }
                                    Some(Value::Int(_)) => {
                                        return Err(RuntimeError::General {
                                            message: "SecureRandom byte count cannot be negative"
                                                .to_string(),
                                            span: *span,
                                        });
                                    }
                                    Some(_) => {
                                        return Err(RuntimeError::General {
                                            message: "SecureRandom byte count must be an integer"
                                                .to_string(),
                                            span: *span,
                                        });
                                    }
                                    None => {
                                        return Err(RuntimeError::General {
                                            message: "SecureRandom requires a byte count"
                                                .to_string(),
                                            span: *span,
                                        });
                                    }
                                };
                                let bytes = crate::value::secure_random_bytes(count).map_err(
                                    |message| RuntimeError::General {
                                        message,
                                        span: *span,
                                    },
                                )?;
                                if member == "bytes" {
                                    return Ok(Value::Array(Arc::new(Mutex::new(
                                        bytes
                                            .into_iter()
                                            .map(|byte| Value::Int(i64::from(byte)))
                                            .collect(),
                                    ))));
                                }
                                const HEX: &[u8; 16] = b"0123456789abcdef";
                                let mut encoded = String::with_capacity(bytes.len() * 2);
                                for byte in bytes {
                                    encoded.push(HEX[(byte >> 4) as usize] as char);
                                    encoded.push(HEX[(byte & 0x0f) as usize] as char);
                                }
                                return Ok(Value::String(encoded));
                            }

                            // Check for static System namespace calls
                            if obj_name == "System" {
                                match member.as_str() {
                                    "args" => {
                                        let arr: Vec<Value> = self
                                            .args
                                            .iter()
                                            .map(|s| Value::String(s.clone()))
                                            .collect();
                                        return Ok(Value::Array(Arc::new(Mutex::new(arr))));
                                    }
                                    "exit" => {
                                        let code = match evaluated_args.first() {
                                            Some(Value::Int(i)) => *i as i32,
                                            _ => 0,
                                        };
                                        std::process::exit(code);
                                    }
                                    "exec" => {
                                        let cmd = match evaluated_args.first() {
                                            Some(Value::String(s)) => s.clone(),
                                            _ => "".to_string(),
                                        };
                                        let status = std::process::Command::new("sh")
                                            .arg("-c")
                                            .arg(&cmd)
                                            .status();
                                        let code = status
                                            .map(|s| s.code().unwrap_or(0) as i64)
                                            .unwrap_or(-1);
                                        return Ok(Value::Int(code));
                                    }
                                    "execArgs" => {
                                        let Some(Value::String(program)) = evaluated_args.first()
                                        else {
                                            return Err(RuntimeError::General {
                                                message:
                                                    "System.execArgs requires a program string"
                                                        .to_string(),
                                                span: *span,
                                            });
                                        };
                                        let Some(Value::Array(arguments)) = evaluated_args.get(1)
                                        else {
                                            return Err(RuntimeError::General {
                                                message: "System.execArgs requires a string[] argument list".to_string(),
                                                span: *span,
                                            });
                                        };
                                        let arguments = arguments.lock().map_err(|_| {
                                            RuntimeError::General {
                                                message:
                                                    "System.execArgs argument list is unavailable"
                                                        .to_string(),
                                                span: *span,
                                            }
                                        })?;
                                        if arguments.len() > 4096 {
                                            return Err(RuntimeError::General {
                                                message: "System.execArgs argument count exceeds the 4096 item limit".to_string(),
                                                span: *span,
                                            });
                                        }
                                        let arguments = arguments
                                            .iter()
                                            .map(|argument| match argument {
                                                Value::String(value) => Ok(value.clone()),
                                                _ => Err(RuntimeError::General {
                                                    message:
                                                        "System.execArgs arguments must be strings"
                                                            .to_string(),
                                                    span: *span,
                                                }),
                                            })
                                            .collect::<Result<Vec<_>, _>>()?;
                                        let code = std::process::Command::new(program)
                                            .args(arguments)
                                            .status()
                                            .map(|status| status.code().unwrap_or(128) as i64)
                                            .unwrap_or(-1);
                                        return Ok(Value::Int(code));
                                    }
                                    "getEnv" => {
                                        let key = match evaluated_args.first() {
                                            Some(Value::String(s)) => s.clone(),
                                            Some(other) => format!("{other}"),
                                            None => "".to_string(),
                                        };
                                        let val = std::env::var(&key).unwrap_or_default();
                                        return Ok(Value::String(val));
                                    }
                                    "secureRandomBytes" => {
                                        let count = match evaluated_args.first() {
                                            Some(Value::Int(count)) if *count >= 0 => {
                                                usize::try_from(*count).map_err(|_| {
                                                    RuntimeError::General {
                                                        message:
                                                            "SecureRandom request is out of range"
                                                                .to_string(),
                                                        span: *span,
                                                    }
                                                })?
                                            }
                                            Some(Value::Int(_)) => {
                                                return Err(RuntimeError::General {
                                                    message:
                                                        "SecureRandom byte count cannot be negative"
                                                            .to_string(),
                                                    span: *span,
                                                });
                                            }
                                            Some(_) => {
                                                return Err(RuntimeError::General {
                                                    message:
                                                        "SecureRandom byte count must be an integer"
                                                            .to_string(),
                                                    span: *span,
                                                });
                                            }
                                            None => {
                                                return Err(RuntimeError::General {
                                                    message: "System.secureRandomBytes requires a byte count"
                                                        .to_string(),
                                                    span: *span,
                                                });
                                            }
                                        };
                                        let bytes = crate::value::secure_random_bytes(count)
                                            .map_err(|message| RuntimeError::General {
                                                message,
                                                span: *span,
                                            })?;
                                        return Ok(Value::Array(Arc::new(Mutex::new(
                                            bytes
                                                .into_iter()
                                                .map(|byte| Value::Int(i64::from(byte)))
                                                .collect(),
                                        ))));
                                    }
                                    "timeMs" | "currentTimeMillis" => {
                                        use std::time::{SystemTime, UNIX_EPOCH};
                                        let ms = match SystemTime::now().duration_since(UNIX_EPOCH)
                                        {
                                            Ok(d) => d.as_millis() as i64,
                                            Err(_) => 0,
                                        };
                                        return Ok(Value::Int(ms));
                                    }
                                    "monotonicMs" => {
                                        static START: std::sync::OnceLock<Instant> =
                                            std::sync::OnceLock::new();
                                        let elapsed = START.get_or_init(Instant::now).elapsed();
                                        let ms = elapsed.as_millis().min(i64::MAX as u128) as i64;
                                        return Ok(Value::Int(ms));
                                    }
                                    "arch" => {
                                        return Ok(Value::String(
                                            std::env::consts::ARCH.to_string(),
                                        ));
                                    }
                                    "println" => {
                                        let out: Vec<String> =
                                            evaluated_args.iter().map(|v| v.to_string()).collect();
                                        self.emit_stdout(&format!("{}\n", out.join(" ")));
                                        return Ok(Value::Void);
                                    }
                                    "print" => {
                                        let out: Vec<String> =
                                            evaluated_args.iter().map(|v| v.to_string()).collect();
                                        self.emit_stdout(&out.join(" "));
                                        return Ok(Value::Void);
                                    }
                                    _ => {
                                        return Err(RuntimeError::General {
                                            message: format!("Unknown method 'System.{member}'"),
                                            span: *span,
                                        });
                                    }
                                }
                            }

                            // Check for static Task calls
                            if obj_name == "Task" {
                                match member.as_str() {
                                    "spawn" => {
                                        let fn_val =
                                            evaluated_args.first().cloned().unwrap_or(Value::Void);
                                        let (mut sub_interp, task_guard) =
                                            self.spawn_worker_interpreter("Task.spawn".to_string());
                                        let task_args: Vec<Value> =
                                            evaluated_args.iter().skip(1).cloned().collect();
                                        let shared: Arc<(
                                            Mutex<Option<crate::value::TaskResult>>,
                                            Condvar,
                                        )> = Arc::new((Mutex::new(None), Condvar::new()));
                                        let shared_clone = Arc::clone(&shared);
                                        let job = Box::new(move || {
                                            let _task_guard = task_guard;
                                            let result = std::panic::catch_unwind(
                                                std::panic::AssertUnwindSafe(|| match fn_val {
                                                    Value::Lambda { .. } => {
                                                        sub_interp.record_fn_enter("Task.spawn");
                                                        let r = sub_interp
                                                            .invoke_lambda(
                                                                &fn_val,
                                                                task_args,
                                                                Span::default(),
                                                            )
                                                            .map_err(|err| err.to_string());
                                                        sub_interp.record_fn_exit("Task.spawn");
                                                        r
                                                    }
                                                    _ => Ok(Value::Void),
                                                }),
                                            )
                                            .unwrap_or_else(|_| {
                                                Err("Task execution panicked".to_string())
                                            });
                                            crate::value::publish_task_result(
                                                &shared_clone,
                                                result,
                                            );
                                        });
                                        let executor = crate::value::default_task_executor()
                                            .map_err(|message| RuntimeError::General {
                                                message,
                                                span: *span,
                                            })?;
                                        executor.try_submit(job).map_err(|message| {
                                            RuntimeError::General {
                                                message,
                                                span: *span,
                                            }
                                        })?;
                                        return Ok(Value::Task(
                                            crate::value::TaskHandle::new_pool(shared, executor),
                                        ));
                                    }
                                    "sleep" => {
                                        let ms = match evaluated_args.first() {
                                            Some(Value::Int(i)) => *i.max(&0) as u64,
                                            _ => 0,
                                        };
                                        std::thread::sleep(std::time::Duration::from_millis(ms));
                                        return Ok(Value::Void);
                                    }
                                    _ => {
                                        return Err(RuntimeError::General {
                                            message: format!("Unknown method 'Task.{member}'"),
                                            span: *span,
                                        });
                                    }
                                }
                            }

                            // Check for static Channel calls
                            if obj_name == "Channel" {
                                match member.as_str() {
                                    "new" => {
                                        let capacity = match evaluated_args.first() {
                                            Some(Value::Int(n)) if *n > 0 => usize::try_from(*n)
                                                .ok()
                                                .filter(|n| *n <= 65_536)
                                                .ok_or_else(|| RuntimeError::General {
                                                    message: "Channel capacity must be between 1 and 65536".to_string(),
                                                    span: *span,
                                                })?,
                                            Some(Value::Int(_)) => {
                                                return Err(RuntimeError::General {
                                                    message: "Channel capacity must be between 1 and 65536".to_string(),
                                                    span: *span,
                                                });
                                            }
                                            Some(_) => {
                                                return Err(RuntimeError::General {
                                                    message: "Channel capacity must be an integer".to_string(),
                                                    span: *span,
                                                });
                                            }
                                            None => crate::value::ChannelHandle::DEFAULT_CAPACITY,
                                        };
                                        return Ok(Value::Channel(
                                            crate::value::ChannelHandle::new(capacity),
                                        ));
                                    }
                                    "select" => {
                                        let channels_arg =
                                            evaluated_args.first().cloned().unwrap_or(Value::Void);
                                        if let Value::Array(ch_list) = channels_arg {
                                            let channels = ch_list.lock().unwrap().clone();
                                            if channels.is_empty() {
                                                return Ok(Value::Int(-1));
                                            }
                                            loop {
                                                for (idx, ch_val) in channels.iter().enumerate() {
                                                    if let Value::Channel(ref ch) = ch_val {
                                                        if !ch.state.is_empty()
                                                            || ch.state.closed.load(
                                                                std::sync::atomic::Ordering::SeqCst,
                                                            )
                                                        {
                                                            return Ok(Value::Int(idx as i64));
                                                        }
                                                    }
                                                }
                                                std::thread::sleep(
                                                    std::time::Duration::from_millis(1),
                                                );
                                            }
                                        }
                                        return Ok(Value::Int(-1));
                                    }
                                    _ => {
                                        return Err(RuntimeError::General {
                                            message: format!("Unknown method 'Channel.{member}'"),
                                            span: *span,
                                        });
                                    }
                                }
                            }

                            if obj_name == "ThreadPool" {
                                match member.as_str() {
                                    "new" => {
                                        let workers = match evaluated_args.first() {
                                            Some(Value::Int(n)) if *n > 0 => usize::try_from(*n)
                                                .ok()
                                                .filter(|n| *n <= 64)
                                                .ok_or_else(|| RuntimeError::General {
                                                    message: "ThreadPool worker count must be between 1 and 64".to_string(),
                                                    span: *span,
                                                })?,
                                            Some(Value::Int(_)) => {
                                                return Err(RuntimeError::General {
                                                    message: "ThreadPool worker count must be between 1 and 64".to_string(),
                                                    span: *span,
                                                });
                                            }
                                            Some(_) => {
                                                return Err(RuntimeError::General {
                                                    message: "ThreadPool worker count must be an integer".to_string(),
                                                    span: *span,
                                                });
                                            }
                                            None => 4,
                                        };
                                        let pool = crate::value::ThreadPoolHandle::new(workers)
                                            .map_err(|message| RuntimeError::General {
                                                message,
                                                span: *span,
                                            })?;
                                        return Ok(Value::ThreadPool(pool));
                                    }
                                    _ => {
                                        return Err(RuntimeError::General {
                                            message: format!(
                                                "Unknown method 'ThreadPool.{member}'"
                                            ),
                                            span: *span,
                                        });
                                    }
                                }
                            }

                            // Check for static TcpListener calls
                            if obj_name == "TcpListener" {
                                match member.as_str() {
                                    "serveReactor" => {
                                        return Ok(Value::Int(0));
                                    }
                                    "listen" => {
                                        let port = match evaluated_args.first() {
                                            Some(Value::Int(p)) => *p as u16,
                                            _ => 8080,
                                        };
                                        let std_listener =
                                            std::net::TcpListener::bind(("127.0.0.1", port))
                                                .or_else(|_| {
                                                    std::net::TcpListener::bind(("0.0.0.0", port))
                                                })
                                                .map_err(|e| RuntimeError::General {
                                                    message: format!(
                                                "TcpListener failed to bind port {port}: {e}"
                                            ),
                                                    span: *span,
                                                })?;
                                        let actual_port = std_listener
                                            .local_addr()
                                            .map(|a| a.port())
                                            .unwrap_or(port);
                                        std_listener.set_nonblocking(true).map_err(|e| {
                                            RuntimeError::General {
                                                message: format!(
                                                    "TcpListener could not enable interruptible accept: {e}"
                                                ),
                                                span: *span,
                                            }
                                        })?;
                                        return Ok(Value::TcpListener(
                                            crate::value::TcpListenerHandle::new(
                                                actual_port,
                                                std_listener,
                                            ),
                                        ));
                                    }
                                    "listenTls" => {
                                        let port = match evaluated_args.first() {
                                            Some(Value::Int(p)) if *p >= 0 && *p <= 65535 => {
                                                *p as u16
                                            }
                                            _ => {
                                                return Err(RuntimeError::General {
                                                    message: "TLS listener port must be between 0 and 65535".to_string(),
                                                    span: *span,
                                                });
                                            }
                                        };
                                        let cert_path = evaluated_args
                                            .get(1)
                                            .map(|v| v.to_string())
                                            .unwrap_or_default();
                                        let key_path = evaluated_args
                                            .get(2)
                                            .map(|v| v.to_string())
                                            .unwrap_or_default();
                                        let tls_ctx =
                                            std::sync::Arc::new(
                                                crate::tls::TlsServerContext::new(
                                                    std::path::Path::new(&cert_path),
                                                    std::path::Path::new(&key_path),
                                                )
                                                .map_err(|message| RuntimeError::General {
                                                    message: format!(
                                                        "TcpListener.listenTls failed: {message}"
                                                    ),
                                                    span: *span,
                                                })?,
                                            );
                                        let std_listener =
                                            std::net::TcpListener::bind(("127.0.0.1", port))
                                                .or_else(|_| {
                                                    std::net::TcpListener::bind(("0.0.0.0", port))
                                                })
                                                .map_err(|e| RuntimeError::General {
                                                    message: format!(
                                                        "TcpListener.listenTls failed to bind port {port}: {e}"
                                                    ),
                                                    span: *span,
                                                })?;
                                        let actual_port = std_listener
                                            .local_addr()
                                            .map(|a| a.port())
                                            .unwrap_or(port);
                                        std_listener.set_nonblocking(true).map_err(|e| {
                                            RuntimeError::General {
                                                message: format!(
                                                    "TcpListener could not enable interruptible accept: {e}"
                                                ),
                                                span: *span,
                                            }
                                        })?;
                                        return Ok(Value::TcpListener(
                                            crate::value::TcpListenerHandle::new_tls(
                                                actual_port,
                                                std_listener,
                                                tls_ctx,
                                            ),
                                        ));
                                    }
                                    _ => {
                                        return Err(RuntimeError::General {
                                            message: format!(
                                                "Unknown method 'TcpListener.{member}'"
                                            ),
                                            span: *span,
                                        });
                                    }
                                }
                            }

                            // Check for static TcpStream calls
                            if obj_name == "TcpStream" {
                                match member.as_str() {
                                    "connect" => {
                                        let host = evaluated_args
                                            .first()
                                            .map(|v| v.to_string())
                                            .unwrap_or_else(|| "127.0.0.1".to_string());
                                        let port = match evaluated_args.get(1) {
                                            Some(Value::Int(p)) => *p as u16,
                                            _ => 80,
                                        };
                                        let addr = format!("{host}:{port}");
                                        let std_stream = std::net::TcpStream::connect(&addr)
                                            .map_err(|e| RuntimeError::General {
                                                message: format!(
                                                    "TcpStream failed to connect to {addr}: {e}"
                                                ),
                                                span: *span,
                                            })?;
                                        let _ = std_stream.set_nodelay(true);
                                        return Ok(Value::TcpStream(
                                            crate::value::TcpStreamHandle::new(std_stream),
                                        ));
                                    }
                                    "connectTls" | "connectTlsWithCa" => {
                                        let host = evaluated_args
                                            .first()
                                            .map(|v| v.to_string())
                                            .unwrap_or_default();
                                        let port = match evaluated_args.get(1) {
                                            Some(Value::Int(p)) if *p >= 1 && *p <= 65535 => {
                                                *p as u16
                                            }
                                            _ => {
                                                return Err(RuntimeError::General {
                                                    message: "TLS destination port must be between 1 and 65535".to_string(),
                                                    span: *span,
                                                });
                                            }
                                        };
                                        let ca_path = if member == "connectTlsWithCa" {
                                            evaluated_args.get(2).map(|v| v.to_string())
                                        } else {
                                            None
                                        };
                                        let tls = crate::tls::TlsTcpStream::connect(
                                            &host,
                                            port,
                                            ca_path
                                                .as_deref()
                                                .filter(|s| !s.is_empty())
                                                .map(std::path::Path::new),
                                        )
                                        .map_err(|message| RuntimeError::General {
                                            message: format!(
                                                "TcpStream.{member} failed: {message}"
                                            ),
                                            span: *span,
                                        })?;
                                        return Ok(Value::TcpStream(
                                            crate::value::TcpStreamHandle::new_tls(tls),
                                        ));
                                    }
                                    "computeWsAccept" => {
                                        let key = evaluated_args
                                            .first()
                                            .map(|v| v.to_string())
                                            .unwrap_or_default();
                                        return Ok(Value::String(
                                            crate::websocket::compute_websocket_accept(&key),
                                        ));
                                    }
                                    _ => {
                                        return Err(RuntimeError::General {
                                            message: format!("Unknown method 'TcpStream.{member}'"),
                                            span: *span,
                                        });
                                    }
                                }
                            }

                            // Check for static Arena namespace calls (Memory Domain - Specification 02)
                            if obj_name == "Arena" {
                                match member.as_str() {
                                    "create" => {
                                        let cap = match evaluated_args.first() {
                                            Some(Value::Int(n)) if *n > 0 => usize::try_from(*n)
                                                .map_err(|_| RuntimeError::General {
                                                    message: "Arena capacity is out of range"
                                                        .to_string(),
                                                    span: *span,
                                                })?,
                                            Some(Value::Int(_)) => {
                                                return Err(RuntimeError::General {
                                                    message: "Arena capacity must be positive"
                                                        .to_string(),
                                                    span: *span,
                                                });
                                            }
                                            Some(_) => {
                                                return Err(RuntimeError::General {
                                                    message: "Arena capacity must be an integer"
                                                        .to_string(),
                                                    span: *span,
                                                });
                                            }
                                            None => 65536,
                                        };
                                        return Ok(Value::Arena(crate::value::ArenaHandle::new(
                                            cap,
                                        )));
                                    }
                                    "scoped" => {
                                        let callback = evaluated_args.first().ok_or_else(|| {
                                            RuntimeError::General {
                                                message:
                                                    "Arena.scoped requires a callback function"
                                                        .to_string(),
                                                span: *span,
                                            }
                                        })?;
                                        let arena_handle = crate::value::ArenaHandle::new(65536);
                                        let arena_val = Value::Arena(arena_handle.clone());
                                        let res =
                                            self.invoke_lambda(callback, vec![arena_val], *span);
                                        arena_handle.destroy();
                                        return res;
                                    }
                                    _ => {
                                        return Err(RuntimeError::General {
                                            message: format!("Unknown method 'Arena.{member}'"),
                                            span: *span,
                                        });
                                    }
                                }
                            }

                            // Check for static Json namespace calls
                            if obj_name == "Json" {
                                match member.as_str() {
                                    "parse" => {
                                        let json_str = match evaluated_args.first() {
                                            Some(Value::String(s)) => s.clone(),
                                            Some(other) => other.to_string(),
                                            None => "".to_string(),
                                        };
                                        let parsed =
                                            parse_json_value(&json_str).map_err(|message| {
                                                RuntimeError::General {
                                                    message: format!(
                                                        "Json.parse failed: {message}"
                                                    ),
                                                    span: *span,
                                                }
                                            })?;
                                        return Ok(parsed);
                                    }
                                    "stringify" => {
                                        let val = evaluated_args.first().unwrap_or(&Value::Void);
                                        let json = json_stringify(val).map_err(|message| {
                                            RuntimeError::General {
                                                message: format!(
                                                    "Json.stringify failed: {message}"
                                                ),
                                                span: *span,
                                            }
                                        })?;
                                        return Ok(Value::String(json));
                                    }
                                    _ => {
                                        return Err(RuntimeError::General {
                                            message: format!("Unknown method 'Json.{member}'"),
                                            span: *span,
                                        });
                                    }
                                }
                            }

                            // Check for static Schema methods
                            if obj_name == "Schema" {
                                match member.as_str() {
                                    "describe" => {
                                        let target = evaluated_args.first().unwrap_or(&Value::Void);
                                        let class_name = match target {
                                            Value::String(s) => s.clone(),
                                            Value::Object(obj) => {
                                                obj.lock().unwrap().class_name.clone()
                                            }
                                            _ => target.to_string(),
                                        };
                                        return Ok(Value::String(
                                            self.generate_class_schema(&class_name),
                                        ));
                                    }
                                    _ => {
                                        return Err(RuntimeError::General {
                                            message: format!("Unknown method 'Schema.{member}'"),
                                            span: *span,
                                        });
                                    }
                                }
                            }

                            // Check user-defined namespace function calls
                            let ns_fn_name = format!("{obj_name}_{member}");
                            if let Some(func) = self.functions.get(&ns_fn_name).cloned() {
                                return match self.call_function(&func, evaluated_args) {
                                    Ok(val) => Ok(val),
                                    Err(ControlFlow::Return(val)) => Ok(val),
                                    Err(ControlFlow::Error(err)) => Err(err),
                                };
                            }

                            // Check user-defined class static methods
                            if let Some(cls) = self.classes.get(obj_name).cloned() {
                                for m in &cls.members {
                                    if let ClassMember::Method(method) = m {
                                        if method.func.name == *member && method.is_static {
                                            return match self
                                                .call_function(&method.func, evaluated_args)
                                            {
                                                Ok(val) => Ok(val),
                                                Err(ControlFlow::Return(val)) => Ok(val),
                                                Err(ControlFlow::Error(err)) => Err(err),
                                            };
                                        }
                                    }
                                }
                            }
                        }

                        let obj_val = self.eval_expr(object)?;

                        if let Value::String(s) = &obj_val {
                            match member.as_str() {
                                "length" | "len" => {
                                    return Ok(Value::Int(s.chars().count() as i64))
                                }
                                "isEmpty" => return Ok(Value::Bool(s.is_empty())),
                                "contains" => {
                                    let sub = evaluated_args
                                        .first()
                                        .map(|a| a.to_string())
                                        .unwrap_or_default();
                                    return Ok(Value::Bool(s.contains(&sub)));
                                }
                                "indexOf" => {
                                    let sub = evaluated_args
                                        .first()
                                        .map(|a| a.to_string())
                                        .unwrap_or_default();
                                    let idx = s.find(&sub).map(|i| i as i64).unwrap_or(-1);
                                    return Ok(Value::Int(idx));
                                }
                                "startsWith" => {
                                    let prefix = evaluated_args
                                        .first()
                                        .map(|a| a.to_string())
                                        .unwrap_or_default();
                                    return Ok(Value::Bool(s.starts_with(&prefix)));
                                }
                                "endsWith" => {
                                    let suffix = evaluated_args
                                        .first()
                                        .map(|a| a.to_string())
                                        .unwrap_or_default();
                                    return Ok(Value::Bool(s.ends_with(&suffix)));
                                }
                                "toUpper" | "toUpperCase" => {
                                    return Ok(Value::String(s.to_uppercase()));
                                }
                                "toLower" | "toLowerCase" => {
                                    return Ok(Value::String(s.to_lowercase()));
                                }
                                "trim" => {
                                    return Ok(Value::String(s.trim().to_string()));
                                }
                                "slice" | "substring" => {
                                    let scalar_len = s.chars().count();
                                    let start = match evaluated_args.first() {
                                        Some(Value::Int(i)) => {
                                            usize::try_from((*i).max(0)).unwrap_or(usize::MAX)
                                        }
                                        _ => 0,
                                    };
                                    let end = match evaluated_args.get(1) {
                                        Some(Value::Int(i)) => {
                                            usize::try_from((*i).max(0)).unwrap_or(usize::MAX)
                                        }
                                        _ => scalar_len,
                                    };
                                    let clamped_start = start.min(scalar_len);
                                    let clamped_end = end.min(scalar_len).max(clamped_start);
                                    let result = s
                                        .chars()
                                        .skip(clamped_start)
                                        .take(clamped_end - clamped_start)
                                        .collect();
                                    return Ok(Value::String(result));
                                }
                                "charAt" => {
                                    let idx = match evaluated_args.first() {
                                        Some(Value::Int(i)) => *i,
                                        _ => 0,
                                    };
                                    if idx >= 0 && (idx as usize) < s.chars().count() {
                                        let ch = s
                                            .chars()
                                            .nth(idx as usize)
                                            .map(|c| c.to_string())
                                            .unwrap_or_default();
                                        return Ok(Value::String(ch));
                                    }
                                    return Ok(Value::String("".to_string()));
                                }
                                "charCodeAt" => {
                                    let idx = match evaluated_args.first() {
                                        Some(Value::Int(i)) => *i,
                                        _ => 0,
                                    };
                                    if idx >= 0 {
                                        if let Some(ch) = s.chars().nth(idx as usize) {
                                            return Ok(Value::Int(ch as u32 as i64));
                                        }
                                    }
                                    return Ok(Value::Int(-1));
                                }
                                "byteLength" => {
                                    return Ok(Value::Int(s.len() as i64));
                                }
                                "replace" => {
                                    let target = evaluated_args
                                        .first()
                                        .map(|a| a.to_string())
                                        .unwrap_or_default();
                                    let repl = evaluated_args
                                        .get(1)
                                        .map(|a| a.to_string())
                                        .unwrap_or_default();
                                    return Ok(Value::String(s.replace(&target, &repl)));
                                }
                                "split" => {
                                    let delim = evaluated_args
                                        .first()
                                        .map(|a| a.to_string())
                                        .unwrap_or_default();
                                    let pieces: Vec<Value> = if delim.is_empty() {
                                        s.chars().map(|c| Value::String(c.to_string())).collect()
                                    } else {
                                        s.split(&delim)
                                            .map(|p| Value::String(p.to_string()))
                                            .collect()
                                    };
                                    return Ok(Value::Array(Arc::new(Mutex::new(pieces))));
                                }
                                "toInt" => {
                                    let int_val = s.trim().parse::<i64>().unwrap_or(0);
                                    return Ok(Value::Int(int_val));
                                }
                                _ => {
                                    return Err(RuntimeError::General {
                                        message: format!("Method '{member}' not found on string"),
                                        span: *span,
                                    });
                                }
                            }
                        }

                        if let Value::Array(arr) = &obj_val {
                            match member.as_str() {
                                "push" => {
                                    if let Some(val) = evaluated_args.first() {
                                        arr.lock().unwrap().push(val.clone());
                                    }
                                    return Ok(Value::Int(arr.lock().unwrap().len() as i64));
                                }
                                "get" => {
                                    let [Value::Int(index)] = evaluated_args.as_slice() else {
                                        return Err(RuntimeError::General {
                                            message:
                                                "Array.get(index) expects exactly one integer index"
                                                    .to_string(),
                                            span: *span,
                                        });
                                    };
                                    let values = arr.lock().unwrap();
                                    if *index < 0 || (*index as usize) >= values.len() {
                                        return Err(RuntimeError::General {
                                            message: format!(
                                                "Array index out of bounds: index {} for length {}",
                                                index,
                                                values.len()
                                            ),
                                            span: *span,
                                        });
                                    }
                                    return Ok(values[*index as usize].clone());
                                }
                                "length" | "len" => {
                                    return Ok(Value::Int(arr.lock().unwrap().len() as i64))
                                }
                                "isEmpty" => {
                                    return Ok(Value::Bool(arr.lock().unwrap().is_empty()))
                                }
                                "join" => {
                                    let sep = evaluated_args
                                        .first()
                                        .map(|a| a.to_string())
                                        .unwrap_or_default();
                                    let joined = arr
                                        .lock()
                                        .unwrap()
                                        .iter()
                                        .map(|v| v.to_string())
                                        .collect::<Vec<_>>()
                                        .join(&sep);
                                    return Ok(Value::String(joined));
                                }
                                "map" => {
                                    let fn_val =
                                        evaluated_args.first().cloned().unwrap_or(Value::Void);
                                    let elements = arr.lock().unwrap().clone();
                                    let mut mapped = Vec::new();
                                    for elem in elements {
                                        mapped.push(self.invoke_lambda(
                                            &fn_val,
                                            vec![elem],
                                            *span,
                                        )?);
                                    }
                                    return Ok(Value::Array(Arc::new(Mutex::new(mapped))));
                                }
                                "filter" => {
                                    let fn_val =
                                        evaluated_args.first().cloned().unwrap_or(Value::Void);
                                    let elements = arr.lock().unwrap().clone();
                                    let mut filtered = Vec::new();
                                    for elem in elements {
                                        let res =
                                            self.invoke_lambda(&fn_val, vec![elem.clone()], *span)?;
                                        if res.is_truthy() {
                                            filtered.push(elem);
                                        }
                                    }
                                    return Ok(Value::Array(Arc::new(Mutex::new(filtered))));
                                }
                                "reduce" => {
                                    let fn_val =
                                        evaluated_args.first().cloned().unwrap_or(Value::Void);
                                    let mut acc =
                                        evaluated_args.get(1).cloned().unwrap_or(Value::Void);
                                    let elements = arr.lock().unwrap().clone();
                                    for elem in elements {
                                        acc =
                                            self.invoke_lambda(&fn_val, vec![acc, elem], *span)?;
                                    }
                                    return Ok(acc);
                                }
                                "forEach" => {
                                    let fn_val =
                                        evaluated_args.first().cloned().unwrap_or(Value::Void);
                                    let elements = arr.lock().unwrap().clone();
                                    for elem in elements {
                                        self.invoke_lambda(&fn_val, vec![elem], *span)?;
                                    }
                                    return Ok(Value::Void);
                                }
                                _ => {
                                    return Err(RuntimeError::General {
                                        message: format!("Method '{member}' not found on array"),
                                        span: *span,
                                    });
                                }
                            }
                        }

                        if let Value::Map(map) = &obj_val {
                            match member.as_str() {
                                "set" => {
                                    let k = match evaluated_args.first() {
                                        Some(Value::String(s)) => s.clone(),
                                        Some(other) => other.to_string(),
                                        None => "".to_string(),
                                    };
                                    let v = evaluated_args.get(1).cloned().unwrap_or(Value::Void);
                                    map.lock().unwrap().insert(k, v);
                                    return Ok(Value::Void);
                                }
                                "get" => {
                                    let k = match evaluated_args.first() {
                                        Some(Value::String(s)) => s.clone(),
                                        Some(other) => other.to_string(),
                                        None => "".to_string(),
                                    };
                                    let val =
                                        map.lock().unwrap().get(&k).cloned().unwrap_or(Value::Void);
                                    return Ok(val);
                                }
                                "has" => {
                                    let k = match evaluated_args.first() {
                                        Some(Value::String(s)) => s.clone(),
                                        Some(other) => other.to_string(),
                                        None => "".to_string(),
                                    };
                                    return Ok(Value::Bool(map.lock().unwrap().contains_key(&k)));
                                }
                                "remove" | "delete" => {
                                    let k = match evaluated_args.first() {
                                        Some(Value::String(s)) => s.clone(),
                                        Some(other) => other.to_string(),
                                        None => "".to_string(),
                                    };
                                    let removed = map.lock().unwrap().remove(&k).is_some();
                                    return Ok(Value::Bool(removed));
                                }
                                "len" | "size" => {
                                    return Ok(Value::Int(map.lock().unwrap().len() as i64));
                                }
                                "keys" => {
                                    let keys: Vec<Value> = map
                                        .lock()
                                        .unwrap()
                                        .keys()
                                        .map(|k| Value::String(k.clone()))
                                        .collect();
                                    return Ok(Value::Array(Arc::new(Mutex::new(keys))));
                                }
                                "values" => {
                                    let vals: Vec<Value> =
                                        map.lock().unwrap().values().cloned().collect();
                                    return Ok(Value::Array(Arc::new(Mutex::new(vals))));
                                }
                                "clear" => {
                                    map.lock().unwrap().clear();
                                    return Ok(Value::Void);
                                }
                                _ => {
                                    return Err(RuntimeError::General {
                                        message: format!("Method '{member}' not found on Map"),
                                        span: *span,
                                    });
                                }
                            }
                        }

                        if let Value::Task(ref t) = obj_val {
                            match member.as_str() {
                                "join" | "wait" | "await" => match t.await_result() {
                                    Ok(value) => return Ok(value),
                                    Err(message) => {
                                        return Err(RuntimeError::General {
                                            message,
                                            span: *span,
                                        });
                                    }
                                },
                                "isDone" | "isFinished" => {
                                    return Ok(Value::Bool(t.is_done()));
                                }
                                _ => {
                                    return Err(RuntimeError::General {
                                        message: format!("Method '{member}' not found on Task"),
                                        span: *span,
                                    });
                                }
                            }
                        }

                        if let Value::Channel(ref ch) = obj_val {
                            match member.as_str() {
                                "send" => {
                                    let val =
                                        evaluated_args.first().cloned().unwrap_or(Value::Void);
                                    let sent = if crate::value::current_thread_is_runtime_worker() {
                                        ch.state.send_with_help(val, || {
                                            crate::value::current_worker_try_run_one();
                                        })
                                    } else {
                                        ch.state.send(val)
                                    };
                                    if !sent {
                                        return Err(RuntimeError::General {
                                            message: "Channel is closed".to_string(),
                                            span: *span,
                                        });
                                    }
                                    return Ok(Value::Void);
                                }
                                "recv" | "receive" => {
                                    let val = if crate::value::current_thread_is_runtime_worker() {
                                        ch.state.recv_with_help(|| {
                                            crate::value::current_worker_try_run_one();
                                        })
                                    } else {
                                        ch.state.recv()
                                    }
                                    .unwrap_or(Value::Void);
                                    return Ok(val);
                                }
                                "tryRecv" => {
                                    let val = ch.state.try_recv().unwrap_or(Value::Void);
                                    return Ok(val);
                                }
                                "trySend" => {
                                    let val =
                                        evaluated_args.first().cloned().unwrap_or(Value::Void);
                                    return Ok(Value::Bool(ch.state.try_send(val)));
                                }
                                "close" => {
                                    ch.state.close();
                                    return Ok(Value::Void);
                                }
                                "len" | "size" => {
                                    return Ok(Value::Int(ch.state.len() as i64));
                                }
                                "isEmpty" => {
                                    return Ok(Value::Bool(ch.state.is_empty()));
                                }
                                _ => {
                                    return Err(RuntimeError::General {
                                        message: format!("Method '{member}' not found on Channel"),
                                        span: *span,
                                    });
                                }
                            }
                        }

                        if let Value::ThreadPool(ref pool) = obj_val {
                            match member.as_str() {
                                "submit" => {
                                    if evaluated_args.is_empty() {
                                        return Err(RuntimeError::General {
                                            message: "ThreadPool.submit requires at least a function argument".to_string(),
                                            span: *span,
                                        });
                                    }
                                    let fn_val = evaluated_args[0].clone();
                                    let task_arg = evaluated_args.get(1).cloned();
                                    let shared: Arc<(
                                        Mutex<Option<crate::value::TaskResult>>,
                                        Condvar,
                                    )> = Arc::new((Mutex::new(None), Condvar::new()));
                                    let shared_clone = Arc::clone(&shared);

                                    let mut sub_interp = self.clone();
                                    let job = Box::new(move || {
                                        let result = std::panic::catch_unwind(
                                            std::panic::AssertUnwindSafe(|| match fn_val {
                                                Value::Lambda { .. } => {
                                                    let args = task_arg
                                                        .map(|a| vec![a])
                                                        .unwrap_or_default();
                                                    sub_interp
                                                        .invoke_lambda(
                                                            &fn_val,
                                                            args,
                                                            Span::default(),
                                                        )
                                                        .map_err(|err| err.to_string())
                                                }
                                                _ => Ok(Value::Void),
                                            }),
                                        )
                                        .unwrap_or_else(|_| {
                                            Err("Task execution panicked".to_string())
                                        });
                                        crate::value::publish_task_result(&shared_clone, result);
                                    });

                                    pool.try_submit(job).map_err(|message| {
                                        RuntimeError::General {
                                            message,
                                            span: *span,
                                        }
                                    })?;
                                    return Ok(Value::Task(crate::value::TaskHandle::new_pool(
                                        shared,
                                        pool.clone(),
                                    )));
                                }
                                "shutdown" => {
                                    pool.shutdown();
                                    return Ok(Value::Void);
                                }
                                "workers" => {
                                    return Ok(Value::Int(pool.workers as i64));
                                }
                                _ => {
                                    return Err(RuntimeError::General {
                                        message: format!(
                                            "Method '{member}' not found on ThreadPool"
                                        ),
                                        span: *span,
                                    });
                                }
                            }
                        }

                        if let Value::TcpListener(ref lh) = obj_val {
                            match member.as_str() {
                                "accept" => {
                                    let listener = {
                                        let lock = lh.listener.lock().unwrap();
                                        lock.as_ref()
                                            .map(|listener| listener.try_clone())
                                            .transpose()
                                            .map_err(|e| RuntimeError::General {
                                                message: format!("TcpListener.accept failed: {e}"),
                                                span: *span,
                                            })?
                                    };
                                    let Some(listener) = listener else {
                                        return Err(RuntimeError::General {
                                            message: "TcpListener is closed".to_string(),
                                            span: *span,
                                        });
                                    };
                                    loop {
                                        if lh.closed.load(Ordering::SeqCst) {
                                            return Err(RuntimeError::General {
                                                message: "TcpListener is closed".to_string(),
                                                span: *span,
                                            });
                                        }
                                        match listener.accept() {
                                            Ok((stream, _)) => {
                                                // Accepted sockets can inherit O_NONBLOCK from the
                                                // listener on BSD/macOS; restore blocking mode so
                                                // read/write timeouts govern stream I/O accurately.
                                                let _ = stream.set_nonblocking(false);
                                                let _ = stream.set_nodelay(true);
                                                if let Some(ref tls_ctx) = lh.tls_server_ctx {
                                                    let _ = stream.set_read_timeout(Some(
                                                        std::time::Duration::from_secs(10),
                                                    ));
                                                    let _ = stream.set_write_timeout(Some(
                                                        std::time::Duration::from_secs(10),
                                                    ));
                                                    let tls_stream =
                                                        crate::tls::TlsTcpStream::accept(
                                                            stream, tls_ctx,
                                                        )
                                                        .map_err(|message| {
                                                            RuntimeError::General {
                                                                message: format!(
                                                                    "TcpListener.accept TLS handshake failed: {message}"
                                                                ),
                                                                span: *span,
                                                            }
                                                        })?;
                                                    return Ok(Value::TcpStream(
                                                        crate::value::TcpStreamHandle::new_tls(
                                                            tls_stream,
                                                        ),
                                                    ));
                                                }
                                                let _ = stream.set_read_timeout(Some(
                                                    std::time::Duration::from_secs(2),
                                                ));
                                                let _ = stream.set_write_timeout(Some(
                                                    std::time::Duration::from_secs(2),
                                                ));
                                                return Ok(Value::TcpStream(
                                                    crate::value::TcpStreamHandle::new(stream),
                                                ));
                                            }
                                            Err(err)
                                                if err.kind() == std::io::ErrorKind::WouldBlock =>
                                            {
                                                std::thread::sleep(
                                                    std::time::Duration::from_millis(10),
                                                );
                                            }
                                            Err(err)
                                                if err.kind()
                                                    == std::io::ErrorKind::Interrupted => {}
                                            Err(e) => {
                                                return Err(RuntimeError::General {
                                                    message: format!(
                                                        "TcpListener.accept failed: {e}"
                                                    ),
                                                    span: *span,
                                                });
                                            }
                                        }
                                    }
                                }
                                "port" => {
                                    return Ok(Value::Int(lh.port as i64));
                                }
                                "close" => {
                                    lh.closed.store(true, Ordering::SeqCst);
                                    let mut lock = lh.listener.lock().unwrap();
                                    *lock = None;
                                    return Ok(Value::Void);
                                }
                                _ => {
                                    return Err(RuntimeError::General {
                                        message: format!(
                                            "Method '{member}' not found on TcpListener"
                                        ),
                                        span: *span,
                                    });
                                }
                            }
                        }

                        if let Value::TcpStream(ref sh) = obj_val {
                            match member.as_str() {
                                "read" => {
                                    let max_len = match evaluated_args.first() {
                                        Some(Value::Int(n)) if *n > 0 => usize::try_from(*n)
                                            .unwrap_or(65536)
                                            .min(16 * 1024 * 1024),
                                        _ => 65536,
                                    };
                                    let _read_guard = sh.read_lock.lock().unwrap();
                                    let mut stream = sh.try_clone_stream().map_err(|e| {
                                        RuntimeError::General {
                                            message: format!("TcpStream.read failed: {e}"),
                                            span: *span,
                                        }
                                    })?;
                                    use std::io::Read;
                                    let mut buf = vec![0u8; max_len];
                                    match stream.read(&mut buf) {
                                        Ok(n) => {
                                            let s = String::from_utf8_lossy(&buf[..n]).to_string();
                                            return Ok(Value::String(s));
                                        }
                                        Err(e)
                                            if matches!(
                                                e.kind(),
                                                std::io::ErrorKind::WouldBlock
                                                    | std::io::ErrorKind::TimedOut
                                            ) =>
                                        {
                                            return Ok(Value::String(String::new()));
                                        }
                                        Err(e) => {
                                            return Err(RuntimeError::General {
                                                message: format!("TcpStream.read failed: {e}"),
                                                span: *span,
                                            });
                                        }
                                    }
                                }
                                "write" => {
                                    let data = evaluated_args
                                        .first()
                                        .map(|v| v.to_string())
                                        .unwrap_or_default();
                                    if data.len() > 16 * 1024 * 1024 {
                                        return Err(RuntimeError::General {
                                            message:
                                                "TcpStream.write exceeds the 16 MiB per-call limit"
                                                    .to_string(),
                                            span: *span,
                                        });
                                    }
                                    let _write_guard = sh.write_lock.lock().unwrap();
                                    let mut stream = sh.try_clone_stream().map_err(|e| {
                                        RuntimeError::General {
                                            message: format!("TcpStream.write failed: {e}"),
                                            span: *span,
                                        }
                                    })?;
                                    use std::io::Write;
                                    match stream.write_all(data.as_bytes()) {
                                        Ok(()) => {
                                            let _ = stream.flush();
                                            return Ok(Value::Int(data.len() as i64));
                                        }
                                        Err(e) => {
                                            return Err(RuntimeError::General {
                                                message: format!("TcpStream.write failed: {e}"),
                                                span: *span,
                                            });
                                        }
                                    }
                                }
                                "close" => {
                                    sh.close();
                                    return Ok(Value::Void);
                                }
                                "startTls" | "startTlsWithCa" => {
                                    let host = evaluated_args
                                        .first()
                                        .map(|a| a.to_string())
                                        .unwrap_or_default();
                                    let ca_path = if member == "startTlsWithCa" {
                                        evaluated_args.get(1).map(|a| a.to_string())
                                    } else {
                                        None
                                    };
                                    let ca_opt = ca_path
                                        .as_deref()
                                        .filter(|p| !p.is_empty())
                                        .map(std::path::Path::new);
                                    if let Err(msg) = sh.upgrade_to_tls(&host, ca_opt) {
                                        return Err(RuntimeError::General {
                                            message: format!("TcpStream.{member} failed: {msg}"),
                                            span: *span,
                                        });
                                    }
                                    return Ok(Value::Void);
                                }
                                "acceptTls" => {
                                    let cert_path = evaluated_args
                                        .first()
                                        .map(|a| a.to_string())
                                        .unwrap_or_default();
                                    let key_path = evaluated_args
                                        .get(1)
                                        .map(|a| a.to_string())
                                        .unwrap_or_default();
                                    if let Err(msg) = sh.accept_tls(
                                        std::path::Path::new(&cert_path),
                                        std::path::Path::new(&key_path),
                                    ) {
                                        return Err(RuntimeError::General {
                                            message: format!("TcpStream.acceptTls failed: {msg}"),
                                            span: *span,
                                        });
                                    }
                                    return Ok(Value::Void);
                                }
                                "readWsFrame" => {
                                    let _read_guard = sh.read_lock.lock().unwrap();
                                    let mut stream = sh.try_clone_stream().map_err(|e| {
                                        RuntimeError::General {
                                            message: format!("TcpStream.readWsFrame failed: {e}"),
                                            span: *span,
                                        }
                                    })?;
                                    match crate::websocket::read_websocket_frame(&mut stream) {
                                        Ok(Some(text)) => return Ok(Value::String(text)),
                                        Ok(None) => return Ok(Value::String(String::new())),
                                        Err(e) => {
                                            return Err(RuntimeError::General {
                                                message: format!(
                                                    "TcpStream.readWsFrame failed: {e}"
                                                ),
                                                span: *span,
                                            });
                                        }
                                    }
                                }
                                "writeWsFrame" => {
                                    let data = evaluated_args
                                        .first()
                                        .map(|a| a.to_string())
                                        .unwrap_or_default();
                                    let _write_guard = sh.write_lock.lock().unwrap();
                                    let mut stream = sh.try_clone_stream().map_err(|e| {
                                        RuntimeError::General {
                                            message: format!("TcpStream.writeWsFrame failed: {e}"),
                                            span: *span,
                                        }
                                    })?;
                                    match crate::websocket::write_websocket_frame(
                                        &mut stream,
                                        &data,
                                    ) {
                                        Ok(n) => return Ok(Value::Int(n as i64)),
                                        Err(e) => {
                                            return Err(RuntimeError::General {
                                                message: format!(
                                                    "TcpStream.writeWsFrame failed: {e}"
                                                ),
                                                span: *span,
                                            });
                                        }
                                    }
                                }
                                "writeWsClientFrame" => {
                                    let data = evaluated_args
                                        .first()
                                        .map(|a| a.to_string())
                                        .unwrap_or_default();
                                    let _write_guard = sh.write_lock.lock().unwrap();
                                    let mut stream = sh.try_clone_stream().map_err(|e| {
                                        RuntimeError::General {
                                            message: format!(
                                                "TcpStream.writeWsClientFrame failed: {e}"
                                            ),
                                            span: *span,
                                        }
                                    })?;
                                    match crate::websocket::write_websocket_client_frame(
                                        &mut stream,
                                        &data,
                                    ) {
                                        Ok(n) => return Ok(Value::Int(n as i64)),
                                        Err(e) => {
                                            return Err(RuntimeError::General {
                                                message: format!(
                                                    "TcpStream.writeWsClientFrame failed: {e}"
                                                ),
                                                span: *span,
                                            });
                                        }
                                    }
                                }
                                _ => {
                                    return Err(RuntimeError::General {
                                        message: format!(
                                            "Method '{member}' not found on TcpStream"
                                        ),
                                        span: *span,
                                    });
                                }
                            }
                        }

                        if let Value::Arena(ref h) = obj_val {
                            match member.as_str() {
                                "alloc" => {
                                    let arg =
                                        evaluated_args.first().cloned().unwrap_or(Value::Void);
                                    return h.alloc(arg).map_err(|e| RuntimeError::General {
                                        message: e,
                                        span: *span,
                                    });
                                }
                                "reset" => {
                                    h.reset();
                                    return Ok(Value::Void);
                                }
                                "destroy" => {
                                    h.destroy();
                                    return Ok(Value::Void);
                                }
                                "allocatedBytes" => {
                                    return Ok(Value::Int(h.allocated_bytes() as i64));
                                }
                                _ => {
                                    return Err(RuntimeError::General {
                                        message: format!("Method '{member}' not found on Arena"),
                                        span: *span,
                                    });
                                }
                            }
                        }

                        if let Value::Object(inst) = obj_val {
                            let cls_name = inst.lock().unwrap().class_name.clone();

                            // Built-in class File instance methods
                            if cls_name == "File" {
                                let path = match inst.lock().unwrap().fields.get("path") {
                                    Some(Value::String(s)) => s.clone(),
                                    _ => String::new(),
                                };
                                match member.as_str() {
                                    "readText" => {
                                        let content =
                                            std::fs::read_to_string(&path).map_err(|err| {
                                                RuntimeError::General {
                                                    message: format!(
                                                        "File.readText failed for '{path}': {err}"
                                                    ),
                                                    span: *span,
                                                }
                                            })?;
                                        return Ok(Value::String(content));
                                    }
                                    "writeText" => {
                                        let content = evaluated_args
                                            .first()
                                            .map(|a| a.to_string())
                                            .unwrap_or_default();
                                        let ok = std::fs::write(&path, content).is_ok();
                                        return Ok(Value::Bool(ok));
                                    }
                                    "appendText" => {
                                        let content = evaluated_args
                                            .first()
                                            .map(|a| a.to_string())
                                            .unwrap_or_default();
                                        let ok = std::fs::OpenOptions::new()
                                            .create(true)
                                            .append(true)
                                            .open(&path)
                                            .and_then(|mut f| {
                                                std::io::Write::write_all(
                                                    &mut f,
                                                    content.as_bytes(),
                                                )
                                            })
                                            .is_ok();
                                        return Ok(Value::Bool(ok));
                                    }
                                    "exists" => {
                                        let ok = std::path::Path::new(&path).exists();
                                        return Ok(Value::Bool(ok));
                                    }
                                    "delete" => {
                                        let ok = std::fs::remove_file(&path).is_ok();
                                        return Ok(Value::Bool(ok));
                                    }
                                    "size" => {
                                        let sz = std::fs::metadata(&path)
                                            .map(|m| m.len() as i64)
                                            .unwrap_or(-1);
                                        return Ok(Value::Int(sz));
                                    }
                                    "getPath" => {
                                        return Ok(Value::String(path));
                                    }
                                    "readLines" => {
                                        let content =
                                            std::fs::read_to_string(&path).map_err(|err| {
                                                RuntimeError::General {
                                                    message: format!(
                                                        "File.readLines failed for '{path}': {err}"
                                                    ),
                                                    span: *span,
                                                }
                                            })?;
                                        let lines: Vec<Value> = content
                                            .split('\n')
                                            .map(|l| Value::String(l.to_string()))
                                            .collect();
                                        return Ok(Value::Array(Arc::new(Mutex::new(lines))));
                                    }
                                    _ => {
                                        return Err(RuntimeError::General {
                                            message: format!("Method '{member}' not found on File"),
                                            span: *span,
                                        });
                                    }
                                }
                            }

                            if cls_name == "Route" {
                                if member == "with" {
                                    let mut inst_lock = inst.lock().unwrap();
                                    let m_list = inst_lock
                                        .fields
                                        .entry("middlewaresList".to_string())
                                        .or_insert_with(|| {
                                            Value::Array(Arc::new(Mutex::new(Vec::new())))
                                        });
                                    if let Value::Array(ref arr) = m_list {
                                        let mut arr_lock = arr.lock().unwrap();
                                        for arg in evaluated_args {
                                            if let Value::Array(ref inner) = arg {
                                                for item in inner.lock().unwrap().iter() {
                                                    arr_lock.push(item.clone());
                                                }
                                            } else {
                                                arr_lock.push(arg);
                                            }
                                        }
                                    }
                                    return Ok(Value::Object(inst.clone()));
                                }
                                if member == "response" {
                                    let mut inst_lock = inst.lock().unwrap();
                                    if evaluated_args.len() == 1 {
                                        inst_lock.fields.insert(
                                            "responseStatusCode".to_string(),
                                            Value::Int(200),
                                        );
                                        let schema_name = match &evaluated_args[0] {
                                            Value::String(s) => s.clone(),
                                            Value::Object(o) => {
                                                o.lock().unwrap().class_name.clone()
                                            }
                                            other => other.to_string(),
                                        };
                                        inst_lock.fields.insert(
                                            "responseSchemaName".to_string(),
                                            Value::String(schema_name.clone()),
                                        );
                                        drop(inst_lock);
                                        let schema_json = self.generate_class_schema(&schema_name);
                                        inst.lock().unwrap().fields.insert(
                                            "responseSchemaJson".to_string(),
                                            Value::String(schema_json),
                                        );
                                    } else if evaluated_args.len() == 2 {
                                        let code = match &evaluated_args[0] {
                                            Value::Int(n) => *n,
                                            _ => 200,
                                        };
                                        inst_lock.fields.insert(
                                            "responseStatusCode".to_string(),
                                            Value::Int(code),
                                        );
                                        let desc = evaluated_args[1].to_string();
                                        inst_lock.fields.insert(
                                            "responseDescription".to_string(),
                                            Value::String(desc),
                                        );
                                    } else if evaluated_args.len() >= 3 {
                                        let code = match &evaluated_args[0] {
                                            Value::Int(n) => *n,
                                            _ => 200,
                                        };
                                        inst_lock.fields.insert(
                                            "responseStatusCode".to_string(),
                                            Value::Int(code),
                                        );
                                        let schema_name = match &evaluated_args[1] {
                                            Value::String(s) => s.clone(),
                                            Value::Object(o) => {
                                                o.lock().unwrap().class_name.clone()
                                            }
                                            other => other.to_string(),
                                        };
                                        inst_lock.fields.insert(
                                            "responseSchemaName".to_string(),
                                            Value::String(schema_name.clone()),
                                        );
                                        let desc = evaluated_args[2].to_string();
                                        inst_lock.fields.insert(
                                            "responseDescription".to_string(),
                                            Value::String(desc),
                                        );
                                        drop(inst_lock);
                                        let schema_json = self.generate_class_schema(&schema_name);
                                        inst.lock().unwrap().fields.insert(
                                            "responseSchemaJson".to_string(),
                                            Value::String(schema_json),
                                        );
                                    }
                                    return Ok(Value::Object(inst.clone()));
                                }
                                if member == "request" || member == "body" {
                                    if let Some(target) = evaluated_args.first() {
                                        let schema_name = match target {
                                            Value::String(s) => s.clone(),
                                            Value::Object(o) => {
                                                o.lock().unwrap().class_name.clone()
                                            }
                                            other => other.to_string(),
                                        };
                                        inst.lock().unwrap().fields.insert(
                                            "requestSchemaName".to_string(),
                                            Value::String(schema_name.clone()),
                                        );
                                        let schema_json = self.generate_class_schema(&schema_name);
                                        inst.lock().unwrap().fields.insert(
                                            "requestSchemaJson".to_string(),
                                            Value::String(schema_json),
                                        );
                                    }
                                    return Ok(Value::Object(inst.clone()));
                                }
                                if member == "tag" {
                                    if let Some(val) = evaluated_args.first() {
                                        inst.lock().unwrap().fields.insert(
                                            "routeTag".to_string(),
                                            Value::String(val.to_string()),
                                        );
                                    }
                                    return Ok(Value::Object(inst.clone()));
                                }
                                if member == "summary" {
                                    if let Some(val) = evaluated_args.first() {
                                        inst.lock().unwrap().fields.insert(
                                            "routeSummary".to_string(),
                                            Value::String(val.to_string()),
                                        );
                                    }
                                    return Ok(Value::Object(inst.clone()));
                                }
                                if member == "description" {
                                    if let Some(val) = evaluated_args.first() {
                                        inst.lock().unwrap().fields.insert(
                                            "routeDescription".to_string(),
                                            Value::String(val.to_string()),
                                        );
                                    }
                                    return Ok(Value::Object(inst.clone()));
                                }
                            }

                            if let Some(cls) = self.classes.get(&cls_name).cloned() {
                                for m in &cls.members {
                                    if let ClassMember::Method(method) = m {
                                        if method.func.name == *member {
                                            // Set current instance for 'this'
                                            let prev_instance = self.current_instance.take();
                                            self.current_instance = Some(inst.clone());

                                            let res =
                                                self.call_function(&method.func, evaluated_args);

                                            self.current_instance = prev_instance;

                                            return match res {
                                                Ok(val) => Ok(val),
                                                Err(ControlFlow::Return(val)) => Ok(val),
                                                Err(ControlFlow::Error(err)) => Err(err),
                                            };
                                        }
                                    }
                                }
                                if let Some(val) = inst.lock().unwrap().fields.get(member) {
                                    if matches!(val, Value::Lambda { .. }) {
                                        let val_clone = val.clone();
                                        return self.invoke_lambda(
                                            &val_clone,
                                            evaluated_args,
                                            *span,
                                        );
                                    }
                                }
                                return Err(RuntimeError::General {
                                    message: format!(
                                        "Method '{member}' not found on class '{cls_name}'"
                                    ),
                                    span: *span,
                                });
                            }
                        }
                        Err(RuntimeError::General {
                            message: format!("Cannot invoke method '{member}' on non-object"),
                            span: *span,
                        })
                    }
                    _ => {
                        let callee_val = self.eval_expr(callee)?;
                        if matches!(callee_val, Value::Lambda { .. }) {
                            return self.invoke_lambda(&callee_val, evaluated_args, *span);
                        }
                        Err(RuntimeError::General {
                            message: format!("Cannot call non-callable value '{callee_val}'"),
                            span: *span,
                        })
                    }
                }
            }
            Expr::MemberAccess {
                object,
                member,
                span,
            } => {
                let obj_val = self.eval_expr(object)?;
                if member == "length" || member == "len" || member == "size" {
                    match &obj_val {
                        Value::Array(arr) => {
                            return Ok(Value::Int(arr.lock().unwrap().len() as i64))
                        }
                        Value::String(s) => return Ok(Value::Int(s.chars().count() as i64)),
                        Value::Map(m) => return Ok(Value::Int(m.lock().unwrap().len() as i64)),
                        Value::Channel(ch) => return Ok(Value::Int(ch.state.len() as i64)),
                        _ => {}
                    }
                }
                if let Value::Object(inst) = obj_val {
                    if let Some(val) = inst.lock().unwrap().fields.get(member) {
                        return Ok(val.clone());
                    }
                    Err(RuntimeError::General {
                        message: format!(
                            "Field '{}' not found on instance of '{}'",
                            member,
                            inst.lock().unwrap().class_name
                        ),
                        span: *span,
                    })
                } else {
                    Err(RuntimeError::General {
                        message: format!("Cannot read property '{member}' on non-object"),
                        span: *span,
                    })
                }
            }
            Expr::New {
                class_name,
                args,
                span,
                ..
            } => {
                self.profiler.record_alloc(class_name);
                let mut evaluated_args = Vec::new();
                for arg in args {
                    evaluated_args.push(self.eval_expr(arg)?);
                }

                if class_name == "Map" {
                    return Ok(Value::Map(Arc::new(Mutex::new(HashMap::new()))));
                }

                if class_name == "Channel" {
                    let capacity = match evaluated_args.first() {
                        Some(Value::Int(n)) if *n > 0 => usize::try_from(*n)
                            .ok()
                            .filter(|n| *n <= 65_536)
                            .ok_or_else(|| RuntimeError::General {
                                message: "Channel capacity must be between 1 and 65536".to_string(),
                                span: *span,
                            })?,
                        Some(Value::Int(_)) => {
                            return Err(RuntimeError::General {
                                message: "Channel capacity must be between 1 and 65536".to_string(),
                                span: *span,
                            });
                        }
                        Some(_) => {
                            return Err(RuntimeError::General {
                                message: "Channel capacity must be an integer".to_string(),
                                span: *span,
                            });
                        }
                        None => crate::value::ChannelHandle::DEFAULT_CAPACITY,
                    };
                    return Ok(Value::Channel(crate::value::ChannelHandle::new(capacity)));
                }

                if class_name == "ThreadPool" {
                    let workers = match evaluated_args.first() {
                        Some(Value::Int(i)) if *i > 0 => usize::try_from(*i)
                            .ok()
                            .filter(|workers| *workers <= 64)
                            .ok_or_else(|| RuntimeError::General {
                                message: "ThreadPool worker count must be between 1 and 64"
                                    .to_string(),
                                span: *span,
                            })?,
                        Some(Value::Int(_)) => {
                            return Err(RuntimeError::General {
                                message: "ThreadPool worker count must be between 1 and 64"
                                    .to_string(),
                                span: *span,
                            });
                        }
                        Some(_) => {
                            return Err(RuntimeError::General {
                                message: "ThreadPool worker count must be an integer".to_string(),
                                span: *span,
                            });
                        }
                        _ => 4,
                    };
                    let pool = crate::value::ThreadPoolHandle::new(workers).map_err(|message| {
                        RuntimeError::General {
                            message,
                            span: *span,
                        }
                    })?;
                    return Ok(Value::ThreadPool(pool));
                }

                if class_name == "Arena" {
                    let cap = match evaluated_args.first() {
                        Some(Value::Int(i)) if *i > 0 => {
                            usize::try_from(*i).map_err(|_| RuntimeError::General {
                                message: "Arena capacity is out of range".to_string(),
                                span: *span,
                            })?
                        }
                        Some(Value::Int(_)) => {
                            return Err(RuntimeError::General {
                                message: "Arena capacity must be positive".to_string(),
                                span: *span,
                            });
                        }
                        Some(_) => {
                            return Err(RuntimeError::General {
                                message: "Arena capacity must be an integer".to_string(),
                                span: *span,
                            });
                        }
                        _ => 65536,
                    };
                    return Ok(Value::Arena(crate::value::ArenaHandle::new(cap)));
                }

                // Built-in class File instantiation
                if class_name == "File" && !self.classes.contains_key("File") {
                    let path_val = evaluated_args
                        .first()
                        .cloned()
                        .unwrap_or_else(|| Value::String(String::new()));
                    let mut fields = HashMap::new();
                    fields.insert("path".to_string(), path_val);
                    let instance = Arc::new(Mutex::new(Instance {
                        class_name: "File".to_string(),
                        fields,
                    }));
                    return Ok(Value::Object(instance));
                }

                if let Some(cls) = self.classes.get(class_name).cloned() {
                    let instance = Arc::new(Mutex::new(Instance {
                        class_name: class_name.clone(),
                        fields: HashMap::new(),
                    }));

                    // Initialize fields with default values or initializers
                    for m in &cls.members {
                        if let ClassMember::Field(f) = m {
                            let init_val = if let Some(init) = &f.init {
                                self.eval_expr(init)?
                            } else {
                                match f.ty.name.as_str() {
                                    "int" => Value::Int(0),
                                    "float" => Value::Float(0.0),
                                    "bool" => Value::Bool(false),
                                    "string" => Value::String(String::new()),
                                    _ => Value::Void,
                                }
                            };
                            instance
                                .lock()
                                .unwrap()
                                .fields
                                .insert(f.name.clone(), init_val);
                        }
                    }

                    // Run constructor if present
                    for m in &cls.members {
                        if let ClassMember::Constructor(ctor) = m {
                            let prev_inst = self.current_instance.take();
                            self.current_instance = Some(instance.clone());

                            self.enter_scope();
                            for (p, a) in ctor.params.iter().zip(evaluated_args.clone()) {
                                self.define_variable(&p.name, a);
                            }

                            let res = self.execute_block(&ctor.body);
                            self.exit_scope();
                            self.current_instance = prev_inst;

                            if let Err(ControlFlow::Error(err)) = res {
                                return Err(err);
                            }
                            break;
                        }
                    }

                    Ok(Value::Object(instance))
                } else {
                    Err(RuntimeError::General {
                        message: format!("Cannot instantiate undefined class '{class_name}'"),
                        span: *span,
                    })
                }
            }
            Expr::ArrayLit { elements, .. } => {
                let mut evaluated = Vec::new();
                for el in elements {
                    evaluated.push(self.eval_expr(el)?);
                }
                Ok(Value::Array(Arc::new(Mutex::new(evaluated))))
            }
            Expr::Index { array, index, span } => {
                let arr_val = self.eval_expr(array)?;
                let idx_val = self.eval_expr(index)?;
                match (arr_val, idx_val) {
                    (Value::Array(arr), Value::Int(i)) => {
                        let borrowed = arr.lock().unwrap();
                        if i < 0 || (i as usize) >= borrowed.len() {
                            return Err(RuntimeError::General {
                                message: format!(
                                    "Array index out of bounds: index {} for length {}",
                                    i,
                                    borrowed.len()
                                ),
                                span: *span,
                            });
                        }
                        Ok(borrowed[i as usize].clone())
                    }
                    (Value::String(s), Value::Int(i)) => {
                        let chars: Vec<char> = s.chars().collect();
                        if i < 0 || (i as usize) >= chars.len() {
                            return Err(RuntimeError::General {
                                message: format!(
                                    "String index out of bounds: index {} for length {}",
                                    i,
                                    chars.len()
                                ),
                                span: *span,
                            });
                        }
                        Ok(Value::String(chars[i as usize].to_string()))
                    }
                    (Value::Map(map), idx) => {
                        let key = match idx {
                            Value::String(s) => s,
                            other => other.to_string(),
                        };
                        Ok(map
                            .lock()
                            .unwrap()
                            .get(&key)
                            .cloned()
                            .unwrap_or(Value::Void))
                    }
                    _ => Err(RuntimeError::General {
                        message: "Invalid index operation".to_string(),
                        span: *span,
                    }),
                }
            }
            Expr::Lambda {
                params,
                body_expr,
                body_block,
                span: _,
            } => {
                let param_names = params.iter().map(|p| p.name.clone()).collect();
                let mut captured_scopes = self.scopes.clone();
                if let Some(ref inst) = self.current_instance {
                    let mut this_scope = HashMap::new();
                    this_scope.insert("this".to_string(), Value::Object(inst.clone()));
                    captured_scopes.push(this_scope);
                }
                Ok(Value::Lambda {
                    params: param_names,
                    body_expr: body_expr.clone(),
                    body_block: body_block.clone(),
                    captured_scopes,
                })
            }
            Expr::Await { expr, span } => {
                let val = self.eval_expr(expr)?;
                match val {
                    Value::Task(ref t) => {
                        let res = t.await_result().map_err(|msg| RuntimeError::General {
                            message: msg,
                            span: *span,
                        })?;
                        Ok(res)
                    }
                    other => Ok(other),
                }
            }
            Expr::Unary { op, expr, span } => {
                let val = self.eval_expr(expr)?;
                match op {
                    UnaryOp::Neg => match val {
                        Value::Int(i) => Ok(Value::Int(i.wrapping_neg())),
                        Value::Float(f) => Ok(Value::Float(-f)),
                        other => Err(RuntimeError::General {
                            message: format!("Unary '-' requires numeric value, got {other:?}"),
                            span: *span,
                        }),
                    },
                    UnaryOp::BitNot => match val {
                        Value::Int(i) => Ok(Value::Int(!i)),
                        other => Err(RuntimeError::General {
                            message: format!("Bitwise '~' requires integer value, got {other:?}"),
                            span: *span,
                        }),
                    },
                }
            }
        }
    }

    /// Evaluates an interactive REPL line, persisting variables and declarations.
    pub fn eval_line(&mut self, line: &str) -> Result<Option<Value>, RuntimeError> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }

        // 1. Try parsing as top-level program items (classes, interfaces, functions, namespaces)
        if let Ok(program) = syntra_syntax::parse(trimmed) {
            if !program.items.is_empty() {
                for item in &program.items {
                    self.register_item(item);
                }
                return Ok(None);
            }
        }

        // 2. Try parsing as statements/expressions inside a synthetic function
        let wrapped = if trimmed.ends_with('}') {
            format!("func __repl_main(): void {{\n{trimmed}\n}}")
        } else {
            format!(
                "func __repl_main(): void {{\n{};\n}}",
                trimmed.trim_end_matches(';')
            )
        };

        let program = syntra_syntax::parse(&wrapped).map_err(|diags| {
            let msg = diags
                .first()
                .map(|d| d.message.clone())
                .unwrap_or_else(|| "Syntax error".to_string());
            RuntimeError::General {
                message: msg,
                span: Span::default(),
            }
        })?;

        if let Some(Item::Function(f)) = program.items.first() {
            let stmts = &f.body.statements;
            let len = stmts.len();
            for (idx, stmt) in stmts.iter().enumerate() {
                let is_last = idx + 1 == len;
                if is_last {
                    if let Stmt::Expr { expr, .. } = stmt {
                        let val = self.eval_expr(expr)?;
                        return Ok(Some(val));
                    }
                }
                match self.execute_statement(stmt) {
                    Ok(()) => {}
                    Err(ControlFlow::Return(v)) => return Ok(Some(v)),
                    Err(ControlFlow::Error(e)) => return Err(e),
                }
            }
        }

        Ok(None)
    }
}

const MAX_JSON_BYTES: usize = 16 * 1024 * 1024;
const MAX_JSON_DEPTH: usize = 128;
const MAX_JSON_VALUES: usize = 262_144;

fn append_json(out: &mut String, text: &str) -> Result<(), String> {
    let new_len = out
        .len()
        .checked_add(text.len())
        .ok_or_else(|| "serialized JSON size overflow".to_string())?;
    if new_len > MAX_JSON_BYTES {
        return Err(format!("serialized JSON exceeds {MAX_JSON_BYTES} bytes"));
    }
    out.try_reserve(text.len())
        .map_err(|_| "could not allocate serialized JSON".to_string())?;
    out.push_str(text);
    Ok(())
}

fn append_json_char(out: &mut String, ch: char) -> Result<(), String> {
    let new_len = out
        .len()
        .checked_add(ch.len_utf8())
        .ok_or_else(|| "serialized JSON size overflow".to_string())?;
    if new_len > MAX_JSON_BYTES {
        return Err(format!("serialized JSON exceeds {MAX_JSON_BYTES} bytes"));
    }
    out.try_reserve(ch.len_utf8())
        .map_err(|_| "could not allocate serialized JSON".to_string())?;
    out.push(ch);
    Ok(())
}

fn append_json_string(out: &mut String, value: &str) -> Result<(), String> {
    append_json(out, "\"")?;
    for ch in value.chars() {
        match ch {
            '"' => append_json(out, "\\\"")?,
            '\\' => append_json(out, "\\\\")?,
            '\u{0008}' => append_json(out, "\\b")?,
            '\u{000C}' => append_json(out, "\\f")?,
            '\n' => append_json(out, "\\n")?,
            '\r' => append_json(out, "\\r")?,
            '\t' => append_json(out, "\\t")?,
            ch if ch <= '\u{001F}' => {
                append_json(out, &format!("\\u{:04x}", ch as u32))?;
            }
            ch => append_json_char(out, ch)?,
        }
    }
    append_json(out, "\"")
}

fn write_json_value(val: &Value, out: &mut String, depth: usize) -> Result<(), String> {
    if depth > MAX_JSON_DEPTH {
        return Err(format!("JSON nesting exceeds {MAX_JSON_DEPTH} levels"));
    }
    match val {
        Value::Int(i) => append_json(out, &i.to_string()),
        Value::Float(f) => {
            if !f.is_finite() {
                return Err("JSON cannot represent a non-finite number".to_string());
            }
            append_json(out, &f.to_string())
        }
        Value::Bool(b) => append_json(out, if *b { "true" } else { "false" }),
        Value::String(s) => append_json_string(out, s),
        Value::Array(arr) => {
            let guard = arr.lock().unwrap();
            if guard.len() > MAX_JSON_VALUES {
                return Err(format!("JSON array exceeds {MAX_JSON_VALUES} values"));
            }
            let mut values = Vec::new();
            values
                .try_reserve(guard.len())
                .map_err(|_| "could not allocate JSON array snapshot".to_string())?;
            values.extend(guard.iter().cloned());
            drop(guard);
            append_json(out, "[")?;
            for (index, value) in values.iter().enumerate() {
                if index > 0 {
                    append_json(out, ",")?;
                }
                write_json_value(value, out, depth + 1)?;
            }
            append_json(out, "]")
        }
        Value::Map(map) => {
            let guard = map.lock().unwrap();
            if guard.len() > MAX_JSON_VALUES {
                return Err(format!("JSON object exceeds {MAX_JSON_VALUES} fields"));
            }
            let mut entries = Vec::new();
            entries
                .try_reserve(guard.len())
                .map_err(|_| "could not allocate JSON object snapshot".to_string())?;
            entries.extend(
                guard
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone())),
            );
            drop(guard);
            entries.sort_by(|(a, _), (b, _)| a.cmp(b));
            append_json(out, "{")?;
            for (index, (key, value)) in entries.iter().enumerate() {
                if index > 0 {
                    append_json(out, ",")?;
                }
                append_json_string(out, key)?;
                append_json(out, ":")?;
                write_json_value(value, out, depth + 1)?;
            }
            append_json(out, "}")
        }
        Value::Object(object) => {
            let guard = object.lock().unwrap();
            if guard.fields.len() > MAX_JSON_VALUES {
                return Err(format!("JSON object exceeds {MAX_JSON_VALUES} fields"));
            }
            let mut entries = Vec::new();
            entries
                .try_reserve(guard.fields.len())
                .map_err(|_| "could not allocate JSON object snapshot".to_string())?;
            entries.extend(
                guard
                    .fields
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone())),
            );
            drop(guard);
            entries.sort_by(|(a, _), (b, _)| a.cmp(b));
            append_json(out, "{")?;
            for (index, (key, value)) in entries.iter().enumerate() {
                if index > 0 {
                    append_json(out, ",")?;
                }
                append_json_string(out, key)?;
                append_json(out, ":")?;
                write_json_value(value, out, depth + 1)?;
            }
            append_json(out, "}")
        }
        Value::Task(task) => append_json_string(out, &format!("<Task #{}>", task.id)),
        Value::Channel(channel) => append_json_string(out, &format!("<Channel #{}>", channel.id)),
        Value::ThreadPool(pool) => append_json_string(out, &format!("<ThreadPool #{}>", pool.id)),
        Value::TcpListener(listener) => {
            append_json_string(out, &format!("<TcpListener port={}>", listener.port))
        }
        Value::TcpStream(stream) => append_json_string(out, &format!("<TcpStream #{}>", stream.id)),
        Value::Arena(arena) => append_json_string(out, &format!("<Arena #{}>", arena.id)),
        Value::Lambda { .. } => append_json_string(out, "<lambda>"),
        Value::Void => append_json(out, "null"),
    }
}

pub fn json_stringify(val: &Value) -> Result<String, String> {
    let mut out = String::new();
    write_json_value(val, &mut out, 0)?;
    Ok(out)
}

struct JsonParser<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
    remaining_values: usize,
}

impl<'a> JsonParser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            chars: input.chars().peekable(),
            remaining_values: MAX_JSON_VALUES,
        }
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.chars.peek().copied(), Some(' ' | '\t' | '\n' | '\r')) {
            self.chars.next();
        }
    }

    fn parse_document(&mut self) -> Result<Value, String> {
        let value = self.parse_value(0)?;
        self.skip_whitespace();
        if self.chars.next().is_some() {
            return Err("trailing content after the JSON value".to_string());
        }
        Ok(value)
    }

    fn parse_value(&mut self, depth: usize) -> Result<Value, String> {
        if depth > MAX_JSON_DEPTH {
            return Err(format!("JSON nesting exceeds {MAX_JSON_DEPTH} levels"));
        }
        if self.remaining_values == 0 {
            return Err(format!("JSON contains more than {MAX_JSON_VALUES} values"));
        }
        self.remaining_values -= 1;
        self.skip_whitespace();
        match self.chars.peek().copied() {
            Some('{') => self.parse_object(depth),
            Some('[') => self.parse_array(depth),
            Some('"') => self.parse_string().map(Value::String),
            Some('t') => {
                self.parse_literal("true")?;
                Ok(Value::Bool(true))
            }
            Some('f') => {
                self.parse_literal("false")?;
                Ok(Value::Bool(false))
            }
            Some('n') => {
                self.parse_literal("null")?;
                Ok(Value::Void)
            }
            Some('-' | '0'..='9') => self.parse_number(),
            _ => Err("expected a JSON value".to_string()),
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<Value, String> {
        self.chars.next();
        let mut map = HashMap::new();
        self.skip_whitespace();
        if self.chars.peek() == Some(&'}') {
            self.chars.next();
            return Ok(Value::Map(Arc::new(Mutex::new(map))));
        }
        loop {
            self.skip_whitespace();
            if self.chars.peek() != Some(&'"') {
                return Err("object keys must be JSON strings".to_string());
            }
            let key = self.parse_string()?;
            self.skip_whitespace();
            if self.chars.next() != Some(':') {
                return Err("expected ':' after object key".to_string());
            }
            let value = self.parse_value(depth + 1)?;
            map.try_reserve(1)
                .map_err(|_| "could not allocate JSON object".to_string())?;
            if map.insert(key, value).is_some() {
                return Err("duplicate object key".to_string());
            }
            self.skip_whitespace();
            match self.chars.next() {
                Some(',') => {
                    self.skip_whitespace();
                    if self.chars.peek() == Some(&'}') {
                        return Err("trailing comma in object".to_string());
                    }
                }
                Some('}') => break,
                _ => return Err("expected ',' or '}' after object value".to_string()),
            }
        }
        Ok(Value::Map(Arc::new(Mutex::new(map))))
    }

    fn parse_array(&mut self, depth: usize) -> Result<Value, String> {
        self.chars.next();
        let mut values = Vec::new();
        self.skip_whitespace();
        if self.chars.peek() == Some(&']') {
            self.chars.next();
            return Ok(Value::Array(Arc::new(Mutex::new(values))));
        }
        loop {
            values
                .try_reserve(1)
                .map_err(|_| "could not allocate JSON array".to_string())?;
            values.push(self.parse_value(depth + 1)?);
            self.skip_whitespace();
            match self.chars.next() {
                Some(',') => {
                    self.skip_whitespace();
                    if self.chars.peek() == Some(&']') {
                        return Err("trailing comma in array".to_string());
                    }
                }
                Some(']') => break,
                _ => return Err("expected ',' or ']' after array value".to_string()),
            }
        }
        Ok(Value::Array(Arc::new(Mutex::new(values))))
    }

    fn parse_string(&mut self) -> Result<String, String> {
        if self.chars.next() != Some('"') {
            return Err("expected string".to_string());
        }
        let mut value = String::new();
        loop {
            let Some(ch) = self.chars.next() else {
                return Err("unterminated string".to_string());
            };
            match ch {
                '"' => return Ok(value),
                '\\' => {
                    let Some(escape) = self.chars.next() else {
                        return Err("incomplete string escape".to_string());
                    };
                    match escape {
                        '"' => Self::push_string_char(&mut value, '"')?,
                        '\\' => Self::push_string_char(&mut value, '\\')?,
                        '/' => Self::push_string_char(&mut value, '/')?,
                        'b' => Self::push_string_char(&mut value, '\u{0008}')?,
                        'f' => Self::push_string_char(&mut value, '\u{000C}')?,
                        'n' => Self::push_string_char(&mut value, '\n')?,
                        'r' => Self::push_string_char(&mut value, '\r')?,
                        't' => Self::push_string_char(&mut value, '\t')?,
                        'u' => {
                            let first = self.parse_hex_quad()?;
                            let scalar = if (0xD800..=0xDBFF).contains(&first) {
                                if self.chars.next() != Some('\\') || self.chars.next() != Some('u')
                                {
                                    return Err(
                                        "high surrogate is missing its low surrogate".to_string()
                                    );
                                }
                                let second = self.parse_hex_quad()?;
                                if !(0xDC00..=0xDFFF).contains(&second) {
                                    return Err("invalid low surrogate".to_string());
                                }
                                0x10000
                                    + (((u32::from(first) - 0xD800) << 10)
                                        | (u32::from(second) - 0xDC00))
                            } else if (0xDC00..=0xDFFF).contains(&first) {
                                return Err("unpaired low surrogate".to_string());
                            } else {
                                u32::from(first)
                            };
                            let ch = char::from_u32(scalar)
                                .ok_or_else(|| "invalid Unicode scalar in escape".to_string())?;
                            Self::push_string_char(&mut value, ch)?;
                        }
                        _ => return Err("invalid string escape".to_string()),
                    }
                }
                ch if ch <= '\u{001F}' => {
                    return Err("unescaped control character in string".to_string());
                }
                ch => Self::push_string_char(&mut value, ch)?,
            }
        }
    }

    fn push_string_char(value: &mut String, ch: char) -> Result<(), String> {
        value
            .try_reserve(ch.len_utf8())
            .map_err(|_| "could not allocate JSON string".to_string())?;
        value.push(ch);
        Ok(())
    }

    fn parse_hex_quad(&mut self) -> Result<u16, String> {
        let mut value = 0u16;
        for _ in 0..4 {
            let Some(ch) = self.chars.next() else {
                return Err("incomplete Unicode escape".to_string());
            };
            let digit = ch
                .to_digit(16)
                .ok_or_else(|| "invalid hexadecimal digit in Unicode escape".to_string())?;
            value = (value << 4) | digit as u16;
        }
        Ok(value)
    }

    fn parse_literal(&mut self, literal: &str) -> Result<(), String> {
        for expected in literal.chars() {
            if self.chars.next() != Some(expected) {
                return Err(format!("invalid JSON literal; expected '{literal}'"));
            }
        }
        Ok(())
    }

    fn parse_number(&mut self) -> Result<Value, String> {
        let mut number = String::new();
        let mut is_float = false;
        if self.chars.peek() == Some(&'-') {
            Self::push_number_char(&mut number, '-')?;
            self.chars.next();
        }
        match self.chars.next() {
            Some('0') => {
                Self::push_number_char(&mut number, '0')?;
                if matches!(self.chars.peek().copied(), Some('0'..='9')) {
                    return Err("leading zero in JSON number".to_string());
                }
            }
            Some(ch @ '1'..='9') => {
                Self::push_number_char(&mut number, ch)?;
                while matches!(self.chars.peek().copied(), Some('0'..='9')) {
                    Self::push_number_char(&mut number, self.chars.next().unwrap())?;
                }
            }
            _ => return Err("invalid JSON number".to_string()),
        }
        if self.chars.peek() == Some(&'.') {
            is_float = true;
            Self::push_number_char(&mut number, '.')?;
            self.chars.next();
            if !matches!(self.chars.peek().copied(), Some('0'..='9')) {
                return Err("fraction requires at least one digit".to_string());
            }
            while matches!(self.chars.peek().copied(), Some('0'..='9')) {
                Self::push_number_char(&mut number, self.chars.next().unwrap())?;
            }
        }
        if matches!(self.chars.peek().copied(), Some('e' | 'E')) {
            is_float = true;
            Self::push_number_char(&mut number, self.chars.next().unwrap())?;
            if matches!(self.chars.peek().copied(), Some('+' | '-')) {
                Self::push_number_char(&mut number, self.chars.next().unwrap())?;
            }
            if !matches!(self.chars.peek().copied(), Some('0'..='9')) {
                return Err("exponent requires at least one digit".to_string());
            }
            while matches!(self.chars.peek().copied(), Some('0'..='9')) {
                Self::push_number_char(&mut number, self.chars.next().unwrap())?;
            }
        }
        if is_float {
            let value = number
                .parse::<f64>()
                .map_err(|_| "JSON number is out of range".to_string())?;
            if !value.is_finite() {
                return Err("JSON number is outside the finite float range".to_string());
            }
            Ok(Value::Float(value))
        } else {
            number
                .parse::<i64>()
                .map(Value::Int)
                .map_err(|_| "JSON integer is outside the supported 64-bit range".to_string())
        }
    }

    fn push_number_char(number: &mut String, ch: char) -> Result<(), String> {
        if number.len() >= 128 {
            return Err("JSON number token exceeds 128 bytes".to_string());
        }
        number
            .try_reserve(1)
            .map_err(|_| "could not allocate JSON number".to_string())?;
        number.push(ch);
        Ok(())
    }
}

pub fn parse_json_value(input: &str) -> Result<Value, String> {
    if input.len() > MAX_JSON_BYTES {
        return Err(format!("JSON input exceeds {MAX_JSON_BYTES} bytes"));
    }
    JsonParser::new(input).parse_document()
}
