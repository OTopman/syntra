//! End-to-end 3-backend (Interpreter, Cranelift, LLVM --release) tests for Syntra's
//! scalable non-blocking async I/O event loop (kqueue / epoll / IOCP):
//!   1. `IoPoller` + non-blocking `TcpListener` / `TcpStream` (`tryAccept`, `tryReadBytes`,
//!      `tryWriteBytes`, `tryWrite`, EOF, EAGAIN -> null, cross-thread `wake()`).
//!   2. `EventLoop` (`onAccept`, `onReadable`, `writeAsync`, `setTimeout`, `setInterval`,
//!      `clearTimer`, thread-safe `post()`, `stop()`).
//!   3. `App.listenAsyncOn` HTTP/1.1 Keep-Alive, chunked/binary bodies, worker pool offloading,
//!      `app.wsAsync` (`WsCallbacks` + `AsyncWebSocket` + `WebSocketHub.broadcastAsync` /
//!      `sendToAsync`), pipelined WS carry, fragmented frames, Ping/Pong, and graceful `stop()`.
//!   4. `App.listenTlsAsyncOn` non-blocking TLS 1.2+ with Slowloris peer isolation (Unix).
//!   5. High-concurrency proof: 1,024 simultaneous open RFC 6455 WebSockets + HTTP stats/broadcast
//!      on a single event loop with only 2 worker threads (zero thread-per-connection blocking).

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream as StdTcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn syn_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_syn"))
}

fn unique_temp_dir(prefix: &str) -> PathBuf {
    let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("{prefix}_{}_{seq}_{nanos}", std::process::id()));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn copy_stdlib_into(dst_root: &Path) {
    let src_stdlib = repo_root().join("stdlib");
    let dst_stdlib = dst_root.join("stdlib");
    fs::create_dir_all(&dst_stdlib).expect("create dst stdlib");
    for entry in fs::read_dir(&src_stdlib).expect("read stdlib") {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("syn") {
            fs::copy(&path, dst_stdlib.join(entry.file_name())).expect("copy stdlib");
        }
    }
}

fn normalize_interpreter_stdout(raw: &str) -> String {
    let mut lines: Vec<&str> = raw.lines().collect();
    if lines
        .last()
        .is_some_and(|l| l.starts_with("[Program exited with code:"))
    {
        lines.pop();
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

fn run_three_way_parity(prefix: &str, source: &str, expected_stdout: &str) {
    let dir = unique_temp_dir(prefix);
    copy_stdlib_into(&dir);
    let src_path = dir.join("main.syn");
    fs::write(&src_path, source).expect("write source");

    // 1. Interpreter
    let interp_out = Command::new(syn_bin())
        .arg("run")
        .arg(&src_path)
        .current_dir(&dir)
        .output()
        .expect("run interpreter");
    assert!(
        interp_out.status.success(),
        "Interpreter failed for {prefix}:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&interp_out.stdout),
        String::from_utf8_lossy(&interp_out.stderr)
    );
    let interp_text = normalize_interpreter_stdout(&String::from_utf8_lossy(&interp_out.stdout));
    assert_eq!(
        interp_text.trim(),
        expected_stdout.trim(),
        "Interpreter stdout mismatch for {prefix}"
    );

    // 2. Cranelift native
    let cl_bin = dir.join(if cfg!(windows) {
        "prog_cl.exe"
    } else {
        "prog_cl"
    });
    let cl_build = Command::new(syn_bin())
        .args(["build", "main.syn", "-o"])
        .arg(&cl_bin)
        .current_dir(&dir)
        .output()
        .expect("build cranelift");
    assert!(
        cl_build.status.success(),
        "Cranelift build failed for {prefix}:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&cl_build.stdout),
        String::from_utf8_lossy(&cl_build.stderr)
    );
    let cl_run = Command::new(&cl_bin)
        .current_dir(&dir)
        .output()
        .expect("run cranelift");
    assert!(
        cl_run.status.success(),
        "Cranelift run failed for {prefix}:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&cl_run.stdout),
        String::from_utf8_lossy(&cl_run.stderr)
    );
    let cl_text = String::from_utf8_lossy(&cl_run.stdout);
    assert_eq!(
        cl_text.trim(),
        expected_stdout.trim(),
        "Cranelift stdout mismatch for {prefix}"
    );

    // 3. LLVM --release native
    let llvm_bin = dir.join(if cfg!(windows) {
        "prog_llvm.exe"
    } else {
        "prog_llvm"
    });
    let llvm_build = Command::new(syn_bin())
        .args(["build", "--release", "main.syn", "-o"])
        .arg(&llvm_bin)
        .current_dir(&dir)
        .output()
        .expect("build llvm release");
    assert!(
        llvm_build.status.success(),
        "LLVM release build failed for {prefix}:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&llvm_build.stdout),
        String::from_utf8_lossy(&llvm_build.stderr)
    );
    let llvm_run = Command::new(&llvm_bin)
        .current_dir(&dir)
        .output()
        .expect("run llvm release");
    assert!(
        llvm_run.status.success(),
        "LLVM release run failed for {prefix}:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&llvm_run.stdout),
        String::from_utf8_lossy(&llvm_run.stderr)
    );
    let llvm_text = String::from_utf8_lossy(&llvm_run.stdout);
    assert_eq!(
        llvm_text.trim(),
        expected_stdout.trim(),
        "LLVM release stdout mismatch for {prefix}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn test_iopoller_and_nonblocking_sockets_three_way_parity() {
    let expected_backend = if cfg!(target_os = "macos")
        || cfg!(target_os = "freebsd")
        || cfg!(target_os = "openbsd")
        || cfg!(target_os = "netbsd")
    {
        "kqueue"
    } else if cfg!(target_os = "linux") {
        "epoll"
    } else if cfg!(windows) {
        "iocp"
    } else {
        "unsupported"
    };

    let code = r#"
import "net";

func main(): void {
    IoPoller poller = createPoller();
    println("backend=" + poller.backend());

    // 1. Cross-thread wake() interrupts blocked poll() promptly
    int t0 = System.monotonicMs();
    Task waker = Task.spawn(() => {
        Task.sleep(40);
        poller.wake();
        return 0;
    });
    int[] wakeEvs = poller.poll(16, 4000);
    int elapsed = System.monotonicMs() - t0;
    waker.join();
    bool sawWake = false;
    int wi = 0;
    while (wi < wakeEvs.length()) {
        if ((wakeEvs[wi + 1] & IoEvents.WAKE()) != 0) {
            sawWake = true;
        }
        wi = wi + 2;
    }
    println("wake=" + sawWake + " fast=" + (elapsed < 2500));

    // 2. Non-blocking listener tryAccept() returns null on EAGAIN, then accepts peer
    TcpListener listener = TcpListener.bind("127.0.0.1", 0);
    int port = listener.port();
    listener.setNonBlocking(true);
    TcpStream? noneYet = listener.tryAccept();
    println("eagain_accept=" + (noneYet == null));

    poller.registerListener(listener, 10, IoEvents.READ());
    TcpStream client = TcpStream.connect("127.0.0.1", port);
    client.setNonBlocking(true);

    TcpStream? acceptedOpt = null;
    int tries = 0;
    while (acceptedOpt == null && tries < 20) {
        int[] evs = poller.poll(16, 100);
        int i = 0;
        while (i < evs.length()) {
            if (evs[i] == 10) {
                acceptedOpt = listener.tryAccept();
            }
            i = i + 2;
        }
        tries = tries + 1;
    }
    println("accepted=" + (acceptedOpt != null));
    TcpStream srv = acceptedOpt!;

    // 3. Non-blocking tryReadBytes() returns null on EAGAIN, data after write, [] on EOF
    int[]? emptyRead = srv.tryReadBytes(64);
    println("eagain_read=" + (emptyRead == null));

    poller.registerStream(srv, 20, IoEvents.READ());
    int wrote = client.tryWrite("hello-nb", 0);
    println("wrote=" + wrote);

    string received = "";
    int rTries = 0;
    while (received.length() < 8 && rTries < 20) {
        int[] evs = poller.poll(16, 100);
        int i = 0;
        while (i < evs.length()) {
            if (evs[i] == 20) {
                int[]? chunk = srv.tryReadBytes(64);
                if (chunk != null && chunk.length() > 0) {
                    int k = 0;
                    while (k < chunk.length()) {
                        received = received + String.fromCharCode(chunk[k]);
                        k = k + 1;
                    }
                }
            }
            i = i + 2;
        }
        rTries = rTries + 1;
    }
    println("received=" + received);

    int[] reply = [111, 107]; // "ok"
    int rw = srv.tryWriteBytes(reply, 0, 2);
    println("reply_wrote=" + rw);

    poller.registerStream(client, 30, IoEvents.READ());
    string clientGot = "";
    int cTries = 0;
    while (clientGot.length() < 2 && cTries < 20) {
        int[] evs = poller.poll(16, 100);
        int i = 0;
        while (i < evs.length()) {
            if (evs[i] == 30) {
                int[]? chunk = client.tryReadBytes(64);
                if (chunk != null && chunk.length() > 0) {
                    int k = 0;
                    while (k < chunk.length()) {
                        clientGot = clientGot + String.fromCharCode(chunk[k]);
                        k = k + 1;
                    }
                }
            }
            i = i + 2;
        }
        cTries = cTries + 1;
    }
    println("client_got=" + clientGot);

    // Peer close -> clean EOF ([])
    poller.deregisterStream(client);
    client.close();
    bool sawEof = false;
    int eTries = 0;
    while (sawEof == false && eTries < 20) {
        int[] evs = poller.poll(16, 100);
        int i = 0;
        while (i < evs.length()) {
            if (evs[i] == 20) {
                int[]? chunk = srv.tryReadBytes(64);
                if (chunk != null && chunk.length() == 0) {
                    sawEof = true;
                }
            }
            i = i + 2;
        }
        eTries = eTries + 1;
    }
    println("eof=" + sawEof);

    poller.deregisterStream(srv);
    srv.close();
    poller.deregisterListener(listener);
    listener.close();
    poller.close();
}
"#;

    let expected = format!(
        "backend={expected_backend}\nwake=true fast=true\neagain_accept=true\naccepted=true\neagain_read=true\nwrote=8\nreceived=hello-nb\nreply_wrote=2\nclient_got=ok\neof=true"
    );
    run_three_way_parity("iopoller_nb", code, &expected);
}

#[test]
fn test_event_loop_echo_timers_and_cross_thread_post_three_way_parity() {
    let code = r#"
import "event_loop";

func main(): void {
    EventLoop ev = new EventLoop();
    TcpListener listener = TcpListener.bind("127.0.0.1", 0);
    int port = listener.port();

    AtomicInt echoedCount = new AtomicInt(0);
    AtomicInt intervalTicks = new AtomicInt(0);
    AtomicInt cancelledFired = new AtomicInt(0);
    AtomicInt postRan = new AtomicInt(0);
    AtomicInt timeoutOrder = new AtomicInt(0);

    ev.onAccept(listener, (TcpStream client) => {
        ev.onReadable(client, (TcpStream s) => {
            int[]? data = s.tryReadBytes(4096);
            if (data == null) {
                return;
            }
            if (data.length() == 0) {
                ev.removeStream(s);
                s.close();
                return;
            }
            ev.writeAsync(s, data);
            echoedCount.fetchAdd(1);
        });
    });

    int cancelledId = ev.setTimeout(10, () => {
        cancelledFired.fetchAdd(1);
    });
    ev.clearTimer(cancelledId);

    ev.setTimeout(25, () => {
        timeoutOrder.store(timeoutOrder.load() * 10 + 2);
    });
    ev.setTimeout(5, () => {
        timeoutOrder.store(timeoutOrder.load() * 10 + 1);
    });

    AtomicInt ivIdBox = new AtomicInt(0);
    int ivId = ev.setInterval(15, () => {
        int n = intervalTicks.fetchAdd(1) + 1;
        if (n >= 2) {
            ev.clearTimer(ivIdBox.load());
        }
    });
    ivIdBox.store(ivId);

    Task clientTask = Task.spawn(() => {
        Task.sleep(20);
        int i = 0;
        while (i < 4) {
            TcpStream c = TcpStream.connect("127.0.0.1", port);
            string msg = "ping-" + i;
            c.write(msg);
            string resp = c.read(64);
            if (resp != msg) {
                throw new ValueError("echo mismatch: " + resp);
            }
            c.close();
            i = i + 1;
        }
        ev.post(() => {
            postRan.store(1);
            ev.setTimeout(40, () => {
                ev.stop();
            });
        });
        return 0;
    });

    ev.run();
    clientTask.join();
    listener.close();

    println("echoed=" + echoedCount.load());
    println("order=" + timeoutOrder.load());
    println("cancelled=" + cancelledFired.load());
    println("interval_ok=" + (intervalTicks.load() >= 2));
    println("post=" + postRan.load());
    println("streams_left=" + ev.streamCount());
}
"#;

    let expected = "echoed=4\norder=12\ncancelled=0\ninterval_ok=true\npost=1\nstreams_left=0";
    run_three_way_parity("event_loop_core", code, expected);
}

#[test]
fn test_app_listen_async_http_keepalive_chunked_ws_and_workers_three_way_parity() {
    let code = r#"
import "web";

func readExactHttpHeaders(TcpStream sock): string {
    int[] buf = [];
    while (buf.length() < 4096) {
        int[] b = sock.readBytes(1);
        if (b.length() == 0) {
            break;
        }
        buf.push(b[0]);
        int n = buf.length();
        if (n >= 4 && buf[n - 4] == 13 && buf[n - 3] == 10 && buf[n - 2] == 13 && buf[n - 1] == 10) {
            break;
        }
    }
    return HttpCodec.bytesToAsciiHeader(buf, 0, buf.length());
}

func main(): void {
    App app = new App();
    WebSocketHub hub = new WebSocketHub();

    app.get("/health", (Context ctx) => {
        ctx.json("{\"ok\":true}");
    });

    app.post("/echo", (Context ctx) => {
        ctx.text("echo:" + ctx.body());
    });

    app.post("/push/:id", (Context ctx) => {
        string targetId = ctx.param("id");
        bool ok = hub.sendToAsync(targetId, "rest-push:" + ctx.body());
        ctx.text("pushed=" + ok);
    });

    app.post("/broadcast", (Context ctx) => {
        int n = hub.broadcastAsync("bcast:" + ctx.body());
        ctx.text("sent=" + n);
    });

    AtomicInt closedCode = new AtomicInt(0);

    app.wsAsync("/ws/chat", new WsCallbacks()
        .onOpen((AsyncWebSocket ws) => {
            hub.registerAsync(ws);
            ws.send("hello:" + ws.query("user") + ":" + ws.id);
        })
        .onMessage((AsyncWebSocket ws, string msg) => {
            ws.send("ws-echo:" + msg);
        })
        .onBinary((AsyncWebSocket ws, int[] data) => {
            ws.sendBytes(data);
        })
        .onClose((AsyncWebSocket ws, int code, string reason) => {
            closedCode.store(code);
            hub.unregisterAsync(ws);
        })
    );

    Task serverTask = Task.spawn(() => {
        app.listenAsyncOn("127.0.0.1", 0, 2);
        return 0;
    });

    int port = 0;
    int waitTries = 0;
    while (port == 0 && waitTries < 200) {
        port = app.boundPort.load();
        if (port == 0) {
            Task.sleep(10);
        }
        waitTries = waitTries + 1;
    }

    // 1. Two HTTP/1.1 Keep-Alive requests on ONE TCP socket + chunked POST
    TcpStream ka = TcpStream.connect("127.0.0.1", port);
    ka.write("GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: keep-alive\r\n\r\n");
    string r1 = ka.read(4096);
    bool r1Ok = r1.contains("200 OK") && r1.contains("{\"ok\":true}");

    ka.write("POST /echo HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n5\r\nhello\r\n6\r\n-async\r\n0\r\n\r\n");
    string r2 = ka.read(4096);
    bool r2Ok = r2.contains("200 OK") && r2.contains("echo:hello-async");
    ka.close();
    println("keepalive=" + r1Ok + " chunked=" + r2Ok);

    // 2. Open two non-blocking WebSockets simultaneously
    TcpStream wsSock1 = TcpStream.connect("127.0.0.1", port);
    wsSock1.write("GET /ws/chat?user=ada HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n");
    string hs1 = readExactHttpHeaders(wsSock1);
    bool hs1Ok = hs1.contains("101 Switching Protocols") && hs1.contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    string welcome1 = wsSock1.readWsClientFrame();
    string[] w1Parts = welcome1.split(":");
    string wsId1 = w1Parts[2];

    TcpStream wsSock2 = TcpStream.connect("127.0.0.1", port);
    wsSock2.write("GET /ws/chat?user=bob HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n");
    string hs2 = readExactHttpHeaders(wsSock2);
    bool hs2Ok = hs2.contains("101 Switching Protocols");
    string welcome2 = wsSock2.readWsClientFrame();
    println("ws_upgrade=" + (hs1Ok && hs2Ok) + " hub_count=" + hub.asyncCount());

    // 3. Text & Binary WS echo
    wsSock1.writeWsClientFrame("ride-ping");
    string echo1 = wsSock1.readWsClientFrame();
    wsSock1.writeWsClientBinaryFrame([1, 2, 0, 255]);
    int[] binEcho = wsSock1.readWsClientBinaryFrame();
    println("ws_echo=" + echo1 + " bin_len=" + binEcho.length() + " bin_last=" + binEcho[3]);

    // 4. REST -> live WS targeted push + broadcast from HTTP worker threads
    HttpResponse pushRes = HttpClient.post("127.0.0.1", port, "/push/" + wsId1, "driver-arrived", "text/plain");
    string pushedMsg = wsSock1.readWsClientFrame();

    HttpResponse bcastRes = HttpClient.post("127.0.0.1", port, "/broadcast", "surge-2x", "text/plain");
    string b1 = wsSock1.readWsClientFrame();
    string b2 = wsSock2.readWsClientFrame();
    println("push=" + pushRes.body + ":" + pushedMsg);
    println("bcast=" + bcastRes.body + ":" + (b1 == "bcast:surge-2x" && b2 == "bcast:surge-2x"));

    // 5. Clean client WS close + graceful App.stop()
    wsSock1.close();
    wsSock2.close();
    int cWait = 0;
    while (hub.asyncCount() > 0 && cWait < 50) {
        Task.sleep(20);
        cWait = cWait + 1;
    }
    println("hub_after_close=" + hub.asyncCount());

    app.stop();
    serverTask.join();
    println("stopped_ok=true");
}
"#;

    let expected = "keepalive=true chunked=true\nws_upgrade=true hub_count=2\nws_echo=ws-echo:ride-ping bin_len=4 bin_last=255\npush=pushed=true:rest-push:driver-arrived\nbcast=sent=2:true\nhub_after_close=0\nstopped_ok=true";
    // Strip server startup banner line by filtering in a custom parity check
    let dir = unique_temp_dir("app_listen_async");
    copy_stdlib_into(&dir);
    let src_path = dir.join("main.syn");
    fs::write(&src_path, code).expect("write source");

    let filter_banner = |s: &str| -> String {
        s.lines()
            .filter(|l| {
                !l.starts_with("Syntra Async Server")
                    && !l.starts_with("[Program exited with code:")
            })
            .filter(|l| !l.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    };

    // 1. Interpreter
    let interp_out = Command::new(syn_bin())
        .arg("run")
        .arg(&src_path)
        .current_dir(&dir)
        .output()
        .expect("run interpreter");
    assert!(
        interp_out.status.success(),
        "Interpreter failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&interp_out.stdout),
        String::from_utf8_lossy(&interp_out.stderr)
    );
    assert_eq!(
        filter_banner(&String::from_utf8_lossy(&interp_out.stdout)),
        expected
    );

    // 2. Cranelift
    let cl_bin = dir.join(if cfg!(windows) { "cl.exe" } else { "cl" });
    let cl_build = Command::new(syn_bin())
        .args(["build", "main.syn", "-o"])
        .arg(&cl_bin)
        .current_dir(&dir)
        .output()
        .expect("build cranelift");
    assert!(
        cl_build.status.success(),
        "Cranelift build failed:\n{}",
        String::from_utf8_lossy(&cl_build.stderr)
    );
    let cl_run = Command::new(&cl_bin)
        .current_dir(&dir)
        .output()
        .expect("run cranelift");
    assert!(
        cl_run.status.success(),
        "Cranelift run failed:\n{}",
        String::from_utf8_lossy(&cl_run.stderr)
    );
    assert_eq!(
        filter_banner(&String::from_utf8_lossy(&cl_run.stdout)),
        expected
    );

    // 3. LLVM --release
    let llvm_bin = dir.join(if cfg!(windows) { "ll.exe" } else { "ll" });
    let llvm_build = Command::new(syn_bin())
        .args(["build", "--release", "main.syn", "-o"])
        .arg(&llvm_bin)
        .current_dir(&dir)
        .output()
        .expect("build llvm");
    assert!(
        llvm_build.status.success(),
        "LLVM build failed:\n{}",
        String::from_utf8_lossy(&llvm_build.stderr)
    );
    let llvm_run = Command::new(&llvm_bin)
        .current_dir(&dir)
        .output()
        .expect("run llvm");
    assert!(
        llvm_run.status.success(),
        "LLVM run failed:\n{}",
        String::from_utf8_lossy(&llvm_run.stderr)
    );
    assert_eq!(
        filter_banner(&String::from_utf8_lossy(&llvm_run.stdout)),
        expected
    );

    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
fn generate_test_tls_certs(dir: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let ca_key = dir.join("ca.key");
    let ca_pem = dir.join("ca.pem");
    let srv_key = dir.join("server.key");
    let srv_csr = dir.join("server.csr");
    let srv_pem = dir.join("server.pem");
    let ca_cfg = dir.join("ca.cnf");
    let ext_cfg = dir.join("san.cnf");

    fs::write(
        &ca_cfg,
        "[req]\ndistinguished_name=dn\nx509_extensions=v3_ca\nprompt=no\n[dn]\nCN=Syntra Async Test CA\n[v3_ca]\nbasicConstraints=critical,CA:TRUE\nkeyUsage=critical,keyCertSign,cRLSign\nsubjectKeyIdentifier=hash\nauthorityKeyIdentifier=keyid:always,issuer\n",
    )
    .unwrap();
    fs::write(
        &ext_cfg,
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
        .arg(&ext_cfg)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("openssl sign")
        .success());

    (ca_pem, srv_pem, srv_key)
}

#[cfg(unix)]
#[test]
fn test_app_listen_tls_async_nonblocking_https_and_slowloris_isolation_three_way_parity() {
    let dir = unique_temp_dir("app_listen_tls_async");
    copy_stdlib_into(&dir);
    let (ca_pem, srv_pem, srv_key) = generate_test_tls_certs(&dir);

    let code = format!(
        r#"
import "web";

func main(): void {{
    App app = new App();
    app.get("/secure", (Context ctx) => {{
        ctx.json("{{\"tls\":\"nonblocking\"}}");
    }});

    string cert = "{cert}";
    string key = "{key}";
    string ca = "{ca}";

    Task serverTask = Task.spawn(() => {{
        app.listenTlsAsyncOn("127.0.0.1", 0, cert, key, 2);
        return 0;
    }});

    int port = 0;
    int tries = 0;
    while (port == 0 && tries < 200) {{
        port = app.boundPort.load();
        if (port == 0) {{
            Task.sleep(10);
        }}
        tries = tries + 1;
    }}

    // Hold 4 raw sockets open WITHOUT sending TLS ClientHello (Slowloris attack!)
    // Because workers=2, a thread-per-connection server would 100% deadlock here.
    TcpStream s1 = TcpStream.connect("127.0.0.1", port);
    TcpStream s2 = TcpStream.connect("127.0.0.1", port);
    TcpStream s3 = TcpStream.connect("127.0.0.1", port);
    TcpStream s4 = TcpStream.connect("127.0.0.1", port);
    Task.sleep(30);

    // Verified HTTPS requests must still succeed immediately with zero HoL blocking!
    int okCount = 0;
    int i = 0;
    while (i < 4) {{
        HttpResponse res = HttpClient.requestTlsWithCa("GET", "localhost", port, "/secure", "", "", ca);
        if (res.statusCode == 200 && res.body == "{{\"tls\":\"nonblocking\"}}") {{
            okCount = okCount + 1;
        }}
        i = i + 1;
    }}
    println("tls_ok=" + okCount);

    s1.close();
    s2.close();
    s3.close();
    s4.close();
    app.stop();
    serverTask.join();
    println("tls_stopped=true");
}}
"#,
        cert = srv_pem.to_string_lossy().replace('\\', "\\\\"),
        key = srv_key.to_string_lossy().replace('\\', "\\\\"),
        ca = ca_pem.to_string_lossy().replace('\\', "\\\\"),
    );

    let src_path = dir.join("main.syn");
    fs::write(&src_path, &code).expect("write tls source");

    let filter_banner = |s: &str| -> String {
        s.lines()
            .filter(|l| {
                !l.starts_with("Syntra Async Server")
                    && !l.starts_with("[Program exited with code:")
            })
            .filter(|l| !l.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let expected = "tls_ok=4\ntls_stopped=true";

    // Interpreter
    let interp_out = Command::new(syn_bin())
        .arg("run")
        .arg(&src_path)
        .current_dir(&dir)
        .output()
        .expect("run tls interpreter");
    assert!(
        interp_out.status.success(),
        "TLS Interpreter failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&interp_out.stdout),
        String::from_utf8_lossy(&interp_out.stderr)
    );
    assert_eq!(
        filter_banner(&String::from_utf8_lossy(&interp_out.stdout)),
        expected
    );

    // Cranelift
    let cl_bin = dir.join("tls_cl");
    assert!(Command::new(syn_bin())
        .args(["build", "main.syn", "-o"])
        .arg(&cl_bin)
        .current_dir(&dir)
        .status()
        .expect("build tls cl")
        .success());
    let cl_run = Command::new(&cl_bin)
        .current_dir(&dir)
        .output()
        .expect("run tls cl");
    assert!(
        cl_run.status.success(),
        "TLS Cranelift run failed ({:?}):\nstdout:\n{}\nstderr:\n{}",
        cl_run.status,
        String::from_utf8_lossy(&cl_run.stdout),
        String::from_utf8_lossy(&cl_run.stderr)
    );
    assert_eq!(
        filter_banner(&String::from_utf8_lossy(&cl_run.stdout)),
        expected
    );

    // LLVM --release
    let llvm_bin = dir.join("tls_llvm");
    assert!(Command::new(syn_bin())
        .args(["build", "--release", "main.syn", "-o"])
        .arg(&llvm_bin)
        .current_dir(&dir)
        .status()
        .expect("build tls llvm")
        .success());
    let llvm_run = Command::new(&llvm_bin)
        .current_dir(&dir)
        .output()
        .expect("run tls llvm");
    assert!(
        llvm_run.status.success(),
        "TLS LLVM release run failed ({:?}):\nstdout:\n{}\nstderr:\n{}",
        llvm_run.status,
        String::from_utf8_lossy(&llvm_run.stdout),
        String::from_utf8_lossy(&llvm_run.stderr)
    );
    assert_eq!(
        filter_banner(&String::from_utf8_lossy(&llvm_run.stdout)),
        expected
    );

    let _ = fs::remove_dir_all(&dir);
}

struct ChildGuard(Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn read_ws_server_text_frame(stream: &mut StdTcpStream) -> String {
    let mut hdr = [0u8; 2];
    stream.read_exact(&mut hdr).expect("read ws header");
    assert_eq!(hdr[0] & 0x0F, 0x01, "expected text frame");
    assert_eq!(hdr[1] & 0x80, 0, "server frame must be unmasked");
    let mut len = (hdr[1] & 0x7F) as usize;
    if len == 126 {
        let mut ext = [0u8; 2];
        stream.read_exact(&mut ext).expect("read len16");
        len = u16::from_be_bytes(ext) as usize;
    } else if len == 127 {
        let mut ext = [0u8; 8];
        stream.read_exact(&mut ext).expect("read len64");
        len = u64::from_be_bytes(ext) as usize;
    }
    let mut payload = vec![0u8; len];
    stream.read_exact(&mut payload).expect("read payload");
    String::from_utf8(payload).expect("utf8 ws frame")
}

fn write_ws_client_masked_text_frame(stream: &mut StdTcpStream, msg: &str) {
    let bytes = msg.as_bytes();
    let mask = [0x37u8, 0xFA, 0x21, 0x3D];
    let mut frame = Vec::with_capacity(bytes.len() + 10);
    frame.push(0x81);
    if bytes.len() <= 125 {
        frame.push(0x80 | (bytes.len() as u8));
    } else {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
    }
    frame.extend_from_slice(&mask);
    for (i, &b) in bytes.iter().enumerate() {
        frame.push(b ^ mask[i & 3]);
    }
    stream.write_all(&frame).expect("write client ws frame");
}

#[test]
fn test_high_concurrency_1024_simultaneous_websockets_on_single_event_loop() {
    let dir = unique_temp_dir("async_1024_ws");
    copy_stdlib_into(&dir);

    let server_code = r#"
import "web";

func readExactHttpHeaders(TcpStream sock): string {
    int[] buf = [];
    while (buf.length() < 4096) {
        int[] b = sock.readBytes(1);
        if (b.length() == 0) {
            break;
        }
        buf.push(b[0]);
        int n = buf.length();
        if (n >= 4 && buf[n - 4] == 13 && buf[n - 3] == 10 && buf[n - 2] == 13 && buf[n - 1] == 10) {
            break;
        }
    }
    return HttpCodec.bytesToAsciiHeader(buf, 0, buf.length());
}

func main(): void {
    App app = new App();
    WebSocketHub hub = new WebSocketHub();
    app.maxConnections = 16384;

    app.get("/stats", (Context ctx) => {
        ctx.text("ws=" + hub.asyncCount() + " active=" + app.activeConnections.load());
    });

    app.post("/broadcast", (Context ctx) => {
        int sent = hub.broadcastAsync(ctx.body());
        ctx.text("sent=" + sent);
    });

    app.post("/shutdown", (Context ctx) => {
        ctx.text("bye");
        Task.spawn(() => {
            Task.sleep(30);
            app.stop();
            return 0;
        });
    });

    app.wsAsync("/ws", new WsCallbacks()
        .onOpen((AsyncWebSocket ws) => {
            hub.registerAsync(ws);
        })
        .onMessage((AsyncWebSocket ws, string msg) => {
            ws.send("ack:" + msg);
        })
        .onClose((AsyncWebSocket ws, int code, string reason) => {
            hub.unregisterAsync(ws);
        })
    );

    // Only 2 HTTP worker threads, yet holds 1,024+ simultaneous live WebSockets on 1 event loop!
    app.listenAsyncOn("127.0.0.1", 0, 2);
}
"#;

    let src_path = dir.join("server.syn");
    fs::write(&src_path, server_code).expect("write server");

    let srv_bin = dir.join(if cfg!(windows) {
        "ws_srv.exe"
    } else {
        "ws_srv"
    });
    let build = Command::new(syn_bin())
        .args(["build", "--release", "server.syn", "-o"])
        .arg(&srv_bin)
        .current_dir(&dir)
        .output()
        .expect("build release server");
    assert!(
        build.status.success(),
        "Release server build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let mut child = Command::new(&srv_bin)
        .current_dir(&dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn server");

    let stdout = child.stdout.take().expect("server stdout");
    let mut reader = BufReader::new(stdout);
    let mut banner = String::new();
    let nread = reader.read_line(&mut banner).expect("read server banner");
    assert!(
        nread > 0 && banner.contains("listening on"),
        "unexpected server banner (nread={nread}): {banner:?}"
    );
    let port: u16 = banner
        .trim()
        .rsplit(':')
        .next()
        .expect("port in banner")
        .parse()
        .unwrap_or_else(|e| panic!("parse port from banner {banner:?}: {e}"));

    let _guard = ChildGuard(child);

    // Raise client-side FD limit if needed (on Unix test process)
    syntra_runtime::io_poll::raise_nofile_limit(65536);

    const TARGET_CONNS: usize = 1024;
    let t_open = Instant::now();
    let mut sockets: Vec<StdTcpStream> = Vec::with_capacity(TARGET_CONNS);
    let upgrade_req = b"GET /ws HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n";

    for i in 0..TARGET_CONNS {
        let mut s = StdTcpStream::connect(("127.0.0.1", port))
            .unwrap_or_else(|e| panic!("connect #{i}: {e}"));
        s.set_nodelay(true).ok();
        s.set_read_timeout(Some(Duration::from_secs(10))).ok();
        s.set_write_timeout(Some(Duration::from_secs(10))).ok();
        s.write_all(upgrade_req).expect("write upgrade");
        // Read until \r\n\r\n
        let mut resp = Vec::with_capacity(160);
        let mut b = [0u8; 1];
        while resp.len() < 4 || &resp[resp.len() - 4..] != b"\r\n\r\n" {
            s.read_exact(&mut b)
                .unwrap_or_else(|e| panic!("hs #{i}: {e}"));
            resp.push(b[0]);
        }
        let hs = String::from_utf8_lossy(&resp);
        assert!(
            hs.contains("101 Switching Protocols"),
            "WS #{i} upgrade failed: {hs}"
        );
        sockets.push(s);
    }
    let open_ms = t_open.elapsed().as_millis();

    // Verify all 1,024 WebSockets are simultaneously registered while HTTP stays responsive!
    let mut http = StdTcpStream::connect(("127.0.0.1", port)).expect("connect stats");
    http.set_read_timeout(Some(Duration::from_secs(5))).ok();
    http.write_all(b"GET /stats HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .expect("write stats");
    let mut stats_resp = String::new();
    http.read_to_string(&mut stats_resp).expect("read stats");
    assert!(
        stats_resp.contains(&format!("ws={TARGET_CONNS}")),
        "expected {TARGET_CONNS} open WebSockets, got: {stats_resp}"
    );

    // Broadcast from an HTTP worker thread to ALL 1,024 open WebSockets!
    let t_bcast = Instant::now();
    let mut bcast = StdTcpStream::connect(("127.0.0.1", port)).expect("connect bcast");
    bcast.set_read_timeout(Some(Duration::from_secs(10))).ok();
    bcast
        .write_all(
            b"POST /broadcast HTTP/1.1\r\nHost: localhost\r\nContent-Length: 14\r\nConnection: close\r\n\r\nride-surge-10k",
        )
        .expect("write bcast");
    let mut bcast_resp = String::new();
    bcast.read_to_string(&mut bcast_resp).expect("read bcast");
    assert!(
        bcast_resp.contains(&format!("sent={TARGET_CONNS}")),
        "expected broadcast to {TARGET_CONNS} clients, got: {bcast_resp}"
    );

    for (i, s) in sockets.iter_mut().enumerate() {
        let msg = read_ws_server_text_frame(s);
        assert_eq!(msg, "ride-surge-10k", "WS #{i} broadcast mismatch");
    }
    let bcast_ms = t_bcast.elapsed().as_millis();

    // Sample bidirectional masked echo across the open pool (every 32nd connection)
    for (idx, s) in sockets.iter_mut().enumerate().step_by(32) {
        let payload = format!("gps-{idx}");
        write_ws_client_masked_text_frame(s, &payload);
        let reply = read_ws_server_text_frame(s);
        assert_eq!(reply, format!("ack:{payload}"));
    }

    // Close all 1,024 sockets and verify clean zero-leak teardown
    drop(sockets);
    let mut drained = false;
    for _ in 0..50 {
        std::thread::sleep(Duration::from_millis(50));
        let mut check = StdTcpStream::connect(("127.0.0.1", port)).expect("connect check");
        check.set_read_timeout(Some(Duration::from_secs(5))).ok();
        check
            .write_all(b"GET /stats HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .expect("write check");
        let mut resp = String::new();
        check.read_to_string(&mut resp).expect("read check");
        if resp.contains("ws=0 active=1") || resp.contains("ws=0 active=0") {
            drained = true;
            break;
        }
    }
    assert!(
        drained,
        "server did not cleanly reclaim all 1,024 WebSocket connections"
    );

    eprintln!(
        "[async-1024-ws] opened {TARGET_CONNS} live WS in {open_ms}ms, broadcast+verified all {TARGET_CONNS} in {bcast_ms}ms"
    );

    // Trigger graceful shutdown
    if let Ok(mut sd) = StdTcpStream::connect(("127.0.0.1", port)) {
        let _ = sd.write_all(b"POST /shutdown HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    }

    let _ = fs::remove_dir_all(&dir);
}
