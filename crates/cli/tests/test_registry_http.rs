use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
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
        "syntra_registry_http_{label}_{}_{unique}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

fn http_get_text(addr: std::net::SocketAddr, path: &str) -> (u16, String) {
    let mut s = TcpStream::connect(addr).expect("connect to registry server");
    let req = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    s.write_all(req.as_bytes()).expect("write request");
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).expect("read response");
    let text = String::from_utf8_lossy(&raw).to_string();
    let status = text
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|n| n.parse::<u16>().ok())
        .unwrap_or(0);
    let body = text
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_string())
        .unwrap_or_default();
    (status, body)
}

#[test]
fn end_to_end_http_registry_keygen_login_publish_semver_install_yank_and_portal() {
    let root = temp_test_dir("e2e");
    let storage_dir = root.join("registry_store");
    let pkg_dir = root.join("kestrel_demo_pkg");
    let consumer_a = root.join("consumer_a");
    let consumer_b = root.join("consumer_b");
    let creds_file = root.join("creds.toml");
    let key_file = root.join("publisher.key");

    fs::create_dir_all(pkg_dir.join("src")).unwrap();
    fs::create_dir_all(consumer_a.join("src")).unwrap();
    fs::create_dir_all(consumer_b.join("src")).unwrap();

    // 1. Start live built-in Syntra Package Registry server on ephemeral localhost port
    let server_token = "tok_test_registry_secret_99";
    let (addr, _handle) =
        syntra_cli::registry::spawn_registry_server(syntra_cli::registry::RegistryServerConfig {
            storage_dir: storage_dir.clone(),
            bind_addr: "127.0.0.1:0".to_string(),
            auth_token: Some(server_token.to_string()),
            ..Default::default()
        })
        .expect("spawn registry server");
    let reg_url = format!("http://{addr}");

    // 2. Generate Ed25519 publisher signing keypair via `syn keygen`
    let keygen_out = Command::new(syn_bin())
        .args(["keygen", "--out"])
        .arg(&key_file)
        .output()
        .expect("run syn keygen");
    assert!(
        keygen_out.status.success(),
        "syn keygen failed: {}",
        String::from_utf8_lossy(&keygen_out.stderr)
    );
    let keygen_stdout = String::from_utf8_lossy(&keygen_out.stdout);
    let pub_hex = keygen_stdout
        .lines()
        .find_map(|l| l.split("Public key (hex):").nth(1))
        .map(str::trim)
        .expect("parse public key hex from keygen output")
        .to_string();
    assert_eq!(pub_hex.len(), 64);

    // 3. Save registry credentials via `syn login`
    let login_out = Command::new(syn_bin())
        .args(["login", "--registry", &reg_url, "--token", server_token])
        .env("SYNTRA_CREDENTIALS_FILE", &creds_file)
        .output()
        .expect("run syn login");
    assert!(
        login_out.status.success(),
        "syn login failed: {}",
        String::from_utf8_lossy(&login_out.stderr)
    );
    assert!(creds_file.is_file());

    // 4. Write v1.0.0 of `kestrel_demo` using universal `src/main.syn` + submodule `src/helper.syn`
    let write_pkg = |version: &str, ver_code: i32| {
        fs::write(
            pkg_dir.join("Package.syn"),
            format!(
                r#"package Config {{
    name = "kestrel_demo"
    version = "{version}"
    dependencies = [
    ]
}}
"#
            ),
        )
        .unwrap();
        fs::write(
            pkg_dir.join("src/main.syn"),
            format!(
                r#"public class DemoClient {{
    public int versionCode;
    new() {{
        this.versionCode = {ver_code};
    }}
    public func code(): int {{
        return this.versionCode;
    }}
}}
public func makeDemo(): DemoClient {{
    return new DemoClient();
}}
"#
            ),
        )
        .unwrap();
        fs::write(
            pkg_dir.join("src/helper.syn"),
            "public func addTen(int x): int { return x + 10; }\n",
        )
        .unwrap();
    };

    // Publish 1.0.0
    write_pkg("1.0.0", 100);
    let pub_100 = Command::new(syn_bin())
        .args(["publish", "--registry", &reg_url, "--sign-key"])
        .arg(&key_file)
        .args(["--description", "Demo ORM package <safe>"])
        .env("SYNTRA_CREDENTIALS_FILE", &creds_file)
        .current_dir(&pkg_dir)
        .output()
        .expect("publish 1.0.0");
    assert!(
        pub_100.status.success(),
        "publish 1.0.0 failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&pub_100.stdout),
        String::from_utf8_lossy(&pub_100.stderr)
    );

    // Duplicate publish of 1.0.0 must be rejected (409 immutability)
    let dup_100 = Command::new(syn_bin())
        .args(["publish", "--registry", &reg_url, "--sign-key"])
        .arg(&key_file)
        .env("SYNTRA_CREDENTIALS_FILE", &creds_file)
        .current_dir(&pkg_dir)
        .output()
        .expect("duplicate publish 1.0.0");
    assert!(
        !dup_100.status.success(),
        "duplicate publish must be rejected as immutable"
    );
    assert!(
        String::from_utf8_lossy(&dup_100.stderr).contains("409"),
        "expected HTTP 409 Conflict on duplicate publish, got: {}",
        String::from_utf8_lossy(&dup_100.stderr)
    );

    // Wrong token must be rejected (401 Unauthorized)
    write_pkg("1.2.0", 120);
    let bad_auth = Command::new(syn_bin())
        .args(["publish", "--registry", &reg_url, "--sign-key"])
        .arg(&key_file)
        .args(["--token", "wrong_token"])
        .current_dir(&pkg_dir)
        .output()
        .expect("publish with wrong token");
    assert!(
        !bad_auth.status.success() && String::from_utf8_lossy(&bad_auth.stderr).contains("401"),
        "expected HTTP 401 on wrong token"
    );

    // Publish 1.2.0 cleanly
    let pub_120 = Command::new(syn_bin())
        .args(["publish", "--registry", &reg_url, "--sign-key"])
        .arg(&key_file)
        .args(["--description", "Demo ORM package <safe>"])
        .env("SYNTRA_CREDENTIALS_FILE", &creds_file)
        .current_dir(&pkg_dir)
        .output()
        .expect("publish 1.2.0");
    assert!(
        pub_120.status.success(),
        "publish 1.2.0 failed: {}",
        String::from_utf8_lossy(&pub_120.stderr)
    );

    // 5. Verify `syn search`, `syn info`, and HTML Web Portal (including XSS escaping!)
    let search_out = Command::new(syn_bin())
        .args(["search", "kestrel", "--registry", &reg_url])
        .output()
        .expect("syn search");
    let search_str = String::from_utf8_lossy(&search_out.stdout);
    assert!(
        search_out.status.success()
            && search_str.contains("kestrel_demo")
            && search_str.contains("v1.2.0"),
        "unexpected syn search output: {search_str}"
    );

    let info_out = Command::new(syn_bin())
        .args(["info", "kestrel_demo", "--registry", &reg_url])
        .output()
        .expect("syn info");
    let info_str = String::from_utf8_lossy(&info_out.stdout);
    assert!(
        info_out.status.success() && info_str.contains("v1.2.0") && info_str.contains("v1.0.0"),
        "unexpected syn info output: {info_str}"
    );

    let (home_status, home_html) = http_get_text(addr, "/");
    assert_eq!(home_status, 200);
    assert!(home_html.contains("kestrel_demo") && home_html.contains("&lt;safe&gt;"));

    let (pkg_status, pkg_html) = http_get_text(addr, "/packages/kestrel_demo");
    assert_eq!(pkg_status, 200);
    assert!(pkg_html.contains("Dependency.version(\"kestrel_demo\", \"^1.2.0\")"));

    // 6. Consumer A uses SemVer caret range `^1.0.0` -> resolves & pins 1.2.0, runs on interpreter & native!
    fs::write(
        consumer_a.join("Package.syn"),
        r#"package Config {
    name = "consumer_a"
    version = "0.1.0"
    dependencies = [
        Dependency.version("kestrel_demo", "^1.0.0"),
    ]
}
"#,
    )
    .unwrap();
    let app_a = consumer_a.join("src/test_app.syn");
    fs::write(
        &app_a,
        r#"import "kestrel_demo";
import "kestrel_demo/helper";

func main(): int {
    DemoClient c = kestrel_demo.makeDemo();
    if (c.code() == 120 && helper.addTen(5) == 15) {
        return 0;
    }
    return 1;
}
"#,
    )
    .unwrap();

    let inst_a = Command::new(syn_bin())
        .args([
            "install",
            "--registry",
            &reg_url,
            "--expected-signer",
            &pub_hex,
        ])
        .current_dir(&consumer_a)
        .output()
        .expect("install consumer_a");
    assert!(
        inst_a.status.success(),
        "consumer_a install failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&inst_a.stdout),
        String::from_utf8_lossy(&inst_a.stderr)
    );
    let lock_a = fs::read_to_string(consumer_a.join("Package.lock")).unwrap();
    assert!(
        lock_a.contains("version = \"1.2.0\""),
        "Package.lock must pin exact resolved version 1.2.0, got:\n{lock_a}"
    );

    for extra in [&[][..], &["--native"][..]] {
        let mut cmd = Command::new(syn_bin());
        cmd.arg("test");
        for f in extra {
            cmd.arg(f);
        }
        let res = cmd.arg(&app_a).current_dir(&consumer_a).output().unwrap();
        assert!(
            res.status.success(),
            "consumer_a syn test ({extra:?}) failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&res.stdout),
            String::from_utf8_lossy(&res.stderr)
        );
    }

    // 7. Yank 1.2.0 -> fresh Consumer B requesting `^1.0.0` resolves 1.0.0 instead!
    let yank_out = Command::new(syn_bin())
        .args(["yank", "kestrel_demo@1.2.0", "--registry", &reg_url])
        .env("SYNTRA_CREDENTIALS_FILE", &creds_file)
        .output()
        .expect("syn yank");
    assert!(
        yank_out.status.success(),
        "syn yank failed: {}",
        String::from_utf8_lossy(&yank_out.stderr)
    );

    fs::write(
        consumer_b.join("Package.syn"),
        r#"package Config {
    name = "consumer_b"
    version = "0.1.0"
    dependencies = [
        Dependency.version("kestrel_demo", "^1.0.0"),
    ]
}
"#,
    )
    .unwrap();
    let app_b = consumer_b.join("src/test_app.syn");
    fs::write(
        &app_b,
        r#"import "kestrel_demo";
func main(): int {
    DemoClient c = makeDemo();
    if (c.code() == 100) {
        return 0;
    }
    return 1;
}
"#,
    )
    .unwrap();

    let inst_b = Command::new(syn_bin())
        .args([
            "install",
            "--registry",
            &reg_url,
            "--expected-signer",
            &pub_hex,
        ])
        .current_dir(&consumer_b)
        .output()
        .expect("install consumer_b");
    assert!(
        inst_b.status.success(),
        "consumer_b install failed: {}",
        String::from_utf8_lossy(&inst_b.stderr)
    );
    let lock_b = fs::read_to_string(consumer_b.join("Package.lock")).unwrap();
    assert!(
        lock_b.contains("version = \"1.0.0\""),
        "yanked 1.2.0 must be skipped; expected pinned 1.0.0, got:\n{lock_b}"
    );
    let run_b = Command::new(syn_bin())
        .args(["test"])
        .arg(&app_b)
        .current_dir(&consumer_b)
        .output()
        .unwrap();
    assert!(run_b.status.success());

    // 8. Un-yank 1.2.0 and logout cleanly
    let unyank_out = Command::new(syn_bin())
        .args([
            "yank",
            "kestrel_demo@1.2.0",
            "--undo",
            "--registry",
            &reg_url,
        ])
        .env("SYNTRA_CREDENTIALS_FILE", &creds_file)
        .output()
        .expect("syn yank --undo");
    assert!(unyank_out.status.success());

    let logout_out = Command::new(syn_bin())
        .args(["logout", "--registry", &reg_url])
        .env("SYNTRA_CREDENTIALS_FILE", &creds_file)
        .output()
        .expect("syn logout");
    assert!(logout_out.status.success());

    let _ = fs::remove_dir_all(&root);
}
