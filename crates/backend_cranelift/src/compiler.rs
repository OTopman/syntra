use crate::dwarf::{
    compute_line_starts, emit_dwarf_sections, offset_to_line_1based, CompiledFuncDebug,
    DebugSourceInfo,
};
use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::{types, AbiParam, InstBuilder, MemFlags, SourceLoc, Value as ClValue};
use cranelift_codegen::isa::CallConv;
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_module::{DataDescription, DataId, FuncId, Linkage, Module};
use cranelift_object::{ObjectBuilder, ObjectModule};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::process::Command;
use syntra_frontend::Type;
use syntra_sir::ir::*;
use syntra_syntax::ast::BinaryOp;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum BackendError {
    #[error("Cranelift target error: {0}")]
    Target(String),
    #[error("Cranelift module error: {0}")]
    Module(String),
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Linker error: {0}")]
    Linker(String),
}

fn extract_class_name<'a>(inst_ty: &'a Type, alloc_ty: &'a Type) -> Option<&'a str> {
    match inst_ty {
        Type::Class(name) | Type::GenericInstance(name, _) => Some(name.as_str()),
        _ => match alloc_ty {
            Type::Class(name) | Type::GenericInstance(name, _) => Some(name.as_str()),
            _ => None,
        },
    }
}

fn find_promotable_stack_slots(
    func: &SirFunction,
    sir_module: &SirModule,
    ptr_type: types::Type,
) -> HashMap<ValueId, types::Type> {
    // 1. Collect candidate scalar/pointer stack allocations (size <= 8 bytes).
    let mut candidates: HashMap<ValueId, types::Type> = HashMap::new();
    let mut val_cl_types: HashMap<ValueId, types::Type> = HashMap::new();

    for param in &func.params {
        val_cl_types.insert(param.id, to_cl_type(&param.ty, ptr_type));
    }
    for block in &func.blocks {
        for (pid, pty) in &block.params {
            val_cl_types.insert(*pid, to_cl_type(pty, ptr_type));
        }
        for inst in &block.instructions {
            val_cl_types.insert(inst.result, to_cl_type(&inst.ty, ptr_type));
            if let Op::Alloc {
                domain: MemoryDomain::Stack,
                ty,
            } = &inst.op
            {
                let class_name = extract_class_name(&inst.ty, ty);
                let alloc_size = class_name
                    .and_then(|n| sir_module.class_sizes.get(n))
                    .copied()
                    .unwrap_or(8);
                if alloc_size <= 8 {
                    candidates.insert(inst.result, to_cl_type(ty, ptr_type));
                }
            }
        }
    }

    if candidates.is_empty() {
        return candidates;
    }

    // 2. Disqualify any candidate whose address escapes or whose load/store types conflict
    //    between float and integer representations.
    let mut disqualified: HashSet<ValueId> = HashSet::new();
    let mut observed_ty: HashMap<ValueId, types::Type> = HashMap::new();

    let mut escape = |v: &ValueId| {
        if candidates.contains_key(v) {
            disqualified.insert(*v);
        }
    };

    for block in &func.blocks {
        for inst in &block.instructions {
            match &inst.op {
                Op::ConstInt(_)
                | Op::ConstFloat(_)
                | Op::ConstBool(_)
                | Op::ConstString(_)
                | Op::ConstNull
                | Op::Alloc { .. }
                | Op::FuncAddr { .. } => {}
                Op::Binary { left, right, .. } => {
                    escape(left);
                    escape(right);
                }
                Op::Load { ptr } => {
                    if candidates.contains_key(ptr) {
                        let load_ty = to_cl_type(&inst.ty, ptr_type);
                        match observed_ty.get(ptr).copied() {
                            Some(prev_ty) if prev_ty != load_ty => escape(ptr),
                            Some(_) => {}
                            None => {
                                observed_ty.insert(*ptr, load_ty);
                            }
                        }
                    }
                }
                Op::Store { ptr, val } => {
                    escape(val);
                    if candidates.contains_key(ptr) {
                        match (
                            val_cl_types.get(val).copied(),
                            observed_ty.get(ptr).copied(),
                        ) {
                            (Some(val_ty), Some(prev_ty)) if prev_ty != val_ty => escape(ptr),
                            (Some(_), Some(_)) => {}
                            (Some(val_ty), None) => {
                                observed_ty.insert(*ptr, val_ty);
                            }
                            (None, _) => escape(ptr),
                        }
                    }
                }
                Op::GetField { object, .. } => escape(object),
                Op::SetField { object, val, .. } => {
                    escape(object);
                    escape(val);
                }
                Op::AllocArray { len, .. } => escape(len),
                Op::GetIndex { array, index } => {
                    escape(array);
                    escape(index);
                }
                Op::SetIndex { array, index, val } => {
                    escape(array);
                    escape(index);
                    escape(val);
                }
                Op::ArrayLength { array } => escape(array),
                Op::Call { args, .. } | Op::NewObject { args, .. } => {
                    for a in args {
                        escape(a);
                    }
                }
                Op::Guard {
                    cond, deopt_args, ..
                } => {
                    escape(cond);
                    for a in deopt_args {
                        escape(a);
                    }
                }
            }
        }
        match &block.terminator {
            Terminator::Return(val, _) => {
                if let Some(v) = val {
                    escape(v);
                }
            }
            Terminator::Branch(_, args, _) => {
                for a in args {
                    escape(a);
                }
            }
            Terminator::CondBranch {
                cond,
                then_args,
                else_args,
                ..
            } => {
                escape(cond);
                for a in then_args {
                    escape(a);
                }
                for a in else_args {
                    escape(a);
                }
            }
        }
    }

    let mut promoted = HashMap::new();
    for (slot_id, default_ty) in candidates {
        if !disqualified.contains(&slot_id) {
            let final_ty = observed_ty.get(&slot_id).copied().unwrap_or(default_ty);
            promoted.insert(slot_id, final_ty);
        }
    }
    promoted
}

fn to_cl_type(ty: &Type, ptr_type: types::Type) -> types::Type {
    match ty {
        Type::Int => types::I64,
        Type::Float => types::F64,
        Type::Bool => types::I8,
        Type::String
        | Type::Class(_)
        | Type::Interface(_)
        | Type::Array(_)
        | Type::GenericInstance(_, _)
        | Type::GenericParam(_)
        | Type::Function { .. } => ptr_type,
        Type::Void | Type::Unknown => types::I64,
    }
}

pub fn compile_module_to_object(
    sir_module: &SirModule,
    output_obj: &Path,
) -> Result<(), BackendError> {
    compile_module_to_object_target(sir_module, output_obj, None)
}

pub fn compile_module_to_object_target(
    sir_module: &SirModule,
    output_obj: &Path,
    target: Option<&str>,
) -> Result<(), BackendError> {
    compile_module_to_object_with_debug(sir_module, output_obj, target, None)
}

pub fn compile_module_to_object_with_debug(
    sir_module: &SirModule,
    output_obj: &Path,
    target: Option<&str>,
    debug_info: Option<&DebugSourceInfo>,
) -> Result<(), BackendError> {
    reject_unsupported_block_arguments(sir_module)?;

    let mut flag_builder = settings::builder();
    flag_builder.set("opt_level", "speed").unwrap();
    flag_builder.set("is_pic", "true").unwrap();

    let isa = if let Some(t_str) = target {
        let triple: target_lexicon::Triple =
            t_str.parse().map_err(|e: target_lexicon::ParseError| {
                BackendError::Target(format!("Invalid target triple '{t_str}': {e}"))
            })?;
        let isa_builder = cranelift_codegen::isa::lookup(triple).map_err(|e| {
            BackendError::Target(format!("Unsupported target ISA for '{t_str}': {e}"))
        })?;
        let flags = settings::Flags::new(flag_builder);
        isa_builder
            .finish(flags)
            .map_err(|e| BackendError::Target(format!("Failed to build ISA: {e}")))?
    } else {
        let isa_builder = cranelift_native::builder()
            .map_err(|e| BackendError::Target(format!("Failed to get host ISA: {e}")))?;
        let flags = settings::Flags::new(flag_builder);
        isa_builder
            .finish(flags)
            .map_err(|e| BackendError::Target(format!("Failed to build ISA: {e}")))?
    };

    let ptr_type = isa.pointer_type();
    let ptr_bytes = ptr_type.bytes() as u8;
    let is_little_endian = matches!(isa.endianness(), cranelift_codegen::ir::Endianness::Little);
    let obj_builder = ObjectBuilder::new(
        isa,
        "syntra_native",
        cranelift_module::default_libcall_names(),
    )
    .map_err(|e| BackendError::Module(e.to_string()))?;
    let mut cl_module = ObjectModule::new(obj_builder);

    // 1. Declare C Runtime extern functions
    let mut func_ids: HashMap<String, FuncId> = HashMap::new();

    // syntra_println_str(ptr) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_println_str", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_println_str".to_string(), fid);
    func_ids.insert("println".to_string(), fid);

    // syntra_print_str(ptr) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_print_str", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_print_str".to_string(), fid);
    func_ids.insert("print".to_string(), fid);

    // syntra_println_int(i64) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_println_int", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_println_int".to_string(), fid);

    // syntra_concat_str(ptr, ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_concat_str", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_concat_str".to_string(), fid);

    // syntra_concat_str_new(ptr, ptr) -> ptr
    let fid = cl_module
        .declare_function("syntra_concat_str_new", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_concat_str_new".to_string(), fid);

    // syntra_concat_str3(ptr, ptr, ptr) -> ptr
    let mut sig3 = cl_module.make_signature();
    sig3.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig3.params.push(AbiParam::new(ptr_type));
    sig3.params.push(AbiParam::new(ptr_type));
    sig3.params.push(AbiParam::new(ptr_type));
    sig3.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_concat_str3", Linkage::Import, &sig3)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_concat_str3".to_string(), fid);

    // syntra_concat_str4(ptr, ptr, ptr, ptr) -> ptr
    let mut sig4 = cl_module.make_signature();
    sig4.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig4.params.push(AbiParam::new(ptr_type));
    sig4.params.push(AbiParam::new(ptr_type));
    sig4.params.push(AbiParam::new(ptr_type));
    sig4.params.push(AbiParam::new(ptr_type));
    sig4.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_concat_str4", Linkage::Import, &sig4)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_concat_str4".to_string(), fid);

    // syntra_concat_str_append3(ptr, ptr, ptr) -> ptr
    let fid = cl_module
        .declare_function("syntra_concat_str_append3", Linkage::Import, &sig3)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_concat_str_append3".to_string(), fid);

    // syntra_concat_str_append4(ptr, ptr, ptr, ptr) -> ptr
    let fid = cl_module
        .declare_function("syntra_concat_str_append4", Linkage::Import, &sig4)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_concat_str_append4".to_string(), fid);

    // syntra_concat_str_n(parts: ptr, known_lens: ptr, count: i64) -> ptr
    let mut sig_cn = cl_module.make_signature();
    sig_cn.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig_cn.params.push(AbiParam::new(ptr_type));
    sig_cn.params.push(AbiParam::new(ptr_type));
    sig_cn.params.push(AbiParam::new(types::I64));
    sig_cn.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_concat_str_n", Linkage::Import, &sig_cn)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_concat_str_n".to_string(), fid);

    // syntra_int_to_str(i64) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_int_to_str", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_int_to_str".to_string(), fid);

    // syntra_bool_to_str(i64) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_bool_to_str", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_bool_to_str".to_string(), fid);

    // syntra_alloc(i64) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_alloc", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_alloc".to_string(), fid);

    // syntra_free(ptr) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_free", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_free".to_string(), fid);

    // syntra_alloc_array(i64) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_alloc_array", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_alloc_array".to_string(), fid);

    // syntra_array_get(ptr, i64) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_array_get", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_array_get".to_string(), fid);

    // syntra_array_get_float(ptr, i64) -> f64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(types::F64));
    let fid = cl_module
        .declare_function("syntra_array_get_float", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_array_get_float".to_string(), fid);

    // Checked Array.get helpers preserve the interpreter's bounds-error behavior.
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_array_get_checked", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_array_get_checked".to_string(), fid);

    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(types::F64));
    let fid = cl_module
        .declare_function("syntra_array_get_checked_float", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_array_get_checked_float".to_string(), fid);

    // syntra_array_set(ptr, i64, i64) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.params.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_array_set", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_array_set".to_string(), fid);

    // syntra_array_len(ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_array_len", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_array_len".to_string(), fid);

    // syntra_array_push(ptr, i64) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_array_push", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_array_push".to_string(), fid);

    // syntra_math_abs(i64) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_math_abs", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_math_abs".to_string(), fid);
    func_ids.insert("abs".to_string(), fid);

    // syntra_int_div(i64, i64) -> i64; handles divide-by-zero and MIN / -1.
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_int_div", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_int_div".to_string(), fid);

    // syntra_int_rem(i64, i64) -> i64; handles modulo-by-zero and MIN % -1.
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_int_rem", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_int_rem".to_string(), fid);

    // syntra_math_min(i64, i64) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_math_min", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_math_min".to_string(), fid);
    func_ids.insert("min".to_string(), fid);

    // syntra_math_max(i64, i64) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_math_max", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_math_max".to_string(), fid);
    func_ids.insert("max".to_string(), fid);

    // syntra_math_clamp(i64, i64, i64) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    sig.params.push(AbiParam::new(types::I64));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_math_clamp", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_math_clamp".to_string(), fid);

    // syntra_math_pow(i64, i64) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_math_pow", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_math_pow".to_string(), fid);

    // syntra_math_sqrt(i64) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_math_sqrt", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_math_sqrt".to_string(), fid);

    // Floating-point Math and formatting helpers (BE-004, BE-005)
    {
        let mut sig = cl_module.make_signature();
        sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
        sig.params.push(AbiParam::new(types::F64));
        sig.returns.push(AbiParam::new(ptr_type));
        let fid = cl_module
            .declare_function("syntra_float_to_str", Linkage::Import, &sig)
            .map_err(|e| BackendError::Module(e.to_string()))?;
        func_ids.insert("syntra_float_to_str".to_string(), fid);
    }
    for unary_f64 in ["syntra_math_abs_f64", "syntra_math_sqrt_f64"] {
        let mut sig = cl_module.make_signature();
        sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
        sig.params.push(AbiParam::new(types::F64));
        sig.returns.push(AbiParam::new(types::F64));
        let fid = cl_module
            .declare_function(unary_f64, Linkage::Import, &sig)
            .map_err(|e| BackendError::Module(e.to_string()))?;
        func_ids.insert(unary_f64.to_string(), fid);
    }
    for binary_f64 in [
        "syntra_math_min_f64",
        "syntra_math_max_f64",
        "syntra_math_pow_f64",
    ] {
        let mut sig = cl_module.make_signature();
        sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
        sig.params.push(AbiParam::new(types::F64));
        sig.params.push(AbiParam::new(types::F64));
        sig.returns.push(AbiParam::new(types::F64));
        let fid = cl_module
            .declare_function(binary_f64, Linkage::Import, &sig)
            .map_err(|e| BackendError::Module(e.to_string()))?;
        func_ids.insert(binary_f64.to_string(), fid);
    }
    {
        let mut sig = cl_module.make_signature();
        sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
        sig.params.push(AbiParam::new(types::F64));
        sig.params.push(AbiParam::new(types::F64));
        sig.params.push(AbiParam::new(types::F64));
        sig.returns.push(AbiParam::new(types::F64));
        let fid = cl_module
            .declare_function("syntra_math_clamp_f64", Linkage::Import, &sig)
            .map_err(|e| BackendError::Module(e.to_string()))?;
        func_ids.insert("syntra_math_clamp_f64".to_string(), fid);
    }
    for arr_f64 in ["syntra_array_min_f64", "syntra_array_max_f64"] {
        let mut sig = cl_module.make_signature();
        sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
        sig.params.push(AbiParam::new(ptr_type));
        sig.returns.push(AbiParam::new(types::F64));
        let fid = cl_module
            .declare_function(arr_f64, Linkage::Import, &sig)
            .map_err(|e| BackendError::Module(e.to_string()))?;
        func_ids.insert(arr_f64.to_string(), fid);
    }

    // syntra_array_min(ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_array_min", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_array_min".to_string(), fid);

    // syntra_array_max(ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_array_max", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_array_max".to_string(), fid);

    // String Runtime Functions
    // syntra_str_len(ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_str_len", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_str_len".to_string(), fid);

    // syntra_str_scalar_len(ptr) -> i64 (Unicode scalar count for string iteration)
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_str_scalar_len", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_str_scalar_len".to_string(), fid);

    // syntra_str_byte_len(ptr) -> i64 (exact UTF-8 byte length)
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_str_byte_len", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_str_byte_len".to_string(), fid);

    // syntra_str_is_empty(ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_str_is_empty", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_str_is_empty".to_string(), fid);

    // syntra_str_contains(ptr, ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_str_contains", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_str_contains".to_string(), fid);

    // syntra_str_index_of(ptr, ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_str_index_of", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_str_index_of".to_string(), fid);

    // syntra_str_starts_with(ptr, ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_str_starts_with", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_str_starts_with".to_string(), fid);

    // syntra_str_ends_with(ptr, ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_str_ends_with", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_str_ends_with".to_string(), fid);

    // syntra_str_to_upper(ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_str_to_upper", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_str_to_upper".to_string(), fid);

    // syntra_str_to_lower(ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_str_to_lower", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_str_to_lower".to_string(), fid);

    // syntra_str_trim(ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_str_trim", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_str_trim".to_string(), fid);

    // syntra_str_slice(ptr, i64, i64) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_str_slice", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_str_slice".to_string(), fid);

    // syntra_str_char_at(ptr, i64) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_str_char_at", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_str_char_at".to_string(), fid);

    // syntra_str_index(ptr, i64) -> ptr (checked, Unicode-scalar string indexing)
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_str_index", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_str_index".to_string(), fid);

    // syntra_str_char_code_at(ptr, i64) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_str_char_code_at", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_str_char_code_at".to_string(), fid);

    // syntra_str_replace(ptr, ptr, ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_str_replace", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_str_replace".to_string(), fid);

    // syntra_str_split(ptr, ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_str_split", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_str_split".to_string(), fid);

    // syntra_str_to_int(ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_str_to_int", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_str_to_int".to_string(), fid);

    // syntra_array_join(ptr, ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_array_join", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_array_join".to_string(), fid);

    // syntra_str_eq(ptr, ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_str_eq", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_str_eq".to_string(), fid);

    // File Runtime Functions
    // syntra_file_exists(ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_file_exists", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_file_exists".to_string(), fid);

    // syntra_file_canonical_path(ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_file_canonical_path", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_file_canonical_path".to_string(), fid);

    // syntra_file_read_text(ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_file_read_text", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_file_read_text".to_string(), fid);

    // syntra_file_write_text(ptr, ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_file_write_text", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_file_write_text".to_string(), fid);

    // syntra_file_append_text(ptr, ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_file_append_text", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_file_append_text".to_string(), fid);

    // syntra_file_delete(ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_file_delete", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_file_delete".to_string(), fid);

    // syntra_file_size(ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_file_size", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_file_size".to_string(), fid);

    // syntra_file_read_lines(ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_file_read_lines", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_file_read_lines".to_string(), fid);

    // Class File bindings
    // File_new(ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("File_new", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("File_new".to_string(), fid);

    // File_readText(ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("File_readText", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("File_readText".to_string(), fid);

    // File_writeText(ptr, ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("File_writeText", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("File_writeText".to_string(), fid);

    // File_appendText(ptr, ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("File_appendText", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("File_appendText".to_string(), fid);

    // File_exists(ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("File_exists", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("File_exists".to_string(), fid);

    // File_delete(ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("File_delete", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("File_delete".to_string(), fid);

    // File_size(ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("File_size", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("File_size".to_string(), fid);

    // File_getPath(ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("File_getPath", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("File_getPath".to_string(), fid);

    // File_readLines(ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("File_readLines", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("File_readLines".to_string(), fid);

    // syntra_system_args() -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_system_args", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_system_args".to_string(), fid);

    // syntra_system_exit(i64) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_system_exit", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_system_exit".to_string(), fid);

    // syntra_system_exec(ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_system_exec", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_system_exec".to_string(), fid);

    // syntra_system_exec_args(program_ptr, string_array_ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_system_exec_args", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_system_exec_args".to_string(), fid);

    // syntra_system_getenv(ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_system_getenv", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_system_getenv".to_string(), fid);

    // syntra_system_time_ms() -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_system_time_ms", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_system_time_ms".to_string(), fid);

    // syntra_system_monotonic_ms() -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_system_monotonic_ms", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_system_monotonic_ms".to_string(), fid);

    // syntra_system_arch() -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_system_arch", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_system_arch".to_string(), fid);

    // syntra_string_from_char_code(i64) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_string_from_char_code", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_string_from_char_code".to_string(), fid);

    // syntra_set_error(ptr) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_set_error", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_set_error".to_string(), fid);

    // syntra_get_error() -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_get_error", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_get_error".to_string(), fid);

    // syntra_has_error() -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_has_error", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_has_error".to_string(), fid);

    // syntra_clear_error() -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    let fid = cl_module
        .declare_function("syntra_clear_error", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_clear_error".to_string(), fid);

    // syntra_crypto_sha256(ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_crypto_sha256", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_crypto_sha256".to_string(), fid);

    // syntra_crypto_secure_random(i64) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_crypto_secure_random", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_crypto_secure_random".to_string(), fid);

    // syntra_array_set_len(ptr, i64) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_array_set_len", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_array_set_len".to_string(), fid);

    // syntra_map_new() -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_map_new", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_map_new".to_string(), fid);

    // syntra_map_set(ptr, ptr, i64) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_map_set", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_map_set".to_string(), fid);

    // syntra_map_set_float(ptr, ptr, f64) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::F64));
    let fid = cl_module
        .declare_function("syntra_map_set_float", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_map_set_float".to_string(), fid);

    // syntra_map_set_bool(ptr, ptr, i64) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_map_set_bool", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_map_set_bool".to_string(), fid);

    // syntra_map_set_string(ptr, ptr, ptr) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_map_set_string", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_map_set_string".to_string(), fid);

    // syntra_map_set_string_slice(ptr, ptr, ptr, i64, i64) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.params.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_map_set_string_slice", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_map_set_string_slice".to_string(), fid);

    // syntra_map_set_reference(ptr, ptr, ptr) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_map_set_reference", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_map_set_reference".to_string(), fid);

    // syntra_map_set_map(ptr, ptr, ptr) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_map_set_map", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_map_set_map".to_string(), fid);

    // syntra_map_set_array(ptr, ptr, ptr, i64) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_map_set_array", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_map_set_array".to_string(), fid);

    // syntra_map_get(ptr, ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_map_get", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_map_get".to_string(), fid);

    // syntra_map_get_float(ptr, ptr) -> f64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::F64));
    let fid = cl_module
        .declare_function("syntra_map_get_float", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_map_get_float".to_string(), fid);

    // syntra_map_has(ptr, ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_map_has", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_map_has".to_string(), fid);

    // syntra_map_remove(ptr, ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_map_remove", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_map_remove".to_string(), fid);

    // syntra_map_len(ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_map_len", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_map_len".to_string(), fid);

    // syntra_map_keys(ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_map_keys", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_map_keys".to_string(), fid);

    // syntra_map_values(ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_map_values", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_map_values".to_string(), fid);

    // syntra_map_clear(ptr) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_map_clear", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_map_clear".to_string(), fid);

    // syntra_json_parse(ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_json_parse", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_json_parse".to_string(), fid);

    // syntra_json_stringify(ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_json_stringify", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_json_stringify".to_string(), fid);

    // syntra_json_stringify_str(ptr) -> ptr
    let fid = cl_module
        .declare_function("syntra_json_stringify_str", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_json_stringify_str".to_string(), fid);

    // syntra_json_stringify_int(i64) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_json_stringify_int", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_json_stringify_int".to_string(), fid);

    // syntra_json_stringify_bool(i64) -> ptr
    let fid = cl_module
        .declare_function("syntra_json_stringify_bool", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_json_stringify_bool".to_string(), fid);

    // syntra_json_stringify_float(f64) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::F64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_json_stringify_float", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_json_stringify_float".to_string(), fid);

    // syntra_json_stringify_array(ptr, i64) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_json_stringify_array", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_json_stringify_array".to_string(), fid);

    // syntra_json_stringify_object(ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_json_stringify_object", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_json_stringify_object".to_string(), fid);

    // syntra_json_stringify_unsupported() -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_json_stringify_unsupported", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_json_stringify_unsupported".to_string(), fid);

    // syntra_class_layout_register(ptr, ptr) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_class_layout_register", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_class_layout_register".to_string(), fid);

    // syntra_obj_set_type(ptr, ptr) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_obj_set_type", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_obj_set_type".to_string(), fid);

    // syntra_schema_register(ptr, ptr) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_schema_register", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_schema_register".to_string(), fid);

    // syntra_schema_describe(ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_schema_describe", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_schema_describe".to_string(), fid);

    // syntra_f64_to_bits(f64) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::F64));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_f64_to_bits", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_f64_to_bits".to_string(), fid);

    // syntra_bits_to_f64(i64) -> f64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(types::F64));
    let fid = cl_module
        .declare_function("syntra_bits_to_f64", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_bits_to_f64".to_string(), fid);

    // syntra_bool_to_i64(i64) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_bool_to_i64", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_bool_to_i64".to_string(), fid);

    // syntra_closure_new(ptr, ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_closure_new", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_closure_new".to_string(), fid);

    // syntra_invoke_fn0(ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_invoke_fn0", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_invoke_fn0".to_string(), fid);

    // syntra_invoke_fn1..6
    for arity in 1..=6usize {
        let mut sig = cl_module.make_signature();
        sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
        sig.params.push(AbiParam::new(ptr_type));
        for _ in 0..arity {
            sig.params.push(AbiParam::new(types::I64));
        }
        sig.returns.push(AbiParam::new(types::I64));
        let name = format!("syntra_invoke_fn{arity}");
        let fid = cl_module
            .declare_function(&name, Linkage::Import, &sig)
            .map_err(|e| BackendError::Module(e.to_string()))?;
        func_ids.insert(name, fid);
    }

    // syntra_task_spawn(ptr, ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_task_spawn", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_task_spawn".to_string(), fid);

    // syntra_task_spawn_closure(ptr, i64, i64) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_task_spawn_closure", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_task_spawn_closure".to_string(), fid);

    // syntra_threadpool_submit_closure(ptr, ptr, i64, i64) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_threadpool_submit_closure", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_threadpool_submit_closure".to_string(), fid);

    // syntra_task_spawn_n(ptr, i64, i64, i64, i64, i64, i64, i64) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    for _ in 0..6 {
        sig.params.push(AbiParam::new(types::I64));
    }
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_task_spawn_n", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_task_spawn_n".to_string(), fid);

    // syntra_task_join(ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_task_join", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_task_join".to_string(), fid);

    // syntra_task_sleep(i64) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_task_sleep", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_task_sleep".to_string(), fid);

    // syntra_channel_new(i64) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_channel_new", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_channel_new".to_string(), fid);

    // syntra_channel_send(ptr, i64) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_channel_send", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_channel_send".to_string(), fid);

    // syntra_channel_recv(ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_channel_recv", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_channel_recv".to_string(), fid);

    // syntra_channel_close(ptr) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_channel_close", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_channel_close".to_string(), fid);

    // syntra_channel_len(ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_channel_len", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_channel_len".to_string(), fid);

    // syntra_task_is_done(ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_task_is_done", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_task_is_done".to_string(), fid);

    // syntra_threadpool_new(i64) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_threadpool_new", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_threadpool_new".to_string(), fid);

    // syntra_threadpool_submit(ptr, ptr, i64) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_threadpool_submit", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_threadpool_submit".to_string(), fid);

    // syntra_arena_create(i64) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_arena_create", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_arena_create".to_string(), fid);

    // syntra_arena_alloc(ptr, i64) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_arena_alloc", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_arena_alloc".to_string(), fid);

    // syntra_arena_reset(ptr) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_arena_reset", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_arena_reset".to_string(), fid);

    // syntra_arena_destroy(ptr) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_arena_destroy", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_arena_destroy".to_string(), fid);

    // syntra_arena_bytes_allocated(ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_arena_bytes_allocated", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_arena_bytes_allocated".to_string(), fid);

    // syntra_threadpool_shutdown(ptr) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_threadpool_shutdown", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_threadpool_shutdown".to_string(), fid);

    // syntra_channel_try_recv(ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_channel_try_recv", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_channel_try_recv".to_string(), fid);

    // syntra_channel_try_send(ptr, i64) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_channel_try_send", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_channel_try_send".to_string(), fid);

    // syntra_channel_select(ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_channel_select", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_channel_select".to_string(), fid);

    // syntra_tcp_listen(i64) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_tcp_listen", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_tcp_listen".to_string(), fid);

    // syntra_tcp_listen_tls(i64, ptr, ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_tcp_listen_tls", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_tcp_listen_tls".to_string(), fid);

    // syntra_tcp_accept_tls(ptr, ptr, ptr) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_tcp_accept_tls", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_tcp_accept_tls".to_string(), fid);

    // syntra_tcp_accept(ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_tcp_accept", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_tcp_accept".to_string(), fid);

    // syntra_tcp_read(ptr, i64) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_tcp_read", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_tcp_read".to_string(), fid);

    // syntra_tcp_write(ptr, ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_tcp_write", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_tcp_write".to_string(), fid);

    // syntra_tcp_listener_port(ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_tcp_listener_port", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_tcp_listener_port".to_string(), fid);

    // syntra_tcp_close(ptr) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_tcp_close", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_tcp_close".to_string(), fid);

    // syntra_tcp_listener_close(ptr) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_tcp_listener_close", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_tcp_listener_close".to_string(), fid);

    // syntra_ws_compute_accept(ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_ws_compute_accept", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_ws_compute_accept".to_string(), fid);

    // syntra_tcp_read_ws_frame(ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_tcp_read_ws_frame", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_tcp_read_ws_frame".to_string(), fid);

    // syntra_tcp_write_ws_frame(ptr, ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_tcp_write_ws_frame", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_tcp_write_ws_frame".to_string(), fid);

    // syntra_tcp_write_ws_client_frame(ptr, ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_tcp_write_ws_client_frame", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_tcp_write_ws_client_frame".to_string(), fid);

    // syntra_http_serve_reactor(i64, i64) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_http_serve_reactor", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_http_serve_reactor".to_string(), fid);

    // syntra_tcp_connect(ptr, i64) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_tcp_connect", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_tcp_connect".to_string(), fid);

    // syntra_tcp_connect_tls(ptr, i64) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_tcp_connect_tls", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_tcp_connect_tls".to_string(), fid);

    // syntra_tcp_connect_tls_ca(ptr, i64, ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_tcp_connect_tls_ca", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_tcp_connect_tls_ca".to_string(), fid);

    // syntra_tcp_start_tls(ptr, ptr) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_tcp_start_tls", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_tcp_start_tls".to_string(), fid);

    // syntra_tcp_start_tls_ca(ptr, ptr, ptr) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_tcp_start_tls_ca", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_tcp_start_tls_ca".to_string(), fid);

    // 2. Define static string literals in rodata
    let mut string_data_ids: HashMap<String, DataId> = HashMap::new();
    let mut str_counter = 0;
    for func in &sir_module.functions {
        for block in &func.blocks {
            for inst in &block.instructions {
                if let Op::ConstString(s) = &inst.op {
                    if !string_data_ids.contains_key(s) {
                        let mut desc = DataDescription::new();
                        let mut bytes = s.as_bytes().to_vec();
                        bytes.push(0); // Null terminator
                        desc.define(bytes.into_boxed_slice());
                        let sym_name = format!("__ae_str_{str_counter}");
                        str_counter += 1;
                        let did = cl_module
                            .declare_data(&sym_name, Linkage::Local, false, false)
                            .map_err(|e| BackendError::Module(e.to_string()))?;
                        cl_module
                            .define_data(did, &desc)
                            .map_err(|e| BackendError::Module(e.to_string()))?;
                        string_data_ids.insert(s.clone(), did);
                    }
                }
            }
        }
    }

    // 3. Forward declare all user-defined functions
    for func in &sir_module.functions {
        let mut sig = cl_module.make_signature();
        sig.call_conv = CallConv::triple_default(cl_module.isa().triple());

        for param in &func.params {
            sig.params
                .push(AbiParam::new(to_cl_type(&param.ty, ptr_type)));
        }

        if func.return_type != Type::Void {
            sig.returns
                .push(AbiParam::new(to_cl_type(&func.return_type, ptr_type)));
        } else if func.name == "main" {
            sig.returns.push(AbiParam::new(types::I32));
        }

        let cl_func_name = if func.name == "main" {
            "main".to_string()
        } else {
            format!("syn_fn_{}", func.name)
        };

        let fid = cl_module
            .declare_function(&cl_func_name, Linkage::Export, &sig)
            .map_err(|e| BackendError::Module(e.to_string()))?;
        func_ids.insert(func.name.clone(), fid);
    }

    // 3.5 Forward-declare any external C functions or intrinsics called but not yet declared
    for func in &sir_module.functions {
        for block in &func.blocks {
            for inst in &block.instructions {
                if let Op::Call { func_name, args } = &inst.op {
                    if !func_ids.contains_key(func_name) {
                        let mut sig = cl_module.make_signature();
                        sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
                        for _ in args {
                            sig.params.push(AbiParam::new(ptr_type));
                        }
                        if inst.ty != Type::Void {
                            sig.returns
                                .push(AbiParam::new(to_cl_type(&inst.ty, ptr_type)));
                        }
                        if let Ok(fid) =
                            cl_module.declare_function(func_name, Linkage::Import, &sig)
                        {
                            func_ids.insert(func_name.clone(), fid);
                        }
                    }
                }
            }
        }
    }

    let mut ctx = cl_module.make_context();
    let mut func_ctx = FunctionBuilderContext::new();
    let line_starts = debug_info.map(|d| compute_line_starts(&d.source));
    let mut compiled_funcs_debug: Vec<CompiledFuncDebug> = Vec::new();

    // 4. Compile each function
    for func in &sir_module.functions {
        let fid = func_ids[&func.name];

        let mut sig = cl_module.make_signature();
        sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
        for param in &func.params {
            sig.params
                .push(AbiParam::new(to_cl_type(&param.ty, ptr_type)));
        }
        if func.return_type != Type::Void {
            sig.returns
                .push(AbiParam::new(to_cl_type(&func.return_type, ptr_type)));
        } else if func.name == "main" {
            sig.returns.push(AbiParam::new(types::I32));
        }

        ctx.func.signature = sig;
        let mut builder = FunctionBuilder::new(&mut ctx.func, &mut func_ctx);

        let mut block_map = HashMap::new();
        for b in &func.blocks {
            let cl_block = builder.create_block();
            block_map.insert(b.id, cl_block);
        }

        // Setup entry block
        let entry_cl_block = block_map[&func.entry_block];
        builder.append_block_params_for_function_params(entry_cl_block);
        builder.switch_to_block(entry_cl_block);

        let mut value_map: HashMap<ValueId, ClValue> = HashMap::new();
        let mut const_str_lens: HashMap<ValueId, i64> = HashMap::new();

        // Map function parameters
        for (i, param) in func.params.iter().enumerate() {
            let cl_val = builder.block_params(entry_cl_block)[i];
            value_map.insert(param.id, cl_val);
        }

        // Promote non-escaping scalar/pointer stack slots to Cranelift SSA Variables (mem2reg)
        let promotable_slots = find_promotable_stack_slots(func, sir_module, ptr_type);
        let mut promoted_vars: HashMap<ValueId, (Variable, types::Type)> =
            HashMap::with_capacity(promotable_slots.len());
        for (slot_id, var_ty) in promotable_slots {
            let var = builder.declare_var(var_ty);
            promoted_vars.insert(slot_id, (var, var_ty));
        }

        // Emit blocks
        for block in &func.blocks {
            let cl_block = block_map[&block.id];
            builder.switch_to_block(cl_block);

            // Instructions
            let mut inst_idx = 0usize;
            while inst_idx < block.instructions.len() {
                let inst = &block.instructions[inst_idx];
                if let (Some(dbg), Some(ref starts)) = (debug_info, &line_starts) {
                    if inst.span.end > inst.span.start && inst.span.start < dbg.source.len() {
                        let line = offset_to_line_1based(starts, inst.span.start);
                        builder.set_srcloc(SourceLoc::new(line));
                    }
                }

                // Peephole fusion:
                //   syntra_clear_error() ; (SetIndex | syntra_array_push) ; syntra_has_error()
                // On the in-bounds / in-capacity fast path, zero C FFI calls are emitted and
                // `has_error` resolves directly to 0. On the slow path, all three C calls run
                // in exact order so error semantics are 100% preserved.
                if inst_idx + 2 < block.instructions.len()
                    && matches!(
                        &inst.op,
                        Op::Call { func_name, args } if func_name == "syntra_clear_error" && args.is_empty()
                    )
                    && matches!(
                        &block.instructions[inst_idx + 2].op,
                        Op::Call { func_name, args } if func_name == "syntra_has_error" && args.is_empty()
                    )
                {
                    let mid_inst = &block.instructions[inst_idx + 1];
                    let err_inst = &block.instructions[inst_idx + 2];
                    let err_ret_ty = to_cl_type(&err_inst.ty, ptr_type);

                    match &mid_inst.op {
                        Op::SetIndex { array, index, val } => {
                            let arr_val = value_map[array];
                            let idx_val = value_map[index];
                            let raw_v = value_map[val];
                            let raw_v_ty = builder.func.dfg.value_type(raw_v);
                            let v_val = if raw_v_ty == types::F64 {
                                builder.ins().bitcast(types::I64, MemFlags::new(), raw_v)
                            } else if raw_v_ty == types::I8 {
                                builder.ins().uextend(types::I64, raw_v)
                            } else {
                                raw_v
                            };

                            let len_bb = builder.create_block();
                            let store_bb = builder.create_block();
                            let slow_bb = builder.create_block();
                            let merge_bb = builder.create_block();
                            builder.append_block_param(merge_bb, err_ret_ty);

                            let is_null = builder.ins().icmp_imm(IntCC::Equal, arr_val, 0);
                            builder.ins().brif(is_null, slow_bb, &[], len_bb, &[]);

                            builder.switch_to_block(len_bb);
                            builder.seal_block(len_bb);
                            let len =
                                builder
                                    .ins()
                                    .load(types::I64, MemFlags::trusted(), arr_val, 0);
                            let in_bounds =
                                builder.ins().icmp(IntCC::UnsignedLessThan, idx_val, len);
                            builder.ins().brif(in_bounds, store_bb, &[], slow_bb, &[]);

                            builder.switch_to_block(store_bb);
                            builder.seal_block(store_bb);
                            let elems =
                                builder
                                    .ins()
                                    .load(ptr_type, MemFlags::trusted(), arr_val, 16);
                            let byte_off = builder.ins().ishl_imm(idx_val, 3);
                            let elem_ptr = builder.ins().iadd(elems, byte_off);
                            builder.ins().store(MemFlags::trusted(), v_val, elem_ptr, 0);
                            let no_err = builder.ins().iconst(err_ret_ty, 0);
                            builder
                                .ins()
                                .jump(merge_bb, &[cranelift_codegen::ir::BlockArg::Value(no_err)]);

                            builder.switch_to_block(slow_bb);
                            builder.seal_block(slow_bb);
                            let clear_ref = cl_module
                                .declare_func_in_func(func_ids["syntra_clear_error"], builder.func);
                            builder.ins().call(clear_ref, &[]);
                            let set_ref = cl_module
                                .declare_func_in_func(func_ids["syntra_array_set"], builder.func);
                            builder.ins().call(set_ref, &[arr_val, idx_val, v_val]);
                            let has_err_ref = cl_module
                                .declare_func_in_func(func_ids["syntra_has_error"], builder.func);
                            let has_err_call = builder.ins().call(has_err_ref, &[]);
                            let mut slow_err = builder.inst_results(has_err_call)[0];
                            let slow_err_ty = builder.func.dfg.value_type(slow_err);
                            if slow_err_ty == types::I64 && err_ret_ty == types::I8 {
                                slow_err = builder.ins().ireduce(types::I8, slow_err);
                            } else if slow_err_ty == types::I8 && err_ret_ty == types::I64 {
                                slow_err = builder.ins().uextend(types::I64, slow_err);
                            }
                            builder.ins().jump(
                                merge_bb,
                                &[cranelift_codegen::ir::BlockArg::Value(slow_err)],
                            );

                            builder.switch_to_block(merge_bb);
                            builder.seal_block(merge_bb);
                            let zero_i64 = builder.ins().iconst(types::I64, 0);
                            value_map.insert(inst.result, zero_i64);
                            value_map.insert(mid_inst.result, zero_i64);
                            value_map.insert(err_inst.result, builder.block_params(merge_bb)[0]);
                            inst_idx += 3;
                            continue;
                        }
                        Op::Call { func_name, args }
                            if func_name == "syntra_array_push" && args.len() == 2 =>
                        {
                            let arr_val = value_map[&args[0]];
                            let raw_v = value_map[&args[1]];
                            let raw_v_ty = builder.func.dfg.value_type(raw_v);
                            let v_val = if raw_v_ty == types::F64 {
                                builder.ins().bitcast(types::I64, MemFlags::new(), raw_v)
                            } else if raw_v_ty == types::I8 {
                                builder.ins().uextend(types::I64, raw_v)
                            } else {
                                raw_v
                            };

                            let cap_bb = builder.create_block();
                            let push_bb = builder.create_block();
                            let slow_bb = builder.create_block();
                            let merge_bb = builder.create_block();
                            builder.append_block_param(merge_bb, types::I64);
                            builder.append_block_param(merge_bb, err_ret_ty);

                            let is_null = builder.ins().icmp_imm(IntCC::Equal, arr_val, 0);
                            builder.ins().brif(is_null, slow_bb, &[], cap_bb, &[]);

                            builder.switch_to_block(cap_bb);
                            builder.seal_block(cap_bb);
                            let len =
                                builder
                                    .ins()
                                    .load(types::I64, MemFlags::trusted(), arr_val, 0);
                            let cap =
                                builder
                                    .ins()
                                    .load(types::I64, MemFlags::trusted(), arr_val, 8);
                            let has_room = builder.ins().icmp(IntCC::UnsignedLessThan, len, cap);
                            builder.ins().brif(has_room, push_bb, &[], slow_bb, &[]);

                            builder.switch_to_block(push_bb);
                            builder.seal_block(push_bb);
                            let elems =
                                builder
                                    .ins()
                                    .load(ptr_type, MemFlags::trusted(), arr_val, 16);
                            let byte_off = builder.ins().ishl_imm(len, 3);
                            let elem_ptr = builder.ins().iadd(elems, byte_off);
                            builder.ins().store(MemFlags::trusted(), v_val, elem_ptr, 0);
                            let new_len = builder.ins().iadd_imm(len, 1);
                            builder
                                .ins()
                                .store(MemFlags::trusted(), new_len, arr_val, 0);
                            let no_err = builder.ins().iconst(err_ret_ty, 0);
                            builder.ins().jump(
                                merge_bb,
                                &[
                                    cranelift_codegen::ir::BlockArg::Value(new_len),
                                    cranelift_codegen::ir::BlockArg::Value(no_err),
                                ],
                            );

                            builder.switch_to_block(slow_bb);
                            builder.seal_block(slow_bb);
                            let clear_ref = cl_module
                                .declare_func_in_func(func_ids["syntra_clear_error"], builder.func);
                            builder.ins().call(clear_ref, &[]);
                            let push_ref = cl_module
                                .declare_func_in_func(func_ids["syntra_array_push"], builder.func);
                            let push_call = builder.ins().call(push_ref, &[arr_val, v_val]);
                            let slow_len = builder.inst_results(push_call)[0];
                            let has_err_ref = cl_module
                                .declare_func_in_func(func_ids["syntra_has_error"], builder.func);
                            let has_err_call = builder.ins().call(has_err_ref, &[]);
                            let mut slow_err = builder.inst_results(has_err_call)[0];
                            let slow_err_ty = builder.func.dfg.value_type(slow_err);
                            if slow_err_ty == types::I64 && err_ret_ty == types::I8 {
                                slow_err = builder.ins().ireduce(types::I8, slow_err);
                            } else if slow_err_ty == types::I8 && err_ret_ty == types::I64 {
                                slow_err = builder.ins().uextend(types::I64, slow_err);
                            }
                            builder.ins().jump(
                                merge_bb,
                                &[
                                    cranelift_codegen::ir::BlockArg::Value(slow_len),
                                    cranelift_codegen::ir::BlockArg::Value(slow_err),
                                ],
                            );

                            builder.switch_to_block(merge_bb);
                            builder.seal_block(merge_bb);
                            let zero_i64 = builder.ins().iconst(types::I64, 0);
                            value_map.insert(inst.result, zero_i64);
                            value_map.insert(mid_inst.result, builder.block_params(merge_bb)[0]);
                            value_map.insert(err_inst.result, builder.block_params(merge_bb)[1]);
                            inst_idx += 3;
                            continue;
                        }
                        _ => {}
                    }
                }
                let cl_val = match &inst.op {
                    Op::ConstInt(i) => builder.ins().iconst(types::I64, *i),
                    Op::ConstFloat(f) => builder.ins().f64const(*f),
                    Op::ConstBool(b) => builder.ins().iconst(types::I8, if *b { 1 } else { 0 }),
                    Op::ConstNull => builder.ins().iconst(ptr_type, 0),
                    Op::ConstString(s) => {
                        let encoded_len =
                            (s.len() as i64) | if s.is_ascii() { 1i64 << 62 } else { 0 };
                        const_str_lens.insert(inst.result, encoded_len);
                        let did = string_data_ids[s];
                        let local_data = cl_module.declare_data_in_func(did, builder.func);
                        builder.ins().symbol_value(ptr_type, local_data)
                    }
                    Op::Binary { op, left, right } => {
                        let mut l = value_map[left];
                        let mut r = value_map[right];
                        let l_ty = builder.func.dfg.value_type(l);
                        let r_ty = builder.func.dfg.value_type(r);

                        let is_float = l_ty == types::F64 || r_ty == types::F64;
                        if is_float {
                            if l_ty != types::F64 {
                                if l_ty == types::I8 {
                                    l = builder.ins().uextend(types::I64, l);
                                }
                                l = builder.ins().fcvt_from_sint(types::F64, l);
                            }
                            if r_ty != types::F64 {
                                if r_ty == types::I8 {
                                    r = builder.ins().uextend(types::I64, r);
                                }
                                r = builder.ins().fcvt_from_sint(types::F64, r);
                            }
                            match op {
                                BinaryOp::Add => builder.ins().fadd(l, r),
                                BinaryOp::Sub => builder.ins().fsub(l, r),
                                BinaryOp::Mul => builder.ins().fmul(l, r),
                                BinaryOp::Div => builder.ins().fdiv(l, r),
                                BinaryOp::EqualEqual => builder.ins().fcmp(FloatCC::Equal, l, r),
                                BinaryOp::NotEqual => builder.ins().fcmp(FloatCC::NotEqual, l, r),
                                BinaryOp::Less => builder.ins().fcmp(FloatCC::LessThan, l, r),
                                BinaryOp::LessEqual => {
                                    builder.ins().fcmp(FloatCC::LessThanOrEqual, l, r)
                                }
                                BinaryOp::Greater => builder.ins().fcmp(FloatCC::GreaterThan, l, r),
                                BinaryOp::GreaterEqual => {
                                    builder.ins().fcmp(FloatCC::GreaterThanOrEqual, l, r)
                                }
                                _ => builder.ins().iconst(types::I64, 0),
                            }
                        } else {
                            if l_ty != r_ty {
                                if l_ty == types::I8 && r_ty == types::I64 {
                                    l = builder.ins().uextend(types::I64, l);
                                } else if l_ty == types::I64 && r_ty == types::I8 {
                                    r = builder.ins().uextend(types::I64, r);
                                }
                            }
                            match op {
                                BinaryOp::Add => builder.ins().iadd(l, r),
                                BinaryOp::Sub => builder.ins().isub(l, r),
                                BinaryOp::Mul => builder.ins().imul(l, r),
                                BinaryOp::Div => {
                                    let div_fid = func_ids["syntra_int_div"];
                                    let callee_ref =
                                        cl_module.declare_func_in_func(div_fid, builder.func);
                                    let call_inst = builder.ins().call(callee_ref, &[l, r]);
                                    builder.inst_results(call_inst)[0]
                                }
                                BinaryOp::EqualEqual => builder.ins().icmp(IntCC::Equal, l, r),
                                BinaryOp::NotEqual => builder.ins().icmp(IntCC::NotEqual, l, r),
                                BinaryOp::Less => builder.ins().icmp(IntCC::SignedLessThan, l, r),
                                BinaryOp::LessEqual => {
                                    builder.ins().icmp(IntCC::SignedLessThanOrEqual, l, r)
                                }
                                BinaryOp::Greater => {
                                    builder.ins().icmp(IntCC::SignedGreaterThan, l, r)
                                }
                                BinaryOp::GreaterEqual => {
                                    builder.ins().icmp(IntCC::SignedGreaterThanOrEqual, l, r)
                                }
                                BinaryOp::And => builder.ins().band(l, r),
                                BinaryOp::Or => builder.ins().bor(l, r),
                                BinaryOp::Mod => {
                                    let rem_fid = func_ids["syntra_int_rem"];
                                    let callee_ref =
                                        cl_module.declare_func_in_func(rem_fid, builder.func);
                                    let call_inst = builder.ins().call(callee_ref, &[l, r]);
                                    builder.inst_results(call_inst)[0]
                                }
                                BinaryOp::BitwiseAnd => builder.ins().band(l, r),
                                BinaryOp::BitwiseOr => builder.ins().bor(l, r),
                                BinaryOp::BitwiseXor => builder.ins().bxor(l, r),
                                BinaryOp::Shl => builder.ins().ishl(l, r),
                                BinaryOp::Shr => builder.ins().ushr(l, r),
                            }
                        }
                    }
                    Op::Call { func_name, args } => {
                        if func_name == "syntra_concat_str_n" && !args.is_empty() {
                            let count = args.len();
                            let bytes = (count * 8) as u32;
                            let parts_slot = builder.create_sized_stack_slot(
                                cranelift_codegen::ir::StackSlotData::new(
                                    cranelift_codegen::ir::StackSlotKind::ExplicitSlot,
                                    bytes,
                                    3,
                                ),
                            );
                            let lens_slot = builder.create_sized_stack_slot(
                                cranelift_codegen::ir::StackSlotData::new(
                                    cranelift_codegen::ir::StackSlotKind::ExplicitSlot,
                                    bytes,
                                    3,
                                ),
                            );
                            for (i, a) in args.iter().enumerate() {
                                let part_val = value_map[a];
                                let known_len = const_str_lens.get(a).copied().unwrap_or(-1);
                                let len_val = builder.ins().iconst(types::I64, known_len);
                                let offset = (i * 8) as i32;
                                builder.ins().stack_store(part_val, parts_slot, offset);
                                builder.ins().stack_store(len_val, lens_slot, offset);
                            }
                            let parts_ptr = builder.ins().stack_addr(ptr_type, parts_slot, 0);
                            let lens_ptr = builder.ins().stack_addr(ptr_type, lens_slot, 0);
                            let count_val = builder.ins().iconst(types::I64, count as i64);
                            let concat_fid = func_ids["syntra_concat_str_n"];
                            let callee_ref =
                                cl_module.declare_func_in_func(concat_fid, builder.func);
                            let call_inst = builder
                                .ins()
                                .call(callee_ref, &[parts_ptr, lens_ptr, count_val]);
                            builder.inst_results(call_inst)[0]
                        } else if func_name == "syntra_array_push" && args.len() == 2 {
                            let arr_val = value_map[&args[0]];
                            let raw_v = value_map[&args[1]];
                            let raw_v_ty = builder.func.dfg.value_type(raw_v);
                            let v_val = if raw_v_ty == types::F64 {
                                builder.ins().bitcast(types::I64, MemFlags::new(), raw_v)
                            } else if raw_v_ty == types::I8 {
                                builder.ins().uextend(types::I64, raw_v)
                            } else {
                                raw_v
                            };

                            let cap_bb = builder.create_block();
                            let fast_bb = builder.create_block();
                            let push_bb = builder.create_block();
                            let slow_bb = builder.create_block();
                            let merge_bb = builder.create_block();
                            builder.append_block_param(merge_bb, types::I64);

                            let is_null = builder.ins().icmp_imm(IntCC::Equal, arr_val, 0);
                            builder.ins().brif(is_null, slow_bb, &[], cap_bb, &[]);

                            builder.switch_to_block(cap_bb);
                            builder.seal_block(cap_bb);
                            let len = builder.ins().load(types::I64, MemFlags::new(), arr_val, 0);
                            let cap = builder.ins().load(types::I64, MemFlags::new(), arr_val, 8);
                            let has_room = builder.ins().icmp(IntCC::UnsignedLessThan, len, cap);
                            builder.ins().brif(has_room, fast_bb, &[], slow_bb, &[]);

                            builder.switch_to_block(fast_bb);
                            builder.seal_block(fast_bb);
                            let elems = builder.ins().load(ptr_type, MemFlags::new(), arr_val, 16);
                            let elems_null = builder.ins().icmp_imm(IntCC::Equal, elems, 0);
                            builder.ins().brif(elems_null, slow_bb, &[], push_bb, &[]);

                            builder.switch_to_block(push_bb);
                            builder.seal_block(push_bb);
                            let byte_off = builder.ins().ishl_imm(len, 3);
                            let elem_ptr = builder.ins().iadd(elems, byte_off);
                            builder.ins().store(MemFlags::new(), v_val, elem_ptr, 0);
                            let new_len = builder.ins().iadd_imm(len, 1);
                            builder.ins().store(MemFlags::new(), new_len, arr_val, 0);
                            builder
                                .ins()
                                .jump(merge_bb, &[cranelift_codegen::ir::BlockArg::Value(new_len)]);

                            builder.switch_to_block(slow_bb);
                            builder.seal_block(slow_bb);
                            let push_fid = func_ids["syntra_array_push"];
                            let callee_ref = cl_module.declare_func_in_func(push_fid, builder.func);
                            let call_inst = builder.ins().call(callee_ref, &[arr_val, v_val]);
                            let slow_res = builder.inst_results(call_inst)[0];
                            builder.ins().jump(
                                merge_bb,
                                &[cranelift_codegen::ir::BlockArg::Value(slow_res)],
                            );

                            builder.switch_to_block(merge_bb);
                            builder.seal_block(merge_bb);
                            builder.block_params(merge_bb)[0]
                        } else if let Some(callee_id) = func_ids.get(func_name) {
                            let callee_ref =
                                cl_module.declare_func_in_func(*callee_id, builder.func);
                            let sig_ref = builder.func.dfg.ext_funcs[callee_ref].signature;
                            let arg_vals: Vec<ClValue> = args
                                .iter()
                                .enumerate()
                                .map(|(i, a)| {
                                    let val = value_map[a];
                                    let val_ty = builder.func.dfg.value_type(val);
                                    let expected_ty = builder.func.dfg.signatures[sig_ref]
                                        .params
                                        .get(i)
                                        .map(|p| p.value_type)
                                        .unwrap_or(val_ty);
                                    if val_ty == types::I8 && expected_ty == types::I64 {
                                        builder.ins().uextend(types::I64, val)
                                    } else if val_ty == types::I64 && expected_ty == types::I8 {
                                        builder.ins().ireduce(types::I8, val)
                                    } else if func_name == "syntra_array_push"
                                        && i == 1
                                        && val_ty == types::F64
                                        && expected_ty == types::I64
                                    {
                                        builder.ins().bitcast(types::I64, MemFlags::new(), val)
                                    } else if val_ty == types::I64 && expected_ty == types::F64 {
                                        builder.ins().fcvt_from_sint(types::F64, val)
                                    } else {
                                        val
                                    }
                                })
                                .collect();
                            let call_inst = builder.ins().call(callee_ref, &arg_vals);
                            let results = builder.inst_results(call_inst);
                            if results.is_empty() {
                                builder.ins().iconst(types::I64, 0)
                            } else {
                                let mut res = results[0];
                                let res_ty = builder.func.dfg.value_type(res);
                                let expected_ret_ty = to_cl_type(&inst.ty, ptr_type);
                                if res_ty == types::I64 && expected_ret_ty == types::I8 {
                                    res = builder.ins().ireduce(types::I8, res);
                                } else if res_ty == types::I8 && expected_ret_ty == types::I64 {
                                    res = builder.ins().uextend(types::I64, res);
                                }
                                res
                            }
                        } else {
                            builder.ins().iconst(types::I64, 0)
                        }
                    }
                    Op::NewObject { class_name, .. } => {
                        let alloc_fid = func_ids["syntra_alloc"];
                        let callee_ref = cl_module.declare_func_in_func(alloc_fid, builder.func);
                        let alloc_size = sir_module
                            .class_sizes
                            .get(class_name)
                            .copied()
                            .unwrap_or(64) as i64;
                        let size_val = builder.ins().iconst(types::I64, alloc_size.max(64));
                        let call_inst = builder.ins().call(callee_ref, &[size_val]);
                        builder.inst_results(call_inst)[0]
                    }
                    Op::FuncAddr { func_name } => {
                        if let Some(&callee_id) = func_ids.get(func_name) {
                            let callee_ref =
                                cl_module.declare_func_in_func(callee_id, builder.func);
                            builder.ins().func_addr(ptr_type, callee_ref)
                        } else {
                            builder.ins().iconst(ptr_type, 0)
                        }
                    }
                    Op::Alloc { domain, ty } => {
                        if let Some(&(var, var_ty)) = promoted_vars.get(&inst.result) {
                            let zero = if var_ty == types::F64 {
                                builder.ins().f64const(0.0)
                            } else {
                                builder.ins().iconst(var_ty, 0)
                            };
                            builder.def_var(var, zero);
                            zero
                        } else {
                            let class_name = extract_class_name(&inst.ty, ty);
                            let alloc_size = class_name
                                .and_then(|n| sir_module.class_sizes.get(n))
                                .copied()
                                .unwrap_or(8) as i64;

                            match domain {
                                MemoryDomain::Stack => {
                                    let padded_size = ((alloc_size.max(8) + 7) & !7) as u32;
                                    let slot = builder.create_sized_stack_slot(
                                        cranelift_codegen::ir::StackSlotData::new(
                                            cranelift_codegen::ir::StackSlotKind::ExplicitSlot,
                                            padded_size,
                                            3, // 2^3 = 8-byte alignment
                                        ),
                                    );
                                    let zero = builder.ins().iconst(types::I64, 0);
                                    let mut off = 0i32;
                                    while (off as u32) < padded_size {
                                        builder.ins().stack_store(zero, slot, off);
                                        off += 8;
                                    }
                                    builder.ins().stack_addr(ptr_type, slot, 0)
                                }
                                _ => {
                                    let alloc_fid = func_ids["syntra_alloc"];
                                    let callee_ref =
                                        cl_module.declare_func_in_func(alloc_fid, builder.func);
                                    let size_val =
                                        builder.ins().iconst(types::I64, alloc_size.max(64));
                                    let call_inst = builder.ins().call(callee_ref, &[size_val]);
                                    builder.inst_results(call_inst)[0]
                                }
                            }
                        }
                    }
                    Op::Load { ptr } => {
                        if let Some(&(var, _)) = promoted_vars.get(ptr) {
                            builder.use_var(var)
                        } else {
                            let p = value_map[ptr];
                            let cl_ty = to_cl_type(&inst.ty, ptr_type);
                            builder.ins().load(
                                cl_ty,
                                cranelift_codegen::ir::MemFlags::trusted(),
                                p,
                                0,
                            )
                        }
                    }
                    Op::Store { ptr, val } => {
                        if let Some(&(var, var_ty)) = promoted_vars.get(ptr) {
                            let raw_v = value_map[val];
                            let v_ty = builder.func.dfg.value_type(raw_v);
                            let v = if v_ty == var_ty {
                                raw_v
                            } else if v_ty == types::I8 && var_ty == types::I64 {
                                builder.ins().uextend(types::I64, raw_v)
                            } else if v_ty == types::I64 && var_ty == types::I8 {
                                builder.ins().ireduce(types::I8, raw_v)
                            } else if v_ty == types::I64 && var_ty == types::F64 {
                                builder.ins().fcvt_from_sint(types::F64, raw_v)
                            } else if v_ty == types::F64 && var_ty == types::I64 {
                                builder.ins().bitcast(types::I64, MemFlags::new(), raw_v)
                            } else {
                                raw_v
                            };
                            builder.def_var(var, v);
                            builder.ins().iconst(types::I64, 0)
                        } else {
                            let p = value_map[ptr];
                            let v = value_map[val];
                            builder.ins().store(
                                cranelift_codegen::ir::MemFlags::trusted(),
                                v,
                                p,
                                0,
                            );
                            builder.ins().iconst(types::I64, 0)
                        }
                    }
                    Op::GetField { object, offset, .. } => {
                        let p = value_map[object];
                        let cl_ty = to_cl_type(&inst.ty, ptr_type);
                        builder.ins().load(
                            cl_ty,
                            cranelift_codegen::ir::MemFlags::trusted(),
                            p,
                            *offset as i32,
                        )
                    }
                    Op::SetField {
                        object,
                        offset,
                        val,
                        ..
                    } => {
                        let p = value_map[object];
                        let v = value_map[val];
                        builder.ins().store(
                            cranelift_codegen::ir::MemFlags::trusted(),
                            v,
                            p,
                            *offset as i32,
                        );
                        builder.ins().iconst(types::I64, 0)
                    }
                    Op::AllocArray { len, .. } => {
                        let alloc_fid = func_ids["syntra_alloc_array"];
                        let callee_ref = cl_module.declare_func_in_func(alloc_fid, builder.func);
                        let len_val = value_map[len];
                        let call_inst = builder.ins().call(callee_ref, &[len_val]);
                        builder.inst_results(call_inst)[0]
                    }
                    Op::GetIndex { array, index } => {
                        let arr_val = value_map[array];
                        let idx_val = value_map[index];
                        let res_ty = if inst.ty == Type::Float {
                            types::F64
                        } else if inst.ty == Type::Bool {
                            types::I8
                        } else {
                            types::I64
                        };

                        let len_bb = builder.create_block();
                        let load_bb = builder.create_block();
                        let oob_bb = builder.create_block();
                        let merge_bb = builder.create_block();
                        builder.append_block_param(merge_bb, res_ty);

                        let is_null = builder.ins().icmp_imm(IntCC::Equal, arr_val, 0);
                        builder.ins().brif(is_null, oob_bb, &[], len_bb, &[]);

                        builder.switch_to_block(len_bb);
                        builder.seal_block(len_bb);
                        let len = builder
                            .ins()
                            .load(types::I64, MemFlags::trusted(), arr_val, 0);
                        let in_bounds = builder.ins().icmp(IntCC::UnsignedLessThan, idx_val, len);
                        builder.ins().brif(in_bounds, load_bb, &[], oob_bb, &[]);

                        builder.switch_to_block(load_bb);
                        builder.seal_block(load_bb);
                        let elems = builder
                            .ins()
                            .load(ptr_type, MemFlags::trusted(), arr_val, 16);
                        let byte_off = builder.ins().ishl_imm(idx_val, 3);
                        let elem_ptr = builder.ins().iadd(elems, byte_off);
                        let loaded = if inst.ty == Type::Float {
                            builder
                                .ins()
                                .load(types::F64, MemFlags::trusted(), elem_ptr, 0)
                        } else {
                            let raw =
                                builder
                                    .ins()
                                    .load(types::I64, MemFlags::trusted(), elem_ptr, 0);
                            if inst.ty == Type::Bool {
                                builder.ins().ireduce(types::I8, raw)
                            } else {
                                raw
                            }
                        };
                        builder
                            .ins()
                            .jump(merge_bb, &[cranelift_codegen::ir::BlockArg::Value(loaded)]);

                        builder.switch_to_block(oob_bb);
                        builder.seal_block(oob_bb);
                        let zero = if res_ty == types::F64 {
                            builder.ins().f64const(0.0)
                        } else {
                            builder.ins().iconst(res_ty, 0)
                        };
                        builder
                            .ins()
                            .jump(merge_bb, &[cranelift_codegen::ir::BlockArg::Value(zero)]);

                        builder.switch_to_block(merge_bb);
                        builder.seal_block(merge_bb);
                        builder.block_params(merge_bb)[0]
                    }
                    Op::SetIndex { array, index, val } => {
                        let arr_val = value_map[array];
                        let idx_val = value_map[index];
                        let v_val = value_map[val];
                        let value_ty = builder.func.dfg.value_type(v_val);
                        let v_val = if value_ty == types::F64 {
                            builder.ins().bitcast(types::I64, MemFlags::new(), v_val)
                        } else if value_ty == types::I8 {
                            builder.ins().uextend(types::I64, v_val)
                        } else {
                            v_val
                        };

                        let len_bb = builder.create_block();
                        let fast_bb = builder.create_block();
                        let store_bb = builder.create_block();
                        let slow_bb = builder.create_block();
                        let merge_bb = builder.create_block();

                        let is_null = builder.ins().icmp_imm(IntCC::Equal, arr_val, 0);
                        builder.ins().brif(is_null, slow_bb, &[], len_bb, &[]);

                        builder.switch_to_block(len_bb);
                        builder.seal_block(len_bb);
                        let len = builder.ins().load(types::I64, MemFlags::new(), arr_val, 0);
                        let in_bounds = builder.ins().icmp(IntCC::UnsignedLessThan, idx_val, len);
                        builder.ins().brif(in_bounds, fast_bb, &[], slow_bb, &[]);

                        builder.switch_to_block(fast_bb);
                        builder.seal_block(fast_bb);
                        let elems = builder.ins().load(ptr_type, MemFlags::new(), arr_val, 16);
                        let elems_null = builder.ins().icmp_imm(IntCC::Equal, elems, 0);
                        builder.ins().brif(elems_null, slow_bb, &[], store_bb, &[]);

                        builder.switch_to_block(store_bb);
                        builder.seal_block(store_bb);
                        let byte_off = builder.ins().ishl_imm(idx_val, 3);
                        let elem_ptr = builder.ins().iadd(elems, byte_off);
                        builder.ins().store(MemFlags::new(), v_val, elem_ptr, 0);
                        builder.ins().jump(merge_bb, &[]);

                        builder.switch_to_block(slow_bb);
                        builder.seal_block(slow_bb);
                        let set_fid = func_ids["syntra_array_set"];
                        let callee_ref = cl_module.declare_func_in_func(set_fid, builder.func);
                        builder.ins().call(callee_ref, &[arr_val, idx_val, v_val]);
                        builder.ins().jump(merge_bb, &[]);

                        builder.switch_to_block(merge_bb);
                        builder.seal_block(merge_bb);
                        builder.ins().iconst(types::I64, 0)
                    }
                    Op::ArrayLength { array } => {
                        let arr_val = value_map[array];
                        let non_null_bb = builder.create_block();
                        let null_bb = builder.create_block();
                        let merge_bb = builder.create_block();
                        builder.append_block_param(merge_bb, types::I64);

                        let is_null = builder.ins().icmp_imm(IntCC::Equal, arr_val, 0);
                        builder.ins().brif(is_null, null_bb, &[], non_null_bb, &[]);

                        builder.switch_to_block(non_null_bb);
                        builder.seal_block(non_null_bb);
                        let len = builder.ins().load(types::I64, MemFlags::new(), arr_val, 0);
                        builder
                            .ins()
                            .jump(merge_bb, &[cranelift_codegen::ir::BlockArg::Value(len)]);

                        builder.switch_to_block(null_bb);
                        builder.seal_block(null_bb);
                        let zero = builder.ins().iconst(types::I64, 0);
                        builder
                            .ins()
                            .jump(merge_bb, &[cranelift_codegen::ir::BlockArg::Value(zero)]);

                        builder.switch_to_block(merge_bb);
                        builder.seal_block(merge_bb);
                        builder.block_params(merge_bb)[0]
                    }
                    Op::Guard {
                        cond,
                        deopt_target,
                        deopt_args: _,
                        reason: _,
                    } => {
                        let c_val = value_map[cond];
                        let target_block = block_map[deopt_target];
                        let cont_block = builder.create_block();

                        // If cond is true, continue fast-path; if false, transfer execution to deopt fallback
                        builder
                            .ins()
                            .brif(c_val, cont_block, &[], target_block, &[]);
                        builder.seal_block(cont_block);
                        builder.switch_to_block(cont_block);
                        builder.ins().iconst(types::I64, 0)
                    }
                };

                value_map.insert(inst.result, cl_val);
                inst_idx += 1;
            }

            // Terminator
            match &block.terminator {
                Terminator::Return(val, _) => {
                    if let Some(v) = val {
                        let mut ret_val = value_map[v];
                        let actual_ty = builder.func.dfg.value_type(ret_val);
                        let expected_ty = to_cl_type(&func.return_type, ptr_type);
                        if actual_ty == types::I8 && expected_ty == types::I64 {
                            ret_val = builder.ins().uextend(types::I64, ret_val);
                        } else if actual_ty == types::F64 && expected_ty == types::I64 {
                            ret_val = builder.ins().bitcast(types::I64, MemFlags::new(), ret_val);
                        }
                        builder.ins().return_(&[ret_val]);
                    } else if func.name == "main" {
                        let zero = builder.ins().iconst(types::I32, 0);
                        builder.ins().return_(&[zero]);
                    } else if func.return_type == Type::Float {
                        let zero = builder.ins().f64const(0.0);
                        builder.ins().return_(&[zero]);
                    } else if func.return_type == Type::Bool {
                        let zero = builder.ins().iconst(types::I8, 0);
                        builder.ins().return_(&[zero]);
                    } else if func.return_type != Type::Void {
                        let zero = builder.ins().iconst(types::I64, 0);
                        builder.ins().return_(&[zero]);
                    } else {
                        builder.ins().return_(&[]);
                    }
                }
                Terminator::Branch(target, _args, _) => {
                    let target_block = block_map[target];
                    builder.ins().jump(target_block, &[]);
                }
                Terminator::CondBranch {
                    cond,
                    then_block,
                    else_block,
                    ..
                } => {
                    let cond_val = value_map[cond];
                    let tb = block_map[then_block];
                    let eb = block_map[else_block];
                    builder.ins().brif(cond_val, tb, &[], eb, &[]);
                }
            }
        }

        builder.seal_all_blocks();
        builder.finalize();

        cl_module.define_function(fid, &mut ctx).map_err(|e| {
            BackendError::Module(format!(
                "Function '{}' compilation error: {}\nFunc IR:\n{}",
                func.name,
                e,
                ctx.func.display()
            ))
        })?;
        if debug_info.is_some() {
            if let Some(compiled) = ctx.compiled_code() {
                let code_len = compiled.code_buffer().len() as u64;
                let srclocs: Vec<(u32, SourceLoc)> = compiled
                    .buffer
                    .get_srclocs_sorted()
                    .iter()
                    .map(|sl| (sl.start, sl.loc))
                    .collect();
                compiled_funcs_debug.push(CompiledFuncDebug {
                    name: func.name.clone(),
                    fid,
                    code_len,
                    srclocs,
                });
            }
        }
        cl_module.clear_context(&mut ctx);
    }

    let mut product = cl_module.finish();
    if let Some(dbg) = debug_info {
        emit_dwarf_sections(
            &mut product,
            ptr_bytes,
            is_little_endian,
            dbg,
            &compiled_funcs_debug,
        )
        .map_err(BackendError::Module)?;
    }
    let obj_bytes = product
        .emit()
        .map_err(|e| BackendError::Module(e.to_string()))?;

    fs::write(output_obj, obj_bytes)?;
    Ok(())
}

fn reject_unsupported_block_arguments(sir_module: &SirModule) -> Result<(), BackendError> {
    for function in &sir_module.functions {
        for block in &function.blocks {
            if !block.params.is_empty() {
                return Err(BackendError::Module(format!(
                    "Function '{}' uses SIR block parameters, which the native backend does not support",
                    function.name
                )));
            }
            for instruction in &block.instructions {
                if let Op::Guard { deopt_args, .. } = &instruction.op {
                    if !deopt_args.is_empty() {
                        return Err(BackendError::Module(format!(
                            "Function '{}' uses guard deoptimization arguments, which the native backend does not support",
                            function.name
                        )));
                    }
                }
            }
            match &block.terminator {
                Terminator::Branch(_, args, _) if !args.is_empty() => {
                    return Err(BackendError::Module(format!(
                        "Function '{}' uses branch arguments, which the native backend does not support",
                        function.name
                    )));
                }
                Terminator::CondBranch {
                    then_args,
                    else_args,
                    ..
                } if !then_args.is_empty() || !else_args.is_empty() => {
                    return Err(BackendError::Module(format!(
                        "Function '{}' uses conditional branch arguments, which the native backend does not support",
                        function.name
                    )));
                }
                Terminator::Return(_, _)
                | Terminator::Branch(_, _, _)
                | Terminator::CondBranch { .. } => {}
            }
        }
    }
    Ok(())
}

fn runtime_cache_fingerprint(parts: &[&[u8]]) -> String {
    // 128-bit dual-seed FNV-1a fingerprint (zero external dependencies).
    let mut h1: u64 = 0xcbf29ce484222325;
    let mut h2: u64 = 0x84222325cbf29ce4;
    for part in parts {
        let len_bytes = (part.len() as u64).to_le_bytes();
        for &b in &len_bytes {
            h1 ^= u64::from(b);
            h1 = h1.wrapping_mul(0x100000001b3);
            h2 ^= u64::from(b);
            h2 = h2.wrapping_mul(0x00000100000001b3 ^ 0x9e3779b97f4a7c15);
        }
        for &b in *part {
            h1 ^= u64::from(b);
            h1 = h1.wrapping_mul(0x100000001b3);
            h2 = h2.wrapping_mul(0x9e3779b97f4a7c15) ^ u64::from(b);
            h2 = h2.rotate_left(13);
        }
    }
    format!("{h1:016x}{h2:016x}")
}

fn resolve_runtime_cache_dir() -> Option<std::path::PathBuf> {
    let mut candidates = Vec::new();
    if let Some(dir) = std::env::var("SYNTRA_CACHE_DIR")
        .ok()
        .filter(|d| !d.trim().is_empty())
    {
        candidates.push(std::path::PathBuf::from(dir).join("rt"));
    }
    if let Some(home) = std::env::var("HOME").ok().filter(|h| !h.trim().is_empty()) {
        candidates.push(std::path::PathBuf::from(home).join(".cache/syntra/rt"));
    }
    candidates.push(std::env::temp_dir().join("syntra_rt_cache"));

    for dir in candidates {
        if fs::create_dir_all(&dir).is_ok() {
            let pid = std::process::id();
            let probe = dir.join(format!(".probe_{pid}"));
            if fs::write(&probe, b"").is_ok() {
                let _ = fs::remove_file(&probe);
                return Some(dir);
            }
        }
    }
    None
}

pub(crate) fn ensure_cached_runtime_object(
    name: &str,
    source: &str,
    cross_target: Option<&str>,
    linux_target: bool,
    seq: u64,
) -> Result<Option<std::path::PathBuf>, BackendError> {
    let Some(cache_dir) = resolve_runtime_cache_dir() else {
        return Ok(None);
    };
    let target_key = cross_target.unwrap_or("host");
    let section_flags = if linux_target { "sections" } else { "default" };
    let key = runtime_cache_fingerprint(&[
        b"syntra_rt_obj_v1",
        name.as_bytes(),
        target_key.as_bytes(),
        section_flags.as_bytes(),
        source.as_bytes(),
    ]);
    let cached_obj = cache_dir.join(format!("{name}_{key}.o"));
    if cached_obj
        .metadata()
        .is_ok_and(|meta| meta.is_file() && meta.len() > 0)
    {
        return Ok(Some(cached_obj));
    }

    let pid = std::process::id();
    let tmp_c = cache_dir.join(format!("{name}_{key}_{pid}_{seq}.tmp.c"));
    let tmp_o = cache_dir.join(format!("{name}_{key}_{pid}_{seq}.tmp.o"));
    fs::write(&tmp_c, source)?;

    let mut cc = Command::new("cc");
    cc.arg("-c")
        .arg(&tmp_c)
        .arg("-DSYNTRA_ENABLE_TLS")
        .arg("-O3")
        .arg("-o")
        .arg(&tmp_o);
    if let Some(t) = cross_target {
        cc.arg(format!("--target={t}"));
    }
    if linux_target {
        cc.arg("-ffunction-sections").arg("-fdata-sections");
    }

    let output = cc
        .output()
        .map_err(|e| BackendError::Linker(format!("Failed to execute 'cc': {e}")))?;
    let _ = fs::remove_file(&tmp_c);

    if !output.status.success() {
        let _ = fs::remove_file(&tmp_o);
        let err_msg = String::from_utf8_lossy(&output.stderr);
        return Err(BackendError::Linker(format!(
            "Failed to compile native runtime '{name}':\n{err_msg}"
        )));
    }

    if fs::rename(&tmp_o, &cached_obj).is_err() {
        // Another concurrent build may have populated the cache first.
        let _ = fs::remove_file(&tmp_o);
        if !cached_obj
            .metadata()
            .is_ok_and(|meta| meta.is_file() && meta.len() > 0)
        {
            return Ok(None);
        }
    }

    Ok(Some(cached_obj))
}

pub(crate) fn ensure_cached_runtime_thinlto_object(
    name: &str,
    source: &str,
    linux_target: bool,
    native_cpu: bool,
    seq: u64,
) -> Option<std::path::PathBuf> {
    let cache_dir = resolve_runtime_cache_dir()?;
    let section_flags = if linux_target { "sections" } else { "default" };
    let cpu_mode = if native_cpu { "native" } else { "portable" };
    let key = runtime_cache_fingerprint(&[
        b"syntra_rt_thinlto_v2",
        name.as_bytes(),
        section_flags.as_bytes(),
        cpu_mode.as_bytes(),
        source.as_bytes(),
    ]);
    let cached_obj = cache_dir.join(format!("{name}_{key}_thinlto.o"));
    if cached_obj
        .metadata()
        .is_ok_and(|meta| meta.is_file() && meta.len() > 0)
    {
        return Some(cached_obj);
    }

    let pid = std::process::id();
    let tmp_c = cache_dir.join(format!("{name}_{key}_{pid}_{seq}.tmp.c"));
    let tmp_o = cache_dir.join(format!("{name}_{key}_{pid}_{seq}.tmp.lto.o"));
    if fs::write(&tmp_c, source).is_err() {
        return None;
    }

    let mut cmd = Command::new("clang");
    cmd.arg("-c")
        .arg("-O3")
        .arg("-flto=thin")
        .arg("-fPIC")
        .arg("-DSYNTRA_ENABLE_TLS")
        .arg(&tmp_c)
        .arg("-o")
        .arg(&tmp_o);
    if native_cpu {
        cmd.arg(crate::llvm_ir::native_clang_cpu_flag());
    }
    if linux_target {
        cmd.arg("-ffunction-sections").arg("-fdata-sections");
    }

    let ok = cmd.output().is_ok_and(|out| out.status.success());
    let _ = fs::remove_file(&tmp_c);
    if !ok {
        let _ = fs::remove_file(&tmp_o);
        return None;
    }

    if fs::rename(&tmp_o, &cached_obj).is_err() {
        let _ = fs::remove_file(&tmp_o);
        if !cached_obj
            .metadata()
            .is_ok_and(|meta| meta.is_file() && meta.len() > 0)
        {
            return None;
        }
    }

    Some(cached_obj)
}

/// Links an object file into a standalone executable using the system C compiler (`cc` or `clang`).
pub fn link_executable(obj_path: &Path, output_binary: &Path) -> Result<(), BackendError> {
    link_executable_target(obj_path, output_binary, None)
}

pub fn link_executable_target(
    obj_path: &Path,
    output_binary: &Path,
    target: Option<&str>,
) -> Result<(), BackendError> {
    const RT_SOURCE: &str = include_str!("../../runtime/native/syntra_rt.c");
    const TLS_SOURCE: &str = include_str!("../../runtime/native/syntra_tls.c");
    static LINK_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = LINK_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);

    let cross_target = target.and_then(|t| {
        let host = target_lexicon::Triple::host();
        let matches_host = t.parse::<target_lexicon::Triple>().is_ok_and(|parsed| {
            let same_os = parsed.operating_system == host.operating_system
                || matches!(
                    (parsed.operating_system, host.operating_system),
                    (
                        target_lexicon::OperatingSystem::Darwin(_),
                        target_lexicon::OperatingSystem::Darwin(_)
                    )
                );
            parsed.architecture == host.architecture
                && same_os
                && parsed.environment == host.environment
        });
        if matches_host {
            None
        } else {
            Some(t)
        }
    });

    let linux_target = target.is_some_and(|triple| triple.contains("linux"))
        || (target.is_none() && cfg!(target_os = "linux"));

    let cached_rt =
        ensure_cached_runtime_object("syntra_rt", RT_SOURCE, cross_target, linux_target, seq)?;
    let cached_tls =
        ensure_cached_runtime_object("syntra_tls", TLS_SOURCE, cross_target, linux_target, seq)?;

    let mut temp_sources = Vec::new();
    let mut cmd = Command::new("cc");
    cmd.arg(obj_path);

    if let (Some(rt_o), Some(tls_o)) = (cached_rt, cached_tls) {
        cmd.arg(&rt_o).arg(&tls_o);
    } else {
        let pid = std::process::id();
        let rt_c_path = obj_path.with_file_name(format!("syntra_rt_{pid}_{seq}.c"));
        let tls_c_path = obj_path.with_file_name(format!("syntra_tls_{pid}_{seq}.c"));
        fs::write(&rt_c_path, RT_SOURCE)?;
        fs::write(&tls_c_path, TLS_SOURCE)?;
        cmd.arg(&rt_c_path)
            .arg(&tls_c_path)
            .arg("-DSYNTRA_ENABLE_TLS")
            .arg("-O3");
        temp_sources.push(rt_c_path);
        temp_sources.push(tls_c_path);
    }

    cmd.arg("-o").arg(output_binary);

    if let Some(t) = cross_target {
        cmd.arg(format!("--target={t}"));
    }

    let windows_target = target.is_some_and(|triple| triple.contains("windows"))
        || (target.is_none() && cfg!(target_os = "windows"));
    if windows_target {
        if target.is_some_and(|triple| triple.contains("msvc")) {
            cmd.arg("bcrypt.lib").arg("ws2_32.lib");
        } else {
            cmd.arg("-lbcrypt").arg("-lws2_32");
        }
    }

    let macos_target = target
        .is_some_and(|triple| triple.contains("apple-darwin") || triple.contains("macos"))
        || (target.is_none() && cfg!(target_os = "macos"));

    if linux_target {
        cmd.arg("-lm").arg("-ldl").arg("-lpthread");
        cmd.arg("-Wl,--gc-sections");
    } else if macos_target {
        cmd.arg("-dead_strip");
    }

    let output = cmd
        .output()
        .map_err(|e| BackendError::Linker(format!("Failed to execute 'cc': {e}")))?;

    for tmp in temp_sources {
        let _ = fs::remove_file(tmp);
    }

    if !output.status.success() {
        let err_msg = String::from_utf8_lossy(&output.stderr);
        return Err(BackendError::Linker(format!("Linker failed:\n{err_msg}")));
    }

    Ok(())
}
