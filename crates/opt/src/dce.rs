use std::collections::{HashMap, HashSet};
use syntra_analysis::effects::EffectReport;
use syntra_sir::ir::*;

pub struct DeadCodeEliminationPass;

impl Default for DeadCodeEliminationPass {
    fn default() -> Self {
        Self::new()
    }
}

impl DeadCodeEliminationPass {
    pub fn new() -> Self {
        Self
    }

    pub fn run_on_function(&self, func: &mut SirFunction) -> bool {
        self.run_on_function_with_effects(func, None)
    }

    /// Prunes basic blocks unreachable from `func.entry_block`, preserving SSA dominance invariants.
    pub fn prune_unreachable_blocks(func: &mut SirFunction) -> bool {
        if func.blocks.is_empty() {
            return false;
        }
        let block_map: HashMap<BlockId, usize> = func
            .blocks
            .iter()
            .enumerate()
            .map(|(idx, b)| (b.id, idx))
            .collect();
        let mut reachable: HashSet<BlockId> = HashSet::new();
        let mut worklist: Vec<BlockId> = vec![func.entry_block];
        while let Some(bid) = worklist.pop() {
            if !reachable.insert(bid) {
                continue;
            }
            if let Some(&idx) = block_map.get(&bid) {
                let b = &func.blocks[idx];
                for inst in &b.instructions {
                    if let Op::Guard { deopt_target, .. } = &inst.op {
                        worklist.push(*deopt_target);
                    }
                }
                match &b.terminator {
                    Terminator::Branch(target, _, _) => worklist.push(*target),
                    Terminator::CondBranch {
                        then_block,
                        else_block,
                        ..
                    } => {
                        worklist.push(*then_block);
                        worklist.push(*else_block);
                    }
                    Terminator::Return(_, _) => {}
                }
            }
        }
        let before = func.blocks.len();
        func.blocks.retain(|b| reachable.contains(&b.id));
        func.blocks.len() != before
    }

    pub fn run_on_function_with_effects(
        &self,
        func: &mut SirFunction,
        effects: Option<&EffectReport>,
    ) -> bool {
        let mut overall_changed = Self::prune_unreachable_blocks(func);

        let mut const_ints: HashMap<ValueId, i64> = HashMap::new();
        let mut local_stack_slots: HashSet<ValueId> = HashSet::new();
        for block in &func.blocks {
            for inst in &block.instructions {
                match &inst.op {
                    Op::ConstInt(v) => {
                        const_ints.insert(inst.result, *v);
                    }
                    Op::Alloc {
                        domain: MemoryDomain::Stack,
                        ..
                    } => {
                        local_stack_slots.insert(inst.result);
                    }
                    _ => {}
                }
            }
        }

        loop {
            let mut used: HashSet<ValueId> = HashSet::new();

            // 1. Mark all used values in instructions and terminators
            for block in &func.blocks {
                for inst in &block.instructions {
                    match &inst.op {
                        Op::Binary { left, right, .. } => {
                            used.insert(*left);
                            used.insert(*right);
                        }
                        Op::Store { ptr, val } => {
                            used.insert(*ptr);
                            used.insert(*val);
                        }
                        Op::Load { ptr } => {
                            used.insert(*ptr);
                        }
                        Op::GetField { object, .. } => {
                            used.insert(*object);
                        }
                        Op::SetField { object, val, .. } => {
                            used.insert(*object);
                            used.insert(*val);
                        }
                        Op::AllocArray { len, .. } => {
                            used.insert(*len);
                        }
                        Op::GetIndex { array, index } => {
                            used.insert(*array);
                            used.insert(*index);
                        }
                        Op::SetIndex { array, index, val } => {
                            used.insert(*array);
                            used.insert(*index);
                            used.insert(*val);
                        }
                        Op::ArrayLength { array } => {
                            used.insert(*array);
                        }
                        Op::IntToFloat(val) => {
                            used.insert(*val);
                        }
                        Op::Call { args, .. } => {
                            for a in args {
                                used.insert(*a);
                            }
                        }
                        Op::NewObject { args, .. } => {
                            for a in args {
                                used.insert(*a);
                            }
                        }
                        Op::Guard {
                            cond, deopt_args, ..
                        } => {
                            used.insert(*cond);
                            for a in deopt_args {
                                used.insert(*a);
                            }
                        }
                        Op::ConstInt(_)
                        | Op::ConstFloat(_)
                        | Op::ConstBool(_)
                        | Op::ConstString(_)
                        | Op::ConstNull
                        | Op::Alloc { .. }
                        | Op::FuncAddr { .. } => {}
                    }
                }

                match &block.terminator {
                    Terminator::Return(val, _) => {
                        if let Some(v) = val {
                            used.insert(*v);
                        }
                    }
                    Terminator::Branch(_, args, _) => {
                        for a in args {
                            used.insert(*a);
                        }
                    }
                    Terminator::CondBranch {
                        cond,
                        then_args,
                        else_args,
                        ..
                    } => {
                        used.insert(*cond);
                        for a in then_args {
                            used.insert(*a);
                        }
                        for a in else_args {
                            used.insert(*a);
                        }
                    }
                }
            }

            // 2. Eliminate unused pure instructions
            let mut pass_changed = false;
            for block in &mut func.blocks {
                let initial_len = block.instructions.len();
                block.instructions.retain(|inst| {
                    match &inst.op {
                        // Instructions with side effects or potential traps are ALWAYS kept
                        Op::Store { .. }
                        | Op::SetField { .. }
                        | Op::SetIndex { .. }
                        | Op::NewObject { .. }
                        | Op::Guard { .. }
                        | Op::GetField { .. }
                        | Op::GetIndex { .. }
                        | Op::ArrayLength { .. } => true,
                        Op::Load { ptr } => {
                            if local_stack_slots.contains(ptr) {
                                used.contains(&inst.result)
                            } else {
                                true
                            }
                        }
                        Op::Call { func_name, .. } => {
                            let is_pure_call =
                                effects.is_some_and(|e| e.is_function_pure(func_name));
                            if is_pure_call {
                                used.contains(&inst.result)
                            } else {
                                true
                            }
                        }
                        Op::Binary {
                            op: syntra_syntax::ast::BinaryOp::Div | syntra_syntax::ast::BinaryOp::Mod,
                            right,
                            ..
                        } => {
                            let safe_nonzero = const_ints.get(right).is_some_and(|v| *v != 0);
                            if !safe_nonzero {
                                true
                            } else {
                                used.contains(&inst.result)
                            }
                        }
                        // Pure instructions without side effects can be removed if unused
                        Op::ConstInt(_)
                        | Op::IntToFloat(_)
                        | Op::ConstFloat(_)
                        | Op::ConstBool(_)
                        | Op::ConstString(_)
                        | Op::ConstNull
                        | Op::Binary { .. }
                        | Op::FuncAddr { .. } => used.contains(&inst.result),
                        // Keep allocs for now (stack/heap slots)
                        Op::Alloc { .. } | Op::AllocArray { .. } => true,
                    }
                });
                if block.instructions.len() != initial_len {
                    pass_changed = true;
                }
            }

            // 3. Eliminate unreachable blocks
            let mut reachable: HashSet<BlockId> = HashSet::new();
            let mut worklist = vec![func.entry_block];
            reachable.insert(func.entry_block);

            let block_targets: HashMap<BlockId, Vec<BlockId>> = func
                .blocks
                .iter()
                .map(|b| {
                    let mut targets = match &b.terminator {
                        Terminator::Branch(target, ..) => vec![*target],
                        Terminator::CondBranch {
                            then_block,
                            else_block,
                            ..
                        } => vec![*then_block, *else_block],
                        Terminator::Return(..) => vec![],
                    };
                    for inst in &b.instructions {
                        if let Op::Guard { deopt_target, .. } = &inst.op {
                            targets.push(*deopt_target);
                        }
                    }
                    (b.id, targets)
                })
                .collect();

            while let Some(bid) = worklist.pop() {
                if let Some(targets) = block_targets.get(&bid) {
                    for t in targets {
                        if reachable.insert(*t) {
                            worklist.push(*t);
                        }
                    }
                }
            }

            let initial_blocks_len = func.blocks.len();
            func.blocks.retain(|b| reachable.contains(&b.id));
            if func.blocks.len() != initial_blocks_len {
                pass_changed = true;
            }

            if pass_changed {
                overall_changed = true;
            } else {
                break;
            }
        }

        overall_changed
    }
}
