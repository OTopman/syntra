use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use syntra_cli::lsp::JsonParser;
use syntra_cli::package::hash_bytes_sha256;
use syntra_cli::registry::{spawn_registry_server_managed, RegistryServerConfig};
use syntra_cli::registry_s3::{S3Config, S3Storage, StorageBackend};

fn syn_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_syn"))
}

fn temp_test_dir(label: &str) -> PathBuf {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "syntra_phase4_5_{label}_{}_{unique}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

struct RawHttpResp {
    status: u16,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn send_raw_http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
) -> RawHttpResp {
    let mut s = TcpStream::connect(addr).expect("connect to server");
    let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n");
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes()).expect("write request");
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).expect("read response");
    let header_end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|p| p + 4)
        .unwrap_or(raw.len());
    let head_str = String::from_utf8_lossy(&raw[..header_end.saturating_sub(4)]);
    let mut lines = head_str.split("\r\n");
    let status = lines
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|n| n.parse::<u16>().ok())
        .unwrap_or(0);
    let mut hdrs = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            hdrs.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    RawHttpResp {
        status,
        headers: hdrs,
        body: raw[header_end..].to_vec(),
    }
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

fn write_pkg(dir: &Path, name: &str, version: &str, ret_val: i32) {
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(
        dir.join("Package.syn"),
        format!(
            "package Config {{\n    name = \"{name}\"\n    version = \"{version}\"\n    dependencies = []\n}}\n"
        ),
    )
    .unwrap();
    fs::write(
        dir.join("src/main.syn"),
        format!("public func sdkValue(): int {{ return {ret_val}; }}\n"),
    )
    .unwrap();
}

#[test]
fn phase4_multi_tenant_rbac_org_scopes_signer_pinning_revocation_and_audit_log() {
    let root = temp_test_dir("rbac");
    let storage_dir = root.join("registry_store");
    let root_key = root.join("root.key");
    let alice_key = root.join("alice.key");
    let bob_key = root.join("bob.key");
    let pkg_dir = root.join("acme_sdk");
    let consumer_dir = root.join("consumer");
    let cache_dir = root.join("pkg_cache");
    let user_trust = root.join("user_trust.toml");

    let root_pub = keygen(&root_key);
    let alice_pub = keygen(&alice_key);
    let bob_pub = keygen(&bob_key);

    let admin_token = "admin_master_secret_phase4_test";
    let mut server = spawn_registry_server_managed(RegistryServerConfig {
        storage_dir: storage_dir.clone(),
        bind_addr: "127.0.0.1:0".to_string(),
        auth_token: Some(admin_token.to_string()),
        root_sign_key: Some(root_key.clone()),
        ..Default::default()
    })
    .expect("spawn hardened registry");
    let reg_url = format!("http://{}", server.addr);

    // 1. Admin creates `alice` (member of @acme) and `bob` (no orgs)
    let u_alice = Command::new(syn_bin())
        .args([
            "registry",
            "user",
            "add",
            "alice",
            "--role",
            "user",
            "--org",
            "@acme",
            "--registry",
            &reg_url,
            "--token",
            admin_token,
        ])
        .output()
        .expect("create alice");
    assert!(
        u_alice.status.success(),
        "create alice failed: {}",
        String::from_utf8_lossy(&u_alice.stderr)
    );

    let u_bob = Command::new(syn_bin())
        .args([
            "registry",
            "user",
            "add",
            "bob",
            "--role",
            "user",
            "--registry",
            &reg_url,
            "--token",
            admin_token,
        ])
        .output()
        .expect("create bob");
    assert!(
        u_bob.status.success(),
        "create bob failed: {}",
        String::from_utf8_lossy(&u_bob.stderr)
    );

    // 2. Mint scoped API tokens for alice and bob
    let mint_alice = Command::new(syn_bin())
        .args([
            "token",
            "create",
            "alice-ci",
            "--user",
            "alice",
            "--scope",
            "publish",
            "--scope",
            "yank",
            "--scope",
            "owner",
            "--days",
            "30",
            "--registry",
            &reg_url,
            "--token",
            admin_token,
        ])
        .output()
        .expect("mint alice token");
    assert!(
        mint_alice.status.success(),
        "mint alice token failed: {}",
        String::from_utf8_lossy(&mint_alice.stderr)
    );
    let alice_tok_json = JsonParser::parse(&String::from_utf8_lossy(&mint_alice.stdout)).unwrap();
    let alice_tok = alice_tok_json
        .as_object()
        .unwrap()
        .get("token")
        .unwrap()
        .as_str()
        .unwrap()
        .to_string();
    assert!(alice_tok.starts_with("syn_tok_"));

    let mint_bob = Command::new(syn_bin())
        .args([
            "token",
            "create",
            "bob-ci",
            "--user",
            "bob",
            "--scope",
            "publish",
            "--scope",
            "yank",
            "--registry",
            &reg_url,
            "--token",
            admin_token,
        ])
        .output()
        .expect("mint bob token");
    assert!(
        mint_bob.status.success(),
        "mint bob token failed: {}",
        String::from_utf8_lossy(&mint_bob.stderr)
    );
    let bob_tok_json = JsonParser::parse(&String::from_utf8_lossy(&mint_bob.stdout)).unwrap();
    let bob_tok_obj = bob_tok_json.as_object().unwrap();
    let bob_tok = bob_tok_obj
        .get("token")
        .unwrap()
        .as_str()
        .unwrap()
        .to_string();
    let bob_tok_id = bob_tok_obj.get("id").unwrap().as_str().unwrap().to_string();
    assert!(bob_tok.starts_with("syn_tok_"));

    // Verify zero plaintext token storage on disk!
    let raw_tokens_file =
        fs::read_to_string(storage_dir.join("_meta/tokens.json")).expect("read _meta/tokens.json");
    assert!(!raw_tokens_file.contains("syn_tok_"));
    assert!(!raw_tokens_file.contains(&alice_tok));
    assert!(!raw_tokens_file.contains(&bob_tok));

    // 3. Bob (not in @acme) MUST be denied publishing `@acme/sdk@1.0.0` (403)
    write_pkg(&pkg_dir, "@acme/sdk", "1.0.0", 10);
    let bob_denied = Command::new(syn_bin())
        .args([
            "publish",
            "--registry",
            &reg_url,
            "--sign-key",
            bob_key.to_str().unwrap(),
            "--token",
            &bob_tok,
        ])
        .current_dir(&pkg_dir)
        .output()
        .expect("bob publish denied");
    assert!(!bob_denied.status.success());
    let bob_denied_err = String::from_utf8_lossy(&bob_denied.stderr);
    assert!(
        bob_denied_err.contains("403") || bob_denied_err.contains("@acme"),
        "expected 403 org scope denial, got: {bob_denied_err}"
    );

    // 4. Alice (in @acme) publishes `@acme/sdk@1.0.0` -> claims ownership + pins alice_pub
    let alice_pub_100 = Command::new(syn_bin())
        .args([
            "publish",
            "--registry",
            &reg_url,
            "--sign-key",
            alice_key.to_str().unwrap(),
            "--token",
            &alice_tok,
            "--description",
            "Acme official SDK",
        ])
        .current_dir(&pkg_dir)
        .output()
        .expect("alice publish 1.0.0");
    assert!(
        alice_pub_100.status.success(),
        "alice publish 1.0.0 failed: {}",
        String::from_utf8_lossy(&alice_pub_100.stderr)
    );

    // 5. Bob tries to publish 1.1.0 or yank 1.0.0 -> 403 Forbidden (not an owner)
    write_pkg(&pkg_dir, "@acme/sdk", "1.1.0", 11);
    let bob_hijack = Command::new(syn_bin())
        .args([
            "publish",
            "--registry",
            &reg_url,
            "--sign-key",
            bob_key.to_str().unwrap(),
            "--token",
            &bob_tok,
        ])
        .current_dir(&pkg_dir)
        .output()
        .expect("bob hijack attempt");
    assert!(!bob_hijack.status.success());

    let bob_yank = Command::new(syn_bin())
        .args([
            "yank",
            "@acme/sdk@1.0.0",
            "--registry",
            &reg_url,
            "--token",
            &bob_tok,
        ])
        .output()
        .expect("bob yank attempt");
    assert!(!bob_yank.status.success());

    // 6. Alice adds Bob as co-owner -> Bob STILL blocked until Bob's signing key is server-pinned!
    let add_owner = Command::new(syn_bin())
        .args([
            "owner",
            "add",
            "@acme/sdk",
            "bob",
            "--registry",
            &reg_url,
            "--token",
            &alice_tok,
        ])
        .output()
        .expect("alice adds bob owner");
    assert!(
        add_owner.status.success(),
        "owner add failed: {}",
        String::from_utf8_lossy(&add_owner.stderr)
    );

    let bob_unpinned_key = Command::new(syn_bin())
        .args([
            "publish",
            "--registry",
            &reg_url,
            "--sign-key",
            bob_key.to_str().unwrap(),
            "--token",
            &bob_tok,
        ])
        .current_dir(&pkg_dir)
        .output()
        .expect("bob publish unpinned key");
    assert!(
        !bob_unpinned_key.status.success(),
        "publish with unpinned signer key should fail"
    );

    // 7. Alice registers Bob's Ed25519 key via `syn owner add-signer` -> Bob publishes 1.1.0!
    let add_signer = Command::new(syn_bin())
        .args([
            "owner",
            "add-signer",
            "@acme/sdk",
            &bob_pub,
            "--registry",
            &reg_url,
            "--token",
            &alice_tok,
        ])
        .output()
        .expect("alice adds bob signer");
    assert!(
        add_signer.status.success(),
        "owner add-signer failed: {}",
        String::from_utf8_lossy(&add_signer.stderr)
    );

    let list_owners = Command::new(syn_bin())
        .args(["owner", "list", "@acme/sdk", "--registry", &reg_url])
        .output()
        .expect("owner list");
    assert!(list_owners.status.success());
    let owners_out = String::from_utf8_lossy(&list_owners.stdout);
    assert!(owners_out.contains("alice") && owners_out.contains("bob"));
    assert!(owners_out.contains(&alice_pub) && owners_out.contains(&bob_pub));

    let bob_pub_110 = Command::new(syn_bin())
        .args([
            "publish",
            "--registry",
            &reg_url,
            "--sign-key",
            bob_key.to_str().unwrap(),
            "--token",
            &bob_tok,
        ])
        .current_dir(&pkg_dir)
        .output()
        .expect("bob publish 1.1.0");
    assert!(
        bob_pub_110.status.success(),
        "bob publish 1.1.0 failed: {}",
        String::from_utf8_lossy(&bob_pub_110.stderr)
    );

    // 8. Consumer trusts registry root key (TUF-lite) and installs `@acme/sdk@^1.0.0` -> gets 1.1.0
    fs::create_dir_all(consumer_dir.join("src")).unwrap();
    fs::write(
        consumer_dir.join("Package.syn"),
        "package Config {\n    name = \"consumer\"\n    version = \"0.1.0\"\n    dependencies = [\n        Dependency.version(\"@acme/sdk\", \"^1.0.0\")\n    ]\n}\n",
    )
    .unwrap();
    fs::write(
        consumer_dir.join("src/main.syn"),
        "import \"@acme/sdk\";\nfunc main(): int { return sdkValue(); }\n",
    )
    .unwrap();

    let trust_root = Command::new(syn_bin())
        .args(["trust", "add", "--registry", &reg_url, &root_pub])
        .env("SYNTRA_TRUST_FILE", &user_trust)
        .current_dir(&consumer_dir)
        .output()
        .expect("trust registry root");
    assert!(trust_root.status.success());

    let install_ok = Command::new(syn_bin())
        .args(["install", "--registry", &reg_url])
        .env("SYNTRA_TRUST_FILE", &user_trust)
        .env("SYNTRA_PACKAGE_CACHE_DIR", &cache_dir)
        .current_dir(&consumer_dir)
        .output()
        .expect("consumer install");
    assert!(
        install_ok.status.success(),
        "consumer install failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&install_ok.stdout),
        String::from_utf8_lossy(&install_ok.stderr)
    );

    let run_ok = Command::new(syn_bin())
        .args(["run"])
        .current_dir(&consumer_dir)
        .output()
        .expect("run consumer");
    assert!(run_ok.status.success());
    assert!(
        String::from_utf8_lossy(&run_ok.stdout).contains("11"),
        "expected exit/return 11 from @acme/sdk@1.1.0"
    );

    // 9. Bob revokes his own token -> immediate 401 on subsequent request
    let list_toks = Command::new(syn_bin())
        .args(["token", "list", "--registry", &reg_url, "--token", &bob_tok])
        .output()
        .expect("bob token list");
    assert!(list_toks.status.success());
    assert!(String::from_utf8_lossy(&list_toks.stdout).contains(&bob_tok_id));

    let revoke = Command::new(syn_bin())
        .args([
            "token",
            "revoke",
            &bob_tok_id,
            "--registry",
            &reg_url,
            "--token",
            &bob_tok,
        ])
        .output()
        .expect("bob revoke token");
    assert!(
        revoke.status.success(),
        "token revoke failed: {}",
        String::from_utf8_lossy(&revoke.stderr)
    );

    let after_revoke = Command::new(syn_bin())
        .args(["token", "list", "--registry", &reg_url, "--token", &bob_tok])
        .output()
        .expect("bob token list after revoke");
    assert!(
        !after_revoke.status.success(),
        "revoked token must be rejected with 401"
    );

    // 10. Audit log recorded all critical mutations
    let audit =
        fs::read_to_string(storage_dir.join("_meta/audit.jsonl")).expect("read _meta/audit.jsonl");
    for expected_action in [
        "\"event\":\"admin.user.add\"",
        "\"event\":\"token.create\"",
        "\"event\":\"package.publish\"",
        "\"event\":\"owner.add\"",
        "\"event\":\"signer.add\"",
        "\"event\":\"token.revoke\"",
    ] {
        assert!(
            audit.contains(expected_action),
            "missing audit event {expected_action} in:\n{audit}"
        );
    }

    server.shutdown();
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn phase5_http_hardening_concurrency_etag_304_head_metrics_healthz_and_rate_limit() {
    let root = temp_test_dir("hardening");
    let storage_dir = root.join("registry_store");
    let pkg_dir = root.join("bench_pkg");
    let key_file = root.join("pub.key");
    let _pub_hex = keygen(&key_file);

    let mut server = spawn_registry_server_managed(RegistryServerConfig {
        storage_dir: storage_dir.clone(),
        bind_addr: "127.0.0.1:0".to_string(),
        auth_token: Some("tok_bench".to_string()),
        workers: 8,
        max_queue: 128,
        rate_limit_per_min: 1000,
        trust_proxy: true,
        ..Default::default()
    })
    .expect("spawn bench registry");
    let reg_url = format!("http://{}", server.addr);

    write_pkg(&pkg_dir, "bench_pkg", "1.0.0", 42);
    let pub_out = Command::new(syn_bin())
        .args([
            "publish",
            "--registry",
            &reg_url,
            "--sign-key",
            key_file.to_str().unwrap(),
            "--token",
            "tok_bench",
        ])
        .current_dir(&pkg_dir)
        .output()
        .expect("publish bench_pkg");
    assert!(
        pub_out.status.success(),
        "publish failed: {}",
        String::from_utf8_lossy(&pub_out.stderr)
    );

    // 1. /healthz and /metrics
    let hz = send_raw_http(server.addr, "GET", "/healthz", &[]);
    assert_eq!(hz.status, 200);
    assert!(String::from_utf8_lossy(&hz.body).contains("\"status\":\"ok\""));

    // 2. ETag + 304 Not Modified on sparse index
    let idx_resp = send_raw_http(server.addr, "GET", "/packages/bench_pkg/index.json", &[]);
    assert_eq!(idx_resp.status, 200);
    let etag = idx_resp
        .headers
        .get("etag")
        .expect("missing ETag header")
        .clone();
    assert!(idx_resp.headers.contains_key("x-ratelimit-limit"));

    let not_mod = send_raw_http(
        server.addr,
        "GET",
        "/packages/bench_pkg/index.json",
        &[("If-None-Match", &etag)],
    );
    assert_eq!(not_mod.status, 304);
    assert!(not_mod.body.is_empty());

    // 3. HEAD on immutable archive
    let head_resp = send_raw_http(
        server.addr,
        "HEAD",
        "/packages/bench_pkg/1.0.0/bench_pkg-1.0.0.synpkg",
        &[],
    );
    assert_eq!(head_resp.status, 200);
    assert!(head_resp.body.is_empty());
    let cl: usize = head_resp
        .headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    assert!(cl > 0, "HEAD must report archive Content-Length");
    assert!(
        head_resp
            .headers
            .get("cache-control")
            .is_some_and(|cc| cc.contains("immutable")),
        "immutable Cache-Control expected"
    );

    // 4. 64 concurrent parallel clients hitting index + artifact downloads under bounded worker pool
    let addr = server.addr;
    let mut handles = Vec::new();
    for i in 0..64 {
        handles.push(thread::spawn(move || {
            let path = if i % 2 == 0 {
                "/packages/bench_pkg/index.json"
            } else {
                "/packages/bench_pkg/1.0.0/bench_pkg-1.0.0.synpkg"
            };
            let r = send_raw_http(addr, "GET", path, &[]);
            assert_eq!(r.status, 200, "concurrent client {i} failed");
            assert!(!r.body.is_empty());
        }));
    }
    for h in handles {
        h.join().expect("worker join");
    }

    let metrics = send_raw_http(server.addr, "GET", "/metrics", &[]);
    assert_eq!(metrics.status, 200);
    let mtxt = String::from_utf8_lossy(&metrics.body);
    assert!(mtxt.contains("syntra_registry_requests_total"));
    assert!(mtxt.contains("syntra_registry_publish_total 1"));
    assert!(mtxt.contains("syntra_registry_download_total"));
    server.shutdown();

    // 5. Rate limiter 429 + per-IP isolation via X-Forwarded-For (`trust_proxy = true`)
    let mut rl_server = spawn_registry_server_managed(RegistryServerConfig {
        storage_dir: storage_dir.clone(),
        bind_addr: "127.0.0.1:0".to_string(),
        workers: 4,
        max_queue: 32,
        rate_limit_per_min: 4,
        trust_proxy: true,
        ..Default::default()
    })
    .expect("spawn rate-limited registry");
    for _ in 0..4 {
        let r = send_raw_http(
            rl_server.addr,
            "GET",
            "/index.json",
            &[("X-Forwarded-For", "203.0.113.10")],
        );
        assert_eq!(r.status, 200);
    }
    let blocked = send_raw_http(
        rl_server.addr,
        "GET",
        "/index.json",
        &[("X-Forwarded-For", "203.0.113.10")],
    );
    assert_eq!(blocked.status, 429);
    assert_eq!(
        blocked.headers.get("retry-after").map(String::as_str),
        Some("60")
    );
    assert_eq!(
        blocked
            .headers
            .get("x-ratelimit-remaining")
            .map(String::as_str),
        Some("0")
    );
    // Different client IP still gets 200 OK
    let other_ip = send_raw_http(
        rl_server.addr,
        "GET",
        "/index.json",
        &[("X-Forwarded-For", "203.0.113.11")],
    );
    assert_eq!(other_ip.status, 200);

    rl_server.shutdown();
    let _ = fs::remove_dir_all(&root);
}

type MockS3Store = Arc<Mutex<HashMap<String, (Vec<u8>, String)>>>;

struct MockS3Server {
    addr: SocketAddr,
    sigv4_verified_count: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockS3Server {
    fn spawn() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock S3");
        let addr = listener.local_addr().unwrap();
        let _ = listener.set_nonblocking(true);
        let objects: MockS3Store = Arc::new(Mutex::new(HashMap::new()));
        let sigv4_verified_count = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));

        let objs_c = Arc::clone(&objects);
        let cnt_c = Arc::clone(&sigv4_verified_count);
        let stop_c = Arc::clone(&stop);

        let handle = thread::spawn(move || {
            while !stop_c.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        let mut buf = Vec::new();
                        let mut chunk = [0u8; 8192];
                        let header_end = loop {
                            match stream.read(&mut chunk) {
                                Ok(0) | Err(_) => break None,
                                Ok(n) => {
                                    buf.extend_from_slice(&chunk[..n]);
                                    if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                        break Some(p + 4);
                                    }
                                }
                            }
                        };
                        let Some(hend) = header_end else { continue };
                        let head_str = String::from_utf8_lossy(&buf[..hend - 4]).to_string();
                        let mut lines = head_str.split("\r\n");
                        let req_line = lines.next().unwrap_or("");
                        let mut parts = req_line.split_whitespace();
                        let method = parts.next().unwrap_or("").to_string();
                        let path = parts.next().unwrap_or("").to_string();
                        let mut headers = HashMap::new();
                        for line in lines {
                            if let Some((k, v)) = line.split_once(':') {
                                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                            }
                        }
                        let cl: usize = headers
                            .get("content-length")
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(0);
                        let mut body = buf[hend..].to_vec();
                        while body.len() < cl {
                            match stream.read(&mut chunk) {
                                Ok(0) | Err(_) => break,
                                Ok(n) => body.extend_from_slice(&chunk[..n]),
                            }
                        }
                        body.truncate(cl);

                        // Verify AWS SigV4 Authorization + payload hash on EVERY request!
                        let auth_ok = headers
                            .get("authorization")
                            .is_some_and(|a| a.starts_with("AWS4-HMAC-SHA256 Credential="));
                        let date_ok = headers.contains_key("x-amz-date");
                        let expected_payload_sha = hash_bytes_sha256(&body);
                        let sha_ok = headers
                            .get("x-amz-content-sha256")
                            .is_some_and(|s| s == &expected_payload_sha);

                        if !(auth_ok && date_ok && sha_ok) {
                            let resp = "HTTP/1.1 403 Forbidden\r\nContent-Length: 13\r\nConnection: close\r\n\r\nInvalid SigV4";
                            let _ = stream.write_all(resp.as_bytes());
                            continue;
                        }
                        cnt_c.fetch_add(1, Ordering::Relaxed);

                        let mut store = objs_c.lock().unwrap();
                        // Bucket-level HEAD health check (`/syntra-prod-bucket`)
                        if method == "HEAD" && path.matches('/').count() == 1 {
                            let resp =
                                "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                            let _ = stream.write_all(resp.as_bytes());
                            continue;
                        }

                        match method.as_str() {
                            "PUT" => {
                                if let Some(inm) = headers.get("if-none-match") {
                                    if inm == "*" && store.contains_key(&path) {
                                        let resp = "HTTP/1.1 412 Precondition Failed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                                        let _ = stream.write_all(resp.as_bytes());
                                        continue;
                                    }
                                }
                                if let Some(im) = headers.get("if-match") {
                                    let matches = store
                                        .get(&path)
                                        .is_some_and(|(_, cur_etag)| cur_etag == im);
                                    if !matches {
                                        let resp = "HTTP/1.1 412 Precondition Failed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                                        let _ = stream.write_all(resp.as_bytes());
                                        continue;
                                    }
                                }
                                let etag = format!("\"{}\"", hash_bytes_sha256(&body));
                                store.insert(path.clone(), (body, etag.clone()));
                                let resp = format!(
                                    "HTTP/1.1 200 OK\r\nETag: {etag}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                                );
                                let _ = stream.write_all(resp.as_bytes());
                            }
                            "GET" => {
                                if let Some((data, etag)) = store.get(&path) {
                                    let head = format!(
                                        "HTTP/1.1 200 OK\r\nETag: {etag}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                        data.len()
                                    );
                                    let _ = stream.write_all(head.as_bytes());
                                    let _ = stream.write_all(data);
                                } else {
                                    let resp = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                                    let _ = stream.write_all(resp.as_bytes());
                                }
                            }
                            "HEAD" => {
                                if let Some((data, etag)) = store.get(&path) {
                                    let head = format!(
                                        "HTTP/1.1 200 OK\r\nETag: {etag}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                        data.len()
                                    );
                                    let _ = stream.write_all(head.as_bytes());
                                } else {
                                    let resp = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                                    let _ = stream.write_all(resp.as_bytes());
                                }
                            }
                            _ => {
                                let resp = "HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                                let _ = stream.write_all(resp.as_bytes());
                            }
                        }
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => thread::sleep(Duration::from_millis(10)),
                }
            }
        });

        Self {
            addr,
            sigv4_verified_count,
            stop,
            handle: Some(handle),
        }
    }

    fn shutdown(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[test]
fn phase5_s3_storage_backend_sigv4_cas_and_end_to_end_publish_install() {
    let root = temp_test_dir("s3_e2e");
    let pkg_dir = root.join("cloud_pkg");
    let consumer_dir = root.join("consumer");
    let cache_dir = root.join("cache");
    let key_file = root.join("s3pub.key");
    let pub_hex = keygen(&key_file);

    let mock_s3 = MockS3Server::spawn();
    let endpoint = format!("http://{}", mock_s3.addr);

    // 1. Direct S3Storage optimistic ETag CAS verification (`If-None-Match` + `If-Match`)
    let s3_direct = S3Storage::new(S3Config {
        bucket: "syntra-prod-bucket".to_string(),
        prefix: "cas_unit".to_string(),
        endpoint: endpoint.clone(),
        region: "us-east-1".to_string(),
        access_key: "AKIA_TEST_KEY".to_string(),
        secret_key: "SECRET_TEST_KEY".to_string(),
        session_token: None,
    })
    .expect("construct S3Storage");

    let etag1 = s3_direct
        .put_if_match("_meta/lock.json", b"v1", "application/json", None)
        .expect("initial conditional create must succeed");
    // Duplicate create-if-absent must conflict (412 -> "CAS conflict:")
    let dup_err = s3_direct
        .put_if_match("_meta/lock.json", b"v1_dup", "application/json", None)
        .expect_err("duplicate If-None-Match:* must fail");
    assert!(dup_err.contains("CAS conflict"), "got: {dup_err}");
    // Stale ETag update must conflict
    let stale_err = s3_direct
        .put_if_match(
            "_meta/lock.json",
            b"v2",
            "application/json",
            Some("\"stale\""),
        )
        .expect_err("stale If-Match must fail");
    assert!(stale_err.contains("CAS conflict"), "got: {stale_err}");
    // Matching ETag update succeeds
    let etag2 = s3_direct
        .put_if_match("_meta/lock.json", b"v2", "application/json", Some(&etag1))
        .expect("matching ETag CAS update must succeed");
    assert_ne!(etag1, etag2);

    // 2. Full Syntra Registry server backed by `s3://syntra-prod-bucket/reg`
    std::env::set_var("SYNTRA_S3_ACCESS_KEY", "AKIA_TEST_KEY");
    std::env::set_var("SYNTRA_S3_SECRET_KEY", "SECRET_TEST_KEY");
    let mut reg_server = spawn_registry_server_managed(RegistryServerConfig {
        storage_uri: Some("s3://syntra-prod-bucket/reg".to_string()),
        s3_endpoint: Some(endpoint),
        s3_region: Some("us-east-1".to_string()),
        bind_addr: "127.0.0.1:0".to_string(),
        auth_token: Some("s3_admin_tok".to_string()),
        ..Default::default()
    })
    .expect("spawn S3-backed registry server");
    let reg_url = format!("http://{}", reg_server.addr);

    // Health check hits S3 bucket HEAD with SigV4
    let hz = send_raw_http(reg_server.addr, "GET", "/healthz", &[]);
    assert_eq!(hz.status, 200);

    // Publish `@cloud/storage_pkg@1.0.0` into S3-backed registry
    write_pkg(&pkg_dir, "@cloud/storage_pkg", "1.0.0", 77);
    let pub_out = Command::new(syn_bin())
        .args([
            "publish",
            "--registry",
            &reg_url,
            "--sign-key",
            key_file.to_str().unwrap(),
            "--token",
            "s3_admin_tok",
        ])
        .current_dir(&pkg_dir)
        .output()
        .expect("publish to S3 registry");
    assert!(
        pub_out.status.success(),
        "publish to S3 registry failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&pub_out.stdout),
        String::from_utf8_lossy(&pub_out.stderr)
    );

    // Install & execute in consumer project directly from S3-backed registry!
    fs::create_dir_all(consumer_dir.join("src")).unwrap();
    fs::write(
        consumer_dir.join("Package.syn"),
        "package Config {\n    name = \"s3_consumer\"\n    version = \"0.1.0\"\n    dependencies = [\n        Dependency.version(\"@cloud/storage_pkg\", \"^1.0.0\")\n    ]\n}\n",
    )
    .unwrap();
    fs::write(
        consumer_dir.join("src/main.syn"),
        "import \"@cloud/storage_pkg\";\nfunc main(): int { return sdkValue(); }\n",
    )
    .unwrap();

    let inst_out = Command::new(syn_bin())
        .args([
            "install",
            "--registry",
            &reg_url,
            "--expected-signer",
            &pub_hex,
        ])
        .env("SYNTRA_PACKAGE_CACHE_DIR", &cache_dir)
        .current_dir(&consumer_dir)
        .output()
        .expect("install from S3 registry");
    assert!(
        inst_out.status.success(),
        "install from S3 registry failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&inst_out.stdout),
        String::from_utf8_lossy(&inst_out.stderr)
    );

    let run_out = Command::new(syn_bin())
        .args(["run"])
        .current_dir(&consumer_dir)
        .output()
        .expect("run s3_consumer");
    assert!(run_out.status.success());
    assert!(
        String::from_utf8_lossy(&run_out.stdout).contains("77"),
        "expected return 77 from @cloud/storage_pkg"
    );

    assert!(
        mock_s3.sigv4_verified_count.load(Ordering::Relaxed) >= 10,
        "expected >= 10 verified AWS SigV4 requests to mock S3"
    );

    reg_server.shutdown();
    mock_s3.shutdown();
    let _ = fs::remove_dir_all(&root);
}
