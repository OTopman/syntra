use std::collections::{HashMap, HashSet, VecDeque};
use syntra_frontend::Type;
use syntra_sir::ir::{BlockId, MemoryDomain, Op, SirFunction, SirModule, Terminator, ValueId};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnalysisStatus {
    Heuristic,
    Checked,
    Observed,
    Predicted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EscapeState {
    NoEscape,
    Escaped(EscapeReason),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EscapeReason {
    Returned,
    StoredToHeap(String),
    StoredToArray,
    PassedToCall(String),
    ThreadEscape,
}

#[derive(Debug, Clone)]
pub struct AllocationFact {
    pub value_id: ValueId,
    pub function_name: String,
    pub ty: Type,
    pub domain: MemoryDomain,
    pub status: AnalysisStatus,
    pub escape_state: EscapeState,
    pub stack_promotion_candidate: bool,
    pub potentially_violates_arena_lifetime: bool,
}

#[derive(Debug, Clone, Default)]
pub struct EscapeReport {
    pub facts: Vec<AllocationFact>,
    pub total_allocations: usize,
    pub classified_non_escaping: usize,
    pub escaped_allocations: usize,
    pub potential_arena_escapes: usize,
}

impl EscapeReport {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn stack_promotion_candidate_count(&self) -> usize {
        self.facts
            .iter()
            .filter(|f| f.stack_promotion_candidate)
            .count()
    }
}

pub struct EscapeAnalyzer;

impl EscapeAnalyzer {
    pub fn analyze_module(module: &SirModule) -> EscapeReport {
        let mut report = EscapeReport::new();

        for func in &module.functions {
            let func_facts = Self::analyze_function(func, module);
            for fact in func_facts {
                report.total_allocations += 1;
                if fact.stack_promotion_candidate {
                    report.classified_non_escaping += 1;
                } else {
                    report.escaped_allocations += 1;
                }
                if fact.potentially_violates_arena_lifetime {
                    report.potential_arena_escapes += 1;
                }
                report.facts.push(fact);
            }
        }

        report
    }

    pub fn verify_strict_domains(module: &SirModule) -> Result<(), Vec<String>> {
        let report = Self::analyze_module(module);
        let mut errors = Vec::new();
        for fact in report.facts {
            if fact.potentially_violates_arena_lifetime {
                errors.push(format!(
                    "[MEM-023] Arena allocation %{} in '{}' ({:?}) escapes its region ({:?})",
                    fact.value_id.0, fact.function_name, fact.domain, fact.escape_state
                ));
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    fn compute_loop_blocks(func: &SirFunction) -> HashSet<BlockId> {
        let mut succs: HashMap<BlockId, Vec<BlockId>> = HashMap::new();
        for block in &func.blocks {
            let mut edges = match &block.terminator {
                Terminator::Return(_, _) => Vec::new(),
                Terminator::Branch(target, _, _) => vec![*target],
                Terminator::CondBranch {
                    then_block,
                    else_block,
                    ..
                } => vec![*then_block, *else_block],
            };
            for inst in &block.instructions {
                if let Op::Guard { deopt_target, .. } = &inst.op {
                    edges.push(*deopt_target);
                }
            }
            succs.insert(block.id, edges);
        }

        let mut loop_blocks = HashSet::new();
        for block in &func.blocks {
            let start_succs = match succs.get(&block.id) {
                Some(s) if !s.is_empty() => s,
                _ => continue,
            };
            let mut visited = HashSet::new();
            let mut queue: VecDeque<BlockId> = start_succs.iter().copied().collect();
            while let Some(cur) = queue.pop_front() {
                if cur == block.id {
                    loop_blocks.insert(block.id);
                    break;
                }
                if visited.insert(cur) {
                    if let Some(nexts) = succs.get(&cur) {
                        for &n in nexts {
                            queue.push_back(n);
                        }
                    }
                }
            }
        }
        loop_blocks
    }

    pub fn analyze_function(func: &SirFunction, _module: &SirModule) -> Vec<AllocationFact> {
        let mut facts = Vec::new();
        // (ty, domain, alloc_block, is_explicit_arena_call)
        let mut allocations: HashMap<ValueId, (Type, MemoryDomain, BlockId, bool)> = HashMap::new();
        let mut local_stack_slots: HashSet<ValueId> = HashSet::new();
        let loop_blocks = Self::compute_loop_blocks(func);
        let block_params: HashMap<BlockId, Vec<ValueId>> = func
            .blocks
            .iter()
            .map(|b| (b.id, b.params.iter().map(|(id, _)| *id).collect()))
            .collect();

        // 1. Collect all allocations and local stack slots in the function
        for block in &func.blocks {
            for inst in &block.instructions {
                match &inst.op {
                    Op::Alloc {
                        domain: MemoryDomain::Stack,
                        ..
                    } => {
                        local_stack_slots.insert(inst.result);
                    }
                    Op::Alloc { domain, ty } if *domain != MemoryDomain::Stack => {
                        allocations.insert(inst.result, (ty.clone(), *domain, block.id, false));
                    }
                    Op::NewObject {
                        class_name, domain, ..
                    } if *domain != MemoryDomain::Stack => {
                        allocations.insert(
                            inst.result,
                            (Type::Class(class_name.clone()), *domain, block.id, false),
                        );
                    }
                    Op::Call { func_name, .. } if func_name == "syntra_arena_alloc" => {
                        allocations.insert(
                            inst.result,
                            (inst.ty.clone(), MemoryDomain::Arena, block.id, true),
                        );
                    }
                    Op::Call { func_name, .. } if func_name.ends_with("_new") => {
                        allocations.insert(
                            inst.result,
                            (
                                inst.ty.clone(),
                                MemoryDomain::ReferenceCounted,
                                block.id,
                                false,
                            ),
                        );
                    }
                    _ => {}
                }
            }
        }

        if allocations.is_empty() {
            return facts;
        }

        // 2. Track alias set for each allocation
        // An alias is any ValueId derived from copying, loading, or passing the allocated value
        for (alloc_val, (ty, domain, alloc_block, is_explicit_arena_call)) in allocations {
            let mut aliases = HashSet::new();
            aliases.insert(alloc_val);
            let mut stored_to_nonlocal_ptr = false;

            // Flow-sensitive alias propagation within function blocks, CFG block params, and Guard deopts
            let mut changed = true;
            while changed {
                changed = false;
                for block in &func.blocks {
                    for inst in &block.instructions {
                        match &inst.op {
                            Op::Store { ptr, val } if aliases.contains(val) => {
                                if local_stack_slots.contains(ptr) {
                                    if aliases.insert(*ptr) {
                                        changed = true;
                                    }
                                } else {
                                    // Storing into a parameter, heap, or non-local pointer escapes!
                                    stored_to_nonlocal_ptr = true;
                                }
                            }
                            Op::Load { ptr }
                                if aliases.contains(ptr) && aliases.insert(inst.result) =>
                            {
                                changed = true;
                            }
                            Op::Guard {
                                deopt_target,
                                deopt_args,
                                ..
                            } => {
                                if let Some(params) = block_params.get(deopt_target) {
                                    for (arg, param) in deopt_args.iter().zip(params.iter()) {
                                        if aliases.contains(arg) && aliases.insert(*param) {
                                            changed = true;
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    match &block.terminator {
                        Terminator::Branch(target, args, _) => {
                            if let Some(params) = block_params.get(target) {
                                for (arg, param) in args.iter().zip(params.iter()) {
                                    if aliases.contains(arg) && aliases.insert(*param) {
                                        changed = true;
                                    }
                                }
                            }
                        }
                        Terminator::CondBranch {
                            then_block,
                            then_args,
                            else_block,
                            else_args,
                            ..
                        } => {
                            for (target, args) in
                                [(*then_block, then_args), (*else_block, else_args)]
                            {
                                if let Some(params) = block_params.get(&target) {
                                    for (arg, param) in args.iter().zip(params.iter()) {
                                        if aliases.contains(arg) && aliases.insert(*param) {
                                            changed = true;
                                        }
                                    }
                                }
                            }
                        }
                        Terminator::Return(_, _) => {}
                    }
                }
            }

            // 3. Check for escape conditions
            let mut escape_reason = if stored_to_nonlocal_ptr {
                Some(EscapeReason::StoredToHeap("nonlocal_ptr".to_string()))
            } else {
                None
            };

            if escape_reason.is_none() {
                for block in &func.blocks {
                    // Check block instructions
                    for inst in &block.instructions {
                        match &inst.op {
                            Op::SetField {
                                object,
                                val,
                                field_name,
                                ..
                            } if aliases.contains(val) && *object != alloc_val => {
                                // Never negate the flow-insensitive `aliases` may-alias set:
                                // if a local slot held both an escaping parameter and `alloc_val`,
                                // `aliases.contains(object)` would falsely suppress escape detection.
                                escape_reason =
                                    Some(EscapeReason::StoredToHeap(field_name.clone()));
                                break;
                            }
                            Op::SetIndex { array, val, .. }
                                if aliases.contains(val) && *array != alloc_val =>
                            {
                                escape_reason = Some(EscapeReason::StoredToArray);
                                break;
                            }
                            Op::Call { func_name, args } => {
                                let mut passed_to_call = false;
                                for arg in args {
                                    if aliases.contains(arg) {
                                        passed_to_call = true;
                                        break;
                                    }
                                }

                                if passed_to_call {
                                    if matches!(
                                        func_name.as_str(),
                                        "syntra_task_spawn"
                                            | "syntra_task_spawn_n"
                                            | "syntra_task_spawn_closure"
                                            | "syntra_threadpool_submit"
                                            | "syntra_threadpool_submit_closure"
                                            | "syntra_channel_send"
                                            | "syntra_channel_try_send"
                                    ) {
                                        escape_reason = Some(EscapeReason::ThreadEscape);
                                        break;
                                    }
                                    if func_name == "syntra_closure_new" {
                                        escape_reason = Some(EscapeReason::StoredToHeap(
                                            "closure_env".to_string(),
                                        ));
                                        break;
                                    }
                                    // If calling print or safe local observers that don't leak, we don't treat it as escaping
                                    let is_safe_observer = func_name.starts_with("syntra_print")
                                        || func_name == "syntra_int_to_str"
                                        || func_name == "syntra_bool_to_str"
                                        || func_name == "syntra_obj_set_type";

                                    if !is_safe_observer {
                                        escape_reason =
                                            Some(EscapeReason::PassedToCall(func_name.clone()));
                                        break;
                                    }
                                }
                            }
                            Op::NewObject {
                                class_name, args, ..
                            } => {
                                if args.iter().any(|arg| aliases.contains(arg)) {
                                    escape_reason = Some(EscapeReason::PassedToCall(format!(
                                        "{class_name}_new"
                                    )));
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }

                    if escape_reason.is_some() {
                        break;
                    }

                    // Check terminator (e.g. Return)
                    if let Terminator::Return(Some(ret_val), _) = &block.terminator {
                        if aliases.contains(ret_val) {
                            escape_reason = Some(EscapeReason::Returned);
                            break;
                        }
                    }
                }
            }

            let in_loop = loop_blocks.contains(&alloc_block);
            let (escape_state, promotable) = match escape_reason {
                Some(reason) => (EscapeState::Escaped(reason), false),
                None => (EscapeState::NoEscape, !in_loop),
            };

            let is_ctor_this = func.name.ends_with("_new") && !is_explicit_arena_call;
            let violates_arena = domain == MemoryDomain::Arena
                && !is_ctor_this
                && matches!(
                    &escape_state,
                    EscapeState::Escaped(EscapeReason::Returned)
                        | EscapeState::Escaped(EscapeReason::ThreadEscape)
                        | EscapeState::Escaped(EscapeReason::StoredToHeap(_))
                        | EscapeState::Escaped(EscapeReason::StoredToArray)
                        | EscapeState::Escaped(EscapeReason::PassedToCall(_))
                );

            facts.push(AllocationFact {
                value_id: alloc_val,
                function_name: func.name.clone(),
                ty,
                domain,
                status: AnalysisStatus::Heuristic,
                escape_state,
                stack_promotion_candidate: promotable,
                potentially_violates_arena_lifetime: violates_arena,
            });
        }

        facts
    }
}
