use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn syn_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_syn"))
}

fn temp_test_dir(label: &str) -> PathBuf {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "syntra_sprint5_{label}_{}_{unique}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

#[test]
fn build_debug_map_emits_valid_source_span_sidecar() {
    let dir = temp_test_dir("debug_map");
    let src_path = dir.join("app.syn");
    let bin_path = dir.join(format!("app_bin{}", std::env::consts::EXE_SUFFIX));

    fs::write(
        &src_path,
        r#"
func add(int a, int b): int {
    int sum = a + b;
    return sum;
}

func main(): int {
    int x = add(20, 22);
    return x;
}
"#,
    )
    .expect("write app.syn");

    let build_out = Command::new(syn_bin())
        .arg("build")
        .arg(&src_path)
        .arg("-o")
        .arg(&bin_path)
        .arg("--debug-map")
        .current_dir(&dir)
        .output()
        .expect("run syn build --debug-map");
    assert!(
        build_out.status.success(),
        "syn build --debug-map failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build_out.stdout),
        String::from_utf8_lossy(&build_out.stderr)
    );

    let map_path = PathBuf::from(format!("{}.syndbg.json", bin_path.display()));
    assert!(map_path.is_file(), "expected .syndbg.json sidecar file");

    let map_json = fs::read_to_string(&map_path).expect("read .syndbg.json");
    assert!(map_json.contains("\"format_version\":1"));
    assert!(map_json.contains("\"build_manifest_id\":\""));
    assert!(map_json.contains("\"target_triple\":\""));
    assert!(map_json.contains("\"symbol\":\"main\""));
    assert!(map_json.contains("\"symbol\":\"syn_fn_add\""));
    assert!(map_json.contains("\"lines\":[{"));

    let run_out = Command::new(&bin_path)
        .output()
        .expect("execute compiled app_bin");
    assert_eq!(run_out.status.code(), Some(42));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn signed_registry_publish_install_verify_and_tamper_rejection() {
    let root = temp_test_dir("signed_registry");
    let registry_dir = root.join("registry");
    let pkg_dir = root.join("mathlib_pkg");
    let consumer_dir = root.join("consumer_app");
    fs::create_dir_all(pkg_dir.join("src")).expect("create mathlib_pkg/src");
    fs::create_dir_all(consumer_dir.join("src")).expect("create consumer_app/src");

    // Deterministic Ed25519 test keys (never production secrets)
    let seed_hex = "11".repeat(32);
    let keypair = syntra_provenance::ed25519::Ed25519KeyPair::from_seed_hex(&seed_hex)
        .expect("valid test Ed25519 seed");
    let pub_hex = keypair.public_key_hex();
    let wrong_pub_hex = "22".repeat(32);

    let key_path = root.join("publisher.key");
    fs::write(&key_path, &seed_hex).expect("write test signing key");

    fs::write(
        pkg_dir.join("Package.syn"),
        r#"
package Config {
    name = "mathlib"
    version = "1.0.0"
    dependencies = [
    ]
}
"#,
    )
    .expect("write mathlib Package.syn");

    fs::write(
        pkg_dir.join("src/main.syn"),
        r#"
public func triple(int x): int {
    return x * 3;
}
"#,
    )
    .expect("write main.syn");

    // 1. Publish signed release to static registry directory
    let pub_out = Command::new(syn_bin())
        .arg("publish")
        .arg("--registry")
        .arg(&registry_dir)
        .arg("--sign-key")
        .arg(&key_path)
        .current_dir(&pkg_dir)
        .output()
        .expect("run syn publish");
    assert!(
        pub_out.status.success(),
        "syn publish failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&pub_out.stdout),
        String::from_utf8_lossy(&pub_out.stderr)
    );

    let release_dir = registry_dir.join("mathlib").join("1.0.0");
    let archive_path = release_dir.join("mathlib-1.0.0.synpkg");
    let sig_path = release_dir.join("mathlib-1.0.0.synpkg.sig.json");
    assert!(archive_path.is_file(), "published .synpkg must exist");
    assert!(sig_path.is_file(), "published .sig.json must exist");

    // 2. Prepare consumer app depending on mathlib 1.0.0
    fs::write(
        consumer_dir.join("Package.syn"),
        r#"
package Config {
    name = "consumer_app"
    version = "0.1.0"
    dependencies = [
        Dependency.version("mathlib", "1.0.0"),
    ]
}
"#,
    )
    .expect("write consumer Package.syn");

    let app_test = consumer_dir.join("src/consumer_test.syn");
    fs::write(
        &app_test,
        r#"
import mathlib;

func main(): int {
    if (triple(14) == 42) {
        return 0;
    }
    return 1;
}
"#,
    )
    .expect("write consumer_test.syn");

    // 3. Reject untrusted signer before extracting
    let cache_dir = root.join("cache");
    let empty_cache_dir = root.join("empty_cache");
    let wrong_signer_out = Command::new(syn_bin())
        .arg("install")
        .arg("--registry")
        .arg(&registry_dir)
        .arg("--expected-signer")
        .arg(&wrong_pub_hex)
        .env("SYNTRA_PACKAGE_CACHE_DIR", &cache_dir)
        .current_dir(&consumer_dir)
        .output()
        .expect("run syn install with wrong signer");
    assert!(
        !wrong_signer_out.status.success(),
        "syn install must fail closed when signer key mismatches"
    );

    // 4. Install with valid expected signer
    let ok_install = Command::new(syn_bin())
        .arg("install")
        .arg("--registry")
        .arg(&registry_dir)
        .arg("--expected-signer")
        .arg(&pub_hex)
        .env("SYNTRA_PACKAGE_CACHE_DIR", &cache_dir)
        .current_dir(&consumer_dir)
        .output()
        .expect("run syn install with valid signer");
    let install_stdout = String::from_utf8_lossy(&ok_install.stdout);
    assert!(
        ok_install.status.success(),
        "syn install failed:\nstdout:\n{}\nstderr:\n{}",
        install_stdout,
        String::from_utf8_lossy(&ok_install.stderr)
    );
    assert!(
        install_stdout.contains("Installing 1 dependency")
            && install_stdout.contains("[1/1]")
            && install_stdout.contains("verified & installed")
            && install_stdout.contains("Generated Package.lock"),
        "syn install should emit step-by-step progress output, got:\n{install_stdout}"
    );
    assert!(consumer_dir.join("Package.lock").is_file());

    // 5. Execute consumer tests in both interpreter and native modes
    for extra in [&[][..], &["--native"][..]] {
        let mut cmd = Command::new(syn_bin());
        cmd.arg("test");
        for flag in extra {
            cmd.arg(flag);
        }
        cmd.arg(&app_test).current_dir(&consumer_dir);
        let res = cmd.output().expect("run consumer syn test");
        assert!(
            res.status.success(),
            "consumer syn test ({extra:?}) failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&res.stdout),
            String::from_utf8_lossy(&res.stderr)
        );
    }

    // 6. Tamper with archive bytes -> verify install fails closed before extract
    let orig_archive = fs::read(&archive_path).expect("read original archive");
    let mut corrupted = orig_archive.clone();
    corrupted.push(0xAA);
    fs::write(&archive_path, &corrupted).expect("corrupt archive");
    let tamper_arch_out = Command::new(syn_bin())
        .arg("install")
        .arg("--registry")
        .arg(&registry_dir)
        .arg("--expected-signer")
        .arg(&pub_hex)
        .env("SYNTRA_PACKAGE_CACHE_DIR", &empty_cache_dir)
        .current_dir(&consumer_dir)
        .output()
        .expect("run syn install on corrupted archive");
    assert!(
        !tamper_arch_out.status.success(),
        "syn install must reject archive with mismatched SHA-256"
    );
    fs::write(&archive_path, &orig_archive).expect("restore archive");

    // 7. Tamper with signature -> verify install fails closed
    let orig_sig = fs::read_to_string(&sig_path).expect("read original sig");
    let bad_sig = orig_sig.replace("\"0", "\"1").replace("\"a", "\"b");
    assert_ne!(orig_sig, bad_sig, "signature should be mutated");
    fs::write(&sig_path, &bad_sig).expect("write tampered sig");
    let tamper_sig_out = Command::new(syn_bin())
        .arg("install")
        .arg("--registry")
        .arg(&registry_dir)
        .arg("--expected-signer")
        .arg(&pub_hex)
        .env("SYNTRA_PACKAGE_CACHE_DIR", &empty_cache_dir)
        .current_dir(&consumer_dir)
        .output()
        .expect("run syn install on tampered signature");
    assert!(
        !tamper_sig_out.status.success(),
        "syn install must reject invalid Ed25519 signature"
    );

    let _ = fs::remove_dir_all(&root);
}
