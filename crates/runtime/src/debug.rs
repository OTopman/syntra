use crate::value::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, RwLock};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepMode {
    Continue,
    StepInto,
    StepOver(usize), // Target stack depth
    StepOut(usize),  // Target stack depth
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PauseReason {
    Entry,
    Breakpoint { file: String, line: usize },
    Step,
    Exception(String),
}

#[derive(Debug, Clone)]
pub struct StackFrame {
    pub id: usize,
    pub fn_name: String,
    pub file: String,
    pub line: usize,
    pub variables: HashMap<String, Value>,
}

#[derive(Debug, Clone)]
pub struct DebugCallFrame {
    pub fn_name: String,
    pub file: String,
    pub line: usize,
    /// Scope index where this function's locals begin, before its function scope is entered.
    pub scope_start: usize,
}

#[derive(Debug, Clone)]
pub struct DebugThreadInfo {
    pub id: u64,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct DebugTaskState {
    pub name: String,
    pub call_stack: Vec<DebugCallFrame>,
    pub paused_scopes: Option<Vec<HashMap<String, Value>>>,
}

#[derive(Debug)]
pub enum DebugCommand {
    Continue,
    StepInto,
    StepOver,
    StepOut,
    SetBreakpoint {
        file: String,
        line: usize,
    },
    RemoveBreakpoint {
        file: String,
        line: usize,
    },
    ClearBreakpoints {
        file: String,
    },
    GetThreads(Sender<Vec<DebugThreadInfo>>),
    GetActiveThread(Sender<u64>),
    GetStackTrace(Sender<Vec<StackFrame>>),
    GetStackTraceForThread {
        thread_id: u64,
        reply: Sender<Vec<StackFrame>>,
    },
    GetVariables {
        frame_id: usize,
        reply: Sender<HashMap<String, Value>>,
    },
    Evaluate {
        expr: String,
        frame_id: usize,
        reply: Sender<Result<Value, String>>,
    },
    Quit,
}

#[derive(Debug, Clone)]
pub enum DebugEvent {
    Paused {
        reason: PauseReason,
        file: String,
        line: usize,
        fn_name: String,
    },
    Output(String),
    Terminated {
        exit_code: i64,
    },
}

pub struct DebugHookState {
    pub breakpoints: HashMap<String, HashSet<usize>>,
    /// Lock-free-to-read live breakpoints shared with DAP/CLI so `setBreakpoints`
    /// never blocks when the debuggee is running.
    pub live_breakpoints: Arc<RwLock<HashMap<String, HashSet<usize>>>>,
    pub function_breakpoints: Arc<Mutex<HashSet<String>>>,
    pub step_mode: StepMode,
    pub cmd_rx: Receiver<DebugCommand>,
    pub event_tx: Sender<DebugEvent>,
    pub call_stack: Vec<DebugCallFrame>,
    pub task_stacks: BTreeMap<u64, DebugTaskState>,
    pub active_paused_task: Option<u64>,
    pub step_target_task: Option<u64>,
    pub pause_gate: Arc<Mutex<()>>,
    pub capture_output: Arc<AtomicBool>,
    pub pause_requested: Arc<AtomicBool>,
    pub quit_requested: Arc<AtomicBool>,
    pub is_paused: Arc<AtomicBool>,
    pub active_thread_id: Arc<AtomicU64>,
}

pub struct DebugHandle {
    pub cmd_tx: Sender<DebugCommand>,
    pub event_rx: Receiver<DebugEvent>,
}

impl DebugHandle {
    pub fn send(&self, cmd: DebugCommand) -> Result<(), mpsc::SendError<DebugCommand>> {
        self.cmd_tx.send(cmd)
    }

    pub fn recv_event(&self) -> Result<DebugEvent, mpsc::RecvError> {
        self.event_rx.recv()
    }

    pub fn try_recv_event(&self) -> Result<DebugEvent, mpsc::TryRecvError> {
        self.event_rx.try_recv()
    }
}

pub fn create_debug_channel() -> (Arc<Mutex<DebugHookState>>, DebugHandle) {
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let (event_tx, event_rx) = mpsc::channel();
    let mut task_stacks = BTreeMap::new();
    task_stacks.insert(
        1,
        DebugTaskState {
            name: "main".to_string(),
            call_stack: Vec::new(),
            paused_scopes: None,
        },
    );
    let state = Arc::new(Mutex::new(DebugHookState {
        breakpoints: HashMap::new(),
        live_breakpoints: Arc::new(RwLock::new(HashMap::new())),
        function_breakpoints: Arc::new(Mutex::new(HashSet::new())),
        step_mode: StepMode::StepInto,
        cmd_rx,
        event_tx,
        call_stack: Vec::new(),
        task_stacks,
        active_paused_task: None,
        step_target_task: None,
        pause_gate: Arc::new(Mutex::new(())),
        capture_output: Arc::new(AtomicBool::new(false)),
        pause_requested: Arc::new(AtomicBool::new(false)),
        quit_requested: Arc::new(AtomicBool::new(false)),
        is_paused: Arc::new(AtomicBool::new(false)),
        active_thread_id: Arc::new(AtomicU64::new(1)),
    }));
    let handle = DebugHandle { cmd_tx, event_rx };
    (state, handle)
}
