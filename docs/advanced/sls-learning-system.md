# Syntra Learning System (SLS)

The Syntra Learning System (SLS) is an empirical machine learning subsystem embedded into the toolchain (`crates/intelligence/`) that trains predictive models on execution telemetry to guide compiler optimizations.

---

## 🧠 Model Families

SLS maintains 5 specialized model families:

| Model Family | Target Prediction | Optimization Impact |
| :--- | :--- | :--- |
| `Memory` | Peak memory usage and allocation volume | Lifetime-dependent recommendations are disabled until ownership checks exist |
| `Execution` | Runtime speedup ($\Delta$) of optimization candidates | Optimization pass ordering and inlining |
| `HardwareCost` | Cache misses and branch mispredictions | Loop unrolling and data alignment |
| `Ranking` | Comparative preference between multiple candidates | Selection along Pareto frontiers |
| `ResourcePrediction` | CPU core saturation and thread contention | Concurrency thread pool sizing |

---

## 📐 Supervised Ensemble Architecture (`crates/intelligence/src/model.rs`)

SLS uses a pure-Rust, deterministic supervised ensemble model:
* **Calibrated Confidence Intervals:** Computes both point predictions and empirical continuous confidence intervals.
* **Feature Encodings:** Encodes loop nesting depth, call count, branch complexity, and instruction density.
* **Zero External Dependencies:** Runs natively in Rust with zero Python, C++, or GPU dependencies.

---

## 🎯 Production Promotion Gate (`crates/intelligence/src/evaluation.rs`)

Before any newly trained model version can be promoted to active production use, it must satisfy empirical held-out evaluation (`ModelEvaluator::evaluate_for_promotion`):

```rust
pub struct ModelEvaluationReport {
    pub test_samples_count: usize,
    pub rmse_speedup_pct: f64,
    pub mae_speedup_pct: f64,
    pub expected_calibration_error: f64,
    pub spearman_rank_correlation: f64,
    pub baseline_rmse_speedup_pct: f64,
    pub relative_improvement_pct: f64,
    pub passed_gate: bool,
}
```

Promotion requirements:
1. **Non-Empty Held-Out Partition:** At least one valid held-out test sample from a disjoint `workload_id`.
2. **No RMSE Regression:** Candidate RMSE must not exceed $1.05 \times$ the deterministic baseline RMSE (`rmse <= baseline_rmse * 1.05`).
3. **Rank Correlation & Calibration:** Spearman rank correlation $\rho \ge 0.0$ and Expected Calibration Error $\le 0.55$.

---

## 🔒 Dataset Governance & Privacy (`crates/intelligence/src/governance.rs`)

SLS enforces explicit data validation and local audit controls:
* **Leakage-Free Splitting:** Training and test datasets are partitioned strictly by workload identifier (`workload_id`) rather than random rows, preventing data leakage.
* **Poison Data Quarantine:** Invalid or anomalous telemetry (schema mismatches, missing metadata, non-positive latencies, NaN/Inf metrics, extreme anomalies, or contradictory verifier states) is quarantined in `.syntra/datasets/quarantine.jsonl` with structured reason codes (`QuarantineReason`).
* **Privacy-Safe Pseudonymization:** Source file paths and workload identifiers emitted by `ExperimentalCompilationEngine` / `privacy_safe_identifier` are pseudonymized using keyed 256-bit HMAC-SHA256 with a local key (`.syntra/datasets/privacy.key`, created with `0o600` permissions on Unix and rotatable via `rotate_privacy_key`). Explicit `TrainingRecord` callers must invoke the helper before persisting records.
* **Governance Audit Log:** Dataset ingestion, quarantine events, promotions, rollbacks, and revocations are appended as SHA-256 hash-chained JSONL entries to `.syntra/models/audit.log` and verified on load (`GovernanceAuditLog::load_from_file`); host filesystem permissions govern OS-level file immutability.

---

## 🔄 Model Rollback & Revocation (`crates/intelligence/src/registry.rs`)

Model versions, full ensemble parameters (stumps and base speedup), and a canonical SHA-256 integrity hash are atomically persisted in `.syntra/models/registry.json`:
* `syn learn rollback <version>`: Atomically reverts active production tier to a prior approved version, failing closed if audit logging or atomic replacement fails.
* `syn learn revoke <version>`: Marks a degraded model as permanently revoked and reverts to an approved fallback, failing closed if audit logging or atomic replacement fails.
