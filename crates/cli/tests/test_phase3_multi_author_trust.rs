use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn syn_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_syn"))
}

fn gen_key(path: &Path) -> (String, String) {
    let out = Command::new(syn_bin())
        .args(["keygen", "-o"])
        .arg(path)
        .output()
        .expect("syn keygen");
    assert!(out.status.success());
    let pub_hex = String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|l| {
            l.split("Public key (hex):")
                .nth(1)
                .map(|s| s.trim().to_string())
        })
        .expect("extract pub hex");
    let seed_hex = fs::read_to_string(path).unwrap().trim().to_string();
    (seed_hex, pub_hex)
}

#[allow(clippy::too_many_arguments)]
fn publish_signed(
    pkg_dir: &Path,
    name: &str,
    version: &str,
    deps_dsl: &str,
    src_main: &str,
    registry_dir: &Path,
    author_key: &Path,
    root_seed: &str,
    revoked: &[String],
    cache_dir: &Path,
    trust_file: &Path,
) {
    let _ = fs::remove_dir_all(pkg_dir);
    fs::create_dir_all(pkg_dir.join("src")).unwrap();
    fs::write(
        pkg_dir.join("Package.syn"),
        format!(
            "package Config {{\n    name = \"{name}\"\n    version = \"{version}\"\n    dependencies = [\n{deps_dsl}\n    ]\n}}\n"
        ),
    )
    .unwrap();
    fs::write(pkg_dir.join("src/main.syn"), src_main).unwrap();

    if !deps_dsl.trim().is_empty() {
        let inst = Command::new(syn_bin())
            .args(["install", "--registry"])
            .arg(registry_dir)
            .env("SYNTRA_PACKAGE_CACHE_DIR", cache_dir)
            .env("SYNTRA_TRUST_FILE", trust_file)
            .current_dir(pkg_dir)
            .output()
            .expect("pre-publish install");
        assert!(
            inst.status.success(),
            "pre-publish install for {name}@{version} failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&inst.stdout),
            String::from_utf8_lossy(&inst.stderr)
        );
    }

    let out = Command::new(syn_bin())
        .args(["publish", "--registry"])
        .arg(registry_dir)
        .args(["--sign-key"])
        .arg(author_key)
        .env("SYNTRA_PACKAGE_CACHE_DIR", cache_dir)
        .env("SYNTRA_TRUST_FILE", trust_file)
        .current_dir(pkg_dir)
        .output()
        .expect("publish");
    assert!(
        out.status.success(),
        "publish {name}@{version} failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    syntra_cli::registry::sign_local_registry_indexes(registry_dir, name, root_seed, revoked)
        .expect("sign TUF-lite index.json.sig");
}

#[test]
fn phase3_multi_author_tuf_lite_continuity_key_swap_rotation_revocation_and_strict_trust() {
    let root = std::env::temp_dir().join(format!(
        "syntra_phase3_trust_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = fs::remove_dir_all(&root);
    let registry_dir = root.join("registry");
    let cache_dir = root.join("cache");
    let user_trust = root.join("user_trust.toml");
    let staging = root.join("staging");
    let consumer = root.join("consumer");
    let strict_consumer = root.join("strict_consumer");
    fs::create_dir_all(&registry_dir).unwrap();
    fs::create_dir_all(&cache_dir).unwrap();
    fs::create_dir_all(&staging).unwrap();
    fs::create_dir_all(consumer.join("src")).unwrap();
    fs::create_dir_all(strict_consumer.join("src")).unwrap();

    // 4 distinct Ed25519 keys: Registry Root + 3 Independent Package Authors + 1 Attacker
    let root_key = root.join("root.key");
    let author_a_key = root.join("author_a.key");
    let author_b_key = root.join("author_b.key");
    let author_c_key = root.join("author_c.key");
    let attacker_key = root.join("attacker.key");

    let (root_seed, root_pub) = gen_key(&root_key);
    let (_seed_a, pub_a) = gen_key(&author_a_key);
    let (_seed_b, pub_b) = gen_key(&author_b_key);
    let (_seed_c, pub_c) = gen_key(&author_c_key);
    let (_seed_atk, pub_atk) = gen_key(&attacker_key);

    // Trust ONLY the single registry root key in user_trust.toml for publishing deps
    let add_root = Command::new(syn_bin())
        .args(["trust", "add", "--registry"])
        .arg(&registry_dir)
        .arg(&root_pub)
        .env("SYNTRA_TRUST_FILE", &user_trust)
        .output()
        .expect("trust add --registry");
    assert!(
        add_root.status.success(),
        "trust add --registry failed: {}",
        String::from_utf8_lossy(&add_root.stderr)
    );

    // Publish 3 packages from 3 different authors, all attested by Registry Root's index.json.sig
    publish_signed(
        &staging.join("shared_1_0_0"),
        "shared",
        "1.0.0",
        "",
        "public func baseVal(): int { return 10; }\n",
        &registry_dir,
        &author_c_key,
        &root_seed,
        &[],
        &cache_dir,
        &user_trust,
    );
    publish_signed(
        &staging.join("alpha_1_0_0"),
        "@team_a/alpha",
        "1.0.0",
        "        Dependency.version(\"shared\", \"^1.0.0\")",
        "import \"shared\";\npublic func alphaVal(): int { return baseVal() + 1; }\n",
        &registry_dir,
        &author_a_key,
        &root_seed,
        &[],
        &cache_dir,
        &user_trust,
    );
    publish_signed(
        &staging.join("beta_1_0_0"),
        "@team_b/beta",
        "1.0.0",
        "        Dependency.version(\"shared\", \"^1.0.0\")",
        "import \"shared\";\npublic func betaVal(): int { return baseVal() + 2; }\n",
        &registry_dir,
        &author_b_key,
        &root_seed,
        &[],
        &cache_dir,
        &user_trust,
    );

    // 1. Consumer trusts ONLY the single registry root key in `.syntra/trust.toml` (no --expected-signer!)
    fs::write(
        consumer.join("Package.syn"),
        r#"package Config {
    name = "multi_author_app"
    version = "0.1.0"
    dependencies = [
        Dependency.version("@team_a/alpha", "^1.0.0"),
        Dependency.version("@team_b/beta", "^1.0.0")
    ]
}
"#,
    )
    .unwrap();
    fs::write(
        consumer.join("src/main.syn"),
        r#"import "@team_a/alpha" as a;
import "@team_b/beta" as b;
func main(): int {
    println("res=" + (a.alphaVal() + b.betaVal()));
    return 0;
}
"#,
    )
    .unwrap();

    let empty_user_trust = root.join("empty_user_trust.toml");
    let proj_root = Command::new(syn_bin())
        .args(["trust", "add", "--project", "--registry"])
        .arg(&registry_dir)
        .arg(&root_pub)
        .env("SYNTRA_TRUST_FILE", &empty_user_trust)
        .current_dir(&consumer)
        .output()
        .expect("trust add --project --registry");
    assert!(proj_root.status.success());

    let inst = Command::new(syn_bin())
        .args(["install", "--registry"])
        .arg(&registry_dir)
        .env("SYNTRA_PACKAGE_CACHE_DIR", &cache_dir)
        .env("SYNTRA_TRUST_FILE", &empty_user_trust)
        .current_dir(&consumer)
        .output()
        .expect("multi-author install");
    assert!(
        inst.status.success(),
        "multi-author install via TUF-lite root attestation failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&inst.stdout),
        String::from_utf8_lossy(&inst.stderr)
    );

    // Verify all 3 distinct author keys were pinned in Package.lock v2!
    let lock_v2 = fs::read_to_string(consumer.join("Package.lock")).unwrap();
    assert!(
        lock_v2.contains(&pub_a) && lock_v2.contains(&pub_b) && lock_v2.contains(&pub_c),
        "Package.lock must pin all 3 distinct author keys:\n{lock_v2}"
    );
    let verify_ok = Command::new(syn_bin())
        .args(["trust", "verify"])
        .env("SYNTRA_TRUST_FILE", &empty_user_trust)
        .current_dir(&consumer)
        .output()
        .unwrap();
    assert!(verify_ok.status.success());

    let run_ok = Command::new(syn_bin())
        .arg("run")
        .current_dir(&consumer)
        .output()
        .unwrap();
    assert!(run_ok.status.success() && String::from_utf8_lossy(&run_ok.stdout).contains("res=23"));

    // 2. ATTACK: Attacker compromises registry and publishes `shared@1.1.0` signed with `attacker_key`
    //    AND even re-signs `index.json.sig` with `root_seed` -> Lockfile continuity pin MUST REJECT!
    publish_signed(
        &staging.join("shared_1_1_0_evil"),
        "shared",
        "1.1.0",
        "",
        "public func baseVal(): int { return 666; }\n",
        &registry_dir,
        &attacker_key,
        &root_seed,
        &[],
        &cache_dir,
        &user_trust,
    );
    let swap_attempt = Command::new(syn_bin())
        .args(["update", "shared", "--registry"])
        .arg(&registry_dir)
        .env("SYNTRA_PACKAGE_CACHE_DIR", &cache_dir)
        .env("SYNTRA_TRUST_FILE", &empty_user_trust)
        .current_dir(&consumer)
        .output()
        .expect("update with key swap");
    assert!(
        !swap_attempt.status.success(),
        "key swap MUST be rejected by Package.lock continuity pin"
    );
    assert!(
        String::from_utf8_lossy(&swap_attempt.stderr).contains("Signer continuity violation"),
        "expected Signer continuity violation, got:\n{}",
        String::from_utf8_lossy(&swap_attempt.stderr)
    );

    // 3. Authorized rotation via `syn trust rotate shared <new_key> --project` allows rollover cleanly!
    let rot = Command::new(syn_bin())
        .args(["trust", "rotate", "shared", &pub_atk, "--project"])
        .env("SYNTRA_TRUST_FILE", &empty_user_trust)
        .current_dir(&consumer)
        .output()
        .unwrap();
    assert!(rot.status.success());
    let upd_after_rot = Command::new(syn_bin())
        .args(["update", "shared", "--registry"])
        .arg(&registry_dir)
        .env("SYNTRA_PACKAGE_CACHE_DIR", &cache_dir)
        .env("SYNTRA_TRUST_FILE", &empty_user_trust)
        .current_dir(&consumer)
        .output()
        .unwrap();
    assert!(
        upd_after_rot.status.success(),
        "update after explicit trust rotate should succeed:\n{}",
        String::from_utf8_lossy(&upd_after_rot.stderr)
    );

    // 4. Revocation ALWAYS overrides trust (both registry-level revoked_signers & local `syn trust revoke`)
    let rev = Command::new(syn_bin())
        .args(["trust", "revoke", &pub_b, "--project"])
        .env("SYNTRA_TRUST_FILE", &empty_user_trust)
        .current_dir(&consumer)
        .output()
        .unwrap();
    assert!(rev.status.success());
    let verify_revoked = Command::new(syn_bin())
        .args(["trust", "verify"])
        .env("SYNTRA_TRUST_FILE", &empty_user_trust)
        .current_dir(&consumer)
        .output()
        .unwrap();
    assert!(
        !verify_revoked.status.success()
            && String::from_utf8_lossy(&verify_revoked.stderr).contains("REVOKED"),
        "revoked signer must fail `syn trust verify`, got:\n{}",
        String::from_utf8_lossy(&verify_revoked.stderr)
    );

    // 5. `--strict-trust` rejects unpinned first-install even when registry root signed index.json.sig,
    //    and succeeds once scope/package keys are explicitly pinned in `.syntra/trust.toml`.
    fs::write(
        strict_consumer.join("Package.syn"),
        "package Config {\n    name = \"strict_app\"\n    version = \"0.1.0\"\n    dependencies = [\n        Dependency.version(\"@team_a/alpha\", \"^1.0.0\")\n    ]\n}\n",
    )
    .unwrap();
    fs::write(
        strict_consumer.join("src/main.syn"),
        "import \"@team_a/alpha\";\nfunc main(): void {}\n",
    )
    .unwrap();
    assert!(Command::new(syn_bin())
        .args(["trust", "add", "--project", "--registry"])
        .arg(&registry_dir)
        .arg(&root_pub)
        .env("SYNTRA_TRUST_FILE", &empty_user_trust)
        .current_dir(&strict_consumer)
        .output()
        .unwrap()
        .status
        .success());

    let strict_fail = Command::new(syn_bin())
        .args(["install", "--strict-trust", "--registry"])
        .arg(&registry_dir)
        .env("SYNTRA_PACKAGE_CACHE_DIR", &cache_dir)
        .env("SYNTRA_TRUST_FILE", &empty_user_trust)
        .current_dir(&strict_consumer)
        .output()
        .unwrap();
    assert!(
        !strict_fail.status.success()
            && String::from_utf8_lossy(&strict_fail.stderr).contains("Strict trust mode"),
        "strict-trust must reject unpinned first install:\n{}",
        String::from_utf8_lossy(&strict_fail.stderr)
    );

    // Pin `@team_a` scope + `shared` package explicitly -> strict-trust now succeeds!
    assert!(Command::new(syn_bin())
        .args(["trust", "add", "@team_a", &pub_a, "--project"])
        .env("SYNTRA_TRUST_FILE", &empty_user_trust)
        .current_dir(&strict_consumer)
        .output()
        .unwrap()
        .status
        .success());
    assert!(Command::new(syn_bin())
        .args(["trust", "add", "shared", &pub_atk, "--project"])
        .env("SYNTRA_TRUST_FILE", &empty_user_trust)
        .current_dir(&strict_consumer)
        .output()
        .unwrap()
        .status
        .success());

    let strict_ok = Command::new(syn_bin())
        .args(["install", "--strict-trust", "--registry"])
        .arg(&registry_dir)
        .env("SYNTRA_PACKAGE_CACHE_DIR", &cache_dir)
        .env("SYNTRA_TRUST_FILE", &empty_user_trust)
        .current_dir(&strict_consumer)
        .output()
        .unwrap();
    assert!(
        strict_ok.status.success(),
        "strict-trust install should succeed once pinned:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&strict_ok.stdout),
        String::from_utf8_lossy(&strict_ok.stderr)
    );

    let _ = syntra_cli::package::make_tree_writable(&root);
    let _ = fs::remove_dir_all(&root);
}
