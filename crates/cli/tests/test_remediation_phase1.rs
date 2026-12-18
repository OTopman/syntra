use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use syntra_diagnostics::Span;
use syntra_frontend::Type;
use syntra_intelligence::dataset::{OptimizationDataset, ProgramFeatures, TrainingRecord};
use syntra_intelligence::evaluation::{ModelEvaluator, PromotionGateDecision};
use syntra_intelligence::model::{DecisionStump, SupervisedEnsembleModel};
use syntra_intelligence::planner::StrategyPlanner;
use syntra_intelligence::registry::{ModelPredictor, VersionedModelRegistry};
use syntra_intelligence::strategy::{StrategyContract, StrategyScope, StrategyStatus};
use syntra_intelligence::verifier::TrustedPreconditionVerifier;
use syntra_intelligence::{IntelligenceCoordinator, PolicyMode};
use syntra_provenance::compute_sir_digest;
use syntra_runtime::{FunctionProfile, RuntimeProfileData};
use syntra_sandbox::security_checks::{
    build_seccomp_bpf_filter, eval_seccomp_bpf, is_valid_tier1_run_filename, TargetArch,
    SECCOMP_RET_ALLOW,
};
use syntra_sir::ir::{
    BasicBlock, BlockId, FfiCType, Instruction, Op, SirExternFunc, SirFunction, SirModule,
    Terminator, ValueId,
};
use syntra_syntax::ast::BinaryOp;

fn syn_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_syn"))
}

fn make_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "syntra_rem1_{}_{}_{}",
        label,
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn send_frame(stdin: &mut impl Write, json: &str) {
    let frame = format!("Content-Length: {}\r\n\r\n{}", json.len(), json);
    stdin.write_all(frame.as_bytes()).unwrap();
    stdin.flush().unwrap();
}

fn read_frame(reader: &mut BufReader<impl Read>) -> Option<String> {
    let mut content_len = 0usize;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).ok()?;
        if n == 0 {
            return None;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some(rest) = trimmed.strip_prefix("Content-Length:") {
            content_len = rest.trim().parse().ok()?;
        }
    }
    let mut buf = vec![0u8; content_len];
    reader.read_exact(&mut buf).ok()?;
    String::from_utf8(buf).ok()
}

fn make_tar_header(name: &str, size_bytes: &[u8; 12], typeflag: u8) -> [u8; 512] {
    let mut hdr = [0u8; 512];
    let name_bytes = name.as_bytes();
    hdr[..name_bytes.len()].copy_from_slice(name_bytes);
    hdr[100..108].copy_from_slice(b"0000644\0");
    hdr[108..116].copy_from_slice(b"0000000\0");
    hdr[116..124].copy_from_slice(b"0000000\0");
    hdr[124..136].copy_from_slice(size_bytes);
    hdr[136..148].copy_from_slice(b"00000000000\0");
    hdr[148..156].fill(b' ');
    hdr[156] = typeflag;
    hdr[257..263].copy_from_slice(b"ustar\0");
    hdr[263..265].copy_from_slice(b"00");
    let cksum: u32 = hdr.iter().map(|&b| u32::from(b)).sum();
    let cksum_str = format!("{cksum:06o}\0 ");
    hdr[148..156].copy_from_slice(cksum_str.as_bytes());
    hdr
}

fn make_tar_octal_size(size: usize) -> [u8; 12] {
    let mut out = [0u8; 12];
    let s = format!("{size:011o}\0");
    out.copy_from_slice(s.as_bytes());
    out
}

fn wrap_stored_gzip(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    // Minimal gzip header
    out.extend_from_slice(&[0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0, 0xff]);
    // Uncompressed DEFLATE stored blocks (max 65535 bytes per block)
    let mut offset = 0;
    loop {
        let remaining = data.len() - offset;
        let chunk_len = remaining.min(65535);
        let is_final = offset + chunk_len >= data.len();
        out.push(if is_final { 0x01 } else { 0x00 });
        let len16 = chunk_len as u16;
        let nlen16 = !len16;
        out.extend_from_slice(&len16.to_le_bytes());
        out.extend_from_slice(&nlen16.to_le_bytes());
        out.extend_from_slice(&data[offset..offset + chunk_len]);
        offset += chunk_len;
        if is_final {
            break;
        }
    }
    // CRC-32 (IEEE 802.3) + ISIZE
    let mut crc: u32 = 0xffff_ffff;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xedb8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    crc = !crc;
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out
}

fn build_tar_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut tar = Vec::new();
    for (name, payload) in entries {
        let size_oct = make_tar_octal_size(payload.len());
        tar.extend_from_slice(&make_tar_header(name, &size_oct, b'0'));
        tar.extend_from_slice(payload);
        let pad = (512 - (payload.len() % 512)) % 512;
        tar.resize(tar.len() + pad, 0);
    }
    tar.resize(tar.len() + 1024, 0);
    tar
}

#[test]
fn r1a_lsp_didopen_is_strictly_readonly_without_git_or_disk_writes() {
    let dir = make_temp_dir("lsp_readonly");
    fs::write(
        dir.join("syntra.toml"),
        "[package]\nname = \"untrusted_demo\"\nversion = \"1.0.0\"\n\n[dependencies]\nevil = { git = \"https://invalid.example/repo.git\", rev = \"deadbeef\" }\n",
    )
    .unwrap();
    let src_path = dir.join("main.syn");
    let src_code = "func main(): int { return 0; }\n";
    fs::write(&src_path, src_code).unwrap();

    let mut child = Command::new(syn_bin())
        .arg("lsp")
        .current_dir(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn syn lsp");

    let mut stdin = child.stdin.take().unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());

    send_frame(
        &mut stdin,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"capabilities":{}}}"#,
    );
    let init_resp = read_frame(&mut reader).expect("initialize response");
    assert!(init_resp.contains("\"id\":1"));

    let uri = format!("file://{}", fs::canonicalize(&src_path).unwrap().display());
    let did_open = format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{}","languageId":"syntra","version":1,"text":"func main(): int {{ return 0; }}\n"}}}}}}"#,
        uri.replace('\\', "/")
    );
    send_frame(&mut stdin, &did_open);

    let diag_msg = read_frame(&mut reader).expect("publishDiagnostics notification");
    assert!(
        diag_msg.contains("textDocument/publishDiagnostics"),
        "expected publishDiagnostics, got: {diag_msg}"
    );
    assert!(
        !dir.join(".syntra").exists(),
        "LSP didOpen must not create .syntra or clone git dependencies"
    );

    send_frame(
        &mut stdin,
        r#"{"jsonrpc":"2.0","id":2,"method":"shutdown","params":null}"#,
    );
    let _ = read_frame(&mut reader);
    send_frame(
        &mut stdin,
        r#"{"jsonrpc":"2.0","method":"exit","params":null}"#,
    );
    drop(stdin);
    let _ = child.wait();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn r1a_repl_blocks_extern_ffi_without_capability() {
    let mut child = Command::new(syn_bin())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn syn repl");

    {
        let stdin = child.stdin.as_mut().unwrap();
        writeln!(stdin, "extern \"C\" func getpid(): int;").unwrap();
        writeln!(stdin, "exit").unwrap();
    }

    let output = child.wait_with_output().expect("wait syn repl");
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        combined.contains("FFI-003") || combined.contains("--allow-ffi"),
        "REPL must reject extern FFI declaration without --allow-ffi; got:\n{combined}"
    );
}

#[test]
fn r1a_dap_rejects_allow_ffi_escalation_and_does_not_deadlock_on_readln() {
    let dir = make_temp_dir("dap_security");
    let ffi_file = dir.join("ffi_probe.syn");
    fs::write(
        &ffi_file,
        "extern \"C\" func getpid(): int;\nfunc main(): int { return getpid(); }\n",
    )
    .unwrap();

    // 1. DAP launch with `"allowFfi": true` must NOT bypass missing CLI `--allow-ffi`.
    let mut child = Command::new(syn_bin())
        .args(["debug", "--dap"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn syn debug --dap");
    let mut stdin = child.stdin.take().unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());

    send_frame(
        &mut stdin,
        r#"{"seq":1,"type":"request","command":"initialize","arguments":{"adapterID":"syntra"}}"#,
    );
    let _ = read_frame(&mut reader);
    let _ = read_frame(&mut reader); // initialized event

    let launch_req = format!(
        r#"{{"seq":2,"type":"request","command":"launch","arguments":{{"program":"{}","allowFfi":true}}}}"#,
        ffi_file.display().to_string().replace('\\', "\\\\")
    );
    send_frame(&mut stdin, &launch_req);
    let launch_resp = read_frame(&mut reader).expect("DAP launch response");
    assert!(
        launch_resp.contains("\"success\":false") && launch_resp.contains("FFI-003"),
        "DAP launch must reject allowFfi escalation with FFI-003; got: {launch_resp}"
    );
    send_frame(
        &mut stdin,
        r#"{"seq":3,"type":"request","command":"disconnect","arguments":{}}"#,
    );
    drop(stdin);
    let _ = child.wait();

    // 2. Program calling readln() under DAP must NOT deadlock the DAP stdin transport.
    let readln_file = dir.join("readln_prog.syn");
    fs::write(
        &readln_file,
        "func main(): int {\n    string s = readln();\n    return 0;\n}\n",
    )
    .unwrap();
    let mut child2 = Command::new(syn_bin())
        .args(["debug", "--dap"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn syn debug --dap for readln");
    let mut stdin2 = child2.stdin.take().unwrap();
    let mut reader2 = BufReader::new(child2.stdout.take().unwrap());
    send_frame(
        &mut stdin2,
        r#"{"seq":1,"type":"request","command":"initialize","arguments":{"adapterID":"syntra"}}"#,
    );
    let _ = read_frame(&mut reader2);
    let _ = read_frame(&mut reader2);
    let launch2 = format!(
        r#"{{"seq":2,"type":"request","command":"launch","arguments":{{"program":"{}","stopOnEntry":false}}}}"#,
        readln_file.display().to_string().replace('\\', "\\\\")
    );
    send_frame(&mut stdin2, &launch2);
    let launch2_resp = read_frame(&mut reader2).expect("DAP launch2 response");
    assert!(
        launch2_resp.contains("\"command\":\"launch\"")
            && launch2_resp.contains("\"success\":true"),
        "DAP launch should succeed; got: {launch2_resp}"
    );
    send_frame(
        &mut stdin2,
        r#"{"seq":3,"type":"request","command":"configurationDone","arguments":{}}"#,
    );
    let mut saw_terminated = false;
    for _ in 0..8 {
        if let Some(frame) = read_frame(&mut reader2) {
            if frame.contains("\"event\":\"terminated\"") {
                saw_terminated = true;
                break;
            }
        } else {
            break;
        }
    }
    assert!(
        saw_terminated,
        "DAP debuggee calling readln() must terminate cleanly without deadlocking stdin"
    );
    send_frame(
        &mut stdin2,
        r#"{"seq":4,"type":"request","command":"disconnect","arguments":{}}"#,
    );
    drop(stdin2);
    let _ = child2.wait();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn r1a_link_libs_rejects_flag_injection_and_readme_uses_syn_new() {
    let dir = make_temp_dir("link_libs_reject");
    fs::write(
        dir.join("syntra.toml"),
        "[package]\nname = \"bad_libs\"\nversion = \"1.0.0\"\n\n[build]\nlink_libs = [\"-evil\"]\n",
    )
    .unwrap();
    let src = dir.join("main.syn");
    fs::write(&src, "func main(): int { return 0; }\n").unwrap();

    let out = Command::new(syn_bin())
        .args(["build", src.to_str().unwrap()])
        .current_dir(&dir)
        .output()
        .expect("run syn build");
    assert!(
        !out.status.success(),
        "syn build must reject leading-dash link_libs flag injection"
    );

    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let readme = fs::read_to_string(repo_root.join("README.md")).expect("read README.md");
    assert!(readme.contains("syn new my_project"));
    assert!(!readme.contains("syn init my_project"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn r1b_safe_archive_blocks_all_five_edge_bypasses() {
    let dir = make_temp_dir("safe_archive_edges");

    // 1. GNU base-256 numeric overflow (0x80 followed by high bytes > u64::MAX)
    let mut big_base256 = [0u8; 12];
    big_base256[0] = 0x80;
    big_base256[1] = 0x01; // 2^80 > u64::MAX
    let mut overflow_tar = Vec::new();
    overflow_tar.extend_from_slice(&make_tar_header("overflow.syn", &big_base256, b'0'));
    overflow_tar.resize(overflow_tar.len() + 1024, 0);
    let gz_overflow = wrap_stored_gzip(&overflow_tar);
    let err1 =
        syntra_cli::safe_archive::extract_verified_targz_bytes(&gz_overflow, &dir.join("e1"))
            .expect_err("GNU base-256 overflow must fail");
    assert!(
        err1.contains("overflow"),
        "expected overflow error, got: {err1}"
    );

    // 2. Case-insensitive duplicate collision
    let tar_ci = build_tar_bytes(&[("Src/Main.syn", b"a"), ("src/main.syn", b"b")]);
    let gz_ci = wrap_stored_gzip(&tar_ci);
    let err2 = syntra_cli::safe_archive::extract_verified_targz_bytes(&gz_ci, &dir.join("e2"))
        .expect_err("case-insensitive duplicate must fail");
    assert!(
        err2.to_ascii_lowercase().contains("duplicate")
            || err2.to_ascii_lowercase().contains("case"),
        "expected case-insensitive duplicate error, got: {err2}"
    );
    assert!(
        !dir.join("e2").exists(),
        "rejected archive must not write to disk"
    );

    // 3. Implicit ancestor directory vs file collision (`a/b/c.syn` then file `a/b`)
    let tar_anc = build_tar_bytes(&[("a/b/c.syn", b"1"), ("a/b", b"2")]);
    let gz_anc = wrap_stored_gzip(&tar_anc);
    let err3 = syntra_cli::safe_archive::extract_verified_targz_bytes(&gz_anc, &dir.join("e3"))
        .expect_err("implicit ancestor directory vs file conflict must fail");
    assert!(
        err3.contains("conflict") || err3.contains("directory"),
        "expected directory conflict error, got: {err3}"
    );

    // 4. Windows NTFS ADS, reserved device name, trailing dot, and 0x7F
    for bad_name in [
        "foo.syn:ads",
        "CON.syn",
        "sub/nul",
        "trailing.",
        "del\x7fname.syn",
    ] {
        let tar_bad = build_tar_bytes(&[(bad_name, b"x")]);
        let gz_bad = wrap_stored_gzip(&tar_bad);
        let dst = dir.join("e4");
        assert!(
            syntra_cli::safe_archive::extract_verified_targz_bytes(&gz_bad, &dst).is_err(),
            "unsafe archive entry '{bad_name}' must be rejected"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn r1b_formatter_preserves_char_literals_and_multiline_strings() {
    let dir = make_temp_dir("fmt_chars");
    let file = dir.join("chars.syn");
    let src = concat!(
        "func main(): int {\n",
        "    char comma = ',';\n",
        "    char lbrace = '{';\n",
        "    char quote = '\"';\n",
        "    char esc = '\\'';\n",
        "    string multi = \"line1,\n{line2}\";\n",
        "    return 0;\n",
        "}\n",
    );
    fs::write(&file, src).unwrap();

    let status = Command::new(syn_bin())
        .args(["fmt", file.to_str().unwrap()])
        .status()
        .expect("run syn fmt");
    assert!(status.success(), "syn fmt should succeed");
    let formatted1 = fs::read_to_string(&file).unwrap();
    assert!(
        formatted1.contains("char comma = ',';"),
        "comma char literal must not be corrupted:\n{formatted1}"
    );
    assert!(
        formatted1.contains("char lbrace = '{';"),
        "brace char literal must not corrupt indentation:\n{formatted1}"
    );
    assert!(
        formatted1.contains("char quote = '\"';"),
        "quote char literal must not start a string:\n{formatted1}"
    );
    assert!(
        formatted1.contains("\"line1,\n{line2}\""),
        "multiline string contents must not be re-indented or spaced:\n{formatted1}"
    );

    // Idempotency check
    let status2 = Command::new(syn_bin())
        .args(["fmt", file.to_str().unwrap()])
        .status()
        .expect("run syn fmt twice");
    assert!(status2.success());
    let formatted2 = fs::read_to_string(&file).unwrap();
    assert_eq!(formatted1, formatted2, "syn fmt must be idempotent");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn r1b_docgen_avoids_subdir_and_index_collisions_and_guards_localstorage() {
    let dir = make_temp_dir("doc_collisions");
    fs::create_dir_all(dir.join("src/a")).unwrap();
    fs::create_dir_all(dir.join("src/b")).unwrap();
    fs::write(
        dir.join("src/index.syn"),
        "/// Root index fn\nfunc root_fn(): int { return 1; }\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/a/utils.syn"),
        "/// Alpha util\nfunc alpha_fn(): int { return 2; }\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/b/utils.syn"),
        "/// Beta util\nfunc beta_fn(): int { return 3; }\n",
    )
    .unwrap();
    let out_dir = dir.join("docs_out");

    let out = Command::new(syn_bin())
        .args([
            "doc",
            dir.join("src").to_str().unwrap(),
            "-f",
            "html",
            "-o",
            out_dir.to_str().unwrap(),
        ])
        .output()
        .expect("run syn doc");
    assert!(
        out.status.success(),
        "syn doc failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let index_html = fs::read_to_string(out_dir.join("index.html")).expect("index.html");
    assert!(
        index_html.contains("a__utils.html") && index_html.contains("b__utils.html"),
        "subdir utils.syn files must not overwrite each other; index.html:\n{index_html}"
    );
    assert!(
        out_dir.join("a__utils.html").is_file()
            && out_dir.join("b__utils.html").is_file()
            && out_dir.join("module_index.html").is_file(),
        "expected a__utils.html, b__utils.html, and module_index.html"
    );
    let search_js = fs::read_to_string(out_dir.join("search.js")).expect("search.js");
    assert!(
        search_js.contains("try") && search_js.contains("localStorage"),
        "search.js must wrap localStorage access in try/catch"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn r1b_mail_parse_strips_ansi_escape_sequences() {
    let dir = make_temp_dir("mail_ansi");
    let eml = dir.join("evil.eml");
    fs::write(
        &eml,
        "From: sender@example.com\r\nTo: victim@example.com\r\nSubject: Hello \x1b[31mRED\x1b[0m World\r\n\r\nBody \x1b]0;pwned\x07safe\r\n",
    )
    .unwrap();
    let out = Command::new(syn_bin())
        .args(["mail", "parse", eml.to_str().unwrap()])
        .output()
        .expect("run syn mail parse");
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !stdout.contains('\x1b'),
        "syn mail parse output must not contain raw ESC bytes: {stdout:?}"
    );
    assert!(stdout.contains("Hello RED World"));
    assert!(stdout.contains("Body safe"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn r1c_tier1_filename_validation_and_x86_64_seccomp_hardening() {
    assert!(is_valid_tier1_run_filename(
        "tier1_spec_12345_1700000000000_0.txt",
        "tier1_spec"
    ));
    assert!(is_valid_tier1_run_filename(
        "tier1_evidence_42_9999999_7.txt",
        "tier1_evidence"
    ));
    assert!(is_valid_tier1_run_filename("tier1_spec.txt", "tier1_spec"));
    for bad in [
        "other.txt",
        "tier1_spec_123_456.txt",
        "tier1_spec_../evil_0_0.txt",
        "tier1_spec_1_2_3.txt.bak",
        "tier1_spec_a_b_c.txt",
    ] {
        assert!(
            !is_valid_tier1_run_filename(bad, "tier1_spec"),
            "filename '{bad}' must be rejected"
        );
    }

    const AUDIT_ARCH_X86_64: u32 = 0xC000_003E;
    const SECCOMP_RET_ERRNO: u32 = 0x0005_0000;
    let eperm = 1u32;
    let prog = build_seccomp_bpf_filter(TargetArch::X86_64, eperm);
    let expected_errno = SECCOMP_RET_ERRNO | eperm;

    // 1. x32 ABI syscall bit (0x4000_0000 | write) must be rejected on x86_64
    let res_x32 = eval_seccomp_bpf(&prog, AUDIT_ARCH_X86_64, 0x4000_0000 | 1, 0).expect("eval x32");
    assert_eq!(res_x32, expected_errno, "x32 syscall bit must be blocked");

    // 2. clone(CLONE_NEWUSER) blocked, ordinary thread clone allowed
    let res_clone_ns =
        eval_seccomp_bpf(&prog, AUDIT_ARCH_X86_64, 56, 0x1000_0000).expect("eval clone ns");
    assert_eq!(
        res_clone_ns, expected_errno,
        "clone with CLONE_NEWUSER must be blocked"
    );
    let res_clone_thread =
        eval_seccomp_bpf(&prog, AUDIT_ARCH_X86_64, 56, 0x003d_0f00).expect("eval clone thread");
    assert_eq!(
        res_clone_thread, SECCOMP_RET_ALLOW,
        "ordinary thread clone must remain allowed"
    );

    // 3. Newly blocked x86_64 syscalls
    for nr in [319, 322, 320, 161, 248, 249, 250, 298, 304, 135] {
        let res = eval_seccomp_bpf(&prog, AUDIT_ARCH_X86_64, nr, 0).expect("eval blocked syscall");
        assert_eq!(res, expected_errno, "syscall {nr} must be blocked");
    }
}

#[test]
fn r1d_provenance_sir_digest_binds_ffi_c_types() {
    let base_ext = SirExternFunc {
        name: "c_fn".to_string(),
        abi: "C".to_string(),
        library: Some("m".to_string()),
        symbol: "c_fn".to_string(),
        params: vec![Type::Int],
        return_type: Type::Float,
        param_c_types: vec![FfiCType::I32],
        return_c_type: FfiCType::F32,
    };
    let mut mod_a = SirModule {
        name: "ffi_mod".to_string(),
        functions: Vec::new(),
        class_sizes: HashMap::new(),
        extern_funcs: vec![base_ext.clone()],
        ..Default::default()
    };
    let mut mod_b = mod_a.clone();
    mod_b.extern_funcs[0].param_c_types = vec![FfiCType::I64];

    let mut mod_c = mod_a.clone();
    mod_c.extern_funcs[0].return_c_type = FfiCType::F64;

    let d_a = compute_sir_digest(&mod_a);
    let d_b = compute_sir_digest(&mod_b);
    let d_c = compute_sir_digest(&mod_c);
    assert_ne!(d_a, d_b, "param_c_types mutation must change SIR digest");
    assert_ne!(d_a, d_c, "return_c_type mutation must change SIR digest");
    assert_ne!(d_b, d_c);

    // Empty vs non-empty extern_funcs always distinct
    mod_a.extern_funcs.clear();
    assert_ne!(compute_sir_digest(&mod_a), d_a);
}

#[test]
fn r1d_intelligence_verifier_registry_planner_evaluator_and_split_hardening() {
    let span = Span::new(0, 1);

    // 1. Verifier: ID-only spoofing with arbitrary precondition text fails closed
    let valid_mod = SirModule {
        name: "m".to_string(),
        functions: vec![SirFunction {
            name: "f".to_string(),
            params: vec![],
            return_type: Type::Int,
            entry_block: BlockId(0),
            blocks: vec![BasicBlock {
                id: BlockId(0),
                params: vec![],
                instructions: vec![Instruction {
                    result: ValueId(0),
                    ty: Type::Int,
                    op: Op::ConstInt(1),
                    span,
                }],
                terminator: Terminator::Return(Some(ValueId(0)), span),
            }],
        }],
        class_sizes: HashMap::new(),
        extern_funcs: Vec::new(),
        ..Default::default()
    };
    let mut spoofed = StrategyContract::new(
        "SIE-PROG-DCE",
        "Spoofed",
        "Attacker",
        StrategyScope::Module,
        99.0,
        "Low",
        "Neutral",
        "Spoof",
    )
    .with_precondition("arbitrary attacker prose");
    TrustedPreconditionVerifier::new().verify_contract(&mut spoofed, &valid_mod, None, None, true);
    assert_ne!(
        spoofed.status(),
        StrategyStatus::Verified,
        "ID-only spoofed precondition must never verify"
    );

    // 2. Verifier: Op::FuncAddr indirect cycle blocks SIE-PERF-INLINE-*
    let func_addr_mod = SirModule {
        name: "indirect".to_string(),
        functions: vec![SirFunction {
            name: "hot_fn".to_string(),
            params: vec![],
            return_type: Type::Int,
            entry_block: BlockId(0),
            blocks: vec![BasicBlock {
                id: BlockId(0),
                params: vec![],
                instructions: vec![
                    Instruction {
                        result: ValueId(0),
                        ty: Type::Int,
                        op: Op::FuncAddr {
                            func_name: "hot_fn".to_string(),
                        },
                        span,
                    },
                    Instruction {
                        result: ValueId(1),
                        ty: Type::Int,
                        op: Op::ConstInt(0),
                        span,
                    },
                ],
                terminator: Terminator::Return(Some(ValueId(1)), span),
            }],
        }],
        class_sizes: HashMap::new(),
        extern_funcs: Vec::new(),
        ..Default::default()
    };
    let mut prof = RuntimeProfileData::new();
    prof.functions.insert(
        "hot_fn".to_string(),
        FunctionProfile {
            name: "hot_fn".to_string(),
            call_count: 1000,
            total_duration: std::time::Duration::from_millis(5),
            allocation_count: 0,
        },
    );
    let mut inline_c = StrategyContract::new(
        "SIE-PERF-INLINE-hot_fn",
        "Inline hot_fn",
        "PerformanceAgent",
        StrategyScope::Function("hot_fn".to_string()),
        15.0,
        "Low",
        "Neutral",
        "Inline",
    )
    .with_precondition("Function is marked hot in profile lockfile");
    TrustedPreconditionVerifier::new().verify_contract(
        &mut inline_c,
        &func_addr_mod,
        None,
        Some(&prof),
        true,
    );
    assert_ne!(
        inline_c.status(),
        StrategyStatus::Verified,
        "FuncAddr self-reference must prevent inline verification"
    );

    // 3. Verifier: constant integer div-by-zero blocks SIE-PROG-CONST-FOLD
    let div0_mod = SirModule {
        name: "div0".to_string(),
        functions: vec![SirFunction {
            name: "f".to_string(),
            params: vec![],
            return_type: Type::Int,
            entry_block: BlockId(0),
            blocks: vec![BasicBlock {
                id: BlockId(0),
                params: vec![],
                instructions: vec![
                    Instruction {
                        result: ValueId(0),
                        ty: Type::Int,
                        op: Op::ConstInt(10),
                        span,
                    },
                    Instruction {
                        result: ValueId(1),
                        ty: Type::Int,
                        op: Op::ConstInt(0),
                        span,
                    },
                    Instruction {
                        result: ValueId(2),
                        ty: Type::Int,
                        op: Op::Binary {
                            op: BinaryOp::Div,
                            left: ValueId(0),
                            right: ValueId(1),
                        },
                        span,
                    },
                ],
                terminator: Terminator::Return(Some(ValueId(2)), span),
            }],
        }],
        class_sizes: HashMap::new(),
        extern_funcs: Vec::new(),
        ..Default::default()
    };
    let mut fold_c = StrategyContract::new(
        "SIE-PROG-CONST-FOLD",
        "ConstFold",
        "ProgrammeAgent",
        StrategyScope::Module,
        6.0,
        "Low",
        "Neutral",
        "Fold",
    )
    .with_precondition("Constant operand types verified");
    TrustedPreconditionVerifier::new().verify_contract(&mut fold_c, &div0_mod, None, None, true);
    assert_ne!(
        fold_c.status(),
        StrategyStatus::Verified,
        "constant division by zero must fail const-fold verification"
    );

    // 4. StrategyContract verification digest covers ranking & metadata fields
    let mut verified_dce = StrategyContract::new(
        "SIE-PROG-DCE",
        "Canonical Dead Code Elimination",
        "ProgrammeAgent",
        StrategyScope::Module,
        4.5,
        "Low",
        "Neutral",
        "DCE",
    )
    .with_precondition("Dominator tree and CFG verification verified");
    TrustedPreconditionVerifier::new().verify_contract(
        &mut verified_dce,
        &valid_mod,
        None,
        None,
        true,
    );
    assert_eq!(verified_dce.status(), StrategyStatus::Verified);
    assert!(verified_dce.has_valid_verification_digest());
    verified_dce.estimated_speedup_pct = 999.0;
    assert!(
        !verified_dce.has_valid_verification_digest(),
        "mutating estimated_speedup_pct must invalidate verification digest"
    );

    // 5. Registry: immutable revocation, active-version protection, stump bounds, fail-closed tamper load
    let mut reg = VersionedModelRegistry::new();
    let mut v2 = ModelPredictor::new_default_baseline();
    v2.metadata.version = "2.0.0".to_string();
    v2.metadata.digest = "v2_digest".to_string();
    v2.ensemble.version = "2.0.0".to_string();
    v2.ensemble.digest = "v2_digest".to_string();
    reg.register_model(v2.clone(), None).unwrap();
    reg.revoke("2.0.0", "compromised", None).unwrap();
    assert!(
        reg.register_model(v2, None).is_err(),
        "revoked model version must never be un-revoked via register_model"
    );

    let mut unapproved_active = ModelPredictor::new_default_baseline();
    unapproved_active.metadata.is_approved = false;
    assert!(
        reg.register_model(unapproved_active, None).is_err(),
        "cannot overwrite active version with unapproved model"
    );

    let mut bad_stump_model = ModelPredictor::new_default_baseline();
    bad_stump_model.metadata.version = "3.0.0".to_string();
    bad_stump_model.ensemble.version = "3.0.0".to_string();
    bad_stump_model.ensemble.stumps.push(DecisionStump {
        feature_idx: 99,
        threshold: 1.0,
        left_val: 1.0,
        right_val: 1.0,
        weight: 1.0,
    });
    assert!(
        reg.register_model(bad_stump_model, None).is_err(),
        "out-of-range feature_idx must be rejected"
    );

    let tmp_dir = make_temp_dir("intel_tamper");
    let bad_reg_path = tmp_dir.join("registry.json");
    fs::write(&bad_reg_path, "{corrupt json").unwrap();
    assert!(
        IntelligenceCoordinator::try_from_paths(
            PolicyMode::Approve,
            &tmp_dir.join("missing.jsonl"),
            &bad_reg_path,
        )
        .is_err(),
        "tampered registry manifest must fail closed in try_from_paths"
    );
    assert!(
        VersionedModelRegistry::load_or_default(&bad_reg_path)
            .active_model()
            .is_none(),
        "tampered registry manifest must fail closed with no active model"
    );

    // 6. Planner & Evaluator NaN non-panic + tie-averaged Spearman + strict JSONL + split_train_test anti-leakage
    let planner = StrategyPlanner::new();
    let nan_strat = StrategyContract::new(
        "NAN-TEST",
        "NaN",
        "Test",
        StrategyScope::Module,
        f64::NAN,
        "Low",
        "Neutral",
        "NaN",
    );
    let ok_strat = StrategyContract::new(
        "OK-TEST",
        "OK",
        "Test",
        StrategyScope::Module,
        5.0,
        "Low",
        "Neutral",
        "OK",
    );
    let plans = planner.plan(vec![nan_strat, ok_strat]);
    assert!(!plans.is_empty());
    assert!(plans
        .iter()
        .all(|p| p.strategies.iter().all(|s| s.id != "NAN-TEST")));

    assert!(ModelEvaluator::compute_spearman_correlation(&[f64::NAN, 1.0], &[1.0, 2.0]).is_nan());
    let tied_rho = ModelEvaluator::compute_spearman_correlation(&[1.0, 1.0, 2.0], &[1.0, 1.0, 2.0]);
    assert!(
        (tied_rho - 1.0).abs() < 1e-9,
        "identical tied series must have Spearman correlation 1.0, got {tied_rho}"
    );

    // Single-record held-out dataset must fail promotion gate (MIN_HELD_OUT_SAMPLES = 2)
    let mut one_ds = OptimizationDataset::new();
    one_ds.append(TrainingRecord {
        feature_schema_version: "1.0.0".to_string(),
        experiment_id: "e1".to_string(),
        candidate_digest: "c1".to_string(),
        program_digest: "p1".to_string(),
        workload_id: "w1".to_string(),
        features: ProgramFeatures {
            total_functions: 1,
            total_instructions: 20,
            total_allocations: 1,
            loop_count: 1,
            call_count: 1,
        },
        target_os: std::env::consts::OS.to_string(),
        target_arch: std::env::consts::ARCH.to_string(),
        candidate_id: "cand1".to_string(),
        strategy_name: "EscapePromoted".to_string(),
        correctness_passed: true,
        compile_time_ms: 10,
        mean_latency_us: 100.0,
        speedup_factor: 1.1,
        binary_size_bytes: 1024,
        sample_count: 3,
        measurement_uncertainty: 0.01,
        is_pareto_optimal: true,
        failure_reason: None,
    });
    let base_ens = SupervisedEnsembleModel::new_default_baseline(std::env::consts::ARCH);
    assert!(matches!(
        ModelEvaluator::evaluate_for_promotion(&base_ens, &base_ens, &one_ds),
        PromotionGateDecision::Rejected { .. }
    ));

    // split_train_test: same program_digest across distinct workload_ids must NOT leak across splits
    let mut leak_ds = OptimizationDataset::new();
    let rec0 = one_ds.records[0].clone();
    let mut rec1 = rec0.clone();
    rec1.workload_id = "w2_alias".to_string(); // same program_digest "p1"
    let mut rec2 = rec0.clone();
    rec2.workload_id = "w3".to_string();
    rec2.program_digest = "p2".to_string();
    leak_ds.append(rec0);
    leak_ds.append(rec1);
    leak_ds.append(rec2);
    let (train, test) = leak_ds.split_train_test(0.5);
    assert!(
        !train.records.is_empty() && !test.records.is_empty(),
        "2 independent groups must produce non-empty train AND test splits"
    );
    let train_progs: std::collections::HashSet<_> =
        train.records.iter().map(|r| &r.program_digest).collect();
    let test_progs: std::collections::HashSet<_> =
        test.records.iter().map(|r| &r.program_digest).collect();
    assert!(
        train_progs.is_disjoint(&test_progs),
        "program_digest must never leak across train/test splits"
    );

    // Strict JSONL loader must fail closed on malformed line
    let strict_jsonl = tmp_dir.join("strict.jsonl");
    fs::write(
        &strict_jsonl,
        format!(
            "{}\n{{malformed json}}\n",
            leak_ds.records[0].to_json_line()
        ),
    )
    .unwrap();
    assert!(
        OptimizationDataset::load_validated_strict_from_file(&strict_jsonl).is_err(),
        "strict approval loader must fail closed on malformed JSONL lines"
    );
    let _ = fs::remove_dir_all(&tmp_dir);
}

#[test]
fn r1d_ci_workflows_and_installers_hardened() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();

    let release_yml = fs::read_to_string(repo_root.join(".github/workflows/release.yml")).unwrap();
    assert!(
        !release_yml.contains("TAG=\"${{ inputs.tag }}\""),
        "release.yml must not interpolate inputs.tag directly into bash run:"
    );
    assert!(release_yml.contains("INPUT_TAG: ${{ inputs.tag }}"));
    assert!(release_yml.contains("libsqlite3-dev") && release_yml.contains("clang"));

    let sandbox_yml =
        fs::read_to_string(repo_root.join(".github/workflows/linux-strict-sandbox.yml")).unwrap();
    assert!(
        !sandbox_yml.contains("fromJSON(format("),
        "linux-strict-sandbox.yml must not use fromJSON(format(...)) expression injection"
    );
    assert!(sandbox_yml.contains("type: choice"));

    let ci_yml = fs::read_to_string(repo_root.join(".github/workflows/ci.yml")).unwrap();
    assert!(ci_yml.contains("rust-and-c-cargo-"));
    assert!(ci_yml.contains("vscode-cargo-"));

    let install_sh = fs::read_to_string(repo_root.join("scripts/install.sh")).unwrap();
    assert!(install_sh.contains("tar -tvzf"));
    assert!(install_sh.contains("^[lhbcps]"));
    assert!(install_sh.contains("rc=$?"));

    let install_ps1 = fs::read_to_string(repo_root.join("scripts/install.ps1")).unwrap();
    assert!(install_ps1.contains("Tls12"));
    assert!(install_ps1.contains("-UseBasicParsing"));
    assert!(install_ps1.contains("^v\\d+\\.\\d+\\.\\d+([-.][A-Za-z0-9.]+)?$"));
}
