#![cfg(unix)]

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
struct TempDir(PathBuf);

#[cfg(unix)]
impl TempDir {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock must be after the Unix epoch")
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("syntra_exec_args_{}_{}", std::process::id(), nonce));
        fs::create_dir(&path).expect("create unique System.execArgs test directory");
        Self(path)
    }
}

#[cfg(unix)]
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
#[test]
fn system_exec_args_preserves_arguments_without_shell_interpretation() {
    let temp_dir = TempDir::new();
    let source = temp_dir.0.join("exec_args_test.syn");
    let binary = temp_dir.0.join("exec_args_test");
    let sentinel = temp_dir.0.join("shell_injection_marker");
    let payload = format!("literal; touch {}; #", sentinel.display());
    let program = format!(
        "func main(): int {{\n    return System.execArgs(\"/usr/bin/printf\", [\"%s\", \"{payload}\"]);\n}}\n"
    );
    fs::write(&source, program).expect("write System.execArgs fixture");

    let interpreted = Command::new(env!("CARGO_BIN_EXE_syn"))
        .arg("run")
        .arg(&source)
        .output()
        .expect("run System.execArgs through the interpreter");
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        String::from_utf8_lossy(&interpreted.stderr)
    );
    assert!(
        String::from_utf8_lossy(&interpreted.stdout).starts_with(&payload),
        "interpreter changed argument bytes: {}",
        String::from_utf8_lossy(&interpreted.stdout)
    );
    assert!(!sentinel.exists(), "argument text executed as shell syntax");

    let build = Command::new(env!("CARGO_BIN_EXE_syn"))
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(&binary)
        .output()
        .expect("build System.execArgs fixture");
    assert!(
        build.status.success(),
        "native build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );

    let native = Command::new(&binary)
        .output()
        .expect("run System.execArgs through native codegen");
    assert!(native.status.success(), "native program failed");
    assert_eq!(String::from_utf8_lossy(&native.stdout), payload);
    assert!(
        !sentinel.exists(),
        "native argument text executed as shell syntax"
    );
}
