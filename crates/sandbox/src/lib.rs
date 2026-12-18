pub mod benchmark;
pub mod candidate;
pub mod capabilities;
pub mod config;
pub mod error;
pub mod platform;
pub mod runner;
pub mod security_checks;
pub mod supervisor;
pub mod traits;
pub mod verifier;

use benchmark::{BenchmarkEvaluator, BenchmarkMetrics};
use candidate::{Candidate, CandidateGenerator};
use runner::SandboxRunner;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;
use syntra_sir::ir::SirModule;
use verifier::{EquivalenceVerifier, VerificationResult};

#[derive(Debug, Clone)]
pub struct CandidateExperimentResult {
    pub candidate: Candidate,
    pub verification: VerificationResult,
    pub benchmark: Option<BenchmarkMetrics>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ExperimentReport {
    pub run_id: String,
    pub source_file: String,
    pub baseline_id: String,
    pub baseline_metrics: Option<BenchmarkMetrics>,
    pub results: Vec<CandidateExperimentResult>,
}

impl ExperimentReport {
    pub fn format_report(&self) -> String {
        let mut out = String::new();
        out.push_str("=========================================================================================\n");
        out.push_str("              Syntra Autonomous Experimental Compilation Engine (SECE)                   \n");
        out.push_str("                        Whole-Program Multi-Objective Evaluation                         \n");
        out.push_str("=========================================================================================\n");
        out.push_str(&format!("• Run ID:           {}\n", self.run_id));
        out.push_str(&format!("• Source File:      {}\n", self.source_file));
        out.push_str(&format!("• Baseline Strategy:{}\n", self.baseline_id));
        out.push_str(&format!("• Candidates Tested:{}\n", self.results.len()));
        out.push_str("-----------------------------------------------------------------------------------------\n");
        out.push_str(
            format!(
                "{:<16} {:<18} {:<10} {:<14} {:<12} {:<10} {:<14}\n",
                "Candidate ID",
                "Strategy",
                "Status",
                "Mean Latency",
                "Speedup",
                "Size",
                "Pareto Optimal"
            )
            .as_str(),
        );
        out.push_str("-----------------------------------------------------------------------------------------\n");

        let baseline_mean = self
            .baseline_metrics
            .as_ref()
            .map(|m| m.mean_time_us)
            .unwrap_or(1.0);

        for res in &self.results {
            let status_str = if res.verification.is_valid {
                "VERIFIED"
            } else {
                "REJECTED"
            };

            let (latency_str, speedup_str, size_str, pareto_str) = match &res.benchmark {
                Some(bench) => {
                    let speedup = if bench.mean_time_us > 0.0 {
                        baseline_mean / bench.mean_time_us
                    } else {
                        1.0
                    };
                    let lat = format!("{:.1} µs", bench.mean_time_us);
                    let spd = format!("{speedup:.2}x");
                    let sz = format!("{:.1} KB", bench.binary_size_bytes as f64 / 1024.0);
                    let par = if bench.is_pareto_optimal {
                        "★ OPTIMAL"
                    } else {
                        "  -"
                    };
                    (lat, spd, sz, par.to_string())
                }
                None => (
                    "N/A".to_string(),
                    "N/A".to_string(),
                    "N/A".to_string(),
                    "  -".to_string(),
                ),
            };

            out.push_str(&format!(
                "{:<16} {:<18} {:<10} {:<14} {:<12} {:<10} {:<14}\n",
                res.candidate.id,
                res.candidate.name,
                status_str,
                latency_str,
                speedup_str,
                size_str,
                pareto_str
            ));

            if let Some(err) = &res.error {
                out.push_str(&format!("    ↳ Pruned: {err}\n"));
            } else if let Some(reason) = &res.verification.failure_reason {
                out.push_str(&format!("    ↳ Verification Failure: {reason}\n"));
            }
        }

        out.push_str("-----------------------------------------------------------------------------------------\n");
        out.push_str("Multi-Objective Recommendation:\n");
        // Find best speedup among pareto optimal
        let best_opt = self
            .results
            .iter()
            .filter(|r| {
                r.benchmark
                    .as_ref()
                    .map(|b| b.is_pareto_optimal)
                    .unwrap_or(false)
            })
            .max_by(|a, b| {
                let spd_a = a
                    .benchmark
                    .as_ref()
                    .map(|m| baseline_mean / m.mean_time_us.max(0.001))
                    .unwrap_or(0.0);
                let spd_b = b
                    .benchmark
                    .as_ref()
                    .map(|m| baseline_mean / m.mean_time_us.max(0.001))
                    .unwrap_or(0.0);
                spd_a
                    .partial_cmp(&spd_b)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });

        if let Some(rec) = best_opt {
            out.push_str(&format!(
                "  ➤ Recommended Candidate: {} ({})\n",
                rec.candidate.id, rec.candidate.name
            ));
            out.push_str(&format!("    Description: {}\n", rec.candidate.description));
            out.push_str(&format!(
                "    To commit this strategy for production builds, run:\n    syn approve {}\n",
                rec.candidate.id
            ));
        } else {
            out.push_str(
                "  ➤ Retaining baseline (no candidates strictly improved over baseline).\n",
            );
        }

        out.push_str("=========================================================================================\n");
        out
    }
}

pub struct ExperimentalCompilationEngine;

impl ExperimentalCompilationEngine {
    pub fn run_experiment(
        source_file: &str,
        baseline_sir: &SirModule,
        iterations: usize,
    ) -> Result<ExperimentReport, String> {
        Self::run_experiment_in_dir(source_file, baseline_sir, iterations, Path::new("."))
    }

    pub fn run_experiment_in_dir(
        source_file: &str,
        baseline_sir: &SirModule,
        iterations: usize,
        target_dir: &Path,
    ) -> Result<ExperimentReport, String> {
        static NEXT_RUN_ID: AtomicU64 = AtomicU64::new(0);
        let ts = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let sequence = NEXT_RUN_ID.fetch_add(1, Ordering::Relaxed);
        let run_id = format!("ace_run_{ts}_{}_{}", std::process::id(), sequence);
        let runner = SandboxRunner::new(run_id.clone());

        // 1. Generate Candidates
        let candidates = CandidateGenerator::generate_candidates(baseline_sir);
        if candidates.is_empty() {
            return Err("Candidate generator produced no candidates".to_string());
        }

        let baseline_cand = &candidates[0];
        let baseline_id = baseline_cand.id.clone();

        // 2. Validate Baseline Invariants and Compile Baseline
        EquivalenceVerifier::verify_sir_invariants(baseline_cand)
            .map_err(|e| format!("Baseline SIR failed invariant checks: {e}"))?;

        let baseline_compile = runner.compile_candidate(baseline_cand)?;
        let baseline_output = runner.execute_binary(&baseline_compile.binary_path, &[])?;
        if let Some((stream, limit)) = runner.last_stream_overflow() {
            return Err(format!(
                "Baseline execution exceeded sandbox {stream} output limit ({limit} bytes)"
            ));
        }
        if baseline_output.timed_out {
            return Err(
                "Baseline execution timed out in sandbox (exceeded time limit)".to_string(),
            );
        }
        if baseline_output.exit_code.is_none() {
            return Err(
                "Baseline execution terminated without an exit code (signal termination)"
                    .to_string(),
            );
        }

        let mut results = Vec::new();
        let mut baseline_metrics = None;

        // 3. Process and Benchmark Candidates
        for candidate in &candidates {
            // Check SIR Invariants
            if let Err(inv_err) = EquivalenceVerifier::verify_sir_invariants(candidate) {
                results.push(CandidateExperimentResult {
                    candidate: candidate.clone(),
                    verification: VerificationResult {
                        is_valid: false,
                        sir_invariants_passed: false,
                        differential_equivalence_passed: false,
                        failure_reason: Some(inv_err.clone()),
                    },
                    benchmark: None,
                    error: Some(inv_err),
                });
                continue;
            }

            // Compile Candidate in isolated sandbox
            let comp_res = runner.compile_candidate(candidate);
            let comp_out = match comp_res {
                Ok(out) => out,
                Err(err) => {
                    results.push(CandidateExperimentResult {
                        candidate: candidate.clone(),
                        verification: VerificationResult {
                            is_valid: false,
                            sir_invariants_passed: true,
                            differential_equivalence_passed: false,
                            failure_reason: Some(format!("Compilation failed: {err}")),
                        },
                        benchmark: None,
                        error: Some(err),
                    });
                    continue;
                }
            };

            // Run Candidate once for differential testing
            let run_res = runner.execute_binary(&comp_out.binary_path, &[]);
            let run_out = match run_res {
                Ok(out) => out,
                Err(err) => {
                    results.push(CandidateExperimentResult {
                        candidate: candidate.clone(),
                        verification: VerificationResult {
                            is_valid: false,
                            sir_invariants_passed: true,
                            differential_equivalence_passed: false,
                            failure_reason: Some(format!("Execution failed: {err}")),
                        },
                        benchmark: None,
                        error: Some(err),
                    });
                    continue;
                }
            };

            if let Some((stream, limit)) = runner.last_stream_overflow() {
                let reason =
                    format!("Candidate exceeded sandbox {stream} output limit ({limit} bytes)");
                results.push(CandidateExperimentResult {
                    candidate: candidate.clone(),
                    verification: VerificationResult {
                        is_valid: false,
                        sir_invariants_passed: true,
                        differential_equivalence_passed: false,
                        failure_reason: Some(reason.clone()),
                    },
                    benchmark: None,
                    error: Some(reason),
                });
                continue;
            }

            // Differential Equivalence Check (ACE-001)
            let verif = EquivalenceVerifier::verify_differential_equivalence(
                candidate,
                &baseline_output,
                &run_out,
            );

            if !verif.is_valid {
                results.push(CandidateExperimentResult {
                    candidate: candidate.clone(),
                    verification: verif,
                    benchmark: None,
                    error: Some("Differential equivalence verification failed".to_string()),
                });
                continue;
            }

            // Benchmark execution (ACE-010, ACE-012)
            let bench_res = BenchmarkEvaluator::evaluate_binary(
                &comp_out.binary_path,
                iterations.max(3),
                comp_out.binary_size_bytes,
                comp_out.compile_duration,
                &run_out,
                |path| {
                    let out = runner.execute_binary(path, &[])?;
                    if let Some((stream, limit)) = runner.last_stream_overflow() {
                        return Err(format!(
                            "Benchmark run exceeded sandbox {stream} output limit ({limit} bytes)"
                        ));
                    }
                    Ok(out)
                },
            );

            let (bench_metrics, benchmark_error) = match bench_res {
                Ok(m) => {
                    if candidate.id == baseline_id {
                        baseline_metrics = Some(m.clone());
                    }
                    (Some(m), None)
                }
                Err(e) => {
                    eprintln!("Warning: benchmark error for {}: {}", candidate.id, e);
                    (None, Some(e))
                }
            };

            results.push(CandidateExperimentResult {
                candidate: candidate.clone(),
                verification: verif,
                benchmark: bench_metrics,
                error: benchmark_error,
            });
        }

        // 4. Compute Pareto Frontier across verified candidates (ACE-014)
        let mut pareto_inputs: Vec<(String, BenchmarkMetrics)> = results
            .iter()
            .filter_map(|r| {
                r.benchmark
                    .as_ref()
                    .map(|b| (r.candidate.id.clone(), b.clone()))
            })
            .collect();

        BenchmarkEvaluator::compute_pareto_frontier(&mut pareto_inputs);

        for (cand_id, updated_metrics) in pareto_inputs {
            if let Some(r) = results.iter_mut().find(|r| r.candidate.id == cand_id) {
                if let Some(b) = &mut r.benchmark {
                    b.is_pareto_optimal = updated_metrics.is_pareto_optimal;
                }
            }
        }

        // Export trials to SLS Optimization Dataset (Subsystem 7 -> Subsystem 10)
        let dataset_path = target_dir
            .join(".syntra")
            .join("datasets")
            .join("training_records.jsonl");
        let privacy_key_path = target_dir
            .join(".syntra")
            .join("datasets")
            .join("privacy.key");
        Self::persist_training_records(
            source_file,
            &run_id,
            baseline_sir,
            baseline_metrics.as_ref(),
            &results,
            iterations,
            &dataset_path,
            &privacy_key_path,
        )?;

        Ok(ExperimentReport {
            run_id,
            source_file: source_file.to_string(),
            baseline_id,
            baseline_metrics,
            results,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn persist_training_records(
        source_file: &str,
        run_id: &str,
        baseline_sir: &SirModule,
        baseline_metrics: Option<&BenchmarkMetrics>,
        results: &[CandidateExperimentResult],
        iterations: usize,
        dataset_path: &Path,
        privacy_key_path: &Path,
    ) -> Result<(), String> {
        let canonical_source = canonical_source_identity(Path::new(source_file));
        let prog_digest = syntra_intelligence::privacy_safe_identifier_with_key_path(
            &canonical_source,
            privacy_key_path,
        )
        .map_err(|error| format!("Failed to initialize privacy pseudonymization key: {error}"))?;
        let dataset = syntra_intelligence::OptimizationDataset::new();
        let features = syntra_intelligence::ProgramFeatures::extract_from_sir(baseline_sir);
        let base_mean = baseline_metrics.map(|b| b.mean_time_us).unwrap_or(1.0);
        let mut training_records = Vec::with_capacity(results.len());

        for r in results {
            let cand_digest = compute_candidate_digest(
                &r.candidate.id,
                &r.candidate.name,
                &r.candidate.sir_module,
            );
            let failure_reason = if !r.verification.is_valid {
                Some(syntra_intelligence::FailureReason::VerifierFailure)
            } else {
                r.error
                    .as_deref()
                    .map(syntra_intelligence::FailureReason::from_str)
            };

            training_records.push(syntra_intelligence::TrainingRecord {
                feature_schema_version: "1.0.0".to_string(),
                experiment_id: run_id.to_string(),
                candidate_digest: cand_digest,
                program_digest: prog_digest.clone(),
                workload_id: prog_digest.clone(),
                features: features.clone(),
                target_os: std::env::consts::OS.to_string(),
                target_arch: std::env::consts::ARCH.to_string(),
                candidate_id: r.candidate.id.clone(),
                strategy_name: r.candidate.name.clone(),
                correctness_passed: r.verification.is_valid,
                compile_time_ms: r.benchmark.as_ref().map(|b| b.compile_time_ms).unwrap_or(0),
                mean_latency_us: r
                    .benchmark
                    .as_ref()
                    .map(|b| b.mean_time_us)
                    .unwrap_or(1.0)
                    .max(1.0),
                speedup_factor: r
                    .benchmark
                    .as_ref()
                    .map(|b| (base_mean / b.mean_time_us.max(0.001)).clamp(0.01, 100.0))
                    .unwrap_or(1.0),
                binary_size_bytes: r
                    .benchmark
                    .as_ref()
                    .map(|b| b.binary_size_bytes)
                    .unwrap_or(0),
                sample_count: iterations.max(1),
                measurement_uncertainty: 0.02,
                is_pareto_optimal: r
                    .benchmark
                    .as_ref()
                    .map(|b| b.is_pareto_optimal)
                    .unwrap_or(false),
                failure_reason,
            });
        }

        dataset
            .append_batch_to_file(&training_records, dataset_path)
            .map_err(|error| {
                format!("Experiment completed but failed to persist training records: {error}")
            })
    }

    /// Commits a verified optimization candidate strategy into `.syntra/approved_strategy.json`.
    /// Requires stored, verified experiment evidence in `<target_dir>/.syntra/datasets/training_records.jsonl`.
    pub fn approve_candidate(candidate_id: &str, target_dir: &Path) -> Result<PathBuf, String> {
        Self::approve_candidate_for_source(candidate_id, target_dir, None)
    }

    /// Commits a verified optimization candidate strategy into `.syntra/approved_strategy.json`,
    /// optionally restricting evidence lookup to `source_file`.
    pub fn approve_candidate_for_source(
        candidate_id: &str,
        target_dir: &Path,
        source_file: Option<&Path>,
    ) -> Result<PathBuf, String> {
        security_checks::validate_sandbox_identifier(candidate_id)
            .map_err(|err| format!("Invalid candidate identifier '{candidate_id}': {err}"))?;

        let dataset_path = target_dir
            .join(".syntra")
            .join("datasets")
            .join("training_records.jsonl");
        if !dataset_path.is_file() {
            return Err(format!(
                "No verified experiment dataset found at '{}'. Run 'syn experiment <file>' before approving a candidate.",
                dataset_path.display()
            ));
        }

        let dataset = syntra_intelligence::OptimizationDataset::load_validated_strict_from_file(
            &dataset_path,
        )
        .map_err(|err| {
            format!(
                "Failed to load validated experiment records from '{}': {err}",
                dataset_path.display()
            )
        })?;

        let expected_program_digest = if let Some(source) = source_file {
            let key_path = target_dir
                .join(".syntra")
                .join("datasets")
                .join("privacy.key");
            if !key_path.is_file() {
                return Err(format!(
                    "Missing privacy pseudonymization key at '{}'; cannot bind approval to '{}'",
                    key_path.display(),
                    source.display()
                ));
            }
            let canonical_source = canonical_source_identity(source);
            Some(
                syntra_intelligence::privacy_safe_identifier_with_key_path(
                    &canonical_source,
                    &key_path,
                )
                .map_err(|err| {
                    format!(
                        "Failed to derive source identity for '{}': {err}",
                        source.display()
                    )
                })?,
            )
        } else {
            None
        };

        let matching: Vec<&syntra_intelligence::TrainingRecord> = dataset
            .records
            .iter()
            .filter(|record| {
                record.candidate_id == candidate_id
                    && expected_program_digest
                        .as_deref()
                        .map(|expected| record.program_digest == expected)
                        .unwrap_or(true)
            })
            .collect();

        if matching.is_empty() {
            return Err(match source_file {
                Some(src) => format!(
                    "Candidate '{candidate_id}' has no recorded experiment evidence for source '{}' in '{}'",
                    src.display(),
                    dataset_path.display()
                ),
                None => format!(
                    "Candidate '{candidate_id}' has no recorded experiment evidence in '{}'",
                    dataset_path.display()
                ),
            });
        }

        if expected_program_digest.is_none() {
            let mut distinct_programs = std::collections::HashSet::new();
            for record in &matching {
                distinct_programs.insert(record.program_digest.as_str());
            }
            if distinct_programs.len() > 1 {
                return Err(format!(
                    "Candidate '{candidate_id}' matches experiment records across {} distinct sources; specify '--source <file>' to bind approval unambiguously",
                    distinct_programs.len()
                ));
            }
        }

        // Enforce freshness: evaluate the latest recorded experiment for this candidate/source
        // so an older passing run cannot bypass a newer failed run.
        let latest = *matching.last().expect("matching is non-empty");
        if !latest.correctness_passed || latest.failure_reason.is_some() {
            let reason = latest
                .failure_reason
                .as_ref()
                .map(|r| format!("{r:?}"))
                .unwrap_or_else(|| "correctness check failed".to_string());
            return Err(format!(
                "Refusing to approve candidate '{candidate_id}': latest experiment '{}' did not pass verification ({reason})",
                latest.experiment_id
            ));
        }

        if latest.target_os != std::env::consts::OS || latest.target_arch != std::env::consts::ARCH
        {
            return Err(format!(
                "Refusing to approve candidate '{candidate_id}': experiment target ({}/{}) does not match host target ({}/{})",
                latest.target_os,
                latest.target_arch,
                std::env::consts::OS,
                std::env::consts::ARCH
            ));
        }

        let strategy_kind =
            candidate::StrategyKind::from_exact_name(&latest.strategy_name).ok_or_else(|| {
                format!(
                    "Refusing to approve candidate '{candidate_id}': recorded strategy '{}' is not a supported canonical strategy",
                    latest.strategy_name
                )
            })?;

        let ts = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let approved = ApprovedStrategy::new_verified(
            latest.candidate_id.clone(),
            latest.experiment_id.clone(),
            latest.candidate_digest.clone(),
            latest.program_digest.clone(),
            latest.workload_id.clone(),
            strategy_kind,
            latest.target_os.clone(),
            latest.target_arch.clone(),
            ts,
        );

        let approval_path = target_dir.join(".syntra").join("approved_strategy.json");
        let content = approved.to_json();
        syntra_intelligence::json::atomic_write_file(&approval_path, content.as_bytes(), false)
            .map_err(|e| format!("Failed to write approved_strategy.json: {e}"))?;

        Ok(approval_path)
    }
}

pub const APPROVED_STRATEGY_SCHEMA_VERSION: &str = "2.0.0";
const MAX_APPROVED_STRATEGY_BYTES: usize = 64 * 1024;

/// Normalizes a source file path consistently for privacy-safe source pseudonymization.
pub fn canonical_source_identity(source_file: &Path) -> String {
    fs::canonicalize(source_file)
        .unwrap_or_else(|_| source_file.to_path_buf())
        .to_string_lossy()
        .to_string()
}

/// Computes a cryptographic SHA-256 digest binding a candidate's identifier, exact strategy name,
/// and complete post-optimization SIR semantics.
pub fn compute_candidate_digest(
    candidate_id: &str,
    strategy_name: &str,
    sir_module: &SirModule,
) -> String {
    let sir_digest = syntra_provenance::compute_sir_digest(sir_module);
    let payload = format!(
        "syntra.sandbox.candidate.v1|{}:{candidate_id}|{}:{strategy_name}|{sir_digest}",
        candidate_id.len(),
        strategy_name.len()
    );
    syntra_intelligence::json::sha256_hex(payload.as_bytes())
}

/// Represents a tamper-evident, evidence-backed strategy manifest from `.syntra/approved_strategy.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovedStrategy {
    pub schema_version: String,
    pub approved_candidate_id: String,
    pub experiment_id: String,
    pub candidate_digest: String,
    pub program_digest: String,
    pub workload_id: String,
    pub strategy_name: String,
    pub target_os: String,
    pub target_arch: String,
    pub timestamp: u64,
    pub status: String,
    pub policy: String,
    pub integrity_hash: String,
}

impl ApprovedStrategy {
    #[allow(clippy::too_many_arguments)]
    pub fn new_verified(
        approved_candidate_id: String,
        experiment_id: String,
        candidate_digest: String,
        program_digest: String,
        workload_id: String,
        strategy_kind: candidate::StrategyKind,
        target_os: String,
        target_arch: String,
        timestamp: u64,
    ) -> Self {
        let mut manifest = Self {
            schema_version: APPROVED_STRATEGY_SCHEMA_VERSION.to_string(),
            approved_candidate_id,
            experiment_id,
            candidate_digest,
            program_digest,
            workload_id,
            strategy_name: strategy_kind.as_str().to_string(),
            target_os,
            target_arch,
            timestamp,
            status: "APPROVED".to_string(),
            policy: "DeveloperExplicitApproval".to_string(),
            integrity_hash: String::new(),
        };
        manifest.integrity_hash = manifest.compute_integrity_hash();
        manifest
    }

    /// Computes the canonical SHA-256 integrity hash over all fields of the approval manifest.
    pub fn compute_integrity_hash(&self) -> String {
        let mut payload = String::from("syntra.sandbox.approved_strategy.v2");
        for field in [
            self.schema_version.as_str(),
            self.approved_candidate_id.as_str(),
            self.experiment_id.as_str(),
            self.candidate_digest.as_str(),
            self.program_digest.as_str(),
            self.workload_id.as_str(),
            self.strategy_name.as_str(),
            self.target_os.as_str(),
            self.target_arch.as_str(),
            self.status.as_str(),
            self.policy.as_str(),
        ] {
            payload.push('|');
            payload.push_str(&field.len().to_string());
            payload.push(':');
            payload.push_str(field);
        }
        payload.push('|');
        payload.push_str(&self.timestamp.to_string());
        syntra_intelligence::json::sha256_hex(payload.as_bytes())
    }

    /// Serializes the approval manifest with strict JSON escaping.
    pub fn to_json(&self) -> String {
        use syntra_intelligence::json::{push_json_raw_field, push_json_string_field};
        let mut out = String::from("{");
        let mut first = true;
        push_json_string_field(&mut out, &mut first, "schema_version", &self.schema_version);
        push_json_string_field(
            &mut out,
            &mut first,
            "approved_candidate_id",
            &self.approved_candidate_id,
        );
        push_json_string_field(&mut out, &mut first, "experiment_id", &self.experiment_id);
        push_json_string_field(
            &mut out,
            &mut first,
            "candidate_digest",
            &self.candidate_digest,
        );
        push_json_string_field(&mut out, &mut first, "program_digest", &self.program_digest);
        push_json_string_field(&mut out, &mut first, "workload_id", &self.workload_id);
        push_json_string_field(&mut out, &mut first, "strategy_name", &self.strategy_name);
        push_json_string_field(&mut out, &mut first, "target_os", &self.target_os);
        push_json_string_field(&mut out, &mut first, "target_arch", &self.target_arch);
        push_json_raw_field(
            &mut out,
            &mut first,
            "timestamp",
            &self.timestamp.to_string(),
        );
        push_json_string_field(&mut out, &mut first, "status", &self.status);
        push_json_string_field(&mut out, &mut first, "policy", &self.policy);
        push_json_string_field(&mut out, &mut first, "integrity_hash", &self.integrity_hash);
        out.push_str("}\n");
        out
    }

    /// Strictly parses and cryptographically verifies an approval manifest.
    pub fn parse_checked(content: &str) -> Result<Self, String> {
        use syntra_intelligence::json::{parse_json_object, take_number, take_string};

        let mut fields = parse_json_object(content, MAX_APPROVED_STRATEGY_BYTES, 4)
            .ok_or_else(|| "malformed or oversized approval manifest JSON".to_string())?;

        let schema_version = take_string(&mut fields, "schema_version").ok_or_else(|| {
            "missing or invalid 'schema_version' (legacy unverified approvals are rejected)"
                .to_string()
        })?;
        if schema_version != APPROVED_STRATEGY_SCHEMA_VERSION {
            return Err(format!(
                "unsupported approval schema_version '{schema_version}', expected '{APPROVED_STRATEGY_SCHEMA_VERSION}'"
            ));
        }

        let approved_candidate_id = take_string(&mut fields, "approved_candidate_id")
            .ok_or_else(|| "missing or invalid 'approved_candidate_id'".to_string())?;
        security_checks::validate_sandbox_identifier(&approved_candidate_id)
            .map_err(|err| format!("invalid approved_candidate_id: {err}"))?;

        let experiment_id = take_string(&mut fields, "experiment_id")
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| "missing or empty 'experiment_id'".to_string())?;
        let candidate_digest = take_string(&mut fields, "candidate_digest")
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| "missing or empty 'candidate_digest'".to_string())?;
        let program_digest = take_string(&mut fields, "program_digest")
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| "missing or empty 'program_digest'".to_string())?;
        let workload_id = take_string(&mut fields, "workload_id")
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| "missing or empty 'workload_id'".to_string())?;
        let strategy_name = take_string(&mut fields, "strategy_name")
            .ok_or_else(|| "missing or invalid 'strategy_name'".to_string())?;
        if candidate::StrategyKind::from_exact_name(&strategy_name).is_none() {
            return Err(format!("unsupported strategy_name '{strategy_name}'"));
        }
        let target_os = take_string(&mut fields, "target_os")
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| "missing or empty 'target_os'".to_string())?;
        let target_arch = take_string(&mut fields, "target_arch")
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| "missing or empty 'target_arch'".to_string())?;
        let timestamp: u64 = take_number(&mut fields, "timestamp")
            .ok_or_else(|| "missing or invalid 'timestamp'".to_string())?;
        let status = take_string(&mut fields, "status")
            .ok_or_else(|| "missing or invalid 'status'".to_string())?;
        if status != "APPROVED" {
            return Err(format!(
                "invalid approval status '{status}', expected 'APPROVED'"
            ));
        }
        let policy = take_string(&mut fields, "policy")
            .ok_or_else(|| "missing or invalid 'policy'".to_string())?;
        if policy != "DeveloperExplicitApproval" {
            return Err(format!("unsupported approval policy '{policy}'"));
        }
        let integrity_hash = take_string(&mut fields, "integrity_hash")
            .ok_or_else(|| "missing or invalid 'integrity_hash'".to_string())?;

        if !fields.is_empty() {
            return Err("unexpected unknown field(s) in approval manifest".to_string());
        }

        let manifest = Self {
            schema_version,
            approved_candidate_id,
            experiment_id,
            candidate_digest,
            program_digest,
            workload_id,
            strategy_name,
            target_os,
            target_arch,
            timestamp,
            status,
            policy,
            integrity_hash,
        };
        let expected_hash = manifest.compute_integrity_hash();
        if manifest.integrity_hash != expected_hash {
            return Err(format!(
                "approval manifest integrity mismatch (expected '{expected_hash}', found '{}')",
                manifest.integrity_hash
            ));
        }
        Ok(manifest)
    }

    pub fn parse(content: &str) -> Option<Self> {
        Self::parse_checked(content).ok()
    }

    pub fn load_from_dir_checked(dir: &Path) -> Result<Option<Self>, String> {
        let path = dir.join(".syntra").join("approved_strategy.json");
        Self::load_from_path_checked(&path)
    }

    pub fn load_from_path_checked(path: &Path) -> Result<Option<Self>, String> {
        use std::io::Read;

        let meta = match fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("failed to inspect '{}': {e}", path.display())),
        };
        if !meta.file_type().is_file() {
            return Err(format!(
                "approval path '{}' is not a regular file",
                path.display()
            ));
        }
        let file = fs::File::open(path)
            .map_err(|err| format!("failed to open '{}': {err}", path.display()))?;
        let mut raw = Vec::new();
        file.take((MAX_APPROVED_STRATEGY_BYTES + 1) as u64)
            .read_to_end(&mut raw)
            .map_err(|err| format!("failed to read '{}': {err}", path.display()))?;
        if raw.len() > MAX_APPROVED_STRATEGY_BYTES {
            return Err(format!(
                "approval manifest '{}' exceeds maximum size of {MAX_APPROVED_STRATEGY_BYTES} bytes",
                path.display()
            ));
        }
        let content = String::from_utf8(raw)
            .map_err(|_| format!("approval manifest '{}' is not valid UTF-8", path.display()))?;
        Self::parse_checked(&content).map(Some)
    }

    pub fn load_from_dir(dir: &Path) -> Option<Self> {
        Self::load_from_dir_checked(dir).ok().flatten()
    }

    pub fn load_from_path(path: &Path) -> Option<Self> {
        Self::load_from_path_checked(path).ok().flatten()
    }

    /// Resolves the exact persisted strategy kind without substring or prefix guessing.
    pub fn to_strategy_kind(&self) -> Result<candidate::StrategyKind, String> {
        candidate::StrategyKind::from_exact_name(&self.strategy_name).ok_or_else(|| {
            format!(
                "approved manifest references unsupported strategy '{}'",
                self.strategy_name
            )
        })
    }

    /// Checks whether this approval's recorded target OS/architecture matches `target_triple`.
    pub fn matches_target_triple(&self, target_triple: &str) -> bool {
        let lower = target_triple.to_ascii_lowercase();
        let parts: Vec<&str> = lower.split('-').collect();
        let triple_arch = parts.first().copied().unwrap_or("");
        let arch_ok = match self.target_arch.to_ascii_lowercase().as_str() {
            "x86_64" | "amd64" => matches!(triple_arch, "x86_64" | "amd64"),
            "aarch64" | "arm64" => matches!(triple_arch, "aarch64" | "arm64"),
            other => triple_arch == other,
        };
        let os_ok = match self.target_os.to_ascii_lowercase().as_str() {
            "macos" | "darwin" => parts
                .iter()
                .any(|p| p.starts_with("darwin") || p.starts_with("macos")),
            "linux" => parts.contains(&"linux"),
            "windows" => parts.contains(&"windows"),
            other => parts.contains(&other),
        };
        arch_ok && os_ok
    }

    /// Checks whether `source_file` matches this approval's pseudonymized `program_digest`
    /// using `<dir>/.syntra/datasets/privacy.key`.
    pub fn matches_source_in_dir(&self, source_file: &Path, dir: &Path) -> Result<bool, String> {
        let key_path = dir.join(".syntra").join("datasets").join("privacy.key");
        if !key_path.is_file() {
            return Ok(false);
        }
        let canonical = canonical_source_identity(source_file);
        let digest =
            syntra_intelligence::privacy_safe_identifier_with_key_path(&canonical, &key_path)
                .map_err(|err| format!("failed to derive source digest: {err}"))?;
        Ok(digest == self.program_digest)
    }

    /// Verifies that the post-optimization SIR module matches the approved `candidate_digest`,
    /// rejecting stale approvals if the source code changed since experimentation.
    pub fn verify_candidate_sir(&self, optimized_sir: &SirModule) -> Result<(), String> {
        let actual = compute_candidate_digest(
            &self.approved_candidate_id,
            &self.strategy_name,
            optimized_sir,
        );
        if actual != self.candidate_digest {
            return Err(format!(
                "candidate SIR digest mismatch (approved '{}', current '{actual}')",
                self.candidate_digest
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use syntra_sir::lower_and_verify;

    #[test]
    fn test_candidate_generation() {
        let code = r#"
func add(int a, int b): int {
    return a + b;
}
func main(): int {
    return add(2, 3);
}
"#;
        let prog = syntra_syntax::parse(code).expect("Parse failed");
        let module = lower_and_verify(&prog).expect("SIR lowering failed");

        let candidates = CandidateGenerator::generate_candidates(&module);
        assert_eq!(candidates.len(), 4);
        assert_eq!(candidates[0].name, "Baseline");
        assert_eq!(candidates[1].name, "EscapePromoted");
        assert_eq!(candidates[2].name, "ConstantFolded");
        assert_eq!(candidates[3].name, "AggressiveCombined");
    }

    #[test]
    fn test_pareto_dominance() {
        let mut candidates = vec![
            (
                "c1".to_string(),
                BenchmarkMetrics {
                    iterations: 5,
                    mean_time_us: 100.0,
                    min_time_us: 90,
                    p95_time_us: 110,
                    stddev_time_us: 5.0,
                    binary_size_bytes: 5000,
                    compile_time_ms: 200,
                    is_pareto_optimal: false,
                },
            ),
            (
                "c2".to_string(), // strictly worse than c1 in all dimensions
                BenchmarkMetrics {
                    iterations: 5,
                    mean_time_us: 150.0,
                    min_time_us: 140,
                    p95_time_us: 160,
                    stddev_time_us: 8.0,
                    binary_size_bytes: 6000,
                    compile_time_ms: 300,
                    is_pareto_optimal: false,
                },
            ),
            (
                "c3".to_string(), // faster than c1, but larger binary
                BenchmarkMetrics {
                    iterations: 5,
                    mean_time_us: 80.0,
                    min_time_us: 75,
                    p95_time_us: 85,
                    stddev_time_us: 3.0,
                    binary_size_bytes: 7000,
                    compile_time_ms: 150,
                    is_pareto_optimal: false,
                },
            ),
        ];

        BenchmarkEvaluator::compute_pareto_frontier(&mut candidates);
        assert!(candidates[0].1.is_pareto_optimal); // c1
        assert!(!candidates[1].1.is_pareto_optimal); // c2 dominated by c1
        assert!(candidates[2].1.is_pareto_optimal); // c3 trade-off (faster, larger)
    }

    fn make_verified_results(module: &SirModule) -> Vec<CandidateExperimentResult> {
        CandidateGenerator::generate_candidates(module)
            .into_iter()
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
                    mean_time_us: 100.0,
                    min_time_us: 95,
                    p95_time_us: 105,
                    stddev_time_us: 2.0,
                    binary_size_bytes: 4096,
                    compile_time_ms: 10,
                    is_pareto_optimal: true,
                }),
                error: None,
            })
            .collect()
    }

    #[test]
    fn test_approved_strategy_evidence_roundtrip_and_negative_gates() {
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("system time should be after epoch")
            .as_nanos();
        let temp_dir = std::env::temp_dir().join(format!(
            "syntra_approval_test_{}_{}",
            std::process::id(),
            unique
        ));
        fs::create_dir_all(&temp_dir).expect("temp dir should be created");

        let src_path = temp_dir.join("app.syn");
        let code = r#"
fn main(): int {
    int a = 10;
    int b = 32;
    return a + b;
}
"#;
        fs::write(&src_path, code).expect("source file should be written");
        let prog = syntra_syntax::parse(code).expect("Parse failed");
        let module = lower_and_verify(&prog).expect("SIR lowering failed");

        // 1. Approving without any recorded experiment dataset must fail.
        assert!(
            ExperimentalCompilationEngine::approve_candidate("cand_1_escape_test", &temp_dir)
                .is_err()
        );

        // 2. Malformed / injection / traversal IDs must fail immediately.
        for bad_id in [
            "",
            "cand_1\", \"status\": \"APPROVED",
            "../cand_1",
            "cand_1\nnewline",
            "-starts_with_dash",
        ] {
            assert!(
                ExperimentalCompilationEngine::approve_candidate(bad_id, &temp_dir).is_err(),
                "malformed candidate id {bad_id:?} must be rejected"
            );
        }

        // 3. Seed genuine verified experiment evidence for all 4 candidates.
        let results = make_verified_results(&module);
        let dataset_path = temp_dir
            .join(".syntra")
            .join("datasets")
            .join("training_records.jsonl");
        let key_path = temp_dir
            .join(".syntra")
            .join("datasets")
            .join("privacy.key");
        ExperimentalCompilationEngine::persist_training_records(
            &src_path.to_string_lossy(),
            "ace_run_verified_1",
            &module,
            results[0].benchmark.as_ref(),
            &results,
            3,
            &dataset_path,
            &key_path,
        )
        .expect("seeding verified experiment records should succeed");

        // 4. Unknown candidate ID must fail even when dataset exists.
        assert!(
            ExperimentalCompilationEngine::approve_candidate("cand_9_nonexistent", &temp_dir)
                .is_err()
        );

        // 5. Approve each verified candidate and verify exact strategy mapping, source, target, and SIR binding.
        let expected_kinds = [
            (0, candidate::StrategyKind::Baseline),
            (1, candidate::StrategyKind::EscapePromoted),
            (2, candidate::StrategyKind::ConstantFolded),
            (3, candidate::StrategyKind::AggressiveCombined),
        ];
        for (idx, expected_kind) in expected_kinds {
            let cand = &results[idx].candidate;
            let path = ExperimentalCompilationEngine::approve_candidate_for_source(
                &cand.id,
                &temp_dir,
                Some(&src_path),
            )
            .expect("approval of verified candidate should succeed");
            assert!(path.is_file());

            let loaded = ApprovedStrategy::load_from_dir_checked(&temp_dir)
                .expect("verified manifest should parse")
                .expect("manifest should exist");
            assert_eq!(loaded.schema_version, APPROVED_STRATEGY_SCHEMA_VERSION);
            assert_eq!(loaded.approved_candidate_id, cand.id);
            assert_eq!(loaded.experiment_id, "ace_run_verified_1");
            assert_eq!(loaded.strategy_name, expected_kind.as_str());
            assert_eq!(
                loaded.to_strategy_kind().expect("valid kind"),
                expected_kind
            );
            assert_eq!(loaded.status, "APPROVED");
            assert_eq!(loaded.policy, "DeveloperExplicitApproval");
            assert!(loaded
                .matches_source_in_dir(&src_path, &temp_dir)
                .expect("source check should succeed"));
            assert!(loaded.verify_candidate_sir(&cand.sir_module).is_ok());

            // Tampering with the serialized approval must fail integrity verification.
            let raw = fs::read_to_string(&path).expect("manifest should be readable");
            let tampered = raw.replace(expected_kind.as_str(), "Baseline");
            if tampered != raw {
                assert!(
                    ApprovedStrategy::parse_checked(&tampered).is_err(),
                    "tampered strategy_name must fail integrity check"
                );
            }
        }

        // 6. Legacy unversioned v1 manifest must be rejected by strict parser.
        let legacy_v1 = r#"{"approved_candidate_id":"cand_3_aeeeaf69","timestamp":1,"status":"APPROVED","policy":"DeveloperExplicitApproval"}"#;
        assert!(ApprovedStrategy::parse_checked(legacy_v1).is_err());

        // 7. Wrong-source check rejects approval bound to another source file.
        let other_src = temp_dir.join("other.syn");
        fs::write(&other_src, "fn main(): int { return 99; }").expect("other source");
        assert!(ExperimentalCompilationEngine::approve_candidate_for_source(
            &results[1].candidate.id,
            &temp_dir,
            Some(&other_src),
        )
        .is_err());
        let current_loaded = ApprovedStrategy::load_from_dir_checked(&temp_dir)
            .unwrap()
            .unwrap();
        assert!(!current_loaded
            .matches_source_in_dir(&other_src, &temp_dir)
            .expect("source check should succeed"));

        // 8. Edited source SIR fails freshness check (`verify_candidate_sir`).
        let edited_prog = syntra_syntax::parse("fn main(): int { return 999; }").unwrap();
        let edited_sir = lower_and_verify(&edited_prog).unwrap();
        assert!(current_loaded.verify_candidate_sir(&edited_sir).is_err());

        // 9. Newer failed experiment supersedes earlier pass (rejects stale passing evidence).
        let mut failed_res = results[1].clone();
        failed_res.verification.is_valid = false;
        failed_res.verification.differential_equivalence_passed = false;
        failed_res.verification.failure_reason = Some("stdout mismatch".to_string());
        failed_res.benchmark = None;
        ExperimentalCompilationEngine::persist_training_records(
            &src_path.to_string_lossy(),
            "ace_run_failed_2",
            &module,
            None,
            &[failed_res],
            3,
            &dataset_path,
            &key_path,
        )
        .expect("persisting failed experiment record should succeed");
        assert!(
            ExperimentalCompilationEngine::approve_candidate_for_source(
                &results[1].candidate.id,
                &temp_dir,
                Some(&src_path),
            )
            .is_err(),
            "stale pass superseded by a failed run must be rejected"
        );

        // 10. Multi-source ambiguity without `--source` must be rejected.
        let other_prog = syntra_syntax::parse("fn main(): int { return 99; }").unwrap();
        let other_sir = lower_and_verify(&other_prog).unwrap();
        let other_results = make_verified_results(&other_sir);
        ExperimentalCompilationEngine::persist_training_records(
            &other_src.to_string_lossy(),
            "ace_run_other_3",
            &other_sir,
            other_results[0].benchmark.as_ref(),
            &other_results,
            3,
            &dataset_path,
            &key_path,
        )
        .expect("persisting second source records should succeed");
        assert!(
            ExperimentalCompilationEngine::approve_candidate(&results[0].candidate.id, &temp_dir)
                .is_err(),
            "ambiguous candidate across multiple sources must require --source"
        );
        assert!(
            ExperimentalCompilationEngine::approve_candidate_for_source(
                &results[0].candidate.id,
                &temp_dir,
                Some(&other_src),
            )
            .is_ok(),
            "explicit --source disambiguates multi-source dataset"
        );

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_approved_strategy_missing() {
        let nonexistent = Path::new("/tmp/nonexistent_syntra_dir_xyz123");
        assert!(ApprovedStrategy::load_from_dir(nonexistent).is_none());
    }

    #[test]
    fn experiment_training_persistence_pseudonymizes_raw_paths_and_symbols() {
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("system time should be after epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "syntra_exp_privacy_{}_{}",
            std::process::id(),
            unique
        ));
        fs::create_dir_all(&root).expect("temp root should be created");

        let code = r#"
fn secret_billing_symbol(): int {
    return 7;
}
fn main(): int {
    return secret_billing_symbol();
}
"#;
        let prog = syntra_syntax::parse(code).expect("Parse failed");
        let module = lower_and_verify(&prog).expect("SIR lowering failed");
        let candidates = CandidateGenerator::generate_candidates(&module);
        let results: Vec<CandidateExperimentResult> = candidates
            .into_iter()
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
                    mean_time_us: 100.0,
                    min_time_us: 95,
                    p95_time_us: 105,
                    stddev_time_us: 2.0,
                    binary_size_bytes: 4096,
                    compile_time_ms: 10,
                    is_pareto_optimal: true,
                }),
                error: None,
            })
            .collect();

        let raw_source = "/Users/alice/confidential_repo/auth_token_handler.syn";
        let dataset_path = root.join("datasets").join("training_records.jsonl");
        let key_path = root.join("datasets").join("privacy.key");
        ExperimentalCompilationEngine::persist_training_records(
            raw_source,
            "ace_run_privacy_test",
            &module,
            results[0].benchmark.as_ref(),
            &results,
            3,
            &dataset_path,
            &key_path,
        )
        .expect("persisting training records should succeed");

        let stored = fs::read_to_string(&dataset_path).expect("dataset should be readable");
        assert!(!stored.contains("alice"));
        assert!(!stored.contains("confidential_repo"));
        assert!(!stored.contains("auth_token_handler"));
        assert!(!stored.contains("secret_billing_symbol"));
        let expected_pseudo =
            syntra_intelligence::privacy_safe_identifier_with_key_path(raw_source, &key_path)
                .expect("privacy digest should resolve consistently");
        assert_eq!(expected_pseudo.len(), 64);
        assert!(stored.contains(&expected_pseudo));

        fs::remove_dir_all(&root).expect("temp root should be cleaned up");
    }
}
