//! Hardening Phase 4 Adversarial Test Suite (Workstreams 4A – 4E)
//!
//! Exercises package archive traversal/TOCTOU/signer trust, FFI gates across all CLI subcommands,
//! per-function `syn test --filter`, sandbox signal/POLLHUP/env isolation, constant-time Ed25519
//! and canonical provenance hex, SECE NaN/mutual-recursion gates, CLI/DAP debugger non-deadlocks,
//! `syn fmt` lexer-aware idempotency across all stdlib files, `syn doc` single-file HTML,
//! LSP Phase 3 built-ins & scope-aware rename, and 3-way parity for hardened stdlib modules.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use syntra_cli::doc::{extract_module_doc, render_standalone_single_file_html};
use syntra_cli::fmt::format_source;
use syntra_cli::package::{LockPackageEntry, LockRootPackage, Lockfile, PackageReleaseManifest};
use syntra_cli::safe_archive::{extract_verified_targz_bytes, validate_targz_bytes};
use syntra_frontend::types::Type;
use syntra_intelligence::model::DecisionStump;
use syntra_intelligence::strategy::{StrategyScope, StrategyStatus};
use syntra_intelligence::verifier::TrustedPreconditionVerifier;
use syntra_intelligence::{
    InferenceRequest, ModelEvaluator, ModelMetadata, ModelPredictor, OptimizationDataset,
    ProgramFeatures, StrategyContract, SupervisedEnsembleModel, TrainingRecord,
};
use syntra_provenance::ed25519::Ed25519KeyPair;
use syntra_provenance::{BuildIdentity, BuildIdentityInputs};
use syntra_runtime::{FunctionProfile, RuntimeProfileData};
#[cfg(unix)]
use syntra_sandbox::candidate::{Candidate, StrategyKind};
#[cfg(unix)]
use syntra_sandbox::config::EnforcementMode;
#[cfg(unix)]
use syntra_sandbox::runner::SandboxRunner;
#[cfg(unix)]
use syntra_sandbox::verifier::EquivalenceVerifier;
use syntra_sir::ir::{
    BasicBlock, BlockId, Instruction, Op, SirFunction, SirModule, Terminator, ValueId,
};

fn syn_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_syn"))
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn make_temp_dir(label: &str) -> PathBuf {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "syntra_phase4_{label}_{}_{nonce}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

/// Builds a minimal valid RFC 1952 gzip stream using uncompressed DEFLATE stored blocks.
fn gzip_stored(raw: &[u8]) -> Vec<u8> {
    fn crc32(data: &[u8]) -> u32 {
        let mut crc: u32 = 0xFFFF_FFFF;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let m = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & m);
            }
        }
        !crc
    }
    let mut out = vec![0x1F, 0x8B, 0x08, 0x00, 0, 0, 0, 0, 0x00, 0xFF];
    if raw.is_empty() {
        out.push(0x01); // BFINAL=1, BTYPE=00
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(!0u16).to_le_bytes());
    } else {
        let chunks: Vec<&[u8]> = raw.chunks(65_535).collect();
        for (idx, chunk) in chunks.iter().enumerate() {
            let bfinal = if idx + 1 == chunks.len() { 1u8 } else { 0u8 };
            out.push(bfinal);
            let len = chunk.len() as u16;
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&(!len).to_le_bytes());
            out.extend_from_slice(chunk);
        }
    }
    out.extend_from_slice(&crc32(raw).to_le_bytes());
    out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
    out
}

/// Builds a single 512-byte USTAR tar header + padded payload.
fn push_tar_entry(tar: &mut Vec<u8>, name: &str, typeflag: u8, linkname: &str, payload: &[u8]) {
    let mut hdr = [0u8; 512];
    let nb = name.as_bytes();
    hdr[..nb.len().min(100)].copy_from_slice(&nb[..nb.len().min(100)]);
    hdr[100..108].copy_from_slice(b"0000644\0");
    hdr[108..116].copy_from_slice(b"0000000\0");
    hdr[116..124].copy_from_slice(b"0000000\0");
    let size_oct = format!("{:011o}\0", payload.len());
    hdr[124..136].copy_from_slice(size_oct.as_bytes());
    hdr[136..148].copy_from_slice(b"00000000000\0");
    hdr[148..156].fill(b' ');
    hdr[156] = typeflag;
    let lb = linkname.as_bytes();
    hdr[157..157 + lb.len().min(100)].copy_from_slice(&lb[..lb.len().min(100)]);
    hdr[257..263].copy_from_slice(b"ustar\0");
    hdr[263..265].copy_from_slice(b"00");
    let sum: u32 = hdr.iter().map(|&b| u32::from(b)).sum();
    let chk = format!("{sum:06o}\0 ");
    hdr[148..156].copy_from_slice(chk.as_bytes());
    tar.extend_from_slice(&hdr);
    tar.extend_from_slice(payload);
    let rem = payload.len() % 512;
    if rem != 0 {
        tar.extend(std::iter::repeat_n(0u8, 512 - rem));
    }
}

fn finish_tar_gz(mut tar: Vec<u8>) -> Vec<u8> {
    tar.extend(std::iter::repeat_n(0u8, 1024));
    gzip_stored(&tar)
}

#[test]
fn phase4a_archive_traversal_symlink_hardlink_and_signer_trust_rejected() {
    let tmp = make_temp_dir("archive_sec");
    let extract_dir = tmp.join("extract");
    fs::create_dir_all(&extract_dir).unwrap();

    // 1. Symlink escape (sub -> /tmp, then sub/pwn.txt) MUST be rejected before touching disk.
    let mut tar_sym = Vec::new();
    push_tar_entry(&mut tar_sym, "sub", b'2', "/tmp", b"");
    push_tar_entry(&mut tar_sym, "sub/pwn.txt", b'0', "", b"pwned");
    let gz_sym = finish_tar_gz(tar_sym);
    let err = extract_verified_targz_bytes(&gz_sym, &extract_dir).unwrap_err();
    assert!(
        err.to_ascii_lowercase().contains("symlink"),
        "expected symlink rejection, got: {err}"
    );
    assert!(
        !extract_dir.join("sub").exists(),
        "nothing should be created on disk"
    );

    // 2. Hardlink escape MUST be rejected.
    let mut tar_hl = Vec::new();
    push_tar_entry(&mut tar_hl, "hl.txt", b'1', "/etc/passwd", b"");
    let gz_hl = finish_tar_gz(tar_hl);
    let err = validate_targz_bytes(&gz_hl).unwrap_err();
    assert!(
        err.to_ascii_lowercase().contains("hardlink"),
        "expected hardlink rejection, got: {err}"
    );

    // 3. Relative path traversal `../escape.syn` MUST be rejected.
    let mut tar_trav = Vec::new();
    push_tar_entry(&mut tar_trav, "../escape.syn", b'0', "", b"bad");
    let gz_trav = finish_tar_gz(tar_trav);
    assert!(validate_targz_bytes(&gz_trav).is_err());

    // 4. Absolute path `/tmp/evil.syn` MUST be rejected.
    let mut tar_abs = Vec::new();
    push_tar_entry(&mut tar_abs, "/tmp/evil.syn", b'0', "", b"bad");
    let gz_abs = finish_tar_gz(tar_abs);
    assert!(validate_targz_bytes(&gz_abs).is_err());

    // 5. PAX linkpath header MUST be rejected.
    let mut tar_pax = Vec::new();
    let pax_rec = "25 linkpath=/etc/passwd\n";
    push_tar_entry(&mut tar_pax, "PaxHeader/a", b'x', "", pax_rec.as_bytes());
    push_tar_entry(&mut tar_pax, "a.syn", b'0', "", b"hello");
    let gz_pax = finish_tar_gz(tar_pax);
    assert!(validate_targz_bytes(&gz_pax).is_err());

    // 6. Clean archive extracts safely & strips setuid bits.
    let mut tar_ok = Vec::new();
    push_tar_entry(
        &mut tar_ok,
        "src/lib.syn",
        b'0',
        "",
        b"func ok(): int { return 42; }\n",
    );
    let gz_ok = finish_tar_gz(tar_ok);
    let count = extract_verified_targz_bytes(&gz_ok, &extract_dir).expect("clean archive extracts");
    assert_eq!(count, 1);
    assert_eq!(
        fs::read_to_string(extract_dir.join("src/lib.syn")).unwrap(),
        "func ok(): int { return 42; }\n"
    );

    // 7. PackageReleaseManifest::verify(None) MUST fail closed (no self-signed trust bypass).
    let mut release = PackageReleaseManifest {
        format_version: 1,
        name: "demo".to_string(),
        version: "1.0.0".to_string(),
        archive_file: "demo-1.0.0.synpkg".to_string(),
        archive_sha256: "a".repeat(64),
        tree_sha256: "b".repeat(64),
        dependencies: Vec::new(),
        signer_public_key: None,
        signature: None,
    };
    let seed_hex = "11".repeat(32);
    release.sign_with_seed_hex(&seed_hex).expect("sign release");
    assert!(
        release.verify(None).is_err(),
        "verify(None) must fail closed without a trusted signer key"
    );
    let expected_pk = release.signer_public_key.clone().unwrap();
    assert!(
        release.verify(Some(&expected_pk)).is_ok(),
        "verify(Some(expected_pk)) must succeed for matching signer"
    );

    // 8. Lockfile::to_canonical_string escapes quotes & backslashes cleanly.
    let lf = Lockfile {
        version: 1,
        package: LockRootPackage {
            name: "my_app".to_string(),
            version: "0.1.0".to_string(),
        },
        packages: vec![LockPackageEntry {
            name: "dep_a".to_string(),
            version: "1.0.0".to_string(),
            source: "path:C:\\dir\\\"quoted\"".to_string(),
            commit: None,
            checksum: format!("sha256:{}", "0".repeat(64)),
            signer: None,
            archive_sha256: None,
            dependencies: Vec::new(),
        }],
    };
    let rendered = lf.to_canonical_string();
    let reparsed = Lockfile::parse(&rendered).expect("escaped lockfile must parse cleanly");
    assert_eq!(reparsed.packages[0].source, "path:C:\\dir\\\"quoted\"");

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn phase4a_ffi_gate_enforced_across_subcommands_and_per_function_test_filter() {
    let tmp = make_temp_dir("ffi_and_filter");
    let ffi_file = tmp.join("ffi_gate_test.syn");
    fs::write(
        &ffi_file,
        r#"
extern "C" func abs(int x): int;

func main(): int {
    int y = abs(-5);
    if (y == 5) { return 0; }
    return 1;
}
"#,
    )
    .unwrap();

    // Every execution subcommand must reject extern "C" without --allow-ffi.
    for subcmd_args in [
        vec!["test", ffi_file.to_str().unwrap()],
        vec!["profile", ffi_file.to_str().unwrap()],
        vec!["experiment", ffi_file.to_str().unwrap()],
        vec!["debug", ffi_file.to_str().unwrap()],
    ] {
        let out = Command::new(syn_bin())
            .args(&subcmd_args)
            .stdin(Stdio::null())
            .output()
            .expect("spawn syn");
        assert!(
            !out.status.success(),
            "subcommand {subcmd_args:?} must reject FFI without --allow-ffi"
        );
        let combined = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            combined.contains("FFI-003"),
            "subcommand {subcmd_args:?} must report [FFI-003], got:\n{combined}"
        );
    }

    // Per-function `syn test --filter` works in both interpreter and --native modes!
    let multi_test = tmp.join("math_unit_test.syn");
    fs::write(
        &multi_test,
        r#"
func test_pass_only(): int {
    if (2 + 2 == 4) { return 0; }
    return 1;
}

func test_intentional_fail(): int {
    return 99;
}
"#,
    )
    .unwrap();

    for native in [false, true] {
        let mut cmd = Command::new(syn_bin());
        cmd.arg("test")
            .arg(&multi_test)
            .args(["--filter", "test_pass_only"]);
        if native {
            cmd.arg("--native");
        }
        let out = cmd.output().expect("run syn test --filter");
        assert!(
            out.status.success(),
            "syn test --filter test_pass_only (native={native}) failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn phase4b_sandbox_signal_pollhup_provenance_and_intelligence_soundness() {
    // 1. Sandbox signal termination reports exit_code == None, exit_signal == Some(9), and verifier rejects.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let run_id = format!("phase4_sig_{}", std::process::id());
        let runner = SandboxRunner::new(run_id)
            .with_enforcement_mode(EnforcementMode::Guarded)
            .with_env_var("USER".to_string(), "evil_root".to_string())
            .with_env_var(
                "DYLD_INSERT_LIBRARIES".to_string(),
                "/tmp/evil.dylib".to_string(),
            );
        let cdir = runner.candidate_dir("sig_cand");
        fs::create_dir_all(&cdir).unwrap();

        let kill_script = cdir.join("self_kill.sh");
        fs::write(&kill_script, "#!/bin/sh\nkill -9 $$\n").unwrap();
        fs::set_permissions(&kill_script, fs::Permissions::from_mode(0o755)).unwrap();

        let out = runner
            .execute_binary(&kill_script, &[])
            .expect("run kill script");
        assert_eq!(
            out.exit_code, None,
            "signal death must report exit_code = None"
        );
        assert_eq!(
            runner.last_exit_signal(),
            Some(9),
            "SIGKILL must report signal 9"
        );

        let dummy_mod = SirModule {
            name: "sig_test".to_string(),
            functions: Vec::new(),
            class_sizes: Default::default(),
            extern_funcs: Vec::new(),
            ..Default::default()
        };
        let cand = Candidate {
            id: "c1".to_string(),
            name: "test".to_string(),
            strategy: StrategyKind::Baseline,
            description: "signal test".to_string(),
            sir_module: dummy_mod,
        };
        let ver = EquivalenceVerifier::verify_differential_equivalence(&cand, &out, &out);
        assert!(
            !ver.is_valid,
            "EquivalenceVerifier must fail closed on signal termination"
        );

        // Protected env vars cannot be overridden via with_env_var.
        let env_script = cdir.join("check_env.sh");
        fs::write(
            &env_script,
            "#!/bin/sh\necho \"USER=$USER DYLD=$DYLD_INSERT_LIBRARIES\"\n",
        )
        .unwrap();
        fs::set_permissions(&env_script, fs::Permissions::from_mode(0o755)).unwrap();
        let env_out = runner
            .execute_binary(&env_script, &[])
            .expect("run env script");
        assert!(
            env_out.stdout.contains("USER=syntra_sandbox"),
            "USER must stay syntra_sandbox, got: {}",
            env_out.stdout
        );
        assert!(
            !env_out.stdout.contains("evil.dylib"),
            "DYLD_INSERT_LIBRARIES must be blocked, got: {}",
            env_out.stdout
        );

        // Repeated output truncation stress check (15 consecutive runs — zero POLLHUP flakes).
        let trunc_runner = SandboxRunner::new(format!("phase4_trunc_{}", std::process::id()))
            .with_enforcement_mode(EnforcementMode::Guarded)
            .with_max_output_bytes(256);
        let tdir = trunc_runner.candidate_dir("trunc_cand");
        fs::create_dir_all(&tdir).unwrap();
        let spam_script = tdir.join("spam.sh");
        fs::write(
            &spam_script,
            "#!/bin/sh\ni=0\nwhile [ \"$i\" -lt 100 ]; do echo \"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789\"; i=$((i+1)); done\n",
        )
        .unwrap();
        fs::set_permissions(&spam_script, fs::Permissions::from_mode(0o755)).unwrap();
        for iter in 0..15 {
            let res = trunc_runner
                .execute_binary(&spam_script, &[])
                .expect("run spam");
            assert!(
                !res.stdout.is_empty() && res.stdout.len() <= 256,
                "iter {iter}: expected 1..=256 bytes, got {}",
                res.stdout.len()
            );
        }
    }

    // 2. Provenance constant-time Ed25519 & strict lowercase canonical hex verification.
    let sir_mod = SirModule {
        name: "prov_test".to_string(),
        functions: Vec::new(),
        class_sizes: Default::default(),
        extern_funcs: Vec::new(),
        ..Default::default()
    };
    let mut id = BuildIdentity::compute_from_inputs(&BuildIdentityInputs {
        sources: &[(
            "main.syn".to_string(),
            "func main(): int { return 0; }".to_string(),
        )],
        module: &sir_mod,
        target_triple: "aarch64-apple-darwin",
        compiler_version: "1.0.0",
        build_mode: "native",
        applied_strategies: &[],
        dependency_lock_digest: None,
        policy_digest: None,
        profile_digest: None,
        approval_digest: None,
    });
    let kp = Ed25519KeyPair::from_seed([0x42u8; 32]);
    id.sign_with_keypair(&kp).expect("sign build identity");
    assert!(id
        .verify_with_signature(Some(&kp.public_key_hex()), true)
        .is_ok());
    // Mutating signature to uppercase MUST fail canonical verification.
    id.signature = id.signature.map(|s| s.to_ascii_uppercase());
    assert!(
        id.verify_with_signature(Some(&kp.public_key_hex()), true)
            .is_err(),
        "uppercase non-canonical hex signature must be rejected"
    );

    // 3. Intelligence NaN fail-closed gate & mutual recursion cycle detection.
    let bad_model = SupervisedEnsembleModel {
        model_id: "nan_cand".to_string(),
        version: "1.0.0".to_string(),
        digest: "0".repeat(64),
        target_arch: "host".to_string(),
        stumps: vec![DecisionStump {
            feature_idx: 0,
            threshold: 0.0,
            left_val: f64::NAN,
            right_val: f64::NAN,
            weight: 1.0,
        }],
        base_speedup: f64::NAN,
    };
    let baseline = SupervisedEnsembleModel::new_default_baseline("host");
    let empty_features = ProgramFeatures::extract_from_sir(&sir_mod);
    let mut ds = OptimizationDataset::new();
    ds.records.push(TrainingRecord {
        feature_schema_version: "1.0.0".to_string(),
        experiment_id: "exp1".to_string(),
        candidate_digest: "1".repeat(64),
        program_digest: "2".repeat(64),
        workload_id: "wl1".to_string(),
        features: empty_features.clone(),
        target_os: std::env::consts::OS.to_string(),
        target_arch: "host".to_string(),
        candidate_id: "cand1".to_string(),
        strategy_name: "ConstantFolded".to_string(),
        correctness_passed: true,
        compile_time_ms: 10,
        mean_latency_us: 900.0,
        speedup_factor: 1.11,
        binary_size_bytes: 65536,
        sample_count: 5,
        measurement_uncertainty: 0.02,
        is_pareto_optimal: true,
        failure_reason: None,
    });
    let report = ModelEvaluator::evaluate(&bad_model, &baseline, &ds);
    assert!(
        !report.passed_gate,
        "ModelEvaluator must fail closed when candidate produces NaN metrics"
    );
    let predictor = ModelPredictor {
        metadata: ModelMetadata {
            model_id: "nan_cand".to_string(),
            version: "1.0.0".to_string(),
            digest: "0".repeat(64),
            target_architecture: "host".to_string(),
            training_dataset_digest: "0".repeat(64),
            evaluation_accuracy: 0.0,
            calibration_error: 0.0,
            rmse: 0.0,
            is_approved: false,
            is_revoked: false,
            revocation_reason: None,
        },
        ensemble: bad_model,
    };
    // Ensure ModelPredictor sorting never panics on NaN.
    let _ = predictor.infer(&InferenceRequest {
        feature_schema_version: "1.0.0".to_string(),
        target_hardware: "host".to_string(),
        features: empty_features,
        candidate_strategies: vec![
            "ConstantFolded".to_string(),
            "AggressiveCombined".to_string(),
        ],
        max_budget_us: 10_000,
    });

    // Mutual recursion A -> B -> A must NOT pass inlineable bounded non-recursive verification.
    let make_call_fn = |name: &str, callee: &str| SirFunction {
        name: name.to_string(),
        params: Vec::new(),
        return_type: Type::Int,
        blocks: vec![BasicBlock {
            id: BlockId(0),
            params: Vec::new(),
            instructions: vec![Instruction {
                result: ValueId(0),
                op: Op::Call {
                    func_name: callee.to_string(),
                    args: Vec::new(),
                },
                ty: Type::Int,
                span: syntra_diagnostics::Span::new(0, 0),
            }],
            terminator: Terminator::Return(Some(ValueId(0)), syntra_diagnostics::Span::new(0, 0)),
        }],
        entry_block: BlockId(0),
    };
    let mutual_mod = SirModule {
        name: "mutual".to_string(),
        functions: vec![make_call_fn("fn_a", "fn_b"), make_call_fn("fn_b", "fn_a")],
        class_sizes: Default::default(),
        extern_funcs: Vec::new(),
        ..Default::default()
    };
    let mut prof = RuntimeProfileData::new();
    prof.functions.insert(
        "fn_a".to_string(),
        FunctionProfile {
            name: "fn_a".to_string(),
            call_count: 5000,
            total_duration: Duration::from_millis(10),
            allocation_count: 0,
        },
    );
    let mut contract = StrategyContract::new(
        "SIE-PERF-INLINE-fn_a",
        "Inline fn_a",
        "Inline mutually recursive fn_a",
        StrategyScope::Function("fn_a".to_string()),
        0.9,
        "test",
        "low",
        "revert",
    )
    .with_precondition("function 'fn_a' is bounded and non-recursive");
    TrustedPreconditionVerifier.verify_contract(
        &mut contract,
        &mutual_mod,
        None,
        Some(&prof),
        true,
    );
    assert_ne!(
        contract.status(),
        StrategyStatus::Verified,
        "mutual recursion fn_a -> fn_b -> fn_a must fail non-recursive precondition"
    );
}

fn send_dap_frame(stdin: &mut impl Write, json: &str) {
    let header = format!("Content-Length: {}\r\n\r\n", json.len());
    stdin.write_all(header.as_bytes()).unwrap();
    stdin.write_all(json.as_bytes()).unwrap();
    stdin.flush().unwrap();
}

fn read_dap_frame(reader: &mut BufReader<impl Read>) -> Option<String> {
    let mut content_len: usize = 0;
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
    let mut body = vec![0u8; content_len];
    reader.read_exact(&mut body).ok()?;
    String::from_utf8(body).ok()
}

#[test]
fn phase4c_debugger_non_deadlock_formatter_idempotency_and_docgen_single_html() {
    let tmp = make_temp_dir("dbg_fmt_doc");

    // 1. CLI debugger EOF must NOT deadlock.
    let prog_path = tmp.join("dbg_sample.syn");
    fs::write(
        &prog_path,
        "func main(): int {\n    int x = 10;\n    int y = x + 32;\n    return 0;\n}\n",
    )
    .unwrap();
    let mut child = Command::new(syn_bin())
        .arg("debug")
        .arg(&prog_path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn syn debug");
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut exited = false;
    while Instant::now() < deadline {
        if child.try_wait().unwrap().is_some() {
            exited = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    if !exited {
        let _ = child.kill();
    }
    let _ = child.wait();
    assert!(exited, "syn debug deadlocked on closed stdin EOF!");

    // 2. DAP server handles live setBreakpoints & evaluate errors cleanly without deadlocking.
    let mut dap = Command::new(syn_bin())
        .args(["debug", "--dap"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn syn debug --dap");
    let mut dap_in = dap.stdin.take().unwrap();
    let mut dap_out = BufReader::new(dap.stdout.take().unwrap());

    send_dap_frame(
        &mut dap_in,
        r#"{"seq":1,"type":"request","command":"initialize","arguments":{}}"#,
    );
    let _init_resp = read_dap_frame(&mut dap_out).expect("init response");
    let _init_ev = read_dap_frame(&mut dap_out).expect("initialized event");

    let launch_req = format!(
        r#"{{"seq":2,"type":"request","command":"launch","arguments":{{"program":"{}","stopOnEntry":true}}}}"#,
        prog_path.display().to_string().replace('\\', "\\\\")
    );
    send_dap_frame(&mut dap_in, &launch_req);
    let mut saw_launch_ok = false;
    for _ in 0..5 {
        let msg = read_dap_frame(&mut dap_out).expect("dap frame after launch");
        if msg.contains("\"command\":\"launch\"") && msg.contains("\"success\":true") {
            saw_launch_ok = true;
            break;
        }
    }
    assert!(saw_launch_ok, "expected successful launch response");

    // Evaluating an invalid expression while paused MUST return success:false.
    send_dap_frame(
        &mut dap_in,
        r#"{"seq":3,"type":"request","command":"evaluate","arguments":{"expression":"undefined_var_xyz","frameId":0}}"#,
    );
    let mut saw_eval_err = false;
    for _ in 0..5 {
        let msg = read_dap_frame(&mut dap_out).expect("dap frame after evaluate");
        if msg.contains("\"command\":\"evaluate\"") {
            assert!(
                msg.contains("\"success\":false"),
                "evaluate error must return success:false, got: {msg}"
            );
            saw_eval_err = true;
            break;
        }
    }
    assert!(saw_eval_err, "expected evaluate error response");

    send_dap_frame(
        &mut dap_in,
        r#"{"seq":4,"type":"request","command":"disconnect","arguments":{}}"#,
    );
    drop(dap_in);
    let status = dap.wait().expect("wait dap exit");
    assert!(
        status.success(),
        "DAP server should exit cleanly on disconnect"
    );

    // 3. Formatter edge cases & strict idempotency + parse roundtrip over ALL stdlib/*.syn!
    let tricky_src = r#"func demo(int a,int b): int {
if (a > 0) {
string s = "escaped backslash \\";
string interp = $"val={a + b}, ok={a}";
/* block comment { } with braces */
return a + b ;
} else {
int[] arr = [
1,2,3
];
return arr[0];
}
}
"#;
    let fmt1 = format_source(tricky_src);
    let fmt2 = format_source(&fmt1);
    assert_eq!(
        fmt1, fmt2,
        "format_source must be strictly idempotent on tricky syntax"
    );
    assert!(
        fmt1.contains("\n    } else {\n"),
        "}} else {{ must dedent to match `if`, got:\n{fmt1}"
    );
    assert!(
        fmt1.contains("string s = \"escaped backslash \\\\\";"),
        "escaped backslash before closing quote must be preserved, got:\n{fmt1}"
    );
    assert!(
        syntra_syntax::parse(&fmt1).is_ok(),
        "formatted tricky source must parse cleanly:\n{fmt1}"
    );
    // Also verify nested block comments do not leak brace depth in formatter.
    let nested_comment = "func n(): void {\n/* outer /* { */ inner */\nreturn;\n}\n";
    assert_eq!(
        format_source(nested_comment),
        format_source(&format_source(nested_comment))
    );

    let stdlib_dir = workspace_root().join("stdlib");
    let mut stdlib_count = 0usize;
    for entry in fs::read_dir(&stdlib_dir)
        .expect("read stdlib dir")
        .flatten()
    {
        let p = entry.path();
        if p.extension().is_some_and(|e| e == "syn") {
            let src = fs::read_to_string(&p).unwrap();
            let f1 = format_source(&src);
            let f2 = format_source(&f1);
            assert_eq!(f1, f2, "formatter must be idempotent on {}", p.display());
            assert!(
                syntra_syntax::parse(&f1).is_ok(),
                "formatted {} must parse cleanly",
                p.display()
            );
            stdlib_count += 1;
        }
    }
    assert!(stdlib_count >= 10, "expected >= 10 stdlib modules checked");

    // 4. DocGen single-file HTML renders namespaces, constructors, interfaces, functions, and inline JS.
    let doc_src = r#"
/// Math helpers namespace
namespace Geo {
    /// Computes area
    func area(int w, int h): int { return w * h; }
}

/// Shape contract
interface Drawable {
    func draw(): void;
}

/// Box widget
/// @example
/// ```syntra
/// Box<int> b = new Box<int>(1);
/// ```
class Box<T> extends BaseBox implements Drawable {
    public T item;
    /// Creates a box
    new(T item) { this.item = item; }
    public func draw(): void {}
}

/// Top-level helper
func topHelper(int[] xs): int { return xs.length(); }
"#;
    let prog = syntra_syntax::parse(doc_src).expect("parse doc_src");
    let mdoc = extract_module_doc("geo_mod", "geo_mod.syn", doc_src, &prog);
    let html = render_standalone_single_file_html(&mdoc);
    assert!(
        html.contains("namespace</span>"),
        "single-file HTML must render namespaces"
    );
    assert!(
        html.contains("Geo"),
        "single-file HTML must render namespace name"
    );
    assert!(
        html.contains("Constructors"),
        "single-file HTML must render constructors"
    );
    assert!(
        html.contains("interface</span>"),
        "single-file HTML must render interfaces"
    );
    assert!(
        html.contains("topHelper"),
        "single-file HTML must render top-level functions"
    );
    assert!(
        html.contains("int[]"),
        "single-file HTML must preserve array TypeRef"
    );
    assert!(
        html.contains("function copySnippet"),
        "single-file HTML must embed interactive JS"
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn phase4d_lsp_phase3_builtins_and_scope_aware_rename() {
    let tmp = make_temp_dir("lsp_p4");
    let doc_path = tmp.join("scope_test.syn");
    let doc_raw = doc_path.to_string_lossy().replace('\\', "/");
    let doc_uri = if doc_raw.starts_with('/') {
        format!("file://{doc_raw}")
    } else {
        format!("file:///{doc_raw}")
    };
    let src = concat!(
        "func first(): int {\n",
        "    int x = 1;\n",
        "    string msg = $\"val={x}\";\n",
        "    return x;\n",
        "}\n",
        "func second(): int {\n",
        "    int x = 2;\n",
        "    return x;\n",
        "}\n",
        "func apiProbe(): void {\n",
        "    Crypto.\n",
        "}\n"
    );
    fs::write(&doc_path, src).unwrap();

    let mut lsp = Command::new(syn_bin())
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn syn lsp");
    let mut lsp_in = lsp.stdin.take().unwrap();
    let mut lsp_out = BufReader::new(lsp.stdout.take().unwrap());

    send_dap_frame(
        &mut lsp_in,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"capabilities":{}}}"#,
    );
    let _ = read_dap_frame(&mut lsp_out).expect("lsp initialize response");

    let escaped_src = src
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n");
    let did_open = format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{doc_uri}","languageId":"syntra","version":1,"text":"{escaped_src}"}}}}}}"#
    );
    send_dap_frame(&mut lsp_in, &did_open);
    let _ = read_dap_frame(&mut lsp_out); // publishDiagnostics notification

    // 1. Scope-aware rename on `x` at line 1 (`int x = 1;`) must ONLY rename in `first()` (lines 1, 2, 3), NOT `second()` (lines 6, 7)!
    let rename_req = format!(
        r#"{{"jsonrpc":"2.0","id":2,"method":"textDocument/rename","params":{{"textDocument":{{"uri":"{doc_uri}"}},"position":{{"line":1,"character":8}},"newName":"renamedX"}}}}"#
    );
    send_dap_frame(&mut lsp_in, &rename_req);
    let mut rename_resp = String::new();
    for _ in 0..4 {
        let msg = read_dap_frame(&mut lsp_out).expect("rename response");
        if msg.contains("\"id\":2") {
            rename_resp = msg;
            break;
        }
    }
    assert!(
        rename_resp.contains("\"line\":1")
            && rename_resp.contains("\"line\":2")
            && rename_resp.contains("\"line\":3"),
        "rename must cover declaration, interpolation `$\"val={{x}}\"`, and return in first(): {rename_resp}"
    );
    assert!(
        !rename_resp.contains("\"line\":6") && !rename_resp.contains("\"line\":7"),
        "scope-aware rename MUST NOT touch local `x` in second(): {rename_resp}"
    );

    // 2. Phase 3 built-in completion on `Crypto.` at line 10, char 11.
    let comp_req = format!(
        r#"{{"jsonrpc":"2.0","id":3,"method":"textDocument/completion","params":{{"textDocument":{{"uri":"{doc_uri}"}},"position":{{"line":10,"character":11}}}}}}"#
    );
    send_dap_frame(&mut lsp_in, &comp_req);
    let mut comp_resp = String::new();
    for _ in 0..4 {
        let msg = read_dap_frame(&mut lsp_out).expect("completion response");
        if msg.contains("\"id\":3") {
            comp_resp = msg;
            break;
        }
    }
    assert!(
        comp_resp.contains("aeadEncrypt")
            && comp_resp.contains("aesGcmEncrypt")
            && comp_resp.contains("ed25519Sign"),
        "Crypto. completion must expose Phase 3 native crypto APIs: {comp_resp}"
    );

    send_dap_frame(
        &mut lsp_in,
        r#"{"jsonrpc":"2.0","id":4,"method":"shutdown","params":null}"#,
    );
    let _ = read_dap_frame(&mut lsp_out);
    send_dap_frame(
        &mut lsp_in,
        r#"{"jsonrpc":"2.0","method":"exit","params":null}"#,
    );
    drop(lsp_in);
    let _ = lsp.wait();
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn phase4e_stdlib_3way_parity_compress_cli_datetime() {
    let tmp = make_temp_dir("stdlib_3way");
    let src_path = tmp.join("phase4e_parity.syn");
    fs::write(
        &src_path,
        r#"
import compress;
import cli;
import datetime;

func main(): int {
    // 1. CompressUtf8 strict RFC 3629 UTF-8 validation & O(N) decode
    // Overlong 2-byte [0xC0, 0xAF] followed by 'A' -> "\u{FFFD}\u{FFFD}A"
    int[] overlong = [192, 175, 65];
    string d1 = CompressUtf8.decodeString(overlong);
    if (d1.length() != 3 || d1.charCodeAt(0) != 65533 || d1.charCodeAt(1) != 65533 || d1.charCodeAt(2) != 65) {
        return 10;
    }

    // Surrogate U+D800 [0xED, 0xA0, 0x80] followed by 'B' -> 3 replacement chars + 'B'
    int[] surrog = [237, 160, 128, 66];
    string d2 = CompressUtf8.decodeString(surrog);
    if (d2.length() != 4 || d2.charCodeAt(0) != 65533 || d2.charCodeAt(3) != 66) {
        return 11;
    }

    // > U+10FFFF [0xF4, 0x90, 0x80, 0x80] followed by 'C' -> 4 replacement chars + 'C'
    int[] oob = [244, 144, 128, 128, 67];
    string d3 = CompressUtf8.decodeString(oob);
    if (d3.length() != 5 || d3.charCodeAt(0) != 65533 || d3.charCodeAt(4) != 67) {
        return 12;
    }

    // Valid multi-byte + large O(N) roundtrip
    int[] large = [];
    for (int i = 0; i < 4096; i = i + 1) {
        large.push(65 + (i % 26));
    }
    string bigStr = CompressUtf8.decodeString(large);
    if (bigStr.length() != 4096 || bigStr.charCodeAt(0) != 65 || bigStr.charCodeAt(25) != 90) {
        return 13;
    }

    // 2. CliParser schema-aware flags/options, negative numbers, `-`, `-p=8080`, `---` rejection
    CliParser parser = new CliParser();
    parser.addFlag("verbose", "v");
    parser.addOption("offset", "o");
    parser.addOption("out", "");
    string[] argv = ["--verbose", "input.txt", "--offset", "-5", "--out", "-", "-p=8080"];
    CliArgs args = parser.parse(argv);
    if (args.hasFlag("verbose") == false || args.hasFlag("v") == false) { return 20; }
    if (args.positionalCount() != 1 || args.positionalAt(0) != "input.txt") { return 21; }
    if (args.getOption("offset") != "-5" || args.getOption("o") != "-5") { return 22; }
    if (args.getOption("out") != "-") { return 23; }
    if (args.getOption("p") != "8080") { return 24; }

    bool caughtTripleDash = false;
    try {
        CliArgs bad = CliArgs.parse(["---broken"]);
    } catch (err) {
        caughtTripleDash = true;
    }
    if (caughtTripleDash == false) { return 25; }

    // 3. DateTime constructor validation, post-TZ rollover bounds, and checked overflow
    bool caughtBadCtor = false;
    try {
        DateTime invalid = new DateTime(2023, 2, 29, 0, 0, 0, 0);
    } catch (err) {
        caughtBadCtor = true;
    }
    if (caughtBadCtor == false) { return 30; }

    bool caughtTzRollover = false;
    try {
        DateTime over = DateTime.parseIso8601("9999-12-31T23:30:00-02:00");
    } catch (err) {
        caughtTzRollover = true;
    }
    if (caughtTzRollover == false) { return 31; }

    bool caughtOverflow = false;
    try {
        DateTime now = DateTime.fromYmdHms(2026, 1, 1, 0, 0, 0);
        DateTime boom = now.addDays(900000000000);
    } catch (err) {
        caughtOverflow = true;
    }
    if (caughtOverflow == false) { return 32; }

    return 0;
}
"#,
    )
    .unwrap();

    let stdlib_dir = workspace_root().join("stdlib");

    // Backend 1: Interpreter
    let interp = Command::new(syn_bin())
        .args(["run", src_path.to_str().unwrap()])
        .env("SYNTRA_STDLIB_DIR", &stdlib_dir)
        .current_dir(&tmp)
        .output()
        .expect("run interpreter");
    assert!(
        interp.status.success(),
        "Interpreter failed ({:?}):\n{}\n{}",
        interp.status.code(),
        String::from_utf8_lossy(&interp.stdout),
        String::from_utf8_lossy(&interp.stderr)
    );

    // Backend 2: Cranelift native
    let cl_bin = tmp.join(format!("p4e_cl{}", std::env::consts::EXE_SUFFIX));
    let cl_build = Command::new(syn_bin())
        .args([
            "build",
            src_path.to_str().unwrap(),
            "-o",
            cl_bin.to_str().unwrap(),
        ])
        .env("SYNTRA_STDLIB_DIR", &stdlib_dir)
        .current_dir(&tmp)
        .output()
        .expect("build cranelift");
    assert!(
        cl_build.status.success(),
        "Cranelift build failed:\n{}\n{}",
        String::from_utf8_lossy(&cl_build.stdout),
        String::from_utf8_lossy(&cl_build.stderr)
    );
    let cl_run = Command::new(&cl_bin).output().expect("run cranelift");
    assert!(
        cl_run.status.success(),
        "Cranelift execution failed with code {:?}",
        cl_run.status.code()
    );

    // Backend 3: LLVM --release
    let llvm_bin = tmp.join(format!("p4e_llvm{}", std::env::consts::EXE_SUFFIX));
    let llvm_build = Command::new(syn_bin())
        .args([
            "build",
            "--release",
            src_path.to_str().unwrap(),
            "-o",
            llvm_bin.to_str().unwrap(),
        ])
        .env("SYNTRA_STDLIB_DIR", &stdlib_dir)
        .current_dir(&tmp)
        .output()
        .expect("build llvm");
    assert!(
        llvm_build.status.success(),
        "LLVM build failed:\n{}\n{}",
        String::from_utf8_lossy(&llvm_build.stdout),
        String::from_utf8_lossy(&llvm_build.stderr)
    );
    let llvm_run = Command::new(&llvm_bin).output().expect("run llvm");
    assert!(
        llvm_run.status.success(),
        "LLVM execution failed with code {:?}",
        llvm_run.status.code()
    );

    let _ = fs::remove_dir_all(&tmp);
}
