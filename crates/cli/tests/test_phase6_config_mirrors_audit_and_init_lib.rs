use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use syntra_cli::registry::{spawn_registry_server_managed, RegistryServerConfig};

fn syn_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_syn"))
}

fn temp_test_dir(label: &str) -> PathBuf {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "syntra_phase6_{label}_{}_{unique}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

fn keygen(path: &Path) -> String {
    let out = Command::new(syn_bin())
        .args(["keygen", "--out"])
        .arg(path)
        .output()
        .expect("run syn keygen");
    assert!(
        out.status.success(),
        "syn keygen failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|l| l.split("Public key (hex):").nth(1))
        .map(str::trim)
        .expect("parse pubkey")
        .to_string()
}

#[test]
fn phase6_init_lib_global_config_corrupted_mirror_failover_and_security_audit() {
    let root = temp_test_dir("e2e");
    let lib_dir = root.join("demo_lib_src");
    let new_lib_dir = root.join("standalone_lib");
    let consumer_dir = root.join("consumer");
    let bad_store = root.join("bad_mirror_store");
    let good_store = root.join("good_mirror_store");
    let cache_dir = root.join("pkg_cache");
    let config_file = root.join("config.toml");
    let user_trust = root.join("trust.toml");
    let key_file = root.join("pub.key");

    fs::create_dir_all(&lib_dir).unwrap();
    let pub_hex = keygen(&key_file);

    // 1. `syn init --lib @acme/demo_lib` produces a publish-ready library whose tests pass out of the box!
    let init_out = Command::new(syn_bin())
        .args(["init", "--lib", "@acme/demo_lib"])
        .current_dir(&lib_dir)
        .output()
        .expect("syn init --lib");
    assert!(
        init_out.status.success(),
        "syn init --lib failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&init_out.stdout),
        String::from_utf8_lossy(&init_out.stderr)
    );
    assert!(lib_dir.join("Package.syn").is_file());
    assert!(lib_dir.join("src/main.syn").is_file());
    assert!(lib_dir.join("tests/test_demo_lib.syn").is_file());
    assert!(lib_dir.join(".github/workflows/ci.yml").is_file());

    // Run scaffolded library tests on BOTH interpreter and native Cranelift!
    for args in [&["test"][..], &["test", "--native"][..]] {
        let t_out = Command::new(syn_bin())
            .args(args)
            .current_dir(&lib_dir)
            .output()
            .expect("run syn test on scaffolded lib");
        assert!(
            t_out.status.success(),
            "scaffolded lib `syn {args:?}` failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&t_out.stdout),
            String::from_utf8_lossy(&t_out.stderr)
        );
    }

    // Also verify `syn new --lib` works cleanly in a new directory
    let new_out = Command::new(syn_bin())
        .args(["new", "--lib"])
        .arg(&new_lib_dir)
        .output()
        .expect("syn new --lib");
    assert!(
        new_out.status.success(),
        "syn new --lib failed: {}",
        String::from_utf8_lossy(&new_out.stderr)
    );
    let new_test = Command::new(syn_bin())
        .args(["test"])
        .current_dir(&new_lib_dir)
        .output()
        .expect("run syn test on new --lib");
    assert!(
        new_test.status.success(),
        "syn new --lib tests failed: {}",
        String::from_utf8_lossy(&new_test.stderr)
    );

    // 2. Start TWO HTTP registries: `bad_mirror` (primary) and `good_mirror` (fallback mirror)
    let admin_tok = "phase6_admin_token";
    let mut bad_server = spawn_registry_server_managed(RegistryServerConfig {
        storage_dir: bad_store.clone(),
        bind_addr: "127.0.0.1:0".to_string(),
        auth_token: Some(admin_tok.to_string()),
        ..Default::default()
    })
    .expect("spawn bad mirror");
    let bad_url = format!("http://{}", bad_server.addr);

    let mut good_server = spawn_registry_server_managed(RegistryServerConfig {
        storage_dir: good_store.clone(),
        bind_addr: "127.0.0.1:0".to_string(),
        auth_token: Some(admin_tok.to_string()),
        ..Default::default()
    })
    .expect("spawn good mirror");
    let good_url = format!("http://{}", good_server.addr);

    // Publish `@acme/demo_lib@1.0.0` to BOTH registries
    let mf_100 = fs::read_to_string(lib_dir.join("Package.syn"))
        .unwrap()
        .replace("0.1.0", "1.0.0");
    fs::write(lib_dir.join("Package.syn"), mf_100).unwrap();

    for url in [&bad_url, &good_url] {
        let p = Command::new(syn_bin())
            .args([
                "publish",
                "--registry",
                url,
                "--sign-key",
                key_file.to_str().unwrap(),
                "--token",
                admin_tok,
            ])
            .current_dir(&lib_dir)
            .output()
            .expect("publish 1.0.0");
        assert!(
            p.status.success(),
            "publish to {url} failed: {}",
            String::from_utf8_lossy(&p.stderr)
        );
    }

    // Tamper with the `.synpkg` archive on `bad_mirror` to simulate a compromised/corrupted mirror!
    let arch_name = syntra_cli::package::package_archive_file_name("@acme/demo_lib", "1.0.0");
    let bad_archive = bad_store.join("@acme/demo_lib/1.0.0").join(&arch_name);
    assert!(
        bad_archive.is_file(),
        "expected archive at {}",
        bad_archive.display()
    );
    fs::write(&bad_archive, b"CORRUPTED_TAMPERED_TARBALL_BYTES").unwrap();

    // 3. Configure global `~/.syntra/config.toml` (via SYNTRA_CONFIG_FILE) with bad primary + good mirror
    fs::write(
        &config_file,
        format!("[registry]\ndefault = \"{bad_url}\"\nmirrors = [\"{good_url}\"]\n"),
    )
    .unwrap();

    // Create consumer project that does NOT pass `--registry` at all!
    fs::create_dir_all(consumer_dir.join("src")).unwrap();
    fs::write(
        consumer_dir.join("Package.syn"),
        r#"package Config {
    name = "phase6_consumer"
    version = "0.1.0"
    dependencies = [
        Dependency.version("@acme/demo_lib", "^1.0.0")
    ]
}
"#,
    )
    .unwrap();
    fs::write(
        consumer_dir.join("src/main.syn"),
        r#"import "@acme/demo_lib";

func main(): int {
    Greeter g = new Greeter("app");
    if (g.greet("Mirror") == "app: Hello, Mirror!") {
        return 0;
    }
    return 1;
}
"#,
    )
    .unwrap();

    // Trust publisher scope `@acme`
    let trust_add = Command::new(syn_bin())
        .args(["trust", "add", "@acme", &pub_hex])
        .env("SYNTRA_TRUST_FILE", &user_trust)
        .current_dir(&consumer_dir)
        .output()
        .expect("trust add @acme");
    assert!(trust_add.status.success());

    // Run `syn install` WITHOUT `--registry`! Must reject tampered primary and failover to good mirror!
    let inst_out = Command::new(syn_bin())
        .args(["install"])
        .env("SYNTRA_CONFIG_FILE", &config_file)
        .env("SYNTRA_TRUST_FILE", &user_trust)
        .env("SYNTRA_PACKAGE_CACHE_DIR", &cache_dir)
        .current_dir(&consumer_dir)
        .output()
        .expect("syn install with mirror failover");
    assert!(
        inst_out.status.success(),
        "mirror failover install failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&inst_out.stdout),
        String::from_utf8_lossy(&inst_out.stderr)
    );
    let inst_stderr = String::from_utf8_lossy(&inst_out.stderr);
    assert!(
        inst_stderr.contains("failing over to next mirror"),
        "expected mirror failover warning on tampered primary, got:\n{inst_stderr}"
    );

    // Run consumer app -> confirms verified mirror payload executes cleanly!
    let run_out = Command::new(syn_bin())
        .args(["run"])
        .current_dir(&consumer_dir)
        .output()
        .expect("syn run consumer");
    assert!(
        run_out.status.success(),
        "consumer run failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&run_out.stdout),
        String::from_utf8_lossy(&run_out.stderr)
    );

    // 4. Attach a `high` security advisory on `@acme/demo_lib <1.0.1` on `good_server`
    let adv_out = Command::new(syn_bin())
        .args([
            "registry",
            "advisory",
            "add",
            "@acme/demo_lib",
            "--id",
            "SYN-2026-0042",
            "--severity",
            "high",
            "--affected",
            "<1.0.1",
            "--title",
            "Greeting buffer boundary check missing",
            "--url",
            "https://security.syntralang.org/advisories/SYN-2026-0042",
            "--registry",
            &good_url,
            "--token",
            admin_tok,
        ])
        .output()
        .expect("add security advisory");
    assert!(
        adv_out.status.success(),
        "advisory add failed: {}",
        String::from_utf8_lossy(&adv_out.stderr)
    );

    // `syn audit --fail-on high` MUST FAIL (exit != 0) reporting SYN-2026-0042!
    let audit_fail = Command::new(syn_bin())
        .args(["audit", "--registry", &good_url, "--fail-on", "high"])
        .env("SYNTRA_TRUST_FILE", &user_trust)
        .current_dir(&consumer_dir)
        .output()
        .expect("syn audit high");
    assert!(
        !audit_fail.status.success(),
        "syn audit --fail-on high must fail on vulnerable 1.0.0"
    );
    let audit_err = String::from_utf8_lossy(&audit_fail.stderr);
    assert!(
        audit_err.contains("SYN-2026-0042") && audit_err.contains("[HIGH]"),
        "expected SYN-2026-0042 in audit output, got:\n{audit_err}"
    );

    // `syn audit --fail-on critical` passes threshold while printing notice
    let audit_crit = Command::new(syn_bin())
        .args(["audit", "--registry", &good_url, "--fail-on", "critical"])
        .env("SYNTRA_TRUST_FILE", &user_trust)
        .current_dir(&consumer_dir)
        .output()
        .expect("syn audit critical");
    assert!(
        audit_crit.status.success(),
        "syn audit --fail-on critical should pass when only high advisory exists:\n{}",
        String::from_utf8_lossy(&audit_crit.stderr)
    );

    // 5. Publish patched `@acme/demo_lib@1.0.1` to `good_server`, set `registry = "<good_url>"`
    //    directly in consumer's `Package.syn`, run `syn update` and `syn audit` WITHOUT `--registry` or config.toml!
    let mf_101 = fs::read_to_string(lib_dir.join("Package.syn"))
        .unwrap()
        .replace("1.0.0", "1.0.1");
    fs::write(lib_dir.join("Package.syn"), mf_101).unwrap();

    let pub_101 = Command::new(syn_bin())
        .args([
            "publish",
            "--registry",
            &good_url,
            "--sign-key",
            key_file.to_str().unwrap(),
            "--token",
            admin_tok,
        ])
        .current_dir(&lib_dir)
        .output()
        .expect("publish 1.0.1");
    assert!(pub_101.status.success());

    // Write `registry = "<good_url>"` directly into consumer's `Package.syn`
    fs::write(
        consumer_dir.join("Package.syn"),
        format!(
            "package Config {{\n    name = \"phase6_consumer\"\n    version = \"0.1.0\"\n    registry = \"{good_url}\"\n    dependencies = [\n        Dependency.version(\"@acme/demo_lib\", \"^1.0.0\")\n    ]\n}}\n"
        ),
    )
    .unwrap();

    let missing_cfg = root.join("nonexistent_config.toml");
    let upd_out = Command::new(syn_bin())
        .args(["update", "@acme/demo_lib"])
        .env("SYNTRA_CONFIG_FILE", &missing_cfg)
        .env("SYNTRA_TRUST_FILE", &user_trust)
        .env("SYNTRA_PACKAGE_CACHE_DIR", &cache_dir)
        .current_dir(&consumer_dir)
        .output()
        .expect("syn update via manifest registry");
    assert!(
        upd_out.status.success(),
        "syn update failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&upd_out.stdout),
        String::from_utf8_lossy(&upd_out.stderr)
    );
    let lock_after = fs::read_to_string(consumer_dir.join("Package.lock")).unwrap();
    assert!(
        lock_after.contains("version = \"1.0.1\""),
        "expected Package.lock updated to 1.0.1, got:\n{lock_after}"
    );

    // Now `syn audit --fail-on high` (using Package.syn `registry` field!) MUST PASS cleanly!
    let audit_pass = Command::new(syn_bin())
        .args(["audit", "--fail-on", "high"])
        .env("SYNTRA_CONFIG_FILE", &missing_cfg)
        .env("SYNTRA_TRUST_FILE", &user_trust)
        .current_dir(&consumer_dir)
        .output()
        .expect("syn audit after update");
    assert!(
        audit_pass.status.success(),
        "syn audit should pass after updating to 1.0.1:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&audit_pass.stdout),
        String::from_utf8_lossy(&audit_pass.stderr)
    );

    bad_server.shutdown();
    good_server.shutdown();
    let _ = fs::remove_dir_all(&root);
}
