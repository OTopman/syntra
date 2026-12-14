use crate::strategy::{PreconditionResult, StrategyContract, StrategyScope, StrategyStatus};
use syntra_analysis::AnalysisReport;
use syntra_runtime::RuntimeProfileData;
use syntra_sir::ir::{Op, SirModule, Terminator, ValueId};
use syntra_sir::Type;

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
        if contract.status() != StrategyStatus::Proposed {
            return;
        }
        if contract.preconditions.is_empty() {
            return;
        }

        let results: Vec<PreconditionResult> = match contract.id.as_str() {
            "SIE-PROG-DCE" => {
                vec![if sir_valid {
                    PreconditionResult::Satisfied
                } else {
                    PreconditionResult::Unsatisfied
                }]
            }
            "SIE-PROG-CONST-FOLD" => {
                let valid = sir_valid && Self::all_foldable_types_sound(module);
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
                let supported_arch = cfg!(any(target_arch = "x86_64", target_arch = "aarch64"));
                vec![if sir_valid && supported_arch {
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
                let ok = sir_valid
                    && scope_matches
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
                let ok =
                    sir_valid && scope_matches && Self::is_strictly_tail_recursive(module, suffix);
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
        module.functions.iter().all(|func| {
            func.blocks.iter().all(|block| {
                block
                    .instructions
                    .iter()
                    .all(|inst| !matches!(inst.op, Op::Binary { .. } if inst.ty == Type::Unknown))
            })
        })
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

    /// Detects both direct self-recursion (`A -> A`) and mutual recursion (`A -> B -> ... -> A`)
    /// via bounded DFS reachability over the module call graph.
    fn is_in_call_cycle(module: &SirModule, target: &str) -> bool {
        let mut visited = std::collections::HashSet::new();
        let mut stack = vec![target];
        while let Some(curr) = stack.pop() {
            let Some(func) = module.functions.iter().find(|f| f.name == curr) else {
                continue;
            };
            for block in &func.blocks {
                for inst in &block.instructions {
                    if let Op::Call { func_name, .. } = &inst.op {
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

    /// Returns `true` only if `func_name` exists, contains at least one self-call,
    /// and EVERY self-call in the function appears immediately before `Return(Some(call_res))`
    /// with no subsequent instructions or side effects before return.
    fn is_strictly_tail_recursive(module: &SirModule, func_name: &str) -> bool {
        let Some(func) = module.functions.iter().find(|f| f.name == func_name) else {
            return false;
        };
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
                        let returns_call_directly = matches!(
                            &block.terminator,
                            Terminator::Return(Some(ValueId(ret_id)), _) if *ret_id == inst.result.0
                        ) || matches!(
                            &block.terminator,
                            Terminator::Return(None, _) if is_last_inst
                        );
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
