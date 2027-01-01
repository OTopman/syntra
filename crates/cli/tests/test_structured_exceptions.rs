use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

fn syn_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_syn"))
}

fn temp_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "syntra_exc_{prefix}_{}_{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn run_all_three_backends(dir: &Path, src_path: &Path, name: &str) -> (Output, Output, Output) {
    let syn = syn_bin();
    let interp = Command::new(&syn)
        .arg("run")
        .arg(src_path)
        .current_dir(dir)
        .output()
        .expect("run interpreter");

    let cl_bin = dir.join(format!("{name}_cranelift"));
    let cl_build = Command::new(&syn)
        .arg("build")
        .arg(src_path)
        .arg("-o")
        .arg(&cl_bin)
        .current_dir(dir)
        .output()
        .expect("build cranelift");
    assert!(
        cl_build.status.success(),
        "[{name}] Cranelift build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&cl_build.stdout),
        String::from_utf8_lossy(&cl_build.stderr)
    );
    let cl_run = Command::new(&cl_bin)
        .current_dir(dir)
        .output()
        .expect("exec cranelift binary");

    let llvm_bin = dir.join(format!("{name}_llvm"));
    let llvm_build = Command::new(&syn)
        .arg("build")
        .arg("--release")
        .arg(src_path)
        .arg("-o")
        .arg(&llvm_bin)
        .current_dir(dir)
        .output()
        .expect("build llvm release");
    assert!(
        llvm_build.status.success(),
        "[{name}] LLVM --release build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&llvm_build.stdout),
        String::from_utf8_lossy(&llvm_build.stderr)
    );
    let llvm_run = Command::new(&llvm_bin)
        .current_dir(dir)
        .output()
        .expect("exec llvm binary");

    (interp, cl_run, llvm_run)
}

#[test]
fn three_way_custom_hierarchy_multicatch_rethrow_stack_and_cause() {
    let dir = temp_dir("hierarchy");
    let src_path = dir.join("main.syn");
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
    int fin = 0;
    try {
        leaf();
    } catch (IoError ignored) {
        fin = -1;
    } catch (NotFoundError e) {
        throw;
    } finally {
        fin = fin + 1;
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
        if (nf.hasCause() && nf.cause?.name == "IoError" && nf.cause?.code == "E_DISK" && nf.cause?.message == "disk sector unreadable") {
            score = score + 16;
        }
        if (nf.frames.length() >= 3 && nf.frames[0].function == "leaf" && nf.frames[0].line > 0 && nf.frames[0].toString().contains("at leaf (")) {
            score = score + 32;
        }
        if (nf.stack.contains("at leaf") && nf.stack.contains("at middle") && nf.stack.contains("at main")) {
            score = score + 64;
        }
        if (nf.toString().contains("NotFoundError [E_NOT_FOUND]: missing user/42") && nf.toString().contains("Caused by: IoError [E_DISK]: disk sector unreadable")) {
            score = score + 128;
        }
    } catch (AppError ae) {
        score = -100;
    } catch (e) {
        score = -200;
    }

    // Built-in runtime subclasses
    try {
        int z = 0;
        int x = 10 / z;
        println(x);
    } catch (DivisionByZeroError dz) {
        if (dz.name == "DivisionByZeroError") { score = score + 256; }
    }

    try {
        int[] arr = [1, 2];
        int bad = arr[5];
        println(bad);
    } catch (IndexOutOfBoundsError ioob) {
        if (ioob.name == "IndexOutOfBoundsError") { score = score + 512; }
    }

    try {
        string txt = File.readText("/nonexistent_syntra_exc_path_987654.txt");
        println(txt);
    } catch (IoError ioe) {
        if (ioe.name == "IoError") { score = score + 1024; }
    }

    // Error.wrap + cyclic cause termination guard
    Error a = new Error("first");
    Error b = Error.wrap("second", a);
    a.withCause(b);
    string cyclic = a.toString();
    if (cyclic.contains("first") && cyclic.contains("second") && cyclic.contains("[circular cause]")) {
        score = score + 2048;
    }

    println("SCORE=" + score);
    if (score == 4095) {
        return 0;
    }
    return 1;
}
"#;
    fs::write(&src_path, src).unwrap();

    let (interp, cl, llvm) = run_all_three_backends(&dir, &src_path, "hierarchy");
    for (label, out) in [("interp", &interp), ("cranelift", &cl), ("llvm", &llvm)] {
        assert_eq!(
            out.status.code(),
            Some(0),
            "[{label}] failed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(
            stdout.lines().next().map(str::trim),
            Some("SCORE=4095"),
            "[{label}] unexpected stdout:\n{stdout}"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn three_way_unhandled_crash_report_with_multifile_stack_and_cause() {
    let dir = temp_dir("crash_report");
    let helper_path = dir.join("helper.syn");
    let main_path = dir.join("main.syn");

    fs::write(
        &helper_path,
        r#"
public class NotFoundError extends Error {
    new(string resource) {
        super("missing " + resource);
    }
}

public func loadUser(string id): void {
    Error io = new IoError("connection refused").withCode("ECONNREFUSED");
    NotFoundError nf = new NotFoundError(id);
    nf.withCode("E_USER_404").withCause(io);
    throw nf;
}
"#,
    )
    .unwrap();

    fs::write(
        &main_path,
        r#"
import "helper";

func handleRequest(): void {
    loadUser("user_99");
}

func main(): void {
    handleRequest();
}
"#,
    )
    .unwrap();

    let (interp, cl, llvm) = run_all_three_backends(&dir, &main_path, "crash_report");
    for (label, out) in [("interp", &interp), ("cranelift", &cl), ("llvm", &llvm)] {
        assert_eq!(
            out.status.code(),
            Some(1),
            "[{label}] expected exit code 1, got {:?}",
            out.status.code()
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("Unhandled NotFoundError [E_USER_404]: missing user_99"),
            "[{label}] missing unhandled header:\n{stderr}"
        );
        assert!(
            stderr.contains("Stack trace (most recent call first):"),
            "[{label}] missing stack trace header:\n{stderr}"
        );
        assert!(
            stderr.contains("at loadUser") && stderr.contains("helper.syn:"),
            "[{label}] missing helper.syn frame:\n{stderr}"
        );
        assert!(
            stderr.contains("at handleRequest")
                && stderr.contains("at main")
                && stderr.contains("main.syn:"),
            "[{label}] missing main.syn caller frames:\n{stderr}"
        );
        assert!(
            stderr.contains("Caused by: IoError [ECONNREFUSED]: connection refused"),
            "[{label}] missing Caused by chain:\n{stderr}"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn three_way_async_and_spawn_typed_error_propagation() {
    let dir = temp_dir("async_errors");
    let src_path = dir.join("main.syn");
    let src = r#"
class JobError extends Error {
    public int jobId;
    new(string msg, int jobId) {
        super(msg);
        this.jobId = jobId;
    }
}

async func failingJob(int id): int {
    JobError je = new JobError("job failed", id);
    je.withCode("E_JOB");
    throw je;
}

func main(): int {
    int ok = 0;
    try {
        await failingJob(77);
    } catch (JobError je) {
        if (je.name == "JobError" && je.jobId == 77 && je.code == "E_JOB" && je.message == "job failed" && je.stack.contains("failingJob")) {
            ok = ok + 1;
        }
    }

    Task<int> t = Task.spawn(() => {
        throw new ValueError("bad spawn input");
        return 0;
    });
    try {
        t.join();
    } catch (ValueError ve) {
        if (ve.name == "ValueError" && ve.message == "bad spawn input") {
            ok = ok + 1;
        }
    }

    println("ASYNC_OK=" + ok);
    if (ok == 2) {
        return 0;
    }
    return 1;
}
"#;
    fs::write(&src_path, src).unwrap();

    let (interp, cl, llvm) = run_all_three_backends(&dir, &src_path, "async_errors");
    for (label, out) in [("interp", &interp), ("cranelift", &cl), ("llvm", &llvm)] {
        assert_eq!(
            out.status.code(),
            Some(0),
            "[{label}] failed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(
            stdout.lines().next().map(str::trim),
            Some("ASYNC_OK=2"),
            "[{label}] unexpected stdout:\n{stdout}"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn compile_time_error_rules_err001_through_err004() {
    let dir = temp_dir("compile_rules");
    let syn = syn_bin();
    let cases = [
        (
            "err001_string.syn",
            r#"func main(): void { throw "nope"; }"#,
            "ERR-001",
        ),
        (
            "err001_class.syn",
            r#"class Plain { public int x; } func main(): void { throw new Plain(); }"#,
            "ERR-001",
        ),
        (
            "err002_outside.syn",
            r#"func main(): void { throw; }"#,
            "ERR-002",
        ),
        (
            "err002_lambda.syn",
            r#"func main(): void { try { throw new Error("a"); } catch (e) { () => void f = () => { throw; }; f(); } }"#,
            "ERR-002",
        ),
        (
            "err003_non_error_catch.syn",
            r#"func main(): void { try { throw new Error("a"); } catch (string s) { println(s); } }"#,
            "ERR-003",
        ),
        (
            "err004_unreachable_catch.syn",
            r#"func main(): void { try { throw new IoError("a"); } catch (Error e) { println(e.message); } catch (IoError io) { println(io.message); } }"#,
            "ERR-004",
        ),
    ];

    for (filename, src, expected_code) in cases {
        let path = dir.join(filename);
        fs::write(&path, src).unwrap();
        let out = Command::new(&syn)
            .arg("check")
            .arg(&path)
            .current_dir(&dir)
            .output()
            .expect("run syn check");
        assert!(
            !out.status.success(),
            "[{filename}] expected syn check failure with {expected_code}, but succeeded"
        );
        let combined = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            combined.contains(expected_code),
            "[{filename}] expected diagnostic code {expected_code}, got:\n{combined}"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn multithreaded_gc_stress_under_throwing_exceptions() {
    let dir = temp_dir("mt_gc_exc");
    let src_path = dir.join("main.syn");
    let src = r#"
class WorkerErr extends Error {
    public int iter;
    new(string msg, int iter) {
        super(msg);
        this.iter = iter;
    }
}

func runWorker(int tid): int {
    int caught = 0;
    for (int i = 0; i < 40; i = i + 1) {
        string[] junk = ["alloc_" + tid + "_" + i, "payload_" + i];
        try {
            Error root = new IoError("io_" + tid + "_" + i);
            WorkerErr we = new WorkerErr("fail_" + i, i);
            we.withCode("E_W").withCause(root);
            throw we;
        } catch (WorkerErr e) {
            if (e.iter == i && e.hasCause() && e.frames.length() >= 1 && junk.length() == 2) {
                caught = caught + 1;
            }
        }
    }
    return caught;
}

func main(): int {
    Task<int> t1 = Task.spawn(runWorker, 1);
    Task<int> t2 = Task.spawn(runWorker, 2);
    Task<int> t3 = Task.spawn(runWorker, 3);
    Task<int> t4 = Task.spawn(runWorker, 4);
    int total = t1.join() + t2.join() + t3.join() + t4.join();
    println("MT_TOTAL=" + total);
    if (total == 160) {
        return 0;
    }
    return 1;
}
"#;
    fs::write(&src_path, src).unwrap();

    let (interp, cl, llvm) = run_all_three_backends(&dir, &src_path, "mt_gc_exc");
    for (label, out) in [("interp", &interp), ("cranelift", &cl), ("llvm", &llvm)] {
        assert_eq!(
            out.status.code(),
            Some(0),
            "[{label}] failed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(
            stdout.lines().next().map(str::trim),
            Some("MT_TOTAL=160"),
            "[{label}] unexpected stdout:\n{stdout}"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}
