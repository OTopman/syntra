use crate::OptimizationPass;
use std::collections::{HashMap, HashSet};
use syntra_diagnostics::Diagnostic;
use syntra_sir::ir::{Instruction, MemoryDomain, Op, SirFunction, SirModule, Terminator, ValueId};

/// Profile-Guided Optimization (PGO) pass (Track C / Subsystem 9)
/// Consumes deterministic profile lockfile metadata (profile.synlock) to drive:
/// 1. Hot function prioritization (combining `hot_functions` and `function_calls` counts)
/// 2. Inlining of small single-block leaf functions (including lowered param `Alloc`+`Store`+`Load` frames!)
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
            || self.function_calls.get(name).copied().unwrap_or(0) >= 2
    }

    fn max_value_id(func: &SirFunction) -> usize {
        let mut max_id = 0usize;
        for p in &func.params {
            max_id = max_id.max(p.id.0);
        }
        for b in &func.blocks {
            for (pid, _) in &b.params {
                max_id = max_id.max(pid.0);
            }
            for inst in &b.instructions {
                max_id = max_id.max(inst.result.0);
            }
        }
        max_id
    }

    /// Checks whether a single-block leaf function is safe to inline (up to 16 instructions,
    /// no calls/allocations outside local stack parameter slots, no guards/traps, returns a value).
    fn is_inlinable_leaf(func: &SirFunction) -> bool {
        if func.blocks.len() != 1 {
            return false;
        }
        let bb = &func.blocks[0];
        if !bb.params.is_empty() || bb.instructions.is_empty() || bb.instructions.len() > 16 {
            return false;
        }
        if !matches!(bb.terminator, Terminator::Return(Some(_), _)) {
            return false;
        }
        let mut local_slots: HashSet<ValueId> = HashSet::new();
        for inst in &bb.instructions {
            match &inst.op {
                Op::Alloc {
                    domain: MemoryDomain::Stack,
                    ..
                } => {
                    local_slots.insert(inst.result);
                }
                Op::Store { ptr, .. } | Op::Load { ptr } => {
                    if !local_slots.contains(ptr) {
                        return false;
                    }
                }
                Op::ConstInt(_)
                | Op::ConstFloat(_)
                | Op::ConstBool(_)
                | Op::ConstString(_)
                | Op::ConstNull
                | Op::IntToFloat(_)
                | Op::Binary { .. } => {}
                _ => return false,
            }
        }
        true
    }

    /// Attempts to inline a single-block leaf function call site into `new_insts`, producing
    /// the original call's `result` `ValueId`. Handles both direct-SSA leaves and lowered
    /// Syntra functions with parameter `Alloc` + `Store` + `Load` frames!
    fn try_inline_leaf(
        call_inst: &Instruction,
        args: &[ValueId],
        leaf: &SirFunction,
        value_types: &HashMap<ValueId, syntra_frontend::Type>,
        next_val_id: &mut usize,
        out_insts: &mut Vec<Instruction>,
    ) -> bool {
        let Terminator::Return(Some(ret_val), _) = leaf.blocks[0].terminator else {
            return false;
        };
        if args.len() != leaf.params.len() || call_inst.ty != leaf.return_type {
            return false;
        }
        if !args
            .iter()
            .zip(&leaf.params)
            .all(|(arg, param)| value_types.get(arg) == Some(&param.ty))
        {
            return false;
        }

        // Map leaf parameter ValueIds -> caller argument ValueIds
        let mut val_map: HashMap<ValueId, ValueId> = HashMap::new();
        for (param, &arg) in leaf.params.iter().zip(args.iter()) {
            val_map.insert(param.id, arg);
        }

        // Forward single-store local stack slots (the standard lowered parameter/local pattern)
        // directly to their stored values ONLY when:
        //   1. The slot has exactly 1 Store in the entry block (never 0 stores),
        //   2. Every use of the slot is solely as `Store.ptr` or `Load.ptr` (never escapes as a value),
        //   3. The single Store strictly precedes every Load of the slot in block order.
        let bb = &leaf.blocks[0];
        let mut stack_alloc_slots: HashSet<ValueId> = HashSet::new();
        for inst in &bb.instructions {
            if matches!(
                &inst.op,
                Op::Alloc {
                    domain: MemoryDomain::Stack,
                    ..
                }
            ) {
                stack_alloc_slots.insert(inst.result);
            }
        }
        let mut slot_store_pos: HashMap<ValueId, (usize, usize)> = HashMap::new(); // (count, first_idx)
        let mut slot_first_load: HashMap<ValueId, usize> = HashMap::new();
        let mut slot_disqualified: HashSet<ValueId> = HashSet::new();
        for (idx, inst) in bb.instructions.iter().enumerate() {
            match &inst.op {
                Op::Store { ptr, val } => {
                    if stack_alloc_slots.contains(ptr) {
                        let entry = slot_store_pos.entry(*ptr).or_insert((0, idx));
                        entry.0 += 1;
                    }
                    if stack_alloc_slots.contains(val) {
                        slot_disqualified.insert(*val);
                    }
                }
                Op::Load { ptr } => {
                    if stack_alloc_slots.contains(ptr) {
                        slot_first_load.entry(*ptr).or_insert(idx);
                    }
                }
                other => {
                    let ops: Vec<ValueId> = match other {
                        Op::Binary { left, right, .. } => vec![*left, *right],
                        Op::GetField { object, .. } => vec![*object],
                        Op::SetField { object, val, .. } => vec![*object, *val],
                        Op::AllocArray { len, .. } => vec![*len],
                        Op::GetIndex { array, index } => vec![*array, *index],
                        Op::SetIndex { array, index, val } => vec![*array, *index, *val],
                        Op::ArrayLength { array } => vec![*array],
                        Op::IntToFloat(v) => vec![*v],
                        Op::Call { args, .. } | Op::NewObject { args, .. } => args.clone(),
                        Op::Guard {
                            cond, deopt_args, ..
                        } => std::iter::once(*cond)
                            .chain(deopt_args.iter().copied())
                            .collect(),
                        _ => Vec::new(),
                    };
                    for op_id in ops {
                        if stack_alloc_slots.contains(&op_id) {
                            slot_disqualified.insert(op_id);
                        }
                    }
                }
            }
        }
        if stack_alloc_slots.contains(&ret_val) {
            slot_disqualified.insert(ret_val);
        }
        let mut forwardable_slots: HashSet<ValueId> = HashSet::new();
        for &slot in &stack_alloc_slots {
            if slot_disqualified.contains(&slot) {
                continue;
            }
            if let Some(&(count, store_idx)) = slot_store_pos.get(&slot) {
                let load_order_ok = slot_first_load
                    .get(&slot)
                    .map(|&first_load| store_idx < first_load)
                    .unwrap_or(true);
                if count == 1 && load_order_ok {
                    forwardable_slots.insert(slot);
                }
            }
        }
        let mut slot_current_val: HashMap<ValueId, ValueId> = HashMap::new();
        let mut emitted: Vec<Instruction> = Vec::with_capacity(bb.instructions.len());
        let mut final_val_map = val_map.clone();

        for inst in &bb.instructions {
            match &inst.op {
                Op::Alloc {
                    domain: MemoryDomain::Stack,
                    ..
                } if forwardable_slots.contains(&inst.result) => {
                    // Forwarded slot — elide Alloc
                    continue;
                }
                Op::Store { ptr, val } if forwardable_slots.contains(ptr) => {
                    let mapped_v = final_val_map.get(val).copied().unwrap_or(*val);
                    slot_current_val.insert(*ptr, mapped_v);
                    continue;
                }
                Op::Load { ptr } => {
                    if forwardable_slots.contains(ptr) {
                        if let Some(&forwarded) = slot_current_val.get(ptr) {
                            final_val_map.insert(inst.result, forwarded);
                            continue;
                        }
                    }
                    let mapped_ptr = final_val_map.get(ptr).copied().unwrap_or(*ptr);
                    let fresh = if inst.result == ret_val {
                        call_inst.result
                    } else {
                        let id = ValueId(*next_val_id);
                        *next_val_id += 1;
                        id
                    };
                    final_val_map.insert(inst.result, fresh);
                    emitted.push(Instruction {
                        result: fresh,
                        ty: inst.ty.clone(),
                        op: Op::Load { ptr: mapped_ptr },
                        span: call_inst.span,
                    });
                }
                Op::Alloc { domain, ty } => {
                    let fresh = ValueId(*next_val_id);
                    *next_val_id += 1;
                    final_val_map.insert(inst.result, fresh);
                    emitted.push(Instruction {
                        result: fresh,
                        ty: inst.ty.clone(),
                        op: Op::Alloc {
                            domain: *domain,
                            ty: ty.clone(),
                        },
                        span: call_inst.span,
                    });
                }
                Op::Store { ptr, val } => {
                    let mapped_ptr = final_val_map.get(ptr).copied().unwrap_or(*ptr);
                    let mapped_val = final_val_map.get(val).copied().unwrap_or(*val);
                    let fresh = ValueId(*next_val_id);
                    *next_val_id += 1;
                    final_val_map.insert(inst.result, fresh);
                    emitted.push(Instruction {
                        result: fresh,
                        ty: inst.ty.clone(),
                        op: Op::Store {
                            ptr: mapped_ptr,
                            val: mapped_val,
                        },
                        span: call_inst.span,
                    });
                }
                Op::Binary { op, left, right } => {
                    let ml = final_val_map.get(left).copied().unwrap_or(*left);
                    let mr = final_val_map.get(right).copied().unwrap_or(*right);
                    let fresh = if inst.result == ret_val {
                        call_inst.result
                    } else {
                        let id = ValueId(*next_val_id);
                        *next_val_id += 1;
                        id
                    };
                    final_val_map.insert(inst.result, fresh);
                    emitted.push(Instruction {
                        result: fresh,
                        ty: inst.ty.clone(),
                        op: Op::Binary {
                            op: *op,
                            left: ml,
                            right: mr,
                        },
                        span: call_inst.span,
                    });
                }
                Op::IntToFloat(v) => {
                    let mv = final_val_map.get(v).copied().unwrap_or(*v);
                    let fresh = if inst.result == ret_val {
                        call_inst.result
                    } else {
                        let id = ValueId(*next_val_id);
                        *next_val_id += 1;
                        id
                    };
                    final_val_map.insert(inst.result, fresh);
                    emitted.push(Instruction {
                        result: fresh,
                        ty: inst.ty.clone(),
                        op: Op::IntToFloat(mv),
                        span: call_inst.span,
                    });
                }
                Op::ConstInt(_)
                | Op::ConstFloat(_)
                | Op::ConstBool(_)
                | Op::ConstString(_)
                | Op::ConstNull => {
                    let fresh = if inst.result == ret_val {
                        call_inst.result
                    } else {
                        let id = ValueId(*next_val_id);
                        *next_val_id += 1;
                        id
                    };
                    final_val_map.insert(inst.result, fresh);
                    emitted.push(Instruction {
                        result: fresh,
                        ty: inst.ty.clone(),
                        op: inst.op.clone(),
                        span: call_inst.span,
                    });
                }
                _ => return false,
            }
        }

        // Verify that `call_inst.result` was actually defined by the emitted instructions
        // (e.g. if the leaf was `func id(int x): int { return x; }`, `ret_val` mapped directly to arg).
        if !emitted.iter().any(|i| i.result == call_inst.result) {
            return false;
        }
        out_insts.extend(emitted);
        true
    }

    /// Run PGO pass across all functions in the module
    pub fn run_on_module(&self, module: &mut SirModule) -> usize {
        let mut inlined_count = 0;

        // Collect small single-block leaf functions (including lowered param stack frames)
        let mut leaf_candidates = HashMap::new();
        for func in &module.functions {
            if Self::is_inlinable_leaf(func) {
                leaf_candidates.insert(func.name.clone(), func.clone());
            }
        }

        // For each hot function (or function calling a hot leaf), inline leaf calls
        for func in &mut module.functions {
            let caller_is_hot = self.is_hot(&func.name);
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

            let mut next_val_id = Self::max_value_id(func) + 1;

            for bb in &mut func.blocks {
                let old_insts = std::mem::take(&mut bb.instructions);
                let mut new_insts = Vec::with_capacity(old_insts.len());

                for inst in old_insts {
                    let mut inlined = false;
                    if let Op::Call {
                        ref func_name,
                        ref args,
                    } = inst.op
                    {
                        let callee_is_hot = self.is_hot(func_name);
                        if (caller_is_hot || callee_is_hot) && func_name != &func.name {
                            if let Some(leaf) = leaf_candidates.get(func_name) {
                                if Self::try_inline_leaf(
                                    &inst,
                                    args,
                                    leaf,
                                    &value_types,
                                    &mut next_val_id,
                                    &mut new_insts,
                                ) {
                                    inlined = true;
                                    inlined_count += 1;
                                }
                            }
                        }
                    }
                    if !inlined {
                        new_insts.push(inst);
                    }
                }

                bb.instructions = new_insts;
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
            extern_funcs: Vec::new(),
            ..Default::default()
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
                .with_module(&module)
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
            extern_funcs: Vec::new(),
            ..Default::default()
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
