use crate::strategy::{PreconditionResult, StrategyContract, StrategyScope, StrategyStatus};
use std::collections::HashMap;
use syntra_analysis::AnalysisReport;
use syntra_runtime::RuntimeProfileData;
use syntra_sir::ir::{MemoryDomain, Op, SirModule, Terminator, ValueId};
use syntra_sir::Type;
use syntra_syntax::ast::BinaryOp;

/// Trusted production verifier that evaluates optimization strategy preconditions
/// against concrete SIR IR invariants, program analysis facts, and integrity-checked PGO profiles.
///
/// Unrecognized strategy IDs or contracts carrying arbitrary prose preconditions remain
/// `PreconditionResult::Unknown` and fail closed in `PolicyManager`.
#[derive(Debug, Default, Clone, Copy)]
pub struct TrustedPreconditionVerifier;

impl TrustedPreconditionVerifier {
    pub fn new() -> Self {
        Self
    }

    /// Evaluates every strategy proposal against verified compiler/analysis evidence.
    pub fn verify_strategies(
        &self,
        strategies: &mut [StrategyContract],
        module: &SirModule,
        analysis: Option<&AnalysisReport>,
        profile: Option<&RuntimeProfileData>,
    ) {
        let sir_valid = syntra_sir::verify_module(module).is_empty();
        for contract in strategies {
            self.verify_contract(contract, module, analysis, profile, sir_valid);
        }
    }

    pub fn verify_contract(
        &self,
        contract: &mut StrategyContract,
        module: &SirModule,
        analysis: Option<&AnalysisReport>,
        profile: Option<&RuntimeProfileData>,
        sir_valid: bool,
    ) {
        self.verify_contract_for_target(contract, module, analysis, profile, sir_valid, None);
    }

    pub fn verify_contract_for_target(
        &self,
        contract: &mut StrategyContract,
        module: &SirModule,
        analysis: Option<&AnalysisReport>,
        profile: Option<&RuntimeProfileData>,
        sir_valid: bool,
        target_triple: Option<&str>,
    ) {
        if contract.status() != StrategyStatus::Proposed {
            return;
        }
        if contract.preconditions.is_empty() {
            return;
        }
        if !contract.estimated_speedup_pct.is_finite()
            || !contract.uncertainty_margin_pct.is_finite()
        {
            return;
        }

        let results: Vec<PreconditionResult> = match contract.id.as_str() {
            "SIE-PROG-DCE" => {
                let ok = sir_valid
                    && contract.scope == StrategyScope::Module
                    && contract.preconditions.len() == 1
                    && contract.preconditions[0].description
                        == "Dominator tree and CFG verification verified";
                vec![if ok {
                    PreconditionResult::Satisfied
                } else {
                    PreconditionResult::Unsatisfied
                }]
            }
            "SIE-PROG-CONST-FOLD" => {
                let valid = sir_valid
                    && contract.scope == StrategyScope::Module
                    && contract.preconditions.len() == 1
                    && contract.preconditions[0].description == "Constant operand types verified"
                    && Self::all_foldable_types_sound(module);
                vec![if valid {
                    PreconditionResult::Satisfied
                } else {
                    PreconditionResult::Unsatisfied
                }]
            }
            "SIE-MEM-STACK-PROMOTE" | "SIE-EXEC-WORK-STEALING" | "SIE-EXEC-CHANNEL-AMORT" => {
                // Keep advisory strategies fail-closed until backed by verified compiler/runtime lowering.
                let _ = (analysis, sir_valid);
                return;
            }
            "SIE-HW-ISA-SELECT" => {
                let supported_arch = match target_triple {
                    Some(triple) => {
                        let arch = triple
                            .split('-')
                            .next()
                            .unwrap_or_default()
                            .to_ascii_lowercase();
                        matches!(arch.as_str(), "x86_64" | "amd64" | "aarch64" | "arm64")
                    }
                    None => cfg!(any(target_arch = "x86_64", target_arch = "aarch64")),
                };
                let ok = sir_valid
                    && supported_arch
                    && contract.scope == StrategyScope::Module
                    && contract.preconditions.len() == 1
                    && contract.preconditions[0].description
                        == "Host target ISA supported by Cranelift backend";
                vec![if ok {
                    PreconditionResult::Satisfied
                } else {
                    PreconditionResult::Unsatisfied
                }]
            }
            id if id.starts_with("SIE-PERF-INLINE-") => {
                let suffix = id.strip_prefix("SIE-PERF-INLINE-").unwrap_or_default();
                let scope_matches = matches!(
                    &contract.scope,
                    StrategyScope::Function(scope_name) if scope_name == suffix
                );
                let precondition_matches = contract.preconditions.len() == 1
                    && contract.preconditions[0].description
                        == "Function is marked hot in profile lockfile";
                let ok = sir_valid
                    && scope_matches
                    && precondition_matches
                    && profile.is_some_and(|p| {
                        p.is_hot(suffix)
                            && p.functions.get(suffix).is_some_and(|fp| fp.call_count > 0)
                    })
                    && Self::is_bounded_non_recursive_function(module, suffix);
                vec![if ok {
                    PreconditionResult::Satisfied
                } else {
                    PreconditionResult::Unsatisfied
                }]
            }
            id if id.starts_with("SIE-RES-TAIL-CALL-") => {
                let suffix = id.strip_prefix("SIE-RES-TAIL-CALL-").unwrap_or_default();
                let scope_matches = matches!(
                    &contract.scope,
                    StrategyScope::Function(scope_name) if scope_name == suffix
                );
                let precondition_matches = contract.preconditions.len() == 1
                    && contract.preconditions[0].description
                        == "Self-call is in tail position before return";
                let ok = sir_valid
                    && scope_matches
                    && precondition_matches
                    && Self::is_strictly_tail_recursive(module, suffix);
                vec![if ok {
                    PreconditionResult::Satisfied
                } else {
                    PreconditionResult::Unsatisfied
                }]
            }
            _ => {
                // Unknown strategy IDs or ML heuristic proposals stay Unknown and fail closed.
                return;
            }
        };

        if results.len() != contract.preconditions.len() {
            return;
        }
        for (idx, res) in results.into_iter().enumerate() {
            let _ = contract.set_precondition_result_verified(idx, res);
        }
        if contract.preconditions_satisfied() {
            let _ = contract.mark_verified_internal();
        }
    }

    fn all_foldable_types_sound(module: &SirModule) -> bool {
        for func in &module.functions {
            let mut int_consts: HashMap<usize, i64> = HashMap::new();
            let mut float_consts: HashMap<usize, f64> = HashMap::new();
            for block in &func.blocks {
                for inst in &block.instructions {
                    match &inst.op {
                        Op::ConstInt(v) => {
                            int_consts.insert(inst.result.0, *v);
                        }
                        Op::ConstFloat(v) => {
                            if !v.is_finite() {
                                return false;
                            }
                            float_consts.insert(inst.result.0, *v);
                        }
                        Op::Binary { op, left, right } => {
                            if inst.ty == Type::Unknown {
                                return false;
                            }
                            if matches!(op, BinaryOp::Div | BinaryOp::Mod) && inst.ty == Type::Int {
                                if let Some(&rhs) = int_consts.get(&right.0) {
                                    if rhs == 0 {
                                        return false;
                                    }
                                    if rhs == -1 && int_consts.get(&left.0) == Some(&i64::MIN) {
                                        return false;
                                    }
                                }
                            }
                            if matches!(op, BinaryOp::Div | BinaryOp::Mod) && inst.ty == Type::Float
                            {
                                if let Some(&rhs) = float_consts.get(&right.0) {
                                    if rhs == 0.0 || !rhs.is_finite() {
                                        return false;
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        true
    }

    fn is_bounded_non_recursive_function(module: &SirModule, func_name: &str) -> bool {
        let Some(func) = module.functions.iter().find(|f| f.name == func_name) else {
            return false;
        };
        let inst_count: usize = func.blocks.iter().map(|b| b.instructions.len()).sum();
        if inst_count == 0 || inst_count > 64 {
            return false;
        }
        !Self::is_in_call_cycle(module, func_name)
    }

    /// Detects direct self-recursion (`A -> A`), mutual recursion (`A -> B -> ... -> A`),
    /// and indirect recursion via `Op::FuncAddr` over the module call graph.
    fn is_in_call_cycle(module: &SirModule, target: &str) -> bool {
        let mut visited = std::collections::HashSet::new();
        let mut stack = vec![target];
        while let Some(curr) = stack.pop() {
            let Some(func) = module.functions.iter().find(|f| f.name == curr) else {
                continue;
            };
            for block in &func.blocks {
                for inst in &block.instructions {
                    let callee = match &inst.op {
                        Op::Call { func_name, .. } | Op::FuncAddr { func_name } => Some(func_name),
                        _ => None,
                    };
                    if let Some(func_name) = callee {
                        if func_name == target {
                            return true;
                        }
                        if visited.insert(func_name.as_str()) {
                            stack.push(func_name.as_str());
                        }
                    }
                }
            }
        }
        false
    }

    /// Returns `true` only if `func_name` exists, has no escaping stack slots across frame reuse,
    /// contains at least one self-call, and EVERY self-call appears immediately before a matching
    /// `Return` terminator with compatible return type and no subsequent instructions or side effects.
    fn is_strictly_tail_recursive(module: &SirModule, func_name: &str) -> bool {
        let Some(func) = module.functions.iter().find(|f| f.name == func_name) else {
            return false;
        };
        // Collect all stack-allocated slot ValueIds; any use other than direct Load(ptr) or
        // Store(ptr, _) means the slot's address may escape across tail-call frame reuse.
        let mut stack_slots = std::collections::HashSet::new();
        for block in &func.blocks {
            for inst in &block.instructions {
                if matches!(
                    inst.op,
                    Op::Alloc {
                        domain: MemoryDomain::Stack,
                        ..
                    }
                ) {
                    stack_slots.insert(inst.result);
                }
            }
        }
        if !stack_slots.is_empty() {
            for block in &func.blocks {
                for inst in &block.instructions {
                    let escapes = match &inst.op {
                        Op::Load { .. } => false,
                        Op::Store { val, .. } => stack_slots.contains(val),
                        Op::Binary { left, right, .. } => {
                            stack_slots.contains(left) || stack_slots.contains(right)
                        }
                        Op::IntToFloat(v) => stack_slots.contains(v),
                        Op::GetField { object, .. } => stack_slots.contains(object),
                        Op::SetField { object, val, .. } => {
                            stack_slots.contains(object) || stack_slots.contains(val)
                        }
                        Op::AllocArray { len, .. } => stack_slots.contains(len),
                        Op::GetIndex { array, index } => {
                            stack_slots.contains(array) || stack_slots.contains(index)
                        }
                        Op::SetIndex { array, index, val } => {
                            stack_slots.contains(array)
                                || stack_slots.contains(index)
                                || stack_slots.contains(val)
                        }
                        Op::ArrayLength { array } => stack_slots.contains(array),
                        Op::Call { args, .. } | Op::NewObject { args, .. } => {
                            args.iter().any(|a| stack_slots.contains(a))
                        }
                        Op::Guard {
                            cond, deopt_args, ..
                        } => {
                            stack_slots.contains(cond)
                                || deopt_args.iter().any(|a| stack_slots.contains(a))
                        }
                        Op::ConstInt(_)
                        | Op::ConstFloat(_)
                        | Op::ConstBool(_)
                        | Op::ConstString(_)
                        | Op::ConstNull
                        | Op::Alloc { .. }
                        | Op::FuncAddr { .. } => false,
                    };
                    if escapes {
                        return false;
                    }
                }
                let term_escapes = match &block.terminator {
                    Terminator::Return(Some(v), _) => stack_slots.contains(v),
                    Terminator::Return(None, _) => false,
                    Terminator::Branch(_, args, _) => args.iter().any(|a| stack_slots.contains(a)),
                    Terminator::CondBranch {
                        cond,
                        then_args,
                        else_args,
                        ..
                    } => {
                        stack_slots.contains(cond)
                            || then_args.iter().any(|a| stack_slots.contains(a))
                            || else_args.iter().any(|a| stack_slots.contains(a))
                    }
                };
                if term_escapes {
                    return false;
                }
            }
        }

        let mut saw_self_call = false;
        for block in &func.blocks {
            let len = block.instructions.len();
            for (idx, inst) in block.instructions.iter().enumerate() {
                if let Op::Call {
                    func_name: callee, ..
                } = &inst.op
                {
                    if callee == &func.name {
                        saw_self_call = true;
                        let is_last_inst = idx + 1 == len;
                        let returns_call_directly = if func.return_type == Type::Void {
                            matches!(&block.terminator, Terminator::Return(None, _))
                        } else {
                            inst.ty == func.return_type
                                && matches!(
                                    &block.terminator,
                                    Terminator::Return(Some(ValueId(ret_id)), _) if *ret_id == inst.result.0
                                )
                        };
                        if !(is_last_inst && returns_call_directly) {
                            return false;
                        }
                    }
                }
            }
        }
        saw_self_call
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use syntra_diagnostics::Span;
    use syntra_sir::ir::*;

    #[test]
    fn advisory_and_scope_mismatched_strategies_fail_closed() {
        let span = Span::new(0, 1);
        let module = SirModule {
            name: "verifier_fail_closed".to_string(),
            functions: vec![SirFunction {
                name: "tail_fn".to_string(),
                params: vec![],
                return_type: Type::Int,
                blocks: vec![BasicBlock {
                    id: BlockId(0),
                    params: vec![],
                    instructions: vec![Instruction {
                        result: ValueId(0),
                        ty: Type::Int,
                        op: Op::Call {
                            func_name: "tail_fn".to_string(),
                            args: vec![],
                        },
                        span,
                    }],
                    terminator: Terminator::Return(Some(ValueId(0)), span),
                }],
                entry_block: BlockId(0),
            }],
            class_sizes: std::collections::HashMap::new(),
            extern_funcs: Vec::new(),
            ..Default::default()
        };

        let verifier = TrustedPreconditionVerifier::new();
        for adv_id in [
            "SIE-MEM-STACK-PROMOTE",
            "SIE-EXEC-WORK-STEALING",
            "SIE-EXEC-CHANNEL-AMORT",
        ] {
            let mut c = StrategyContract::new(
                adv_id,
                adv_id,
                "TestAgent",
                StrategyScope::Module,
                10.0,
                "Low",
                "Neutral",
                "Advisory",
            )
            .with_precondition("requires lowering");
            verifier.verify_contract(&mut c, &module, None, None, true);
            assert_eq!(c.status(), StrategyStatus::Proposed);
            assert_eq!(c.preconditions[0].result, PreconditionResult::Unknown);
        }

        let mut mismatch = StrategyContract::new(
            "SIE-RES-TAIL-CALL-tail_fn",
            "Mismatch",
            "ResearchAgent",
            StrategyScope::Function("other_fn".to_string()),
            10.0,
            "Low",
            "Neutral",
            "Tail call",
        )
        .with_precondition("strict tail recursion");
        verifier.verify_contract(&mut mismatch, &module, None, None, true);
        assert_eq!(mismatch.status(), StrategyStatus::Proposed);
        assert_eq!(
            mismatch.preconditions[0].result,
            PreconditionResult::Unsatisfied
        );
    }
}
