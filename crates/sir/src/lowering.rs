use crate::ir::*;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use syntra_diagnostics::Span;
use syntra_frontend::Type;
use syntra_syntax::ast::*;

pub fn build_class_schema(cls: &ClassDecl) -> String {
    let mut prop_entries = Vec::new();
    let mut required = Vec::new();

    for m in &cls.members {
        if let ClassMember::Field(f) = m {
            if f.is_static {
                continue;
            }
            let scalar_schema = |name: &str| match name {
                "int" => "{\"type\":\"integer\",\"format\":\"int64\"}".to_string(),
                "float" => "{\"type\":\"number\",\"format\":\"double\"}".to_string(),
                "bool" => "{\"type\":\"boolean\"}".to_string(),
                "string" => "{\"type\":\"string\"}".to_string(),
                custom => format!("{{\"$ref\":\"#/components/schemas/{custom}\"}}"),
            };
            let dims = if f.ty.array_dims > 0 {
                f.ty.array_dims
            } else if f.ty.is_array {
                1
            } else {
                0
            };
            let mut ty_schema = scalar_schema(f.ty.name.as_str());
            for _ in 0..dims {
                ty_schema = format!("{{\"type\":\"array\",\"items\":{ty_schema}}}");
            }

            prop_entries.push(format!("\"{}\": {}", f.name, ty_schema));
            required.push(format!("\"{}\"", f.name));
        }
    }

    prop_entries.sort();
    required.sort();

    format!(
        "{{\"type\":\"object\",\"properties\":{{{}}},\"required\":[{}]}}",
        prop_entries.join(", "),
        required.join(", ")
    )
}

#[derive(Debug, Clone)]
pub struct FieldLayout {
    pub name: String,
    pub offset: usize,
    pub ty: Type,
}

#[derive(Debug, Clone)]
pub struct ClassLayout {
    pub name: String,
    pub fields: HashMap<String, FieldLayout>,
    pub total_size: usize,
}

#[derive(Clone, Copy)]
struct TryContext {
    catch_block: BlockId,
    used: bool,
}

#[derive(Clone)]
struct FinallyFrame {
    finally_bb: BlockId,
    exit_kind_slot: ValueId,
    ret_val_slot: Option<ValueId>,
    inline_depth: usize,
    loop_depth: usize,
    used_for_return: bool,
    used_for_break: bool,
    used_for_continue: bool,
}

#[derive(Clone, Copy)]
struct LoopTarget {
    break_bb: BlockId,
    continue_bb: BlockId,
    used_continue: bool,
}

#[derive(Clone)]
struct InlineReturnTarget {
    ret_slot: Option<ValueId>,
    ret_ty: Option<Type>,
    cont_bb: BlockId,
}

const MAX_MONOMORPH_DEPTH: usize = 32;

struct SavedFunctionState {
    current_instructions: Vec<Instruction>,
    blocks: Vec<BasicBlock>,
    variables: HashMap<String, ValueId>,
    variable_types: HashMap<String, Type>,
    parent_variable_types: HashMap<String, Type>,
    boxed_vars: HashSet<String>,
    parent_boxed_vars: HashSet<String>,
    value_types: HashMap<ValueId, Type>,
    task_value_inner_types: HashMap<String, Type>,
    parent_task_inner_types: HashMap<String, Type>,
    captured_order: Vec<(String, Type)>,
    capture_slots: HashMap<String, (ValueId, Type)>,
    entry_prelude: Vec<Instruction>,
    hidden_env_param: Option<ValueId>,
    current_return_type: Type,
    current_class: Option<String>,
    current_block_id: BlockId,
    try_stack: Vec<TryContext>,
    finally_stack: Vec<FinallyFrame>,
    loop_stack: Vec<LoopTarget>,
    inline_return_stack: Vec<InlineReturnTarget>,
    active_type_subst: HashMap<String, Type>,
    unwind_on_error: bool,
}

pub struct Lowerer {
    next_val: usize,
    next_block: usize,
    current_instructions: Vec<Instruction>,
    blocks: Vec<BasicBlock>,
    variables: HashMap<String, ValueId>,
    variable_types: HashMap<String, Type>,
    parent_variable_types: HashMap<String, Type>,
    boxed_vars: HashSet<String>,
    parent_boxed_vars: HashSet<String>,
    task_value_inner_types: HashMap<String, Type>,
    parent_task_inner_types: HashMap<String, Type>,
    captured_order: Vec<(String, Type)>,
    capture_slots: HashMap<String, (ValueId, Type)>,
    entry_prelude: Vec<Instruction>,
    hidden_env_param: Option<ValueId>,
    synthetic_class_sizes: HashMap<String, usize>,
    capture_diagnostics: Arc<Mutex<Vec<syntra_diagnostics::Diagnostic>>>,
    value_types: HashMap<ValueId, Type>,
    class_layouts: HashMap<String, ClassLayout>,
    class_decls: HashMap<String, ClassDecl>,
    pub(crate) class_parents: HashMap<String, String>,
    class_generic_params: HashMap<String, Vec<String>>,
    interface_names: HashSet<String>,
    interface_methods: HashMap<(String, String), Type>,
    pub(crate) interface_implementors: HashMap<String, Vec<String>>,
    method_owners: HashMap<(String, String), String>,
    method_return_types: HashMap<(String, String), Type>,
    static_field_slots: HashMap<(String, String), (i64, Type)>,
    static_field_inits: Vec<(i64, Type, Expr, Span)>,
    function_return_types: HashMap<String, Type>,
    function_signatures: HashMap<String, (Vec<Type>, Type)>,
    callback_trampolines: HashMap<String, String>,
    generic_functions: HashMap<String, FunctionDecl>,
    generic_classes: HashMap<String, ClassDecl>,
    specialized_functions: HashSet<String>,
    specialized_classes: HashSet<String>,
    specialized_class_origins: HashMap<String, (String, Vec<Type>)>,
    monomorph_depth: usize,
    active_type_subst: HashMap<String, Type>,
    current_return_type: Type,
    current_class: Option<String>,
    current_block_id: BlockId,
    try_stack: Vec<TryContext>,
    finally_stack: Vec<FinallyFrame>,
    loop_stack: Vec<LoopTarget>,
    inline_return_stack: Vec<InlineReturnTarget>,
    unwind_on_error: bool,
    may_throw_functions: HashSet<String>,
    error_fallback_vals: HashSet<ValueId>,
    pub extra_functions: Vec<SirFunction>,
}

impl Default for Lowerer {
    fn default() -> Self {
        Self::new()
    }
}

impl Lowerer {
    pub fn new() -> Self {
        Self {
            next_val: 0,
            next_block: 0,
            current_instructions: Vec::new(),
            blocks: Vec::new(),
            variables: HashMap::new(),
            variable_types: HashMap::new(),
            parent_variable_types: HashMap::new(),
            boxed_vars: HashSet::new(),
            parent_boxed_vars: HashSet::new(),
            task_value_inner_types: HashMap::new(),
            parent_task_inner_types: HashMap::new(),
            captured_order: Vec::new(),
            capture_slots: HashMap::new(),
            entry_prelude: Vec::new(),
            hidden_env_param: None,
            synthetic_class_sizes: HashMap::new(),
            capture_diagnostics: Arc::new(Mutex::new(Vec::new())),
            value_types: HashMap::new(),
            class_layouts: HashMap::new(),
            class_decls: HashMap::new(),
            class_parents: HashMap::new(),
            class_generic_params: HashMap::new(),
            interface_names: HashSet::new(),
            interface_methods: HashMap::new(),
            interface_implementors: HashMap::new(),
            method_owners: HashMap::new(),
            method_return_types: HashMap::new(),
            static_field_slots: HashMap::new(),
            static_field_inits: Vec::new(),
            function_return_types: HashMap::new(),
            function_signatures: HashMap::new(),
            callback_trampolines: HashMap::new(),
            generic_functions: HashMap::new(),
            generic_classes: HashMap::new(),
            specialized_functions: HashSet::new(),
            specialized_classes: HashSet::new(),
            specialized_class_origins: HashMap::new(),
            monomorph_depth: 0,
            active_type_subst: HashMap::new(),
            current_return_type: Type::Void,
            current_class: None,
            current_block_id: BlockId(0),
            try_stack: Vec::new(),
            finally_stack: Vec::new(),
            loop_stack: Vec::new(),
            inline_return_stack: Vec::new(),
            unwind_on_error: false,
            may_throw_functions: HashSet::new(),
            error_fallback_vals: HashSet::new(),
            extra_functions: Vec::new(),
        }
    }

    fn lowering_error(&mut self, message: impl Into<String>, span: Span) {
        let mut diagnostics = self
            .capture_diagnostics
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        diagnostics.push(syntra_diagnostics::Diagnostic::error(
            "SIR-010", message, span,
        ));
    }

    fn checked_arg(&mut self, args: &[ValueId], idx: usize, ctx: &str, span: Span) -> ValueId {
        if let Some(&v) = args.get(idx) {
            v
        } else {
            self.lowering_error(
                format!(
                    "Missing argument {} in '{}' (got {} argument(s))",
                    idx + 1,
                    ctx,
                    args.len()
                ),
                span,
            );
            let dummy = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: dummy,
                ty: Type::Int,
                op: Op::ConstInt(0),
                span,
            });
            self.value_types.insert(dummy, Type::Int);
            dummy
        }
    }

    fn with_saved_function_state<R>(
        &mut self,
        new_subst: HashMap<String, Type>,
        new_class: Option<String>,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let saved = SavedFunctionState {
            current_instructions: std::mem::take(&mut self.current_instructions),
            blocks: std::mem::take(&mut self.blocks),
            variables: std::mem::take(&mut self.variables),
            variable_types: std::mem::take(&mut self.variable_types),
            parent_variable_types: std::mem::take(&mut self.parent_variable_types),
            boxed_vars: std::mem::take(&mut self.boxed_vars),
            parent_boxed_vars: std::mem::take(&mut self.parent_boxed_vars),
            value_types: std::mem::take(&mut self.value_types),
            task_value_inner_types: std::mem::take(&mut self.task_value_inner_types),
            parent_task_inner_types: std::mem::take(&mut self.parent_task_inner_types),
            captured_order: std::mem::take(&mut self.captured_order),
            capture_slots: std::mem::take(&mut self.capture_slots),
            entry_prelude: std::mem::take(&mut self.entry_prelude),
            hidden_env_param: self.hidden_env_param.take(),
            current_return_type: std::mem::replace(&mut self.current_return_type, Type::Void),
            current_class: std::mem::replace(&mut self.current_class, new_class),
            current_block_id: std::mem::replace(&mut self.current_block_id, BlockId(0)),
            try_stack: std::mem::take(&mut self.try_stack),
            finally_stack: std::mem::take(&mut self.finally_stack),
            loop_stack: std::mem::take(&mut self.loop_stack),
            inline_return_stack: std::mem::take(&mut self.inline_return_stack),
            active_type_subst: std::mem::replace(&mut self.active_type_subst, new_subst),
            unwind_on_error: std::mem::replace(&mut self.unwind_on_error, false),
        };
        let result = f(self);
        self.current_instructions = saved.current_instructions;
        self.blocks = saved.blocks;
        self.variables = saved.variables;
        self.variable_types = saved.variable_types;
        self.parent_variable_types = saved.parent_variable_types;
        self.boxed_vars = saved.boxed_vars;
        self.parent_boxed_vars = saved.parent_boxed_vars;
        self.value_types = saved.value_types;
        self.task_value_inner_types = saved.task_value_inner_types;
        self.parent_task_inner_types = saved.parent_task_inner_types;
        self.captured_order = saved.captured_order;
        self.capture_slots = saved.capture_slots;
        self.entry_prelude = saved.entry_prelude;
        self.hidden_env_param = saved.hidden_env_param;
        self.current_return_type = saved.current_return_type;
        self.current_class = saved.current_class;
        self.current_block_id = saved.current_block_id;
        self.try_stack = saved.try_stack;
        self.finally_stack = saved.finally_stack;
        self.loop_stack = saved.loop_stack;
        self.inline_return_stack = saved.inline_return_stack;
        self.active_type_subst = saved.active_type_subst;
        self.unwind_on_error = saved.unwind_on_error;
        result
    }

    fn spawn_child_lowerer(&self) -> Self {
        let mut child = Self::new();
        child.next_val = self.next_val;
        child.next_block = self.next_block;
        child.capture_diagnostics = Arc::clone(&self.capture_diagnostics);
        child.class_layouts = self.class_layouts.clone();
        child.class_decls = self.class_decls.clone();
        child.class_parents = self.class_parents.clone();
        child.class_generic_params = self.class_generic_params.clone();
        child.interface_names = self.interface_names.clone();
        child.interface_methods = self.interface_methods.clone();
        child.interface_implementors = self.interface_implementors.clone();
        child.method_owners = self.method_owners.clone();
        child.method_return_types = self.method_return_types.clone();
        child.static_field_slots = self.static_field_slots.clone();
        child.function_return_types = self.function_return_types.clone();
        child.function_signatures = self.function_signatures.clone();
        child.callback_trampolines = self.callback_trampolines.clone();
        child.generic_functions = self.generic_functions.clone();
        child.generic_classes = self.generic_classes.clone();
        child.specialized_functions = self.specialized_functions.clone();
        child.specialized_classes = self.specialized_classes.clone();
        child.specialized_class_origins = self.specialized_class_origins.clone();
        child.monomorph_depth = self.monomorph_depth;
        child.active_type_subst = self.active_type_subst.clone();
        child.may_throw_functions = self.may_throw_functions.clone();
        child.current_class = self.current_class.clone();
        let mut captured_types = self.parent_variable_types.clone();
        captured_types.extend(self.variable_types.clone());
        child.parent_variable_types = captured_types;
        let mut captured_boxed = self.parent_boxed_vars.clone();
        captured_boxed.extend(self.boxed_vars.clone());
        child.parent_boxed_vars = captured_boxed;
        let mut captured_tasks = self.parent_task_inner_types.clone();
        captured_tasks.extend(self.task_value_inner_types.clone());
        child.parent_task_inner_types = captured_tasks;
        let env_id = child.alloc_val();
        child.hidden_env_param = Some(env_id);
        child
    }

    fn merge_child_lowerer(&mut self, child: Self) {
        self.next_val = child.next_val;
        self.next_block = child.next_block;
        self.class_layouts.extend(child.class_layouts);
        self.synthetic_class_sizes
            .extend(child.synthetic_class_sizes);
        self.method_return_types.extend(child.method_return_types);
        self.function_return_types
            .extend(child.function_return_types);
        self.function_signatures.extend(child.function_signatures);
        self.callback_trampolines.extend(child.callback_trampolines);
        self.specialized_functions
            .extend(child.specialized_functions);
        self.specialized_classes.extend(child.specialized_classes);
        self.specialized_class_origins
            .extend(child.specialized_class_origins);
        self.extra_functions.extend(child.extra_functions);
    }

    fn mangle_type(ty: &Type) -> String {
        match ty {
            Type::Int => "int".to_string(),
            Type::Float => "float".to_string(),
            Type::Bool => "bool".to_string(),
            Type::String => "str".to_string(),
            Type::Void => "void".to_string(),
            Type::Array(inner) => format!("arr_{}", Self::mangle_type(inner)),
            Type::Class(name) | Type::Interface(name) | Type::GenericParam(name) => name.clone(),
            Type::GenericInstance(name, args) => Self::mangle_generic_name(name, args),
            Type::Function {
                params,
                return_type,
            } => {
                let parts: Vec<String> = params.iter().map(Self::mangle_type).collect();
                format!(
                    "fn_{}_to_{}",
                    parts.join("_"),
                    Self::mangle_type(return_type)
                )
            }
            Type::Any => "any".to_string(),
            Type::Unknown => "unk".to_string(),
        }
    }

    fn mangle_generic_name(base: &str, args: &[Type]) -> String {
        let parts: Vec<String> = args.iter().map(Self::mangle_type).collect();
        format!("{base}__g_{}__e", parts.join("__"))
    }

    fn bind_generic_params_in_type(ty: &Type, params: &HashSet<String>) -> Type {
        match ty {
            Type::Class(name) if params.contains(name) => Type::GenericParam(name.clone()),
            Type::Array(inner) => {
                Type::Array(Box::new(Self::bind_generic_params_in_type(inner, params)))
            }
            Type::GenericInstance(name, args) => Type::GenericInstance(
                name.clone(),
                args.iter()
                    .map(|a| Self::bind_generic_params_in_type(a, params))
                    .collect(),
            ),
            Type::Function {
                params: fn_params,
                return_type,
            } => Type::Function {
                params: fn_params
                    .iter()
                    .map(|p| Self::bind_generic_params_in_type(p, params))
                    .collect(),
                return_type: Box::new(Self::bind_generic_params_in_type(return_type, params)),
            },
            other => other.clone(),
        }
    }

    fn substitute_generic_params(ty: &Type, mapping: &HashMap<String, Type>) -> Type {
        match ty {
            Type::GenericParam(name) | Type::Class(name) if mapping.contains_key(name) => {
                mapping[name].clone()
            }
            Type::Array(inner) => {
                Type::Array(Box::new(Self::substitute_generic_params(inner, mapping)))
            }
            Type::GenericInstance(name, args) => Type::GenericInstance(
                name.clone(),
                args.iter()
                    .map(|a| Self::substitute_generic_params(a, mapping))
                    .collect(),
            ),
            Type::Function {
                params,
                return_type,
            } => Type::Function {
                params: params
                    .iter()
                    .map(|p| Self::substitute_generic_params(p, mapping))
                    .collect(),
                return_type: Box::new(Self::substitute_generic_params(return_type, mapping)),
            },
            other => other.clone(),
        }
    }

    fn unify_sir_generic_type(
        &self,
        expected: &Type,
        actual: &Type,
        mapping: &mut HashMap<String, Type>,
    ) {
        if *actual == Type::Unknown {
            return;
        }
        match expected {
            Type::GenericParam(name) => {
                mapping
                    .entry(name.clone())
                    .or_insert_with(|| actual.clone());
            }
            Type::Array(exp_inner) => {
                if let Type::Array(act_inner) = actual {
                    self.unify_sir_generic_type(exp_inner, act_inner, mapping);
                }
            }
            Type::GenericInstance(exp_cls, exp_args) => match actual {
                Type::GenericInstance(act_cls, act_args)
                    if exp_cls == act_cls && exp_args.len() == act_args.len() =>
                {
                    for (ea, aa) in exp_args.iter().zip(act_args.iter()) {
                        self.unify_sir_generic_type(ea, aa, mapping);
                    }
                }
                Type::Class(mangled_cls) => {
                    if let Some((orig_cls, orig_args)) =
                        self.specialized_class_origins.get(mangled_cls)
                    {
                        if orig_cls == exp_cls && orig_args.len() == exp_args.len() {
                            for (ea, oa) in exp_args.iter().zip(orig_args.iter()) {
                                self.unify_sir_generic_type(ea, oa, mapping);
                            }
                        }
                    }
                }
                _ => {}
            },
            Type::Function {
                params: exp_params,
                return_type: exp_ret,
            } => {
                if let Type::Function {
                    params: act_params,
                    return_type: act_ret,
                } = actual
                {
                    if exp_params.len() == act_params.len() {
                        for (ep, ap) in exp_params.iter().zip(act_params.iter()) {
                            self.unify_sir_generic_type(ep, ap, mapping);
                        }
                        self.unify_sir_generic_type(exp_ret, act_ret, mapping);
                    }
                }
            }
            _ => {}
        }
    }

    fn peek_resolved_type(&self, ty: &Type) -> Type {
        match ty {
            Type::Class(name) | Type::GenericParam(name) => self
                .active_type_subst
                .get(name)
                .cloned()
                .unwrap_or_else(|| ty.clone()),
            Type::Array(inner) => Type::Array(Box::new(self.peek_resolved_type(inner))),
            Type::GenericInstance(name, args) => {
                let resolved_args: Vec<Type> =
                    args.iter().map(|a| self.peek_resolved_type(a)).collect();
                if name == "Array" && resolved_args.len() == 1 {
                    Type::Array(Box::new(resolved_args[0].clone()))
                } else if self.generic_classes.contains_key(name) {
                    Type::Class(Self::mangle_generic_name(name, &resolved_args))
                } else {
                    Type::GenericInstance(name.clone(), resolved_args)
                }
            }
            Type::Function {
                params,
                return_type,
            } => Type::Function {
                params: params.iter().map(|p| self.peek_resolved_type(p)).collect(),
                return_type: Box::new(self.peek_resolved_type(return_type)),
            },
            other => other.clone(),
        }
    }

    fn resolve_map_value_type(&self, map_expr: &Expr, map_val: ValueId) -> Option<Type> {
        let map_ty = self
            .value_types
            .get(&map_val)
            .cloned()
            .or_else(|| self.get_object_type(map_expr))?;
        match map_ty {
            Type::GenericInstance(name, gen_args) if name == "Map" && gen_args.len() >= 2 => {
                Some(self.peek_resolved_type(&gen_args[1]))
            }
            _ => None,
        }
    }

    fn json_array_elem_kind(elem_ty: &Type) -> i64 {
        match elem_ty {
            Type::Int => 0,
            Type::String => 1,
            Type::Class(c) | Type::GenericInstance(c, _) if c == "Map" => 2,
            Type::Bool => 3,
            Type::Float => 5,
            Type::Class(_) | Type::Interface(_) | Type::GenericInstance(_, _) => 6,
            _ => -1,
        }
    }

    fn json_field_kind_and_elem(ty: &Type) -> (i64, i64) {
        match ty {
            Type::Int => (0, -1),
            Type::String => (1, -1),
            Type::Class(c) | Type::GenericInstance(c, _) if c == "Map" => (2, -1),
            Type::Bool => (3, -1),
            Type::Float => (5, -1),
            Type::Class(_) | Type::Interface(_) | Type::GenericInstance(_, _) => (6, -1),
            Type::Array(inner) => (8, Self::json_array_elem_kind(inner)),
            _ => (9, -1),
        }
    }

    fn build_class_layout_spec(layout: &ClassLayout) -> String {
        let mut fields: Vec<&FieldLayout> = layout.fields.values().collect();
        fields.sort_by(|a, b| a.name.cmp(&b.name));
        let parts: Vec<String> = fields
            .into_iter()
            .map(|f| {
                let (kind, elem_kind) = Self::json_field_kind_and_elem(&f.ty);
                format!("{}:{}:{}:{}", f.name, kind, elem_kind, f.offset)
            })
            .collect();
        parts.join(";")
    }

    fn emit_map_set(
        &mut self,
        map_val: ValueId,
        key_val: ValueId,
        val: ValueId,
        span: Span,
    ) -> ValueId {
        let value_ty = self.value_types.get(&val).cloned().unwrap_or(Type::Unknown);
        if value_ty == Type::String {
            // Look back past pure loads/field-reads (e.g. loading `map_val` after lowering `args`)
            // to fuse `map.set(k, str.slice(a, b))` into a zero-temp `syntra_map_set_string_slice`.
            let mut slice_idx: Option<usize> = None;
            for idx in (0..self.current_instructions.len()).rev() {
                let inst = &self.current_instructions[idx];
                if inst.result == val {
                    if matches!(
                        &inst.op,
                        Op::Call { func_name, args }
                            if func_name == "syntra_str_slice" && args.len() == 3
                    ) {
                        slice_idx = Some(idx);
                    }
                    break;
                }
                let pure_unrelated = match &inst.op {
                    Op::Load { ptr } => *ptr != val,
                    Op::GetField { object, .. } => *object != val,
                    Op::ConstInt(_) | Op::ConstBool(_) | Op::ConstString(_) | Op::ConstNull => true,
                    _ => false,
                };
                if !pure_unrelated {
                    break;
                }
            }
            if let Some(idx) = slice_idx {
                if let Op::Call {
                    args: slice_args, ..
                } = self.current_instructions.remove(idx).op
                {
                    let res = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: res,
                        ty: Type::Void,
                        op: Op::Call {
                            func_name: "syntra_map_set_string_slice".to_string(),
                            args: vec![
                                map_val,
                                key_val,
                                slice_args[0],
                                slice_args[1],
                                slice_args[2],
                            ],
                        },
                        span,
                    });
                    self.value_types.insert(res, Type::Void);
                    return res;
                }
            }
        }
        let (func_name, args) = match &value_ty {
            Type::String => ("syntra_map_set_string", vec![map_val, key_val, val]),
            Type::Float => ("syntra_map_set_float", vec![map_val, key_val, val]),
            Type::Bool => ("syntra_map_set_bool", vec![map_val, key_val, val]),
            Type::Class(c) | Type::GenericInstance(c, _) if c == "Map" => {
                ("syntra_map_set_map", vec![map_val, key_val, val])
            }
            Type::Array(elem_ty) => {
                let elem_kind = Self::json_array_elem_kind(elem_ty);
                let kind_val = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: kind_val,
                    ty: Type::Int,
                    op: Op::ConstInt(elem_kind),
                    span,
                });
                self.value_types.insert(kind_val, Type::Int);
                (
                    "syntra_map_set_array",
                    vec![map_val, key_val, val, kind_val],
                )
            }
            Type::Class(_)
            | Type::Interface(_)
            | Type::GenericInstance(_, _)
            | Type::Function { .. } => ("syntra_map_set_reference", vec![map_val, key_val, val]),
            _ => ("syntra_map_set", vec![map_val, key_val, val]),
        };
        let res = self.alloc_val();
        self.current_instructions.push(Instruction {
            result: res,
            ty: Type::Void,
            op: Op::Call {
                func_name: func_name.to_string(),
                args,
            },
            span,
        });
        self.value_types.insert(res, Type::Void);
        res
    }

    fn emit_map_get(
        &mut self,
        map_expr: &Expr,
        map_val: ValueId,
        key_val: ValueId,
        span: Span,
    ) -> ValueId {
        let ret_ty = self
            .resolve_map_value_type(map_expr, map_val)
            .unwrap_or(Type::Int);
        let func_name = match ret_ty {
            Type::String => "syntra_map_get_string",
            Type::Float => "syntra_map_get_float",
            _ => "syntra_map_get",
        };
        let res = self.alloc_val();
        self.current_instructions.push(Instruction {
            result: res,
            ty: ret_ty.clone(),
            op: Op::Call {
                func_name: func_name.to_string(),
                args: vec![map_val, key_val],
            },
            span,
        });
        self.value_types.insert(res, ret_ty);
        res
    }

    fn resolve_sir_type(&mut self, ty: &Type) -> Type {
        match ty {
            Type::Class(name) | Type::GenericParam(name) => {
                if let Some(sub) = self.active_type_subst.get(name) {
                    sub.clone()
                } else if self.interface_names.contains(name) {
                    Type::Interface(name.clone())
                } else {
                    ty.clone()
                }
            }
            Type::Array(inner) => Type::Array(Box::new(self.resolve_sir_type(inner))),
            Type::GenericInstance(name, args) => {
                let resolved_args: Vec<Type> =
                    args.iter().map(|a| self.resolve_sir_type(a)).collect();
                if name == "Array" && resolved_args.len() == 1 {
                    Type::Array(Box::new(resolved_args[0].clone()))
                } else if self.generic_classes.contains_key(name) {
                    let mangled = self.ensure_specialized_class(name, &resolved_args);
                    Type::Class(mangled)
                } else {
                    Type::GenericInstance(name.clone(), resolved_args)
                }
            }
            Type::Function {
                params,
                return_type,
            } => {
                let resolved_params = params.iter().map(|p| self.resolve_sir_type(p)).collect();
                let resolved_ret = self.resolve_sir_type(return_type);
                Type::Function {
                    params: resolved_params,
                    return_type: Box::new(resolved_ret),
                }
            }
            other => other.clone(),
        }
    }

    fn ensure_specialized_class(&mut self, base_name: &str, gen_args: &[Type]) -> String {
        let resolved_args: Vec<Type> = gen_args.iter().map(|a| self.resolve_sir_type(a)).collect();
        let mangled_name = Self::mangle_generic_name(base_name, &resolved_args);
        if !self.specialized_classes.insert(mangled_name.clone()) {
            return mangled_name;
        }
        if self.monomorph_depth >= MAX_MONOMORPH_DEPTH {
            self.lowering_error(
                format!(
                    "Generic class monomorphization depth limit ({MAX_MONOMORPH_DEPTH}) exceeded for '{base_name}'"
                ),
                Span::default(),
            );
            return mangled_name;
        }
        let Some(cls_template) = self.generic_classes.get(base_name).cloned() else {
            return mangled_name;
        };
        self.monomorph_depth += 1;

        self.specialized_class_origins.insert(
            mangled_name.clone(),
            (base_name.to_string(), resolved_args.clone()),
        );

        let mut subst = HashMap::new();
        for (p, a) in cls_template.generic_params.iter().zip(resolved_args.iter()) {
            subst.insert(p.clone(), a.clone());
        }

        // Pre-register specialized class layout and method signatures using `subst`.
        let mut specialized_cls = cls_template.clone();
        specialized_cls.name = mangled_name.clone();
        specialized_cls.generic_params.clear();

        self.with_saved_function_state(subst, Some(mangled_name.clone()), |this| {
            let mut offset = 0;
            let mut fields = HashMap::new();
            for member in &specialized_cls.members {
                if let ClassMember::Field(f) = member {
                    let raw_ty = Type::from_ast(&f.ty);
                    let ty = this.resolve_sir_type(&raw_ty);
                    fields.insert(
                        f.name.clone(),
                        FieldLayout {
                            name: f.name.clone(),
                            offset,
                            ty,
                        },
                    );
                    offset += 8;
                }
            }
            let total_size = if offset == 0 { 8 } else { offset };
            this.class_layouts.insert(
                mangled_name.clone(),
                ClassLayout {
                    name: mangled_name.clone(),
                    fields,
                    total_size,
                },
            );
            this.function_return_types.insert(
                format!("{mangled_name}_new"),
                Type::Class(mangled_name.clone()),
            );

            for member in &specialized_cls.members {
                if let ClassMember::Method(m) = member {
                    let ret_ty = if m.func.is_async {
                        let inner = m
                            .func
                            .return_type
                            .as_ref()
                            .map(|rt| {
                                let raw = Type::from_ast(rt);
                                this.resolve_sir_type(&raw)
                            })
                            .unwrap_or(Type::Void);
                        Type::GenericInstance("Task".to_string(), vec![inner])
                    } else {
                        m.func
                            .return_type
                            .as_ref()
                            .map(|rt| {
                                let raw = Type::from_ast(rt);
                                this.resolve_sir_type(&raw)
                            })
                            .unwrap_or(Type::Void)
                    };
                    this.method_return_types
                        .insert((mangled_name.clone(), m.func.name.clone()), ret_ty.clone());
                    this.function_return_types
                        .insert(format!("{}_{}", mangled_name, m.func.name), ret_ty);
                }
            }

            let mut lowered_members = Vec::new();
            let mut has_explicit_constructor = false;
            for member in &specialized_cls.members {
                if let ClassMember::Constructor(ctor) = member {
                    lowered_members.push(this.lower_constructor(&specialized_cls, ctor));
                    has_explicit_constructor = true;
                    break;
                }
            }
            if !has_explicit_constructor {
                lowered_members.push(this.lower_default_constructor(&specialized_cls));
            }

            for member in &specialized_cls.members {
                if let ClassMember::Method(m) = member {
                    let mut method_func = m.func.clone();
                    method_func.name = format!("{}_{}", mangled_name, m.func.name);
                    if !m.is_static {
                        method_func.params.insert(
                            0,
                            Param {
                                name: "this".to_string(),
                                ty: TypeRef::simple(mangled_name.clone(), m.func.span),
                                span: m.func.span,
                            },
                        );
                    }
                    if method_func.is_async {
                        let (worker, wrapper) = this.lower_async_function(&method_func);
                        lowered_members.push(worker);
                        lowered_members.push(wrapper);
                    } else {
                        lowered_members.push(this.lower_function(&method_func));
                    }
                }
            }
            this.extra_functions.extend(lowered_members);
        });

        self.monomorph_depth = self.monomorph_depth.saturating_sub(1);
        mangled_name
    }

    fn resolve_called_function(&mut self, name: &str, arg_tys: &[Type]) -> (String, Type) {
        if let Some(func_template) = self.generic_functions.get(name).cloned() {
            let gen_set: HashSet<String> = func_template.generic_params.iter().cloned().collect();
            let mut mapping = HashMap::new();
            for (p, act_ty) in func_template.params.iter().zip(arg_tys.iter()) {
                let raw_param_ty = Type::from_ast(&p.ty);
                let bound_param_ty = Self::bind_generic_params_in_type(&raw_param_ty, &gen_set);
                let resolved_act = self.resolve_sir_type(act_ty);
                self.unify_sir_generic_type(&bound_param_ty, &resolved_act, &mut mapping);
            }

            let mut concrete_args = Vec::with_capacity(func_template.generic_params.len());
            let mut resolved_subst = HashMap::new();
            for gp in &func_template.generic_params {
                let raw_t = mapping.get(gp).cloned().unwrap_or(Type::Int);
                let res_t = self.resolve_sir_type(&raw_t);
                resolved_subst.insert(gp.clone(), res_t.clone());
                concrete_args.push(res_t);
            }

            let mangled_fn = Self::mangle_generic_name(name, &concrete_args);
            let ret_ty = if func_template.is_async {
                let inner = func_template
                    .return_type
                    .as_ref()
                    .map(|rt| {
                        let raw = Type::from_ast(rt);
                        let bound = Self::bind_generic_params_in_type(&raw, &gen_set);
                        let subbed = Self::substitute_generic_params(&bound, &resolved_subst);
                        self.resolve_sir_type(&subbed)
                    })
                    .unwrap_or(Type::Void);
                Type::GenericInstance("Task".to_string(), vec![inner])
            } else {
                func_template
                    .return_type
                    .as_ref()
                    .map(|rt| {
                        let raw = Type::from_ast(rt);
                        let bound = Self::bind_generic_params_in_type(&raw, &gen_set);
                        let subbed = Self::substitute_generic_params(&bound, &resolved_subst);
                        self.resolve_sir_type(&subbed)
                    })
                    .unwrap_or(Type::Void)
            };

            self.function_return_types
                .insert(mangled_fn.clone(), ret_ty.clone());

            if self.specialized_functions.insert(mangled_fn.clone()) {
                if self.monomorph_depth >= MAX_MONOMORPH_DEPTH {
                    self.lowering_error(
                        format!(
                            "Generic function monomorphization depth limit ({MAX_MONOMORPH_DEPTH}) exceeded for '{name}'"
                        ),
                        func_template.span,
                    );
                    return (mangled_fn, ret_ty);
                }
                if self.may_throw_functions.contains(name) {
                    self.may_throw_functions.insert(mangled_fn.clone());
                }
                let mut spec_decl = func_template.clone();
                spec_decl.name = mangled_fn.clone();
                spec_decl.generic_params.clear();

                self.monomorph_depth += 1;
                self.with_saved_function_state(resolved_subst, None, |this| {
                    if spec_decl.is_async {
                        let (worker, wrapper) = this.lower_async_function(&spec_decl);
                        this.extra_functions.push(worker);
                        this.extra_functions.push(wrapper);
                    } else {
                        let lowered = this.lower_function(&spec_decl);
                        this.extra_functions.push(lowered);
                    }
                });
                self.monomorph_depth = self.monomorph_depth.saturating_sub(1);
            }

            return (mangled_fn, ret_ty);
        }

        let ret_ty = self
            .function_return_types
            .get(name)
            .cloned()
            .unwrap_or(Type::Int);
        (name.to_string(), ret_ty)
    }

    fn alloc_val(&mut self) -> ValueId {
        let id = ValueId(self.next_val);
        self.next_val += 1;
        id
    }

    fn alloc_block(&mut self) -> BlockId {
        let id = BlockId(self.next_block);
        self.next_block += 1;
        id
    }

    pub(crate) fn take_capture_diagnostics(&self) -> Vec<syntra_diagnostics::Diagnostic> {
        let mut diagnostics = self
            .capture_diagnostics
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        std::mem::take(&mut *diagnostics)
    }

    fn capture_parent_var(&mut self, name: &str, span: Span) -> Option<(ValueId, Type)> {
        if let Some((slot, ty)) = self.capture_slots.get(name).cloned() {
            return Some((slot, ty));
        }
        let var_ty = self.parent_variable_types.get(name)?.clone();
        let is_boxed = self.parent_boxed_vars.contains(name);
        let env_param = self.hidden_env_param?;
        let idx = self.captured_order.len();
        let slot_ty = if is_boxed {
            Type::Class("__CaptureCell".to_string())
        } else {
            var_ty.clone()
        };
        self.captured_order
            .push((name.to_string(), slot_ty.clone()));
        if let Some(inner_task_ty) = self.parent_task_inner_types.get(name).cloned() {
            self.task_value_inner_types
                .insert(name.to_string(), inner_task_ty);
        }

        let loaded = self.alloc_val();
        self.entry_prelude.push(Instruction {
            result: loaded,
            ty: slot_ty.clone(),
            op: Op::GetField {
                object: env_param,
                field_name: name.to_string(),
                offset: idx * 8,
            },
            span,
        });
        self.value_types.insert(loaded, slot_ty.clone());

        let result_id = if name == "this" {
            self.variables.insert("this".to_string(), loaded);
            self.variable_types
                .insert("this".to_string(), var_ty.clone());
            loaded
        } else {
            let slot = self.alloc_val();
            self.entry_prelude.push(Instruction {
                result: slot,
                ty: slot_ty.clone(),
                op: Op::Alloc {
                    domain: MemoryDomain::Stack,
                    ty: slot_ty.clone(),
                },
                span,
            });
            self.value_types.insert(slot, slot_ty.clone());

            let st = self.alloc_val();
            self.entry_prelude.push(Instruction {
                result: st,
                ty: Type::Void,
                op: Op::Store {
                    ptr: slot,
                    val: loaded,
                },
                span,
            });
            self.value_types.insert(st, Type::Void);

            self.variables.insert(name.to_string(), slot);
            self.variable_types.insert(name.to_string(), var_ty.clone());
            if is_boxed {
                self.boxed_vars.insert(name.to_string());
            } else {
                self.boxed_vars.remove(name);
            }
            slot
        };
        self.capture_slots
            .insert(name.to_string(), (result_id, var_ty.clone()));
        Some((result_id, var_ty))
    }

    fn emit_load_variable_slot(
        &mut self,
        name: &str,
        slot: ValueId,
        var_ty: Type,
        span: Span,
    ) -> ValueId {
        if self.boxed_vars.contains(name) {
            let cell_ty = Type::Class("__CaptureCell".to_string());
            let cell = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: cell,
                ty: cell_ty.clone(),
                op: Op::Load { ptr: slot },
                span,
            });
            self.value_types.insert(cell, cell_ty);
            let res = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: res,
                ty: var_ty.clone(),
                op: Op::GetField {
                    object: cell,
                    field_name: "value".to_string(),
                    offset: 0,
                },
                span,
            });
            self.value_types.insert(res, var_ty);
            res
        } else {
            let res = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: res,
                ty: var_ty.clone(),
                op: Op::Load { ptr: slot },
                span,
            });
            self.value_types.insert(res, var_ty);
            res
        }
    }

    fn emit_store_variable_slot(&mut self, name: &str, slot: ValueId, val: ValueId, span: Span) {
        if self.boxed_vars.contains(name) {
            let cell_ty = Type::Class("__CaptureCell".to_string());
            let cell = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: cell,
                ty: cell_ty.clone(),
                op: Op::Load { ptr: slot },
                span,
            });
            self.value_types.insert(cell, cell_ty);
            let st = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: st,
                ty: Type::Void,
                op: Op::SetField {
                    object: cell,
                    field_name: "value".to_string(),
                    offset: 0,
                    val,
                },
                span,
            });
            self.value_types.insert(st, Type::Void);
        } else {
            let st = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: st,
                ty: Type::Void,
                op: Op::Store { ptr: slot, val },
                span,
            });
            self.value_types.insert(st, Type::Void);
        }
    }

    fn emit_init_variable_slot(
        &mut self,
        name: &str,
        var_ty: Type,
        init_val: ValueId,
        is_boxed: bool,
        span: Span,
    ) -> ValueId {
        if is_boxed {
            self.synthetic_class_sizes
                .entry("__CaptureCell".to_string())
                .or_insert(8);
            let cell_ty = Type::Class("__CaptureCell".to_string());
            let cell = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: cell,
                ty: cell_ty.clone(),
                op: Op::NewObject {
                    class_name: "__CaptureCell".to_string(),
                    domain: MemoryDomain::TracingManaged,
                    args: Vec::new(),
                },
                span,
            });
            self.value_types.insert(cell, cell_ty.clone());
            let set_val = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: set_val,
                ty: Type::Void,
                op: Op::SetField {
                    object: cell,
                    field_name: "value".to_string(),
                    offset: 0,
                    val: init_val,
                },
                span,
            });
            self.value_types.insert(set_val, Type::Void);

            let slot = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: slot,
                ty: cell_ty.clone(),
                op: Op::Alloc {
                    domain: MemoryDomain::Stack,
                    ty: cell_ty.clone(),
                },
                span,
            });
            self.value_types.insert(slot, cell_ty);
            let st = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: st,
                ty: Type::Void,
                op: Op::Store {
                    ptr: slot,
                    val: cell,
                },
                span,
            });
            self.value_types.insert(st, Type::Void);
            self.variables.insert(name.to_string(), slot);
            self.variable_types.insert(name.to_string(), var_ty);
            self.boxed_vars.insert(name.to_string());
            slot
        } else {
            let slot = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: slot,
                ty: var_ty.clone(),
                op: Op::Alloc {
                    domain: MemoryDomain::Stack,
                    ty: var_ty.clone(),
                },
                span,
            });
            self.value_types.insert(slot, var_ty.clone());
            let st = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: st,
                ty: Type::Void,
                op: Op::Store {
                    ptr: slot,
                    val: init_val,
                },
                span,
            });
            self.value_types.insert(st, Type::Void);
            self.variables.insert(name.to_string(), slot);
            self.variable_types.insert(name.to_string(), var_ty);
            self.boxed_vars.remove(name);
            slot
        }
    }

    fn collect_mutable_captured_in_block(block: &Block) -> HashSet<String> {
        let mut lambda_used = HashSet::new();
        let mut all_mutated = HashSet::new();
        Self::scan_block_captures_and_mutations(block, false, &mut lambda_used, &mut all_mutated);
        lambda_used
            .into_iter()
            .filter(|name| all_mutated.contains(name))
            .collect()
    }

    fn scan_block_captures_and_mutations(
        block: &Block,
        in_lambda: bool,
        lambda_used: &mut HashSet<String>,
        all_mutated: &mut HashSet<String>,
    ) {
        for stmt in &block.statements {
            match stmt {
                Stmt::VarDecl { init, .. } => {
                    Self::scan_expr_captures_and_mutations(
                        init,
                        in_lambda,
                        lambda_used,
                        all_mutated,
                    );
                }
                Stmt::Assignment { target, value, .. }
                | Stmt::CompoundAssign { target, value, .. } => {
                    if let Expr::Variable(name, _) = target {
                        all_mutated.insert(name.clone());
                        if in_lambda {
                            lambda_used.insert(name.clone());
                        }
                    } else {
                        Self::scan_expr_captures_and_mutations(
                            target,
                            in_lambda,
                            lambda_used,
                            all_mutated,
                        );
                    }
                    Self::scan_expr_captures_and_mutations(
                        value,
                        in_lambda,
                        lambda_used,
                        all_mutated,
                    );
                }
                Stmt::If {
                    condition,
                    then_branch,
                    else_branch,
                    ..
                } => {
                    Self::scan_expr_captures_and_mutations(
                        condition,
                        in_lambda,
                        lambda_used,
                        all_mutated,
                    );
                    Self::scan_block_captures_and_mutations(
                        then_branch,
                        in_lambda,
                        lambda_used,
                        all_mutated,
                    );
                    if let Some(eb) = else_branch {
                        Self::scan_block_captures_and_mutations(
                            eb,
                            in_lambda,
                            lambda_used,
                            all_mutated,
                        );
                    }
                }
                Stmt::While {
                    condition, body, ..
                } => {
                    Self::scan_expr_captures_and_mutations(
                        condition,
                        in_lambda,
                        lambda_used,
                        all_mutated,
                    );
                    Self::scan_block_captures_and_mutations(
                        body,
                        in_lambda,
                        lambda_used,
                        all_mutated,
                    );
                }
                Stmt::For {
                    init,
                    condition,
                    update,
                    body,
                    ..
                } => {
                    if let Some(i) = init {
                        Self::scan_block_captures_and_mutations(
                            &Block {
                                statements: vec![*i.clone()],
                                span: Span::default(),
                            },
                            in_lambda,
                            lambda_used,
                            all_mutated,
                        );
                    }
                    if let Some(c) = condition {
                        Self::scan_expr_captures_and_mutations(
                            c,
                            in_lambda,
                            lambda_used,
                            all_mutated,
                        );
                    }
                    if let Some(u) = update {
                        Self::scan_block_captures_and_mutations(
                            &Block {
                                statements: vec![*u.clone()],
                                span: Span::default(),
                            },
                            in_lambda,
                            lambda_used,
                            all_mutated,
                        );
                    }
                    Self::scan_block_captures_and_mutations(
                        body,
                        in_lambda,
                        lambda_used,
                        all_mutated,
                    );
                }
                Stmt::ForIn { iterable, body, .. } => {
                    Self::scan_expr_captures_and_mutations(
                        iterable,
                        in_lambda,
                        lambda_used,
                        all_mutated,
                    );
                    Self::scan_block_captures_and_mutations(
                        body,
                        in_lambda,
                        lambda_used,
                        all_mutated,
                    );
                }
                Stmt::Return { value, .. } => {
                    if let Some(v) = value {
                        Self::scan_expr_captures_and_mutations(
                            v,
                            in_lambda,
                            lambda_used,
                            all_mutated,
                        );
                    }
                }
                Stmt::TryCatch {
                    try_block,
                    catch_block,
                    finally_block,
                    ..
                } => {
                    Self::scan_block_captures_and_mutations(
                        try_block,
                        in_lambda,
                        lambda_used,
                        all_mutated,
                    );
                    if let Some(cb) = catch_block {
                        Self::scan_block_captures_and_mutations(
                            cb,
                            in_lambda,
                            lambda_used,
                            all_mutated,
                        );
                    }
                    if let Some(fb) = finally_block {
                        Self::scan_block_captures_and_mutations(
                            fb,
                            in_lambda,
                            lambda_used,
                            all_mutated,
                        );
                    }
                }
                Stmt::Throw { expr, .. } | Stmt::Expr { expr, .. } => {
                    Self::scan_expr_captures_and_mutations(
                        expr,
                        in_lambda,
                        lambda_used,
                        all_mutated,
                    );
                }
                Stmt::Break { .. } | Stmt::Continue { .. } => {}
            }
        }
    }

    fn scan_expr_captures_and_mutations(
        expr: &Expr,
        in_lambda: bool,
        lambda_used: &mut HashSet<String>,
        all_mutated: &mut HashSet<String>,
    ) {
        match expr {
            Expr::Variable(name, _) => {
                if in_lambda {
                    lambda_used.insert(name.clone());
                }
            }
            Expr::Binary { left, right, .. } => {
                Self::scan_expr_captures_and_mutations(left, in_lambda, lambda_used, all_mutated);
                Self::scan_expr_captures_and_mutations(right, in_lambda, lambda_used, all_mutated);
            }
            Expr::Unary { expr: inner, .. } | Expr::Await { expr: inner, .. } => {
                Self::scan_expr_captures_and_mutations(inner, in_lambda, lambda_used, all_mutated);
            }
            Expr::Call { callee, args, .. } => {
                Self::scan_expr_captures_and_mutations(callee, in_lambda, lambda_used, all_mutated);
                for a in args {
                    Self::scan_expr_captures_and_mutations(a, in_lambda, lambda_used, all_mutated);
                }
            }
            Expr::MemberAccess { object, .. } => {
                Self::scan_expr_captures_and_mutations(object, in_lambda, lambda_used, all_mutated);
            }
            Expr::New { args, .. } | Expr::ArrayLit { elements: args, .. } => {
                for a in args {
                    Self::scan_expr_captures_and_mutations(a, in_lambda, lambda_used, all_mutated);
                }
            }
            Expr::Index { array, index, .. } => {
                Self::scan_expr_captures_and_mutations(array, in_lambda, lambda_used, all_mutated);
                Self::scan_expr_captures_and_mutations(index, in_lambda, lambda_used, all_mutated);
            }
            Expr::Lambda {
                body_expr,
                body_block,
                ..
            } => {
                if let Some(e) = body_expr {
                    Self::scan_expr_captures_and_mutations(e, true, lambda_used, all_mutated);
                }
                if let Some(b) = body_block {
                    Self::scan_block_captures_and_mutations(b, true, lambda_used, all_mutated);
                }
            }
            _ => {}
        }
    }

    fn infer_concrete_return_type(
        lowered: &SirFunction,
        value_types: &HashMap<ValueId, Type>,
        error_fallback_vals: &HashSet<ValueId>,
        has_return_val: bool,
    ) -> Type {
        if !has_return_val {
            return Type::Void;
        }
        let mut inferred: Option<Type> = None;
        for blk in &lowered.blocks {
            if let Terminator::Return(Some(val), _) = &blk.terminator {
                if error_fallback_vals.contains(val) {
                    continue;
                }
                if let Some(v_ty) = value_types.get(val) {
                    if matches!(*v_ty, Type::Unknown | Type::Any) {
                        continue;
                    }
                    match &inferred {
                        None => inferred = Some(v_ty.clone()),
                        Some(prev) if prev == v_ty => {}
                        _ => return Type::Unknown,
                    }
                }
            }
        }
        inferred.unwrap_or(Type::Unknown)
    }

    fn emit_closure_for_lambda(
        &mut self,
        params: &[Param],
        body_expr: Option<&Expr>,
        body_block: Option<&Block>,
        prefix: &str,
        promote_float_return: bool,
        span: Span,
    ) -> (ValueId, String, Vec<Type>, Type, Option<ValueId>) {
        let synthetic_name = format!("{prefix}_{}", self.next_val);
        let env_cls_name = format!("__ClosureEnv_{}", self.next_val);
        self.next_val += 1;

        let mut child_lowerer = self.spawn_child_lowerer();
        let fn_params: Vec<Param> = params
            .iter()
            .map(|p| Param {
                name: p.name.clone(),
                ty: p.ty.clone(),
                span: p.span,
            })
            .collect();
        let param_tys: Vec<Type> = fn_params
            .iter()
            .map(|p| {
                let raw = Type::from_ast(&p.ty);
                self.resolve_sir_type(&raw)
            })
            .collect();

        let body_blk = if let Some(b) = body_block {
            b.clone()
        } else if let Some(e) = body_expr {
            Block {
                statements: vec![Stmt::Return {
                    value: Some(e.clone()),
                    span,
                }],
                span,
            }
        } else {
            Block {
                statements: Vec::new(),
                span,
            }
        };
        let has_return_val = body_expr.is_some() || Self::block_has_value_return(&body_blk);
        let func_decl = FunctionDecl {
            visibility: Visibility::Private,
            is_async: false,
            name: synthetic_name.clone(),
            generic_params: Vec::new(),
            params: fn_params,
            return_type: if has_return_val {
                Some(TypeRef::simple("any", span))
            } else {
                None
            },
            body: body_blk,
            doc: None,
            span,
        };

        let mut lowered_func = child_lowerer.lower_function(&func_decl);
        let child_val_types = child_lowerer.value_types.clone();
        let child_fallbacks = std::mem::take(&mut child_lowerer.error_fallback_vals);
        let inferred_ret = Self::infer_concrete_return_type(
            &lowered_func,
            &child_val_types,
            &child_fallbacks,
            has_return_val,
        );
        if promote_float_return && !matches!(inferred_ret, Type::Unknown | Type::Any) {
            lowered_func.return_type = inferred_ret.clone();
            if !child_fallbacks.is_empty() {
                for blk in &mut lowered_func.blocks {
                    for inst in &mut blk.instructions {
                        if child_fallbacks.contains(&inst.result) {
                            inst.ty = inferred_ret.clone();
                            inst.op = match &inferred_ret {
                                Type::Int => Op::ConstInt(0),
                                Type::Float => Op::ConstFloat(0.0),
                                Type::Bool => Op::ConstBool(false),
                                Type::String
                                | Type::Class(_)
                                | Type::Interface(_)
                                | Type::Array(_)
                                | Type::GenericInstance(_, _)
                                | Type::GenericParam(_)
                                | Type::Function { .. } => Op::ConstNull,
                                _ => Op::ConstNull,
                            };
                        }
                    }
                    if inferred_ret == Type::Void {
                        if let Terminator::Return(Some(rv), rspan) = &blk.terminator {
                            if child_fallbacks.contains(rv) {
                                blk.terminator = Terminator::Return(None, *rspan);
                            }
                        }
                    }
                }
            }
        }
        let captured = std::mem::take(&mut child_lowerer.captured_order);
        let mut prelude = std::mem::take(&mut child_lowerer.entry_prelude);
        let env_param = child_lowerer.hidden_env_param;
        self.merge_child_lowerer(child_lowerer);

        if !captured.is_empty() {
            if let Some(ep) = env_param {
                lowered_func.params.insert(
                    0,
                    SirParam {
                        id: ep,
                        name: "__env".to_string(),
                        ty: Type::Class(env_cls_name.clone()),
                    },
                );
                if let Some(first_bb) = lowered_func.blocks.first_mut() {
                    prelude.append(&mut first_bb.instructions);
                    first_bb.instructions = prelude;
                }
            }
            self.synthetic_class_sizes
                .insert(env_cls_name.clone(), (captured.len() * 8).max(64));
        }

        if !promote_float_return {
            let mut param_adapt = Vec::new();
            for p in &mut lowered_func.params {
                if p.name != "__env" && p.ty == Type::Float {
                    let typed_id = p.id;
                    let raw_id = self.alloc_val();
                    p.id = raw_id;
                    p.ty = Type::Int;
                    param_adapt.push(Instruction {
                        result: typed_id,
                        ty: Type::Float,
                        op: Op::Call {
                            func_name: "syntra_bits_to_f64".to_string(),
                            args: vec![raw_id],
                        },
                        span,
                    });
                } else if p.name != "__env" && p.ty == Type::Bool {
                    let typed_id = p.id;
                    let raw_id = self.alloc_val();
                    p.id = raw_id;
                    p.ty = Type::Int;
                    let zero_id = self.alloc_val();
                    param_adapt.push(Instruction {
                        result: zero_id,
                        ty: Type::Int,
                        op: Op::ConstInt(0),
                        span,
                    });
                    param_adapt.push(Instruction {
                        result: typed_id,
                        ty: Type::Bool,
                        op: Op::Binary {
                            op: BinaryOp::NotEqual,
                            left: raw_id,
                            right: zero_id,
                        },
                        span,
                    });
                }
            }
            if !param_adapt.is_empty() {
                if let Some(first_bb) = lowered_func.blocks.first_mut() {
                    param_adapt.append(&mut first_bb.instructions);
                    first_bb.instructions = param_adapt;
                }
            }

            // Box float/bool/void returns to int64_t so `syntra_invoke_fn*` always matches ABI.
            lowered_func.return_type = Type::Unknown;
            for blk in &mut lowered_func.blocks {
                match &mut blk.terminator {
                    Terminator::Return(Some(ret_v), rspan) => {
                        let r_ty = child_val_types.get(ret_v).cloned().unwrap_or(Type::Int);
                        if r_ty == Type::Float {
                            let boxed = self.alloc_val();
                            blk.instructions.push(Instruction {
                                result: boxed,
                                ty: Type::Int,
                                op: Op::Call {
                                    func_name: "syntra_f64_to_bits".to_string(),
                                    args: vec![*ret_v],
                                },
                                span: *rspan,
                            });
                            *ret_v = boxed;
                        } else if r_ty == Type::Bool {
                            let widened = self.alloc_val();
                            blk.instructions.push(Instruction {
                                result: widened,
                                ty: Type::Int,
                                op: Op::Call {
                                    func_name: "syntra_bool_to_i64".to_string(),
                                    args: vec![*ret_v],
                                },
                                span: *rspan,
                            });
                            *ret_v = widened;
                        }
                    }
                    Terminator::Return(None, rspan) => {
                        let zero = self.alloc_val();
                        blk.instructions.push(Instruction {
                            result: zero,
                            ty: Type::Int,
                            op: Op::ConstInt(0),
                            span: *rspan,
                        });
                        blk.terminator = Terminator::Return(Some(zero), *rspan);
                    }
                    _ => {}
                }
            }
        }

        let func_ret_sig = lowered_func.return_type.clone();
        self.extra_functions.push(lowered_func);
        self.function_return_types
            .insert(synthetic_name.clone(), func_ret_sig);

        let env_obj = if captured.is_empty() {
            None
        } else {
            let obj = self.alloc_val();
            let env_ty = Type::Class(env_cls_name.clone());
            self.current_instructions.push(Instruction {
                result: obj,
                ty: env_ty.clone(),
                op: Op::NewObject {
                    class_name: env_cls_name,
                    domain: MemoryDomain::TracingManaged,
                    args: Vec::new(),
                },
                span,
            });
            self.value_types.insert(obj, env_ty);

            for (idx, (cap_name, cap_ty)) in captured.iter().enumerate() {
                let cap_val = if cap_name == "this" {
                    if let Some(&t) = self.variables.get("this") {
                        t
                    } else if let Some((t, _)) = self.capture_parent_var("this", span) {
                        t
                    } else {
                        let z = self.alloc_val();
                        let default_op = match cap_ty {
                            Type::Float => Op::ConstFloat(0.0),
                            Type::Bool => Op::ConstBool(false),
                            Type::String => Op::ConstString(String::new()),
                            Type::Int => Op::ConstInt(0),
                            _ => Op::ConstNull,
                        };
                        self.current_instructions.push(Instruction {
                            result: z,
                            ty: cap_ty.clone(),
                            op: default_op,
                            span,
                        });
                        self.value_types.insert(z, cap_ty.clone());
                        z
                    }
                } else if let Some(slot) = self
                    .variables
                    .get(cap_name)
                    .copied()
                    .or_else(|| self.capture_parent_var(cap_name, span).map(|(s, _)| s))
                {
                    let loaded = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: loaded,
                        ty: cap_ty.clone(),
                        op: Op::Load { ptr: slot },
                        span,
                    });
                    self.value_types.insert(loaded, cap_ty.clone());
                    loaded
                } else {
                    let z = self.alloc_val();
                    let default_op = match cap_ty {
                        Type::Float => Op::ConstFloat(0.0),
                        Type::Bool => Op::ConstBool(false),
                        Type::String => Op::ConstString(String::new()),
                        Type::Int => Op::ConstInt(0),
                        _ => Op::ConstNull,
                    };
                    self.current_instructions.push(Instruction {
                        result: z,
                        ty: cap_ty.clone(),
                        op: default_op,
                        span,
                    });
                    self.value_types.insert(z, cap_ty.clone());
                    z
                };

                let set_res = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: set_res,
                    ty: Type::Void,
                    op: Op::SetField {
                        object: obj,
                        field_name: cap_name.clone(),
                        offset: idx * 8,
                        val: cap_val,
                    },
                    span,
                });
                self.value_types.insert(set_res, Type::Void);
            }
            Some(obj)
        };

        let fn_ptr = self.alloc_val();
        self.current_instructions.push(Instruction {
            result: fn_ptr,
            ty: Type::Int,
            op: Op::FuncAddr {
                func_name: synthetic_name.clone(),
            },
            span,
        });
        self.value_types.insert(fn_ptr, Type::Int);

        let env_arg = env_obj.unwrap_or_else(|| {
            let z = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: z,
                ty: Type::Int,
                op: Op::ConstInt(0),
                span,
            });
            self.value_types.insert(z, Type::Int);
            z
        });

        let closure_val = self.alloc_val();
        let closure_fn_ty = Type::Function {
            params: param_tys.clone(),
            return_type: Box::new(inferred_ret.clone()),
        };
        self.current_instructions.push(Instruction {
            result: closure_val,
            ty: closure_fn_ty.clone(),
            op: Op::Call {
                func_name: "syntra_closure_new".to_string(),
                args: vec![fn_ptr, env_arg],
            },
            span,
        });
        self.value_types.insert(closure_val, closure_fn_ty);

        (
            closure_val,
            synthetic_name,
            param_tys,
            inferred_ret,
            env_obj,
        )
    }

    fn emit_task_join(
        &mut self,
        task_expr: Option<&Expr>,
        task_val: ValueId,
        span: Span,
    ) -> ValueId {
        let mut inner_ty = match self.value_types.get(&task_val) {
            Some(Type::GenericInstance(name, args)) if name == "Task" && !args.is_empty() => {
                args[0].clone()
            }
            _ => Type::Unknown,
        };
        if inner_ty == Type::Unknown {
            if let Some(Expr::Variable(var_name, _)) = task_expr {
                if let Some(t) = self.task_value_inner_types.get(var_name) {
                    inner_ty = t.clone();
                } else if let Some(t) = self.parent_task_inner_types.get(var_name) {
                    inner_ty = t.clone();
                }
            }
        }
        if inner_ty == Type::Unknown {
            inner_ty = Type::Int;
        }

        let join_ty = if inner_ty == Type::Float || inner_ty == Type::Void {
            Type::Int
        } else {
            inner_ty.clone()
        };
        let raw_res = self.alloc_val();
        self.current_instructions.push(Instruction {
            result: raw_res,
            ty: join_ty.clone(),
            op: Op::Call {
                func_name: "syntra_task_join".to_string(),
                args: vec![task_val],
            },
            span,
        });
        self.value_types.insert(raw_res, join_ty);
        self.propagate_native_error(span);

        if inner_ty == Type::Float {
            let f_val = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: f_val,
                ty: Type::Float,
                op: Op::Call {
                    func_name: "syntra_bits_to_f64".to_string(),
                    args: vec![raw_res],
                },
                span,
            });
            self.value_types.insert(f_val, Type::Float);
            f_val
        } else {
            raw_res
        }
    }

    fn type_to_typeref(ty: &Type, span: Span) -> TypeRef {
        match ty {
            Type::Int => TypeRef::simple("int", span),
            Type::Float => TypeRef::simple("float", span),
            Type::Bool => TypeRef::simple("bool", span),
            Type::String => TypeRef::simple("string", span),
            Type::Void => TypeRef::simple("void", span),
            Type::Class(name) | Type::Interface(name) | Type::GenericParam(name) => {
                TypeRef::simple(name.clone(), span)
            }
            Type::Array(inner) => {
                let mut r = Self::type_to_typeref(inner, span);
                r.is_array = true;
                r.array_dims = r.array_dims.saturating_add(1);
                r
            }
            Type::GenericInstance(name, args) => TypeRef {
                name: name.clone(),
                generic_args: args
                    .iter()
                    .map(|a| Self::type_to_typeref(a, span))
                    .collect(),
                is_array: false,
                array_dims: 0,
                fn_params: None,
                fn_return: None,
                span,
            },
            Type::Function {
                params,
                return_type,
            } => TypeRef {
                name: "__fn".to_string(),
                generic_args: Vec::new(),
                is_array: false,
                array_dims: 0,
                fn_params: Some(
                    params
                        .iter()
                        .map(|p| Self::type_to_typeref(p, span))
                        .collect(),
                ),
                fn_return: Some(Box::new(Self::type_to_typeref(return_type, span))),
                span,
            },
            _ => TypeRef::simple("any", span),
        }
    }

    fn ensure_callback_trampoline(&mut self, func_name: &str, span: Span) -> String {
        if let Some(existing) = self.callback_trampolines.get(func_name) {
            return existing.clone();
        }
        let Some((param_tys, ret_ty)) = self.function_signatures.get(func_name).cloned() else {
            return func_name.to_string();
        };
        let needs_wrap = param_tys
            .iter()
            .any(|t| matches!(t, Type::Float | Type::Bool))
            || matches!(ret_ty, Type::Float | Type::Bool | Type::Void);
        if !needs_wrap {
            return func_name.to_string();
        }

        let wrap_name = format!("__cb_wrap_{func_name}");
        self.callback_trampolines
            .insert(func_name.to_string(), wrap_name.clone());

        let entry_bb = self.alloc_block();
        let mut sir_params = Vec::with_capacity(param_tys.len());
        let mut insts = Vec::new();
        let mut call_args = Vec::with_capacity(param_tys.len());

        for (i, pty) in param_tys.iter().enumerate() {
            let raw_id = self.alloc_val();
            let param_sir_ty = if matches!(pty, Type::Float | Type::Bool) {
                Type::Int
            } else {
                pty.clone()
            };
            sir_params.push(SirParam {
                id: raw_id,
                name: format!("__a{i}"),
                ty: param_sir_ty,
            });
            match pty {
                Type::Float => {
                    let f_id = self.alloc_val();
                    insts.push(Instruction {
                        result: f_id,
                        ty: Type::Float,
                        op: Op::Call {
                            func_name: "syntra_bits_to_f64".to_string(),
                            args: vec![raw_id],
                        },
                        span,
                    });
                    call_args.push(f_id);
                }
                Type::Bool => {
                    let zero = self.alloc_val();
                    insts.push(Instruction {
                        result: zero,
                        ty: Type::Int,
                        op: Op::ConstInt(0),
                        span,
                    });
                    let b_id = self.alloc_val();
                    insts.push(Instruction {
                        result: b_id,
                        ty: Type::Bool,
                        op: Op::Binary {
                            op: BinaryOp::NotEqual,
                            left: raw_id,
                            right: zero,
                        },
                        span,
                    });
                    call_args.push(b_id);
                }
                _ => call_args.push(raw_id),
            }
        }

        let call_res = self.alloc_val();
        insts.push(Instruction {
            result: call_res,
            ty: ret_ty.clone(),
            op: Op::Call {
                func_name: func_name.to_string(),
                args: call_args,
            },
            span,
        });

        let final_ret = match ret_ty {
            Type::Float => {
                let bits = self.alloc_val();
                insts.push(Instruction {
                    result: bits,
                    ty: Type::Int,
                    op: Op::Call {
                        func_name: "syntra_f64_to_bits".to_string(),
                        args: vec![call_res],
                    },
                    span,
                });
                bits
            }
            Type::Bool => {
                let wide = self.alloc_val();
                insts.push(Instruction {
                    result: wide,
                    ty: Type::Int,
                    op: Op::Call {
                        func_name: "syntra_bool_to_i64".to_string(),
                        args: vec![call_res],
                    },
                    span,
                });
                wide
            }
            Type::Void => {
                let zero = self.alloc_val();
                insts.push(Instruction {
                    result: zero,
                    ty: Type::Int,
                    op: Op::ConstInt(0),
                    span,
                });
                zero
            }
            _ => call_res,
        };

        let wrapper_ret_ty = if matches!(ret_ty, Type::Float | Type::Bool | Type::Void) {
            Type::Int
        } else {
            ret_ty
        };

        self.extra_functions.push(SirFunction {
            name: wrap_name.clone(),
            params: sir_params,
            return_type: wrapper_ret_ty.clone(),
            blocks: vec![BasicBlock {
                id: entry_bb,
                params: Vec::new(),
                instructions: insts,
                terminator: Terminator::Return(Some(final_ret), span),
            }],
            entry_block: entry_bb,
        });
        self.function_return_types
            .insert(wrap_name.clone(), wrapper_ret_ty);
        wrap_name
    }

    fn emit_invoke_callable(
        &mut self,
        fn_ptr: ValueId,
        args: &[ValueId],
        ret_ty: Type,
        span: Span,
    ) -> ValueId {
        if args.len() > 16 {
            self.lowering_error(
                format!(
                    "Indirect callable invocation supports at most 16 arguments, got {}",
                    args.len()
                ),
                span,
            );
        }
        let mut marshaled_args = Vec::with_capacity(args.len());
        for &arg in args {
            let arg_ty = self.value_types.get(&arg).cloned().unwrap_or(Type::Int);
            let marshaled = match arg_ty {
                Type::Float => {
                    let bits = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: bits,
                        ty: Type::Int,
                        op: Op::Call {
                            func_name: "syntra_f64_to_bits".to_string(),
                            args: vec![arg],
                        },
                        span,
                    });
                    self.value_types.insert(bits, Type::Int);
                    bits
                }
                Type::Bool => {
                    let wide = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: wide,
                        ty: Type::Int,
                        op: Op::Call {
                            func_name: "syntra_bool_to_i64".to_string(),
                            args: vec![arg],
                        },
                        span,
                    });
                    self.value_types.insert(wide, Type::Int);
                    wide
                }
                _ => arg,
            };
            marshaled_args.push(marshaled);
        }

        let call_ret_ty = if matches!(
            ret_ty,
            Type::Float | Type::Bool | Type::Void | Type::Unknown | Type::Any
        ) {
            Type::Int
        } else {
            ret_ty.clone()
        };

        self.clear_native_error(span);
        let raw_res = self.alloc_val();
        if marshaled_args.len() <= 6 {
            let mut invoke_args = Vec::with_capacity(1 + marshaled_args.len());
            invoke_args.push(fn_ptr);
            invoke_args.extend(marshaled_args);
            let helper = match args.len() {
                0 => "syntra_invoke_fn0",
                1 => "syntra_invoke_fn1",
                2 => "syntra_invoke_fn2",
                3 => "syntra_invoke_fn3",
                4 => "syntra_invoke_fn4",
                5 => "syntra_invoke_fn5",
                _ => "syntra_invoke_fn6",
            };
            self.current_instructions.push(Instruction {
                result: raw_res,
                ty: call_ret_ty.clone(),
                op: Op::Call {
                    func_name: helper.to_string(),
                    args: invoke_args,
                },
                span,
            });
        } else {
            let len_v = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: len_v,
                ty: Type::Int,
                op: Op::ConstInt(marshaled_args.len() as i64),
                span,
            });
            self.value_types.insert(len_v, Type::Int);
            let arr_v = self.alloc_val();
            let arr_ty = Type::Array(Box::new(Type::Int));
            self.current_instructions.push(Instruction {
                result: arr_v,
                ty: arr_ty.clone(),
                op: Op::AllocArray {
                    elem_ty: Type::Int,
                    len: len_v,
                },
                span,
            });
            self.value_types.insert(arr_v, arr_ty);
            for (idx, mval) in marshaled_args.into_iter().enumerate() {
                let idx_v = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: idx_v,
                    ty: Type::Int,
                    op: Op::ConstInt(idx as i64),
                    span,
                });
                self.value_types.insert(idx_v, Type::Int);
                let set_v = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: set_v,
                    ty: Type::Void,
                    op: Op::SetIndex {
                        array: arr_v,
                        index: idx_v,
                        val: mval,
                    },
                    span,
                });
                self.value_types.insert(set_v, Type::Void);
            }
            self.current_instructions.push(Instruction {
                result: raw_res,
                ty: call_ret_ty.clone(),
                op: Op::Call {
                    func_name: "syntra_invoke_fn_var".to_string(),
                    args: vec![fn_ptr, arr_v],
                },
                span,
            });
        }
        self.value_types.insert(raw_res, call_ret_ty);
        self.propagate_native_error(span);

        if ret_ty == Type::Float {
            let f_val = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: f_val,
                ty: Type::Float,
                op: Op::Call {
                    func_name: "syntra_bits_to_f64".to_string(),
                    args: vec![raw_res],
                },
                span,
            });
            self.value_types.insert(f_val, Type::Float);
            f_val
        } else if ret_ty == Type::Bool {
            let zero = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: zero,
                ty: Type::Int,
                op: Op::ConstInt(0),
                span,
            });
            self.value_types.insert(zero, Type::Int);
            let b_val = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: b_val,
                ty: Type::Bool,
                op: Op::Binary {
                    op: BinaryOp::NotEqual,
                    left: raw_res,
                    right: zero,
                },
                span,
            });
            self.value_types.insert(b_val, Type::Bool);
            b_val
        } else {
            raw_res
        }
    }

    fn marshal_trampoline_return(
        &mut self,
        val: ValueId,
        val_ty: &Type,
        span: Span,
    ) -> (ValueId, Type) {
        match val_ty {
            Type::Float => {
                let bits = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: bits,
                    ty: Type::Int,
                    op: Op::Call {
                        func_name: "syntra_f64_to_bits".to_string(),
                        args: vec![val],
                    },
                    span,
                });
                self.value_types.insert(bits, Type::Int);
                (bits, Type::Int)
            }
            Type::Bool => {
                let wide = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: wide,
                    ty: Type::Int,
                    op: Op::Call {
                        func_name: "syntra_bool_to_i64".to_string(),
                        args: vec![val],
                    },
                    span,
                });
                self.value_types.insert(wide, Type::Int);
                (wide, Type::Int)
            }
            Type::Void => {
                let z = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: z,
                    ty: Type::Int,
                    op: Op::ConstInt(0),
                    span,
                });
                self.value_types.insert(z, Type::Int);
                (z, Type::Int)
            }
            other => (val, other.clone()),
        }
    }

    fn emit_spawn_trampoline(
        &mut self,
        worker_name: &str,
        env_obj: Option<ValueId>,
        user_arg: Option<(ValueId, Type)>,
        ret_ty: Type,
        span: Span,
    ) -> ValueId {
        let id = self.next_val;
        self.next_val += 1;
        let tramp_name = format!("__spawn_trampoline_{id}");
        let frame_cls = format!("__SpawnFrame_{id}");

        let env_ty = env_obj.map(|id| self.value_types.get(&id).cloned().unwrap_or(Type::Int));
        let has_frame = env_obj.is_some() || user_arg.is_some();

        // Build packed frame on caller when either env or user_arg exists.
        let frame_val = if !has_frame {
            let z = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: z,
                ty: Type::Int,
                op: Op::ConstInt(0),
                span,
            });
            self.value_types.insert(z, Type::Int);
            z
        } else {
            let mut slots = Vec::new();
            if let (Some(e_val), Some(ref e_ty)) = (env_obj, &env_ty) {
                slots.push(("__env".to_string(), e_val, e_ty.clone()));
            }
            if let Some((u_val, ref u_ty)) = user_arg {
                slots.push(("__arg".to_string(), u_val, u_ty.clone()));
            }
            self.synthetic_class_sizes
                .insert(frame_cls.clone(), (slots.len() * 8).max(64));

            let frame_obj = self.alloc_val();
            let frame_ty = Type::Class(frame_cls.clone());
            self.current_instructions.push(Instruction {
                result: frame_obj,
                ty: frame_ty.clone(),
                op: Op::NewObject {
                    class_name: frame_cls.clone(),
                    domain: MemoryDomain::TracingManaged,
                    args: Vec::new(),
                },
                span,
            });
            self.value_types.insert(frame_obj, frame_ty);

            for (idx, (field_name, field_val, _)) in slots.into_iter().enumerate() {
                let set_res = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: set_res,
                    ty: Type::Void,
                    op: Op::SetField {
                        object: frame_obj,
                        field_name,
                        offset: idx * 8,
                        val: field_val,
                    },
                    span,
                });
                self.value_types.insert(set_res, Type::Void);
            }
            frame_obj
        };

        // Emit trampoline in an isolated child lowerer so caller blocks stay intact.
        let mut tramp = self.spawn_child_lowerer();
        tramp.current_return_type = Type::Int;
        let entry_id = tramp.alloc_block();
        tramp.current_block_id = entry_id;

        let frame_param_id = tramp.alloc_val();
        let frame_param_ty = if has_frame {
            Type::Class(frame_cls)
        } else {
            Type::Int
        };
        tramp
            .value_types
            .insert(frame_param_id, frame_param_ty.clone());

        let mut call_args = Vec::new();
        let mut slot_idx = 0usize;
        if let Some(e_ty) = env_ty {
            let e_val = tramp.alloc_val();
            tramp.current_instructions.push(Instruction {
                result: e_val,
                ty: e_ty.clone(),
                op: Op::GetField {
                    object: frame_param_id,
                    field_name: "__env".to_string(),
                    offset: slot_idx * 8,
                },
                span,
            });
            tramp.value_types.insert(e_val, e_ty);
            call_args.push(e_val);
            slot_idx += 1;
        }
        if let Some((_, u_ty)) = user_arg {
            let u_val = tramp.alloc_val();
            tramp.current_instructions.push(Instruction {
                result: u_val,
                ty: u_ty.clone(),
                op: Op::GetField {
                    object: frame_param_id,
                    field_name: "__arg".to_string(),
                    offset: slot_idx * 8,
                },
                span,
            });
            tramp.value_types.insert(u_val, u_ty);
            call_args.push(u_val);
        }

        if has_frame {
            let free_res = tramp.alloc_val();
            tramp.current_instructions.push(Instruction {
                result: free_res,
                ty: Type::Void,
                op: Op::Call {
                    func_name: "syntra_free".to_string(),
                    args: vec![frame_param_id],
                },
                span,
            });
            tramp.value_types.insert(free_res, Type::Void);
        }

        let worker_res = tramp.alloc_val();
        tramp.current_instructions.push(Instruction {
            result: worker_res,
            ty: ret_ty.clone(),
            op: Op::Call {
                func_name: worker_name.to_string(),
                args: call_args,
            },
            span,
        });
        tramp.value_types.insert(worker_res, ret_ty.clone());

        let (tramp_ret_val, tramp_ret_ty) =
            tramp.marshal_trampoline_return(worker_res, &ret_ty, span);
        let tramp_insts = std::mem::take(&mut tramp.current_instructions);
        tramp.blocks.push(BasicBlock {
            id: entry_id,
            params: Vec::new(),
            instructions: tramp_insts,
            terminator: Terminator::Return(Some(tramp_ret_val), span),
        });
        let tramp_fn = SirFunction {
            name: tramp_name.clone(),
            params: vec![SirParam {
                id: frame_param_id,
                name: "__frame".to_string(),
                ty: frame_param_ty,
            }],
            return_type: tramp_ret_ty,
            blocks: std::mem::take(&mut tramp.blocks),
            entry_block: entry_id,
        };
        tramp.extra_functions.push(tramp_fn);
        self.merge_child_lowerer(tramp);

        let tramp_addr = self.alloc_val();
        self.current_instructions.push(Instruction {
            result: tramp_addr,
            ty: Type::Int,
            op: Op::FuncAddr {
                func_name: tramp_name,
            },
            span,
        });
        self.value_types.insert(tramp_addr, Type::Int);

        let task_val = self.alloc_val();
        let task_ty = Type::GenericInstance("Task".to_string(), vec![ret_ty]);
        self.current_instructions.push(Instruction {
            result: task_val,
            ty: task_ty.clone(),
            op: Op::Call {
                func_name: "syntra_task_spawn".to_string(),
                args: vec![tramp_addr, frame_val],
            },
            span,
        });
        self.value_types.insert(task_val, task_ty);
        task_val
    }

    fn lower_task_spawn_call(&mut self, args: &[Expr], span: Span) -> ValueId {
        let user_arg = args.get(1).map(|arg_expr| {
            let v = self.lower_expression(arg_expr);
            let ty = self.value_types.get(&v).cloned().unwrap_or(Type::Int);
            (v, ty)
        });

        match &args[0] {
            Expr::Lambda {
                params,
                body_expr,
                body_block,
                span: lspan,
            } => {
                let mut patched_params = params.clone();
                if let Some((_, ref arg_ty)) = user_arg {
                    if !patched_params.is_empty()
                        && matches!(
                            Type::from_ast(&patched_params[0].ty),
                            Type::Unknown | Type::Any
                        )
                        && !matches!(arg_ty, Type::Unknown | Type::Any)
                    {
                        patched_params[0].ty =
                            Self::type_to_typeref(arg_ty, patched_params[0].span);
                    }
                }
                let (_closure_val, worker_name, _param_tys, ret_ty, env_obj) = self
                    .emit_closure_for_lambda(
                        &patched_params,
                        body_expr.as_deref(),
                        body_block.as_ref(),
                        "__spawn_worker",
                        true,
                        *lspan,
                    );
                self.emit_spawn_trampoline(&worker_name, env_obj, user_arg, ret_ty, span)
            }
            Expr::Variable(fn_name, _)
                if !self.variables.contains_key(fn_name)
                    && !self.parent_variable_types.contains_key(fn_name)
                    && self.function_return_types.contains_key(fn_name) =>
            {
                let ret_ty = self
                    .function_return_types
                    .get(fn_name)
                    .cloned()
                    .unwrap_or(Type::Int);
                self.emit_spawn_trampoline(fn_name, None, user_arg, ret_ty, span)
            }
            fn_expr => {
                let closure_val = self.lower_expression(fn_expr);
                let ret_ty = match self.value_types.get(&closure_val).cloned() {
                    Some(Type::Function { return_type, .. }) => *return_type,
                    _ => Type::Unknown,
                };
                let has_arg = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: has_arg,
                    ty: Type::Int,
                    op: Op::ConstInt(if user_arg.is_some() { 1 } else { 0 }),
                    span,
                });
                self.value_types.insert(has_arg, Type::Int);

                let arg_i64 = match user_arg {
                    Some((v, Type::Float)) => {
                        let bits = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: bits,
                            ty: Type::Int,
                            op: Op::Call {
                                func_name: "syntra_f64_to_bits".to_string(),
                                args: vec![v],
                            },
                            span,
                        });
                        self.value_types.insert(bits, Type::Int);
                        bits
                    }
                    Some((v, Type::Bool)) => {
                        let wide = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: wide,
                            ty: Type::Int,
                            op: Op::Call {
                                func_name: "syntra_bool_to_i64".to_string(),
                                args: vec![v],
                            },
                            span,
                        });
                        self.value_types.insert(wide, Type::Int);
                        wide
                    }
                    Some((v, _)) => v,
                    None => {
                        let z = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: z,
                            ty: Type::Int,
                            op: Op::ConstInt(0),
                            span,
                        });
                        self.value_types.insert(z, Type::Int);
                        z
                    }
                };

                let task_val = self.alloc_val();
                let task_ty = Type::GenericInstance("Task".to_string(), vec![ret_ty]);
                self.current_instructions.push(Instruction {
                    result: task_val,
                    ty: task_ty.clone(),
                    op: Op::Call {
                        func_name: "syntra_task_spawn_closure".to_string(),
                        args: vec![closure_val, has_arg, arg_i64],
                    },
                    span,
                });
                self.value_types.insert(task_val, task_ty);
                task_val
            }
        }
    }

    fn native_error_fallback(&mut self, span: Span) -> Option<ValueId> {
        let ty = self.current_return_type.clone();
        let op = match ty {
            Type::Void => return None,
            Type::Int => Op::ConstInt(0),
            Type::Float => Op::ConstFloat(0.0),
            Type::Bool => Op::ConstBool(false),
            Type::String
            | Type::Class(_)
            | Type::Interface(_)
            | Type::Array(_)
            | Type::GenericInstance(_, _)
            | Type::GenericParam(_)
            | Type::Function { .. } => Op::ConstNull,
            Type::Unknown | Type::Any => Op::ConstNull,
        };
        let value = self.alloc_val();
        self.current_instructions.push(Instruction {
            result: value,
            ty: ty.clone(),
            op,
            span,
        });
        self.value_types.insert(value, ty);
        self.error_fallback_vals.insert(value);
        Some(value)
    }

    fn clear_native_error(&mut self, span: Span) {
        let result = self.alloc_val();
        self.current_instructions.push(Instruction {
            result,
            ty: Type::Void,
            op: Op::Call {
                func_name: "syntra_clear_error".to_string(),
                args: Vec::new(),
            },
            span,
        });
        self.value_types.insert(result, Type::Void);
    }

    fn propagate_native_error(&mut self, span: Span) {
        let has_error = self.alloc_val();
        self.current_instructions.push(Instruction {
            result: has_error,
            ty: Type::Int,
            op: Op::Call {
                func_name: "syntra_has_error".to_string(),
                args: Vec::new(),
            },
            span,
        });
        self.value_types.insert(has_error, Type::Int);

        let zero = self.alloc_val();
        self.current_instructions.push(Instruction {
            result: zero,
            ty: Type::Int,
            op: Op::ConstInt(0),
            span,
        });
        self.value_types.insert(zero, Type::Int);

        let failed = self.alloc_val();
        self.current_instructions.push(Instruction {
            result: failed,
            ty: Type::Bool,
            op: Op::Binary {
                op: BinaryOp::NotEqual,
                left: has_error,
                right: zero,
            },
            span,
        });
        self.value_types.insert(failed, Type::Bool);

        let success_block = self.alloc_block();
        let handled_error_block = self.try_stack.last_mut().map(|ctx| {
            ctx.used = true;
            ctx.catch_block
        });
        let error_block = handled_error_block.unwrap_or_else(|| self.alloc_block());
        let instructions = std::mem::take(&mut self.current_instructions);
        self.blocks.push(BasicBlock {
            id: self.current_block_id,
            params: Vec::new(),
            instructions,
            terminator: Terminator::CondBranch {
                cond: failed,
                then_block: error_block,
                then_args: Vec::new(),
                else_block: success_block,
                else_args: Vec::new(),
                span,
            },
        });

        if handled_error_block.is_none() {
            self.current_block_id = error_block;
            if !self.unwind_on_error {
                let message = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: message,
                    ty: Type::String,
                    op: Op::Call {
                        func_name: "syntra_get_error".to_string(),
                        args: Vec::new(),
                    },
                    span,
                });
                self.value_types.insert(message, Type::String);

                let printed = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: printed,
                    ty: Type::Void,
                    op: Op::Call {
                        func_name: "syntra_println_str".to_string(),
                        args: vec![message],
                    },
                    span,
                });
                self.value_types.insert(printed, Type::Void);

                let exit_code = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: exit_code,
                    ty: Type::Int,
                    op: Op::ConstInt(1),
                    span,
                });
                self.value_types.insert(exit_code, Type::Int);

                let exited = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: exited,
                    ty: Type::Void,
                    op: Op::Call {
                        func_name: "syntra_system_exit".to_string(),
                        args: vec![exit_code],
                    },
                    span,
                });
                self.value_types.insert(exited, Type::Void);
            }
            let instructions = std::mem::take(&mut self.current_instructions);
            let fallback = self.native_error_fallback(span);
            let mut instructions = instructions;
            instructions.append(&mut self.current_instructions);
            self.blocks.push(BasicBlock {
                id: error_block,
                params: Vec::new(),
                instructions,
                terminator: Terminator::Return(fallback, span),
            });
        }

        self.current_block_id = success_block;
    }

    fn coerce_value_to_string(&mut self, val: ValueId, ty: &Type, span: Span) -> ValueId {
        match ty {
            Type::String => val,
            Type::Int => {
                let res = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: res,
                    ty: Type::String,
                    op: Op::Call {
                        func_name: "syntra_int_to_str".to_string(),
                        args: vec![val],
                    },
                    span,
                });
                self.value_types.insert(res, Type::String);
                res
            }
            Type::Float => {
                let res = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: res,
                    ty: Type::String,
                    op: Op::Call {
                        func_name: "syntra_float_to_str".to_string(),
                        args: vec![val],
                    },
                    span,
                });
                self.value_types.insert(res, Type::String);
                res
            }
            Type::Bool => {
                let res = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: res,
                    ty: Type::String,
                    op: Op::Call {
                        func_name: "syntra_bool_to_str".to_string(),
                        args: vec![val],
                    },
                    span,
                });
                self.value_types.insert(res, Type::String);
                res
            }
            Type::Class(_) | Type::GenericInstance(_, _) | Type::Interface(_) => {
                let res = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: res,
                    ty: Type::String,
                    op: Op::Call {
                        func_name: "syntra_obj_to_str".to_string(),
                        args: vec![val],
                    },
                    span,
                });
                self.value_types.insert(res, Type::String);
                res
            }
            Type::Array(_) => {
                let res = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: res,
                    ty: Type::String,
                    op: Op::ConstString("[Array]".to_string()),
                    span,
                });
                self.value_types.insert(res, Type::String);
                res
            }
            Type::Function { .. } => {
                let res = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: res,
                    ty: Type::String,
                    op: Op::ConstString("[Function]".to_string()),
                    span,
                });
                self.value_types.insert(res, Type::String);
                res
            }
            _ => {
                let res = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: res,
                    ty: Type::String,
                    op: Op::Call {
                        func_name: "syntra_int_to_str".to_string(),
                        args: vec![val],
                    },
                    span,
                });
                self.value_types.insert(res, Type::String);
                res
            }
        }
    }

    fn emit_loop_jump(&mut self, is_break: bool, span: Span) {
        let cur_loop_depth = self.loop_stack.len();
        if let Some(fin_frame) = self.finally_stack.last_mut() {
            if fin_frame.loop_depth == cur_loop_depth && cur_loop_depth > 0 {
                if is_break {
                    fin_frame.used_for_break = true;
                } else {
                    fin_frame.used_for_continue = true;
                    if let Some(lt) = self.loop_stack.last_mut() {
                        lt.used_continue = true;
                    }
                }
                let finally_bb = fin_frame.finally_bb;
                let exit_kind_slot = fin_frame.exit_kind_slot;
                let kind_const = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: kind_const,
                    ty: Type::Int,
                    op: Op::ConstInt(if is_break { 3 } else { 4 }),
                    span,
                });
                self.value_types.insert(kind_const, Type::Int);
                let st_kind = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: st_kind,
                    ty: Type::Void,
                    op: Op::Store {
                        ptr: exit_kind_slot,
                        val: kind_const,
                    },
                    span,
                });
                self.value_types.insert(st_kind, Type::Void);
                let insts = std::mem::take(&mut self.current_instructions);
                self.blocks.push(BasicBlock {
                    id: self.current_block_id,
                    params: Vec::new(),
                    instructions: insts,
                    terminator: Terminator::Branch(finally_bb, Vec::new(), span),
                });
                return;
            }
        }
        if let Some(target) = self.loop_stack.last_mut() {
            let dest = if is_break {
                target.break_bb
            } else {
                target.used_continue = true;
                target.continue_bb
            };
            let insts = std::mem::take(&mut self.current_instructions);
            self.blocks.push(BasicBlock {
                id: self.current_block_id,
                params: Vec::new(),
                instructions: insts,
                terminator: Terminator::Branch(dest, Vec::new(), span),
            });
        }
    }

    fn emit_return_value(&mut self, val: Option<ValueId>, span: Span) {
        let effective_val = if val.is_none()
            && self.inline_return_stack.is_empty()
            && self.current_return_type != Type::Void
        {
            self.variables.get("this").copied()
        } else {
            val
        };

        let inline_depth = self.inline_return_stack.len();
        if let Some(fin_frame) = self.finally_stack.last_mut() {
            if fin_frame.inline_depth == inline_depth {
                fin_frame.used_for_return = true;
                let finally_bb = fin_frame.finally_bb;
                let exit_kind_slot = fin_frame.exit_kind_slot;
                let ret_val_slot = fin_frame.ret_val_slot;

                if let Some(v) = effective_val {
                    let v_ty = self.value_types.get(&v).cloned().unwrap_or(Type::Int);
                    if let Some(inline_target) = self.inline_return_stack.last_mut() {
                        match &inline_target.ret_ty {
                            Some(Type::Unknown) if v_ty != Type::Unknown => {
                                inline_target.ret_ty = Some(v_ty);
                            }
                            None => inline_target.ret_ty = Some(v_ty),
                            _ => {}
                        }
                    }
                    if let Some(slot) = ret_val_slot {
                        let st_ret = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: st_ret,
                            ty: Type::Void,
                            op: Op::Store { ptr: slot, val: v },
                            span,
                        });
                        self.value_types.insert(st_ret, Type::Void);
                    }
                }

                let one = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: one,
                    ty: Type::Int,
                    op: Op::ConstInt(1),
                    span,
                });
                self.value_types.insert(one, Type::Int);

                let st_kind = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: st_kind,
                    ty: Type::Void,
                    op: Op::Store {
                        ptr: exit_kind_slot,
                        val: one,
                    },
                    span,
                });
                self.value_types.insert(st_kind, Type::Void);

                let insts = std::mem::take(&mut self.current_instructions);
                self.blocks.push(BasicBlock {
                    id: self.current_block_id,
                    params: Vec::new(),
                    instructions: insts,
                    terminator: Terminator::Branch(finally_bb, Vec::new(), span),
                });
                self.current_block_id = self.alloc_block();
                return;
            }
        }

        if let Some(inline_target) = self.inline_return_stack.last_mut() {
            let cont_bb = inline_target.cont_bb;
            let ret_slot = inline_target.ret_slot;
            if let Some(v) = effective_val {
                let v_ty = self.value_types.get(&v).cloned().unwrap_or(Type::Int);
                match &inline_target.ret_ty {
                    Some(Type::Unknown) if v_ty != Type::Unknown => {
                        inline_target.ret_ty = Some(v_ty);
                    }
                    None => inline_target.ret_ty = Some(v_ty),
                    _ => {}
                }
                if let Some(slot) = ret_slot {
                    let st_ret = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: st_ret,
                        ty: Type::Void,
                        op: Op::Store { ptr: slot, val: v },
                        span,
                    });
                    self.value_types.insert(st_ret, Type::Void);
                }
            }
            let insts = std::mem::take(&mut self.current_instructions);
            self.blocks.push(BasicBlock {
                id: self.current_block_id,
                params: Vec::new(),
                instructions: insts,
                terminator: Terminator::Branch(cont_bb, Vec::new(), span),
            });
            self.current_block_id = self.alloc_block();
            return;
        }

        let insts = std::mem::take(&mut self.current_instructions);
        self.blocks.push(BasicBlock {
            id: self.current_block_id,
            params: Vec::new(),
            instructions: insts,
            terminator: Terminator::Return(effective_val, span),
        });
        self.current_block_id = self.alloc_block();
    }

    fn emit_throw_string(&mut self, str_val: ValueId, span: Span) {
        let err_res = self.alloc_val();
        self.current_instructions.push(Instruction {
            result: err_res,
            ty: Type::Void,
            op: Op::Call {
                func_name: "syntra_set_error".to_string(),
                args: vec![str_val],
            },
            span,
        });
        self.value_types.insert(err_res, Type::Void);

        if let Some(ctx) = self.try_stack.last_mut() {
            ctx.used = true;
            let target = ctx.catch_block;
            let insts = std::mem::take(&mut self.current_instructions);
            self.blocks.push(BasicBlock {
                id: self.current_block_id,
                params: Vec::new(),
                instructions: insts,
                terminator: Terminator::Branch(target, Vec::new(), span),
            });
            self.current_block_id = self.alloc_block();
        } else {
            if !self.unwind_on_error {
                let print_res = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: print_res,
                    ty: Type::Void,
                    op: Op::Call {
                        func_name: "syntra_println_str".to_string(),
                        args: vec![str_val],
                    },
                    span,
                });
                self.value_types.insert(print_res, Type::Void);

                let code = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: code,
                    ty: Type::Int,
                    op: Op::ConstInt(1),
                    span,
                });
                self.value_types.insert(code, Type::Int);

                let exit_res = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: exit_res,
                    ty: Type::Void,
                    op: Op::Call {
                        func_name: "syntra_system_exit".to_string(),
                        args: vec![code],
                    },
                    span,
                });
                self.value_types.insert(exit_res, Type::Void);
            }

            let mut insts = std::mem::take(&mut self.current_instructions);
            let fallback = self.native_error_fallback(span);
            insts.append(&mut self.current_instructions);
            self.blocks.push(BasicBlock {
                id: self.current_block_id,
                params: Vec::new(),
                instructions: insts,
                terminator: Terminator::Return(fallback, span),
            });
            self.current_block_id = self.alloc_block();
        }
    }

    fn extract_dotted_ident_chain(expr: &Expr) -> Option<(String, String)> {
        match expr {
            Expr::Variable(name, _) => Some((name.clone(), name.clone())),
            Expr::MemberAccess { object, member, .. } => {
                let (root, mut prefix) = Self::extract_dotted_ident_chain(object)?;
                prefix.push('_');
                prefix.push_str(member);
                Some((root, prefix))
            }
            _ => None,
        }
    }

    fn collect_expr_throw_info(
        expr: &Expr,
        direct_throw: &mut bool,
        callees: &mut Vec<String>,
        method_names: &mut Vec<String>,
    ) {
        match expr {
            Expr::Binary {
                op: BinaryOp::Div | BinaryOp::Mod,
                left,
                right,
                ..
            } => {
                *direct_throw = true;
                Self::collect_expr_throw_info(left, direct_throw, callees, method_names);
                Self::collect_expr_throw_info(right, direct_throw, callees, method_names);
            }
            Expr::Binary { left, right, .. } => {
                Self::collect_expr_throw_info(left, direct_throw, callees, method_names);
                Self::collect_expr_throw_info(right, direct_throw, callees, method_names);
            }
            Expr::Unary { expr, .. } => {
                Self::collect_expr_throw_info(expr, direct_throw, callees, method_names);
            }
            Expr::Await { expr: inner, .. } => {
                *direct_throw = true;
                Self::collect_expr_throw_info(inner, direct_throw, callees, method_names);
            }
            Expr::MemberAccess { object, .. } => {
                Self::collect_expr_throw_info(object, direct_throw, callees, method_names);
            }
            Expr::Index { array, index, .. } => {
                Self::collect_expr_throw_info(array, direct_throw, callees, method_names);
                Self::collect_expr_throw_info(index, direct_throw, callees, method_names);
            }
            Expr::ArrayLit { elements, .. } => {
                for el in elements {
                    Self::collect_expr_throw_info(el, direct_throw, callees, method_names);
                }
            }
            Expr::New {
                class_name, args, ..
            } => {
                callees.push(format!("{class_name}_new"));
                for a in args {
                    Self::collect_expr_throw_info(a, direct_throw, callees, method_names);
                }
            }
            Expr::Call { callee, args, .. } => {
                for a in args {
                    Self::collect_expr_throw_info(a, direct_throw, callees, method_names);
                }
                match callee.as_ref() {
                    Expr::Variable(name, _) => callees.push(name.clone()),
                    Expr::MemberAccess { object, member, .. } => {
                        if matches!(
                            member.as_str(),
                            "connect"
                                | "connectTls"
                                | "connectTlsWithCa"
                                | "startTls"
                                | "startTlsWithCa"
                                | "acceptTls"
                                | "listen"
                                | "listenTls"
                                | "accept"
                                | "read"
                                | "readBytes"
                                | "write"
                                | "writeBytes"
                                | "readText"
                                | "writeText"
                                | "readFile"
                                | "writeFile"
                                | "parse"
                                | "stringify"
                                | "create"
                                | "alloc"
                                | "reset"
                                | "destroy"
                                | "join"
                                | "scoped"
                        ) {
                            *direct_throw = true;
                        }
                        if let Some((root, chain)) = Self::extract_dotted_ident_chain(object) {
                            if root == "Sqlite" {
                                *direct_throw = true;
                            }
                            callees.push(format!("{chain}_{member}"));
                            if root != chain {
                                callees.push(format!("{root}_{member}"));
                            }
                        } else {
                            Self::collect_expr_throw_info(
                                object,
                                direct_throw,
                                callees,
                                method_names,
                            );
                        }
                        method_names.push(member.clone());
                    }
                    other => {
                        *direct_throw = true;
                        Self::collect_expr_throw_info(other, direct_throw, callees, method_names);
                    }
                }
            }
            Expr::Lambda {
                body_expr,
                body_block,
                ..
            } => {
                if let Some(e) = body_expr {
                    Self::collect_expr_throw_info(e, direct_throw, callees, method_names);
                }
                if let Some(b) = body_block {
                    Self::collect_block_throw_info(b, direct_throw, callees, method_names);
                }
            }
            _ => {}
        }
    }

    fn collect_stmt_throw_info(
        stmt: &Stmt,
        direct_throw: &mut bool,
        callees: &mut Vec<String>,
        method_names: &mut Vec<String>,
    ) {
        match stmt {
            Stmt::Throw { expr, .. } => {
                *direct_throw = true;
                Self::collect_expr_throw_info(expr, direct_throw, callees, method_names);
            }
            Stmt::VarDecl { init, .. } => {
                Self::collect_expr_throw_info(init, direct_throw, callees, method_names);
            }
            Stmt::Assignment { target, value, .. } => {
                Self::collect_expr_throw_info(target, direct_throw, callees, method_names);
                Self::collect_expr_throw_info(value, direct_throw, callees, method_names);
            }
            Stmt::Return { value, .. } => {
                if let Some(e) = value {
                    Self::collect_expr_throw_info(e, direct_throw, callees, method_names);
                }
            }
            Stmt::Expr { expr, .. } => {
                Self::collect_expr_throw_info(expr, direct_throw, callees, method_names);
            }
            Stmt::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                Self::collect_expr_throw_info(condition, direct_throw, callees, method_names);
                Self::collect_block_throw_info(then_branch, direct_throw, callees, method_names);
                if let Some(eb) = else_branch {
                    Self::collect_block_throw_info(eb, direct_throw, callees, method_names);
                }
            }
            Stmt::While {
                condition, body, ..
            } => {
                Self::collect_expr_throw_info(condition, direct_throw, callees, method_names);
                Self::collect_block_throw_info(body, direct_throw, callees, method_names);
            }
            Stmt::For {
                init,
                condition,
                update,
                body,
                ..
            } => {
                if let Some(i) = init {
                    Self::collect_stmt_throw_info(i, direct_throw, callees, method_names);
                }
                if let Some(c) = condition {
                    Self::collect_expr_throw_info(c, direct_throw, callees, method_names);
                }
                if let Some(u) = update {
                    Self::collect_stmt_throw_info(u, direct_throw, callees, method_names);
                }
                Self::collect_block_throw_info(body, direct_throw, callees, method_names);
            }
            Stmt::ForIn { iterable, body, .. } => {
                Self::collect_expr_throw_info(iterable, direct_throw, callees, method_names);
                Self::collect_block_throw_info(body, direct_throw, callees, method_names);
            }
            Stmt::CompoundAssign {
                op, target, value, ..
            } => {
                if matches!(op, BinaryOp::Div | BinaryOp::Mod) {
                    *direct_throw = true;
                }
                Self::collect_expr_throw_info(target, direct_throw, callees, method_names);
                Self::collect_expr_throw_info(value, direct_throw, callees, method_names);
            }
            Stmt::Break { .. } | Stmt::Continue { .. } => {}
            Stmt::TryCatch {
                try_block,
                catch_block,
                finally_block,
                ..
            } => {
                if let Some(cb) = catch_block {
                    Self::collect_block_throw_info(cb, direct_throw, callees, method_names);
                } else {
                    Self::collect_block_throw_info(try_block, direct_throw, callees, method_names);
                }
                if let Some(fb) = finally_block {
                    Self::collect_block_throw_info(fb, direct_throw, callees, method_names);
                }
            }
        }
    }

    fn collect_block_throw_info(
        block: &Block,
        direct_throw: &mut bool,
        callees: &mut Vec<String>,
        method_names: &mut Vec<String>,
    ) {
        for stmt in &block.statements {
            Self::collect_stmt_throw_info(stmt, direct_throw, callees, method_names);
        }
    }

    fn flatten_items(items: &[Item], prefix: Option<&str>, out: &mut Vec<Item>) {
        for item in items {
            match item {
                Item::Namespace(ns) => {
                    let next_prefix = match prefix {
                        Some(p) => format!("{p}_{}", ns.name),
                        None => ns.name.clone(),
                    };
                    Self::flatten_items(&ns.items, Some(&next_prefix), out);
                }
                Item::Function(f) => {
                    let mut cloned = f.clone();
                    if let Some(p) = prefix {
                        cloned.name = format!("{p}_{}", f.name);
                    }
                    out.push(Item::Function(cloned));
                }
                Item::ExternFunc(ext) => {
                    let mut cloned = ext.clone();
                    if let Some(p) = prefix {
                        cloned.name = format!("{p}_{}", ext.name);
                    }
                    out.push(Item::ExternFunc(cloned));
                }
                Item::Class(cls) => {
                    let mut cloned = cls.clone();
                    if let Some(p) = prefix {
                        cloned.name = format!("{p}_{}", cls.name);
                    }
                    out.push(Item::Class(cloned));
                }
                Item::Interface(iface) => {
                    let mut cloned = iface.clone();
                    if let Some(p) = prefix {
                        cloned.name = format!("{p}_{}", iface.name);
                    }
                    out.push(Item::Interface(cloned));
                }
                Item::Import(imp) => out.push(Item::Import(imp.clone())),
            }
        }
    }

    fn compute_may_throw_functions(&mut self, flat_items: &[Item]) {
        let mut edges: HashMap<String, Vec<String>> = HashMap::new();
        let mut method_edges: HashMap<String, Vec<String>> = HashMap::new();
        let mut may_throw = HashSet::new();
        let mut method_name_to_full: HashMap<String, Vec<String>> = HashMap::new();

        let register_fn =
            |name: String,
             body: &Block,
             may_throw: &mut HashSet<String>,
             edges: &mut HashMap<String, Vec<String>>,
             method_edges: &mut HashMap<String, Vec<String>>| {
                let mut direct = false;
                let mut callees = Vec::new();
                let mut mnames = Vec::new();
                Self::collect_block_throw_info(body, &mut direct, &mut callees, &mut mnames);
                if direct {
                    may_throw.insert(name.clone());
                }
                edges.insert(name.clone(), callees);
                method_edges.insert(name, mnames);
            };

        for item in flat_items {
            match item {
                Item::Function(f) => register_fn(
                    f.name.clone(),
                    &f.body,
                    &mut may_throw,
                    &mut edges,
                    &mut method_edges,
                ),
                Item::Class(cls) => {
                    let ctor_name = format!("{}_new", cls.name);
                    let mut ctor_direct = false;
                    let mut ctor_callees = Vec::new();
                    let mut ctor_mnames = Vec::new();
                    for m in &cls.members {
                        match m {
                            ClassMember::Field(f) => {
                                if !f.is_static {
                                    if let Some(init) = &f.init {
                                        Self::collect_expr_throw_info(
                                            init,
                                            &mut ctor_direct,
                                            &mut ctor_callees,
                                            &mut ctor_mnames,
                                        );
                                    }
                                }
                            }
                            ClassMember::Constructor(ctor) => {
                                Self::collect_block_throw_info(
                                    &ctor.body,
                                    &mut ctor_direct,
                                    &mut ctor_callees,
                                    &mut ctor_mnames,
                                );
                            }
                            ClassMember::Method(method) => {
                                let full = format!("{}_{}", cls.name, method.func.name);
                                method_name_to_full
                                    .entry(method.func.name.clone())
                                    .or_default()
                                    .push(full.clone());
                                register_fn(
                                    full,
                                    &method.func.body,
                                    &mut may_throw,
                                    &mut edges,
                                    &mut method_edges,
                                );
                            }
                        }
                    }
                    if ctor_direct {
                        may_throw.insert(ctor_name.clone());
                    }
                    edges.insert(ctor_name.clone(), ctor_callees);
                    method_edges.insert(ctor_name, ctor_mnames);
                }
                Item::Import(_) | Item::Interface(_) | Item::ExternFunc(_) | Item::Namespace(_) => {
                }
            }
        }

        loop {
            let mut changed = false;
            for (caller, callees) in &edges {
                if may_throw.contains(caller) {
                    continue;
                }
                let direct_edge = callees.iter().any(|c| may_throw.contains(c));
                let method_edge = method_edges.get(caller).is_some_and(|ms| {
                    ms.iter().any(|m| {
                        method_name_to_full
                            .get(m)
                            .is_some_and(|fulls| fulls.iter().any(|f| may_throw.contains(f)))
                    })
                });
                if direct_edge || method_edge {
                    may_throw.insert(caller.clone());
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }

        // Propagate throwability across all polymorphic overrides / implementations sharing a method name
        // so calling a base class or interface method never elides exception checks when a subclass throws.
        for fulls in method_name_to_full.values() {
            if fulls.iter().any(|f| may_throw.contains(f)) {
                for f in fulls {
                    may_throw.insert(f.clone());
                }
            }
        }

        self.may_throw_functions = may_throw;
    }

    pub fn lower_program(
        &mut self,
        program: &Program,
    ) -> Result<SirModule, Vec<syntra_diagnostics::Diagnostic>> {
        let mut flat_items = Vec::new();
        Self::flatten_items(&program.items, None, &mut flat_items);
        self.compute_may_throw_functions(&flat_items);

        // Step 0: Collect interfaces, generic class templates, and generic function templates
        for item in &flat_items {
            match item {
                Item::Interface(iface) => {
                    self.interface_names.insert(iface.name.clone());
                }
                Item::Class(cls) if !cls.generic_params.is_empty() => {
                    self.class_generic_params
                        .insert(cls.name.clone(), cls.generic_params.clone());
                    self.generic_classes.insert(cls.name.clone(), cls.clone());
                }
                Item::Function(func) if !func.generic_params.is_empty() => {
                    self.generic_functions
                        .insert(func.name.clone(), func.clone());
                }
                _ => {}
            }
        }

        // Register interface method return types now that all interface names are known
        for item in &flat_items {
            if let Item::Interface(iface) = item {
                for sig in &iface.methods {
                    let ret_ty = if sig.is_async {
                        let inner = sig
                            .return_type
                            .as_ref()
                            .map(|rt| {
                                let raw = Type::from_ast(rt);
                                self.resolve_sir_type(&raw)
                            })
                            .unwrap_or(Type::Void);
                        Type::GenericInstance("Task".to_string(), vec![inner])
                    } else {
                        sig.return_type
                            .as_ref()
                            .map(|rt| {
                                let raw = Type::from_ast(rt);
                                self.resolve_sir_type(&raw)
                            })
                            .unwrap_or(Type::Void)
                    };
                    self.interface_methods
                        .insert((iface.name.clone(), sig.name.clone()), ret_ty);
                }
            }
        }

        // Collect all concrete class decls and inheritance/interface relations
        let mut concrete_classes: Vec<ClassDecl> = Vec::new();
        for item in &flat_items {
            if let Item::Class(cls) = item {
                if !cls.generic_params.is_empty() {
                    continue;
                }
                self.class_decls.insert(cls.name.clone(), cls.clone());
                if let Some(parent) = &cls.extends {
                    self.class_parents.insert(cls.name.clone(), parent.clone());
                }
                for iface in &cls.implements {
                    self.interface_implementors
                        .entry(iface.clone())
                        .or_default()
                        .push(cls.name.clone());
                }
                concrete_classes.push(cls.clone());
            }
        }

        // Step 1: Topologically compute concrete class layouts (parent fields first for prefix compatibility)
        let mut laid_out: HashSet<String> = HashSet::new();
        let mut next_static_slot: i64 = 0;
        for _ in 0..=concrete_classes.len() {
            let mut progress = false;
            for cls in &concrete_classes {
                if laid_out.contains(&cls.name) {
                    continue;
                }
                if let Some(parent) = &cls.extends {
                    if self.class_decls.contains_key(parent) && !laid_out.contains(parent) {
                        continue;
                    }
                }
                let (mut fields, mut offset) = if let Some(parent) = &cls.extends {
                    if let Some(parent_layout) = self.class_layouts.get(parent) {
                        let next_off = if parent_layout.fields.is_empty() {
                            0
                        } else {
                            parent_layout.total_size
                        };
                        (parent_layout.fields.clone(), next_off)
                    } else {
                        (HashMap::new(), 0)
                    }
                } else {
                    (HashMap::new(), 0)
                };

                for member in &cls.members {
                    if let ClassMember::Field(f) = member {
                        let raw_ty = Type::from_ast(&f.ty);
                        let ty = self.resolve_sir_type(&raw_ty);
                        if f.is_static {
                            let slot_id = next_static_slot;
                            next_static_slot += 1;
                            self.static_field_slots
                                .insert((cls.name.clone(), f.name.clone()), (slot_id, ty.clone()));
                            if let Some(init) = &f.init {
                                self.static_field_inits
                                    .push((slot_id, ty, init.clone(), f.span));
                            }
                        } else if !fields.contains_key(&f.name) {
                            fields.insert(
                                f.name.clone(),
                                FieldLayout {
                                    name: f.name.clone(),
                                    offset,
                                    ty,
                                },
                            );
                            offset += 8; // 8 bytes per 64-bit slot
                        }
                    }
                }
                let total_size = if offset == 0 { 8 } else { offset };
                self.class_layouts.insert(
                    cls.name.clone(),
                    ClassLayout {
                        name: cls.name.clone(),
                        fields,
                        total_size,
                    },
                );
                self.class_generic_params
                    .insert(cls.name.clone(), cls.generic_params.clone());

                // Inherit parent methods not overridden by this class
                if let Some(parent) = &cls.extends {
                    let parent_methods: Vec<(String, String, Type)> = self
                        .method_owners
                        .iter()
                        .filter(|((c, _), _)| c == parent)
                        .filter_map(|((_, mname), owner)| {
                            self.method_return_types
                                .get(&(parent.clone(), mname.clone()))
                                .map(|rt| (mname.clone(), owner.clone(), rt.clone()))
                        })
                        .collect();
                    for (mname, owner, rt) in parent_methods {
                        self.method_owners
                            .entry((cls.name.clone(), mname.clone()))
                            .or_insert(owner);
                        self.method_return_types
                            .entry((cls.name.clone(), mname))
                            .or_insert(rt);
                    }
                }

                // Register this class's own methods (overriding any inherited owner)
                for member in &cls.members {
                    if let ClassMember::Method(m) = member {
                        let ret_ty = if m.func.is_async {
                            let inner = m
                                .func
                                .return_type
                                .as_ref()
                                .map(|rt| {
                                    let raw = Type::from_ast(rt);
                                    self.resolve_sir_type(&raw)
                                })
                                .unwrap_or(Type::Void);
                            Type::GenericInstance("Task".to_string(), vec![inner])
                        } else {
                            m.func
                                .return_type
                                .as_ref()
                                .map(|rt| {
                                    let raw = Type::from_ast(rt);
                                    self.resolve_sir_type(&raw)
                                })
                                .unwrap_or(Type::Void)
                        };
                        let mut param_tys: Vec<Type> = Vec::new();
                        if !m.is_static {
                            param_tys.push(Type::Class(cls.name.clone()));
                        }
                        for p in &m.func.params {
                            let raw = Type::from_ast(&p.ty);
                            param_tys.push(self.resolve_sir_type(&raw));
                        }
                        let full_name = format!("{}_{}", cls.name, m.func.name);
                        self.method_owners
                            .insert((cls.name.clone(), m.func.name.clone()), cls.name.clone());
                        self.method_return_types
                            .insert((cls.name.clone(), m.func.name.clone()), ret_ty.clone());
                        self.function_return_types
                            .insert(full_name.clone(), ret_ty.clone());
                        self.function_signatures
                            .insert(full_name, (param_tys, ret_ty));
                    }
                }

                // Inherit parent interface implementations into subclasses
                if let Some(parent) = &cls.extends {
                    let parent_ifaces: Vec<String> = self
                        .interface_implementors
                        .iter()
                        .filter(|(_, impls)| impls.contains(parent))
                        .map(|(iname, _)| iname.clone())
                        .collect();
                    for iname in parent_ifaces {
                        let entry = self.interface_implementors.entry(iname).or_default();
                        if !entry.contains(&cls.name) {
                            entry.push(cls.name.clone());
                        }
                    }
                }

                laid_out.insert(cls.name.clone());
                progress = true;
            }
            if !progress {
                break;
            }
        }

        // Pre-compute concrete function return types and full signatures
        for item in &flat_items {
            if let Item::Function(func) = item {
                if !func.generic_params.is_empty() {
                    continue;
                }
                let ret_ty = if func.is_async {
                    let inner = func
                        .return_type
                        .as_ref()
                        .map(|rt| {
                            let raw = Type::from_ast(rt);
                            self.resolve_sir_type(&raw)
                        })
                        .unwrap_or(Type::Void);
                    Type::GenericInstance("Task".to_string(), vec![inner])
                } else {
                    func.return_type
                        .as_ref()
                        .map(|rt| {
                            let raw = Type::from_ast(rt);
                            self.resolve_sir_type(&raw)
                        })
                        .unwrap_or(Type::Void)
                };
                let param_tys: Vec<Type> = func
                    .params
                    .iter()
                    .map(|p| {
                        let raw = Type::from_ast(&p.ty);
                        self.resolve_sir_type(&raw)
                    })
                    .collect();
                self.function_return_types
                    .insert(func.name.clone(), ret_ty.clone());
                self.function_signatures
                    .insert(func.name.clone(), (param_tys, ret_ty));
            } else if let Item::ExternFunc(ext) = item {
                let ret_ty = ext
                    .return_type
                    .as_ref()
                    .map(Type::from_ast)
                    .unwrap_or(Type::Void);
                let param_tys: Vec<Type> =
                    ext.params.iter().map(|p| Type::from_ast(&p.ty)).collect();
                self.function_return_types
                    .insert(ext.name.clone(), ret_ty.clone());
                self.function_signatures
                    .insert(ext.name.clone(), (param_tys, ret_ty));
            }
        }

        // Register built-in File class layout and method return types
        if !self.class_layouts.contains_key("File") {
            let mut fields = HashMap::new();
            fields.insert(
                "path".to_string(),
                FieldLayout {
                    name: "path".to_string(),
                    offset: 0,
                    ty: Type::String,
                },
            );
            self.class_layouts.insert(
                "File".to_string(),
                ClassLayout {
                    name: "File".to_string(),
                    fields,
                    total_size: 8,
                },
            );
            self.method_return_types
                .insert(("File".to_string(), "readText".to_string()), Type::String);
            self.method_return_types
                .insert(("File".to_string(), "writeText".to_string()), Type::Bool);
            self.method_return_types
                .insert(("File".to_string(), "appendText".to_string()), Type::Bool);
            self.method_return_types
                .insert(("File".to_string(), "exists".to_string()), Type::Bool);
            self.method_return_types
                .insert(("File".to_string(), "delete".to_string()), Type::Bool);
            self.method_return_types
                .insert(("File".to_string(), "size".to_string()), Type::Int);
            self.method_return_types
                .insert(("File".to_string(), "getPath".to_string()), Type::String);
            self.method_return_types.insert(
                ("File".to_string(), "readLines".to_string()),
                Type::Array(Box::new(Type::String)),
            );
        }

        let mut functions = Vec::new();

        // Step 2: Lower all concrete items (including classes/functions inside nested namespaces)
        for item in &flat_items {
            match item {
                Item::Function(func) => {
                    if !func.generic_params.is_empty() {
                        continue;
                    }
                    if func.is_async {
                        let (worker, wrapper) = self.lower_async_function(func);
                        functions.push(worker);
                        functions.push(wrapper);
                    } else {
                        functions.push(self.lower_function(func));
                    }
                }
                Item::Import(_) | Item::ExternFunc(_) | Item::Interface(_) | Item::Namespace(_) => {
                }
                Item::Class(cls) => {
                    if !cls.generic_params.is_empty() {
                        continue;
                    }
                    self.current_class = Some(cls.name.clone());

                    // Lower constructor
                    let mut has_explicit_constructor = false;
                    for member in &cls.members {
                        if let ClassMember::Constructor(ctor) = member {
                            functions.push(self.lower_constructor(cls, ctor));
                            has_explicit_constructor = true;
                            break;
                        }
                    }

                    if !has_explicit_constructor {
                        functions.push(self.lower_default_constructor(cls));
                    }

                    // Lower methods
                    for member in &cls.members {
                        if let ClassMember::Method(m) = member {
                            let mut method_func = m.func.clone();
                            method_func.name = format!("{}_{}", cls.name, m.func.name);
                            if !m.is_static {
                                method_func.params.insert(
                                    0,
                                    Param {
                                        name: "this".to_string(),
                                        ty: TypeRef::simple(cls.name.clone(), m.func.span),
                                        span: m.func.span,
                                    },
                                );
                            }
                            if method_func.is_async {
                                let (worker, wrapper) = self.lower_async_function(&method_func);
                                functions.push(worker);
                                functions.push(wrapper);
                            } else {
                                functions.push(self.lower_function(&method_func));
                            }
                        }
                    }

                    self.current_class = None;
                }
            }
        }

        // Emit synthetic static field initializer function if any static fields have initializers
        let has_static_inits = !self.static_field_inits.is_empty();
        if has_static_inits {
            let static_inits = std::mem::take(&mut self.static_field_inits);
            self.blocks.clear();
            self.current_instructions.clear();
            self.variables.clear();
            self.variable_types.clear();
            self.boxed_vars.clear();
            self.value_types.clear();
            self.current_return_type = Type::Void;
            let entry_id = self.alloc_block();
            self.current_block_id = entry_id;
            for (slot_id, fty, init_expr, span) in static_inits {
                let raw_val = self.lower_expression(&init_expr);
                let val_to_store = self.marshal_static_value(raw_val, &fty, span);
                let slot_v = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: slot_v,
                    ty: Type::Int,
                    op: Op::ConstInt(slot_id),
                    span,
                });
                self.value_types.insert(slot_v, Type::Int);
                let call_v = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: call_v,
                    ty: Type::Void,
                    op: Op::Call {
                        func_name: "syntra_static_set".to_string(),
                        args: vec![slot_v, val_to_store],
                    },
                    span,
                });
                self.value_types.insert(call_v, Type::Void);
            }
            let insts = std::mem::take(&mut self.current_instructions);
            self.blocks.push(BasicBlock {
                id: self.current_block_id,
                params: Vec::new(),
                instructions: insts,
                terminator: Terminator::Return(None, Span::default()),
            });
            functions.push(SirFunction {
                name: "__syntra_init_statics".to_string(),
                params: Vec::new(),
                return_type: Type::Void,
                blocks: std::mem::take(&mut self.blocks),
                entry_block: entry_id,
            });
        }

        functions.append(&mut self.extra_functions);

        // Pre-register class schemas & initialize static fields in main function
        let mut class_schemas = Vec::new();
        for item in &flat_items {
            if let Item::Class(cls) = item {
                let schema_json = build_class_schema(cls);
                class_schemas.push((cls.name.clone(), schema_json, cls.span));
            }
        }

        let mut layout_names: Vec<String> = self
            .class_layouts
            .keys()
            .filter(|k| !k.starts_with("__"))
            .cloned()
            .collect();
        layout_names.sort();

        if !class_schemas.is_empty() || has_static_inits {
            let has_main = functions
                .iter()
                .any(|f| f.name == "main" || f.name == "syn_fn_main");
            if has_main {
                let guard_slot_id = next_static_slot;

                let entry_bb = self.alloc_block();
                let init_bb = self.alloc_block();
                let done_bb = self.alloc_block();
                let span0 = Span { start: 0, end: 0 };

                let slot_v = self.alloc_val();
                let seen_v = self.alloc_val();
                let zero_v = self.alloc_val();
                let need_v = self.alloc_val();
                let entry_insts = vec![
                    Instruction {
                        result: slot_v,
                        ty: Type::Int,
                        op: Op::ConstInt(guard_slot_id),
                        span: span0,
                    },
                    Instruction {
                        result: seen_v,
                        ty: Type::Int,
                        op: Op::Call {
                            func_name: "syntra_static_get".to_string(),
                            args: vec![slot_v],
                        },
                        span: span0,
                    },
                    Instruction {
                        result: zero_v,
                        ty: Type::Int,
                        op: Op::ConstInt(0),
                        span: span0,
                    },
                    Instruction {
                        result: need_v,
                        ty: Type::Bool,
                        op: Op::Binary {
                            op: BinaryOp::EqualEqual,
                            left: seen_v,
                            right: zero_v,
                        },
                        span: span0,
                    },
                ];

                let mut init_insts = Vec::new();
                let slot_w = self.alloc_val();
                let one_w = self.alloc_val();
                let mark_done = self.alloc_val();
                init_insts.push(Instruction {
                    result: slot_w,
                    ty: Type::Int,
                    op: Op::ConstInt(guard_slot_id),
                    span: span0,
                });
                init_insts.push(Instruction {
                    result: one_w,
                    ty: Type::Int,
                    op: Op::ConstInt(1),
                    span: span0,
                });
                init_insts.push(Instruction {
                    result: mark_done,
                    ty: Type::Void,
                    op: Op::Call {
                        func_name: "syntra_static_set".to_string(),
                        args: vec![slot_w, one_w],
                    },
                    span: span0,
                });

                for (c_name, s_json, span) in &class_schemas {
                    let name_val = self.alloc_val();
                    init_insts.push(Instruction {
                        result: name_val,
                        ty: Type::String,
                        op: Op::ConstString(c_name.clone()),
                        span: *span,
                    });
                    let json_val = self.alloc_val();
                    init_insts.push(Instruction {
                        result: json_val,
                        ty: Type::String,
                        op: Op::ConstString(s_json.clone()),
                        span: *span,
                    });
                    let dummy = self.alloc_val();
                    init_insts.push(Instruction {
                        result: dummy,
                        ty: Type::Void,
                        op: Op::Call {
                            func_name: "syntra_schema_register".to_string(),
                            args: vec![name_val, json_val],
                        },
                        span: *span,
                    });
                }
                for cls_name in &layout_names {
                    if let Some(layout) = self.class_layouts.get(cls_name) {
                        let spec = Self::build_class_layout_spec(layout);
                        let name_val = self.alloc_val();
                        init_insts.push(Instruction {
                            result: name_val,
                            ty: Type::String,
                            op: Op::ConstString(cls_name.clone()),
                            span: span0,
                        });
                        let spec_val = self.alloc_val();
                        init_insts.push(Instruction {
                            result: spec_val,
                            ty: Type::String,
                            op: Op::ConstString(spec),
                            span: span0,
                        });
                        let dummy = self.alloc_val();
                        init_insts.push(Instruction {
                            result: dummy,
                            ty: Type::Void,
                            op: Op::Call {
                                func_name: "syntra_class_layout_register".to_string(),
                                args: vec![name_val, spec_val],
                            },
                            span: span0,
                        });
                    }
                }
                if has_static_inits {
                    let dummy = self.alloc_val();
                    init_insts.push(Instruction {
                        result: dummy,
                        ty: Type::Void,
                        op: Op::Call {
                            func_name: "__syntra_init_statics".to_string(),
                            args: Vec::new(),
                        },
                        span: span0,
                    });
                }

                functions.push(SirFunction {
                    name: "__syntra_bootstrap_once".to_string(),
                    params: Vec::new(),
                    return_type: Type::Void,
                    blocks: vec![
                        BasicBlock {
                            id: entry_bb,
                            params: Vec::new(),
                            instructions: entry_insts,
                            terminator: Terminator::CondBranch {
                                cond: need_v,
                                then_block: init_bb,
                                then_args: Vec::new(),
                                else_block: done_bb,
                                else_args: Vec::new(),
                                span: span0,
                            },
                        },
                        BasicBlock {
                            id: init_bb,
                            params: Vec::new(),
                            instructions: init_insts,
                            terminator: Terminator::Branch(done_bb, Vec::new(), span0),
                        },
                        BasicBlock {
                            id: done_bb,
                            params: Vec::new(),
                            instructions: Vec::new(),
                            terminator: Terminator::Return(None, span0),
                        },
                    ],
                    entry_block: entry_bb,
                });

                for func in &mut functions {
                    if func.name == "main" || func.name == "syn_fn_main" {
                        if let Some(entry_block) =
                            func.blocks.iter_mut().find(|b| b.id == func.entry_block)
                        {
                            let boot_call_res = self.alloc_val();
                            let mut reg_insts = vec![Instruction {
                                result: boot_call_res,
                                ty: Type::Void,
                                op: Op::Call {
                                    func_name: "__syntra_bootstrap_once".to_string(),
                                    args: Vec::new(),
                                },
                                span: span0,
                            }];
                            reg_insts.append(&mut entry_block.instructions);
                            entry_block.instructions = reg_insts;
                        }
                        break;
                    }
                }
            }
        }

        let mut extern_funcs = Vec::new();
        for item in &flat_items {
            if let Item::ExternFunc(ext) = item {
                extern_funcs.push(SirExternFunc {
                    name: ext.name.clone(),
                    abi: ext.abi.clone(),
                    library: ext.library.clone(),
                    symbol: ext.symbol.clone(),
                    params: ext.params.iter().map(|p| Type::from_ast(&p.ty)).collect(),
                    return_type: ext
                        .return_type
                        .as_ref()
                        .map(Type::from_ast)
                        .unwrap_or(Type::Void),
                    param_c_types: ext
                        .params
                        .iter()
                        .map(|p| FfiCType::from_type_name(&p.ty.name))
                        .collect(),
                    return_c_type: ext
                        .return_type
                        .as_ref()
                        .map(|t| FfiCType::from_type_name(&t.name))
                        .unwrap_or(FfiCType::Void),
                });
            }
        }

        let mut class_sizes: HashMap<String, usize> = self
            .class_layouts
            .iter()
            .map(|(k, v)| (k.clone(), v.total_size))
            .collect();
        class_sizes.extend(self.synthetic_class_sizes.clone());
        let module = SirModule {
            name: "main_module".to_string(),
            functions,
            class_sizes,
            extern_funcs,
            class_parents: self.class_parents.clone(),
            interface_implementors: self.interface_implementors.clone(),
        };
        let diagnostics = self.take_capture_diagnostics();
        if diagnostics.is_empty() {
            Ok(module)
        } else {
            Err(diagnostics)
        }
    }

    fn marshal_static_value(&mut self, val: ValueId, ty: &Type, span: Span) -> ValueId {
        match ty {
            Type::Float => {
                let bits = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: bits,
                    ty: Type::Int,
                    op: Op::Call {
                        func_name: "syntra_f64_to_bits".to_string(),
                        args: vec![val],
                    },
                    span,
                });
                self.value_types.insert(bits, Type::Int);
                bits
            }
            Type::Bool => {
                let wide = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: wide,
                    ty: Type::Int,
                    op: Op::Call {
                        func_name: "syntra_bool_to_i64".to_string(),
                        args: vec![val],
                    },
                    span,
                });
                self.value_types.insert(wide, Type::Int);
                wide
            }
            _ => val,
        }
    }

    fn unmarshal_static_value(&mut self, raw: ValueId, ty: &Type, span: Span) -> ValueId {
        match ty {
            Type::Float => {
                let f = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: f,
                    ty: Type::Float,
                    op: Op::Call {
                        func_name: "syntra_bits_to_f64".to_string(),
                        args: vec![raw],
                    },
                    span,
                });
                self.value_types.insert(f, Type::Float);
                f
            }
            Type::Bool => {
                let z = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: z,
                    ty: Type::Int,
                    op: Op::ConstInt(0),
                    span,
                });
                self.value_types.insert(z, Type::Int);
                let b = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: b,
                    ty: Type::Bool,
                    op: Op::Binary {
                        op: BinaryOp::NotEqual,
                        left: raw,
                        right: z,
                    },
                    span,
                });
                self.value_types.insert(b, Type::Bool);
                b
            }
            _ => raw,
        }
    }

    fn emit_field_initializers(&mut self, cls: &ClassDecl, this_id: ValueId) {
        // Collect inheritance chain from root ancestor -> ... -> cls
        let mut chain: Vec<ClassDecl> = Vec::new();
        let mut seen = HashSet::new();
        let mut cur_name = cls.extends.clone();
        while let Some(pname) = cur_name {
            if !seen.insert(pname.clone()) {
                break;
            }
            if let Some(pdecl) = self.class_decls.get(&pname).cloned() {
                cur_name = pdecl.extends.clone();
                chain.push(pdecl);
            } else {
                break;
            }
        }
        chain.reverse();
        chain.push(cls.clone());

        let layout = self.class_layouts.get(&cls.name).cloned();
        if let Some(layout) = layout {
            for cdecl in &chain {
                for member in &cdecl.members {
                    if let ClassMember::Field(f) = member {
                        if f.is_static {
                            continue;
                        }
                        if let Some(init_expr) = &f.init {
                            if let Some(fl) = layout.fields.get(&f.name) {
                                let val = self.lower_expression(init_expr);
                                let st = self.alloc_val();
                                self.current_instructions.push(Instruction {
                                    result: st,
                                    ty: Type::Void,
                                    op: Op::SetField {
                                        object: this_id,
                                        field_name: f.name.clone(),
                                        offset: fl.offset,
                                        val,
                                    },
                                    span: f.span,
                                });
                                self.value_types.insert(st, Type::Void);
                            }
                        }
                    }
                }
            }
        }
    }

    fn lower_constructor(&mut self, cls: &ClassDecl, ctor: &ConstructorDecl) -> SirFunction {
        self.blocks.clear();
        self.current_instructions.clear();
        self.variables.clear();
        self.variable_types.clear();
        self.boxed_vars.clear();
        self.value_types.clear();
        self.unwind_on_error = true;
        let class_type = Type::Class(cls.name.clone());
        self.current_return_type = class_type.clone();
        let mut_captured = Self::collect_mutable_captured_in_block(&ctor.body);

        let entry_id = self.alloc_block();
        self.current_block_id = entry_id;

        let mut params = Vec::new();
        for p in &ctor.params {
            let v_id = self.alloc_val();
            let raw_ty = Type::from_ast(&p.ty);
            let ty = self.resolve_sir_type(&raw_ty);
            params.push(SirParam {
                id: v_id,
                name: p.name.clone(),
                ty: ty.clone(),
            });
            self.value_types.insert(v_id, ty.clone());
            let is_boxed = mut_captured.contains(&p.name);
            self.emit_init_variable_slot(&p.name, ty, v_id, is_boxed, p.span);
        }

        // Allocate 'this' instance
        let this_id = self.alloc_val();
        self.current_instructions.push(Instruction {
            result: this_id,
            ty: class_type.clone(),
            op: Op::Alloc {
                domain: MemoryDomain::Arena,
                ty: class_type.clone(),
            },
            span: ctor.span,
        });
        self.variables.insert("this".to_string(), this_id);
        self.variable_types
            .insert("this".to_string(), class_type.clone());
        self.value_types.insert(this_id, class_type.clone());

        let type_name_val = self.alloc_val();
        self.current_instructions.push(Instruction {
            result: type_name_val,
            ty: Type::String,
            op: Op::ConstString(cls.name.clone()),
            span: ctor.span,
        });
        self.value_types.insert(type_name_val, Type::String);
        let tag_res = self.alloc_val();
        self.current_instructions.push(Instruction {
            result: tag_res,
            ty: Type::Void,
            op: Op::Call {
                func_name: "syntra_obj_set_type".to_string(),
                args: vec![this_id, type_name_val],
            },
            span: ctor.span,
        });
        self.value_types.insert(tag_res, Type::Void);

        // Run inherited and own field initializers before constructor body
        self.emit_field_initializers(cls, this_id);

        // Mark variables declared in ctor body that need boxing
        let prev_boxed = self.boxed_vars.clone();
        for name in &mut_captured {
            if !self.variables.contains_key(name) {
                self.boxed_vars.insert(name.clone());
            }
        }
        // Lower constructor body
        let terminated = self.lower_block_stmts(&ctor.body);
        self.boxed_vars = prev_boxed;
        if !terminated {
            let insts = std::mem::take(&mut self.current_instructions);
            self.blocks.push(BasicBlock {
                id: self.current_block_id,
                params: Vec::new(),
                instructions: insts,
                terminator: Terminator::Return(Some(this_id), ctor.span),
            });
        }

        SirFunction {
            name: format!("{}_new", cls.name),
            params,
            return_type: class_type,
            blocks: std::mem::take(&mut self.blocks),
            entry_block: entry_id,
        }
    }

    fn lower_default_constructor(&mut self, cls: &ClassDecl) -> SirFunction {
        self.blocks.clear();
        self.current_instructions.clear();
        self.variables.clear();
        self.variable_types.clear();
        self.boxed_vars.clear();
        self.value_types.clear();
        self.unwind_on_error = true;

        let entry_id = self.alloc_block();
        self.current_block_id = entry_id;
        let this_id = self.alloc_val();
        let class_type = Type::Class(cls.name.clone());
        self.current_return_type = class_type.clone();

        self.current_instructions.push(Instruction {
            result: this_id,
            ty: class_type.clone(),
            op: Op::Alloc {
                domain: MemoryDomain::Arena,
                ty: class_type.clone(),
            },
            span: cls.span,
        });
        self.variables.insert("this".to_string(), this_id);
        self.variable_types
            .insert("this".to_string(), class_type.clone());
        self.value_types.insert(this_id, class_type.clone());

        let type_name_val = self.alloc_val();
        self.current_instructions.push(Instruction {
            result: type_name_val,
            ty: Type::String,
            op: Op::ConstString(cls.name.clone()),
            span: cls.span,
        });
        self.value_types.insert(type_name_val, Type::String);
        let tag_res = self.alloc_val();
        self.current_instructions.push(Instruction {
            result: tag_res,
            ty: Type::Void,
            op: Op::Call {
                func_name: "syntra_obj_set_type".to_string(),
                args: vec![this_id, type_name_val],
            },
            span: cls.span,
        });
        self.value_types.insert(tag_res, Type::Void);

        // Run inherited and own field initializers
        self.emit_field_initializers(cls, this_id);

        let insts = std::mem::take(&mut self.current_instructions);
        self.blocks.push(BasicBlock {
            id: self.current_block_id,
            params: Vec::new(),
            instructions: insts,
            terminator: Terminator::Return(Some(this_id), cls.span),
        });

        SirFunction {
            name: format!("{}_new", cls.name),
            params: Vec::new(),
            return_type: class_type,
            blocks: std::mem::take(&mut self.blocks),
            entry_block: entry_id,
        }
    }

    fn lower_function(&mut self, func: &FunctionDecl) -> SirFunction {
        self.blocks.clear();
        self.current_instructions.clear();
        self.variables.clear();
        self.variable_types.clear();
        self.boxed_vars.clear();
        self.value_types.clear();
        self.unwind_on_error = func.name != "main";
        let mut_captured = Self::collect_mutable_captured_in_block(&func.body);

        let entry_id = self.alloc_block();
        self.current_block_id = entry_id;

        let mut params = Vec::new();
        for p in &func.params {
            let v_id = self.alloc_val();
            let raw_ty = Type::from_ast(&p.ty);
            let ty = self.resolve_sir_type(&raw_ty);
            params.push(SirParam {
                id: v_id,
                name: p.name.clone(),
                ty: ty.clone(),
            });
            self.value_types.insert(v_id, ty.clone());

            if p.name == "this" {
                self.variables.insert(p.name.clone(), v_id);
                self.variable_types.insert(p.name.clone(), ty);
            } else {
                let is_boxed = mut_captured.contains(&p.name);
                self.emit_init_variable_slot(&p.name, ty, v_id, is_boxed, p.span);
            }
        }

        let return_type = func
            .return_type
            .as_ref()
            .map(|rt| {
                let raw = Type::from_ast(rt);
                self.resolve_sir_type(&raw)
            })
            .unwrap_or(Type::Void);
        self.current_return_type = return_type.clone();

        // Mark local variables in func body that are captured & mutated by nested lambdas
        for name in &mut_captured {
            if !self.variables.contains_key(name) {
                self.boxed_vars.insert(name.clone());
            }
        }

        // Lower body
        let terminated = self.lower_block_stmts(&func.body);
        if !terminated {
            let insts = std::mem::take(&mut self.current_instructions);
            self.blocks.push(BasicBlock {
                id: self.current_block_id,
                params: Vec::new(),
                instructions: insts,
                terminator: Terminator::Return(None, func.span),
            });
        }

        SirFunction {
            name: func.name.clone(),
            params,
            return_type,
            blocks: std::mem::take(&mut self.blocks),
            entry_block: entry_id,
        }
    }

    fn lower_async_function(&mut self, func: &FunctionDecl) -> (SirFunction, SirFunction) {
        let worker_name = format!("__async_worker_{}", func.name);
        let trampoline_name = format!("__async_trampoline_{}", func.name);
        let frame_cls = format!("__AsyncFrame_{}", func.name);

        let mut worker_decl = func.clone();
        worker_decl.name = worker_name.clone();
        worker_decl.is_async = false;
        let worker_sir = self.lower_function(&worker_decl);
        let worker_ret_ty = worker_sir.return_type.clone();
        let param_tys: Vec<(String, Type)> = worker_sir
            .params
            .iter()
            .map(|p| (p.name.clone(), p.ty.clone()))
            .collect();

        // Build packed trampoline `__async_trampoline_<name>(__frame) -> i64/ptr`
        self.blocks.clear();
        self.current_instructions.clear();
        self.variables.clear();
        self.variable_types.clear();
        self.value_types.clear();
        let tramp_entry = self.alloc_block();
        self.current_block_id = tramp_entry;

        let frame_param_id = self.alloc_val();
        let frame_param_ty = if param_tys.is_empty() {
            Type::Int
        } else {
            Type::Class(frame_cls.clone())
        };
        self.value_types
            .insert(frame_param_id, frame_param_ty.clone());

        let mut call_args = Vec::new();
        for (idx, (p_name, p_ty)) in param_tys.iter().enumerate() {
            let loaded = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: loaded,
                ty: p_ty.clone(),
                op: Op::GetField {
                    object: frame_param_id,
                    field_name: p_name.clone(),
                    offset: idx * 8,
                },
                span: func.span,
            });
            self.value_types.insert(loaded, p_ty.clone());
            call_args.push(loaded);
        }

        if !param_tys.is_empty() {
            self.synthetic_class_sizes
                .insert(frame_cls.clone(), (param_tys.len() * 8).max(64));
            let free_res = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: free_res,
                ty: Type::Void,
                op: Op::Call {
                    func_name: "syntra_free".to_string(),
                    args: vec![frame_param_id],
                },
                span: func.span,
            });
            self.value_types.insert(free_res, Type::Void);
        }

        let worker_call_res = self.alloc_val();
        self.current_instructions.push(Instruction {
            result: worker_call_res,
            ty: worker_ret_ty.clone(),
            op: Op::Call {
                func_name: worker_name,
                args: call_args,
            },
            span: func.span,
        });
        self.value_types
            .insert(worker_call_res, worker_ret_ty.clone());

        let (tramp_ret_val, tramp_ret_ty) =
            self.marshal_trampoline_return(worker_call_res, &worker_ret_ty, func.span);

        let tramp_insts = std::mem::take(&mut self.current_instructions);
        self.blocks.push(BasicBlock {
            id: tramp_entry,
            params: Vec::new(),
            instructions: tramp_insts,
            terminator: Terminator::Return(Some(tramp_ret_val), func.span),
        });
        let tramp_sir = SirFunction {
            name: trampoline_name.clone(),
            params: vec![SirParam {
                id: frame_param_id,
                name: "__frame".to_string(),
                ty: frame_param_ty,
            }],
            return_type: tramp_ret_ty,
            blocks: std::mem::take(&mut self.blocks),
            entry_block: tramp_entry,
        };
        self.extra_functions.push(tramp_sir);

        // Build public wrapper `<name>(params...) -> Task<R>`
        self.blocks.clear();
        self.current_instructions.clear();
        self.variables.clear();
        self.variable_types.clear();
        self.value_types.clear();

        let entry_id = self.alloc_block();
        self.current_block_id = entry_id;

        let mut wrapper_params = Vec::new();
        let mut arg_vals = Vec::new();
        for (p_name, ty) in &param_tys {
            let v_id = self.alloc_val();
            wrapper_params.push(SirParam {
                id: v_id,
                name: p_name.clone(),
                ty: ty.clone(),
            });
            self.value_types.insert(v_id, ty.clone());
            arg_vals.push(v_id);
        }

        let frame_val = if arg_vals.is_empty() {
            let z = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: z,
                ty: Type::Int,
                op: Op::ConstInt(0),
                span: func.span,
            });
            self.value_types.insert(z, Type::Int);
            z
        } else {
            let frame_obj = self.alloc_val();
            let obj_ty = Type::Class(frame_cls.clone());
            self.current_instructions.push(Instruction {
                result: frame_obj,
                ty: obj_ty.clone(),
                op: Op::NewObject {
                    class_name: frame_cls,
                    domain: MemoryDomain::TracingManaged,
                    args: Vec::new(),
                },
                span: func.span,
            });
            self.value_types.insert(frame_obj, obj_ty);
            for (idx, ((p_name, _), arg_val)) in param_tys.iter().zip(arg_vals.iter()).enumerate() {
                let st = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: st,
                    ty: Type::Void,
                    op: Op::SetField {
                        object: frame_obj,
                        field_name: p_name.clone(),
                        offset: idx * 8,
                        val: *arg_val,
                    },
                    span: func.span,
                });
                self.value_types.insert(st, Type::Void);
            }
            frame_obj
        };

        let tramp_ptr = self.alloc_val();
        self.current_instructions.push(Instruction {
            result: tramp_ptr,
            ty: Type::Int,
            op: Op::FuncAddr {
                func_name: trampoline_name,
            },
            span: func.span,
        });
        self.value_types.insert(tramp_ptr, Type::Int);

        let task_val = self.alloc_val();
        let task_ty = Type::GenericInstance("Task".to_string(), vec![worker_ret_ty]);
        self.current_instructions.push(Instruction {
            result: task_val,
            ty: task_ty.clone(),
            op: Op::Call {
                func_name: "syntra_task_spawn".to_string(),
                args: vec![tramp_ptr, frame_val],
            },
            span: func.span,
        });
        self.value_types.insert(task_val, task_ty.clone());

        let insts = std::mem::take(&mut self.current_instructions);
        self.blocks.push(BasicBlock {
            id: entry_id,
            params: Vec::new(),
            instructions: insts,
            terminator: Terminator::Return(Some(task_val), func.span),
        });

        let wrapper_sir = SirFunction {
            name: func.name.clone(),
            params: wrapper_params,
            return_type: task_ty,
            blocks: std::mem::take(&mut self.blocks),
            entry_block: entry_id,
        };

        (worker_sir, wrapper_sir)
    }

    /// Returns true if the block ended with a terminator (Return)
    fn lower_block_stmts(&mut self, block: &Block) -> bool {
        let declarations = block
            .statements
            .iter()
            .filter_map(|stmt| match stmt {
                Stmt::VarDecl { name, .. } => Some(name.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        let bindings = self.snapshot_variable_bindings(declarations);
        let terminated = self.lower_block_stmts_inner(block);
        self.restore_variable_bindings(bindings);
        terminated
    }

    fn lower_block_stmts_inner(&mut self, block: &Block) -> bool {
        for stmt in &block.statements {
            match stmt {
                Stmt::VarDecl {
                    name,
                    ty,
                    init,
                    span,
                    ..
                } => {
                    let val = self.lower_expression(init);
                    let val_ty = self.value_types.get(&val).cloned();
                    let raw_var_ty = Type::from_ast(ty);
                    let mut var_ty = self.resolve_sir_type(&raw_var_ty);
                    if var_ty == Type::Unknown {
                        if let Some(ref vt @ Type::Function { .. }) = val_ty {
                            var_ty = vt.clone();
                        }
                    }

                    let is_boxed = self.boxed_vars.contains(name);
                    self.emit_init_variable_slot(name, var_ty.clone(), val, is_boxed, *span);
                    if var_ty == Type::Class("Task".to_string()) {
                        if let Some(Type::GenericInstance(tn, args)) = val_ty {
                            if tn == "Task" && !args.is_empty() {
                                self.task_value_inner_types
                                    .insert(name.clone(), args[0].clone());
                            }
                        }
                    } else {
                        self.task_value_inner_types.remove(name);
                    }
                }
                Stmt::Assignment {
                    target,
                    value,
                    span,
                } => {
                    let val = self.lower_expression(value);
                    match target {
                        Expr::Variable(name, _) => {
                            let target_slot = self.variables.get(name).copied().or_else(|| {
                                if self.parent_variable_types.contains_key(name) {
                                    self.capture_parent_var(name, *span).map(|(s, _)| s)
                                } else {
                                    None
                                }
                            });
                            if let Some(slot) = target_slot {
                                self.emit_store_variable_slot(name, slot, val, *span);
                            } else if let Some((slot_id, fty)) = self
                                .current_class
                                .as_ref()
                                .and_then(|c| {
                                    self.static_field_slots.get(&(c.clone(), name.clone()))
                                })
                                .cloned()
                            {
                                let marshaled = self.marshal_static_value(val, &fty, *span);
                                let slot_v = self.alloc_val();
                                self.current_instructions.push(Instruction {
                                    result: slot_v,
                                    ty: Type::Int,
                                    op: Op::ConstInt(slot_id),
                                    span: *span,
                                });
                                self.value_types.insert(slot_v, Type::Int);
                                let st = self.alloc_val();
                                self.current_instructions.push(Instruction {
                                    result: st,
                                    ty: Type::Void,
                                    op: Op::Call {
                                        func_name: "syntra_static_set".to_string(),
                                        args: vec![slot_v, marshaled],
                                    },
                                    span: *span,
                                });
                                self.value_types.insert(st, Type::Void);
                            } else if let Some(offset) = self
                                .current_class
                                .as_ref()
                                .and_then(|c| self.class_layouts.get(c))
                                .and_then(|l| l.fields.get(name))
                                .map(|f| f.offset)
                            {
                                if let Some(this_obj) =
                                    self.variables.get("this").copied().or_else(|| {
                                        self.capture_parent_var("this", *span).map(|(v, _)| v)
                                    })
                                {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Void,
                                        op: Op::SetField {
                                            object: this_obj,
                                            field_name: name.clone(),
                                            offset,
                                            val,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Void);
                                }
                            } else {
                                self.lowering_error(
                                    format!("Cannot assign to unresolved variable '{name}'"),
                                    *span,
                                );
                            }
                        }
                        Expr::MemberAccess { object, member, .. } => {
                            // Static field assignment: `ClassName.staticField = val` or `ns.ClassName.staticField = val`
                            if let Some((root_name, cls_name)) =
                                Self::extract_dotted_ident_chain(object)
                            {
                                if !self.variables.contains_key(&root_name)
                                    && !self.parent_variable_types.contains_key(&root_name)
                                {
                                    if let Some((slot_id, fty)) = self
                                        .static_field_slots
                                        .get(&(cls_name, member.clone()))
                                        .cloned()
                                    {
                                        let marshaled = self.marshal_static_value(val, &fty, *span);
                                        let slot_v = self.alloc_val();
                                        self.current_instructions.push(Instruction {
                                            result: slot_v,
                                            ty: Type::Int,
                                            op: Op::ConstInt(slot_id),
                                            span: *span,
                                        });
                                        self.value_types.insert(slot_v, Type::Int);
                                        let st = self.alloc_val();
                                        self.current_instructions.push(Instruction {
                                            result: st,
                                            ty: Type::Void,
                                            op: Op::Call {
                                                func_name: "syntra_static_set".to_string(),
                                                args: vec![slot_v, marshaled],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(st, Type::Void);
                                        continue;
                                    }
                                }
                            }
                            let obj_val = self.lower_expression(object);
                            let obj_cls = match self.value_types.get(&obj_val) {
                                Some(Type::Class(cls)) => Some(cls.clone()),
                                Some(Type::GenericInstance(cls, _)) => Some(cls.clone()),
                                _ => self.get_object_class(object),
                            };
                            if let Some(cls_name) = obj_cls {
                                let field_info = self
                                    .class_layouts
                                    .get(&cls_name)
                                    .and_then(|l| l.fields.get(member))
                                    .map(|f| f.offset);

                                if let Some(offset) = field_info {
                                    let check_null = !self.try_stack.is_empty()
                                        && !matches!(
                                            object.as_ref(),
                                            Expr::This(_) | Expr::Super(_)
                                        );
                                    if check_null {
                                        self.clear_native_error(*span);
                                    }
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Void,
                                        op: Op::SetField {
                                            object: obj_val,
                                            field_name: member.clone(),
                                            offset,
                                            val,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Void);
                                    if check_null {
                                        self.propagate_native_error(*span);
                                    }
                                }
                            }
                        }
                        Expr::Index { array, index, .. } => {
                            let arr_val = self.lower_expression(array);
                            let idx_val = self.lower_expression(index);
                            let is_map = match self.value_types.get(&arr_val) {
                                Some(Type::Class(c)) if c == "Map" => true,
                                Some(Type::GenericInstance(c, _)) if c == "Map" => true,
                                _ => {
                                    if let Expr::Variable(arr_name, _) = array.as_ref() {
                                        matches!(self.variable_types.get(arr_name), Some(Type::Class(c)) | Some(Type::GenericInstance(c, _)) if c == "Map")
                                    } else {
                                        false
                                    }
                                }
                            };
                            if is_map {
                                self.emit_map_set(arr_val, idx_val, val, *span);
                            } else {
                                self.clear_native_error(*span);
                                let res = self.alloc_val();
                                self.current_instructions.push(Instruction {
                                    result: res,
                                    ty: Type::Void,
                                    op: Op::SetIndex {
                                        array: arr_val,
                                        index: idx_val,
                                        val,
                                    },
                                    span: *span,
                                });
                                self.value_types.insert(res, Type::Void);
                                self.propagate_native_error(*span);
                            }
                        }
                        _ => {}
                    }
                }
                Stmt::Return { value, span } => {
                    let val = value.as_ref().map(|v| self.lower_expression(v));
                    self.emit_return_value(val, *span);
                    return true;
                }
                Stmt::Break { span } => {
                    self.emit_loop_jump(true, *span);
                    return true;
                }
                Stmt::Continue { span } => {
                    self.emit_loop_jump(false, *span);
                    return true;
                }
                Stmt::CompoundAssign {
                    op,
                    target,
                    value,
                    span,
                } => {
                    let rhs_val = self.lower_expression(value);
                    let rhs_ty = self.value_types.get(&rhs_val).cloned().unwrap_or(Type::Int);
                    let emit_bin = |this: &mut Self, lhs_val: ValueId, lhs_ty: Type| -> ValueId {
                        if lhs_ty == Type::String && *op == BinaryOp::Add {
                            let rhs_str = this.coerce_value_to_string(rhs_val, &rhs_ty, *span);
                            let res = this.alloc_val();
                            this.current_instructions.push(Instruction {
                                result: res,
                                ty: Type::String,
                                op: Op::Call {
                                    func_name: "syntra_concat_str_new".to_string(),
                                    args: vec![lhs_val, rhs_str],
                                },
                                span: *span,
                            });
                            this.value_types.insert(res, Type::String);
                            return res;
                        }
                        let (l_v, r_v, res_ty) = if lhs_ty == Type::Float || rhs_ty == Type::Float {
                            let lv = if lhs_ty == Type::Float {
                                lhs_val
                            } else {
                                let c = this.alloc_val();
                                this.current_instructions.push(Instruction {
                                    result: c,
                                    ty: Type::Float,
                                    op: Op::IntToFloat(lhs_val),
                                    span: *span,
                                });
                                this.value_types.insert(c, Type::Float);
                                c
                            };
                            let rv = if rhs_ty == Type::Float {
                                rhs_val
                            } else {
                                let c = this.alloc_val();
                                this.current_instructions.push(Instruction {
                                    result: c,
                                    ty: Type::Float,
                                    op: Op::IntToFloat(rhs_val),
                                    span: *span,
                                });
                                this.value_types.insert(c, Type::Float);
                                c
                            };
                            (lv, rv, Type::Float)
                        } else {
                            (lhs_val, rhs_val, Type::Int)
                        };
                        if matches!(op, BinaryOp::Div | BinaryOp::Mod) && res_ty == Type::Int {
                            let zero = this.alloc_val();
                            this.current_instructions.push(Instruction {
                                result: zero,
                                ty: Type::Int,
                                op: Op::ConstInt(0),
                                span: *span,
                            });
                            this.value_types.insert(zero, Type::Int);
                            let is_zero = this.alloc_val();
                            this.current_instructions.push(Instruction {
                                result: is_zero,
                                ty: Type::Bool,
                                op: Op::Binary {
                                    op: BinaryOp::EqualEqual,
                                    left: r_v,
                                    right: zero,
                                },
                                span: *span,
                            });
                            this.value_types.insert(is_zero, Type::Bool);
                            let err_bb = this.alloc_block();
                            let ok_bb = this.alloc_block();
                            let pre = std::mem::take(&mut this.current_instructions);
                            this.blocks.push(BasicBlock {
                                id: this.current_block_id,
                                params: Vec::new(),
                                instructions: pre,
                                terminator: Terminator::CondBranch {
                                    cond: is_zero,
                                    then_block: err_bb,
                                    then_args: Vec::new(),
                                    else_block: ok_bb,
                                    else_args: Vec::new(),
                                    span: *span,
                                },
                            });
                            this.current_block_id = err_bb;
                            let msg_v = this.alloc_val();
                            this.current_instructions.push(Instruction {
                                result: msg_v,
                                ty: Type::String,
                                op: Op::ConstString(if *op == BinaryOp::Div {
                                    "Division by zero".to_string()
                                } else {
                                    "Modulo by zero".to_string()
                                }),
                                span: *span,
                            });
                            this.value_types.insert(msg_v, Type::String);
                            this.emit_throw_string(msg_v, *span);
                            this.current_block_id = ok_bb;
                        }
                        let res = this.alloc_val();
                        this.current_instructions.push(Instruction {
                            result: res,
                            ty: res_ty.clone(),
                            op: Op::Binary {
                                op: *op,
                                left: l_v,
                                right: r_v,
                            },
                            span: *span,
                        });
                        this.value_types.insert(res, res_ty);
                        res
                    };

                    match target {
                        Expr::Variable(name, _) => {
                            let target_slot = self.variables.get(name).copied().or_else(|| {
                                if self.parent_variable_types.contains_key(name) {
                                    self.capture_parent_var(name, *span).map(|(s, _)| s)
                                } else {
                                    None
                                }
                            });
                            if let Some(slot) = target_slot {
                                let var_ty =
                                    self.variable_types.get(name).cloned().unwrap_or(Type::Int);
                                let cur =
                                    self.emit_load_variable_slot(name, slot, var_ty.clone(), *span);
                                let next = emit_bin(self, cur, var_ty);
                                self.emit_store_variable_slot(name, slot, next, *span);
                            }
                        }
                        Expr::MemberAccess { object, member, .. } => {
                            if let Expr::Variable(cls_name, _) = object.as_ref() {
                                if !self.variables.contains_key(cls_name)
                                    && !self.parent_variable_types.contains_key(cls_name)
                                {
                                    if let Some((slot_id, fty)) = self
                                        .static_field_slots
                                        .get(&(cls_name.clone(), member.clone()))
                                        .cloned()
                                    {
                                        let slot_v = self.alloc_val();
                                        self.current_instructions.push(Instruction {
                                            result: slot_v,
                                            ty: Type::Int,
                                            op: Op::ConstInt(slot_id),
                                            span: *span,
                                        });
                                        self.value_types.insert(slot_v, Type::Int);
                                        let raw_cur = self.alloc_val();
                                        let raw_ty = if matches!(fty, Type::Float | Type::Bool) {
                                            Type::Int
                                        } else {
                                            fty.clone()
                                        };
                                        self.current_instructions.push(Instruction {
                                            result: raw_cur,
                                            ty: raw_ty.clone(),
                                            op: Op::Call {
                                                func_name: "syntra_static_get".to_string(),
                                                args: vec![slot_v],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(raw_cur, raw_ty);
                                        let cur = self.unmarshal_static_value(raw_cur, &fty, *span);
                                        let next = emit_bin(self, cur, fty.clone());
                                        let marshaled =
                                            self.marshal_static_value(next, &fty, *span);
                                        let st = self.alloc_val();
                                        self.current_instructions.push(Instruction {
                                            result: st,
                                            ty: Type::Void,
                                            op: Op::Call {
                                                func_name: "syntra_static_set".to_string(),
                                                args: vec![slot_v, marshaled],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(st, Type::Void);
                                        continue;
                                    }
                                }
                            }
                            let obj_val = self.lower_expression(object);
                            if let Some(cls_name) = self.get_object_class(object).or_else(|| {
                                match self.value_types.get(&obj_val) {
                                    Some(Type::Class(c)) | Some(Type::GenericInstance(c, _)) => {
                                        Some(c.clone())
                                    }
                                    _ => None,
                                }
                            }) {
                                if let Some((offset, fty)) = self
                                    .class_layouts
                                    .get(&cls_name)
                                    .and_then(|l| l.fields.get(member))
                                    .map(|f| (f.offset, f.ty.clone()))
                                {
                                    let check_null = !self.try_stack.is_empty()
                                        && !matches!(
                                            object.as_ref(),
                                            Expr::This(_) | Expr::Super(_)
                                        );
                                    if check_null {
                                        self.clear_native_error(*span);
                                    }
                                    let cur = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: cur,
                                        ty: fty.clone(),
                                        op: Op::GetField {
                                            object: obj_val,
                                            field_name: member.clone(),
                                            offset,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(cur, fty.clone());
                                    if check_null {
                                        self.propagate_native_error(*span);
                                    }
                                    let next = emit_bin(self, cur, fty);
                                    let st = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: st,
                                        ty: Type::Void,
                                        op: Op::SetField {
                                            object: obj_val,
                                            field_name: member.clone(),
                                            offset,
                                            val: next,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(st, Type::Void);
                                }
                            }
                        }
                        Expr::Index { array, index, .. } => {
                            let arr_val = self.lower_expression(array);
                            let idx_val = self.lower_expression(index);
                            let elem_ty = match self.value_types.get(&arr_val) {
                                Some(Type::Array(inner)) => (**inner).clone(),
                                _ => Type::Int,
                            };
                            self.clear_native_error(*span);
                            let cur = self.alloc_val();
                            self.current_instructions.push(Instruction {
                                result: cur,
                                ty: elem_ty.clone(),
                                op: Op::GetIndex {
                                    array: arr_val,
                                    index: idx_val,
                                },
                                span: *span,
                            });
                            self.value_types.insert(cur, elem_ty.clone());
                            self.propagate_native_error(*span);
                            let next = emit_bin(self, cur, elem_ty);
                            self.clear_native_error(*span);
                            let st = self.alloc_val();
                            self.current_instructions.push(Instruction {
                                result: st,
                                ty: Type::Void,
                                op: Op::SetIndex {
                                    array: arr_val,
                                    index: idx_val,
                                    val: next,
                                },
                                span: *span,
                            });
                            self.value_types.insert(st, Type::Void);
                            self.propagate_native_error(*span);
                        }
                        _ => {}
                    }
                }
                Stmt::Expr { expr, .. } => {
                    self.lower_expression(expr);
                }
                Stmt::If {
                    condition,
                    then_branch,
                    else_branch,
                    span,
                } => {
                    let cond_val = self.lower_expression(condition);
                    let then_bb = self.alloc_block();
                    let else_bb = self.alloc_block();
                    let merge_bb = self.alloc_block();

                    let has_else = else_branch.is_some();
                    let else_target = if has_else { else_bb } else { merge_bb };

                    // Current block -> CondBranch
                    let insts = std::mem::take(&mut self.current_instructions);
                    self.blocks.push(BasicBlock {
                        id: self.current_block_id,
                        params: Vec::new(),
                        instructions: insts,
                        terminator: Terminator::CondBranch {
                            cond: cond_val,
                            then_block: then_bb,
                            then_args: Vec::new(),
                            else_block: else_target,
                            else_args: Vec::new(),
                            span: *span,
                        },
                    });

                    // Then block
                    self.current_block_id = then_bb;
                    let then_term = self.lower_block_stmts(then_branch);
                    if !then_term {
                        let then_insts = std::mem::take(&mut self.current_instructions);
                        self.blocks.push(BasicBlock {
                            id: self.current_block_id,
                            params: Vec::new(),
                            instructions: then_insts,
                            terminator: Terminator::Branch(merge_bb, Vec::new(), *span),
                        });
                    }

                    // Else block
                    let mut else_term = false;
                    if let Some(eb) = else_branch {
                        self.current_block_id = else_bb;
                        else_term = self.lower_block_stmts(eb);
                        if !else_term {
                            let else_insts = std::mem::take(&mut self.current_instructions);
                            self.blocks.push(BasicBlock {
                                id: self.current_block_id,
                                params: Vec::new(),
                                instructions: else_insts,
                                terminator: Terminator::Branch(merge_bb, Vec::new(), *span),
                            });
                        }
                    }

                    if then_term && else_term {
                        // Both branches returned, execution won't reach merge_bb
                        return true;
                    }

                    self.current_block_id = merge_bb;
                }
                Stmt::While {
                    condition,
                    body,
                    span,
                } => {
                    let header_bb = self.alloc_block();
                    let body_bb = self.alloc_block();
                    let exit_bb = self.alloc_block();

                    let insts = std::mem::take(&mut self.current_instructions);
                    self.blocks.push(BasicBlock {
                        id: self.current_block_id,
                        params: Vec::new(),
                        instructions: insts,
                        terminator: Terminator::Branch(header_bb, Vec::new(), *span),
                    });

                    self.current_block_id = header_bb;
                    let cond_val = self.lower_expression(condition);
                    let header_insts = std::mem::take(&mut self.current_instructions);
                    self.blocks.push(BasicBlock {
                        id: self.current_block_id,
                        params: Vec::new(),
                        instructions: header_insts,
                        terminator: Terminator::CondBranch {
                            cond: cond_val,
                            then_block: body_bb,
                            then_args: Vec::new(),
                            else_block: exit_bb,
                            else_args: Vec::new(),
                            span: *span,
                        },
                    });

                    self.current_block_id = body_bb;
                    self.loop_stack.push(LoopTarget {
                        break_bb: exit_bb,
                        continue_bb: header_bb,
                        used_continue: false,
                    });
                    let body_term = self.lower_block_stmts(body);
                    self.loop_stack.pop();
                    if !body_term {
                        let body_insts = std::mem::take(&mut self.current_instructions);
                        self.blocks.push(BasicBlock {
                            id: self.current_block_id,
                            params: Vec::new(),
                            instructions: body_insts,
                            terminator: Terminator::Branch(header_bb, Vec::new(), *span),
                        });
                    }

                    self.current_block_id = exit_bb;
                }
                Stmt::For {
                    init,
                    condition,
                    update,
                    body,
                    span,
                } => {
                    let loop_declarations = init
                        .as_ref()
                        .and_then(|stmt| match stmt.as_ref() {
                            Stmt::VarDecl { name, .. } => Some(vec![name.clone()]),
                            _ => None,
                        })
                        .unwrap_or_default();
                    let loop_bindings = self.snapshot_variable_bindings(loop_declarations);
                    if let Some(i) = init {
                        self.lower_block_stmts_inner(&Block {
                            statements: vec![*i.clone()],
                            span: *span,
                        });
                    }

                    let header_bb = self.alloc_block();
                    let body_bb = self.alloc_block();
                    let update_bb = self.alloc_block();
                    let exit_bb = self.alloc_block();

                    let insts = std::mem::take(&mut self.current_instructions);
                    self.blocks.push(BasicBlock {
                        id: self.current_block_id,
                        params: Vec::new(),
                        instructions: insts,
                        terminator: Terminator::Branch(header_bb, Vec::new(), *span),
                    });

                    self.current_block_id = header_bb;
                    let cond_val = if let Some(c) = condition {
                        self.lower_expression(c)
                    } else {
                        let b_val = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: b_val,
                            ty: Type::Bool,
                            op: Op::ConstBool(true),
                            span: *span,
                        });
                        self.value_types.insert(b_val, Type::Bool);
                        b_val
                    };

                    let header_insts = std::mem::take(&mut self.current_instructions);
                    self.blocks.push(BasicBlock {
                        id: self.current_block_id,
                        params: Vec::new(),
                        instructions: header_insts,
                        terminator: Terminator::CondBranch {
                            cond: cond_val,
                            then_block: body_bb,
                            then_args: Vec::new(),
                            else_block: exit_bb,
                            else_args: Vec::new(),
                            span: *span,
                        },
                    });

                    self.current_block_id = body_bb;
                    self.loop_stack.push(LoopTarget {
                        break_bb: exit_bb,
                        continue_bb: update_bb,
                        used_continue: false,
                    });
                    let body_term = self.lower_block_stmts(body);
                    let loop_target = self.loop_stack.pop().unwrap();
                    if !body_term {
                        let body_insts = std::mem::take(&mut self.current_instructions);
                        self.blocks.push(BasicBlock {
                            id: self.current_block_id,
                            params: Vec::new(),
                            instructions: body_insts,
                            terminator: Terminator::Branch(update_bb, Vec::new(), *span),
                        });
                    }

                    if !body_term || loop_target.used_continue {
                        self.current_block_id = update_bb;
                        if let Some(u) = update {
                            self.lower_block_stmts(&Block {
                                statements: vec![*u.clone()],
                                span: *span,
                            });
                        }
                        let upd_insts = std::mem::take(&mut self.current_instructions);
                        self.blocks.push(BasicBlock {
                            id: self.current_block_id,
                            params: Vec::new(),
                            instructions: upd_insts,
                            terminator: Terminator::Branch(header_bb, Vec::new(), *span),
                        });
                    }

                    self.current_block_id = exit_bb;
                    self.restore_variable_bindings(loop_bindings);
                }
                Stmt::ForIn {
                    item_name,
                    iterable,
                    body,
                    span,
                } => {
                    let item_bindings = self.snapshot_variable_bindings(vec![item_name.clone()]);
                    let iter_val = self.lower_expression(iterable);
                    let iter_ty = self
                        .value_types
                        .get(&iter_val)
                        .cloned()
                        .or_else(|| self.get_object_type(iterable))
                        .unwrap_or(Type::Unknown);
                    let string_iter = iter_ty == Type::String;
                    let elem_ty = match &iter_ty {
                        Type::Array(inner) => (**inner).clone(),
                        Type::String => Type::String,
                        _ => Type::Int,
                    };

                    // For strings, split once in O(N) via `syntra_str_to_chars` instead of O(N^2) `char_at`.
                    let actual_iter_val = if string_iter {
                        let chars_arr = self.alloc_val();
                        let chars_ty = Type::Array(Box::new(Type::String));
                        self.current_instructions.push(Instruction {
                            result: chars_arr,
                            ty: chars_ty.clone(),
                            op: Op::Call {
                                func_name: "syntra_str_to_chars".to_string(),
                                args: vec![iter_val],
                            },
                            span: *span,
                        });
                        self.value_types.insert(chars_arr, chars_ty);
                        chars_arr
                    } else {
                        iter_val
                    };

                    let len_val = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: len_val,
                        ty: Type::Int,
                        op: Op::ArrayLength {
                            array: actual_iter_val,
                        },
                        span: *span,
                    });
                    self.value_types.insert(len_val, Type::Int);

                    let idx_slot = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: idx_slot,
                        ty: Type::Int,
                        op: Op::Alloc {
                            domain: MemoryDomain::Stack,
                            ty: Type::Int,
                        },
                        span: *span,
                    });
                    self.value_types.insert(idx_slot, Type::Int);

                    // Hoist item_slot allocation out of the loop body!
                    let item_slot = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: item_slot,
                        ty: elem_ty.clone(),
                        op: Op::Alloc {
                            domain: MemoryDomain::Stack,
                            ty: elem_ty.clone(),
                        },
                        span: *span,
                    });
                    self.value_types.insert(item_slot, elem_ty.clone());

                    let zero_val = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: zero_val,
                        ty: Type::Int,
                        op: Op::ConstInt(0),
                        span: *span,
                    });
                    self.value_types.insert(zero_val, Type::Int);

                    let store_zero = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: store_zero,
                        ty: Type::Void,
                        op: Op::Store {
                            ptr: idx_slot,
                            val: zero_val,
                        },
                        span: *span,
                    });
                    self.value_types.insert(store_zero, Type::Void);

                    let header_bb = self.alloc_block();
                    let body_bb = self.alloc_block();
                    let exit_bb = self.alloc_block();

                    let insts = std::mem::take(&mut self.current_instructions);
                    self.blocks.push(BasicBlock {
                        id: self.current_block_id,
                        params: Vec::new(),
                        instructions: insts,
                        terminator: Terminator::Branch(header_bb, Vec::new(), *span),
                    });

                    self.current_block_id = header_bb;
                    let curr_idx = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: curr_idx,
                        ty: Type::Int,
                        op: Op::Load { ptr: idx_slot },
                        span: *span,
                    });
                    self.value_types.insert(curr_idx, Type::Int);

                    let cond_val = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: cond_val,
                        ty: Type::Bool,
                        op: Op::Binary {
                            op: BinaryOp::Less,
                            left: curr_idx,
                            right: len_val,
                        },
                        span: *span,
                    });
                    self.value_types.insert(cond_val, Type::Bool);

                    let header_insts = std::mem::take(&mut self.current_instructions);
                    self.blocks.push(BasicBlock {
                        id: header_bb,
                        params: Vec::new(),
                        instructions: header_insts,
                        terminator: Terminator::CondBranch {
                            cond: cond_val,
                            then_block: body_bb,
                            then_args: Vec::new(),
                            else_block: exit_bb,
                            else_args: Vec::new(),
                            span: *span,
                        },
                    });

                    self.current_block_id = body_bb;
                    let elem_val = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: elem_val,
                        ty: elem_ty.clone(),
                        op: Op::GetIndex {
                            array: actual_iter_val,
                            index: curr_idx,
                        },
                        span: *span,
                    });
                    self.value_types.insert(elem_val, elem_ty.clone());

                    let store_item = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: store_item,
                        ty: Type::Void,
                        op: Op::Store {
                            ptr: item_slot,
                            val: elem_val,
                        },
                        span: *span,
                    });
                    self.value_types.insert(store_item, Type::Void);

                    self.variables.insert(item_name.clone(), item_slot);
                    self.variable_types.insert(item_name.clone(), elem_ty);
                    self.boxed_vars.remove(item_name);

                    let step_bb = self.alloc_block();
                    self.loop_stack.push(LoopTarget {
                        break_bb: exit_bb,
                        continue_bb: step_bb,
                        used_continue: false,
                    });
                    let body_term = self.lower_block_stmts(body);
                    let forin_target = self.loop_stack.pop().unwrap();
                    if !body_term {
                        let body_insts = std::mem::take(&mut self.current_instructions);
                        self.blocks.push(BasicBlock {
                            id: self.current_block_id,
                            params: Vec::new(),
                            instructions: body_insts,
                            terminator: Terminator::Branch(step_bb, Vec::new(), *span),
                        });
                    }

                    if !body_term || forin_target.used_continue {
                        self.current_block_id = step_bb;
                        let one_val = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: one_val,
                            ty: Type::Int,
                            op: Op::ConstInt(1),
                            span: *span,
                        });
                        self.value_types.insert(one_val, Type::Int);

                        let loop_idx = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: loop_idx,
                            ty: Type::Int,
                            op: Op::Load { ptr: idx_slot },
                            span: *span,
                        });
                        self.value_types.insert(loop_idx, Type::Int);

                        let next_idx = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: next_idx,
                            ty: Type::Int,
                            op: Op::Binary {
                                op: BinaryOp::Add,
                                left: loop_idx,
                                right: one_val,
                            },
                            span: *span,
                        });
                        self.value_types.insert(next_idx, Type::Int);

                        let store_next = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: store_next,
                            ty: Type::Void,
                            op: Op::Store {
                                ptr: idx_slot,
                                val: next_idx,
                            },
                            span: *span,
                        });
                        self.value_types.insert(store_next, Type::Void);

                        let step_insts = std::mem::take(&mut self.current_instructions);
                        self.blocks.push(BasicBlock {
                            id: self.current_block_id,
                            params: Vec::new(),
                            instructions: step_insts,
                            terminator: Terminator::Branch(header_bb, Vec::new(), *span),
                        });
                    }

                    self.current_block_id = exit_bb;
                    self.restore_variable_bindings(item_bindings);
                }
                Stmt::Throw { expr, span } => {
                    let val = self.lower_expression(expr);
                    let val_ty = self.value_types.get(&val).cloned().unwrap_or(Type::String);
                    let str_val = if val_ty == Type::String {
                        val
                    } else if val_ty == Type::Int {
                        let res = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: res,
                            ty: Type::String,
                            op: Op::Call {
                                func_name: "syntra_int_to_str".to_string(),
                                args: vec![val],
                            },
                            span: *span,
                        });
                        self.value_types.insert(res, Type::String);
                        res
                    } else if val_ty == Type::Float {
                        let res = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: res,
                            ty: Type::String,
                            op: Op::Call {
                                func_name: "syntra_float_to_str".to_string(),
                                args: vec![val],
                            },
                            span: *span,
                        });
                        self.value_types.insert(res, Type::String);
                        res
                    } else if val_ty == Type::Bool {
                        let res = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: res,
                            ty: Type::String,
                            op: Op::Call {
                                func_name: "syntra_bool_to_str".to_string(),
                                args: vec![val],
                            },
                            span: *span,
                        });
                        self.value_types.insert(res, Type::String);
                        res
                    } else {
                        val
                    };

                    self.emit_throw_string(str_val, *span);
                    return true;
                }
                Stmt::TryCatch {
                    try_block,
                    catch_param,
                    catch_type: _,
                    catch_block,
                    finally_block,
                    span,
                } => {
                    if let Some(fb) = finally_block {
                        let exit_kind_slot = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: exit_kind_slot,
                            ty: Type::Int,
                            op: Op::Alloc {
                                domain: MemoryDomain::Stack,
                                ty: Type::Int,
                            },
                            span: *span,
                        });
                        self.value_types.insert(exit_kind_slot, Type::Int);

                        let zero = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: zero,
                            ty: Type::Int,
                            op: Op::ConstInt(0),
                            span: *span,
                        });
                        self.value_types.insert(zero, Type::Int);

                        let st_zero = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: st_zero,
                            ty: Type::Void,
                            op: Op::Store {
                                ptr: exit_kind_slot,
                                val: zero,
                            },
                            span: *span,
                        });
                        self.value_types.insert(st_zero, Type::Void);

                        let ret_val_slot =
                            if let Some(inline_target) = self.inline_return_stack.last() {
                                inline_target.ret_slot
                            } else if self.current_return_type != Type::Void {
                                let slot = self.alloc_val();
                                let r_ty = self.current_return_type.clone();
                                self.current_instructions.push(Instruction {
                                    result: slot,
                                    ty: r_ty.clone(),
                                    op: Op::Alloc {
                                        domain: MemoryDomain::Stack,
                                        ty: r_ty.clone(),
                                    },
                                    span: *span,
                                });
                                self.value_types.insert(slot, r_ty);
                                Some(slot)
                            } else {
                                None
                            };

                        let pending_err_slot = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: pending_err_slot,
                            ty: Type::String,
                            op: Op::Alloc {
                                domain: MemoryDomain::Stack,
                                ty: Type::String,
                            },
                            span: *span,
                        });
                        self.value_types.insert(pending_err_slot, Type::String);

                        let empty_err = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: empty_err,
                            ty: Type::String,
                            op: Op::ConstString(String::new()),
                            span: *span,
                        });
                        self.value_types.insert(empty_err, Type::String);

                        let st_err = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: st_err,
                            ty: Type::Void,
                            op: Op::Store {
                                ptr: pending_err_slot,
                                val: empty_err,
                            },
                            span: *span,
                        });
                        self.value_types.insert(st_err, Type::Void);

                        let try_bb = self.alloc_block();
                        let catch_bb = self.alloc_block();
                        let unhandled_err_bb = self.alloc_block();
                        let finally_bb = self.alloc_block();
                        let after_bb = self.alloc_block();

                        let pre_insts = std::mem::take(&mut self.current_instructions);
                        self.blocks.push(BasicBlock {
                            id: self.current_block_id,
                            params: Vec::new(),
                            instructions: pre_insts,
                            terminator: Terminator::Branch(try_bb, Vec::new(), *span),
                        });

                        self.finally_stack.push(FinallyFrame {
                            finally_bb,
                            exit_kind_slot,
                            ret_val_slot,
                            inline_depth: self.inline_return_stack.len(),
                            loop_depth: self.loop_stack.len(),
                            used_for_return: false,
                            used_for_break: false,
                            used_for_continue: false,
                        });

                        self.current_block_id = try_bb;
                        self.try_stack.push(TryContext {
                            catch_block: if catch_block.is_some() {
                                catch_bb
                            } else {
                                unhandled_err_bb
                            },
                            used: false,
                        });
                        let try_terminated = self.lower_block_stmts(try_block);
                        let try_ctx = self.try_stack.pop().unwrap();

                        if !try_terminated {
                            let insts = std::mem::take(&mut self.current_instructions);
                            self.blocks.push(BasicBlock {
                                id: self.current_block_id,
                                params: Vec::new(),
                                instructions: insts,
                                terminator: Terminator::Branch(finally_bb, Vec::new(), *span),
                            });
                        }

                        let mut unhandled_err_used = catch_block.is_none() && try_ctx.used;
                        let mut catch_emitted = false;
                        let mut catch_terminated = false;

                        if let Some(cb) = catch_block {
                            if try_ctx.used {
                                catch_emitted = true;
                                self.current_block_id = catch_bb;
                                let catch_bindings = self.snapshot_variable_bindings(
                                    catch_param.iter().cloned().collect::<Vec<_>>(),
                                );
                                if let Some(cp) = catch_param {
                                    let err_val = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: err_val,
                                        ty: Type::String,
                                        op: Op::Call {
                                            func_name: "syntra_get_error".to_string(),
                                            args: Vec::new(),
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(err_val, Type::String);

                                    let slot = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: slot,
                                        ty: Type::String,
                                        op: Op::Alloc {
                                            domain: MemoryDomain::Stack,
                                            ty: Type::String,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(slot, Type::String);

                                    let store_res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: store_res,
                                        ty: Type::Void,
                                        op: Op::Store {
                                            ptr: slot,
                                            val: err_val,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(store_res, Type::Void);

                                    self.variables.insert(cp.clone(), slot);
                                    self.variable_types.insert(cp.clone(), Type::String);
                                    self.boxed_vars.remove(cp);
                                }

                                self.clear_native_error(*span);

                                self.try_stack.push(TryContext {
                                    catch_block: unhandled_err_bb,
                                    used: false,
                                });
                                catch_terminated = self.lower_block_stmts(cb);
                                let catch_err_ctx = self.try_stack.pop().unwrap();
                                if catch_err_ctx.used {
                                    unhandled_err_used = true;
                                }

                                if !catch_terminated {
                                    let insts = std::mem::take(&mut self.current_instructions);
                                    self.blocks.push(BasicBlock {
                                        id: self.current_block_id,
                                        params: Vec::new(),
                                        instructions: insts,
                                        terminator: Terminator::Branch(
                                            finally_bb,
                                            Vec::new(),
                                            *span,
                                        ),
                                    });
                                }
                                self.restore_variable_bindings(catch_bindings);
                            }
                        }

                        let fin_frame = self.finally_stack.pop().unwrap();

                        if unhandled_err_used {
                            self.current_block_id = unhandled_err_bb;
                            let err_msg = self.alloc_val();
                            self.current_instructions.push(Instruction {
                                result: err_msg,
                                ty: Type::String,
                                op: Op::Call {
                                    func_name: "syntra_get_error".to_string(),
                                    args: Vec::new(),
                                },
                                span: *span,
                            });
                            self.value_types.insert(err_msg, Type::String);

                            let st_msg = self.alloc_val();
                            self.current_instructions.push(Instruction {
                                result: st_msg,
                                ty: Type::Void,
                                op: Op::Store {
                                    ptr: pending_err_slot,
                                    val: err_msg,
                                },
                                span: *span,
                            });
                            self.value_types.insert(st_msg, Type::Void);

                            self.clear_native_error(*span);

                            let two = self.alloc_val();
                            self.current_instructions.push(Instruction {
                                result: two,
                                ty: Type::Int,
                                op: Op::ConstInt(2),
                                span: *span,
                            });
                            self.value_types.insert(two, Type::Int);

                            let st_two = self.alloc_val();
                            self.current_instructions.push(Instruction {
                                result: st_two,
                                ty: Type::Void,
                                op: Op::Store {
                                    ptr: exit_kind_slot,
                                    val: two,
                                },
                                span: *span,
                            });
                            self.value_types.insert(st_two, Type::Void);

                            let err_insts = std::mem::take(&mut self.current_instructions);
                            self.blocks.push(BasicBlock {
                                id: unhandled_err_bb,
                                params: Vec::new(),
                                instructions: err_insts,
                                terminator: Terminator::Branch(finally_bb, Vec::new(), *span),
                            });
                        }

                        self.current_block_id = finally_bb;
                        let fin_terminated = self.lower_block_stmts(fb);
                        if fin_terminated {
                            return true;
                        }

                        let normal_can_reach =
                            !try_terminated || (catch_emitted && !catch_terminated);
                        let emit_resume_ret = |this: &mut Self| {
                            let loaded_opt = if let Some(slot) = fin_frame.ret_val_slot {
                                let load_ty =
                                    if let Some(inline_t) = this.inline_return_stack.last() {
                                        inline_t.ret_ty.clone().unwrap_or(Type::Int)
                                    } else {
                                        this.current_return_type.clone()
                                    };
                                let loaded = this.alloc_val();
                                this.current_instructions.push(Instruction {
                                    result: loaded,
                                    ty: load_ty.clone(),
                                    op: Op::Load { ptr: slot },
                                    span: *span,
                                });
                                this.value_types.insert(loaded, load_ty);
                                Some(loaded)
                            } else {
                                None
                            };
                            this.emit_return_value(loaded_opt, *span);
                        };
                        let emit_resume_err = |this: &mut Self| {
                            let loaded_err = this.alloc_val();
                            this.current_instructions.push(Instruction {
                                result: loaded_err,
                                ty: Type::String,
                                op: Op::Load {
                                    ptr: pending_err_slot,
                                },
                                span: *span,
                            });
                            this.value_types.insert(loaded_err, Type::String);
                            this.emit_throw_string(loaded_err, *span);
                        };

                        let mut active_exits: Vec<i64> = Vec::new();
                        if fin_frame.used_for_return {
                            active_exits.push(1);
                        }
                        if unhandled_err_used {
                            active_exits.push(2);
                        }
                        if fin_frame.used_for_break {
                            active_exits.push(3);
                        }
                        if fin_frame.used_for_continue {
                            active_exits.push(4);
                        }

                        let emit_exit_action = |this: &mut Self, kind: i64| match kind {
                            1 => emit_resume_ret(this),
                            2 => emit_resume_err(this),
                            3 => this.emit_loop_jump(true, *span),
                            4 => this.emit_loop_jump(false, *span),
                            _ => {}
                        };

                        if active_exits.is_empty() {
                            let insts = std::mem::take(&mut self.current_instructions);
                            self.blocks.push(BasicBlock {
                                id: self.current_block_id,
                                params: Vec::new(),
                                instructions: insts,
                                terminator: Terminator::Branch(after_bb, Vec::new(), *span),
                            });
                            self.current_block_id = after_bb;
                        } else if !normal_can_reach && active_exits.len() == 1 {
                            emit_exit_action(self, active_exits[0]);
                            return true;
                        } else {
                            let kind_val = self.alloc_val();
                            self.current_instructions.push(Instruction {
                                result: kind_val,
                                ty: Type::Int,
                                op: Op::Load {
                                    ptr: exit_kind_slot,
                                },
                                span: *span,
                            });
                            self.value_types.insert(kind_val, Type::Int);

                            let mut resume_bbs = Vec::with_capacity(active_exits.len());
                            for (idx, &k) in active_exits.iter().enumerate() {
                                let is_last_and_no_normal =
                                    !normal_can_reach && idx + 1 == active_exits.len();
                                if is_last_and_no_normal {
                                    emit_exit_action(self, k);
                                    break;
                                }
                                let k_const = self.alloc_val();
                                self.current_instructions.push(Instruction {
                                    result: k_const,
                                    ty: Type::Int,
                                    op: Op::ConstInt(k),
                                    span: *span,
                                });
                                self.value_types.insert(k_const, Type::Int);
                                let is_k = self.alloc_val();
                                self.current_instructions.push(Instruction {
                                    result: is_k,
                                    ty: Type::Bool,
                                    op: Op::Binary {
                                        op: BinaryOp::EqualEqual,
                                        left: kind_val,
                                        right: k_const,
                                    },
                                    span: *span,
                                });
                                self.value_types.insert(is_k, Type::Bool);

                                let resume_bb = self.alloc_block();
                                let next_bb = if idx + 1 == active_exits.len() {
                                    after_bb
                                } else {
                                    self.alloc_block()
                                };
                                let insts = std::mem::take(&mut self.current_instructions);
                                self.blocks.push(BasicBlock {
                                    id: self.current_block_id,
                                    params: Vec::new(),
                                    instructions: insts,
                                    terminator: Terminator::CondBranch {
                                        cond: is_k,
                                        then_block: resume_bb,
                                        then_args: Vec::new(),
                                        else_block: next_bb,
                                        else_args: Vec::new(),
                                        span: *span,
                                    },
                                });
                                resume_bbs.push((resume_bb, k));
                                self.current_block_id = next_bb;
                            }
                            for (resume_bb, k) in resume_bbs {
                                self.current_block_id = resume_bb;
                                emit_exit_action(self, k);
                            }
                            if !normal_can_reach {
                                return true;
                            }
                            self.current_block_id = after_bb;
                        }
                    } else {
                        let try_bb = self.alloc_block();
                        let catch_bb = self.alloc_block();
                        let after_bb = self.alloc_block();

                        let catch_target = if catch_block.is_some() {
                            catch_bb
                        } else {
                            after_bb
                        };

                        let insts = std::mem::take(&mut self.current_instructions);
                        self.blocks.push(BasicBlock {
                            id: self.current_block_id,
                            params: Vec::new(),
                            instructions: insts,
                            terminator: Terminator::Branch(try_bb, Vec::new(), *span),
                        });

                        self.current_block_id = try_bb;
                        self.try_stack.push(TryContext {
                            catch_block: catch_target,
                            used: false,
                        });
                        let try_terminated = self.lower_block_stmts(try_block);
                        let try_ctx = self.try_stack.pop().unwrap();

                        if !try_terminated {
                            let insts = std::mem::take(&mut self.current_instructions);
                            self.blocks.push(BasicBlock {
                                id: self.current_block_id,
                                params: Vec::new(),
                                instructions: insts,
                                terminator: Terminator::Branch(after_bb, Vec::new(), *span),
                            });
                        }

                        let mut catch_emitted = false;
                        let mut catch_terminated = false;
                        if let Some(cb) = catch_block {
                            if try_ctx.used {
                                catch_emitted = true;
                                self.current_block_id = catch_bb;
                                let catch_bindings = self.snapshot_variable_bindings(
                                    catch_param.iter().cloned().collect::<Vec<_>>(),
                                );
                                if let Some(cp) = catch_param {
                                    let err_val = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: err_val,
                                        ty: Type::String,
                                        op: Op::Call {
                                            func_name: "syntra_get_error".to_string(),
                                            args: Vec::new(),
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(err_val, Type::String);

                                    let slot = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: slot,
                                        ty: Type::String,
                                        op: Op::Alloc {
                                            domain: MemoryDomain::Stack,
                                            ty: Type::String,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(slot, Type::String);

                                    let store_res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: store_res,
                                        ty: Type::Void,
                                        op: Op::Store {
                                            ptr: slot,
                                            val: err_val,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(store_res, Type::Void);

                                    self.variables.insert(cp.clone(), slot);
                                    self.variable_types.insert(cp.clone(), Type::String);
                                    self.boxed_vars.remove(cp);
                                }

                                self.clear_native_error(*span);

                                catch_terminated = self.lower_block_stmts(cb);
                                if !catch_terminated {
                                    let insts = std::mem::take(&mut self.current_instructions);
                                    self.blocks.push(BasicBlock {
                                        id: self.current_block_id,
                                        params: Vec::new(),
                                        instructions: insts,
                                        terminator: Terminator::Branch(after_bb, Vec::new(), *span),
                                    });
                                }
                                self.restore_variable_bindings(catch_bindings);
                            }
                        }

                        let after_reachable = !try_terminated
                            || (catch_block.is_none() && try_ctx.used)
                            || (catch_emitted && !catch_terminated);
                        if !after_reachable {
                            return true;
                        }
                        self.current_block_id = after_bb;
                    }
                }
            }
        }
        false
    }

    fn snapshot_variable_bindings(
        &self,
        names: impl IntoIterator<Item = String>,
    ) -> Vec<(String, Option<ValueId>, Option<Type>, bool)> {
        names
            .into_iter()
            .map(|name| {
                let value = self.variables.get(&name).copied();
                let ty = self.variable_types.get(&name).cloned();
                let boxed = self.boxed_vars.contains(&name);
                (name, value, ty, boxed)
            })
            .collect()
    }

    fn restore_variable_bindings(
        &mut self,
        bindings: Vec<(String, Option<ValueId>, Option<Type>, bool)>,
    ) {
        for (name, value, ty, boxed) in bindings {
            if let Some(value) = value {
                self.variables.insert(name.clone(), value);
            } else {
                self.variables.remove(&name);
            }
            if boxed {
                self.boxed_vars.insert(name.clone());
            } else {
                self.boxed_vars.remove(&name);
            }
            if let Some(ty) = ty {
                self.variable_types.insert(name, ty);
            } else {
                self.variable_types.remove(&name);
            }
        }
    }

    fn get_object_type(&self, expr: &Expr) -> Option<Type> {
        match expr {
            Expr::This(_) => self.current_class.as_ref().map(|c| Type::Class(c.clone())),
            Expr::Variable(name, _) => self
                .variable_types
                .get(name)
                .cloned()
                .or_else(|| self.parent_variable_types.get(name).cloned()),
            Expr::New {
                class_name,
                generic_args,
                ..
            } => {
                if !generic_args.is_empty() {
                    let raw = Type::GenericInstance(
                        class_name.clone(),
                        generic_args.iter().map(Type::from_ast).collect(),
                    );
                    Some(self.peek_resolved_type(&raw))
                } else {
                    Some(self.peek_resolved_type(&Type::Class(class_name.clone())))
                }
            }
            Expr::Index { array, .. } => {
                if let Some(Type::Array(inner)) = self.get_object_type(array) {
                    return Some((*inner).clone());
                }
                if let Expr::Variable(name, _) = array.as_ref() {
                    if let Some(Type::Array(inner)) = self
                        .variable_types
                        .get(name)
                        .or_else(|| self.parent_variable_types.get(name))
                    {
                        return Some((**inner).clone());
                    }
                }
                None
            }
            Expr::MemberAccess { object, member, .. } => {
                if let Some(parent_cls) = self.get_object_class(object) {
                    if let Some(layout) = self.class_layouts.get(&parent_cls) {
                        if let Some(field) = layout.fields.get(member) {
                            return Some(field.ty.clone());
                        }
                    }
                }
                None
            }
            Expr::Call { callee, .. } => {
                if let Expr::MemberAccess { object, member, .. } = callee.as_ref() {
                    if let Some(parent_cls) = self.get_object_class(object) {
                        if let Some(ret_ty) = self
                            .method_return_types
                            .get(&(parent_cls.clone(), member.clone()))
                        {
                            return Some(ret_ty.clone());
                        }
                    }
                } else if let Expr::Variable(fn_name, _) = callee.as_ref() {
                    if let Some(ret_ty) = self.function_return_types.get(fn_name) {
                        return Some(ret_ty.clone());
                    }
                }
                None
            }
            _ => None,
        }
    }

    fn get_object_class(&self, expr: &Expr) -> Option<String> {
        match self.get_object_type(expr) {
            Some(Type::Class(cls)) => Some(cls),
            Some(Type::GenericInstance(cls, _)) => Some(cls),
            _ => None,
        }
    }

    fn block_has_value_return(block: &Block) -> bool {
        block.statements.iter().any(Self::stmt_has_value_return)
    }

    fn stmt_has_value_return(stmt: &Stmt) -> bool {
        match stmt {
            Stmt::Return { value: Some(_), .. } => true,
            Stmt::If {
                then_branch,
                else_branch,
                ..
            } => {
                Self::block_has_value_return(then_branch)
                    || else_branch
                        .as_ref()
                        .is_some_and(Self::block_has_value_return)
            }
            Stmt::While { body, .. } | Stmt::For { body, .. } | Stmt::ForIn { body, .. } => {
                Self::block_has_value_return(body)
            }
            Stmt::TryCatch {
                try_block,
                catch_block,
                finally_block,
                ..
            } => {
                Self::block_has_value_return(try_block)
                    || catch_block
                        .as_ref()
                        .is_some_and(Self::block_has_value_return)
                    || finally_block
                        .as_ref()
                        .is_some_and(Self::block_has_value_return)
            }
            _ => false,
        }
    }

    /// Updates the result and allocation type of an earlier `Alloc` or `AllocArray`.
    fn retype_allocation(&mut self, slot: ValueId, new_ty: &Type) {
        self.value_types.insert(slot, new_ty.clone());
        let apply = |inst: &mut Instruction| {
            if inst.result == slot {
                inst.ty = new_ty.clone();
                match &mut inst.op {
                    Op::Alloc { ty, .. } => *ty = new_ty.clone(),
                    Op::AllocArray { elem_ty, .. } => {
                        if let Type::Array(inner) = new_ty {
                            *elem_ty = (**inner).clone();
                        }
                    }
                    _ => {}
                }
            }
        };
        for blk in &mut self.blocks {
            for inst in &mut blk.instructions {
                apply(inst);
            }
        }
        for inst in &mut self.current_instructions {
            apply(inst);
        }
    }

    fn eval_array_callback_body(
        &mut self,
        callback: &Expr,
        bound_params: &[(String, ValueId, Type)],
        expects_value: bool,
        span: Span,
    ) -> (Option<ValueId>, Type) {
        match callback {
            Expr::Lambda {
                params,
                body_expr,
                body_block,
                ..
            } => {
                let saved_bindings =
                    self.snapshot_variable_bindings(bound_params.iter().map(|(n, _, _)| n.clone()));
                for (idx, (p_name, p_val, ctx_ty)) in bound_params.iter().enumerate() {
                    let param_ty = if let Some(ast_p) = params.get(idx) {
                        let is_any = ast_p.ty.name == "any"
                            && !ast_p.ty.is_array
                            && ast_p.ty.generic_args.is_empty();
                        if is_any {
                            ctx_ty.clone()
                        } else {
                            let raw = Type::from_ast(&ast_p.ty);
                            self.resolve_sir_type(&raw)
                        }
                    } else {
                        ctx_ty.clone()
                    };

                    let p_slot = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: p_slot,
                        ty: param_ty.clone(),
                        op: Op::Alloc {
                            domain: MemoryDomain::Stack,
                            ty: param_ty.clone(),
                        },
                        span,
                    });
                    self.value_types.insert(p_slot, param_ty.clone());

                    let p_st = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: p_st,
                        ty: Type::Void,
                        op: Op::Store {
                            ptr: p_slot,
                            val: *p_val,
                        },
                        span,
                    });
                    self.value_types.insert(p_st, Type::Void);

                    self.variables.insert(p_name.clone(), p_slot);
                    self.variable_types.insert(p_name.clone(), param_ty);
                    self.boxed_vars.remove(p_name.as_str());
                }

                let outcome = if let Some(be) = body_expr {
                    let val = self.lower_expression(be);
                    let val_ty = self.value_types.get(&val).cloned().unwrap_or(Type::Int);
                    if expects_value {
                        (Some(val), val_ty)
                    } else {
                        (None, Type::Void)
                    }
                } else if let Some(bb) = body_block {
                    let cont_bb = self.alloc_block();
                    let ret_slot = if expects_value {
                        let slot = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: slot,
                            ty: Type::Int,
                            op: Op::Alloc {
                                domain: MemoryDomain::Stack,
                                ty: Type::Int,
                            },
                            span,
                        });
                        self.value_types.insert(slot, Type::Int);
                        Some(slot)
                    } else {
                        None
                    };

                    self.inline_return_stack.push(InlineReturnTarget {
                        ret_slot,
                        ret_ty: if expects_value {
                            None
                        } else {
                            Some(Type::Void)
                        },
                        cont_bb,
                    });
                    let terminated = self.lower_block_stmts(bb);
                    let target = self.inline_return_stack.pop().unwrap();

                    if !terminated {
                        let insts = std::mem::take(&mut self.current_instructions);
                        self.blocks.push(BasicBlock {
                            id: self.current_block_id,
                            params: Vec::new(),
                            instructions: insts,
                            terminator: Terminator::Branch(cont_bb, Vec::new(), span),
                        });
                    }
                    self.current_block_id = cont_bb;

                    if let Some(slot) = ret_slot {
                        let ret_ty = target.ret_ty.unwrap_or(Type::Int);
                        self.retype_allocation(slot, &ret_ty);
                        let loaded = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: loaded,
                            ty: ret_ty.clone(),
                            op: Op::Load { ptr: slot },
                            span,
                        });
                        self.value_types.insert(loaded, ret_ty.clone());
                        (Some(loaded), ret_ty)
                    } else {
                        (None, Type::Void)
                    }
                } else {
                    (None, Type::Void)
                };

                self.restore_variable_bindings(saved_bindings);
                outcome
            }
            Expr::Variable(fn_name, _) => {
                let call_args: Vec<ValueId> = bound_params.iter().map(|(_, v, _)| *v).collect();
                let call_tys: Vec<Type> = bound_params.iter().map(|(_, _, t)| t.clone()).collect();
                let (mangled_fn, ret_ty) = self.resolve_called_function(fn_name, &call_tys);
                let res = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: res,
                    ty: ret_ty.clone(),
                    op: Op::Call {
                        func_name: mangled_fn,
                        args: call_args,
                    },
                    span,
                });
                self.value_types.insert(res, ret_ty.clone());
                if expects_value {
                    (Some(res), ret_ty)
                } else {
                    (None, Type::Void)
                }
            }
            _ => (None, Type::Void),
        }
    }

    fn lower_expression(&mut self, expr: &Expr) -> ValueId {
        match expr {
            Expr::Integer(i, span) => {
                let res = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: res,
                    ty: Type::Int,
                    op: Op::ConstInt(*i),
                    span: *span,
                });
                self.value_types.insert(res, Type::Int);
                res
            }
            Expr::Float(f, span) => {
                let res = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: res,
                    ty: Type::Float,
                    op: Op::ConstFloat(*f),
                    span: *span,
                });
                self.value_types.insert(res, Type::Float);
                res
            }
            Expr::BoolLit(b, span) => {
                let res = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: res,
                    ty: Type::Bool,
                    op: Op::ConstBool(*b),
                    span: *span,
                });
                self.value_types.insert(res, Type::Bool);
                res
            }
            Expr::StringLit(s, span) => {
                let res = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: res,
                    ty: Type::String,
                    op: Op::ConstString(s.clone()),
                    span: *span,
                });
                self.value_types.insert(res, Type::String);
                res
            }
            Expr::Variable(name, span) => {
                if let Some(id) = self.variables.get(name).copied() {
                    if name == "this" {
                        id
                    } else {
                        let var_ty = self.variable_types.get(name).cloned().unwrap_or(Type::Int);
                        self.emit_load_variable_slot(name, id, var_ty, *span)
                    }
                } else if self.parent_variable_types.contains_key(name) {
                    if let Some((slot, var_ty)) = self.capture_parent_var(name, *span) {
                        if name == "this" {
                            slot
                        } else {
                            self.emit_load_variable_slot(name, slot, var_ty, *span)
                        }
                    } else {
                        let res = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: res,
                            ty: Type::Int,
                            op: Op::ConstInt(0),
                            span: *span,
                        });
                        self.value_types.insert(res, Type::Int);
                        res
                    }
                } else if self.function_return_types.contains_key(name) {
                    let target_fn = self.ensure_callback_trampoline(name, *span);
                    let fn_ty = self
                        .function_signatures
                        .get(name)
                        .map(|(ps, rt)| Type::Function {
                            params: ps.clone(),
                            return_type: Box::new(rt.clone()),
                        })
                        .unwrap_or_else(|| Type::Function {
                            params: Vec::new(),
                            return_type: Box::new(
                                self.function_return_types
                                    .get(name)
                                    .cloned()
                                    .unwrap_or(Type::Unknown),
                            ),
                        });
                    let fn_ptr = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: fn_ptr,
                        ty: Type::Int,
                        op: Op::FuncAddr {
                            func_name: target_fn,
                        },
                        span: *span,
                    });
                    self.value_types.insert(fn_ptr, Type::Int);
                    let null_env = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: null_env,
                        ty: Type::Int,
                        op: Op::ConstInt(0),
                        span: *span,
                    });
                    self.value_types.insert(null_env, Type::Int);
                    let closure_val = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: closure_val,
                        ty: fn_ty.clone(),
                        op: Op::Call {
                            func_name: "syntra_closure_new".to_string(),
                            args: vec![fn_ptr, null_env],
                        },
                        span: *span,
                    });
                    self.value_types.insert(closure_val, fn_ty);
                    closure_val
                } else if let Some((slot_id, fty)) = self
                    .current_class
                    .as_ref()
                    .and_then(|c| self.static_field_slots.get(&(c.clone(), name.clone())))
                    .cloned()
                {
                    let slot_v = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: slot_v,
                        ty: Type::Int,
                        op: Op::ConstInt(slot_id),
                        span: *span,
                    });
                    self.value_types.insert(slot_v, Type::Int);
                    let raw_ty = if matches!(fty, Type::Float | Type::Bool) {
                        Type::Int
                    } else {
                        fty.clone()
                    };
                    let raw = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: raw,
                        ty: raw_ty.clone(),
                        op: Op::Call {
                            func_name: "syntra_static_get".to_string(),
                            args: vec![slot_v],
                        },
                        span: *span,
                    });
                    self.value_types.insert(raw, raw_ty);
                    self.unmarshal_static_value(raw, &fty, *span)
                } else if self.class_layouts.contains_key(name) {
                    let res = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: res,
                        ty: Type::String,
                        op: Op::ConstString(name.clone()),
                        span: *span,
                    });
                    self.value_types.insert(res, Type::String);
                    res
                } else if let Some((offset, field_ty)) = self
                    .current_class
                    .as_ref()
                    .and_then(|class_name| self.class_layouts.get(class_name))
                    .and_then(|layout| layout.fields.get(name))
                    .map(|field| (field.offset, field.ty.clone()))
                {
                    let this_obj = self
                        .variables
                        .get("this")
                        .copied()
                        .or_else(|| self.capture_parent_var("this", *span).map(|(v, _)| v));
                    if let Some(obj) = this_obj {
                        let res = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: res,
                            ty: field_ty.clone(),
                            op: Op::GetField {
                                object: obj,
                                field_name: name.clone(),
                                offset,
                            },
                            span: *span,
                        });
                        self.value_types.insert(res, field_ty);
                        res
                    } else {
                        self.lowering_error(
                            format!("Cannot access instance field '{name}' without 'this'"),
                            *span,
                        );
                        let res = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: res,
                            ty: Type::Int,
                            op: Op::ConstInt(0),
                            span: *span,
                        });
                        self.value_types.insert(res, Type::Int);
                        res
                    }
                } else {
                    self.lowering_error(
                        format!("Unresolved variable '{name}' in SIR lowering"),
                        *span,
                    );
                    let res = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: res,
                        ty: Type::Int,
                        op: Op::ConstInt(0),
                        span: *span,
                    });
                    self.value_types.insert(res, Type::Int);
                    res
                }
            }
            Expr::This(span) => {
                if let Some(id) = self
                    .variables
                    .get("this")
                    .copied()
                    .or_else(|| self.capture_parent_var("this", *span).map(|(v, _)| v))
                {
                    id
                } else {
                    self.lowering_error(
                        "'this' used outside of class instance method or constructor",
                        *span,
                    );
                    let res = self.alloc_val();
                    let cls_ty = self
                        .current_class
                        .as_ref()
                        .map(|c| Type::Class(c.clone()))
                        .unwrap_or(Type::Int);
                    let op = if cls_ty == Type::Int {
                        Op::ConstInt(0)
                    } else {
                        Op::ConstNull
                    };
                    self.current_instructions.push(Instruction {
                        result: res,
                        ty: cls_ty.clone(),
                        op,
                        span: *span,
                    });
                    self.value_types.insert(res, cls_ty);
                    res
                }
            }
            Expr::Binary {
                op,
                left,
                right,
                span,
            } => {
                if *op == BinaryOp::And || *op == BinaryOp::Or {
                    let l_val = self.lower_expression(left);
                    let slot = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: slot,
                        ty: Type::Bool,
                        op: Op::Alloc {
                            domain: MemoryDomain::Stack,
                            ty: Type::Bool,
                        },
                        span: *span,
                    });
                    self.value_types.insert(slot, Type::Bool);

                    let default_val = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: default_val,
                        ty: Type::Bool,
                        op: Op::ConstBool(*op == BinaryOp::Or),
                        span: *span,
                    });
                    self.value_types.insert(default_val, Type::Bool);

                    let st_default = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: st_default,
                        ty: Type::Void,
                        op: Op::Store {
                            ptr: slot,
                            val: default_val,
                        },
                        span: *span,
                    });
                    self.value_types.insert(st_default, Type::Void);

                    let rhs_bb = self.alloc_block();
                    let merge_bb = self.alloc_block();
                    let (then_block, else_block) = if *op == BinaryOp::And {
                        (rhs_bb, merge_bb)
                    } else {
                        (merge_bb, rhs_bb)
                    };

                    let insts = std::mem::take(&mut self.current_instructions);
                    self.blocks.push(BasicBlock {
                        id: self.current_block_id,
                        params: Vec::new(),
                        instructions: insts,
                        terminator: Terminator::CondBranch {
                            cond: l_val,
                            then_block,
                            then_args: Vec::new(),
                            else_block,
                            else_args: Vec::new(),
                            span: *span,
                        },
                    });

                    self.current_block_id = rhs_bb;
                    let r_val = self.lower_expression(right);
                    let st_rhs = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: st_rhs,
                        ty: Type::Void,
                        op: Op::Store {
                            ptr: slot,
                            val: r_val,
                        },
                        span: *span,
                    });
                    self.value_types.insert(st_rhs, Type::Void);

                    let rhs_insts = std::mem::take(&mut self.current_instructions);
                    self.blocks.push(BasicBlock {
                        id: self.current_block_id,
                        params: Vec::new(),
                        instructions: rhs_insts,
                        terminator: Terminator::Branch(merge_bb, Vec::new(), *span),
                    });

                    self.current_block_id = merge_bb;
                    let res = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: res,
                        ty: Type::Bool,
                        op: Op::Load { ptr: slot },
                        span: *span,
                    });
                    self.value_types.insert(res, Type::Bool);
                    return res;
                }

                // Coalesce left-associative string `+` chains of length >= 3 (e.g. a + b + c + ...)
                // into a single-pass `syntra_concat_str_n` call (one length pass, one allocation, one copy).
                if *op == BinaryOp::Add
                    && matches!(
                        left.as_ref(),
                        Expr::Binary {
                            op: BinaryOp::Add,
                            ..
                        }
                    )
                {
                    let mut chain: Vec<&Expr> = Vec::new();
                    let mut cur: &Expr = expr;
                    while let Expr::Binary {
                        left: l,
                        op: BinaryOp::Add,
                        right: r,
                        ..
                    } = cur
                    {
                        chain.push(r.as_ref());
                        cur = l.as_ref();
                    }
                    chain.push(cur);
                    chain.reverse();

                    let first_is_known_string = match chain[0] {
                        Expr::StringLit(_, _) => true,
                        Expr::Variable(name, _) => {
                            matches!(self.variable_types.get(name), Some(Type::String))
                                || matches!(
                                    self.parent_variable_types.get(name),
                                    Some(Type::String)
                                )
                        }
                        _ => false,
                    };

                    if first_is_known_string && chain.len() >= 3 {
                        let mut str_vals = Vec::with_capacity(chain.len());
                        for &part_expr in &chain {
                            let val = self.lower_expression(part_expr);
                            let ty = self.value_types.get(&val).cloned().unwrap_or(Type::Int);
                            let str_val = self.coerce_value_to_string(val, &ty, *span);
                            str_vals.push(str_val);
                        }

                        let res = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: res,
                            ty: Type::String,
                            op: Op::Call {
                                func_name: "syntra_concat_str_n".to_string(),
                                args: str_vals,
                            },
                            span: *span,
                        });
                        self.value_types.insert(res, Type::String);
                        return res;
                    }
                }

                let l_val = self.lower_expression(left);
                let r_val = self.lower_expression(right);

                let l_ty = self.value_types.get(&l_val).cloned().unwrap_or(Type::Int);
                let r_ty = self.value_types.get(&r_val).cloned().unwrap_or(Type::Int);

                // Handle string concatenation
                if *op == BinaryOp::Add && (l_ty == Type::String || r_ty == Type::String) {
                    let actual_l = self.coerce_value_to_string(l_val, &l_ty, *span);
                    let actual_r = self.coerce_value_to_string(r_val, &r_ty, *span);

                    let concat_helper = if l_ty == Type::String
                        && matches!(
                            left.as_ref(),
                            Expr::Binary {
                                op: BinaryOp::Add,
                                ..
                            }
                        ) {
                        "syntra_concat_str"
                    } else {
                        "syntra_concat_str_new"
                    };
                    let res = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: res,
                        ty: Type::String,
                        op: Op::Call {
                            func_name: concat_helper.to_string(),
                            args: vec![actual_l, actual_r],
                        },
                        span: *span,
                    });
                    self.value_types.insert(res, Type::String);
                    return res;
                }

                // Handle string equality comparison (safe even when comparing `string == any`)
                if (*op == BinaryOp::EqualEqual || *op == BinaryOp::NotEqual)
                    && (l_ty == Type::String || r_ty == Type::String)
                {
                    let (eq_fn, eq_args) = if l_ty == Type::String && r_ty == Type::String {
                        ("syntra_str_eq", vec![l_val, r_val])
                    } else if l_ty == Type::String {
                        ("syntra_any_str_eq", vec![l_val, r_val])
                    } else {
                        ("syntra_any_str_eq", vec![r_val, l_val])
                    };
                    let eq_res = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: eq_res,
                        ty: Type::Bool,
                        op: Op::Call {
                            func_name: eq_fn.to_string(),
                            args: eq_args,
                        },
                        span: *span,
                    });
                    self.value_types.insert(eq_res, Type::Bool);
                    if *op == BinaryOp::EqualEqual {
                        return eq_res;
                    }
                    let zero = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: zero,
                        ty: Type::Bool,
                        op: Op::ConstBool(false),
                        span: *span,
                    });
                    self.value_types.insert(zero, Type::Bool);
                    let res = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: res,
                        ty: Type::Bool,
                        op: Op::Binary {
                            op: BinaryOp::EqualEqual,
                            left: eq_res,
                            right: zero,
                        },
                        span: *span,
                    });
                    self.value_types.insert(res, Type::Bool);
                    return res;
                }

                if l_ty == Type::Int && r_ty == Type::Int {
                    let checked_integer_op = match op {
                        BinaryOp::Div => Some("syntra_int_div"),
                        BinaryOp::Mod => Some("syntra_int_rem"),
                        _ => None,
                    };
                    if let Some(func_name) = checked_integer_op {
                        self.clear_native_error(*span);
                        let res = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: res,
                            ty: Type::Int,
                            op: Op::Call {
                                func_name: func_name.to_string(),
                                args: vec![l_val, r_val],
                            },
                            span: *span,
                        });
                        self.value_types.insert(res, Type::Int);
                        self.propagate_native_error(*span);
                        return res;
                    }
                }

                // Promote mixed int/float arithmetic or comparison operands via explicit `Op::IntToFloat`
                // so `Op::Binary` always receives homogeneous operand types.
                let (actual_l, actual_r) = if l_ty == Type::Float && r_ty == Type::Int {
                    let rf = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: rf,
                        ty: Type::Float,
                        op: Op::IntToFloat(r_val),
                        span: *span,
                    });
                    self.value_types.insert(rf, Type::Float);
                    (l_val, rf)
                } else if l_ty == Type::Int && r_ty == Type::Float {
                    let lf = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: lf,
                        ty: Type::Float,
                        op: Op::IntToFloat(l_val),
                        span: *span,
                    });
                    self.value_types.insert(lf, Type::Float);
                    (lf, r_val)
                } else {
                    (l_val, r_val)
                };

                let res = self.alloc_val();
                let ty = match op {
                    BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div => {
                        if l_ty == Type::Float || r_ty == Type::Float {
                            Type::Float
                        } else {
                            Type::Int
                        }
                    }
                    BinaryOp::Mod
                    | BinaryOp::BitwiseAnd
                    | BinaryOp::BitwiseOr
                    | BinaryOp::BitwiseXor
                    | BinaryOp::Shl
                    | BinaryOp::Shr => Type::Int,
                    _ => Type::Bool,
                };

                self.current_instructions.push(Instruction {
                    result: res,
                    ty: ty.clone(),
                    op: Op::Binary {
                        op: *op,
                        left: actual_l,
                        right: actual_r,
                    },
                    span: *span,
                });
                self.value_types.insert(res, ty);
                res
            }
            Expr::Call { callee, args, span } => {
                let mut pre_lowered_obj: Option<ValueId> = None;
                if let Expr::MemberAccess { object, member, .. } = callee.as_ref() {
                    if (member == "map"
                        || member == "filter"
                        || member == "reduce"
                        || member == "forEach")
                        && !args.is_empty()
                    {
                        let is_supported_callback = match &args[0] {
                            Expr::Lambda { .. } => true,
                            Expr::Variable(fn_name, _) => {
                                !self.variables.contains_key(fn_name)
                                    && (self.function_return_types.contains_key(fn_name)
                                        || self.generic_functions.contains_key(fn_name))
                            }
                            _ => false,
                        };
                        if is_supported_callback {
                            let arr_val = self.lower_expression(object);
                            let arr_ty = self
                                .value_types
                                .get(&arr_val)
                                .cloned()
                                .or_else(|| self.get_object_type(object));
                            if let Some(Type::Array(inner_elem)) = arr_ty {
                                let elem_ty = self.resolve_sir_type(&inner_elem);
                                let arr_len = self.alloc_val();
                                self.current_instructions.push(Instruction {
                                    result: arr_len,
                                    ty: Type::Int,
                                    op: Op::ArrayLength { array: arr_val },
                                    span: *span,
                                });
                                self.value_types.insert(arr_len, Type::Int);

                                let p_name = match &args[0] {
                                    Expr::Lambda { params, .. } => params
                                        .first()
                                        .map(|p| p.name.clone())
                                        .unwrap_or_else(|| "x".to_string()),
                                    _ => "x".to_string(),
                                };

                                if member == "map" {
                                    self.clear_native_error(*span);
                                    let new_arr = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: new_arr,
                                        ty: Type::Array(Box::new(Type::Int)),
                                        op: Op::AllocArray {
                                            elem_ty: Type::Int,
                                            len: arr_len,
                                        },
                                        span: *span,
                                    });
                                    self.value_types
                                        .insert(new_arr, Type::Array(Box::new(Type::Int)));
                                    self.propagate_native_error(*span);

                                    let idx_slot = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: idx_slot,
                                        ty: Type::Int,
                                        op: Op::Alloc {
                                            domain: MemoryDomain::Stack,
                                            ty: Type::Int,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(idx_slot, Type::Int);

                                    let zero = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: zero,
                                        ty: Type::Int,
                                        op: Op::ConstInt(0),
                                        span: *span,
                                    });
                                    self.value_types.insert(zero, Type::Int);

                                    let st = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: st,
                                        ty: Type::Void,
                                        op: Op::Store {
                                            ptr: idx_slot,
                                            val: zero,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(st, Type::Void);

                                    let header_bb = self.alloc_block();
                                    let body_bb = self.alloc_block();
                                    let exit_bb = self.alloc_block();

                                    let insts = std::mem::take(&mut self.current_instructions);
                                    self.blocks.push(BasicBlock {
                                        id: self.current_block_id,
                                        params: Vec::new(),
                                        instructions: insts,
                                        terminator: Terminator::Branch(
                                            header_bb,
                                            Vec::new(),
                                            *span,
                                        ),
                                    });

                                    self.current_block_id = header_bb;
                                    let curr_idx = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: curr_idx,
                                        ty: Type::Int,
                                        op: Op::Load { ptr: idx_slot },
                                        span: *span,
                                    });
                                    self.value_types.insert(curr_idx, Type::Int);

                                    let cond = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: cond,
                                        ty: Type::Bool,
                                        op: Op::Binary {
                                            op: BinaryOp::Less,
                                            left: curr_idx,
                                            right: arr_len,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(cond, Type::Bool);

                                    let h_insts = std::mem::take(&mut self.current_instructions);
                                    self.blocks.push(BasicBlock {
                                        id: header_bb,
                                        params: Vec::new(),
                                        instructions: h_insts,
                                        terminator: Terminator::CondBranch {
                                            cond,
                                            then_block: body_bb,
                                            then_args: Vec::new(),
                                            else_block: exit_bb,
                                            else_args: Vec::new(),
                                            span: *span,
                                        },
                                    });

                                    self.current_block_id = body_bb;
                                    let elem_val = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: elem_val,
                                        ty: elem_ty.clone(),
                                        op: Op::GetIndex {
                                            array: arr_val,
                                            index: curr_idx,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(elem_val, elem_ty.clone());

                                    let (mapped_opt, out_elem_ty) = self.eval_array_callback_body(
                                        &args[0],
                                        &[(p_name, elem_val, elem_ty)],
                                        true,
                                        *span,
                                    );
                                    let mapped_val = mapped_opt.unwrap_or(elem_val);
                                    let out_arr_ty = Type::Array(Box::new(out_elem_ty.clone()));
                                    self.retype_allocation(new_arr, &out_arr_ty);

                                    let set_res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: set_res,
                                        ty: Type::Void,
                                        op: Op::SetIndex {
                                            array: new_arr,
                                            index: curr_idx,
                                            val: mapped_val,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(set_res, Type::Void);

                                    let one = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: one,
                                        ty: Type::Int,
                                        op: Op::ConstInt(1),
                                        span: *span,
                                    });
                                    self.value_types.insert(one, Type::Int);

                                    let next_idx = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: next_idx,
                                        ty: Type::Int,
                                        op: Op::Binary {
                                            op: BinaryOp::Add,
                                            left: curr_idx,
                                            right: one,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(next_idx, Type::Int);

                                    let st_next = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: st_next,
                                        ty: Type::Void,
                                        op: Op::Store {
                                            ptr: idx_slot,
                                            val: next_idx,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(st_next, Type::Void);

                                    let b_insts = std::mem::take(&mut self.current_instructions);
                                    self.blocks.push(BasicBlock {
                                        id: self.current_block_id,
                                        params: Vec::new(),
                                        instructions: b_insts,
                                        terminator: Terminator::Branch(
                                            header_bb,
                                            Vec::new(),
                                            *span,
                                        ),
                                    });

                                    self.current_block_id = exit_bb;
                                    return new_arr;
                                } else if member == "filter" {
                                    let out_arr_ty = Type::Array(Box::new(elem_ty.clone()));
                                    self.clear_native_error(*span);
                                    let new_arr = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: new_arr,
                                        ty: out_arr_ty.clone(),
                                        op: Op::AllocArray {
                                            elem_ty: elem_ty.clone(),
                                            len: arr_len,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(new_arr, out_arr_ty);
                                    self.propagate_native_error(*span);

                                    let idx_slot = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: idx_slot,
                                        ty: Type::Int,
                                        op: Op::Alloc {
                                            domain: MemoryDomain::Stack,
                                            ty: Type::Int,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(idx_slot, Type::Int);

                                    let write_idx_slot = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: write_idx_slot,
                                        ty: Type::Int,
                                        op: Op::Alloc {
                                            domain: MemoryDomain::Stack,
                                            ty: Type::Int,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(write_idx_slot, Type::Int);

                                    let zero = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: zero,
                                        ty: Type::Int,
                                        op: Op::ConstInt(0),
                                        span: *span,
                                    });
                                    self.value_types.insert(zero, Type::Int);

                                    let st1 = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: st1,
                                        ty: Type::Void,
                                        op: Op::Store {
                                            ptr: idx_slot,
                                            val: zero,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(st1, Type::Void);

                                    let st2 = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: st2,
                                        ty: Type::Void,
                                        op: Op::Store {
                                            ptr: write_idx_slot,
                                            val: zero,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(st2, Type::Void);

                                    let header_bb = self.alloc_block();
                                    let body_bb = self.alloc_block();
                                    let exit_bb = self.alloc_block();

                                    let insts = std::mem::take(&mut self.current_instructions);
                                    self.blocks.push(BasicBlock {
                                        id: self.current_block_id,
                                        params: Vec::new(),
                                        instructions: insts,
                                        terminator: Terminator::Branch(
                                            header_bb,
                                            Vec::new(),
                                            *span,
                                        ),
                                    });

                                    self.current_block_id = header_bb;
                                    let curr_idx = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: curr_idx,
                                        ty: Type::Int,
                                        op: Op::Load { ptr: idx_slot },
                                        span: *span,
                                    });
                                    self.value_types.insert(curr_idx, Type::Int);

                                    let cond = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: cond,
                                        ty: Type::Bool,
                                        op: Op::Binary {
                                            op: BinaryOp::Less,
                                            left: curr_idx,
                                            right: arr_len,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(cond, Type::Bool);

                                    let h_insts = std::mem::take(&mut self.current_instructions);
                                    self.blocks.push(BasicBlock {
                                        id: header_bb,
                                        params: Vec::new(),
                                        instructions: h_insts,
                                        terminator: Terminator::CondBranch {
                                            cond,
                                            then_block: body_bb,
                                            then_args: Vec::new(),
                                            else_block: exit_bb,
                                            else_args: Vec::new(),
                                            span: *span,
                                        },
                                    });

                                    self.current_block_id = body_bb;
                                    let elem_val = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: elem_val,
                                        ty: elem_ty.clone(),
                                        op: Op::GetIndex {
                                            array: arr_val,
                                            index: curr_idx,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(elem_val, elem_ty.clone());

                                    let (pred_opt, _) = self.eval_array_callback_body(
                                        &args[0],
                                        &[(p_name, elem_val, elem_ty)],
                                        true,
                                        *span,
                                    );
                                    let pred_val = pred_opt.unwrap_or_else(|| {
                                        let fls = self.alloc_val();
                                        self.current_instructions.push(Instruction {
                                            result: fls,
                                            ty: Type::Bool,
                                            op: Op::ConstBool(false),
                                            span: *span,
                                        });
                                        self.value_types.insert(fls, Type::Bool);
                                        fls
                                    });

                                    let write_bb = self.alloc_block();
                                    let adv_bb = self.alloc_block();

                                    let b_insts = std::mem::take(&mut self.current_instructions);
                                    self.blocks.push(BasicBlock {
                                        id: self.current_block_id,
                                        params: Vec::new(),
                                        instructions: b_insts,
                                        terminator: Terminator::CondBranch {
                                            cond: pred_val,
                                            then_block: write_bb,
                                            then_args: Vec::new(),
                                            else_block: adv_bb,
                                            else_args: Vec::new(),
                                            span: *span,
                                        },
                                    });

                                    self.current_block_id = write_bb;
                                    let wr_idx = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: wr_idx,
                                        ty: Type::Int,
                                        op: Op::Load {
                                            ptr: write_idx_slot,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(wr_idx, Type::Int);

                                    let set_res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: set_res,
                                        ty: Type::Void,
                                        op: Op::SetIndex {
                                            array: new_arr,
                                            index: wr_idx,
                                            val: elem_val,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(set_res, Type::Void);

                                    let one_wr = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: one_wr,
                                        ty: Type::Int,
                                        op: Op::ConstInt(1),
                                        span: *span,
                                    });
                                    self.value_types.insert(one_wr, Type::Int);

                                    let next_wr_idx = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: next_wr_idx,
                                        ty: Type::Int,
                                        op: Op::Binary {
                                            op: BinaryOp::Add,
                                            left: wr_idx,
                                            right: one_wr,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(next_wr_idx, Type::Int);

                                    let st_wr = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: st_wr,
                                        ty: Type::Void,
                                        op: Op::Store {
                                            ptr: write_idx_slot,
                                            val: next_wr_idx,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(st_wr, Type::Void);

                                    let w_insts = std::mem::take(&mut self.current_instructions);
                                    self.blocks.push(BasicBlock {
                                        id: write_bb,
                                        params: Vec::new(),
                                        instructions: w_insts,
                                        terminator: Terminator::Branch(adv_bb, Vec::new(), *span),
                                    });

                                    self.current_block_id = adv_bb;
                                    let one_adv = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: one_adv,
                                        ty: Type::Int,
                                        op: Op::ConstInt(1),
                                        span: *span,
                                    });
                                    self.value_types.insert(one_adv, Type::Int);

                                    let next_idx = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: next_idx,
                                        ty: Type::Int,
                                        op: Op::Binary {
                                            op: BinaryOp::Add,
                                            left: curr_idx,
                                            right: one_adv,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(next_idx, Type::Int);

                                    let st_next = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: st_next,
                                        ty: Type::Void,
                                        op: Op::Store {
                                            ptr: idx_slot,
                                            val: next_idx,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(st_next, Type::Void);

                                    let adv_insts = std::mem::take(&mut self.current_instructions);
                                    self.blocks.push(BasicBlock {
                                        id: adv_bb,
                                        params: Vec::new(),
                                        instructions: adv_insts,
                                        terminator: Terminator::Branch(
                                            header_bb,
                                            Vec::new(),
                                            *span,
                                        ),
                                    });

                                    self.current_block_id = exit_bb;
                                    let final_len = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: final_len,
                                        ty: Type::Int,
                                        op: Op::Load {
                                            ptr: write_idx_slot,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(final_len, Type::Int);

                                    let set_len_res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: set_len_res,
                                        ty: Type::Void,
                                        op: Op::Call {
                                            func_name: "syntra_array_set_len".to_string(),
                                            args: vec![new_arr, final_len],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(set_len_res, Type::Void);

                                    return new_arr;
                                } else if member == "reduce" {
                                    let init_val = if args.len() >= 2 {
                                        self.lower_expression(&args[1])
                                    } else {
                                        let zero = self.alloc_val();
                                        self.current_instructions.push(Instruction {
                                            result: zero,
                                            ty: Type::Int,
                                            op: Op::ConstInt(0),
                                            span: *span,
                                        });
                                        self.value_types.insert(zero, Type::Int);
                                        zero
                                    };
                                    let acc_ty = self
                                        .value_types
                                        .get(&init_val)
                                        .cloned()
                                        .unwrap_or(Type::Int);

                                    let acc_slot = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: acc_slot,
                                        ty: acc_ty.clone(),
                                        op: Op::Alloc {
                                            domain: MemoryDomain::Stack,
                                            ty: acc_ty.clone(),
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(acc_slot, acc_ty.clone());

                                    let st_acc = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: st_acc,
                                        ty: Type::Void,
                                        op: Op::Store {
                                            ptr: acc_slot,
                                            val: init_val,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(st_acc, Type::Void);

                                    let idx_slot = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: idx_slot,
                                        ty: Type::Int,
                                        op: Op::Alloc {
                                            domain: MemoryDomain::Stack,
                                            ty: Type::Int,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(idx_slot, Type::Int);

                                    let zero = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: zero,
                                        ty: Type::Int,
                                        op: Op::ConstInt(0),
                                        span: *span,
                                    });
                                    self.value_types.insert(zero, Type::Int);

                                    let st = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: st,
                                        ty: Type::Void,
                                        op: Op::Store {
                                            ptr: idx_slot,
                                            val: zero,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(st, Type::Void);

                                    let header_bb = self.alloc_block();
                                    let body_bb = self.alloc_block();
                                    let exit_bb = self.alloc_block();

                                    let insts = std::mem::take(&mut self.current_instructions);
                                    self.blocks.push(BasicBlock {
                                        id: self.current_block_id,
                                        params: Vec::new(),
                                        instructions: insts,
                                        terminator: Terminator::Branch(
                                            header_bb,
                                            Vec::new(),
                                            *span,
                                        ),
                                    });

                                    self.current_block_id = header_bb;
                                    let curr_idx = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: curr_idx,
                                        ty: Type::Int,
                                        op: Op::Load { ptr: idx_slot },
                                        span: *span,
                                    });
                                    self.value_types.insert(curr_idx, Type::Int);

                                    let cond = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: cond,
                                        ty: Type::Bool,
                                        op: Op::Binary {
                                            op: BinaryOp::Less,
                                            left: curr_idx,
                                            right: arr_len,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(cond, Type::Bool);

                                    let h_insts = std::mem::take(&mut self.current_instructions);
                                    self.blocks.push(BasicBlock {
                                        id: header_bb,
                                        params: Vec::new(),
                                        instructions: h_insts,
                                        terminator: Terminator::CondBranch {
                                            cond,
                                            then_block: body_bb,
                                            then_args: Vec::new(),
                                            else_block: exit_bb,
                                            else_args: Vec::new(),
                                            span: *span,
                                        },
                                    });

                                    self.current_block_id = body_bb;
                                    let elem_val = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: elem_val,
                                        ty: elem_ty.clone(),
                                        op: Op::GetIndex {
                                            array: arr_val,
                                            index: curr_idx,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(elem_val, elem_ty.clone());

                                    let acc_val = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: acc_val,
                                        ty: acc_ty.clone(),
                                        op: Op::Load { ptr: acc_slot },
                                        span: *span,
                                    });
                                    self.value_types.insert(acc_val, acc_ty.clone());

                                    let (acc_p_name, elem_p_name) = match &args[0] {
                                        Expr::Lambda { params, .. } => (
                                            params
                                                .first()
                                                .map(|p| p.name.clone())
                                                .unwrap_or_else(|| "acc".to_string()),
                                            params
                                                .get(1)
                                                .map(|p| p.name.clone())
                                                .unwrap_or_else(|| "elem".to_string()),
                                        ),
                                        _ => ("acc".to_string(), "elem".to_string()),
                                    };

                                    let (new_acc_opt, _) = self.eval_array_callback_body(
                                        &args[0],
                                        &[
                                            (acc_p_name, acc_val, acc_ty.clone()),
                                            (elem_p_name, elem_val, elem_ty),
                                        ],
                                        true,
                                        *span,
                                    );
                                    let new_acc = new_acc_opt.unwrap_or(acc_val);

                                    let st_new_acc = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: st_new_acc,
                                        ty: Type::Void,
                                        op: Op::Store {
                                            ptr: acc_slot,
                                            val: new_acc,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(st_new_acc, Type::Void);

                                    let one = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: one,
                                        ty: Type::Int,
                                        op: Op::ConstInt(1),
                                        span: *span,
                                    });
                                    self.value_types.insert(one, Type::Int);

                                    let next_idx = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: next_idx,
                                        ty: Type::Int,
                                        op: Op::Binary {
                                            op: BinaryOp::Add,
                                            left: curr_idx,
                                            right: one,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(next_idx, Type::Int);

                                    let st_next = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: st_next,
                                        ty: Type::Void,
                                        op: Op::Store {
                                            ptr: idx_slot,
                                            val: next_idx,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(st_next, Type::Void);

                                    let b_insts = std::mem::take(&mut self.current_instructions);
                                    self.blocks.push(BasicBlock {
                                        id: self.current_block_id,
                                        params: Vec::new(),
                                        instructions: b_insts,
                                        terminator: Terminator::Branch(
                                            header_bb,
                                            Vec::new(),
                                            *span,
                                        ),
                                    });

                                    self.current_block_id = exit_bb;
                                    let final_acc = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: final_acc,
                                        ty: acc_ty.clone(),
                                        op: Op::Load { ptr: acc_slot },
                                        span: *span,
                                    });
                                    self.value_types.insert(final_acc, acc_ty);
                                    return final_acc;
                                } else if member == "forEach" {
                                    let idx_slot = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: idx_slot,
                                        ty: Type::Int,
                                        op: Op::Alloc {
                                            domain: MemoryDomain::Stack,
                                            ty: Type::Int,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(idx_slot, Type::Int);

                                    let zero = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: zero,
                                        ty: Type::Int,
                                        op: Op::ConstInt(0),
                                        span: *span,
                                    });
                                    self.value_types.insert(zero, Type::Int);

                                    let st = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: st,
                                        ty: Type::Void,
                                        op: Op::Store {
                                            ptr: idx_slot,
                                            val: zero,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(st, Type::Void);

                                    let header_bb = self.alloc_block();
                                    let body_bb = self.alloc_block();
                                    let exit_bb = self.alloc_block();

                                    let insts = std::mem::take(&mut self.current_instructions);
                                    self.blocks.push(BasicBlock {
                                        id: self.current_block_id,
                                        params: Vec::new(),
                                        instructions: insts,
                                        terminator: Terminator::Branch(
                                            header_bb,
                                            Vec::new(),
                                            *span,
                                        ),
                                    });

                                    self.current_block_id = header_bb;
                                    let curr_idx = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: curr_idx,
                                        ty: Type::Int,
                                        op: Op::Load { ptr: idx_slot },
                                        span: *span,
                                    });
                                    self.value_types.insert(curr_idx, Type::Int);

                                    let cond = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: cond,
                                        ty: Type::Bool,
                                        op: Op::Binary {
                                            op: BinaryOp::Less,
                                            left: curr_idx,
                                            right: arr_len,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(cond, Type::Bool);

                                    let h_insts = std::mem::take(&mut self.current_instructions);
                                    self.blocks.push(BasicBlock {
                                        id: header_bb,
                                        params: Vec::new(),
                                        instructions: h_insts,
                                        terminator: Terminator::CondBranch {
                                            cond,
                                            then_block: body_bb,
                                            then_args: Vec::new(),
                                            else_block: exit_bb,
                                            else_args: Vec::new(),
                                            span: *span,
                                        },
                                    });

                                    self.current_block_id = body_bb;
                                    let elem_val = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: elem_val,
                                        ty: elem_ty.clone(),
                                        op: Op::GetIndex {
                                            array: arr_val,
                                            index: curr_idx,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(elem_val, elem_ty.clone());

                                    let _ = self.eval_array_callback_body(
                                        &args[0],
                                        &[(p_name, elem_val, elem_ty)],
                                        false,
                                        *span,
                                    );

                                    let one = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: one,
                                        ty: Type::Int,
                                        op: Op::ConstInt(1),
                                        span: *span,
                                    });
                                    self.value_types.insert(one, Type::Int);

                                    let next_idx = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: next_idx,
                                        ty: Type::Int,
                                        op: Op::Binary {
                                            op: BinaryOp::Add,
                                            left: curr_idx,
                                            right: one,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(next_idx, Type::Int);

                                    let st_next = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: st_next,
                                        ty: Type::Void,
                                        op: Op::Store {
                                            ptr: idx_slot,
                                            val: next_idx,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(st_next, Type::Void);

                                    let b_insts = std::mem::take(&mut self.current_instructions);
                                    self.blocks.push(BasicBlock {
                                        id: self.current_block_id,
                                        params: Vec::new(),
                                        instructions: b_insts,
                                        terminator: Terminator::Branch(
                                            header_bb,
                                            Vec::new(),
                                            *span,
                                        ),
                                    });

                                    self.current_block_id = exit_bb;
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Int,
                                        op: Op::ConstInt(0),
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Int);
                                    return res;
                                }
                            } else {
                                pre_lowered_obj = Some(arr_val);
                            }
                        }
                    }
                }

                if let Expr::MemberAccess { object, member, .. } = callee.as_ref() {
                    if let Expr::Variable(obj_name, _) = object.as_ref() {
                        if obj_name == "Task" && member == "spawn" && !args.is_empty() {
                            return self.lower_task_spawn_call(args, *span);
                        }
                    }
                }

                let mut arg_vals = Vec::new();
                for a in args {
                    arg_vals.push(self.lower_expression(a));
                }

                match callee.as_ref() {
                    Expr::MemberAccess { object, member, .. } => {
                        // Check for static Math methods
                        if let Expr::Variable(obj_name, _) = object.as_ref() {
                            if obj_name == "Math" {
                                if member == "min" || member == "max" {
                                    if arg_vals.is_empty() {
                                        let res = self.alloc_val();
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: Type::Int,
                                            op: Op::ConstInt(0),
                                            span: *span,
                                        });
                                        self.value_types.insert(res, Type::Int);
                                        return res;
                                    }

                                    if arg_vals.len() == 1 {
                                        let first_ty = self.value_types.get(&arg_vals[0]).cloned();
                                        if let Some(Type::Array(inner)) = first_ty {
                                            let is_float_arr = *inner == Type::Float;
                                            let arr_fn_symbol =
                                                match (member.as_str(), is_float_arr) {
                                                    ("min", true) => "syntra_array_min_f64",
                                                    ("min", false) => "syntra_array_min",
                                                    (_, true) => "syntra_array_max_f64",
                                                    (_, false) => "syntra_array_max",
                                                };
                                            let res_ty =
                                                if is_float_arr { Type::Float } else { Type::Int };
                                            let res = self.alloc_val();
                                            let __a0 =
                                                self.checked_arg(&arg_vals, 0, member, *span);
                                            self.current_instructions.push(Instruction {
                                                result: res,
                                                ty: res_ty.clone(),
                                                op: Op::Call {
                                                    func_name: arr_fn_symbol.to_string(),
                                                    args: vec![__a0],
                                                },
                                                span: *span,
                                            });
                                            self.value_types.insert(res, res_ty);
                                            return res;
                                        }
                                        return arg_vals[0];
                                    }

                                    let any_float = arg_vals
                                        .iter()
                                        .any(|v| self.value_types.get(v) == Some(&Type::Float));
                                    let fn_symbol = match (member.as_str(), any_float) {
                                        ("min", true) => "syntra_math_min_f64",
                                        ("min", false) => "syntra_math_min",
                                        (_, true) => "syntra_math_max_f64",
                                        (_, false) => "syntra_math_max",
                                    };
                                    let res_ty = if any_float { Type::Float } else { Type::Int };

                                    let mut curr = arg_vals[0];
                                    for next_val in &arg_vals[1..] {
                                        let fold_res = self.alloc_val();
                                        self.current_instructions.push(Instruction {
                                            result: fold_res,
                                            ty: res_ty.clone(),
                                            op: Op::Call {
                                                func_name: fn_symbol.to_string(),
                                                args: vec![curr, *next_val],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(fold_res, res_ty.clone());
                                        curr = fold_res;
                                    }
                                    return curr;
                                }

                                if member == "abs" {
                                    let arg = if let Some(v) = arg_vals.first() {
                                        *v
                                    } else {
                                        let zero = self.alloc_val();
                                        self.current_instructions.push(Instruction {
                                            result: zero,
                                            ty: Type::Int,
                                            op: Op::ConstInt(0),
                                            span: *span,
                                        });
                                        self.value_types.insert(zero, Type::Int);
                                        zero
                                    };
                                    let is_float = self.value_types.get(&arg) == Some(&Type::Float);
                                    let res_ty = if is_float { Type::Float } else { Type::Int };
                                    let fn_name = if is_float {
                                        "syntra_math_abs_f64"
                                    } else {
                                        "syntra_math_abs"
                                    };
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: res_ty.clone(),
                                        op: Op::Call {
                                            func_name: fn_name.to_string(),
                                            args: vec![arg],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, res_ty);
                                    return res;
                                }

                                if member == "clamp" {
                                    let any_float = arg_vals
                                        .iter()
                                        .any(|v| self.value_types.get(v) == Some(&Type::Float));
                                    let res_ty = if any_float { Type::Float } else { Type::Int };
                                    let fn_name = if any_float {
                                        "syntra_math_clamp_f64"
                                    } else {
                                        "syntra_math_clamp"
                                    };
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: res_ty.clone(),
                                        op: Op::Call {
                                            func_name: fn_name.to_string(),
                                            args: arg_vals,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, res_ty);
                                    return res;
                                }

                                if member == "pow" {
                                    let any_float = arg_vals
                                        .iter()
                                        .any(|v| self.value_types.get(v) == Some(&Type::Float));
                                    let res_ty = if any_float { Type::Float } else { Type::Int };
                                    let fn_name = if any_float {
                                        "syntra_math_pow_f64"
                                    } else {
                                        "syntra_math_pow"
                                    };
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: res_ty.clone(),
                                        op: Op::Call {
                                            func_name: fn_name.to_string(),
                                            args: arg_vals,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, res_ty);
                                    return res;
                                }

                                if member == "sqrt" {
                                    let is_float = arg_vals.first().is_some_and(|v| {
                                        self.value_types.get(v) == Some(&Type::Float)
                                    });
                                    let res_ty = if is_float { Type::Float } else { Type::Int };
                                    let fn_name = if is_float {
                                        "syntra_math_sqrt_f64"
                                    } else {
                                        "syntra_math_sqrt"
                                    };
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: res_ty.clone(),
                                        op: Op::Call {
                                            func_name: fn_name.to_string(),
                                            args: arg_vals,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, res_ty);
                                    return res;
                                }
                            }

                            // Check for static File methods
                            if obj_name == "File" {
                                match member.as_str() {
                                    "readText" => {
                                        self.clear_native_error(*span);
                                        let res = self.alloc_val();
                                        let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: Type::String,
                                            op: Op::Call {
                                                func_name: "syntra_file_read_text".to_string(),
                                                args: vec![__a0],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, Type::String);
                                        self.propagate_native_error(*span);
                                        return res;
                                    }
                                    "writeText" => {
                                        let res = self.alloc_val();
                                        let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                        let __a1 = self.checked_arg(&arg_vals, 1, member, *span);
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: Type::Bool,
                                            op: Op::Call {
                                                func_name: "syntra_file_write_text".to_string(),
                                                args: vec![__a0, __a1],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, Type::Bool);
                                        return res;
                                    }
                                    "appendText" => {
                                        let res = self.alloc_val();
                                        let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                        let __a1 = self.checked_arg(&arg_vals, 1, member, *span);
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: Type::Bool,
                                            op: Op::Call {
                                                func_name: "syntra_file_append_text".to_string(),
                                                args: vec![__a0, __a1],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, Type::Bool);
                                        return res;
                                    }
                                    "exists" => {
                                        let res = self.alloc_val();
                                        let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: Type::Bool,
                                            op: Op::Call {
                                                func_name: "syntra_file_exists".to_string(),
                                                args: vec![__a0],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, Type::Bool);
                                        return res;
                                    }
                                    "canonicalPath" => {
                                        let res = self.alloc_val();
                                        let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: Type::String,
                                            op: Op::Call {
                                                func_name: "syntra_file_canonical_path".to_string(),
                                                args: vec![__a0],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, Type::String);
                                        return res;
                                    }
                                    "delete" => {
                                        let res = self.alloc_val();
                                        let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: Type::Bool,
                                            op: Op::Call {
                                                func_name: "syntra_file_delete".to_string(),
                                                args: vec![__a0],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, Type::Bool);
                                        return res;
                                    }
                                    "size" => {
                                        let res = self.alloc_val();
                                        let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: Type::Int,
                                            op: Op::Call {
                                                func_name: "syntra_file_size".to_string(),
                                                args: vec![__a0],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, Type::Int);
                                        return res;
                                    }
                                    "readBytes" => {
                                        self.clear_native_error(*span);
                                        let res = self.alloc_val();
                                        let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                        let ret_ty = Type::Array(Box::new(Type::Int));
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: ret_ty.clone(),
                                            op: Op::Call {
                                                func_name: "syntra_file_read_bytes".to_string(),
                                                args: vec![__a0],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, ret_ty);
                                        self.propagate_native_error(*span);
                                        return res;
                                    }
                                    "writeBytes" => {
                                        self.clear_native_error(*span);
                                        let res = self.alloc_val();
                                        let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                        let __a1 = self.checked_arg(&arg_vals, 1, member, *span);
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: Type::Bool,
                                            op: Op::Call {
                                                func_name: "syntra_file_write_bytes".to_string(),
                                                args: vec![__a0, __a1],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, Type::Bool);
                                        self.propagate_native_error(*span);
                                        return res;
                                    }
                                    "isFile" => {
                                        let res = self.alloc_val();
                                        let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: Type::Bool,
                                            op: Op::Call {
                                                func_name: "syntra_file_is_file".to_string(),
                                                args: vec![__a0],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, Type::Bool);
                                        return res;
                                    }
                                    "isDir" => {
                                        let res = self.alloc_val();
                                        let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: Type::Bool,
                                            op: Op::Call {
                                                func_name: "syntra_file_is_dir".to_string(),
                                                args: vec![__a0],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, Type::Bool);
                                        return res;
                                    }
                                    "modifiedMs" => {
                                        let res = self.alloc_val();
                                        let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: Type::Int,
                                            op: Op::Call {
                                                func_name: "syntra_file_modified_ms".to_string(),
                                                args: vec![__a0],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, Type::Int);
                                        return res;
                                    }
                                    "readLines" => {
                                        self.clear_native_error(*span);
                                        let res = self.alloc_val();
                                        let arr_ty = Type::Array(Box::new(Type::String));
                                        let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: arr_ty.clone(),
                                            op: Op::Call {
                                                func_name: "syntra_file_read_lines".to_string(),
                                                args: vec![__a0],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, arr_ty);
                                        self.propagate_native_error(*span);
                                        return res;
                                    }
                                    _ => {}
                                }
                            }

                            // Check for static Sha256 methods
                            if obj_name == "Sha256" && member == "hash" && !arg_vals.is_empty() {
                                self.clear_native_error(*span);
                                let res = self.alloc_val();
                                let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                self.current_instructions.push(Instruction {
                                    result: res,
                                    ty: Type::String,
                                    op: Op::Call {
                                        func_name: "syntra_crypto_sha256".to_string(),
                                        args: vec![__a0],
                                    },
                                    span: *span,
                                });
                                self.value_types.insert(res, Type::String);
                                self.propagate_native_error(*span);
                                return res;
                            }

                            if obj_name == "SecureRandom"
                                && (member == "bytes" || member == "hex")
                                && arg_vals.len() == 1
                            {
                                self.clear_native_error(*span);
                                let res = self.alloc_val();
                                let (func_name, ret_ty) = if member == "hex" {
                                    ("syntra_crypto_secure_random_hex", Type::String)
                                } else {
                                    (
                                        "syntra_crypto_secure_random",
                                        Type::Array(Box::new(Type::Int)),
                                    )
                                };
                                let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                self.current_instructions.push(Instruction {
                                    result: res,
                                    ty: ret_ty.clone(),
                                    op: Op::Call {
                                        func_name: func_name.to_string(),
                                        args: vec![__a0],
                                    },
                                    span: *span,
                                });
                                self.value_types.insert(res, ret_ty);
                                self.propagate_native_error(*span);
                                return res;
                            }

                            // Check for static Sqlite native database methods
                            if obj_name == "Sqlite" {
                                let (rt_fn, ret_ty, can_err): (&str, Type, bool) = match member
                                    .as_str()
                                {
                                    "open" => ("syntra_sqlite_open", Type::Int, true),
                                    "close" => ("syntra_sqlite_close", Type::Void, true),
                                    "exec" => ("syntra_sqlite_exec", Type::Void, true),
                                    "changes" => ("syntra_sqlite_changes", Type::Int, true),
                                    "lastInsertRowId" => {
                                        ("syntra_sqlite_last_insert_rowid", Type::Int, true)
                                    }
                                    "prepare" => ("syntra_sqlite_prepare", Type::Int, true),
                                    "bindInt" => ("syntra_sqlite_bind_int", Type::Void, true),
                                    "bindFloat" => ("syntra_sqlite_bind_float", Type::Void, true),
                                    "bindText" => ("syntra_sqlite_bind_text", Type::Void, true),
                                    "bindBlob" => ("syntra_sqlite_bind_blob", Type::Void, true),
                                    "bindNull" => ("syntra_sqlite_bind_null", Type::Void, true),
                                    "step" => ("syntra_sqlite_step", Type::Int, true),
                                    "columnCount" => {
                                        ("syntra_sqlite_column_count", Type::Int, false)
                                    }
                                    "columnName" => {
                                        ("syntra_sqlite_column_name", Type::String, false)
                                    }
                                    "columnType" => ("syntra_sqlite_column_type", Type::Int, false),
                                    "columnInt" => ("syntra_sqlite_column_int", Type::Int, false),
                                    "columnFloat" => {
                                        ("syntra_sqlite_column_float", Type::Float, false)
                                    }
                                    "columnText" => {
                                        ("syntra_sqlite_column_text", Type::String, false)
                                    }
                                    "columnBlob" => (
                                        "syntra_sqlite_column_blob",
                                        Type::Array(Box::new(Type::Int)),
                                        false,
                                    ),
                                    "reset" => ("syntra_sqlite_reset", Type::Void, true),
                                    "finalize" => ("syntra_sqlite_finalize", Type::Void, true),
                                    _ => ("", Type::Void, false),
                                };
                                if !rt_fn.is_empty() {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: ret_ty.clone(),
                                        op: Op::Call {
                                            func_name: rt_fn.to_string(),
                                            args: arg_vals,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, ret_ty);
                                    if can_err {
                                        self.propagate_native_error(*span);
                                    }
                                    return res;
                                }
                            }

                            // Check for static Crypto native constant-time cryptography methods
                            if obj_name == "Crypto" {
                                let int_arr = Type::Array(Box::new(Type::Int));
                                let (rt_fn, ret_ty, can_err): (&str, Type, bool) = match member
                                    .as_str()
                                {
                                    "ctEquals" => ("syntra_crypto_ct_eq", Type::Bool, true),
                                    "ctEqualsStr" => ("syntra_crypto_ct_eq_str", Type::Bool, false),
                                    "ctSelect" => ("syntra_crypto_ct_select", Type::Int, false),
                                    "zeroize" => ("syntra_crypto_zeroize", Type::Void, false),
                                    "sha256Bytes" => {
                                        ("syntra_crypto_sha256_bytes", int_arr.clone(), true)
                                    }
                                    "sha512Bytes" => {
                                        ("syntra_crypto_sha512_bytes", int_arr.clone(), true)
                                    }
                                    "sha512Hex" => ("syntra_crypto_sha512_str", Type::String, true),
                                    "hmacSha256" => {
                                        ("syntra_crypto_hmac_sha256", int_arr.clone(), true)
                                    }
                                    "pbkdf2Sha256" => {
                                        ("syntra_crypto_pbkdf2_sha256", int_arr.clone(), true)
                                    }
                                    "hkdfExtract" => {
                                        ("syntra_crypto_hkdf_extract", int_arr.clone(), true)
                                    }
                                    "hkdfExpand" => {
                                        ("syntra_crypto_hkdf_expand", int_arr.clone(), true)
                                    }
                                    "chacha20Poly1305Seal" => (
                                        "syntra_crypto_chacha20poly1305_seal",
                                        int_arr.clone(),
                                        true,
                                    ),
                                    "chacha20Poly1305Open" => (
                                        "syntra_crypto_chacha20poly1305_open",
                                        int_arr.clone(),
                                        true,
                                    ),
                                    "aes256GcmSeal" => {
                                        ("syntra_crypto_aes256gcm_seal", int_arr.clone(), true)
                                    }
                                    "aes256GcmOpen" => {
                                        ("syntra_crypto_aes256gcm_open", int_arr.clone(), true)
                                    }
                                    "ed25519PublicKey" => {
                                        ("syntra_crypto_ed25519_public_key", int_arr.clone(), true)
                                    }
                                    "ed25519Sign" => ("syntra_crypto_ed25519_sign", int_arr, true),
                                    "ed25519Verify" => {
                                        ("syntra_crypto_ed25519_verify", Type::Bool, true)
                                    }
                                    _ => ("", Type::Void, false),
                                };
                                if !rt_fn.is_empty() {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: ret_ty.clone(),
                                        op: Op::Call {
                                            func_name: rt_fn.to_string(),
                                            args: arg_vals,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, ret_ty);
                                    if can_err {
                                        self.propagate_native_error(*span);
                                    }
                                    return res;
                                }
                            }

                            // Check for static System methods
                            if obj_name == "System" {
                                match member.as_str() {
                                    "args" => {
                                        let res = self.alloc_val();
                                        let arr_ty = Type::Array(Box::new(Type::String));
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: arr_ty.clone(),
                                            op: Op::Call {
                                                func_name: "syntra_system_args".to_string(),
                                                args: vec![],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, arr_ty);
                                        return res;
                                    }
                                    "free" => {
                                        let res = self.alloc_val();
                                        let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: Type::Void,
                                            op: Op::Call {
                                                func_name: "syntra_free".to_string(),
                                                args: vec![__a0],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, Type::Void);
                                        return res;
                                    }
                                    "exit" => {
                                        let res = self.alloc_val();
                                        let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: Type::Void,
                                            op: Op::Call {
                                                func_name: "syntra_system_exit".to_string(),
                                                args: vec![__a0],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, Type::Void);
                                        return res;
                                    }
                                    "exec" => {
                                        let res = self.alloc_val();
                                        let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: Type::Int,
                                            op: Op::Call {
                                                func_name: "syntra_system_exec".to_string(),
                                                args: vec![__a0],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, Type::Int);
                                        return res;
                                    }
                                    "execArgs" if arg_vals.len() == 2 => {
                                        let res = self.alloc_val();
                                        let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                        let __a1 = self.checked_arg(&arg_vals, 1, member, *span);
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: Type::Int,
                                            op: Op::Call {
                                                func_name: "syntra_system_exec_args".to_string(),
                                                args: vec![__a0, __a1],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, Type::Int);
                                        return res;
                                    }
                                    "getEnv" => {
                                        let res = self.alloc_val();
                                        let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: Type::String,
                                            op: Op::Call {
                                                func_name: "syntra_system_getenv".to_string(),
                                                args: vec![__a0],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, Type::String);
                                        return res;
                                    }
                                    "arch" => {
                                        let res = self.alloc_val();
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: Type::String,
                                            op: Op::Call {
                                                func_name: "syntra_system_arch".to_string(),
                                                args: vec![],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, Type::String);
                                        return res;
                                    }
                                    "secureRandomBytes" if arg_vals.len() == 1 => {
                                        self.clear_native_error(*span);
                                        let res = self.alloc_val();
                                        let array_ty = Type::Array(Box::new(Type::Int));
                                        let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: array_ty.clone(),
                                            op: Op::Call {
                                                func_name: "syntra_crypto_secure_random"
                                                    .to_string(),
                                                args: vec![__a0],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, array_ty);
                                        self.propagate_native_error(*span);
                                        return res;
                                    }
                                    "timeMs" | "currentTimeMillis" => {
                                        let res = self.alloc_val();
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: Type::Int,
                                            op: Op::Call {
                                                func_name: "syntra_system_time_ms".to_string(),
                                                args: vec![],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, Type::Int);
                                        return res;
                                    }
                                    "monotonicMs" => {
                                        self.clear_native_error(*span);
                                        let res = self.alloc_val();
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: Type::Int,
                                            op: Op::Call {
                                                func_name: "syntra_system_monotonic_ms".to_string(),
                                                args: vec![],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, Type::Int);
                                        self.propagate_native_error(*span);
                                        return res;
                                    }
                                    "println" | "print" => {
                                        let is_ln = member == "println";
                                        for a_val in arg_vals {
                                            let a_ty = self
                                                .value_types
                                                .get(&a_val)
                                                .cloned()
                                                .unwrap_or(Type::String);
                                            let str_val = match a_ty {
                                                Type::String => a_val,
                                                Type::Int if is_ln => {
                                                    let call_res = self.alloc_val();
                                                    self.current_instructions.push(Instruction {
                                                        result: call_res,
                                                        ty: Type::Void,
                                                        op: Op::Call {
                                                            func_name: "syntra_println_int"
                                                                .to_string(),
                                                            args: vec![a_val],
                                                        },
                                                        span: *span,
                                                    });
                                                    self.value_types.insert(call_res, Type::Void);
                                                    continue;
                                                }
                                                Type::Int => {
                                                    let s_res = self.alloc_val();
                                                    self.current_instructions.push(Instruction {
                                                        result: s_res,
                                                        ty: Type::String,
                                                        op: Op::Call {
                                                            func_name: "syntra_int_to_str"
                                                                .to_string(),
                                                            args: vec![a_val],
                                                        },
                                                        span: *span,
                                                    });
                                                    self.value_types.insert(s_res, Type::String);
                                                    s_res
                                                }
                                                Type::Float => {
                                                    let s_res = self.alloc_val();
                                                    self.current_instructions.push(Instruction {
                                                        result: s_res,
                                                        ty: Type::String,
                                                        op: Op::Call {
                                                            func_name: "syntra_float_to_str"
                                                                .to_string(),
                                                            args: vec![a_val],
                                                        },
                                                        span: *span,
                                                    });
                                                    self.value_types.insert(s_res, Type::String);
                                                    s_res
                                                }
                                                Type::Bool => {
                                                    let s_res = self.alloc_val();
                                                    self.current_instructions.push(Instruction {
                                                        result: s_res,
                                                        ty: Type::String,
                                                        op: Op::Call {
                                                            func_name: "syntra_bool_to_str"
                                                                .to_string(),
                                                            args: vec![a_val],
                                                        },
                                                        span: *span,
                                                    });
                                                    self.value_types.insert(s_res, Type::String);
                                                    s_res
                                                }
                                                _ => a_val,
                                            };
                                            let target_fn = if is_ln {
                                                "syntra_println_str"
                                            } else {
                                                "syntra_print_str"
                                            };
                                            let call_res = self.alloc_val();
                                            self.current_instructions.push(Instruction {
                                                result: call_res,
                                                ty: Type::Void,
                                                op: Op::Call {
                                                    func_name: target_fn.to_string(),
                                                    args: vec![str_val],
                                                },
                                                span: *span,
                                            });
                                            self.value_types.insert(call_res, Type::Void);
                                        }
                                        let dummy = self.alloc_val();
                                        self.current_instructions.push(Instruction {
                                            result: dummy,
                                            ty: Type::Int,
                                            op: Op::ConstInt(0),
                                            span: *span,
                                        });
                                        self.value_types.insert(dummy, Type::Int);
                                        return dummy;
                                    }
                                    _ => {}
                                }
                            }

                            if obj_name == "String" && member == "fromCharCode" {
                                self.clear_native_error(*span);
                                let res = self.alloc_val();
                                let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                self.current_instructions.push(Instruction {
                                    result: res,
                                    ty: Type::String,
                                    op: Op::Call {
                                        func_name: "syntra_string_from_char_code".to_string(),
                                        args: vec![__a0],
                                    },
                                    span: *span,
                                });
                                self.value_types.insert(res, Type::String);
                                self.propagate_native_error(*span);
                                return res;
                            }

                            // Check for static Json methods
                            if obj_name == "Json" {
                                match member.as_str() {
                                    "parse" => {
                                        self.clear_native_error(*span);
                                        let arg0 =
                                            self.checked_arg(&arg_vals, 0, "Json.parse", *span);
                                        let res = self.alloc_val();
                                        let map_ty = Type::GenericInstance(
                                            "Map".to_string(),
                                            vec![Type::String, Type::Any],
                                        );
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: map_ty.clone(),
                                            op: Op::Call {
                                                func_name: "syntra_json_parse".to_string(),
                                                args: vec![arg0],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, map_ty);
                                        self.propagate_native_error(*span);
                                        return res;
                                    }
                                    "parseArray" => {
                                        self.clear_native_error(*span);
                                        let arg0 = self.checked_arg(
                                            &arg_vals,
                                            0,
                                            "Json.parseArray",
                                            *span,
                                        );
                                        let res = self.alloc_val();
                                        let arr_ty = Type::Array(Box::new(Type::Any));
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: arr_ty.clone(),
                                            op: Op::Call {
                                                func_name: "syntra_json_parse_array_root"
                                                    .to_string(),
                                                args: vec![arg0],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, arr_ty);
                                        self.propagate_native_error(*span);
                                        return res;
                                    }
                                    "parseValue" => {
                                        self.clear_native_error(*span);
                                        let arg0 = self.checked_arg(
                                            &arg_vals,
                                            0,
                                            "Json.parseValue",
                                            *span,
                                        );
                                        let res = self.alloc_val();
                                        let map_ty = Type::GenericInstance(
                                            "Map".to_string(),
                                            vec![Type::String, Type::Any],
                                        );
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: map_ty.clone(),
                                            op: Op::Call {
                                                func_name: "syntra_json_parse_value_root"
                                                    .to_string(),
                                                args: vec![arg0],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, map_ty);
                                        self.propagate_native_error(*span);
                                        return res;
                                    }
                                    "stringify" => {
                                        self.clear_native_error(*span);
                                        let arg_val = self.checked_arg(&arg_vals, 0, member, *span);
                                        let arg_ty = self
                                            .value_types
                                            .get(&arg_val)
                                            .cloned()
                                            .unwrap_or(Type::Unknown);
                                        let (func_name, call_args) = match &arg_ty {
                                            Type::Int => {
                                                ("syntra_json_stringify_int", vec![arg_val])
                                            }
                                            Type::Float => {
                                                ("syntra_json_stringify_float", vec![arg_val])
                                            }
                                            Type::Bool => {
                                                ("syntra_json_stringify_bool", vec![arg_val])
                                            }
                                            Type::String => {
                                                ("syntra_json_stringify_str", vec![arg_val])
                                            }
                                            Type::Array(elem_ty) => {
                                                let elem_kind = Self::json_array_elem_kind(elem_ty);
                                                let kind_val = self.alloc_val();
                                                self.current_instructions.push(Instruction {
                                                    result: kind_val,
                                                    ty: Type::Int,
                                                    op: Op::ConstInt(elem_kind),
                                                    span: *span,
                                                });
                                                self.value_types.insert(kind_val, Type::Int);
                                                (
                                                    "syntra_json_stringify_array",
                                                    vec![arg_val, kind_val],
                                                )
                                            }
                                            Type::Class(c) | Type::GenericInstance(c, _)
                                                if c == "Map" =>
                                            {
                                                ("syntra_json_stringify", vec![arg_val])
                                            }
                                            Type::Class(_)
                                            | Type::Interface(_)
                                            | Type::GenericInstance(_, _) => {
                                                ("syntra_json_stringify_object", vec![arg_val])
                                            }
                                            Type::Unknown | Type::Any => {
                                                ("syntra_json_stringify", vec![arg_val])
                                            }
                                            _ => ("syntra_json_stringify_unsupported", Vec::new()),
                                        };
                                        let res = self.alloc_val();
                                        self.current_instructions.push(Instruction {
                                            result: res,
                                            ty: Type::String,
                                            op: Op::Call {
                                                func_name: func_name.to_string(),
                                                args: call_args,
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(res, Type::String);
                                        self.propagate_native_error(*span);
                                        return res;
                                    }
                                    _ => {}
                                }
                            }

                            // Check for static Schema methods
                            if obj_name == "Schema" && member.as_str() == "describe" {
                                let res = self.alloc_val();
                                let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                self.current_instructions.push(Instruction {
                                    result: res,
                                    ty: Type::String,
                                    op: Op::Call {
                                        func_name: "syntra_schema_describe".to_string(),
                                        args: vec![__a0],
                                    },
                                    span: *span,
                                });
                                self.value_types.insert(res, Type::String);
                                return res;
                            }

                            // Check for static Task methods
                            if obj_name == "Task" && member.as_str() == "sleep" {
                                let res = self.alloc_val();
                                let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                self.current_instructions.push(Instruction {
                                    result: res,
                                    ty: Type::Void,
                                    op: Op::Call {
                                        func_name: "syntra_task_sleep".to_string(),
                                        args: vec![__a0],
                                    },
                                    span: *span,
                                });
                                self.value_types.insert(res, Type::Void);
                                return res;
                            }

                            if obj_name == "Channel" && member.as_str() == "select" {
                                let res = self.alloc_val();
                                let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                self.current_instructions.push(Instruction {
                                    result: res,
                                    ty: Type::Int,
                                    op: Op::Call {
                                        func_name: "syntra_channel_select".to_string(),
                                        args: vec![__a0],
                                    },
                                    span: *span,
                                });
                                self.value_types.insert(res, Type::Int);
                                return res;
                            }

                            if obj_name == "Dir" {
                                let (rt_fn, ret_ty, can_err): (&str, Type, bool) =
                                    match member.as_str() {
                                        "exists" => ("syntra_dir_exists", Type::Bool, false),
                                        "create" => ("syntra_dir_create", Type::Bool, true),
                                        "list" => (
                                            "syntra_dir_list",
                                            Type::Array(Box::new(Type::String)),
                                            true,
                                        ),
                                        "remove" => ("syntra_dir_remove", Type::Bool, false),
                                        _ => ("", Type::Void, false),
                                    };
                                if !rt_fn.is_empty() {
                                    if can_err {
                                        self.clear_native_error(*span);
                                    }
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: ret_ty.clone(),
                                        op: Op::Call {
                                            func_name: rt_fn.to_string(),
                                            args: vec![__a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, ret_ty);
                                    if can_err {
                                        self.propagate_native_error(*span);
                                    }
                                    return res;
                                }
                            }

                            if obj_name == "Signal" {
                                let (rt_fn, ret_ty): (&str, Type) = match member.as_str() {
                                    "trapShutdown" => ("syntra_signal_trap_shutdown", Type::Void),
                                    "shouldShutdown" => {
                                        ("syntra_signal_should_shutdown", Type::Bool)
                                    }
                                    "reset" => ("syntra_signal_reset", Type::Void),
                                    _ => ("", Type::Void),
                                };
                                if !rt_fn.is_empty() {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: ret_ty.clone(),
                                        op: Op::Call {
                                            func_name: rt_fn.to_string(),
                                            args: vec![],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, ret_ty);
                                    return res;
                                }
                            }

                            if obj_name == "TcpListener" {
                                if member == "bind" {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let ret_ty = Type::Class("TcpListener".to_string());
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    let __a1 = self.checked_arg(&arg_vals, 1, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: ret_ty.clone(),
                                        op: Op::Call {
                                            func_name: "syntra_tcp_bind".to_string(),
                                            args: vec![__a0, __a1],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, ret_ty);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                if member == "bindTls" {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let ret_ty = Type::Class("TcpListener".to_string());
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    let __a1 = self.checked_arg(&arg_vals, 1, member, *span);
                                    let __a2 = self.checked_arg(&arg_vals, 2, member, *span);
                                    let __a3 = self.checked_arg(&arg_vals, 3, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: ret_ty.clone(),
                                        op: Op::Call {
                                            func_name: "syntra_tcp_bind_tls".to_string(),
                                            args: vec![__a0, __a1, __a2, __a3],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, ret_ty);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                if member == "serveReactor" {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Int,
                                        op: Op::Call {
                                            func_name: "syntra_http_serve_reactor".to_string(),
                                            args: arg_vals,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Int);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                if member == "listen" {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let ret_ty = Type::Class("TcpListener".to_string());
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: ret_ty.clone(),
                                        op: Op::Call {
                                            func_name: "syntra_tcp_listen".to_string(),
                                            args: vec![__a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, ret_ty);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                if member == "listenTls" {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let ret_ty = Type::Class("TcpListener".to_string());
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    let __a1 = self.checked_arg(&arg_vals, 1, member, *span);
                                    let __a2 = self.checked_arg(&arg_vals, 2, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: ret_ty.clone(),
                                        op: Op::Call {
                                            func_name: "syntra_tcp_listen_tls".to_string(),
                                            args: vec![__a0, __a1, __a2],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, ret_ty);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                            }

                            if obj_name == "TcpStream" {
                                if member == "connect" {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let ret_ty = Type::Class("TcpStream".to_string());
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    let __a1 = self.checked_arg(&arg_vals, 1, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: ret_ty.clone(),
                                        op: Op::Call {
                                            func_name: "syntra_tcp_connect".to_string(),
                                            args: vec![__a0, __a1],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, ret_ty);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                if member == "connectTls" {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let ret_ty = Type::Class("TcpStream".to_string());
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    let __a1 = self.checked_arg(&arg_vals, 1, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: ret_ty.clone(),
                                        op: Op::Call {
                                            func_name: "syntra_tcp_connect_tls".to_string(),
                                            args: vec![__a0, __a1],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, ret_ty);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                if member == "connectTlsWithCa" {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let ret_ty = Type::Class("TcpStream".to_string());
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    let __a1 = self.checked_arg(&arg_vals, 1, member, *span);
                                    let __a2 = self.checked_arg(&arg_vals, 2, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: ret_ty.clone(),
                                        op: Op::Call {
                                            func_name: "syntra_tcp_connect_tls_ca".to_string(),
                                            args: vec![__a0, __a1, __a2],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, ret_ty);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                if member == "computeWsAccept" {
                                    let res = self.alloc_val();
                                    let ret_ty = Type::String;
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: ret_ty.clone(),
                                        op: Op::Call {
                                            func_name: "syntra_ws_compute_accept".to_string(),
                                            args: vec![__a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, ret_ty);
                                    return res;
                                }
                            }

                            if obj_name == "Arena" {
                                if member == "create" {
                                    let cap_val = if !arg_vals.is_empty() {
                                        arg_vals[0]
                                    } else {
                                        let default_cap = self.alloc_val();
                                        self.current_instructions.push(Instruction {
                                            result: default_cap,
                                            ty: Type::Int,
                                            op: Op::ConstInt(65536),
                                            span: *span,
                                        });
                                        self.value_types.insert(default_cap, Type::Int);
                                        default_cap
                                    };
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let ret_ty = Type::Class("Arena".to_string());
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: ret_ty.clone(),
                                        op: Op::Call {
                                            func_name: "syntra_arena_create".to_string(),
                                            args: vec![cap_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, ret_ty);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                if member == "scoped" {
                                    let default_cap = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: default_cap,
                                        ty: Type::Int,
                                        op: Op::ConstInt(65536),
                                        span: *span,
                                    });
                                    self.value_types.insert(default_cap, Type::Int);

                                    let arena_val = self.alloc_val();
                                    let arena_ty = Type::Class("Arena".to_string());
                                    self.current_instructions.push(Instruction {
                                        result: arena_val,
                                        ty: arena_ty.clone(),
                                        op: Op::Call {
                                            func_name: "syntra_arena_create".to_string(),
                                            args: vec![default_cap],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(arena_val, arena_ty);

                                    let dummy = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: dummy,
                                        ty: Type::Int,
                                        op: Op::Call {
                                            func_name: "syntra_invoke_fn1".to_string(),
                                            args: vec![__a0, arena_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(dummy, Type::Int);

                                    let destroy_res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: destroy_res,
                                        ty: Type::Void,
                                        op: Op::Call {
                                            func_name: "syntra_arena_destroy".to_string(),
                                            args: vec![arena_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(destroy_res, Type::Void);
                                    return dummy;
                                }
                            }

                            // Check if this is a user-defined namespace function call
                            let ns_fn_name = format!("{obj_name}_{member}");
                            if self.generic_functions.contains_key(&ns_fn_name)
                                || self.function_return_types.contains_key(&ns_fn_name)
                            {
                                let arg_tys: Vec<Type> = arg_vals
                                    .iter()
                                    .map(|v| {
                                        self.value_types.get(v).cloned().unwrap_or(Type::Unknown)
                                    })
                                    .collect();
                                let (target_fn, ret_ty) =
                                    self.resolve_called_function(&ns_fn_name, &arg_tys);
                                let res = self.alloc_val();
                                self.current_instructions.push(Instruction {
                                    result: res,
                                    ty: ret_ty.clone(),
                                    op: Op::Call {
                                        func_name: target_fn.clone(),
                                        args: arg_vals,
                                    },
                                    span: *span,
                                });
                                self.value_types.insert(res, ret_ty);
                                if !self.try_stack.is_empty()
                                    || self.may_throw_functions.contains(&ns_fn_name)
                                    || self.may_throw_functions.contains(&target_fn)
                                {
                                    self.propagate_native_error(*span);
                                }
                                return res;
                            }
                        } else if let Some((root_name, chain_name)) =
                            Self::extract_dotted_ident_chain(object)
                        {
                            // Qualified namespace-aliased static method or nested namespace function:
                            // e.g. `alias.Client.connect(...)` -> `alias_Client_connect`
                            if !self.variables.contains_key(&root_name)
                                && !self.parent_variable_types.contains_key(&root_name)
                            {
                                let ns_fn_name = format!("{chain_name}_{member}");
                                if self.generic_functions.contains_key(&ns_fn_name)
                                    || self.function_return_types.contains_key(&ns_fn_name)
                                {
                                    let arg_tys: Vec<Type> = arg_vals
                                        .iter()
                                        .map(|v| {
                                            self.value_types
                                                .get(v)
                                                .cloned()
                                                .unwrap_or(Type::Unknown)
                                        })
                                        .collect();
                                    let (target_fn, ret_ty) =
                                        self.resolve_called_function(&ns_fn_name, &arg_tys);
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: ret_ty.clone(),
                                        op: Op::Call {
                                            func_name: target_fn.clone(),
                                            args: arg_vals,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, ret_ty);
                                    if !self.try_stack.is_empty()
                                        || self.may_throw_functions.contains(&ns_fn_name)
                                        || self.may_throw_functions.contains(&target_fn)
                                    {
                                        self.propagate_native_error(*span);
                                    }
                                    return res;
                                }
                            }
                        }

                        let obj_val =
                            pre_lowered_obj.unwrap_or_else(|| self.lower_expression(object));
                        let obj_ty = self.value_types.get(&obj_val).cloned();

                        if obj_ty == Some(Type::String) {
                            match member.as_str() {
                                "length" | "len" => {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Int,
                                        op: Op::Call {
                                            func_name: "syntra_str_len".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Int);
                                    return res;
                                }
                                "byteLength" => {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Int,
                                        op: Op::Call {
                                            func_name: "syntra_str_byte_len".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Int);
                                    return res;
                                }
                                "isEmpty" => {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Bool,
                                        op: Op::Call {
                                            func_name: "syntra_str_is_empty".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Bool);
                                    return res;
                                }
                                "contains" => {
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Bool,
                                        op: Op::Call {
                                            func_name: "syntra_str_contains".to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Bool);
                                    return res;
                                }
                                "indexOf" => {
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Int,
                                        op: Op::Call {
                                            func_name: "syntra_str_index_of".to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Int);
                                    return res;
                                }
                                "startsWith" => {
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Bool,
                                        op: Op::Call {
                                            func_name: "syntra_str_starts_with".to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Bool);
                                    return res;
                                }
                                "endsWith" => {
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Bool,
                                        op: Op::Call {
                                            func_name: "syntra_str_ends_with".to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Bool);
                                    return res;
                                }
                                "toUpper" | "toUpperCase" => {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::String,
                                        op: Op::Call {
                                            func_name: "syntra_str_to_upper".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::String);
                                    return res;
                                }
                                "toLower" | "toLowerCase" => {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::String,
                                        op: Op::Call {
                                            func_name: "syntra_str_to_lower".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::String);
                                    return res;
                                }
                                "trim" => {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::String,
                                        op: Op::Call {
                                            func_name: "syntra_str_trim".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::String);
                                    return res;
                                }
                                "slice" | "substring" => {
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    let __a1 = self.checked_arg(&arg_vals, 1, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::String,
                                        op: Op::Call {
                                            func_name: "syntra_str_slice".to_string(),
                                            args: vec![obj_val, __a0, __a1],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::String);
                                    return res;
                                }
                                "charAt" => {
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::String,
                                        op: Op::Call {
                                            func_name: "syntra_str_char_at".to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::String);
                                    return res;
                                }
                                "charCodeAt" => {
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Int,
                                        op: Op::Call {
                                            func_name: "syntra_str_char_code_at".to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Int);
                                    return res;
                                }
                                "replace" => {
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    let __a1 = self.checked_arg(&arg_vals, 1, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::String,
                                        op: Op::Call {
                                            func_name: "syntra_str_replace".to_string(),
                                            args: vec![obj_val, __a0, __a1],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::String);
                                    return res;
                                }
                                "split" => {
                                    let res = self.alloc_val();
                                    let arr_ty = Type::Array(Box::new(Type::String));
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: arr_ty.clone(),
                                        op: Op::Call {
                                            func_name: "syntra_str_split".to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, arr_ty);
                                    return res;
                                }
                                "toInt" => {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Int,
                                        op: Op::Call {
                                            func_name: "syntra_str_to_int".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Int);
                                    return res;
                                }
                                _ => {}
                            }
                        }

                        if matches!(obj_ty, Some(Type::Array(_))) {
                            match member.as_str() {
                                "length" | "len" => {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Int,
                                        op: Op::ArrayLength { array: obj_val },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Int);
                                    return res;
                                }
                                "isEmpty" => {
                                    let len_val = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: len_val,
                                        ty: Type::Int,
                                        op: Op::ArrayLength { array: obj_val },
                                        span: *span,
                                    });
                                    self.value_types.insert(len_val, Type::Int);

                                    let zero = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: zero,
                                        ty: Type::Int,
                                        op: Op::ConstInt(0),
                                        span: *span,
                                    });
                                    self.value_types.insert(zero, Type::Int);

                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Bool,
                                        op: Op::Binary {
                                            op: syntra_syntax::ast::BinaryOp::EqualEqual,
                                            left: len_val,
                                            right: zero,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Bool);
                                    return res;
                                }
                                "join" => {
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::String,
                                        op: Op::Call {
                                            func_name: "syntra_array_join".to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::String);
                                    return res;
                                }
                                "push" => {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Int,
                                        op: Op::Call {
                                            func_name: "syntra_array_push".to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Int);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                "get" => {
                                    let elem_ty = match self
                                        .value_types
                                        .get(&obj_val)
                                        .cloned()
                                        .or_else(|| self.get_object_type(object))
                                    {
                                        Some(Type::Array(inner)) => *inner,
                                        _ => Type::Unknown,
                                    };
                                    let func_name = if elem_ty == Type::Float {
                                        "syntra_array_get_checked_float"
                                    } else {
                                        "syntra_array_get_checked"
                                    };
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: elem_ty.clone(),
                                        op: Op::Call {
                                            func_name: func_name.to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, elem_ty);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                _ => {}
                            }
                        }

                        let obj_cls = match self.value_types.get(&obj_val) {
                            Some(Type::Class(cls)) => Some(cls.clone()),
                            Some(Type::GenericInstance(cls, _)) => Some(cls.clone()),
                            _ => self.get_object_class(object),
                        };
                        let cls_name = obj_cls.unwrap_or_else(|| "Unknown".to_string());

                        if cls_name == "File" {
                            match member.as_str() {
                                "readText" => {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::String,
                                        op: Op::Call {
                                            func_name: "File_readText".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::String);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                "readLines" => {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let arr_ty = Type::Array(Box::new(Type::String));
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: arr_ty.clone(),
                                        op: Op::Call {
                                            func_name: "File_readLines".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, arr_ty);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                _ => {}
                            }
                        }

                        if cls_name == "Map" {
                            match member.as_str() {
                                "set" => {
                                    let __k = self.checked_arg(&arg_vals, 0, member, *span);
                                    let __v = self.checked_arg(&arg_vals, 1, member, *span);
                                    return self.emit_map_set(obj_val, __k, __v, *span);
                                }
                                "get" => {
                                    let __k = self.checked_arg(&arg_vals, 0, member, *span);
                                    return self.emit_map_get(object, obj_val, __k, *span);
                                }
                                "has" => {
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Bool,
                                        op: Op::Call {
                                            func_name: "syntra_map_has".to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Bool);
                                    return res;
                                }
                                "remove" | "delete" => {
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Bool,
                                        op: Op::Call {
                                            func_name: "syntra_map_remove".to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Bool);
                                    return res;
                                }
                                "len" | "size" => {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Int,
                                        op: Op::Call {
                                            func_name: "syntra_map_len".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Int);
                                    return res;
                                }
                                "keys" => {
                                    let res = self.alloc_val();
                                    let arr_ty = Type::Array(Box::new(Type::String));
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: arr_ty.clone(),
                                        op: Op::Call {
                                            func_name: "syntra_map_keys".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, arr_ty);
                                    return res;
                                }
                                "values" => {
                                    let res = self.alloc_val();
                                    let value_ty = self
                                        .resolve_map_value_type(object, obj_val)
                                        .unwrap_or(Type::Unknown);
                                    let arr_ty = Type::Array(Box::new(value_ty));
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: arr_ty.clone(),
                                        op: Op::Call {
                                            func_name: "syntra_map_values".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, arr_ty);
                                    return res;
                                }
                                "clear" => {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Void,
                                        op: Op::Call {
                                            func_name: "syntra_map_clear".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Void);
                                    return res;
                                }
                                _ => {}
                            }
                        }

                        if cls_name == "Task" {
                            match member.as_str() {
                                "join" | "wait" | "await" => {
                                    return self.emit_task_join(Some(object), obj_val, *span);
                                }
                                _ => {}
                            }
                        }

                        if cls_name == "Channel" {
                            match member.as_str() {
                                "send" => {
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Void,
                                        op: Op::Call {
                                            func_name: "syntra_channel_send".to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Void);
                                    return res;
                                }
                                "recv" => {
                                    let mut ret_ty = Type::Int;
                                    if let Some(Type::GenericInstance(_, gen_args)) =
                                        self.get_object_type(object)
                                    {
                                        if !gen_args.is_empty() {
                                            ret_ty = gen_args[0].clone();
                                        }
                                    }
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: ret_ty.clone(),
                                        op: Op::Call {
                                            func_name: "syntra_channel_recv".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, ret_ty);
                                    return res;
                                }
                                "close" => {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Void,
                                        op: Op::Call {
                                            func_name: "syntra_channel_close".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Void);
                                    return res;
                                }
                                "len" | "size" => {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Int,
                                        op: Op::Call {
                                            func_name: "syntra_channel_len".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Int);
                                    return res;
                                }
                                "isEmpty" => {
                                    let len_res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: len_res,
                                        ty: Type::Int,
                                        op: Op::Call {
                                            func_name: "syntra_channel_len".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(len_res, Type::Int);
                                    let zero = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: zero,
                                        ty: Type::Int,
                                        op: Op::ConstInt(0),
                                        span: *span,
                                    });
                                    self.value_types.insert(zero, Type::Int);
                                    let eq_res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: eq_res,
                                        ty: Type::Bool,
                                        op: Op::Binary {
                                            op: BinaryOp::EqualEqual,
                                            left: len_res,
                                            right: zero,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(eq_res, Type::Bool);
                                    return eq_res;
                                }
                                "tryRecv" => {
                                    let mut ret_ty = Type::Int;
                                    if let Some(Type::GenericInstance(_, gen_args)) =
                                        self.get_object_type(object)
                                    {
                                        if !gen_args.is_empty() {
                                            ret_ty = gen_args[0].clone();
                                        }
                                    }
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: ret_ty.clone(),
                                        op: Op::Call {
                                            func_name: "syntra_channel_try_recv".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, ret_ty);
                                    return res;
                                }
                                "trySend" => {
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Bool,
                                        op: Op::Call {
                                            func_name: "syntra_channel_try_send".to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Bool);
                                    return res;
                                }
                                _ => {}
                            }
                        }

                        if cls_name == "ThreadPool" {
                            match member.as_str() {
                                "submit" => {
                                    let closure_val = self.checked_arg(&arg_vals, 0, member, *span);
                                    let has_arg_val = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: has_arg_val,
                                        ty: Type::Int,
                                        op: Op::ConstInt(if arg_vals.len() > 1 { 1 } else { 0 }),
                                        span: *span,
                                    });
                                    self.value_types.insert(has_arg_val, Type::Int);

                                    let user_arg = if arg_vals.len() > 1 {
                                        arg_vals[1]
                                    } else {
                                        let zero = self.alloc_val();
                                        self.current_instructions.push(Instruction {
                                            result: zero,
                                            ty: Type::Int,
                                            op: Op::ConstInt(0),
                                            span: *span,
                                        });
                                        self.value_types.insert(zero, Type::Int);
                                        zero
                                    };

                                    let task_val = self.alloc_val();
                                    let task_ret_ty = match self.value_types.get(&closure_val) {
                                        Some(Type::Function { return_type, .. }) => {
                                            (**return_type).clone()
                                        }
                                        _ => Type::Unknown,
                                    };
                                    let task_ty = Type::GenericInstance(
                                        "Task".to_string(),
                                        vec![task_ret_ty],
                                    );
                                    self.current_instructions.push(Instruction {
                                        result: task_val,
                                        ty: task_ty.clone(),
                                        op: Op::Call {
                                            func_name: "syntra_threadpool_submit_closure"
                                                .to_string(),
                                            args: vec![obj_val, closure_val, has_arg_val, user_arg],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(task_val, task_ty);
                                    return task_val;
                                }
                                "trySubmit" => {
                                    let closure_val = self.checked_arg(&arg_vals, 0, member, *span);
                                    let has_arg_val = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: has_arg_val,
                                        ty: Type::Int,
                                        op: Op::ConstInt(if arg_vals.len() > 1 { 1 } else { 0 }),
                                        span: *span,
                                    });
                                    self.value_types.insert(has_arg_val, Type::Int);
                                    let user_arg = if arg_vals.len() > 1 {
                                        arg_vals[1]
                                    } else {
                                        let zero = self.alloc_val();
                                        self.current_instructions.push(Instruction {
                                            result: zero,
                                            ty: Type::Int,
                                            op: Op::ConstInt(0),
                                            span: *span,
                                        });
                                        self.value_types.insert(zero, Type::Int);
                                        zero
                                    };
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Bool,
                                        op: Op::Call {
                                            func_name: "syntra_threadpool_try_submit_closure"
                                                .to_string(),
                                            args: vec![obj_val, closure_val, has_arg_val, user_arg],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Bool);
                                    return res;
                                }
                                "workers" => {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Int,
                                        op: Op::Call {
                                            func_name: "syntra_threadpool_workers".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Int);
                                    return res;
                                }
                                "shutdown" => {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Void,
                                        op: Op::Call {
                                            func_name: "syntra_threadpool_shutdown".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Void);
                                    return res;
                                }
                                _ => {}
                            }
                        }

                        if cls_name == "TcpListener" {
                            match member.as_str() {
                                "acceptRaw" => {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let stream_ty = Type::Class("TcpStream".to_string());
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: stream_ty.clone(),
                                        op: Op::Call {
                                            func_name: "syntra_tcp_accept_raw".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, stream_ty);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                "accept" => {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let stream_ty = Type::Class("TcpStream".to_string());
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: stream_ty.clone(),
                                        op: Op::Call {
                                            func_name: "syntra_tcp_accept".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, stream_ty);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                "port" => {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Int,
                                        op: Op::Call {
                                            func_name: "syntra_tcp_listener_port".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Int);
                                    return res;
                                }
                                "close" => {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Void,
                                        op: Op::Call {
                                            func_name: "syntra_tcp_listener_close".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Void);
                                    return res;
                                }
                                _ => {}
                            }
                        }

                        if cls_name == "Mutex" {
                            let (rt_fn, ret_ty): (&str, Type) = match member.as_str() {
                                "lock" => ("syntra_mutex_lock", Type::Void),
                                "unlock" => ("syntra_mutex_unlock", Type::Void),
                                "tryLock" => ("syntra_mutex_try_lock", Type::Bool),
                                _ => ("", Type::Void),
                            };
                            if !rt_fn.is_empty() {
                                let res = self.alloc_val();
                                self.current_instructions.push(Instruction {
                                    result: res,
                                    ty: ret_ty.clone(),
                                    op: Op::Call {
                                        func_name: rt_fn.to_string(),
                                        args: vec![obj_val],
                                    },
                                    span: *span,
                                });
                                self.value_types.insert(res, ret_ty);
                                return res;
                            }
                        }

                        if cls_name == "AtomicInt" {
                            match member.as_str() {
                                "load" => {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Int,
                                        op: Op::Call {
                                            func_name: "syntra_atomic_load".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Int);
                                    return res;
                                }
                                "store" => {
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Void,
                                        op: Op::Call {
                                            func_name: "syntra_atomic_store".to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Void);
                                    return res;
                                }
                                "fetchAdd" | "fetchSub" => {
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    let res = self.alloc_val();
                                    let rt_fn = if member == "fetchAdd" {
                                        "syntra_atomic_fetch_add"
                                    } else {
                                        "syntra_atomic_fetch_sub"
                                    };
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Int,
                                        op: Op::Call {
                                            func_name: rt_fn.to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Int);
                                    return res;
                                }
                                "compareExchange" => {
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    let __a1 = self.checked_arg(&arg_vals, 1, member, *span);
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Bool,
                                        op: Op::Call {
                                            func_name: "syntra_atomic_compare_exchange".to_string(),
                                            args: vec![obj_val, __a0, __a1],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Bool);
                                    return res;
                                }
                                _ => {}
                            }
                        }

                        if cls_name == "TcpStream" {
                            match member.as_str() {
                                "setReadTimeout" | "setWriteTimeout" => {
                                    self.clear_native_error(*span);
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    let res = self.alloc_val();
                                    let rt_fn = if member == "setReadTimeout" {
                                        "syntra_tcp_set_read_timeout"
                                    } else {
                                        "syntra_tcp_set_write_timeout"
                                    };
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Void,
                                        op: Op::Call {
                                            func_name: rt_fn.to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Void);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                "peerAddr" | "localAddr" => {
                                    let res = self.alloc_val();
                                    let rt_fn = if member == "peerAddr" {
                                        "syntra_tcp_peer_addr"
                                    } else {
                                        "syntra_tcp_local_addr"
                                    };
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::String,
                                        op: Op::Call {
                                            func_name: rt_fn.to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::String);
                                    return res;
                                }
                                "lastReadTimedOut" => {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Bool,
                                        op: Op::Call {
                                            func_name: "syntra_tcp_last_read_timed_out".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Bool);
                                    return res;
                                }
                                "read" => {
                                    self.clear_native_error(*span);
                                    let max_len_val = if !arg_vals.is_empty() {
                                        arg_vals[0]
                                    } else {
                                        let default_max = self.alloc_val();
                                        self.current_instructions.push(Instruction {
                                            result: default_max,
                                            ty: Type::Int,
                                            op: Op::ConstInt(65536),
                                            span: *span,
                                        });
                                        self.value_types.insert(default_max, Type::Int);
                                        default_max
                                    };
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::String,
                                        op: Op::Call {
                                            func_name: "syntra_tcp_read".to_string(),
                                            args: vec![obj_val, max_len_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::String);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                "write" => {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Int,
                                        op: Op::Call {
                                            func_name: "syntra_tcp_write".to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Int);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                "close" => {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Void,
                                        op: Op::Call {
                                            func_name: "syntra_tcp_listener_close".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Void);
                                    return res;
                                }
                                "startTls" => {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Void,
                                        op: Op::Call {
                                            func_name: "syntra_tcp_start_tls".to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Void);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                "startTlsWithCa" => {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    let __a1 = self.checked_arg(&arg_vals, 1, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Void,
                                        op: Op::Call {
                                            func_name: "syntra_tcp_start_tls_ca".to_string(),
                                            args: vec![obj_val, __a0, __a1],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Void);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                "acceptTls" => {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    let __a1 = self.checked_arg(&arg_vals, 1, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Void,
                                        op: Op::Call {
                                            func_name: "syntra_tcp_accept_tls".to_string(),
                                            args: vec![obj_val, __a0, __a1],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Void);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                "readWsFrame" => {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::String,
                                        op: Op::Call {
                                            func_name: "syntra_tcp_read_ws_frame".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::String);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                "readWsClientFrame" => {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::String,
                                        op: Op::Call {
                                            func_name: "syntra_tcp_read_ws_client_frame"
                                                .to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::String);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                "readWsBinaryFrame" | "readWsFrameBytes" => {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let arr_ty = Type::Array(Box::new(Type::Int));
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: arr_ty.clone(),
                                        op: Op::Call {
                                            func_name: "syntra_tcp_read_ws_binary_frame"
                                                .to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, arr_ty);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                "readWsClientBinaryFrame" => {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let arr_ty = Type::Array(Box::new(Type::Int));
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: arr_ty.clone(),
                                        op: Op::Call {
                                            func_name: "syntra_tcp_read_ws_client_binary_frame"
                                                .to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, arr_ty);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                "readBytes" => {
                                    let max_arg = if let Some(&v) = arg_vals.first() {
                                        v
                                    } else {
                                        let c = self.alloc_val();
                                        self.current_instructions.push(Instruction {
                                            result: c,
                                            ty: Type::Int,
                                            op: Op::ConstInt(65536),
                                            span: *span,
                                        });
                                        self.value_types.insert(c, Type::Int);
                                        c
                                    };
                                    let res = self.alloc_val();
                                    let arr_ty = Type::Array(Box::new(Type::Int));
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: arr_ty.clone(),
                                        op: Op::Call {
                                            func_name: "syntra_tcp_read_bytes".to_string(),
                                            args: vec![obj_val, max_arg],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, arr_ty);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                "writeBytes" => {
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Int,
                                        op: Op::Call {
                                            func_name: "syntra_tcp_write_bytes".to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Int);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                "writeWsFrame" => {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Int,
                                        op: Op::Call {
                                            func_name: "syntra_tcp_write_ws_frame".to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Int);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                "writeWsClientFrame" => {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Int,
                                        op: Op::Call {
                                            func_name: "syntra_tcp_write_ws_client_frame"
                                                .to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Int);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                "writeWsBinaryFrame" => {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Int,
                                        op: Op::Call {
                                            func_name: "syntra_tcp_write_ws_binary_frame"
                                                .to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Int);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                "writeWsClientBinaryFrame" => {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Int,
                                        op: Op::Call {
                                            func_name: "syntra_tcp_write_ws_client_binary_frame"
                                                .to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Int);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                "writeWsPing" => {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Int,
                                        op: Op::Call {
                                            func_name: "syntra_tcp_write_ws_ping".to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Int);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                "writeWsPong" => {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Int,
                                        op: Op::Call {
                                            func_name: "syntra_tcp_write_ws_pong".to_string(),
                                            args: vec![obj_val, __a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Int);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                "writeWsClose" => {
                                    self.clear_native_error(*span);
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    let __a1 = self.checked_arg(&arg_vals, 1, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Int,
                                        op: Op::Call {
                                            func_name: "syntra_tcp_write_ws_close".to_string(),
                                            args: vec![obj_val, __a0, __a1],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Int);
                                    self.propagate_native_error(*span);
                                    return res;
                                }
                                _ => {}
                            }
                        }

                        if cls_name == "Arena" {
                            match member.as_str() {
                                "alloc" => {
                                    let obj_to_alloc =
                                        self.checked_arg(&arg_vals, 0, member, *span);
                                    let size_val = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: size_val,
                                        ty: Type::Int,
                                        op: Op::ConstInt(64),
                                        span: *span,
                                    });
                                    self.value_types.insert(size_val, Type::Int);

                                    self.clear_native_error(*span);
                                    let alloc_call = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: alloc_call,
                                        ty: Type::Class("Arena".to_string()),
                                        op: Op::Call {
                                            func_name: "syntra_arena_alloc".to_string(),
                                            args: vec![obj_val, size_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types
                                        .insert(alloc_call, Type::Class("Arena".to_string()));
                                    self.propagate_native_error(*span);

                                    return obj_to_alloc;
                                }
                                "reset" => {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Void,
                                        op: Op::Call {
                                            func_name: "syntra_arena_reset".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Void);
                                    return res;
                                }
                                "destroy" => {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Void,
                                        op: Op::Call {
                                            func_name: "syntra_arena_destroy".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Void);
                                    return res;
                                }
                                "allocatedBytes" => {
                                    let res = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: Type::Int,
                                        op: Op::Call {
                                            func_name: "syntra_arena_bytes_allocated".to_string(),
                                            args: vec![obj_val],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, Type::Int);
                                    return res;
                                }
                                _ => {}
                            }
                        }

                        if cls_name == "Route" {
                            let route_offsets = self.class_layouts.get("Route").map(|layout| {
                                let offset =
                                    |name: &str| layout.fields.get(name).map(|field| field.offset);
                                (
                                    offset("middlewaresList"),
                                    offset("routeTag"),
                                    offset("routeSummary"),
                                    offset("routeDescription"),
                                    offset("requestSchemaName"),
                                    offset("requestSchemaJson"),
                                    offset("responseStatusCode"),
                                    offset("responseDescription"),
                                    offset("responseSchemaName"),
                                    offset("responseSchemaJson"),
                                )
                            });
                            if let Some((
                                Some(middlewares_offset),
                                Some(route_tag_offset),
                                Some(route_summary_offset),
                                Some(route_description_offset),
                                Some(request_schema_name_offset),
                                Some(request_schema_json_offset),
                                Some(response_status_code_offset),
                                Some(response_description_offset),
                                Some(response_schema_name_offset),
                                Some(response_schema_json_offset),
                            )) = route_offsets
                            {
                                if member == "with" {
                                    let m_list = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: m_list,
                                        ty: Type::Array(Box::new(Type::Unknown)),
                                        op: Op::GetField {
                                            object: obj_val,
                                            field_name: "middlewaresList".to_string(),
                                            offset: middlewares_offset,
                                        },
                                        span: *span,
                                    });
                                    self.value_types
                                        .insert(m_list, Type::Array(Box::new(Type::Unknown)));

                                    for arg in arg_vals {
                                        self.clear_native_error(*span);
                                        let dummy = self.alloc_val();
                                        self.current_instructions.push(Instruction {
                                            result: dummy,
                                            ty: Type::Int,
                                            op: Op::Call {
                                                func_name: "syntra_array_push".to_string(),
                                                args: vec![m_list, arg],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(dummy, Type::Int);
                                        self.propagate_native_error(*span);
                                    }
                                    return obj_val;
                                }
                                if member == "tag" {
                                    let dummy = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: dummy,
                                        ty: Type::Void,
                                        op: Op::SetField {
                                            object: obj_val,
                                            field_name: "routeTag".to_string(),
                                            offset: route_tag_offset,
                                            val: __a0,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(dummy, Type::Void);
                                    return obj_val;
                                }
                                if member == "summary" {
                                    let dummy = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: dummy,
                                        ty: Type::Void,
                                        op: Op::SetField {
                                            object: obj_val,
                                            field_name: "routeSummary".to_string(),
                                            offset: route_summary_offset,
                                            val: __a0,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(dummy, Type::Void);
                                    return obj_val;
                                }
                                if member == "description" {
                                    let dummy = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: dummy,
                                        ty: Type::Void,
                                        op: Op::SetField {
                                            object: obj_val,
                                            field_name: "routeDescription".to_string(),
                                            offset: route_description_offset,
                                            val: __a0,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(dummy, Type::Void);
                                    return obj_val;
                                }
                                if member == "request" || member == "body" {
                                    let dummy1 = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: dummy1,
                                        ty: Type::Void,
                                        op: Op::SetField {
                                            object: obj_val,
                                            field_name: "requestSchemaName".to_string(),
                                            offset: request_schema_name_offset,
                                            val: __a0,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(dummy1, Type::Void);

                                    let schema_json = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                    self.current_instructions.push(Instruction {
                                        result: schema_json,
                                        ty: Type::String,
                                        op: Op::Call {
                                            func_name: "syntra_schema_describe".to_string(),
                                            args: vec![__a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(schema_json, Type::String);

                                    let dummy2 = self.alloc_val();
                                    self.current_instructions.push(Instruction {
                                        result: dummy2,
                                        ty: Type::Void,
                                        op: Op::SetField {
                                            object: obj_val,
                                            field_name: "requestSchemaJson".to_string(),
                                            offset: request_schema_json_offset,
                                            val: schema_json,
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(dummy2, Type::Void);
                                    return obj_val;
                                }
                                if member == "response" {
                                    if arg_vals.len() == 2 {
                                        let dummy1 = self.alloc_val();
                                        let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                        self.current_instructions.push(Instruction {
                                            result: dummy1,
                                            ty: Type::Void,
                                            op: Op::SetField {
                                                object: obj_val,
                                                field_name: "responseStatusCode".to_string(),
                                                offset: response_status_code_offset,
                                                val: __a0,
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(dummy1, Type::Void);

                                        let dummy2 = self.alloc_val();
                                        let __a1 = self.checked_arg(&arg_vals, 1, member, *span);
                                        self.current_instructions.push(Instruction {
                                            result: dummy2,
                                            ty: Type::Void,
                                            op: Op::SetField {
                                                object: obj_val,
                                                field_name: "responseDescription".to_string(),
                                                offset: response_description_offset,
                                                val: __a1,
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(dummy2, Type::Void);
                                    } else if arg_vals.len() >= 3 {
                                        let dummy1 = self.alloc_val();
                                        let __a0 = self.checked_arg(&arg_vals, 0, member, *span);
                                        self.current_instructions.push(Instruction {
                                            result: dummy1,
                                            ty: Type::Void,
                                            op: Op::SetField {
                                                object: obj_val,
                                                field_name: "responseStatusCode".to_string(),
                                                offset: response_status_code_offset,
                                                val: __a0,
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(dummy1, Type::Void);

                                        let dummy2 = self.alloc_val();
                                        let __a1 = self.checked_arg(&arg_vals, 1, member, *span);
                                        self.current_instructions.push(Instruction {
                                            result: dummy2,
                                            ty: Type::Void,
                                            op: Op::SetField {
                                                object: obj_val,
                                                field_name: "responseSchemaName".to_string(),
                                                offset: response_schema_name_offset,
                                                val: __a1,
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(dummy2, Type::Void);

                                        let schema_json = self.alloc_val();
                                        let __a1 = self.checked_arg(&arg_vals, 1, member, *span);
                                        self.current_instructions.push(Instruction {
                                            result: schema_json,
                                            ty: Type::String,
                                            op: Op::Call {
                                                func_name: "syntra_schema_describe".to_string(),
                                                args: vec![__a1],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(schema_json, Type::String);

                                        let dummy3 = self.alloc_val();
                                        self.current_instructions.push(Instruction {
                                            result: dummy3,
                                            ty: Type::Void,
                                            op: Op::SetField {
                                                object: obj_val,
                                                field_name: "responseSchemaJson".to_string(),
                                                offset: response_schema_json_offset,
                                                val: schema_json,
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(dummy3, Type::Void);

                                        let dummy4 = self.alloc_val();
                                        let __a2 = self.checked_arg(&arg_vals, 2, member, *span);
                                        self.current_instructions.push(Instruction {
                                            result: dummy4,
                                            ty: Type::Void,
                                            op: Op::SetField {
                                                object: obj_val,
                                                field_name: "responseDescription".to_string(),
                                                offset: response_description_offset,
                                                val: __a2,
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(dummy4, Type::Void);
                                    }
                                    return obj_val;
                                }
                            }
                        }

                        if !self
                            .method_return_types
                            .contains_key(&(cls_name.clone(), member.clone()))
                        {
                            let field_info = self
                                .class_layouts
                                .get(&cls_name)
                                .and_then(|l| l.fields.get(member))
                                .map(|f| (f.offset, f.ty.clone()));

                            if let Some((offset, f_ty)) = field_info {
                                let fn_ptr = self.alloc_val();
                                self.current_instructions.push(Instruction {
                                    result: fn_ptr,
                                    ty: f_ty.clone(),
                                    op: Op::GetField {
                                        object: obj_val,
                                        field_name: member.clone(),
                                        offset,
                                    },
                                    span: *span,
                                });
                                self.value_types.insert(fn_ptr, f_ty.clone());

                                let ret_ty = match f_ty {
                                    Type::Function { return_type, .. } => *return_type,
                                    _ => Type::Unknown,
                                };
                                return self.emit_invoke_callable(fn_ptr, &arg_vals, ret_ty, *span);
                            }
                        }

                        // Interface dynamic dispatch: dispatch via runtime `syntra_obj_get_type(obj)` across implementors.
                        if let Some(Type::Interface(iface_name)) =
                            self.value_types.get(&obj_val).cloned()
                        {
                            let ret_ty = self
                                .interface_methods
                                .get(&(iface_name.clone(), member.clone()))
                                .cloned()
                                .unwrap_or(Type::Void);
                            let impls: Vec<String> = self
                                .interface_implementors
                                .get(&iface_name)
                                .cloned()
                                .unwrap_or_default();
                            return self.emit_polymorphic_method_dispatch(
                                obj_val, &impls, None, member, &arg_vals, ret_ty, *span,
                            );
                        }

                        // Resolve inherited method owner and check for subclass overrides (virtual dispatch).
                        let is_super_call = matches!(object.as_ref(), Expr::Super(_));
                        let dispatch_cls = if is_super_call {
                            self.current_class
                                .as_ref()
                                .and_then(|c| self.class_parents.get(c))
                                .cloned()
                                .unwrap_or_else(|| cls_name.clone())
                        } else {
                            cls_name.clone()
                        };
                        let owner_cls = self
                            .method_owners
                            .get(&(dispatch_cls.clone(), member.clone()))
                            .cloned()
                            .unwrap_or_else(|| dispatch_cls.clone());
                        let mangled_fn = format!("{owner_cls}_{member}");

                        let mut ret_ty = self
                            .method_return_types
                            .get(&(dispatch_cls.clone(), member.clone()))
                            .or_else(|| {
                                self.method_return_types
                                    .get(&(owner_cls.clone(), member.clone()))
                            })
                            .cloned()
                            .unwrap_or(Type::Void);

                        if let Some(Type::GenericInstance(_, gen_args)) =
                            self.get_object_type(object)
                        {
                            if let Some(params) = self.class_generic_params.get(&cls_name) {
                                if let Type::GenericParam(p_name) | Type::Class(p_name) = &ret_ty {
                                    if let Some(idx) = params.iter().position(|p| p == p_name) {
                                        if let Some(concrete_ty) = gen_args.get(idx) {
                                            ret_ty = concrete_ty.clone();
                                        }
                                    }
                                }
                            }
                        }

                        if !is_super_call {
                            let overriding_subclasses =
                                self.find_overriding_subclasses(&dispatch_cls, member, &owner_cls);
                            if !overriding_subclasses.is_empty() {
                                return self.emit_polymorphic_method_dispatch(
                                    obj_val,
                                    &overriding_subclasses,
                                    Some(&mangled_fn),
                                    member,
                                    &arg_vals,
                                    ret_ty,
                                    *span,
                                );
                            }
                        }

                        let mut full_args = vec![obj_val];
                        full_args.extend(arg_vals);

                        let res = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: res,
                            ty: ret_ty.clone(),
                            op: Op::Call {
                                func_name: mangled_fn.clone(),
                                args: full_args,
                            },
                            span: *span,
                        });
                        self.value_types.insert(res, ret_ty);
                        if !self.try_stack.is_empty()
                            || self.may_throw_functions.contains(&mangled_fn)
                            || self.specialized_class_origins.get(&cls_name).is_some_and(
                                |(orig, _)| {
                                    self.may_throw_functions
                                        .contains(&format!("{orig}_{member}"))
                                },
                            )
                        {
                            self.propagate_native_error(*span);
                        }
                        res
                    }
                    Expr::Super(_) => {
                        // `super(args...)`: inline parent constructor body keeping current `this`.
                        let parent_cls_name = self
                            .current_class
                            .as_ref()
                            .and_then(|c| self.class_parents.get(c))
                            .cloned();
                        if let Some(pname) = parent_cls_name {
                            if let Some(pdecl) = self.class_decls.get(&pname).cloned() {
                                for m in &pdecl.members {
                                    if let ClassMember::Constructor(pctor) = m {
                                        let pnames: Vec<String> =
                                            pctor.params.iter().map(|p| p.name.clone()).collect();
                                        let saved = self.snapshot_variable_bindings(pnames);
                                        for (p, &aval) in pctor.params.iter().zip(arg_vals.iter()) {
                                            let raw_ty = Type::from_ast(&p.ty);
                                            let pty = self.resolve_sir_type(&raw_ty);
                                            self.emit_init_variable_slot(
                                                &p.name, pty, aval, false, p.span,
                                            );
                                        }
                                        let prev_cls = self.current_class.replace(pname.clone());
                                        let _ = self.lower_block_stmts(&pctor.body);
                                        self.current_class = prev_cls;
                                        self.restore_variable_bindings(saved);
                                        break;
                                    }
                                }
                            }
                        }
                        let res = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: res,
                            ty: Type::Int,
                            op: Op::ConstInt(0),
                            span: *span,
                        });
                        self.value_types.insert(res, Type::Int);
                        res
                    }
                    Expr::Variable(name, _) => {
                        if name == "readln" {
                            self.clear_native_error(*span);
                            let res = self.alloc_val();
                            self.current_instructions.push(Instruction {
                                result: res,
                                ty: Type::String,
                                op: Op::Call {
                                    func_name: "syntra_readln".to_string(),
                                    args: Vec::new(),
                                },
                                span: *span,
                            });
                            self.value_types.insert(res, Type::String);
                            self.propagate_native_error(*span);
                            return res;
                        }
                        // Built-in functions with multi-arg folding support
                        if name == "min" || name == "max" {
                            if arg_vals.is_empty() {
                                let res = self.alloc_val();
                                self.current_instructions.push(Instruction {
                                    result: res,
                                    ty: Type::Int,
                                    op: Op::ConstInt(0),
                                    span: *span,
                                });
                                self.value_types.insert(res, Type::Int);
                                return res;
                            }

                            if arg_vals.len() == 1 {
                                let first_ty = self.value_types.get(&arg_vals[0]).cloned();
                                if let Some(Type::Array(inner)) = first_ty {
                                    let is_float_arr = *inner == Type::Float;
                                    let arr_fn_symbol = match (name.as_str(), is_float_arr) {
                                        ("min", true) => "syntra_array_min_f64",
                                        ("min", false) => "syntra_array_min",
                                        (_, true) => "syntra_array_max_f64",
                                        (_, false) => "syntra_array_max",
                                    };
                                    let res_ty = if is_float_arr { Type::Float } else { Type::Int };
                                    let res = self.alloc_val();
                                    let __a0 = self.checked_arg(&arg_vals, 0, name, *span);
                                    self.current_instructions.push(Instruction {
                                        result: res,
                                        ty: res_ty.clone(),
                                        op: Op::Call {
                                            func_name: arr_fn_symbol.to_string(),
                                            args: vec![__a0],
                                        },
                                        span: *span,
                                    });
                                    self.value_types.insert(res, res_ty);
                                    return res;
                                }
                                return arg_vals[0];
                            }

                            let any_float = arg_vals
                                .iter()
                                .any(|v| self.value_types.get(v) == Some(&Type::Float));
                            let fn_symbol = match (name.as_str(), any_float) {
                                ("min", true) => "syntra_math_min_f64",
                                ("min", false) => "syntra_math_min",
                                (_, true) => "syntra_math_max_f64",
                                (_, false) => "syntra_math_max",
                            };
                            let res_ty = if any_float { Type::Float } else { Type::Int };

                            let mut curr = arg_vals[0];
                            for next_val in &arg_vals[1..] {
                                let fold_res = self.alloc_val();
                                self.current_instructions.push(Instruction {
                                    result: fold_res,
                                    ty: res_ty.clone(),
                                    op: Op::Call {
                                        func_name: fn_symbol.to_string(),
                                        args: vec![curr, *next_val],
                                    },
                                    span: *span,
                                });
                                self.value_types.insert(fold_res, res_ty.clone());
                                curr = fold_res;
                            }
                            return curr;
                        }

                        if name == "abs" {
                            let arg = if let Some(v) = arg_vals.first() {
                                *v
                            } else {
                                let zero = self.alloc_val();
                                self.current_instructions.push(Instruction {
                                    result: zero,
                                    ty: Type::Int,
                                    op: Op::ConstInt(0),
                                    span: *span,
                                });
                                self.value_types.insert(zero, Type::Int);
                                zero
                            };
                            let is_float = self.value_types.get(&arg) == Some(&Type::Float);
                            let res_ty = if is_float { Type::Float } else { Type::Int };
                            let fn_name = if is_float {
                                "syntra_math_abs_f64"
                            } else {
                                "syntra_math_abs"
                            };
                            let res = self.alloc_val();
                            self.current_instructions.push(Instruction {
                                result: res,
                                ty: res_ty.clone(),
                                op: Op::Call {
                                    func_name: fn_name.to_string(),
                                    args: vec![arg],
                                },
                                span: *span,
                            });
                            self.value_types.insert(res, res_ty);
                            return res;
                        }

                        // Built-in print / println with type-safe formatting
                        if name == "println" || name == "print" {
                            let is_ln = name == "println";
                            for a_val in arg_vals {
                                let a_ty = self
                                    .value_types
                                    .get(&a_val)
                                    .cloned()
                                    .unwrap_or(Type::String);
                                let str_val = match a_ty {
                                    Type::String => a_val,
                                    Type::Int if is_ln => {
                                        let call_res = self.alloc_val();
                                        self.current_instructions.push(Instruction {
                                            result: call_res,
                                            ty: Type::Void,
                                            op: Op::Call {
                                                func_name: "syntra_println_int".to_string(),
                                                args: vec![a_val],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(call_res, Type::Void);
                                        continue;
                                    }
                                    Type::Int => {
                                        let s_res = self.alloc_val();
                                        self.current_instructions.push(Instruction {
                                            result: s_res,
                                            ty: Type::String,
                                            op: Op::Call {
                                                func_name: "syntra_int_to_str".to_string(),
                                                args: vec![a_val],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(s_res, Type::String);
                                        s_res
                                    }
                                    Type::Float => {
                                        let s_res = self.alloc_val();
                                        self.current_instructions.push(Instruction {
                                            result: s_res,
                                            ty: Type::String,
                                            op: Op::Call {
                                                func_name: "syntra_float_to_str".to_string(),
                                                args: vec![a_val],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(s_res, Type::String);
                                        s_res
                                    }
                                    Type::Bool => {
                                        let s_res = self.alloc_val();
                                        self.current_instructions.push(Instruction {
                                            result: s_res,
                                            ty: Type::String,
                                            op: Op::Call {
                                                func_name: "syntra_bool_to_str".to_string(),
                                                args: vec![a_val],
                                            },
                                            span: *span,
                                        });
                                        self.value_types.insert(s_res, Type::String);
                                        s_res
                                    }
                                    _ => a_val,
                                };

                                let target_fn = if is_ln {
                                    "syntra_println_str"
                                } else {
                                    "syntra_print_str"
                                };
                                let call_res = self.alloc_val();
                                self.current_instructions.push(Instruction {
                                    result: call_res,
                                    ty: Type::Void,
                                    op: Op::Call {
                                        func_name: target_fn.to_string(),
                                        args: vec![str_val],
                                    },
                                    span: *span,
                                });
                                self.value_types.insert(call_res, Type::Void);
                            }
                            let res = self.alloc_val();
                            self.current_instructions.push(Instruction {
                                result: res,
                                ty: Type::Int,
                                op: Op::ConstInt(0),
                                span: *span,
                            });
                            self.value_types.insert(res, Type::Int);
                            return res;
                        }

                        if self.variables.contains_key(name)
                            || self.parent_variable_types.contains_key(name)
                        {
                            let (slot, var_ty) = if let Some(slot) =
                                self.variables.get(name).copied()
                            {
                                (
                                    slot,
                                    self.variable_types.get(name).cloned().unwrap_or(Type::Int),
                                )
                            } else if let Some((slot, ty)) = self.capture_parent_var(name, *span) {
                                (slot, ty)
                            } else {
                                unreachable!("guarded by contains_key")
                            };
                            let fn_ptr =
                                self.emit_load_variable_slot(name, slot, var_ty.clone(), *span);

                            let ret_ty = match var_ty {
                                Type::Function { return_type, .. } => *return_type,
                                _ => Type::Unknown,
                            };
                            return self.emit_invoke_callable(fn_ptr, &arg_vals, ret_ty, *span);
                        }

                        let arg_tys: Vec<Type> = arg_vals
                            .iter()
                            .map(|v| self.value_types.get(v).cloned().unwrap_or(Type::Unknown))
                            .collect();
                        let (target_fn, ret_ty) = self.resolve_called_function(name, &arg_tys);

                        let res = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: res,
                            ty: ret_ty.clone(),
                            op: Op::Call {
                                func_name: target_fn.clone(),
                                args: arg_vals,
                            },
                            span: *span,
                        });
                        self.value_types.insert(res, ret_ty);
                        if !self.try_stack.is_empty()
                            || self.may_throw_functions.contains(name)
                            || self.may_throw_functions.contains(&target_fn)
                        {
                            self.propagate_native_error(*span);
                        }
                        res
                    }
                    _ => {
                        let fn_ptr = self.lower_expression(callee);
                        let ret_ty = match self.value_types.get(&fn_ptr).cloned() {
                            Some(Type::Function { return_type, .. }) => *return_type,
                            _ => Type::Unknown,
                        };
                        self.emit_invoke_callable(fn_ptr, &arg_vals, ret_ty, *span)
                    }
                }
            }
            Expr::New {
                class_name,
                generic_args,
                args,
                span,
            } => {
                if class_name == "Map" {
                    let res = self.alloc_val();
                    let resolved_gen: Vec<Type> = generic_args
                        .iter()
                        .map(|ga| {
                            let raw = Type::from_ast(ga);
                            self.resolve_sir_type(&raw)
                        })
                        .collect();
                    let class_type = if !resolved_gen.is_empty() {
                        Type::GenericInstance("Map".to_string(), resolved_gen)
                    } else {
                        Type::GenericInstance("Map".to_string(), vec![Type::String, Type::Any])
                    };
                    self.current_instructions.push(Instruction {
                        result: res,
                        ty: class_type.clone(),
                        op: Op::Call {
                            func_name: "syntra_map_new".to_string(),
                            args: Vec::new(),
                        },
                        span: *span,
                    });
                    self.value_types.insert(res, class_type);
                    return res;
                }
                if class_name == "Channel" {
                    let cap_val = if !args.is_empty() {
                        self.lower_expression(&args[0])
                    } else {
                        let zero = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: zero,
                            ty: Type::Int,
                            op: Op::ConstInt(0),
                            span: *span,
                        });
                        self.value_types.insert(zero, Type::Int);
                        zero
                    };
                    let res = self.alloc_val();
                    let resolved_gen: Vec<Type> = generic_args
                        .iter()
                        .map(|ga| {
                            let raw = Type::from_ast(ga);
                            self.resolve_sir_type(&raw)
                        })
                        .collect();
                    let class_type = if !resolved_gen.is_empty() {
                        Type::GenericInstance("Channel".to_string(), resolved_gen)
                    } else {
                        Type::Class("Channel".to_string())
                    };
                    self.current_instructions.push(Instruction {
                        result: res,
                        ty: class_type.clone(),
                        op: Op::Call {
                            func_name: "syntra_channel_new".to_string(),
                            args: vec![cap_val],
                        },
                        span: *span,
                    });
                    self.value_types.insert(res, class_type);
                    return res;
                }
                if class_name == "ThreadPool" {
                    let workers_val = if !args.is_empty() {
                        self.lower_expression(&args[0])
                    } else {
                        let four = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: four,
                            ty: Type::Int,
                            op: Op::ConstInt(4),
                            span: *span,
                        });
                        self.value_types.insert(four, Type::Int);
                        four
                    };
                    let res = self.alloc_val();
                    let class_type = Type::Class("ThreadPool".to_string());
                    self.current_instructions.push(Instruction {
                        result: res,
                        ty: class_type.clone(),
                        op: Op::Call {
                            func_name: "syntra_threadpool_new".to_string(),
                            args: vec![workers_val],
                        },
                        span: *span,
                    });
                    self.value_types.insert(res, class_type);
                    return res;
                }
                if class_name == "Mutex" {
                    let res = self.alloc_val();
                    let class_type = Type::Class("Mutex".to_string());
                    self.current_instructions.push(Instruction {
                        result: res,
                        ty: class_type.clone(),
                        op: Op::Call {
                            func_name: "syntra_mutex_new".to_string(),
                            args: vec![],
                        },
                        span: *span,
                    });
                    self.value_types.insert(res, class_type);
                    return res;
                }
                if class_name == "AtomicInt" {
                    let init_val = if !args.is_empty() {
                        self.lower_expression(&args[0])
                    } else {
                        let z = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: z,
                            ty: Type::Int,
                            op: Op::ConstInt(0),
                            span: *span,
                        });
                        self.value_types.insert(z, Type::Int);
                        z
                    };
                    let res = self.alloc_val();
                    let class_type = Type::Class("AtomicInt".to_string());
                    self.current_instructions.push(Instruction {
                        result: res,
                        ty: class_type.clone(),
                        op: Op::Call {
                            func_name: "syntra_atomic_new".to_string(),
                            args: vec![init_val],
                        },
                        span: *span,
                    });
                    self.value_types.insert(res, class_type);
                    return res;
                }
                if class_name == "Arena" {
                    let cap_val = if !args.is_empty() {
                        self.lower_expression(&args[0])
                    } else {
                        let default_cap = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: default_cap,
                            ty: Type::Int,
                            op: Op::ConstInt(65536),
                            span: *span,
                        });
                        self.value_types.insert(default_cap, Type::Int);
                        default_cap
                    };
                    self.clear_native_error(*span);
                    let res = self.alloc_val();
                    let class_type = Type::Class("Arena".to_string());
                    self.current_instructions.push(Instruction {
                        result: res,
                        ty: class_type.clone(),
                        op: Op::Call {
                            func_name: "syntra_arena_create".to_string(),
                            args: vec![cap_val],
                        },
                        span: *span,
                    });
                    self.value_types.insert(res, class_type);
                    self.propagate_native_error(*span);
                    return res;
                }
                let mut arg_vals = Vec::new();
                for a in args {
                    arg_vals.push(self.lower_expression(a));
                }
                let resolved_cls_name = if self.generic_classes.contains_key(class_name) {
                    let gen_tys: Vec<Type> = generic_args
                        .iter()
                        .map(|ga| {
                            let raw = Type::from_ast(ga);
                            self.resolve_sir_type(&raw)
                        })
                        .collect();
                    self.ensure_specialized_class(class_name, &gen_tys)
                } else {
                    match self.resolve_sir_type(&Type::Class(class_name.clone())) {
                        Type::Class(mapped) => mapped,
                        _ => class_name.clone(),
                    }
                };
                let ctor_fn = format!("{resolved_cls_name}_new");
                let res = self.alloc_val();
                let class_type = Type::Class(resolved_cls_name.clone());
                self.current_instructions.push(Instruction {
                    result: res,
                    ty: class_type.clone(),
                    op: Op::Call {
                        func_name: ctor_fn.clone(),
                        args: arg_vals,
                    },
                    span: *span,
                });
                self.value_types.insert(res, class_type);
                if !self.try_stack.is_empty()
                    || self.may_throw_functions.contains(&ctor_fn)
                    || self
                        .may_throw_functions
                        .contains(&format!("{class_name}_new"))
                {
                    self.propagate_native_error(*span);
                }
                res
            }
            Expr::MemberAccess {
                object,
                member,
                span,
            } => {
                // Static field access: `ClassName.staticField` or `ns.ClassName.staticField`
                if let Some((root_name, cls_name)) = Self::extract_dotted_ident_chain(object) {
                    if !self.variables.contains_key(&root_name)
                        && !self.parent_variable_types.contains_key(&root_name)
                    {
                        if let Some((slot_id, fty)) = self
                            .static_field_slots
                            .get(&(cls_name, member.clone()))
                            .cloned()
                        {
                            let slot_v = self.alloc_val();
                            self.current_instructions.push(Instruction {
                                result: slot_v,
                                ty: Type::Int,
                                op: Op::ConstInt(slot_id),
                                span: *span,
                            });
                            self.value_types.insert(slot_v, Type::Int);
                            let raw_ty = if matches!(fty, Type::Float | Type::Bool) {
                                Type::Int
                            } else {
                                fty.clone()
                            };
                            let raw = self.alloc_val();
                            self.current_instructions.push(Instruction {
                                result: raw,
                                ty: raw_ty.clone(),
                                op: Op::Call {
                                    func_name: "syntra_static_get".to_string(),
                                    args: vec![slot_v],
                                },
                                span: *span,
                            });
                            self.value_types.insert(raw, raw_ty);
                            return self.unmarshal_static_value(raw, &fty, *span);
                        }
                    }
                }
                let obj_val = self.lower_expression(object);
                let obj_cls = match self.value_types.get(&obj_val) {
                    Some(Type::Class(cls)) => Some(cls.clone()),
                    Some(Type::GenericInstance(cls, _)) => Some(cls.clone()),
                    _ => self.get_object_class(object),
                };

                let is_class_field = if let Some(ref cls_name) = obj_cls {
                    self.class_layouts
                        .get(cls_name)
                        .map(|l| l.fields.contains_key(member))
                        .unwrap_or(false)
                } else {
                    false
                };

                if !is_class_field && (member == "length" || member == "len" || member == "size") {
                    let obj_ty = self.value_types.get(&obj_val).cloned();
                    let res = self.alloc_val();
                    if obj_ty == Some(Type::String) {
                        self.current_instructions.push(Instruction {
                            result: res,
                            ty: Type::Int,
                            op: Op::Call {
                                func_name: "syntra_str_len".to_string(),
                                args: vec![obj_val],
                            },
                            span: *span,
                        });
                        self.value_types.insert(res, Type::Int);
                        return res;
                    } else if matches!(obj_ty, Some(Type::Class(ref name)) if name == "Map")
                        || matches!(obj_ty, Some(Type::GenericInstance(ref name, _)) if name == "Map")
                    {
                        self.current_instructions.push(Instruction {
                            result: res,
                            ty: Type::Int,
                            op: Op::Call {
                                func_name: "syntra_map_len".to_string(),
                                args: vec![obj_val],
                            },
                            span: *span,
                        });
                        self.value_types.insert(res, Type::Int);
                        return res;
                    } else {
                        self.current_instructions.push(Instruction {
                            result: res,
                            ty: Type::Int,
                            op: Op::ArrayLength { array: obj_val },
                            span: *span,
                        });
                        self.value_types.insert(res, Type::Int);
                        return res;
                    }
                }
                if let Some(cls_name) = obj_cls {
                    let field_info = self
                        .class_layouts
                        .get(&cls_name)
                        .and_then(|l| l.fields.get(member))
                        .map(|f| (f.offset, f.ty.clone()));

                    if let Some((offset, f_ty)) = field_info {
                        let check_null = !self.try_stack.is_empty()
                            && !matches!(object.as_ref(), Expr::This(_) | Expr::Super(_));
                        if check_null {
                            self.clear_native_error(*span);
                        }
                        let res = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: res,
                            ty: f_ty.clone(),
                            op: Op::GetField {
                                object: obj_val,
                                field_name: member.clone(),
                                offset,
                            },
                            span: *span,
                        });
                        self.value_types.insert(res, f_ty);
                        if check_null {
                            self.propagate_native_error(*span);
                        }
                        return res;
                    }
                }
                let res = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: res,
                    ty: Type::Int,
                    op: Op::ConstInt(0),
                    span: *span,
                });
                self.value_types.insert(res, Type::Int);
                res
            }
            Expr::ArrayLit { elements, span } => {
                let len = elements.len() as i64;
                let len_val = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: len_val,
                    ty: Type::Int,
                    op: Op::ConstInt(len),
                    span: *span,
                });
                self.value_types.insert(len_val, Type::Int);

                let mut elem_vals = Vec::new();
                for elem in elements {
                    let v = self.lower_expression(elem);
                    elem_vals.push((elem.span(), v));
                }

                let elem_ty = if let Some((_, first_val)) = elem_vals.first() {
                    self.value_types
                        .get(first_val)
                        .cloned()
                        .unwrap_or(Type::Unknown)
                } else {
                    Type::Unknown
                };

                let arr_val = self.alloc_val();
                let arr_ty = Type::Array(Box::new(elem_ty.clone()));
                self.clear_native_error(*span);
                self.current_instructions.push(Instruction {
                    result: arr_val,
                    ty: arr_ty.clone(),
                    op: Op::AllocArray {
                        elem_ty: elem_ty.clone(),
                        len: len_val,
                    },
                    span: *span,
                });
                self.value_types.insert(arr_val, arr_ty);
                self.propagate_native_error(*span);

                for (idx, (elem_span, elem_val)) in elem_vals.into_iter().enumerate() {
                    let idx_val = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: idx_val,
                        ty: Type::Int,
                        op: Op::ConstInt(idx as i64),
                        span: elem_span,
                    });
                    self.value_types.insert(idx_val, Type::Int);

                    let set_res = self.alloc_val();
                    self.clear_native_error(elem_span);
                    self.current_instructions.push(Instruction {
                        result: set_res,
                        ty: Type::Void,
                        op: Op::SetIndex {
                            array: arr_val,
                            index: idx_val,
                            val: elem_val,
                        },
                        span: elem_span,
                    });
                    self.value_types.insert(set_res, Type::Void);
                    self.propagate_native_error(elem_span);
                }

                arr_val
            }
            Expr::Index { array, index, span } => {
                let arr_val = self.lower_expression(array);
                let idx_val = self.lower_expression(index);
                let arr_ty = self
                    .value_types
                    .get(&arr_val)
                    .cloned()
                    .or_else(|| self.get_object_type(array))
                    .unwrap_or(Type::Unknown);
                if arr_ty == Type::String {
                    self.clear_native_error(*span);
                    let res = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: res,
                        ty: Type::String,
                        op: Op::Call {
                            func_name: "syntra_str_index".to_string(),
                            args: vec![arr_val, idx_val],
                        },
                        span: *span,
                    });
                    self.value_types.insert(res, Type::String);
                    self.propagate_native_error(*span);
                    return res;
                }
                let is_map = match self.value_types.get(&arr_val) {
                    Some(Type::Class(c)) if c == "Map" => true,
                    Some(Type::GenericInstance(c, _)) if c == "Map" => true,
                    _ => {
                        if let Expr::Variable(arr_name, _) = array.as_ref() {
                            matches!(self.variable_types.get(arr_name), Some(Type::Class(c)) | Some(Type::GenericInstance(c, _)) if c == "Map")
                        } else {
                            false
                        }
                    }
                };
                if is_map {
                    return self.emit_map_get(array, arr_val, idx_val, *span);
                }
                let elem_ty = match self.value_types.get(&arr_val) {
                    Some(Type::Array(inner)) => (**inner).clone(),
                    _ => {
                        if let Expr::Variable(arr_name, _) = array.as_ref() {
                            match self.variable_types.get(arr_name) {
                                Some(Type::Array(inner)) => (**inner).clone(),
                                _ => Type::Int,
                            }
                        } else {
                            Type::Int
                        }
                    }
                };
                self.clear_native_error(*span);
                let res = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: res,
                    ty: elem_ty.clone(),
                    op: Op::GetIndex {
                        array: arr_val,
                        index: idx_val,
                    },
                    span: *span,
                });
                self.value_types.insert(res, elem_ty);
                self.propagate_native_error(*span);
                res
            }
            Expr::Lambda {
                params,
                body_expr,
                body_block,
                span,
            } => {
                self.emit_closure_for_lambda(
                    params,
                    body_expr.as_deref(),
                    body_block.as_ref(),
                    "__user_lambda",
                    false,
                    *span,
                )
                .0
            }
            Expr::Await { expr, span } => {
                let inner_val = self.lower_expression(expr);
                self.emit_task_join(Some(expr), inner_val, *span)
            }
            Expr::Unary { op, expr, span } => {
                let val = self.lower_expression(expr);
                let val_ty = self.value_types.get(&val).cloned().unwrap_or(Type::Int);
                match op {
                    UnaryOp::Neg => {
                        let zero = self.alloc_val();
                        let (zero_op, res_ty) = if val_ty == Type::Float {
                            (Op::ConstFloat(0.0), Type::Float)
                        } else {
                            (Op::ConstInt(0), Type::Int)
                        };
                        self.current_instructions.push(Instruction {
                            result: zero,
                            ty: res_ty.clone(),
                            op: zero_op,
                            span: *span,
                        });
                        self.value_types.insert(zero, res_ty.clone());

                        let res = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: res,
                            ty: res_ty.clone(),
                            op: Op::Binary {
                                op: BinaryOp::Sub,
                                left: zero,
                                right: val,
                            },
                            span: *span,
                        });
                        self.value_types.insert(res, res_ty);
                        res
                    }
                    UnaryOp::BitNot => {
                        let mask = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: mask,
                            ty: Type::Int,
                            op: Op::ConstInt(-1),
                            span: *span,
                        });
                        self.value_types.insert(mask, Type::Int);

                        let res = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: res,
                            ty: Type::Int,
                            op: Op::Binary {
                                op: BinaryOp::BitwiseXor,
                                left: val,
                                right: mask,
                            },
                            span: *span,
                        });
                        self.value_types.insert(res, Type::Int);
                        res
                    }
                    UnaryOp::Not => {
                        let false_v = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: false_v,
                            ty: Type::Bool,
                            op: Op::ConstBool(false),
                            span: *span,
                        });
                        self.value_types.insert(false_v, Type::Bool);

                        let res = self.alloc_val();
                        self.current_instructions.push(Instruction {
                            result: res,
                            ty: Type::Bool,
                            op: Op::Binary {
                                op: BinaryOp::EqualEqual,
                                left: val,
                                right: false_v,
                            },
                            span: *span,
                        });
                        self.value_types.insert(res, Type::Bool);
                        res
                    }
                }
            }
            Expr::Super(span) => {
                if let Some(id) = self
                    .variables
                    .get("this")
                    .copied()
                    .or_else(|| self.capture_parent_var("this", *span).map(|(v, _)| v))
                {
                    id
                } else {
                    self.lowering_error(
                        "'super' used outside of subclass method or constructor",
                        *span,
                    );
                    let z = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: z,
                        ty: Type::Int,
                        op: Op::ConstInt(0),
                        span: *span,
                    });
                    self.value_types.insert(z, Type::Int);
                    z
                }
            }
        }
    }

    fn is_subclass_of(&self, sub: &str, base: &str) -> bool {
        let mut cur = self.class_parents.get(sub);
        let mut depth = 0;
        while let Some(p) = cur {
            if p == base {
                return true;
            }
            depth += 1;
            if depth > 64 {
                break;
            }
            cur = self.class_parents.get(p);
        }
        false
    }

    fn find_overriding_subclasses(
        &self,
        base_cls: &str,
        member: &str,
        base_owner: &str,
    ) -> Vec<String> {
        let mut subs: Vec<String> = self
            .class_decls
            .keys()
            .filter(|cand| {
                self.is_subclass_of(cand, base_cls)
                    && self
                        .method_owners
                        .get(&((*cand).clone(), member.to_string()))
                        .is_some_and(|owner| owner != base_owner)
            })
            .cloned()
            .collect();
        subs.sort();
        subs
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_polymorphic_method_dispatch(
        &mut self,
        obj_val: ValueId,
        candidates: &[String],
        fallback_fn: Option<&str>,
        member: &str,
        arg_vals: &[ValueId],
        ret_ty: Type,
        span: Span,
    ) -> ValueId {
        if candidates.is_empty() {
            if let Some(fb) = fallback_fn {
                let mut full_args = vec![obj_val];
                full_args.extend_from_slice(arg_vals);
                let res = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: res,
                    ty: ret_ty.clone(),
                    op: Op::Call {
                        func_name: fb.to_string(),
                        args: full_args,
                    },
                    span,
                });
                self.value_types.insert(res, ret_ty);
                if !self.try_stack.is_empty() || self.may_throw_functions.contains(fb) {
                    self.propagate_native_error(span);
                }
                return res;
            }
            let dummy = self.alloc_val();
            let d_ty = if ret_ty == Type::Void {
                Type::Int
            } else {
                ret_ty.clone()
            };
            self.current_instructions.push(Instruction {
                result: dummy,
                ty: d_ty.clone(),
                op: match &d_ty {
                    Type::Int => Op::ConstInt(0),
                    Type::Float => Op::ConstFloat(0.0),
                    Type::Bool => Op::ConstBool(false),
                    Type::String => Op::ConstString(String::new()),
                    _ => Op::ConstNull,
                },
                span,
            });
            self.value_types.insert(dummy, d_ty);
            return dummy;
        }

        let res_slot = if ret_ty != Type::Void {
            let slot = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: slot,
                ty: ret_ty.clone(),
                op: Op::Alloc {
                    domain: MemoryDomain::Stack,
                    ty: ret_ty.clone(),
                },
                span,
            });
            self.value_types.insert(slot, ret_ty.clone());
            Some(slot)
        } else {
            None
        };

        let type_str = self.alloc_val();
        self.current_instructions.push(Instruction {
            result: type_str,
            ty: Type::String,
            op: Op::Call {
                func_name: "syntra_obj_get_type".to_string(),
                args: vec![obj_val],
            },
            span,
        });
        self.value_types.insert(type_str, Type::String);

        let merge_bb = self.alloc_block();

        for (idx, cand) in candidates.iter().enumerate() {
            let owner = self
                .method_owners
                .get(&(cand.clone(), member.to_string()))
                .cloned()
                .unwrap_or_else(|| cand.clone());
            let target_fn = format!("{owner}_{member}");
            let is_last_without_fallback = fallback_fn.is_none() && idx + 1 == candidates.len();

            if is_last_without_fallback {
                let mut full_args = vec![obj_val];
                full_args.extend_from_slice(arg_vals);
                let call_res = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: call_res,
                    ty: ret_ty.clone(),
                    op: Op::Call {
                        func_name: target_fn.clone(),
                        args: full_args,
                    },
                    span,
                });
                self.value_types.insert(call_res, ret_ty.clone());
                if !self.try_stack.is_empty() || self.may_throw_functions.contains(&target_fn) {
                    self.propagate_native_error(span);
                }
                if let Some(slot) = res_slot {
                    let st = self.alloc_val();
                    self.current_instructions.push(Instruction {
                        result: st,
                        ty: Type::Void,
                        op: Op::Store {
                            ptr: slot,
                            val: call_res,
                        },
                        span,
                    });
                    self.value_types.insert(st, Type::Void);
                }
                let insts = std::mem::take(&mut self.current_instructions);
                self.blocks.push(BasicBlock {
                    id: self.current_block_id,
                    params: Vec::new(),
                    instructions: insts,
                    terminator: Terminator::Branch(merge_bb, Vec::new(), span),
                });
                self.current_block_id = merge_bb;
                break;
            }

            let cand_str = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: cand_str,
                ty: Type::String,
                op: Op::ConstString(cand.clone()),
                span,
            });
            self.value_types.insert(cand_str, Type::String);

            let is_match = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: is_match,
                ty: Type::Bool,
                op: Op::Call {
                    func_name: "syntra_str_eq".to_string(),
                    args: vec![type_str, cand_str],
                },
                span,
            });
            self.value_types.insert(is_match, Type::Bool);

            let then_bb = self.alloc_block();
            let next_bb = self.alloc_block();
            let pre_insts = std::mem::take(&mut self.current_instructions);
            self.blocks.push(BasicBlock {
                id: self.current_block_id,
                params: Vec::new(),
                instructions: pre_insts,
                terminator: Terminator::CondBranch {
                    cond: is_match,
                    then_block: then_bb,
                    then_args: Vec::new(),
                    else_block: next_bb,
                    else_args: Vec::new(),
                    span,
                },
            });

            self.current_block_id = then_bb;
            let mut full_args = vec![obj_val];
            full_args.extend_from_slice(arg_vals);
            let call_res = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: call_res,
                ty: ret_ty.clone(),
                op: Op::Call {
                    func_name: target_fn.clone(),
                    args: full_args,
                },
                span,
            });
            self.value_types.insert(call_res, ret_ty.clone());
            if !self.try_stack.is_empty() || self.may_throw_functions.contains(&target_fn) {
                self.propagate_native_error(span);
            }
            if let Some(slot) = res_slot {
                let st = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: st,
                    ty: Type::Void,
                    op: Op::Store {
                        ptr: slot,
                        val: call_res,
                    },
                    span,
                });
                self.value_types.insert(st, Type::Void);
            }
            let then_insts = std::mem::take(&mut self.current_instructions);
            self.blocks.push(BasicBlock {
                id: self.current_block_id,
                params: Vec::new(),
                instructions: then_insts,
                terminator: Terminator::Branch(merge_bb, Vec::new(), span),
            });

            self.current_block_id = next_bb;
        }

        if let Some(fb) = fallback_fn {
            let mut full_args = vec![obj_val];
            full_args.extend_from_slice(arg_vals);
            let call_res = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: call_res,
                ty: ret_ty.clone(),
                op: Op::Call {
                    func_name: fb.to_string(),
                    args: full_args,
                },
                span,
            });
            self.value_types.insert(call_res, ret_ty.clone());
            if !self.try_stack.is_empty() || self.may_throw_functions.contains(fb) {
                self.propagate_native_error(span);
            }
            if let Some(slot) = res_slot {
                let st = self.alloc_val();
                self.current_instructions.push(Instruction {
                    result: st,
                    ty: Type::Void,
                    op: Op::Store {
                        ptr: slot,
                        val: call_res,
                    },
                    span,
                });
                self.value_types.insert(st, Type::Void);
            }
            let fb_insts = std::mem::take(&mut self.current_instructions);
            self.blocks.push(BasicBlock {
                id: self.current_block_id,
                params: Vec::new(),
                instructions: fb_insts,
                terminator: Terminator::Branch(merge_bb, Vec::new(), span),
            });
            self.current_block_id = merge_bb;
        }

        if let Some(slot) = res_slot {
            let loaded = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: loaded,
                ty: ret_ty.clone(),
                op: Op::Load { ptr: slot },
                span,
            });
            self.value_types.insert(loaded, ret_ty);
            loaded
        } else {
            let dummy = self.alloc_val();
            self.current_instructions.push(Instruction {
                result: dummy,
                ty: Type::Int,
                op: Op::ConstInt(0),
                span,
            });
            self.value_types.insert(dummy, Type::Int);
            dummy
        }
    }
}
