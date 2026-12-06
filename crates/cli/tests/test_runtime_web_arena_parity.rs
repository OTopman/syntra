use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::Command;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn syn_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_syn"))
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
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

fn copy_stdlib_into(dst_root: &std::path::Path) {
    let src_stdlib = repo_root().join("stdlib");
    let dst_stdlib = dst_root.join("stdlib");
    fs::create_dir_all(&dst_stdlib).expect("create temp stdlib dir");
    for entry in fs::read_dir(&src_stdlib).expect("read stdlib dir") {
        let entry = entry.expect("stdlib entry");
        let path = entry.path();
        if path.is_file() {
            fs::copy(&path, dst_stdlib.join(entry.file_name())).expect("copy stdlib file");
        }
    }
}

fn read_http_response_headers(stream: &mut impl Read) -> String {
    let mut bytes = Vec::with_capacity(256);
    let mut byte = [0u8; 1];
    while !bytes.ends_with(b"\r\n\r\n") {
        stream
            .read_exact(&mut byte)
            .expect("HTTP response header EOF before terminator");
        bytes.push(byte[0]);
        assert!(bytes.len() <= 8192, "HTTP response headers exceeded 8 KiB");
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[test]
fn test_arena_bounds_and_destroy_parity_interpreter_and_native() {
    let syn = syn_bin();
    let tmp = unique_temp_dir("syntra_arena_parity");
    let src_path = tmp.join("arena_parity.syn");
    let bin_path = tmp.join("arena_parity_bin");

    let source = r#"
class Item {
    public int id;
    new(int id) {
        this.id = id;
    }
}

func main(): int {
    int score = 0;

    try {
        Arena invalid = Arena.create(0);
    } catch (e) {
        score = score + 10;
    }

    // Two 64-byte objects fit in 128 bytes; the third must fail closed.
    Arena a = new Arena(128);
    Item i1 = a.alloc(new Item(1));
    Item i2 = a.alloc(new Item(2));
    if (a.allocatedBytes() == 128 && i1.id + i2.id == 3) {
        score = score + 10;
    }

    try {
        Item overflow = a.alloc(new Item(3));
    } catch (e) {
        score = score + 10;
    }

    // Reset reclaims slab space cleanly.
    a.reset();
    Item i3 = a.alloc(new Item(4));
    if (a.allocatedBytes() == 64 && i3.id == 4) {
        score = score + 6;
    }

    // Destroy frees backing slab safely without UAF on subsequent calls.
    a.destroy();
    if (a.allocatedBytes() == 0) {
        score = score + 2;
    }
    try {
        Item dead = a.alloc(new Item(5));
    } catch (e) {
        score = score + 4;
    }

    println("ARENA_SCORE=" + score);
    return score;
}
"#;
    fs::write(&src_path, source).unwrap();

    let interp_out = Command::new(&syn)
        .arg("run")
        .arg(&src_path)
        .current_dir(&tmp)
        .output()
        .expect("run interpreter");
    assert!(
        interp_out.status.success(),
        "interpreter failed: {}",
        String::from_utf8_lossy(&interp_out.stderr)
    );
    let interp_stdout = String::from_utf8_lossy(&interp_out.stdout);
    assert!(
        interp_stdout.contains("ARENA_SCORE=42"),
        "unexpected interpreter stdout: {interp_stdout}"
    );

    let build_out = Command::new(&syn)
        .arg("build")
        .arg(&src_path)
        .arg("-o")
        .arg(&bin_path)
        .current_dir(&tmp)
        .output()
        .expect("build native");
    assert!(
        build_out.status.success(),
        "native build failed: {}",
        String::from_utf8_lossy(&build_out.stderr)
    );

    let native_out = Command::new(&bin_path)
        .current_dir(&tmp)
        .output()
        .expect("run native binary");
    assert_eq!(native_out.status.code(), Some(42));
    let native_stdout = String::from_utf8_lossy(&native_out.stdout);
    assert!(
        native_stdout.contains("ARENA_SCORE=42"),
        "unexpected native stdout: {native_stdout}"
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_web_percent_decoding_and_file_io_hygiene_interpreter_and_native() {
    let syn = syn_bin();
    let root = repo_root();
    let tmp = unique_temp_dir("syntra_web_file_parity");
    copy_stdlib_into(&tmp);

    // 1. Verify examples/file_io_test.syn uses unique per-run names, leaves pre-existing
    // sentinels at the former fixed /tmp paths untouched, and passes in both interpreter and native.
    let file_io_src = root.join("examples/file_io_test.syn");
    let file_io_text = fs::read_to_string(&file_io_src).expect("read file_io_test.syn");
    let legacy_paths = [
        PathBuf::from("/tmp/syntra_file_test.txt"),
        PathBuf::from("/tmp/syntra_oop_test.txt"),
        PathBuf::from("/tmp/syntra_mod_io_test.txt"),
    ];
    assert!(!file_io_text.contains("\"/tmp/syntra_file_test.txt\""));
    assert!(!file_io_text.contains("\"/tmp/syntra_oop_test.txt\""));
    assert!(!file_io_text.contains("\"/tmp/syntra_mod_io_test.txt\""));

    let sentinel_payload = format!("DO_NOT_TOUCH_SENTINEL_{}", std::process::id());
    let mut created_sentinels = Vec::new();
    for lp in &legacy_paths {
        if !lp.exists() && fs::write(lp, &sentinel_payload).is_ok() {
            created_sentinels.push(lp.clone());
        }
    }

    let file_interp = Command::new(&syn)
        .arg("run")
        .arg(&file_io_src)
        .current_dir(&tmp)
        .output()
        .expect("run file_io_test.syn");
    assert!(
        file_interp.status.success()
            && String::from_utf8_lossy(&file_interp.stdout).contains("Score: 42"),
        "file_io_test interpreter failed: {}",
        String::from_utf8_lossy(&file_interp.stderr)
    );

    let file_bin = tmp.join("file_io_bin");
    let file_build = Command::new(&syn)
        .arg("build")
        .arg(&file_io_src)
        .arg("-o")
        .arg(&file_bin)
        .current_dir(&tmp)
        .output()
        .expect("build file_io_test.syn");
    assert!(
        file_build.status.success(),
        "file_io_test build failed: {}",
        String::from_utf8_lossy(&file_build.stderr)
    );
    let file_native = Command::new(&file_bin).current_dir(&tmp).output().unwrap();
    assert_eq!(file_native.status.code(), Some(42));
    for sentinel in &created_sentinels {
        let actual =
            fs::read_to_string(sentinel).expect("sentinel at former fixed /tmp path must survive");
        assert_eq!(actual, sentinel_payload);
        let _ = fs::remove_file(sentinel);
    }

    // 2. Verify examples/web_test.syn (including TOOL-029 percent-decoding & 400 rejection)
    // produces identical output in interpreter and native execution.
    let web_src = root.join("examples/web_test.syn");
    let web_interp = Command::new(&syn)
        .arg("run")
        .arg(&web_src)
        .current_dir(&tmp)
        .output()
        .expect("run web_test.syn");
    assert!(
        web_interp.status.success(),
        "web_test interpreter failed: {}",
        String::from_utf8_lossy(&web_interp.stderr)
    );

    let web_bin = tmp.join("web_test_bin");
    let web_build = Command::new(&syn)
        .arg("build")
        .arg(&web_src)
        .arg("-o")
        .arg(&web_bin)
        .current_dir(&tmp)
        .output()
        .expect("build web_test.syn");
    assert!(
        web_build.status.success(),
        "web_test native build failed: {}",
        String::from_utf8_lossy(&web_build.stderr)
    );
    let web_native = Command::new(&web_bin).current_dir(&tmp).output().unwrap();
    assert_eq!(web_native.status.code(), Some(0));
    let interp_lines = String::from_utf8_lossy(&web_interp.stdout);
    let native_lines = String::from_utf8_lossy(&web_native.stdout);
    assert!(native_lines.contains("ALL_WEB_FRAMEWORK_TESTS_PASSED"));
    // Interpreter prints `[Program exited with code: 0]` via CLI wrapper; compare application body.
    assert!(
        interp_lines.starts_with(native_lines.as_ref()),
        "interpreter and native web_test output diverged:\nINTERP:\n{interp_lines}\nNATIVE:\n{native_lines}"
    );

    let _ = fs::remove_dir_all(&tmp);
}

fn connected_stream_pair() -> (TcpStream, TcpStream) {
    let tcp_attempt = TcpListener::bind("127.0.0.1:0").and_then(|listener| {
        let addr = listener.local_addr()?;
        let client = TcpStream::connect(addr)?;
        let (server, _) = listener.accept()?;
        let _ = client.set_nodelay(true);
        let _ = server.set_nodelay(true);
        Ok((client, server))
    });
    match tcp_attempt {
        Ok((client, server)) => {
            client
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            server
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            (client, server)
        }
        #[cfg(unix)]
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
            let (a, b) =
                std::os::unix::net::UnixStream::pair().expect("create AF_UNIX stream pair");
            let client = TcpStream::from(std::os::fd::OwnedFd::from(a));
            let server = TcpStream::from(std::os::fd::OwnedFd::from(b));
            client
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            server
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            (client, server)
        }
        Err(err) => panic!("failed to open connected stream pair: {err}"),
    }
}

#[test]
fn test_http_fragmented_framing_connection_close_and_websocket_receive() {
    let syn = syn_bin();
    let tmp = unique_temp_dir("syntra_http_ws_live");
    copy_stdlib_into(&tmp);

    // Part A: Interpreter + Native parity for incremental HttpRequest.parse framing,
    // partial request lines, chunked/oversized rejection, and Connection: close wire output.
    let framing_src = tmp.join("http_framing_parity.syn");
    fs::write(
        &framing_src,
        r#"import "http";

func main(): int {
    // 1. Partial request line before '\n' must stay valid + incomplete.
    HttpRequest p1 = HttpRequest.parse("POST /upload/alpha");
    if (p1.isValid == false || p1.isComplete) { return 10; }

    // 2. Partial headers before '\r\n\r\n' must stay valid + incomplete.
    HttpRequest p2 = HttpRequest.parse("POST /upload/alpha HTTP/1.1\r\nHost: local");
    if (p2.isValid == false || p2.isComplete) { return 11; }

    // 3. Complete headers + partial Content-Length body must report expectedBodyLength.
    HttpRequest p3 = HttpRequest.parse("POST /upload/alpha HTTP/1.1\r\nHost: localhost\r\nContent-Length: 11\r\n\r\nhello ");
    if (p3.isValid == false || p3.isComplete || p3.expectedBodyLength != 11) { return 12; }

    // 4. Complete Content-Length body must report isComplete == true.
    HttpRequest p4 = HttpRequest.parse("POST /upload/alpha HTTP/1.1\r\nHost: localhost\r\nContent-Length: 11\r\n\r\nhello world");
    if (p4.isValid == false || p4.isComplete == false || p4.body != "hello world") { return 13; }

    // 5. Transfer-Encoding: chunked and >8 MiB Content-Length must fail closed.
    HttpRequest badChunk = HttpRequest.parse("POST /x HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\n\r\n");
    if (badChunk.isValid) { return 14; }
    HttpRequest badBig = HttpRequest.parse("POST /x HTTP/1.1\r\nHost: localhost\r\nContent-Length: 9000000\r\n\r\n");
    if (badBig.isValid) { return 15; }

    // 6. Response wire format with setKeepAlive(false) must advertise Connection: close.
    HttpResponse res = HttpResponse.ok("done", "text/plain");
    res.setKeepAlive(false);
    string wire = res.toHttpString();
    if (wire.indexOf("Connection: close\r\n") < 0) { return 16; }

    println("HTTP_FRAMING_PARITY_OK");
    return 0;
}
"#,
    )
    .unwrap();

    let framing_interp = Command::new(&syn)
        .arg("run")
        .arg(&framing_src)
        .current_dir(&tmp)
        .output()
        .unwrap();
    assert!(
        framing_interp.status.success()
            && String::from_utf8_lossy(&framing_interp.stdout).contains("HTTP_FRAMING_PARITY_OK"),
        "framing interp failed: {}",
        String::from_utf8_lossy(&framing_interp.stderr)
    );

    let framing_bin = tmp.join("http_framing_parity_bin");
    let framing_build = Command::new(&syn)
        .arg("build")
        .arg(&framing_src)
        .arg("-o")
        .arg(&framing_bin)
        .current_dir(&tmp)
        .output()
        .unwrap();
    assert!(
        framing_build.status.success(),
        "framing build failed: {}",
        String::from_utf8_lossy(&framing_build.stderr)
    );
    let framing_native = Command::new(&framing_bin)
        .current_dir(&tmp)
        .output()
        .unwrap();
    assert_eq!(framing_native.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&framing_native.stdout),
        "HTTP_FRAMING_PARITY_OK\n"
    );

    // Part B: Live multi-chunk socket streaming through stdlib `App.serveClient`
    // (works over loopback TCP or AF_UNIX SOCK_STREAM pairs inside sandboxes).
    let harness_src = tmp.join("live_serve_client.syn");
    fs::write(
        &harness_src,
        r#"import "web";

func serve_injected_streams(): int {
    App app = new App();
    app.post("/upload/:bucket", (Context ctx) => {
        string bucket = ctx.param("bucket");
        string tag = ctx.query("tag");
        ctx.status(201).text(bucket + "|" + tag + "|" + ctx.body());
    });
    app.ws("/ws", (WebSocket ws) => {
        string incoming = ws.receive();
        ws.send("ECHO:" + incoming);
        ws.close();
    });

    HttpServer server = new HttpServer();
    app.serveClient(server, injected_s1);
    app.serveClient(server, injected_s2);
    app.serveClient(server, injected_s3);
    app.serveClient(server, injected_s4);
    return 42;
}

func main(): int {
    return serve_injected_streams();
}
"#,
    )
    .unwrap();

    let mut loader =
        syntra_frontend::ModuleLoader::new().with_search_paths(vec![repo_root().join("stdlib")]);
    let program = loader
        .load_program(&harness_src)
        .expect("load live_serve_client.syn with stdlib");

    let (mut c1, s1) = connected_stream_pair();
    let (mut c2, s2) = connected_stream_pair();
    let (mut c3, s3) = connected_stream_pair();
    let (mut c4, s4) = connected_stream_pair();

    let server_thread = thread::Builder::new()
        .name("http-parity-server".to_string())
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let mut interp = syntra_runtime::Interpreter::new();
            interp.bind_global(
                "injected_s1",
                syntra_runtime::Value::TcpStream(syntra_runtime::value::TcpStreamHandle::new(s1)),
            );
            interp.bind_global(
                "injected_s2",
                syntra_runtime::Value::TcpStream(syntra_runtime::value::TcpStreamHandle::new(s2)),
            );
            interp.bind_global(
                "injected_s3",
                syntra_runtime::Value::TcpStream(syntra_runtime::value::TcpStreamHandle::new(s3)),
            );
            interp.bind_global(
                "injected_s4",
                syntra_runtime::Value::TcpStream(syntra_runtime::value::TcpStreamHandle::new(s4)),
            );
            interp
                .run_program(&program)
                .expect("run serve_injected_streams")
        })
        .expect("spawn http parity server thread");

    // 1. 4-part fragmented HTTP POST splitting inside request line, headers, and body (TOOL-031 + TOOL-029).
    {
        c1.write_all(b"POST /upload/alpha%20").unwrap();
        c1.flush().unwrap();
        thread::sleep(Duration::from_millis(15));
        c1.write_all(b"box?tag=v1+release HTTP/1.1\r\nHo").unwrap();
        c1.flush().unwrap();
        thread::sleep(Duration::from_millis(15));
        c1.write_all(b"st: localhost\r\nContent-Length: 11\r\n\r\nhello ")
            .unwrap();
        c1.flush().unwrap();
        thread::sleep(Duration::from_millis(15));
        c1.write_all(b"world").unwrap();
        c1.flush().unwrap();

        let mut resp = String::new();
        c1.read_to_string(&mut resp).unwrap();
        assert!(
            resp.starts_with("HTTP/1.1 201 Created\r\n"),
            "unexpected status: {resp}"
        );
        assert!(
            resp.to_ascii_lowercase().contains("connection: close\r\n"),
            "sendResponse must advertise Connection: close on wire: {resp}"
        );
        assert!(
            resp.ends_with("\r\n\r\nalpha box|v1 release|hello world"),
            "fragmented body or decoded params mismatch: {resp}"
        );
    }

    // 2. Unsupported Transfer-Encoding: chunked must be rejected with 400 Bad Request (TOOL-031).
    {
        c2.write_all(
            b"POST /upload/box HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
        )
        .unwrap();
        c2.flush().unwrap();
        let mut resp = String::new();
        c2.read_to_string(&mut resp).unwrap();
        assert!(
            resp.starts_with("HTTP/1.1 400 Bad Request\r\n"),
            "chunked transfer-encoding must be rejected fail-closed: {resp}"
        );
    }

    // 3. Oversized Content-Length (> 8 MiB) must be rejected immediately after headers without waiting for body bytes.
    {
        c3.write_all(
            b"POST /upload/box HTTP/1.1\r\nHost: localhost\r\nContent-Length: 9000000\r\n\r\n",
        )
        .unwrap();
        c3.flush().unwrap();
        let mut resp = String::new();
        c3.read_to_string(&mut resp).unwrap();
        assert!(
            resp.starts_with("HTTP/1.1 400 Bad Request\r\n"),
            "oversized Content-Length must be rejected immediately after headers: {resp}"
        );
    }

    // 4. WebSocket upgrade + `ws.receive()` synchronous read without hanging (TOOL-030).
    {
        let req = "GET /ws HTTP/1.1\r\n\
                   Host: localhost\r\n\
                   Upgrade: websocket\r\n\
                   Connection: Upgrade\r\n\
                   Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
                   Sec-WebSocket-Version: 13\r\n\r\n";
        c4.write_all(req.as_bytes()).unwrap();
        c4.flush().unwrap();

        let text = read_http_response_headers(&mut c4);
        assert!(
            text.starts_with("HTTP/1.1 101 Switching Protocols\r\n"),
            "expected 101 upgrade, got: {text}"
        );

        // Send a masked client text frame for "ping!" (5 bytes)
        let payload = b"ping!";
        let mask = [0x37u8, 0xfa, 0x21, 0x3d];
        let mut frame = vec![0x81u8, 0x80 | (payload.len() as u8)];
        frame.extend_from_slice(&mask);
        for (idx, b) in payload.iter().enumerate() {
            frame.push(b ^ mask[idx % 4]);
        }
        c4.write_all(&frame).unwrap();
        c4.flush().unwrap();

        let mut ws_resp = Vec::new();
        c4.read_to_end(&mut ws_resp).unwrap();
        assert_eq!(ws_resp[0], 0x81);
        assert_eq!(ws_resp[1] as usize, "ECHO:ping!".len());
        assert_eq!(&ws_resp[2..], b"ECHO:ping!");
    }

    let result = server_thread.join().expect("join server thread");
    assert_eq!(result, syntra_runtime::Value::Int(42));
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_sec014_route_middleware_order_isolation_and_rest_verbs_parity() {
    let syn = syn_bin();
    let tmp = unique_temp_dir("syntra_sec014_route_builder");
    copy_stdlib_into(&tmp);

    let src_path = tmp.join("route_builder_parity.syn");
    let bin_path = tmp.join("route_builder_bin");
    let source = r#"
import "stdlib/http.syn";
import "stdlib/web.syn";

func makeReq(string method, string path, string authHeader, string traceHeader): HttpRequest {
    HttpRequest req = new HttpRequest();
    req.method = method;
    req.path = path;
    req.version = "HTTP/1.1";
    req.headers = new Map<string, string>();
    if (authHeader.length() > 0) {
        req.headers.set("Authorization", authHeader);
    }
    if (traceHeader.length() > 0) {
        req.headers.set("x-trace", traceHeader);
    }
    req.body = "";
    return req;
}

func main(): int {
    App app = new App();

    app.use((Context ctx) => {
        ctx.setHeader("X-Order", ctx.res.getHeader("X-Order") + "G:");
    });

    app.get("/public", (Context ctx) => {
        ctx.setHeader("X-Order", ctx.res.getHeader("X-Order") + "PUB");
        ctx.text("public-ok");
    }).tag("Public");

    app.put("/admin/:id", (Context ctx) => {
        ctx.setHeader("X-Order", ctx.res.getHeader("X-Order") + "PUT");
        ctx.text("updated-" + ctx.param("id"));
    })
    .with((Context ctx) => {
        ctx.setHeader("X-Order", ctx.res.getHeader("X-Order") + "M1:");
        if (ctx.req.getHeader("Authorization") != "Bearer tok") {
            ctx.status(401).text("denied-m1");
        }
    })
    .with((Context ctx) => {
        ctx.setHeader("X-Order", ctx.res.getHeader("X-Order") + "M2:");
        if (ctx.req.getHeader("X-Trace") != "ok") {
            ctx.status(403).text("denied-m2");
        }
    })
    .summary("Update item")
    .responseSimple(200, "Updated");

    app.delete("/admin/:id", (Context ctx) => {
        ctx.setHeader("X-Order", ctx.res.getHeader("X-Order") + "DEL");
        ctx.text("deleted-" + ctx.param("id"));
    });

    HttpResponse pubResp = app.handleRequest(makeReq("GET", "/public", "", ""));
    HttpResponse denyM1 = app.handleRequest(makeReq("PUT", "/admin/7", "", "ok"));
    HttpResponse denyM2 = app.handleRequest(makeReq("PUT", "/admin/7", "Bearer tok", "no"));
    HttpResponse allowPut = app.handleRequest(makeReq("PUT", "/admin/7", "Bearer tok", "ok"));
    HttpResponse delResp = app.handleRequest(makeReq("DELETE", "/admin/9", "", ""));

    println(pubResp.statusCode + "|" + pubResp.body + "|" + pubResp.getHeader("X-Order"));
    println(denyM1.statusCode + "|" + denyM1.body + "|" + denyM1.getHeader("X-Order"));
    println(denyM2.statusCode + "|" + denyM2.body + "|" + denyM2.getHeader("X-Order"));
    println(allowPut.statusCode + "|" + allowPut.body + "|" + allowPut.getHeader("X-Order"));
    println(delResp.statusCode + "|" + delResp.body + "|" + delResp.getHeader("X-Order"));

    if (pubResp.statusCode != 200 || pubResp.body != "public-ok" || pubResp.getHeader("X-Order") != "G:PUB") { return 10; }
    if (denyM1.statusCode != 401 || denyM1.body != "denied-m1" || denyM1.getHeader("X-Order") != "G:M1:") { return 11; }
    if (denyM2.statusCode != 403 || denyM2.body != "denied-m2" || denyM2.getHeader("X-Order") != "G:M1:M2:") { return 12; }
    if (allowPut.statusCode != 200 || allowPut.body != "updated-7" || allowPut.getHeader("X-Order") != "G:M1:M2:PUT") { return 13; }
    if (delResp.statusCode != 200 || delResp.body != "deleted-9" || delResp.getHeader("X-Order") != "G:DEL") { return 14; }
    return 42;
}
"#;
    fs::write(&src_path, source).expect("write route builder parity program");

    let interp = Command::new(&syn)
        .arg("run")
        .arg(&src_path)
        .current_dir(&tmp)
        .output()
        .expect("run route builder interpreter");
    assert!(
        interp.status.success(),
        "interpreter route builder failed:\n{}",
        String::from_utf8_lossy(&interp.stderr)
    );

    let build = Command::new(&syn)
        .arg("build")
        .arg(&src_path)
        .arg("-o")
        .arg(&bin_path)
        .current_dir(&tmp)
        .output()
        .expect("build route builder native");
    assert!(
        build.status.success(),
        "native build route builder failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let native = Command::new(&bin_path)
        .current_dir(&tmp)
        .output()
        .expect("run route builder native");
    assert_eq!(native.status.code(), Some(42));

    let interp_stdout = String::from_utf8_lossy(&interp.stdout);
    let native_stdout = String::from_utf8_lossy(&native.stdout);
    let footer = "\n[Program exited with code: 42]\n";
    let stripped = interp_stdout.strip_suffix(footer).unwrap_or(&interp_stdout);
    assert_eq!(stripped, native_stdout);
    assert!(native_stdout.contains("200|updated-7|G:M1:M2:PUT\n"));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_sec015_raw_http_parser_feeds_websocket_upgrade_validation() {
    let tmp = unique_temp_dir("syntra_sec015_ws_http");
    let harness_src = tmp.join("ws_http_harness.syn");
    fs::write(
        &harness_src,
        r#"import "web";

func main(): int {
    App app = new App();
    HttpServer server = new HttpServer();

    app.ws("/ws", (WebSocket ws) => {
        string msg = ws.receive();
        ws.send("ok:" + msg);
        ws.close();
    });

    app.serveClient(server, injected_valid);
    app.serveClient(server, injected_bad_version);
    app.serveClient(server, injected_missing_conn);
    app.serveClient(server, injected_bad_key);
    app.serveClient(server, injected_post);
    app.serveClient(server, injected_unknown);
    return 0;
}
"#,
    )
    .unwrap();

    let mut loader =
        syntra_frontend::ModuleLoader::new().with_search_paths(vec![repo_root().join("stdlib")]);
    let program = loader
        .load_program(&harness_src)
        .expect("load ws_http_harness.syn with stdlib");

    let (mut c_valid, s_valid) = connected_stream_pair();
    let (mut c_bad_ver, s_bad_ver) = connected_stream_pair();
    let (mut c_no_conn, s_no_conn) = connected_stream_pair();
    let (mut c_bad_key, s_bad_key) = connected_stream_pair();
    let (mut c_post, s_post) = connected_stream_pair();
    let (mut c_unknown, s_unknown) = connected_stream_pair();

    let server_thread = thread::Builder::new()
        .name("ws-parity-server".to_string())
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let mut interp = syntra_runtime::Interpreter::new();
            for (name, stream) in [
                ("injected_valid", s_valid),
                ("injected_bad_version", s_bad_ver),
                ("injected_missing_conn", s_no_conn),
                ("injected_bad_key", s_bad_key),
                ("injected_post", s_post),
                ("injected_unknown", s_unknown),
            ] {
                interp.bind_global(
                    name,
                    syntra_runtime::Value::TcpStream(syntra_runtime::value::TcpStreamHandle::new(
                        stream,
                    )),
                );
            }
            interp.run_program(&program).expect("run ws_http_harness")
        })
        .expect("spawn ws parity server thread");

    // Valid split handshake + masked client frame.
    c_valid
        .write_all(b"GET /ws HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\n")
        .unwrap();
    c_valid.flush().unwrap();
    thread::sleep(Duration::from_millis(10));
    c_valid
        .write_all(
            b"Connection: keep-alive, Upgrade\r\n\
              Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
              Sec-WebSocket-Version: 13\r\n\r\n",
        )
        .unwrap();
    c_valid.flush().unwrap();
    let hdr_text = read_http_response_headers(&mut c_valid);
    assert!(
        hdr_text.starts_with("HTTP/1.1 101 Switching Protocols\r\n")
            && hdr_text.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n"),
        "expected valid 101 upgrade, got: {hdr_text}"
    );
    let mask = [0x11u8, 0x22, 0x33, 0x44];
    let payload = b"raw";
    let mut frame = vec![0x81u8, 0x80 | (payload.len() as u8)];
    frame.extend_from_slice(&mask);
    for (idx, b) in payload.iter().enumerate() {
        frame.push(b ^ mask[idx % 4]);
    }
    c_valid.write_all(&frame).unwrap();
    c_valid.flush().unwrap();
    let mut reply = [0u8; 8];
    c_valid.read_exact(&mut reply).unwrap();
    assert_eq!(reply[0], 0x81);
    assert_eq!(reply[1], 6);
    assert_eq!(&reply[2..8], b"ok:raw");

    // Rejected malformed upgrades on /ws must return 400 Bad Request, never 101 or silent drop.
    for (stream, req) in [
        (
            &mut c_bad_ver,
            "GET /ws HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 12\r\n\r\n",
        ),
        (
            &mut c_no_conn,
            "GET /ws HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
        ),
        (
            &mut c_bad_key,
            "GET /ws HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: not-16-bytes!!\r\nSec-WebSocket-Version: 13\r\n\r\n",
        ),
        (
            &mut c_post,
            "POST /ws HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
        ),
    ] {
        stream.write_all(req.as_bytes()).unwrap();
        stream.flush().unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).unwrap();
        assert!(
            resp.starts_with("HTTP/1.1 400 Bad Request\r\n"),
            "rejected WebSocket handshake must return 400 Bad Request, got: {resp}"
        );
    }

    // Unregistered WebSocket path stays 404 Not Found.
    c_unknown
        .write_all(
            b"GET /missing-ws HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
        )
        .unwrap();
    c_unknown.flush().unwrap();
    let mut missing_resp = String::new();
    c_unknown.read_to_string(&mut missing_resp).unwrap();
    assert!(
        missing_resp.starts_with("HTTP/1.1 404 Not Found\r\n"),
        "unregistered /missing-ws route must return 404, got: {missing_resp}"
    );

    let exit_val = server_thread.join().expect("server thread completed");
    assert_eq!(exit_val, syntra_runtime::Value::Int(0));
    let _ = fs::remove_dir_all(&tmp);
}
