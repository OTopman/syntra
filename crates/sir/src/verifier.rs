use crate::ir::*;
use std::collections::{HashMap, HashSet, VecDeque};
use syntra_diagnostics::{Diagnostic, Span};
use syntra_frontend::Type;

#[derive(Clone)]
struct ValueDefinition {
    ty: Type,
    block: Option<BlockId>,
    instruction_index: Option<usize>,
}

struct DominatorSets {
    indexes: HashMap<BlockId, usize>,
    sets: Vec<Vec<u64>>,
}

impl DominatorSets {
    fn dominates(&self, dominator: BlockId, block: BlockId) -> bool {
        let (Some(&dominator_index), Some(&block_index)) =
            (self.indexes.get(&dominator), self.indexes.get(&block))
        else {
            return false;
        };
        self.sets[block_index][dominator_index / 64] & (1 << (dominator_index % 64)) != 0
    }
}

pub struct SirVerifier<'a> {
    func: &'a SirFunction,
    module: Option<&'a SirModule>,
    class_parents: Option<&'a HashMap<String, String>>,
    interface_implementors: Option<&'a HashMap<String, Vec<String>>>,
    diagnostics: Vec<Diagnostic>,
}

impl<'a> SirVerifier<'a> {
    pub fn new(func: &'a SirFunction) -> Self {
        Self {
            func,
            module: None,
            class_parents: None,
            interface_implementors: None,
            diagnostics: Vec::new(),
        }
    }

    pub fn with_module(mut self, module: &'a SirModule) -> Self {
        self.module = Some(module);
        if self.class_parents.is_none() {
            self.class_parents = Some(&module.class_parents);
        }
        if self.interface_implementors.is_none() {
            self.interface_implementors = Some(&module.interface_implementors);
        }
        self
    }

    pub fn with_hierarchy(
        mut self,
        class_parents: &'a HashMap<String, String>,
        interface_implementors: &'a HashMap<String, Vec<String>>,
    ) -> Self {
        self.class_parents = Some(class_parents);
        self.interface_implementors = Some(interface_implementors);
        self
    }

    fn types_assignable(&self, from: &Type, to: &Type) -> bool {
        if from.is_assignable_to(to) {
            return true;
        }
        match (from, to) {
            (Type::Nullable(s), Type::Nullable(d)) => self.types_assignable(s, d),
            (s, Type::Nullable(d)) if *s != Type::Null && !matches!(s, Type::Nullable(_)) => {
                self.types_assignable(s, d)
            }
            (Type::Class(sub), Type::Class(base)) => {
                if let Some(parents) = self.class_parents {
                    let mut cur = parents.get(sub);
                    let mut depth = 0;
                    while let Some(p) = cur {
                        if p == base {
                            return true;
                        }
                        depth += 1;
                        if depth > 64 {
                            break;
                        }
                        cur = parents.get(p);
                    }
                }
                if let Some(impls) = self.interface_implementors {
                    if impls.get(base).is_some_and(|v| v.contains(sub)) {
                        return true;
                    }
                    if let Some(parents) = self.class_parents {
                        let mut cur = parents.get(sub);
                        let mut depth = 0;
                        while let Some(p) = cur {
                            if impls.get(base).is_some_and(|v| v.contains(p)) {
                                return true;
                            }
                            depth += 1;
                            if depth > 64 {
                                break;
                            }
                            cur = parents.get(p);
                        }
                    }
                }
                false
            }
            (Type::Class(cls), Type::Interface(iface)) => {
                if let Some(impls) = self.interface_implementors {
                    if impls.get(iface).is_some_and(|v| v.contains(cls)) {
                        return true;
                    }
                    // Also check ancestors
                    if let Some(parents) = self.class_parents {
                        let mut cur = parents.get(cls);
                        let mut depth = 0;
                        while let Some(p) = cur {
                            if impls.get(iface).is_some_and(|v| v.contains(p)) {
                                return true;
                            }
                            depth += 1;
                            if depth > 64 {
                                break;
                            }
                            cur = parents.get(p);
                        }
                    }
                }
                false
            }
            // Mutable arrays are strictly invariant (handled by `from.is_assignable_to(to)`).
            _ => false,
        }
    }

    pub fn verify(mut self) -> Result<(), Vec<Diagnostic>> {
        let mut block_map = HashMap::with_capacity(self.func.blocks.len());
        for block in &self.func.blocks {
            if block_map.insert(block.id, block).is_some() {
                self.diagnostics.push(Diagnostic::error(
                    "SIR-002",
                    format!("Block {} is defined multiple times", block.id),
                    Span::default(),
                ));
            }
        }

        if !block_map.contains_key(&self.func.entry_block) {
            self.diagnostics.push(Diagnostic::error(
                "SIR-002",
                format!(
                    "Entry block {} does not exist in function '{}'",
                    self.func.entry_block, self.func.name
                ),
                Span::default(),
            ));
            return Err(self.diagnostics);
        }

        let mut definitions = HashMap::new();
        for param in &self.func.params {
            self.insert_definition(
                &mut definitions,
                param.id,
                ValueDefinition {
                    ty: param.ty.clone(),
                    block: None,
                    instruction_index: None,
                },
                Span::default(),
            );
        }
        for block in &self.func.blocks {
            for (id, ty) in &block.params {
                self.insert_definition(
                    &mut definitions,
                    *id,
                    ValueDefinition {
                        ty: ty.clone(),
                        block: Some(block.id),
                        instruction_index: None,
                    },
                    Span::default(),
                );
            }
            for (instruction_index, instruction) in block.instructions.iter().enumerate() {
                self.insert_definition(
                    &mut definitions,
                    instruction.result,
                    ValueDefinition {
                        ty: instruction.ty.clone(),
                        block: Some(block.id),
                        instruction_index: Some(instruction_index),
                    },
                    instruction.span,
                );
            }
        }

        let dominators = compute_dominators(self.func, &block_map);

        for block in &self.func.blocks {
            for (instruction_index, instruction) in block.instructions.iter().enumerate() {
                for operand in instruction_operands(&instruction.op) {
                    self.check_value_available(
                        &definitions,
                        &dominators,
                        &block_map,
                        operand,
                        (block.id, instruction_index),
                        instruction.span,
                    );
                }

                self.check_instruction_type(instruction, &definitions);

                if let Op::Guard {
                    cond,
                    deopt_target,
                    deopt_args,
                    ..
                } = &instruction.op
                {
                    self.check_condition_type(*cond, &definitions, "Guard", instruction.span);
                    self.check_edge_target(*deopt_target, &block_map, instruction.span);
                    if let Some(target) = block_map.get(deopt_target) {
                        self.check_edge_arguments(
                            "Guard deopt",
                            deopt_args,
                            &target.params,
                            &definitions,
                            instruction.span,
                        );
                    }
                }
            }

            let terminator_index = block.instructions.len();
            match &block.terminator {
                Terminator::Return(value, span) => {
                    if let Some(value) = value {
                        self.check_value_available(
                            &definitions,
                            &dominators,
                            &block_map,
                            *value,
                            (block.id, terminator_index),
                            *span,
                        );
                        if let Some(value_ty) = definitions.get(value).map(|d| &d.ty) {
                            if !self.types_assignable(value_ty, &self.func.return_type) {
                                self.diagnostics.push(Diagnostic::error(
                                    "SIR-003",
                                    format!(
                                        "Return type mismatch: expected '{}', found '{}'",
                                        self.func.return_type, value_ty
                                    ),
                                    *span,
                                ));
                            }
                        }
                    } else if self.func.return_type != Type::Void {
                        self.diagnostics.push(Diagnostic::error(
                            "SIR-003",
                            format!(
                                "Return type mismatch: expected '{}', found void",
                                self.func.return_type
                            ),
                            *span,
                        ));
                    }
                }
                Terminator::Branch(target, args, span) => {
                    self.check_edge_target(*target, &block_map, *span);
                    if let Some(target_block) = block_map.get(target) {
                        self.check_edge_arguments(
                            "Branch",
                            args,
                            &target_block.params,
                            &definitions,
                            *span,
                        );
                    }
                    for arg in args {
                        self.check_value_available(
                            &definitions,
                            &dominators,
                            &block_map,
                            *arg,
                            (block.id, terminator_index),
                            *span,
                        );
                    }
                }
                Terminator::CondBranch {
                    cond,
                    then_block,
                    then_args,
                    else_block,
                    else_args,
                    span,
                } => {
                    self.check_value_available(
                        &definitions,
                        &dominators,
                        &block_map,
                        *cond,
                        (block.id, terminator_index),
                        *span,
                    );
                    self.check_condition_type(*cond, &definitions, "Branch", *span);
                    self.check_edge_target(*then_block, &block_map, *span);
                    self.check_edge_target(*else_block, &block_map, *span);
                    if let Some(target) = block_map.get(then_block) {
                        self.check_edge_arguments(
                            "Then branch",
                            then_args,
                            &target.params,
                            &definitions,
                            *span,
                        );
                    }
                    if let Some(target) = block_map.get(else_block) {
                        self.check_edge_arguments(
                            "Else branch",
                            else_args,
                            &target.params,
                            &definitions,
                            *span,
                        );
                    }
                    for arg in then_args.iter().chain(else_args) {
                        self.check_value_available(
                            &definitions,
                            &dominators,
                            &block_map,
                            *arg,
                            (block.id, terminator_index),
                            *span,
                        );
                    }
                }
            }
        }

        if self.diagnostics.is_empty() {
            Ok(())
        } else {
            Err(self.diagnostics)
        }
    }

    fn insert_definition(
        &mut self,
        definitions: &mut HashMap<ValueId, ValueDefinition>,
        id: ValueId,
        definition: ValueDefinition,
        span: Span,
    ) {
        match definitions.entry(id) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(definition);
            }
            std::collections::hash_map::Entry::Occupied(_) => {
                self.diagnostics.push(Diagnostic::error(
                    "SIR-001",
                    format!("SSA violation: value {id} is defined multiple times"),
                    span,
                ));
            }
        }
    }

    fn check_value_available(
        &mut self,
        definitions: &HashMap<ValueId, ValueDefinition>,
        dominators: &DominatorSets,
        block_map: &HashMap<BlockId, &BasicBlock>,
        value: ValueId,
        use_site: (BlockId, usize),
        span: Span,
    ) {
        let (use_block, use_index) = use_site;
        let Some(definition) = definitions.get(&value) else {
            self.diagnostics.push(Diagnostic::error(
                "SIR-001",
                format!("SSA violation: value {value} is used before definition"),
                span,
            ));
            return;
        };

        let Some(def_block) = definition.block else {
            return; // Function parameters are available in every block.
        };

        if def_block == use_block {
            if definition
                .instruction_index
                .is_some_and(|definition_index| definition_index >= use_index)
            {
                self.diagnostics.push(Diagnostic::error(
                    "SIR-001",
                    format!("SSA violation: value {value} is used before definition"),
                    span,
                ));
            }
            return;
        }

        if !dominators.dominates(def_block, use_block) {
            self.diagnostics.push(Diagnostic::error(
                "SIR-001",
                format!("SSA violation: definition of {value} does not dominate its use"),
                span,
            ));
            return;
        }

        // Post-Op::Guard dominance check: if `def_block` has an Op::Guard at or before
        // `definition_index` whose `deopt_target` can reach `use_block` without traversing
        // `def_block` again, the value is NOT defined along that deopt execution path!
        if let Some(def_idx) = definition.instruction_index {
            if let Some(def_bb) = block_map.get(&def_block) {
                let mut deopt_seeds = VecDeque::new();
                for (g_idx, inst) in def_bb.instructions.iter().enumerate() {
                    if g_idx >= def_idx {
                        break;
                    }
                    if let Op::Guard { deopt_target, .. } = &inst.op {
                        deopt_seeds.push_back(*deopt_target);
                    }
                }
                if !deopt_seeds.is_empty() {
                    let mut visited = HashSet::new();
                    while let Some(cur) = deopt_seeds.pop_front() {
                        if cur == use_block {
                            self.diagnostics.push(Diagnostic::error(
                                "SIR-001",
                                format!(
                                    "SSA violation: definition of {value} occurs after an Op::Guard and does not dominate deopt path to {use_block}"
                                ),
                                span,
                            ));
                            return;
                        }
                        if cur == def_block || !visited.insert(cur) {
                            continue;
                        }
                        if let Some(cur_bb) = block_map.get(&cur) {
                            match &cur_bb.terminator {
                                Terminator::Branch(t, _, _) => deopt_seeds.push_back(*t),
                                Terminator::CondBranch {
                                    then_block,
                                    else_block,
                                    ..
                                } => {
                                    deopt_seeds.push_back(*then_block);
                                    deopt_seeds.push_back(*else_block);
                                }
                                Terminator::Return(_, _) => {}
                            }
                            for inst in &cur_bb.instructions {
                                if let Op::Guard { deopt_target, .. } = &inst.op {
                                    deopt_seeds.push_back(*deopt_target);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn check_edge_target(
        &mut self,
        target: BlockId,
        block_map: &HashMap<BlockId, &BasicBlock>,
        span: Span,
    ) {
        if !block_map.contains_key(&target) {
            self.diagnostics.push(Diagnostic::error(
                "SIR-002",
                format!(
                    "Control-flow target {target} does not exist in function '{}'",
                    self.func.name
                ),
                span,
            ));
        }
    }

    fn check_edge_arguments(
        &mut self,
        edge_name: &str,
        args: &[ValueId],
        params: &[(ValueId, Type)],
        definitions: &HashMap<ValueId, ValueDefinition>,
        span: Span,
    ) {
        if args.len() != params.len() {
            self.diagnostics.push(Diagnostic::error(
                "SIR-003",
                format!(
                    "{edge_name} argument count mismatch: expected {}, found {}",
                    params.len(),
                    args.len()
                ),
                span,
            ));
        }
        for (index, (arg, (_, param_ty))) in args.iter().zip(params).enumerate() {
            if let Some(arg_ty) = definitions.get(arg).map(|definition| &definition.ty) {
                if !self.types_assignable(arg_ty, param_ty) {
                    self.diagnostics.push(Diagnostic::error(
                        "SIR-003",
                        format!(
                            "{edge_name} argument {} type mismatch: expected '{}', found '{}'",
                            index + 1,
                            param_ty,
                            arg_ty
                        ),
                        span,
                    ));
                }
            }
        }
    }

    fn check_condition_type(
        &mut self,
        condition: ValueId,
        definitions: &HashMap<ValueId, ValueDefinition>,
        use_name: &str,
        span: Span,
    ) {
        if let Some(condition_ty) = definitions.get(&condition).map(|definition| &definition.ty) {
            if *condition_ty != Type::Bool {
                self.diagnostics.push(Diagnostic::error(
                    "SIR-003",
                    format!("{use_name} condition must be 'bool', found '{condition_ty}'"),
                    span,
                ));
            }
        }
    }

    fn push_type_error(&mut self, message: impl Into<String>, span: Span) {
        self.diagnostics
            .push(Diagnostic::error("SIR-003", message, span));
    }

    fn is_object_like(ty: &Type) -> bool {
        matches!(
            ty,
            Type::Class(_)
                | Type::Enum(_)
                | Type::Nullable(_)
                | Type::GenericInstance(_, _)
                | Type::Interface(_)
                | Type::Unknown
        )
    }

    fn check_instruction_type(
        &mut self,
        instruction: &Instruction,
        definitions: &HashMap<ValueId, ValueDefinition>,
    ) {
        use syntra_syntax::ast::BinaryOp;

        let op_ty = |id: ValueId| definitions.get(&id).map(|definition| &definition.ty);
        let check_expected_result = |this: &mut Self, expected: Type| {
            if instruction.ty != expected {
                this.push_type_error(
                    format!(
                        "Instruction result type mismatch: expected '{}', found '{}'",
                        expected, instruction.ty
                    ),
                    instruction.span,
                );
            }
        };

        match &instruction.op {
            Op::ConstInt(_) => {
                if !matches!(instruction.ty, Type::Int | Type::Enum(_) | Type::Unknown) {
                    self.push_type_error(
                        format!(
                            "ConstInt result type must be 'int' or unit enum, found '{}'",
                            instruction.ty
                        ),
                        instruction.span,
                    );
                }
            }
            Op::ConstFloat(_) => check_expected_result(self, Type::Float),
            Op::ConstBool(_) => check_expected_result(self, Type::Bool),
            Op::ConstString(_) => check_expected_result(self, Type::String),
            Op::ConstNull => {
                if matches!(
                    instruction.ty,
                    Type::Int | Type::Float | Type::Bool | Type::Void
                ) {
                    self.push_type_error(
                        format!(
                            "Null constant cannot have primitive/void type '{}'",
                            instruction.ty
                        ),
                        instruction.span,
                    );
                }
            }
            Op::IntToFloat(val) => {
                check_expected_result(self, Type::Float);
                if let Some(ty) = op_ty(*val) {
                    if !matches!(ty, Type::Int | Type::Unknown) {
                        self.push_type_error(
                            format!("IntToFloat operand must be 'int', found '{ty}'"),
                            instruction.span,
                        );
                    }
                }
            }
            Op::Binary { op, left, right } => {
                let l_ty = op_ty(*left);
                let r_ty = op_ty(*right);
                match op {
                    BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div => {
                        for (side, operand_ty) in [("left", l_ty), ("right", r_ty)] {
                            if let Some(ty) = operand_ty {
                                if !matches!(ty, Type::Int | Type::Float | Type::Unknown) {
                                    self.push_type_error(
                                        format!(
                                            "Arithmetic {side} operand must be numeric, found '{ty}'"
                                        ),
                                        instruction.span,
                                    );
                                }
                            }
                        }
                        if matches!(
                            (l_ty, r_ty),
                            (Some(Type::Int), Some(Type::Float))
                                | (Some(Type::Float), Some(Type::Int))
                        ) {
                            self.push_type_error(
                                "Arithmetic operands must have homogeneous types (insert Op::IntToFloat)",
                                instruction.span,
                            );
                        }
                        let expected = if matches!(l_ty, Some(Type::Float))
                            || matches!(r_ty, Some(Type::Float))
                        {
                            Type::Float
                        } else {
                            Type::Int
                        };
                        check_expected_result(self, expected);
                    }
                    BinaryOp::Mod
                    | BinaryOp::BitwiseAnd
                    | BinaryOp::BitwiseOr
                    | BinaryOp::BitwiseXor
                    | BinaryOp::Shl
                    | BinaryOp::Shr => {
                        for (side, operand_ty) in [("left", l_ty), ("right", r_ty)] {
                            if let Some(ty) = operand_ty {
                                if !matches!(ty, Type::Int | Type::Unknown) {
                                    self.push_type_error(
                                        format!(
                                            "Integer operation {side} operand must be 'int', found '{ty}'"
                                        ),
                                        instruction.span,
                                    );
                                }
                            }
                        }
                        check_expected_result(self, Type::Int);
                    }
                    BinaryOp::Less
                    | BinaryOp::LessEqual
                    | BinaryOp::Greater
                    | BinaryOp::GreaterEqual => {
                        for (side, operand_ty) in [("left", l_ty), ("right", r_ty)] {
                            if let Some(ty) = operand_ty {
                                if !matches!(ty, Type::Int | Type::Float | Type::Unknown) {
                                    self.push_type_error(
                                        format!(
                                            "Relational comparison {side} operand must be numeric, found '{ty}'"
                                        ),
                                        instruction.span,
                                    );
                                }
                            }
                        }
                        if matches!(
                            (l_ty, r_ty),
                            (Some(Type::Int), Some(Type::Float))
                                | (Some(Type::Float), Some(Type::Int))
                        ) {
                            self.push_type_error(
                                "Relational comparison operands must have homogeneous types (insert Op::IntToFloat)",
                                instruction.span,
                            );
                        }
                        check_expected_result(self, Type::Bool);
                    }
                    BinaryOp::And | BinaryOp::Or => {
                        for (side, operand_ty) in [("left", l_ty), ("right", r_ty)] {
                            if let Some(ty) = operand_ty {
                                if !matches!(ty, Type::Bool | Type::Unknown) {
                                    self.push_type_error(
                                        format!(
                                            "Logical operator {side} operand must be 'bool', found '{ty}'"
                                        ),
                                        instruction.span,
                                    );
                                }
                            }
                        }
                        check_expected_result(self, Type::Bool);
                    }
                    BinaryOp::EqualEqual | BinaryOp::NotEqual => {
                        if let (Some(lt), Some(rt)) = (l_ty, r_ty) {
                            let both_numeric = matches!(lt, Type::Int | Type::Float)
                                && matches!(rt, Type::Int | Type::Float);
                            let both_nullish_ref = (Self::is_object_like(lt) || *lt == Type::Null)
                                && (Self::is_object_like(rt) || *rt == Type::Null);
                            let int_or_enum = matches!(lt, Type::Int | Type::Enum(_))
                                && matches!(rt, Type::Int | Type::Enum(_));
                            if lt == &Type::Void
                                || rt == &Type::Void
                                || (!both_numeric
                                    && !both_nullish_ref
                                    && !int_or_enum
                                    && !self.types_assignable(lt, rt)
                                    && !self.types_assignable(rt, lt))
                            {
                                self.push_type_error(
                                    format!("Equality operands '{lt}' and '{rt}' are incompatible"),
                                    instruction.span,
                                );
                            }
                        }
                        check_expected_result(self, Type::Bool);
                    }
                }
            }
            Op::Alloc { ty, .. } => {
                if *ty == Type::Void {
                    self.push_type_error(
                        "Alloc cannot reserve storage of type 'void'",
                        instruction.span,
                    );
                } else if instruction.ty != Type::Unknown
                    && *ty != Type::Unknown
                    && (!instruction.ty.is_assignable_to(ty)
                        || !ty.is_assignable_to(&instruction.ty))
                {
                    self.push_type_error(
                        format!(
                            "Alloc result type '{}' must match allocated type '{}'",
                            instruction.ty, ty
                        ),
                        instruction.span,
                    );
                }
            }
            Op::Load { ptr } => {
                if instruction.ty == Type::Void {
                    self.push_type_error("Load result cannot have type 'void'", instruction.span);
                }
                if let Some(ptr_ty) = op_ty(*ptr) {
                    if *ptr_ty == Type::Void {
                        self.push_type_error(
                            "Load source pointer cannot have type 'void'",
                            instruction.span,
                        );
                    } else if *ptr_ty != Type::Unknown
                        && instruction.ty != Type::Unknown
                        && !ptr_ty.is_assignable_to(&instruction.ty)
                        && !instruction.ty.is_assignable_to(ptr_ty)
                    {
                        self.push_type_error(
                            format!(
                                "Load result type '{}' is incompatible with slot type '{}'",
                                instruction.ty, ptr_ty
                            ),
                            instruction.span,
                        );
                    }
                }
            }
            Op::Store { ptr, val } => {
                check_expected_result(self, Type::Void);
                if let Some(val_ty) = op_ty(*val) {
                    if *val_ty == Type::Void {
                        self.push_type_error("Store cannot write a 'void' value", instruction.span);
                    }
                    if let Some(ptr_ty) = op_ty(*ptr) {
                        if *ptr_ty == Type::Void {
                            self.push_type_error(
                                "Store target slot cannot have type 'void'",
                                instruction.span,
                            );
                        } else if *ptr_ty != Type::Unknown
                            && *val_ty != Type::Unknown
                            && !self.types_assignable(val_ty, ptr_ty)
                        {
                            self.push_type_error(
                                format!(
                                    "Store value type '{val_ty}' is not assignable to slot type '{ptr_ty}'"
                                ),
                                instruction.span,
                            );
                        }
                    }
                }
            }
            Op::GetField { object, offset, .. } => {
                if instruction.ty == Type::Void {
                    self.push_type_error(
                        "GetField result cannot have type 'void'",
                        instruction.span,
                    );
                }
                if let Some(obj_ty) = op_ty(*object) {
                    if !Self::is_object_like(obj_ty) {
                        self.push_type_error(
                            format!(
                                "GetField receiver must be an object/interface, found '{obj_ty}'"
                            ),
                            instruction.span,
                        );
                    } else if let (Some(module), Type::Class(cls_name)) = (self.module, obj_ty) {
                        if let Some(&cls_size) = module.class_sizes.get(cls_name) {
                            if *offset % 8 != 0 || offset.saturating_add(8) > cls_size {
                                self.push_type_error(
                                    format!(
                                        "GetField offset {offset} out of bounds for class '{cls_name}' (size {cls_size})"
                                    ),
                                    instruction.span,
                                );
                            }
                        }
                    }
                }
            }
            Op::SetField {
                object,
                val,
                offset,
                ..
            } => {
                check_expected_result(self, Type::Void);
                if let Some(obj_ty) = op_ty(*object) {
                    if !Self::is_object_like(obj_ty) {
                        self.push_type_error(
                            format!(
                                "SetField receiver must be an object/interface, found '{obj_ty}'"
                            ),
                            instruction.span,
                        );
                    } else if let (Some(module), Type::Class(cls_name)) = (self.module, obj_ty) {
                        if let Some(&cls_size) = module.class_sizes.get(cls_name) {
                            if *offset % 8 != 0 || offset.saturating_add(8) > cls_size {
                                self.push_type_error(
                                    format!(
                                        "SetField offset {offset} out of bounds for class '{cls_name}' (size {cls_size})"
                                    ),
                                    instruction.span,
                                );
                            }
                        }
                    }
                }
                if let Some(val_ty) = op_ty(*val) {
                    if *val_ty == Type::Void {
                        self.push_type_error(
                            "SetField value cannot have type 'void'",
                            instruction.span,
                        );
                    }
                }
            }
            Op::AllocArray { elem_ty, len } => {
                if let Some(len_ty) = op_ty(*len) {
                    if !matches!(len_ty, Type::Int | Type::Unknown) {
                        self.push_type_error(
                            format!("AllocArray length must be 'int', found '{len_ty}'"),
                            instruction.span,
                        );
                    }
                }
                match &instruction.ty {
                    Type::Array(res_elem) => {
                        if *elem_ty != Type::Unknown
                            && **res_elem != Type::Unknown
                            && (!elem_ty.is_assignable_to(res_elem)
                                || !res_elem.is_assignable_to(elem_ty))
                        {
                            self.push_type_error(
                                format!(
                                    "AllocArray result element type '{res_elem}' does not match '{elem_ty}'"
                                ),
                                instruction.span,
                            );
                        }
                    }
                    other => self.push_type_error(
                        format!("AllocArray result must be an array type, found '{other}'"),
                        instruction.span,
                    ),
                }
            }
            Op::GetIndex { array, index } => {
                if instruction.ty == Type::Void {
                    self.push_type_error(
                        "GetIndex result cannot have type 'void'",
                        instruction.span,
                    );
                }
                if let Some(index_ty) = op_ty(*index) {
                    if !matches!(index_ty, Type::Int | Type::Unknown) {
                        self.push_type_error(
                            format!("GetIndex index must be 'int', found '{index_ty}'"),
                            instruction.span,
                        );
                    }
                }
                if let Some(arr_ty) = op_ty(*array) {
                    match arr_ty {
                        Type::Array(elem_ty) => {
                            if **elem_ty != Type::Unknown
                                && instruction.ty != Type::Unknown
                                && !elem_ty.is_assignable_to(&instruction.ty)
                                && !instruction.ty.is_assignable_to(elem_ty)
                            {
                                self.push_type_error(
                                    format!(
                                        "GetIndex result type '{}' does not match element type '{}'",
                                        instruction.ty, elem_ty
                                    ),
                                    instruction.span,
                                );
                            }
                        }
                        Type::Unknown => {}
                        other => self.push_type_error(
                            format!("GetIndex target must be an array, found '{other}'"),
                            instruction.span,
                        ),
                    }
                }
            }
            Op::SetIndex { array, index, val } => {
                check_expected_result(self, Type::Void);
                if let Some(index_ty) = op_ty(*index) {
                    if !matches!(index_ty, Type::Int | Type::Unknown) {
                        self.push_type_error(
                            format!("SetIndex index must be 'int', found '{index_ty}'"),
                            instruction.span,
                        );
                    }
                }
                if let Some(val_ty) = op_ty(*val) {
                    if *val_ty == Type::Void {
                        self.push_type_error(
                            "SetIndex value cannot have type 'void'",
                            instruction.span,
                        );
                    }
                    if let Some(arr_ty) = op_ty(*array) {
                        match arr_ty {
                            Type::Array(elem_ty) => {
                                if **elem_ty != Type::Unknown
                                    && *val_ty != Type::Unknown
                                    && !self.types_assignable(val_ty, elem_ty)
                                {
                                    self.push_type_error(
                                        format!(
                                            "SetIndex value type '{val_ty}' is not assignable to element type '{elem_ty}'"
                                        ),
                                        instruction.span,
                                    );
                                }
                            }
                            Type::Unknown => {}
                            other => self.push_type_error(
                                format!("SetIndex target must be an array, found '{other}'"),
                                instruction.span,
                            ),
                        }
                    }
                } else if let Some(arr_ty) = op_ty(*array) {
                    if !matches!(arr_ty, Type::Array(_) | Type::Unknown) {
                        self.push_type_error(
                            format!("SetIndex target must be an array, found '{arr_ty}'"),
                            instruction.span,
                        );
                    }
                }
            }
            Op::ArrayLength { array } => {
                check_expected_result(self, Type::Int);
                if let Some(arr_ty) = op_ty(*array) {
                    if !matches!(arr_ty, Type::Array(_) | Type::String | Type::Unknown) {
                        self.push_type_error(
                            format!(
                                "ArrayLength target must be an array or string, found '{arr_ty}'"
                            ),
                            instruction.span,
                        );
                    }
                }
            }
            Op::NewObject {
                class_name, args, ..
            } => {
                let valid_result = match &instruction.ty {
                    Type::Class(c) | Type::GenericInstance(c, _) => c == class_name,
                    Type::Unknown => true,
                    _ => false,
                };
                if !valid_result {
                    self.push_type_error(
                        format!(
                            "NewObject for '{class_name}' cannot produce type '{}'",
                            instruction.ty
                        ),
                        instruction.span,
                    );
                }
                for arg in args {
                    if let Some(arg_ty) = op_ty(*arg) {
                        if *arg_ty == Type::Void {
                            self.push_type_error(
                                format!("NewObject argument for '{class_name}' cannot be 'void'"),
                                instruction.span,
                            );
                        }
                    }
                }
            }
            Op::FuncAddr { .. } => {
                if !matches!(
                    instruction.ty,
                    Type::Int | Type::Function { .. } | Type::Unknown
                ) {
                    self.push_type_error(
                        format!(
                            "FuncAddr result must be 'int' or function type, found '{}'",
                            instruction.ty
                        ),
                        instruction.span,
                    );
                }
            }
            Op::Guard { .. } => check_expected_result(self, Type::Void),
            Op::Call { func_name, args } => {
                for arg in args {
                    if let Some(arg_ty) = op_ty(*arg) {
                        if *arg_ty == Type::Void {
                            self.push_type_error(
                                "Call argument cannot have type 'void'",
                                instruction.span,
                            );
                        }
                    }
                }
                if let Some(module) = self.module {
                    let is_builtin_runtime = func_name.starts_with("syntra_")
                        || matches!(
                            func_name.as_str(),
                            "File_new"
                                | "File_readText"
                                | "File_writeText"
                                | "File_appendText"
                                | "File_exists"
                                | "File_delete"
                                | "File_size"
                                | "File_getPath"
                                | "File_readLines"
                        );
                    if !is_builtin_runtime {
                        if let Some(target_fn) =
                            module.functions.iter().find(|f| f.name == *func_name)
                        {
                            if target_fn.params.len() != args.len() {
                                self.push_type_error(
                                    format!(
                                        "Call to '{}' expects {} argument(s), found {}",
                                        func_name,
                                        target_fn.params.len(),
                                        args.len()
                                    ),
                                    instruction.span,
                                );
                            } else {
                                for (idx, (arg, param)) in
                                    args.iter().zip(&target_fn.params).enumerate()
                                {
                                    if let Some(arg_ty) = op_ty(*arg) {
                                        if *arg_ty != Type::Unknown
                                            && param.ty != Type::Unknown
                                            && !self.types_assignable(arg_ty, &param.ty)
                                        {
                                            // Allow passing subclass `this` into parent/impl method
                                            let is_self_dispatch = idx == 0
                                                && param.name == "this"
                                                && matches!(
                                                    (arg_ty, &param.ty),
                                                    (Type::Interface(_), Type::Class(_))
                                                        | (Type::Class(_), Type::Class(_))
                                                );
                                            if !is_self_dispatch {
                                                self.push_type_error(
                                                    format!(
                                                        "Call to '{}' argument {} type '{}' is not assignable to '{}'",
                                                        func_name,
                                                        idx + 1,
                                                        arg_ty,
                                                        param.ty
                                                    ),
                                                    instruction.span,
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                            if target_fn.return_type != Type::Unknown
                                && instruction.ty != Type::Unknown
                                && !self.types_assignable(&target_fn.return_type, &instruction.ty)
                                && !(target_fn.return_type == Type::Void
                                    && instruction.ty == Type::Int)
                            {
                                self.push_type_error(
                                    format!(
                                        "Call to '{}' return type '{}' is not assignable to result type '{}'",
                                        func_name, target_fn.return_type, instruction.ty
                                    ),
                                    instruction.span,
                                );
                            }
                        } else if let Some(ext) =
                            module.extern_funcs.iter().find(|e| e.name == *func_name)
                        {
                            if ext.params.len() != args.len() {
                                self.push_type_error(
                                    format!(
                                        "Extern call to '{}' expects {} argument(s), found {}",
                                        func_name,
                                        ext.params.len(),
                                        args.len()
                                    ),
                                    instruction.span,
                                );
                            } else {
                                for (idx, (arg, param_ty)) in
                                    args.iter().zip(&ext.params).enumerate()
                                {
                                    if let Some(arg_ty) = op_ty(*arg) {
                                        if *arg_ty != Type::Unknown
                                            && *param_ty != Type::Unknown
                                            && !self.types_assignable(arg_ty, param_ty)
                                        {
                                            self.push_type_error(
                                                format!(
                                                    "Extern call to '{}' argument {} type '{}' is not assignable to '{}'",
                                                    func_name,
                                                    idx + 1,
                                                    arg_ty,
                                                    param_ty
                                                ),
                                                instruction.span,
                                            );
                                        }
                                    }
                                }
                            }
                            if ext.return_type != Type::Unknown
                                && instruction.ty != Type::Unknown
                                && !self.types_assignable(&ext.return_type, &instruction.ty)
                            {
                                self.push_type_error(
                                    format!(
                                        "Extern call to '{}' return type '{}' is not assignable to result type '{}'",
                                        func_name, ext.return_type, instruction.ty
                                    ),
                                    instruction.span,
                                );
                            }
                        } else {
                            self.push_type_error(
                                format!("Call to undefined SIR function '{func_name}'"),
                                instruction.span,
                            );
                        }
                    }
                }
            }
        }
    }
}

fn instruction_operands(op: &Op) -> Vec<ValueId> {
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

fn compute_dominators(
    func: &SirFunction,
    block_map: &HashMap<BlockId, &BasicBlock>,
) -> DominatorSets {
    let mut block_ids = Vec::with_capacity(block_map.len());
    let mut indexes = HashMap::with_capacity(block_map.len());
    for block in &func.blocks {
        if let std::collections::hash_map::Entry::Vacant(entry) = indexes.entry(block.id) {
            entry.insert(block_ids.len());
            block_ids.push(block.id);
        }
    }
    let block_count = block_ids.len();
    let word_count = block_count.div_ceil(64);
    let mut successors = vec![HashSet::new(); block_count];
    for block in &func.blocks {
        let Some(&source_index) = indexes.get(&block.id) else {
            continue;
        };
        let outgoing = &mut successors[source_index];
        match &block.terminator {
            Terminator::Branch(target, _, _) => {
                if block_map.contains_key(target) {
                    if let Some(target_index) = indexes.get(target) {
                        outgoing.insert(*target_index);
                    }
                }
            }
            Terminator::CondBranch {
                then_block,
                else_block,
                ..
            } => {
                if block_map.contains_key(then_block) {
                    if let Some(target_index) = indexes.get(then_block) {
                        outgoing.insert(*target_index);
                    }
                }
                if block_map.contains_key(else_block) {
                    if let Some(target_index) = indexes.get(else_block) {
                        outgoing.insert(*target_index);
                    }
                }
            }
            Terminator::Return(_, _) => {}
        }
        for instruction in &block.instructions {
            if let Op::Guard { deopt_target, .. } = &instruction.op {
                if block_map.contains_key(deopt_target) {
                    if let Some(target_index) = indexes.get(deopt_target) {
                        outgoing.insert(*target_index);
                    }
                }
            }
        }
    }

    let Some(&entry_index) = indexes.get(&func.entry_block) else {
        return DominatorSets {
            indexes,
            sets: vec![vec![0; word_count]; block_count],
        };
    };

    let mut reachable = vec![false; block_count];
    let mut pending = VecDeque::from([entry_index]);
    while let Some(block_index) = pending.pop_front() {
        if !reachable[block_index] {
            reachable[block_index] = true;
            pending.extend(successors[block_index].iter().copied());
        }
    }

    let mut predecessors = vec![HashSet::new(); block_count];
    for (source, targets) in successors.iter().enumerate() {
        if !reachable[source] {
            continue;
        }
        for target in targets {
            if reachable[*target] {
                predecessors[*target].insert(source);
            }
        }
    }

    let mut reachable_bits = vec![0; word_count];
    for (index, is_reachable) in reachable.iter().enumerate() {
        if *is_reachable {
            set_bit(&mut reachable_bits, index);
        }
    }
    let mut dominators = vec![vec![0; word_count]; block_count];
    for index in 0..block_count {
        if index == entry_index || !reachable[index] {
            set_bit(&mut dominators[index], index);
        } else {
            dominators[index].copy_from_slice(&reachable_bits);
        }
    }

    loop {
        let mut changed = false;
        for block_index in 0..block_count {
            if !reachable[block_index] || block_index == entry_index {
                continue;
            }
            let mut predecessor_iter = predecessors[block_index].iter();
            let mut next = if let Some(first) = predecessor_iter.next() {
                dominators[*first].clone()
            } else {
                vec![0; word_count]
            };
            for predecessor in predecessor_iter {
                for (word, predecessor_word) in next.iter_mut().zip(&dominators[*predecessor]) {
                    *word &= predecessor_word;
                }
            }
            set_bit(&mut next, block_index);
            if dominators[block_index] != next {
                dominators[block_index] = next;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    DominatorSets {
        indexes,
        sets: dominators,
    }
}

fn set_bit(bits: &mut [u64], index: usize) {
    bits[index / 64] |= 1 << (index % 64);
}
