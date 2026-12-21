//! Hardening Phase 5 Release Readiness, Packaging, Installer & Documentation Test Suite
//!
//! Verifies version/license parity, installed-layout release tarball extraction via
//! pure-Rust `safe_archive` + standalone execution/LLVM build, POSIX/bash/PowerShell
//! installer script safety, documentation link & runnable code-fence accuracy, and
//! CI/release workflow security gates.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(unix)]
use syntra_cli::safe_archive::extract_verified_targz_bytes_with_limit;

fn syn_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_syn"))
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

fn make_temp_dir(label: &str) -> PathBuf {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "syntra_phase5_{label}_{}_{nonce}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

fn extract_workspace_version(cargo_toml: &str) -> String {
    let mut in_pkg = false;
    for line in cargo_toml.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_pkg = t == "[workspace.package]";
            continue;
        }
        if in_pkg && t.starts_with("version") {
            if let Some((_, rhs)) = t.split_once('=') {
                return rhs.trim().trim_matches('"').to_string();
            }
        }
    }
    panic!("could not find [workspace.package] version in Cargo.toml");
}

fn extract_json_string_field(json: &str, key: &str) -> String {
    let needle = format!("\"{key}\":");
    for line in json.lines() {
        if let Some(pos) = line.find(&needle) {
            let rest = line[pos + needle.len()..].trim();
            if let Some(stripped) = rest.strip_prefix('"') {
                if let Some(end) = stripped.find('"') {
                    return stripped[..end].to_string();
                }
            }
        }
    }
    panic!("could not find JSON string field '{key}'");
}

#[test]
fn phase5_version_and_license_parity() {
    let root = workspace_root();
    let cargo_toml = fs::read_to_string(root.join("Cargo.toml")).expect("read Cargo.toml");
    let vscode_pkg = fs::read_to_string(root.join("editors/vscode/syntra-lang/package.json"))
        .expect("read VS Code package.json");

    let cargo_ver = extract_workspace_version(&cargo_toml);
    let vscode_ver = extract_json_string_field(&vscode_pkg, "version");
    assert_eq!(
        cargo_ver, vscode_ver,
        "Cargo.toml workspace version must match VS Code extension version"
    );

    let out = Command::new(syn_bin())
        .arg("--version")
        .output()
        .expect("run syn --version");
    assert!(out.status.success(), "syn --version failed");
    let ver_stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    assert!(
        ver_stdout.contains(&cargo_ver),
        "syn --version '{ver_stdout}' must contain workspace version '{cargo_ver}'"
    );

    assert!(
        cargo_toml.contains("license = \"MIT OR Apache-2.0\""),
        "Cargo.toml must declare MIT OR Apache-2.0"
    );
    assert_eq!(
        extract_json_string_field(&vscode_pkg, "license"),
        "MIT OR Apache-2.0",
        "VS Code package.json license must match Cargo.toml"
    );

    for req in [
        "LICENSE-MIT",
        "LICENSE-APACHE",
        "NOTICE",
        "SECURITY.md",
        "CHANGELOG.md",
        "docs/STABILITY.md",
        "docs/PRODUCTION_GUIDE.md",
    ] {
        let p = root.join(req);
        let meta = fs::metadata(&p).unwrap_or_else(|e| panic!("missing required file {req}: {e}"));
        assert!(meta.len() > 100, "required release file {req} is too small");
    }

    // Verify LICENSE-APACHE preserves verbatim official Sections 7, 8, and 9 protections.
    let apache = fs::read_to_string(root.join("LICENSE-APACHE"))
        .expect("read LICENSE-APACHE")
        .replace("\r\n", "\n");
    assert!(
        apache.contains("TITLE, NON-INFRINGEMENT, MERCHANTABILITY, or FITNESS FOR A")
            && apache.contains("solely responsible for determining the")
            && apache.contains("deliberate and grossly")
            && apache.contains("indemnify,\n      defend, and hold each Contributor harmless")
            && !apache.contains("copies of the Software"),
        "LICENSE-APACHE must contain verbatim official Apache-2.0 Sections 7, 8, and 9"
    );
}

#[cfg(unix)]
#[test]
fn phase5_installed_release_tarball_smoke_test() {
    use std::os::unix::fs::PermissionsExt;

    let root = workspace_root();
    let tmp = make_temp_dir("release_smoke");
    let stage_name = "syntra-v1.0.0-test";
    let stage = tmp.join(stage_name);
    fs::create_dir_all(stage.join("bin")).unwrap();
    fs::create_dir_all(stage.join("share/syntra/stdlib")).unwrap();
    fs::create_dir_all(stage.join("docs")).unwrap();

    let staged_syn = stage.join("bin/syn");
    fs::copy(syn_bin(), &staged_syn).expect("copy syn binary");
    fs::set_permissions(&staged_syn, fs::Permissions::from_mode(0o755)).unwrap();

    for entry in fs::read_dir(root.join("stdlib")).expect("read stdlib") {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) == Some("syn") {
            fs::copy(
                &path,
                stage
                    .join("share/syntra/stdlib")
                    .join(path.file_name().unwrap()),
            )
            .unwrap();
        }
    }
    for doc in [
        "README.md",
        "SECURITY.md",
        "CHANGELOG.md",
        "docs/STABILITY.md",
        "docs/PRODUCTION_GUIDE.md",
    ] {
        let p = root.join(doc);
        fs::copy(&p, stage.join("docs").join(p.file_name().unwrap())).unwrap();
    }
    fs::copy(root.join("LICENSE-MIT"), stage.join("LICENSE-MIT")).unwrap();
    fs::copy(root.join("LICENSE-APACHE"), stage.join("LICENSE-APACHE")).unwrap();

    let archive = tmp.join(format!("{stage_name}.tar.gz"));
    let tar_status = Command::new("tar")
        .env("COPYFILE_DISABLE", "1")
        .args(["-czf", archive.to_str().unwrap(), stage_name])
        .current_dir(&tmp)
        .status()
        .expect("create release tarball");
    assert!(tar_status.success(), "tarball assembly failed");

    // Extract using Syntra's own fail-closed pure-Rust safe archive extractor into an isolated directory
    // (debug test binaries on Linux with DWARF exceed 128 MiB, while package archives stay capped at 128 MiB).
    let isolated = make_temp_dir("release_isolated");
    let archive_bytes = fs::read(&archive).expect("read archive bytes");
    extract_verified_targz_bytes_with_limit(&archive_bytes, &isolated, 512 * 1024 * 1024)
        .expect("release tarball must pass pure-Rust safe_archive extraction");

    let installed_syn = isolated.join(stage_name).join("bin/syn");
    assert!(
        installed_syn.is_file(),
        "installed syn binary must exist after extraction"
    );

    let smoke_src = isolated.join("smoke.syn");
    fs::write(
        &smoke_src,
        concat!(
            "import \"std/sqlite.syn\";\n",
            "import \"std/crypto.syn\";\n",
            "\n",
            "func main(): int {\n",
            "    SqliteDb db = SqliteDb.openMemory();\n",
            "    db.exec(\"CREATE TABLE t (x INTEGER); INSERT INTO t VALUES (42);\");\n",
            "    SqliteStmt st = db.prepare(\"SELECT x FROM t\");\n",
            "    int v = 0;\n",
            "    if (st.step()) {\n",
            "        v = st.getInt(0);\n",
            "    }\n",
            "    st.close();\n",
            "    db.close();\n",
            "    string digest = Sha256.hash(\"abc\");\n",
            "    if (digest != \"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\") {\n",
            "        return 1;\n",
            "    }\n",
            "    int[] key = SecureRandom.bytes(32);\n",
            "    int[] nonce = SecureRandom.bytes(12);\n",
            "    int[] aad = Sha256.utf8Bytes(\"hdr\");\n",
            "    int[] plain = Sha256.utf8Bytes(\"ok\");\n",
            "    int[] sealed = ChaCha20Poly1305.seal(key, nonce, aad, plain);\n",
            "    int[] opened = ChaCha20Poly1305.open(key, nonce, aad, sealed);\n",
            "    if (!ConstantTime.equals(opened, plain)) {\n",
            "        return 2;\n",
            "    }\n",
            "    println(\"release_smoke_ok=\" + v);\n",
            "    return 0;\n",
            "}\n",
        ),
    )
    .unwrap();

    // Run outside the repo with NO SYNTRA_STDLIB_DIR override to prove share/syntra/stdlib auto-discovery!
    let check_out = Command::new(&installed_syn)
        .args(["check", smoke_src.to_str().unwrap()])
        .current_dir(&isolated)
        .env_remove("SYNTRA_STDLIB_DIR")
        .output()
        .expect("installed syn check");
    assert!(
        check_out.status.success(),
        "installed syn check failed:\n{}{}",
        String::from_utf8_lossy(&check_out.stdout),
        String::from_utf8_lossy(&check_out.stderr)
    );

    let fmt_out = Command::new(&installed_syn)
        .args(["fmt", "--check", smoke_src.to_str().unwrap()])
        .current_dir(&isolated)
        .env_remove("SYNTRA_STDLIB_DIR")
        .output()
        .expect("installed syn fmt --check");
    assert!(
        fmt_out.status.success(),
        "installed syn fmt --check failed:\n{}{}",
        String::from_utf8_lossy(&fmt_out.stdout),
        String::from_utf8_lossy(&fmt_out.stderr)
    );

    let run_out = Command::new(&installed_syn)
        .args(["run", smoke_src.to_str().unwrap()])
        .current_dir(&isolated)
        .env_remove("SYNTRA_STDLIB_DIR")
        .output()
        .expect("installed syn run");
    assert!(
        run_out.status.success(),
        "installed syn run failed:\n{}{}",
        String::from_utf8_lossy(&run_out.stdout),
        String::from_utf8_lossy(&run_out.stderr)
    );
    let run_stdout = String::from_utf8_lossy(&run_out.stdout);
    assert_eq!(
        run_stdout.lines().next().map(str::trim),
        Some("release_smoke_ok=42"),
        "unexpected `syn run` output: {run_stdout}"
    );

    let smoke_bin = isolated.join("smoke_bin");
    let build_out = Command::new(&installed_syn)
        .args([
            "build",
            "--release",
            smoke_src.to_str().unwrap(),
            "-o",
            smoke_bin.to_str().unwrap(),
        ])
        .current_dir(&isolated)
        .env_remove("SYNTRA_STDLIB_DIR")
        .output()
        .expect("installed syn build --release");
    assert!(
        build_out.status.success(),
        "installed syn build --release failed:\n{}{}",
        String::from_utf8_lossy(&build_out.stdout),
        String::from_utf8_lossy(&build_out.stderr)
    );

    let bin_out = Command::new(&smoke_bin)
        .current_dir(&isolated)
        .output()
        .expect("execute compiled smoke binary");
    assert!(bin_out.status.success(), "compiled smoke binary failed");
    assert_eq!(
        String::from_utf8_lossy(&bin_out.stdout).trim(),
        "release_smoke_ok=42"
    );

    let _ = fs::remove_dir_all(&tmp);
    let _ = fs::remove_dir_all(&isolated);
}

#[test]
fn phase5_installer_scripts_syntax_and_safety_audit() {
    let root = workspace_root();
    let install_sh = fs::read_to_string(root.join("scripts/install.sh"))
        .expect("read install.sh")
        .replace("\r\n", "\n");
    assert!(
        install_sh.starts_with("#!/bin/sh\n"),
        "scripts/install.sh must be strictly POSIX /bin/sh compatible"
    );
    assert!(
        !install_sh.contains("pipefail"),
        "scripts/install.sh must not use bash-only pipefail when invoked via `| sh`"
    );
    assert!(
        install_sh.contains("install_bin_atomic") && install_sh.contains("mv -f"),
        "scripts/install.sh must perform atomic binary replacement"
    );
    assert!(
        install_sh.contains("syntra-sandbox-supervisor"),
        "scripts/install.sh must install syntra-sandbox-supervisor when present on Linux"
    );
    assert!(
        !install_sh.contains("Prebuilt Linux arm64 archive not published"),
        "scripts/install.sh must support Linux arm64 release archives"
    );

    let install_ps1 =
        fs::read_to_string(root.join("scripts/install.ps1")).expect("read install.ps1");
    assert!(
        install_ps1.contains("PROCESSOR_ARCHITECTURE") && install_ps1.contains("AMD64"),
        "scripts/install.ps1 must validate Windows architecture"
    );
    assert!(
        install_ps1.contains("ZipFile") && install_ps1.contains("unsafe Zip entry"),
        "scripts/install.ps1 must guard against Zip Slip path traversal"
    );
    assert!(
        !install_ps1.contains("setx PATH"),
        "scripts/install.ps1 must not recommend truncating `setx PATH`"
    );

    #[cfg(unix)]
    {
        for (shell, script) in [
            ("sh", "scripts/install.sh"),
            ("bash", "scripts/install.sh"),
            ("bash", "install_extension.sh"),
            ("bash", "scripts/verify_linux_strict_sandbox.sh"),
        ] {
            let status = Command::new(shell)
                .args(["-n", root.join(script).to_str().unwrap()])
                .status()
                .unwrap_or_else(|e| panic!("failed to run {shell} -n {script}: {e}"));
            assert!(status.success(), "{shell} -n {script} syntax check failed");
        }
    }
}

fn collect_local_markdown_links(md: &str) -> Vec<String> {
    let mut links = Vec::new();
    let bytes = md.as_bytes();
    let mut i = 0;
    while i + 3 < bytes.len() {
        if bytes[i] == b']' && bytes[i + 1] == b'(' {
            let start = i + 2;
            let mut end = start;
            let mut depth = 1usize;
            while end < bytes.len() && depth > 0 {
                if bytes[end] == b'(' {
                    depth += 1;
                } else if bytes[end] == b')' {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                end += 1;
            }
            if depth == 0 {
                let raw = md[start..end].trim();
                if !raw.is_empty()
                    && !raw.starts_with("http://")
                    && !raw.starts_with("https://")
                    && !raw.starts_with("mailto:")
                    && !raw.starts_with('#')
                {
                    let target = raw.split('#').next().unwrap_or(raw).trim();
                    if !target.is_empty() {
                        links.push(target.to_string());
                    }
                }
                i = end + 1;
                continue;
            }
        }
        i += 1;
    }
    links
}

fn extract_syntra_code_fences(md: &str) -> Vec<String> {
    let mut fences = Vec::new();
    let mut in_syntra = false;
    let mut cur = String::new();
    for line in md.lines() {
        let trimmed = line.trim();
        if !in_syntra {
            if trimmed == "```syntra" {
                in_syntra = true;
                cur.clear();
            }
        } else if trimmed == "```" {
            fences.push(cur.clone());
            in_syntra = false;
        } else {
            cur.push_str(line);
            cur.push('\n');
        }
    }
    fences
}

#[test]
fn phase5_documentation_links_and_production_guide_snippets() {
    let root = workspace_root();
    let docs_to_check = [
        "README.md",
        "SECURITY.md",
        "CHANGELOG.md",
        "docs/index.md",
        "docs/SUMMARY.md",
        "docs/PRODUCTION_GUIDE.md",
        "docs/STABILITY.md",
        "docs/getting-started/installation.md",
    ];

    for rel in docs_to_check {
        let full = root.join(rel);
        let content = fs::read_to_string(&full).unwrap_or_else(|e| panic!("read {rel}: {e}"));
        assert!(
            !content.contains("github.com/syntra-lang/syntra"),
            "{rel} still contains stale github.com/syntra-lang/syntra URL"
        );
        let base_dir = full.parent().unwrap_or_else(|| Path::new("."));
        for link in collect_local_markdown_links(&content) {
            let resolved = base_dir.join(&link);
            assert!(
                resolved.exists(),
                "broken local link '{link}' in {rel} (resolved to {})",
                resolved.display()
            );
        }
    }

    // Verify every Syntra code example in docs/PRODUCTION_GUIDE.md parses and type-checks cleanly!
    let prod_guide =
        fs::read_to_string(root.join("docs/PRODUCTION_GUIDE.md")).expect("read PRODUCTION_GUIDE");
    let snippets = extract_syntra_code_fences(&prod_guide);
    assert!(
        snippets.len() >= 5,
        "expected at least 5 Syntra examples in docs/PRODUCTION_GUIDE.md, found {}",
        snippets.len()
    );

    let tmp = make_temp_dir("doc_snippets");
    for (idx, snippet) in snippets.iter().enumerate() {
        let path = tmp.join(format!("prod_snippet_{idx}.syn"));
        fs::write(&path, snippet).unwrap();
        let mut cmd = Command::new(syn_bin());
        cmd.arg("check");
        cmd.arg(&path);
        cmd.current_dir(&tmp);
        cmd.env("SYNTRA_STDLIB_DIR", root.join("stdlib"));
        let out = cmd.output().expect("run syn check on doc snippet");
        assert!(
            out.status.success(),
            "docs/PRODUCTION_GUIDE.md snippet #{idx} failed `syn check`:\n{}\n--- stdout ---\n{}\n--- stderr ---\n{}",
            snippet,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn phase5_ci_and_release_workflow_security_gates() {
    let root = workspace_root();
    let ci = fs::read_to_string(root.join(".github/workflows/ci.yml")).expect("read ci.yml");
    let release =
        fs::read_to_string(root.join(".github/workflows/release.yml")).expect("read release.yml");
    let fuzz = fs::read_to_string(root.join(".github/workflows/sanitizers-and-fuzz.yml"))
        .expect("read sanitizers-and-fuzz.yml");
    let sandbox = fs::read_to_string(root.join(".github/workflows/linux-strict-sandbox.yml"))
        .expect("read linux-strict-sandbox.yml");

    for (name, body) in [
        ("ci.yml", &ci),
        ("release.yml", &release),
        ("sanitizers-and-fuzz.yml", &fuzz),
        ("linux-strict-sandbox.yml", &sandbox),
    ] {
        assert!(
            body.contains("permissions:"),
            "{name} must declare explicit least-privilege permissions"
        );
    }

    assert!(
        ci.contains("syntra_crypto.c")
            && ci.contains("-Werror")
            && ci.contains("-DSYNTRA_FORCE_SHA256_FALLBACK")
            && ci.contains("SYNTRA_REQUIRE_LIVE_BIN: '1'"),
        "ci.yml must enforce strict C checks (including syntra_crypto.c & SHA-256 fallback) and live VS Code LSP/DAP tests"
    );

    assert!(
        !release.contains("macos-13"),
        "release.yml must not reference retired macos-13 runner"
    );
    assert!(
        release.contains("verify-version")
            && release.contains("linux-arm64")
            && release.contains("syntra-sandbox-supervisor")
            && release.contains("COPYFILE_DISABLE=1")
            && release.contains("@vscode/vsce@")
            && release.contains("SYNTRA_REQUIRE_LIVE_BIN: '1'")
            && release.contains("actions/attest-build-provenance"),
        "release.yml missing required hardening gates"
    );

    assert!(
        fuzz.contains("fuzz_crypto")
            && fuzz.contains("libssl-dev")
            && fuzz.contains("libsqlite3-dev"),
        "sanitizers-and-fuzz.yml must fuzz syntra_crypto and install libssl-dev & libsqlite3-dev"
    );
}
