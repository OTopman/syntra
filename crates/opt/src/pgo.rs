use crate::OptimizationPass;
use std::collections::{HashMap, HashSet};
use syntra_diagnostics::Diagnostic;
use syntra_sir::ir::{Op, SirModule};
use syntra_sir::ir::{Terminator, ValueId};

/// Profile-Guided Optimization (PGO) pass (Track C / Subsystem 9)
/// Consumes deterministic profile lockfile metadata (profile.synlock) to drive:
/// 1. Hot function prioritization
/// 2. Inlining of small leaf functions called inside hot functions
/// 3. Invariant check preservation
#[derive(Debug, Clone)]
pub struct PgoOptimizationPass {
    pub hot_functions: HashSet<String>,
    pub function_calls: HashMap<String, u64>,
}

impl PgoOptimizationPass {
    pub fn new(hot_functions: HashSet<String>, function_calls: HashMap<String, u64>) -> Self {
        Self {
            hot_functions,
            function_calls,
        }
    }

    pub fn is_hot(&self, name: &str) -> bool {
        self.hot_functions.contains(name)
    }

    /// Run PGO pass across all functions in the module
    pub fn run_on_module(&self, module: &mut SirModule) -> usize {
        let mut inlined_count = 0;

        // Collect small leaf functions (1 basic block, returns constant or binary op, no complex calls)
        let mut leaf_candidates = HashMap::new();
        for func in &module.functions {
            if func.blocks.len() == 1 {
                let bb = &func.blocks[0];
                if bb.instructions.len() <= 6 {
                    let is_leaf = bb
                        .instructions
                        .iter()
                        .all(|inst| !matches!(inst.op, Op::Call { .. } | Op::NewObject { .. }));
                    if is_leaf {
                        leaf_candidates.insert(func.name.clone(), func.clone());
                    }
                }
            }
        }

        // For each hot function, optimize call sites to leaf candidates where applicable
        for func in &mut module.functions {
            if self.is_hot(&func.name) {
                let mut value_types = HashMap::new();
                for param in &func.params {
                    value_types.insert(param.id, param.ty.clone());
                }
                for bb in &func.blocks {
                    for (id, ty) in &bb.params {
                        value_types.insert(*id, ty.clone());
                    }
                    for inst in &bb.instructions {
                        value_types.insert(inst.result, inst.ty.clone());
                    }
                }

                for bb in &mut func.blocks {
                    for inst in &mut bb.instructions {
                        if let Op::Call { func_name, args } = &inst.op {
                            if let Some(leaf) = leaf_candidates.get(func_name) {
                                // If leaf is a simple single-instruction computation (e.g. add(a, b) -> a + b)
                                if leaf.blocks.len() == 1 && leaf.blocks[0].instructions.len() == 1
                                {
                                    let leaf_inst = &leaf.blocks[0].instructions[0];
                                    if let Op::Binary { op, left, right } = &leaf_inst.op {
                                        let return_matches = matches!(
                                            leaf.blocks[0].terminator,
                                            Terminator::Return(Some(value), _) if value == leaf_inst.result
                                        );
                                        if leaf.params.len() != 2
                                            || args.len() != leaf.params.len()
                                            || !return_matches
                                            || leaf.return_type != leaf_inst.ty
                                            || inst.ty != leaf.return_type
                                            || !args.iter().zip(&leaf.params).all(|(arg, param)| {
                                                value_types.get(arg) == Some(&param.ty)
                                            })
                                        {
                                            continue;
                                        }

                                        let substitute = |value: ValueId| {
                                            leaf.params
                                                .iter()
                                                .position(|param| param.id == value)
                                                .and_then(|index| args.get(index))
                                                .copied()
                                        };
                                        let (Some(left), Some(right)) =
                                            (substitute(*left), substitute(*right))
                                        else {
                                            continue;
                                        };

                                        inst.op = Op::Binary {
                                            op: *op,
                                            left,
                                            right,
                                        };
                                        inlined_count += 1;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        inlined_count
    }
}

impl OptimizationPass for PgoOptimizationPass {
    fn name(&self) -> &'static str {
        "ProfileGuidedOptimization"
    }

    fn run(&self, module: &mut SirModule) -> Result<bool, Vec<Diagnostic>> {
        let count = self.run_on_module(module);
        Ok(count > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use syntra_diagnostics::Span;
    use syntra_frontend::Type;
    use syntra_sir::ir::{BasicBlock, Instruction, SirFunction, SirParam, Terminator};
    use syntra_syntax::ast::BinaryOp;

    #[test]
    fn inliner_maps_binary_operands_to_their_callee_parameters() {
        let span = Span::new(0, 1);
        let callee = SirFunction {
            name: "subtract_reversed".to_string(),
            params: vec![
                SirParam {
                    id: ValueId(0),
                    name: "left".to_string(),
                    ty: Type::Int,
                },
                SirParam {
                    id: ValueId(1),
                    name: "right".to_string(),
                    ty: Type::Int,
                },
            ],
            return_type: Type::Int,
            blocks: vec![BasicBlock {
                id: syntra_sir::ir::BlockId(0),
                params: vec![],
                instructions: vec![Instruction {
                    result: ValueId(2),
                    ty: Type::Int,
                    op: Op::Binary {
                        op: BinaryOp::Sub,
                        left: ValueId(1),
                        right: ValueId(0),
                    },
                    span,
                }],
                terminator: Terminator::Return(Some(ValueId(2)), span),
            }],
            entry_block: syntra_sir::ir::BlockId(0),
        };
        let caller = SirFunction {
            name: "hot_caller".to_string(),
            params: vec![
                SirParam {
                    id: ValueId(10),
                    name: "x".to_string(),
                    ty: Type::Int,
                },
                SirParam {
                    id: ValueId(11),
                    name: "y".to_string(),
                    ty: Type::Int,
                },
            ],
            return_type: Type::Int,
            blocks: vec![BasicBlock {
                id: syntra_sir::ir::BlockId(0),
                params: vec![],
                instructions: vec![Instruction {
                    result: ValueId(12),
                    ty: Type::Int,
                    op: Op::Call {
                        func_name: "subtract_reversed".to_string(),
                        args: vec![ValueId(10), ValueId(11)],
                    },
                    span,
                }],
                terminator: Terminator::Return(Some(ValueId(12)), span),
            }],
            entry_block: syntra_sir::ir::BlockId(0),
        };
        let mut module = SirModule {
            name: "pgo_operand_mapping".to_string(),
            functions: vec![callee, caller],
            class_sizes: HashMap::new(),
        };

        let pass = PgoOptimizationPass::new(
            ["hot_caller".to_string()].into_iter().collect(),
            HashMap::new(),
        );
        assert_eq!(pass.run_on_module(&mut module), 1);
        assert!(matches!(
            module.functions[1].blocks[0].instructions[0].op,
            Op::Binary {
                op: BinaryOp::Sub,
                left: ValueId(11),
                right: ValueId(10),
            }
        ));
        for function in &module.functions {
            syntra_sir::SirVerifier::new(function)
                .verify()
                .expect("inlined SIR must preserve verifier invariants");
        }
    }

    #[test]
    fn inliner_skips_calls_with_unmatched_arity() {
        let span = Span::new(0, 1);
        let callee = SirFunction {
            name: "add".to_string(),
            params: vec![
                SirParam {
                    id: ValueId(0),
                    name: "a".to_string(),
                    ty: Type::Int,
                },
                SirParam {
                    id: ValueId(1),
                    name: "b".to_string(),
                    ty: Type::Int,
                },
            ],
            return_type: Type::Int,
            blocks: vec![BasicBlock {
                id: syntra_sir::ir::BlockId(0),
                params: vec![],
                instructions: vec![Instruction {
                    result: ValueId(2),
                    ty: Type::Int,
                    op: Op::Binary {
                        op: BinaryOp::Add,
                        left: ValueId(0),
                        right: ValueId(1),
                    },
                    span,
                }],
                terminator: Terminator::Return(Some(ValueId(2)), span),
            }],
            entry_block: syntra_sir::ir::BlockId(0),
        };
        let caller = SirFunction {
            name: "hot_caller".to_string(),
            params: vec![],
            return_type: Type::Int,
            blocks: vec![BasicBlock {
                id: syntra_sir::ir::BlockId(0),
                params: vec![],
                instructions: vec![Instruction {
                    result: ValueId(3),
                    ty: Type::Int,
                    op: Op::Call {
                        func_name: "add".to_string(),
                        args: vec![ValueId(10), ValueId(11), ValueId(12)],
                    },
                    span,
                }],
                terminator: Terminator::Return(Some(ValueId(3)), span),
            }],
            entry_block: syntra_sir::ir::BlockId(0),
        };
        let mut module = SirModule {
            name: "pgo_arity".to_string(),
            functions: vec![callee, caller],
            class_sizes: HashMap::new(),
        };
        let pass = PgoOptimizationPass::new(
            ["hot_caller".to_string()].into_iter().collect(),
            HashMap::new(),
        );

        assert_eq!(pass.run_on_module(&mut module), 0);
        assert!(matches!(
            module.functions[1].blocks[0].instructions[0].op,
            Op::Call { .. }
        ));
    }
}
