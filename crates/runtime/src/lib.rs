//! # Syntra Runtime Engine
//!
//! The Syntra execution engine provides:
//! - Multi-paradigm AST tree-walk interpreter with scoped lexical environments
//! - Self-Adapting Runtime (SAR) dynamic adaptation governor and telemetry
//! - Deoptimization and on-stack replacement (OSR) state reconstruction
//! - Bounded least-recently-used (LRU) specialized code cache
//! - Dynamic pre-condition guards and invalidation callbacks
//! - Built-in zero-copy RFC 6455 WebSocket frame encoding and streaming
//! - Comprehensive profile-guided optimization (PGO) telemetry recorders

pub mod code_cache;
pub mod crypto;
pub mod db;
pub mod debug;
pub mod deopt;
pub mod eval;
pub mod ffi;
pub mod guards;
pub mod io_poll;
pub mod jit;
pub mod profile;
pub mod sar;
pub mod tls;
pub mod value;
pub mod websocket;

pub use code_cache::{
    CodeCache, CodeCacheEntry, CodeCacheError, SharedCodeCache, SpecialisationIdentity,
};
pub use debug::{
    create_debug_channel, DebugCommand, DebugEvent, DebugHandle, DebugHookState, DebugTaskState,
    DebugThreadInfo, PauseReason, StackFrame, StepMode,
};
pub use deopt::{ContinuationFrame, DeoptEvent, DeoptManager, DeoptReason};
pub use eval::{Interpreter, RuntimeError};
pub use guards::{DynamicGuard, GuardEvaluationResult, GuardManager, TypeTag};
pub use jit::CompiledJitFunction;
pub use profile::{
    FunctionProfile, HardwareProfile, LockedFunctionProfile, ProfileLockfile,
    RuntimeProfileCollector, RuntimeProfileData, SharedProfileCollector,
};
pub use sar::{AdaptationAction, SarEngine, SarTelemetry, SharedSarEngine, SpecialisationRequest};
pub use value::{Instance, Value};

use syntra_syntax::ast::Program;

/// Executes a parsed Syntra AST program without command-line arguments.
///
/// # Arguments
/// * `program` - The parsed AST program root.
///
/// # Returns
/// * `Ok(Value)` - The termination value returned by `main()`.
/// * `Err(RuntimeError)` - Any runtime evaluation or type violation error.
pub fn run(program: &Program) -> Result<Value, RuntimeError> {
    run_with_args(program, Vec::new())
}

/// Executes a parsed Syntra AST program passing command-line arguments accessible via `System.args()`.
///
/// # Arguments
/// * `program` - The parsed AST program root.
/// * `args` - Array of argument strings passed to the runtime.
///
/// # Returns
/// * `Ok(Value)` - The termination value returned by `main()`.
/// * `Err(RuntimeError)` - Any runtime evaluation or type violation error.
pub fn run_with_args(program: &Program, args: Vec<String>) -> Result<Value, RuntimeError> {
    let mut interp = Interpreter::new();
    interp.set_args(args);
    interp.run_program(program)
}

/// Executes a parsed Syntra AST program with live guard-checked SAR Cranelift JIT specialization.
pub fn run_with_sar(
    program: &Program,
    args: Vec<String>,
    sar: SharedSarEngine,
) -> Result<Value, RuntimeError> {
    let mut interp = Interpreter::new();
    interp.set_args(args);
    interp.sar = Some(sar);
    interp.run_program(program)
}

/// Executes a parsed Syntra program while recording runtime execution telemetry and hardware profiles.
///
/// # Arguments
/// * `program` - The parsed AST program root.
/// * `args` - Command-line argument strings.
///
/// # Returns
/// * `Ok((Value, RuntimeProfileData))` - The program exit value and the gathered profile metrics.
/// * `Err(RuntimeError)` - Any runtime evaluation or type violation error.
pub fn run_with_profiling(
    program: &Program,
    args: Vec<String>,
) -> Result<(Value, RuntimeProfileData), RuntimeError> {
    let mut interp = Interpreter::new();
    interp.set_args(args);
    interp.profiler.start();
    let val = interp.run_program(program)?;
    let profile = interp.profiler.finish();
    Ok((val, profile))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_runtime_array_sum_and_methods() {
        let src = r#"
        class Box {
            public int value;
            new(int v) { this.value = v; }
            public func get_val(): int { return this.value; }
        }

        func main(): int {
            Box[] boxes = [new Box(10), new Box(20), new Box(30)];
            int sum = 0;
            for b in boxes {
                sum = sum + b.get_val();
            }
            return sum;
        }
        "#;
        let prog = syntra_syntax::parse(src).expect("Parse error");
        let res = run(&prog).expect("Runtime error");
        assert_eq!(res, Value::Int(60));
    }

    #[test]
    fn array_get_push_and_length_methods_execute_with_element_values() {
        let source = r#"
            func main(): int {
                int[] numbers = [4, 7];
                int length = numbers.push(9);
                int selected = numbers.get(1);
                return length + selected + numbers.length();
            }
        "#;
        let program = syntra_syntax::parse(source).expect("array method source should parse");
        let result = run(&program).expect("array methods should execute");
        assert_eq!(result, Value::Int(13));
    }

    #[test]
    fn array_get_rejects_out_of_bounds_indices() {
        let source = r#"
            func main(): int {
                int[] numbers = [4];
                return numbers.get(1);
            }
        "#;
        let program = syntra_syntax::parse(source).expect("array method source should parse");
        let error = run(&program).expect_err("out-of-bounds get must fail");
        assert!(error.to_string().contains("Array index out of bounds"));
    }

    #[test]
    fn test_repl_eval_line() {
        let mut interp = Interpreter::new();
        let val1 = interp.eval_line("10 + 20 * 3").expect("eval error");
        assert_eq!(val1, Some(Value::Int(70)));

        interp.eval_line("int a = 15;").expect("decl error");
        let val2 = interp.eval_line("a * 2").expect("eval error");
        assert_eq!(val2, Some(Value::Int(30)));
    }

    #[test]
    fn test_math_namespace_multi_args() {
        let mut interp = Interpreter::new();
        let val1 = interp
            .eval_line("Math.min(50, 10, 80, 5)")
            .expect("eval error");
        assert_eq!(val1, Some(Value::Int(5)));

        let val2 = interp
            .eval_line("Math.max(50, 10, 80, 5)")
            .expect("eval error");
        assert_eq!(val2, Some(Value::Int(80)));

        let val3 = interp
            .eval_line("Math.min([100, 25, 999])")
            .expect("eval error");
        assert_eq!(val3, Some(Value::Int(25)));

        let val4 = interp
            .eval_line("Math.clamp(150, 0, 100)")
            .expect("eval error");
        assert_eq!(val4, Some(Value::Int(100)));
    }

    #[test]
    fn test_string_operations_and_chaining() {
        let mut interp = Interpreter::new();
        let val1 = interp
            .eval_line(r#""  Syntra  ".trim().toUpper()"#)
            .expect("eval error");
        assert_eq!(val1, Some(Value::String("SYNTRA".to_string())));

        let val2 = interp
            .eval_line(r#""hello world".contains("world")"#)
            .expect("eval error");
        assert_eq!(val2, Some(Value::Bool(true)));

        let val3 = interp
            .eval_line(r#""hello world".indexOf("world")"#)
            .expect("eval error");
        assert_eq!(val3, Some(Value::Int(6)));

        let val4 = interp
            .eval_line(r#""a,b,c".split(",")"#)
            .expect("eval error");
        if let Some(Value::Array(arr)) = val4 {
            assert_eq!(arr.lock().unwrap().len(), 3);
        } else {
            panic!("Expected array from split");
        }
    }

    #[test]
    fn string_slice_uses_unicode_scalar_boundaries_without_panicking() {
        let mut interp = Interpreter::new();
        let middle = interp
            .eval_line(r#""λ世界".slice(1, 3)"#)
            .expect("slice at Unicode scalar boundaries should not panic");
        assert_eq!(middle, Some(Value::String("世界".to_string())));

        let clamped = interp
            .eval_line(r#""λ世界".substring(-1, 2)"#)
            .expect("negative start should clamp safely");
        assert_eq!(clamped, Some(Value::String("λ世".to_string())));

        let past_end = interp
            .eval_line(r#""λ世界".slice(2, 99)"#)
            .expect("out-of-range end should clamp safely");
        assert_eq!(past_end, Some(Value::String("界".to_string())));
    }

    #[test]
    fn test_file_io_runtime_and_oop() {
        let tmp_path =
            std::env::temp_dir().join(format!("syntra_unit_test_{}.txt", std::process::id()));
        let path = tmp_path.to_string_lossy().replace('\\', "/");
        let src = format!(
            r#"
        func main(): int {{
            string path = "{path}";
            File.writeText(path, "Hello Unit Test\nSecond Line");
            bool ex = File.exists(path);
            string content = File.readText(path);
            int sz = File.size(path);
            File.delete(path);

            File f = new File(path);
            f.writeText("OOP Unit Test");
            string oop_content = f.readText();
            f.delete();

            if (ex && sz > 0 && oop_content == "OOP Unit Test") {{
                return 42;
            }}
            return 0;
        }}
        "#
        );

        let prog = syntra_syntax::parse(&src).expect("Parse error");
        let res = run(&prog).expect("Runtime error");
        assert_eq!(res, Value::Int(42));
    }

    #[test]
    fn test_system_and_error_handling_runtime() {
        let src = r#"
        func main(): int {
            int a = 10;
            int b = 20;
            string s = $"{a} + {b} = {a + b}";

            string caught = "";
            int finally_ran = 0;
            try {
                throw new Error("error 101");
            } catch (err) {
                caught = err.message;
            } finally {
                finally_ran = 1;
            }

            int now = System.timeMs();
            string[] args = System.args();

            if (s == "10 + 20 = 30" && caught == "error 101" && finally_ran == 1 && now > 0 && args.len() == 2) {
                return 77;
            }
            return 0;
        }
        "#;
        let prog = syntra_syntax::parse(src).expect("Parse error");
        let res = run_with_args(&prog, vec!["arg1".to_string(), "arg2".to_string()])
            .expect("Runtime error");
        assert_eq!(res, Value::Int(77));
    }

    #[test]
    fn test_maps_json_and_functional_runtime() {
        let src = r#"
        class Box<T> {
            T value;
            constructor(T value) {
                this.value = value;
            }
            func get(): T {
                return this.value;
            }
        }

        func main(): int {
            Map<string, int> m = new Map<string, int>();
            m.set("alpha", 10);
            m.set("beta", 20);
            m["gamma"] = 30;

            int a = m.get("alpha");
            int b = m["beta"];
            int c = m.get("gamma");
            int sz = m.len();

            bool has_b = m.has("beta");
            m.remove("beta");
            bool has_b_after = m.has("beta");

            string json = "{\"greeting\": \"hello\", \"count\": 42}";
            Map<string, string> parsed = Json.parse(json);
            string g = parsed.get("greeting");

            int[] numbers = [1, 2, 3, 4, 5];
            int[] doubled = numbers.map(x => x * 2);
            int[] filtered = doubled.filter(x => x > 4);
            int total = filtered.reduce((acc, x) => acc + x, 0);

            Box<int> boxInst = new Box<int>(100);
            int boxedVal = boxInst.get();

            if (a == 10 && b == 20 && c == 30 && sz == 3 && has_b && has_b_after == false && g == "hello" && total == 24 && boxedVal == 100) {
                return 99;
            }
            return 0;
        }
        "#;
        let prog = syntra_syntax::parse(src).expect("Parse error");
        let res = run(&prog).expect("Runtime error");
        assert_eq!(res, Value::Int(99));
    }

    #[test]
    fn test_concurrency_tasks_and_channels_runtime() {
        let src = r#"
        fn worker(int x): int {
            Task.sleep(10);
            return x * 2;
        }

        func main(): int {
            Task t = Task.spawn(worker, 21);
            int joined = t.join();

            Channel ch = new Channel();
            ch.send(100);
            ch.send(200);
            int v1 = ch.recv();
            int v2 = ch.recv();
            int sz = ch.len();

            if (joined == 42 && v1 == 100 && v2 == 200 && sz == 0) {
                return 777;
            }
            return 0;
        }
        "#;
        let prog = syntra_syntax::parse(src).expect("Parse error");
        let res = run(&prog).expect("Runtime error");
        assert_eq!(res, Value::Int(777));
    }

    #[test]
    fn test_task_result_is_repeatable_for_concurrent_and_cloned_waiters() {
        let task = crate::value::TaskHandle::new(std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(10));
            Ok(Value::Int(42))
        }));
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(3));
        let (result_tx, result_rx) = std::sync::mpsc::channel();
        let mut waiters = Vec::with_capacity(2);

        for _ in 0..2 {
            let task = task.clone();
            let barrier = barrier.clone();
            let result_tx = result_tx.clone();
            waiters.push(std::thread::spawn(move || {
                barrier.wait();
                result_tx.send(task.await_result()).unwrap();
            }));
        }

        barrier.wait();
        for _ in 0..2 {
            assert_eq!(
                result_rx
                    .recv_timeout(std::time::Duration::from_secs(1))
                    .unwrap()
                    .unwrap(),
                Value::Int(42)
            );
        }
        for waiter in waiters {
            waiter.join().unwrap();
        }
        assert_eq!(task.await_result().unwrap(), Value::Int(42));
    }

    #[test]
    fn test_async_and_spawn_task_errors_reach_await_catch_blocks() {
        let src = r#"
        async fn fail_async(): int {
            throw new Error("async failure");
        }

        func main(): int {
            string async_error = "";
            try {
                await fail_async();
            } catch (err) {
                async_error = err.message;
            }

            Task spawned = Task.spawn(() => {
                throw new Error("spawn failure");
            });
            string spawn_error = "";
            try {
                await spawned;
            } catch (err) {
                spawn_error = err.message;
            }

            if (async_error.contains("async failure") && spawn_error.contains("spawn failure")) {
                return 42;
            }
            return 0;
        }
        "#;
        let program = syntra_syntax::parse(src).expect("Parse error");
        assert_eq!(run(&program).expect("Runtime error"), Value::Int(42));

        let uncaught_src = r#"
        async fn fail_async(): int {
            throw new Error("uncaught async failure");
        }
        func main(): int {
            return await fail_async();
        }
        "#;
        let program = syntra_syntax::parse(uncaught_src).expect("Parse error");
        let error = run(&program).expect_err("uncaught task failure must reach the caller");
        assert!(error.to_string().contains("uncaught async failure"));
    }

    #[test]
    fn test_for_loop_scope_is_restored_on_return_and_errors() {
        let mut interp = Interpreter::new();
        interp
            .eval_line(
                r#"
                func return_from_for(): int {
                    int return_scope_sentinel = 11;
                    for (int i = 0; i < 1; i = i + 1) {
                        return 42;
                    }
                    return 0;
                }
                func error_in_for_init(): int {
                    int init_scope_sentinel = 12;
                    for (int i = missing_init(); i < 1; i = i + 1) { }
                    return 0;
                }
                func error_in_for_condition(): int {
                    int condition_scope_sentinel = 13;
                    for (int i = 0; missing_condition(); i = i + 1) { }
                    return 0;
                }
                func error_in_for_body(): int {
                    int body_scope_sentinel = 14;
                    for (int i = 0; i < 1; i = i + 1) {
                        missing_body();
                    }
                    return 0;
                }
                func error_in_for_update(): int {
                    int update_scope_sentinel = 15;
                    for (int i = 0; i < 1; missing_update()) { }
                    return 0;
                }
                "#,
            )
            .expect("function declarations should register");

        assert_eq!(
            interp.eval_line("return_from_for()").unwrap(),
            Some(Value::Int(42))
        );
        for (call, leaked_name) in [
            ("error_in_for_init()", "init_scope_sentinel"),
            ("error_in_for_condition()", "condition_scope_sentinel"),
            ("error_in_for_body()", "body_scope_sentinel"),
            ("error_in_for_update()", "update_scope_sentinel"),
        ] {
            assert!(interp.eval_line(call).is_err(), "{call} should fail");
            assert!(
                interp.eval_line(leaked_name).is_err(),
                "{leaked_name} escaped its function after {call}"
            );
        }
        assert!(interp.eval_line("return_scope_sentinel").is_err());
    }

    #[test]
    fn test_async_calls_do_not_leave_stale_debugger_frames() {
        let src = r#"
        async fn worker(): int {
            return 42;
        }
        func main(): int {
            Task task = worker();
            return await task;
        }
        "#;
        let program = syntra_syntax::parse(src).expect("Parse error");
        let (debug_state, _debug_handle) = crate::debug::create_debug_channel();
        debug_state.lock().unwrap().step_mode = crate::debug::StepMode::Continue;
        let mut interp = Interpreter::new();
        interp.attach_debugger(debug_state.clone());

        assert_eq!(interp.run_program(&program).unwrap(), Value::Int(42));
        assert!(debug_state.lock().unwrap().call_stack.is_empty());
    }

    #[test]
    fn debugger_variables_and_evaluation_use_the_selected_frame() {
        use std::collections::HashSet;

        let source = r#"func main(): int {
    int shared = 1;
    int result = caller();
    return result;
}
func caller(): int {
    int shared = 11;
    int callerOnly = 22;
    return callee(33);
}
func callee(int shared): int {
    int calleeOnly = 44;
    return shared;
}
"#;
        let program = syntra_syntax::parse(source).expect("Parse debugger scope fixture");
        let file = "debugger_scope_test.syn";
        let (debug_state, handle) = create_debug_channel();
        {
            let mut state = debug_state.lock().unwrap();
            state.step_mode = StepMode::Continue;
            state
                .breakpoints
                .insert(file.to_string(), HashSet::from([12]));
        }

        let debug_state_worker = debug_state.clone();
        let worker = std::thread::spawn(move || {
            let mut interpreter = Interpreter::new();
            interpreter.set_source(file, source);
            interpreter.current_file = file.to_string();
            interpreter.attach_debugger(debug_state_worker);
            interpreter.run_program(&program)
        });

        match handle.recv_event().expect("receive breakpoint pause") {
            DebugEvent::Paused {
                file: paused_file,
                line,
                fn_name,
                ..
            } => {
                assert_eq!(paused_file, file);
                assert_eq!(line, 12);
                assert_eq!(fn_name, "callee");
            }
            event => panic!("expected pause in callee, found {event:?}"),
        }

        let (reply_tx, reply_rx) = std::sync::mpsc::channel();
        handle
            .send(DebugCommand::GetStackTrace(reply_tx))
            .expect("request stack trace");
        let frames = reply_rx.recv().expect("receive stack trace");
        assert_eq!(
            frames
                .iter()
                .map(|frame| frame.fn_name.as_str())
                .collect::<Vec<_>>(),
            ["callee", "caller", "main"]
        );
        assert_eq!(frames[0].variables.get("shared"), Some(&Value::Int(33)));
        assert_eq!(frames[1].variables.get("shared"), Some(&Value::Int(11)));
        assert_eq!(frames[1].variables.get("callerOnly"), Some(&Value::Int(22)));
        assert_eq!(frames[2].variables.get("shared"), Some(&Value::Int(1)));
        assert!(!frames[1].variables.contains_key("calleeOnly"));

        let (reply_tx, reply_rx) = std::sync::mpsc::channel();
        handle
            .send(DebugCommand::Evaluate {
                expr: "shared + callerOnly".to_string(),
                frame_id: 1,
                reply: reply_tx,
            })
            .expect("request caller-frame evaluation");
        assert_eq!(reply_rx.recv().unwrap(), Ok(Value::Int(33)));

        handle
            .send(DebugCommand::Quit)
            .expect("stop paused interpreter");
        assert!(worker.join().expect("join debugger worker").is_err());
    }

    #[test]
    fn test_async_debugger_tracks_worker_task_stacks_and_breakpoints() {
        use std::collections::HashSet;

        let source = r#"async func computeAsync(int base): int {
    int doubled = base * 2;
    return doubled + 5;
}
func main(): int {
    Task t = computeAsync(10);
    return await t;
}
"#;
        let program = syntra_syntax::parse(source).expect("Parse async debugger fixture");
        let file = "async_debug_test.syn";
        let (debug_state, handle) = create_debug_channel();
        {
            let mut state = debug_state.lock().unwrap();
            state.step_mode = StepMode::Continue;
            state
                .breakpoints
                .insert(file.to_string(), HashSet::from([3]));
        }

        let debug_state_worker = debug_state.clone();
        let worker = std::thread::spawn(move || {
            let mut interpreter = Interpreter::new();
            interpreter.set_source(file, source);
            interpreter.current_file = file.to_string();
            interpreter.attach_debugger(debug_state_worker);
            interpreter.run_program(&program)
        });

        match handle
            .recv_event()
            .expect("receive worker breakpoint pause")
        {
            DebugEvent::Paused {
                file: paused_file,
                line,
                fn_name,
                ..
            } => {
                assert_eq!(paused_file, file);
                assert_eq!(line, 3);
                assert_eq!(fn_name, "computeAsync");
            }
            event => panic!("expected pause in computeAsync, found {event:?}"),
        }

        let (tid_tx, tid_rx) = std::sync::mpsc::channel();
        handle
            .send(DebugCommand::GetActiveThread(tid_tx))
            .expect("query active thread");
        let active_tid = tid_rx.recv().expect("receive active tid");
        assert!(active_tid > 1, "worker task should have task id > 1");

        let (threads_tx, threads_rx) = std::sync::mpsc::channel();
        handle
            .send(DebugCommand::GetThreads(threads_tx))
            .expect("query debug threads");
        let threads = threads_rx.recv().expect("receive threads");
        assert!(threads.iter().any(|t| t.id == 1 && t.name == "main"));
        assert!(threads
            .iter()
            .any(|t| t.id == active_tid && t.name.contains("computeAsync")));

        let (st_tx, st_rx) = std::sync::mpsc::channel();
        handle
            .send(DebugCommand::GetStackTraceForThread {
                thread_id: active_tid,
                reply: st_tx,
            })
            .expect("query worker stack trace");
        let frames = st_rx.recv().expect("receive worker frames");
        assert!(!frames.is_empty());
        assert_eq!(frames[0].fn_name, "computeAsync");
        assert_eq!(frames[0].variables.get("base"), Some(&Value::Int(10)));
        assert_eq!(frames[0].variables.get("doubled"), Some(&Value::Int(20)));

        handle.send(DebugCommand::Continue).expect("resume worker");
        assert_eq!(worker.join().unwrap().unwrap(), Value::Int(25));
    }

    #[test]
    fn test_rt010_arena_capacity_reset_destroy_and_concurrent_races() {
        // 1. Interpreter language-level capacity, reset, destroy, and negative constructor checks.
        let src = r#"
        class Node {
            public int v;
            new(int v) { this.v = v; }
        }

        func main(): int {
            bool zero_rejected = false;
            try {
                Arena bad = new Arena(0);
            } catch (e) {
                zero_rejected = true;
            }

            // Object allocation in interpreter uses 64 aligned bytes.
            Arena a = new Arena(64);
            Node n1 = a.alloc(new Node(7));
            int used_one = a.allocatedBytes();

            bool overflow_caught = false;
            try {
                Node n2 = a.alloc(new Node(8));
            } catch (e) {
                overflow_caught = e.message.contains("Arena capacity exceeded");
            }

            a.reset();
            int after_reset = a.allocatedBytes();
            Node n3 = a.alloc(new Node(9));

            a.destroy();
            bool destroyed_caught = false;
            try {
                Node n4 = a.alloc(new Node(10));
            } catch (e) {
                destroyed_caught = e.message.contains("destroyed Arena");
            }

            if (zero_rejected && used_one == 64 && overflow_caught && after_reset == 0 && n3.v == 9 && destroyed_caught) {
                return 42;
            }
            return 0;
        }
        "#;
        let prog = syntra_syntax::parse(src).expect("parse arena test");
        assert_eq!(
            run(&prog).expect("arena test should succeed"),
            Value::Int(42)
        );

        // 2. Exact boundary and concurrent allocation race on ArenaHandle.
        let arena = crate::value::ArenaHandle::new(640); // Fits at most 40 x 16-byte Int allocations
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
        let mut handles = Vec::new();
        for _ in 0..8 {
            let arena_clone = arena.clone();
            let b = barrier.clone();
            handles.push(std::thread::spawn(move || {
                b.wait();
                let mut ok_count = 0usize;
                for i in 0..20 {
                    if arena_clone.alloc(Value::Int(i)).is_ok() {
                        ok_count += 1;
                    }
                }
                ok_count
            }));
        }
        let total_ok: usize = handles.into_iter().map(|h| h.join().unwrap()).sum();
        assert_eq!(
            total_ok, 40,
            "exactly 40 x 16-byte allocations must fit in 640 bytes"
        );
        assert_eq!(arena.allocated_bytes(), 640);
        assert!(arena.alloc(Value::Int(1)).is_err());
    }

    #[test]
    fn test_rt011_channel_capacity_backpressure_and_bounds() {
        for bad_src in [
            "func main(): int { Channel c = new Channel(0); return 0; }",
            "func main(): int { Channel c = new Channel(-4); return 0; }",
            "func main(): int { Channel c = new Channel(70000); return 0; }",
        ] {
            let prog = syntra_syntax::parse(bad_src).unwrap();
            assert!(
                run(&prog).is_err(),
                "invalid channel capacity must fail: {bad_src}"
            );
        }

        let ch = crate::value::ChannelHandle::new(2);
        assert!(ch.state.try_send(Value::Int(10)));
        assert!(ch.state.try_send(Value::Int(20)));
        assert!(
            !ch.state.try_send(Value::Int(30)),
            "full channel must reject try_send"
        );
        assert_eq!(ch.state.len(), 2);

        // Producer blocks when queue is at capacity and unblocks once consumer drains one item.
        let ch_prod = ch.clone();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let producer = std::thread::spawn(move || {
            entered_tx.send(()).unwrap();
            let sent = ch_prod.state.send(Value::Int(30));
            done_tx.send(sent).unwrap();
        });

        entered_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap();
        assert!(
            done_rx
                .recv_timeout(std::time::Duration::from_millis(30))
                .is_err(),
            "producer must block while channel is at capacity"
        );
        assert_eq!(ch.state.len(), 2);

        assert_eq!(ch.state.recv(), Some(Value::Int(10)));
        assert!(done_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .expect("producer must unblock after consumer recv"));
        producer.join().unwrap();
        assert_eq!(ch.state.len(), 2);
        assert_eq!(ch.state.recv(), Some(Value::Int(20)));
        assert_eq!(ch.state.recv(), Some(Value::Int(30)));
    }

    #[test]
    fn test_rt012_bounded_thread_pool_queue_and_global_worker_limit() {
        for bad_src in [
            "func main(): int { ThreadPool p = new ThreadPool(0); return 0; }",
            "func main(): int { ThreadPool p = new ThreadPool(-2); return 0; }",
            "func main(): int { ThreadPool p = new ThreadPool(65); return 0; }",
        ] {
            let prog = syntra_syntax::parse(bad_src).unwrap();
            assert!(
                run(&prog).is_err(),
                "invalid worker count must fail: {bad_src}"
            );
        }

        // 1-worker pool has queue_capacity = 8. Hold worker 1 inside job 0 and verify backpressure.
        let pool = crate::value::ThreadPoolHandle::new(1).expect("create 1-worker pool");
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        pool.try_submit(Box::new(move || {
            let _ = started_tx.send(());
            let _ = release_rx.recv_timeout(std::time::Duration::from_secs(2));
        }))
        .expect("submit blocker job");
        started_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .expect("worker must dequeue blocker job");

        for _ in 0..8 {
            pool.try_submit(Box::new(|| {}))
                .expect("within queue capacity");
        }
        let overflow_err = pool
            .try_submit(Box::new(|| {}))
            .expect_err("9th queued job must be rejected by bounded queue");
        assert!(overflow_err.contains("ThreadPool queue is full"));

        let _ = release_tx.send(());
        pool.shutdown();

        // Verify many async tasks reuse the shared bounded executor cleanly.
        let burst_src = r#"
        async fn step(int x): int {
            return x + 1;
        }
        func main(): int {
            int total = 0;
            for (int i = 0; i < 32; i = i + 1) {
                total = total + await step(i);
            }
            return total;
        }
        "#;
        let burst_prog = syntra_syntax::parse(burst_src).expect("parse burst async");
        assert_eq!(
            run(&burst_prog).unwrap(),
            Value::Int((0..32).map(|i| i + 1).sum())
        );
    }

    fn make_nonblocking_test_listener() -> (std::net::TcpListener, u16, Option<std::path::PathBuf>)
    {
        match std::net::TcpListener::bind("127.0.0.1:0") {
            Ok(listener) => {
                let port = listener.local_addr().unwrap().port();
                listener.set_nonblocking(true).unwrap();
                (listener, port, None)
            }
            #[cfg(unix)]
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
                let sock_path = std::env::temp_dir().join(format!(
                    "syntra_rt027_listener_{}_{}.sock",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_nanos()
                ));
                let _ = std::fs::remove_file(&sock_path);
                let unix_listener = std::os::unix::net::UnixListener::bind(&sock_path)
                    .expect("bind AF_UNIX fallback listener");
                unix_listener.set_nonblocking(true).unwrap();
                let owned_fd = std::os::fd::OwnedFd::from(unix_listener);
                (std::net::TcpListener::from(owned_fd), 0, Some(sock_path))
            }
            Err(err) => panic!("bind test listener failed: {err}"),
        }
    }

    fn make_connected_test_streams() -> (std::net::TcpStream, std::net::TcpStream) {
        let tcp_attempt = std::net::TcpListener::bind("127.0.0.1:0").and_then(|server_sock| {
            let server_addr = server_sock.local_addr()?;
            let client_sock = std::net::TcpStream::connect(server_addr)?;
            let (peer_sock, _) = server_sock.accept()?;
            Ok((client_sock, peer_sock))
        });
        match tcp_attempt {
            Ok(pair) => pair,
            #[cfg(unix)]
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
                let (a, b) = std::os::unix::net::UnixStream::pair()
                    .expect("create AF_UNIX connected stream pair");
                (
                    std::net::TcpStream::from(std::os::fd::OwnedFd::from(a)),
                    std::net::TcpStream::from(std::os::fd::OwnedFd::from(b)),
                )
            }
            Err(err) => panic!("create connected test streams failed: {err}"),
        }
    }

    #[test]
    fn test_rt027_tcp_close_interrupts_blocked_accept_read_and_ws_read() {
        // 1. Concurrent close interrupts blocked TcpListener.accept()
        let (raw_listener, port, sock_cleanup) = make_nonblocking_test_listener();
        let lh = crate::value::TcpListenerHandle::new(port, raw_listener);

        let mut interp_accept = Interpreter::new();
        interp_accept.bind_global("srv", Value::TcpListener(lh.clone()));
        let (acc_done_tx, acc_done_rx) = std::sync::mpsc::channel();
        let accept_thread = std::thread::spawn(move || {
            let res = interp_accept.eval_line("srv.accept()");
            acc_done_tx.send(res).unwrap();
        });
        std::thread::sleep(std::time::Duration::from_millis(30));
        lh.closed.store(true, std::sync::atomic::Ordering::SeqCst);
        *lh.listener.lock().unwrap() = None;
        let acc_res = acc_done_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .expect("TcpListener.close must interrupt blocked accept within 1s");
        assert!(acc_res.is_err());
        accept_thread.join().unwrap();
        if let Some(path) = sock_cleanup {
            let _ = std::fs::remove_file(path);
        }

        // 2. Concurrent close interrupts blocked TcpStream.read() (and stream blocks while open)
        let (client_sock, _peer_sock) = make_connected_test_streams();
        client_sock
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let sh = crate::value::TcpStreamHandle::new(client_sock);

        let mut interp_read = Interpreter::new();
        interp_read.bind_global("conn", Value::TcpStream(sh.clone()));
        let (read_done_tx, read_done_rx) = std::sync::mpsc::channel();
        let read_thread = std::thread::spawn(move || {
            let res = interp_read.eval_line("conn.read()");
            read_done_tx.send(res).unwrap();
        });
        assert!(
            read_done_rx
                .recv_timeout(std::time::Duration::from_millis(40))
                .is_err(),
            "blocking TcpStream.read must wait while peer is open and quiet"
        );
        sh.close();
        let _ = read_done_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .expect("TcpStream.close must interrupt blocked read within 1s");
        read_thread.join().unwrap();

        // 3. Concurrent close interrupts blocked TcpStream.readWsFrame()
        let (ws_client, _ws_peer) = make_connected_test_streams();
        ws_client
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let ws_sh = crate::value::TcpStreamHandle::new(ws_client);

        let mut interp_ws = Interpreter::new();
        interp_ws.bind_global("ws_conn", Value::TcpStream(ws_sh.clone()));
        let (ws_done_tx, ws_done_rx) = std::sync::mpsc::channel();
        let ws_thread = std::thread::spawn(move || {
            let res = interp_ws.eval_line("ws_conn.readWsFrame()");
            ws_done_tx.send(res).unwrap();
        });
        std::thread::sleep(std::time::Duration::from_millis(40));
        ws_sh.close();
        let _ = ws_done_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .expect("TcpStream.close must interrupt blocked readWsFrame within 1s");
        ws_thread.join().unwrap();
    }

    #[test]
    fn test_phase4_threadpool_clone_drop_and_jit_unbounded_for_loop() {
        // 1. Multi-clone ThreadPoolHandle shuts down deterministically when last clone drops
        let pool = crate::value::ThreadPoolHandle::new(2).expect("create 2-worker pool");
        let clone_a = pool.clone();
        let clone_b = pool.clone();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        clone_a
            .try_submit(Box::new(move || {
                let _ = done_tx.send(77usize);
            }))
            .expect("submit work through cloned pool");
        assert_eq!(
            done_rx
                .recv_timeout(std::time::Duration::from_secs(1))
                .expect("worker completes job"),
            77usize
        );
        drop(clone_a);
        // Pool must still accept work while `pool` and `clone_b` live
        assert!(clone_b.try_submit(Box::new(|| {})).is_ok());
        drop(clone_b);
        drop(pool);
        // After final drop, global active pool worker counter must have been reclaimed cleanly
        let probe = crate::value::ThreadPoolHandle::new(64)
            .expect("workers must be reclaimed on final drop");
        probe.shutdown();

        // 2. Cranelift JIT compiles `for (int i = 0; ; i = i + 1)` with no condition cleanly
        let jit_src = r#"
        func spinLimit(int maxIt): int {
            for (int i = 0; ; i = i + 1) {
                if (i >= maxIt) {
                    return i;
                }
            }
        }
        func main(): int {
            return spinLimit(5);
        }
        "#;
        let prog = syntra_syntax::parse(jit_src).expect("parse unbounded for loop");
        let fn_decl = prog
            .items
            .iter()
            .find_map(|item| match item {
                syntra_syntax::ast::Item::Function(f) if f.name == "spinLimit" => Some(f),
                _ => None,
            })
            .expect("find spinLimit");
        let compiled = crate::jit::try_compile_function(fn_decl)
            .expect("Cranelift JIT must compile conditionless for-loop without verifier panic");
        assert_eq!(compiled.execute(&[Value::Int(5)]), Some(Value::Int(5)));
    }

    #[test]
    fn test_structured_exceptions_hierarchy_rethrow_stack_and_cause() {
        let src = r#"
        class AppError extends Error {
            public int status;
            new(string message, int status) {
                super(message);
                this.status = status;
            }
        }

        class NotFoundError extends AppError {
            public string resource;
            new(string resource) {
                super("missing " + resource, 404);
                this.resource = resource;
            }
        }

        func leaf(): void {
            Error root = new IoError("disk sector unreadable").withCode("E_DISK");
            NotFoundError nf = new NotFoundError("user/42");
            nf.withCode("E_NOT_FOUND").withCause(root);
            throw nf;
        }

        func middle(): void {
            try {
                leaf();
            } catch (NotFoundError e) {
                throw;
            }
        }

        func main(): int {
            int score = 0;
            try {
                middle();
            } catch (NotFoundError nf) {
                if (nf.name == "NotFoundError") { score = score + 1; }
                if (nf.message == "missing user/42") { score = score + 2; }
                if (nf.status == 404 && nf.resource == "user/42") { score = score + 4; }
                if (nf.code == "E_NOT_FOUND") { score = score + 8; }
                if (nf.hasCause() && nf.cause?.name == "IoError" && nf.cause?.code == "E_DISK") { score = score + 16; }
                if (nf.frames.length() >= 3 && nf.frames[0].function == "leaf" && nf.frames[0].toString().contains("at leaf (structured_test.syn:")) { score = score + 32; }
                if (nf.stack.contains("at leaf") && nf.stack.contains("at middle") && nf.stack.contains("at main")) { score = score + 64; }
                if (nf.toString().contains("NotFoundError [E_NOT_FOUND]: missing user/42")) { score = score + 128; }
            } catch (AppError ae) {
                score = -100;
            } catch (e) {
                score = -200;
            }

            try {
                int z = 0;
                int x = 10 / z;
            } catch (DivisionByZeroError dz) {
                if (dz.name == "DivisionByZeroError") { score = score + 256; }
            }

            try {
                int[] arr = [1, 2];
                int bad = arr[5];
            } catch (IndexOutOfBoundsError ioob) {
                if (ioob.name == "IndexOutOfBoundsError") { score = score + 512; }
            }

            return score;
        }
        "#;
        let mut prog =
            syntra_syntax::parse_with_file_id(src, 0).expect("parse structured error test");
        prog.source_files
            .push(syntra_diagnostics::SourceFileEntry::new(
                "structured_test.syn",
                src,
            ));
        assert_eq!(
            run(&prog).expect("structured error test run"),
            Value::Int(1023)
        );

        // Verify unhandled crash formatting with Caused by + source file/line resolution + cycle guard
        let crash_src = r#"
        func deep(): void {
            Error a = new IoError("connection refused").withCode("ECONNREFUSED");
            Error b = Error.wrap("failed to load config", a);
            throw b;
        }
        func main(): void {
            deep();
        }
        "#;
        let mut crash_prog =
            syntra_syntax::parse_with_file_id(crash_src, 0).expect("parse crash test");
        crash_prog
            .source_files
            .push(syntra_diagnostics::SourceFileEntry::new(
                "crash_demo.syn",
                crash_src,
            ));
        let err = run(&crash_prog).expect_err("must propagate unhandled error");
        let rendered = err.format_with_sources(&crash_prog.source_files);
        assert!(
            rendered.contains("Unhandled Error: failed to load config"),
            "got: {rendered}"
        );
        assert!(
            rendered.contains("at deep (crash_demo.syn:"),
            "got: {rendered}"
        );
        assert!(
            rendered.contains("at main (crash_demo.syn:"),
            "got: {rendered}"
        );
        assert!(
            rendered.contains("Caused by: IoError [ECONNREFUSED]: connection refused"),
            "got: {rendered}"
        );

        // Verify cyclic cause chain terminates safely without infinite recursion
        let cycle_src = r#"
        func main(): int {
            Error a = new Error("first");
            Error b = new Error("second").withCause(a);
            a.withCause(b);
            string s = a.toString();
            if (s.contains("first") && s.contains("second") && s.contains("[circular cause]")) {
                return 1;
            }
            return 0;
        }
        "#;
        let cycle_prog = syntra_syntax::parse(cycle_src).expect("parse cycle test");
        assert_eq!(
            run(&cycle_prog).expect("cycle test must not hang"),
            Value::Int(1)
        );
    }

    #[test]
    fn test_null_safety_primitive_nullable_enums_and_match_runtime() {
        let src = r#"
        class Box {
            public int count;
            public Box? next;
            new(int c, Box? n) {
                this.count = c;
                this.next = n;
            }
            public func add(int d): int {
                this.count = this.count + d;
                return this.count;
            }
        }

        enum Role {
            Rider,
            Driver,
            Admin,
        }

        enum RideState {
            Requested(string pickup),
            Assigned(int driverId, int eta),
            Cancelled(string reason),

            public func isTerminal(): bool {
                return match (this) {
                    RideState.Cancelled(_) => true,
                    _ => false,
                };
            }
        }

        enum Result<T, E> {
            Ok(T value),
            Err(E error),
        }

        enum Tree {
            Leaf(int v),
            Node(Tree left, Tree right),

            public func sum(): int {
                return match (this) {
                    Tree.Leaf(v) => v,
                    Tree.Node(l, r) => l.sum() + r.sum(),
                };
            }
        }

        func earlyFromMatch(int? x): int {
            int val = match (x) {
                null => return -42,
                n => n * 2,
            };
            return val + 1;
        }

        func main(): int {
            int score = 0;

            // 1. Primitive nullability keeps 0 / 0.0 / false distinct from null
            int? zero = 0;
            int? missingInt = null;
            float? zeroF = 0.0;
            bool? falseB = false;
            if ((zero ?? 99) == 0 && (missingInt ?? 99) == 99) { score = score + 1; }
            if ((zeroF ?? 3.5) == 0.0 && (falseB ?? true) == false) { score = score + 2; }
            if (zero != null && missingInt == null && zero == 0) { score = score + 4; }

            // 2. Short-circuiting ?. / ?[ / ??
            Box? nilBox = null;
            Box counter = new Box(0, null);
            int? skippedCall = nilBox?.add(counter.add(10));
            int? coalSkipped = zero ?? counter.add(20);
            int[]? nilArr = null;
            int? skippedIdx = nilArr?[counter.add(30)];
            if (skippedCall == null && coalSkipped == 0 && skippedIdx == null && counter.count == 0) {
                score = score + 8;
            }

            // 3. Chained ?. and ! throwing NullReferenceError
            Box b2 = new Box(7, null);
            Box? b1 = new Box(3, b2);
            if ((b1?.next?.count ?? -1) == 7) { score = score + 16; }
            bool caughtNull = false;
            try {
                Box boom = nilBox!;
                println(boom.count);
            } catch (NullReferenceError nre) {
                if (nre.name == "NullReferenceError" && nre.stack.contains("at main")) {
                    caughtNull = true;
                }
            }
            if (caughtNull) { score = score + 32; }

            // 4. Null-safe built-in helpers + Error.cause == null
            Map<string, int> m = new Map<string, int>();
            m.set("k", 0);
            int[] nums = [10, 20];
            int[] empty = [];
            Error plainErr = new Error("e");
            if (m.getOrNull("k") == 0 && m.getOrNull("missing") == null &&
                nums.getOrNull(1) == 20 && nums.getOrNull(9) == null &&
                nums.firstOrNull() == 10 && nums.lastOrNull() == 20 &&
                empty.firstOrNull() == null && empty.lastOrNull() == null &&
                System.getEnvOrNull("__SYNTRA_DEFINITELY_UNSET_VAR_999__") == null &&
                plainErr.cause == null) {
                score = score + 64;
            }

            // 5. Enums, generic Result<T, E>, recursive Tree, structural == and toString
            Role r = Role.Admin;
            RideState st1 = RideState.Assigned(42, 180);
            RideState st2 = RideState.Assigned(42, 180);
            RideState st3 = RideState.Cancelled("weather");
            Result<int, string> ok = Result<int, string>.Ok(200);
            Result<int, string> err = Result<int, string>.Err("fail");
            Tree tree = Tree.Node(Tree.Leaf(10), Tree.Node(Tree.Leaf(20), Tree.Leaf(12)));
            if (r == Role.Admin && r != Role.Rider && st1 == st2 && st1 != st3 &&
                st1.isTerminal() == false && st3.isTerminal() == true &&
                r.toString() == "Role.Admin" &&
                st1.toString() == "RideState.Assigned(42, 180)" &&
                tree.sum() == 42) {
                score = score + 128;
            }

            // 6. Exhaustive match: guards, or-patterns, block tail exprs, early return, loop break
            int m1 = match (st1) {
                RideState.Requested(_) => 0,
                RideState.Assigned(id, eta) if eta > 100 => {
                    int bonus = id + eta;
                    bonus
                }
                RideState.Assigned(_, _) | RideState.Cancelled(_) => -1,
            };
            int m2 = match (ok) {
                Result.Ok(v) => v,
                Result.Err(_) => 0,
            };
            int m3 = match (err) {
                Result.Ok(_) => 0,
                Result.Err(msg) => msg.length(),
            };
            int early1 = earlyFromMatch(null);
            int early2 = earlyFromMatch(5);
            int loopSum = 0;
            int i = 0;
            while (i < 5) {
                int step = match (i) {
                    3 => { break; },
                    n => n,
                };
                loopSum = loopSum + step;
                i = i + 1;
            }
            if (m1 == 222 && m2 == 200 && m3 == 4 && early1 == -42 && early2 == 11 && loopSum == 3) {
                score = score + 256;
            }

            return score;
        }
        "#;
        let prog = syntra_syntax::parse(src).expect("parse Phase 3 runtime test");
        assert_eq!(
            run(&prog).expect("Phase 3 runtime test must run"),
            Value::Int(511)
        );
    }
}
