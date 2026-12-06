use std::fs;
#[cfg(unix)]
use std::io::{BufRead, BufReader, Read, Write};
#[cfg(unix)]
use std::net::TcpListener;
#[cfg(unix)]
use std::os::fd::OwnedFd;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
#[cfg(unix)]
use std::process::{Child, Stdio};
#[cfg(unix)]
use std::thread;
#[cfg(unix)]
use std::time::Duration;
use std::time::{SystemTime, UNIX_EPOCH};
#[cfg(unix)]
use syntra_cli::mail::verify_smtp_relay_with_transport;
#[cfg(unix)]
use syntra_runtime::tls::TlsTcpStream;

fn syn_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_syn"))
}

fn unique_temp_dir(prefix: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("{prefix}_{}_{}", std::process::id(), nonce));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[cfg(unix)]
fn copy_stdlib_into(dst_root: &Path) {
    let src_stdlib = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("stdlib");
    let dst_stdlib = dst_root.join("stdlib");
    fs::create_dir_all(&dst_stdlib).expect("create dst stdlib");
    for entry in fs::read_dir(&src_stdlib).expect("read stdlib") {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("syn") {
            let name = entry.file_name();
            fs::copy(&path, dst_stdlib.join(name)).expect("copy stdlib module");
        }
    }
}

#[cfg(unix)]
struct ChildGuard(Child);

#[cfg(unix)]
impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(unix)]
fn generate_ca_and_server_certs(dir: &Path) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    let ca_key = dir.join("ca.key");
    let ca_pem = dir.join("ca.pem");
    let rogue_key = dir.join("rogue_ca.key");
    let rogue_pem = dir.join("rogue_ca.pem");
    let srv_key = dir.join("server.key");
    let srv_csr = dir.join("server.csr");
    let srv_pem = dir.join("server.pem");
    let ext_cfg = dir.join("san.cnf");

    fs::write(
        &ext_cfg,
        "basicConstraints=CA:FALSE\nkeyUsage=digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\nsubjectAltName=DNS:localhost\n",
    )
    .unwrap();

    assert!(Command::new("openssl")
        .args(["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout"])
        .arg(&ca_key)
        .arg("-out")
        .arg(&ca_pem)
        .args(["-days", "2", "-subj", "/CN=Syntra Test CA"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("openssl gen CA")
        .success());

    assert!(Command::new("openssl")
        .args(["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout"])
        .arg(&rogue_key)
        .arg("-out")
        .arg(&rogue_pem)
        .args(["-days", "2", "-subj", "/CN=Untrusted Rogue CA"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("openssl gen rogue CA")
        .success());

    assert!(Command::new("openssl")
        .args(["req", "-newkey", "rsa:2048", "-nodes", "-keyout"])
        .arg(&srv_key)
        .arg("-out")
        .arg(&srv_csr)
        .args(["-subj", "/CN=localhost"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("openssl gen server CSR")
        .success());

    assert!(Command::new("openssl")
        .args(["x509", "-req", "-in"])
        .arg(&srv_csr)
        .arg("-CA")
        .arg(&ca_pem)
        .arg("-CAkey")
        .arg(&ca_key)
        .args(["-CAcreateserial", "-out"])
        .arg(&srv_pem)
        .args(["-days", "2", "-extfile"])
        .arg(&ext_cfg)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("openssl sign server cert")
        .success());

    (ca_pem, rogue_pem, srv_pem, srv_key)
}

#[cfg(unix)]
fn spawn_tls_http_pair_server(srv_pem: &Path, srv_key: &Path) -> (UnixStream, ChildGuard) {
    let (client_sock, srv_sock) = UnixStream::pair().expect("unix socketpair");
    let _ = client_sock.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = client_sock.set_write_timeout(Some(Duration::from_secs(10)));
    let srv_fd: OwnedFd = srv_sock.into();
    let py = r#"import os, socket, ssl, sys
ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
ctx.load_cert_chain(sys.argv[1], sys.argv[2])
s = socket.fromfd(0, socket.AF_UNIX, socket.SOCK_STREAM)
s.settimeout(5.0)
os.close(0)
try:
    with ctx.wrap_socket(s, server_side=True) as tls:
        if tls.recv(4096):
            tls.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK")
            try:
                tls.unwrap()
            except OSError:
                pass
except OSError:
    pass
"#;
    let child = Command::new("python3")
        .args(["-c", py])
        .arg(srv_pem)
        .arg(srv_key)
        .stdin(Stdio::from(srv_fd))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn python TLS HTTP pair server");
    (client_sock, ChildGuard(child))
}

#[cfg(unix)]
fn spawn_smtp_starttls_pair_server(srv_pem: &Path, srv_key: &Path) -> (UnixStream, ChildGuard) {
    let (client_sock, srv_sock) = UnixStream::pair().expect("unix socketpair");
    let _ = client_sock.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = client_sock.set_write_timeout(Some(Duration::from_secs(10)));
    let srv_fd: OwnedFd = srv_sock.into();
    let py = r#"import os, socket, ssl, sys
ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
ctx.load_cert_chain(sys.argv[1], sys.argv[2])
s = socket.fromfd(0, socket.AF_UNIX, socket.SOCK_STREAM)
os.close(0)
def readline(sock):
    buf = bytearray()
    while True:
        b = sock.recv(1)
        if not b:
            return b""
        buf.extend(b)
        if b == b"\n":
            return bytes(buf)
try:
    s.sendall(b"220 localhost ESMTP\r\n")
    upgraded = False
    conn = s
    while True:
        line = readline(conn)
        if not line:
            break
        upper = line.upper()
        if upper.startswith(b"EHLO"):
            if not upgraded:
                conn.sendall(b"250-localhost\r\n250 STARTTLS\r\n")
            else:
                conn.sendall(b"250-localhost\r\n250 AUTH PLAIN\r\n")
        elif upper.startswith(b"STARTTLS") and not upgraded:
            conn.sendall(b"220 Ready to start TLS\r\n")
            conn = ctx.wrap_socket(s, server_side=True)
            upgraded = True
        elif upper.startswith(b"AUTH PLAIN") and upgraded:
            conn.sendall(b"235 Authentication successful\r\n")
        elif upper.startswith(b"QUIT"):
            conn.sendall(b"221 Bye\r\n")
            break
        else:
            conn.sendall(b"500 Unsupported\r\n")
except OSError:
    pass
"#;
    let child = Command::new("python3")
        .args(["-c", py])
        .arg(srv_pem)
        .arg(srv_key)
        .stdin(Stdio::from(srv_fd))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn python SMTP STARTTLS pair server");
    (client_sock, ChildGuard(child))
}

#[cfg(unix)]
#[test]
fn test_verified_tls_https_parity_and_rejection() {
    let tmp = unique_temp_dir("syntra_verified_tls_http");
    copy_stdlib_into(&tmp);
    let (ca_pem, rogue_pem, srv_pem, srv_key) = generate_ca_and_server_certs(&tmp);

    // 1. Offline sandbox-safe verified TLS test via AF_UNIX socketpair + Security.framework / OpenSSL
    // Valid CA + matching SAN (`localhost`) must succeed and return HTTP 200.
    let (s_ok, _guard_ok) = spawn_tls_http_pair_server(&srv_pem, &srv_key);
    let mut tls_ok = TlsTcpStream::upgrade_fd(s_ok.into(), "localhost", Some(&ca_pem))
        .expect("verified TLS handshake should succeed for matching localhost + CA");
    tls_ok
        .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .unwrap();
    let _ = tls_ok.flush();
    let mut resp = String::new();
    tls_ok
        .read_to_string(&mut resp)
        .expect("clean TLS EOF after close_notify");
    assert!(
        resp.contains("HTTP/1.1 200 OK") || resp.contains("200"),
        "expected HTTP 200 over verified TLS, got:\n{resp}"
    );
    drop(tls_ok);
    drop(_guard_ok);

    // Hostname mismatch (`wrong.example.test` vs SAN `DNS:localhost`) must fail closed.
    let (s_bad_host, _guard_host) = spawn_tls_http_pair_server(&srv_pem, &srv_key);
    assert!(
        TlsTcpStream::upgrade_fd(s_bad_host.into(), "wrong.example.test", Some(&ca_pem)).is_err(),
        "hostname mismatch must fail closed"
    );
    drop(_guard_host);

    // Untrusted rogue CA must fail closed.
    let (s_bad_ca, _guard_ca) = spawn_tls_http_pair_server(&srv_pem, &srv_key);
    assert!(
        TlsTcpStream::upgrade_fd(s_bad_ca.into(), "localhost", Some(&rogue_pem)).is_err(),
        "untrusted CA must fail closed"
    );
    drop(_guard_ca);

    // 2. Verify Syntra source checking + native linking (including Security/CoreFoundation or libdl)
    // and execute live TCP differential parity whenever outbound loopback TCP is permitted.
    let syn = syn_bin();
    let src_path = tmp.join("tls_client_parity.syn");
    let ca_str = ca_pem.to_string_lossy().replace('\\', "\\\\");
    let rogue_str = rogue_pem.to_string_lossy().replace('\\', "\\\\");

    let tcp_port = TcpListener::bind("127.0.0.1:0")
        .ok()
        .map(|l| l.local_addr().unwrap().port())
        .unwrap_or(8443);

    fs::write(
        &src_path,
        format!(
            r#"import "http";

func main(): int {{
    HttpResponse okRes = HttpClient.requestTlsWithCa("GET", "localhost", {tcp_port}, "/", "", "", "{ca_str}");
    if (okRes.statusCode != 200) {{
        return 10;
    }}

    int caught = 0;
    try {{
        HttpClient.requestTlsWithCa("GET", "127.0.0.1", {tcp_port}, "/", "", "", "{ca_str}");
    }} catch (e) {{
        caught = caught + 1;
    }}
    try {{
        HttpClient.requestTlsWithCa("GET", "localhost", {tcp_port}, "/", "", "", "{rogue_str}");
    }} catch (e) {{
        caught = caught + 1;
    }}

    if (caught != 2) {{
        return 11;
    }}
    println("TLS_HTTP_PARITY_OK");
    return 42;
}}
"#
        ),
    )
    .unwrap();

    let bin_path = tmp.join("tls_client_bin");
    let build_out = Command::new(&syn)
        .arg("build")
        .arg(&src_path)
        .arg("-o")
        .arg(&bin_path)
        .current_dir(&tmp)
        .output()
        .expect("build native tls binary");
    assert!(
        build_out.status.success(),
        "native build with verified TLS linkage failed:\n{}",
        String::from_utf8_lossy(&build_out.stderr)
    );

    // Only attempt live TCP connections if sandbox permits loopback connect() (`!PermissionDenied`).
    let can_connect_loopback = TcpListener::bind("127.0.0.1:0")
        .and_then(|l| {
            let port = l.local_addr()?.port();
            let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let done_srv = std::sync::Arc::clone(&done);
            let _ = l.set_nonblocking(true);
            let j = thread::spawn(move || {
                while !done_srv.load(std::sync::atomic::Ordering::SeqCst) {
                    match l.accept() {
                        Ok(_) => break,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            });
            let r = std::net::TcpStream::connect(("127.0.0.1", port));
            done.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = j.join();
            r
        })
        .is_ok();

    if can_connect_loopback {
        let tcp_py = r#"import socket, ssl, sys
ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
ctx.load_cert_chain(sys.argv[2], sys.argv[3])
srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
srv.bind(("127.0.0.1", int(sys.argv[1])))
srv.listen(8)
print("READY", flush=True)
while True:
    conn, _ = srv.accept()
    with conn:
        conn.settimeout(5.0)
        try:
            with ctx.wrap_socket(conn, server_side=True) as tls:
                if tls.recv(4096):
                    tls.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK")
                    try:
                        tls.unwrap()
                    except OSError:
                        pass
        except OSError:
            pass
"#;
        let mut tcp_srv = Command::new("python3")
            .args(["-c", tcp_py])
            .arg(tcp_port.to_string())
            .arg(&srv_pem)
            .arg(&srv_key)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn python TLS TCP server");
        let mut ready = String::new();
        let _ = BufReader::new(tcp_srv.stdout.take().unwrap()).read_line(&mut ready);
        let _tcp_guard = ChildGuard(tcp_srv);

        let interp_out = Command::new(&syn)
            .arg("run")
            .arg(&src_path)
            .current_dir(&tmp)
            .output()
            .expect("run tls interp");
        let interp_stdout = String::from_utf8_lossy(&interp_out.stdout);
        assert!(
            interp_out.status.success()
                && interp_stdout.contains("TLS_HTTP_PARITY_OK\n")
                && interp_stdout.contains("[Program exited with code: 42]"),
            "interp TLS test failed:\nstdout={interp_stdout}\nstderr={}",
            String::from_utf8_lossy(&interp_out.stderr)
        );
        let native_out = Command::new(&bin_path)
            .current_dir(&tmp)
            .output()
            .expect("run native tls binary");
        assert_eq!(native_out.status.code(), Some(42));
        assert_eq!(
            String::from_utf8_lossy(&native_out.stdout),
            "TLS_HTTP_PARITY_OK\n"
        );
    }

    let _ = fs::remove_dir_all(&tmp);
}

#[cfg(unix)]
#[test]
fn test_cli_mail_verify_starttls_and_fail_closed() {
    let Ok(listener) = TcpListener::bind("127.0.0.1:0") else {
        return;
    };
    let plain_port = listener.local_addr().unwrap().port();

    // 1. Mock SMTP server WITHOUT STARTTLS: CLI must refuse authentication & fail closed
    let saw_auth = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let saw_auth_srv = std::sync::Arc::clone(&saw_auth);
    let stop_srv = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_srv_flag = std::sync::Arc::clone(&stop_srv);
    let _ = listener.set_nonblocking(true);
    let srv_thread = thread::spawn(move || {
        while !stop_srv_flag.load(std::sync::atomic::Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.write_all(b"220 mock-smtp.local ESMTP\r\n");
                    let _ = stream.flush();
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut line = String::new();
                    while reader.read_line(&mut line).unwrap_or(0) > 0 {
                        let upper = line.to_ascii_uppercase();
                        if upper.starts_with("EHLO") {
                            let _ = stream.write_all(b"250-mock-smtp.local\r\n250 PIPELINING\r\n");
                            let _ = stream.flush();
                        } else if upper.starts_with("AUTH") {
                            saw_auth_srv.store(true, std::sync::atomic::Ordering::SeqCst);
                            let _ = stream.write_all(b"235 OK\r\n");
                            break;
                        } else {
                            break;
                        }
                        line.clear();
                    }
                    break;
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });

    let syn = syn_bin();
    let missing_stls = Command::new(&syn)
        .args([
            "mail",
            "verify",
            "--host",
            "127.0.0.1",
            "--port",
            &plain_port.to_string(),
            "--user",
            "alice",
            "--pass",
            "secret-never-sent",
        ])
        .output()
        .expect("run syn mail verify without STARTTLS");
    stop_srv.store(true, std::sync::atomic::Ordering::SeqCst);
    let _ = srv_thread.join();
    assert!(!missing_stls.status.success());
    assert!(
        !saw_auth.load(std::sync::atomic::Ordering::SeqCst),
        "credentials must NEVER be transmitted when STARTTLS is unavailable"
    );

    // Also test in-process missing-STARTTLS via socketpair (runs even if loopback TCP connect is blocked)
    let (client_pair, mut srv_pair) = UnixStream::pair().expect("unix socketpair");
    let saw_auth_pair = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let saw_auth_pair_srv = std::sync::Arc::clone(&saw_auth_pair);
    let pair_srv = thread::spawn(move || {
        let _ = srv_pair.write_all(b"220 mock.local ESMTP\r\n");
        let _ = srv_pair.flush();
        let mut reader = BufReader::new(srv_pair.try_clone().unwrap());
        let mut line = String::new();
        while reader.read_line(&mut line).unwrap_or(0) > 0 {
            let upper = line.to_ascii_uppercase();
            if upper.starts_with("EHLO") {
                let _ = srv_pair.write_all(b"250-mock.local\r\n250 PIPELINING\r\n");
                let _ = srv_pair.flush();
            } else if upper.starts_with("AUTH") {
                saw_auth_pair_srv.store(true, std::sync::atomic::Ordering::SeqCst);
                break;
            } else {
                break;
            }
            line.clear();
        }
    });
    let res_no_stls = verify_smtp_relay_with_transport(
        client_pair,
        "localhost",
        587,
        Some("alice"),
        Some("secret"),
        |s| TlsTcpStream::upgrade_fd(s.into(), "localhost", None),
    );
    let _ = pair_srv.join();
    assert!(res_no_stls.is_err());
    assert!(!saw_auth_pair.load(std::sync::atomic::Ordering::SeqCst));

    // 2. Real STARTTLS SMTP server via AF_UNIX socketpair + Python OpenSSL TLS server
    let tmp = unique_temp_dir("syntra_mail_starttls");
    let (ca_pem, rogue_pem, srv_pem, srv_key) = generate_ca_and_server_certs(&tmp);
    let (s1, _guard1) = spawn_smtp_starttls_pair_server(&srv_pem, &srv_key);
    let rogue_res = verify_smtp_relay_with_transport(
        s1,
        "localhost",
        587,
        Some("alice"),
        Some("s3cr3t"),
        |sock| TlsTcpStream::upgrade_fd(sock.into(), "localhost", Some(&rogue_pem)),
    );
    drop(_guard1);
    assert!(rogue_res.is_err(), "untrusted rogue CA must fail closed");

    let (s2, _guard2) = spawn_smtp_starttls_pair_server(&srv_pem, &srv_key);
    let valid_res = verify_smtp_relay_with_transport(
        s2,
        "localhost",
        587,
        Some("alice"),
        Some("s3cr3t"),
        |sock| TlsTcpStream::upgrade_fd(sock.into(), "localhost", Some(&ca_pem)),
    );
    drop(_guard2);
    assert!(
        valid_res.is_ok(),
        "valid CA + matching localhost + STARTTLS AUTH must succeed: {valid_res:?}"
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[cfg(unix)]
#[test]
fn test_stdlib_email_tls_guards_and_provider_headers_parity() {
    let syn = syn_bin();
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let guard_example = repo_root.join("examples/email_tls_guard_test.syn");
    let email_example = repo_root.join("examples/email_test.syn");
    let tmp = unique_temp_dir("syntra_email_guard_bin");
    copy_stdlib_into(&tmp);
    let tmp_guard = tmp.join("email_tls_guard_test.syn");
    fs::copy(&guard_example, &tmp_guard).unwrap();
    let bin = tmp.join("email_tls_guard_bin");

    // 1. Interpreter + Native parity for examples/email_tls_guard_test.syn
    let run_guard = Command::new(&syn)
        .arg("run")
        .arg(&tmp_guard)
        .current_dir(&tmp)
        .output()
        .expect("run email_tls_guard_test.syn");
    let run_stdout = String::from_utf8_lossy(&run_guard.stdout);
    assert!(
        run_guard.status.success()
            && run_stdout.contains("HTTPS_EMAIL_TLS_GUARD_PASSED\n")
            && run_stdout.contains("[Program exited with code: 42]"),
        "email_tls_guard_test.syn failed in interpreter:\nstdout={run_stdout}\nstderr={}",
        String::from_utf8_lossy(&run_guard.stderr)
    );

    let build_guard = Command::new(&syn)
        .arg("build")
        .arg(&tmp_guard)
        .arg("-o")
        .arg(&bin)
        .current_dir(&tmp)
        .output()
        .expect("build email_tls_guard_test.syn");
    assert!(
        build_guard.status.success(),
        "build email_tls_guard_test.syn failed:\n{}",
        String::from_utf8_lossy(&build_guard.stderr)
    );

    let bin_out = Command::new(&bin)
        .current_dir(&tmp)
        .output()
        .expect("run native email_tls_guard_bin");
    assert_eq!(bin_out.status.code(), Some(42));
    assert_eq!(
        String::from_utf8_lossy(&bin_out.stdout),
        "HTTPS_EMAIL_TLS_GUARD_PASSED\n"
    );

    // 2. Interpreter check + compile of examples/email_test.syn (offline MIME/DKIM/Webhook)
    let run_email = Command::new(&syn)
        .arg("run")
        .arg(&email_example)
        .current_dir(&repo_root)
        .output()
        .expect("run email_test.syn");
    assert!(
        run_email.status.success(),
        "email_test.syn failed:\n{}",
        String::from_utf8_lossy(&run_email.stderr)
    );

    // 3. Verify SmtpTransport & ResendTransport compile cleanly to native code (TcpStream.startTls linkage)
    copy_stdlib_into(&tmp);
    let smoke_src = tmp.join("smtp_cloud_smoke.syn");
    let smoke_bin = tmp.join("smtp_cloud_smoke");
    fs::write(
        &smoke_src,
        r#"import "email";

func main(): int {
    SmtpTransport smtp = SmtpTransport.of("localhost", 587, "alice", "s3cr3t");
    if (smtp.host != "localhost" || smtp.verify()) {
        return 1;
    }
    ResendTransport resend = ResendTransport.of("re_test_token").withEndpoint("localhost", 8443, "");
    if (resend.endpointPort != 8443) {
        return 2;
    }
    return 0;
}
"#,
    )
    .unwrap();
    let smoke_check = Command::new(&syn)
        .arg("check")
        .arg(&smoke_src)
        .current_dir(&tmp)
        .output()
        .expect("check smtp/cloud smoke");
    assert!(
        smoke_check.status.success(),
        "check smtp/cloud smoke failed:\n{}",
        String::from_utf8_lossy(&smoke_check.stderr)
    );
    let smoke_build = Command::new(&syn)
        .arg("build")
        .arg(&smoke_src)
        .arg("-o")
        .arg(&smoke_bin)
        .current_dir(&tmp)
        .output()
        .expect("build smtp/cloud smoke");
    assert!(
        smoke_build.status.success(),
        "build smtp/cloud smoke failed:\n{}",
        String::from_utf8_lossy(&smoke_build.stderr)
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn cli_strict_memory_domains_enforced_in_check_run_and_build() {
    let syn = syn_bin();
    let tmp = unique_temp_dir("syntra_cli_strict_domains");
    let src_dir = tmp.join("src");
    fs::create_dir_all(&src_dir).unwrap();

    fs::write(
        tmp.join("Package.syn"),
        r#"package Config {
    name = "strict_domains_app"
    version = "0.1.0"
    build {
        memory_domains = "strict"
    }
}
"#,
    )
    .unwrap();

    // Safe scoped arena passes `syn check` and `syn run`.
    let safe_src = src_dir.join("safe.syn");
    fs::write(
        &safe_src,
        r#"func main(): int {
    Arena a = Arena.create(128);
    int p = a.alloc(16);
    int s = a.allocatedBytes();
    a.destroy();
    return 0;
}
"#,
    )
    .unwrap();
    let check_ok = Command::new(&syn)
        .args(["check", safe_src.to_str().unwrap()])
        .current_dir(&tmp)
        .output()
        .expect("run syn check safe");
    assert!(
        check_ok.status.success(),
        "safe scoped arena should pass under strict mode:\n{}",
        String::from_utf8_lossy(&check_ok.stderr)
    );

    // Use-after-reset / arena escape is rejected in check, run, and build.
    let bad_src = src_dir.join("bad.syn");
    fs::write(
        &bad_src,
        r#"func main(): int {
    Arena a = Arena.create(128);
    int ptr = a.alloc(16);
    a.reset();
    int stale = ptr;
    a.destroy();
    return 0;
}
"#,
    )
    .unwrap();

    for args in [
        vec!["check", bad_src.to_str().unwrap()],
        vec!["run", bad_src.to_str().unwrap()],
        vec!["build", bad_src.to_str().unwrap()],
    ] {
        let out = Command::new(&syn)
            .args(&args)
            .current_dir(&tmp)
            .output()
            .expect("run strict domain negative CLI command");
        assert!(
            !out.status.success(),
            "`syn {}` must fail under strict memory domains",
            args.join(" ")
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("MEM-014") || stderr.contains("Memory-Domain"),
            "`syn {}` stderr missing strict domain error:\n{}",
            args.join(" "),
            stderr
        );
    }

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn cli_sar_flag_runs_hot_functions_with_live_cranelift_jit() {
    let syn = syn_bin();
    let tmp = unique_temp_dir("syntra_cli_sar_jit");
    let src = tmp.join("sar_hot.syn");
    fs::write(
        &src,
        r#"func fib_step(int n): int {
    int acc = 0;
    int i = 1;
    while i <= n {
        acc = acc + i;
        i = i + 1;
    }
    return acc;
}

func main(): int {
    int sum = 0;
    int round = 0;
    while round < 10 {
        sum = sum + fib_step(5);
        round = round + 1;
    }
    println("SAR_SUM=" + sum);
    return 0;
}
"#,
    )
    .unwrap();

    let out = Command::new(&syn)
        .args(["run", "--sar", src.to_str().unwrap()])
        .current_dir(&tmp)
        .output()
        .expect("run syn run --sar");
    assert!(
        out.status.success(),
        "`syn run --sar` failed:\nstderr: {}\nstdout: {}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("SAR_SUM=150"),
        "expected SAR_SUM=150 in stdout:\n{stdout}"
    );
    assert!(
        stdout.contains("Syntra Self-Adapting Runtime (SAR) Report"),
        "expected SAR report summary in stdout:\n{stdout}"
    );
    assert!(
        stdout.contains("SpecialisationActivated"),
        "expected live Cranelift SpecialisationActivated in stdout:\n{stdout}"
    );

    let _ = fs::remove_dir_all(&tmp);
}
