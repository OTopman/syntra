#![cfg(unix)]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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
            std::env::temp_dir().join(format!("syntra_fmt_links_{}_{}", std::process::id(), nonce));
        fs::create_dir(&path).expect("create unique formatter test directory");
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
fn formatter_skips_external_file_directory_and_cycle_symlinks() {
    use std::os::unix::fs::symlink;

    let temp_dir = TempDir::new();
    let project = temp_dir.0.join("project");
    let outside = temp_dir.0.join("outside");
    fs::create_dir(&project).expect("create project directory");
    fs::create_dir(&outside).expect("create outside directory");

    let inside_source = "func inside():int{  return 1;}\n";
    let outside_file_source = "func outside():int{  return 2;}\n";
    let outside_dir_source = "func external():int{  return 3;}\n";
    let inside_file = project.join("inside.syn");
    let outside_file = temp_dir.0.join("outside.syn");
    let outside_dir_file = outside.join("external.syn");
    fs::write(&inside_file, inside_source).expect("write in-tree fixture");
    fs::write(&outside_file, outside_file_source).expect("write external file fixture");
    fs::write(&outside_dir_file, outside_dir_source).expect("write external directory fixture");

    symlink(&outside_file, project.join("linked_file.syn")).expect("create file symlink");
    symlink(&outside, project.join("linked_directory")).expect("create directory symlink");
    symlink(&project, project.join("cycle")).expect("create directory cycle symlink");

    let mut child = Command::new(env!("CARGO_BIN_EXE_syn"))
        .arg("fmt")
        .arg(&project)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run formatter");
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("poll formatter") {
            break status;
        }
        if start.elapsed() > Duration::from_secs(5) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("formatter did not terminate with a symlink cycle in the tree");
        }
        thread::sleep(Duration::from_millis(10));
    };
    let output = child.wait_with_output().expect("collect formatter output");
    assert!(
        status.success(),
        "formatter failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    assert_ne!(fs::read_to_string(&inside_file).unwrap(), inside_source);
    assert_eq!(
        fs::read_to_string(&outside_file).unwrap(),
        outside_file_source
    );
    assert_eq!(
        fs::read_to_string(&outside_dir_file).unwrap(),
        outside_dir_source
    );
    assert!(fs::symlink_metadata(project.join("linked_file.syn"))
        .unwrap()
        .file_type()
        .is_symlink());

    let explicit_link = Command::new(env!("CARGO_BIN_EXE_syn"))
        .arg("fmt")
        .arg(project.join("linked_file.syn"))
        .output()
        .expect("run formatter on an explicitly selected symlink");
    assert!(
        !explicit_link.status.success(),
        "formatter accepted an explicitly selected symlink"
    );
    assert_eq!(
        fs::read_to_string(&outside_file).unwrap(),
        outside_file_source
    );
}
