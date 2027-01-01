use std::collections::{HashMap, HashSet};
use syntra_analysis::escape::{EscapeAnalyzer, EscapeState};
use syntra_frontend::Type;
use syntra_sir::ir::{
    BlockId, Instruction, MemoryDomain, Op, SirFunction, SirModule, Terminator, ValueId,
};

pub struct EscapePromotionPass;

impl Default for EscapePromotionPass {
    fn default() -> Self {
        Self::new()
    }
}

struct TrivialCtor {
    class_name: String,
    this_id: ValueId,
    params: Vec<ValueId>,
    instructions: Vec<Instruction>,
}

impl EscapePromotionPass {
    pub fn new() -> Self {
        Self
    }

    pub fn run_on_module(&self, module: &mut SirModule) -> usize {
        let escape_report = EscapeAnalyzer::analyze_module(module);
        let mut total_promoted = 0;

        const MAX_STACK_PROMOTE_BYTES: usize = 256;
        let non_trivial_ctors: HashSet<String> = module
            .functions
            .iter()
            .filter(|f| f.name.ends_with("_new"))
            .filter(|f| {
                // Any constructor with >1 block or any side-effecting or trapping op
                // (besides syntra_obj_set_type) must NOT be silently dropped.
                f.blocks.len() > 1
                    || f.blocks[0].instructions.iter().any(|inst| match &inst.op {
                        Op::SetField { .. }
                        | Op::GetField { .. }
                        | Op::Store { .. }
                        | Op::SetIndex { .. }
                        | Op::GetIndex { .. }
                        | Op::AllocArray { .. }
                        | Op::Guard { .. }
                        | Op::NewObject { .. } => true,
                        Op::Binary { op, .. } => matches!(
                            op,
                            syntra_syntax::ast::BinaryOp::Div | syntra_syntax::ast::BinaryOp::Mod
                        ),
                        Op::Call { func_name, .. } => func_name != "syntra_obj_set_type",
                        _ => false,
                    })
            })
            .map(|f| f.name.clone())
            .collect();
        let class_sizes = module.class_sizes.clone();

        // 1. Direct acyclic stack promotion for Op::Alloc and side-effect-free Op::NewObject.
        for func in &mut module.functions {
            let promotable_ids: HashSet<_> = escape_report
                .facts
                .iter()
                .filter(|f| f.function_name == func.name && f.stack_promotion_candidate)
                .map(|f| f.value_id)
                .collect();

            if promotable_ids.is_empty() {
                continue;
            }

            total_promoted += Self::run_on_function_checked(
                func,
                &promotable_ids,
                &class_sizes,
                &non_trivial_ctors,
                MAX_STACK_PROMOTE_BYTES,
            );
        }

        // 2. Stack-inline non-escaping trivial `Class_new` constructors so short-lived
        //    objects (including iteration-local objects inside hot loops) allocate on
        //    the stack (hoisted to entry block) and can be scalar-replaced by LLVM SROA.
        let trivial_ctors = Self::collect_trivial_constructors(module, MAX_STACK_PROMOTE_BYTES);
        if !trivial_ctors.is_empty() {
            let no_escape_by_fn: HashMap<String, HashMap<ValueId, bool>> = {
                let mut map: HashMap<String, HashMap<ValueId, bool>> = HashMap::new();
                for fact in &escape_report.facts {
                    if fact.escape_state == EscapeState::NoEscape {
                        map.entry(fact.function_name.clone())
                            .or_default()
                            .insert(fact.value_id, fact.stack_promotion_candidate);
                    }
                }
                map
            };

            for func in &mut module.functions {
                let Some(candidates) = no_escape_by_fn.get(&func.name) else {
                    continue;
                };
                total_promoted += Self::inline_non_escaping_constructors(
                    func,
                    &trivial_ctors,
                    &class_sizes,
                    candidates,
                );
            }
        }

        total_promoted
    }

    pub fn run_on_function(func: &mut SirFunction, promotable_ids: &HashSet<ValueId>) -> usize {
        Self::run_on_function_checked(func, promotable_ids, &HashMap::new(), &HashSet::new(), 256)
    }

    fn run_on_function_checked(
        func: &mut SirFunction,
        promotable_ids: &HashSet<ValueId>,
        class_sizes: &HashMap<String, usize>,
        non_trivial_ctors: &HashSet<String>,
        max_bytes: usize,
    ) -> usize {
        let mut promoted = 0;

        for block in &mut func.blocks {
            for inst in &mut block.instructions {
                if !promotable_ids.contains(&inst.result) {
                    continue;
                }
                match &mut inst.op {
                    Op::Alloc { domain, ty } if *domain != MemoryDomain::Stack => {
                        let size_ok = match ty {
                            Type::Class(c) | Type::Enum(c) | Type::GenericInstance(c, _) => {
                                // Fail closed when class/enum byte size is unknown!
                                class_sizes.get(c).copied().unwrap_or(usize::MAX) <= max_bytes
                            }
                            _ => true,
                        };
                        if size_ok {
                            *domain = MemoryDomain::Stack;
                            promoted += 1;
                        }
                    }
                    Op::NewObject {
                        class_name,
                        domain,
                        args,
                    } if *domain != MemoryDomain::Stack && args.is_empty() => {
                        let ctor_name = format!("{class_name}_new");
                        let size_ok =
                            class_sizes.get(class_name).copied().unwrap_or(usize::MAX) <= max_bytes;
                        if size_ok && !non_trivial_ctors.contains(&ctor_name) {
                            let ty = Type::Class(class_name.clone());
                            inst.op = Op::Alloc {
                                domain: MemoryDomain::Stack,
                                ty,
                            };
                            promoted += 1;
                        }
                    }
                    _ => {}
                }
            }
        }

        promoted
    }

    fn collect_trivial_constructors(
        module: &SirModule,
        max_bytes: usize,
    ) -> HashMap<String, TrivialCtor> {
        let mut ctors = HashMap::new();
        for func in &module.functions {
            if !func.name.ends_with("_new") || func.blocks.len() != 1 {
                continue;
            }
            let block = &func.blocks[0];
            if !block.params.is_empty() {
                continue;
            }
            let Terminator::Return(Some(ret_val), _) = block.terminator else {
                continue;
            };

            let mut found_this: Option<(ValueId, String)> = None;
            let mut valid = true;
            for inst in &block.instructions {
                if let Op::Alloc { domain, ty } = &inst.op {
                    if *domain != MemoryDomain::Stack {
                        if found_this.is_some() {
                            valid = false;
                            break;
                        }
                        match ty {
                            Type::Class(cls_name) => {
                                found_this = Some((inst.result, cls_name.clone()));
                            }
                            _ => {
                                valid = false;
                                break;
                            }
                        }
                    }
                }
            }
            let Some((this_id, class_name)) = found_this else {
                continue;
            };
            let Some(&cls_size) = module.class_sizes.get(&class_name) else {
                continue;
            };
            if !valid || ret_val != this_id || cls_size > max_bytes {
                continue;
            }

            // Verify every instruction in the constructor is pure/local and never escapes `this_id`.
            for inst in &block.instructions {
                let ok = match &inst.op {
                    Op::Alloc { domain, .. } => {
                        inst.result == this_id || *domain == MemoryDomain::Stack
                    }
                    Op::ConstInt(_)
                    | Op::ConstFloat(_)
                    | Op::ConstBool(_)
                    | Op::ConstString(_)
                    | Op::ConstNull => true,
                    Op::Binary { left, right, .. } => *left != this_id && *right != this_id,
                    Op::Load { ptr } => *ptr != this_id,
                    Op::Store { ptr, val } => *ptr != this_id && *val != this_id,
                    Op::GetField { .. } => true,
                    Op::SetField { val, .. } => *val != this_id,
                    Op::Call { func_name, args } => {
                        func_name == "syntra_obj_set_type" && args.first().copied() == Some(this_id)
                    }
                    _ => false,
                };
                if !ok {
                    valid = false;
                    break;
                }
            }

            if valid {
                ctors.insert(
                    func.name.clone(),
                    TrivialCtor {
                        class_name,
                        this_id,
                        params: func.params.iter().map(|p| p.id).collect(),
                        instructions: block.instructions.clone(),
                    },
                );
            }
        }
        ctors
    }

    fn inline_non_escaping_constructors(
        func: &mut SirFunction,
        trivial_ctors: &HashMap<String, TrivialCtor>,
        class_sizes: &HashMap<String, usize>,
        no_escape_candidates: &HashMap<ValueId, bool>,
    ) -> usize {
        // Reject functions using block params conservatively.
        if func.blocks.iter().any(|b| !b.params.is_empty()) {
            return 0;
        }

        // First identify which call sites in `func` are safe to stack-inline.
        let mut sites: Vec<(BlockId, usize, String, bool)> = Vec::new();
        let mut dominators: Option<HashMap<BlockId, HashSet<BlockId>>> = None;

        for block in &func.blocks {
            for (inst_idx, inst) in block.instructions.iter().enumerate() {
                let Some(&is_acyclic) = no_escape_candidates.get(&inst.result) else {
                    continue;
                };
                let Op::Call { func_name, args } = &inst.op else {
                    continue;
                };
                if func_name == &func.name {
                    continue;
                }
                let Some(ctor) = trivial_ctors.get(func_name) else {
                    continue;
                };
                if args.len() != ctor.params.len() {
                    continue;
                }
                if !is_acyclic {
                    let doms = dominators.get_or_insert_with(|| compute_dominators(func));
                    if !is_loop_iteration_local(func, block.id, inst_idx, inst.result, doms) {
                        continue;
                    }
                }
                sites.push((block.id, inst_idx, func_name.clone(), !is_acyclic));
            }
        }

        if sites.is_empty() {
            return 0;
        }

        let mut next_val_id = max_value_id(func) + 1;
        let mut promoted = 0;
        let entry_block_id = func.entry_block;
        // Hoist all loop-local stack allocations to the function entry block so the stack
        // frame stays O(1) across arbitrarily many loop iterations!
        let mut entry_hoisted_allocs: Vec<Instruction> = Vec::new();

        // Group sites by block and process each block once so indices stay valid.
        let mut sites_by_block: HashMap<BlockId, HashMap<usize, (String, bool)>> = HashMap::new();
        for (bid, idx, name, in_loop) in sites {
            sites_by_block
                .entry(bid)
                .or_default()
                .insert(idx, (name, in_loop));
        }

        for block in &mut func.blocks {
            let Some(block_sites) = sites_by_block.get(&block.id) else {
                continue;
            };
            let old_insts = std::mem::take(&mut block.instructions);
            let mut new_insts = Vec::with_capacity(old_insts.len() + block_sites.len() * 8);

            for (idx, inst) in old_insts.into_iter().enumerate() {
                let Some((ctor_name, in_loop)) = block_sites.get(&idx) else {
                    new_insts.push(inst);
                    continue;
                };
                let ctor = &trivial_ctors[ctor_name];
                let Op::Call { args, .. } = &inst.op else {
                    new_insts.push(inst);
                    continue;
                };

                let mut val_map: HashMap<ValueId, ValueId> = HashMap::new();
                for (&p_id, &arg_id) in ctor.params.iter().zip(args.iter()) {
                    val_map.insert(p_id, arg_id);
                }
                val_map.insert(ctor.this_id, inst.result);

                // For loop-local objects, hoist the stack alloc to entry block and zero-init
                // any unwritten 8-byte slots at each iteration before running the constructor body.
                let hoisted = *in_loop && block.id != entry_block_id;
                if hoisted {
                    entry_hoisted_allocs.push(Instruction {
                        result: inst.result,
                        ty: inst.ty.clone(),
                        op: Op::Alloc {
                            domain: MemoryDomain::Stack,
                            ty: Type::Class(ctor.class_name.clone()),
                        },
                        span: inst.span,
                    });
                    let set_offsets: HashSet<usize> = ctor
                        .instructions
                        .iter()
                        .filter_map(|ci| match &ci.op {
                            Op::SetField { object, offset, .. } if *object == ctor.this_id => {
                                Some(*offset)
                            }
                            _ => None,
                        })
                        .collect();
                    let cls_size = class_sizes.get(&ctor.class_name).copied().unwrap_or(8);
                    let mut off = 0usize;
                    while off < cls_size {
                        if !set_offsets.contains(&off) {
                            let z = ValueId(next_val_id);
                            next_val_id += 1;
                            new_insts.push(Instruction {
                                result: z,
                                ty: Type::Int,
                                op: Op::ConstInt(0),
                                span: inst.span,
                            });
                            let st = ValueId(next_val_id);
                            next_val_id += 1;
                            new_insts.push(Instruction {
                                result: st,
                                ty: Type::Void,
                                op: Op::SetField {
                                    object: inst.result,
                                    field_name: format!("__zero_{off}"),
                                    offset: off,
                                    val: z,
                                },
                                span: inst.span,
                            });
                        }
                        off += 8;
                    }
                }

                // Emit constructor body instructions (hoisting internal stack allocs if in loop).
                for c_inst in &ctor.instructions {
                    if let Op::Call { func_name, .. } = &c_inst.op {
                        if func_name == "syntra_obj_set_type" {
                            continue;
                        }
                    }

                    if c_inst.result == ctor.this_id && hoisted {
                        continue;
                    }

                    let mapped_res = if c_inst.result == ctor.this_id {
                        inst.result
                    } else {
                        let fresh = ValueId(next_val_id);
                        next_val_id += 1;
                        val_map.insert(c_inst.result, fresh);
                        fresh
                    };

                    let mapped_op = if c_inst.result == ctor.this_id {
                        Op::Alloc {
                            domain: MemoryDomain::Stack,
                            ty: Type::Class(ctor.class_name.clone()),
                        }
                    } else {
                        remap_op(&c_inst.op, &val_map)
                    };

                    let mapped_ty = if c_inst.result == ctor.this_id {
                        inst.ty.clone()
                    } else {
                        c_inst.ty.clone()
                    };

                    let emitted = Instruction {
                        result: mapped_res,
                        ty: mapped_ty,
                        op: mapped_op,
                        span: inst.span,
                    };
                    if hoisted
                        && matches!(
                            emitted.op,
                            Op::Alloc {
                                domain: MemoryDomain::Stack,
                                ..
                            }
                        )
                    {
                        entry_hoisted_allocs.push(emitted);
                    } else {
                        new_insts.push(emitted);
                    }
                }
                promoted += 1;
            }

            block.instructions = new_insts;
        }

        if !entry_hoisted_allocs.is_empty() {
            if let Some(entry_bb) = func.blocks.iter_mut().find(|b| b.id == entry_block_id) {
                entry_hoisted_allocs.append(&mut entry_bb.instructions);
                entry_bb.instructions = entry_hoisted_allocs;
            }
        }

        promoted
    }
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

fn remap_val(v: ValueId, map: &HashMap<ValueId, ValueId>) -> ValueId {
    map.get(&v).copied().unwrap_or(v)
}

fn remap_op(op: &Op, map: &HashMap<ValueId, ValueId>) -> Op {
    match op {
        Op::ConstInt(v) => Op::ConstInt(*v),
        Op::ConstFloat(v) => Op::ConstFloat(*v),
        Op::ConstBool(v) => Op::ConstBool(*v),
        Op::ConstString(s) => Op::ConstString(s.clone()),
        Op::ConstNull => Op::ConstNull,
        Op::Binary { op, left, right } => Op::Binary {
            op: *op,
            left: remap_val(*left, map),
            right: remap_val(*right, map),
        },
        Op::Alloc { domain, ty } => Op::Alloc {
            domain: *domain,
            ty: ty.clone(),
        },
        Op::Load { ptr } => Op::Load {
            ptr: remap_val(*ptr, map),
        },
        Op::Store { ptr, val } => Op::Store {
            ptr: remap_val(*ptr, map),
            val: remap_val(*val, map),
        },
        Op::GetField {
            object,
            field_name,
            offset,
        } => Op::GetField {
            object: remap_val(*object, map),
            field_name: field_name.clone(),
            offset: *offset,
        },
        Op::SetField {
            object,
            field_name,
            offset,
            val,
        } => Op::SetField {
            object: remap_val(*object, map),
            field_name: field_name.clone(),
            offset: *offset,
            val: remap_val(*val, map),
        },
        Op::AllocArray { elem_ty, len } => Op::AllocArray {
            elem_ty: elem_ty.clone(),
            len: remap_val(*len, map),
        },
        Op::GetIndex { array, index } => Op::GetIndex {
            array: remap_val(*array, map),
            index: remap_val(*index, map),
        },
        Op::SetIndex { array, index, val } => Op::SetIndex {
            array: remap_val(*array, map),
            index: remap_val(*index, map),
            val: remap_val(*val, map),
        },
        Op::ArrayLength { array } => Op::ArrayLength {
            array: remap_val(*array, map),
        },
        Op::IntToFloat(val) => Op::IntToFloat(remap_val(*val, map)),
        Op::Call { func_name, args } => Op::Call {
            func_name: func_name.clone(),
            args: args.iter().map(|a| remap_val(*a, map)).collect(),
        },
        Op::NewObject {
            class_name,
            domain,
            args,
        } => Op::NewObject {
            class_name: class_name.clone(),
            domain: *domain,
            args: args.iter().map(|a| remap_val(*a, map)).collect(),
        },
        Op::FuncAddr { func_name } => Op::FuncAddr {
            func_name: func_name.clone(),
        },
        Op::Guard {
            cond,
            deopt_target,
            deopt_args,
            reason,
        } => Op::Guard {
            cond: remap_val(*cond, map),
            deopt_target: *deopt_target,
            deopt_args: deopt_args.iter().map(|a| remap_val(*a, map)).collect(),
            reason: reason.clone(),
        },
    }
}

fn op_operands(op: &Op) -> Vec<ValueId> {
    match op {
        Op::Binary { left, right, .. } => vec![*left, *right],
        Op::Load { ptr } => vec![*ptr],
        Op::Store { ptr, val } => vec![*ptr, *val],
        Op::GetField { object, .. } => vec![*object],
        Op::SetField { object, val, .. } => vec![*object, *val],
        Op::AllocArray { len, .. } => vec![*len],
        Op::GetIndex { array, index } => vec![*array, *index],
        Op::SetIndex { array, index, val } => vec![*array, *index, *val],
        Op::ArrayLength { array } => vec![*array],
        Op::IntToFloat(val) => vec![*val],
        Op::Call { args, .. } | Op::NewObject { args, .. } => args.clone(),
        Op::Guard {
            cond, deopt_args, ..
        } => std::iter::once(*cond)
            .chain(deopt_args.iter().copied())
            .collect(),
        Op::ConstInt(_)
        | Op::ConstFloat(_)
        | Op::ConstBool(_)
        | Op::ConstString(_)
        | Op::ConstNull
        | Op::Alloc { .. }
        | Op::FuncAddr { .. } => Vec::new(),
    }
}

fn terminator_operands(term: &Terminator) -> Vec<ValueId> {
    match term {
        Terminator::Return(Some(v), _) => vec![*v],
        Terminator::Return(None, _) => Vec::new(),
        Terminator::Branch(_, args, _) => args.clone(),
        Terminator::CondBranch {
            cond,
            then_args,
            else_args,
            ..
        } => std::iter::once(*cond)
            .chain(then_args.iter().copied())
            .chain(else_args.iter().copied())
            .collect(),
    }
}

fn compute_dominators(func: &SirFunction) -> HashMap<BlockId, HashSet<BlockId>> {
    let all_blocks: HashSet<BlockId> = func.blocks.iter().map(|b| b.id).collect();
    let mut preds: HashMap<BlockId, Vec<BlockId>> = HashMap::new();
    for b in &func.blocks {
        preds.entry(b.id).or_default();
        match &b.terminator {
            Terminator::Return(_, _) => {}
            Terminator::Branch(t, _, _) => {
                preds.entry(*t).or_default().push(b.id);
            }
            Terminator::CondBranch {
                then_block,
                else_block,
                ..
            } => {
                preds.entry(*then_block).or_default().push(b.id);
                preds.entry(*else_block).or_default().push(b.id);
            }
        }
        for inst in &b.instructions {
            if let Op::Guard { deopt_target, .. } = &inst.op {
                preds.entry(*deopt_target).or_default().push(b.id);
            }
        }
    }

    let mut doms: HashMap<BlockId, HashSet<BlockId>> = HashMap::new();
    for &bid in &all_blocks {
        if bid == func.entry_block {
            let mut s = HashSet::new();
            s.insert(bid);
            doms.insert(bid, s);
        } else {
            doms.insert(bid, all_blocks.clone());
        }
    }

    let mut changed = true;
    while changed {
        changed = false;
        for b in &func.blocks {
            if b.id == func.entry_block {
                continue;
            }
            let ps = &preds[&b.id];
            if ps.is_empty() {
                continue;
            }
            let mut new_dom: HashSet<BlockId> = doms[&ps[0]].clone();
            for p in &ps[1..] {
                let pd = &doms[p];
                new_dom.retain(|x| pd.contains(x));
            }
            new_dom.insert(b.id);
            if new_dom != doms[&b.id] {
                doms.insert(b.id, new_dom);
                changed = true;
            }
        }
    }
    doms
}

/// Proves that an allocation inside a loop block can never alias a previous iteration's
/// instance across any back-edge:
/// - `alloc_val` aliases at most one `MemoryDomain::Stack` local slot `slot`.
/// - If `slot` exists, it has **exactly one** `Op::Store` in the entire function, inside
///   `alloc_block` strictly after `alloc_idx`, storing `alloc_val` directly.
/// - Every use of `slot` or any alias in `alloc_block` appears strictly after that store
///   (or after `alloc_idx` for `alloc_val`), and every other block using them is dominated
///   by `alloc_block`.
fn is_loop_iteration_local(
    func: &SirFunction,
    alloc_block: BlockId,
    alloc_idx: usize,
    alloc_val: ValueId,
    doms: &HashMap<BlockId, HashSet<BlockId>>,
) -> bool {
    let mut stack_slots: HashSet<ValueId> = HashSet::new();
    for b in &func.blocks {
        for inst in &b.instructions {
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

    let mut aliases: HashSet<ValueId> = HashSet::new();
    aliases.insert(alloc_val);
    let mut changed = true;
    while changed {
        changed = false;
        for b in &func.blocks {
            for inst in &b.instructions {
                match &inst.op {
                    Op::Store { ptr, val } if aliases.contains(val) && aliases.insert(*ptr) => {
                        changed = true;
                    }
                    Op::Load { ptr } if aliases.contains(ptr) && aliases.insert(inst.result) => {
                        changed = true;
                    }
                    _ => {}
                }
            }
        }
    }

    let aliased_slots: Vec<ValueId> = aliases
        .iter()
        .copied()
        .filter(|v| *v != alloc_val && stack_slots.contains(v))
        .collect();

    if aliased_slots.len() > 1 {
        return false;
    }

    let single_slot = aliased_slots.first().copied();
    let mut store_idx_in_alloc_block: Option<usize> = None;

    if let Some(slot) = single_slot {
        let mut total_stores = 0usize;
        for b in &func.blocks {
            for (idx, inst) in b.instructions.iter().enumerate() {
                if let Op::Store { ptr, val } = &inst.op {
                    if *ptr == slot {
                        total_stores += 1;
                        if b.id != alloc_block || idx <= alloc_idx || *val != alloc_val {
                            return false;
                        }
                        store_idx_in_alloc_block = Some(idx);
                    }
                }
            }
        }
        if total_stores != 1 || store_idx_in_alloc_block.is_none() {
            return false;
        }
    }

    let min_slot_use_idx = store_idx_in_alloc_block.unwrap_or(alloc_idx);

    for b in &func.blocks {
        let is_alloc_bb = b.id == alloc_block;
        let dominated_by_alloc = doms
            .get(&b.id)
            .is_some_and(|set| set.contains(&alloc_block));

        for (idx, inst) in b.instructions.iter().enumerate() {
            let ops = op_operands(&inst.op);
            let uses_alias = ops.iter().any(|v| aliases.contains(v));
            if !uses_alias {
                continue;
            }
            if is_alloc_bb {
                if let Some(slot) = single_slot {
                    if ops.contains(&slot) && idx < min_slot_use_idx {
                        return false;
                    }
                }
                if idx <= alloc_idx {
                    return false;
                }
            } else if !dominated_by_alloc {
                return false;
            }
        }

        let t_ops = terminator_operands(&b.terminator);
        if t_ops.iter().any(|v| aliases.contains(v)) && !is_alloc_bb && !dominated_by_alloc {
            return false;
        }
    }

    true
}
