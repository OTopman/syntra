use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};
use syntra_intelligence::{
    FailureReason, GovernanceAuditLog, OptimizationDataset, ProgramFeatures, TrainingRecord,
    VersionedModelRegistry,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock must be after the Unix epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!("{prefix}_{}_{}", std::process::id(), nonce));
        fs::create_dir_all(&path).expect("create unique test directory");
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let models_dir = self.0.join(".syntra").join("models");
            let _ = fs::set_permissions(&models_dir, fs::Permissions::from_mode(0o755));
        }
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn syn_bin() -> &'static str {
    env!("CARGO_BIN_EXE_syn")
}

fn seed_dataset(path: &std::path::Path) {
    let mut ds = OptimizationDataset::new();
    for idx in 0..8 {
        let is_even = idx % 2 == 0;
        ds.append(TrainingRecord {
            feature_schema_version: "1.0.0".to_string(),
            experiment_id: format!("exp_{idx}"),
            candidate_digest: format!("cd_{idx}"),
            program_digest: format!("prog_{idx}"),
            workload_id: format!("workload_{idx}"),
            features: ProgramFeatures {
                total_functions: 2,
                total_instructions: if is_even { 30 } else { 60 },
                total_allocations: 0,
                loop_count: 0,
                call_count: 2,
            },
            target_os: std::env::consts::OS.to_string(),
            target_arch: std::env::consts::ARCH.to_string(),
            candidate_id: format!("cand_{idx}"),
            strategy_name: if is_even {
                "EscapePromoted"
            } else {
                "ConstantFolded"
            }
            .to_string(),
            correctness_passed: true,
            compile_time_ms: 25,
            mean_latency_us: 40.0,
            speedup_factor: if is_even { 1.08 } else { 1.09 },
            binary_size_bytes: 4096,
            sample_count: 5,
            measurement_uncertainty: 0.01,
            is_pareto_optimal: true,
            failure_reason: None,
        });
    }
    // Include one poisoned record to verify quarantine handling end-to-end.
    ds.append(TrainingRecord {
        feature_schema_version: "1.0.0".to_string(),
        experiment_id: "exp_poison".to_string(),
        candidate_digest: "cd_poison".to_string(),
        program_digest: "prog_poison".to_string(),
        workload_id: "workload_poison".to_string(),
        features: ProgramFeatures {
            total_functions: 1,
            total_instructions: 10,
            total_allocations: 0,
            loop_count: 0,
            call_count: 0,
        },
        target_os: std::env::consts::OS.to_string(),
        target_arch: std::env::consts::ARCH.to_string(),
        candidate_id: "cand_poison".to_string(),
        strategy_name: "EscapePromoted".to_string(),
        correctness_passed: false,
        compile_time_ms: 10,
        mean_latency_us: 40.0,
        speedup_factor: 999.0,
        binary_size_bytes: 1000,
        sample_count: 5,
        measurement_uncertainty: 0.01,
        is_pareto_optimal: false,
        failure_reason: Some(FailureReason::PoorPerformance),
    });

    let mut content = String::new();
    for rec in &ds.records {
        content.push_str(&rec.to_json_line());
        content.push('\n');
    }
    fs::create_dir_all(path.parent().expect("dataset parent")).expect("create dataset dir");
    fs::write(path, content).expect("write seeded dataset");
}

#[test]
fn learn_registry_persists_weights_verifies_audit_and_fails_closed_on_save_error() {
    let dir = TempDir::new("syntra_learn_cli");
    let dataset_path = dir
        .0
        .join(".syntra")
        .join("datasets")
        .join("training_records.jsonl");
    seed_dataset(&dataset_path);

    // 1. Train & promote empirical candidate.
    let train_out = Command::new(syn_bin())
        .args(["learn", "train"])
        .current_dir(&dir.0)
        .output()
        .expect("run syn learn train");
    assert!(
        train_out.status.success(),
        "syn learn train failed: {}",
        String::from_utf8_lossy(&train_out.stderr)
    );

    let reg_path = dir.0.join(".syntra").join("models").join("registry.json");
    let audit_path = dir.0.join(".syntra").join("models").join("audit.log");
    let loaded_reg =
        VersionedModelRegistry::load_registry_manifest(&reg_path).expect("valid registry manifest");
    let trained_version = loaded_reg.active_version().to_string();
    assert_ne!(trained_version, "1.0.0");
    GovernanceAuditLog::load_from_file(&audit_path).expect("valid hash-chained audit log");

    // 2. Rollback to 1.0.0 succeeds cleanly.
    let rollback_base = Command::new(syn_bin())
        .args(["learn", "rollback", "1.0.0"])
        .current_dir(&dir.0)
        .output()
        .expect("run syn learn rollback 1.0.0");
    assert!(
        rollback_base.status.success(),
        "rollback to 1.0.0 failed: {}",
        String::from_utf8_lossy(&rollback_base.stderr)
    );

    // 3. Persistence fault injection: read-only directory must fail nonzero and preserve prior manifest.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let models_dir = dir.0.join(".syntra").join("models");
        let manifest_before = fs::read_to_string(&reg_path).expect("read prior manifest");
        fs::set_permissions(&models_dir, fs::Permissions::from_mode(0o555))
            .expect("chmod 0o555 on models dir");

        let failed_rollback = Command::new(syn_bin())
            .args(["learn", "rollback", &trained_version])
            .current_dir(&dir.0)
            .output()
            .expect("run failing rollback");
        let failed_revoke = Command::new(syn_bin())
            .args([
                "learn",
                "revoke",
                &trained_version,
                "--reason",
                "fault test",
            ])
            .current_dir(&dir.0)
            .output()
            .expect("run failing revoke");

        fs::set_permissions(&models_dir, fs::Permissions::from_mode(0o755))
            .expect("restore 0o755 on models dir");

        assert!(
            !failed_rollback.status.success(),
            "rollback must exit nonzero when persistence fails"
        );
        assert!(
            !failed_revoke.status.success(),
            "revoke must exit nonzero when persistence fails"
        );
        let manifest_after = fs::read_to_string(&reg_path).expect("read preserved manifest");
        assert_eq!(
            manifest_after, manifest_before,
            "prior valid registry manifest must remain untouched on write failure"
        );
    }

    // 4. Writable directory: revoke succeeds and audit verifies.
    let revoke_ok = Command::new(syn_bin())
        .args([
            "learn",
            "revoke",
            &trained_version,
            "--reason",
            "superseded",
        ])
        .current_dir(&dir.0)
        .output()
        .expect("run syn learn revoke");
    assert!(
        revoke_ok.status.success(),
        "revoke failed: {}",
        String::from_utf8_lossy(&revoke_ok.stderr)
    );

    let audit_ok = Command::new(syn_bin())
        .args(["learn", "audit"])
        .current_dir(&dir.0)
        .output()
        .expect("run syn learn audit");
    assert!(
        audit_ok.status.success(),
        "syn learn audit failed: {}",
        String::from_utf8_lossy(&audit_ok.stderr)
    );

    // 5. Tampered registry manifest and audit log must fail closed.
    let valid_manifest = fs::read_to_string(&reg_path).expect("read manifest");
    fs::write(
        &reg_path,
        valid_manifest.replacen("\"1.0.0\"", "\"9.9.9\"", 1),
    )
    .expect("write tampered manifest");
    let list_tampered = Command::new(syn_bin())
        .args(["learn", "list"])
        .current_dir(&dir.0)
        .output()
        .expect("run syn learn list on tampered registry");
    assert!(
        !list_tampered.status.success(),
        "tampered registry manifest must fail closed"
    );

    let valid_audit = fs::read_to_string(&audit_path).expect("read audit log");
    fs::write(&audit_path, valid_audit.replacen("superseded", "forged", 1))
        .expect("write tampered audit log");
    let audit_tampered = Command::new(syn_bin())
        .args(["learn", "audit"])
        .current_dir(&dir.0)
        .output()
        .expect("run syn learn audit on tampered log");
    assert!(
        !audit_tampered.status.success(),
        "tampered audit log must fail closed"
    );
}
