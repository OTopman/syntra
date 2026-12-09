use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn temp_dir(label: &str) -> PathBuf {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system time after epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "syntra_cli_sprint3_{label}_{}_{unique}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

#[test]
fn cli_reports_version_flag() {
    let syn_bin = env!("CARGO_BIN_EXE_syn");
    let output = Command::new(syn_bin)
        .arg("--version")
        .output()
        .expect("run syn --version");
    assert!(
        output.status.success(),
        "syn --version should succeed, stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("syn") && stdout.contains(env!("CARGO_PKG_VERSION")),
        "unexpected --version output: {stdout}"
    );
}

#[test]
fn strict_memory_domains_enforced_across_plan_analyze_and_opt() {
    let dir = temp_dir("strict_domains_cli");
    let manifest_path = dir.join("Package.syn");
    let src_path = dir.join("main.syn");

    fs::write(
        &manifest_path,
        r#"
package Config {
    name = "strict_check_pkg"
    version = "0.1.0"
    build {
        memory_domains = "strict"
    }
}
"#,
    )
    .expect("write manifest");

    fs::write(
        &src_path,
        r#"
func leakArena(): void {
    Arena a = Arena.create(256);
    a.destroy();
    int[] arr = [1, 2];
    int x = a.alloc(42);
}

func main(): int {
    leakArena();
    return 0;
}
"#,
    )
    .expect("write source");

    let syn_bin = env!("CARGO_BIN_EXE_syn");
    for subcmd in ["plan", "analyze", "opt"] {
        let output = Command::new(syn_bin)
            .arg(subcmd)
            .arg(&src_path)
            .output()
            .expect("run syn subcommand");
        assert!(
            !output.status.success(),
            "'syn {subcmd}' must fail closed on strict memory-domain violation"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("MEM-") || stderr.contains("Memory-Domain"),
            "'syn {subcmd}' expected memory-domain diagnostic, got stderr: {stderr}"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_test_runner_discovers_filters_runs_and_reports_failures() {
    let dir = temp_dir("syn_test_runner");
    let sub = dir.join("nested");
    fs::create_dir_all(&sub).expect("create nested test dir");

    let pass_void = dir.join("pass_void_test.syn");
    let pass_zero = sub.join("test_pass_zero.syn");
    let fail_nonzero = sub.join("fail_code_test.syn");
    let helper_non_test = dir.join("helper.syn");

    fs::write(
        &pass_void,
        r#"
func main(): void {
    int x = 2 + 2;
}
"#,
    )
    .expect("write pass_void_test.syn");
    fs::write(
        &pass_zero,
        r#"
func main(): int {
    int[] arr = [1, 2, 3];
    if (arr.len() == 3) {
        return 0;
    }
    return 1;
}
"#,
    )
    .expect("write test_pass_zero.syn");
    fs::write(
        &fail_nonzero,
        r#"
func main(): int {
    return 7;
}
"#,
    )
    .expect("write fail_code_test.syn");
    fs::write(
        &helper_non_test,
        r#"
this is intentionally invalid syntax so helper files are not run as tests;
"#,
    )
    .expect("write helper.syn");

    let syn_bin = env!("CARGO_BIN_EXE_syn");

    // 1. Running directory containing a failing test fails overall and reports all 3 tests.
    let fail_run = Command::new(syn_bin)
        .arg("test")
        .arg(&dir)
        .output()
        .expect("run syn test on dir");
    assert!(
        !fail_run.status.success(),
        "syn test should fail when fail_code_test.syn returns 7"
    );
    let fail_stdout = String::from_utf8_lossy(&fail_run.stdout);
    let fail_stderr = String::from_utf8_lossy(&fail_run.stderr);
    assert!(
        fail_stdout.contains("2 passed; 1 failed"),
        "expected '2 passed; 1 failed', stdout={fail_stdout}, stderr={fail_stderr}"
    );

    // 2. Filtering to only passing tests succeeds in interpreter mode.
    let pass_run = Command::new(syn_bin)
        .arg("test")
        .arg(&dir)
        .arg("--filter")
        .arg("pass")
        .output()
        .expect("run filtered syn test");
    assert!(
        pass_run.status.success(),
        "filtered passing tests should succeed, stderr: {}",
        String::from_utf8_lossy(&pass_run.stderr)
    );
    let pass_stdout = String::from_utf8_lossy(&pass_run.stdout);
    assert!(
        pass_stdout.contains("2 passed; 0 failed"),
        "expected '2 passed; 0 failed', got: {pass_stdout}"
    );

    // 3. Running with --native compiles and runs passing test cleanly.
    let native_run = Command::new(syn_bin)
        .arg("test")
        .arg(&pass_zero)
        .arg("--native")
        .output()
        .expect("run native syn test");
    assert!(
        native_run.status.success(),
        "syn test --native should pass, stdout={}, stderr={}",
        String::from_utf8_lossy(&native_run.stdout),
        String::from_utf8_lossy(&native_run.stderr)
    );
    let native_stdout = String::from_utf8_lossy(&native_run.stdout);
    assert!(
        native_stdout.contains("1 passed; 0 failed"),
        "expected '1 passed; 0 failed', got: {native_stdout}"
    );

    let _ = fs::remove_dir_all(&dir);
}
