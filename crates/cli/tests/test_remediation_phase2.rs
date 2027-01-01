//! Remediation Phase 2 Verification Tests:
//!   - 3-way parity (`syn run`, `syn build`, `syn build --release`) for `extern "C"` `f32` ABI
//!     (both dynamic `"libm"` dispatch via `syntra_ffi_invoke_raw` and direct static linkage).
//!   - 3-way multithreaded GC + map/string stress parity.
//!   - Windows MSVC portability static audit for `syntra_rt.c`, `syntra_tls.c`, `syntra_ffi.c`,
//!     `syntra_jit.c`, and `crates/runtime/build.rs`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn syn_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_syn"))
}

fn unique_tmp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "syntra_rem_p2_{}_{}_{}",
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

fn run_syn_cmd(args: &[&str], cwd: &Path) -> std::process::Output {
    Command::new(syn_bin())
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("failed to execute syn")
}

#[test]
fn test_remediation_p2_ffi_f32_three_way_parity() {
    let tmp = unique_tmp_dir("ffi_f32");
    let src_path = tmp.join("ffi_f32_parity.syn");
    let cranelift_bin = tmp.join(format!("ffi_f32_cranelift{}", std::env::consts::EXE_SUFFIX));
    let llvm_bin = tmp.join(format!("ffi_f32_llvm{}", std::env::consts::EXE_SUFFIX));

    // fmaf(2.0f, 3.0f, 4.0f) == 10.0f; if passed as double bits instead of float32,
    // the low 32 bits of 2.0/3.0/4.0 in IEEE-754 f64 are 0x00000000 -> returns 0.0!
    // Testing BOTH dynamic (libm / ucrtbase.dll) and direct static extern "C" linkage.
    let libm_name = if cfg!(windows) {
        "ucrtbase.dll"
    } else {
        "libm"
    };
    let src = format!(
        r#"
extern "C" "{libm_name}" as "fmaxf" func c_fmaxf_dyn(f32 a, f32 b): f32;
extern "C" "{libm_name}" as "fmaf" func c_fmaf_dyn(f32 a, f32 b, f32 c): f32;
extern "C" as "fmaxf" func c_fmaxf_direct(f32 a, f32 b): f32;
extern "C" as "fmaf" func c_fmaf_direct(f32 a, f32 b, f32 c): f32;

func main(): void {{
    float m1 = c_fmaxf_dyn(1.5, 4.25);
    float f1 = c_fmaf_dyn(2.0, 3.0, 4.0);
    float m2 = c_fmaxf_direct(1.5, 4.25);
    float f2 = c_fmaf_direct(2.0, 3.0, 4.0);

    print(m1);
    print(f1);
    print(m2);
    print(f2);

    if (m1 < 4.24 || m1 > 4.26) {{ throw new Error("dyn fmaxf mismatch"); }}
    if (f1 < 9.99 || f1 > 10.01) {{ throw new Error("dyn fmaf mismatch"); }}
    if (m2 < 4.24 || m2 > 4.26) {{ throw new Error("dir fmaxf mismatch"); }}
    if (f2 < 9.99 || f2 > 10.01) {{ throw new Error("dir fmaf mismatch"); }}
    print("F32_FFI_PARITY_OK");
}}
"#
    );
    fs::write(&src_path, &src).expect("write source");

    // 1. Interpreter (`syn run --allow-ffi`)
    let interp = run_syn_cmd(&["run", "--allow-ffi", src_path.to_str().unwrap()], &tmp);
    assert!(
        interp.status.success(),
        "Interpreter failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&interp.stdout),
        String::from_utf8_lossy(&interp.stderr)
    );
    let interp_out = String::from_utf8_lossy(&interp.stdout).trim().to_string();
    assert!(
        interp_out.contains("F32_FFI_PARITY_OK"),
        "Unexpected interpreter output: {interp_out}"
    );

    // 2. Cranelift native (`syn build --allow-ffi`)
    let build_cl = run_syn_cmd(
        &[
            "build",
            "--allow-ffi",
            src_path.to_str().unwrap(),
            "-o",
            cranelift_bin.to_str().unwrap(),
        ],
        &tmp,
    );
    assert!(
        build_cl.status.success(),
        "Cranelift build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build_cl.stdout),
        String::from_utf8_lossy(&build_cl.stderr)
    );
    let run_cl = Command::new(&cranelift_bin)
        .current_dir(&tmp)
        .output()
        .expect("run cranelift bin");
    assert!(
        run_cl.status.success(),
        "Cranelift binary failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&run_cl.stdout),
        String::from_utf8_lossy(&run_cl.stderr)
    );
    let cl_out = String::from_utf8_lossy(&run_cl.stdout).trim().to_string();
    assert_eq!(
        cl_out, interp_out,
        "Cranelift vs Interpreter f32 parity mismatch"
    );

    // 3. LLVM Release native (`syn build --release --allow-ffi`)
    let build_llvm = run_syn_cmd(
        &[
            "build",
            "--release",
            "--allow-ffi",
            src_path.to_str().unwrap(),
            "-o",
            llvm_bin.to_str().unwrap(),
        ],
        &tmp,
    );
    assert!(
        build_llvm.status.success(),
        "LLVM release build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build_llvm.stdout),
        String::from_utf8_lossy(&build_llvm.stderr)
    );
    let run_llvm = Command::new(&llvm_bin)
        .current_dir(&tmp)
        .output()
        .expect("run llvm bin");
    assert!(
        run_llvm.status.success(),
        "LLVM binary failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&run_llvm.stdout),
        String::from_utf8_lossy(&run_llvm.stderr)
    );
    let llvm_out = String::from_utf8_lossy(&run_llvm.stdout).trim().to_string();
    assert_eq!(
        llvm_out, interp_out,
        "LLVM vs Interpreter f32 parity mismatch"
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_remediation_p2_multithreaded_gc_and_cache_parity() {
    let tmp = unique_tmp_dir("mt_gc");
    let src_path = tmp.join("mt_gc_cache.syn");
    let cl_bin = tmp.join(format!("mt_gc_cl{}", std::env::consts::EXE_SUFFIX));
    let llvm_bin = tmp.join(format!("mt_gc_llvm{}", std::env::consts::EXE_SUFFIX));

    let src = r#"
func worker(int id): int {
    int acc = 0;
    int i = 0;
    while (i < 120) {
        Map<string, string> m = new Map<string, string>();
        string k = "k_" + i;
        string v = "val_" + id + "_" + i;
        m.set(k, v);
        if (m.has(k)) {
            string got = m.get(k);
            acc = acc + got.length;
        }
        i = i + 1;
    }
    return acc;
}

func main(): void {
    Task<int> t1 = Task.spawn(worker, 1);
    Task<int> t2 = Task.spawn(worker, 2);
    Task<int> t3 = Task.spawn(worker, 3);
    Task<int> t4 = Task.spawn(worker, 4);
    int r1 = t1.join();
    int r2 = t2.join();
    int r3 = t3.join();
    int r4 = t4.join();
    print("sum=" + (r1 + r2 + r3 + r4));
}
"#;
    fs::write(&src_path, src).expect("write source");

    let interp = run_syn_cmd(&["run", src_path.to_str().unwrap()], &tmp);
    assert!(
        interp.status.success(),
        "Interpreter failed:\n{}",
        String::from_utf8_lossy(&interp.stderr)
    );
    let expected = String::from_utf8_lossy(&interp.stdout).trim().to_string();
    assert!(
        expected.starts_with("sum="),
        "unexpected output: {expected}"
    );

    let build_cl = run_syn_cmd(
        &[
            "build",
            src_path.to_str().unwrap(),
            "-o",
            cl_bin.to_str().unwrap(),
        ],
        &tmp,
    );
    assert!(build_cl.status.success(), "Cranelift build failed");
    let run_cl = Command::new(&cl_bin)
        .current_dir(&tmp)
        .output()
        .expect("run cl");
    assert!(run_cl.status.success());
    assert_eq!(String::from_utf8_lossy(&run_cl.stdout).trim(), expected);

    let build_llvm = run_syn_cmd(
        &[
            "build",
            "--release",
            src_path.to_str().unwrap(),
            "-o",
            llvm_bin.to_str().unwrap(),
        ],
        &tmp,
    );
    assert!(build_llvm.status.success(), "LLVM build failed");
    let run_llvm = Command::new(&llvm_bin)
        .current_dir(&tmp)
        .output()
        .expect("run llvm");
    assert!(run_llvm.status.success());
    assert_eq!(String::from_utf8_lossy(&run_llvm.stdout).trim(), expected);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_remediation_p2_windows_msvc_and_hardening_static_invariants() {
    let root = repo_root();

    // 1. syntra_rt.c: pthread.h must be guarded behind #ifndef _WIN32,
    //    MSVC atomic/TLS shims and .CRT$XCU constructor guard must exist,
    //    per-thread sig_resume_sem must replace global resume semaphore.
    let rt_c = fs::read_to_string(root.join("crates/runtime/native/syntra_rt.c"))
        .unwrap()
        .replace("\r\n", "\n");
    assert!(
        rt_c.contains("#ifndef _WIN32\n#include <pthread.h>\n#endif"),
        "syntra_rt.c must guard <pthread.h> behind #ifndef _WIN32"
    );
    assert!(
        rt_c.contains("#define __thread __declspec(thread)"),
        "syntra_rt.c must provide MSVC __thread shim"
    );
    assert!(
        rt_c.contains("#pragma section(\".CRT$XCU\", read)"),
        "syntra_rt.c must guard __attribute__((constructor)) with .CRT$XCU on MSVC"
    );
    assert!(
        !rt_c.contains("g_gc_sig_resume_sem"),
        "global g_gc_sig_resume_sem must be removed in favor of per-thread semaphores"
    );
    assert!(
        rt_c.contains("t->sig_resume_sem") && rt_c.contains("t->sig_resume_done_sem"),
        "per-thread signal handshake semaphores must be present"
    );
    assert!(
        rt_c.contains("FlsAlloc(syntra_win_fls_thread_exit_destructor)"),
        "Windows FLS thread-exit auto-unregister destructor must be present"
    );

    // 2. syntra_tls.c: per-connection io_lock, unconditional peer cert presence check,
    //    LoadLibraryExA hardening, Windows ROOT cert store loader.
    let tls_c = fs::read_to_string(root.join("crates/runtime/native/syntra_tls.c")).unwrap();
    assert!(
        tls_c.contains("syntra_tls_conn_lock(conn)")
            && tls_c.contains("syntra_tls_conn_unlock(conn)"),
        "syntra_tls.c must serialize concurrent SSL I/O with per-connection lock"
    );
    assert!(
        tls_c.contains("LOAD_LIBRARY_SEARCH_DEFAULT_DIRS"),
        "syntra_tls.c must harden Windows LoadLibraryExA search path"
    );
    assert!(
        tls_c.contains("CertOpenSystemStoreA"),
        "syntra_tls.c must load Windows CryptoAPI ROOT trust store"
    );

    // 3. syntra_ffi.c: LoadLibraryExA hardening.
    let ffi_c = fs::read_to_string(root.join("crates/runtime/native/syntra_ffi.c")).unwrap();
    assert!(
        ffi_c.contains("LOAD_LIBRARY_SEARCH_DEFAULT_DIRS"),
        "syntra_ffi.c must harden Windows LoadLibraryExA search path"
    );

    // 4. crates/runtime/build.rs: /MD vs /MT and crypt32 link.
    let build_rs = fs::read_to_string(root.join("crates/runtime/build.rs")).unwrap();
    assert!(
        build_rs.contains("crt-static") && build_rs.contains("/MT") && build_rs.contains("/MD"),
        "build.rs must honor crt-static for MSVC /MT vs /MD CRT matching"
    );
    assert!(
        build_rs.contains("cargo:rustc-link-lib=crypt32"),
        "build.rs must link crypt32 on Windows"
    );

    // 5. syntra_io.c: cross-platform kqueue / epoll / Windows IOCP backend invariants.
    let io_c = fs::read_to_string(root.join("crates/runtime/native/syntra_io.c")).unwrap();
    assert!(
        io_c.contains("EVFILT_USER")
            && io_c.contains("epoll_create1")
            && io_c.contains("CreateIoCompletionPort")
            && io_c.contains("CancelIoEx"),
        "syntra_io.c must provide kqueue, epoll, and cancel-safe Windows IOCP backends"
    );
}
