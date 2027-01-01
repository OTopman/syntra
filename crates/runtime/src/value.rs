use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use syntra_syntax::ast::{Block, Expr};

static NEXT_TASK_ID: AtomicUsize = AtomicUsize::new(1);
static NEXT_CHAN_ID: AtomicUsize = AtomicUsize::new(1);
static NEXT_SYNC_ID: AtomicUsize = AtomicUsize::new(1);
static SHUTDOWN_SIGNAL_FLAG: AtomicBool = AtomicBool::new(false);

extern "C" fn syntra_rust_shutdown_handler(_sig: i32) {
    SHUTDOWN_SIGNAL_FLAG.store(true, Ordering::SeqCst);
}

pub fn signal_trap_shutdown() {
    #[cfg(unix)]
    unsafe {
        unsafe extern "C" {
            fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
        }
        const SIGINT: i32 = 2;
        const SIGTERM: i32 = 15;
        let _ = signal(SIGINT, syntra_rust_shutdown_handler);
        let _ = signal(SIGTERM, syntra_rust_shutdown_handler);
    }
    #[cfg(windows)]
    unsafe {
        unsafe extern "C" {
            fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
        }
        const SIGINT: i32 = 2;
        const SIGTERM: i32 = 15;
        let _ = signal(SIGINT, syntra_rust_shutdown_handler);
        let _ = signal(SIGTERM, syntra_rust_shutdown_handler);
    }
}

pub fn signal_should_shutdown() -> bool {
    SHUTDOWN_SIGNAL_FLAG.load(Ordering::SeqCst)
}

pub fn signal_reset() {
    SHUTDOWN_SIGNAL_FLAG.store(false, Ordering::SeqCst);
}

#[derive(Clone)]
pub struct SyntraMutexHandle {
    pub id: usize,
    state: Arc<(Mutex<bool>, Condvar)>,
}

impl SyntraMutexHandle {
    pub fn new() -> Self {
        Self {
            id: NEXT_SYNC_ID.fetch_add(1, Ordering::Relaxed),
            state: Arc::new((Mutex::new(false), Condvar::new())),
        }
    }

    pub fn lock(&self) {
        let (mtx, cv) = &*self.state;
        let mut locked = lock_unpoison(mtx);
        while *locked {
            locked = cv
                .wait(locked)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        *locked = true;
    }

    pub fn try_lock(&self) -> bool {
        let (mtx, _) = &*self.state;
        let mut locked = lock_unpoison(mtx);
        if *locked {
            false
        } else {
            *locked = true;
            true
        }
    }

    pub fn unlock(&self) {
        let (mtx, cv) = &*self.state;
        let mut locked = lock_unpoison(mtx);
        *locked = false;
        cv.notify_one();
    }
}

impl Default for SyntraMutexHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl PartialEq for SyntraMutexHandle {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl fmt::Debug for SyntraMutexHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Mutex(id={})", self.id)
    }
}

#[derive(Clone)]
pub struct AtomicIntHandle {
    pub id: usize,
    pub value: Arc<AtomicI64>,
}

impl AtomicIntHandle {
    pub fn new(initial: i64) -> Self {
        Self {
            id: NEXT_SYNC_ID.fetch_add(1, Ordering::Relaxed),
            value: Arc::new(AtomicI64::new(initial)),
        }
    }
}

impl PartialEq for AtomicIntHandle {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl fmt::Debug for AtomicIntHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AtomicInt(id={})", self.id)
    }
}

#[derive(Debug, Clone)]
pub struct ThrownTaskError {
    pub class_name: String,
    pub message: String,
    pub code: String,
    pub obj: Value,
    pub frames: Vec<syntra_diagnostics::TraceFrameInfo>,
    pub causes: Vec<syntra_diagnostics::CauseTraceInfo>,
    pub span: syntra_diagnostics::Span,
}

#[derive(Debug, Clone)]
pub enum TaskError {
    Message(String),
    Thrown(Box<ThrownTaskError>),
}

impl fmt::Display for TaskError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TaskError::Message(m) => write!(f, "{m}"),
            TaskError::Thrown(t) => write!(f, "{}: {}", t.class_name, t.message),
        }
    }
}

pub type TaskResult = Result<Value, TaskError>;
pub type ScopeMap = Arc<Mutex<HashMap<String, Value>>>;
pub const MAX_SECURE_RANDOM_BYTES: usize = 1_048_576;
const MAX_VALUE_RECURSION_DEPTH: usize = 64;

/// Acquire a mutex without panicking on poison from an earlier unwind.
#[inline]
pub fn lock_unpoison<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn publish_task_result(shared: &(Mutex<Option<TaskResult>>, Condvar), result: TaskResult) {
    let (lock, cvar) = shared;
    let mut result_guard = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *result_guard = Some(result);
    cvar.notify_all();
}

/// Read random bytes from the operating system CSPRNG. The limit keeps the
/// public API from turning one request into an unbounded allocation.
pub fn secure_random_bytes(count: usize) -> Result<Vec<u8>, String> {
    if count > MAX_SECURE_RANDOM_BYTES {
        return Err(format!(
            "SecureRandom request exceeds the {MAX_SECURE_RANDOM_BYTES}-byte limit"
        ));
    }
    let mut bytes = vec![0; count];
    if bytes.is_empty() {
        return Ok(bytes);
    }

    #[cfg(unix)]
    {
        use std::io::Read;
        std::fs::File::open("/dev/urandom")
            .and_then(|mut source| source.read_exact(&mut bytes))
            .map_err(|err| format!("operating system random source failed: {err}"))?;
        Ok(bytes)
    }

    #[cfg(windows)]
    {
        use std::ffi::c_void;

        #[link(name = "bcrypt")]
        unsafe extern "system" {
            fn BCryptGenRandom(
                algorithm: *mut c_void,
                buffer: *mut u8,
                length: u32,
                flags: u32,
            ) -> i32;
        }

        let length = u32::try_from(bytes.len())
            .map_err(|_| "SecureRandom request is too large for the platform API".to_string())?;
        // BCRYPT_USE_SYSTEM_PREFERRED_RNG
        let status = unsafe {
            BCryptGenRandom(std::ptr::null_mut(), bytes.as_mut_ptr(), length, 0x00000002)
        };
        if status >= 0 {
            Ok(bytes)
        } else {
            Err(format!(
                "operating system random source failed with NTSTATUS {status:#x}"
            ))
        }
    }

    #[cfg(not(any(unix, windows)))]
    {
        Err("operating system random source is unsupported on this platform".to_string())
    }
}

#[derive(Debug)]
pub struct ChannelState {
    pub queue: Mutex<VecDeque<Value>>,
    pub cond: Condvar,
    pub not_full: Condvar,
    pub capacity: usize,
    pub closed: AtomicBool,
}

impl ChannelState {
    pub fn send(&self, val: Value) -> bool {
        let mut q = lock_unpoison(&self.queue);
        if self.closed.load(Ordering::SeqCst) {
            return false;
        }
        while q.len() >= self.capacity && !self.closed.load(Ordering::SeqCst) {
            q = self
                .not_full
                .wait(q)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        if self.closed.load(Ordering::SeqCst) {
            return false;
        }
        q.push_back(val);
        self.cond.notify_one();
        true
    }

    pub fn send_with_help<F>(&self, val: Value, mut help: F) -> bool
    where
        F: FnMut(),
    {
        let mut pending = Some(val);
        loop {
            let q = lock_unpoison(&self.queue);
            if self.closed.load(Ordering::SeqCst) {
                return false;
            }
            if q.len() < self.capacity {
                let mut q = q;
                q.push_back(pending.take().expect("pending channel value"));
                self.cond.notify_one();
                return true;
            }
            let (q, _) = self
                .not_full
                .wait_timeout(q, std::time::Duration::from_millis(10))
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            drop(q);
            help();
        }
    }

    pub fn recv(&self) -> Option<Value> {
        let mut q = lock_unpoison(&self.queue);
        loop {
            if !q.is_empty() {
                let val = q.pop_front().expect("queue checked non-empty");
                self.not_full.notify_one();
                return Some(val);
            }
            if self.closed.load(Ordering::SeqCst) {
                return None;
            }
            q = self
                .cond
                .wait(q)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }

    pub fn recv_with_help<F>(&self, mut help: F) -> Option<Value>
    where
        F: FnMut(),
    {
        loop {
            let mut q = lock_unpoison(&self.queue);
            if !q.is_empty() {
                let val = q.pop_front().expect("queue checked non-empty");
                self.not_full.notify_one();
                return Some(val);
            }
            if self.closed.load(Ordering::SeqCst) {
                return None;
            }
            let (q, _) = self
                .cond
                .wait_timeout(q, std::time::Duration::from_millis(10))
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            drop(q);
            help();
        }
    }

    pub fn close(&self) {
        let _q = lock_unpoison(&self.queue);
        self.closed.store(true, Ordering::SeqCst);
        self.cond.notify_all();
        self.not_full.notify_all();
    }

    pub fn len(&self) -> usize {
        lock_unpoison(&self.queue).len()
    }

    pub fn is_empty(&self) -> bool {
        lock_unpoison(&self.queue).is_empty()
    }

    pub fn try_recv(&self) -> Option<Value> {
        let mut q = lock_unpoison(&self.queue);
        if !q.is_empty() {
            let val = q.pop_front().expect("queue checked non-empty");
            self.not_full.notify_one();
            Some(val)
        } else {
            None
        }
    }

    pub fn try_send(&self, val: Value) -> bool {
        let mut q = lock_unpoison(&self.queue);
        if self.closed.load(Ordering::SeqCst) {
            return false;
        }
        if q.len() >= self.capacity {
            return false;
        }
        q.push_back(val);
        self.cond.notify_one();
        true
    }
}

#[derive(Clone)]
pub struct ChannelHandle {
    pub id: usize,
    pub state: Arc<ChannelState>,
}

impl ChannelHandle {
    pub const DEFAULT_CAPACITY: usize = 1024;

    pub fn new(capacity: usize) -> Self {
        let bounded_cap = capacity.max(1);
        Self {
            id: NEXT_CHAN_ID.fetch_add(1, Ordering::Relaxed),
            state: Arc::new(ChannelState {
                queue: Mutex::new(VecDeque::with_capacity(bounded_cap.min(64))),
                cond: Condvar::new(),
                not_full: Condvar::new(),
                capacity: bounded_cap,
                closed: AtomicBool::new(false),
            }),
        }
    }
}

impl Default for ChannelHandle {
    fn default() -> Self {
        Self::new(Self::DEFAULT_CAPACITY)
    }
}

#[cfg(test)]
mod channel_close_tests {
    use super::{ChannelHandle, Value};
    use std::sync::{mpsc, Arc, Barrier};
    use std::thread;
    use std::time::Duration;

    #[test]
    fn close_wakes_blocked_receiver_and_rejects_later_sends() {
        for _ in 0..100 {
            let channel = ChannelHandle::new(1);
            let barrier = Arc::new(Barrier::new(2));
            let (result_tx, result_rx) = mpsc::channel();
            let receiver_state = channel.state.clone();
            let receiver_barrier = barrier.clone();

            let receiver = thread::spawn(move || {
                receiver_barrier.wait();
                result_tx.send(receiver_state.recv()).unwrap();
            });

            barrier.wait();
            channel.state.close();
            assert_eq!(
                result_rx.recv_timeout(Duration::from_secs(1)).unwrap(),
                None
            );
            receiver.join().unwrap();
            assert!(!channel.state.try_send(Value::Int(1)));
            assert!(!channel.state.send(Value::Int(2)));
        }
    }

    #[test]
    fn close_wakes_blocked_sender_without_enqueueing_after_close() {
        for _ in 0..100 {
            let channel = ChannelHandle::new(1);
            assert!(channel.state.try_send(Value::Int(0)));
            let barrier = Arc::new(Barrier::new(2));
            let (result_tx, result_rx) = mpsc::channel();
            let sender_state = channel.state.clone();
            let sender_barrier = barrier.clone();

            let sender = thread::spawn(move || {
                sender_barrier.wait();
                result_tx.send(sender_state.send(Value::Int(1))).unwrap();
            });

            barrier.wait();
            channel.state.close();
            assert!(!result_rx.recv_timeout(Duration::from_secs(1)).unwrap());
            sender.join().unwrap();
            assert_eq!(channel.state.len(), 1);
            assert_eq!(channel.state.try_recv(), Some(Value::Int(0)));
            assert_eq!(channel.state.try_recv(), None);
        }
    }
}

#[cfg(test)]
mod value_equality_tests {
    use super::{Instance, Value};
    use std::collections::HashMap;
    use std::sync::{mpsc, Arc, Barrier, Mutex};
    use std::thread;
    use std::time::Duration;

    #[test]
    fn opposite_order_container_equality_completes_without_lock_inversion() {
        let left_array = Value::Array(Arc::new(Mutex::new(vec![Value::Int(1)])));
        let right_array = Value::Array(Arc::new(Mutex::new(vec![Value::Int(1)])));

        let left_map = Value::Map(Arc::new(Mutex::new(HashMap::from([(
            "value".to_string(),
            Value::Int(1),
        )]))));
        let right_map = Value::Map(Arc::new(Mutex::new(HashMap::from([(
            "value".to_string(),
            Value::Int(1),
        )]))));

        let left_object = Value::Object(Arc::new(Mutex::new(Instance {
            class_name: "Box".to_string(),
            fields: HashMap::from([("value".to_string(), Value::Int(1))]),
        })));
        let right_object = Value::Object(Arc::new(Mutex::new(Instance {
            class_name: "Box".to_string(),
            fields: HashMap::from([("value".to_string(), Value::Int(1))]),
        })));

        let pairs = Arc::new(vec![
            (left_array, right_array),
            (left_map, right_map),
            (left_object, right_object),
        ]);
        let barrier = Arc::new(Barrier::new(3));
        let (done_tx, done_rx) = mpsc::channel();

        for reverse in [false, true] {
            let pairs = pairs.clone();
            let barrier = barrier.clone();
            let done_tx = done_tx.clone();
            thread::spawn(move || {
                barrier.wait();
                for _ in 0..1_000 {
                    for (left, right) in pairs.iter().map(|(left, right)| {
                        if reverse {
                            (right, left)
                        } else {
                            (left, right)
                        }
                    }) {
                        assert!(left == right);
                    }
                }
                done_tx.send(()).unwrap();
            });
        }

        barrier.wait();
        done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    }
}

impl PartialEq for ChannelHandle {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl fmt::Debug for ChannelHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Channel({})", self.id)
    }
}

#[derive(Clone)]
pub struct TaskHandle {
    pub id: usize,
    pub handle: Arc<Mutex<Option<std::thread::JoinHandle<TaskResult>>>>,
    pub shared_result: Arc<(Mutex<Option<TaskResult>>, Condvar)>,
    executor: Option<ThreadPoolHandle>,
}

impl TaskHandle {
    pub fn new(h: std::thread::JoinHandle<TaskResult>) -> Self {
        Self {
            id: NEXT_TASK_ID.fetch_add(1, Ordering::Relaxed),
            handle: Arc::new(Mutex::new(Some(h))),
            shared_result: Arc::new((Mutex::new(None), Condvar::new())),
            executor: None,
        }
    }

    pub fn new_pool(
        shared: Arc<(Mutex<Option<TaskResult>>, Condvar)>,
        executor: ThreadPoolHandle,
    ) -> Self {
        Self {
            id: NEXT_TASK_ID.fetch_add(1, Ordering::Relaxed),
            handle: Arc::new(Mutex::new(None)),
            shared_result: shared,
            executor: Some(executor),
        }
    }

    pub fn await_result(&self) -> TaskResult {
        let join_handle = lock_unpoison(&self.handle).take();
        if let Some(handle) = join_handle {
            let result = handle
                .join()
                .unwrap_or_else(|_| Err(TaskError::Message("Task execution panicked".to_string())));
            let (result_lock, cvar) = &*self.shared_result;
            let mut result_guard = result_lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if result_guard.is_none() {
                *result_guard = Some(result.clone());
                cvar.notify_all();
            }
            return result;
        }

        let (result_lock, cvar) = &*self.shared_result;
        if self.executor.is_none() {
            let mut result_guard = result_lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            while result_guard.is_none() {
                result_guard = cvar
                    .wait(result_guard)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
            }
            return result_guard.clone().unwrap();
        }
        loop {
            if let Some(result) = result_lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
            {
                return result;
            }
            if self
                .executor
                .as_ref()
                .is_some_and(ThreadPoolHandle::try_run_one)
            {
                continue;
            }
            let result_guard = result_lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(result) = result_guard.as_ref() {
                return result.clone();
            }
            let _ = cvar
                .wait_timeout(result_guard, std::time::Duration::from_millis(10))
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }

    pub fn is_done(&self) -> bool {
        let (result_lock, _) = &*self.shared_result;
        if result_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
        {
            return true;
        }
        let lock = lock_unpoison(&self.handle);
        if let Some(ref h) = *lock {
            h.is_finished()
        } else {
            false
        }
    }
}

impl PartialEq for TaskHandle {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl fmt::Debug for TaskHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Task({})", self.id)
    }
}

static NEXT_POOL_ID: AtomicUsize = AtomicUsize::new(1);
static ACTIVE_POOL_WORKERS: AtomicUsize = AtomicUsize::new(0);
const MAX_ACTIVE_POOL_WORKERS: usize = 128;
const MAX_ACTIVE_SPAWNED_TASKS: usize = 128;
static ACTIVE_SPAWNED_TASKS: AtomicUsize = AtomicUsize::new(0);

struct SpawnedTaskGuard;

impl Drop for SpawnedTaskGuard {
    fn drop(&mut self) {
        ACTIVE_SPAWNED_TASKS.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Spawns a bounded dedicated OS thread for `Task.spawn` (matching native `syntra_task_spawn`
/// semantics without eagerly reserving worker stacks or starving `ThreadPool` worker budgets).
pub fn spawn_bounded_task_thread<F>(task_name: &str, f: F) -> Result<TaskHandle, String>
where
    F: FnOnce() -> TaskResult + Send + 'static,
{
    let mut active = ACTIVE_SPAWNED_TASKS.load(Ordering::SeqCst);
    loop {
        let next = active
            .checked_add(1)
            .filter(|&n| n <= MAX_ACTIVE_SPAWNED_TASKS)
            .ok_or_else(|| {
                format!("Runtime task limit ({MAX_ACTIVE_SPAWNED_TASKS}) would be exceeded")
            })?;
        match ACTIVE_SPAWNED_TASKS.compare_exchange(
            active,
            next,
            Ordering::SeqCst,
            Ordering::SeqCst,
        ) {
            Ok(_) => break,
            Err(observed) => active = observed,
        }
    }
    // Create RAII guard immediately after CAS so any error or panic in Builder::spawn
    // (including e.g. invalid thread names) still decrements ACTIVE_SPAWNED_TASKS.
    let guard = SpawnedTaskGuard;
    let handle = std::thread::Builder::new()
        .name(task_name.to_string())
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            let _guard = guard;
            f()
        })
        .map_err(|err| format!("Could not spawn task thread: {err}"))?;
    Ok(TaskHandle::new(handle))
}

struct WorkerCountGuard;

impl Drop for WorkerCountGuard {
    fn drop(&mut self) {
        ACTIVE_POOL_WORKERS.fetch_sub(1, Ordering::SeqCst);
    }
}

pub type Job = Option<Box<dyn FnOnce() + Send + 'static>>;

#[derive(Clone)]
struct WorkerPoolContext {
    receiver: Arc<Mutex<std::sync::mpsc::Receiver<Job>>>,
    queued_jobs: Arc<AtomicUsize>,
    sender: Arc<std::sync::mpsc::Sender<Job>>,
}

impl WorkerPoolContext {
    fn try_run_one(&self) -> bool {
        let receiver = match self.receiver.try_lock() {
            Ok(receiver) => receiver,
            Err(std::sync::TryLockError::Poisoned(err)) => err.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return false,
        };
        match receiver.try_recv() {
            Ok(Some(job)) => {
                self.queued_jobs.fetch_sub(1, Ordering::SeqCst);
                drop(receiver);
                run_job_in_pool(self.clone(), job);
                true
            }
            Ok(None) => {
                drop(receiver);
                let _ = self.sender.send(None);
                false
            }
            Err(_) => false,
        }
    }
}

thread_local! {
    static CURRENT_WORKER_POOL: std::cell::RefCell<Option<WorkerPoolContext>> = const { std::cell::RefCell::new(None) };
}

fn run_job_in_pool(context: WorkerPoolContext, job: Box<dyn FnOnce() + Send + 'static>) {
    let previous = CURRENT_WORKER_POOL.with(|current| current.replace(Some(context)));
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
    CURRENT_WORKER_POOL.with(|current| {
        current.replace(previous);
    });
}

pub(crate) fn current_thread_is_runtime_worker() -> bool {
    CURRENT_WORKER_POOL.with(|current| current.borrow().is_some())
}

pub(crate) fn current_worker_try_run_one() -> bool {
    let context = CURRENT_WORKER_POOL.with(|current| current.borrow().clone());
    context.is_some_and(|context| context.try_run_one())
}

struct ThreadPoolInner {
    id: usize,
    workers: usize,
    sender: Arc<std::sync::mpsc::Sender<Job>>,
    threads: Arc<Mutex<Vec<std::thread::JoinHandle<()>>>>,
    receiver: Arc<Mutex<std::sync::mpsc::Receiver<Job>>>,
    queued_jobs: Arc<AtomicUsize>,
    queue_capacity: usize,
    shutdown: Arc<AtomicBool>,
    submission_lock: Arc<Mutex<()>>,
}

impl ThreadPoolInner {
    fn shutdown(&self) {
        {
            let _guard = lock_unpoison(&self.submission_lock);
            if self.shutdown.swap(true, Ordering::SeqCst) {
                return;
            }
            for _ in 0..self.workers {
                if self.sender.send(None).is_err() {
                    break;
                }
            }
        }

        let current = std::thread::current().id();
        let mut threads = lock_unpoison(&self.threads);
        for handle in threads.drain(..) {
            if handle.thread().id() != current {
                let _ = handle.join();
            }
        }
    }
}

impl Drop for ThreadPoolInner {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[derive(Clone)]
pub struct ThreadPoolHandle {
    inner: Arc<ThreadPoolInner>,
}

impl ThreadPoolHandle {
    pub fn new(workers: usize) -> Result<Self, String> {
        let workers = if workers == 0 {
            4
        } else {
            workers.clamp(1, 64)
        };
        let mut active = ACTIVE_POOL_WORKERS.load(Ordering::SeqCst);
        loop {
            let next = active
                .checked_add(workers)
                .filter(|next| *next <= MAX_ACTIVE_POOL_WORKERS)
                .ok_or_else(|| {
                    format!("Runtime worker limit ({MAX_ACTIVE_POOL_WORKERS}) would be exceeded")
                })?;
            match ACTIVE_POOL_WORKERS.compare_exchange(
                active,
                next,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => break,
                Err(observed) => active = observed,
            }
        }
        let queue_capacity = workers.saturating_mul(8).max(1);
        // The channel itself is unbounded so shutdown markers can always be
        // delivered, including when shutdown is called from a worker. Task
        // submissions are bounded separately with `queued_jobs` below.
        let (tx, rx) = std::sync::mpsc::channel::<Job>();
        let tx = Arc::new(tx);
        let rx = Arc::new(Mutex::new(rx));
        let queued_jobs = Arc::new(AtomicUsize::new(0));
        let mut threads = Vec::with_capacity(workers);

        for worker_index in 0..workers {
            let rx = Arc::clone(&rx);
            let queued_jobs = Arc::clone(&queued_jobs);
            let sender = Arc::clone(&tx);
            let h = std::thread::Builder::new()
                .name(format!("syntra-worker-{worker_index}"))
                .stack_size(16 * 1024 * 1024)
                .spawn(move || {
                    let context = WorkerPoolContext {
                        receiver: Arc::clone(&rx),
                        queued_jobs: Arc::clone(&queued_jobs),
                        sender,
                    };
                    let _count_guard = WorkerCountGuard;
                    while let Ok(msg) = {
                        let lock = rx.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                        lock.recv()
                    } {
                        match msg {
                            Some(job) => {
                                queued_jobs.fetch_sub(1, Ordering::SeqCst);
                                run_job_in_pool(context.clone(), job);
                            }
                            None => break,
                        }
                    }
                });
            match h {
                Ok(handle) => threads.push(handle),
                Err(err) => {
                    let unstarted = workers - threads.len();
                    ACTIVE_POOL_WORKERS.fetch_sub(unstarted, Ordering::SeqCst);
                    for _ in 0..threads.len() {
                        let _ = tx.send(None);
                    }
                    for handle in threads {
                        let _ = handle.join();
                    }
                    return Err(format!("Could not start runtime worker: {err}"));
                }
            }
        }

        Ok(Self {
            inner: Arc::new(ThreadPoolInner {
                id: NEXT_POOL_ID.fetch_add(1, Ordering::Relaxed),
                workers,
                sender: tx,
                threads: Arc::new(Mutex::new(threads)),
                receiver: rx,
                queued_jobs,
                queue_capacity,
                shutdown: Arc::new(AtomicBool::new(false)),
                submission_lock: Arc::new(Mutex::new(())),
            }),
        })
    }

    pub fn try_submit(&self, job: Box<dyn FnOnce() + Send + 'static>) -> Result<(), String> {
        let _guard = lock_unpoison(&self.inner.submission_lock);
        if self.inner.shutdown.load(Ordering::SeqCst) {
            return Err("ThreadPool is shut down".to_string());
        }
        let mut queued = self.inner.queued_jobs.load(Ordering::SeqCst);
        loop {
            if queued >= self.inner.queue_capacity {
                return Err("ThreadPool queue is full; task was not accepted".to_string());
            }
            match self.inner.queued_jobs.compare_exchange(
                queued,
                queued + 1,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => break,
                Err(observed) => queued = observed,
            }
        }
        if self.inner.sender.send(Some(job)).is_err() {
            self.inner.queued_jobs.fetch_sub(1, Ordering::SeqCst);
            return Err("ThreadPool is shut down".to_string());
        }
        Ok(())
    }

    pub(crate) fn try_run_one(&self) -> bool {
        let Ok(receiver) = self.inner.receiver.try_lock() else {
            return false;
        };
        match receiver.try_recv() {
            Ok(Some(job)) => {
                self.inner.queued_jobs.fetch_sub(1, Ordering::SeqCst);
                drop(receiver);
                run_job_in_pool(
                    WorkerPoolContext {
                        receiver: Arc::clone(&self.inner.receiver),
                        queued_jobs: Arc::clone(&self.inner.queued_jobs),
                        sender: Arc::clone(&self.inner.sender),
                    },
                    job,
                );
                true
            }
            Ok(None) => {
                drop(receiver);
                let _ = self.inner.sender.send(None);
                false
            }
            Err(_) => false,
        }
    }

    pub fn id(&self) -> usize {
        self.inner.id
    }

    pub fn workers(&self) -> usize {
        self.inner.workers
    }

    pub fn shutdown(&self) {
        self.inner.shutdown();
    }
}

static DEFAULT_TASK_EXECUTOR: OnceLock<Mutex<Option<ThreadPoolHandle>>> = OnceLock::new();

pub fn default_task_executor() -> Result<ThreadPoolHandle, String> {
    let executor = DEFAULT_TASK_EXECUTOR.get_or_init(|| Mutex::new(None));
    let mut executor = lock_unpoison(executor);
    if let Some(pool) = executor.as_ref() {
        return Ok(pool.clone());
    }

    let workers = std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(2)
        .clamp(1, 8);
    let pool = ThreadPoolHandle::new(workers)?;
    *executor = Some(pool.clone());
    Ok(pool)
}

impl PartialEq for ThreadPoolHandle {
    fn eq(&self, other: &Self) -> bool {
        self.inner.id == other.inner.id
    }
}

impl fmt::Debug for ThreadPoolHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ThreadPool({})", self.inner.id)
    }
}

static NEXT_NET_ID: AtomicUsize = AtomicUsize::new(1);
static NEXT_ARENA_ID: AtomicUsize = AtomicUsize::new(1);

struct ArenaState {
    allocated_bytes: usize,
    is_destroyed: bool,
    allocations: Vec<Value>,
}

#[derive(Clone)]
pub struct ArenaHandle {
    pub id: usize,
    pub capacity: usize,
    state: Arc<Mutex<ArenaState>>,
}

impl ArenaHandle {
    pub fn new(capacity: usize) -> Self {
        Self {
            id: NEXT_ARENA_ID.fetch_add(1, Ordering::Relaxed),
            capacity: if capacity == 0 { 65536 } else { capacity },
            state: Arc::new(Mutex::new(ArenaState {
                allocated_bytes: 0,
                is_destroyed: false,
                allocations: Vec::new(),
            })),
        }
    }

    pub fn alloc(&self, val: Value) -> Result<Value, String> {
        let size = match &val {
            Value::Object(_) => 64usize,
            Value::Array(a) => 32usize
                .checked_add(
                    lock_unpoison(a)
                        .len()
                        .checked_mul(8)
                        .ok_or_else(|| "Arena allocation size overflow".to_string())?,
                )
                .ok_or_else(|| "Arena allocation size overflow".to_string())?,
            Value::String(s) => 24usize
                .checked_add(s.len())
                .ok_or_else(|| "Arena allocation size overflow".to_string())?,
            Value::Enum { fields, .. } => fields
                .len()
                .checked_add(1)
                .and_then(|n| n.checked_mul(8))
                .ok_or_else(|| "Arena allocation size overflow".to_string())?,
            _ => 16usize,
        };
        let aligned_size = size
            .checked_add(7)
            .map(|n| n & !7)
            .ok_or_else(|| "Arena allocation size overflow".to_string())?;

        let mut state = lock_unpoison(&self.state);
        if state.is_destroyed {
            return Err("Cannot allocate in destroyed Arena domain".to_string());
        }
        let next = state
            .allocated_bytes
            .checked_add(aligned_size)
            .ok_or_else(|| "Arena allocation accounting overflow".to_string())?;
        if next > self.capacity {
            let used = state.allocated_bytes;
            return Err(format!(
                "Arena capacity exceeded: requested {aligned_size} bytes with {used} of {} used",
                self.capacity
            ));
        }
        state
            .allocations
            .try_reserve(1)
            .map_err(|_| "Arena allocation bookkeeping failed".to_string())?;
        state.allocations.push(val.clone());
        state.allocated_bytes = next;
        Ok(val)
    }

    pub fn reset(&self) {
        let mut state = lock_unpoison(&self.state);
        state.allocations.clear();
        state.allocated_bytes = 0;
    }

    pub fn destroy(&self) {
        let mut state = lock_unpoison(&self.state);
        state.is_destroyed = true;
        state.allocations.clear();
        state.allocated_bytes = 0;
    }

    pub fn is_destroyed(&self) -> bool {
        lock_unpoison(&self.state).is_destroyed
    }

    pub fn allocated_bytes(&self) -> usize {
        lock_unpoison(&self.state).allocated_bytes
    }
}

impl PartialEq for ArenaHandle {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl fmt::Debug for ArenaHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Arena(id={}, allocated={})",
            self.id,
            self.allocated_bytes()
        )
    }
}

#[derive(Clone)]
pub struct TcpListenerHandle {
    pub id: usize,
    pub port: u16,
    pub listener: Arc<Mutex<Option<std::net::TcpListener>>>,
    pub tls_server_ctx: Option<Arc<crate::tls::TlsServerContext>>,
    pub closed: Arc<AtomicBool>,
}

impl TcpListenerHandle {
    pub fn new(port: u16, listener: std::net::TcpListener) -> Self {
        Self {
            id: NEXT_NET_ID.fetch_add(1, Ordering::Relaxed),
            port,
            listener: Arc::new(Mutex::new(Some(listener))),
            tls_server_ctx: None,
            closed: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn new_tls(
        port: u16,
        listener: std::net::TcpListener,
        tls_server_ctx: Arc<crate::tls::TlsServerContext>,
    ) -> Self {
        Self {
            id: NEXT_NET_ID.fetch_add(1, Ordering::Relaxed),
            port,
            listener: Arc::new(Mutex::new(Some(listener))),
            tls_server_ctx: Some(tls_server_ctx),
            closed: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn raw_handle(&self) -> Result<isize, String> {
        let lock = lock_unpoison(&self.listener);
        let Some(ref l) = *lock else {
            return Err("TcpListener is closed".to_string());
        };
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            Ok(l.as_raw_fd() as isize)
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawSocket;
            Ok(l.as_raw_socket() as isize)
        }
        #[cfg(not(any(unix, windows)))]
        {
            Err("TcpListener raw handle unsupported on this OS".to_string())
        }
    }

    pub fn set_nonblocking(&self, enabled: bool) -> Result<(), String> {
        let lock = lock_unpoison(&self.listener);
        let Some(ref l) = *lock else {
            return Err("TcpListener is closed".to_string());
        };
        l.set_nonblocking(enabled)
            .map_err(|e| format!("TcpListener.setNonBlocking failed: {e}"))
    }
}

impl PartialEq for TcpListenerHandle {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl fmt::Debug for TcpListenerHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "TcpListener(port={})", self.port)
    }
}

pub enum TcpTransport {
    Plain(std::net::TcpStream),
    Tls(Arc<Mutex<crate::tls::TlsTcpStream>>),
}

impl std::io::Read for TcpTransport {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            TcpTransport::Plain(s) => s.read(buf),
            TcpTransport::Tls(t) => lock_unpoison(t).read(buf),
        }
    }
}

impl std::io::Write for TcpTransport {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            TcpTransport::Plain(s) => s.write(buf),
            TcpTransport::Tls(t) => lock_unpoison(t).write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            TcpTransport::Plain(s) => s.flush(),
            TcpTransport::Tls(t) => lock_unpoison(t).flush(),
        }
    }
}

#[derive(Clone)]
pub struct TcpStreamHandle {
    pub id: usize,
    pub stream: Arc<Mutex<Option<TcpTransport>>>,
    raw_shutdown: Arc<Mutex<Option<std::net::TcpStream>>>,
    pub read_lock: Arc<Mutex<()>>,
    pub write_lock: Arc<Mutex<()>>,
    pub last_read_timed_out: Arc<AtomicBool>,
    pub last_tls_interest: Arc<AtomicUsize>,
}

impl TcpStreamHandle {
    pub fn new(stream: std::net::TcpStream) -> Self {
        let raw_shutdown = stream.try_clone().ok();
        Self {
            id: NEXT_NET_ID.fetch_add(1, Ordering::Relaxed),
            stream: Arc::new(Mutex::new(Some(TcpTransport::Plain(stream)))),
            raw_shutdown: Arc::new(Mutex::new(raw_shutdown)),
            read_lock: Arc::new(Mutex::new(())),
            write_lock: Arc::new(Mutex::new(())),
            last_read_timed_out: Arc::new(AtomicBool::new(false)),
            last_tls_interest: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub fn new_tls(tls_stream: crate::tls::TlsTcpStream) -> Self {
        let raw_shutdown = tls_stream.try_clone_raw();
        Self {
            id: NEXT_NET_ID.fetch_add(1, Ordering::Relaxed),
            stream: Arc::new(Mutex::new(Some(TcpTransport::Tls(Arc::new(Mutex::new(
                tls_stream,
            )))))),
            raw_shutdown: Arc::new(Mutex::new(raw_shutdown)),
            read_lock: Arc::new(Mutex::new(())),
            write_lock: Arc::new(Mutex::new(())),
            last_read_timed_out: Arc::new(AtomicBool::new(false)),
            last_tls_interest: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub fn raw_handle(&self) -> Result<isize, String> {
        let lock = lock_unpoison(&self.stream);
        match lock.as_ref() {
            Some(TcpTransport::Plain(s)) => {
                #[cfg(unix)]
                {
                    use std::os::fd::AsRawFd;
                    Ok(s.as_raw_fd() as isize)
                }
                #[cfg(windows)]
                {
                    use std::os::windows::io::AsRawSocket;
                    Ok(s.as_raw_socket() as isize)
                }
                #[cfg(not(any(unix, windows)))]
                {
                    Err("TcpStream raw handle unsupported on this OS".to_string())
                }
            }
            Some(TcpTransport::Tls(t)) => lock_unpoison(t).raw_handle(),
            None => Err("TcpStream is closed".to_string()),
        }
    }

    pub fn set_nonblocking(&self, enabled: bool) -> Result<(), String> {
        let fd = self.raw_handle()?;
        crate::io_poll::set_fd_nonblocking(fd, enabled)
            .map_err(|e| format!("TcpStream.setNonBlocking failed: {e}"))
    }

    pub fn try_read_bytes(&self, max_len: usize) -> Result<Option<Vec<u8>>, String> {
        use std::io::Read;
        let cap = max_len.clamp(1, 16 * 1024 * 1024);
        let mut lock = lock_unpoison(&self.stream);
        match lock.as_mut() {
            Some(TcpTransport::Plain(s)) => {
                let mut buf = vec![0u8; cap];
                match s.read(&mut buf) {
                    Ok(0) => {
                        self.last_tls_interest.store(0, Ordering::SeqCst);
                        Ok(Some(Vec::new()))
                    }
                    Ok(n) => {
                        buf.truncate(n);
                        self.last_tls_interest.store(0, Ordering::SeqCst);
                        Ok(Some(buf))
                    }
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                        ) =>
                    {
                        self.last_tls_interest.store(0, Ordering::SeqCst);
                        Ok(None)
                    }
                    Err(e) => Err(format!("TcpStream.tryReadBytes failed: {e}")),
                }
            }
            Some(TcpTransport::Tls(t)) => {
                let mut buf = vec![0u8; cap];
                let mut tls = lock_unpoison(t);
                match tls.try_read(&mut buf)? {
                    crate::tls::TlsNbIo::Bytes(n) => {
                        buf.truncate(n);
                        self.last_tls_interest.store(0, Ordering::SeqCst);
                        Ok(Some(buf))
                    }
                    crate::tls::TlsNbIo::Eof => {
                        self.last_tls_interest.store(0, Ordering::SeqCst);
                        Ok(Some(Vec::new()))
                    }
                    crate::tls::TlsNbIo::WantRead => {
                        self.last_tls_interest.store(1, Ordering::SeqCst);
                        Ok(None)
                    }
                    crate::tls::TlsNbIo::WantWrite => {
                        self.last_tls_interest.store(2, Ordering::SeqCst);
                        Ok(None)
                    }
                }
            }
            None => Err("TcpStream is closed".to_string()),
        }
    }

    pub fn try_write_bytes(&self, data: &[u8]) -> Result<usize, String> {
        use std::io::Write;
        if data.is_empty() {
            return Ok(0);
        }
        let mut lock = lock_unpoison(&self.stream);
        match lock.as_mut() {
            Some(TcpTransport::Plain(s)) => match s.write(data) {
                Ok(n) => {
                    self.last_tls_interest.store(0, Ordering::SeqCst);
                    Ok(n)
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                    ) =>
                {
                    self.last_tls_interest.store(0, Ordering::SeqCst);
                    Ok(0)
                }
                Err(e) => Err(format!("TcpStream.tryWriteBytes failed: {e}")),
            },
            Some(TcpTransport::Tls(t)) => {
                let mut tls = lock_unpoison(t);
                match tls.try_write(data)? {
                    crate::tls::TlsNbIo::Bytes(n) => {
                        self.last_tls_interest.store(0, Ordering::SeqCst);
                        Ok(n)
                    }
                    crate::tls::TlsNbIo::Eof => {
                        self.last_tls_interest.store(0, Ordering::SeqCst);
                        Err("TcpStream TLS peer closed during write".to_string())
                    }
                    crate::tls::TlsNbIo::WantRead => {
                        self.last_tls_interest.store(1, Ordering::SeqCst);
                        Ok(0)
                    }
                    crate::tls::TlsNbIo::WantWrite => {
                        self.last_tls_interest.store(2, Ordering::SeqCst);
                        Ok(0)
                    }
                }
            }
            None => Err("TcpStream is closed".to_string()),
        }
    }

    pub fn start_accept_tls(
        &self,
        cert_pem_path: &std::path::Path,
        key_pem_path: &std::path::Path,
    ) -> Result<i64, String> {
        let mut lock = lock_unpoison(&self.stream);
        let current = lock.take();
        match current {
            Some(TcpTransport::Plain(stream)) => {
                type TlsServerCtxCache =
                    Mutex<HashMap<(String, String), Arc<crate::tls::TlsServerContext>>>;
                static NB_SERVER_CTX_CACHE: OnceLock<TlsServerCtxCache> = OnceLock::new();
                let cache = NB_SERVER_CTX_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
                let key = (
                    cert_pem_path.to_string_lossy().into_owned(),
                    key_pem_path.to_string_lossy().into_owned(),
                );
                let server_ctx = {
                    let guard = lock_unpoison(cache);
                    guard.get(&key).cloned()
                };
                let server_ctx = match server_ctx {
                    Some(ctx) => ctx,
                    None => {
                        let created = Arc::new(crate::tls::TlsServerContext::new(
                            cert_pem_path,
                            key_pem_path,
                        )?);
                        let mut guard = lock_unpoison(cache);
                        if guard.len() >= 16 {
                            guard.clear();
                        }
                        guard.insert(key, Arc::clone(&created));
                        created
                    }
                };
                let _ = stream.set_nonblocking(true);
                let mut tls = crate::tls::TlsTcpStream::accept_nb_begin(stream, &server_ctx)?;
                let step = tls.handshake_step();
                *lock = Some(TcpTransport::Tls(Arc::new(Mutex::new(tls))));
                match step {
                    Ok(code) => {
                        self.last_tls_interest
                            .store(code.max(0) as usize, Ordering::SeqCst);
                        Ok(code)
                    }
                    Err(e) => {
                        self.last_tls_interest.store(0, Ordering::SeqCst);
                        Err(e)
                    }
                }
            }
            Some(TcpTransport::Tls(existing)) => {
                *lock = Some(TcpTransport::Tls(existing));
                Err("TcpStream is already upgraded to TLS".to_string())
            }
            None => Err("TcpStream is closed".to_string()),
        }
    }

    pub fn step_tls_handshake(&self) -> Result<i64, String> {
        let lock = lock_unpoison(&self.stream);
        match lock.as_ref() {
            Some(TcpTransport::Tls(t)) => {
                let mut tls = lock_unpoison(t);
                let code = tls.handshake_step()?;
                self.last_tls_interest
                    .store(code.max(0) as usize, Ordering::SeqCst);
                Ok(code)
            }
            Some(TcpTransport::Plain(_)) => {
                Err("TcpStream is not in a TLS handshake state".to_string())
            }
            None => Err("TcpStream is closed".to_string()),
        }
    }

    pub fn tls_pending_interest(&self) -> i64 {
        self.last_tls_interest.load(Ordering::SeqCst) as i64
    }

    pub fn set_read_timeout(&self, ms: i64) -> Result<(), String> {
        if !(0..=86_400_000).contains(&ms) {
            return Err("TCP read timeout must be between 0 and 86400000 ms".to_string());
        }
        let dur = if ms == 0 {
            None
        } else {
            Some(std::time::Duration::from_millis(ms as u64))
        };
        let raw = lock_unpoison(&self.raw_shutdown);
        if let Some(s) = raw.as_ref() {
            s.set_read_timeout(dur)
                .map_err(|e| format!("setReadTimeout failed: {e}"))
        } else {
            Err("cannot set read timeout on a closed TCP stream".to_string())
        }
    }

    pub fn set_write_timeout(&self, ms: i64) -> Result<(), String> {
        if !(0..=86_400_000).contains(&ms) {
            return Err("TCP write timeout must be between 0 and 86400000 ms".to_string());
        }
        let dur = if ms == 0 {
            None
        } else {
            Some(std::time::Duration::from_millis(ms as u64))
        };
        let raw = lock_unpoison(&self.raw_shutdown);
        if let Some(s) = raw.as_ref() {
            s.set_write_timeout(dur)
                .map_err(|e| format!("setWriteTimeout failed: {e}"))
        } else {
            Err("cannot set write timeout on a closed TCP stream".to_string())
        }
    }

    pub fn peer_addr(&self) -> String {
        let raw = lock_unpoison(&self.raw_shutdown);
        raw.as_ref()
            .and_then(|s| s.peer_addr().ok())
            .map(|a| a.to_string())
            .unwrap_or_default()
    }

    pub fn local_addr(&self) -> String {
        let raw = lock_unpoison(&self.raw_shutdown);
        raw.as_ref()
            .and_then(|s| s.local_addr().ok())
            .map(|a| a.to_string())
            .unwrap_or_default()
    }

    pub fn try_clone_stream(&self) -> std::io::Result<TcpTransport> {
        let lock = lock_unpoison(&self.stream);
        match lock.as_ref() {
            Some(TcpTransport::Plain(s)) => Ok(TcpTransport::Plain(s.try_clone()?)),
            Some(TcpTransport::Tls(t)) => Ok(TcpTransport::Tls(Arc::clone(t))),
            None => Err(std::io::Error::new(
                std::io::ErrorKind::NotConnected,
                "TcpStream is closed",
            )),
        }
    }

    pub fn upgrade_to_tls(
        &self,
        host: &str,
        ca_pem_path: Option<&std::path::Path>,
    ) -> Result<(), String> {
        let mut lock = lock_unpoison(&self.stream);
        let current = lock.take();
        match current {
            Some(TcpTransport::Plain(stream)) => {
                let timeout = std::time::Duration::from_secs(15);
                let _ = stream.set_read_timeout(Some(timeout));
                let _ = stream.set_write_timeout(Some(timeout));
                let raw_clone = stream.try_clone().ok();
                let tls = crate::tls::TlsTcpStream::upgrade(stream, host, ca_pem_path)?;
                *lock_unpoison(&self.raw_shutdown) = raw_clone;
                *lock = Some(TcpTransport::Tls(Arc::new(Mutex::new(tls))));
                Ok(())
            }
            Some(TcpTransport::Tls(existing)) => {
                *lock = Some(TcpTransport::Tls(existing));
                Err("TcpStream is already upgraded to TLS".to_string())
            }
            None => Err("TcpStream is closed".to_string()),
        }
    }

    pub fn accept_tls(
        &self,
        cert_pem_path: &std::path::Path,
        key_pem_path: &std::path::Path,
    ) -> Result<(), String> {
        let mut lock = lock_unpoison(&self.stream);
        let current = lock.take();
        match current {
            Some(TcpTransport::Plain(stream)) => {
                type TlsServerCtxCache =
                    Mutex<HashMap<(String, String), Arc<crate::tls::TlsServerContext>>>;
                static SERVER_CTX_CACHE: OnceLock<TlsServerCtxCache> = OnceLock::new();
                let cache = SERVER_CTX_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
                let key = (
                    cert_pem_path.to_string_lossy().into_owned(),
                    key_pem_path.to_string_lossy().into_owned(),
                );
                let server_ctx = {
                    let guard = lock_unpoison(cache);
                    guard.get(&key).cloned()
                };
                let server_ctx = match server_ctx {
                    Some(ctx) => ctx,
                    None => {
                        let created = Arc::new(crate::tls::TlsServerContext::new(
                            cert_pem_path,
                            key_pem_path,
                        )?);
                        let mut guard = lock_unpoison(cache);
                        if guard.len() >= 16 {
                            guard.clear();
                        }
                        guard.insert(key, Arc::clone(&created));
                        created
                    }
                };
                let timeout = std::time::Duration::from_secs(10);
                let _ = stream.set_read_timeout(Some(timeout));
                let _ = stream.set_write_timeout(Some(timeout));
                let raw_clone = stream.try_clone().ok();
                let tls = crate::tls::TlsTcpStream::accept(stream, &server_ctx)?;
                if let Some(ref raw) = raw_clone {
                    let _ = raw.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                    let _ = raw.set_write_timeout(Some(std::time::Duration::from_secs(5)));
                }
                *lock_unpoison(&self.raw_shutdown) = raw_clone;
                *lock = Some(TcpTransport::Tls(Arc::new(Mutex::new(tls))));
                Ok(())
            }
            Some(TcpTransport::Tls(existing)) => {
                *lock = Some(TcpTransport::Tls(existing));
                Err("TcpStream is already upgraded to TLS".to_string())
            }
            None => Err("TcpStream is closed".to_string()),
        }
    }

    pub fn close(&self) {
        // Shut down the cloned raw socket handle OUTSIDE the TLS mutex first so any thread
        // blocked inside SSL_read/SSL_write wakes immediately without deadlocking on `tls.lock()`.
        if let Some(raw) = lock_unpoison(&self.raw_shutdown).take() {
            let _ = raw.shutdown(std::net::Shutdown::Both);
        }
        let transport = lock_unpoison(&self.stream).take();
        if let Some(transport) = transport {
            match transport {
                TcpTransport::Plain(stream) => {
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                }
                TcpTransport::Tls(tls) => {
                    if let Ok(mut guard) = tls.try_lock() {
                        guard.shutdown();
                    }
                }
            }
        }
    }
}

impl PartialEq for TcpStreamHandle {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl fmt::Debug for TcpStreamHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "TcpStream(id={})", self.id)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Instance {
    pub class_name: String,
    pub fields: HashMap<String, Value>,
}

#[derive(Clone)]
pub struct IoPollerHandle {
    pub id: usize,
    pub poller: Arc<Mutex<Option<Arc<crate::io_poll::NativeIoPoller>>>>,
}

impl IoPollerHandle {
    pub fn new() -> Result<Self, String> {
        let native = crate::io_poll::NativeIoPoller::new()?;
        Ok(Self {
            id: NEXT_NET_ID.fetch_add(1, Ordering::Relaxed),
            poller: Arc::new(Mutex::new(Some(Arc::new(native)))),
        })
    }

    pub fn get_native(&self) -> Result<Arc<crate::io_poll::NativeIoPoller>, String> {
        let lock = lock_unpoison(&self.poller);
        lock.clone().ok_or_else(|| "IoPoller is closed".to_string())
    }

    pub fn close(&self) {
        let mut lock = lock_unpoison(&self.poller);
        let _ = lock.take();
    }
}

impl PartialEq for IoPollerHandle {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl fmt::Debug for IoPollerHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "IoPoller(id={})", self.id)
    }
}

#[derive(Debug, Clone)]
pub enum Value {
    Int(i64),
    Float(f64),
    Bool(bool),
    String(String),
    Null,
    Enum {
        enum_name: String,
        variant: String,
        tag: usize,
        fields: Vec<Value>,
    },
    Array(Arc<Mutex<Vec<Value>>>),
    Map(Arc<Mutex<HashMap<String, Value>>>),
    Object(Arc<Mutex<Instance>>),
    Task(TaskHandle),
    Channel(ChannelHandle),
    ThreadPool(ThreadPoolHandle),
    TcpListener(TcpListenerHandle),
    TcpStream(TcpStreamHandle),
    IoPoller(IoPollerHandle),
    Arena(ArenaHandle),
    Mutex(SyntraMutexHandle),
    AtomicInt(AtomicIntHandle),
    Lambda {
        params: Vec<String>,
        body_expr: Option<Box<Expr>>,
        body_block: Option<Block>,
        captured_scopes: Vec<ScopeMap>,
    },
    Void,
}

fn value_eq_inner(
    lhs: &Value,
    rhs: &Value,
    seen: &mut HashSet<(usize, usize)>,
    depth: usize,
) -> bool {
    if depth >= MAX_VALUE_RECURSION_DEPTH {
        return false;
    }
    match (lhs, rhs) {
        (Value::Int(a), Value::Int(b)) => a == b,
        (Value::Float(a), Value::Float(b)) => a == b,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::String(a), Value::String(b)) => a == b,
        (Value::Null, Value::Null) => true,
        (
            Value::Enum {
                enum_name: e1,
                tag: t1,
                fields: f1,
                ..
            },
            Value::Enum {
                enum_name: e2,
                tag: t2,
                fields: f2,
                ..
            },
        ) => {
            e1 == e2
                && t1 == t2
                && f1.len() == f2.len()
                && f1
                    .iter()
                    .zip(f2.iter())
                    .all(|(x, y)| value_eq_inner(x, y, seen, depth + 1))
        }
        (Value::Array(a), Value::Array(b)) => {
            if Arc::ptr_eq(a, b) {
                return true;
            }
            let pair = (Arc::as_ptr(a) as usize, Arc::as_ptr(b) as usize);
            if !seen.insert(pair) {
                return true;
            }
            let left = lock_unpoison(a).clone();
            let right = lock_unpoison(b).clone();
            let eq = left.len() == right.len()
                && left
                    .iter()
                    .zip(right.iter())
                    .all(|(x, y)| value_eq_inner(x, y, seen, depth + 1));
            seen.remove(&pair);
            eq
        }
        (Value::Map(a), Value::Map(b)) => {
            if Arc::ptr_eq(a, b) {
                return true;
            }
            let pair = (Arc::as_ptr(a) as usize, Arc::as_ptr(b) as usize);
            if !seen.insert(pair) {
                return true;
            }
            let left = lock_unpoison(a).clone();
            let right = lock_unpoison(b).clone();
            let eq = left.len() == right.len()
                && left.iter().all(|(k, lv)| {
                    right
                        .get(k)
                        .is_some_and(|rv| value_eq_inner(lv, rv, seen, depth + 1))
                });
            seen.remove(&pair);
            eq
        }
        (Value::Object(a), Value::Object(b)) => {
            if Arc::ptr_eq(a, b) {
                return true;
            }
            let pair = (Arc::as_ptr(a) as usize, Arc::as_ptr(b) as usize);
            if !seen.insert(pair) {
                return true;
            }
            let left = lock_unpoison(a).clone();
            let right = lock_unpoison(b).clone();
            let eq = left.class_name == right.class_name
                && left.fields.len() == right.fields.len()
                && left.fields.iter().all(|(k, lv)| {
                    right
                        .fields
                        .get(k)
                        .is_some_and(|rv| value_eq_inner(lv, rv, seen, depth + 1))
                });
            seen.remove(&pair);
            eq
        }
        (Value::Task(a), Value::Task(b)) => a == b,
        (Value::Channel(a), Value::Channel(b)) => a == b,
        (Value::ThreadPool(a), Value::ThreadPool(b)) => a == b,
        (Value::TcpListener(a), Value::TcpListener(b)) => a == b,
        (Value::TcpStream(a), Value::TcpStream(b)) => a == b,
        (Value::IoPoller(a), Value::IoPoller(b)) => a == b,
        (Value::Arena(a), Value::Arena(b)) => a == b,
        (Value::Mutex(a), Value::Mutex(b)) => a == b,
        (Value::AtomicInt(a), Value::AtomicInt(b)) => a == b,
        (Value::Void, Value::Void) => true,
        _ => false,
    }
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        let mut seen = HashSet::new();
        value_eq_inner(self, other, &mut seen, 0)
    }
}

impl Value {
    pub fn is_truthy(&self) -> bool {
        match self {
            Value::Bool(b) => *b,
            Value::Int(i) => *i != 0,
            Value::Float(f) => *f != 0.0,
            Value::String(s) => !s.is_empty(),
            Value::Null => false,
            Value::Enum { .. } => true,
            Value::Array(arr) => !lock_unpoison(arr).is_empty(),
            Value::Map(m) => !lock_unpoison(m).is_empty(),
            Value::Object(_) => true,
            Value::Task(_) => true,
            Value::Channel(_) => true,
            Value::ThreadPool(_) => true,
            Value::TcpListener(_) => true,
            Value::TcpStream(_) => true,
            Value::IoPoller(_) => true,
            Value::Arena(_) => true,
            Value::Mutex(_) => true,
            Value::AtomicInt(_) => true,
            Value::Lambda { .. } => true,
            Value::Void => false,
        }
    }

    fn fmt_with_seen(
        &self,
        f: &mut fmt::Formatter<'_>,
        seen: &mut HashSet<usize>,
        depth: usize,
    ) -> fmt::Result {
        if depth >= MAX_VALUE_RECURSION_DEPTH {
            return write!(f, "[MaxDepth]");
        }
        match self {
            Value::Int(i) => write!(f, "{i}"),
            Value::Float(fl) => write!(f, "{fl}"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::String(s) => write!(f, "{s}"),
            Value::Null => write!(f, "null"),
            Value::Enum {
                enum_name,
                variant,
                fields,
                ..
            } => {
                write!(f, "{enum_name}.{variant}")?;
                if !fields.is_empty() {
                    write!(f, "(")?;
                    for (i, v) in fields.iter().enumerate() {
                        if i > 0 {
                            write!(f, ", ")?;
                        }
                        v.fmt_with_seen(f, seen, depth + 1)?;
                    }
                    write!(f, ")")?;
                }
                Ok(())
            }
            Value::Array(arr) => {
                let id = Arc::as_ptr(arr) as usize;
                if !seen.insert(id) {
                    return write!(f, "[Circular]");
                }
                let snapshot = lock_unpoison(arr).clone();
                write!(f, "[")?;
                for (i, v) in snapshot.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    v.fmt_with_seen(f, seen, depth + 1)?;
                }
                write!(f, "]")?;
                seen.remove(&id);
                Ok(())
            }
            Value::Map(m) => {
                let id = Arc::as_ptr(m) as usize;
                if !seen.insert(id) {
                    return write!(f, "{{Circular}}");
                }
                let mut entries: Vec<(String, Value)> = lock_unpoison(m)
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                entries.sort_by(|a, b| a.0.cmp(&b.0));
                write!(f, "{{")?;
                for (i, (k, v)) in entries.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "\"{k}\": ")?;
                    v.fmt_with_seen(f, seen, depth + 1)?;
                }
                write!(f, "}}")?;
                seen.remove(&id);
                Ok(())
            }
            Value::Object(obj) => {
                let inst = lock_unpoison(obj);
                write!(f, "<{} instance>", inst.class_name)
            }
            Value::Task(t) => write!(f, "<Task #{}>", t.id),
            Value::Channel(c) => write!(f, "<Channel #{}>", c.id),
            Value::ThreadPool(p) => write!(f, "<ThreadPool #{} ({} workers)>", p.id(), p.workers()),
            Value::TcpListener(l) => write!(f, "<TcpListener port={}>", l.port),
            Value::TcpStream(s) => write!(f, "<TcpStream #{}>", s.id),
            Value::IoPoller(p) => write!(f, "<IoPoller #{}>", p.id),
            Value::Arena(a) => write!(
                f,
                "<Arena #{} (allocated={} bytes)>",
                a.id,
                a.allocated_bytes()
            ),
            Value::Mutex(m) => write!(f, "<Mutex #{}>", m.id),
            Value::AtomicInt(a) => write!(f, "<AtomicInt #{}>", a.id),
            Value::Lambda { params, .. } => {
                write!(f, "<lambda({})>", params.join(", "))
            }
            Value::Void => write!(f, "void"),
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut seen = HashSet::new();
        self.fmt_with_seen(f, &mut seen, 0)
    }
}
