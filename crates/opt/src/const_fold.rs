use std::collections::{HashMap, HashSet};
use syntra_sir::ir::*;
use syntra_syntax::ast::BinaryOp;

#[derive(Debug, Clone, Copy)]
enum ConstVal {
    Int(i64),
    Float(f64),
    Bool(bool),
}

pub struct ConstantFoldingPass;

impl Default for ConstantFoldingPass {
    fn default() -> Self {
        Self::new()
    }
}

impl ConstantFoldingPass {
    pub fn new() -> Self {
        Self
    }

    fn compute_rpo_indices(func: &SirFunction) -> Vec<usize> {
        let id_to_idx: HashMap<BlockId, usize> = func
            .blocks
            .iter()
            .enumerate()
            .map(|(i, b)| (b.id, i))
            .collect();
        let mut visited = HashSet::new();
        let mut postorder = Vec::with_capacity(func.blocks.len());

        fn dfs(
            idx: usize,
            func: &SirFunction,
            id_to_idx: &HashMap<BlockId, usize>,
            visited: &mut HashSet<usize>,
            postorder: &mut Vec<usize>,
        ) {
            if !visited.insert(idx) {
                return;
            }
            let block = &func.blocks[idx];
            let mut succs = match &block.terminator {
                Terminator::Return(_, _) => Vec::new(),
                Terminator::Branch(t, _, _) => vec![*t],
                Terminator::CondBranch {
                    then_block,
                    else_block,
                    ..
                } => vec![*then_block, *else_block],
            };
            for inst in &block.instructions {
                if let Op::Guard { deopt_target, .. } = &inst.op {
                    succs.push(*deopt_target);
                }
            }
            for s in succs {
                if let Some(&s_idx) = id_to_idx.get(&s) {
                    dfs(s_idx, func, id_to_idx, visited, postorder);
                }
            }
            postorder.push(idx);
        }

        if let Some(&entry_idx) = id_to_idx.get(&func.entry_block) {
            dfs(entry_idx, func, &id_to_idx, &mut visited, &mut postorder);
        }
        for i in 0..func.blocks.len() {
            if !visited.contains(&i) {
                dfs(i, func, &id_to_idx, &mut visited, &mut postorder);
            }
        }
        postorder.reverse();
        postorder
    }

    pub fn run_on_function(&self, func: &mut SirFunction) -> bool {
        let mut overall_changed = false;
        let rpo = Self::compute_rpo_indices(func);
        let mut known: HashMap<ValueId, ConstVal> = HashMap::new();

        loop {
            let mut pass_changed = false;

            for &block_idx in &rpo {
                let block = &mut func.blocks[block_idx];
                for inst in &mut block.instructions {
                    match &inst.op {
                        Op::ConstInt(i) => {
                            known.insert(inst.result, ConstVal::Int(*i));
                        }
                        Op::ConstFloat(f) => {
                            known.insert(inst.result, ConstVal::Float(*f));
                        }
                        Op::ConstBool(b) => {
                            known.insert(inst.result, ConstVal::Bool(*b));
                        }
                        Op::IntToFloat(val) => {
                            if let Some(ConstVal::Int(i)) = known.get(val) {
                                let f = *i as f64;
                                known.insert(inst.result, ConstVal::Float(f));
                                inst.op = Op::ConstFloat(f);
                                pass_changed = true;
                            }
                        }
                        Op::Binary { op, left, right } => {
                            if let (Some(l), Some(r)) = (known.get(left), known.get(right)) {
                                if let (ConstVal::Int(li), ConstVal::Int(ri)) = (l, r) {
                                    let folded = match op {
                                        BinaryOp::Add => Some(Op::ConstInt(li.wrapping_add(*ri))),
                                        BinaryOp::Sub => Some(Op::ConstInt(li.wrapping_sub(*ri))),
                                        BinaryOp::Mul => Some(Op::ConstInt(li.wrapping_mul(*ri))),
                                        BinaryOp::Div => {
                                            if *ri != 0 {
                                                Some(Op::ConstInt(li.wrapping_div(*ri)))
                                            } else {
                                                None
                                            }
                                        }
                                        BinaryOp::EqualEqual => Some(Op::ConstBool(li == ri)),
                                        BinaryOp::NotEqual => Some(Op::ConstBool(li != ri)),
                                        BinaryOp::Less => Some(Op::ConstBool(li < ri)),
                                        BinaryOp::LessEqual => Some(Op::ConstBool(li <= ri)),
                                        BinaryOp::Greater => Some(Op::ConstBool(li > ri)),
                                        BinaryOp::GreaterEqual => Some(Op::ConstBool(li >= ri)),
                                        BinaryOp::And | BinaryOp::Or => None,
                                        BinaryOp::Mod => {
                                            if *ri != 0 {
                                                Some(Op::ConstInt(li.wrapping_rem(*ri)))
                                            } else {
                                                None
                                            }
                                        }
                                        BinaryOp::BitwiseAnd => Some(Op::ConstInt(li & ri)),
                                        BinaryOp::BitwiseOr => Some(Op::ConstInt(li | ri)),
                                        BinaryOp::BitwiseXor => Some(Op::ConstInt(li ^ ri)),
                                        BinaryOp::Shl => {
                                            Some(Op::ConstInt(li.wrapping_shl((*ri & 63) as u32)))
                                        }
                                        // Signed arithmetic right shift matching native & interpreter `>>`.
                                        BinaryOp::Shr => {
                                            Some(Op::ConstInt(li.wrapping_shr((*ri & 63) as u32)))
                                        }
                                    };

                                    if let Some(new_op) = folded {
                                        match &new_op {
                                            Op::ConstInt(val) => {
                                                known.insert(inst.result, ConstVal::Int(*val));
                                            }
                                            Op::ConstBool(val) => {
                                                known.insert(inst.result, ConstVal::Bool(*val));
                                            }
                                            _ => {}
                                        }
                                        inst.op = new_op;
                                        pass_changed = true;
                                    }
                                } else if let (ConstVal::Float(lf), ConstVal::Float(rf)) = (l, r) {
                                    let folded = match op {
                                        BinaryOp::Add => Some(Op::ConstFloat(*lf + *rf)),
                                        BinaryOp::Sub => Some(Op::ConstFloat(*lf - *rf)),
                                        BinaryOp::Mul => Some(Op::ConstFloat(*lf * *rf)),
                                        BinaryOp::Div => Some(Op::ConstFloat(*lf / *rf)),
                                        BinaryOp::EqualEqual => Some(Op::ConstBool(*lf == *rf)),
                                        BinaryOp::NotEqual => Some(Op::ConstBool(*lf != *rf)),
                                        BinaryOp::Less => Some(Op::ConstBool(*lf < *rf)),
                                        BinaryOp::LessEqual => Some(Op::ConstBool(*lf <= *rf)),
                                        BinaryOp::Greater => Some(Op::ConstBool(*lf > *rf)),
                                        BinaryOp::GreaterEqual => Some(Op::ConstBool(*lf >= *rf)),
                                        _ => None,
                                    };
                                    if let Some(new_op) = folded {
                                        match &new_op {
                                            Op::ConstFloat(val) => {
                                                known.insert(inst.result, ConstVal::Float(*val));
                                            }
                                            Op::ConstBool(val) => {
                                                known.insert(inst.result, ConstVal::Bool(*val));
                                            }
                                            _ => {}
                                        }
                                        inst.op = new_op;
                                        pass_changed = true;
                                    }
                                } else if let (ConstVal::Bool(lb), ConstVal::Bool(rb)) = (l, r) {
                                    let folded = match op {
                                        BinaryOp::EqualEqual => Some(Op::ConstBool(lb == rb)),
                                        BinaryOp::NotEqual => Some(Op::ConstBool(lb != rb)),
                                        BinaryOp::And => Some(Op::ConstBool(*lb && *rb)),
                                        BinaryOp::Or => Some(Op::ConstBool(*lb || *rb)),
                                        _ => None,
                                    };
                                    if let Some(new_op) = folded {
                                        if let Op::ConstBool(val) = new_op {
                                            known.insert(inst.result, ConstVal::Bool(val));
                                        }
                                        inst.op = new_op;
                                        pass_changed = true;
                                    }
                                }
                            }
                        }
                        Op::Call { func_name, args } => {
                            if func_name == "syntra_math_min" && args.len() == 2 {
                                if let (Some(ConstVal::Int(a)), Some(ConstVal::Int(b))) =
                                    (known.get(&args[0]), known.get(&args[1]))
                                {
                                    let m = *a.min(b);
                                    known.insert(inst.result, ConstVal::Int(m));
                                    inst.op = Op::ConstInt(m);
                                    pass_changed = true;
                                }
                            } else if func_name == "syntra_math_max" && args.len() == 2 {
                                if let (Some(ConstVal::Int(a)), Some(ConstVal::Int(b))) =
                                    (known.get(&args[0]), known.get(&args[1]))
                                {
                                    let m = *a.max(b);
                                    known.insert(inst.result, ConstVal::Int(m));
                                    inst.op = Op::ConstInt(m);
                                    pass_changed = true;
                                }
                            } else if func_name == "syntra_math_abs" && args.len() == 1 {
                                if let Some(ConstVal::Int(a)) = known.get(&args[0]) {
                                    let m = a.wrapping_abs();
                                    known.insert(inst.result, ConstVal::Int(m));
                                    inst.op = Op::ConstInt(m);
                                    pass_changed = true;
                                }
                            }
                        }
                        _ => {}
                    }
                }

                // Fold constant conditional branches
                if let Terminator::CondBranch {
                    cond,
                    then_block,
                    then_args,
                    else_block,
                    else_args,
                    span,
                } = &block.terminator
                {
                    if let Some(ConstVal::Bool(b)) = known.get(cond) {
                        if *b {
                            block.terminator =
                                Terminator::Branch(*then_block, then_args.clone(), *span);
                        } else {
                            block.terminator =
                                Terminator::Branch(*else_block, else_args.clone(), *span);
                        }
                        pass_changed = true;
                    }
                }
            }

            if pass_changed {
                overall_changed = true;
            } else {
                break;
            }
        }

        if overall_changed {
            crate::dce::DeadCodeEliminationPass::prune_unreachable_blocks(func);
        }

        overall_changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use syntra_diagnostics::Span;
    use syntra_frontend::Type;
    use syntra_syntax::ast::BinaryOp;

    #[test]
    fn integer_edge_folds_match_wrapping_runtime_semantics_without_panicking() {
        let span = Span::new(0, 1);
        let mut function = SirFunction {
            name: "constant_integer_edges".to_string(),
            params: vec![],
            return_type: Type::Int,
            blocks: vec![BasicBlock {
                id: BlockId(0),
                params: vec![],
                instructions: vec![
                    Instruction {
                        result: ValueId(0),
                        ty: Type::Int,
                        op: Op::ConstInt(i64::MIN),
                        span,
                    },
                    Instruction {
                        result: ValueId(1),
                        ty: Type::Int,
                        op: Op::ConstInt(-1),
                        span,
                    },
                    Instruction {
                        result: ValueId(2),
                        ty: Type::Int,
                        op: Op::Binary {
                            op: BinaryOp::Div,
                            left: ValueId(0),
                            right: ValueId(1),
                        },
                        span,
                    },
                    Instruction {
                        result: ValueId(3),
                        ty: Type::Int,
                        op: Op::Binary {
                            op: BinaryOp::Mod,
                            left: ValueId(0),
                            right: ValueId(1),
                        },
                        span,
                    },
                    Instruction {
                        result: ValueId(4),
                        ty: Type::Int,
                        op: Op::Call {
                            func_name: "syntra_math_abs".to_string(),
                            args: vec![ValueId(0)],
                        },
                        span,
                    },
                    Instruction {
                        result: ValueId(5),
                        ty: Type::Int,
                        op: Op::ConstInt(0),
                        span,
                    },
                    Instruction {
                        result: ValueId(6),
                        ty: Type::Int,
                        op: Op::Binary {
                            op: BinaryOp::Div,
                            left: ValueId(0),
                            right: ValueId(5),
                        },
                        span,
                    },
                ],
                terminator: Terminator::Return(Some(ValueId(6)), span),
            }],
            entry_block: BlockId(0),
        };

        assert!(ConstantFoldingPass::new().run_on_function(&mut function));
        let instructions = &function.blocks[0].instructions;
        assert!(matches!(instructions[2].op, Op::ConstInt(i64::MIN)));
        assert!(matches!(instructions[3].op, Op::ConstInt(0)));
        assert!(matches!(instructions[4].op, Op::ConstInt(i64::MIN)));
        assert!(matches!(
            instructions[6].op,
            Op::Binary {
                op: BinaryOp::Div,
                ..
            }
        ));
    }
}
