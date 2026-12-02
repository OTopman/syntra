/// Scope of application for an optimization strategy (Specification 04, Section 3)
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum StrategyScope {
    Expression(String),
    Function(String),
    Module,
    RuntimeRegion(String),
}

/// Lifecycle status of an optimization strategy contract
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrategyStatus {
    Proposed,
    Verified,
    Measured,
    Approved,
    Applied,
    Revoked,
}

/// Typed result for one strategy precondition. Agent prose alone is always `Unknown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreconditionResult {
    Satisfied,
    Unsatisfied,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrategyPrecondition {
    pub description: String,
    pub result: PreconditionResult,
}

/// Exact strategy identity authorized by a policy record.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StrategyBinding {
    pub strategy_id: String,
    pub schema_version: u32,
    pub scope: StrategyScope,
}

impl StrategyBinding {
    pub fn for_contract(contract: &StrategyContract) -> Self {
        Self {
            strategy_id: contract.id.clone(),
            schema_version: contract.schema_version,
            scope: contract.scope.clone(),
        }
    }
}

/// A structured optimization strategy contract (Specification 04, Section 3)
#[derive(Debug, Clone, PartialEq)]
pub struct StrategyContract {
    pub id: String,
    pub schema_version: u32,
    pub name: String,
    pub agent_origin: String,
    pub scope: StrategyScope,
    pub preconditions: Vec<StrategyPrecondition>,
    pub safety_obligations: Vec<String>,
    pub estimated_speedup_pct: f64,
    pub compile_cost_estimate: String,
    pub memory_impact: String,
    pub uncertainty_margin_pct: f64,
    pub conflicts_with: Vec<String>,
    status: StrategyStatus,
    pub explanation: String,
}

impl StrategyContract {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: &str,
        name: &str,
        agent: &str,
        scope: StrategyScope,
        speedup: f64,
        compile_cost: &str,
        memory: &str,
        explanation: &str,
    ) -> Self {
        Self {
            id: id.to_string(),
            schema_version: 1,
            name: name.to_string(),
            agent_origin: agent.to_string(),
            scope,
            preconditions: Vec::new(),
            safety_obligations: Vec::new(),
            estimated_speedup_pct: speedup,
            compile_cost_estimate: compile_cost.to_string(),
            memory_impact: memory.to_string(),
            uncertainty_margin_pct: 5.0,
            conflicts_with: Vec::new(),
            status: StrategyStatus::Proposed,
            explanation: explanation.to_string(),
        }
    }

    pub fn with_precondition(mut self, pre: &str) -> Self {
        // Descriptive text is not evidence; policy must treat it as Unknown.
        self.preconditions.push(StrategyPrecondition {
            description: pre.to_string(),
            result: PreconditionResult::Unknown,
        });
        self
    }

    pub fn status(&self) -> StrategyStatus {
        self.status
    }

    pub fn binding(&self) -> StrategyBinding {
        StrategyBinding::for_contract(self)
    }

    pub(crate) fn set_precondition_result_verified(
        &mut self,
        index: usize,
        result: PreconditionResult,
    ) -> Result<(), String> {
        let precondition = self
            .preconditions
            .get_mut(index)
            .ok_or_else(|| format!("No strategy precondition exists at index {index}"))?;
        precondition.result = result;
        Ok(())
    }

    pub(crate) fn mark_verified_internal(&mut self) -> Result<(), String> {
        if self.status != StrategyStatus::Proposed {
            return Err(format!(
                "Only proposed strategies can be verified; current status is {:?}",
                self.status
            ));
        }
        if self
            .preconditions
            .iter()
            .any(|p| p.result != PreconditionResult::Satisfied)
        {
            return Err("All strategy preconditions must be satisfied before verification".into());
        }
        self.status = StrategyStatus::Verified;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn resolve_precondition(
        &mut self,
        index: usize,
        result: PreconditionResult,
    ) -> Result<(), String> {
        self.set_precondition_result_verified(index, result)
    }

    #[cfg(test)]
    pub(crate) fn mark_verified(&mut self) -> Result<(), String> {
        self.mark_verified_internal()
    }

    pub(crate) fn preconditions_satisfied(&self) -> bool {
        self.preconditions
            .iter()
            .all(|p| p.result == PreconditionResult::Satisfied)
    }

    pub fn with_safety_obligation(mut self, ob: &str) -> Self {
        self.safety_obligations.push(ob.to_string());
        self
    }

    pub fn with_conflict(mut self, conflict_id: &str) -> Self {
        self.conflicts_with.push(conflict_id.to_string());
        self
    }

    pub fn with_uncertainty(mut self, margin: f64) -> Self {
        self.uncertainty_margin_pct = margin;
        self
    }
}
