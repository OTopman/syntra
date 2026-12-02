use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};
use syntra_sandbox::benchmark::BenchmarkMetrics;
use syntra_sandbox::candidate::{Candidate, CandidateGenerator, StrategyKind};
use syntra_sandbox::verifier::VerificationResult;
use syntra_sandbox::{
    ApprovedStrategy, CandidateExperimentResult, ExperimentalCompilationEngine,
    APPROVED_STRATEGY_SCHEMA_VERSION,
};

fn get_syn_binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_syn"))
}

fn unique_temp_dir(prefix: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock must be after Unix epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("{prefix}_{}_{}", std::process::id(), nonce));
    fs::create_dir_all(&dir).expect("temp directory should be created");
    dir
}

fn seed_experiment_evidence(
    src_path: &Path,
    project_dir: &Path,
    source_code: &str,
    run_id: &str,
    failed_strategy: Option<StrategyKind>,
) -> Vec<Candidate> {
    let program = syntra_syntax::parse(source_code).expect("test source should parse");
    let sir_module =
        syntra_sir::lower_and_verify(&program).expect("test source should lower to valid SIR");
    let candidates = CandidateGenerator::generate_candidates(&sir_module);
    let results: Vec<CandidateExperimentResult> = candidates
        .iter()
        .cloned()
        .map(|candidate| {
            let should_fail = failed_strategy == Some(candidate.strategy);
            if should_fail {
                CandidateExperimentResult {
                    candidate,
                    verification: VerificationResult {
                        is_valid: false,
                        sir_invariants_passed: true,
                        differential_equivalence_passed: false,
                        failure_reason: Some("stdout divergence detected".to_string()),
                    },
                    benchmark: None,
                    error: Some("Differential equivalence verification failed".to_string()),
                }
            } else {
                CandidateExperimentResult {
                    candidate,
                    verification: VerificationResult {
                        is_valid: true,
                        sir_invariants_passed: true,
                        differential_equivalence_passed: true,
                        failure_reason: None,
                    },
                    benchmark: Some(BenchmarkMetrics {
                        iterations: 5,
                        mean_time_us: 100.0,
                        min_time_us: 95,
                        p95_time_us: 105,
                        stddev_time_us: 2.0,
                        binary_size_bytes: 4096,
                        compile_time_ms: 15,
                        is_pareto_optimal: true,
                    }),
                    error: None,
                }
            }
        })
        .collect();

    let dataset_path = project_dir
        .join(".syntra")
        .join("datasets")
        .join("training_records.jsonl");
    let key_path = project_dir
        .join(".syntra")
        .join("datasets")
        .join("privacy.key");

    ExperimentalCompilationEngine::persist_training_records(
        &src_path.to_string_lossy(),
        run_id,
        &sir_module,
        results[0].benchmark.as_ref(),
        &results,
        5,
        &dataset_path,
        &key_path,
    )
    .expect("seeding experiment evidence should succeed");

    candidates
}

#[test]
fn test_approval_gate_manifest_and_build_integration() {
    let syn = get_syn_binary();
    assert!(syn.is_file(), "syn binary must exist at {}", syn.display());

    let tmp = unique_temp_dir("syntra_test_approval");
    let syn_src = tmp.join("test_app.syn");
    let source_code = r#"
fn main(): int {
    int a = 10;
    int b = 32;
    return a + b;
}
"#;
    fs::write(&syn_src, source_code).unwrap();

    // 1. Arbitrary or malformed candidate IDs must be rejected before any experiment exists.
    let no_evidence = Command::new(&syn)
        .arg("approve")
        .arg("cand_1_escape_wpa")
        .arg("--dir")
        .arg(&tmp)
        .output()
        .expect("Failed to execute syn approve");
    assert!(
        !no_evidence.status.success(),
        "syn approve must reject candidates with no experiment evidence"
    );

    let injection_attempt = Command::new(&syn)
        .arg("approve")
        .arg("cand_1\", \"status\": \"APPROVED")
        .arg("--dir")
        .arg(&tmp)
        .output()
        .expect("Failed to execute syn approve");
    assert!(
        !injection_attempt.status.success(),
        "syn approve must reject malformed JSON-injection candidate IDs"
    );

    // 2. Seed genuine verified experiment evidence and approve EscapePromoted candidate.
    let candidates = seed_experiment_evidence(&syn_src, &tmp, source_code, "ace_run_cli_1", None);
    let escape_cand = &candidates[1];
    assert_eq!(escape_cand.strategy, StrategyKind::EscapePromoted);

    let approve_output = Command::new(&syn)
        .arg("approve")
        .arg(&escape_cand.id)
        .arg("--dir")
        .arg(&tmp)
        .arg("--source")
        .arg(&syn_src)
        .output()
        .expect("Failed to execute syn approve");

    assert!(
        approve_output.status.success(),
        "syn approve failed: {}",
        String::from_utf8_lossy(&approve_output.stderr)
    );
    let stdout = String::from_utf8_lossy(&approve_output.stdout);
    assert!(stdout.contains(&format!(
        "Successfully approved strategy '{}'",
        escape_cand.id
    )));

    let approval_file = tmp.join(".syntra").join("approved_strategy.json");
    assert!(
        approval_file.is_file(),
        "approved_strategy.json must be created"
    );
    let loaded = ApprovedStrategy::load_from_dir_checked(&tmp)
        .expect("approved_strategy.json must pass strict verification")
        .expect("approved_strategy.json must be present");
    assert_eq!(loaded.schema_version, APPROVED_STRATEGY_SCHEMA_VERSION);
    assert_eq!(loaded.approved_candidate_id, escape_cand.id);
    assert_eq!(loaded.strategy_name, "EscapePromoted");
    assert_eq!(
        loaded.to_strategy_kind().unwrap(),
        StrategyKind::EscapePromoted
    );

    // 3. Build binary and verify that syn build consumes the verified approved strategy.
    let bin_out = tmp.join("test_app_bin");
    let build_output = Command::new(&syn)
        .arg("build")
        .arg(&syn_src)
        .arg("-o")
        .arg(&bin_out)
        .current_dir(&tmp)
        .output()
        .expect("Failed to execute syn build");

    assert!(
        build_output.status.success(),
        "syn build failed: {}",
        String::from_utf8_lossy(&build_output.stderr)
    );
    let build_stdout = String::from_utf8_lossy(&build_output.stdout);
    assert!(
        build_stdout.contains("Approved Strategy: Consuming '.syntra/approved_strategy.json'"),
        "syn build must consume approved_strategy.json: {build_stdout}"
    );
    assert!(
        build_stdout.contains(&format!("Candidate: '{}'", escape_cand.id)),
        "syn build output must display candidate id: {build_stdout}"
    );

    // 4. Verify the generated binary runs successfully.
    let run_output = Command::new(&bin_out)
        .output()
        .expect("Failed to run binary");
    assert_eq!(run_output.status.code(), Some(42));

    // 5. Building a different source file in the same directory must NOT consume test_app's approval.
    let other_src = tmp.join("other_app.syn");
    fs::write(&other_src, "fn main(): int { return 7; }\n").unwrap();
    let other_bin = tmp.join("other_app_bin");
    let other_build = Command::new(&syn)
        .arg("build")
        .arg(&other_src)
        .arg("-o")
        .arg(&other_bin)
        .current_dir(&tmp)
        .output()
        .expect("Failed to build other_app.syn");
    assert!(other_build.status.success());
    let other_stdout = String::from_utf8_lossy(&other_build.stdout);
    assert!(
        !other_stdout.contains("Approved Strategy: Consuming"),
        "approval bound to test_app.syn must not apply to other_app.syn: {other_stdout}"
    );

    // 6. Editing test_app.syn after experiment makes the approval stale; syn build must fail closed.
    fs::write(
        &syn_src,
        "fn main(): int {\n    int a = 11;\n    int b = 32;\n    return a + b;\n}\n",
    )
    .unwrap();
    let stale_build = Command::new(&syn)
        .arg("build")
        .arg(&syn_src)
        .arg("-o")
        .arg(&bin_out)
        .current_dir(&tmp)
        .output()
        .expect("Failed to execute syn build on modified source");
    assert!(
        !stale_build.status.success(),
        "syn build must fail closed when approved strategy SIR digest is stale"
    );
    let stale_stderr = String::from_utf8_lossy(&stale_build.stderr);
    assert!(
        stale_stderr.contains("stale or does not match compiled SIR"),
        "expected stale approval error, got: {stale_stderr}"
    );

    // Restore original source, then tamper with approved_strategy.json; syn build must fail closed.
    fs::write(&syn_src, source_code).unwrap();
    let raw_manifest = fs::read_to_string(&approval_file).unwrap();
    fs::write(
        &approval_file,
        raw_manifest.replace("EscapePromoted", "AggressiveCombined"),
    )
    .unwrap();
    let tampered_build = Command::new(&syn)
        .arg("build")
        .arg(&syn_src)
        .arg("-o")
        .arg(&bin_out)
        .current_dir(&tmp)
        .output()
        .expect("Failed to execute syn build with tampered manifest");
    assert!(
        !tampered_build.status.success(),
        "syn build must fail closed on tampered approved_strategy.json"
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_approval_baseline_candidate_disables_optimization() {
    let syn = get_syn_binary();
    assert!(syn.is_file());

    let tmp = unique_temp_dir("syntra_test_approval_baseline");
    let syn_src = tmp.join("test_baseline.syn");
    let source_code = r#"
fn main(): int {
    return 100;
}
"#;
    fs::write(&syn_src, source_code).unwrap();

    let candidates = seed_experiment_evidence(&syn_src, &tmp, source_code, "ace_run_base_1", None);
    let baseline_cand = &candidates[0];
    assert_eq!(baseline_cand.strategy, StrategyKind::Baseline);

    // Approve verified baseline candidate (0 passes)
    let approve_output = Command::new(&syn)
        .arg("approve")
        .arg(&baseline_cand.id)
        .arg("--dir")
        .arg(&tmp)
        .arg("--source")
        .arg(&syn_src)
        .output()
        .expect("Failed to execute syn approve");
    assert!(
        approve_output.status.success(),
        "baseline approval failed: {}",
        String::from_utf8_lossy(&approve_output.stderr)
    );

    let bin_out = tmp.join("test_baseline_bin");
    let build_output = Command::new(&syn)
        .arg("build")
        .arg(&syn_src)
        .arg("-o")
        .arg(&bin_out)
        .current_dir(&tmp)
        .output()
        .expect("Failed to execute syn build");

    assert!(
        build_output.status.success(),
        "baseline build failed: {}",
        String::from_utf8_lossy(&build_output.stderr)
    );
    let build_stdout = String::from_utf8_lossy(&build_output.stdout);
    assert!(build_stdout.contains("Approved Strategy: Consuming '.syntra/approved_strategy.json'"));
    assert!(build_stdout.contains("Optimization pipeline applied 0 pass(es)"));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_approval_rejects_failed_candidate_and_cross_target_consumption() {
    let syn = get_syn_binary();
    let tmp = unique_temp_dir("syntra_test_approval_negative");
    let syn_src = tmp.join("test_neg.syn");
    let source_code = "fn main(): int { return 55; }\n";
    fs::write(&syn_src, source_code).unwrap();

    // Mark EscapePromoted as failed during verification.
    let candidates = seed_experiment_evidence(
        &syn_src,
        &tmp,
        source_code,
        "ace_run_neg_1",
        Some(StrategyKind::EscapePromoted),
    );

    let failed_approve = Command::new(&syn)
        .arg("approve")
        .arg(&candidates[1].id)
        .arg("--dir")
        .arg(&tmp)
        .arg("--source")
        .arg(&syn_src)
        .output()
        .expect("Failed to execute syn approve on failed candidate");
    assert!(
        !failed_approve.status.success(),
        "syn approve must reject candidates that failed verification"
    );
    assert!(
        !tmp.join(".syntra").join("approved_strategy.json").exists(),
        "failed approval must not create approved_strategy.json"
    );

    // Approve verified Baseline candidate, then verify mismatched target triple fails closed.
    let ok_approve = Command::new(&syn)
        .arg("approve")
        .arg(&candidates[0].id)
        .arg("--dir")
        .arg(&tmp)
        .arg("--source")
        .arg(&syn_src)
        .output()
        .expect("Failed to execute syn approve on baseline");
    assert!(ok_approve.status.success());

    let wrong_target = if cfg!(target_os = "linux") {
        "aarch64-apple-darwin"
    } else {
        "aarch64-unknown-linux-gnu"
    };
    let wrong_target_manifest = Command::new(&syn)
        .arg("manifest")
        .arg(&syn_src)
        .arg("--target")
        .arg(wrong_target)
        .current_dir(&tmp)
        .output()
        .expect("Failed to execute syn manifest");
    assert!(
        !wrong_target_manifest.status.success(),
        "consuming a host-approved strategy for a mismatched target must fail closed"
    );

    let _ = fs::remove_dir_all(&tmp);
}
