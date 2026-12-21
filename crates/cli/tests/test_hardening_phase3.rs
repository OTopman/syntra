use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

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

/// Runs a `.syn` program across all three execution engines:
/// 1. Interpreter (`syn run`)
/// 2. Native Cranelift (`syn build`)
/// 3. Native LLVM `-O3` + ThinLTO (`syn build --release`)
fn run_three_way_parity(test_name: &str, source: &str) -> (String, String, String) {
    let dir = unique_temp_dir(&format!("syntra_p3_{test_name}"));
    let src_path = dir.join("prog.syn");
    fs::write(&src_path, source).expect("write source");
    let stdlib_dir = repo_root().join("stdlib");

    // 1. Interpreter
    let interp_out = Command::new(syn_bin())
        .arg("run")
        .arg(&src_path)
        .env("SYNTRA_STDLIB_PATH", &stdlib_dir)
        .current_dir(&dir)
        .output()
        .expect("run interpreter");
    assert!(
        interp_out.status.success(),
        "[{test_name}] interpreter failed (code {:?}):\nstdout:\n{}\nstderr:\n{}",
        interp_out.status.code(),
        String::from_utf8_lossy(&interp_out.stdout),
        String::from_utf8_lossy(&interp_out.stderr)
    );
    let raw_interp = String::from_utf8_lossy(&interp_out.stdout).to_string();
    let interp_stdout = raw_interp
        .lines()
        .filter(|l| !l.starts_with("[Program exited with code:"))
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string();

    // 2. Native Cranelift
    let cl_bin = dir.join(format!("prog_cl{}", std::env::consts::EXE_SUFFIX));
    let cl_build = Command::new(syn_bin())
        .arg("build")
        .arg(&src_path)
        .arg("-o")
        .arg(&cl_bin)
        .env("SYNTRA_STDLIB_PATH", &stdlib_dir)
        .current_dir(&dir)
        .output()
        .expect("build cranelift");
    assert!(
        cl_build.status.success(),
        "[{test_name}] cranelift build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&cl_build.stdout),
        String::from_utf8_lossy(&cl_build.stderr)
    );
    let cl_run = Command::new(&cl_bin)
        .current_dir(&dir)
        .output()
        .expect("run cranelift binary");
    assert!(
        cl_run.status.success(),
        "[{test_name}] cranelift binary failed (code {:?}):\nstdout:\n{}\nstderr:\n{}",
        cl_run.status.code(),
        String::from_utf8_lossy(&cl_run.stdout),
        String::from_utf8_lossy(&cl_run.stderr)
    );
    let cl_stdout = String::from_utf8_lossy(&cl_run.stdout).trim().to_string();

    // 3. Native LLVM --release
    let ll_bin = dir.join(format!("prog_llvm{}", std::env::consts::EXE_SUFFIX));
    let ll_build = Command::new(syn_bin())
        .arg("build")
        .arg(&src_path)
        .arg("--release")
        .arg("-o")
        .arg(&ll_bin)
        .env("SYNTRA_STDLIB_PATH", &stdlib_dir)
        .current_dir(&dir)
        .output()
        .expect("build llvm release");
    assert!(
        ll_build.status.success(),
        "[{test_name}] llvm --release build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&ll_build.stdout),
        String::from_utf8_lossy(&ll_build.stderr)
    );
    let ll_run = Command::new(&ll_bin)
        .current_dir(&dir)
        .output()
        .expect("run llvm binary");
    assert!(
        ll_run.status.success(),
        "[{test_name}] llvm binary failed (code {:?}):\nstdout:\n{}\nstderr:\n{}",
        ll_run.status.code(),
        String::from_utf8_lossy(&ll_run.stdout),
        String::from_utf8_lossy(&ll_run.stderr)
    );
    let ll_stdout = String::from_utf8_lossy(&ll_run.stdout).trim().to_string();

    let _ = fs::remove_dir_all(&dir);
    (interp_stdout, cl_stdout, ll_stdout)
}

#[test]
fn test_phase3_sync_sockets_files_and_signal_three_way_parity() {
    let src = r#"
class SharedBox {
    public int value;
    new() { this.value = 0; }
}

func main(): int {
    // 1. Mutex + AtomicInt 8-thread contention stress
    Mutex mtx = new Mutex();
    SharedBox box = new SharedBox();
    AtomicInt atom = new AtomicInt(0);

    ThreadPool pool = new ThreadPool(4);
    if (pool.workers() != 4) { return 10; }

    Task<int>[] tasks = [];
    int t = 0;
    while (t < 8) {
        tasks.push(pool.submit(() => {
            int i = 0;
            while (i < 100) {
                mtx.lock();
                box.value = box.value + 1;
                mtx.unlock();
                atom.fetchAdd(1);
                i = i + 1;
            }
            return 1;
        }));
        t = t + 1;
    }
    int k = 0;
    while (k < tasks.length()) {
        await tasks[k];
        k = k + 1;
    }
    if (box.value != 800 || atom.load() != 800) { return 11; }
    if (atom.compareExchange(800, 900) == false) { return 12; }
    if (atom.compareExchange(800, 950)) { return 13; }
    if (atom.fetchSub(50) != 900 || atom.load() != 850) { return 14; }
    if (mtx.tryLock() == false) { return 15; }
    if (mtx.tryLock()) { return 16; }
    mtx.unlock();

    bool submitted = pool.trySubmit(() => { return 7; });
    if (submitted == false) { return 17; }
    pool.shutdown();
    if (pool.trySubmit(() => { return 8; })) { return 18; }

    // 2. TcpListener.bind (IPv4) + acceptRaw + setReadTimeout/lastReadTimedOut + peerAddr/localAddr
    TcpListener listener = TcpListener.bind("127.0.0.1", 0);
    int port = listener.port();
    if (port <= 0) { return 20; }

    Task<int> clientTask = Task.spawn(() => {
        TcpStream c = TcpStream.connect("127.0.0.1", port);
        c.setWriteTimeout(2000);
        c.setReadTimeout(200);
        c.writeBytes([0, 65, 0, 255]);
        int[] timedOutRead = c.readBytes(16);
        bool to = c.lastReadTimedOut();
        c.close();
        if (timedOutRead.length() != 0 || to == false) { return 0; }
        return 1;
    });

    TcpStream srv = listener.acceptRaw();
    string peer = srv.peerAddr();
    string local = srv.localAddr();
    if (peer.contains("127.0.0.1") == false || local.contains("127.0.0.1") == false) { return 21; }
    int[] got = srv.readBytes(16);
    if (got.length() != 4 || got[0] != 0 || got[1] != 65 || got[2] != 0 || got[3] != 255) { return 22; }
    int cRes = await clientTask;
    srv.close();
    listener.close();
    if (cRes != 1) { return 23; }

    // 3. Binary File.readBytes / writeBytes + Dir operations
    string dirName = "p3_io_dir";
    if (Dir.create(dirName) == false) { return 30; }
    if (Dir.exists(dirName) == false || File.isDir(dirName) == false || File.isFile(dirName)) { return 31; }
    string binPath = dirName + "/blob.bin";
    int[] payload = [0, 1, 2, 0, 127, 128, 255, 0];
    if (File.writeBytes(binPath, payload) == false) { return 32; }
    if (File.isFile(binPath) == false || File.isDir(binPath)) { return 33; }
    if (File.modifiedMs(binPath) <= 0) { return 34; }
    int[] readBack = File.readBytes(binPath);
    if (readBack.length() != payload.length()) { return 35; }
    int bi = 0;
    while (bi < payload.length()) {
        if (readBack[bi] != payload[bi]) { return 36; }
        bi = bi + 1;
    }
    string[] entries = Dir.list(dirName);
    if (entries.length() != 1 || entries[0] != "blob.bin") { return 37; }
    if (File.delete(binPath) == false) { return 38; }
    if (Dir.remove(dirName) == false || Dir.exists(dirName)) { return 39; }

    // 4. Signal trap/reset API
    Signal.reset();
    Signal.trapShutdown();
    if (Signal.shouldShutdown()) { return 40; }
    Signal.reset();

    println("P3_SYNC_IO_OK");
    return 0;
}
"#;

    let (interp, cl, ll) = run_three_way_parity("sync_io", src);
    assert_eq!(interp.trim(), "P3_SYNC_IO_OK");
    assert_eq!(cl, interp);
    assert_eq!(ll, interp);
}

#[test]
fn test_phase3_crypto_official_vectors_three_way_parity() {
    let src = r#"
import "crypto";

func main(): int {
    // 1. SHA-512 FIPS 180-4 vector for "abc"
    string sha512Abc = Sha512.hash("abc");
    if (sha512Abc != "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f") {
        return 10;
    }

    // 2. RFC 5869 HKDF-SHA256 Test Case 1
    int[] ikm = Hex.decode("0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b");
    int[] salt = Hex.decode("000102030405060708090a0b0c");
    int[] info = Hex.decode("f0f1f2f3f4f5f6f7f8f9");
    int[] okm = HkdfSha256.derive(salt, ikm, info, 42);
    if (Hex.encode(okm) != "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865") {
        return 11;
    }

    // 3. RFC 6070 PBKDF2-HMAC-SHA256
    int[] dk = Pbkdf2Sha256.derive(Sha256.utf8Bytes("password"), Sha256.utf8Bytes("salt"), 2, 32);
    if (Hex.encode(dk) != "ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43") {
        return 12;
    }

    // 4. RFC 8439 Section 2.8.2 ChaCha20-Poly1305 AEAD vector + tamper rejection
    int[] ccKey = Hex.decode("808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f");
    int[] ccNonce = Hex.decode("070000004041424344454647");
    int[] ccAad = Hex.decode("50515253c0c1c2c3c4c5c6c7");
    int[] ccPt = Sha256.utf8Bytes("Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.");
    int[] ccCt = ChaCha20Poly1305.seal(ccKey, ccNonce, ccAad, ccPt);
    int[] ccDec = ChaCha20Poly1305.open(ccKey, ccNonce, ccAad, ccCt);
    if (ConstantTime.equals(ccDec, ccPt) == false) { return 13; }
    // Verify expected tag (last 16 bytes of RFC 8439 vector)
    int[] ccTag = [];
    int ti = ccCt.length() - 16;
    while (ti < ccCt.length()) {
        ccTag.push(ccCt[ti]);
        ti = ti + 1;
    }
    if (Hex.encode(ccTag) != "1ae10b594f09e26a7e902ecbd0600691") { return 14; }
    // Tamper tag -> must throw!
    ccCt[ccCt.length() - 1] = ccCt[ccCt.length() - 1] ^ 1;
    bool ccTamperRejected = false;
    try {
        ChaCha20Poly1305.open(ccKey, ccNonce, ccAad, ccCt);
    } catch (e) {
        ccTamperRejected = true;
    }
    if (ccTamperRejected == false) { return 15; }

    // 5. NIST SP 800-38D AES-256-GCM Test Case 15 (constant-time bitsliced AES + GHASH)
    int[] aesKey = Hex.decode("feffe9928665731c6d6a8f9467308308feffe9928665731c6d6a8f9467308308");
    int[] aesIv = Hex.decode("cafebabefacedbaddecaf888");
    int[] aesAad = [];
    int[] aesPt = Hex.decode("d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b391aafd255");
    int[] aesCt = Aes256Gcm.seal(aesKey, aesIv, aesAad, aesPt);
    string expectedAes = "522dc1f099567d07f47f37a32a84427d643a8cdcbfe5c0c97598a2bd2555d1aa8cb08e48590dbb3da7b08b1056828838c5f61e6393ba7a0abcc9f662898015adb094dac5d93471bdec1a502270e3cc6c";
    if (Hex.encode(aesCt) != expectedAes) { return 16; }
    int[] aesDec = Aes256Gcm.open(aesKey, aesIv, aesAad, aesCt);
    if (ConstantTime.equals(aesDec, aesPt) == false) { return 17; }
    aesCt[0] = aesCt[0] ^ 1;
    bool aesTamperRejected = false;
    try {
        Aes256Gcm.open(aesKey, aesIv, aesAad, aesCt);
    } catch (e) {
        aesTamperRejected = true;
    }
    if (aesTamperRejected == false) { return 18; }

    // 6. RFC 8032 Section 7.1 Ed25519 Test Vector 1 (empty message) & Vector 2 (0x72)
    int[] seed1 = Hex.decode("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60");
    int[] pub1 = Ed25519.publicKey(seed1);
    if (Hex.encode(pub1) != "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a") { return 19; }
    int[] sig1 = Ed25519.sign(seed1, []);
    if (Hex.encode(sig1) != "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b") {
        return 20;
    }
    if (Ed25519.verify(pub1, [], sig1) == false) { return 21; }
    if (Ed25519.verify(pub1, [1], sig1)) { return 22; }

    int[] freshSeed = Ed25519.generateSeed();
    int[] freshPub = Ed25519.publicKey(freshSeed);
    int[] msgBytes = Sha256.utf8Bytes("battlefield-verified-ed25519");
    int[] freshSig = Ed25519.sign(freshSeed, msgBytes);
    if (Ed25519.verify(freshPub, msgBytes, freshSig) == false) { return 23; }

    // 7. Zeroize + ConstantTime.select + strict Hex/Base64 rejection
    Zeroize.wipe(freshSeed);
    int zi = 0;
    while (zi < freshSeed.length()) {
        if (freshSeed[zi] != 0) { return 24; }
        zi = zi + 1;
    }
    if (ConstantTime.select(1, 111, 222) != 111 || ConstantTime.select(0, 111, 222) != 222) { return 25; }
    bool badHexCaught = false;
    try { Hex.decode("abc"); } catch (e) { badHexCaught = true; }
    if (badHexCaught == false) { return 26; }
    bool badB64Caught = false;
    try { Base64.decode("@@@!"); } catch (e) { badB64Caught = true; }
    if (badB64Caught == false) { return 27; }

    println("P3_CRYPTO_VECTORS_OK");
    return 0;
}
"#;

    let (interp, cl, ll) = run_three_way_parity("crypto_vectors", src);
    assert_eq!(interp.trim(), "P3_CRYPTO_VECTORS_OK");
    assert_eq!(cl, interp);
    assert_eq!(ll, interp);
}

#[test]
fn test_phase3_http_router_websocket_and_binary_three_way_parity() {
    let src = r#"
import "web";

func main(): int {
    // 1. Stateless Router concurrent 6-thread stress (zero param corruption!)
    Router router = new Router();
    router.addRoute("GET", "/api/:ver/users/:uid/posts/:pid", (Context ctx) => {});
    router.addRoute("GET", "/health", (Context ctx) => {});
    router.addRoute("GET", "/static/*", (Context ctx) => {});

    ThreadPool rPool = new ThreadPool(4);
    Task<int>[] rTasks = [];
    int tid = 0;
    while (tid < 6) {
        int workerId = tid;
        rTasks.push(rPool.submit(() => {
            int i = 0;
            while (i < 100) {
                Map<string, string> p = new Map<string, string>();
                string path = "/api/v" + workerId + "/users/u" + i + "/posts/p" + (workerId * 1000 + i);
                Route r = router.match("GET", path, p);
                if (r.isValid == false) { return 0; }
                if (p.get("ver") != "v" + workerId) { return 0; }
                if (p.get("uid") != "u" + i) { return 0; }
                if (p.get("pid") != "p" + (workerId * 1000 + i)) { return 0; }
                i = i + 1;
            }
            return 1;
        }));
        tid = tid + 1;
    }
    int ri = 0;
    while (ri < rTasks.length()) {
        int ok = await rTasks[ri];
        if (ok != 1) { return 10; }
        ri = ri + 1;
    }
    rPool.shutdown();

    // 2. Strict RFC 9112 parsing & smuggling rejection + Cookie combining + 204 hygiene + CRLF rejection
    HttpRequest bareLf = HttpRequest.parse("GET / HTTP/1.1\nHost: localhost\n\n");
    if (bareLf.isValid) { return 20; }
    HttpRequest spaceBeforeColon = HttpRequest.parse("GET / HTTP/1.1\r\nHost: localhost\r\nContent-Length : 0\r\n\r\n");
    if (spaceBeforeColon.isValid) { return 21; }
    HttpRequest obsFold = HttpRequest.parse("GET / HTTP/1.1\r\nHost: localhost\r\nX-A: 1\r\n continued\r\n\r\n");
    if (obsFold.isValid) { return 22; }
    HttpRequest dupHost = HttpRequest.parse("GET / HTTP/1.1\r\nHost: a\r\nHost: b\r\n\r\n");
    if (dupHost.isValid) { return 23; }
    HttpRequest cookiesReq = HttpRequest.parse("GET / HTTP/1.1\r\nHost: localhost\r\nCookie: a=1\r\nCookie: b=2\r\n\r\n");
    if (cookiesReq.isValid == false || cookiesReq.getHeader("Cookie") != "a=1; b=2") { return 24; }

    HttpResponse crlfRes = HttpResponse.ok("ok", "text/plain");
    bool crlfBlocked = false;
    try {
        crlfRes.setHeader("X-Test", "val\r\nSet-Cookie: evil=1");
    } catch (e) {
        crlfBlocked = true;
    }
    if (crlfBlocked == false) { return 25; }

    // 204 No Content must strip Content-Length and Content-Type
    App app = new App();
    app.delete("/items/:id", (Context ctx) => {
        ctx.noContent();
    });
    app.post("/bin", (Context ctx) => {
        int[] incoming = ctx.bodyBytes();
        int[] echoed = [];
        int bi = 0;
        while (bi < incoming.length()) {
            echoed.push(incoming[bi] ^ 255);
            bi = bi + 1;
        }
        ctx.bytes(echoed, "application/octet-stream");
    });
    app.ws("/ws", (WebSocket ws) => {
        string txt = ws.read();
        ws.send("T:" + txt);
        int[] bin = ws.readBytes();
        ws.sendBytes(bin);
        ws.closeWithCode(1000, "done");
    });

    HttpRequest delReq = HttpRequest.parse("DELETE /items/9 HTTP/1.1\r\nHost: localhost\r\n\r\n");
    HttpResponse delRes = app.handleRequest(delReq);
    string delWire = delRes.toHttpString();
    if (delRes.statusCode != 204 || delWire.contains("Content-Length") || delWire.contains("Content-Type")) {
        return 26;
    }

    // SwaggerUi XSS escaping
    string swHtml = SwaggerUi.generate("/api'</script><script>alert(1)</script>");
    if (swHtml.contains("</script><script>alert")) { return 27; }

    // 3. Live loopback binary HTTP upload/download with embedded NULs
    HttpServer server = new HttpServer();
    server.bind("127.0.0.1", 0);
    int port = server.port;

    Task srvTask = Task.spawn(() => {
        TcpStream c1 = server.accept();
        app.serveClient(server, c1);
        TcpStream c2 = server.accept();
        app.serveClient(server, c2);
        return 1;
    });

    int[] binPayload = [0, 1, 2, 0, 254, 255, 0, 42];
    HttpResponse binRes = HttpClient.postBytes("127.0.0.1", port, "/bin", binPayload, "application/octet-stream");
    if (binRes.isValid == false || binRes.statusCode != 200 || binRes.bodyBytes.length() != binPayload.length()) {
        return 30;
    }
    int bi = 0;
    while (bi < binPayload.length()) {
        if (binRes.bodyBytes[bi] != (binPayload[bi] ^ 255)) { return 31; }
        bi = bi + 1;
    }

    // 4. Live loopback RFC 6455 WebSocket: query-stripped path, fragmented TEXT + interleaved PING + BINARY
    TcpStream wsClient = TcpStream.connect("127.0.0.1", port);
    wsClient.write("GET /ws?token=abc HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n");
    string hs = wsClient.read();
    if (hs.startsWith("HTTP/1.1 101 Switching Protocols\r\n") == false) { return 40; }

    // Send fragmented TEXT frame: "Hel" (FIN=0, TEXT) + PING "p" + "lo" (FIN=1, CONT)
    // Mask [0,0,0,0] for deterministic test frame
    wsClient.writeBytes([1, 131, 0, 0, 0, 0, 72, 101, 108]);
    wsClient.writeBytes([137, 129, 0, 0, 0, 0, 112]);
    wsClient.writeBytes([128, 130, 0, 0, 0, 0, 108, 111]);

    // Auto-pong is skipped by readWsClientFrame, returning "T:Hello"
    string wsReply = wsClient.readWsClientFrame();
    if (wsReply != "T:Hello") { return 41; }

    // Send binary frame with embedded NUL bytes
    int[] wsBinIn = [0, 17, 0, 255, 99];
    wsClient.writeWsClientBinaryFrame(wsBinIn);
    int[] wsBinOut = wsClient.readWsClientBinaryFrame();
    if (wsBinOut.length() != wsBinIn.length()) { return 42; }
    int wi = 0;
    while (wi < wsBinIn.length()) {
        if (wsBinOut[wi] != wsBinIn[wi]) { return 43; }
        wi = wi + 1;
    }
    // Next read sees server Close(1000, "done") and returns empty
    string afterClose = wsClient.readWsClientFrame();
    if (afterClose != "") { return 44; }
    wsClient.close();

    await srvTask;
    server.close();
    println("P3_HTTP_WS_BINARY_OK");
    return 0;
}
"#;

    let (interp, cl, ll) = run_three_way_parity("http_ws_binary", src);
    assert_eq!(interp.trim(), "P3_HTTP_WS_BINARY_OK");
    assert_eq!(cl, interp);
    assert_eq!(ll, interp);
}

#[test]
fn test_phase3_sqlite_and_postgres_hardening_three_way_parity() {
    let src = r#"
import "sqlite";
import "postgres";

func main(): int {
    // 1. SQLite BLOB + typed NULL vs "" + try/finally zero statement leaks
    SqliteDb db = SqliteDb.open(":memory:");
    db.exec("CREATE TABLE blobs (id INTEGER PRIMARY KEY, name TEXT, payload BLOB)");

    int[] bin = [0, 1, 2, 0, 255, 128, 0];
    db.executeTyped(
        "INSERT INTO blobs (id, name, payload) VALUES (?1, ?2, ?3)",
        [SqliteParam.ofInt(1), SqliteParam.ofNull(), SqliteParam.ofBlob(bin)]
    );
    db.executeTyped(
        "INSERT INTO blobs (id, name, payload) VALUES (?1, ?2, ?3)",
        [SqliteParam.ofInt(2), SqliteParam.ofText(""), SqliteParam.ofBlob([9, 0, 8])]
    );

    SqliteStmt st = db.prepare("SELECT id, name, payload FROM blobs ORDER BY id ASC");
    try {
        if (st.step() == false) { return 10; }
        Map<string, bool> nulls1 = st.rowNullFlags();
        if (nulls1.get("name") == false) { return 11; }
        int[] gotBin = st.getBlob(2);
        if (gotBin.length() != bin.length()) { return 12; }
        int i = 0;
        while (i < bin.length()) {
            if (gotBin[i] != bin[i]) { return 13; }
            i = i + 1;
        }
        if (st.step() == false) { return 14; }
        Map<string, bool> nulls2 = st.rowNullFlags();
        if (nulls2.get("name")) { return 15; }
    } finally {
        st.close();
    }

    // Failing parameterized query must NOT leak prepared statement (so db.close() succeeds cleanly!)
    bool errCaught = false;
    try {
        db.executeTyped("INSERT INTO blobs (id, name, payload) VALUES (?1, ?2, ?3)", [SqliteParam.ofInt(1), SqliteParam.ofText("dup"), SqliteParam.ofNull()]);
    } catch (e) {
        errCaught = true;
    }
    if (errCaught == false) { return 16; }
    db.close();

    // 2. PgParam typed helpers & PgPool validation
    PgParam pNull = PgParam.ofNull();
    PgParam pBin = PgParam.ofBytes([0, 255, 1]);
    PgParam pInt = PgParam.ofInt(42);
    if (pNull.kind != "null" || pBin.kind != "bytes" || pBin.formatCode != 1 || pBin.oid != 17 || pInt.oid != 20) {
        return 20;
    }
    bool badPoolCaught = false;
    try {
        new PgPool("127.0.0.1", 5432, "u", "p", "d", 0);
    } catch (e) {
        badPoolCaught = true;
    }
    if (badPoolCaught == false) { return 21; }

    println("P3_DB_HARDENING_OK");
    return 0;
}
"#;

    let (interp, cl, ll) = run_three_way_parity("db_hardening", src);
    assert_eq!(interp.trim(), "P3_DB_HARDENING_OK");
    assert_eq!(cl, interp);
    assert_eq!(ll, interp);
}

#[test]
fn test_phase3_regex_email_and_rfc8259_json_three_way_parity() {
    let src = r#"
import "regex";
import "email";
import "json";

func main(): int {
    // 1. True O(n * m) linear-time Regex (unanchored a*b & (a+)+b over 20,000 'a's)
    string[] aParts = [];
    int ai = 0;
    while (ai < 20000) {
        aParts.push("a");
        ai = ai + 1;
    }
    string twentyK = aParts.join("");
    Regex rxUnanchored = Regex.compile("a*b");
    if (rxUnanchored.isMatch(twentyK)) { return 10; }
    Regex rxRedos = Regex.compile("(a+)+b");
    if (rxRedos.isMatch(twentyK)) { return 11; }
    RegexMatch foundEnd = rxUnanchored.findFirst(twentyK + "b");
    if (foundEnd.matched == false || foundEnd.start != 0 || foundEnd.end != 20001) { return 12; }

    // Counted quantifiers {m}, {m,}, {m,n}, (?:...), \b / \B
    Regex rxCount = Regex.compile("\\b(?:ab){2,3}\\b");
    RegexMatch m1 = rxCount.findFirst("xx ab abab ababab abababab yy");
    if (m1.matched == false || m1.text != "abab") { return 13; }
    RegexMatch[] allCount = rxCount.findAll("ab abab ababab abababab");
    if (allCount.length() != 2 || allCount[0].text != "abab" || allCount[1].text != "ababab") { return 14; }

    // Reject chained quantifiers
    bool chainedRejected = false;
    try { Regex.compile("a**"); } catch (e) { chainedRejected = true; }
    if (chainedRejected == false) { return 15; }

    // 2. RFC 5322 / 2045 / 2047 / 6376 Email hardening
    if (EmailAddress.of("alice@example.com", "Alice").isValid() == false) { return 20; }
    if (EmailAddress.of("alice@bad@example.com", "").isValid()) { return 21; }
    if (EmailAddress.of("alice <evil>@example.com", "").isValid()) { return 22; }
    if (EmailAddress.of("alice@example.com", "Doe, Jane").format() != "\"Doe, Jane\" <alice@example.com>") {
        return 23;
    }

    EmailMessage msg = EmailMessage.create()
        .from("sender@example.com", "Syntra Team")
        .to("alice@example.com", "Alice")
        .to("bob@example.com", "Bob, Jr.")
        .subject("Invoice — 日本語テスト — Confirmation")
        .text("Price is 50€ = great deal!")
        .header("From", "spoofed@evil.com")
        .header("X-Custom", "safe-value");
    Map<string, string> htmlVars = new Map<string, string>();
    htmlVars.set("name", "<script>alert(1)</script>");
    msg.renderHtml("<p>Hello {{name}}</p>", htmlVars);
    if (msg.html.contains("<script>") || msg.html.contains("&lt;script&gt;") == false) { return 24; }

    string mime = msg.toMime();
    if (mime.contains("spoofed@evil.com")) { return 25; }
    if (mime.contains("Date: ") == false) { return 26; }
    if (mime.contains("Content-Transfer-Encoding: quoted-printable") == false) { return 27; }

    EmailMessage parsed = EmailParser.parse(mime);
    if (parsed.to.length() != 2 || parsed.to[1].address != "bob@example.com") { return 28; }
    if (parsed.subject != "Invoice — 日本語テスト — Confirmation") { return 29; }
    if (parsed.text != "Price is 50€ = great deal!") { return 30; }

    DkimConfig dkim = DkimConfig.of("s1", "example.com", "key");
    if (dkim.canonicalizeRelaxedHeader("Subject", "  Hello   \r\n\t World  ") != "subject:Hello World") {
        return 31;
    }
    MailgunTransport mg = MailgunTransport.of("../evil/path", "key-123");
    EmailSendResult mgRes = mg.send(msg);
    if (mgRes.success || mgRes.statusCode != 400) { return 32; }

    // 3. Full RFC 8259 JSON parity
    any[] rootArr = Json.parseArray("[10, 20, 30]");
    if (rootArr.length() != 3) { return 40; }
    rootArr.push(40);
    if (Json.stringify(rootArr) != "[10,20,30,40]") { return 41; }

    Map<string, any> vBool = Json.parseValue("true");
    Map<string, any> vNull = Json.parseValue("null");
    Map<string, any> vStr = Json.parseValue("\"\\uD83D\\uDE00\"");
    Map<string, any> vBig = Json.parseValue("99999999999999999999");
    if (vBool.get("kind") != "bool" || vNull.get("kind") != "null" || vStr.get("kind") != "string" || vBig.get("kind") != "float") {
        return 42;
    }

    // > 500-key JSON object (proves 256-value native cap lifted & no double-counting)
    string[] kvParts = ["{"];
    int ki = 0;
    while (ki < 520) {
        if (ki > 0) { kvParts.push(","); }
        kvParts.push("\"k" + ki + "\":" + ki);
        ki = ki + 1;
    }
    kvParts.push("}");
    Map<string, any> bigObj = Json.parse(kvParts.join(""));
    if (bigObj.size() != 520) { return 43; }

    // Cyclic Map rejection
    Map<string, any> cyc = new Map<string, any>();
    cyc.set("self", cyc);
    bool cycRejected = false;
    try {
        Json.stringify(cyc);
    } catch (e) {
        cycRejected = true;
    }
    if (cycRejected == false) { return 44; }

    println("P3_REGEX_EMAIL_JSON_OK");
    return 0;
}
"#;

    let (interp, cl, ll) = run_three_way_parity("regex_email_json", src);
    assert_eq!(interp.trim(), "P3_REGEX_EMAIL_JSON_OK");
    assert_eq!(cl, interp);
    assert_eq!(ll, interp);
}
