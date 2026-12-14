use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn syn_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_syn"))
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "syntra_phase4_ffi_{}_{}_{}",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn test_ffi_security_gate_and_static_type_boundary() {
    let dir = temp_dir("security_gate");

    // 1. Valid FFI program must be blocked without --allow-ffi
    let valid_src = r#"
extern "C" "libm" as "hypot" func c_hypot(float x, float y): float;
func main(): int {
    println(c_hypot(3.0, 4.0));
    return 0;
}
"#;
    let valid_path = dir.join("valid_ffi.syn");
    fs::write(&valid_path, valid_src).expect("write valid_ffi.syn");

    let run_blocked = Command::new(syn_bin())
        .arg("run")
        .arg(&valid_path)
        .output()
        .expect("run syn");
    assert!(
        !run_blocked.status.success(),
        "syn run must reject extern C without --allow-ffi"
    );
    let run_stderr = String::from_utf8_lossy(&run_blocked.stderr);
    assert!(
        run_stderr.contains("FFI-003"),
        "expected FFI-003 diagnostic, got:\n{run_stderr}"
    );

    let build_blocked = Command::new(syn_bin())
        .arg("build")
        .arg(&valid_path)
        .arg("-o")
        .arg(dir.join("blocked_bin"))
        .output()
        .expect("build syn");
    assert!(
        !build_blocked.status.success(),
        "syn build must reject extern C without --allow-ffi"
    );
    assert!(
        String::from_utf8_lossy(&build_blocked.stderr).contains("FFI-003"),
        "expected FFI-003 on build"
    );

    // 2. Non-FFI-safe parameter types (class / array) must fail type check with FFI-001
    let bad_types = r#"
class Secret {
    public int x;
}
extern "C" func bad_cls(Secret s): int;
extern "C" func bad_arr(int[] xs): int;
extern "C" func too_many(int a, int b, int c, int d, int e, int f, int g, int h, int i): int;
func main(): int { return 0; }
"#;
    let prog = syntra_syntax::parse(bad_types).expect("parse bad_types");
    let errs = syntra_frontend::check(&prog).expect_err("must reject unsafe FFI types and arity");
    assert!(
        errs.iter().any(|d| d.code == "FFI-001"),
        "expected FFI-001 for non-FFI-safe types, got: {errs:?}"
    );
    assert!(
        errs.iter().any(|d| d.code == "FFI-002"),
        "expected FFI-002 for >8 params, got: {errs:?}"
    );

    // 3. BuildIdentity SIR digest must cryptographically include extern "C" imports
    let p1 = syntra_syntax::parse(
        r#"
extern "C" "libm" as "hypot" func c_fn(float a, float b): float;
func main(): int { return 0; }
"#,
    )
    .expect("parse p1");
    let p2 = syntra_syntax::parse(
        r#"
extern "C" "libm" as "atan2" func c_fn(float a, float b): float;
func main(): int { return 0; }
"#,
    )
    .expect("parse p2");
    let m1 = syntra_sir::lower_and_verify(&p1).expect("lower p1");
    let m2 = syntra_sir::lower_and_verify(&p2).expect("lower p2");
    let d1 = syntra_provenance::compute_sir_digest(&m1);
    let d2 = syntra_provenance::compute_sir_digest(&m2);
    assert_ne!(
        d1, d2,
        "changing extern C symbol must change cryptographic SIR digest"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn test_ffi_three_backend_parity_and_null_string_safety() {
    let dir = temp_dir("parity");

    let src = r#"
extern "C" "libm" as "hypot" func c_hypot(float x, float y): float;
extern "C" "libc" as "strlen" func c_strlen_dyn(string s): int;
extern "C" "libc" as "strcmp" func c_strcmp_dyn(string a, string b): int;
extern "C" "libc" as "getenv" func c_getenv_dyn(string k): string;
extern "C" as "strlen" func c_strlen_direct(string s): int;

func main(): int {
    float h = c_hypot(3.0, 4.0);
    int len_dyn = c_strlen_dyn("syntra-ffi");
    int len_dir = c_strlen_direct("syntra-ffi-direct");
    int cmp_eq = c_strcmp_dyn("alpha", "alpha");
    string missing = c_getenv_dyn("__SYNTRA_FFI_GUARANTEED_MISSING_VAR_98765__");
    println(h);
    println(len_dyn);
    println(len_dir);
    println(cmp_eq);
    println("missing_len=" + missing.length());
    return 0;
}
"#;
    let syn_path = dir.join("ffi_parity.syn");
    fs::write(&syn_path, src).expect("write ffi_parity.syn");

    // 1. Interpreter with --allow-ffi
    let interp = Command::new(syn_bin())
        .arg("run")
        .arg("--allow-ffi")
        .arg(&syn_path)
        .output()
        .expect("run interpreter");
    assert!(
        interp.status.success(),
        "interpreter failed:\nSTDOUT:\n{}\nSTDERR:\n{}",
        String::from_utf8_lossy(&interp.stdout),
        String::from_utf8_lossy(&interp.stderr)
    );
    let interp_out = String::from_utf8_lossy(&interp.stdout).to_string();
    assert!(
        interp_out.contains("5\n10\n17\n0\nmissing_len=0")
            || interp_out.contains("5.0\n10\n17\n0\nmissing_len=0"),
        "unexpected interpreter FFI output:\n{interp_out}"
    );

    // 2. Cranelift native with --allow-ffi
    let bin_cr = dir.join("ffi_cr");
    let build_cr = Command::new(syn_bin())
        .arg("build")
        .arg("--allow-ffi")
        .arg(&syn_path)
        .arg("-o")
        .arg(&bin_cr)
        .output()
        .expect("build cranelift");
    assert!(
        build_cr.status.success(),
        "cranelift build failed:\nSTDOUT:\n{}\nSTDERR:\n{}",
        String::from_utf8_lossy(&build_cr.stdout),
        String::from_utf8_lossy(&build_cr.stderr)
    );
    let run_cr = Command::new(&bin_cr).output().expect("run cranelift");
    assert!(run_cr.status.success(), "cranelift binary failed");
    let cr_out = String::from_utf8_lossy(&run_cr.stdout).to_string();
    assert!(
        cr_out.contains("5\n10\n17\n0\nmissing_len=0")
            || cr_out.contains("5.0\n10\n17\n0\nmissing_len=0"),
        "unexpected cranelift FFI output:\n{cr_out}"
    );

    // 3. LLVM --release native with --allow-ffi
    let bin_ll = dir.join("ffi_ll");
    let build_ll = Command::new(syn_bin())
        .arg("build")
        .arg("--release")
        .arg("--allow-ffi")
        .arg(&syn_path)
        .arg("-o")
        .arg(&bin_ll)
        .output()
        .expect("build llvm");
    assert!(
        build_ll.status.success(),
        "llvm build failed:\nSTDOUT:\n{}\nSTDERR:\n{}",
        String::from_utf8_lossy(&build_ll.stdout),
        String::from_utf8_lossy(&build_ll.stderr)
    );
    let run_ll = Command::new(&bin_ll).output().expect("run llvm");
    assert!(run_ll.status.success(), "llvm binary failed");
    let ll_out = String::from_utf8_lossy(&run_ll.stdout).to_string();
    assert_eq!(cr_out, ll_out, "Cranelift vs LLVM FFI parity mismatch");

    // 4. syntra.toml [security] allow_ffi = true permits FFI without CLI flag
    let pkg_dir = dir.join("pkg_with_ffi");
    fs::create_dir_all(&pkg_dir).expect("create pkg dir");
    fs::write(
        pkg_dir.join("syntra.toml"),
        r#"[package]
name = "ffi_pkg"
version = "1.0.0"

[security]
allow_ffi = true
"#,
    )
    .expect("write syntra.toml");
    let pkg_main = pkg_dir.join("main.syn");
    fs::write(&pkg_main, src).expect("write pkg main.syn");
    let pkg_run = Command::new(syn_bin())
        .arg("run")
        .arg(&pkg_main)
        .output()
        .expect("run pkg with manifest allow_ffi");
    assert!(
        pkg_run.status.success(),
        "manifest [security] allow_ffi = true should permit FFI:\nSTDERR:\n{}",
        String::from_utf8_lossy(&pkg_run.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}
