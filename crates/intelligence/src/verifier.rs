use crate::strategy::{PreconditionResult, StrategyContract, StrategyScope, StrategyStatus};
use syntra_analysis::{AnalysisReport, EscapeState};
use syntra_runtime::RuntimeProfileData;
use syntra_sir::ir::{Op, SirFunction, SirModule, Terminator, ValueId};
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
            "SIE-MEM-STACK-PROMOTE" => {
                let res = match analysis {
                    Some(report) => {
                        let confirmed_safe = report.escape_report.facts.iter().any(|fact| {
                            fact.stack_promotion_candidate
                                && fact.escape_state == EscapeState::NoEscape
                                && !fact.potentially_violates_arena_lifetime
                        });
                        if sir_valid && confirmed_safe {
                            PreconditionResult::Satisfied
                        } else {
                            PreconditionResult::Unsatisfied
                        }
                    }
                    None => PreconditionResult::Unknown,
                };
                vec![res]
            }
            "SIE-EXEC-WORK-STEALING" => {
                let res = match analysis {
                    Some(report) => {
                        let has_concurrency_or_scale =
                            !report.effect_report.concurrent_functions.is_empty()
                                || module.functions.len() >= 3;
                        let no_arena_escape = report
                            .escape_report
                            .facts
                            .iter()
                            .all(|f| !f.potentially_violates_arena_lifetime);
                        if sir_valid && has_concurrency_or_scale && no_arena_escape {
                            PreconditionResult::Satisfied
                        } else {
                            PreconditionResult::Unsatisfied
                        }
                    }
                    None => PreconditionResult::Unknown,
                };
                vec![res]
            }
            "SIE-EXEC-CHANNEL-AMORT" => {
                let has_channels = Self::module_uses_channels(module);
                vec![if sir_valid && has_channels {
                    PreconditionResult::Satisfied
                } else {
                    PreconditionResult::Unsatisfied
                }]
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
                let func_name = Self::target_function_name(contract, "SIE-PERF-INLINE-");
                let ok = sir_valid
                    && profile.is_some_and(|p| {
                        p.is_hot(&func_name)
                            && p.functions
                                .get(&func_name)
                                .is_some_and(|fp| fp.call_count > 0)
                    })
                    && Self::is_bounded_non_recursive_function(module, &func_name);
                vec![if ok {
                    PreconditionResult::Satisfied
                } else {
                    PreconditionResult::Unsatisfied
                }]
            }
            id if id.starts_with("SIE-RES-TAIL-CALL-") => {
                let func_name = Self::target_function_name(contract, "SIE-RES-TAIL-CALL-");
                let ok = sir_valid && Self::is_strictly_tail_recursive(module, &func_name);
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

    fn target_function_name(contract: &StrategyContract, prefix: &str) -> String {
        match &contract.scope {
            StrategyScope::Function(name) => name.clone(),
            _ => contract
                .id
                .strip_prefix(prefix)
                .unwrap_or_default()
                .to_string(),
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

    fn module_uses_channels(module: &SirModule) -> bool {
        module.functions.iter().any(|func| {
            func.blocks.iter().any(|block| {
                block.instructions.iter().any(|inst| {
                    matches!(
                        &inst.op,
                        Op::Call { func_name, .. }
                            if func_name == "syntra_channel_send"
                                || func_name == "syntra_channel_recv"
                                || func_name == "syntra_channel_new"
                    )
                })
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
        !Self::calls_self(func)
    }

    fn calls_self(func: &SirFunction) -> bool {
        func.blocks.iter().any(|b| {
            b.instructions.iter().any(
                |inst| matches!(&inst.op, Op::Call { func_name, .. } if func_name == &func.name),
            )
        })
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
