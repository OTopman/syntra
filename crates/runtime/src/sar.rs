use crate::code_cache::{CodeCache, CodeCacheEntry, SpecialisationIdentity};
use crate::deopt::{ContinuationFrame, DeoptManager, DeoptReason};
use crate::guards::{DynamicGuard, GuardEvaluationResult, GuardManager, TypeTag};
use crate::jit::CompiledJitFunction;
use crate::value::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use syntra_syntax::ast::FunctionDecl;

/// Actions taken by the Self-Adapting Runtime (SAR) Engine
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdaptationAction {
    Maintain,
    ScaleWorkers {
        target_workers: usize,
        reason: String,
    },
    AdjustMemoryPacing {
        recycle_frequency_ops: u64,
        reason: String,
    },
    ThrottleThroughput {
        delay_micros: u64,
        reason: String,
    },
    SpecialisationActivated {
        function: String,
        strategy_id: String,
        code_bytes: usize,
    },
    SpecialisationUnavailable {
        function: String,
        reason: String,
    },
    Deoptimise {
        function: String,
        fallback_reason: String,
    },
    RetireSpecialisation {
        function: String,
        reason: String,
    },
}

/// Dynamic resource metrics collected by SAR
#[derive(Debug, Clone)]
pub struct SarTelemetry {
    pub active_tasks: usize,
    pub queued_tasks: usize,
    pub allocated_bytes: u64,
    pub allocation_limit_bytes: u64,
    pub total_ops: u64,
    pub last_tick: Instant,
}

impl Default for SarTelemetry {
    fn default() -> Self {
        Self {
            active_tasks: 1,
            queued_tasks: 0,
            allocated_bytes: 0,
            allocation_limit_bytes: 1024 * 1024 * 1024, // 1 GB default limit
            total_ops: 0,
            last_tick: Instant::now(),
        }
    }
}

/// Request for background compilation without blocking live execution (Specification 06, RUN-021)
#[derive(Debug, Clone)]
pub struct SpecialisationRequest {
    pub function_name: String,
    pub strategy_id: String,
    pub sir_digest: String,
    pub estimated_speedup_pct: f64,
    pub guards: Vec<DynamicGuard>,
}

/// Self-Adapting Runtime (SAR) Engine (Specification 06 & Specification 10 Phase 8)
#[derive(Debug)]
pub struct SarEngine {
    pub enabled: bool,
    pub telemetry: SarTelemetry,
    pub code_cache: CodeCache,
    specialisation_guards: HashMap<SpecialisationIdentity, GuardManager>,
    compiled_jits: HashMap<SpecialisationIdentity, CompiledJitFunction>,
    jit_by_function: HashMap<String, SpecialisationIdentity>,
    jit_by_digest_key: HashMap<String, SpecialisationIdentity>,
    hot_call_counts: HashMap<String, u64>,
    failed_jit_functions: HashSet<String>,
    pub deopt_manager: DeoptManager,
    pub background_queue: VecDeque<SpecialisationRequest>,
    pub history: Vec<AdaptationAction>,
    pub max_workers: usize,
    pub min_workers: usize,
    pub current_workers: usize,
    pub recycle_pacing_ops: u64,
}

fn value_type_tag(value: &Value) -> Option<TypeTag> {
    match value {
        Value::Int(_) => Some(TypeTag::Int),
        Value::Float(_) => Some(TypeTag::Float),
        Value::Bool(_) => Some(TypeTag::Bool),
        Value::String(_) => Some(TypeTag::String),
        Value::Object(_) => Some(TypeTag::Object),
        Value::Array(_) => Some(TypeTag::Array),
        Value::Map(_) => Some(TypeTag::Map),
        Value::Void => Some(TypeTag::Null),
        _ => None,
    }
}

impl Default for SarEngine {
    fn default() -> Self {
        let cpus = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        Self {
            enabled: false, // RUN-020: Disabled by default
            telemetry: SarTelemetry::default(),
            code_cache: CodeCache::new(64, 32 * 1024 * 1024), // 64 entries, 32MB max
            specialisation_guards: HashMap::new(),
            compiled_jits: HashMap::new(),
            jit_by_function: HashMap::new(),
            jit_by_digest_key: HashMap::new(),
            hot_call_counts: HashMap::new(),
            failed_jit_functions: HashSet::new(),
            deopt_manager: DeoptManager::new(3),
            background_queue: VecDeque::new(),
            history: Vec::new(),
            max_workers: cpus * 2,
            min_workers: 1,
            current_workers: cpus,
            recycle_pacing_ops: 10_000,
        }
    }
}

impl SarEngine {
    const MAX_PENDING_SPECIALISATIONS: usize = 256;

    pub fn new() -> Self {
        Self::default()
    }

    /// Construct an active engine explicitly permitted by policy or CLI flag (--sar)
    pub fn new_active() -> Self {
        Self {
            enabled: true,
            ..Default::default()
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Record task arrival or queue update
    pub fn record_task_queue(&mut self, active: usize, queued: usize) {
        self.telemetry.active_tasks = active;
        self.telemetry.queued_tasks = queued;
    }

    /// Record memory allocation tick
    pub fn record_allocation(&mut self, bytes: u64) {
        self.telemetry.allocated_bytes = self.telemetry.allocated_bytes.saturating_add(bytes);
        self.telemetry.total_ops = self.telemetry.total_ops.saturating_add(1);
    }

    /// Record memory release tick
    pub fn record_deallocation(&mut self, bytes: u64) {
        self.telemetry.allocated_bytes = self.telemetry.allocated_bytes.saturating_sub(bytes);
    }

    /// Submits a candidate specialization for asynchronous compilation (RUN-021)
    pub fn request_specialisation(&mut self, req: SpecialisationRequest) -> bool {
        if !self.enabled
            || self.deopt_manager.is_blacklisted(&req.function_name)
            || !req.estimated_speedup_pct.is_finite()
            || req.estimated_speedup_pct <= 0.0
            || self.background_queue.len() >= Self::MAX_PENDING_SPECIALISATIONS
            || self.background_queue.try_reserve(1).is_err()
        {
            return false;
        }
        self.background_queue.push_back(req);
        true
    }

    /// Rejects queued requests until a compiler supplies a built and validated artifact.
    pub fn poll_background_compilation(&mut self) -> Option<AdaptationAction> {
        if !self.enabled || self.background_queue.is_empty() {
            return None;
        }

        let req = self.background_queue.pop_front()?;
        let action = AdaptationAction::SpecialisationUnavailable {
            function: req.function_name.clone(),
            reason: "no compiled artifact with successful validation was supplied".to_string(),
        };
        self.history.push(action.clone());
        Some(action)
    }

    /// Verifies guards before entering specialized code; triggers deopt on assumption violation (RUN-022, RUN-023)
    pub fn verify_call_guards(
        &mut self,
        identity: &SpecialisationIdentity,
        receiver_class: Option<&str>,
        args: &[Value],
        resume_pc: usize,
    ) -> Result<(), DeoptReason> {
        if !self.enabled {
            return Ok(());
        }
        if !self.code_cache.contains_active(identity) {
            return Ok(());
        }
        let Some(manager) = self.specialisation_guards.get(identity).cloned() else {
            let reason = DeoptReason::GuardViolation(
                "active specialization has no registered guard set".to_string(),
            );
            self.trigger_deopt(
                &identity.function_name,
                &identity.strategy_id,
                reason.clone(),
                resume_pc,
            );
            return Err(reason);
        };

        for guard in manager.guards() {
            let result = match guard {
                DynamicGuard::TypeGuard {
                    param_idx,
                    expected_tag: _,
                } => manager.check_type(*param_idx, args.get(*param_idx).and_then(value_type_tag)),
                DynamicGuard::RangeGuard { param_idx, .. } => match args.get(*param_idx) {
                    Some(Value::Int(value)) => manager.check_range(*param_idx, *value),
                    Some(value) => GuardEvaluationResult::Violated {
                        guard: guard.clone(),
                        observed_value: format!("expected int, received {value:?}"),
                    },
                    None => GuardEvaluationResult::Violated {
                        guard: guard.clone(),
                        observed_value: "missing argument".to_string(),
                    },
                },
                DynamicGuard::NonNullGuard { param_idx } => manager.check_non_null(
                    *param_idx,
                    args.get(*param_idx)
                        .map(|value| matches!(value, Value::Void))
                        .unwrap_or(true),
                ),
                DynamicGuard::MonomorphicReceiverGuard { .. } => match receiver_class {
                    Some(class_name) => manager.check_receiver(class_name),
                    None => GuardEvaluationResult::Violated {
                        guard: guard.clone(),
                        observed_value: "missing receiver".to_string(),
                    },
                },
                DynamicGuard::LoopBoundGuard { .. } | DynamicGuard::InvariantGuard { .. } => {
                    GuardEvaluationResult::Violated {
                        guard: guard.clone(),
                        observed_value: "guard kind is not evaluable at function entry".to_string(),
                    }
                }
            };
            if let GuardEvaluationResult::Violated {
                guard,
                observed_value,
            } = result
            {
                let reason = DeoptReason::GuardViolation(format!(
                    "Guard {guard:?} violated with value '{observed_value}'"
                ));
                self.trigger_deopt(
                    &identity.function_name,
                    &identity.strategy_id,
                    reason.clone(),
                    resume_pc,
                );
                return Err(reason);
            }
        }

        Ok(())
    }

    /// Triggers deoptimization, reconstructs continuation frame, and handles retirement
    pub fn trigger_deopt(
        &mut self,
        function: &str,
        strategy: &str,
        reason: DeoptReason,
        resume_pc: usize,
    ) {
        let frame = ContinuationFrame::new(function, resume_pc);
        let should_retire =
            self.deopt_manager
                .trigger_deopt(function, strategy, reason.clone(), frame);

        let deopt_action = AdaptationAction::Deoptimise {
            function: function.to_string(),
            fallback_reason: reason.to_string(),
        };
        self.history.push(deopt_action);

        if should_retire {
            if let Some((base_name, sir_digest)) = function.split_once("::") {
                self.code_cache
                    .retire_function_digest_strategy(base_name, sir_digest, strategy);
                self.specialisation_guards.retain(|identity, _| {
                    identity.function_name != base_name
                        || identity.sir_digest != sir_digest
                        || identity.strategy_id != strategy
                });
                self.compiled_jits.retain(|identity, _| {
                    identity.function_name != base_name
                        || identity.sir_digest != sir_digest
                        || identity.strategy_id != strategy
                });
                self.jit_by_function.retain(|_, identity| {
                    identity.function_name != base_name
                        || identity.sir_digest != sir_digest
                        || identity.strategy_id != strategy
                });
                self.jit_by_digest_key.retain(|_, identity| {
                    identity.function_name != base_name
                        || identity.sir_digest != sir_digest
                        || identity.strategy_id != strategy
                });
            } else {
                self.code_cache.retire_function_strategy(function, strategy);
                self.specialisation_guards.retain(|identity, _| {
                    identity.function_name != function || identity.strategy_id != strategy
                });
                self.compiled_jits.retain(|identity, _| {
                    identity.function_name != function || identity.strategy_id != strategy
                });
                self.jit_by_function.retain(|_, identity| {
                    identity.function_name != function || identity.strategy_id != strategy
                });
                self.jit_by_digest_key.retain(|_, identity| {
                    identity.function_name != function || identity.strategy_id != strategy
                });
            }
            let retire_action = AdaptationAction::RetireSpecialisation {
                function: function.to_string(),
                reason: "Repeated deopts triggered anti-thrashing retirement".to_string(),
            };
            self.history.push(retire_action);
        }
    }

    /// Injects a simulated fault to verify safe recovery and baseline fallback (Phase 8 Gate)
    pub fn inject_fault(&mut self, function: &str, strategy: &str) {
        self.trigger_deopt(function, strategy, DeoptReason::SimulatedFaultInjection, 0);
    }

    pub fn install_compiled_jit(&mut self, compiled: CompiledJitFunction) -> Result<(), String> {
        if !self.enabled {
            return Err("SAR engine is disabled".to_string());
        }
        let identity = compiled.identity.clone();
        let digest_key = format!("{}::{}", identity.function_name, identity.sir_digest);
        if self.deopt_manager.is_blacklisted(&identity.function_name)
            || self.deopt_manager.is_blacklisted(&digest_key)
        {
            return Err(format!(
                "Function '{}' is blacklisted due to prior deoptimizations",
                identity.function_name
            ));
        }
        let code_bytes = compiled.code_size_bytes;
        let guards = compiled.guards.clone();
        let evicted = self
            .code_cache
            .insert(CodeCacheEntry::new(identity.clone(), code_bytes))
            .map_err(|e| format!("CodeCache insert failed: {e:?}"))?;
        for evicted_id in evicted {
            self.compiled_jits.remove(&evicted_id);
            self.specialisation_guards.remove(&evicted_id);
            self.jit_by_function
                .retain(|_, active| active != &evicted_id);
            self.jit_by_digest_key
                .retain(|_, active| active != &evicted_id);
        }
        self.specialisation_guards
            .insert(identity.clone(), GuardManager::with_guards(guards));
        self.jit_by_function
            .insert(identity.function_name.clone(), identity.clone());
        self.jit_by_digest_key.insert(digest_key, identity.clone());
        self.compiled_jits.insert(identity.clone(), compiled);
        self.history
            .push(AdaptationAction::SpecialisationActivated {
                function: identity.function_name,
                strategy_id: identity.strategy_id,
                code_bytes,
            });
        Ok(())
    }

    /// Compiles hot pure/scalar functions on demand via Cranelift JIT and executes
    /// guard-checked native machine code with automatic deopt fallback.
    pub fn execute_or_specialise(&mut self, func: &FunctionDecl, args: &[Value]) -> Option<Value> {
        if !self.enabled || func.name == "main" || args.len() != func.params.len() {
            return None;
        }
        let fn_key = crate::jit::ast_function_key(func);
        if self.deopt_manager.is_blacklisted(&fn_key)
            || self.deopt_manager.is_blacklisted(&func.name)
        {
            return None;
        }
        self.telemetry.total_ops = self.telemetry.total_ops.saturating_add(1);
        let calls = self.hot_call_counts.entry(fn_key.clone()).or_insert(0);
        *calls = calls.saturating_add(1);
        let call_count = *calls;

        let active_id = self
            .jit_by_digest_key
            .get(&fn_key)
            .filter(|id| self.code_cache.contains_active(id))
            .cloned();

        let id = if let Some(id) = active_id {
            id
        } else if call_count >= 4 && !self.failed_jit_functions.contains(&fn_key) {
            if let Some(compiled) = crate::jit::try_compile_function(func) {
                let id = compiled.identity.clone();
                if self.install_compiled_jit(compiled).is_err() {
                    self.failed_jit_functions.insert(fn_key);
                    return None;
                }
                id
            } else {
                self.failed_jit_functions.insert(fn_key);
                return None;
            }
        } else {
            return None;
        };

        if self.verify_call_guards(&id, None, args, 0).is_err() {
            return None;
        }

        let _ = self.code_cache.lookup(&id);
        let jit = self.compiled_jits.get(&id).cloned()?;
        let _ = self.code_cache.pin(&id);
        let result = jit.execute(args);
        self.code_cache.unpin(&id);

        if result.is_none() {
            self.trigger_deopt(
                &fn_key,
                &id.strategy_id,
                DeoptReason::GuardViolation("runtime arithmetic guard deopt".to_string()),
                0,
            );
        }
        result
    }

    /// Thread-safe shared helper that releases the SAR lock around Cranelift JIT compilation
    /// and native execution so concurrent/recursive calls never deadlock on the SAR mutex.
    pub fn execute_or_specialise_shared(
        sar: &Arc<Mutex<Self>>,
        func: &FunctionDecl,
        args: &[Value],
    ) -> Option<Value> {
        if func.name == "main" || args.len() != func.params.len() {
            return None;
        }
        let fn_key = crate::jit::ast_function_key(func);

        enum DispatchPlan {
            Execute(SpecialisationIdentity, Box<CompiledJitFunction>),
            Compile,
        }

        let plan = {
            let mut guard = sar.lock().ok()?;
            if !guard.enabled
                || guard.deopt_manager.is_blacklisted(&fn_key)
                || guard.deopt_manager.is_blacklisted(&func.name)
            {
                return None;
            }
            guard.telemetry.total_ops = guard.telemetry.total_ops.saturating_add(1);
            let calls = guard.hot_call_counts.entry(fn_key.clone()).or_insert(0);
            *calls = calls.saturating_add(1);
            let call_count = *calls;

            let active_id = guard
                .jit_by_digest_key
                .get(&fn_key)
                .filter(|id| guard.code_cache.contains_active(id))
                .cloned();

            if let Some(id) = active_id {
                if guard.verify_call_guards(&id, None, args, 0).is_err() {
                    return None;
                }
                let _ = guard.code_cache.lookup(&id);
                let jit = guard.compiled_jits.get(&id).cloned()?;
                if guard.code_cache.pin(&id).is_err() {
                    return None;
                }
                DispatchPlan::Execute(id, Box::new(jit))
            } else if call_count >= 4 && !guard.failed_jit_functions.contains(&fn_key) {
                DispatchPlan::Compile
            } else {
                return None;
            }
        };

        let (id, jit) = match plan {
            DispatchPlan::Execute(id, jit) => (id, *jit),
            DispatchPlan::Compile => {
                let compiled = crate::jit::try_compile_function(func);
                let mut guard = sar.lock().ok()?;
                if !guard.enabled
                    || guard.deopt_manager.is_blacklisted(&fn_key)
                    || guard.deopt_manager.is_blacklisted(&func.name)
                {
                    return None;
                }
                let id = if let Some(existing_id) = guard
                    .jit_by_digest_key
                    .get(&fn_key)
                    .filter(|id| guard.code_cache.contains_active(id))
                    .cloned()
                {
                    existing_id
                } else if let Some(compiled) = compiled {
                    let new_id = compiled.identity.clone();
                    if guard.install_compiled_jit(compiled).is_err() {
                        guard.failed_jit_functions.insert(fn_key);
                        return None;
                    }
                    new_id
                } else {
                    guard.failed_jit_functions.insert(fn_key);
                    return None;
                };

                if guard.verify_call_guards(&id, None, args, 0).is_err() {
                    return None;
                }
                let _ = guard.code_cache.lookup(&id);
                let jit = guard.compiled_jits.get(&id).cloned()?;
                if guard.code_cache.pin(&id).is_err() {
                    return None;
                }
                (id, jit)
            }
        };

        let result = jit.execute(args);
        if let Ok(mut guard) = sar.lock() {
            guard.code_cache.unpin(&id);
            if result.is_none() {
                guard.trigger_deopt(
                    &fn_key,
                    &id.strategy_id,
                    DeoptReason::GuardViolation("runtime arithmetic guard deopt".to_string()),
                    0,
                );
            }
        }
        result
    }

    /// Evaluates current telemetry against safety and performance bounds
    pub fn evaluate(&mut self) -> AdaptationAction {
        if !self.enabled {
            return AdaptationAction::Maintain;
        }

        // 1. Process any pending background compilation
        if let Some(action) = self.poll_background_compilation() {
            return action;
        }

        // 2. Memory Pressure Governor: Check if approaching watermark (85% of limit)
        let usage_ratio = if self.telemetry.allocation_limit_bytes > 0 {
            self.telemetry.allocated_bytes as f64 / self.telemetry.allocation_limit_bytes as f64
        } else {
            0.0
        };

        if usage_ratio > 0.85 {
            let action = AdaptationAction::AdjustMemoryPacing {
                recycle_frequency_ops: 1_000, // Accelerate recycling 10x
                reason: format!(
                    "High memory watermark detected ({:.1}% used)",
                    usage_ratio * 100.0
                ),
            };
            self.history.push(action.clone());
            self.recycle_pacing_ops = 1_000;
            return action;
        }

        // 3. Thread Pool Governor: Adapt worker count to queue depth
        if self.telemetry.queued_tasks > self.current_workers
            && self.current_workers < self.max_workers
        {
            let target = (self.current_workers + 2).min(self.max_workers);
            let action = AdaptationAction::ScaleWorkers {
                target_workers: target,
                reason: format!(
                    "Queued tasks ({}) exceed active workers ({})",
                    self.telemetry.queued_tasks, self.current_workers
                ),
            };
            self.history.push(action.clone());
            self.current_workers = target;
            return action;
        } else if self.telemetry.queued_tasks == 0
            && self.telemetry.active_tasks < self.current_workers / 2
            && self.current_workers > self.min_workers
        {
            let target = (self.current_workers / 2).max(self.min_workers);
            let action = AdaptationAction::ScaleWorkers {
                target_workers: target,
                reason: "Idle worker pool reduction (idle load detected)".to_string(),
            };
            self.history.push(action.clone());
            self.current_workers = target;
            return action;
        }

        AdaptationAction::Maintain
    }

    /// Format summary of runtime adaptation decisions
    pub fn report_summary(&self) -> String {
        let mut s = String::new();
        s.push_str("=== Syntra Self-Adapting Runtime (SAR) Report ===\n");
        s.push_str(&format!(
            "  Status:           {}\n",
            if self.enabled {
                "Active (governed)"
            } else {
                "Disabled"
            }
        ));
        s.push_str(&format!(
            "  Worker Pool:      {} workers (min: {}, max: {})\n",
            self.current_workers, self.min_workers, self.max_workers
        ));
        s.push_str(&format!(
            "  Heap Allocated:   {} KB\n",
            self.telemetry.allocated_bytes / 1024
        ));
        s.push_str(&format!(
            "  Recycle Pacing:   Every {} ops\n",
            self.recycle_pacing_ops
        ));
        s.push_str(&format!(
            "  Code Cache:       {} entries ({} bytes)\n",
            self.code_cache.len(),
            self.code_cache.current_memory()
        ));
        s.push_str(&format!(
            "  Deopt Events:     {}\n",
            self.deopt_manager.events().len()
        ));
        s.push_str(&format!("  Adaptation Steps: {}\n", self.history.len()));
        for (i, action) in self.history.iter().enumerate() {
            s.push_str(&format!("    [{}] {:?}\n", i + 1, action));
        }
        s
    }
}

pub type SharedSarEngine = Arc<Mutex<SarEngine>>;

pub fn create_sar_engine() -> (SarEngine, SharedSarEngine) {
    let engine = SarEngine::new_active();
    let shared = Arc::new(Mutex::new(SarEngine::new_active()));
    (engine, shared)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code_cache::CodeCacheEntry;

    #[test]
    fn test_sar_disabled_by_default_run020() {
        let mut sar = SarEngine::new();
        assert!(
            !sar.is_enabled(),
            "RUN-020: Adaptation MUST be disabled by default"
        );

        sar.record_task_queue(1, 100);
        let action = sar.evaluate();
        assert_eq!(
            action,
            AdaptationAction::Maintain,
            "Disabled SAR engine must not adapt"
        );
    }

    #[test]
    fn test_sar_memory_pressure_adaptation() {
        let mut sar = SarEngine::new_active();
        sar.telemetry.allocation_limit_bytes = 1_000_000;
        sar.record_allocation(900_000); // 90% allocation

        let action = sar.evaluate();
        match action {
            AdaptationAction::AdjustMemoryPacing {
                recycle_frequency_ops,
                reason,
            } => {
                assert_eq!(recycle_frequency_ops, 1_000);
                assert!(reason.contains("High memory watermark"));
            }
            other => panic!("Expected AdjustMemoryPacing, got {other:?}"),
        }
    }

    #[test]
    fn test_sar_worker_scale_up_and_down() {
        let mut sar = SarEngine::new_active();
        sar.current_workers = 4;
        sar.max_workers = 16;
        sar.min_workers = 2;

        // Queue heavy load
        sar.record_task_queue(4, 10);
        let action = sar.evaluate();
        assert!(matches!(
            action,
            AdaptationAction::ScaleWorkers {
                target_workers: 6,
                ..
            }
        ));

        // Idle load
        sar.record_task_queue(1, 0);
        let action2 = sar.evaluate();
        assert!(matches!(
            action2,
            AdaptationAction::ScaleWorkers {
                target_workers: 3,
                ..
            }
        ));
    }

    #[test]
    fn test_sar_background_compilation_and_guard_deopt_loop() {
        let mut sar = SarEngine::new_active();

        // 1. Background compilation request
        let guards = vec![
            DynamicGuard::RangeGuard {
                param_idx: 0,
                min_val: 0,
                max_val: 50_000,
            },
            DynamicGuard::MonomorphicReceiverGuard {
                expected_class: "CorporateTax".to_string(),
            },
        ];
        sar.request_specialisation(SpecialisationRequest {
            function_name: "calculate_tax".to_string(),
            strategy_id: "VectorizedTax".to_string(),
            sir_digest: "sir_hash_tax".to_string(),
            estimated_speedup_pct: 25.0,
            guards: guards.clone(),
        });

        // 2. Without a compiler artifact, polling must not report activation.
        let action = sar.evaluate();
        assert!(matches!(
            action,
            AdaptationAction::SpecialisationUnavailable { .. }
        ));
        assert_eq!(sar.code_cache.len(), 0);

        // Set up a cache identity to exercise function-scoped guards.
        let guard_fingerprint = GuardManager::with_guards(guards.clone()).fingerprint();
        let identity = SpecialisationIdentity::new(
            "calculate_tax",
            "VectorizedTax",
            "sir_hash_tax",
            std::env::consts::ARCH,
            &guard_fingerprint,
        );
        sar.code_cache
            .insert(CodeCacheEntry::new(identity.clone(), 4096))
            .unwrap();
        sar.specialisation_guards
            .insert(identity.clone(), GuardManager::with_guards(guards));

        // 3. In-bounds call passes guards
        let pass_res =
            sar.verify_call_guards(&identity, Some("CorporateTax"), &[Value::Int(10_000)], 0);
        assert!(pass_res.is_ok());

        // 4. Out-of-bounds call violates range guard -> triggers safe deopt
        let fail_res =
            sar.verify_call_guards(&identity, Some("CorporateTax"), &[Value::Int(999_999)], 4);
        assert!(fail_res.is_err());
        assert_eq!(sar.deopt_manager.events().len(), 1);

        // 5. Fault-injection test (Phase 8 Gate)
        sar.inject_fault("calculate_tax", "VectorizedTax");
        sar.inject_fault("calculate_tax", "VectorizedTax"); // Reaches threshold 3

        assert!(sar.deopt_manager.is_blacklisted("calculate_tax"));
        assert!(sar
            .history
            .iter()
            .any(|a| matches!(a, AdaptationAction::RetireSpecialisation { .. })));
    }

    #[test]
    fn test_sar_request_validation_queue_bounds_and_no_synthetic_activation() {
        let mut disabled = SarEngine::new();
        assert!(!disabled.request_specialisation(SpecialisationRequest {
            function_name: "hot_fn".to_string(),
            strategy_id: "SpecA".to_string(),
            sir_digest: "sir_1".to_string(),
            estimated_speedup_pct: 15.0,
            guards: Vec::new(),
        }));
        assert!(disabled.background_queue.is_empty());

        let mut sar = SarEngine::new_active();
        for invalid_speedup in [0.0, -5.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(
                !sar.request_specialisation(SpecialisationRequest {
                    function_name: "hot_fn".to_string(),
                    strategy_id: "SpecInvalid".to_string(),
                    sir_digest: "sir_invalid".to_string(),
                    estimated_speedup_pct: invalid_speedup,
                    guards: Vec::new(),
                }),
                "non-positive or non-finite speedup {invalid_speedup:?} must be rejected"
            );
        }

        // Fill queue to MAX_PENDING_SPECIALISATIONS and ensure overflow is rejected.
        for idx in 0..SarEngine::MAX_PENDING_SPECIALISATIONS {
            assert!(sar.request_specialisation(SpecialisationRequest {
                function_name: format!("fn_{idx}"),
                strategy_id: "SpecValid".to_string(),
                sir_digest: format!("sir_{idx}"),
                estimated_speedup_pct: 10.0,
                guards: vec![DynamicGuard::NonNullGuard { param_idx: 0 }],
            }));
        }
        assert!(!sar.request_specialisation(SpecialisationRequest {
            function_name: "overflow_fn".to_string(),
            strategy_id: "SpecOverflow".to_string(),
            sir_digest: "sir_overflow".to_string(),
            estimated_speedup_pct: 10.0,
            guards: Vec::new(),
        }));

        // Polling queued requests without a compiled artifact must never activate or cache code.
        let action = sar.poll_background_compilation();
        assert!(matches!(
            action,
            Some(AdaptationAction::SpecialisationUnavailable { ref function, .. }) if function == "fn_0"
        ));
        assert_eq!(sar.code_cache.len(), 0);
        assert_eq!(sar.code_cache.current_memory(), 0);
        assert!(sar.specialisation_guards.is_empty());
    }

    #[test]
    fn test_sar_guards_type_nonnull_range_receiver_and_fail_closed_kinds() {
        let mut sar = SarEngine::new_active();

        let register_active = |sar: &mut SarEngine,
                               func: &str,
                               strat: &str,
                               guards: Vec<DynamicGuard>| {
            let fp = GuardManager::with_guards(guards.clone()).fingerprint();
            let id =
                SpecialisationIdentity::new(func, strat, "sir_digest", std::env::consts::ARCH, &fp);
            sar.code_cache
                .insert(CodeCacheEntry::new(id.clone(), 1024))
                .expect("cache insert should succeed");
            sar.specialisation_guards
                .insert(id.clone(), GuardManager::with_guards(guards));
            id
        };

        // 1. TypeGuard + NonNullGuard + RangeGuard + MonomorphicReceiverGuard happy and failure paths
        let id_typed = register_active(
            &mut sar,
            "typed_fn",
            "TypedSpec",
            vec![
                DynamicGuard::TypeGuard {
                    param_idx: 0,
                    expected_tag: TypeTag::Int,
                },
                DynamicGuard::NonNullGuard { param_idx: 1 },
                DynamicGuard::RangeGuard {
                    param_idx: 0,
                    min_val: 1,
                    max_val: 10,
                },
                DynamicGuard::MonomorphicReceiverGuard {
                    expected_class: "Order".to_string(),
                },
            ],
        );
        assert!(sar
            .verify_call_guards(
                &id_typed,
                Some("Order"),
                &[Value::Int(5), Value::String("ok".to_string())],
                0
            )
            .is_ok());

        // TypeGuard violation (wrong type)
        assert!(sar
            .verify_call_guards(
                &id_typed,
                Some("Order"),
                &[Value::Float(5.0), Value::String("ok".to_string())],
                1
            )
            .is_err());

        // NonNullGuard violation (Value::Void)
        assert!(sar
            .verify_call_guards(&id_typed, Some("Order"), &[Value::Int(5), Value::Void], 2)
            .is_err());

        // Missing receiver violates MonomorphicReceiverGuard (3rd deopt retires typed_fn/TypedSpec)
        assert!(sar
            .verify_call_guards(
                &id_typed,
                None,
                &[Value::Int(5), Value::String("ok".to_string())],
                3
            )
            .is_err());
        assert!(!sar.code_cache.contains_active(&id_typed));

        // 2. Missing argument violates NonNullGuard / TypeGuard / RangeGuard
        let id_missing = register_active(
            &mut sar,
            "missing_arg_fn",
            "ArgSpec",
            vec![
                DynamicGuard::TypeGuard {
                    param_idx: 0,
                    expected_tag: TypeTag::Bool,
                },
                DynamicGuard::NonNullGuard { param_idx: 1 },
            ],
        );
        assert!(sar
            .verify_call_guards(&id_missing, None, &[Value::Bool(true)], 4)
            .is_err());

        // 3. LoopBoundGuard fails closed at function entry
        let id_loop = register_active(
            &mut sar,
            "loop_fn",
            "LoopSpec",
            vec![DynamicGuard::LoopBoundGuard {
                max_iterations: 1000,
            }],
        );
        assert!(sar
            .verify_call_guards(&id_loop, None, &[Value::Int(1)], 5)
            .is_err());

        // 4. InvariantGuard fails closed at function entry
        let id_inv = register_active(
            &mut sar,
            "inv_fn",
            "InvSpec",
            vec![DynamicGuard::InvariantGuard {
                name: "non_aliased_slice".to_string(),
                expected_boolean: true,
            }],
        );
        assert!(sar
            .verify_call_guards(&id_inv, None, &[Value::Int(1)], 6)
            .is_err());

        // 5. Active cache entry with no registered guard set fails closed
        let id_orphan = SpecialisationIdentity::new(
            "orphan_fn",
            "OrphanSpec",
            "sir_orphan",
            std::env::consts::ARCH,
            "fp_orphan",
        );
        sar.code_cache
            .insert(CodeCacheEntry::new(id_orphan.clone(), 512))
            .expect("orphan insert should succeed");
        assert!(sar.verify_call_guards(&id_orphan, None, &[], 7).is_err());
    }

    #[test]
    fn test_sar_guards_are_strictly_scoped_per_specialisation() {
        let mut sar = SarEngine::new_active();

        let guards_a = vec![
            DynamicGuard::RangeGuard {
                param_idx: 0,
                min_val: 0,
                max_val: 10,
            },
            DynamicGuard::MonomorphicReceiverGuard {
                expected_class: "SmallAccount".to_string(),
            },
        ];
        let guards_b = vec![
            DynamicGuard::RangeGuard {
                param_idx: 0,
                min_val: 100,
                max_val: 200,
            },
            DynamicGuard::MonomorphicReceiverGuard {
                expected_class: "LargeAccount".to_string(),
            },
        ];

        let id_a = SpecialisationIdentity::new(
            "compute_fee",
            "SmallTier",
            "sir_fee",
            std::env::consts::ARCH,
            &GuardManager::with_guards(guards_a.clone()).fingerprint(),
        );
        let id_b = SpecialisationIdentity::new(
            "compute_fee",
            "LargeTier",
            "sir_fee",
            std::env::consts::ARCH,
            &GuardManager::with_guards(guards_b.clone()).fingerprint(),
        );

        sar.code_cache
            .insert(CodeCacheEntry::new(id_a.clone(), 1024))
            .expect("insert spec A");
        sar.specialisation_guards
            .insert(id_a.clone(), GuardManager::with_guards(guards_a));

        sar.code_cache
            .insert(CodeCacheEntry::new(id_b.clone(), 1024))
            .expect("insert spec B");
        sar.specialisation_guards
            .insert(id_b.clone(), GuardManager::with_guards(guards_b));

        // Each specialisation validates strictly against its own guards.
        assert!(sar
            .verify_call_guards(&id_a, Some("SmallAccount"), &[Value::Int(5)], 0)
            .is_ok());
        assert!(sar
            .verify_call_guards(&id_b, Some("LargeAccount"), &[Value::Int(150)], 0)
            .is_ok());

        // Cross-inputs fail without corrupting the sibling specialisation.
        assert!(sar
            .verify_call_guards(&id_a, Some("LargeAccount"), &[Value::Int(150)], 1)
            .is_err());
        assert!(sar
            .verify_call_guards(&id_b, Some("SmallAccount"), &[Value::Int(5)], 2)
            .is_err());

        // Add an unrelated function specialisation with conflicting guards to confirm zero cross-function interference.
        let guards_other = vec![DynamicGuard::RangeGuard {
            param_idx: 0,
            min_val: -10,
            max_val: -1,
        }];
        let id_other = SpecialisationIdentity::new(
            "discount_calc",
            "NegRange",
            "sir_discount",
            std::env::consts::ARCH,
            &GuardManager::with_guards(guards_other.clone()).fingerprint(),
        );
        sar.code_cache
            .insert(CodeCacheEntry::new(id_other.clone(), 512))
            .expect("insert unrelated spec");
        sar.specialisation_guards
            .insert(id_other.clone(), GuardManager::with_guards(guards_other));
        assert!(sar
            .verify_call_guards(&id_other, None, &[Value::Int(-5)], 0)
            .is_ok());

        // One more deopt on spec A reaches compute_fee's threshold of 3, retiring ONLY spec A.
        assert!(sar
            .verify_call_guards(&id_a, Some("SmallAccount"), &[Value::Int(999)], 3)
            .is_err());
        assert!(!sar.code_cache.contains_active(&id_a));
        assert!(!sar.specialisation_guards.contains_key(&id_a));
        assert!(sar.code_cache.contains_active(&id_b));
        assert!(sar.specialisation_guards.contains_key(&id_b));
        assert!(sar
            .verify_call_guards(&id_b, Some("LargeAccount"), &[Value::Int(175)], 4)
            .is_ok());
        assert!(!sar.deopt_manager.is_blacklisted("discount_calc"));
        assert!(sar
            .verify_call_guards(&id_other, None, &[Value::Int(-2)], 5)
            .is_ok());
    }

    #[test]
    fn test_sar_live_cranelift_jit_executes_hot_loops_and_guards() {
        let src = r#"
            func sum_to(int n): int {
                var acc = 0;
                var i = 1;
                while i <= n {
                    acc = acc + i;
                    i = i + 1;
                }
                return acc;
            }

            func weighted(float x, float y): float {
                if x > y {
                    return x * 2.0 + y;
                } else {
                    return y * 3.0 - x;
                }
            }

            func main(): int {
                var total = 0;
                var iter = 0;
                while iter < 8 {
                    total = total + sum_to(10);
                    iter = iter + 1;
                }
                var w = 0.0;
                var j = 0;
                while j < 6 {
                    w = weighted(2.5, 4.0);
                    j = j + 1;
                }
                if w > 9.0 {
                    return total + 19;
                }
                return total;
            }
        "#;

        let program = syntra_syntax::parse(src).expect("valid test program");
        let baseline = crate::run(&program).expect("interpreter baseline must succeed");

        let (_unused, shared_sar) = create_sar_engine();
        let sar_result = crate::run_with_sar(&program, vec![], shared_sar.clone())
            .expect("SAR-accelerated run must succeed");
        assert_eq!(
            sar_result, baseline,
            "SAR JIT result must match interpreter"
        );

        let guard = shared_sar.lock().unwrap();
        assert!(
            guard.jit_by_function.contains_key("sum_to"),
            "sum_to should be JIT compiled; keys={:?}",
            guard.jit_by_function.keys().collect::<Vec<_>>()
        );
        assert!(
            guard.jit_by_function.contains_key("weighted"),
            "weighted should be JIT compiled; keys={:?}; failed={:?}",
            guard.jit_by_function.keys().collect::<Vec<_>>(),
            guard.failed_jit_functions
        );
        assert!(guard.code_cache.len() >= 2);
        assert!(guard.code_cache.current_memory() > 0);
        assert!(guard.deopt_manager.events().is_empty());
        assert!(guard
            .history
            .iter()
            .any(|a| matches!(a, AdaptationAction::SpecialisationActivated { .. })));
        assert!(guard.report_summary().contains("SpecialisationActivated"));
    }

    #[test]
    fn test_sar_jit_runtime_div_zero_and_type_mismatch_deopt_safely() {
        let src = r#"
            func div_calc(int a, int b): int {
                return a / b;
            }

            func main(): int {
                var k = 0;
                while k < 6 {
                    div_calc(100, 2);
                    k = k + 1;
                }
                return div_calc(100, 0);
            }
        "#;
        let program = syntra_syntax::parse(src).expect("valid div program");
        let (_unused, shared_sar) = create_sar_engine();
        let err = crate::run_with_sar(&program, vec![], shared_sar.clone())
            .expect_err("division by zero must still raise RuntimeError after JIT deopt");
        let err_msg = err.to_string();
        assert!(
            err_msg.to_lowercase().contains("zero"),
            "unexpected error after deopt: {err_msg}"
        );

        let guard = shared_sar.lock().unwrap();
        assert!(
            !guard.deopt_manager.events().is_empty(),
            "runtime div-by-zero deopt should record a deopt event"
        );
        drop(guard);

        // Also test TypeGuard mismatch on an installed Cranelift JIT specialization directly.
        let func = program
            .items
            .iter()
            .find_map(|item| match item {
                syntra_syntax::ast::Item::Function(f) if f.name == "div_calc" => Some(f),
                _ => None,
            })
            .expect("div_calc AST function");

        let mut sar = SarEngine::new_active();
        let compiled = crate::jit::try_compile_function(func).expect("div_calc compiles to JIT");
        let spec_id = compiled.identity.clone();
        sar.install_compiled_jit(compiled).expect("install JIT");
        assert!(sar.code_cache.contains_active(&spec_id));

        for _ in 0..3 {
            let res = sar.execute_or_specialise(
                func,
                &[Value::String("not-an-int".to_string()), Value::Int(2)],
            );
            assert!(
                res.is_none(),
                "TypeGuard mismatch must deopt to interpreter"
            );
        }
        assert!(
            !sar.code_cache.contains_active(&spec_id),
            "3 guard faults must retire the JIT specialization from CodeCache"
        );
    }

    #[test]
    fn test_sar_jit_same_method_names_across_classes_and_shr_parity() {
        let src = r#"
            class Alpha {
                func compute(int x): int {
                    return x + 10;
                }
            }

            class Beta {
                func compute(int x): int {
                    return x * 100;
                }
            }

            func logical_shr(int x): int {
                return x >> 1;
            }

            func main(): int {
                var a = new Alpha();
                var b = new Beta();
                var sum = 0;
                var i = 0;
                while i < 8 {
                    sum = sum + a.compute(1) + b.compute(2);
                    sum = sum + (logical_shr(-1) & 1);
                    i = i + 1;
                }
                return sum;
            }
        "#;
        let program = syntra_syntax::parse(src).expect("valid class method parity program");
        let baseline = crate::run(&program).expect("interpreter baseline");
        let (_unused, shared_sar) = create_sar_engine();
        let jit_run = crate::run_with_sar(&program, vec![], shared_sar.clone())
            .expect("SAR JIT execution should succeed");
        assert_eq!(jit_run, baseline);

        // Verify signed arithmetic right shift (-1 >> 1 == -1, -8 >> 1 == -4) via direct JIT
        // specialization, matching eval, constant folding, Cranelift, and LLVM backends.
        let shr_fn = program
            .items
            .iter()
            .find_map(|item| match item {
                syntra_syntax::ast::Item::Function(f) if f.name == "logical_shr" => Some(f),
                _ => None,
            })
            .expect("logical_shr AST function");
        let compiled_shr = crate::jit::try_compile_function(shr_fn).expect("compile logical_shr");
        assert_eq!(
            compiled_shr.execute(&[Value::Int(-1)]),
            Some(Value::Int(-1))
        );
        assert_eq!(
            compiled_shr.execute(&[Value::Int(-8)]),
            Some(Value::Int(-4))
        );
    }

    #[test]
    fn test_sar_code_cache_eviction_purges_compiled_jits() {
        let src = r#"
            func f1(int x): int { return x + 1; }
            func f2(int x): int { return x + 2; }
        "#;
        let program = syntra_syntax::parse(src).expect("valid eviction program");
        let fns: Vec<&FunctionDecl> = program
            .items
            .iter()
            .filter_map(|item| match item {
                syntra_syntax::ast::Item::Function(f) => Some(f),
                _ => None,
            })
            .collect();
        let c1 = crate::jit::try_compile_function(fns[0]).expect("compile f1");
        let c2 = crate::jit::try_compile_function(fns[1]).expect("compile f2");
        let id1 = c1.identity.clone();
        let id2 = c2.identity.clone();

        let mut sar = SarEngine::new_active();
        sar.code_cache = CodeCache::new(1, 1024 * 1024);
        sar.install_compiled_jit(c1).expect("install f1");
        assert!(sar.compiled_jits.contains_key(&id1));
        assert!(sar.specialisation_guards.contains_key(&id1));

        sar.install_compiled_jit(c2).expect("install f2");
        assert!(!sar.compiled_jits.contains_key(&id1));
        assert!(!sar.specialisation_guards.contains_key(&id1));
        assert!(sar.compiled_jits.contains_key(&id2));
    }
}
