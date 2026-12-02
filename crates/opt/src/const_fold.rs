use std::collections::HashMap;
use syntra_sir::ir::*;
use syntra_syntax::ast::BinaryOp;

#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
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

    pub fn run_on_function(&self, func: &mut SirFunction) -> bool {
        let mut changed = false;
        let mut known: HashMap<ValueId, ConstVal> = HashMap::new();

        for block in &mut func.blocks {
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
                                    BinaryOp::Shl => Some(Op::ConstInt(li << (ri & 63))),
                                    BinaryOp::Shr => {
                                        Some(Op::ConstInt(((*li as u64) >> (ri & 63)) as i64))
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
                                    changed = true;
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
                                    changed = true;
                                }
                            }
                        }
                    }
                    Op::Call { func_name, args } => {
                        if (func_name == "syntra_math_min" || func_name == "min") && args.len() == 2
                        {
                            if let (Some(ConstVal::Int(a)), Some(ConstVal::Int(b))) =
                                (known.get(&args[0]), known.get(&args[1]))
                            {
                                let m = *a.min(b);
                                known.insert(inst.result, ConstVal::Int(m));
                                inst.op = Op::ConstInt(m);
                                changed = true;
                            }
                        } else if (func_name == "syntra_math_max" || func_name == "max")
                            && args.len() == 2
                        {
                            if let (Some(ConstVal::Int(a)), Some(ConstVal::Int(b))) =
                                (known.get(&args[0]), known.get(&args[1]))
                            {
                                let m = *a.max(b);
                                known.insert(inst.result, ConstVal::Int(m));
                                inst.op = Op::ConstInt(m);
                                changed = true;
                            }
                        } else if (func_name == "syntra_math_abs" || func_name == "abs")
                            && args.len() == 1
                        {
                            if let Some(ConstVal::Int(a)) = known.get(&args[0]) {
                                let m = a.wrapping_abs();
                                known.insert(inst.result, ConstVal::Int(m));
                                inst.op = Op::ConstInt(m);
                                changed = true;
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
                    changed = true;
                }
            }
        }

        changed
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
