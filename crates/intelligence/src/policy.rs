use crate::planner::CompositePlan;
use crate::strategy::{PreconditionResult, StrategyBinding, StrategyContract, StrategyStatus};
use std::collections::{HashMap, HashSet};

/// Developer control modes governing autonomous optimization (Specification 04, Section 5)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicyMode {
    /// Analysis and recommendations only (read-only)
    Observe,
    /// Isolated benchmark execution without modifying production build
    Experiment,
    /// Exact strategy binding approval required before application
    Approve,
    /// Apply verified strategies only when an exact policy binding exists
    Enforce,
}

/// Verdict returned by the Policy Manager
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyDecision {
    Authorized,
    RequiresApproval { reason: String },
    Rejected { reason: String },
}

/// Developer policy for strategy authorization.
#[derive(Debug, Clone)]
pub struct PolicyManager {
    pub mode: PolicyMode,
    pub max_compile_time_ms: u64,
    pub max_memory_overhead_pct: f64,
    policy_version: u64,
    authorized_bindings: HashMap<StrategyBinding, u64>,
    forbidden_strategies: HashSet<String>,
}

impl Default for PolicyManager {
    fn default() -> Self {
        Self {
            mode: PolicyMode::Approve,
            max_compile_time_ms: 10_000,
            max_memory_overhead_pct: 25.0,
            policy_version: 1,
            authorized_bindings: HashMap::new(),
            forbidden_strategies: HashSet::new(),
        }
    }
}

impl PolicyManager {
    pub fn new(mode: PolicyMode) -> Self {
        Self {
            mode,
            ..Default::default()
        }
    }

    pub fn policy_version(&self) -> u64 {
        self.policy_version
    }

    /// Advance the policy version and invalidate approvals from earlier versions.
    pub fn advance_policy_version(&mut self) -> Result<u64, String> {
        self.policy_version = self
            .policy_version
            .checked_add(1)
            .ok_or_else(|| "Policy version overflow".to_string())?;
        self.authorized_bindings.clear();
        Ok(self.policy_version)
    }

    /// Record approval for a verified strategy's exact ID, schema version, and scope.
    pub fn authorize_contract(&mut self, contract: &StrategyContract) -> Result<(), String> {
        if contract.status() != StrategyStatus::Verified {
            return Err("Only verified strategies can receive a policy approval".into());
        }
        if !contract.preconditions_satisfied() {
            return Err("All strategy preconditions must be satisfied before approval".into());
        }
        if !contract.has_valid_verification_digest() {
            return Err("Strategy contract failed verification integrity check".into());
        }
        self.authorized_bindings
            .insert(contract.binding(), self.policy_version);
        Ok(())
    }

    /// Reject all versions and scopes of a strategy ID.
    pub fn forbid_strategy(&mut self, strategy_id: impl Into<String>) {
        self.forbidden_strategies.insert(strategy_id.into());
    }

    /// Authorize or reject a composite optimization plan.
    pub fn evaluate_plan(&self, plan: &CompositePlan) -> PolicyDecision {
        for strategy in &plan.strategies {
            if self.forbidden_strategies.contains(&strategy.id) {
                return PolicyDecision::Rejected {
                    reason: format!(
                        "Strategy '{}' is explicitly forbidden by developer policy.",
                        strategy.id
                    ),
                };
            }

            if let Some(precondition) = strategy
                .preconditions
                .iter()
                .find(|p| p.result != PreconditionResult::Satisfied)
            {
                return PolicyDecision::Rejected {
                    reason: format!(
                        "Strategy '{}' has an unresolved or unsatisfied precondition: {} [{:?}]",
                        strategy.id, precondition.description, precondition.result
                    ),
                };
            }

            if !matches!(
                strategy.status(),
                StrategyStatus::Verified | StrategyStatus::Measured
            ) {
                return PolicyDecision::Rejected {
                    reason: format!(
                        "Strategy '{}' must be verified before policy authorization (status: {:?})",
                        strategy.id,
                        strategy.status()
                    ),
                };
            }
            if !strategy.has_valid_verification_digest() {
                return PolicyDecision::Rejected {
                    reason: format!(
                        "Strategy '{}' failed post-verification integrity check.",
                        strategy.id
                    ),
                };
            }
        }

        match self.mode {
            PolicyMode::Observe => PolicyDecision::Rejected {
                reason: "Policy mode is 'Observe' (recommendations only; application disabled)."
                    .to_string(),
            },
            PolicyMode::Experiment => PolicyDecision::Authorized,
            PolicyMode::Approve => {
                let unapproved: Vec<_> = plan
                    .strategies
                    .iter()
                    .filter(|s| {
                        self.authorized_bindings.get(&s.binding()) != Some(&self.policy_version)
                    })
                    .map(|s| format!("{} v{} {:?}", s.id, s.schema_version, s.scope))
                    .collect();

                if unapproved.is_empty() {
                    PolicyDecision::Authorized
                } else {
                    PolicyDecision::RequiresApproval {
                        reason: format!(
                            "Policy mode 'Approve' requires approval for exact strategy bindings: {}",
                            unapproved.join(", ")
                        ),
                    }
                }
            }
            PolicyMode::Enforce => {
                let unbound: Vec<_> = plan
                    .strategies
                    .iter()
                    .filter(|s| {
                        self.authorized_bindings.get(&s.binding()) != Some(&self.policy_version)
                    })
                    .map(|s| format!("{} v{} {:?}", s.id, s.schema_version, s.scope))
                    .collect();

                if unbound.is_empty() {
                    PolicyDecision::Authorized
                } else {
                    PolicyDecision::Rejected {
                        reason: format!(
                            "Policy mode 'Enforce' rejected strategies without exact policy bindings: {}",
                            unbound.join(", ")
                        ),
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strategy::{StrategyContract, StrategyScope};

    fn proposal() -> StrategyContract {
        StrategyContract::new(
            "SIE-TEST-FOLD",
            "Test fold",
            "TestAgent",
            StrategyScope::Function("main".to_string()),
            1.0,
            "low",
            "neutral",
            "test strategy",
        )
    }

    fn plan(strategy: StrategyContract) -> CompositePlan {
        CompositePlan {
            plan_id: "test-plan".into(),
            strategies: vec![strategy],
            composite_speedup_pct: 1.0,
            compile_cost_rating: "low",
            memory_impact_rating: "neutral",
            pareto_rank: 1,
        }
    }

    fn verified(mut strategy: StrategyContract) -> StrategyContract {
        for index in 0..strategy.preconditions.len() {
            strategy
                .resolve_precondition(index, PreconditionResult::Satisfied)
                .expect("precondition index should exist");
        }
        strategy
            .mark_verified()
            .expect("satisfied test strategy should verify");
        strategy
    }

    #[test]
    fn proposed_contract_is_never_authorized_by_an_id_binding() {
        let strategy = proposal();
        let mut manager = PolicyManager::new(PolicyMode::Enforce);
        manager
            .authorized_bindings
            .insert(strategy.binding(), manager.policy_version);

        assert!(matches!(
            manager.evaluate_plan(&plan(strategy)),
            PolicyDecision::Rejected { .. }
        ));
    }

    #[test]
    fn unknown_and_false_preconditions_fail_closed() {
        let manager = PolicyManager::new(PolicyMode::Experiment);
        let mut unknown = proposal().with_precondition("typed proof required");
        assert!(unknown.mark_verified().is_err());
        assert!(matches!(
            manager.evaluate_plan(&plan(unknown.clone())),
            PolicyDecision::Rejected { .. }
        ));

        unknown
            .resolve_precondition(0, PreconditionResult::Unsatisfied)
            .expect("precondition index should exist");
        assert!(matches!(
            manager.evaluate_plan(&plan(unknown)),
            PolicyDecision::Rejected { .. }
        ));
    }

    #[test]
    fn approval_is_bound_to_verified_schema_and_exact_scope() {
        let strategy = verified(proposal());
        let mut manager = PolicyManager::new(PolicyMode::Approve);
        assert!(matches!(
            manager.evaluate_plan(&plan(strategy.clone())),
            PolicyDecision::RequiresApproval { .. }
        ));
        manager.authorize_contract(&strategy).unwrap();
        assert_eq!(
            manager.evaluate_plan(&plan(strategy.clone())),
            PolicyDecision::Authorized
        );

        let mut changed_version = proposal();
        changed_version.schema_version += 1;
        let changed_version = verified(changed_version);
        assert!(matches!(
            manager.evaluate_plan(&plan(changed_version)),
            PolicyDecision::RequiresApproval { .. }
        ));

        let mut changed_scope = proposal();
        changed_scope.scope = StrategyScope::Function("other".to_string());
        let changed_scope = verified(changed_scope);
        assert!(matches!(
            manager.evaluate_plan(&plan(changed_scope)),
            PolicyDecision::RequiresApproval { .. }
        ));

        // Mutating a verified contract in place fails the integrity digest and rejects fail-closed.
        let mut tampered = verified(proposal());
        tampered.scope = StrategyScope::Function("other".to_string());
        assert!(manager.authorize_contract(&tampered).is_err());
        assert!(matches!(
            manager.evaluate_plan(&plan(tampered)),
            PolicyDecision::Rejected { .. }
        ));
    }

    #[test]
    fn enforce_requires_an_exact_approval_binding() {
        let strategy = verified(proposal());
        let mut manager = PolicyManager::new(PolicyMode::Enforce);
        assert!(matches!(
            manager.evaluate_plan(&plan(strategy.clone())),
            PolicyDecision::Rejected { .. }
        ));
        manager.authorize_contract(&strategy).unwrap();
        assert_eq!(
            manager.evaluate_plan(&plan(strategy)),
            PolicyDecision::Authorized
        );
    }

    #[test]
    fn advancing_policy_version_invalidates_prior_authorizations() {
        let strategy = verified(proposal());
        let mut manager = PolicyManager::new(PolicyMode::Enforce);
        manager.authorize_contract(&strategy).unwrap();
        assert_eq!(
            manager.evaluate_plan(&plan(strategy.clone())),
            PolicyDecision::Authorized
        );

        assert_eq!(manager.advance_policy_version(), Ok(2));
        assert!(matches!(
            manager.evaluate_plan(&plan(strategy)),
            PolicyDecision::Rejected { .. }
        ));
    }
}
