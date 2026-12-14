use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::thread;

fn syn_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_syn"))
}

fn repo_stdlib() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("stdlib")
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "syntra_phase4_db_{}_{}_{}",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn test_sqlite3_crud_sqli_protection_transactions_wal_and_3backend_parity() {
    let dir = temp_dir("sqlite3");
    let db_file = dir.join("prod_test.db");
    let db_path_str = db_file.to_string_lossy().replace('\\', "/");

    let src = format!(
        r#"
import "std/sqlite.syn";

func main(): int {{
    SqliteDb db = SqliteDb.open("{db_path_str}");
    db.enableWal();
    db.exec("DROP TABLE IF EXISTS users; CREATE TABLE users (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, score REAL, bio TEXT);");

    // 1. Parameterized insert with SQL injection payload (must stay literal data!)
    string sqli = "Robert'); DROP TABLE users; --";
    SqliteStmt ins = db.prepare("INSERT INTO users (name, score, bio) VALUES (?, ?, ?)");
    ins.bindText(1, "Alice").bindFloat(2, 98.5).bindText(3, "engineer").run();
    int id1 = db.lastInsertRowId();
    ins.reset().bindText(1, sqli).bindFloat(2, 42.25).bindNull(3).run();
    int id2 = db.lastInsertRowId();
    ins.close();

    // 2. ACID transaction rollback vs commit
    db.begin();
    db.executeParams("INSERT INTO users (name, score, bio) VALUES (?, 10.0, 'temp')", ["RolledBack"]);
    db.rollback();

    db.begin();
    db.executeParams("INSERT INTO users (name, score, bio) VALUES (?, 77.0, 'persisted')", ["Committed"]);
    db.commit();

    // 3. Query & verify rows + NULL + exact SQLi string preservation
    SqliteStmt sel = db.prepare("SELECT id, name, score, bio FROM users ORDER BY id ASC");
    int count = 0;
    bool sqli_ok = false;
    bool null_ok = false;
    while (sel.step()) {{
        string name = sel.getText(1);
        if (name == sqli) {{
            sqli_ok = true;
            null_ok = sel.isNull(3);
        }}
        count = count + 1;
    }}
    sel.close();

    Map<string, string>[] aliceRows = db.query("SELECT name, bio FROM users WHERE name = ?", ["Alice"]);
    string aliceBio = aliceRows[0].get("bio");

    // 4. Double-close and use-after-close must raise catchable errors (never crash)
    db.close();
    bool caught_double_close = false;
    try {{
        db.close();
    }} catch (e) {{
        caught_double_close = true;
    }}
    bool caught_use_after_close = false;
    try {{
        db.exec("SELECT 1");
    }} catch (e) {{
        caught_use_after_close = true;
    }}

    println("ids=" + id1 + "," + id2);
    println("count=" + count);
    println("sqli_ok=" + sqli_ok + " null_ok=" + null_ok);
    println("alice=" + aliceBio);
    println("guards=" + caught_double_close + "," + caught_use_after_close);
    return 0;
}}
"#
    );

    let syn_path = dir.join("sqlite_test.syn");
    fs::write(&syn_path, src).expect("write sqlite_test.syn");

    let expected = "ids=1,2\ncount=3\nsqli_ok=true null_ok=true\nalice=engineer\nguards=true,true";

    // 1. Interpreter
    let out_interp = Command::new(syn_bin())
        .env("SYNTRA_STDLIB_DIR", repo_stdlib())
        .arg("run")
        .arg(&syn_path)
        .output()
        .expect("run sqlite interpreter");
    assert!(
        out_interp.status.success(),
        "sqlite interpreter failed:\nSTDOUT:\n{}\nSTDERR:\n{}",
        String::from_utf8_lossy(&out_interp.stdout),
        String::from_utf8_lossy(&out_interp.stderr)
    );
    let s_interp = String::from_utf8_lossy(&out_interp.stdout);
    assert!(
        s_interp.contains(expected),
        "unexpected interpreter sqlite output:\n{s_interp}"
    );

    // 2. Cranelift native
    let bin_cr = dir.join("sqlite_cr");
    let build_cr = Command::new(syn_bin())
        .env("SYNTRA_STDLIB_DIR", repo_stdlib())
        .arg("build")
        .arg(&syn_path)
        .arg("-o")
        .arg(&bin_cr)
        .output()
        .expect("build sqlite cranelift");
    assert!(
        build_cr.status.success(),
        "sqlite cranelift build failed:\nSTDERR:\n{}",
        String::from_utf8_lossy(&build_cr.stderr)
    );
    let run_cr = Command::new(&bin_cr)
        .output()
        .expect("run sqlite cranelift");
    assert!(
        run_cr.status.success(),
        "sqlite cranelift run failed:\nSTDERR:\n{}",
        String::from_utf8_lossy(&run_cr.stderr)
    );
    let s_cr = String::from_utf8_lossy(&run_cr.stdout);
    assert!(
        s_cr.contains(expected),
        "unexpected cranelift sqlite output:\n{s_cr}"
    );

    // 3. LLVM --release native
    let bin_ll = dir.join("sqlite_ll");
    let build_ll = Command::new(syn_bin())
        .env("SYNTRA_STDLIB_DIR", repo_stdlib())
        .arg("build")
        .arg("--release")
        .arg(&syn_path)
        .arg("-o")
        .arg(&bin_ll)
        .output()
        .expect("build sqlite llvm");
    assert!(
        build_ll.status.success(),
        "sqlite llvm build failed:\nSTDERR:\n{}",
        String::from_utf8_lossy(&build_ll.stderr)
    );
    let run_ll = Command::new(&bin_ll).output().expect("run sqlite llvm");
    assert!(
        run_ll.status.success(),
        "sqlite llvm run failed:\nSTDERR:\n{}",
        String::from_utf8_lossy(&run_ll.stderr)
    );
    let s_ll = String::from_utf8_lossy(&run_ll.stdout);
    assert_eq!(s_cr, s_ll, "Cranelift vs LLVM SQLite output mismatch");

    let _ = fs::remove_dir_all(&dir);
}

// --- Minimal RFC 5802 SCRAM-SHA-256 + PostgreSQL v3.0 mock server for end-to-end wire testing ---
fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(data);
    let out = h.finalize();
    let mut arr = [0u8; 32];
    arr.copy_from_slice(&out);
    arr
}

fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        let kh = sha256_bytes(key);
        k[..32].copy_from_slice(&kh);
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = Vec::with_capacity(64 + msg.len());
    let mut opad = Vec::with_capacity(64 + 32);
    for b in k {
        ipad.push(b ^ 0x36);
        opad.push(b ^ 0x5c);
    }
    ipad.extend_from_slice(msg);
    let inner = sha256_bytes(&ipad);
    opad.extend_from_slice(&inner);
    sha256_bytes(&opad)
}

fn pbkdf2_sha256_32(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    let mut sb = salt.to_vec();
    sb.extend_from_slice(&1u32.to_be_bytes());
    let mut u = hmac_sha256(password, &sb);
    let mut out = u;
    for _ in 1..iterations {
        u = hmac_sha256(password, &u);
        for i in 0..32 {
            out[i] ^= u[i];
        }
    }
    out
}

fn b64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    let mut i = 0;
    while i < bytes.len() {
        let b0 = bytes[i] as u32;
        let b1 = if i + 1 < bytes.len() {
            bytes[i + 1] as u32
        } else {
            0
        };
        let b2 = if i + 2 < bytes.len() {
            bytes[i + 2] as u32
        } else {
            0
        };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 63) as usize] as char);
        out.push(TABLE[((triple >> 12) & 63) as usize] as char);
        out.push(if i + 1 < bytes.len() {
            TABLE[((triple >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if i + 2 < bytes.len() {
            TABLE[(triple & 63) as usize] as char
        } else {
            '='
        });
        i += 3;
    }
    out
}

fn send_pg_msg(stream: &mut std::net::TcpStream, tag: u8, payload: &[u8]) {
    let mut frame = Vec::with_capacity(5 + payload.len());
    frame.push(tag);
    frame.extend_from_slice(&((payload.len() + 4) as i32).to_be_bytes());
    frame.extend_from_slice(payload);
    let _ = stream.write_all(&frame);
    let _ = stream.flush();
}

fn send_pg_error(stream: &mut std::net::TcpStream, code: &str, msg: &str) {
    let mut p = Vec::new();
    p.push(b'S');
    p.extend_from_slice(b"ERROR\0");
    p.push(b'C');
    p.extend_from_slice(code.as_bytes());
    p.push(0);
    p.push(b'M');
    p.extend_from_slice(msg.as_bytes());
    p.push(0);
    p.push(0);
    send_pg_msg(stream, b'E', &p);
}

fn read_pg_client_msg(stream: &mut std::net::TcpStream) -> Option<(u8, Vec<u8>)> {
    let mut hdr = [0u8; 5];
    stream.read_exact(&mut hdr).ok()?;
    let tag = hdr[0];
    let len = i32::from_be_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]);
    if len < 4 {
        return None;
    }
    let mut payload = vec![0u8; (len - 4) as usize];
    if !payload.is_empty() {
        stream.read_exact(&mut payload).ok()?;
    }
    Some((tag, payload))
}

fn handle_mock_pg_connection(mut stream: std::net::TcpStream, expected_password: &str) {
    // 1. Read StartupMessage (length + protocol 3.0 + key/value pairs)
    let mut len_buf = [0u8; 4];
    if stream.read_exact(&mut len_buf).is_err() {
        return;
    }
    let startup_len = i32::from_be_bytes(len_buf);
    if startup_len < 8 {
        return;
    }
    let mut startup_body = vec![0u8; (startup_len - 4) as usize];
    if stream.read_exact(&mut startup_body).is_err() {
        return;
    }

    // 2. Offer AuthenticationSASL (10): SCRAM-SHA-256
    let mut sasl = Vec::new();
    sasl.extend_from_slice(&10i32.to_be_bytes());
    sasl.extend_from_slice(b"SCRAM-SHA-256\0\0");
    send_pg_msg(&mut stream, b'R', &sasl);

    // 3. Receive SASLInitialResponse ('p')
    let Some((b'p', init_p)) = read_pg_client_msg(&mut stream) else {
        return;
    };
    let mech_end = init_p.iter().position(|&b| b == 0).unwrap_or(0);
    let cf_len_off = mech_end + 1;
    let cf_len = i32::from_be_bytes([
        init_p[cf_len_off],
        init_p[cf_len_off + 1],
        init_p[cf_len_off + 2],
        init_p[cf_len_off + 3],
    ]) as usize;
    let client_first_msg =
        String::from_utf8_lossy(&init_p[cf_len_off + 4..cf_len_off + 4 + cf_len]).to_string();
    let client_first_bare = client_first_msg
        .strip_prefix("n,,")
        .unwrap_or(&client_first_msg);
    let c_nonce = client_first_bare
        .split(',')
        .find_map(|p| p.strip_prefix("r="))
        .unwrap_or("");

    let salt = b"syntra_pg_salt_16";
    let iterations: u32 = 16;
    let server_nonce = format!("{c_nonce}SRVNONCE42");
    let server_first_msg = format!("r={server_nonce},s={},i={iterations}", b64_encode(salt));

    let mut cont = Vec::new();
    cont.extend_from_slice(&11i32.to_be_bytes());
    cont.extend_from_slice(server_first_msg.as_bytes());
    send_pg_msg(&mut stream, b'R', &cont);

    // 4. Receive SASLResponse ('p') and verify SCRAM-SHA-256 client proof
    let Some((b'p', final_p)) = read_pg_client_msg(&mut stream) else {
        return;
    };
    let client_final_msg = String::from_utf8_lossy(&final_p).to_string();
    let proof_b64 = client_final_msg
        .split(',')
        .find_map(|p| p.strip_prefix("p="))
        .unwrap_or("");
    let client_final_no_proof = format!("c=biws,r={server_nonce}");
    let auth_msg = format!("{client_first_bare},{server_first_msg},{client_final_no_proof}");

    let salted = pbkdf2_sha256_32(expected_password.as_bytes(), salt, iterations);
    let client_key = hmac_sha256(&salted, b"Client Key");
    let stored_key = sha256_bytes(&client_key);
    let server_key = hmac_sha256(&salted, b"Server Key");
    let client_sig = hmac_sha256(&stored_key, auth_msg.as_bytes());
    let mut expected_proof = [0u8; 32];
    for i in 0..32 {
        expected_proof[i] = client_key[i] ^ client_sig[i];
    }

    if proof_b64 != b64_encode(&expected_proof) {
        send_pg_error(&mut stream, "28P01", "password authentication failed");
        return;
    }

    let server_sig = hmac_sha256(&server_key, auth_msg.as_bytes());
    let server_final_msg = format!("v={}", b64_encode(&server_sig));
    let mut sfin = Vec::new();
    sfin.extend_from_slice(&12i32.to_be_bytes());
    sfin.extend_from_slice(server_final_msg.as_bytes());
    send_pg_msg(&mut stream, b'R', &sfin);

    // AuthenticationOk + ReadyForQuery('I')
    send_pg_msg(&mut stream, b'R', &0i32.to_be_bytes());
    send_pg_msg(&mut stream, b'Z', b"I");

    // 5. Extended Query Protocol loop
    let mut last_sql = String::new();
    let mut last_params: Vec<String> = Vec::new();
    let mut tx_status: u8 = b'I';

    while let Some((tag, payload)) = read_pg_client_msg(&mut stream) {
        match tag {
            b'P' => {
                // Parse: stmt_name\0 + sql\0 + ...
                let s_end = payload.iter().position(|&b| b == 0).unwrap_or(0);
                let q_start = s_end + 1;
                let q_end = payload[q_start..]
                    .iter()
                    .position(|&b| b == 0)
                    .map(|o| q_start + o)
                    .unwrap_or(payload.len());
                last_sql = String::from_utf8_lossy(&payload[q_start..q_end]).to_string();
                send_pg_msg(&mut stream, b'1', &[]);
            }
            b'B' => {
                // Bind: portal\0 stmt\0 fmt_count(i16) param_count(i16) [len(i32) bytes]...
                last_params.clear();
                let mut pos = 0;
                while pos < payload.len() && payload[pos] != 0 {
                    pos += 1;
                }
                pos += 1;
                while pos < payload.len() && payload[pos] != 0 {
                    pos += 1;
                }
                pos += 1;
                let fmt_cnt = i16::from_be_bytes([payload[pos], payload[pos + 1]]) as usize;
                pos += 2 + fmt_cnt * 2;
                let p_cnt = i16::from_be_bytes([payload[pos], payload[pos + 1]]) as usize;
                pos += 2;
                for _ in 0..p_cnt {
                    let plen = i32::from_be_bytes([
                        payload[pos],
                        payload[pos + 1],
                        payload[pos + 2],
                        payload[pos + 3],
                    ]);
                    pos += 4;
                    if plen < 0 {
                        last_params.push(String::new());
                    } else {
                        let plen = plen as usize;
                        last_params
                            .push(String::from_utf8_lossy(&payload[pos..pos + plen]).to_string());
                        pos += plen;
                    }
                }
                send_pg_msg(&mut stream, b'2', &[]);
            }
            b'D' => {
                // Describe portal
            }
            b'E' => {
                if last_sql == "BEGIN" {
                    tx_status = b'T';
                    send_pg_msg(&mut stream, b'C', b"BEGIN\0");
                } else if last_sql == "COMMIT" {
                    tx_status = b'I';
                    send_pg_msg(&mut stream, b'C', b"COMMIT\0");
                } else if last_sql.contains("MISSING_TABLE") {
                    send_pg_error(
                        &mut stream,
                        "42P01",
                        "relation \"missing_table\" does not exist",
                    );
                } else {
                    // Emit RowDescription ('T') for 2 columns: "echo_param", "nullable_col"
                    let mut td = Vec::new();
                    td.extend_from_slice(&2i16.to_be_bytes());
                    for col in ["echo_param", "nullable_col"] {
                        td.extend_from_slice(col.as_bytes());
                        td.push(0);
                        td.extend_from_slice(&[0u8; 18]);
                    }
                    send_pg_msg(&mut stream, b'T', &td);

                    // Emit DataRow ('D'): col0 = first param, col1 = NULL (-1)
                    let val0 = last_params.first().map(String::as_str).unwrap_or("");
                    let mut dr = Vec::new();
                    dr.extend_from_slice(&2i16.to_be_bytes());
                    dr.extend_from_slice(&(val0.len() as i32).to_be_bytes());
                    dr.extend_from_slice(val0.as_bytes());
                    dr.extend_from_slice(&(-1i32).to_be_bytes());
                    send_pg_msg(&mut stream, b'D', &dr);

                    send_pg_msg(&mut stream, b'C', b"SELECT 1\0");
                }
            }
            b'S' => {
                send_pg_msg(&mut stream, b'Z', &[tx_status]);
            }
            b'X' => break,
            _ => {}
        }
    }
}

#[test]
fn test_postgres_v3_scram_sha256_extended_query_errors_and_pool_parity() {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            eprintln!("Skipping live TCP loopback PostgreSQL test inside sandbox: {e}");
            return;
        }
        Err(e) => panic!("Failed to bind mock PostgreSQL listener: {e}"),
    };
    let port = listener.local_addr().expect("local addr").port();

    // Probe whether loopback connect is permitted in this environment
    if let Err(e) = std::net::TcpStream::connect(("127.0.0.1", port)) {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            eprintln!("Skipping live TCP loopback PostgreSQL test inside sandbox: {e}");
            return;
        }
    } else {
        let _ = listener.accept();
    }

    // Serve 4 connections total: 2 for interpreter (bad pw + pool) and 2 for LLVM --release
    let server_thread = thread::spawn(move || {
        for _ in 0..4 {
            if let Ok((stream, _)) = listener.accept() {
                handle_mock_pg_connection(stream, "s3cr3t-pg-pass");
            }
        }
    });

    let dir = temp_dir("postgres_v3");
    let src = format!(
        r#"
import "std/postgres.syn";

func main(): int {{
    // 1. Wrong password must fail SCRAM-SHA-256 with SQLSTATE 28P01
    bool bad_auth_caught = false;
    try {{
        PgClient bad = PgClient.connect("127.0.0.1", {port}, "app", "wrong-pass", "prod");
        bad.close();
    }} catch (e) {{
        bad_auth_caught = true;
    }}

    // 2. Pool acquire + SCRAM-SHA-256 + Extended Query parameterized binding + TX + SQLSTATE error
    PgPool pool = new PgPool("127.0.0.1", {port}, "app", "s3cr3t-pg-pass", "prod", 2);
    PgClient c1 = pool.acquire();
    c1.begin();
    string payload = "' OR '1'='1; DROP TABLE accounts;";
    PgResult r1 = c1.query("SELECT $1::text AS echo_param, NULL AS nullable_col", [payload]);
    c1.commit();

    bool caught_sqlstate = false;
    try {{
        c1.query("SELECT * FROM MISSING_TABLE", []);
    }} catch (e) {{
        caught_sqlstate = true;
    }}

    // 3. Return to pool and re-acquire same authenticated connection
    pool.release(c1);
    PgClient c2 = pool.acquire();
    PgResult r2 = c2.query("SELECT $1::text", ["reused-ok"]);
    pool.release(c2);
    pool.closeAll();

    println("bad_auth=" + bad_auth_caught);
    println("r1=" + r1.rowCount + ":" + r1.rows[0].get("echo_param") + "|null=" + r1.rows[0].get("nullable_col").length());
    println("sqlstate=" + caught_sqlstate);
    println("r2=" + r2.rows[0].get("echo_param"));
    return 0;
}}
"#
    );
    let syn_path = dir.join("pg_test.syn");
    fs::write(&syn_path, src).expect("write pg_test.syn");

    let expected =
        "bad_auth=true\nr1=1:' OR '1'='1; DROP TABLE accounts;|null=0\nsqlstate=true\nr2=reused-ok";

    // 1. Interpreter
    let out_interp = Command::new(syn_bin())
        .env("SYNTRA_STDLIB_DIR", repo_stdlib())
        .arg("run")
        .arg(&syn_path)
        .output()
        .expect("run pg interpreter");
    assert!(
        out_interp.status.success(),
        "pg interpreter failed:\nSTDOUT:\n{}\nSTDERR:\n{}",
        String::from_utf8_lossy(&out_interp.stdout),
        String::from_utf8_lossy(&out_interp.stderr)
    );
    let s_interp = String::from_utf8_lossy(&out_interp.stdout);
    assert!(
        s_interp.contains(expected),
        "unexpected pg interpreter output:\n{s_interp}"
    );

    // 2. LLVM --release
    let bin_ll = dir.join("pg_ll");
    let build_ll = Command::new(syn_bin())
        .env("SYNTRA_STDLIB_DIR", repo_stdlib())
        .arg("build")
        .arg("--release")
        .arg(&syn_path)
        .arg("-o")
        .arg(&bin_ll)
        .output()
        .expect("build pg llvm");
    assert!(
        build_ll.status.success(),
        "pg llvm build failed:\nSTDERR:\n{}",
        String::from_utf8_lossy(&build_ll.stderr)
    );
    let run_ll = Command::new(&bin_ll).output().expect("run pg llvm");
    assert!(
        run_ll.status.success(),
        "pg llvm run failed:\nSTDERR:\n{}",
        String::from_utf8_lossy(&run_ll.stderr)
    );
    let s_ll = String::from_utf8_lossy(&run_ll.stdout);
    assert!(
        s_ll.contains(expected),
        "unexpected pg llvm output:\n{s_ll}"
    );

    let _ = server_thread.join();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn test_postgres_wire_framing_and_pbkdf2_crypto_offline() {
    // Runs unconditionally even in network-restricted sandboxes: verifies std/postgres.syn
    // parses, typechecks, lowers to SIR, and validates PgWire + Pbkdf2Sha256 RFC 6070 vector!
    let dir = temp_dir("pg_wire_offline");
    let src = r#"
import "std/postgres.syn";

func main(): int {
    // RFC 6070 test vector: PBKDF2-HMAC-SHA256("password", "salt", 1, 32)
    // Expected hex: 120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b
    int[] key = Pbkdf2Sha256.derive32(Sha256.utf8Bytes("password"), Sha256.utf8Bytes("salt"), 1);
    string hex1 = Hex.encode(key);

    // Verify PgWire ErrorResponse SQLSTATE parsing
    int[] errPayload = [];
    errPayload.push(83);
    PgWire.pushCStr(errPayload, "ERROR");
    errPayload.push(67);
    PgWire.pushCStr(errPayload, "28P01");
    errPayload.push(77);
    PgWire.pushCStr(errPayload, "invalid password");
    errPayload.push(0);
    string parsed = PgWire.parseErrorResponse(errPayload);

    println("pbkdf2=" + hex1);
    println("err=" + parsed);
    return 0;
}
"#;
    let syn_path = dir.join("pg_wire.syn");
    fs::write(&syn_path, src).expect("write pg_wire.syn");

    let expected_hex = "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b";
    let expected_err = "ERROR [28P01]: invalid password";

    let bin_ll = dir.join("pg_wire_ll");
    let build = Command::new(syn_bin())
        .env("SYNTRA_STDLIB_DIR", repo_stdlib())
        .arg("build")
        .arg("--release")
        .arg(&syn_path)
        .arg("-o")
        .arg(&bin_ll)
        .output()
        .expect("build pg_wire");
    assert!(
        build.status.success(),
        "pg_wire build failed:\nSTDERR:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(&bin_ll).output().expect("run pg_wire");
    assert!(run.status.success(), "pg_wire run failed");
    let out = String::from_utf8_lossy(&run.stdout);
    assert!(out.contains(expected_hex), "PBKDF2 mismatch:\n{out}");
    assert!(out.contains(expected_err), "ErrorResponse mismatch:\n{out}");

    let _ = fs::remove_dir_all(&dir);
}
