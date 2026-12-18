use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};
use syntra_provenance::{BuildIdentity, BUILD_MANIFEST_SCHEMA_VERSION};
use syntra_sandbox::benchmark::BenchmarkMetrics;
use syntra_sandbox::candidate::CandidateGenerator;
use syntra_sandbox::verifier::VerificationResult;
use syntra_sandbox::{CandidateExperimentResult, ExperimentalCompilationEngine};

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

#[test]
fn test_manifest_reflects_targets_imports_policy_and_matches_build_identity() {
    let syn = get_syn_binary();
    let tmp = unique_temp_dir("syntra_test_manifest_prov");

    let pkg_manifest = tmp.join("Package.syn");
    fs::write(
        &pkg_manifest,
        r#"package Config {
    name = "prov_demo"
    version = "0.1.0"
    edition = "2026"
    dependencies = []
}
"#,
    )
    .unwrap();

    // Generate Package.lock so dependency_lock_digest is also bound into BuildIdentity.
    let lock_out = Command::new(&syn)
        .arg("lock")
        .current_dir(&tmp)
        .output()
        .expect("Failed to run syn lock");
    assert!(
        lock_out.status.success(),
        "syn lock failed: {}",
        String::from_utf8_lossy(&lock_out.stderr)
    );

    let helper_src = tmp.join("helper.syn");
    fs::write(
        &helper_src,
        r#"
fn helper_val(): int {
    return 10 + 11;
}
"#,
    )
    .unwrap();

    let main_src = tmp.join("main.syn");
    fs::write(
        &main_src,
        r#"
import "helper.syn";

fn main(): int {
    return helper_val() + 21;
}
"#,
    )
    .unwrap();

    // 1. Default host target JSON manifest
    let default_out = Command::new(&syn)
        .args(["manifest", "main.syn", "--json"])
        .current_dir(&tmp)
        .output()
        .expect("Failed to run syn manifest --json");
    assert!(
        default_out.status.success(),
        "syn manifest failed: {}",
        String::from_utf8_lossy(&default_out.stderr)
    );
    let default_json = String::from_utf8_lossy(&default_out.stdout);
    let default_id = BuildIdentity::from_manifest_json(default_json.trim())
        .expect("manifest JSON must parse and verify cryptographically");

    assert_eq!(default_id.schema_version, BUILD_MANIFEST_SCHEMA_VERSION);
    assert_eq!(default_id.source_digest.len(), 64);
    assert_eq!(default_id.sir_digest.len(), 64);
    assert_eq!(default_id.composite_manifest_id.len(), 64);
    assert_eq!(default_id.build_mode, "standard");
    assert_eq!(
        default_id.applied_strategies,
        vec!["ConstantFolding", "DeadCodeElimination", "EscapePromotion"]
    );
    assert!(
        default_id.source_files.iter().any(|f| f == "main.syn")
            && default_id.source_files.iter().any(|f| f == "helper.syn"),
        "manifest must bind both entry and imported source files: {:?}",
        default_id.source_files
    );
    assert!(
        default_id.policy_digest.is_some(),
        "manifest must bind Package.syn policy digest"
    );
    assert!(
        default_id.dependency_lock_digest.is_some(),
        "manifest must bind Package.lock dependency lock digest"
    );

    // 2. Explicit targets produce accurate target triples and distinct manifest IDs.
    let linux_out = Command::new(&syn)
        .args([
            "manifest",
            "main.syn",
            "--target",
            "x86_64-unknown-linux-gnu",
            "--json",
        ])
        .current_dir(&tmp)
        .output()
        .expect("Failed to run syn manifest for linux target");
    assert!(linux_out.status.success());
    let linux_id =
        BuildIdentity::from_manifest_json(String::from_utf8_lossy(&linux_out.stdout).trim())
            .expect("linux manifest must verify");
    assert_eq!(linux_id.target_triple, "x86_64-unknown-linux-gnu");

    let arm_mac_out = Command::new(&syn)
        .args([
            "manifest",
            "main.syn",
            "--target",
            "aarch64-apple-darwin",
            "--json",
        ])
        .current_dir(&tmp)
        .output()
        .expect("Failed to run syn manifest for aarch64 macOS target");
    assert!(arm_mac_out.status.success());
    let arm_mac_id =
        BuildIdentity::from_manifest_json(String::from_utf8_lossy(&arm_mac_out.stdout).trim())
            .expect("aarch64 manifest must verify");
    assert_eq!(arm_mac_id.target_triple, "aarch64-apple-darwin");
    assert_ne!(
        linux_id.composite_manifest_id,
        arm_mac_id.composite_manifest_id
    );

    // 3. `syn build` must emit the exact same Build Identity Manifest ID as `syn manifest`.
    let out_bin = tmp.join("prov_demo_bin");
    let build_out = Command::new(&syn)
        .args(["build", "main.syn", "-o"])
        .arg(&out_bin)
        .current_dir(&tmp)
        .output()
        .expect("Failed to run syn build");
    assert!(
        build_out.status.success(),
        "syn build failed: {}",
        String::from_utf8_lossy(&build_out.stderr)
    );
    let build_stdout = String::from_utf8_lossy(&build_out.stdout);
    assert!(
        build_stdout.contains(&format!(
            "Build Identity Manifest: {}",
            default_id.composite_manifest_id
        )),
        "syn build manifest ID must match syn manifest:\n{build_stdout}"
    );

    // 4. Mutating only the imported module must change source_digest, sir_digest, and composite ID.
    fs::write(
        &helper_src,
        r#"
fn helper_val(): int {
    return 10 + 12;
}
"#,
    )
    .unwrap();
    let import_changed_out = Command::new(&syn)
        .args(["manifest", "main.syn", "--json"])
        .current_dir(&tmp)
        .output()
        .expect("Failed to run syn manifest after import mutation");
    assert!(import_changed_out.status.success());
    let import_changed_id = BuildIdentity::from_manifest_json(
        String::from_utf8_lossy(&import_changed_out.stdout).trim(),
    )
    .expect("updated manifest must verify");
    assert_ne!(default_id.source_digest, import_changed_id.source_digest);
    assert_ne!(default_id.sir_digest, import_changed_id.sir_digest);
    assert_ne!(
        default_id.composite_manifest_id,
        import_changed_id.composite_manifest_id
    );

    // 5. Mutating Package.syn must change policy_digest and composite_manifest_id.
    fs::write(
        &pkg_manifest,
        r#"package Config {
    name = "prov_demo"
    version = "0.1.1"
    edition = "2026"
    dependencies = []
}
"#,
    )
    .unwrap();
    let relock_out = Command::new(&syn)
        .arg("lock")
        .current_dir(&tmp)
        .output()
        .expect("Failed to re-run syn lock after version bump");
    assert!(relock_out.status.success());
    let policy_changed_out = Command::new(&syn)
        .args(["manifest", "main.syn", "--json"])
        .current_dir(&tmp)
        .output()
        .expect("Failed to run syn manifest after Package.syn edit");
    assert!(policy_changed_out.status.success());
    let policy_changed_id = BuildIdentity::from_manifest_json(
        String::from_utf8_lossy(&policy_changed_out.stdout).trim(),
    )
    .expect("policy-updated manifest must verify");
    assert_ne!(
        import_changed_id.policy_digest,
        policy_changed_id.policy_digest
    );
    assert_ne!(
        import_changed_id.composite_manifest_id,
        policy_changed_id.composite_manifest_id
    );

    // 6. Approved Baseline strategy updates build_mode, approval_digest, and executed passes (empty).
    let mut loader = syntra_frontend::ModuleLoader::new();
    let program = loader.load_program(&main_src).expect("load main.syn");
    let baseline_sir = syntra_sir::lower_and_verify(&program).expect("lower SIR");
    let candidates = CandidateGenerator::generate_candidates(&baseline_sir);
    let results: Vec<CandidateExperimentResult> = candidates
        .iter()
        .cloned()
        .map(|candidate| CandidateExperimentResult {
            candidate,
            verification: VerificationResult {
                is_valid: true,
                sir_invariants_passed: true,
                differential_equivalence_passed: true,
                failure_reason: None,
            },
            benchmark: Some(BenchmarkMetrics {
                iterations: 3,
                mean_time_us: 80.0,
                min_time_us: 78,
                p95_time_us: 82,
                stddev_time_us: 1.0,
                binary_size_bytes: 4096,
                compile_time_ms: 10,
                is_pareto_optimal: true,
            }),
            error: None,
        })
        .collect();
    ExperimentalCompilationEngine::persist_training_records(
        &main_src.to_string_lossy(),
        "ace_run_manifest_1",
        &baseline_sir,
        results[0].benchmark.as_ref(),
        &results,
        3,
        &tmp.join(".syntra/datasets/training_records.jsonl"),
        &tmp.join(".syntra/datasets/privacy.key"),
    )
    .expect("persist evidence");
    ExperimentalCompilationEngine::approve_candidate_for_source(
        &candidates[0].id,
        &tmp,
        Some(&main_src),
    )
    .expect("approve baseline candidate");

    let approved_manifest_out = Command::new(&syn)
        .args(["manifest", "main.syn", "--json"])
        .current_dir(&tmp)
        .output()
        .expect("Failed to run syn manifest under approved baseline");
    assert!(approved_manifest_out.status.success());
    let approved_id = BuildIdentity::from_manifest_json(
        String::from_utf8_lossy(&approved_manifest_out.stdout).trim(),
    )
    .expect("approved manifest must verify");
    assert_eq!(approved_id.build_mode, "approved-strategy");
    assert!(approved_id.applied_strategies.is_empty());
    assert!(approved_id.approval_digest.is_some());
    assert_ne!(
        policy_changed_id.composite_manifest_id,
        approved_id.composite_manifest_id
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_opt001_syn_tune_and_pgo_native_differential_parity() {
    let syn = get_syn_binary();
    let tmp = unique_temp_dir("syntra_opt001_pgo_diff");
    let src_path = tmp.join("pgo_asym.syn");
    let base_bin = tmp.join("base_bin");
    let pgo_bin = tmp.join("pgo_bin");

    fs::write(
        &src_path,
        r#"
func asym_sub(int a, int b): int {
    return b - a;
}

func compute_step(int x, int y): int {
    int delta = asym_sub(x, y);
    return (delta * 3) - x;
}

func main(): int {
    int acc = 0;
    int i = 0;
    while (i < 12) {
        acc = acc + compute_step(i, i + 7);
        i = i + 1;
    }
    println("pgo=" + acc);
    return (acc % 100) + 1;
}
"#,
    )
    .unwrap();

    let interp = Command::new(&syn)
        .args(["run", "pgo_asym.syn"])
        .current_dir(&tmp)
        .output()
        .expect("run interpreter baseline");
    assert!(
        interp.status.success(),
        "interpreter run failed:\n{}",
        String::from_utf8_lossy(&interp.stderr)
    );

    let base_build = Command::new(&syn)
        .args(["build", "pgo_asym.syn", "-o"])
        .arg(&base_bin)
        .current_dir(&tmp)
        .output()
        .expect("build unoptimized native");
    assert!(
        base_build.status.success(),
        "base build failed:\n{}",
        String::from_utf8_lossy(&base_build.stderr)
    );

    let prof = Command::new(&syn)
        .args(["profile", "pgo_asym.syn", "--lock"])
        .current_dir(&tmp)
        .output()
        .expect("run syn profile --lock");
    assert!(
        prof.status.success(),
        "syn profile --lock failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&prof.stdout),
        String::from_utf8_lossy(&prof.stderr)
    );
    assert!(
        tmp.join("profile.synlock").is_file(),
        "syn profile --lock must produce profile.synlock"
    );

    let pgo_build = Command::new(&syn)
        .args([
            "build",
            "pgo_asym.syn",
            "--pgo",
            "--profile",
            "profile.synlock",
            "-o",
        ])
        .arg(&pgo_bin)
        .current_dir(&tmp)
        .output()
        .expect("build PGO native binary");
    assert!(
        pgo_build.status.success(),
        "PGO build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&pgo_build.stdout),
        String::from_utf8_lossy(&pgo_build.stderr)
    );

    let manifest_out = Command::new(&syn)
        .args([
            "manifest",
            "pgo_asym.syn",
            "--pgo",
            "--profile",
            "profile.synlock",
            "--json",
        ])
        .current_dir(&tmp)
        .output()
        .expect("manifest with pgo");
    assert!(manifest_out.status.success());
    let manifest_json = String::from_utf8_lossy(&manifest_out.stdout);
    let manifest = BuildIdentity::from_manifest_json(manifest_json.trim())
        .expect("PGO manifest must deserialize and verify");
    assert_eq!(manifest.build_mode, "pgo");
    assert!(
        manifest
            .applied_strategies
            .iter()
            .any(|p| p == "ProfileGuidedOptimization"),
        "expected ProfileGuidedOptimization in applied strategies: {:?}",
        manifest.applied_strategies
    );

    let base_exec = Command::new(&base_bin)
        .current_dir(&tmp)
        .output()
        .expect("run base native");
    let pgo_exec = Command::new(&pgo_bin)
        .current_dir(&tmp)
        .output()
        .expect("run pgo native");

    assert_eq!(base_exec.status.code(), pgo_exec.status.code());
    assert_ne!(pgo_exec.status.code(), Some(0));
    assert_eq!(base_exec.stdout, pgo_exec.stdout);
    let expected_stdout = String::from_utf8_lossy(&base_exec.stdout);
    assert_eq!(expected_stdout, "pgo=186\n");
    let expected_code = pgo_exec.status.code().unwrap();
    let interp_stdout = String::from_utf8_lossy(&interp.stdout);
    assert!(interp_stdout.starts_with("pgo=186\n"));
    assert!(interp_stdout.ends_with(&format!("[Program exited with code: {expected_code}]\n")));

    // Direct OPT-001 differential check through Cranelift native compilation & execution:
    // verify an actual PGO-inlined asymmetrical leaf call (`b - a`) produces identical native
    // behavior to the unoptimized call target.
    {
        use std::collections::{HashMap, HashSet};
        use syntra_backend_cranelift::{compile_module_to_object, link_executable};
        use syntra_diagnostics::Span;
        use syntra_frontend::Type;
        use syntra_opt::pgo::PgoOptimizationPass;
        use syntra_sir::ir::{
            BasicBlock, BlockId, Instruction, Op, SirFunction, SirModule, SirParam, Terminator,
            ValueId,
        };
        use syntra_sir::verifier::SirVerifier;
        use syntra_syntax::ast::BinaryOp;

        let span = Span::new(0, 1);
        let callee = SirFunction {
            name: "subtract_reversed".to_string(),
            params: vec![
                SirParam {
                    id: ValueId(0),
                    name: "a".to_string(),
                    ty: Type::Int,
                },
                SirParam {
                    id: ValueId(1),
                    name: "b".to_string(),
                    ty: Type::Int,
                },
            ],
            return_type: Type::Int,
            blocks: vec![BasicBlock {
                id: BlockId(0),
                params: Vec::new(),
                instructions: vec![Instruction {
                    result: ValueId(2),
                    ty: Type::Int,
                    op: Op::Binary {
                        op: BinaryOp::Sub,
                        left: ValueId(1),
                        right: ValueId(0),
                    },
                    span,
                }],
                terminator: Terminator::Return(Some(ValueId(2)), span),
            }],
            entry_block: BlockId(0),
        };
        let main_fn = SirFunction {
            name: "main".to_string(),
            params: Vec::new(),
            return_type: Type::Int,
            blocks: vec![BasicBlock {
                id: BlockId(0),
                params: Vec::new(),
                instructions: vec![
                    Instruction {
                        result: ValueId(10),
                        ty: Type::Int,
                        op: Op::ConstInt(17),
                        span,
                    },
                    Instruction {
                        result: ValueId(11),
                        ty: Type::Int,
                        op: Op::ConstInt(59),
                        span,
                    },
                    Instruction {
                        result: ValueId(12),
                        ty: Type::Int,
                        op: Op::Call {
                            func_name: "subtract_reversed".to_string(),
                            args: vec![ValueId(10), ValueId(11)],
                        },
                        span,
                    },
                ],
                terminator: Terminator::Return(Some(ValueId(12)), span),
            }],
            entry_block: BlockId(0),
        };
        let unopt_module = SirModule {
            name: "opt001_diff".to_string(),
            functions: vec![callee, main_fn],
            class_sizes: HashMap::new(),
            extern_funcs: Vec::new(),
            ..Default::default()
        };
        let mut pgo_module = unopt_module.clone();

        let mut hot = HashSet::new();
        hot.insert("main".to_string());
        let mut counts = HashMap::new();
        counts.insert("main".to_string(), 100);
        counts.insert("subtract_reversed".to_string(), 100);
        let inlined = PgoOptimizationPass::new(hot, counts).run_on_module(&mut pgo_module);
        assert_eq!(
            inlined, 1,
            "PGO pass must inline subtract_reversed into main"
        );
        for func in &pgo_module.functions {
            SirVerifier::new(func)
                .with_module(&pgo_module)
                .verify()
                .expect("PGO-inlined SIR must pass verifier");
        }

        let unopt_obj = tmp.join("opt001_unopt.o");
        let unopt_bin = tmp.join("opt001_unopt_bin");
        let inlined_obj = tmp.join("opt001_inlined.o");
        let inlined_bin = tmp.join("opt001_inlined_bin");
        compile_module_to_object(&unopt_module, &unopt_obj).expect("compile unopt");
        link_executable(&unopt_obj, &unopt_bin).expect("link unopt");
        compile_module_to_object(&pgo_module, &inlined_obj).expect("compile pgo");
        link_executable(&inlined_obj, &inlined_bin).expect("link pgo");

        let unopt_status = Command::new(&unopt_bin).status().expect("run unopt").code();
        let inlined_status = Command::new(&inlined_bin).status().expect("run pgo").code();
        assert_eq!(unopt_status, Some(42));
        assert_eq!(inlined_status, Some(42));
    }

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_cli_manifest_ed25519_sign_and_verify() {
    let tmp = unique_temp_dir("syntra_manifest_ed25519");
    let syn = std::path::PathBuf::from(env!("CARGO_BIN_EXE_syn"));
    let src_path = tmp.join("signed_app.syn");
    let key_path = tmp.join("signing.seed");
    let manifest_path = tmp.join("manifest.json");
    fs::write(&src_path, "func main(): int { return 7; }\n").unwrap();
    let seed_hex = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60";
    let expected_pk = "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a";
    fs::write(&key_path, seed_hex).unwrap();

    let sign_out = Command::new(&syn)
        .args(["manifest", "signed_app.syn", "--json", "--sign-key"])
        .arg(&key_path)
        .current_dir(&tmp)
        .output()
        .expect("run syn manifest sign");
    assert!(
        sign_out.status.success(),
        "signed manifest failed: {}",
        String::from_utf8_lossy(&sign_out.stderr)
    );
    let manifest_json = String::from_utf8_lossy(&sign_out.stdout).into_owned();
    fs::write(&manifest_path, manifest_json.trim()).unwrap();

    let verify_ok = Command::new(&syn)
        .args(["manifest", "--verify-manifest"])
        .arg(&manifest_path)
        .args(["--expected-signer", expected_pk, "--require-signature"])
        .current_dir(&tmp)
        .output()
        .expect("run syn manifest verify");
    assert!(
        verify_ok.status.success(),
        "expected valid signature verification: {}",
        String::from_utf8_lossy(&verify_ok.stderr)
    );

    let verify_wrong_signer = Command::new(&syn)
        .args(["manifest", "--verify-manifest"])
        .arg(&manifest_path)
        .args([
            "--expected-signer",
            "0000000000000000000000000000000000000000000000000000000000000000",
            "--require-signature",
        ])
        .current_dir(&tmp)
        .output()
        .expect("run syn manifest verify wrong signer");
    assert!(!verify_wrong_signer.status.success());

    let tampered_path = tmp.join("tampered_manifest.json");
    fs::write(
        &tampered_path,
        manifest_json.replace("\"build_mode\":\"standard\"", "\"build_mode\":\"pgo\""),
    )
    .unwrap();
    let verify_tampered = Command::new(&syn)
        .args(["manifest", "--verify-manifest"])
        .arg(&tampered_path)
        .args(["--require-signature"])
        .current_dir(&tmp)
        .output()
        .expect("run syn manifest verify tampered");
    assert!(!verify_tampered.status.success());

    let _ = fs::remove_dir_all(&tmp);
}
