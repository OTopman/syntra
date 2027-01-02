use crate::value::{lock_unpoison, Instance, ScopeMap, TaskError, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;
use syntra_diagnostics::{
    format_stack_frames, format_unhandled_error, resolve_span, CauseTraceInfo, SourceFileEntry,
    Span, TraceFrameInfo,
};
use syntra_syntax::ast::*;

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

fn snapshot_scopes(scopes: &[ScopeMap]) -> Vec<HashMap<String, Value>> {
    scopes
        .iter()
        .map(|scope| lock_unpoison(scope).clone())
        .collect()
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
                let b = arr
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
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
                let b = arr
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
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

#[derive(Debug, Clone)]
pub struct ThrownError {
    pub class_name: String,
    pub message: String,
    pub code: String,
    pub obj: Value,
    pub frames: Vec<TraceFrameInfo>,
    pub causes: Vec<CauseTraceInfo>,
    pub span: Span,
}

#[derive(Debug)]
pub enum RuntimeError {
    General { message: String, span: Span },
    Thrown(Box<ThrownError>),
}

impl RuntimeError {
    pub fn format_with_sources(&self, files: &[SourceFileEntry]) -> String {
        match self {
            RuntimeError::Thrown(t) => format_unhandled_error(
                &t.class_name,
                &t.code,
                &t.message,
                &t.frames,
                files,
                Some(t.span),
                &t.causes,
            ),
            RuntimeError::General { message, span } => {
                let cls = classify_builtin_error_class(message);
                let frames = resolve_span(files, *span)
                    .map(|loc| {
                        vec![TraceFrameInfo {
                            function: "<runtime>".to_string(),
                            file: loc.file.to_string(),
                            line: loc.line,
                            column: loc.column,
                        }]
                    })
                    .unwrap_or_default();
                format_unhandled_error(cls, "", message, &frames, files, Some(*span), &[])
            }
        }
    }

    pub fn message_text(&self) -> &str {
        match self {
            RuntimeError::General { message, .. } => message,
            RuntimeError::Thrown(t) => &t.message,
        }
    }
}

impl std::fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RuntimeError::Thrown(t) => {
                write!(
                    f,
                    "{}",
                    format_unhandled_error(
                        &t.class_name,
                        &t.code,
                        &t.message,
                        &t.frames,
                        &[],
                        None,
                        &t.causes,
                    )
                )
            }
            RuntimeError::General { message, span } => {
                write!(f, "Runtime error at span {span:?}: {message}")
            }
        }
    }
}

impl std::error::Error for RuntimeError {}

fn classify_builtin_error_class(message: &str) -> &'static str {
    let lower = message.to_ascii_lowercase();
    if lower.contains("division by zero") || lower.contains("modulo by zero") {
        "DivisionByZeroError"
    } else if lower.contains("out of bounds")
        || lower.contains("outside the valid range")
        || lower.contains("out of range")
    {
        "IndexOutOfBoundsError"
    } else if lower.contains("null") {
        "NullReferenceError"
    } else if lower.contains("timeout") || lower.contains("timed out") {
        "TimeoutError"
    } else if lower.contains("sqlite")
        || lower.contains("postgres")
        || lower.contains("mysql")
        || lower.contains("database")
        || lower.contains("sql ")
    {
        "DatabaseError"
    } else if lower.contains("tcp")
        || lower.contains("tls")
        || lower.contains("http")
        || lower.contains("websocket")
        || lower.contains("smtp")
        || lower.contains("socket")
        || lower.contains("connect")
        || lower.contains("iopoller")
        || lower.contains("kqueue")
        || lower.contains("epoll")
        || lower.contains("iocp")
    {
        "NetworkError"
    } else if lower.contains("json")
        || lower.contains("regex")
        || lower.contains("parse")
        || lower.contains("invalid")
    {
        "ValueError"
    } else if lower.contains("file")
        || lower.contains("dir")
        || lower.contains("no such file")
        || lower.contains("permission denied")
    {
        "IoError"
    } else {
        "Error"
    }
}

fn builtin_error_subclass_names() -> &'static [&'static str] {
    &[
        "NullReferenceError",
        "IndexOutOfBoundsError",
        "DivisionByZeroError",
        "ValueError",
        "IoError",
        "NetworkError",
        "TimeoutError",
        "DatabaseError",
    ]
}

fn format_error_object_to_string(obj: &Value) -> String {
    let mut visited = HashSet::new();
    format_error_object_chain(obj, &mut visited, 0)
}

fn extract_frames_from_error_obj(inst: &Arc<Mutex<Instance>>) -> Vec<TraceFrameInfo> {
    let guard = lock_unpoison(inst);
    let Some(Value::Array(arr)) = guard.fields.get("frames") else {
        return Vec::new();
    };
    let items = lock_unpoison(arr).clone();
    drop(guard);
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        if let Value::Object(finst) = item {
            let fg = lock_unpoison(&finst);
            let function = fg
                .fields
                .get("function")
                .map(ToString::to_string)
                .unwrap_or_default();
            let file = fg
                .fields
                .get("file")
                .map(ToString::to_string)
                .unwrap_or_default();
            let line = match fg.fields.get("line") {
                Some(Value::Int(n)) if *n > 0 => *n as usize,
                _ => 0,
            };
            let column = match fg.fields.get("column") {
                Some(Value::Int(n)) if *n > 0 => *n as usize,
                _ => 0,
            };
            out.push(TraceFrameInfo {
                function,
                file,
                line,
                column,
            });
        }
    }
    out
}

fn extract_causes_from_error_obj(root_inst: &Arc<Mutex<Instance>>) -> Vec<CauseTraceInfo> {
    let mut causes = Vec::new();
    let mut visited = HashSet::new();
    visited.insert(Arc::as_ptr(root_inst) as usize);
    let mut cur = match lock_unpoison(root_inst).fields.get("cause").cloned() {
        Some(Value::Object(c)) => Some(c),
        _ => None,
    };
    while let Some(cinst) = cur {
        if causes.len() >= 16 || !visited.insert(Arc::as_ptr(&cinst) as usize) {
            break;
        }
        let (name, code, message, next_cause) = {
            let g = lock_unpoison(&cinst);
            let name = g
                .fields
                .get("name")
                .map(ToString::to_string)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| g.class_name.clone());
            let code = g
                .fields
                .get("code")
                .map(ToString::to_string)
                .unwrap_or_default();
            let message = g
                .fields
                .get("message")
                .map(ToString::to_string)
                .unwrap_or_default();
            let next = match g.fields.get("cause").cloned() {
                Some(Value::Object(n)) => Some(n),
                _ => None,
            };
            (name, code, message, next)
        };
        let frames = extract_frames_from_error_obj(&cinst);
        causes.push(CauseTraceInfo {
            name,
            code,
            message,
            frames,
        });
        cur = next_cause;
    }
    causes
}

fn format_error_object_chain(obj: &Value, visited: &mut HashSet<usize>, depth: usize) -> String {
    let Value::Object(inst) = obj else {
        return obj.to_string();
    };
    if depth >= 16 || !visited.insert(Arc::as_ptr(inst) as usize) {
        return "[circular cause]".to_string();
    }
    let (name, code, message, stack, cause) = {
        let g = lock_unpoison(inst);
        let name = g
            .fields
            .get("name")
            .map(ToString::to_string)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| g.class_name.clone());
        let code = g
            .fields
            .get("code")
            .map(ToString::to_string)
            .unwrap_or_default();
        let message = g
            .fields
            .get("message")
            .map(ToString::to_string)
            .unwrap_or_default();
        let stack = g
            .fields
            .get("stack")
            .map(ToString::to_string)
            .unwrap_or_default();
        let cause = g.fields.get("cause").cloned();
        (name, code, message, stack, cause)
    };
    let mut out = if code.is_empty() {
        format!("{name}: {message}")
    } else {
        format!("{name} [{code}]: {message}")
    };
    if !stack.is_empty() {
        out.push('\n');
        out.push_str(&stack);
    }
    if let Some(cval @ Value::Object(_)) = cause {
        out.push_str("\n\nCaused by: ");
        out.push_str(&format_error_object_chain(&cval, visited, depth + 1));
    }
    out
}

#[derive(Clone)]
enum ExprJump {
    Return(Value),
    Break(Span),
    Continue(Span),
}

enum ControlFlow {
    Return(Value),
    Break(Span),
    Continue(Span),
    Error(RuntimeError),
}

impl ControlFlow {
    fn into_unexpected_error(self) -> RuntimeError {
        match self {
            ControlFlow::Error(err) => err,
            ControlFlow::Break(span) => RuntimeError::General {
                message: "'break' used outside of a loop".to_string(),
                span,
            },
            ControlFlow::Continue(span) => RuntimeError::General {
                message: "'continue' used outside of a loop".to_string(),
                span,
            },
            ControlFlow::Return(_) => RuntimeError::General {
                message: "Unexpected return control flow".to_string(),
                span: Span::default(),
            },
        }
    }
}

const MAX_INTERPRETER_CALL_DEPTH: usize = 64;

#[derive(Clone)]
pub struct Interpreter {
    classes: HashMap<String, ClassDecl>,
    enums: HashMap<String, EnumDecl>,
    static_fields: Arc<Mutex<HashMap<(String, String), Value>>>,
    functions: HashMap<String, FunctionDecl>,
    extern_funcs: HashMap<String, ExternFuncDecl>,
    pub(crate) scopes: Vec<ScopeMap>,
    current_instance: Option<Arc<Mutex<Instance>>>,
    current_enum_value: Option<Value>,
    current_method_class: Option<String>,
    pending_jump: Option<ExprJump>,
    args: Vec<String>,
    pub profiler: crate::profile::SharedProfileCollector,
    pub debug_state: Option<Arc<Mutex<crate::debug::DebugHookState>>>,
    pub debug_task_id: u64,
    pub is_evaluating_debug_expr: bool,
    pub sources: HashMap<String, String>,
    pub source_files: Vec<SourceFileEntry>,
    pub current_file: String,
    pub current_fn: String,
    runtime_call_stack: Vec<(String, Span)>,
    active_caught_errors: Vec<ThrownError>,
    pub sar: Option<crate::sar::SharedSarEngine>,
    allow_ffi: bool,
    disable_stdin: bool,
    call_depth: usize,
}

impl Default for Interpreter {
    fn default() -> Self {
        Self::new()
    }
}

impl Interpreter {
    pub fn new() -> Self {
        let mut interp = Self {
            classes: HashMap::new(),
            enums: HashMap::new(),
            static_fields: Arc::new(Mutex::new(HashMap::new())),
            functions: HashMap::new(),
            extern_funcs: HashMap::new(),
            scopes: vec![Arc::new(Mutex::new(HashMap::new()))],
            current_instance: None,
            current_enum_value: None,
            current_method_class: None,
            pending_jump: None,
            args: Vec::new(),
            profiler: crate::profile::SharedProfileCollector::new(),
            debug_state: None,
            debug_task_id: 1,
            is_evaluating_debug_expr: false,
            sources: HashMap::new(),
            source_files: Vec::new(),
            current_file: String::new(),
            current_fn: String::new(),
            runtime_call_stack: Vec::new(),
            active_caught_errors: Vec::new(),
            sar: None,
            allow_ffi: false,
            disable_stdin: false,
            call_depth: 0,
        };
        interp.register_builtin_error_classes();
        interp
    }

    fn register_builtin_error_classes(&mut self) {
        let sp = Span::default();
        let make_ty = |ty_name: &str, is_array: bool| TypeRef {
            name: ty_name.to_string(),
            is_array,
            array_dims: if is_array { 1 } else { 0 },
            is_nullable: false,
            postfix_mods: if is_array {
                vec![TypePostfix::Array]
            } else {
                Vec::new()
            },
            generic_args: Vec::new(),
            fn_params: None,
            fn_return: None,
            span: sp,
        };
        let make_field = |name: &str, ty_name: &str, is_array: bool| {
            ClassMember::Field(FieldDecl {
                is_public: true,
                is_static: false,
                ty: make_ty(ty_name, is_array),
                name: name.to_string(),
                init: None,
                doc: None,
                span: sp,
            })
        };
        let make_nullable_field = |name: &str, ty_name: &str| {
            ClassMember::Field(FieldDecl {
                is_public: true,
                is_static: false,
                ty: make_ty(ty_name, false).nullable(),
                name: name.to_string(),
                init: None,
                doc: None,
                span: sp,
            })
        };

        // Built-in `StackFrame` class
        let sf_ctor = ConstructorDecl {
            params: vec![
                Param {
                    ty: make_ty("string", false),
                    name: "function".to_string(),
                    span: sp,
                },
                Param {
                    ty: make_ty("string", false),
                    name: "file".to_string(),
                    span: sp,
                },
                Param {
                    ty: make_ty("int", false),
                    name: "line".to_string(),
                    span: sp,
                },
                Param {
                    ty: make_ty("int", false),
                    name: "column".to_string(),
                    span: sp,
                },
            ],
            body: Block {
                statements: vec![
                    Stmt::Assignment {
                        target: Expr::MemberAccess {
                            object: Box::new(Expr::This(sp)),
                            member: "function".to_string(),
                            span: sp,
                        },
                        value: Expr::Variable("function".to_string(), sp),
                        span: sp,
                    },
                    Stmt::Assignment {
                        target: Expr::MemberAccess {
                            object: Box::new(Expr::This(sp)),
                            member: "file".to_string(),
                            span: sp,
                        },
                        value: Expr::Variable("file".to_string(), sp),
                        span: sp,
                    },
                    Stmt::Assignment {
                        target: Expr::MemberAccess {
                            object: Box::new(Expr::This(sp)),
                            member: "line".to_string(),
                            span: sp,
                        },
                        value: Expr::Variable("line".to_string(), sp),
                        span: sp,
                    },
                    Stmt::Assignment {
                        target: Expr::MemberAccess {
                            object: Box::new(Expr::This(sp)),
                            member: "column".to_string(),
                            span: sp,
                        },
                        value: Expr::Variable("column".to_string(), sp),
                        span: sp,
                    },
                ],
                span: sp,
            },
            doc: None,
            span: sp,
        };
        self.classes.insert(
            "StackFrame".to_string(),
            ClassDecl {
                visibility: Visibility::Public,
                name: "StackFrame".to_string(),
                generic_params: Vec::new(),
                extends: None,
                implements: Vec::new(),
                members: vec![
                    make_field("function", "string", false),
                    make_field("file", "string", false),
                    make_field("line", "int", false),
                    make_field("column", "int", false),
                    ClassMember::Constructor(sf_ctor),
                ],
                doc: None,
                span: sp,
            },
        );

        // Built-in base `Error` class
        let err_ctor = ConstructorDecl {
            params: vec![Param {
                ty: make_ty("string", false),
                name: "message".to_string(),
                span: sp,
            }],
            body: Block {
                statements: vec![Stmt::Assignment {
                    target: Expr::MemberAccess {
                        object: Box::new(Expr::This(sp)),
                        member: "message".to_string(),
                        span: sp,
                    },
                    value: Expr::Variable("message".to_string(), sp),
                    span: sp,
                }],
                span: sp,
            },
            doc: None,
            span: sp,
        };
        self.classes.insert(
            "Error".to_string(),
            ClassDecl {
                visibility: Visibility::Public,
                name: "Error".to_string(),
                generic_params: Vec::new(),
                extends: None,
                implements: Vec::new(),
                members: vec![
                    make_field("name", "string", false),
                    make_field("message", "string", false),
                    make_field("code", "string", false),
                    make_field("stack", "string", false),
                    make_field("frames", "StackFrame", true),
                    make_nullable_field("cause", "Error"),
                    ClassMember::Constructor(err_ctor.clone()),
                ],
                doc: None,
                span: sp,
            },
        );

        // Built-in runtime & stdlib Error subclasses
        for sub_name in builtin_error_subclass_names() {
            self.classes.insert(
                (*sub_name).to_string(),
                ClassDecl {
                    visibility: Visibility::Public,
                    name: (*sub_name).to_string(),
                    generic_params: Vec::new(),
                    extends: Some("Error".to_string()),
                    implements: Vec::new(),
                    members: vec![ClassMember::Constructor(err_ctor.clone())],
                    doc: None,
                    span: sp,
                },
            );
        }
    }

    fn class_inherits_from(&self, child: &str, ancestor: &str) -> bool {
        let mut cur = Some(child);
        let mut depth = 0usize;
        while let Some(name) = cur {
            if name == ancestor {
                return true;
            }
            depth += 1;
            if depth > 64 {
                break;
            }
            cur = self.classes.get(name).and_then(|c| c.extends.as_deref());
        }
        false
    }

    fn update_top_frame_span(&mut self, span: Span) {
        if span.start != 0 || span.end != 0 || span.file_id != 0 {
            if let Some(top) = self.runtime_call_stack.last_mut() {
                top.1 = span;
            }
        }
    }

    fn make_trace_frame(&self, func_name: &str, span: Span) -> TraceFrameInfo {
        if let Some(loc) = resolve_span(&self.source_files, span) {
            TraceFrameInfo {
                function: func_name.to_string(),
                file: loc.file.to_string(),
                line: loc.line,
                column: loc.column,
            }
        } else {
            let file = if !self.current_file.is_empty() {
                self.current_file.clone()
            } else {
                "<input>".to_string()
            };
            let line = if span.start > 0 {
                self.offset_to_line(span.start)
            } else {
                1
            };
            TraceFrameInfo {
                function: func_name.to_string(),
                file,
                line,
                column: 1,
            }
        }
    }

    fn capture_current_frames(&self, throw_span: Span) -> Vec<TraceFrameInfo> {
        let mut frames = Vec::new();
        if self.runtime_call_stack.is_empty() {
            let fn_name = if !self.current_fn.is_empty() {
                self.current_fn.as_str()
            } else {
                "main"
            };
            frames.push(self.make_trace_frame(fn_name, throw_span));
            return frames;
        }
        for (idx, (fn_name, call_span)) in self.runtime_call_stack.iter().rev().enumerate() {
            let effective_span = if idx == 0 { throw_span } else { *call_span };
            frames.push(self.make_trace_frame(fn_name, effective_span));
            if frames.len() >= 128 {
                break;
            }
        }
        frames
    }

    fn make_stack_frame_value(frame: &TraceFrameInfo) -> Value {
        let mut fields = HashMap::new();
        fields.insert(
            "function".to_string(),
            Value::String(frame.function.clone()),
        );
        fields.insert("file".to_string(), Value::String(frame.file.clone()));
        fields.insert("line".to_string(), Value::Int(frame.line as i64));
        fields.insert("column".to_string(), Value::Int(frame.column as i64));
        Value::Object(Arc::new(Mutex::new(Instance {
            class_name: "StackFrame".to_string(),
            fields,
        })))
    }

    fn build_error_object(
        &self,
        class_name: &str,
        message: String,
        code: String,
        frames: &[TraceFrameInfo],
    ) -> Value {
        let frame_vals: Vec<Value> = frames.iter().map(Self::make_stack_frame_value).collect();
        let stack_str = format_stack_frames(frames);
        let mut fields = HashMap::new();
        fields.insert("name".to_string(), Value::String(class_name.to_string()));
        fields.insert("message".to_string(), Value::String(message));
        fields.insert("code".to_string(), Value::String(code));
        fields.insert("stack".to_string(), Value::String(stack_str));
        fields.insert(
            "frames".to_string(),
            Value::Array(Arc::new(Mutex::new(frame_vals))),
        );
        fields.insert("cause".to_string(), Value::Null);
        Value::Object(Arc::new(Mutex::new(Instance {
            class_name: class_name.to_string(),
            fields,
        })))
    }

    fn attach_stack_and_make_thrown(&self, val: Value, span: Span) -> ThrownError {
        if let Value::Object(ref inst) = val {
            let (class_name, name_field, message, code, existing_frames) = {
                let g = lock_unpoison(inst);
                let cls = g.class_name.clone();
                let nf = g
                    .fields
                    .get("name")
                    .map(ToString::to_string)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| cls.clone());
                let msg = g
                    .fields
                    .get("message")
                    .map(ToString::to_string)
                    .unwrap_or_default();
                let code = g
                    .fields
                    .get("code")
                    .map(ToString::to_string)
                    .unwrap_or_default();
                let has_frames = matches!(
                    g.fields.get("frames"),
                    Some(Value::Array(a)) if !lock_unpoison(a).is_empty()
                );
                (cls, nf, msg, code, has_frames)
            };
            let frames = if existing_frames {
                extract_frames_from_error_obj(inst)
            } else {
                let captured = self.capture_current_frames(span);
                let frame_vals: Vec<Value> =
                    captured.iter().map(Self::make_stack_frame_value).collect();
                let stack_str = format_stack_frames(&captured);
                let mut g = lock_unpoison(inst);
                if g.fields
                    .get("name")
                    .is_none_or(|v| v.to_string().is_empty())
                {
                    g.fields
                        .insert("name".to_string(), Value::String(name_field));
                }
                g.fields
                    .insert("stack".to_string(), Value::String(stack_str));
                g.fields.insert(
                    "frames".to_string(),
                    Value::Array(Arc::new(Mutex::new(frame_vals))),
                );
                captured
            };
            let causes = extract_causes_from_error_obj(inst);
            ThrownError {
                class_name,
                message,
                code,
                obj: val,
                frames,
                causes,
                span,
            }
        } else {
            let msg = val.to_string();
            let frames = self.capture_current_frames(span);
            let obj = self.build_error_object("Error", msg.clone(), String::new(), &frames);
            ThrownError {
                class_name: "Error".to_string(),
                message: msg,
                code: String::new(),
                obj,
                frames,
                causes: Vec::new(),
                span,
            }
        }
    }

    fn promote_runtime_error(&self, err: RuntimeError) -> ThrownError {
        match err {
            RuntimeError::Thrown(t) => *t,
            RuntimeError::General { message, span } => {
                let class_name = classify_builtin_error_class(&message).to_string();
                let frames = self.capture_current_frames(span);
                let obj =
                    self.build_error_object(&class_name, message.clone(), String::new(), &frames);
                ThrownError {
                    class_name,
                    message,
                    code: String::new(),
                    obj,
                    frames,
                    causes: Vec::new(),
                    span,
                }
            }
        }
    }

    fn runtime_error_to_task_error(&self, err: RuntimeError) -> TaskError {
        let t = self.promote_runtime_error(err);
        TaskError::Thrown(Box::new(crate::value::ThrownTaskError {
            class_name: t.class_name,
            message: t.message,
            code: t.code,
            obj: t.obj,
            frames: t.frames,
            causes: t.causes,
            span: t.span,
        }))
    }

    fn task_error_to_runtime_error(&self, err: TaskError, await_span: Span) -> RuntimeError {
        match err {
            TaskError::Message(message) => RuntimeError::General {
                message,
                span: await_span,
            },
            TaskError::Thrown(t) => RuntimeError::Thrown(Box::new(ThrownError {
                class_name: t.class_name,
                message: t.message,
                code: t.code,
                obj: t.obj,
                frames: t.frames,
                causes: t.causes,
                span: t.span,
            })),
        }
    }

    /// Configures whether interactive `eval_line` permits `extern "C"` FFI declarations.
    pub fn set_allow_ffi(&mut self, allow: bool) {
        self.allow_ffi = allow;
    }

    /// Disables blocking reads from process stdin (e.g. under DAP stdio transport).
    pub fn set_disable_stdin(&mut self, disable: bool) {
        self.disable_stdin = disable;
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
        sub_interp.call_depth = 0;
        sub_interp.runtime_call_stack.clear();
        sub_interp.active_caught_errors.clear();
        if let Some(ref dbg) = self.debug_state {
            let task_id = NEXT_DEBUG_TASK_ID.fetch_add(1, Ordering::Relaxed);
            sub_interp.debug_task_id = task_id;
            if let Ok(mut state) = dbg.lock() {
                if let Some(caller_task) = state.task_stacks.get_mut(&self.debug_task_id) {
                    caller_task.paused_scopes = Some(snapshot_scopes(&self.scopes));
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
        if let Some(root) = self.scopes.first() {
            lock_unpoison(root).insert(name.into(), value);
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
            let mut state = dbg
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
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
            let mut state = dbg
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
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
            let mut state = debug_state_arc
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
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

            // 1. Check if breakpoint hit (both legacy breakpoints map and lock-free live_breakpoints)
            let base_file = std::path::Path::new(&cur_file)
                .file_name()
                .and_then(|f| f.to_str())
                .unwrap_or(&cur_file);
            let matches_file = |f: &str| {
                if f == cur_file || f == base_file {
                    return true;
                }
                std::path::Path::new(f)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|fb| fb == base_file)
            };

            let hit_bp = state
                .breakpoints
                .iter()
                .any(|(f, lines)| matches_file(f) && lines.contains(&line))
                || state.live_breakpoints.read().is_ok_and(|bps| {
                    bps.iter()
                        .any(|(f, lines)| matches_file(f) && lines.contains(&line))
                });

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

        let _pause_guard = pause_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        // Record active paused task + atomic paused state + send Paused event
        let paused_flag = {
            let mut state = debug_state_arc
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.active_paused_task = Some(self.debug_task_id);
            state
                .active_thread_id
                .store(self.debug_task_id, std::sync::atomic::Ordering::Release);
            state
                .is_paused
                .store(true, std::sync::atomic::Ordering::Release);
            if let Some(task) = state.task_stacks.get_mut(&self.debug_task_id) {
                task.paused_scopes = Some(snapshot_scopes(&self.scopes));
            }
            let _ = state.event_tx.send(crate::debug::DebugEvent::Paused {
                reason: pause_reason,
                file: cur_file.clone(),
                line,
                fn_name: cur_fn.clone(),
            });
            Arc::clone(&state.is_paused)
        };
        struct PauseFlagGuard(Arc<std::sync::atomic::AtomicBool>);
        impl Drop for PauseFlagGuard {
            fn drop(&mut self) {
                self.0.store(false, std::sync::atomic::Ordering::Release);
            }
        }
        let _paused_flag_guard = PauseFlagGuard(paused_flag);

        // Wait for user/DAP commands while paused
        loop {
            let cmd = {
                let state = debug_state_arc
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                state.cmd_rx.recv().map_err(|_| {
                    ControlFlow::Error(RuntimeError::General {
                        message: "Debug connection closed".to_string(),
                        span,
                    })
                })?
            };

            match cmd {
                crate::debug::DebugCommand::Continue => {
                    let mut state = debug_state_arc
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    state.step_mode = crate::debug::StepMode::Continue;
                    state.step_target_task = None;
                    state.active_paused_task = None;
                    if let Some(task) = state.task_stacks.get_mut(&self.debug_task_id) {
                        task.paused_scopes = None;
                    }
                    break;
                }
                crate::debug::DebugCommand::StepInto => {
                    let mut state = debug_state_arc
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    state.step_mode = crate::debug::StepMode::StepInto;
                    state.step_target_task = Some(self.debug_task_id);
                    state.active_paused_task = None;
                    if let Some(task) = state.task_stacks.get_mut(&self.debug_task_id) {
                        task.paused_scopes = None;
                    }
                    break;
                }
                crate::debug::DebugCommand::StepOver => {
                    let mut state = debug_state_arc
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    state.step_mode = crate::debug::StepMode::StepOver(cur_depth);
                    state.step_target_task = Some(self.debug_task_id);
                    state.active_paused_task = None;
                    if let Some(task) = state.task_stacks.get_mut(&self.debug_task_id) {
                        task.paused_scopes = None;
                    }
                    break;
                }
                crate::debug::DebugCommand::StepOut => {
                    let mut state = debug_state_arc
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    state.step_mode = crate::debug::StepMode::StepOut(cur_depth);
                    state.step_target_task = Some(self.debug_task_id);
                    state.active_paused_task = None;
                    if let Some(task) = state.task_stacks.get_mut(&self.debug_task_id) {
                        task.paused_scopes = None;
                    }
                    break;
                }
                crate::debug::DebugCommand::SetBreakpoint { file, line } => {
                    let mut state = debug_state_arc
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    state.breakpoints.entry(file).or_default().insert(line);
                }
                crate::debug::DebugCommand::RemoveBreakpoint { file, line } => {
                    let mut state = debug_state_arc
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if let Some(lines) = state.breakpoints.get_mut(&file) {
                        lines.remove(&line);
                    }
                }
                crate::debug::DebugCommand::ClearBreakpoints { file } => {
                    let mut state = debug_state_arc
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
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
                    let state = debug_state_arc
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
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
                    let state = debug_state_arc
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let active = state.active_paused_task.unwrap_or(self.debug_task_id);
                    let _ = reply.send(active);
                }
                crate::debug::DebugCommand::GetStackTrace(reply) => {
                    let state = debug_state_arc
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let call_frames: Vec<_> = state
                        .task_stacks
                        .get(&self.debug_task_id)
                        .map(|t| t.call_stack.iter().rev().cloned().collect())
                        .unwrap_or_else(|| state.call_stack.iter().rev().cloned().collect());
                    drop(state);
                    let cur_scopes = snapshot_scopes(&self.scopes);
                    let frames = call_frames
                        .iter()
                        .enumerate()
                        .map(|(frame_id, call_frame)| crate::debug::StackFrame {
                            id: frame_id,
                            fn_name: call_frame.fn_name.clone(),
                            file: call_frame.file.clone(),
                            line: call_frame.line,
                            variables: debug_variables_for_frame(
                                &cur_scopes,
                                &call_frames,
                                frame_id,
                            )
                            .unwrap_or_default(),
                        })
                        .collect();
                    let _ = reply.send(frames);
                }
                crate::debug::DebugCommand::GetStackTraceForThread { thread_id, reply } => {
                    let state = lock_unpoison(&debug_state_arc);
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
                    let cur_scopes = snapshot_scopes(&self.scopes);
                    let scopes_ref = if thread_id == self.debug_task_id {
                        &cur_scopes
                    } else if let Some(ref snap) = task_scopes {
                        snap
                    } else {
                        &cur_scopes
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
                    let state = lock_unpoison(&debug_state_arc);
                    let call_frames: Vec<_> = state
                        .task_stacks
                        .get(&self.debug_task_id)
                        .map(|t| t.call_stack.iter().rev().cloned().collect())
                        .unwrap_or_else(|| state.call_stack.iter().rev().cloned().collect());
                    drop(state);
                    let cur_scopes = snapshot_scopes(&self.scopes);
                    let vars = debug_variables_for_frame(&cur_scopes, &call_frames, frame_id)
                        .unwrap_or_default();
                    let _ = reply.send(vars);
                }
                crate::debug::DebugCommand::Evaluate {
                    expr,
                    frame_id,
                    reply,
                } => {
                    let state = lock_unpoison(&debug_state_arc);
                    let call_frames: Vec<_> = state
                        .task_stacks
                        .get(&self.debug_task_id)
                        .map(|t| t.call_stack.iter().rev().cloned().collect())
                        .unwrap_or_else(|| state.call_stack.iter().rev().cloned().collect());
                    drop(state);
                    let cur_scopes = snapshot_scopes(&self.scopes);
                    let res = match debug_scopes_for_frame(&cur_scopes, &call_frames, frame_id) {
                        Some(frame_scopes) => {
                            let eval_scopes: Vec<ScopeMap> = frame_scopes
                                .into_iter()
                                .map(|m| Arc::new(Mutex::new(m)))
                                .collect();
                            let previous = std::mem::replace(&mut self.scopes, eval_scopes);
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
                    let mut state = debug_state_arc
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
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
        self.source_files = program.source_files.clone();
        if self.source_files.is_empty() && !self.sources.is_empty() {
            if let Some((path, src)) = self.sources.iter().next() {
                self.source_files
                    .push(SourceFileEntry::new(path.clone(), src.clone()));
            }
        }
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
            Err(other) => {
                let err = other.into_unexpected_error();
                Err(RuntimeError::Thrown(Box::new(
                    self.promote_runtime_error(err),
                )))
            }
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
        self.register_item_with_prefix(item, None);
    }

    fn register_item_with_prefix(&mut self, item: &Item, prefix: Option<&str>) {
        match item {
            Item::Function(f) => {
                let mut f = f.clone();
                if let Some(p) = prefix {
                    f.name = format!("{p}_{}", f.name);
                }
                self.functions.insert(f.name.clone(), f);
            }
            Item::ExternFunc(ext) => {
                let mut ext = ext.clone();
                if let Some(p) = prefix {
                    ext.name = format!("{p}_{}", ext.name);
                }
                self.extern_funcs.insert(ext.name.clone(), ext);
            }
            Item::Class(c) => {
                let mut c = c.clone();
                if let Some(p) = prefix {
                    c.name = format!("{p}_{}", c.name);
                }
                // Pre-initialize static fields
                for m in &c.members {
                    if let ClassMember::Field(f) = m {
                        if f.is_static {
                            let val = if let Some(init) = &f.init {
                                self.eval_expr(init).unwrap_or(Value::Void)
                            } else if f.ty.is_nullable {
                                Value::Null
                            } else if f.ty.is_array || f.ty.array_dims > 0 {
                                Value::Array(Arc::new(Mutex::new(Vec::new())))
                            } else {
                                match f.ty.name.as_str() {
                                    "int" => Value::Int(0),
                                    "float" => Value::Float(0.0),
                                    "bool" => Value::Bool(false),
                                    "string" => Value::String(String::new()),
                                    _ => Value::Null,
                                }
                            };
                            lock_unpoison(&self.static_fields)
                                .insert((c.name.clone(), f.name.clone()), val);
                        }
                    }
                }
                self.classes.insert(c.name.clone(), c);
            }
            Item::Enum(en) => {
                let mut en = en.clone();
                if let Some(p) = prefix {
                    en.name = format!("{p}_{}", en.name);
                }
                self.enums.insert(en.name.clone(), en);
            }
            Item::Namespace(ns) => {
                let next_prefix = match prefix {
                    Some(p) => format!("{p}_{}", ns.name),
                    None => ns.name.clone(),
                };
                for sub in &ns.items {
                    self.register_item_with_prefix(sub, Some(&next_prefix));
                }
            }
            _ => {}
        }
    }

    fn extract_dotted_ident_chain(expr: &Expr) -> Option<(String, String)> {
        match expr {
            Expr::Variable(name, _) => Some((name.clone(), name.clone())),
            Expr::MemberAccess { object, member, .. } => {
                let (root, mut prefix) = Self::extract_dotted_ident_chain(object)?;
                prefix.push('_');
                prefix.push_str(member);
                Some((root, prefix))
            }
            _ => None,
        }
    }

    fn lookup_method_in_hierarchy(
        &self,
        start_class: &str,
        member: &str,
    ) -> Option<(String, MethodDecl)> {
        let mut cur = Some(start_class.to_string());
        let mut depth = 0;
        while let Some(cls_name) = cur {
            let cls = self.classes.get(&cls_name)?;
            for m in &cls.members {
                if let ClassMember::Method(method) = m {
                    if method.func.name == member {
                        return Some((cls_name, method.clone()));
                    }
                }
            }
            depth += 1;
            if depth > 64 {
                break;
            }
            cur = cls.extends.clone();
        }
        None
    }

    fn enter_scope(&mut self) {
        self.scopes.push(Arc::new(Mutex::new(HashMap::new())));
    }

    fn exit_scope(&mut self) {
        if self.scopes.len() > 1 {
            self.scopes.pop();
        }
    }

    fn define_variable(&mut self, name: &str, val: Value) {
        if let Some(scope) = self.scopes.last() {
            lock_unpoison(scope).insert(name.to_string(), val);
        }
    }

    fn set_variable(&mut self, name: &str, val: Value) {
        for scope in self.scopes.iter().rev() {
            let mut guard = lock_unpoison(scope);
            if guard.contains_key(name) {
                guard.insert(name.to_string(), val);
                return;
            }
        }
        // If not found in outer scopes, insert into innermost scope
        if let Some(scope) = self.scopes.last() {
            lock_unpoison(scope).insert(name.to_string(), val);
        }
    }

    fn get_variable(&self, name: &str) -> Option<Value> {
        for scope in self.scopes.iter().rev() {
            if let Some(val) = lock_unpoison(scope).get(name) {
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
                        Err(other) => {
                            let err = other.into_unexpected_error();
                            Err(sub_interp.runtime_error_to_task_error(err))
                        }
                    }
                }))
                .unwrap_or_else(|_| Err(TaskError::Message("Task execution panicked".to_string())));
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
        if self.call_depth >= MAX_INTERPRETER_CALL_DEPTH {
            return Err(ControlFlow::Error(RuntimeError::General {
                message: format!(
                    "Maximum interpreter call depth ({MAX_INTERPRETER_CALL_DEPTH}) exceeded in '{}'",
                    func.name
                ),
                span: func.span,
            }));
        }
        if self.debug_state.is_none() {
            let jit_val = self.sar.as_ref().and_then(|sar_arc| {
                crate::sar::SarEngine::execute_or_specialise_shared(sar_arc, func, &args)
            });
            if let Some(val) = jit_val {
                return Ok(val);
            }
        }
        self.call_depth += 1;
        let frame_label = match &self.current_method_class {
            Some(cls) => format!("{cls}.{}", func.name),
            None => func.name.clone(),
        };
        self.runtime_call_stack.push((frame_label, func.span));
        self.record_fn_enter(&func.name);

        self.enter_scope();

        for (param, arg) in func.params.iter().zip(args) {
            self.define_variable(&param.name, arg);
        }

        let res = match self.execute_block(&func.body) {
            Err(ControlFlow::Error(err @ RuntimeError::General { .. })) => Err(ControlFlow::Error(
                RuntimeError::Thrown(Box::new(self.promote_runtime_error(err))),
            )),
            other => other,
        };
        self.exit_scope();
        self.record_fn_exit(&func.name);
        self.runtime_call_stack.pop();
        self.call_depth -= 1;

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
            if self.call_depth >= MAX_INTERPRETER_CALL_DEPTH {
                return Err(RuntimeError::General {
                    message: format!(
                        "Maximum interpreter call depth ({MAX_INTERPRETER_CALL_DEPTH}) exceeded in closure"
                    ),
                    span,
                });
            }
            let mut run_scopes = captured_scopes.clone();
            let mut call_scope = HashMap::new();
            for (param, arg) in params.iter().zip(args) {
                call_scope.insert(param.clone(), arg);
            }
            run_scopes.push(Arc::new(Mutex::new(call_scope)));
            let captured_this =
                captured_scopes
                    .iter()
                    .rev()
                    .find_map(|s| match lock_unpoison(s).get("this") {
                        Some(Value::Object(inst)) => Some(inst.clone()),
                        _ => None,
                    });
            let prev_instance = captured_this.map(|inst| self.current_instance.replace(inst));
            let prev_scopes = std::mem::replace(&mut self.scopes, run_scopes);

            self.call_depth += 1;
            self.runtime_call_stack.push(("<lambda>".to_string(), span));
            let res = match if let Some(expr) = body_expr {
                self.eval_expr(expr)
            } else if let Some(block) = body_block {
                match self.execute_block(block) {
                    Ok(()) => Ok(Value::Void),
                    Err(ControlFlow::Return(v)) => Ok(v),
                    Err(other) => Err(other.into_unexpected_error()),
                }
            } else {
                Ok(Value::Void)
            } {
                Err(err @ RuntimeError::General { .. }) => Err(RuntimeError::Thrown(Box::new(
                    self.promote_runtime_error(err),
                ))),
                other => other,
            };
            self.runtime_call_stack.pop();
            self.call_depth -= 1;

            self.scopes = prev_scopes;
            if let Some(prev_inst) = prev_instance {
                self.current_instance = prev_inst;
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

    fn eval_expr_cf(&mut self, expr: &Expr) -> Result<Value, ControlFlow> {
        match self.eval_expr(expr) {
            Ok(v) => Ok(v),
            Err(err) => {
                if let Some(jump) = self.pending_jump.take() {
                    return Err(match jump {
                        ExprJump::Return(v) => ControlFlow::Return(v),
                        ExprJump::Break(sp) => ControlFlow::Break(sp),
                        ExprJump::Continue(sp) => ControlFlow::Continue(sp),
                    });
                }
                Err(ControlFlow::Error(err))
            }
        }
    }

    fn execute_statement(&mut self, stmt: &Stmt) -> Result<(), ControlFlow> {
        self.update_top_frame_span(stmt.span());
        self.check_debug_hook(stmt)?;
        match stmt {
            Stmt::VarDecl { name, init, .. } => {
                let val = self.eval_expr_cf(init)?;
                self.define_variable(name, val);
            }
            Stmt::Assignment {
                target,
                value,
                span,
            } => {
                let val = self.eval_expr_cf(value)?;
                match target {
                    Expr::Variable(name, _) => {
                        self.set_variable(name, val);
                    }
                    Expr::MemberAccess { object, member, .. } => {
                        if let Some((root_name, cls_name)) =
                            Self::extract_dotted_ident_chain(object)
                        {
                            if self.get_variable(&root_name).is_none()
                                && self.classes.contains_key(&cls_name)
                            {
                                lock_unpoison(&self.static_fields)
                                    .insert((cls_name, member.clone()), val);
                                return Ok(());
                            }
                        }
                        let obj_val = self.eval_expr(object).map_err(ControlFlow::Error)?;
                        if let Value::Object(ref inst) = obj_val {
                            inst.lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .fields
                                .insert(member.clone(), val);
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
                            let mut borrowed = arr
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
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
                            map.lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .insert(k, val);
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
            Stmt::CompoundAssign {
                op,
                target,
                value,
                span,
            } => {
                let rhs = self.eval_expr(value).map_err(ControlFlow::Error)?;
                let apply_op = |lhs: Value, rhs: Value| -> Result<Value, RuntimeError> {
                    match (op, lhs, rhs) {
                        (BinaryOp::Add, Value::Int(l), Value::Int(r)) => {
                            Ok(Value::Int(l.wrapping_add(r)))
                        }
                        (BinaryOp::Add, Value::Float(l), Value::Float(r)) => {
                            Ok(Value::Float(l + r))
                        }
                        (BinaryOp::Add, Value::Float(l), Value::Int(r)) => {
                            Ok(Value::Float(l + r as f64))
                        }
                        (BinaryOp::Add, Value::Int(l), Value::Float(r)) => {
                            Ok(Value::Float(l as f64 + r))
                        }
                        (BinaryOp::Add, Value::String(l), r) => {
                            Ok(Value::String(format!("{l}{r}")))
                        }
                        (BinaryOp::Sub, Value::Int(l), Value::Int(r)) => {
                            Ok(Value::Int(l.wrapping_sub(r)))
                        }
                        (BinaryOp::Sub, Value::Float(l), Value::Float(r)) => {
                            Ok(Value::Float(l - r))
                        }
                        (BinaryOp::Sub, Value::Float(l), Value::Int(r)) => {
                            Ok(Value::Float(l - r as f64))
                        }
                        (BinaryOp::Sub, Value::Int(l), Value::Float(r)) => {
                            Ok(Value::Float(l as f64 - r))
                        }
                        (BinaryOp::Mul, Value::Int(l), Value::Int(r)) => {
                            Ok(Value::Int(l.wrapping_mul(r)))
                        }
                        (BinaryOp::Mul, Value::Float(l), Value::Float(r)) => {
                            Ok(Value::Float(l * r))
                        }
                        (BinaryOp::Mul, Value::Float(l), Value::Int(r)) => {
                            Ok(Value::Float(l * r as f64))
                        }
                        (BinaryOp::Mul, Value::Int(l), Value::Float(r)) => {
                            Ok(Value::Float(l as f64 * r))
                        }
                        (BinaryOp::Div, Value::Int(l), Value::Int(r)) => {
                            if r == 0 {
                                Err(RuntimeError::General {
                                    message: "Division by zero".to_string(),
                                    span: *span,
                                })
                            } else {
                                Ok(Value::Int(l.wrapping_div(r)))
                            }
                        }
                        (BinaryOp::Div, Value::Float(l), Value::Float(r)) => {
                            Ok(Value::Float(l / r))
                        }
                        (BinaryOp::Div, Value::Float(l), Value::Int(r)) => {
                            Ok(Value::Float(l / r as f64))
                        }
                        (BinaryOp::Div, Value::Int(l), Value::Float(r)) => {
                            Ok(Value::Float(l as f64 / r))
                        }
                        (BinaryOp::Mod, Value::Int(l), Value::Int(r)) => {
                            if r == 0 {
                                Err(RuntimeError::General {
                                    message: "Modulo by zero".to_string(),
                                    span: *span,
                                })
                            } else {
                                Ok(Value::Int(l.wrapping_rem(r)))
                            }
                        }
                        (BinaryOp::Mod, Value::Float(l), Value::Float(r)) => {
                            Ok(Value::Float(l % r))
                        }
                        _ => Err(RuntimeError::General {
                            message: format!("Invalid operands for compound assignment '{op:?}'"),
                            span: *span,
                        }),
                    }
                };
                match target {
                    Expr::Variable(name, _) => {
                        let cur = self.get_variable(name).ok_or_else(|| {
                            ControlFlow::Error(RuntimeError::General {
                                message: format!("Undefined variable '{name}'"),
                                span: *span,
                            })
                        })?;
                        let next = apply_op(cur, rhs).map_err(ControlFlow::Error)?;
                        self.set_variable(name, next);
                    }
                    Expr::MemberAccess { object, member, .. } => {
                        if let Some((root_name, cls_name)) =
                            Self::extract_dotted_ident_chain(object)
                        {
                            if self.get_variable(&root_name).is_none()
                                && self.classes.contains_key(&cls_name)
                            {
                                let key = (cls_name, member.clone());
                                let cur_opt = lock_unpoison(&self.static_fields).get(&key).cloned();
                                if let Some(cur) = cur_opt {
                                    let next = apply_op(cur, rhs).map_err(ControlFlow::Error)?;
                                    lock_unpoison(&self.static_fields).insert(key, next);
                                    return Ok(());
                                }
                            }
                        }
                        let obj_val = self.eval_expr(object).map_err(ControlFlow::Error)?;
                        if let Value::Object(ref inst) = obj_val {
                            let cur = {
                                let guard = lock_unpoison(inst);
                                guard.fields.get(member).cloned().ok_or_else(|| {
                                    ControlFlow::Error(RuntimeError::General {
                                        message: format!(
                                            "Unknown property '{member}' on '{}'",
                                            guard.class_name
                                        ),
                                        span: *span,
                                    })
                                })?
                            };
                            let next = apply_op(cur, rhs).map_err(ControlFlow::Error)?;
                            lock_unpoison(inst).fields.insert(member.clone(), next);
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
                            let cur = {
                                let borrowed = lock_unpoison(arr);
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
                                borrowed[*i as usize].clone()
                            };
                            let next = apply_op(cur, rhs).map_err(ControlFlow::Error)?;
                            let mut borrowed = lock_unpoison(arr);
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
                            borrowed[*i as usize] = next;
                        } else if let Value::Map(map) = &arr_val {
                            let k = match idx_val {
                                Value::String(s) => s,
                                other => other.to_string(),
                            };
                            let cur = lock_unpoison(map).get(&k).cloned().unwrap_or(Value::Int(0));
                            let next = apply_op(cur, rhs).map_err(ControlFlow::Error)?;
                            lock_unpoison(map).insert(k, next);
                        } else {
                            return Err(ControlFlow::Error(RuntimeError::General {
                                message: "Cannot assign index on non-array / non-map".to_string(),
                                span: *span,
                            }));
                        }
                    }
                    _ => {
                        return Err(ControlFlow::Error(RuntimeError::General {
                            message: "Invalid compound assignment target".to_string(),
                            span: *span,
                        }));
                    }
                }
            }
            Stmt::Break { span } => {
                return Err(ControlFlow::Break(*span));
            }
            Stmt::Continue { span } => {
                return Err(ControlFlow::Continue(*span));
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
                    match res {
                        Ok(()) | Err(ControlFlow::Continue(_)) => {}
                        Err(ControlFlow::Break(_)) => break,
                        Err(other) => return Err(other),
                    }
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
                        match res {
                            Ok(()) | Err(ControlFlow::Continue(_)) => {}
                            Err(ControlFlow::Break(_)) => break,
                            Err(other) => return Err(other),
                        }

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
                        let initial_len = arr
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .len();
                        for idx in 0..initial_len {
                            let Some(item) = ({
                                let guard = arr
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                                guard.get(idx).cloned()
                            }) else {
                                break;
                            };
                            self.enter_scope();
                            self.define_variable(item_name, item);
                            let res = self.execute_block(body);
                            self.exit_scope();
                            match res {
                                Ok(()) | Err(ControlFlow::Continue(_)) => {}
                                Err(ControlFlow::Break(_)) => break,
                                Err(other) => return Err(other),
                            }
                        }
                    }
                    Value::Map(map) => {
                        let keys: Vec<String> = lock_unpoison(&map).keys().cloned().collect();
                        for k in keys {
                            self.enter_scope();
                            self.define_variable(item_name, Value::String(k));
                            let res = self.execute_block(body);
                            self.exit_scope();
                            match res {
                                Ok(()) | Err(ControlFlow::Continue(_)) => {}
                                Err(ControlFlow::Break(_)) => break,
                                Err(other) => return Err(other),
                            }
                        }
                    }
                    Value::String(s) => {
                        for ch in s.chars() {
                            self.enter_scope();
                            self.define_variable(item_name, Value::String(ch.to_string()));
                            let res = self.execute_block(body);
                            self.exit_scope();
                            match res {
                                Ok(()) | Err(ControlFlow::Continue(_)) => {}
                                Err(ControlFlow::Break(_)) => break,
                                Err(other) => return Err(other),
                            }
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
                    self.eval_expr_cf(v)?
                } else {
                    Value::Void
                };
                return Err(ControlFlow::Return(ret_val));
            }
            Stmt::Match {
                scrutinee,
                arms,
                span,
            } => {
                let _ = self.eval_match_cf(scrutinee, arms, *span)?;
            }
            Stmt::Expr { expr, .. } => {
                self.eval_expr_cf(expr)?;
            }
            Stmt::Throw { expr, span } => match expr {
                None => {
                    if let Some(active) = self.active_caught_errors.last().cloned() {
                        return Err(ControlFlow::Error(RuntimeError::Thrown(Box::new(active))));
                    }
                    return Err(ControlFlow::Error(RuntimeError::General {
                        message: "Bare 'throw;' executed outside of a 'catch' block".to_string(),
                        span: *span,
                    }));
                }
                Some(e) => {
                    let val = self.eval_expr_cf(e)?;
                    let thrown = self.attach_stack_and_make_thrown(val, *span);
                    return Err(ControlFlow::Error(RuntimeError::Thrown(Box::new(thrown))));
                }
            },
            Stmt::TryCatch {
                try_block,
                catches,
                finally_block,
                ..
            } => {
                self.enter_scope();
                let try_res = self.execute_block(try_block);
                self.exit_scope();

                let mut outcome = match try_res {
                    Ok(()) => Ok(()),
                    Err(ControlFlow::Error(err)) => {
                        let thrown = self.promote_runtime_error(err);
                        let mut matched_res = None;
                        for clause in catches {
                            let target_cls = clause
                                .param_type
                                .as_ref()
                                .map(|t| t.name.as_str())
                                .unwrap_or("Error");
                            if target_cls == "Error"
                                || self.class_inherits_from(&thrown.class_name, target_cls)
                            {
                                self.enter_scope();
                                if let Some(p) = &clause.param {
                                    self.define_variable(p, thrown.obj.clone());
                                }
                                self.active_caught_errors.push(thrown.clone());
                                let c_res = self.execute_block(&clause.body);
                                self.active_caught_errors.pop();
                                self.exit_scope();
                                matched_res = Some(c_res);
                                break;
                            }
                        }
                        matched_res.unwrap_or_else(|| {
                            Err(ControlFlow::Error(RuntimeError::Thrown(Box::new(thrown))))
                        })
                    }
                    Err(ControlFlow::Return(v)) => Err(ControlFlow::Return(v)),
                    Err(ControlFlow::Break(sp)) => Err(ControlFlow::Break(sp)),
                    Err(ControlFlow::Continue(sp)) => Err(ControlFlow::Continue(sp)),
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
            Expr::Null(_) => Ok(Value::Null),
            Expr::This(span) => {
                if let Some(inst) = &self.current_instance {
                    Ok(Value::Object(inst.clone()))
                } else if let Some(en_val) = &self.current_enum_value {
                    Ok(en_val.clone())
                } else if let Some(v) = self.get_variable("this") {
                    Ok(v)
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
                } else if let Some(val) = self.current_instance.as_ref().and_then(|inst| {
                    inst.lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .fields
                        .get(name)
                        .cloned()
                }) {
                    Ok(val)
                } else if let Some(func) = self.functions.get(name).cloned() {
                    Ok(Value::Lambda {
                        params: func.params.iter().map(|p| p.name.clone()).collect(),
                        body_expr: None,
                        body_block: Some(func.body.clone()),
                        captured_scopes: self.scopes.first().cloned().into_iter().collect(),
                    })
                } else if self.classes.contains_key(name) || self.enums.contains_key(name) {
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
            } => self.eval_binary_expr(*op, left, right, *span),
            Expr::Call { callee, args, span } => self.eval_call_expr(callee, args, span),
            other => self.eval_expr_tail(other),
        }
    }

    #[inline(never)]
    fn eval_call_expr(
        &mut self,
        callee: &Expr,
        args: &[Expr],
        span: &Span,
    ) -> Result<Value, RuntimeError> {
        let mut evaluated_args = Vec::new();
        for arg in args {
            evaluated_args.push(self.eval_expr(arg)?);
        }

        match callee {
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
                    if self.disable_stdin {
                        return Ok(Value::String(String::new()));
                    }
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

                // User-defined function call (local closure shadows global function)
                if let Some(val) = self.get_variable(fn_name) {
                    if matches!(val, Value::Lambda { .. }) {
                        return self.invoke_lambda(&val, evaluated_args, *span);
                    }
                }
                if let Some(func) = self.functions.get(fn_name).cloned() {
                    self.update_top_frame_span(*span);
                    match self.call_function(&func, evaluated_args) {
                        Ok(val) => Ok(val),
                        Err(ControlFlow::Return(val)) => Ok(val),
                        Err(other) => Err(other.into_unexpected_error()),
                    }
                } else if let Some(ext) = self.extern_funcs.get(fn_name).cloned() {
                    crate::ffi::invoke_extern_func(&ext, &evaluated_args).map_err(|msg| {
                        RuntimeError::General {
                            message: msg,
                            span: *span,
                        }
                    })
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
            Expr::GenericMember { base, member, .. } => {
                self.eval_enum_call(base, member, evaluated_args, *span)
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
                                    let c = if val.is_nan() || low.is_nan() || high.is_nan() {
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
                                if let (Value::Int(val), Value::Int(low), Value::Int(high)) =
                                    (&evaluated_args[0], &evaluated_args[1], &evaluated_args[2])
                                {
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
                                let content = std::fs::read_to_string(&path).map_err(|err| {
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
                                        std::io::Write::write_all(&mut f, content.as_bytes())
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
                                let content = std::fs::read_to_string(&path).map_err(|err| {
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
                            "readBytes" => {
                                let path = evaluated_args
                                    .first()
                                    .map(|a| a.to_string())
                                    .unwrap_or_default();
                                let data =
                                    std::fs::read(&path).map_err(|err| RuntimeError::General {
                                        message: format!(
                                            "File.readBytes failed for '{path}': {err}"
                                        ),
                                        span: *span,
                                    })?;
                                if data.len() > 64 * 1024 * 1024 {
                                    return Err(RuntimeError::General {
                                        message: "File.readBytes exceeds 64 MiB limit".to_string(),
                                        span: *span,
                                    });
                                }
                                let arr: Vec<Value> =
                                    data.into_iter().map(|b| Value::Int(i64::from(b))).collect();
                                return Ok(Value::Array(Arc::new(Mutex::new(arr))));
                            }
                            "writeBytes" => {
                                let path = evaluated_args
                                    .first()
                                    .map(|a| a.to_string())
                                    .unwrap_or_default();
                                let raw: Vec<u8> = match evaluated_args.get(1) {
                                    Some(Value::Array(arr)) => {
                                        let guard = lock_unpoison(arr);
                                        if guard.len() > 64 * 1024 * 1024 {
                                            return Err(RuntimeError::General {
                                                message: "File.writeBytes exceeds 64 MiB limit"
                                                    .to_string(),
                                                span: *span,
                                            });
                                        }
                                        guard
                                            .iter()
                                            .map(|v| match v {
                                                Value::Int(i) => (*i & 0xFF) as u8,
                                                _ => 0u8,
                                            })
                                            .collect()
                                    }
                                    _ => Vec::new(),
                                };
                                std::fs::write(&path, &raw).map_err(|err| {
                                    RuntimeError::General {
                                        message: format!(
                                            "File.writeBytes failed for '{path}': {err}"
                                        ),
                                        span: *span,
                                    }
                                })?;
                                return Ok(Value::Bool(true));
                            }
                            "isFile" => {
                                let path = evaluated_args
                                    .first()
                                    .map(|a| a.to_string())
                                    .unwrap_or_default();
                                return Ok(Value::Bool(std::path::Path::new(&path).is_file()));
                            }
                            "isDir" => {
                                let path = evaluated_args
                                    .first()
                                    .map(|a| a.to_string())
                                    .unwrap_or_default();
                                return Ok(Value::Bool(std::path::Path::new(&path).is_dir()));
                            }
                            "modifiedMs" => {
                                let path = evaluated_args
                                    .first()
                                    .map(|a| a.to_string())
                                    .unwrap_or_default();
                                let ms = std::fs::metadata(&path)
                                    .and_then(|m| m.modified())
                                    .ok()
                                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                                    .map(|d| d.as_millis() as i64)
                                    .unwrap_or(-1);
                                return Ok(Value::Int(ms));
                            }
                            _ => {
                                return Err(RuntimeError::General {
                                    message: format!("Unknown method 'File.{member}'"),
                                    span: *span,
                                });
                            }
                        }
                    }

                    if obj_name == "Dir" {
                        match member.as_str() {
                            "exists" => {
                                let path = evaluated_args
                                    .first()
                                    .map(|a| a.to_string())
                                    .unwrap_or_default();
                                return Ok(Value::Bool(std::path::Path::new(&path).is_dir()));
                            }
                            "create" => {
                                let path = evaluated_args
                                    .first()
                                    .map(|a| a.to_string())
                                    .unwrap_or_default();
                                std::fs::create_dir_all(&path).map_err(|err| {
                                    RuntimeError::General {
                                        message: format!("Dir.create failed for '{path}': {err}"),
                                        span: *span,
                                    }
                                })?;
                                return Ok(Value::Bool(true));
                            }
                            "list" => {
                                let path = evaluated_args
                                    .first()
                                    .map(|a| a.to_string())
                                    .unwrap_or_default();
                                let rd = std::fs::read_dir(&path).map_err(|err| {
                                    RuntimeError::General {
                                        message: format!("Dir.list failed for '{path}': {err}"),
                                        span: *span,
                                    }
                                })?;
                                let mut names: Vec<String> = Vec::new();
                                for entry in rd.flatten() {
                                    if let Some(s) = entry.file_name().to_str() {
                                        names.push(s.to_string());
                                    }
                                }
                                names.sort();
                                let arr: Vec<Value> =
                                    names.into_iter().map(Value::String).collect();
                                return Ok(Value::Array(Arc::new(Mutex::new(arr))));
                            }
                            "remove" => {
                                let path = evaluated_args
                                    .first()
                                    .map(|a| a.to_string())
                                    .unwrap_or_default();
                                return Ok(Value::Bool(std::fs::remove_dir(&path).is_ok()));
                            }
                            _ => {
                                return Err(RuntimeError::General {
                                    message: format!("Unknown method 'Dir.{member}'"),
                                    span: *span,
                                });
                            }
                        }
                    }

                    if obj_name == "Signal" {
                        match member.as_str() {
                            "trapShutdown" => {
                                crate::value::signal_trap_shutdown();
                                return Ok(Value::Void);
                            }
                            "shouldShutdown" => {
                                return Ok(Value::Bool(crate::value::signal_should_shutdown()));
                            }
                            "reset" => {
                                crate::value::signal_reset();
                                return Ok(Value::Void);
                            }
                            _ => {
                                return Err(RuntimeError::General {
                                    message: format!("Unknown method 'Signal.{member}'"),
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
                                    message: "String.fromCharCode expects a Unicode scalar value"
                                        .to_string(),
                                    span: *span,
                                })?,
                            _ => {
                                return Err(RuntimeError::General {
                                    message: "String.fromCharCode expects an integer code point"
                                        .to_string(),
                                    span: *span,
                                });
                            }
                        };
                        return Ok(Value::String(code.to_string()));
                    }

                    if obj_name == "Sha256" && member == "hash" {
                        let input = match evaluated_args.first() {
                            Some(Value::String(s)) => s.as_bytes(),
                            Some(_) => {
                                return Err(RuntimeError::General {
                                    message: "Sha256.hash expects a string argument".to_string(),
                                    span: *span,
                                });
                            }
                            None => {
                                return Err(RuntimeError::General {
                                    message: "Sha256.hash requires a string argument".to_string(),
                                    span: *span,
                                });
                            }
                        };
                        let digest = Sha256::digest(input);
                        const HEX: &[u8; 16] = b"0123456789abcdef";
                        let mut out = String::with_capacity(64);
                        for b in digest {
                            out.push(HEX[(b >> 4) as usize] as char);
                            out.push(HEX[(b & 0x0f) as usize] as char);
                        }
                        return Ok(Value::String(out));
                    }

                    if obj_name == "SecureRandom" {
                        if member != "bytes" && member != "hex" {
                            return Err(RuntimeError::General {
                                message: format!("Unknown method 'SecureRandom.{member}'"),
                                span: *span,
                            });
                        }
                        let count = match evaluated_args.first() {
                            Some(Value::Int(count)) if *count >= 0 => usize::try_from(*count)
                                .map_err(|_| RuntimeError::General {
                                    message: "SecureRandom request is out of range".to_string(),
                                    span: *span,
                                })?,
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
                                    message: "SecureRandom requires a byte count".to_string(),
                                    span: *span,
                                });
                            }
                        };
                        let bytes =
                            crate::value::secure_random_bytes(count).map_err(|message| {
                                RuntimeError::General {
                                    message,
                                    span: *span,
                                }
                            })?;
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

                    // Check for static Sqlite native database calls
                    if obj_name == "Sqlite" {
                        let as_i64 = |idx: usize| -> i64 {
                            match evaluated_args.get(idx) {
                                Some(Value::Int(i)) => *i,
                                _ => 0,
                            }
                        };
                        let as_f64 = |idx: usize| -> f64 {
                            match evaluated_args.get(idx) {
                                Some(Value::Float(f)) => *f,
                                Some(Value::Int(i)) => *i as f64,
                                _ => 0.0,
                            }
                        };
                        let as_str = |idx: usize| -> String {
                            match evaluated_args.get(idx) {
                                Some(Value::String(s)) => s.clone(),
                                _ => String::new(),
                            }
                        };
                        let map_err = |msg: String| RuntimeError::General {
                            message: msg,
                            span: *span,
                        };
                        return match member.as_str() {
                            "open" => crate::db::sqlite_open(&as_str(0))
                                .map(Value::Int)
                                .map_err(map_err),
                            "close" => crate::db::sqlite_close(as_i64(0))
                                .map(|()| Value::Void)
                                .map_err(map_err),
                            "exec" => crate::db::sqlite_exec(as_i64(0), &as_str(1))
                                .map(|()| Value::Void)
                                .map_err(map_err),
                            "changes" => crate::db::sqlite_changes(as_i64(0))
                                .map(Value::Int)
                                .map_err(map_err),
                            "lastInsertRowId" => crate::db::sqlite_last_insert_rowid(as_i64(0))
                                .map(Value::Int)
                                .map_err(map_err),
                            "prepare" => crate::db::sqlite_prepare(as_i64(0), &as_str(1))
                                .map(Value::Int)
                                .map_err(map_err),
                            "bindInt" => {
                                crate::db::sqlite_bind_int(as_i64(0), as_i64(1), as_i64(2))
                                    .map(|()| Value::Void)
                                    .map_err(map_err)
                            }
                            "bindFloat" => {
                                crate::db::sqlite_bind_float(as_i64(0), as_i64(1), as_f64(2))
                                    .map(|()| Value::Void)
                                    .map_err(map_err)
                            }
                            "bindText" => {
                                crate::db::sqlite_bind_text(as_i64(0), as_i64(1), &as_str(2))
                                    .map(|()| Value::Void)
                                    .map_err(map_err)
                            }
                            "bindBlob" => {
                                let bytes: Vec<u8> = match evaluated_args.get(2) {
                                    Some(Value::Array(arr)) => {
                                        let guard = lock_unpoison(arr);
                                        guard
                                            .iter()
                                            .map(|v| match v {
                                                Value::Int(i) => (*i & 0xFF) as u8,
                                                _ => 0u8,
                                            })
                                            .collect()
                                    }
                                    _ => {
                                        return Err(RuntimeError::General {
                                            message: "Sqlite.bindBlob requires int[] data"
                                                .to_string(),
                                            span: *span,
                                        });
                                    }
                                };
                                crate::db::sqlite_bind_blob(as_i64(0), as_i64(1), &bytes)
                                    .map(|()| Value::Void)
                                    .map_err(map_err)
                            }
                            "bindNull" => crate::db::sqlite_bind_null(as_i64(0), as_i64(1))
                                .map(|()| Value::Void)
                                .map_err(map_err),
                            "step" => crate::db::sqlite_step(as_i64(0))
                                .map(Value::Int)
                                .map_err(map_err),
                            "columnCount" => {
                                Ok(Value::Int(crate::db::sqlite_column_count(as_i64(0))))
                            }
                            "columnName" => Ok(Value::String(crate::db::sqlite_column_name(
                                as_i64(0),
                                as_i64(1),
                            ))),
                            "columnType" => Ok(Value::Int(crate::db::sqlite_column_type(
                                as_i64(0),
                                as_i64(1),
                            ))),
                            "columnInt" => Ok(Value::Int(crate::db::sqlite_column_int(
                                as_i64(0),
                                as_i64(1),
                            ))),
                            "columnFloat" => Ok(Value::Float(crate::db::sqlite_column_float(
                                as_i64(0),
                                as_i64(1),
                            ))),
                            "columnText" => Ok(Value::String(crate::db::sqlite_column_text(
                                as_i64(0),
                                as_i64(1),
                            ))),
                            "columnBlob" => {
                                let bytes = crate::db::sqlite_column_blob(as_i64(0), as_i64(1));
                                let arr: Vec<Value> = bytes
                                    .into_iter()
                                    .map(|b| Value::Int(i64::from(b)))
                                    .collect();
                                Ok(Value::Array(Arc::new(Mutex::new(arr))))
                            }
                            "reset" => crate::db::sqlite_reset(as_i64(0))
                                .map(|()| Value::Void)
                                .map_err(map_err),
                            "finalize" => crate::db::sqlite_finalize(as_i64(0))
                                .map(|()| Value::Void)
                                .map_err(map_err),
                            _ => Err(RuntimeError::General {
                                message: format!("Unknown method 'Sqlite.{member}'"),
                                span: *span,
                            }),
                        };
                    }

                    // Check for static Crypto native constant-time cryptography calls
                    if obj_name == "Crypto" {
                        let map_err = |msg: String| RuntimeError::General {
                            message: msg,
                            span: *span,
                        };
                        let extract_bytes = |idx: usize| -> Result<Vec<u8>, RuntimeError> {
                            match evaluated_args.get(idx) {
                                        Some(Value::Array(arr)) => {
                                            let guard = lock_unpoison(arr);
                                            let mut out = Vec::with_capacity(guard.len());
                                            for v in guard.iter() {
                                                match v {
                                                    Value::Int(n) => out.push((*n & 0xFF) as u8),
                                                    other => {
                                                        return Err(RuntimeError::General {
                                                            message: format!(
                                                                "Crypto byte array expects int elements, found '{other}'"
                                                            ),
                                                            span: *span,
                                                        });
                                                    }
                                                }
                                            }
                                            Ok(out)
                                        }
                                        Some(other) => Err(RuntimeError::General {
                                            message: format!(
                                                "Crypto.{member} argument {idx} must be int[], found '{other}'"
                                            ),
                                            span: *span,
                                        }),
                                        None => Err(RuntimeError::General {
                                            message: format!(
                                                "Crypto.{member} missing required argument {idx}"
                                            ),
                                            span: *span,
                                        }),
                                    }
                        };
                        let bytes_to_val = |bytes: &[u8]| -> Value {
                            Value::Array(Arc::new(Mutex::new(
                                bytes.iter().map(|b| Value::Int(*b as i64)).collect(),
                            )))
                        };
                        let as_i64 = |idx: usize| -> i64 {
                            match evaluated_args.get(idx) {
                                Some(Value::Int(n)) => *n,
                                Some(Value::Bool(b)) => i64::from(*b),
                                _ => 0,
                            }
                        };
                        let as_str = |idx: usize| -> String {
                            match evaluated_args.get(idx) {
                                Some(Value::String(s)) => s.clone(),
                                Some(v) => v.to_string(),
                                None => String::new(),
                            }
                        };

                        return match member.as_str() {
                            "ctEquals" => {
                                let mut a = extract_bytes(0)?;
                                let mut b = extract_bytes(1)?;
                                let eq = crate::crypto::ct_eq(&a, &b);
                                crate::crypto::zeroize_bytes(&mut a);
                                crate::crypto::zeroize_bytes(&mut b);
                                Ok(Value::Bool(eq))
                            }
                            "ctEqualsStr" => {
                                let a = as_str(0);
                                let b = as_str(1);
                                Ok(Value::Bool(crate::crypto::ct_eq(
                                    a.as_bytes(),
                                    b.as_bytes(),
                                )))
                            }
                            "ctSelect" => Ok(Value::Int(crate::crypto::ct_select(
                                as_i64(0),
                                as_i64(1),
                                as_i64(2),
                            ))),
                            "zeroize" => {
                                if let Some(Value::Array(arr)) = evaluated_args.first() {
                                    let mut guard = lock_unpoison(arr);
                                    for slot in guard.iter_mut() {
                                        *slot = Value::Int(0);
                                    }
                                    std::sync::atomic::compiler_fence(
                                        std::sync::atomic::Ordering::SeqCst,
                                    );
                                }
                                Ok(Value::Void)
                            }
                            "sha256Bytes" => {
                                let mut data = extract_bytes(0)?;
                                let out = crate::crypto::sha256(&data);
                                crate::crypto::zeroize_bytes(&mut data);
                                Ok(bytes_to_val(&out))
                            }
                            "sha512Bytes" => {
                                let mut data = extract_bytes(0)?;
                                let out = crate::crypto::sha512(&data);
                                crate::crypto::zeroize_bytes(&mut data);
                                Ok(bytes_to_val(&out))
                            }
                            "sha512Hex" => {
                                let s = as_str(0);
                                let out = crate::crypto::sha512(s.as_bytes());
                                let mut hex = String::with_capacity(128);
                                for b in out {
                                    use std::fmt::Write;
                                    let _ = write!(hex, "{b:02x}");
                                }
                                Ok(Value::String(hex))
                            }
                            "hmacSha256" => {
                                let mut key = extract_bytes(0)?;
                                let mut msg = extract_bytes(1)?;
                                let out = crate::crypto::hmac_sha256(&key, &msg);
                                crate::crypto::zeroize_bytes(&mut key);
                                crate::crypto::zeroize_bytes(&mut msg);
                                Ok(bytes_to_val(&out))
                            }
                            "pbkdf2Sha256" => {
                                let mut pw = extract_bytes(0)?;
                                let mut salt = extract_bytes(1)?;
                                let res = crate::crypto::pbkdf2_hmac_sha256(
                                    &pw,
                                    &salt,
                                    as_i64(2),
                                    as_i64(3),
                                );
                                crate::crypto::zeroize_bytes(&mut pw);
                                crate::crypto::zeroize_bytes(&mut salt);
                                let mut out = res.map_err(map_err)?;
                                let v = bytes_to_val(&out);
                                crate::crypto::zeroize_bytes(&mut out);
                                Ok(v)
                            }
                            "hkdfExtract" => {
                                let mut salt = extract_bytes(0)?;
                                let mut ikm = extract_bytes(1)?;
                                let out = crate::crypto::hkdf_extract(&salt, &ikm);
                                crate::crypto::zeroize_bytes(&mut salt);
                                crate::crypto::zeroize_bytes(&mut ikm);
                                Ok(bytes_to_val(&out))
                            }
                            "hkdfExpand" => {
                                let mut prk = extract_bytes(0)?;
                                let mut info = extract_bytes(1)?;
                                let res = crate::crypto::hkdf_expand(&prk, &info, as_i64(2));
                                crate::crypto::zeroize_bytes(&mut prk);
                                crate::crypto::zeroize_bytes(&mut info);
                                let mut out = res.map_err(map_err)?;
                                let v = bytes_to_val(&out);
                                crate::crypto::zeroize_bytes(&mut out);
                                Ok(v)
                            }
                            "chacha20Poly1305Seal" => {
                                let mut key = extract_bytes(0)?;
                                let mut nonce = extract_bytes(1)?;
                                let mut aad = extract_bytes(2)?;
                                let mut pt = extract_bytes(3)?;
                                let res =
                                    crate::crypto::chacha20poly1305_seal(&key, &nonce, &aad, &pt);
                                crate::crypto::zeroize_bytes(&mut key);
                                crate::crypto::zeroize_bytes(&mut nonce);
                                crate::crypto::zeroize_bytes(&mut aad);
                                crate::crypto::zeroize_bytes(&mut pt);
                                let out = res.map_err(map_err)?;
                                Ok(bytes_to_val(&out))
                            }
                            "chacha20Poly1305Open" => {
                                let mut key = extract_bytes(0)?;
                                let mut nonce = extract_bytes(1)?;
                                let mut aad = extract_bytes(2)?;
                                let mut ct = extract_bytes(3)?;
                                let res =
                                    crate::crypto::chacha20poly1305_open(&key, &nonce, &aad, &ct);
                                crate::crypto::zeroize_bytes(&mut key);
                                crate::crypto::zeroize_bytes(&mut nonce);
                                crate::crypto::zeroize_bytes(&mut aad);
                                crate::crypto::zeroize_bytes(&mut ct);
                                let mut out = res.map_err(map_err)?;
                                let v = bytes_to_val(&out);
                                crate::crypto::zeroize_bytes(&mut out);
                                Ok(v)
                            }
                            "aes256GcmSeal" => {
                                let mut key = extract_bytes(0)?;
                                let mut nonce = extract_bytes(1)?;
                                let mut aad = extract_bytes(2)?;
                                let mut pt = extract_bytes(3)?;
                                let res = crate::crypto::aes256gcm_seal(&key, &nonce, &aad, &pt);
                                crate::crypto::zeroize_bytes(&mut key);
                                crate::crypto::zeroize_bytes(&mut nonce);
                                crate::crypto::zeroize_bytes(&mut aad);
                                crate::crypto::zeroize_bytes(&mut pt);
                                let out = res.map_err(map_err)?;
                                Ok(bytes_to_val(&out))
                            }
                            "aes256GcmOpen" => {
                                let mut key = extract_bytes(0)?;
                                let mut nonce = extract_bytes(1)?;
                                let mut aad = extract_bytes(2)?;
                                let mut ct = extract_bytes(3)?;
                                let res = crate::crypto::aes256gcm_open(&key, &nonce, &aad, &ct);
                                crate::crypto::zeroize_bytes(&mut key);
                                crate::crypto::zeroize_bytes(&mut nonce);
                                crate::crypto::zeroize_bytes(&mut aad);
                                crate::crypto::zeroize_bytes(&mut ct);
                                let mut out = res.map_err(map_err)?;
                                let v = bytes_to_val(&out);
                                crate::crypto::zeroize_bytes(&mut out);
                                Ok(v)
                            }
                            "ed25519PublicKey" => {
                                let mut seed = extract_bytes(0)?;
                                let res = crate::crypto::ed25519_public_key(&seed);
                                crate::crypto::zeroize_bytes(&mut seed);
                                let out = res.map_err(map_err)?;
                                Ok(bytes_to_val(&out))
                            }
                            "ed25519Sign" => {
                                let mut seed = extract_bytes(0)?;
                                let mut msg = extract_bytes(1)?;
                                let res = crate::crypto::ed25519_sign(&seed, &msg);
                                crate::crypto::zeroize_bytes(&mut seed);
                                crate::crypto::zeroize_bytes(&mut msg);
                                let out = res.map_err(map_err)?;
                                Ok(bytes_to_val(&out))
                            }
                            "ed25519Verify" => {
                                let pubkey = extract_bytes(0)?;
                                let msg = extract_bytes(1)?;
                                let sig = extract_bytes(2)?;
                                let ok = crate::crypto::ed25519_verify(&pubkey, &msg, &sig)
                                    .map_err(map_err)?;
                                Ok(Value::Bool(ok))
                            }
                            "hmacSha512" => {
                                let mut key = extract_bytes(0)?;
                                let mut msg = extract_bytes(1)?;
                                let mut out = crate::crypto::hmac_sha512(&key, &msg);
                                crate::crypto::zeroize_bytes(&mut key);
                                crate::crypto::zeroize_bytes(&mut msg);
                                let v = bytes_to_val(&out);
                                crate::crypto::zeroize_bytes(&mut out);
                                Ok(v)
                            }
                            "rsaSha256Verify" => {
                                let n_bytes = extract_bytes(0)?;
                                let e_bytes = extract_bytes(1)?;
                                let msg = extract_bytes(2)?;
                                let sig = extract_bytes(3)?;
                                Ok(Value::Bool(crate::crypto::rsa_sha256_verify(
                                    &n_bytes, &e_bytes, &msg, &sig,
                                )))
                            }
                            "ecdsaP256PublicKey" => {
                                let mut priv_key = extract_bytes(0)?;
                                let res = crate::crypto::ecdsa_p256_public_key(&priv_key);
                                crate::crypto::zeroize_bytes(&mut priv_key);
                                let out = res.map_err(map_err)?;
                                Ok(bytes_to_val(&out))
                            }
                            "ecdsaP256Sign" => {
                                let mut priv_key = extract_bytes(0)?;
                                let mut msg = extract_bytes(1)?;
                                let res = crate::crypto::ecdsa_p256_sign(&priv_key, &msg);
                                crate::crypto::zeroize_bytes(&mut priv_key);
                                crate::crypto::zeroize_bytes(&mut msg);
                                let out = res.map_err(map_err)?;
                                Ok(bytes_to_val(&out))
                            }
                            "ecdsaP256Verify" => {
                                let pub_x = extract_bytes(0)?;
                                let pub_y = extract_bytes(1)?;
                                let msg = extract_bytes(2)?;
                                let sig = extract_bytes(3)?;
                                Ok(Value::Bool(crate::crypto::ecdsa_p256_verify(
                                    &pub_x, &pub_y, &msg, &sig,
                                )))
                            }
                            _ => Err(RuntimeError::General {
                                message: format!("Unknown method 'Crypto.{member}'"),
                                span: *span,
                            }),
                        };
                    }

                    // Check for static System namespace calls
                    if obj_name == "System" {
                        match member.as_str() {
                            "args" => {
                                let arr: Vec<Value> =
                                    self.args.iter().map(|s| Value::String(s.clone())).collect();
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
                                #[cfg(windows)]
                                let status = std::process::Command::new("cmd")
                                    .arg("/C")
                                    .arg(&cmd)
                                    .status();
                                #[cfg(not(windows))]
                                let status = std::process::Command::new("sh")
                                    .arg("-c")
                                    .arg(&cmd)
                                    .status();
                                let code =
                                    status.map(|s| s.code().unwrap_or(0) as i64).unwrap_or(-1);
                                return Ok(Value::Int(code));
                            }
                            "execArgs" => {
                                let Some(Value::String(program)) = evaluated_args.first() else {
                                    return Err(RuntimeError::General {
                                        message: "System.execArgs requires a program string"
                                            .to_string(),
                                        span: *span,
                                    });
                                };
                                let Some(Value::Array(arguments)) = evaluated_args.get(1) else {
                                    return Err(RuntimeError::General {
                                        message:
                                            "System.execArgs requires a string[] argument list"
                                                .to_string(),
                                        span: *span,
                                    });
                                };
                                let arguments =
                                    arguments.lock().map_err(|_| RuntimeError::General {
                                        message: "System.execArgs argument list is unavailable"
                                            .to_string(),
                                        span: *span,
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
                                            message: "System.execArgs arguments must be strings"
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
                            "getEnvOrNull" => {
                                let key = match evaluated_args.first() {
                                    Some(Value::String(s)) => s.clone(),
                                    Some(other) => format!("{other}"),
                                    None => "".to_string(),
                                };
                                return Ok(match std::env::var(&key) {
                                    Ok(val) => Value::String(val),
                                    Err(_) => Value::Null,
                                });
                            }
                            "secureRandomBytes" => {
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
                                            message:
                                                "System.secureRandomBytes requires a byte count"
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
                                return Ok(Value::Array(Arc::new(Mutex::new(
                                    bytes
                                        .into_iter()
                                        .map(|byte| Value::Int(i64::from(byte)))
                                        .collect(),
                                ))));
                            }
                            "timeMs" | "currentTimeMillis" => {
                                use std::time::{SystemTime, UNIX_EPOCH};
                                let ms = match SystemTime::now().duration_since(UNIX_EPOCH) {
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
                                return Ok(Value::String(std::env::consts::ARCH.to_string()));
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

                    // Check for static Error.wrap(message, cause)
                    if obj_name == "Error" && member == "wrap" {
                        let msg = evaluated_args
                            .first()
                            .map(ToString::to_string)
                            .unwrap_or_default();
                        let cause_val = evaluated_args.get(1).cloned().unwrap_or(Value::Void);
                        let err_obj = self.build_error_object("Error", msg, String::new(), &[]);
                        if let Value::Object(ref inst) = err_obj {
                            lock_unpoison(inst)
                                .fields
                                .insert("cause".to_string(), cause_val);
                        }
                        return Ok(err_obj);
                    }

                    // Check for static Task calls
                    if obj_name == "Task" {
                        match member.as_str() {
                            "spawn" => {
                                let fn_val = evaluated_args.first().cloned().unwrap_or(Value::Void);
                                let (mut sub_interp, task_guard) =
                                    self.spawn_worker_interpreter("Task.spawn".to_string());
                                let task_args: Vec<Value> =
                                    evaluated_args.iter().skip(1).cloned().collect();
                                let handle = crate::value::spawn_bounded_task_thread(
                                    "syntra-task",
                                    move || {
                                        let _task_guard = task_guard;
                                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                                            || match fn_val {
                                                Value::Lambda { .. } => {
                                                    sub_interp.record_fn_enter("Task.spawn");
                                                    let r = sub_interp
                                                        .invoke_lambda(
                                                            &fn_val,
                                                            task_args,
                                                            Span::default(),
                                                        )
                                                        .map_err(|err| {
                                                            sub_interp
                                                                .runtime_error_to_task_error(err)
                                                        });
                                                    sub_interp.record_fn_exit("Task.spawn");
                                                    r
                                                }
                                                _ => Ok(Value::Void),
                                            },
                                        ))
                                        .unwrap_or_else(
                                            |_| {
                                                Err(TaskError::Message(
                                                    "Task execution panicked".to_string(),
                                                ))
                                            },
                                        )
                                    },
                                )
                                .map_err(|message| {
                                    RuntimeError::General {
                                        message,
                                        span: *span,
                                    }
                                })?;
                                return Ok(Value::Task(handle));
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
                                            message: "Channel capacity must be between 1 and 65536"
                                                .to_string(),
                                            span: *span,
                                        })?,
                                    Some(Value::Int(_)) => {
                                        return Err(RuntimeError::General {
                                            message: "Channel capacity must be between 1 and 65536"
                                                .to_string(),
                                            span: *span,
                                        });
                                    }
                                    Some(_) => {
                                        return Err(RuntimeError::General {
                                            message: "Channel capacity must be an integer"
                                                .to_string(),
                                            span: *span,
                                        });
                                    }
                                    None => crate::value::ChannelHandle::DEFAULT_CAPACITY,
                                };
                                return Ok(Value::Channel(crate::value::ChannelHandle::new(
                                    capacity,
                                )));
                            }
                            "select" => {
                                let channels_arg =
                                    evaluated_args.first().cloned().unwrap_or(Value::Void);
                                if let Value::Array(ch_list) = channels_arg {
                                    let channels = ch_list
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                                        .clone();
                                    if channels.is_empty() {
                                        return Ok(Value::Int(-1));
                                    }
                                    loop {
                                        for (idx, ch_val) in channels.iter().enumerate() {
                                            if let Value::Channel(ref ch) = ch_val {
                                                if !ch.state.is_empty()
                                                    || ch
                                                        .state
                                                        .closed
                                                        .load(std::sync::atomic::Ordering::SeqCst)
                                                {
                                                    return Ok(Value::Int(idx as i64));
                                                }
                                            }
                                        }
                                        std::thread::sleep(std::time::Duration::from_millis(1));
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
                                            message:
                                                "ThreadPool worker count must be between 1 and 64"
                                                    .to_string(),
                                            span: *span,
                                        })?,
                                    Some(Value::Int(_)) => {
                                        return Err(RuntimeError::General {
                                            message:
                                                "ThreadPool worker count must be between 1 and 64"
                                                    .to_string(),
                                            span: *span,
                                        });
                                    }
                                    Some(_) => {
                                        return Err(RuntimeError::General {
                                            message: "ThreadPool worker count must be an integer"
                                                .to_string(),
                                            span: *span,
                                        });
                                    }
                                    None => 4,
                                };
                                let pool = crate::value::ThreadPoolHandle::new(workers).map_err(
                                    |message| RuntimeError::General {
                                        message,
                                        span: *span,
                                    },
                                )?;
                                return Ok(Value::ThreadPool(pool));
                            }
                            _ => {
                                return Err(RuntimeError::General {
                                    message: format!("Unknown method 'ThreadPool.{member}'"),
                                    span: *span,
                                });
                            }
                        }
                    }

                    // Check for static TcpListener calls
                    if obj_name == "TcpListener" {
                        match member.as_str() {
                            "serveReactor" => {
                                return Err(RuntimeError::General {
                                            message: "TcpListener.serveReactor is not yet wired to a user HTTP callback; use listenConcurrent() instead".to_string(),
                                            span: *span,
                                        });
                            }
                            "listen" => {
                                let port = match evaluated_args.first() {
                                    Some(Value::Int(p)) => *p as u16,
                                    _ => 8080,
                                };
                                let std_listener = std::net::TcpListener::bind(("127.0.0.1", port))
                                    .or_else(|_| std::net::TcpListener::bind(("0.0.0.0", port)))
                                    .map_err(|e| RuntimeError::General {
                                        message: format!(
                                            "TcpListener failed to bind port {port}: {e}"
                                        ),
                                        span: *span,
                                    })?;
                                let actual_port =
                                    std_listener.local_addr().map(|a| a.port()).unwrap_or(port);
                                std_listener.set_nonblocking(true).map_err(|e| {
                                            RuntimeError::General {
                                                message: format!(
                                                    "TcpListener could not enable interruptible accept: {e}"
                                                ),
                                                span: *span,
                                            }
                                        })?;
                                return Ok(Value::TcpListener(
                                    crate::value::TcpListenerHandle::new(actual_port, std_listener),
                                ));
                            }
                            "bind" => {
                                let host = evaluated_args
                                    .first()
                                    .map(|v| v.to_string())
                                    .unwrap_or_else(|| "0.0.0.0".to_string());
                                let port = match evaluated_args.get(1) {
                                    Some(Value::Int(p)) if (0..=65535).contains(p) => *p as u16,
                                    _ => {
                                        return Err(RuntimeError::General {
                                            message:
                                                "TCP listener port must be between 0 and 65535"
                                                    .to_string(),
                                            span: *span,
                                        });
                                    }
                                };
                                let bind_addr = if host.contains(':') && !host.starts_with('[') {
                                    format!("[{host}]:{port}")
                                } else {
                                    format!("{host}:{port}")
                                };
                                let std_listener = std::net::TcpListener::bind(&bind_addr)
                                    .map_err(|e| RuntimeError::General {
                                        message: format!(
                                            "TcpListener.bind failed for {bind_addr}: {e}"
                                        ),
                                        span: *span,
                                    })?;
                                let actual_port =
                                    std_listener.local_addr().map(|a| a.port()).unwrap_or(port);
                                std_listener.set_nonblocking(true).map_err(|e| {
                                            RuntimeError::General {
                                                message: format!(
                                                    "TcpListener could not enable interruptible accept: {e}"
                                                ),
                                                span: *span,
                                            }
                                        })?;
                                return Ok(Value::TcpListener(
                                    crate::value::TcpListenerHandle::new(actual_port, std_listener),
                                ));
                            }
                            "bindTls" => {
                                let host = evaluated_args
                                    .first()
                                    .map(|v| v.to_string())
                                    .unwrap_or_else(|| "0.0.0.0".to_string());
                                let port = match evaluated_args.get(1) {
                                    Some(Value::Int(p)) if (0..=65535).contains(p) => *p as u16,
                                    _ => {
                                        return Err(RuntimeError::General {
                                            message:
                                                "TLS listener port must be between 0 and 65535"
                                                    .to_string(),
                                            span: *span,
                                        });
                                    }
                                };
                                let cert_path = evaluated_args
                                    .get(2)
                                    .map(|v| v.to_string())
                                    .unwrap_or_default();
                                let key_path = evaluated_args
                                    .get(3)
                                    .map(|v| v.to_string())
                                    .unwrap_or_default();
                                let tls_ctx = std::sync::Arc::new(
                                    crate::tls::TlsServerContext::new(
                                        std::path::Path::new(&cert_path),
                                        std::path::Path::new(&key_path),
                                    )
                                    .map_err(|message| {
                                        RuntimeError::General {
                                            message: format!(
                                                "TcpListener.bindTls failed: {message}"
                                            ),
                                            span: *span,
                                        }
                                    })?,
                                );
                                let bind_addr = if host.contains(':') && !host.starts_with('[') {
                                    format!("[{host}]:{port}")
                                } else {
                                    format!("{host}:{port}")
                                };
                                let std_listener = std::net::TcpListener::bind(&bind_addr)
                                    .map_err(|e| RuntimeError::General {
                                        message: format!(
                                            "TcpListener.bindTls failed for {bind_addr}: {e}"
                                        ),
                                        span: *span,
                                    })?;
                                let actual_port =
                                    std_listener.local_addr().map(|a| a.port()).unwrap_or(port);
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
                            "listenTls" => {
                                let port = match evaluated_args.first() {
                                    Some(Value::Int(p)) if *p >= 0 && *p <= 65535 => *p as u16,
                                    _ => {
                                        return Err(RuntimeError::General {
                                            message:
                                                "TLS listener port must be between 0 and 65535"
                                                    .to_string(),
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
                                let tls_ctx = std::sync::Arc::new(
                                    crate::tls::TlsServerContext::new(
                                        std::path::Path::new(&cert_path),
                                        std::path::Path::new(&key_path),
                                    )
                                    .map_err(|message| {
                                        RuntimeError::General {
                                            message: format!(
                                                "TcpListener.listenTls failed: {message}"
                                            ),
                                            span: *span,
                                        }
                                    })?,
                                );
                                let std_listener = std::net::TcpListener::bind(("127.0.0.1", port))
                                    .or_else(|_| std::net::TcpListener::bind(("0.0.0.0", port)))
                                    .map_err(|e| RuntimeError::General {
                                        message: format!(
                                            "TcpListener.listenTls failed to bind port {port}: {e}"
                                        ),
                                        span: *span,
                                    })?;
                                let actual_port =
                                    std_listener.local_addr().map(|a| a.port()).unwrap_or(port);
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
                                    message: format!("Unknown method 'TcpListener.{member}'"),
                                    span: *span,
                                });
                            }
                        }
                    }

                    // Check for static TcpStream calls
                    if obj_name == "TcpStream" {
                        match member.as_str() {
                            "connect" => {
                                use std::net::ToSocketAddrs;
                                use std::time::Duration;

                                let host = evaluated_args
                                    .first()
                                    .map(|v| v.to_string())
                                    .unwrap_or_else(|| "127.0.0.1".to_string());
                                let port = match evaluated_args.get(1) {
                                    Some(Value::Int(p)) if *p >= 1 && *p <= 65535 => *p as u16,
                                    Some(Value::Int(_)) => {
                                        return Err(RuntimeError::General {
                                            message:
                                                "TCP destination port must be between 1 and 65535"
                                                    .to_string(),
                                            span: *span,
                                        });
                                    }
                                    _ => 80,
                                };
                                let addr = if host.contains(':') && !host.starts_with('[') {
                                    format!("[{host}]:{port}")
                                } else {
                                    format!("{host}:{port}")
                                };
                                let addrs: Vec<_> = addr
                                    .to_socket_addrs()
                                    .map_err(|e| RuntimeError::General {
                                        message: format!("TcpStream failed to resolve {addr}: {e}"),
                                        span: *span,
                                    })?
                                    .collect();
                                if addrs.is_empty() {
                                    return Err(RuntimeError::General {
                                        message: format!(
                                            "TcpStream resolved no addresses for {addr}"
                                        ),
                                        span: *span,
                                    });
                                }
                                let mut connected = None;
                                let mut last_err = None;
                                for sock_addr in addrs {
                                    match std::net::TcpStream::connect_timeout(
                                        &sock_addr,
                                        Duration::from_secs(10),
                                    ) {
                                        Ok(s) => {
                                            connected = Some(s);
                                            break;
                                        }
                                        Err(e) => last_err = Some(e),
                                    }
                                }
                                let std_stream =
                                    connected.ok_or_else(|| RuntimeError::General {
                                        message: format!(
                                            "TcpStream failed to connect to {addr}: {}",
                                            last_err
                                                .map(|e| e.to_string())
                                                .unwrap_or_else(|| "unknown error".to_string())
                                        ),
                                        span: *span,
                                    })?;
                                let _ = std_stream.set_read_timeout(Some(Duration::from_secs(15)));
                                let _ = std_stream.set_write_timeout(Some(Duration::from_secs(15)));
                                let _ = std_stream.set_nodelay(true);
                                return Ok(Value::TcpStream(crate::value::TcpStreamHandle::new(
                                    std_stream,
                                )));
                            }
                            "connectTls" | "connectTlsWithCa" => {
                                let host = evaluated_args
                                    .first()
                                    .map(|v| v.to_string())
                                    .unwrap_or_default();
                                let port = match evaluated_args.get(1) {
                                    Some(Value::Int(p)) if *p >= 1 && *p <= 65535 => *p as u16,
                                    _ => {
                                        return Err(RuntimeError::General {
                                            message:
                                                "TLS destination port must be between 1 and 65535"
                                                    .to_string(),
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
                                .map_err(|message| {
                                    RuntimeError::General {
                                        message: format!("TcpStream.{member} failed: {message}"),
                                        span: *span,
                                    }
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
                                    Some(Value::Int(n)) if *n > 0 => {
                                        usize::try_from(*n).map_err(|_| RuntimeError::General {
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
                                            message: "Arena capacity must be an integer"
                                                .to_string(),
                                            span: *span,
                                        });
                                    }
                                    None => 65536,
                                };
                                return Ok(Value::Arena(crate::value::ArenaHandle::new(cap)));
                            }
                            "scoped" => {
                                let callback = evaluated_args.first().ok_or_else(|| {
                                    RuntimeError::General {
                                        message: "Arena.scoped requires a callback function"
                                            .to_string(),
                                        span: *span,
                                    }
                                })?;
                                let arena_handle = crate::value::ArenaHandle::new(65536);
                                let arena_val = Value::Arena(arena_handle.clone());
                                let res = self.invoke_lambda(callback, vec![arena_val], *span);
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
                                let parsed = parse_json_value(&json_str).map_err(|message| {
                                    RuntimeError::General {
                                        message: format!("Json.parse failed: {message}"),
                                        span: *span,
                                    }
                                })?;
                                return Ok(parsed);
                            }
                            "parseArray" => {
                                let json_str = match evaluated_args.first() {
                                    Some(Value::String(s)) => s.clone(),
                                    Some(other) => other.to_string(),
                                    None => "".to_string(),
                                };
                                let parsed = parse_json_value(&json_str).map_err(|message| {
                                    RuntimeError::General {
                                        message: format!("Json.parseArray failed: {message}"),
                                        span: *span,
                                    }
                                })?;
                                if matches!(parsed, Value::Array(_)) {
                                    return Ok(parsed);
                                }
                                return Err(RuntimeError::General {
                                    message: "Json.parseArray requires a root JSON array"
                                        .to_string(),
                                    span: *span,
                                });
                            }
                            "parseValue" => {
                                let json_str = match evaluated_args.first() {
                                    Some(Value::String(s)) => s.clone(),
                                    Some(other) => other.to_string(),
                                    None => "".to_string(),
                                };
                                let parsed = parse_json_value(&json_str).map_err(|message| {
                                    RuntimeError::General {
                                        message: format!("Json.parseValue failed: {message}"),
                                        span: *span,
                                    }
                                })?;
                                let kind = match &parsed {
                                    Value::Int(_) => "int",
                                    Value::Float(_) => "float",
                                    Value::Bool(_) => "bool",
                                    Value::String(_) => "string",
                                    Value::Array(_) => "array",
                                    Value::Map(_) => "object",
                                    Value::Void => "null",
                                    _ => "null",
                                };
                                let mut env = HashMap::new();
                                env.insert("kind".to_string(), Value::String(kind.to_string()));
                                env.insert("value".to_string(), parsed);
                                return Ok(Value::Map(Arc::new(Mutex::new(env))));
                            }
                            "stringify" => {
                                let val = evaluated_args.first().unwrap_or(&Value::Void);
                                let json = json_stringify(val).map_err(|message| {
                                    RuntimeError::General {
                                        message: format!("Json.stringify failed: {message}"),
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
                                    Value::Object(obj) => obj
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                                        .class_name
                                        .clone(),
                                    _ => target.to_string(),
                                };
                                return Ok(Value::String(self.generate_class_schema(&class_name)));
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
                        self.update_top_frame_span(*span);
                        return match self.call_function(&func, evaluated_args) {
                            Ok(val) => Ok(val),
                            Err(ControlFlow::Return(val)) => Ok(val),
                            Err(other) => Err(other.into_unexpected_error()),
                        };
                    }
                    if let Some(ext) = self.extern_funcs.get(&ns_fn_name).cloned() {
                        return crate::ffi::invoke_extern_func(&ext, &evaluated_args).map_err(
                            |msg| RuntimeError::General {
                                message: msg,
                                span: *span,
                            },
                        );
                    }

                    // Check user-defined enum variant constructors & static methods
                    if self.get_variable(obj_name).is_none() && self.enums.contains_key(obj_name) {
                        return self.eval_enum_call(obj_name, member, evaluated_args, *span);
                    }

                    // Check user-defined class static methods
                    if let Some(cls) = self.classes.get(obj_name).cloned() {
                        for m in &cls.members {
                            if let ClassMember::Method(method) = m {
                                if method.func.name == *member && method.is_static {
                                    self.update_top_frame_span(*span);
                                    let prev_cls =
                                        self.current_method_class.replace(cls.name.clone());
                                    let call_res = self.call_function(&method.func, evaluated_args);
                                    self.current_method_class = prev_cls;
                                    return match call_res {
                                        Ok(val) => Ok(val),
                                        Err(ControlFlow::Return(val)) => Ok(val),
                                        Err(other) => Err(other.into_unexpected_error()),
                                    };
                                }
                            }
                        }
                    }
                }

                // Qualified/aliased static methods (`a.Client.label()`) and nested namespaces (`a.Util.fn()`)
                if let Some((root_name, chain_name)) = Self::extract_dotted_ident_chain(object) {
                    if self.get_variable(&root_name).is_none() {
                        let ns_fn_name = format!("{chain_name}_{member}");
                        if let Some(func) = self.functions.get(&ns_fn_name).cloned() {
                            self.update_top_frame_span(*span);
                            return match self.call_function(&func, evaluated_args) {
                                Ok(val) => Ok(val),
                                Err(ControlFlow::Return(val)) => Ok(val),
                                Err(other) => Err(other.into_unexpected_error()),
                            };
                        }
                        if let Some(ext) = self.extern_funcs.get(&ns_fn_name).cloned() {
                            return crate::ffi::invoke_extern_func(&ext, &evaluated_args).map_err(
                                |msg| RuntimeError::General {
                                    message: msg,
                                    span: *span,
                                },
                            );
                        }
                        if self.enums.contains_key(&chain_name) {
                            return self.eval_enum_call(&chain_name, member, evaluated_args, *span);
                        }
                        if let Some(cls) = self.classes.get(&chain_name).cloned() {
                            for m in &cls.members {
                                if let ClassMember::Method(method) = m {
                                    if method.func.name == *member && method.is_static {
                                        self.update_top_frame_span(*span);
                                        let prev_cls =
                                            self.current_method_class.replace(cls.name.clone());
                                        let call_res =
                                            self.call_function(&method.func, evaluated_args);
                                        self.current_method_class = prev_cls;
                                        return match call_res {
                                            Ok(val) => Ok(val),
                                            Err(ControlFlow::Return(val)) => Ok(val),
                                            Err(other) => Err(other.into_unexpected_error()),
                                        };
                                    }
                                }
                            }
                        }
                    }
                }

                let obj_val = self.eval_expr(object)?;

                if let Value::String(s) = &obj_val {
                    match member.as_str() {
                        "length" | "len" => return Ok(Value::Int(s.chars().count() as i64)),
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
                            let idx = s
                                .find(&sub)
                                .map(|byte_pos| s[..byte_pos].chars().count() as i64)
                                .unwrap_or(-1);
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
                                arr.lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                                    .push(val.clone());
                            }
                            return Ok(Value::Int(
                                arr.lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                                    .len() as i64,
                            ));
                        }
                        "get" => {
                            let [Value::Int(index)] = evaluated_args.as_slice() else {
                                return Err(RuntimeError::General {
                                    message: "Array.get(index) expects exactly one integer index"
                                        .to_string(),
                                    span: *span,
                                });
                            };
                            let values = arr
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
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
                        "getOrNull" => {
                            let [Value::Int(index)] = evaluated_args.as_slice() else {
                                return Err(RuntimeError::General {
                                    message:
                                        "Array.getOrNull(index) expects exactly one integer index"
                                            .to_string(),
                                    span: *span,
                                });
                            };
                            let values = arr
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            if *index < 0 || (*index as usize) >= values.len() {
                                return Ok(Value::Null);
                            }
                            return Ok(values[*index as usize].clone());
                        }
                        "firstOrNull" => {
                            let values = arr
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            return Ok(values.first().cloned().unwrap_or(Value::Null));
                        }
                        "lastOrNull" => {
                            let values = arr
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            return Ok(values.last().cloned().unwrap_or(Value::Null));
                        }
                        "length" | "len" => {
                            return Ok(Value::Int(
                                arr.lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                                    .len() as i64,
                            ))
                        }
                        "isEmpty" => {
                            return Ok(Value::Bool(
                                arr.lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                                    .is_empty(),
                            ))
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
                            let fn_val = evaluated_args.first().cloned().unwrap_or(Value::Void);
                            let elements = arr
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .clone();
                            let mut mapped = Vec::new();
                            for elem in elements {
                                mapped.push(self.invoke_lambda(&fn_val, vec![elem], *span)?);
                            }
                            return Ok(Value::Array(Arc::new(Mutex::new(mapped))));
                        }
                        "filter" => {
                            let fn_val = evaluated_args.first().cloned().unwrap_or(Value::Void);
                            let elements = arr
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .clone();
                            let mut filtered = Vec::new();
                            for elem in elements {
                                let res = self.invoke_lambda(&fn_val, vec![elem.clone()], *span)?;
                                if res.is_truthy() {
                                    filtered.push(elem);
                                }
                            }
                            return Ok(Value::Array(Arc::new(Mutex::new(filtered))));
                        }
                        "reduce" => {
                            let fn_val = evaluated_args.first().cloned().unwrap_or(Value::Void);
                            let mut acc = evaluated_args.get(1).cloned().unwrap_or(Value::Void);
                            let elements = arr
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .clone();
                            for elem in elements {
                                acc = self.invoke_lambda(&fn_val, vec![acc, elem], *span)?;
                            }
                            return Ok(acc);
                        }
                        "forEach" => {
                            let fn_val = evaluated_args.first().cloned().unwrap_or(Value::Void);
                            let elements = arr
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .clone();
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
                            map.lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .insert(k, v);
                            return Ok(Value::Void);
                        }
                        "get" => {
                            let k = match evaluated_args.first() {
                                Some(Value::String(s)) => s.clone(),
                                Some(other) => other.to_string(),
                                None => "".to_string(),
                            };
                            let val = map
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .get(&k)
                                .cloned()
                                .unwrap_or(Value::Void);
                            return Ok(val);
                        }
                        "getOrNull" => {
                            let k = match evaluated_args.first() {
                                Some(Value::String(s)) => s.clone(),
                                Some(other) => other.to_string(),
                                None => "".to_string(),
                            };
                            let val = map
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .get(&k)
                                .cloned()
                                .unwrap_or(Value::Null);
                            return Ok(val);
                        }
                        "has" => {
                            let k = match evaluated_args.first() {
                                Some(Value::String(s)) => s.clone(),
                                Some(other) => other.to_string(),
                                None => "".to_string(),
                            };
                            return Ok(Value::Bool(
                                map.lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                                    .contains_key(&k),
                            ));
                        }
                        "remove" | "delete" => {
                            let k = match evaluated_args.first() {
                                Some(Value::String(s)) => s.clone(),
                                Some(other) => other.to_string(),
                                None => "".to_string(),
                            };
                            let removed = map
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .remove(&k)
                                .is_some();
                            return Ok(Value::Bool(removed));
                        }
                        "len" | "size" => {
                            return Ok(Value::Int(
                                map.lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                                    .len() as i64,
                            ));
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
                            let vals: Vec<Value> = map
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .values()
                                .cloned()
                                .collect();
                            return Ok(Value::Array(Arc::new(Mutex::new(vals))));
                        }
                        "clear" => {
                            map.lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .clear();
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
                            Err(err) => {
                                return Err(self.task_error_to_runtime_error(err, *span));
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
                            let val = evaluated_args.first().cloned().unwrap_or(Value::Void);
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
                            let val = evaluated_args.first().cloned().unwrap_or(Value::Void);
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
                                    message:
                                        "ThreadPool.submit requires at least a function argument"
                                            .to_string(),
                                    span: *span,
                                });
                            }
                            let fn_val = evaluated_args[0].clone();
                            let task_arg = evaluated_args.get(1).cloned();
                            let shared: Arc<(Mutex<Option<crate::value::TaskResult>>, Condvar)> =
                                Arc::new((Mutex::new(None), Condvar::new()));
                            let shared_clone = Arc::clone(&shared);

                            let mut sub_interp = self.clone();
                            let job = Box::new(move || {
                                let result =
                                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                        match fn_val {
                                            Value::Lambda { .. } => {
                                                let args =
                                                    task_arg.map(|a| vec![a]).unwrap_or_default();
                                                sub_interp
                                                    .invoke_lambda(&fn_val, args, Span::default())
                                                    .map_err(|err| {
                                                        sub_interp.runtime_error_to_task_error(err)
                                                    })
                                            }
                                            _ => Ok(Value::Void),
                                        }
                                    }))
                                    .unwrap_or_else(|_| {
                                        Err(TaskError::Message(
                                            "Task execution panicked".to_string(),
                                        ))
                                    });
                                crate::value::publish_task_result(&shared_clone, result);
                            });

                            pool.try_submit(job)
                                .map_err(|message| RuntimeError::General {
                                    message,
                                    span: *span,
                                })?;
                            return Ok(Value::Task(crate::value::TaskHandle::new_pool(
                                shared,
                                pool.clone(),
                            )));
                        }
                        "trySubmit" => {
                            if evaluated_args.is_empty() {
                                return Err(RuntimeError::General {
                                    message:
                                        "ThreadPool.trySubmit requires at least a function argument"
                                            .to_string(),
                                    span: *span,
                                });
                            }
                            let fn_val = evaluated_args[0].clone();
                            let task_arg = evaluated_args.get(1).cloned();
                            let shared: Arc<(Mutex<Option<crate::value::TaskResult>>, Condvar)> =
                                Arc::new((Mutex::new(None), Condvar::new()));
                            let shared_clone = Arc::clone(&shared);
                            let mut sub_interp = self.clone();
                            let job = Box::new(move || {
                                let result =
                                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                        match fn_val {
                                            Value::Lambda { .. } => {
                                                let args =
                                                    task_arg.map(|a| vec![a]).unwrap_or_default();
                                                sub_interp
                                                    .invoke_lambda(&fn_val, args, Span::default())
                                                    .map_err(|err| {
                                                        sub_interp.runtime_error_to_task_error(err)
                                                    })
                                            }
                                            _ => Ok(Value::Void),
                                        }
                                    }))
                                    .unwrap_or_else(|_| {
                                        Err(TaskError::Message(
                                            "Task execution panicked".to_string(),
                                        ))
                                    });
                                crate::value::publish_task_result(&shared_clone, result);
                            });
                            return Ok(Value::Bool(pool.try_submit(job).is_ok()));
                        }
                        "shutdown" => {
                            pool.shutdown();
                            return Ok(Value::Void);
                        }
                        "workers" => {
                            return Ok(Value::Int(pool.workers() as i64));
                        }
                        _ => {
                            return Err(RuntimeError::General {
                                message: format!("Method '{member}' not found on ThreadPool"),
                                span: *span,
                            });
                        }
                    }
                }

                if let Value::TcpListener(ref lh) = obj_val {
                    match member.as_str() {
                        "accept" | "acceptRaw" => {
                            let perform_tls = member == "accept";
                            let listener = {
                                let lock = lh
                                    .listener
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                                lock.as_ref()
                                    .map(|listener| listener.try_clone())
                                    .transpose()
                                    .map_err(|e| RuntimeError::General {
                                        message: format!("TcpListener.{member} failed: {e}"),
                                        span: *span,
                                    })?
                            };
                            let Some(listener) = listener else {
                                return Err(RuntimeError::General {
                                    message: "TcpListener is closed".to_string(),
                                    span: *span,
                                });
                            };
                            // On Windows, TcpListener::try_clone() duplicates the socket handle
                            // without preserving FIONBIO non-blocking mode. Re-enable non-blocking
                            // on the cloned handle so TcpListener.close() reliably interrupts accept.
                            let _ = listener.set_nonblocking(true);
                            loop {
                                if lh.closed.load(Ordering::SeqCst) {
                                    return Err(RuntimeError::General {
                                        message: "TcpListener is closed".to_string(),
                                        span: *span,
                                    });
                                }
                                match listener.accept() {
                                    Ok((stream, _)) => {
                                        let _ = stream.set_nonblocking(false);
                                        let _ = stream.set_nodelay(true);
                                        if perform_tls {
                                            if let Some(ref tls_ctx) = lh.tls_server_ctx {
                                                let _ = stream.set_read_timeout(Some(
                                                    std::time::Duration::from_secs(10),
                                                ));
                                                let _ = stream.set_write_timeout(Some(
                                                    std::time::Duration::from_secs(10),
                                                ));
                                                let raw_clone = stream.try_clone().ok();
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
                                                if let Some(ref raw) = raw_clone {
                                                    let _ = raw.set_read_timeout(Some(
                                                        std::time::Duration::from_secs(2),
                                                    ));
                                                    let _ = raw.set_write_timeout(Some(
                                                        std::time::Duration::from_secs(5),
                                                    ));
                                                }
                                                return Ok(Value::TcpStream(
                                                    crate::value::TcpStreamHandle::new_tls(
                                                        tls_stream,
                                                    ),
                                                ));
                                            }
                                        }
                                        let _ = stream.set_read_timeout(Some(
                                            std::time::Duration::from_secs(2),
                                        ));
                                        let _ = stream.set_write_timeout(Some(
                                            std::time::Duration::from_secs(5),
                                        ));
                                        return Ok(Value::TcpStream(
                                            crate::value::TcpStreamHandle::new(stream),
                                        ));
                                    }
                                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                                        std::thread::sleep(std::time::Duration::from_millis(10));
                                    }
                                    Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
                                    Err(e) => {
                                        return Err(RuntimeError::General {
                                            message: format!("TcpListener.accept failed: {e}"),
                                            span: *span,
                                        });
                                    }
                                }
                            }
                        }
                        "port" => {
                            return Ok(Value::Int(lh.port as i64));
                        }
                        "setNonBlocking" => {
                            let enabled = matches!(evaluated_args.first(), Some(Value::Bool(true)));
                            lh.set_nonblocking(enabled).map_err(|message| {
                                RuntimeError::General {
                                    message,
                                    span: *span,
                                }
                            })?;
                            return Ok(Value::Void);
                        }
                        "tryAccept" => {
                            if lh.closed.load(Ordering::SeqCst) {
                                return Err(RuntimeError::General {
                                    message: "TcpListener is closed".to_string(),
                                    span: *span,
                                });
                            }
                            let accept_res = {
                                let lock = lh
                                    .listener
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                                let Some(ref listener) = *lock else {
                                    return Err(RuntimeError::General {
                                        message: "TcpListener is closed".to_string(),
                                        span: *span,
                                    });
                                };
                                listener.accept()
                            };
                            match accept_res {
                                Ok((stream, _)) => {
                                    let _ = stream.set_nodelay(true);
                                    let _ = stream.set_nonblocking(true);
                                    return Ok(Value::TcpStream(
                                        crate::value::TcpStreamHandle::new(stream),
                                    ));
                                }
                                Err(e)
                                    if matches!(
                                        e.kind(),
                                        std::io::ErrorKind::WouldBlock
                                            | std::io::ErrorKind::Interrupted
                                    ) =>
                                {
                                    return Ok(Value::Null);
                                }
                                Err(e) => {
                                    return Err(RuntimeError::General {
                                        message: format!("TcpListener.tryAccept failed: {e}"),
                                        span: *span,
                                    });
                                }
                            }
                        }
                        "close" => {
                            lh.closed.store(true, Ordering::SeqCst);
                            let mut lock = lh
                                .listener
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            *lock = None;
                            return Ok(Value::Void);
                        }
                        _ => {
                            return Err(RuntimeError::General {
                                message: format!("Method '{member}' not found on TcpListener"),
                                span: *span,
                            });
                        }
                    }
                }

                if let Value::TcpStream(ref sh) = obj_val {
                    match member.as_str() {
                        "read" => {
                            let max_len = match evaluated_args.first() {
                                Some(Value::Int(n)) if *n > 0 => {
                                    usize::try_from(*n).unwrap_or(65536).min(16 * 1024 * 1024)
                                }
                                _ => 65536,
                            };
                            let _read_guard = sh
                                .read_lock
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            let mut stream =
                                sh.try_clone_stream().map_err(|e| RuntimeError::General {
                                    message: format!("TcpStream.read failed: {e}"),
                                    span: *span,
                                })?;
                            use std::io::Read;
                            let mut buf = vec![0u8; max_len];
                            match stream.read(&mut buf) {
                                Ok(n) => {
                                    sh.last_read_timed_out.store(false, Ordering::SeqCst);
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
                                    sh.last_read_timed_out.store(true, Ordering::SeqCst);
                                    return Ok(Value::String(String::new()));
                                }
                                Err(e) => {
                                    sh.last_read_timed_out.store(false, Ordering::SeqCst);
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
                                    message: "TcpStream.write exceeds the 16 MiB per-call limit"
                                        .to_string(),
                                    span: *span,
                                });
                            }
                            let _write_guard = sh
                                .write_lock
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            let mut stream =
                                sh.try_clone_stream().map_err(|e| RuntimeError::General {
                                    message: format!("TcpStream.write failed: {e}"),
                                    span: *span,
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
                        "setReadTimeout" => {
                            let ms = match evaluated_args.first() {
                                Some(Value::Int(i)) => *i,
                                _ => -1,
                            };
                            sh.set_read_timeout(ms)
                                .map_err(|message| RuntimeError::General {
                                    message,
                                    span: *span,
                                })?;
                            return Ok(Value::Void);
                        }
                        "setWriteTimeout" => {
                            let ms = match evaluated_args.first() {
                                Some(Value::Int(i)) => *i,
                                _ => -1,
                            };
                            sh.set_write_timeout(ms)
                                .map_err(|message| RuntimeError::General {
                                    message,
                                    span: *span,
                                })?;
                            return Ok(Value::Void);
                        }
                        "peerAddr" => {
                            return Ok(Value::String(sh.peer_addr()));
                        }
                        "localAddr" => {
                            return Ok(Value::String(sh.local_addr()));
                        }
                        "lastReadTimedOut" => {
                            return Ok(Value::Bool(sh.last_read_timed_out.load(Ordering::SeqCst)));
                        }
                        "setNonBlocking" => {
                            let enabled = matches!(evaluated_args.first(), Some(Value::Bool(true)));
                            sh.set_nonblocking(enabled).map_err(|message| {
                                RuntimeError::General {
                                    message,
                                    span: *span,
                                }
                            })?;
                            return Ok(Value::Void);
                        }
                        "tryReadBytes" => {
                            let max_len = match evaluated_args.first() {
                                Some(Value::Int(n)) if *n > 0 => {
                                    usize::try_from(*n).unwrap_or(65536).min(16 * 1024 * 1024)
                                }
                                _ => 65536,
                            };
                            match sh.try_read_bytes(max_len) {
                                Ok(Some(bytes)) => {
                                    let vals: Vec<Value> =
                                        bytes.into_iter().map(|b| Value::Int(b as i64)).collect();
                                    return Ok(Value::Array(Arc::new(Mutex::new(vals))));
                                }
                                Ok(None) => return Ok(Value::Null),
                                Err(message) => {
                                    return Err(RuntimeError::General {
                                        message,
                                        span: *span,
                                    });
                                }
                            }
                        }
                        "tryWriteBytes" => {
                            let offset = match evaluated_args.get(1) {
                                Some(Value::Int(i)) if *i >= 0 => *i as usize,
                                _ => 0,
                            };
                            let req_len = match evaluated_args.get(2) {
                                Some(Value::Int(i)) if *i >= 0 => Some(*i as usize),
                                _ => None,
                            };
                            let slice_bytes: Vec<u8> = match evaluated_args.first() {
                                Some(Value::Array(arr)) => {
                                    let guard = arr
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                                    if offset >= guard.len() {
                                        Vec::new()
                                    } else {
                                        let avail = guard.len() - offset;
                                        let take = req_len
                                            .unwrap_or(avail)
                                            .min(avail)
                                            .min(16 * 1024 * 1024);
                                        guard[offset..offset + take]
                                            .iter()
                                            .map(|v| match v {
                                                Value::Int(i) => (*i & 0xFF) as u8,
                                                _ => 0u8,
                                            })
                                            .collect()
                                    }
                                }
                                _ => Vec::new(),
                            };
                            let written = sh.try_write_bytes(&slice_bytes).map_err(|message| {
                                RuntimeError::General {
                                    message,
                                    span: *span,
                                }
                            })?;
                            return Ok(Value::Int(written as i64));
                        }
                        "tryWrite" => {
                            let data = evaluated_args
                                .first()
                                .map(|v| v.to_string())
                                .unwrap_or_default();
                            let offset = match evaluated_args.get(1) {
                                Some(Value::Int(i)) if *i >= 0 => *i as usize,
                                _ => 0,
                            };
                            let bytes = data.as_bytes();
                            if offset >= bytes.len() {
                                return Ok(Value::Int(0));
                            }
                            let end = (offset + 16 * 1024 * 1024).min(bytes.len());
                            let written =
                                sh.try_write_bytes(&bytes[offset..end]).map_err(|message| {
                                    RuntimeError::General {
                                        message,
                                        span: *span,
                                    }
                                })?;
                            return Ok(Value::Int(written as i64));
                        }
                        "startAcceptTls" => {
                            let cert_path = evaluated_args
                                .first()
                                .map(|a| a.to_string())
                                .unwrap_or_default();
                            let key_path = evaluated_args
                                .get(1)
                                .map(|a| a.to_string())
                                .unwrap_or_default();
                            let code = sh
                                .start_accept_tls(
                                    std::path::Path::new(&cert_path),
                                    std::path::Path::new(&key_path),
                                )
                                .map_err(|message| RuntimeError::General {
                                    message: format!("TcpStream.startAcceptTls failed: {message}"),
                                    span: *span,
                                })?;
                            return Ok(Value::Int(code));
                        }
                        "stepTlsHandshake" => {
                            let code = sh.step_tls_handshake().map_err(|message| {
                                RuntimeError::General {
                                    message: format!(
                                        "TcpStream.stepTlsHandshake failed: {message}"
                                    ),
                                    span: *span,
                                }
                            })?;
                            return Ok(Value::Int(code));
                        }
                        "tlsPendingInterest" => {
                            return Ok(Value::Int(sh.tls_pending_interest()));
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
                        "readWsFrame"
                        | "readWsClientFrame"
                        | "readWsBinaryFrame"
                        | "readWsFrameBytes"
                        | "readWsClientBinaryFrame" => {
                            struct LockedWsStream<'a, S> {
                                inner: S,
                                write_lock: &'a Mutex<()>,
                            }
                            impl<S: std::io::Read> std::io::Read for LockedWsStream<'_, S> {
                                fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                                    self.inner.read(buf)
                                }
                            }
                            impl<S: std::io::Write> std::io::Write for LockedWsStream<'_, S> {
                                fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                                    let _w = self
                                        .write_lock
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                                    self.inner.write(buf)
                                }
                                fn flush(&mut self) -> std::io::Result<()> {
                                    let _w = self
                                        .write_lock
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                                    self.inner.flush()
                                }
                            }
                            let _read_guard = sh
                                .read_lock
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            let stream =
                                sh.try_clone_stream().map_err(|e| RuntimeError::General {
                                    message: format!("TcpStream.{member} failed: {e}"),
                                    span: *span,
                                })?;
                            let mut locked = LockedWsStream {
                                inner: stream,
                                write_lock: &sh.write_lock,
                            };
                            match member.as_str() {
                                "readWsFrame" => {
                                    match crate::websocket::read_websocket_frame(&mut locked) {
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
                                "readWsClientFrame" => {
                                    match crate::websocket::read_websocket_client_frame(&mut locked)
                                    {
                                        Ok(Some(text)) => return Ok(Value::String(text)),
                                        Ok(None) => return Ok(Value::String(String::new())),
                                        Err(e) => {
                                            return Err(RuntimeError::General {
                                                message: format!(
                                                    "TcpStream.readWsClientFrame failed: {e}"
                                                ),
                                                span: *span,
                                            });
                                        }
                                    }
                                }
                                "readWsBinaryFrame" | "readWsFrameBytes" => {
                                    match crate::websocket::read_websocket_binary_frame(&mut locked)
                                    {
                                        Ok(Some(bytes)) => {
                                            let arr: Vec<Value> = bytes
                                                .into_iter()
                                                .map(|b| Value::Int(i64::from(b)))
                                                .collect();
                                            return Ok(Value::Array(Arc::new(Mutex::new(arr))));
                                        }
                                        Ok(None) => {
                                            return Ok(Value::Array(Arc::new(Mutex::new(
                                                Vec::new(),
                                            ))));
                                        }
                                        Err(e) => {
                                            return Err(RuntimeError::General {
                                                message: format!("TcpStream.{member} failed: {e}"),
                                                span: *span,
                                            });
                                        }
                                    }
                                }
                                _ => {
                                    match crate::websocket::read_websocket_client_binary_frame(
                                        &mut locked,
                                    ) {
                                        Ok(Some(bytes)) => {
                                            let arr: Vec<Value> = bytes
                                                .into_iter()
                                                .map(|b| Value::Int(i64::from(b)))
                                                .collect();
                                            return Ok(Value::Array(Arc::new(Mutex::new(arr))));
                                        }
                                        Ok(None) => {
                                            return Ok(Value::Array(Arc::new(Mutex::new(
                                                Vec::new(),
                                            ))));
                                        }
                                        Err(e) => {
                                            return Err(RuntimeError::General {
                                                message: format!(
                                                    "TcpStream.readWsClientBinaryFrame failed: {e}"
                                                ),
                                                span: *span,
                                            });
                                        }
                                    }
                                }
                            }
                        }
                        "readBytes" => {
                            let max_len = match evaluated_args.first() {
                                Some(Value::Int(n)) if *n > 0 => {
                                    usize::try_from(*n).unwrap_or(65536).min(16 * 1024 * 1024)
                                }
                                _ => 65536,
                            };
                            let _read_guard = sh
                                .read_lock
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            let mut stream =
                                sh.try_clone_stream().map_err(|e| RuntimeError::General {
                                    message: format!("TcpStream.readBytes failed: {e}"),
                                    span: *span,
                                })?;
                            use std::io::Read;
                            let mut buf = vec![0u8; max_len];
                            match stream.read(&mut buf) {
                                Ok(n) => {
                                    sh.last_read_timed_out.store(false, Ordering::SeqCst);
                                    let arr: Vec<Value> = buf[..n]
                                        .iter()
                                        .map(|&b| Value::Int(i64::from(b)))
                                        .collect();
                                    return Ok(Value::Array(Arc::new(Mutex::new(arr))));
                                }
                                Err(e)
                                    if matches!(
                                        e.kind(),
                                        std::io::ErrorKind::WouldBlock
                                            | std::io::ErrorKind::TimedOut
                                    ) =>
                                {
                                    sh.last_read_timed_out.store(true, Ordering::SeqCst);
                                    return Ok(Value::Array(Arc::new(Mutex::new(Vec::new()))));
                                }
                                Err(e) => {
                                    sh.last_read_timed_out.store(false, Ordering::SeqCst);
                                    return Err(RuntimeError::General {
                                        message: format!("TcpStream.readBytes failed: {e}"),
                                        span: *span,
                                    });
                                }
                            }
                        }
                        "writeBytes" => {
                            let raw: Vec<u8> = match evaluated_args.first() {
                                Some(Value::Array(arr)) => {
                                    let guard = arr
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                                    if guard.len() > 16 * 1024 * 1024 {
                                        return Err(RuntimeError::General {
                                                    message: "TcpStream.writeBytes exceeds the 16 MiB per-call limit".to_string(),
                                                    span: *span,
                                                });
                                    }
                                    guard
                                        .iter()
                                        .map(|v| match v {
                                            Value::Int(i) => (*i & 0xFF) as u8,
                                            _ => 0u8,
                                        })
                                        .collect()
                                }
                                _ => Vec::new(),
                            };
                            let _write_guard = sh
                                .write_lock
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            let mut stream =
                                sh.try_clone_stream().map_err(|e| RuntimeError::General {
                                    message: format!("TcpStream.writeBytes failed: {e}"),
                                    span: *span,
                                })?;
                            use std::io::Write;
                            match stream.write_all(&raw) {
                                Ok(()) => {
                                    let _ = stream.flush();
                                    return Ok(Value::Int(raw.len() as i64));
                                }
                                Err(e) => {
                                    return Err(RuntimeError::General {
                                        message: format!("TcpStream.writeBytes failed: {e}"),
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
                            let _write_guard = sh
                                .write_lock
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            let mut stream =
                                sh.try_clone_stream().map_err(|e| RuntimeError::General {
                                    message: format!("TcpStream.writeWsFrame failed: {e}"),
                                    span: *span,
                                })?;
                            match crate::websocket::write_websocket_frame(&mut stream, &data) {
                                Ok(n) => return Ok(Value::Int(n as i64)),
                                Err(e) => {
                                    return Err(RuntimeError::General {
                                        message: format!("TcpStream.writeWsFrame failed: {e}"),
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
                            let _write_guard = sh
                                .write_lock
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            let mut stream =
                                sh.try_clone_stream().map_err(|e| RuntimeError::General {
                                    message: format!("TcpStream.writeWsClientFrame failed: {e}"),
                                    span: *span,
                                })?;
                            match crate::websocket::write_websocket_client_frame(&mut stream, &data)
                            {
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
                        "writeWsBinaryFrame" | "writeWsClientBinaryFrame" => {
                            let raw: Vec<u8> = match evaluated_args.first() {
                                Some(Value::Array(arr)) => {
                                    let guard = arr
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                                    if guard.len() > 16 * 1024 * 1024 {
                                        return Err(RuntimeError::General {
                                                    message: format!(
                                                        "TcpStream.{member}: binary frame exceeds 16 MiB limit"
                                                    ),
                                                    span: *span,
                                                });
                                    }
                                    guard
                                        .iter()
                                        .map(|v| match v {
                                            Value::Int(i) => (*i & 0xFF) as u8,
                                            _ => 0u8,
                                        })
                                        .collect()
                                }
                                _ => Vec::new(),
                            };
                            let _write_guard = sh
                                .write_lock
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            let mut stream =
                                sh.try_clone_stream().map_err(|e| RuntimeError::General {
                                    message: format!("TcpStream.{member} failed: {e}"),
                                    span: *span,
                                })?;
                            let res = if member == "writeWsClientBinaryFrame" {
                                crate::websocket::write_websocket_client_binary_frame(
                                    &mut stream,
                                    &raw,
                                )
                            } else {
                                crate::websocket::write_websocket_binary_frame(&mut stream, &raw)
                            };
                            match res {
                                Ok(n) => return Ok(Value::Int(n as i64)),
                                Err(e) => {
                                    return Err(RuntimeError::General {
                                        message: format!("TcpStream.{member} failed: {e}"),
                                        span: *span,
                                    });
                                }
                            }
                        }
                        "writeWsPing" => {
                            let data = evaluated_args
                                .first()
                                .map(|a| a.to_string())
                                .unwrap_or_default();
                            let _write_guard = sh
                                .write_lock
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            let mut stream =
                                sh.try_clone_stream().map_err(|e| RuntimeError::General {
                                    message: format!("TcpStream.writeWsPing failed: {e}"),
                                    span: *span,
                                })?;
                            match crate::websocket::write_websocket_ping(&mut stream, &data) {
                                Ok(n) => return Ok(Value::Int(n as i64)),
                                Err(e) => {
                                    return Err(RuntimeError::General {
                                        message: format!("TcpStream.writeWsPing failed: {e}"),
                                        span: *span,
                                    });
                                }
                            }
                        }
                        "writeWsPong" => {
                            let data = evaluated_args
                                .first()
                                .map(|a| a.to_string())
                                .unwrap_or_default();
                            let _write_guard = sh
                                .write_lock
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            let mut stream =
                                sh.try_clone_stream().map_err(|e| RuntimeError::General {
                                    message: format!("TcpStream.writeWsPong failed: {e}"),
                                    span: *span,
                                })?;
                            match crate::websocket::write_websocket_pong(&mut stream, &data) {
                                Ok(n) => return Ok(Value::Int(n as i64)),
                                Err(e) => {
                                    return Err(RuntimeError::General {
                                        message: format!("TcpStream.writeWsPong failed: {e}"),
                                        span: *span,
                                    });
                                }
                            }
                        }
                        "writeWsClose" => {
                            let code = match evaluated_args.first() {
                                Some(Value::Int(c)) => *c,
                                _ => 1000,
                            };
                            let reason = evaluated_args
                                .get(1)
                                .map(|a| a.to_string())
                                .unwrap_or_default();
                            let _write_guard = sh
                                .write_lock
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            let mut stream =
                                sh.try_clone_stream().map_err(|e| RuntimeError::General {
                                    message: format!("TcpStream.writeWsClose failed: {e}"),
                                    span: *span,
                                })?;
                            match crate::websocket::write_websocket_close(
                                &mut stream,
                                code,
                                &reason,
                            ) {
                                Ok(n) => return Ok(Value::Int(n as i64)),
                                Err(e) => {
                                    return Err(RuntimeError::General {
                                        message: format!("TcpStream.writeWsClose failed: {e}"),
                                        span: *span,
                                    });
                                }
                            }
                        }
                        _ => {
                            return Err(RuntimeError::General {
                                message: format!("Method '{member}' not found on TcpStream"),
                                span: *span,
                            });
                        }
                    }
                }

                if let Value::Mutex(ref mtx) = obj_val {
                    match member.as_str() {
                        "lock" => {
                            mtx.lock();
                            return Ok(Value::Void);
                        }
                        "unlock" => {
                            mtx.unlock();
                            return Ok(Value::Void);
                        }
                        "tryLock" => {
                            return Ok(Value::Bool(mtx.try_lock()));
                        }
                        _ => {
                            return Err(RuntimeError::General {
                                message: format!("Method '{member}' not found on Mutex"),
                                span: *span,
                            });
                        }
                    }
                }

                if let Value::IoPoller(ref ph) = obj_val {
                    return Self::eval_iopoller_method(ph, member, &evaluated_args, *span);
                }

                if let Value::AtomicInt(ref atom) = obj_val {
                    match member.as_str() {
                        "load" => {
                            return Ok(Value::Int(atom.value.load(Ordering::SeqCst)));
                        }
                        "store" => {
                            let v = match evaluated_args.first() {
                                Some(Value::Int(i)) => *i,
                                _ => 0,
                            };
                            atom.value.store(v, Ordering::SeqCst);
                            return Ok(Value::Void);
                        }
                        "fetchAdd" => {
                            let d = match evaluated_args.first() {
                                Some(Value::Int(i)) => *i,
                                _ => 0,
                            };
                            return Ok(Value::Int(atom.value.fetch_add(d, Ordering::SeqCst)));
                        }
                        "fetchSub" => {
                            let d = match evaluated_args.first() {
                                Some(Value::Int(i)) => *i,
                                _ => 0,
                            };
                            return Ok(Value::Int(atom.value.fetch_sub(d, Ordering::SeqCst)));
                        }
                        "compareExchange" => {
                            let expected = match evaluated_args.first() {
                                Some(Value::Int(i)) => *i,
                                _ => 0,
                            };
                            let desired = match evaluated_args.get(1) {
                                Some(Value::Int(i)) => *i,
                                _ => 0,
                            };
                            let ok = atom
                                .value
                                .compare_exchange(
                                    expected,
                                    desired,
                                    Ordering::SeqCst,
                                    Ordering::SeqCst,
                                )
                                .is_ok();
                            return Ok(Value::Bool(ok));
                        }
                        _ => {
                            return Err(RuntimeError::General {
                                message: format!("Method '{member}' not found on AtomicInt"),
                                span: *span,
                            });
                        }
                    }
                }

                if let Value::Arena(ref h) = obj_val {
                    match member.as_str() {
                        "alloc" => {
                            let arg = evaluated_args.first().cloned().unwrap_or(Value::Void);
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

                if let Value::Object(ref inst) = obj_val {
                    let cls_name = inst
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .class_name
                        .clone();

                    // Built-in class File instance methods
                    if cls_name == "File" {
                        let path = match inst
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .fields
                            .get("path")
                        {
                            Some(Value::String(s)) => s.clone(),
                            _ => String::new(),
                        };
                        match member.as_str() {
                            "readText" => {
                                let content = std::fs::read_to_string(&path).map_err(|err| {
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
                                        std::io::Write::write_all(&mut f, content.as_bytes())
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
                                let content = std::fs::read_to_string(&path).map_err(|err| {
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
                            let mut inst_lock = inst
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            let m_list = inst_lock
                                .fields
                                .entry("middlewaresList".to_string())
                                .or_insert_with(|| Value::Array(Arc::new(Mutex::new(Vec::new()))));
                            if let Value::Array(ref arr) = m_list {
                                let mut arr_lock = arr
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                                for arg in evaluated_args {
                                    if let Value::Array(ref inner) = arg {
                                        for item in inner
                                            .lock()
                                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                                            .iter()
                                        {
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
                            let mut inst_lock = inst
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            if evaluated_args.len() == 1 {
                                inst_lock
                                    .fields
                                    .insert("responseStatusCode".to_string(), Value::Int(200));
                                let schema_name = match &evaluated_args[0] {
                                    Value::String(s) => s.clone(),
                                    Value::Object(o) => o
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                                        .class_name
                                        .clone(),
                                    other => other.to_string(),
                                };
                                inst_lock.fields.insert(
                                    "responseSchemaName".to_string(),
                                    Value::String(schema_name.clone()),
                                );
                                drop(inst_lock);
                                let schema_json = self.generate_class_schema(&schema_name);
                                inst.lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                                    .fields
                                    .insert(
                                        "responseSchemaJson".to_string(),
                                        Value::String(schema_json),
                                    );
                            } else if evaluated_args.len() == 2 {
                                let code = match &evaluated_args[0] {
                                    Value::Int(n) => *n,
                                    _ => 200,
                                };
                                inst_lock
                                    .fields
                                    .insert("responseStatusCode".to_string(), Value::Int(code));
                                let desc = evaluated_args[1].to_string();
                                inst_lock
                                    .fields
                                    .insert("responseDescription".to_string(), Value::String(desc));
                            } else if evaluated_args.len() >= 3 {
                                let code = match &evaluated_args[0] {
                                    Value::Int(n) => *n,
                                    _ => 200,
                                };
                                inst_lock
                                    .fields
                                    .insert("responseStatusCode".to_string(), Value::Int(code));
                                let schema_name = match &evaluated_args[1] {
                                    Value::String(s) => s.clone(),
                                    Value::Object(o) => o
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                                        .class_name
                                        .clone(),
                                    other => other.to_string(),
                                };
                                inst_lock.fields.insert(
                                    "responseSchemaName".to_string(),
                                    Value::String(schema_name.clone()),
                                );
                                let desc = evaluated_args[2].to_string();
                                inst_lock
                                    .fields
                                    .insert("responseDescription".to_string(), Value::String(desc));
                                drop(inst_lock);
                                let schema_json = self.generate_class_schema(&schema_name);
                                inst.lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                                    .fields
                                    .insert(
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
                                    Value::Object(o) => o
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                                        .class_name
                                        .clone(),
                                    other => other.to_string(),
                                };
                                inst.lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                                    .fields
                                    .insert(
                                        "requestSchemaName".to_string(),
                                        Value::String(schema_name.clone()),
                                    );
                                let schema_json = self.generate_class_schema(&schema_name);
                                inst.lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                                    .fields
                                    .insert(
                                        "requestSchemaJson".to_string(),
                                        Value::String(schema_json),
                                    );
                            }
                            return Ok(Value::Object(inst.clone()));
                        }
                        if member == "tag" {
                            if let Some(val) = evaluated_args.first() {
                                inst.lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                                    .fields
                                    .insert("routeTag".to_string(), Value::String(val.to_string()));
                            }
                            return Ok(Value::Object(inst.clone()));
                        }
                        if member == "summary" {
                            if let Some(val) = evaluated_args.first() {
                                inst.lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                                    .fields
                                    .insert(
                                        "routeSummary".to_string(),
                                        Value::String(val.to_string()),
                                    );
                            }
                            return Ok(Value::Object(inst.clone()));
                        }
                        if member == "description" {
                            if let Some(val) = evaluated_args.first() {
                                inst.lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                                    .fields
                                    .insert(
                                        "routeDescription".to_string(),
                                        Value::String(val.to_string()),
                                    );
                            }
                            return Ok(Value::Object(inst.clone()));
                        }
                    }

                    // Built-in `StackFrame` and `Error` (and subclass) methods
                    if cls_name == "StackFrame" && member == "toString" {
                        let g = lock_unpoison(inst);
                        let func_s = g
                            .fields
                            .get("function")
                            .map(ToString::to_string)
                            .unwrap_or_default();
                        let file_s = g
                            .fields
                            .get("file")
                            .map(ToString::to_string)
                            .unwrap_or_default();
                        let line_n = g
                            .fields
                            .get("line")
                            .map(ToString::to_string)
                            .unwrap_or_else(|| "0".to_string());
                        let col_n = g
                            .fields
                            .get("column")
                            .map(ToString::to_string)
                            .unwrap_or_else(|| "0".to_string());
                        return Ok(Value::String(format!(
                            "at {func_s} ({file_s}:{line_n}:{col_n})"
                        )));
                    }

                    if self.class_inherits_from(&cls_name, "Error") {
                        match member.as_str() {
                            "withCode" => {
                                let code = evaluated_args
                                    .first()
                                    .map(ToString::to_string)
                                    .unwrap_or_default();
                                lock_unpoison(inst)
                                    .fields
                                    .insert("code".to_string(), Value::String(code));
                                return Ok(Value::Object(inst.clone()));
                            }
                            "withCause" => {
                                let cause = evaluated_args.first().cloned().unwrap_or(Value::Void);
                                lock_unpoison(inst)
                                    .fields
                                    .insert("cause".to_string(), cause);
                                return Ok(Value::Object(inst.clone()));
                            }
                            "hasCause" => {
                                let has = matches!(
                                    lock_unpoison(inst).fields.get("cause"),
                                    Some(Value::Object(_))
                                );
                                return Ok(Value::Bool(has));
                            }
                            "toString"
                                if self
                                    .lookup_method_in_hierarchy(&cls_name, "toString")
                                    .is_none() =>
                            {
                                return Ok(Value::String(format_error_object_to_string(
                                    &Value::Object(inst.clone()),
                                )));
                            }
                            _ => {}
                        }
                    }

                    let start_cls = if matches!(object.as_ref(), Expr::Super(_)) {
                        self.current_method_class
                            .as_deref()
                            .unwrap_or(cls_name.as_str())
                            .to_string()
                    } else {
                        cls_name.clone()
                    };
                    let search_cls = if matches!(object.as_ref(), Expr::Super(_)) {
                        self.classes
                            .get(&start_cls)
                            .and_then(|c| c.extends.clone())
                            .unwrap_or(start_cls)
                    } else {
                        start_cls
                    };
                    if let Some((owner_cls, method)) =
                        self.lookup_method_in_hierarchy(&search_cls, member)
                    {
                        self.update_top_frame_span(*span);
                        let prev_instance = self.current_instance.take();
                        let prev_cls = self.current_method_class.replace(owner_cls);
                        self.current_instance = Some(inst.clone());

                        let res = self.call_function(&method.func, evaluated_args);

                        self.current_instance = prev_instance;
                        self.current_method_class = prev_cls;

                        return match res {
                            Ok(val) => Ok(val),
                            Err(ControlFlow::Return(val)) => Ok(val),
                            Err(other) => Err(other.into_unexpected_error()),
                        };
                    }
                    if self.classes.contains_key(&cls_name) {
                        if let Some(val) = inst
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .fields
                            .get(member)
                        {
                            if matches!(val, Value::Lambda { .. }) {
                                let val_clone = val.clone();
                                return self.invoke_lambda(&val_clone, evaluated_args, *span);
                            }
                        }
                        return Err(RuntimeError::General {
                            message: format!("Method '{member}' not found on class '{cls_name}'"),
                            span: *span,
                        });
                    }
                }
                if let Value::Enum { ref enum_name, .. } = obj_val {
                    if let Some(en) = self.enums.get(enum_name).cloned() {
                        if let Some(method) = en
                            .methods
                            .iter()
                            .find(|m| m.func.name == *member && !m.is_static)
                        {
                            self.update_top_frame_span(*span);
                            let prev_inst = self.current_instance.take();
                            let prev_enum = self.current_enum_value.replace(obj_val.clone());
                            let prev_cls = self.current_method_class.replace(en.name.clone());
                            let res = self.call_function(&method.func, evaluated_args);
                            self.current_instance = prev_inst;
                            self.current_enum_value = prev_enum;
                            self.current_method_class = prev_cls;
                            return match res {
                                Ok(val) => Ok(val),
                                Err(ControlFlow::Return(val)) => Ok(val),
                                Err(other) => Err(other.into_unexpected_error()),
                            };
                        }
                        if member == "toString" {
                            return Ok(Value::String(obj_val.to_string()));
                        }
                        return Err(RuntimeError::General {
                            message: format!("Method '{member}' not found on enum '{enum_name}'"),
                            span: *span,
                        });
                    }
                }
                if matches!(obj_val, Value::Null | Value::Void) {
                    return Err(RuntimeError::General {
                        message: format!(
                            "Null reference error: cannot invoke method '{member}' on null"
                        ),
                        span: *span,
                    });
                }
                Err(RuntimeError::General {
                    message: format!("Cannot invoke method '{member}' on non-object"),
                    span: *span,
                })
            }
            Expr::Super(_) => {
                if let Some(inst) = self.current_instance.clone() {
                    let cur_cls = self.current_method_class.clone().unwrap_or_else(|| {
                        inst.lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .class_name
                            .clone()
                    });
                    if let Some(parent_name) =
                        self.classes.get(&cur_cls).and_then(|c| c.extends.clone())
                    {
                        if let Some(parent_cls) = self.classes.get(&parent_name).cloned() {
                            for m in &parent_cls.members {
                                if let ClassMember::Constructor(pctor) = m {
                                    if self.call_depth >= MAX_INTERPRETER_CALL_DEPTH {
                                        return Err(RuntimeError::General {
                                                    message: format!(
                                                        "Maximum interpreter call depth ({MAX_INTERPRETER_CALL_DEPTH}) exceeded in super constructor"
                                                    ),
                                                    span: *span,
                                                });
                                    }
                                    let prev_cls =
                                        self.current_method_class.replace(parent_name.clone());
                                    self.call_depth += 1;
                                    self.enter_scope();
                                    for (p, a) in pctor.params.iter().zip(evaluated_args.clone()) {
                                        self.define_variable(&p.name, a);
                                    }
                                    let res = self.execute_block(&pctor.body);
                                    self.exit_scope();
                                    self.call_depth -= 1;
                                    self.current_method_class = prev_cls;
                                    if let Err(ControlFlow::Error(err)) = res {
                                        return Err(err);
                                    }
                                    break;
                                }
                            }
                        }
                    }
                }
                Ok(Value::Void)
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

    #[inline(never)]
    fn eval_expr_tail(&mut self, expr: &Expr) -> Result<Value, RuntimeError> {
        match expr {
            Expr::MemberAccess {
                object,
                member,
                span,
            } => {
                if let Some((root_name, type_name)) = Self::extract_dotted_ident_chain(object) {
                    if self.get_variable(&root_name).is_none() {
                        if self.enums.contains_key(&type_name) {
                            return self.eval_enum_unit_variant(&type_name, member, *span);
                        }
                        if self.classes.contains_key(&type_name) {
                            if let Some(val) = lock_unpoison(&self.static_fields)
                                .get(&(type_name, member.clone()))
                                .cloned()
                            {
                                return Ok(val);
                            }
                        }
                    }
                }
                let obj_val = self.eval_expr(object)?;
                if matches!(obj_val, Value::Null | Value::Void) {
                    return Err(RuntimeError::General {
                        message: format!(
                            "Null reference error: cannot read property '{member}' on null"
                        ),
                        span: *span,
                    });
                }
                if member == "length" || member == "len" || member == "size" {
                    match &obj_val {
                        Value::Array(arr) => {
                            return Ok(Value::Int(
                                arr.lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                                    .len() as i64,
                            ))
                        }
                        Value::String(s) => return Ok(Value::Int(s.chars().count() as i64)),
                        Value::Map(m) => {
                            return Ok(Value::Int(
                                m.lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                                    .len() as i64,
                            ))
                        }
                        Value::Channel(ch) => return Ok(Value::Int(ch.state.len() as i64)),
                        _ => {}
                    }
                }
                if let Value::Object(inst) = obj_val {
                    if let Some(val) = inst
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .fields
                        .get(member)
                    {
                        return Ok(val.clone());
                    }
                    Err(RuntimeError::General {
                        message: format!(
                            "Field '{}' not found on instance of '{}'",
                            member,
                            inst.lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .class_name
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
            Expr::GenericMember {
                base, member, span, ..
            } => self.eval_enum_unit_variant(base, member, *span),
            Expr::SafeMemberAccess {
                object,
                member,
                span,
            } => self.eval_safe_member_access(object, member, *span),
            Expr::SafeCall {
                object,
                member,
                args,
                span,
            } => self.eval_safe_call(object, member, args, *span),
            Expr::SafeIndex { array, index, span } => self.eval_safe_index(array, index, *span),
            Expr::NullCoalesce { left, right, .. } => self.eval_null_coalesce(left, right),
            Expr::NonNullAssert { expr: inner, span } => self.eval_non_null_assert(inner, *span),
            Expr::Match {
                scrutinee,
                arms,
                span,
            } => self.eval_match_expr(scrutinee, arms, *span),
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

                if class_name == "Mutex" {
                    return Ok(Value::Mutex(crate::value::SyntraMutexHandle::new()));
                }

                if class_name == "IoPoller" {
                    let poller = crate::value::IoPollerHandle::new().map_err(|message| {
                        RuntimeError::General {
                            message,
                            span: *span,
                        }
                    })?;
                    return Ok(Value::IoPoller(poller));
                }

                if class_name == "AtomicInt" {
                    let initial = match evaluated_args.first() {
                        Some(Value::Int(i)) => *i,
                        _ => 0,
                    };
                    return Ok(Value::AtomicInt(crate::value::AtomicIntHandle::new(
                        initial,
                    )));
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
                    if self.call_depth >= MAX_INTERPRETER_CALL_DEPTH {
                        return Err(RuntimeError::General {
                            message: format!(
                                "Maximum interpreter call depth ({MAX_INTERPRETER_CALL_DEPTH}) exceeded constructing '{class_name}'"
                            ),
                            span: *span,
                        });
                    }
                    self.call_depth += 1;
                    let constructed = (|| {
                        let instance = Arc::new(Mutex::new(Instance {
                            class_name: class_name.clone(),
                            fields: HashMap::new(),
                        }));

                        // Collect inheritance chain root -> ... -> cls
                        let mut chain = Vec::new();
                        let mut cur_parent = cls.extends.clone();
                        let mut depth = 0;
                        while let Some(pname) = cur_parent {
                            if let Some(pdecl) = self.classes.get(&pname).cloned() {
                                cur_parent = pdecl.extends.clone();
                                chain.push(pdecl);
                            } else {
                                break;
                            }
                            depth += 1;
                            if depth > 64 {
                                break;
                            }
                        }
                        chain.reverse();
                        chain.push(cls.clone());

                        // Initialize non-static fields along inheritance chain with defaults or initializers
                        for cdecl in &chain {
                            for m in &cdecl.members {
                                if let ClassMember::Field(f) = m {
                                    if f.is_static {
                                        continue;
                                    }
                                    let init_val = if let Some(init) = &f.init {
                                        self.eval_expr(init)?
                                    } else if f.ty.is_nullable {
                                        Value::Null
                                    } else if f.ty.is_array || f.ty.array_dims > 0 {
                                        Value::Array(Arc::new(Mutex::new(Vec::new())))
                                    } else {
                                        match f.ty.name.as_str() {
                                            "int" => Value::Int(0),
                                            "float" => Value::Float(0.0),
                                            "bool" => Value::Bool(false),
                                            "string" => Value::String(String::new()),
                                            _ => Value::Null,
                                        }
                                    };
                                    instance
                                        .lock()
                                        .unwrap()
                                        .fields
                                        .insert(f.name.clone(), init_val);
                                }
                            }
                        }

                        // Automatically initialize `Error.name` to the runtime subclass name
                        if self.class_inherits_from(class_name, "Error") {
                            lock_unpoison(&instance)
                                .fields
                                .insert("name".to_string(), Value::String(class_name.clone()));
                        }

                        // Run constructor if present
                        for m in &cls.members {
                            if let ClassMember::Constructor(ctor) = m {
                                self.update_top_frame_span(*span);
                                self.runtime_call_stack
                                    .push((format!("{}.new", cls.name), *span));
                                let prev_inst = self.current_instance.take();
                                let prev_cls = self.current_method_class.replace(cls.name.clone());
                                self.current_instance = Some(instance.clone());

                                self.enter_scope();
                                for (p, a) in ctor.params.iter().zip(evaluated_args.clone()) {
                                    self.define_variable(&p.name, a);
                                }

                                let res = match self.execute_block(&ctor.body) {
                                    Err(ControlFlow::Error(err @ RuntimeError::General { .. })) => {
                                        Err(ControlFlow::Error(RuntimeError::Thrown(Box::new(
                                            self.promote_runtime_error(err),
                                        ))))
                                    }
                                    other => other,
                                };
                                self.exit_scope();
                                self.current_instance = prev_inst;
                                self.current_method_class = prev_cls;
                                self.runtime_call_stack.pop();

                                if let Err(ControlFlow::Error(err)) = res {
                                    return Err(err);
                                }
                                break;
                            }
                        }

                        Ok(Value::Object(instance))
                    })();
                    self.call_depth -= 1;
                    constructed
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
                        let borrowed = arr
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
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
                    captured_scopes.push(Arc::new(Mutex::new(this_scope)));
                } else if let Some(ref en_val) = self.current_enum_value {
                    let mut this_scope = HashMap::new();
                    this_scope.insert("this".to_string(), en_val.clone());
                    captured_scopes.push(Arc::new(Mutex::new(this_scope)));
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
                        let res = t
                            .await_result()
                            .map_err(|err| self.task_error_to_runtime_error(err, *span))?;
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
                    UnaryOp::Not => Ok(Value::Bool(!val.is_truthy())),
                }
            }
            Expr::Super(span) => {
                if let Some(ref inst) = self.current_instance {
                    Ok(Value::Object(inst.clone()))
                } else {
                    Err(RuntimeError::General {
                        message: "'super' cannot be used outside a class method or constructor"
                            .to_string(),
                        span: *span,
                    })
                }
            }
            _ => unreachable!("handled in eval_expr"),
        }
    }

    #[inline(never)]
    fn eval_binary_expr(
        &mut self,
        op: BinaryOp,
        left: &Expr,
        right: &Expr,
        span: Span,
    ) -> Result<Value, RuntimeError> {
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
                            span,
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
                            span,
                        }),
                    };
                }
                (BinaryOp::And, _) => {
                    return Err(RuntimeError::General {
                        message: "'&&' requires booleans".to_string(),
                        span,
                    });
                }
                _ => {
                    return Err(RuntimeError::General {
                        message: "'||' requires booleans".to_string(),
                        span,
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
                    span,
                }),
            },
            BinaryOp::Mul => match (l_val, r_val) {
                (Value::Int(l), Value::Int(r)) => Ok(Value::Int(l.wrapping_mul(r))),
                (Value::Float(l), Value::Float(r)) => Ok(Value::Float(l * r)),
                _ => Err(RuntimeError::General {
                    message: "Cannot multiply non-numeric values".to_string(),
                    span,
                }),
            },
            BinaryOp::Div => match (l_val, r_val) {
                (Value::Int(l), Value::Int(r)) => {
                    if r == 0 {
                        Err(RuntimeError::General {
                            message: "Division by zero".to_string(),
                            span,
                        })
                    } else {
                        Ok(Value::Int(l.wrapping_div(r)))
                    }
                }
                (Value::Float(l), Value::Float(r)) => Ok(Value::Float(l / r)),
                _ => Err(RuntimeError::General {
                    message: "Cannot divide non-numeric values".to_string(),
                    span,
                }),
            },
            BinaryOp::EqualEqual => match (l_val, r_val) {
                (Value::Int(l), Value::Int(r)) => Ok(Value::Bool(l == r)),
                (Value::Float(l), Value::Float(r)) => Ok(Value::Bool(l == r)),
                (Value::Bool(l), Value::Bool(r)) => Ok(Value::Bool(l == r)),
                (Value::String(l), Value::String(r)) => Ok(Value::Bool(l == r)),
                (Value::Null, Value::Null) => Ok(Value::Bool(true)),
                (l @ Value::Enum { .. }, r @ Value::Enum { .. }) => Ok(Value::Bool(l == r)),
                (Value::Array(l), Value::Array(r)) => Ok(Value::Bool(Arc::ptr_eq(&l, &r))),
                (Value::Map(l), Value::Map(r)) => Ok(Value::Bool(Arc::ptr_eq(&l, &r))),
                (Value::Object(l), Value::Object(r)) => Ok(Value::Bool(Arc::ptr_eq(&l, &r))),
                (Value::Task(l), Value::Task(r)) => Ok(Value::Bool(l == r)),
                (Value::Channel(l), Value::Channel(r)) => Ok(Value::Bool(l == r)),
                (Value::ThreadPool(l), Value::ThreadPool(r)) => Ok(Value::Bool(l == r)),
                (Value::TcpListener(l), Value::TcpListener(r)) => Ok(Value::Bool(l == r)),
                (Value::TcpStream(l), Value::TcpStream(r)) => Ok(Value::Bool(l == r)),
                (Value::Arena(l), Value::Arena(r)) => Ok(Value::Bool(l == r)),
                (Value::Void, Value::Void) => Ok(Value::Bool(true)),
                _ => Ok(Value::Bool(false)),
            },
            BinaryOp::NotEqual => match (l_val, r_val) {
                (Value::Int(l), Value::Int(r)) => Ok(Value::Bool(l != r)),
                (Value::Float(l), Value::Float(r)) => Ok(Value::Bool(l != r)),
                (Value::Bool(l), Value::Bool(r)) => Ok(Value::Bool(l != r)),
                (Value::String(l), Value::String(r)) => Ok(Value::Bool(l != r)),
                (Value::Null, Value::Null) => Ok(Value::Bool(false)),
                (l @ Value::Enum { .. }, r @ Value::Enum { .. }) => Ok(Value::Bool(l != r)),
                (Value::Array(l), Value::Array(r)) => Ok(Value::Bool(!Arc::ptr_eq(&l, &r))),
                (Value::Map(l), Value::Map(r)) => Ok(Value::Bool(!Arc::ptr_eq(&l, &r))),
                (Value::Object(l), Value::Object(r)) => Ok(Value::Bool(!Arc::ptr_eq(&l, &r))),
                (Value::Task(l), Value::Task(r)) => Ok(Value::Bool(l != r)),
                (Value::Channel(l), Value::Channel(r)) => Ok(Value::Bool(l != r)),
                (Value::ThreadPool(l), Value::ThreadPool(r)) => Ok(Value::Bool(l != r)),
                (Value::TcpListener(l), Value::TcpListener(r)) => Ok(Value::Bool(l != r)),
                (Value::TcpStream(l), Value::TcpStream(r)) => Ok(Value::Bool(l != r)),
                (Value::Arena(l), Value::Arena(r)) => Ok(Value::Bool(l != r)),
                (Value::Void, Value::Void) => Ok(Value::Bool(false)),
                _ => Ok(Value::Bool(true)),
            },
            BinaryOp::Less => match (l_val, r_val) {
                (Value::Int(l), Value::Int(r)) => Ok(Value::Bool(l < r)),
                (Value::Float(l), Value::Float(r)) => Ok(Value::Bool(l < r)),
                _ => Err(RuntimeError::General {
                    message: "'<' requires numbers".to_string(),
                    span,
                }),
            },
            BinaryOp::LessEqual => match (l_val, r_val) {
                (Value::Int(l), Value::Int(r)) => Ok(Value::Bool(l <= r)),
                (Value::Float(l), Value::Float(r)) => Ok(Value::Bool(l <= r)),
                _ => Err(RuntimeError::General {
                    message: "'<=' requires numbers".to_string(),
                    span,
                }),
            },
            BinaryOp::Greater => match (l_val, r_val) {
                (Value::Int(l), Value::Int(r)) => Ok(Value::Bool(l > r)),
                (Value::Float(l), Value::Float(r)) => Ok(Value::Bool(l > r)),
                _ => Err(RuntimeError::General {
                    message: "'>' requires numbers".to_string(),
                    span,
                }),
            },
            BinaryOp::GreaterEqual => match (l_val, r_val) {
                (Value::Int(l), Value::Int(r)) => Ok(Value::Bool(l >= r)),
                (Value::Float(l), Value::Float(r)) => Ok(Value::Bool(l >= r)),
                _ => Err(RuntimeError::General {
                    message: "'>=' requires numbers".to_string(),
                    span,
                }),
            },
            BinaryOp::And | BinaryOp::Or => unreachable!(),
            BinaryOp::Mod => match (l_val, r_val) {
                (Value::Int(l), Value::Int(r)) => {
                    if r == 0 {
                        Err(RuntimeError::General {
                            message: "Modulo by zero".to_string(),
                            span,
                        })
                    } else {
                        Ok(Value::Int(l.wrapping_rem(r)))
                    }
                }
                _ => Err(RuntimeError::General {
                    message: "'%' requires integers".to_string(),
                    span,
                }),
            },
            BinaryOp::BitwiseAnd => match (l_val, r_val) {
                (Value::Int(l), Value::Int(r)) => Ok(Value::Int(l & r)),
                (Value::Bool(l), Value::Bool(r)) => Ok(Value::Bool(l && r)),
                _ => Err(RuntimeError::General {
                    message: "'&' requires integers".to_string(),
                    span,
                }),
            },
            BinaryOp::BitwiseOr => match (l_val, r_val) {
                (Value::Int(l), Value::Int(r)) => Ok(Value::Int(l | r)),
                (Value::Bool(l), Value::Bool(r)) => Ok(Value::Bool(l || r)),
                _ => Err(RuntimeError::General {
                    message: "'|' requires integers".to_string(),
                    span,
                }),
            },
            BinaryOp::BitwiseXor => match (l_val, r_val) {
                (Value::Int(l), Value::Int(r)) => Ok(Value::Int(l ^ r)),
                (Value::Bool(l), Value::Bool(r)) => Ok(Value::Bool(l ^ r)),
                _ => Err(RuntimeError::General {
                    message: "'^' requires integers".to_string(),
                    span,
                }),
            },
            BinaryOp::Shl => match (l_val, r_val) {
                (Value::Int(l), Value::Int(r)) => Ok(Value::Int(l.wrapping_shl((r & 63) as u32))),
                _ => Err(RuntimeError::General {
                    message: "'<<' requires integers".to_string(),
                    span,
                }),
            },
            BinaryOp::Shr => match (l_val, r_val) {
                (Value::Int(l), Value::Int(r)) => Ok(Value::Int(l.wrapping_shr((r & 63) as u32))),
                _ => Err(RuntimeError::General {
                    message: "'>>' requires integers".to_string(),
                    span,
                }),
            },
        }
    }

    #[inline(never)]
    fn eval_safe_member_access(
        &mut self,
        object: &Expr,
        member: &str,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        let obj_val = self.eval_expr(object)?;
        if matches!(obj_val, Value::Null | Value::Void) {
            return Ok(Value::Null);
        }
        let synth_name = "\0safe_recv";
        self.enter_scope();
        self.define_variable(synth_name, obj_val);
        let res = self.eval_expr(&Expr::MemberAccess {
            object: Box::new(Expr::Variable(synth_name.to_string(), object.span())),
            member: member.to_string(),
            span,
        });
        self.exit_scope();
        res
    }

    #[inline(never)]
    fn eval_safe_call(
        &mut self,
        object: &Expr,
        member: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<Value, RuntimeError> {
        let obj_val = self.eval_expr(object)?;
        if matches!(obj_val, Value::Null | Value::Void) {
            return Ok(Value::Null);
        }
        let synth_name = "\0safe_recv";
        self.enter_scope();
        self.define_variable(synth_name, obj_val);
        let res = self.eval_expr(&Expr::Call {
            callee: Box::new(Expr::MemberAccess {
                object: Box::new(Expr::Variable(synth_name.to_string(), object.span())),
                member: member.to_string(),
                span,
            }),
            args: args.to_vec(),
            span,
        });
        self.exit_scope();
        res
    }

    #[inline(never)]
    fn eval_safe_index(
        &mut self,
        array: &Expr,
        index: &Expr,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        let arr_val = self.eval_expr(array)?;
        if matches!(arr_val, Value::Null | Value::Void) {
            return Ok(Value::Null);
        }
        let synth_name = "\0safe_recv";
        self.enter_scope();
        self.define_variable(synth_name, arr_val);
        let res = self.eval_expr(&Expr::Index {
            array: Box::new(Expr::Variable(synth_name.to_string(), array.span())),
            index: Box::new(index.clone()),
            span,
        });
        self.exit_scope();
        res
    }

    #[inline(never)]
    fn eval_null_coalesce(&mut self, left: &Expr, right: &Expr) -> Result<Value, RuntimeError> {
        let l_val = self.eval_expr(left)?;
        if matches!(l_val, Value::Null | Value::Void) {
            self.eval_expr(right)
        } else {
            Ok(l_val)
        }
    }

    #[inline(never)]
    fn eval_non_null_assert(&mut self, inner: &Expr, span: Span) -> Result<Value, RuntimeError> {
        let val = self.eval_expr(inner)?;
        if matches!(val, Value::Null | Value::Void) {
            Err(RuntimeError::General {
                message: "Null reference error: non-null assertion '!' failed on null value"
                    .to_string(),
                span,
            })
        } else {
            Ok(val)
        }
    }

    #[inline(never)]
    fn eval_match_expr(
        &mut self,
        scrutinee: &Expr,
        arms: &[MatchArm],
        span: Span,
    ) -> Result<Value, RuntimeError> {
        match self.eval_match_cf(scrutinee, arms, span) {
            Ok(v) => Ok(v),
            Err(ControlFlow::Error(err)) => Err(err),
            Err(ControlFlow::Return(v)) => {
                self.pending_jump = Some(ExprJump::Return(v));
                Err(RuntimeError::General {
                    message: "__expr_jump__".to_string(),
                    span,
                })
            }
            Err(ControlFlow::Break(sp)) => {
                self.pending_jump = Some(ExprJump::Break(sp));
                Err(RuntimeError::General {
                    message: "__expr_jump__".to_string(),
                    span: sp,
                })
            }
            Err(ControlFlow::Continue(sp)) => {
                self.pending_jump = Some(ExprJump::Continue(sp));
                Err(RuntimeError::General {
                    message: "__expr_jump__".to_string(),
                    span: sp,
                })
            }
        }
    }

    fn eval_enum_unit_variant(
        &self,
        enum_name: &str,
        variant_name: &str,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        let en = self
            .enums
            .get(enum_name)
            .ok_or_else(|| RuntimeError::General {
                message: format!("Undefined enum '{enum_name}'"),
                span,
            })?;
        let (tag, variant) = en
            .variants
            .iter()
            .enumerate()
            .find(|(_, v)| v.name == variant_name)
            .ok_or_else(|| RuntimeError::General {
                message: format!("Enum '{enum_name}' has no variant '{variant_name}'"),
                span,
            })?;
        if !variant.fields.is_empty() {
            return Err(RuntimeError::General {
                message: format!(
                    "Enum variant '{enum_name}.{variant_name}' requires {} payload argument(s)",
                    variant.fields.len()
                ),
                span,
            });
        }
        Ok(Value::Enum {
            enum_name: en.name.clone(),
            variant: variant.name.clone(),
            tag,
            fields: Vec::new(),
        })
    }

    fn eval_enum_call(
        &mut self,
        enum_name: &str,
        member: &str,
        evaluated_args: Vec<Value>,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        let en = self
            .enums
            .get(enum_name)
            .cloned()
            .ok_or_else(|| RuntimeError::General {
                message: format!("Undefined enum '{enum_name}'"),
                span,
            })?;
        if let Some((tag, variant)) = en
            .variants
            .iter()
            .enumerate()
            .find(|(_, v)| v.name == member)
        {
            if variant.fields.len() != evaluated_args.len() {
                return Err(RuntimeError::General {
                    message: format!(
                        "Enum variant '{enum_name}.{member}' expects {} argument(s), got {}",
                        variant.fields.len(),
                        evaluated_args.len()
                    ),
                    span,
                });
            }
            return Ok(Value::Enum {
                enum_name: en.name.clone(),
                variant: variant.name.clone(),
                tag,
                fields: evaluated_args,
            });
        }
        if let Some(method) = en
            .methods
            .iter()
            .find(|m| m.func.name == member && m.is_static)
        {
            self.update_top_frame_span(span);
            let prev_cls = self.current_method_class.replace(en.name.clone());
            let call_res = self.call_function(&method.func, evaluated_args);
            self.current_method_class = prev_cls;
            return match call_res {
                Ok(val) => Ok(val),
                Err(ControlFlow::Return(val)) => Ok(val),
                Err(other) => Err(other.into_unexpected_error()),
            };
        }
        Err(RuntimeError::General {
            message: format!("Enum '{enum_name}' has no variant or static method '{member}'"),
            span,
        })
    }

    #[inline(never)]
    fn eval_iopoller_method(
        ph: &crate::value::IoPollerHandle,
        member: &str,
        evaluated_args: &[Value],
        span: Span,
    ) -> Result<Value, RuntimeError> {
        match member {
            "backend" => Ok(Value::String(crate::io_poll::backend_name())),
            "registerListener" => {
                let native = ph
                    .get_native()
                    .map_err(|message| RuntimeError::General { message, span })?;
                let Some(Value::TcpListener(lh)) = evaluated_args.first() else {
                    return Err(RuntimeError::General {
                        message: "IoPoller.registerListener requires a TcpListener".to_string(),
                        span,
                    });
                };
                let token = match evaluated_args.get(1) {
                    Some(Value::Int(t)) => *t,
                    _ => 0,
                };
                let interest = match evaluated_args.get(2) {
                    Some(Value::Int(i)) => *i as i32,
                    _ => 1,
                };
                let fd = lh
                    .raw_handle()
                    .map_err(|message| RuntimeError::General { message, span })?;
                native
                    .register(fd, token, interest, true)
                    .map_err(|message| RuntimeError::General { message, span })?;
                Ok(Value::Void)
            }
            "registerStream" => {
                let native = ph
                    .get_native()
                    .map_err(|message| RuntimeError::General { message, span })?;
                let Some(Value::TcpStream(sh)) = evaluated_args.first() else {
                    return Err(RuntimeError::General {
                        message: "IoPoller.registerStream requires a TcpStream".to_string(),
                        span,
                    });
                };
                let token = match evaluated_args.get(1) {
                    Some(Value::Int(t)) => *t,
                    _ => 0,
                };
                let interest = match evaluated_args.get(2) {
                    Some(Value::Int(i)) => *i as i32,
                    _ => 1,
                };
                let fd = sh
                    .raw_handle()
                    .map_err(|message| RuntimeError::General { message, span })?;
                native
                    .register(fd, token, interest, false)
                    .map_err(|message| RuntimeError::General { message, span })?;
                Ok(Value::Void)
            }
            "modifyStream" => {
                let native = ph
                    .get_native()
                    .map_err(|message| RuntimeError::General { message, span })?;
                let Some(Value::TcpStream(sh)) = evaluated_args.first() else {
                    return Err(RuntimeError::General {
                        message: "IoPoller.modifyStream requires a TcpStream".to_string(),
                        span,
                    });
                };
                let token = match evaluated_args.get(1) {
                    Some(Value::Int(t)) => *t,
                    _ => 0,
                };
                let interest = match evaluated_args.get(2) {
                    Some(Value::Int(i)) => *i as i32,
                    _ => 1,
                };
                let fd = sh
                    .raw_handle()
                    .map_err(|message| RuntimeError::General { message, span })?;
                native
                    .modify(fd, token, interest)
                    .map_err(|message| RuntimeError::General { message, span })?;
                Ok(Value::Void)
            }
            "deregisterListener" => {
                let Ok(native) = ph.get_native() else {
                    return Ok(Value::Void);
                };
                if let Some(Value::TcpListener(lh)) = evaluated_args.first() {
                    if let Ok(fd) = lh.raw_handle() {
                        let _ = native.deregister(fd);
                    }
                }
                Ok(Value::Void)
            }
            "deregisterStream" => {
                let Ok(native) = ph.get_native() else {
                    return Ok(Value::Void);
                };
                if let Some(Value::TcpStream(sh)) = evaluated_args.first() {
                    if let Ok(fd) = sh.raw_handle() {
                        let _ = native.deregister(fd);
                    }
                }
                Ok(Value::Void)
            }
            "poll" => {
                let native = ph
                    .get_native()
                    .map_err(|message| RuntimeError::General { message, span })?;
                let max_events = match evaluated_args.first() {
                    Some(Value::Int(n)) if *n > 0 => usize::try_from(*n).unwrap_or(256).min(4096),
                    _ => 256,
                };
                let timeout_ms = match evaluated_args.get(1) {
                    Some(Value::Int(t)) => i32::try_from(*t).unwrap_or(i32::MAX),
                    _ => -1,
                };
                let packed = native
                    .poll(max_events, timeout_ms)
                    .map_err(|message| RuntimeError::General { message, span })?;
                let vals: Vec<Value> = packed.into_iter().map(Value::Int).collect();
                Ok(Value::Array(Arc::new(Mutex::new(vals))))
            }
            "wake" => {
                if let Ok(native) = ph.get_native() {
                    native
                        .wake()
                        .map_err(|message| RuntimeError::General { message, span })?;
                }
                Ok(Value::Void)
            }
            "close" => {
                ph.close();
                Ok(Value::Void)
            }
            _ => Err(RuntimeError::General {
                message: format!("Method '{member}' not found on IoPoller"),
                span,
            }),
        }
    }

    fn try_match_pattern(pat: &Pattern, scrut: &Value) -> Option<Vec<(String, Value)>> {
        match pat {
            Pattern::Wildcard(_) => Some(Vec::new()),
            Pattern::Binding(name, _) => Some(vec![(name.clone(), scrut.clone())]),
            Pattern::Null(_) => {
                if matches!(scrut, Value::Null | Value::Void) {
                    Some(Vec::new())
                } else {
                    None
                }
            }
            Pattern::BoolLit(b, _) => {
                if matches!(scrut, Value::Bool(v) if *v == *b) {
                    Some(Vec::new())
                } else {
                    None
                }
            }
            Pattern::IntLit(i, _) => {
                if matches!(scrut, Value::Int(v) if *v == *i) {
                    Some(Vec::new())
                } else {
                    None
                }
            }
            Pattern::StringLit(s, _) => {
                if matches!(scrut, Value::String(v) if v == s) {
                    Some(Vec::new())
                } else {
                    None
                }
            }
            Pattern::EnumVariant {
                enum_name,
                variant,
                bindings,
                ..
            } => {
                let Value::Enum {
                    enum_name: actual_en,
                    variant: actual_v,
                    fields,
                    ..
                } = scrut
                else {
                    return None;
                };
                if actual_en != enum_name || actual_v != variant {
                    return None;
                }
                if !bindings.is_empty() && bindings.len() != fields.len() {
                    return None;
                }
                let mut out = Vec::new();
                for (b, val) in bindings.iter().zip(fields.iter()) {
                    if let PatternBinding::Ident(name, _) = b {
                        out.push((name.clone(), val.clone()));
                    }
                }
                Some(out)
            }
        }
    }

    fn eval_match_cf(
        &mut self,
        scrutinee: &Expr,
        arms: &[MatchArm],
        span: Span,
    ) -> Result<Value, ControlFlow> {
        let scrut_val = self.eval_expr_cf(scrutinee)?;
        for arm in arms {
            let mut matched_bindings: Option<Vec<(String, Value)>> = None;
            for pat in &arm.patterns {
                if let Some(binds) = Self::try_match_pattern(pat, &scrut_val) {
                    matched_bindings = Some(binds);
                    break;
                }
            }
            let Some(binds) = matched_bindings else {
                continue;
            };

            self.enter_scope();
            for (b_name, b_val) in binds {
                self.define_variable(&b_name, b_val);
            }

            if let Some(guard) = &arm.guard {
                let g_res = self.eval_expr_cf(guard);
                let g_val = match g_res {
                    Ok(v) => v,
                    Err(cf) => {
                        self.exit_scope();
                        return Err(cf);
                    }
                };
                if !g_val.is_truthy() {
                    self.exit_scope();
                    continue;
                }
            }

            let arm_res = match &arm.body {
                MatchArmBody::Expr(e) => self.eval_expr_cf(e),
                MatchArmBody::Block {
                    stmts, tail_expr, ..
                } => {
                    let mut flow: Result<(), ControlFlow> = Ok(());
                    for s in stmts {
                        if let Err(cf) = self.execute_statement(s) {
                            flow = Err(cf);
                            break;
                        }
                    }
                    match flow {
                        Err(cf) => Err(cf),
                        Ok(()) => {
                            if let Some(tail) = tail_expr {
                                self.eval_expr_cf(tail)
                            } else {
                                Ok(Value::Void)
                            }
                        }
                    }
                }
            };
            self.exit_scope();
            return arm_res;
        }

        Err(ControlFlow::Error(RuntimeError::General {
            message: format!("Non-exhaustive match at runtime for value '{scrut_val}'"),
            span,
        }))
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
                fn items_have_extern(items: &[Item]) -> bool {
                    items.iter().any(|item| match item {
                        Item::ExternFunc(_) => true,
                        Item::Namespace(ns) => items_have_extern(&ns.items),
                        _ => false,
                    })
                }
                if !self.allow_ffi && items_have_extern(&program.items) {
                    return Err(RuntimeError::General {
                        message: "[FFI-003] Security Gate: extern \"C\" FFI declarations are disabled in the interactive REPL without explicit --allow-ffi permission.".to_string(),
                        span: syntra_diagnostics::Span::new(0, trimmed.len()),
                    });
                }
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
                    Err(other) => return Err(other.into_unexpected_error()),
                }
            }
        }

        Ok(None)
    }
}

const MAX_JSON_BYTES: usize = 16 * 1024 * 1024;
const MAX_JSON_DEPTH: usize = 128;
const MAX_JSON_VALUES: usize = 262_144;
const MAX_JSON_KEY_BYTES: usize = 16_384;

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

fn write_json_value(
    val: &Value,
    out: &mut String,
    depth: usize,
    ancestors: &mut Vec<usize>,
) -> Result<(), String> {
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
        Value::Null => append_json(out, "null"),
        Value::Enum { .. } => append_json_string(out, &val.to_string()),
        Value::Array(arr) => {
            let ptr = Arc::as_ptr(arr) as usize;
            if ancestors.contains(&ptr) {
                return Err("Json.stringify encountered a cyclic array reference".to_string());
            }
            ancestors.push(ptr);
            let res = (|| {
                let guard = arr
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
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
                    write_json_value(value, out, depth + 1, ancestors)?;
                }
                append_json(out, "]")
            })();
            ancestors.pop();
            res
        }
        Value::Map(map) => {
            let ptr = Arc::as_ptr(map) as usize;
            if ancestors.contains(&ptr) {
                return Err("Json.stringify encountered a cyclic map reference".to_string());
            }
            ancestors.push(ptr);
            let res = (|| {
                let guard = map
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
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
                    write_json_value(value, out, depth + 1, ancestors)?;
                }
                append_json(out, "}")
            })();
            ancestors.pop();
            res
        }
        Value::Object(object) => {
            let ptr = Arc::as_ptr(object) as usize;
            if ancestors.contains(&ptr) {
                return Err("Json.stringify encountered a cyclic object reference".to_string());
            }
            ancestors.push(ptr);
            let res = (|| {
                let guard = object
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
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
                    write_json_value(value, out, depth + 1, ancestors)?;
                }
                append_json(out, "}")
            })();
            ancestors.pop();
            res
        }
        Value::Task(_)
        | Value::Channel(_)
        | Value::ThreadPool(_)
        | Value::TcpListener(_)
        | Value::TcpStream(_)
        | Value::IoPoller(_)
        | Value::Arena(_)
        | Value::Mutex(_)
        | Value::AtomicInt(_)
        | Value::Lambda { .. } => Err(format!("Json.stringify does not support value '{val}'")),
        Value::Void => append_json(out, "null"),
    }
}

pub fn json_stringify(val: &Value) -> Result<String, String> {
    let mut out = String::new();
    let mut ancestors = Vec::new();
    write_json_value(val, &mut out, 0, &mut ancestors)?;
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
            if key.len() > MAX_JSON_KEY_BYTES {
                return Err(format!(
                    "JSON object key exceeds {MAX_JSON_KEY_BYTES} bytes"
                ));
            }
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
        } else if let Ok(i) = number.parse::<i64>() {
            Ok(Value::Int(i))
        } else {
            let value = number
                .parse::<f64>()
                .map_err(|_| "JSON integer is outside the supported range".to_string())?;
            if !value.is_finite() {
                return Err("JSON number is outside the finite float range".to_string());
            }
            Ok(Value::Float(value))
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
