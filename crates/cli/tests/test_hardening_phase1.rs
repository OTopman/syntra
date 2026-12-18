use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static NEXT_TMP_ID: AtomicU64 = AtomicU64::new(1);

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn unique_tmp_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let seq = NEXT_TMP_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("{prefix}_{}_{nanos}_{seq}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn syn_bin() -> &'static str {
    env!("CARGO_BIN_EXE_syn")
}

fn run_interpreter(src: &str, name: &str) -> String {
    let dir = unique_tmp_dir(&format!("phase1_interp_{name}"));
    let file = dir.join(format!("{name}.syn"));
    std::fs::write(&file, src).expect("write syn source");
    let out = Command::new(syn_bin())
        .current_dir(repo_root())
        .arg("run")
        .arg(&file)
        .output()
        .expect("run interpreter");
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "interpreter failed for {name}:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    stdout
        .strip_suffix("\n[Program exited with code: 0]\n")
        .unwrap_or(&stdout)
        .to_string()
}

fn build_and_run_native(src: &str, name: &str, release: bool) -> String {
    let dir = unique_tmp_dir(&format!("phase1_native_{name}"));
    let file = dir.join(format!("{name}.syn"));
    let bin = dir.join(if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    });
    std::fs::write(&file, src).expect("write syn source");

    let mut cmd = Command::new(syn_bin());
    cmd.current_dir(&dir).arg("build").arg(&file);
    if release {
        cmd.arg("--release");
    }
    cmd.arg("-o").arg(&bin);
    let build = cmd.output().expect("build native");
    let b_stdout = String::from_utf8_lossy(&build.stdout).to_string();
    let b_stderr = String::from_utf8_lossy(&build.stderr).to_string();
    assert!(
        build.status.success(),
        "native build (release={release}) failed for {name}:\nstdout:\n{b_stdout}\nstderr:\n{b_stderr}"
    );

    let run = Command::new(&bin)
        .current_dir(repo_root())
        .output()
        .expect("run native binary");
    let stdout = String::from_utf8_lossy(&run.stdout).to_string();
    let stderr = String::from_utf8_lossy(&run.stderr).to_string();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        run.status.success(),
        "native execution (release={release}) failed for {name}:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    stdout
}

#[test]
fn test_phase1_runtime_parity_interpreter_cranelift_and_llvm_release() {
    let crypto_path = repo_root().join("stdlib").join("crypto.syn");
    let crypto_import = crypto_path.to_string_lossy().replace('\\', "/");
    let src = format!(
        r#"
import "{crypto_import}";

func main(): int {{
    // 1. >64 live int_to_str values (no ring clobbering)
    string[] nums = [];
    int i = 0;
    while (i < 80) {{
        nums.push("" + (10000 + i));
        i = i + 1;
    }}
    println("INT0=" + nums[0] + " INT79=" + nums[79]);

    // 2. >16 live Sha256.hash digests (no ring clobbering)
    string[] hashes = [];
    int h = 0;
    while (h < 20) {{
        hashes.push(Sha256.hash("msg-" + h));
        h = h + 1;
    }}
    bool hash_ok = (hashes[0] == Sha256.hash("msg-0")) && (hashes[19] == Sha256.hash("msg-19")) && (hashes[0] != hashes[19]);
    println("HASH_OK=" + hash_ok);

    // 3. SecureRandom.hex parity
    string tok = SecureRandom.hex(16);
    println("TOK_LEN=" + tok.length);

    // 4. Aliased string concatenation immutability
    string a = "hel" + "lo";
    string b = a;
    string c = a + " world";
    println("ALIAS=" + b + "|" + c);

    // 5. Array OOB read and write throw catchable errors
    int[] arr = [10, 20];
    bool caught_read = false;
    try {{
        int bad = arr[5];
        println("UNEXPECTED=" + bad);
    }} catch (e) {{
        caught_read = true;
    }}
    bool caught_write = false;
    try {{
        arr[5] = 99;
    }} catch (e) {{
        caught_write = true;
    }}
    println("OOB=" + caught_read + "," + caught_write);

    // 6. UTF-8 scalar split(""), strict toInt, Math.sqrt(INT64_MAX), System.exec exit code
    string[] chars = "a€b".split("");
    println("SPLIT=" + chars.length + ":" + chars[0] + ":" + chars[1] + ":" + chars[2]);
    println("TOINT=" + "42".toInt() + "," + "123x".toInt());
    println("SQRT=" + Math.sqrt(9223372036854775807));
    println("EXEC=" + System.exec("exit 7"));

    // 7. TcpListener.serveReactor fails closed
    bool caught_reactor = false;
    try {{
        int rc = TcpListener.serveReactor(0, 1);
        println("REACTOR_UNEXPECTED=" + rc);
    }} catch (e) {{
        caught_reactor = true;
    }}
    println("REACTOR_ERR=" + caught_reactor);
    return 0;
}}
"#
    );

    let interp_out = run_interpreter(&src, "parity");
    let cl_out = build_and_run_native(&src, "parity_cl", false);
    let llvm_out = build_and_run_native(&src, "parity_llvm", true);

    assert!(
        interp_out.contains("INT0=10000 INT79=10079"),
        "{interp_out}"
    );
    assert!(interp_out.contains("HASH_OK=true"), "{interp_out}");
    assert!(interp_out.contains("TOK_LEN=32"), "{interp_out}");
    assert!(
        interp_out.contains("ALIAS=hello|hello world"),
        "{interp_out}"
    );
    assert!(interp_out.contains("OOB=true,true"), "{interp_out}");
    assert!(interp_out.contains("SPLIT=3:a:€:b"), "{interp_out}");
    assert!(interp_out.contains("TOINT=42,0"), "{interp_out}");
    assert!(interp_out.contains("SQRT=3037000499"), "{interp_out}");
    assert!(interp_out.contains("EXEC=7"), "{interp_out}");
    assert!(interp_out.contains("REACTOR_ERR=true"), "{interp_out}");

    assert_eq!(
        interp_out, cl_out,
        "Cranelift native diverged from interpreter"
    );
    assert_eq!(
        interp_out, llvm_out,
        "LLVM --release native diverged from interpreter"
    );
}

#[test]
fn test_phase1_interior_pointer_gc_under_llvm_release() {
    // Tight indexed loop allocating garbage inside the loop under LLVM --release (-O3 + LSR),
    // ensuring interior pointers into array element buffers and strings survive GC cycles.
    let src = r#"
func main(): int {
    int[] data = [];
    int n = 4096;
    int i = 0;
    while (i < n) {
        data.push(i * 3 + 1);
        i = i + 1;
    }
    string keep = "alpha_" + "beta_" + "gamma_sentinel";
    int sum = 0;
    int j = 0;
    while (j < n) {
        string trash = "tmp_" + j + "_padding_allocation_bytes";
        if (trash.length > 0) {
            sum = sum + data[j];
        }
        j = j + 1;
    }
    println("SUM=" + sum + " KEEP=" + keep);
    return 0;
}
"#;
    let interp_out = run_interpreter(src, "interior_gc_interp");
    let llvm_out = build_and_run_native(src, "interior_gc_llvm", true);
    assert_eq!(interp_out, llvm_out);
    assert!(llvm_out.contains("KEEP=alpha_beta_gamma_sentinel"));
}

#[test]
fn test_phase1_interpreter_cyclic_containers_identity_and_escaped_closures() {
    let src = r#"
class Box {
    public int value;
    constructor(int v) {
        this.value = v;
    }
}

func makeCounter(): () => int {
    int count = 10;
    return () => {
        count = count + 1;
        return count;
    };
}

func main(): int {
    // 1. Escaped lambda capture isolation & persistence:
    // Caller defines a local `count` with the SAME name; invoking the closure must NOT
    // overwrite caller's `count`, and the closure's own captured `count` must persist.
    () => int counter = makeCounter();
    int count = 999;
    int c1 = counter();
    int c2 = counter();
    println("CLOSURE=" + c1 + "," + c2 + ",CALLER=" + count);

    // 2. Identity == / != on Objects, Arrays, Maps
    Box b1 = new Box(1);
    Box b2 = new Box(1);
    int[] a1 = [1, 2];
    int[] a2 = [1, 2];
    Map m1 = new Map();
    m1.set("k", 1);
    Map m2 = new Map();
    m2.set("k", 1);
    bool eq_ok = (b1 == b1) && (b1 != b2) && (a1 == a1) && (a1 != a2) && (m1 == m1) && (m1 != m2);
    println("EQ_OK=" + eq_ok);

    // 3. Cyclic Array & Map println / == without stack overflow
    any[] cycArr = [];
    cycArr.push(cycArr);
    println(cycArr);

    Map cycMap = new Map();
    cycMap.set("self", cycMap);
    println(cycMap);
    bool cyc_eq = (cycArr == cycArr) && (cycMap == cycMap);
    println("CYC_EQ=" + cyc_eq);
    return 0;
}
"#;
    let out = run_interpreter(src, "interp_safety");
    assert!(out.contains("CLOSURE=11,12,CALLER=999"), "{out}");
    assert!(out.contains("EQ_OK=true"), "{out}");
    assert!(out.contains("[[Circular]]"), "{out}");
    assert!(out.contains("{\"self\": {Circular}}"), "{out}");
    assert!(out.contains("CYC_EQ=true"), "{out}");
}

struct MockWsStream {
    rx: Vec<u8>,
    pos: usize,
    tx: Vec<u8>,
}

impl Read for MockWsStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let rem = self.rx.len().saturating_sub(self.pos);
        if rem == 0 {
            return Ok(0);
        }
        let n = rem.min(buf.len());
        buf[..n].copy_from_slice(&self.rx[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

impl Write for MockWsStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.tx.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn test_phase1_websocket_ping_flood_rejected() {
    // 20 consecutive masked empty Ping frames (FIN=1, opcode=0x9, MASK=1, len=0, mask=0)
    let mut rx = Vec::new();
    for _ in 0..20 {
        rx.extend_from_slice(&[0x89, 0x80, 0x00, 0x00, 0x00, 0x00]);
    }
    let mut stream = MockWsStream {
        rx,
        pos: 0,
        tx: Vec::new(),
    };
    let err = syntra_runtime::websocket::read_websocket_frame(&mut stream)
        .expect_err("consecutive WebSocket Ping flood must be rejected");
    assert!(
        err.to_string().contains("control frames"),
        "unexpected error: {err}"
    );
}
