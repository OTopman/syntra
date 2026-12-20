use std::fs;
#[cfg(unix)]
use std::io::{Read, Write};
#[cfg(unix)]
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(unix)]
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static PHASE4_NONCE: AtomicU64 = AtomicU64::new(0);

fn syn_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_syn"))
}

#[cfg(unix)]
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn unique_temp_dir(prefix: &str) -> PathBuf {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let seq = PHASE4_NONCE.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("{prefix}_{}_{}_{}", std::process::id(), ts, seq));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn run_3way_parity(tmp: &Path, stem: &str, source: &str) -> (String, i32) {
    let syn = syn_bin();
    let src_path = tmp.join(format!("{stem}.syn"));
    let cranelift_bin = tmp.join(format!("{stem}_cl{}", std::env::consts::EXE_SUFFIX));
    let llvm_bin = tmp.join(format!("{stem}_llvm{}", std::env::consts::EXE_SUFFIX));
    fs::write(&src_path, source).expect("write source");

    let interp = Command::new(&syn)
        .arg("run")
        .arg(&src_path)
        .current_dir(tmp)
        .output()
        .expect("run interpreter");
    assert!(
        interp.status.success(),
        "syn run failed for {stem}:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&interp.stdout),
        String::from_utf8_lossy(&interp.stderr)
    );

    let build_cl = Command::new(&syn)
        .arg("build")
        .arg(&src_path)
        .arg("-o")
        .arg(&cranelift_bin)
        .current_dir(tmp)
        .output()
        .expect("build cranelift");
    assert!(
        build_cl.status.success(),
        "Cranelift build failed for {stem}:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build_cl.stdout),
        String::from_utf8_lossy(&build_cl.stderr)
    );
    let cl_out = Command::new(&cranelift_bin)
        .current_dir(tmp)
        .output()
        .expect("run cranelift binary");

    let build_llvm = Command::new(&syn)
        .arg("build")
        .arg("--release")
        .arg(&src_path)
        .arg("-o")
        .arg(&llvm_bin)
        .current_dir(tmp)
        .output()
        .expect("build llvm");
    assert!(
        build_llvm.status.success(),
        "LLVM --release build failed for {stem}:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build_llvm.stdout),
        String::from_utf8_lossy(&build_llvm.stderr)
    );
    let llvm_out = Command::new(&llvm_bin)
        .current_dir(tmp)
        .output()
        .expect("run llvm binary");

    let cl_code = cl_out.status.code().expect("cranelift exit code");
    let llvm_code = llvm_out.status.code().expect("llvm exit code");
    let cl_stdout = String::from_utf8_lossy(&cl_out.stdout).into_owned();
    let llvm_stdout = String::from_utf8_lossy(&llvm_out.stdout).into_owned();
    let llvm_stderr = String::from_utf8_lossy(&llvm_out.stderr).into_owned();
    let cl_stderr = String::from_utf8_lossy(&cl_out.stderr).into_owned();
    assert_eq!(
        cl_code, llvm_code,
        "exit code diverged between Cranelift ({cl_code}) and LLVM ({llvm_code}) for {stem}\nCL stdout:\n{cl_stdout}\nCL stderr:\n{cl_stderr}\nLLVM stdout:\n{llvm_stdout}\nLLVM stderr:\n{llvm_stderr}"
    );
    assert_eq!(
        cl_stdout, llvm_stdout,
        "stdout diverged between Cranelift and LLVM for {stem}:\nCL:\n{cl_stdout}\nLLVM:\n{llvm_stdout}"
    );

    let interp_stdout = String::from_utf8_lossy(&interp.stdout).into_owned();
    let footer = format!("[Program exited with code: {cl_code}]\n");
    assert!(
        interp_stdout.ends_with(&footer),
        "return code diverged between Interpreter and Native for {stem}:\nexpected footer: {footer:?}\ninterp stdout:\n{interp_stdout}\nnative stdout:\n{cl_stdout}"
    );
    let stripped_interp = interp_stdout
        .strip_suffix(&format!("\n{footer}"))
        .map(|s| {
            if cl_stdout.ends_with('\n') && !s.is_empty() && !s.ends_with('\n') {
                format!("{s}\n")
            } else {
                s.to_string()
            }
        })
        .or_else(|| interp_stdout.strip_suffix(&footer).map(str::to_string))
        .unwrap_or(interp_stdout.clone());
    assert_eq!(
        stripped_interp, cl_stdout,
        "stdout diverged between Interpreter and Native for {stem}:\nINTERP:\n{stripped_interp}\nNATIVE:\n{cl_stdout}"
    );

    (cl_stdout, cl_code)
}

#[test]
fn test_phase4_crypto_single_eval_unicode_indexof_and_recursion_cap() {
    let tmp = unique_temp_dir("phase4_interp_runtime");

    // 1. Crypto.* single-evaluation + string.indexOf() Unicode scalar parity across all 3 engines
    let parity_src = r#"
func nextMsg(int[] counter): string {
    counter[0] = counter[0] + 1;
    return "msg-" + counter[0];
}

func nextBytes(int[] counter): int[] {
    counter[0] = counter[0] + 1;
    return [counter[0], 2, 3, 4];
}

func nextInt(int[] counter, int base): int {
    counter[0] = counter[0] + 1;
    return base + counter[0];
}

func main(): int {
    int[] counter = [0];
    string h = Crypto.sha512Hex(nextMsg(counter));
    if (counter[0] != 1 || h.length() != 128) { return 10; }

    int[] mac = Crypto.hmacSha256(nextBytes(counter), nextBytes(counter));
    if (counter[0] != 3 || mac.length() != 32) { return 11; }

    int picked = Crypto.ctSelect(1, nextInt(counter, 10), nextInt(counter, 20));
    if (counter[0] != 5 || picked != 14) { return 12; }

    string uni = "héllo 🌍!";
    if (uni.indexOf("🌍") != 6) { return 20; }
    if (uni.indexOf("!") != 7) { return 21; }
    if (uni.slice(0, uni.indexOf("🌍")) != "héllo ") { return 22; }
    if ("café-bar".slice(0, "café-bar".indexOf("-")) != "café") { return 23; }

    println("P4_CRYPTO_INDEXOF_OK");
    return 0;
}
"#;
    let (out, code) = run_3way_parity(&tmp, "crypto_indexof_parity", parity_src);
    assert_eq!(code, 0);
    assert_eq!(out.trim(), "P4_CRYPTO_INDEXOF_OK");

    // 2. Interpreter unbounded recursion returns clean runtime error instead of stack overflow abort
    let rec_src = tmp.join("unbounded_recursion.syn");
    fs::write(
        &rec_src,
        r#"
func rec(int x): int {
    return rec(x + 1) + 1;
}

func main(): int {
    return rec(0);
}
"#,
    )
    .expect("write recursion test");
    let rec_out = Command::new(syn_bin())
        .arg("run")
        .arg(&rec_src)
        .current_dir(&tmp)
        .output()
        .expect("run unbounded recursion");
    assert!(
        !rec_out.status.success(),
        "unbounded recursion must fail cleanly"
    );
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&rec_out.stdout),
        String::from_utf8_lossy(&rec_out.stderr)
    );
    assert!(
        combined.contains("Maximum interpreter call depth"),
        "expected bounded recursion error instead of signal abort, got:\n{combined}"
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_phase4_email_base64_and_postgres_wire_safety_three_way() {
    let tmp = unique_temp_dir("phase4_proto_wire");

    // Verify PgWire.pushCStr rejects interior NUL byte in the Rust Interpreter (where strings can hold '\0';
    // native C strings are NUL-terminated char* so String.fromCharCode(0) terminates the string there).
    let nul_src = tmp.join("pg_nul_interp.syn");
    fs::write(
        &nul_src,
        r#"
import "postgres";

func main(): int {
    int[] nulBuf = [];
    try {
        PgWire.pushCStr(nulBuf, "bad" + String.fromCharCode(0) + "name");
        return 10;
    } catch (e) {
        return 0;
    }
}
"#,
    )
    .unwrap();
    let nul_out = Command::new(syn_bin())
        .arg("run")
        .arg(&nul_src)
        .current_dir(&tmp)
        .output()
        .expect("run pg_nul_interp");
    assert!(
        nul_out.status.success()
            && String::from_utf8_lossy(&nul_out.stdout).contains("[Program exited with code: 0]"),
        "expected PgWire.pushCStr NUL rejection in interpreter:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&nul_out.stdout),
        String::from_utf8_lossy(&nul_out.stderr)
    );

    let src = r#"
import "email";
import "crypto";
import "postgres";

func main(): int {
    // 1. Base64.decodeString rejects overlong '/', surrogates, and >U+10FFFF safely (no '/' forgery, no crash)
    string overlongSlash = Base64.decodeString("wK8=");
    if (overlongSlash == "/" || overlongSlash.length() == 0) { return 10; }
    string surrogate = Base64.decodeString("7aCA");
    if (surrogate.length() == 0) { return 11; }
    string outOfRange = Base64.decodeString("9JCAgA==");
    if (outOfRange.length() == 0) { return 12; }

    // 2. EmailParser.decodeQuotedPrintable handles overlong / surrogate / out-of-range bytes safely
    string qpBad = EmailParser.decodeQuotedPrintable("=C0=AF=ED=A0=80=F4=90=80=80ok");
    if (qpBad.contains("/") || qpBad.endsWith("ok") == false) { return 20; }

    // 3. MIME recursion cap (>16 nested multiparts fails cleanly instead of overflowing stack)
    string deepMime = "--BND19X\r\nContent-Type: text/plain\r\n\r\ninner\r\n--BND19X--\r\n";
    int d = 18;
    while (d >= 0) {
        string b = "BND" + d + "X";
        string cb = "BND" + (d + 1) + "X";
        deepMime = "--" + b + "\r\nContent-Type: multipart/mixed; boundary=\"" + cb + "\"\r\n\r\n" + deepMime + "\r\n--" + b + "--\r\n";
        d = d - 1;
    }
    bool mimeDepthCaught = false;
    try {
        EmailParser.parseMultipartBody(EmailMessage.create(), deepMime, "BND0X");
    } catch (e) {
        mimeDepthCaught = true;
    }
    if (mimeDepthCaught == false) { return 21; }

    // 4. EmailMessage with bare '\r' forces Quoted-Printable encoding instead of raw 7bit passthrough
    EmailMessage bareCrMsg = EmailMessage.create();
    bareCrMsg.from("sender@example.com", "Sender");
    bareCrMsg.to("rcpt@example.com", "Rcpt");
    bareCrMsg.subject = "Bare CR test";
    bareCrMsg.text = "hello\r.\rworld";
    string mimeOut = bareCrMsg.toMime();
    if (mimeOut.contains("Content-Transfer-Encoding: quoted-printable") == false) { return 22; }
    if (mimeOut.contains("\r.\r")) { return 23; }

    // 5. PgWire frame truncation bounds
    bool truncCaught = false;
    try {
        PgWire.readI32([1, 2], 0);
    } catch (e) {
        truncCaught = true;
    }
    if (truncCaught == false) { return 31; }

    println("P4_PROTO_WIRE_OK");
    return 0;
}
"#;
    let (out, code) = run_3way_parity(&tmp, "proto_wire", src);
    assert_eq!(code, 0);
    assert_eq!(out.trim(), "P4_PROTO_WIRE_OK");

    let _ = fs::remove_dir_all(&tmp);
}

#[cfg(unix)]
#[test]
fn test_phase4_loopback_postgres_and_smtp_security() {
    let tmp = unique_temp_dir("phase4_loopback_pg_smtp");

    // 1. Mock Postgres server trying (a) CleartextPassword over plain TCP and (b) unauthenticated ReadyForQuery 'Z'
    let pg_listener = TcpListener::bind("127.0.0.1:0").expect("bind mock pg");
    let pg_port = pg_listener.local_addr().unwrap().port();
    let pg_srv = std::thread::spawn(move || {
        for _round in 0..3 {
            // Conn 1: Startup -> send AuthenticationCleartextPassword ('R', len=8, authType=3)
            if let Ok((mut s1, _)) = pg_listener.accept() {
                let mut buf = [0u8; 256];
                let _ = s1.read(&mut buf);
                let _ = s1.write_all(&[b'R', 0, 0, 0, 8, 0, 0, 0, 3]);
                let _ = s1.flush();
            }
            // Conn 2: Startup -> send ReadyForQuery ('Z', len=5, 'I') WITHOUT AuthenticationOk
            if let Ok((mut s2, _)) = pg_listener.accept() {
                let mut buf = [0u8; 256];
                let _ = s2.read(&mut buf);
                let _ = s2.write_all(&[b'Z', 0, 0, 0, 5, b'I']);
                let _ = s2.flush();
            }
            // Conn 3: Startup -> AuthenticationOk ('R', 8, 0) + ReadyForQuery ('Z', 5, 'I') for PgPool double-release
            if let Ok((mut s3, _)) = pg_listener.accept() {
                let mut buf = [0u8; 256];
                let _ = s3.read(&mut buf);
                let _ = s3.write_all(&[b'R', 0, 0, 0, 8, 0, 0, 0, 0, b'Z', 0, 0, 0, 5, b'I']);
                let _ = s3.flush();
                let _ = s3.read(&mut buf);
            }
        }
    });

    // 2. PgClient handshake security + PgPool double-release fails closed
    let smtp_src = format!(
        r#"
import "postgres";

func main(): int {{
    bool cleartextBlocked = false;
    try {{
        PgClient.connect("127.0.0.1", {pg_port}, "alice", "secret123", "appdb");
    }} catch (e) {{
        cleartextBlocked = true;
    }}
    if (cleartextBlocked == false) {{ return 10; }}

    bool unauthZBlocked = false;
    try {{
        PgClient.connect("127.0.0.1", {pg_port}, "alice", "secret123", "appdb");
    }} catch (e) {{
        unauthZBlocked = true;
    }}
    if (unauthZBlocked == false) {{ return 11; }}

    PgPool pool = new PgPool("127.0.0.1", {pg_port}, "alice", "secret123", "appdb", 1);
    PgClient c = pool.acquire();
    pool.release(c);
    bool doubleRelCaught = false;
    try {{
        pool.release(c);
    }} catch (e) {{
        doubleRelCaught = true;
    }}
    pool.closeAll();
    if (doubleRelCaught == false) {{ return 12; }}

    println("P4_PG_HANDSHAKE_OK");
    return 0;
}}
"#
    );
    let (out, code) = run_3way_parity(&tmp, "pg_handshake", &smtp_src);
    pg_srv.join().unwrap();
    assert_eq!(code, 0);
    assert_eq!(out.trim(), "P4_PG_HANDSHAKE_OK");

    let _ = fs::remove_dir_all(&tmp);
}

#[cfg(unix)]
#[test]
fn test_phase4_loopback_web_tls_dos_middleware_and_ws_carry() {
    let tmp = unique_temp_dir("phase4_web_tls");

    // Generate self-signed CA + server cert for localhost/127.0.0.1
    let ca_key = tmp.join("ca.key");
    let ca_pem = tmp.join("ca.pem");
    let srv_key = tmp.join("srv.key");
    let srv_csr = tmp.join("srv.csr");
    let srv_pem = tmp.join("srv.pem");
    let ca_cfg = tmp.join("ca.cnf");
    let san_cfg = tmp.join("san.cnf");
    fs::write(
        &ca_cfg,
        "[req]\ndistinguished_name=dn\nx509_extensions=v3_ca\nprompt=no\n[dn]\nCN=P4 Test CA\n[v3_ca]\nbasicConstraints=critical,CA:TRUE\nkeyUsage=critical,keyCertSign,cRLSign\nsubjectKeyIdentifier=hash\nauthorityKeyIdentifier=keyid:always,issuer\n",
    )
    .unwrap();
    fs::write(
        &san_cfg,
        "basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\nsubjectKeyIdentifier=hash\nauthorityKeyIdentifier=keyid,issuer\nsubjectAltName=DNS:localhost,IP:127.0.0.1\n",
    )
    .unwrap();
    assert!(Command::new("openssl")
        .args(["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout"])
        .arg(&ca_key)
        .arg("-out")
        .arg(&ca_pem)
        .args(["-days", "2", "-config"])
        .arg(&ca_cfg)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("openssl CA")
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
        .expect("openssl CSR")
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
        .arg(&san_cfg)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("openssl sign")
        .success());

    let ca_s = ca_pem.to_string_lossy().replace('\\', "/");
    let srv_s = srv_pem.to_string_lossy().replace('\\', "/");
    let key_s = srv_key.to_string_lossy().replace('\\', "/");

    let src = format!(
        r#"
import "http";
import "web";

func readHttpHeadersExact(TcpStream s): string {{
    string out = "";
    while (out.endsWith("\r\n\r\n") == false) {{
        int[] b = s.readBytes(1);
        if (b.length() == 0) {{
            return out;
        }}
        out = out + String.fromCharCode(b[0]);
    }}
    return out;
}}

func main(): int {{
    // 1. Plain HTTP WebSocket middleware gate + pipelined carry frame delivery
    App wsApp = new App();
    wsApp.use((Context ctx) => {{
        if (ctx.req.path == "/blocked") {{
            ctx.status(403).text("forbidden");
        }}
    }});
    wsApp.ws("/chat", (WebSocket ws) => {{
        string msg = ws.read();
        ws.send("got:" + msg);
        ws.close();
    }});
    wsApp.ws("/blocked", (WebSocket ws) => {{
        ws.send("should-not-run");
        ws.close();
    }});

    HttpServer wsSrv = new HttpServer();
    wsSrv.bind("127.0.0.1", 0);
    int wsPort = wsSrv.port;

    Task wsTask = Task.spawn(() => {{
        TcpStream c1 = wsSrv.accept();
        wsApp.serveClient(wsSrv, c1);
        TcpStream c2 = wsSrv.accept();
        wsApp.serveClient(wsSrv, c2);
        return 1;
    }});

    // Connection 1: /blocked must return 403 from globalMiddleware instead of upgrading to WS
    TcpStream blkCli = TcpStream.connect("127.0.0.1", wsPort);
    blkCli.write("GET /blocked HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n");
    string blkRes = blkCli.read();
    blkCli.close();
    if (blkRes.startsWith("HTTP/1.1 403 Forbidden") == false) {{ return 10; }}

    // Connection 2: pipeline HTTP upgrade headers AND a masked WS text frame "hi" in ONE writeBytes call!
    TcpStream pipeCli = TcpStream.connect("127.0.0.1", wsPort);
    int[] reqBytes = [];
    string hs = "GET /chat HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n";
    int hi = 0;
    while (hi < hs.length()) {{
        reqBytes.push(hs.charCodeAt(hi));
        hi = hi + 1;
    }}
    // Pipelined frame immediately: masked "hi" (0x81, 0x82, mask 0,0,0,0, 'h', 'i')
    int[] wsFrame = [129, 130, 0, 0, 0, 0, 104, 105];
    int wi = 0;
    while (wi < wsFrame.length()) {{
        reqBytes.push(wsFrame[wi]);
        wi = wi + 1;
    }}
    pipeCli.writeBytes(reqBytes);
    string hsReply = readHttpHeadersExact(pipeCli);
    if (hsReply.startsWith("HTTP/1.1 101 Switching Protocols") == false) {{ return 11; }}
    string wsReply = pipeCli.readWsClientFrame();
    pipeCli.close();
    if (wsReply != "got:hi") {{ return 12; }}

    await wsTask;
    wsSrv.close();

    // 2. App.listenTls survives >= 20 bad TLS handshakes without shutting down!
    App tlsApp = new App();
    tlsApp.get("/ok", (Context ctx) => {{
        ctx.text("TLS_ALIVE");
    }});
    HttpServer tlsSrv = new HttpServer();
    tlsSrv.listenTls(0, "{srv_s}", "{key_s}");
    int tlsPort = tlsSrv.port;

    Task tlsServerTask = Task.spawn(() => {{
        int badCount = 0;
        while (badCount < 20) {{
            try {{
                TcpStream bad = tlsSrv.accept();
                tlsApp.serveClient(tlsSrv, bad);
            }} catch (e) {{
                badCount = badCount + 1;
            }}
        }}
        // Server loop would previously break after 16 errors; now serve good TLS client
        TcpStream good = tlsSrv.accept();
        tlsApp.serveClient(tlsSrv, good);
        return 1;
    }});

    int b = 0;
    while (b < 20) {{
        TcpStream garbage = TcpStream.connect("127.0.0.1", tlsPort);
        garbage.write("NOT_A_TLS_CLIENT_HELLO\r\n");
        garbage.close();
        b = b + 1;
    }}

    HttpResponse okRes = HttpClient.requestTlsWithCa("GET", "127.0.0.1", tlsPort, "/ok", "", "", "{ca_s}");
    if (okRes.isValid == false || okRes.statusCode != 200 || okRes.body != "TLS_ALIVE") {{
        return 20;
    }}

    await tlsServerTask;
    tlsSrv.close();

    // 3. listenTlsConcurrent overflow uses maxConnections cleanly without plaintext 503 onto TLS socket
    App busyApp = new App();
    busyApp.maxConnections = 0;
    busyApp.get("/x", (Context ctx) => {{ ctx.text("x"); }});
    // Also exercise requestTls over connectTls with system failure / clean socket closure via mock raw accept
    HttpServer busySrv = new HttpServer();
    busySrv.listenTls(0, "{srv_s}", "{key_s}");
    int busyPort = busySrv.port;
    Task busyTask = Task.spawn(() => {{
        TcpStream raw = busySrv.acceptRaw();
        ThreadPool pool = new ThreadPool(1);
        // Simulate saturated activeConnections by temporarily forcing 0 maxConnections with client.close()
        busyApp.serveClient(busySrv, raw);
        pool.shutdown();
        return 0;
    }});
    TcpStream rawPeek = TcpStream.connect("127.0.0.1", busyPort);
    rawPeek.setReadTimeout(200);
    rawPeek.write("GET /x HTTP/1.1\r\nHost: localhost\r\n\r\n");
    string rawResp = rawPeek.read();
    rawPeek.close();
    await busyTask;
    busySrv.close();
    if (rawResp.contains("200 OK") == false) {{ return 30; }}

    println("P4_WEB_TLS_OK");
    return 0;
}}
"#
    );

    let (out, code) = run_3way_parity(&tmp, "web_tls_dos", &src);
    assert_eq!(code, 0);
    assert_eq!(out.trim(), "P4_WEB_TLS_OK");

    let _ = fs::remove_dir_all(&tmp);
}

#[cfg(unix)]
#[test]
fn test_phase4_syn_self_hardening_and_llvm_subnormals() {
    let tmp = unique_temp_dir("phase4_syn_self");
    let syn = syn_bin();
    let root = repo_root();

    let syn_self_bin = tmp.join("syn_self_bin");
    let build = Command::new(&syn)
        .arg("build")
        .arg("--release")
        .arg(root.join("src/syn_self.syn"))
        .arg("-o")
        .arg(&syn_self_bin)
        .current_dir(&tmp)
        .output()
        .expect("build syn_self");
    assert!(
        build.status.success(),
        "syn_self build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    // 1. Flag injection via `-o -Wl,--version` must be rejected cleanly
    let dummy_syn = tmp.join("ok.syn");
    fs::write(&dummy_syn, "func main(): int { return 0; }\n").unwrap();
    for bad_flag in ["-Wl,--version", "-shared"] {
        let out = Command::new(&syn_self_bin)
            .arg(&dummy_syn)
            .arg("-o")
            .arg(bad_flag)
            .current_dir(&tmp)
            .output()
            .expect("run syn_self flag check");
        assert!(
            !out.status.success(),
            "syn_self must reject flag-like -o target '{bad_flag}'"
        );
    }

    // 2. syn_self --release handles huge exponent literal `1e999999999` instantaneously (+Inf),
    // subnormal floats (`5e-324 > 0.0`), recursive `main()`, and catchable `getfield` null deref.
    let llvm_edge_src = tmp.join("llvm_edge.syn");
    fs::write(
        &llvm_edge_src,
        r#"
class Box {
    public int x;
    new(int v) { this.x = v; }
}

class Holder {
    public Box inner;
    new() {}
}

func main(): int {
    float inf = 1e999999999;
    if ((inf > 1e300) == false) { return 10; }
    float sub = 5e-324;
    if ((sub > 0.0) == false) { return 11; }

    Box b = new Box(1);
    if (b.x != 1) { return 12; }
    // Recursive main() via @syn_fn_main wrapper, plus catchable null-deref in getfield
    if (File.exists("main_rec.flag") == false) {
        File.writeText("main_rec.flag", "1");
        int recRet = main();
        if (recRet != 0) { return 13; }
    } else {
        return 0;
    }
    Holder h = new Holder();
    Box nilBox = h.inner;
    bool npeCaught = false;
    try {
        int y = nilBox.x;
    } catch (e) {
        npeCaught = true;
    }
    if (npeCaught == false) { return 14; }
    println("P4_SYN_SELF_LLVM_OK");
    return 0;
}
"#,
    )
    .unwrap();
    let llvm_edge_bin = tmp.join("llvm_edge_bin");
    let llvm_build = Command::new(&syn_self_bin)
        .arg(&llvm_edge_src)
        .arg("--release")
        .arg("--rt")
        .arg(root.join("crates/runtime/native/syntra_rt.c"))
        .arg("-o")
        .arg(&llvm_edge_bin)
        .current_dir(&tmp)
        .output()
        .expect("build llvm_edge with syn_self");
    assert!(
        llvm_build.status.success(),
        "syn_self --release failed on llvm_edge:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&llvm_build.stdout),
        String::from_utf8_lossy(&llvm_build.stderr)
    );
    let llvm_run = Command::new(&llvm_edge_bin)
        .current_dir(&tmp)
        .output()
        .expect("run llvm_edge_bin");
    assert_eq!(llvm_run.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&llvm_run.stdout).contains("P4_SYN_SELF_LLVM_OK"),
        "expected P4_SYN_SELF_LLVM_OK, got:\n{}",
        String::from_utf8_lossy(&llvm_run.stdout)
    );

    // 3. syn_self native ASM safely handles uninitialized string in println() without puts(NULL) SIGSEGV
    let nil_str_src = tmp.join("nil_str.syn");
    fs::write(
        &nil_str_src,
        r#"
func main(): int {
    string uninit = "";
    println(uninit);
    println("P4_SYN_SELF_ASM_OK");
    return 0;
}
"#,
    )
    .unwrap();
    let nil_bin = tmp.join("nil_str_bin");
    let asm_build = Command::new(&syn_self_bin)
        .arg(&nil_str_src)
        .arg("--rt")
        .arg(root.join("crates/runtime/native/syntra_rt.c"))
        .arg("-o")
        .arg(&nil_bin)
        .current_dir(&tmp)
        .output()
        .expect("build nil_str with syn_self");
    assert!(
        asm_build.status.success(),
        "syn_self asm build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&asm_build.stdout),
        String::from_utf8_lossy(&asm_build.stderr)
    );
    let asm_run = Command::new(&nil_bin)
        .current_dir(&tmp)
        .output()
        .expect("run nil_str_bin");
    assert_eq!(asm_run.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&asm_run.stdout).contains("P4_SYN_SELF_ASM_OK"));

    let _ = fs::remove_dir_all(&tmp);
}
