use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn syn_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_syn"))
}

#[allow(clippy::too_many_arguments)]
fn publish_pkg(
    pkg_dir: &Path,
    name: &str,
    version: &str,
    deps_dsl: &str,
    src_main: &str,
    registry_dir: &Path,
    key_file: &Path,
    cache_dir: &Path,
    pub_hex: &str,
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
            .args(["--expected-signer", pub_hex])
            .env("SYNTRA_PACKAGE_CACHE_DIR", cache_dir)
            .current_dir(pkg_dir)
            .output()
            .expect("install deps before publish");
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
        .arg(key_file)
        .env("SYNTRA_PACKAGE_CACHE_DIR", cache_dir)
        .current_dir(pkg_dir)
        .output()
        .expect("run syn publish");
    assert!(
        out.status.success(),
        "publish {name}@{version} failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn phase2_scoped_diamond_solver_lockfile_v2_offline_cache_update_and_three_way_parity() {
    let root = std::env::temp_dir().join(format!(
        "syntra_phase2_solver_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = fs::remove_dir_all(&root);
    let registry_dir = root.join("registry");
    let cache_dir = root.join("global_cache");
    let staging = root.join("staging");
    let app_dir = root.join("consumer_app");
    fs::create_dir_all(&registry_dir).unwrap();
    fs::create_dir_all(&cache_dir).unwrap();
    fs::create_dir_all(&staging).unwrap();
    fs::create_dir_all(app_dir.join("src")).unwrap();

    // Generate Ed25519 keypair
    let key_file = root.join("author.key");
    let kg = Command::new(syn_bin())
        .args(["keygen", "-o"])
        .arg(&key_file)
        .output()
        .expect("keygen");
    assert!(kg.status.success());
    let pub_hex = String::from_utf8_lossy(&kg.stdout)
        .lines()
        .find_map(|l| {
            l.split("Public key (hex):")
                .nth(1)
                .map(|s| s.trim().to_string())
        })
        .expect("extract pub_hex");

    // 1. Verify `syn publish` blocks unvendored local `Dependency.path(...)`
    let bad_path_pkg = staging.join("bad_path_pkg");
    let local_dep = bad_path_pkg.join("local_dep");
    fs::create_dir_all(bad_path_pkg.join("src")).unwrap();
    fs::create_dir_all(local_dep.join("src")).unwrap();
    fs::write(
        local_dep.join("Package.syn"),
        "package Config {\n    name = \"local_dep\"\n    version = \"0.1.0\"\n    dependencies = []\n}\n",
    )
    .unwrap();
    fs::write(
        local_dep.join("src/main.syn"),
        "public func x(): int { return 1; }\n",
    )
    .unwrap();
    fs::write(
        bad_path_pkg.join("Package.syn"),
        "package Config {\n    name = \"bad_path_pkg\"\n    version = \"1.0.0\"\n    dependencies = [\n        Dependency.path(\"local_dep\", \"local_dep\")\n    ]\n}\n",
    )
    .unwrap();
    fs::write(
        bad_path_pkg.join("src/main.syn"),
        "import \"local_dep\";\npublic func y(): int { return local_dep.x(); }\n",
    )
    .unwrap();
    let lock_bad = Command::new(syn_bin())
        .arg("lock")
        .current_dir(&bad_path_pkg)
        .output()
        .unwrap();
    assert!(lock_bad.status.success());
    let pub_bad = Command::new(syn_bin())
        .args(["publish", "--registry"])
        .arg(&registry_dir)
        .args(["--sign-key"])
        .arg(&key_file)
        .current_dir(&bad_path_pkg)
        .output()
        .unwrap();
    assert!(!pub_bad.status.success());
    assert!(
        String::from_utf8_lossy(&pub_bad.stderr).contains("unvendored local path dependency"),
        "expected unvendored path rejection, got:\n{}",
        String::from_utf8_lossy(&pub_bad.stderr)
    );

    // 2. Publish `shared` 1.0.0, 1.2.0, 1.2.4, and 2.0.0
    for (ver, code) in [
        ("1.0.0", 100),
        ("1.2.0", 120),
        ("1.2.4", 124),
        ("2.0.0", 200),
    ] {
        publish_pkg(
            &staging.join(format!("shared_{ver}")),
            "shared",
            ver,
            "",
            &format!(
                "public class SharedCore {{\n    public static func code(): int {{ return {code}; }}\n}}\n"
            ),
            &registry_dir,
            &key_file,
            &cache_dir,
            &pub_hex,
        );
    }

    // 3. Publish scoped `@org/alpha` 1.0.0 (needs shared ^1.0.0) and 1.1.0 (needs shared ^2.0.0)
    publish_pkg(
        &staging.join("alpha_1_0_0"),
        "@org/alpha",
        "1.0.0",
        "        Dependency.version(\"shared\", \"^1.0.0\")",
        "import \"shared\";\npublic class Client {\n    public func value(): int { return SharedCore.code() + 1; }\n}\n",
        &registry_dir,
        &key_file,
        &cache_dir,
        &pub_hex,
    );
    publish_pkg(
        &staging.join("alpha_1_1_0"),
        "@org/alpha",
        "1.1.0",
        "        Dependency.version(\"shared\", \"^2.0.0\")",
        "import \"shared\";\npublic class Client {\n    public func value(): int { return SharedCore.code() + 10; }\n}\n",
        &registry_dir,
        &key_file,
        &cache_dir,
        &pub_hex,
    );

    // 4. Publish scoped `@org/beta` 1.0.0 (needs shared ^1.2.0) -> forces backtracking @org/alpha to 1.0.0!
    publish_pkg(
        &staging.join("beta_1_0_0"),
        "@org/beta",
        "1.0.0",
        "        Dependency.version(\"shared\", \"^1.2.0\")",
        "import \"shared\";\npublic class Client {\n    public func value(): int { return SharedCore.code() + 2; }\n}\n",
        &registry_dir,
        &key_file,
        &cache_dir,
        &pub_hex,
    );

    // 5. Consumer app depends on @org/alpha ^1.0.0 + @org/beta ^1.0.0
    fs::write(
        app_dir.join("Package.syn"),
        r#"package Config {
    name = "diamond_app"
    version = "0.1.0"
    dependencies = [
        Dependency.version("@org/alpha", "^1.0.0"),
        Dependency.version("@org/beta", "^1.0.0")
    ]
}
"#,
    )
    .unwrap();
    fs::write(
        app_dir.join("src/main.syn"),
        r#"import "@org/alpha" as a;
import "@org/beta" as b;

func main(): int {
    a.Client ca = new a.Client();
    b.Client cb = new b.Client();
    println("sum=" + (ca.value() + cb.value()));
    return 0;
}
"#,
    )
    .unwrap();

    // Install -> solver resolves @org/alpha@1.0.0, @org/beta@1.0.0, shared@1.2.4!
    let inst = Command::new(syn_bin())
        .args(["install", "--registry"])
        .arg(&registry_dir)
        .args(["--expected-signer", &pub_hex])
        .env("SYNTRA_PACKAGE_CACHE_DIR", &cache_dir)
        .current_dir(&app_dir)
        .output()
        .expect("syn install diamond");
    assert!(
        inst.status.success(),
        "diamond install failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&inst.stdout),
        String::from_utf8_lossy(&inst.stderr)
    );

    let lock_v2 = fs::read_to_string(app_dir.join("Package.lock")).unwrap();
    assert!(
        lock_v2.contains("version = 2")
            && lock_v2.contains("name = \"@org/alpha\"")
            && lock_v2.contains("name = \"@org/beta\"")
            && lock_v2.contains("name = \"shared\"")
            && lock_v2.contains("version = \"1.2.4\"")
            && lock_v2.contains(&format!("signer = \"{pub_hex}\""))
            && lock_v2.contains("dependencies = [\"shared@1.2.4\"]"),
        "Package.lock v2 missing expected transitive diamond entries:\n{lock_v2}"
    );

    // Verify `syn tree` renders direct + transitive + deduplicated `(*)` diamond
    let tree_out = Command::new(syn_bin())
        .arg("tree")
        .current_dir(&app_dir)
        .output()
        .expect("syn tree");
    assert!(tree_out.status.success());
    let tree_str = String::from_utf8_lossy(&tree_out.stdout);
    assert!(
        tree_str.contains("@org/alpha v1.0.0")
            && tree_str.contains("@org/beta v1.0.0")
            && tree_str.contains("shared v1.2.4")
            && tree_str.contains("(*)"),
        "unexpected syn tree output:\n{tree_str}"
    );

    // 6. Execute consumer across ALL 3 backends (Interpreter, Cranelift, LLVM --release):
    //    (124 + 1) + (124 + 2) = 251
    let run_interp = Command::new(syn_bin())
        .arg("run")
        .current_dir(&app_dir)
        .output()
        .unwrap();
    assert!(
        run_interp.status.success()
            && String::from_utf8_lossy(&run_interp.stdout).contains("sum=251"),
        "interpreter failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&run_interp.stdout),
        String::from_utf8_lossy(&run_interp.stderr)
    );

    let bin_cl = app_dir.join(format!("app_cl{}", std::env::consts::EXE_SUFFIX));
    let build_cl = Command::new(syn_bin())
        .args(["build", "-o"])
        .arg(&bin_cl)
        .current_dir(&app_dir)
        .output()
        .unwrap();
    assert!(
        build_cl.status.success(),
        "cranelift build failed:\n{}",
        String::from_utf8_lossy(&build_cl.stderr)
    );
    let out_cl = Command::new(&bin_cl).output().unwrap();
    assert!(out_cl.status.success() && String::from_utf8_lossy(&out_cl.stdout).trim() == "sum=251");

    let bin_llvm = app_dir.join(format!("app_llvm{}", std::env::consts::EXE_SUFFIX));
    let build_llvm = Command::new(syn_bin())
        .args(["build", "--release", "-o"])
        .arg(&bin_llvm)
        .current_dir(&app_dir)
        .output()
        .unwrap();
    assert!(
        build_llvm.status.success(),
        "llvm build failed:\n{}",
        String::from_utf8_lossy(&build_llvm.stderr)
    );
    let out_llvm = Command::new(&bin_llvm).output().unwrap();
    assert!(
        out_llvm.status.success() && String::from_utf8_lossy(&out_llvm.stdout).trim() == "sum=251"
    );

    // 7. Wipe local `.syntra/packages` and run `syn install --locked --offline` with NO registry!
    let local_pkgs = app_dir.join(".syntra/packages");
    syntra_cli::package::make_tree_writable(&local_pkgs).unwrap();
    fs::remove_dir_all(&local_pkgs).unwrap();
    let offline_inst = Command::new(syn_bin())
        .args(["install", "--locked", "--offline"])
        .env("SYNTRA_PACKAGE_CACHE_DIR", &cache_dir)
        .current_dir(&app_dir)
        .output()
        .expect("syn install --locked --offline");
    assert!(
        offline_inst.status.success(),
        "--locked --offline failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&offline_inst.stdout),
        String::from_utf8_lossy(&offline_inst.stderr)
    );
    let run_after_offline = Command::new(syn_bin())
        .arg("run")
        .current_dir(&app_dir)
        .output()
        .unwrap();
    assert!(
        run_after_offline.status.success()
            && String::from_utf8_lossy(&run_after_offline.stdout).contains("sum=251")
    );

    // 8. Publish `shared@1.2.9` and run `syn update shared` -> upgrades shared to 1.2.9!
    publish_pkg(
        &staging.join("shared_1.2.9"),
        "shared",
        "1.2.9",
        "",
        "public class SharedCore {\n    public static func code(): int { return 129; }\n}\n",
        &registry_dir,
        &key_file,
        &cache_dir,
        &pub_hex,
    );
    let upd = Command::new(syn_bin())
        .args(["update", "shared", "--registry"])
        .arg(&registry_dir)
        .args(["--expected-signer", &pub_hex])
        .env("SYNTRA_PACKAGE_CACHE_DIR", &cache_dir)
        .current_dir(&app_dir)
        .output()
        .expect("syn update shared");
    assert!(
        upd.status.success(),
        "syn update shared failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&upd.stdout),
        String::from_utf8_lossy(&upd.stderr)
    );
    let lock_after_upd = fs::read_to_string(app_dir.join("Package.lock")).unwrap();
    assert!(
        lock_after_upd.contains("version = \"1.2.9\""),
        "expected shared@1.2.9 in updated lockfile:\n{lock_after_upd}"
    );
    let run_updated = Command::new(syn_bin())
        .arg("run")
        .current_dir(&app_dir)
        .output()
        .unwrap();
    // (129 + 1) + (129 + 2) = 261
    assert!(
        run_updated.status.success()
            && String::from_utf8_lossy(&run_updated.stdout).contains("sum=261"),
        "updated app run failed:\n{}",
        String::from_utf8_lossy(&run_updated.stdout)
    );

    let _ = syntra_cli::package::make_tree_writable(&root);
    let _ = fs::remove_dir_all(&root);
}
