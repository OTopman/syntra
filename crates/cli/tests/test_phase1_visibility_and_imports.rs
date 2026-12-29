use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn syn_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_syn"))
}

fn write_dual_packages(root: &Path) {
    let pkg_a = root.join("packages").join("pkg_a");
    let pkg_b = root.join("packages").join("pkg_b");
    fs::create_dir_all(pkg_a.join("src")).unwrap();
    fs::create_dir_all(pkg_b.join("src")).unwrap();

    fs::write(
        pkg_a.join("Package.syn"),
        r#"package Config {
    name = "pkg_a"
    version = "1.0.0"
    dependencies = []
}
"#,
    )
    .unwrap();
    fs::write(
        pkg_a.join("src/wire.syn"),
        r#"class WireHelper {
    public string tag;
    new(string tag) {
        this.tag = tag;
    }
    public func format(string x): string {
        return "A:" + this.tag + ":" + x;
    }
}

private func fileOnlySecret(): int {
    return 777;
}
"#,
    )
    .unwrap();
    fs::write(
        pkg_a.join("src/main.syn"),
        r##"import "wire";

private func scratch(): int {
    return 11;
}

public class Client {
    public string host;
    new(string host) {
        this.host = host;
    }
    public static func label(): string {
        return "AlphaClient";
    }
    public func call(string payload): string {
        WireHelper w = new WireHelper(this.host);
        return w.format(payload) + "#" + scratch();
    }
}

public func version(): int {
    return 101;
}

// Library main() must be stripped automatically when imported by consumers.
func main(): int {
    return 99;
}
"##,
    )
    .unwrap();

    fs::write(
        pkg_b.join("Package.syn"),
        r#"package Config {
    name = "pkg_b"
    version = "1.0.0"
    dependencies = []
}
"#,
    )
    .unwrap();
    fs::write(
        pkg_b.join("src/main.syn"),
        r##"class WireHelper {
    public func encode(string x): string {
        return "B:" + x;
    }
}

private func scratch(): int {
    return 22;
}

public class Client {
    public string host;
    new(string host) {
        this.host = host;
    }
    public static func label(): string {
        return "BetaClient";
    }
    public func call(string payload): string {
        WireHelper w = new WireHelper();
        return w.encode(this.host + "/" + payload) + "#" + scratch();
    }
}

public func version(): int {
    return 202;
}

func main(): int {
    return 88;
}
"##,
    )
    .unwrap();
}

#[test]
fn phase1_aliased_selective_imports_visibility_and_three_way_parity() {
    let root = std::env::temp_dir().join(format!(
        "syntra_phase1_vis_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src/bin")).unwrap();
    write_dual_packages(&root);

    fs::write(
        root.join("Package.syn"),
        r#"package Config {
    name = "consumer"
    version = "0.1.0"
    dependencies = [
        Dependency.path("pkg_a", "packages/pkg_a"),
        Dependency.path("pkg_b", "packages/pkg_b")
    ]
}
"#,
    )
    .unwrap();

    // Generate Package.lock so verified consumption passes
    let lock_out = Command::new(syn_bin())
        .args(["lock"])
        .current_dir(&root)
        .output()
        .expect("syn lock");
    assert!(
        lock_out.status.success(),
        "syn lock failed:\n{}",
        String::from_utf8_lossy(&lock_out.stderr)
    );

    // 1. Both colliding packages imported via `as a` and `as b` (and selective import in --bin worker)
    fs::write(
        root.join("src/main.syn"),
        r#"import "pkg_a" as a;
import "pkg_b" as b;

func main(): int {
    a.Client ca = new a.Client("eu");
    b.Client cb = new b.Client("us");
    println(a.Client.label() + "|" + ca.call("hi") + "|" + a.version());
    println(b.Client.label() + "|" + cb.call("yo") + "|" + b.version());
    return 0;
}
"#,
    )
    .unwrap();

    fs::write(
        root.join("src/bin/worker.syn"),
        r#"import { Client as AlphaClient, version as alphaVer } from "pkg_a";
import { Client as BetaClient, version as betaVer } from "pkg_b";

func main(): int {
    AlphaClient a = new AlphaClient("w1");
    BetaClient b = new BetaClient("w2");
    println(a.call("ok") + "|" + b.call("ok") + "|" + (alphaVer() + betaVer()));
    return 0;
}
"#,
    )
    .unwrap();

    let expected_main = "AlphaClient|A:eu:hi#11|101\nBetaClient|B:us/yo#22|202\n";
    let expected_worker = "A:w1:ok#11|B:w2/ok#22|303\n";

    // Default `syn check` (no path -> src/main.syn)
    let chk = Command::new(syn_bin())
        .arg("check")
        .current_dir(&root)
        .output()
        .expect("syn check default");
    assert!(
        chk.status.success(),
        "syn check default failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&chk.stdout),
        String::from_utf8_lossy(&chk.stderr)
    );

    // Backend 1: Interpreter (`syn run` defaulting to src/main.syn)
    let run_interp = Command::new(syn_bin())
        .arg("run")
        .current_dir(&root)
        .output()
        .expect("syn run default");
    assert!(
        run_interp.status.success(),
        "syn run failed:\n{}",
        String::from_utf8_lossy(&run_interp.stderr)
    );
    assert!(
        String::from_utf8_lossy(&run_interp.stdout)
            .replace("\r\n", "\n")
            .starts_with(expected_main),
        "unexpected interpreter stdout:\n{}",
        String::from_utf8_lossy(&run_interp.stdout)
    );

    // Backend 2: Cranelift (`syn build` defaulting to src/main.syn)
    let bin_cl = root.join(format!("app_cranelift{}", std::env::consts::EXE_SUFFIX));
    let build_cl = Command::new(syn_bin())
        .args(["build", "-o"])
        .arg(&bin_cl)
        .current_dir(&root)
        .output()
        .expect("syn build cranelift");
    assert!(
        build_cl.status.success(),
        "cranelift build failed:\n{}",
        String::from_utf8_lossy(&build_cl.stderr)
    );
    let out_cl = Command::new(&bin_cl).output().expect("run cranelift bin");
    assert!(out_cl.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out_cl.stdout).replace("\r\n", "\n"),
        expected_main
    );

    // Backend 3: LLVM --release (`syn build --release` defaulting to src/main.syn)
    let bin_llvm = root.join(format!("app_llvm{}", std::env::consts::EXE_SUFFIX));
    let build_llvm = Command::new(syn_bin())
        .args(["build", "--release", "-o"])
        .arg(&bin_llvm)
        .current_dir(&root)
        .output()
        .expect("syn build --release");
    assert!(
        build_llvm.status.success(),
        "llvm release build failed:\n{}",
        String::from_utf8_lossy(&build_llvm.stderr)
    );
    let out_llvm = Command::new(&bin_llvm).output().expect("run llvm bin");
    assert!(out_llvm.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out_llvm.stdout).replace("\r\n", "\n"),
        expected_main
    );

    // `--bin worker` selective import across interpreter + Cranelift + LLVM
    let run_worker = Command::new(syn_bin())
        .args(["run", "--bin", "worker"])
        .current_dir(&root)
        .output()
        .expect("syn run --bin worker");
    assert!(
        run_worker.status.success(),
        "syn run --bin worker failed:\n{}",
        String::from_utf8_lossy(&run_worker.stderr)
    );
    assert!(
        String::from_utf8_lossy(&run_worker.stdout)
            .replace("\r\n", "\n")
            .starts_with(expected_worker),
        "unexpected worker stdout:\n{}",
        String::from_utf8_lossy(&run_worker.stdout)
    );

    let bin_worker = root.join(format!("worker_llvm{}", std::env::consts::EXE_SUFFIX));
    let build_worker = Command::new(syn_bin())
        .args(["build", "--bin", "worker", "--release", "-o"])
        .arg(&bin_worker)
        .current_dir(&root)
        .output()
        .expect("syn build --bin worker --release");
    assert!(
        build_worker.status.success(),
        "build --bin worker failed:\n{}",
        String::from_utf8_lossy(&build_worker.stderr)
    );
    let out_worker = Command::new(&bin_worker).output().expect("run worker bin");
    assert!(out_worker.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out_worker.stdout).replace("\r\n", "\n"),
        expected_worker
    );

    // 2. [LANG-022] Reject cross-package selective import of package-private `WireHelper`
    let bad_pkg_priv = root.join("src/bad_pkg_priv.syn");
    fs::write(
        &bad_pkg_priv,
        "import { WireHelper } from \"pkg_a\";\nfunc main(): void {}\n",
    )
    .unwrap();
    let res_pkg_priv = Command::new(syn_bin())
        .arg("check")
        .arg(&bad_pkg_priv)
        .current_dir(&root)
        .output()
        .expect("check bad_pkg_priv");
    assert!(!res_pkg_priv.status.success());
    let err_pkg_priv = String::from_utf8_lossy(&res_pkg_priv.stderr);
    assert!(
        err_pkg_priv.contains("LANG-022"),
        "expected LANG-022 for package-private import, got:\n{err_pkg_priv}"
    );

    // 3. [LANG-022] Reject importing file-private `scratch`
    let bad_file_priv = root.join("src/bad_file_priv.syn");
    fs::write(
        &bad_file_priv,
        "import { scratch } from \"pkg_a\";\nfunc main(): void {}\n",
    )
    .unwrap();
    let res_file_priv = Command::new(syn_bin())
        .arg("check")
        .arg(&bad_file_priv)
        .current_dir(&root)
        .output()
        .expect("check bad_file_priv");
    assert!(!res_file_priv.status.success());
    let err_file_priv = String::from_utf8_lossy(&res_file_priv.stderr);
    assert!(
        err_file_priv.contains("LANG-022"),
        "expected LANG-022 for file-private import, got:\n{err_file_priv}"
    );

    // 4. [LANG-024] Reject selective import of non-existent symbol
    let bad_missing = root.join("src/bad_missing.syn");
    fs::write(
        &bad_missing,
        "import { DoesNotExist } from \"pkg_a\";\nfunc main(): void {}\n",
    )
    .unwrap();
    let res_missing = Command::new(syn_bin())
        .arg("check")
        .arg(&bad_missing)
        .current_dir(&root)
        .output()
        .expect("check bad_missing");
    assert!(!res_missing.status.success());
    let err_missing = String::from_utf8_lossy(&res_missing.stderr);
    assert!(
        err_missing.contains("LANG-024"),
        "expected LANG-024 for missing symbol, got:\n{err_missing}"
    );

    // 5. [LANG-023] Reject colliding wildcard imports with actionable alias suggestion
    let bad_collide = root.join("src/bad_collide.syn");
    fs::write(
        &bad_collide,
        "import \"pkg_a\";\nimport \"pkg_b\";\nfunc main(): void {}\n",
    )
    .unwrap();
    let res_collide = Command::new(syn_bin())
        .arg("check")
        .arg(&bad_collide)
        .current_dir(&root)
        .output()
        .expect("check bad_collide");
    assert!(!res_collide.status.success());
    let err_collide = String::from_utf8_lossy(&res_collide.stderr);
    assert!(
        err_collide.contains("LANG-023") && err_collide.contains("as <alias>"),
        "expected LANG-023 with alias suggestion, got:\n{err_collide}"
    );

    // 6. Publish gate: rejects package with no `public` exports
    let empty_pkg = root.join("empty_pub");
    let reg_dir = root.join("reg");
    fs::create_dir_all(empty_pkg.join("src")).unwrap();
    fs::create_dir_all(&reg_dir).unwrap();
    let key_file = root.join("pub.key");
    let keygen = Command::new(syn_bin())
        .args(["keygen", "-o"])
        .arg(&key_file)
        .output()
        .expect("keygen");
    assert!(keygen.status.success());
    fs::write(
        empty_pkg.join("Package.syn"),
        "package Config {\n    name = \"empty_pub\"\n    version = \"1.0.0\"\n    dependencies = []\n}\n",
    )
    .unwrap();
    fs::write(
        empty_pkg.join("src/main.syn"),
        "func internalOnly(): int { return 1; }\n",
    )
    .unwrap();
    let pub_fail = Command::new(syn_bin())
        .args(["publish", "--registry"])
        .arg(&reg_dir)
        .args(["--sign-key"])
        .arg(&key_file)
        .current_dir(&empty_pkg)
        .output()
        .expect("publish empty_pub");
    assert!(
        !pub_fail.status.success(),
        "publish must reject package with zero public exports"
    );
    assert!(
        String::from_utf8_lossy(&pub_fail.stderr).contains("no `public` declarations"),
        "unexpected publish failure message:\n{}",
        String::from_utf8_lossy(&pub_fail.stderr)
    );

    let _ = fs::remove_dir_all(&root);
}
