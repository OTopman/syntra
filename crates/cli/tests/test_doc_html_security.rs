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
            std::env::temp_dir().join(format!("syntra_doc_xss_{}_{}", std::process::id(), nonce));
        fs::create_dir(&path).expect("create unique documentation test directory");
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
fn documentation_output_keeps_untrusted_comments_and_names_inert() {
    let temp_dir = TempDir::new();
    let source_dir = temp_dir.0.join("source");
    let output_dir = temp_dir.0.join("site");
    fs::create_dir(&source_dir).expect("create source directory");
    fs::write(
        source_dir.join("docs_test.syn"),
        "/// <script>alert('xss')</script> & \"quoted\"\nfunc preview(): void {}\n",
    )
    .expect("write documentation source fixture");

    let generated = Command::new(env!("CARGO_BIN_EXE_syn"))
        .arg("doc")
        .arg(&source_dir)
        .arg("--format")
        .arg("html")
        .arg("--output")
        .arg(&output_dir)
        .output()
        .expect("run HTML documentation generator");
    assert!(
        generated.status.success(),
        "documentation generation failed: {}",
        String::from_utf8_lossy(&generated.stderr)
    );

    let module_html =
        fs::read_to_string(output_dir.join("docs_test.html")).expect("read generated module page");
    assert!(module_html.contains("&lt;script&gt;alert(&#39;xss&#39;)&lt;/script&gt;"));
    assert!(!module_html.contains("<script>alert('xss')</script>"));

    let search_js =
        fs::read_to_string(output_dir.join("search.js")).expect("read generated search index");
    assert!(search_js.contains("\\u003cscript\\u003e"));
    assert!(search_js.contains("\\u003c/script\\u003e"));
    assert!(search_js.contains("description.textContent = String(item.desc)"));
    assert!(!search_js.contains("innerHTML"));
    assert!(!search_js.contains("<script>alert('xss')</script>"));

    let checked_in_search = include_str!("../../../site/search.js");
    assert!(checked_in_search.contains("description.textContent = String(item.desc)"));
    assert!(!checked_in_search.contains("innerHTML"));

    let unsafe_source_dir = temp_dir.0.join("unsafe_names");
    let unsafe_output_dir = temp_dir.0.join("unsafe_site");
    fs::create_dir(&unsafe_source_dir).expect("create unsafe-name source directory");
    fs::write(
        unsafe_source_dir.join("bad name.syn"),
        "func f(): void {}\n",
    )
    .expect("write unsafe module filename fixture");
    let rejected = Command::new(env!("CARGO_BIN_EXE_syn"))
        .arg("doc")
        .arg(&unsafe_source_dir)
        .arg("--format")
        .arg("html")
        .arg("--output")
        .arg(&unsafe_output_dir)
        .output()
        .expect("run documentation generator on unsafe module name");
    assert!(
        !rejected.status.success(),
        "unsafe module name was accepted"
    );
    assert!(
        !unsafe_output_dir.join("index.html").exists(),
        "unsafe module name produced a documentation page"
    );
}
