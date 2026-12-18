//! # Syntra Intelligence Engine (SIE) & SLS
//!
//! Autonomous machine-learning driven optimization subsystem conforming to Specification 04 & 08.
//! Features supervised ensemble models, multi-agent cooperative evaluation, rollback safety gates,
//! training data curation with leakage-free splits, explainability reporting, and a trusted
//! SIR/analysis precondition verifier (`verifier.rs`). Unverified/prose proposals fail closed.

pub mod agents;
pub mod dataset;
pub mod evaluation;
pub mod explain;
pub mod governance;
#[doc(hidden)]
pub mod json;
pub mod model;
pub mod planner;
pub mod policy;
pub mod registry;
pub mod strategy;
pub mod verifier;

pub use agents::{
    ExecutionAgent, HardwareAgent, IntelligenceAgent, MemoryAgent, PerformanceAgent,
    ProgrammeAgent, ResearchAgent,
};
pub use dataset::{
    keyed_privacy_identifier, load_or_create_privacy_key, privacy_safe_identifier,
    privacy_safe_identifier_with_key_path, rotate_privacy_key, sha256_identifier, FailureReason,
    OptimizationDataset, ProgramFeatures, TrainingRecord, DEFAULT_PRIVACY_KEY_PATH,
    PRIVACY_KEY_BYTES,
};
pub use evaluation::{ModelEvaluationReport, ModelEvaluator, PromotionGateDecision};
pub use explain::ExplainabilityReporter;
pub use governance::{GovernanceAuditEntry, GovernanceAuditLog, QuarantineReason};
pub use model::{
    ExecutionTuningRecommendation, HardwareCostScores, InferenceRequest, InferenceResponse,
    InlineThreshold, MemoryDomainRecommendation, ResourceCostEstimate, StrategyPrediction,
    SupervisedEnsembleModel,
};
pub use planner::{CompositePlan, StrategyPlanner};
pub use policy::{PolicyDecision, PolicyManager, PolicyMode};
pub use registry::{ModelMetadata, ModelPredictor, PredictionResult, VersionedModelRegistry};
pub use strategy::{
    PreconditionResult, StrategyBinding, StrategyContract, StrategyPrecondition, StrategyScope,
    StrategyStatus,
};
pub use verifier::TrustedPreconditionVerifier;

use syntra_analysis::AnalysisReport;
use syntra_runtime::RuntimeProfileData;
use syntra_sir::ir::SirModule;

/// The Syntra Intelligence Engine (SIE) Coordinator (Specification 04 & 08)
pub struct IntelligenceCoordinator {
    pub policy_manager: PolicyManager,
    pub planner: StrategyPlanner,
    pub registry: VersionedModelRegistry,
    pub agents: Vec<Box<dyn IntelligenceAgent>>,
}

impl IntelligenceCoordinator {
    pub fn new(mode: PolicyMode) -> Self {
        Self::from_paths(
            mode,
            std::path::Path::new(".syntra/datasets/training_records.jsonl"),
            std::path::Path::new(".syntra/models/registry.json"),
        )
    }

    /// Constructs an `IntelligenceCoordinator` failing closed on tampered/corrupt registry manifests.
    pub fn try_from_paths(
        mode: PolicyMode,
        dataset_path: &std::path::Path,
        registry_path: &std::path::Path,
    ) -> Result<Self, String> {
        let mut registry = VersionedModelRegistry::load_or_init(registry_path)?;
        if dataset_path.is_file() {
            if let Ok(dataset) = OptimizationDataset::load_validated_from_file(dataset_path) {
                let (train_set, test_set) = dataset.split_train_test(0.20);
                if !test_set.records.is_empty() {
                    if let Some(mut candidate) = ModelPredictor::train_from_dataset(&train_set) {
                        let baseline = SupervisedEnsembleModel::new_default_baseline(
                            &candidate.metadata.target_architecture,
                        );
                        let report =
                            ModelEvaluator::evaluate(&candidate.ensemble, &baseline, &test_set);
                        candidate.metadata.rmse = report.rmse_speedup_pct;
                        candidate.metadata.calibration_error = report.expected_calibration_error;
                        // Candidates discovered at coordinator startup remain unapproved and non-active
                        // until explicit promotion evaluation and approval (INT-002).
                        candidate.metadata.is_approved = false;
                        let _ = registry.register_model(candidate, None);
                    }
                }
            }
        }

        let agents: Vec<Box<dyn IntelligenceAgent>> = vec![
            Box::new(ProgrammeAgent),
            Box::new(MemoryAgent),
            Box::new(ExecutionAgent),
            Box::new(HardwareAgent),
            Box::new(PerformanceAgent),
            Box::new(ResearchAgent),
        ];

        Ok(Self {
            policy_manager: PolicyManager::new(mode),
            planner: StrategyPlanner::new(),
            registry,
            agents,
        })
    }

    fn from_paths(
        mode: PolicyMode,
        dataset_path: &std::path::Path,
        registry_path: &std::path::Path,
    ) -> Self {
        match Self::try_from_paths(mode, dataset_path, registry_path) {
            Ok(coordinator) => coordinator,
            Err(err) => {
                eprintln!(
                    "Warning: intelligence coordinator failing closed due to invalid registry '{}': {err}",
                    registry_path.display()
                );
                Self {
                    policy_manager: PolicyManager::new(mode),
                    planner: StrategyPlanner::new(),
                    registry: VersionedModelRegistry::new_fail_closed(),
                    agents: vec![
                        Box::new(ProgrammeAgent),
                        Box::new(MemoryAgent),
                        Box::new(ExecutionAgent),
                        Box::new(HardwareAgent),
                        Box::new(PerformanceAgent),
                        Box::new(ResearchAgent),
                    ],
                }
            }
        }
    }

    pub fn model_registry(&self) -> &VersionedModelRegistry {
        &self.registry
    }

    pub fn model_registry_mut(&mut self) -> &mut VersionedModelRegistry {
        &mut self.registry
    }

    /// Full Planning Pipeline (AIE-001): Ingest facts, collect agent proposals, prune conflicts, and evaluate policy
    pub fn plan_full(
        &self,
        module: &SirModule,
        analysis: Option<&AnalysisReport>,
        profile: Option<&RuntimeProfileData>,
    ) -> (Vec<CompositePlan>, PolicyDecision) {
        let features = ProgramFeatures::extract_from_sir(module);
        let mut all_proposals = Vec::new();

        // 1. Gather proposals from all 6 specialized domain agents
        for agent in &self.agents {
            let mut agent_props = agent.propose_strategies(module, &features, analysis, profile);
            all_proposals.append(&mut agent_props);
        }

        // 2. Consult Offline Machine-Learned Cost Model (SLS)
        if let Some(model) = self.registry.active_model() {
            let predictions = model.predict_strategies(&features);
            for p in predictions {
                all_proposals.push(
                    StrategyContract::new(
                        &format!("SLS-ML-{}", p.strategy_name),
                        &format!("{} (ML Guided)", p.strategy_name),
                        "LearningSystemAgent",
                        StrategyScope::Module,
                        p.predicted_speedup_pct,
                        "Low (Learned prior)",
                        "Guided by offline Pareto model",
                        &format!(
                            "Offline empirical model '{}' predicted +{:.1}% speedup with {:.0}% confidence based on AST/SIR structural feature vector.",
                            p.model_origin, p.predicted_speedup_pct, p.confidence * 100.0
                        ),
                    )
                    .with_uncertainty(1.0 - p.confidence),
                );
            }
        }

        // 2b. Verify all concrete SIR/analysis/PGO strategy preconditions via the trusted verifier.
        // Unknown strategies or strategies with unsatisfied/unknown preconditions remain unverified
        // and continue to fail closed under PolicyManager.
        TrustedPreconditionVerifier::new().verify_strategies(
            &mut all_proposals,
            module,
            analysis,
            profile,
        );

        // 3. Compose compatible plans, prune conflicts, and Pareto rank
        let plans = self.planner.plan(all_proposals);

        // 4. Authorize against developer policy
        let decision = if let Some(top_plan) = plans.first() {
            self.policy_manager.evaluate_plan(top_plan)
        } else {
            PolicyDecision::Rejected {
                reason: "No eligible strategy plan was generated.".to_string(),
            }
        };

        (plans, decision)
    }

    pub fn format_plan_report(
        &self,
        module: &SirModule,
        analysis: Option<&AnalysisReport>,
        profile: Option<&RuntimeProfileData>,
    ) -> String {
        let (plans, decision) = self.plan_full(module, analysis, profile);
        ExplainabilityReporter::format_report(
            self.policy_manager.mode,
            &self.registry,
            &plans,
            &decision,
        )
    }

    /// Backward-compatible planning method
    pub fn plan_optimizations(&self, module: &SirModule) -> Vec<StrategyContract> {
        let (plans, _) = self.plan_full(module, None, None);
        if let Some(first) = plans.into_iter().next() {
            first.strategies
        } else {
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_coordinator_agent_and_planner_pipeline() {
        let code = r#"
            func factorial(int n): int {
                if n <= 1 {
                    return 1;
                }
                return n * factorial(n - 1);
            }

            func main(): void {
                int r = factorial(5);
            }
        "#;
        let prog = syntra_syntax::parse(code).expect("Parse failed");
        let module = syntra_sir::lower_and_verify(&prog).expect("SIR failed");
        let analysis = syntra_analysis::analyze_module(&module);

        let coordinator = IntelligenceCoordinator::new(PolicyMode::Approve);
        let (plans, decision) = coordinator.plan_full(&module, Some(&analysis), None);

        assert!(!plans.is_empty(), "Should generate candidate plans");
        let top_plan = &plans[0];
        assert!(top_plan.composite_speedup_pct > 0.0);

        // Check that ResearchAgent proposed tail recursion or inlining
        let has_research_or_prog = top_plan
            .strategies
            .iter()
            .any(|s| s.agent_origin == "ResearchAgent" || s.agent_origin == "ProgrammeAgent");
        assert!(has_research_or_prog);

        // Non-tail-recursive `factorial` (`n * factorial(n - 1)`) has its tail-call precondition
        // marked `Unsatisfied` by TrustedPreconditionVerifier and is pruned before plan authorization,
        // while verified core strategies (DCE/const-fold/ISA) transition to Verified and require approval.
        assert!(
            top_plan
                .strategies
                .iter()
                .all(|s| s.id != "SIE-RES-TAIL-CALL-factorial"),
            "non-tail-recursive factorial must be pruned cleanly"
        );
        assert!(
            top_plan
                .strategies
                .iter()
                .any(|s| s.status() == StrategyStatus::Verified),
            "sound strategies verified against SIR should reach StrategyStatus::Verified"
        );
        match decision {
            PolicyDecision::RequiresApproval { .. } => {}
            other => {
                panic!("Expected RequiresApproval for verified unapproved plan, got {other:?}")
            }
        }
    }

    #[test]
    fn test_trusted_precondition_verifier_tail_call_and_fail_closed_prose() {
        let code = r#"
            func tail_fact(int n, int acc): int {
                if n <= 1 {
                    return acc;
                }
                return tail_fact(n - 1, acc * n);
            }

            func main(): int {
                return tail_fact(5, 1);
            }
        "#;
        let prog = syntra_syntax::parse(code).expect("Parse failed");
        let module = syntra_sir::lower_and_verify(&prog).expect("SIR failed");
        let analysis = syntra_analysis::analyze_module(&module);

        let mut coordinator = IntelligenceCoordinator::new(PolicyMode::Enforce);
        let (plans, decision_before) = coordinator.plan_full(&module, Some(&analysis), None);
        assert!(!plans.is_empty());
        let top_plan = &plans[0];
        let tail_strat = top_plan
            .strategies
            .iter()
            .find(|s| s.id == "SIE-RES-TAIL-CALL-tail_fact")
            .expect("true tail recursion should be verified and present");
        assert_eq!(tail_strat.status(), StrategyStatus::Verified);
        assert!(matches!(decision_before, PolicyDecision::Rejected { .. }));

        // Binding every verified strategy allows Enforce authorization; arbitrary prose stays rejected.
        for s in &top_plan.strategies {
            coordinator.policy_manager.authorize_contract(s).unwrap();
        }
        let (_, decision_after) = coordinator.plan_full(&module, Some(&analysis), None);
        assert_eq!(decision_after, PolicyDecision::Authorized);

        let mut prose = StrategyContract::new(
            "UNTRUSTED-CUSTOM-AGENT",
            "Opaque Unverified Optimization",
            "ExternalAgent",
            StrategyScope::Module,
            50.0,
            "Low",
            "Neutral",
            "Trust me",
        )
        .with_precondition("arbitrary unverified agent prose");
        TrustedPreconditionVerifier::new().verify_strategies(
            std::slice::from_mut(&mut prose),
            &module,
            Some(&analysis),
            None,
        );
        assert_eq!(prose.status(), StrategyStatus::Proposed);
        assert!(coordinator
            .policy_manager
            .authorize_contract(&prose)
            .is_err());
    }

    #[test]
    fn test_planner_conflict_pruning() {
        let s1 = StrategyContract::new(
            "STRAT-A",
            "Inlining",
            "AgentA",
            StrategyScope::Function("foo".to_string()),
            20.0,
            "Low",
            "Neutral",
            "Inline foo",
        )
        .with_conflict("STRAT-B");

        let s2 = StrategyContract::new(
            "STRAT-B",
            "Tail Recursion",
            "AgentB",
            StrategyScope::Function("foo".to_string()),
            15.0,
            "Low",
            "Neutral",
            "Tail recurse foo",
        )
        .with_conflict("STRAT-A");

        let planner = StrategyPlanner::new();
        let plans = planner.plan(vec![s1, s2]);

        assert!(!plans.is_empty());
        let top_strategies = &plans[0].strategies;
        // Conflicting strategy B must have been pruned in favor of higher-speedup strategy A
        assert_eq!(top_strategies.len(), 1);
        assert_eq!(top_strategies[0].id, "STRAT-A");
    }

    #[test]
    fn test_sls_model_evaluation_and_promotion_gate() {
        let baseline = SupervisedEnsembleModel::new_default_baseline("x86_64");
        let mut candidate = baseline.clone();
        candidate.version = "1.1.0-promoted".to_string();

        let mut test_ds = OptimizationDataset::new();
        for i in 0..5 {
            test_ds.append(TrainingRecord {
                feature_schema_version: "1.0.0".to_string(),
                experiment_id: format!("exp_{i}"),
                candidate_digest: format!("cd_{i}"),
                program_digest: format!("prog_{i}"),
                workload_id: format!("w_{i}"),
                features: ProgramFeatures {
                    total_functions: 2,
                    total_instructions: 30,
                    total_allocations: 4,
                    loop_count: 1,
                    call_count: 2,
                },
                target_os: "macos".to_string(),
                target_arch: "x86_64".to_string(),
                candidate_id: format!("c_{i}"),
                strategy_name: "ConstantFolded".to_string(),
                correctness_passed: true,
                compile_time_ms: 20,
                mean_latency_us: 40.0,
                speedup_factor: 1.08,
                binary_size_bytes: 2000,
                sample_count: 5,
                measurement_uncertainty: 0.01,
                is_pareto_optimal: true,
                failure_reason: None,
            });
        }

        let decision = ModelEvaluator::evaluate_for_promotion(&candidate, &baseline, &test_ds);
        match decision {
            PromotionGateDecision::Approved(rep) => {
                assert!(rep.passed_gate);
                assert!(rep.rmse_speedup_pct <= rep.baseline_rmse_speedup_pct * 1.05);
            }
            PromotionGateDecision::Rejected { reason, .. } => {
                panic!("Promotion gate unexpectedly rejected candidate: {reason}");
            }
        }
    }

    #[test]
    fn test_sls_model_rollback_and_revocation() {
        let mut registry = VersionedModelRegistry::new();
        let baseline_version = registry.active_version().to_string();

        let mut new_model = ModelPredictor::new_default_baseline();
        new_model.metadata.version = "2.0.0".to_string();
        new_model.metadata.digest = "digest_v2".to_string();
        new_model.ensemble.version = "2.0.0".to_string();
        new_model.ensemble.digest = "digest_v2".to_string();

        registry
            .register_model(new_model, None)
            .expect("registering approved model should succeed");
        assert_eq!(registry.active_version(), "2.0.0");

        // Rollback to baseline
        assert!(registry.rollback_to(&baseline_version, None).is_ok());
        assert_eq!(registry.active_version(), &baseline_version);

        // Revoke version 2.0.0
        assert!(registry
            .revoke("2.0.0", "Security flaw identified in weights", None)
            .is_ok());

        // Attempting to rollback to a revoked model must fail
        assert!(registry.rollback_to("2.0.0", None).is_err());
    }

    #[test]
    fn test_sls_bounded_inference_and_fallback() {
        let model = ModelPredictor::new_default_baseline();

        // 1. Valid in-distribution request
        let normal_req = InferenceRequest {
            feature_schema_version: "1.0.0".to_string(),
            target_hardware: model.ensemble.target_arch.clone(),
            features: ProgramFeatures {
                total_functions: 3,
                total_instructions: 80,
                total_allocations: 10,
                loop_count: 1,
                call_count: 3,
            },
            candidate_strategies: vec!["EscapePromoted".to_string()],
            max_budget_us: 10_000,
        };
        let resp = model.infer(&normal_req);
        assert!(!resp.is_fallback);
        assert!(!resp.predictions.is_empty());
        assert!(matches!(
            resp.memory_recommendation,
            MemoryDomainRecommendation::Unavailable { .. }
        ));

        // 2. Out-of-distribution (OOD) request triggers conservative fallback
        let ood_req = InferenceRequest {
            feature_schema_version: "1.0.0".to_string(),
            target_hardware: model.ensemble.target_arch.clone(),
            features: ProgramFeatures {
                total_functions: 100,
                total_instructions: 5_000_000, // Massive OOD instruction count
                total_allocations: 10,
                loop_count: 1,
                call_count: 3,
            },
            candidate_strategies: vec!["EscapePromoted".to_string()],
            max_budget_us: 10_000,
        };
        let ood_resp = model.infer(&ood_req);
        assert!(ood_resp.is_fallback);
        assert_eq!(ood_resp.model_origin, "deterministic-analytical-fallback");
        assert!(ood_resp.predictions.iter().all(|prediction| ood_req
            .candidate_strategies
            .contains(&prediction.strategy_name)));
        assert!(matches!(
            ood_resp.memory_recommendation,
            MemoryDomainRecommendation::Unavailable { .. }
        ));
    }

    #[test]
    fn inference_falls_back_for_incompatible_targets_and_filters_candidates() {
        let model = ModelPredictor::new_default_baseline();
        let other_arch = if model.ensemble.target_arch.contains("x86_64") {
            "aarch64"
        } else {
            "x86_64"
        };
        let req = InferenceRequest {
            feature_schema_version: "1.0.0".to_string(),
            target_hardware: other_arch.to_string(),
            features: ProgramFeatures {
                total_functions: 3,
                total_instructions: 80,
                total_allocations: 10,
                loop_count: 1,
                call_count: 3,
            },
            candidate_strategies: vec!["ConstantFolded".to_string()],
            max_budget_us: 10_000,
        };

        let response = model.infer(&req);
        assert!(response.is_fallback);
        assert_eq!(response.predictions.len(), 1);
        assert_eq!(response.predictions[0].strategy_name, "ConstantFolded");

        let mut alias_req = req.clone();
        alias_req.target_hardware = if model.ensemble.target_arch.contains("x86_64") {
            "amd64-unknown-linux-gnu"
        } else if model.ensemble.target_arch.contains("aarch64") {
            "arm64-apple-darwin"
        } else {
            model.ensemble.target_arch.as_str()
        }
        .to_string();
        assert!(
            !model.infer(&alias_req).is_fallback,
            "common architecture aliases should match the model target"
        );

        let mut empty_candidates = alias_req.clone();
        empty_candidates.candidate_strategies.clear();
        let response = model.infer(&empty_candidates);
        assert!(!response.is_fallback);
        assert!(response.predictions.is_empty());

        let mut unknown_target = req.clone();
        unknown_target.target_hardware = "unknown-target".to_string();
        assert!(model.infer(&unknown_target).is_fallback);

        let mut no_candidates = req.clone();
        no_candidates.candidate_strategies.clear();
        let response = model.infer(&no_candidates);
        assert!(response.is_fallback);
        assert!(response.predictions.is_empty());

        let mut unsupported_candidate = req;
        unsupported_candidate.candidate_strategies = vec!["NotImplemented".to_string()];
        let response = model.infer(&unsupported_candidate);
        assert!(response.is_fallback);
        assert!(response.predictions.is_empty());
    }

    #[test]
    fn empty_plan_set_is_not_reported_as_authorized() {
        let module = syntra_sir::ir::SirModule {
            name: "empty".to_string(),
            functions: Vec::new(),
            class_sizes: std::collections::HashMap::new(),
            extern_funcs: Vec::new(),
            ..Default::default()
        };
        let mut coordinator = IntelligenceCoordinator::new(PolicyMode::Approve);
        coordinator.planner.max_candidate_plans = 0;

        let (plans, decision) = coordinator.plan_full(&module, None, None);
        assert!(plans.is_empty());
        assert!(matches!(decision, PolicyDecision::Rejected { .. }));
    }

    #[test]
    fn coordinator_startup_ignores_malformed_and_unvalidated_dataset_records() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time should be after epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "syntra_coordinator_dataset_{}_{}",
            std::process::id(),
            unique
        ));
        std::fs::create_dir_all(&root).expect("temp root should be created");
        let dataset_path = root.join("training_records.jsonl");

        let invalid_lines = [
            r#"{"schema":"1.0.0","digest":"legacy_only","funcs":1,"insts":2,"allocs":0,"loops":0,"calls":0,"cand":"c1","strat":"ConstFold","valid":bad,"compile_ms":1,"latency_us":10,"speedup":1.1,"size":100,"pareto":false,"fail":null}"#,
            r#"{"schema":"2.0.0","exp_id":"e1","cand_digest":"cd1","digest":"d1","workload":"w1","funcs":1,"insts":10,"allocs":0,"loops":0,"calls":0,"os":"macos","arch":"x86_64","cand":"c1","strat":"EscapePromoted","valid":true,"compile_ms":10,"latency_us":50.0,"speedup":1.2,"size":1000,"samples":5,"uncertainty":0.01,"pareto":true,"fail":null}"#,
            r#"{"schema":"1.0.0","exp_id":"e2","cand_digest":"cd2","digest":"d2","workload":"w2","funcs":1,"insts":10,"allocs":0,"loops":0,"calls":0,"os":"macos","arch":"x86_64","cand":"c2","strat":"EscapePromoted","valid":true,"compile_ms":10,"latency_us":50.0,"speedup":999.0,"size":1000,"samples":5,"uncertainty":0.01,"pareto":true,"fail":null}"#,
        ]
        .join("\n");
        std::fs::write(&dataset_path, format!("{invalid_lines}\n"))
            .expect("dataset fixture should be written");

        let registry_path = root.join("missing_registry.json");
        let coordinator =
            IntelligenceCoordinator::from_paths(PolicyMode::Approve, &dataset_path, &registry_path);
        assert_eq!(coordinator.registry.active_version(), "1.0.0");
        assert_eq!(coordinator.registry.list_models().len(), 1);

        // Even with a valid multi-workload dataset, startup training must not auto-approve
        // or silently activate a candidate without held-out evaluation and explicit approval (INT-002).
        let mut valid_records = String::new();
        for idx in 0..4 {
            let rec = TrainingRecord {
                feature_schema_version: "1.0.0".to_string(),
                experiment_id: format!("exp_startup_{idx}"),
                candidate_digest: format!("cd_startup_{idx}"),
                program_digest: format!("prog_startup_{idx}"),
                workload_id: format!("workload_startup_{idx}"),
                features: ProgramFeatures {
                    total_functions: 2,
                    total_instructions: 60,
                    total_allocations: 8,
                    loop_count: 1,
                    call_count: 3,
                },
                target_os: std::env::consts::OS.to_string(),
                target_arch: std::env::consts::ARCH.to_string(),
                candidate_id: format!("cand_{idx}"),
                strategy_name: "EscapePromoted".to_string(),
                correctness_passed: true,
                compile_time_ms: 20,
                mean_latency_us: 40.0,
                speedup_factor: 1.20,
                binary_size_bytes: 2048,
                sample_count: 5,
                measurement_uncertainty: 0.01,
                is_pareto_optimal: true,
                failure_reason: None,
            };
            valid_records.push_str(&rec.to_json_line());
            valid_records.push('\n');
        }
        std::fs::write(&dataset_path, valid_records).expect("valid dataset should write");
        let coordinator_with_valid =
            IntelligenceCoordinator::from_paths(PolicyMode::Approve, &dataset_path, &registry_path);
        assert_eq!(coordinator_with_valid.registry.active_version(), "1.0.0");
        let trained_candidate = coordinator_with_valid
            .registry
            .list_models()
            .into_iter()
            .find(|m| m.version != "1.0.0")
            .expect("startup should register evaluated candidate as inactive");
        assert!(!trained_candidate.is_approved);

        std::fs::remove_dir_all(root).expect("temp root should be cleaned up");
    }

    #[test]
    fn trained_candidate_requires_promotion_gate_and_persists_full_parameters_across_reload() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time should be after epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "syntra_registry_roundtrip_{}_{}",
            std::process::id(),
            unique
        ));
        std::fs::create_dir_all(&root).expect("temp root should be created");
        let registry_path = root.join("models").join("registry.json");
        let audit_path = root.join("models").join("audit.log");

        let mut dataset = OptimizationDataset::new();
        for idx in 0..8 {
            let is_even = idx % 2 == 0;
            dataset.append(TrainingRecord {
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
                compile_time_ms: 30,
                mean_latency_us: 45.0,
                speedup_factor: if is_even { 1.08 } else { 1.09 },
                binary_size_bytes: 4096,
                sample_count: 5,
                measurement_uncertainty: 0.01,
                is_pareto_optimal: true,
                failure_reason: None,
            });
        }

        let (train_set, test_set) = dataset.split_train_test(0.25);
        let candidate =
            ModelPredictor::train_from_dataset(&train_set).expect("training should succeed");
        assert!(
            !candidate.metadata.is_approved,
            "freshly trained candidate must start unapproved"
        );

        let mut registry = VersionedModelRegistry::new();
        registry
            .register_model(candidate.clone(), Some(&audit_path))
            .expect("registering unapproved candidate should succeed");
        assert_eq!(registry.active_version(), "1.0.0");

        let baseline = SupervisedEnsembleModel::new_default_baseline(std::env::consts::ARCH);
        // Empty held-out evaluation must reject promotion and preserve baseline.
        let empty_eval = registry
            .promote_candidate(
                candidate.clone(),
                &baseline,
                &OptimizationDataset::new(),
                Some(&audit_path),
            )
            .expect("promotion gate check should succeed");
        assert!(matches!(empty_eval, PromotionGateDecision::Rejected { .. }));
        assert_eq!(registry.active_version(), "1.0.0");

        // Passing held-out evaluation approves and activates the trained model.
        let approved_eval = registry
            .promote_candidate(candidate, &baseline, &test_set, Some(&audit_path))
            .expect("promotion gate check should succeed");
        assert!(matches!(approved_eval, PromotionGateDecision::Approved(_)));
        let trained_version = registry.active_version().to_string();
        assert_ne!(trained_version, "1.0.0");

        let probe_req = InferenceRequest {
            feature_schema_version: "1.0.0".to_string(),
            target_hardware: std::env::consts::ARCH.to_string(),
            features: ProgramFeatures {
                total_functions: 4,
                total_instructions: 90,
                total_allocations: 12,
                loop_count: 3,
                call_count: 5,
            },
            candidate_strategies: vec![
                "EscapePromoted".to_string(),
                "ConstantFolded".to_string(),
                "AggressiveCombined".to_string(),
            ],
            max_budget_us: 10_000,
        };
        let trained_before = registry
            .get_model(&trained_version)
            .expect("trained model should exist")
            .infer(&probe_req);
        let baseline_before = registry
            .get_model("1.0.0")
            .expect("baseline model should exist")
            .infer(&probe_req);
        assert_ne!(trained_before.predictions, baseline_before.predictions);

        // Persist and reload; exact ensemble weights and predictions must round-trip.
        registry
            .save_registry_manifest(&registry_path)
            .expect("registry save should succeed");
        let mut reloaded = VersionedModelRegistry::load_registry_manifest(&registry_path)
            .expect("registry load should succeed");
        assert_eq!(reloaded.active_version(), trained_version);

        let trained_after = reloaded
            .active_model()
            .expect("active trained model should exist")
            .infer(&probe_req);
        assert_eq!(trained_after.predictions, trained_before.predictions);
        assert_eq!(
            reloaded
                .get_model(&trained_version)
                .expect("trained model should exist")
                .ensemble
                .stumps,
            registry
                .get_model(&trained_version)
                .expect("trained model should exist")
                .ensemble
                .stumps
        );

        // Rollback to baseline and back to trained must preserve exact predictors.
        reloaded
            .rollback_to("1.0.0", Some(&audit_path))
            .expect("rollback to baseline should succeed");
        assert_eq!(
            reloaded
                .active_model()
                .expect("active baseline should exist")
                .infer(&probe_req)
                .predictions,
            baseline_before.predictions
        );
        reloaded
            .rollback_to(&trained_version, Some(&audit_path))
            .expect("rollback to trained should succeed");
        assert_eq!(
            reloaded
                .active_model()
                .expect("active trained should exist")
                .infer(&probe_req)
                .predictions,
            trained_before.predictions
        );

        // Verify tamper detection on registry manifest and audit log.
        let original_manifest =
            std::fs::read_to_string(&registry_path).expect("manifest should be readable");
        let tampered_manifest = original_manifest.replacen(
            "\"base_speedup\":",
            "\"base_speedup\":999.0,\"_ignored\":",
            1,
        );
        std::fs::write(&registry_path, tampered_manifest).expect("tampered manifest should write");
        assert!(
            VersionedModelRegistry::load_registry_manifest(&registry_path).is_err(),
            "tampered weights must fail integrity validation"
        );
        std::fs::write(&registry_path, &original_manifest).expect("restore original manifest");

        // Audit failure must prevent mutating active registry state.
        let blocker = root.join("audit_blocker");
        std::fs::write(&blocker, b"file").expect("blocker should write");
        let bad_audit_path = blocker.join("audit.log");
        assert!(reloaded
            .rollback_to("1.0.0", Some(&bad_audit_path))
            .is_err());
        assert_eq!(reloaded.active_version(), trained_version);

        // Persisting to an unreplaceable target must fail while leaving valid data intact.
        let dir_target = root.join("dir_target");
        std::fs::create_dir(&dir_target).expect("directory target should exist");
        assert!(reloaded.save_registry_manifest(&dir_target).is_err());
        assert!(VersionedModelRegistry::load_registry_manifest(&registry_path).is_ok());

        let reloaded_audit =
            GovernanceAuditLog::load_from_file(&audit_path).expect("audit log should verify");
        assert!(reloaded_audit.verify_chain().is_ok());

        std::fs::remove_dir_all(root).expect("temp root should be cleaned up");
    }
}
