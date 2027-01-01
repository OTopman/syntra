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
        Type::Class(name) | Type::Enum(name) | Type::GenericInstance(name, _) => {
            Some(name.as_str())
        }
        _ => match alloc_ty {
            Type::Class(name) | Type::Enum(name) | Type::GenericInstance(name, _) => {
                Some(name.as_str())
            }
            _ => None,
        },
    }
}

fn find_promotable_stack_slots(
    func: &SirFunction,
    _sir_module: &SirModule,
    ptr_type: types::Type,
) -> HashMap<ValueId, types::Type> {
    // 1. Collect all stack allocations as candidates.
    // Even class-typed local variable slots (`Point p = new Point(...)`) only hold a single
    // 8-byte pointer and are ONLY accessed via `Load`/`Store` — step 2 disqualifies any
    // stack-promoted inline object used in `GetField`/`SetField` or address-escaped.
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
                candidates.insert(inst.result, to_cl_type(ty, ptr_type));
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
                | Op::IntToFloat(_)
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
        | Type::Null
        | Type::Nullable(_)
        | Type::Class(_)
        | Type::Enum(_)
        | Type::Interface(_)
        | Type::Array(_)
        | Type::GenericInstance(_, _)
        | Type::GenericParam(_)
        | Type::Function { .. } => ptr_type,
        Type::Void | Type::Never | Type::Unknown | Type::Any => types::I64,
    }
}

fn ffi_c_type_to_cl(ct: FfiCType, ptr_type: types::Type) -> Option<types::Type> {
    match ct {
        FfiCType::Void => None,
        FfiCType::I32 | FfiCType::U32 => Some(types::I32),
        FfiCType::I64 => Some(types::I64),
        FfiCType::F32 => Some(types::F32),
        FfiCType::F64 => Some(types::F64),
        FfiCType::Bool => Some(types::I8),
        FfiCType::Ptr | FfiCType::CString => Some(ptr_type),
    }
}

fn compute_rpo_blocks(func: &SirFunction) -> Vec<&BasicBlock> {
    let block_map: HashMap<BlockId, &BasicBlock> = func.blocks.iter().map(|b| (b.id, b)).collect();
    let mut visited: HashSet<BlockId> = HashSet::with_capacity(func.blocks.len());
    let mut postorder: Vec<BlockId> = Vec::with_capacity(func.blocks.len());

    fn dfs(
        bid: BlockId,
        block_map: &HashMap<BlockId, &BasicBlock>,
        visited: &mut HashSet<BlockId>,
        postorder: &mut Vec<BlockId>,
    ) {
        if !visited.insert(bid) {
            return;
        }
        if let Some(blk) = block_map.get(&bid) {
            for inst in &blk.instructions {
                if let Op::Guard { deopt_target, .. } = &inst.op {
                    dfs(*deopt_target, block_map, visited, postorder);
                }
            }
            match &blk.terminator {
                Terminator::Branch(t, _, _) => dfs(*t, block_map, visited, postorder),
                Terminator::CondBranch {
                    then_block,
                    else_block,
                    ..
                } => {
                    dfs(*else_block, block_map, visited, postorder);
                    dfs(*then_block, block_map, visited, postorder);
                }
                Terminator::Return(_, _) => {}
            }
            postorder.push(bid);
        }
    }

    dfs(func.entry_block, &block_map, &mut visited, &mut postorder);
    postorder.reverse();

    let mut ordered: Vec<&BasicBlock> = Vec::with_capacity(func.blocks.len());
    for bid in postorder {
        if let Some(&blk) = block_map.get(&bid) {
            ordered.push(blk);
        }
    }
    for blk in &func.blocks {
        if !visited.contains(&blk.id) {
            ordered.push(blk);
        }
    }
    ordered
}

fn get_cl_val(value_map: &HashMap<ValueId, ClValue>, id: ValueId) -> Result<ClValue, BackendError> {
    value_map.get(&id).copied().ok_or_else(|| {
        BackendError::Module(format!(
            "Cranelift codegen error: reference to undefined SIR value v{}",
            id.0
        ))
    })
}

fn coerce_cl_val(builder: &mut FunctionBuilder, val: ClValue, expected_ty: types::Type) -> ClValue {
    let val_ty = builder.func.dfg.value_type(val);
    if val_ty == expected_ty {
        return val;
    }
    match (val_ty, expected_ty) {
        (types::I8, types::I64) => builder.ins().uextend(types::I64, val),
        (types::I64, types::I8) => builder.ins().ireduce(types::I8, val),
        (types::I64, types::I32) => builder.ins().ireduce(types::I32, val),
        (types::I8, types::I32) => builder.ins().uextend(types::I32, val),
        (types::I32, types::I64) => builder.ins().sextend(types::I64, val),
        (types::F64, types::I64) => builder.ins().bitcast(types::I64, MemFlags::new(), val),
        // Boxed floats travel in i64 across generics/`any`/closures; numeric int->float uses Op::IntToFloat.
        (types::I64, types::F64) => builder.ins().bitcast(types::F64, MemFlags::new(), val),
        (types::F64, types::I8) => {
            let bits = builder.ins().bitcast(types::I64, MemFlags::new(), val);
            builder.ins().ireduce(types::I8, bits)
        }
        (types::I8, types::F64) => {
            let ext = builder.ins().uextend(types::I64, val);
            builder.ins().fcvt_from_sint(types::F64, ext)
        }
        (types::F64, types::F32) => builder.ins().fdemote(types::F32, val),
        (types::F32, types::F64) => builder.ins().fpromote(types::F64, val),
        _ => val,
    }
}

fn coerce_cl_cond(builder: &mut FunctionBuilder, val: ClValue) -> ClValue {
    if builder.func.dfg.value_type(val) == types::F64 {
        let zero = builder.ins().f64const(0.0);
        builder.ins().fcmp(FloatCC::NotEqual, val, zero)
    } else {
        val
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

pub(crate) fn cabi_to_cl_type(
    cabi: crate::llvm_ir::CAbiTy,
    ptr_type: types::Type,
) -> Option<types::Type> {
    use crate::llvm_ir::CAbiTy;
    match cabi {
        CAbiTy::Void => None,
        CAbiTy::I8 => Some(types::I8),
        CAbiTy::I32 => Some(types::I32),
        CAbiTy::I64 => Some(types::I64),
        CAbiTy::F32 => Some(types::F32),
        CAbiTy::F64 => Some(types::F64),
        CAbiTy::Ptr => Some(ptr_type),
    }
}

fn op_may_set_runtime_error_cl(op: &Op, non_null_vals: &HashSet<ValueId>) -> bool {
    match op {
        Op::ConstInt(_)
        | Op::ConstFloat(_)
        | Op::ConstBool(_)
        | Op::ConstString(_)
        | Op::ConstNull
        | Op::IntToFloat(_)
        | Op::FuncAddr { .. }
        | Op::Load { .. }
        | Op::Store { .. }
        | Op::ArrayLength { .. }
        | Op::Guard { .. } => false,
        Op::Alloc { domain, .. } => *domain != MemoryDomain::Stack,
        Op::Binary { op, .. } => matches!(op, BinaryOp::Div | BinaryOp::Mod),
        Op::GetField { object, .. } | Op::SetField { object, .. } => {
            !non_null_vals.contains(object)
        }
        Op::Call { func_name, args }
            if (func_name == "syntra_clear_error" || func_name == "syntra_has_error")
                && args.is_empty() =>
        {
            false
        }
        Op::NewObject { .. }
        | Op::AllocArray { .. }
        | Op::GetIndex { .. }
        | Op::SetIndex { .. }
        | Op::Call { .. } => true,
    }
}

#[cfg(test)]
pub(crate) fn declare_runtime_imports(
    cl_module: &mut ObjectModule,
    ptr_type: types::Type,
) -> Result<HashMap<String, FuncId>, BackendError> {
    declare_runtime_imports_internal(cl_module, ptr_type, true)
}

fn declare_runtime_imports_internal(
    cl_module: &mut ObjectModule,
    ptr_type: types::Type,
    include_testing_hooks: bool,
) -> Result<HashMap<String, FuncId>, BackendError> {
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

    // syntra_any_to_str(i64) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_any_to_str", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_any_to_str".to_string(), fid);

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

    // syntra_system_getenv_or_null(ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_system_getenv_or_null", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_system_getenv_or_null".to_string(), fid);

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

    // syntra_set_typed_error(ptr, ptr, ptr) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_set_typed_error", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_set_typed_error".to_string(), fid);

    // syntra_get_error_obj() -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_get_error_obj", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_get_error_obj".to_string(), fid);

    // syntra_class_register_parent(ptr, ptr) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_class_register_parent", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_class_register_parent".to_string(), fid);

    // syntra_obj_is_instance(ptr, ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_obj_is_instance", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_obj_is_instance".to_string(), fid);

    // syntra_error_new(ptr, ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_error_new", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_error_new".to_string(), fid);

    // syntra_error_with_code(ptr, ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_error_with_code", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_error_with_code".to_string(), fid);

    // syntra_error_with_cause(ptr, ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_error_with_cause", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_error_with_cause".to_string(), fid);

    // syntra_error_has_cause(ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_error_has_cause", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_error_has_cause".to_string(), fid);

    // syntra_error_to_string(ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_error_to_string", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_error_to_string".to_string(), fid);

    // syntra_error_wrap(ptr, ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_error_wrap", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_error_wrap".to_string(), fid);

    // syntra_stack_frame_to_string(ptr) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_stack_frame_to_string", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_stack_frame_to_string".to_string(), fid);

    // syntra_throw_error(ptr, ptr, ptr, i64, i64) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.params.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_throw_error", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_throw_error".to_string(), fid);

    // syntra_rethrow_error(ptr) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_rethrow_error", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_rethrow_error".to_string(), fid);

    // syntra_trace_push(ptr, ptr, i64, i64) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.params.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_trace_push", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_trace_push".to_string(), fid);

    // syntra_print_unhandled_error(ptr) -> void
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_print_unhandled_error", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_print_unhandled_error".to_string(), fid);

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

    // syntra_crypto_secure_random_hex(i64) -> ptr
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_crypto_secure_random_hex", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_crypto_secure_random_hex".to_string(), fid);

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

    // syntra_json_parse*(ptr) -> ptr
    for name in [
        "syntra_json_parse",
        "syntra_json_parse_array_root",
        "syntra_json_parse_value_root",
    ] {
        let mut sig = cl_module.make_signature();
        sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
        sig.params.push(AbiParam::new(ptr_type));
        sig.returns.push(AbiParam::new(ptr_type));
        let fid = cl_module
            .declare_function(name, Linkage::Import, &sig)
            .map_err(|e| BackendError::Module(e.to_string()))?;
        func_ids.insert(name.to_string(), fid);
    }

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
    for name in [
        "syntra_tcp_read_ws_frame",
        "syntra_tcp_read_ws_client_frame",
        "syntra_tcp_read_ws_binary_frame",
        "syntra_tcp_read_ws_client_binary_frame",
    ] {
        let mut sig = cl_module.make_signature();
        sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
        sig.params.push(AbiParam::new(ptr_type));
        sig.returns.push(AbiParam::new(ptr_type));
        let fid = cl_module
            .declare_function(name, Linkage::Import, &sig)
            .map_err(|e| BackendError::Module(e.to_string()))?;
        func_ids.insert(name.to_string(), fid);
    }

    // syntra_tcp_write_ws_*(ptr, ptr) -> i64
    for name in [
        "syntra_tcp_write_ws_frame",
        "syntra_tcp_write_ws_client_frame",
        "syntra_tcp_write_ws_binary_frame",
        "syntra_tcp_write_ws_client_binary_frame",
        "syntra_tcp_write_ws_ping",
        "syntra_tcp_write_ws_pong",
    ] {
        let mut sig = cl_module.make_signature();
        sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
        sig.params.push(AbiParam::new(ptr_type));
        sig.params.push(AbiParam::new(ptr_type));
        sig.returns.push(AbiParam::new(types::I64));
        let fid = cl_module
            .declare_function(name, Linkage::Import, &sig)
            .map_err(|e| BackendError::Module(e.to_string()))?;
        func_ids.insert(name.to_string(), fid);
    }

    // syntra_tcp_write_ws_close(ptr, i64, ptr) -> i64
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_tcp_write_ws_close", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_tcp_write_ws_close".to_string(), fid);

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

    // Non-blocking sockets & IoPoller (kqueue / epoll / IOCP)
    for name in [
        "syntra_tcp_listener_set_nonblocking",
        "syntra_tcp_set_nonblocking",
    ] {
        let mut sig = cl_module.make_signature();
        sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
        sig.params.push(AbiParam::new(ptr_type));
        sig.params.push(AbiParam::new(types::I64));
        let fid = cl_module
            .declare_function(name, Linkage::Import, &sig)
            .map_err(|e| BackendError::Module(e.to_string()))?;
        func_ids.insert(name.to_string(), fid);
    }

    for name in ["syntra_tcp_try_accept", "syntra_iopoller_backend"] {
        let mut sig = cl_module.make_signature();
        sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
        sig.params.push(AbiParam::new(ptr_type));
        sig.returns.push(AbiParam::new(ptr_type));
        let fid = cl_module
            .declare_function(name, Linkage::Import, &sig)
            .map_err(|e| BackendError::Module(e.to_string()))?;
        func_ids.insert(name.to_string(), fid);
    }

    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_tcp_try_read_bytes", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_tcp_try_read_bytes".to_string(), fid);

    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_tcp_try_write_bytes", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_tcp_try_write_bytes".to_string(), fid);

    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_tcp_try_write", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_tcp_try_write".to_string(), fid);

    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));
    let fid = cl_module
        .declare_function("syntra_tcp_start_accept_tls", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_tcp_start_accept_tls".to_string(), fid);

    for name in [
        "syntra_tcp_step_tls_handshake",
        "syntra_tcp_tls_pending_interest",
    ] {
        let mut sig = cl_module.make_signature();
        sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
        sig.params.push(AbiParam::new(ptr_type));
        sig.returns.push(AbiParam::new(types::I64));
        let fid = cl_module
            .declare_function(name, Linkage::Import, &sig)
            .map_err(|e| BackendError::Module(e.to_string()))?;
        func_ids.insert(name.to_string(), fid);
    }

    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_iopoller_new", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_iopoller_new".to_string(), fid);

    for name in [
        "syntra_iopoller_register_listener",
        "syntra_iopoller_register_stream",
        "syntra_iopoller_modify_stream",
    ] {
        let mut sig = cl_module.make_signature();
        sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
        sig.params.push(AbiParam::new(ptr_type));
        sig.params.push(AbiParam::new(ptr_type));
        sig.params.push(AbiParam::new(types::I64));
        sig.params.push(AbiParam::new(types::I64));
        let fid = cl_module
            .declare_function(name, Linkage::Import, &sig)
            .map_err(|e| BackendError::Module(e.to_string()))?;
        func_ids.insert(name.to_string(), fid);
    }

    for name in [
        "syntra_iopoller_deregister_listener",
        "syntra_iopoller_deregister_stream",
    ] {
        let mut sig = cl_module.make_signature();
        sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
        sig.params.push(AbiParam::new(ptr_type));
        sig.params.push(AbiParam::new(ptr_type));
        let fid = cl_module
            .declare_function(name, Linkage::Import, &sig)
            .map_err(|e| BackendError::Module(e.to_string()))?;
        func_ids.insert(name.to_string(), fid);
    }

    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(types::I64));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_iopoller_poll", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_iopoller_poll".to_string(), fid);

    for name in ["syntra_iopoller_wake", "syntra_iopoller_close"] {
        let mut sig = cl_module.make_signature();
        sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
        sig.params.push(AbiParam::new(ptr_type));
        let fid = cl_module
            .declare_function(name, Linkage::Import, &sig)
            .map_err(|e| BackendError::Module(e.to_string()))?;
        func_ids.insert(name.to_string(), fid);
    }

    // Safe Bounded C FFI runtime helpers
    let mut sig = cl_module.make_signature();
    sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(ptr_type));
    let fid = cl_module
        .declare_function("syntra_ffi_cstr_to_string", Linkage::Import, &sig)
        .map_err(|e| BackendError::Module(e.to_string()))?;
    func_ids.insert("syntra_ffi_cstr_to_string".to_string(), fid);

    for (ffi_name, ret_ty) in [
        ("syntra_ffi_call_i64", Some(types::I64)),
        ("syntra_ffi_call_i32", Some(types::I64)),
        ("syntra_ffi_call_u32", Some(types::I64)),
        ("syntra_ffi_call_bool", Some(types::I64)),
        ("syntra_ffi_call_f64", Some(types::F64)),
        ("syntra_ffi_call_f32", Some(types::F64)),
        ("syntra_ffi_call_str", Some(ptr_type)),
        ("syntra_ffi_call_void", None),
    ] {
        let mut sig = cl_module.make_signature();
        sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
        sig.params.push(AbiParam::new(ptr_type)); // lib
        sig.params.push(AbiParam::new(ptr_type)); // sym
        for _ in 0..10 {
            sig.params.push(AbiParam::new(types::I64)); // argc, f64_mask, a0..a7
        }
        if let Some(rt) = ret_ty {
            sig.returns.push(AbiParam::new(rt));
        }
        let fid = cl_module
            .declare_function(ffi_name, Linkage::Import, &sig)
            .map_err(|e| BackendError::Module(e.to_string()))?;
        func_ids.insert(ffi_name.to_string(), fid);
    }

    // Native SQLite3 database runtime functions
    let sq_decls: &[(&str, &[types::Type], Option<types::Type>)] = &[
        ("syntra_sqlite_open", &[ptr_type], Some(types::I64)),
        ("syntra_sqlite_close", &[types::I64], None),
        ("syntra_sqlite_exec", &[types::I64, ptr_type], None),
        ("syntra_sqlite_changes", &[types::I64], Some(types::I64)),
        (
            "syntra_sqlite_last_insert_rowid",
            &[types::I64],
            Some(types::I64),
        ),
        (
            "syntra_sqlite_prepare",
            &[types::I64, ptr_type],
            Some(types::I64),
        ),
        (
            "syntra_sqlite_bind_int",
            &[types::I64, types::I64, types::I64],
            None,
        ),
        (
            "syntra_sqlite_bind_float",
            &[types::I64, types::I64, types::F64],
            None,
        ),
        (
            "syntra_sqlite_bind_text",
            &[types::I64, types::I64, ptr_type],
            None,
        ),
        ("syntra_sqlite_bind_null", &[types::I64, types::I64], None),
        ("syntra_sqlite_step", &[types::I64], Some(types::I64)),
        (
            "syntra_sqlite_column_count",
            &[types::I64],
            Some(types::I64),
        ),
        (
            "syntra_sqlite_column_name",
            &[types::I64, types::I64],
            Some(ptr_type),
        ),
        (
            "syntra_sqlite_column_type",
            &[types::I64, types::I64],
            Some(types::I64),
        ),
        (
            "syntra_sqlite_column_int",
            &[types::I64, types::I64],
            Some(types::I64),
        ),
        (
            "syntra_sqlite_column_float",
            &[types::I64, types::I64],
            Some(types::F64),
        ),
        (
            "syntra_sqlite_column_text",
            &[types::I64, types::I64],
            Some(ptr_type),
        ),
        (
            "syntra_sqlite_column_blob",
            &[types::I64, types::I64],
            Some(ptr_type),
        ),
        (
            "syntra_sqlite_bind_blob",
            &[types::I64, types::I64, ptr_type],
            None,
        ),
        ("syntra_sqlite_reset", &[types::I64], None),
        ("syntra_sqlite_finalize", &[types::I64], None),
        // Phase 3E native constant-time crypto intrinsics
        (
            "syntra_crypto_ct_eq",
            &[ptr_type, ptr_type],
            Some(types::I64),
        ),
        (
            "syntra_crypto_ct_eq_str",
            &[ptr_type, ptr_type],
            Some(types::I64),
        ),
        (
            "syntra_crypto_ct_select",
            &[types::I64, types::I64, types::I64],
            Some(types::I64),
        ),
        ("syntra_crypto_zeroize", &[ptr_type], None),
        ("syntra_crypto_sha256_bytes", &[ptr_type], Some(ptr_type)),
        ("syntra_crypto_sha512_bytes", &[ptr_type], Some(ptr_type)),
        ("syntra_crypto_sha512_str", &[ptr_type], Some(ptr_type)),
        (
            "syntra_crypto_hmac_sha256",
            &[ptr_type, ptr_type],
            Some(ptr_type),
        ),
        (
            "syntra_crypto_pbkdf2_sha256",
            &[ptr_type, ptr_type, types::I64, types::I64],
            Some(ptr_type),
        ),
        (
            "syntra_crypto_hkdf_extract",
            &[ptr_type, ptr_type],
            Some(ptr_type),
        ),
        (
            "syntra_crypto_hkdf_expand",
            &[ptr_type, ptr_type, types::I64],
            Some(ptr_type),
        ),
        (
            "syntra_crypto_chacha20poly1305_seal",
            &[ptr_type, ptr_type, ptr_type, ptr_type],
            Some(ptr_type),
        ),
        (
            "syntra_crypto_chacha20poly1305_open",
            &[ptr_type, ptr_type, ptr_type, ptr_type],
            Some(ptr_type),
        ),
        (
            "syntra_crypto_aes256gcm_seal",
            &[ptr_type, ptr_type, ptr_type, ptr_type],
            Some(ptr_type),
        ),
        (
            "syntra_crypto_aes256gcm_open",
            &[ptr_type, ptr_type, ptr_type, ptr_type],
            Some(ptr_type),
        ),
        (
            "syntra_crypto_ed25519_public_key",
            &[ptr_type],
            Some(ptr_type),
        ),
        (
            "syntra_crypto_ed25519_sign",
            &[ptr_type, ptr_type],
            Some(ptr_type),
        ),
        (
            "syntra_crypto_ed25519_verify",
            &[ptr_type, ptr_type, ptr_type],
            Some(types::I64),
        ),
        (
            "syntra_crypto_hmac_sha512",
            &[ptr_type, ptr_type],
            Some(ptr_type),
        ),
        (
            "syntra_crypto_rsa_sha256_verify",
            &[ptr_type, ptr_type, ptr_type, ptr_type],
            Some(types::I64),
        ),
        (
            "syntra_crypto_ecdsa_p256_public_key",
            &[ptr_type],
            Some(ptr_type),
        ),
        (
            "syntra_crypto_ecdsa_p256_sign",
            &[ptr_type, ptr_type],
            Some(ptr_type),
        ),
        (
            "syntra_crypto_ecdsa_p256_verify",
            &[ptr_type, ptr_type, ptr_type, ptr_type],
            Some(types::I64),
        ),
        // Phase 3A sync, sockets, binary File/Dir, and Signal intrinsics
        ("syntra_mutex_new", &[], Some(ptr_type)),
        ("syntra_mutex_lock", &[ptr_type], None),
        ("syntra_mutex_unlock", &[ptr_type], None),
        ("syntra_mutex_try_lock", &[ptr_type], Some(types::I64)),
        ("syntra_atomic_new", &[types::I64], Some(ptr_type)),
        ("syntra_atomic_load", &[ptr_type], Some(types::I64)),
        ("syntra_atomic_store", &[ptr_type, types::I64], None),
        (
            "syntra_atomic_fetch_add",
            &[ptr_type, types::I64],
            Some(types::I64),
        ),
        (
            "syntra_atomic_fetch_sub",
            &[ptr_type, types::I64],
            Some(types::I64),
        ),
        (
            "syntra_atomic_compare_exchange",
            &[ptr_type, types::I64, types::I64],
            Some(types::I64),
        ),
        ("syntra_threadpool_workers", &[ptr_type], Some(types::I64)),
        (
            "syntra_threadpool_try_submit_closure",
            &[ptr_type, ptr_type, types::I64, types::I64],
            Some(types::I64),
        ),
        ("syntra_tcp_bind", &[ptr_type, types::I64], Some(ptr_type)),
        (
            "syntra_tcp_bind_tls",
            &[ptr_type, types::I64, ptr_type, ptr_type],
            Some(ptr_type),
        ),
        ("syntra_tcp_accept_raw", &[ptr_type], Some(ptr_type)),
        ("syntra_tcp_set_read_timeout", &[ptr_type, types::I64], None),
        (
            "syntra_tcp_set_write_timeout",
            &[ptr_type, types::I64],
            None,
        ),
        ("syntra_tcp_peer_addr", &[ptr_type], Some(ptr_type)),
        ("syntra_tcp_local_addr", &[ptr_type], Some(ptr_type)),
        (
            "syntra_tcp_last_read_timed_out",
            &[ptr_type],
            Some(types::I64),
        ),
        ("syntra_file_read_bytes", &[ptr_type], Some(ptr_type)),
        (
            "syntra_file_write_bytes",
            &[ptr_type, ptr_type],
            Some(types::I64),
        ),
        ("syntra_file_is_file", &[ptr_type], Some(types::I64)),
        ("syntra_file_is_dir", &[ptr_type], Some(types::I64)),
        ("syntra_file_modified_ms", &[ptr_type], Some(types::I64)),
        ("syntra_dir_exists", &[ptr_type], Some(types::I64)),
        ("syntra_dir_create", &[ptr_type], Some(types::I64)),
        ("syntra_dir_list", &[ptr_type], Some(ptr_type)),
        ("syntra_dir_remove", &[ptr_type], Some(types::I64)),
        ("syntra_signal_trap_shutdown", &[], None),
        ("syntra_signal_should_shutdown", &[], Some(types::I64)),
        ("syntra_signal_reset", &[], None),
        (
            "syntra_tcp_read_bytes",
            &[ptr_type, types::I64],
            Some(ptr_type),
        ),
        (
            "syntra_tcp_write_bytes",
            &[ptr_type, ptr_type],
            Some(types::I64),
        ),
        // Phase 2C/2E runtime helpers (static slots, stdin, char arrays, runtime type tags, vararg invoke)
        ("syntra_static_get", &[types::I64], Some(types::I64)),
        ("syntra_static_set", &[types::I64, types::I64], None),
        ("syntra_readln", &[], Some(ptr_type)),
        ("syntra_str_to_chars", &[ptr_type], Some(ptr_type)),
        ("syntra_obj_get_type", &[ptr_type], Some(ptr_type)),
        ("syntra_obj_to_str", &[ptr_type], Some(ptr_type)),
        (
            "syntra_any_str_eq",
            &[ptr_type, types::I64],
            Some(types::I64),
        ),
        (
            "syntra_invoke_fn_var",
            &[ptr_type, ptr_type],
            Some(types::I64),
        ),
        // Remediation Phase 3 (R3D): complete 1:1 C ABI parity with llvm_ir::runtime_fn_signature
        ("syntra_gc_collect", &[], None),
        ("syntra_gc_pop_root", &[], None),
        ("syntra_gc_enter_safe_region", &[], None),
        ("syntra_gc_exit_safe_region", &[], None),
        ("syntra_gc_push_root", &[ptr_type], None),
        ("syntra_gc_set_threshold", &[types::I64], None),
        ("syntra_memory_allocated_bytes", &[], Some(types::I64)),
        ("syntra_gc_live_strings", &[], Some(types::I64)),
        ("syntra_gc_live_maps", &[], Some(types::I64)),
        ("syntra_gc_total_live_bytes", &[], Some(types::I64)),
        ("syntra_gc_total_collections", &[], Some(types::I64)),
        (
            "syntra_map_get_string",
            &[ptr_type, ptr_type],
            Some(ptr_type),
        ),
        (
            "syntra_map_set_typed",
            &[ptr_type, ptr_type, types::I64, types::I32],
            None,
        ),
        (
            "syntra_invoke_fn1",
            &[ptr_type, types::I64],
            Some(types::I64),
        ),
        (
            "syntra_invoke_fn2",
            &[ptr_type, types::I64, types::I64],
            Some(types::I64),
        ),
        (
            "syntra_invoke_fn3",
            &[ptr_type, types::I64, types::I64, types::I64],
            Some(types::I64),
        ),
        (
            "syntra_invoke_fn4",
            &[ptr_type, types::I64, types::I64, types::I64, types::I64],
            Some(types::I64),
        ),
        (
            "syntra_invoke_fn5",
            &[
                ptr_type,
                types::I64,
                types::I64,
                types::I64,
                types::I64,
                types::I64,
            ],
            Some(types::I64),
        ),
        (
            "syntra_invoke_fn6",
            &[
                ptr_type,
                types::I64,
                types::I64,
                types::I64,
                types::I64,
                types::I64,
                types::I64,
            ],
            Some(types::I64),
        ),
        ("syntra_try_free_pooled_map", &[ptr_type], Some(types::I32)),
    ];
    let testing_decls: &[(&str, &[types::Type], Option<types::Type>)] = &[
        ("syntra_tcp_test_wrap_fd", &[types::I32], Some(ptr_type)),
        ("syntra_test_force_array_realloc_fail", &[types::I32], None),
        ("syntra_ws_test_random_enable", &[types::I32], None),
    ];
    let all_decls = sq_decls
        .iter()
        .chain(testing_decls.iter().filter(|_| include_testing_hooks));
    for &(name, params, ret_ty) in all_decls {
        let mut sig = cl_module.make_signature();
        sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
        for &pt in params {
            sig.params.push(AbiParam::new(pt));
        }
        if let Some(rt) = ret_ty {
            sig.returns.push(AbiParam::new(rt));
        }
        let fid = cl_module
            .declare_function(name, Linkage::Import, &sig)
            .map_err(|e| BackendError::Module(e.to_string()))?;
        func_ids.insert(name.to_string(), fid);
    }

    Ok(func_ids)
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

    // 1. Declare C Runtime extern functions (omit SYNTRA_TESTING-only hooks so COFF linkers
    // do not fail with unresolved externals on unused test symbols).
    let mut func_ids = declare_runtime_imports_internal(&mut cl_module, ptr_type, false)?;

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
    for ext in &sir_module.extern_funcs {
        for s in ext.library.iter().chain(std::iter::once(&ext.symbol)) {
            if !string_data_ids.contains_key(s) {
                let mut desc = DataDescription::new();
                let mut bytes = s.as_bytes().to_vec();
                bytes.push(0);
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
    let null_deref_did = if let Some(&existing) = string_data_ids.get("Null object dereference") {
        existing
    } else {
        let mut desc = DataDescription::new();
        let mut bytes = b"Null object dereference".to_vec();
        bytes.push(0);
        desc.define(bytes.into_boxed_slice());
        let sym_name = format!("__ae_str_{str_counter}");
        let did = cl_module
            .declare_data(&sym_name, Linkage::Local, false, false)
            .map_err(|e| BackendError::Module(e.to_string()))?;
        cl_module
            .define_data(did, &desc)
            .map_err(|e| BackendError::Module(e.to_string()))?;
        string_data_ids.insert("Null object dereference".to_string(), did);
        did
    };

    // 3. Forward declare all user-defined functions using their exact SIR signatures.
    // `main` is emitted internally as `syn_fn_main` so recursive/internal calls to `main`
    // preserve full Syntra return/param types, with a thin C entry wrapper `main() -> i32`.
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
        }

        let cl_func_name = format!("syn_fn_{}", func.name);

        let fid = cl_module
            .declare_function(&cl_func_name, Linkage::Export, &sig)
            .map_err(|e| BackendError::Module(e.to_string()))?;
        func_ids.insert(func.name.clone(), fid);
    }

    // 3.25 Declare direct (statically/system-linked) `extern "C"` symbols with exact C ABI widths
    let extern_funcs_map: HashMap<String, &syntra_sir::ir::SirExternFunc> = sir_module
        .extern_funcs
        .iter()
        .map(|e| (e.name.clone(), e))
        .collect();
    let mut direct_extern_fids: HashMap<String, FuncId> = HashMap::new();
    for ext in &sir_module.extern_funcs {
        if ext.library.is_none() {
            let mut sig = cl_module.make_signature();
            sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
            for &pct in &ext.param_c_types {
                if let Some(cl_ty) = ffi_c_type_to_cl(pct, ptr_type) {
                    sig.params.push(AbiParam::new(cl_ty));
                }
            }
            if let Some(ret_cl) = ffi_c_type_to_cl(ext.return_c_type, ptr_type) {
                sig.returns.push(AbiParam::new(ret_cl));
            }
            let fid = cl_module
                .declare_function(&ext.symbol, Linkage::Import, &sig)
                .map_err(|e| BackendError::Module(e.to_string()))?;
            direct_extern_fids.insert(ext.name.clone(), fid);
        }
    }

    // 3.5 Forward-declare any external C functions or intrinsics called but not yet declared
    for func in &sir_module.functions {
        for block in &func.blocks {
            for inst in &block.instructions {
                if let Op::Call { func_name, args } = &inst.op {
                    if !func_ids.contains_key(func_name)
                        && !extern_funcs_map.contains_key(func_name)
                    {
                        let mut sig = cl_module.make_signature();
                        sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
                        let decl_name: String;
                        if let Ok(rt_sig) = crate::llvm_ir::runtime_fn_signature(func_name) {
                            decl_name = rt_sig.c_name;
                            for p in rt_sig.params {
                                if let Some(cl_ty) = cabi_to_cl_type(p, ptr_type) {
                                    sig.params.push(AbiParam::new(cl_ty));
                                }
                            }
                            if let Some(cl_ret) = cabi_to_cl_type(rt_sig.ret, ptr_type) {
                                sig.returns.push(AbiParam::new(cl_ret));
                            }
                        } else {
                            decl_name = func_name.clone();
                            for _ in args {
                                sig.params.push(AbiParam::new(ptr_type));
                            }
                            if inst.ty != Type::Void {
                                sig.returns
                                    .push(AbiParam::new(to_cl_type(&inst.ty, ptr_type)));
                            }
                        }
                        if let Ok(fid) =
                            cl_module.declare_function(&decl_name, Linkage::Import, &sig)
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
    let per_func_line_starts: HashMap<String, (String, usize, Vec<usize>)> = debug_info
        .map(|dbg| {
            dbg.function_sources
                .iter()
                .map(|(fn_name, (fname, src))| {
                    (
                        fn_name.clone(),
                        (fname.clone(), src.len(), compute_line_starts(src)),
                    )
                })
                .collect()
        })
        .unwrap_or_default();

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
        let mut non_null_vals: HashSet<ValueId> = HashSet::new();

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

        // Zero-overhead stale TLS error tracking for peephole-fused error triples.
        let err_dirty_var: Option<Variable> = if crate::llvm_ir::func_has_fused_error_ops(func) {
            Some(builder.declare_var(types::I8))
        } else {
            None
        };

        let func_dbg_file: Option<(&str, usize, &[usize])> = debug_info.and_then(|dbg| {
            if let Some((fname, slen, starts)) = per_func_line_starts.get(&func.name) {
                Some((fname.as_str(), *slen, starts.as_slice()))
            } else if dbg.function_sources.is_empty() {
                line_starts
                    .as_ref()
                    .map(|starts| (dbg.file_name.as_str(), dbg.source.len(), starts.as_slice()))
            } else {
                None
            }
        });

        // Emit blocks in Reverse Post-Order so every dominating definition precedes its uses.
        for block in compute_rpo_blocks(func) {
            let cl_block = block_map[&block.id];
            builder.switch_to_block(cl_block);
            if block.id == func.entry_block {
                if let Some(dirty_var) = err_dirty_var {
                    let one = builder.ins().iconst(types::I8, 1);
                    builder.def_var(dirty_var, one);
                }
            }
            let mut cur_block_err_clean = false;

            // Instructions
            let mut inst_idx = 0usize;
            while inst_idx < block.instructions.len() {
                let inst = &block.instructions[inst_idx];
                if let Some((_, slen, starts)) = func_dbg_file {
                    if inst.span.end > inst.span.start && inst.span.start < slen {
                        let line = offset_to_line_1based(starts, inst.span.start);
                        builder.set_srcloc(SourceLoc::new(line));
                    }
                }

                // Peephole fusion:
                //   syntra_clear_error() ; (GetField | SetField | GetIndex | SetIndex | syntra_array_push) ; syntra_has_error()
                // On the non-null / in-bounds / in-capacity fast path, zero steady-state C FFI calls are
                // emitted (stale TLS errors are cleared once lazily via `err_dirty_var`) and `has_error`
                // resolves directly to 0. On the slow path, exact runtime error semantics run.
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

                    let will_fuse = matches!(
                        &mid_inst.op,
                        Op::GetField { .. }
                            | Op::SetField { .. }
                            | Op::GetIndex { .. }
                            | Op::SetIndex { .. }
                    ) || matches!(
                        &mid_inst.op,
                        Op::Call { func_name, args }
                            if func_name == "syntra_array_push" && args.len() == 2
                    );
                    if will_fuse {
                        if let Some(dirty_var) = err_dirty_var {
                            if !cur_block_err_clean {
                                let is_dirty = builder.use_var(dirty_var);
                                let do_clr_bb = builder.create_block();
                                let skip_clr_bb = builder.create_block();
                                builder
                                    .ins()
                                    .brif(is_dirty, do_clr_bb, &[], skip_clr_bb, &[]);
                                builder.switch_to_block(do_clr_bb);
                                builder.seal_block(do_clr_bb);
                                let clear_ref = cl_module.declare_func_in_func(
                                    func_ids["syntra_clear_error"],
                                    builder.func,
                                );
                                builder.ins().call(clear_ref, &[]);
                                let zero8 = builder.ins().iconst(types::I8, 0);
                                builder.def_var(dirty_var, zero8);
                                builder.ins().jump(skip_clr_bb, &[]);
                                builder.switch_to_block(skip_clr_bb);
                                builder.seal_block(skip_clr_bb);
                                cur_block_err_clean = true;
                            }
                        }
                    }

                    match &mid_inst.op {
                        Op::GetField { object, offset, .. } => {
                            let obj_val = get_cl_val(&value_map, *object)?;
                            let cl_ty = to_cl_type(&mid_inst.ty, ptr_type);
                            if non_null_vals.contains(object) {
                                let loaded = builder.ins().load(
                                    cl_ty,
                                    MemFlags::trusted(),
                                    obj_val,
                                    *offset as i32,
                                );
                                let zero_i64 = builder.ins().iconst(types::I64, 0);
                                let no_err = builder.ins().iconst(err_ret_ty, 0);
                                value_map.insert(inst.result, zero_i64);
                                value_map.insert(mid_inst.result, loaded);
                                value_map.insert(err_inst.result, no_err);
                                inst_idx += 3;
                                continue;
                            }
                            let ok_bb = builder.create_block();
                            let null_bb = builder.create_block();
                            let merge_bb = builder.create_block();
                            builder.append_block_param(merge_bb, cl_ty);
                            builder.append_block_param(merge_bb, err_ret_ty);

                            let is_null = builder.ins().icmp_imm(IntCC::Equal, obj_val, 0);
                            builder.ins().brif(is_null, null_bb, &[], ok_bb, &[]);

                            builder.switch_to_block(ok_bb);
                            builder.seal_block(ok_bb);
                            let loaded = builder.ins().load(
                                cl_ty,
                                MemFlags::trusted(),
                                obj_val,
                                *offset as i32,
                            );
                            let no_err = builder.ins().iconst(err_ret_ty, 0);
                            builder.ins().jump(
                                merge_bb,
                                &[
                                    cranelift_codegen::ir::BlockArg::Value(loaded),
                                    cranelift_codegen::ir::BlockArg::Value(no_err),
                                ],
                            );

                            builder.switch_to_block(null_bb);
                            builder.seal_block(null_bb);
                            let msg_gv =
                                cl_module.declare_data_in_func(null_deref_did, builder.func);
                            let msg_ptr = builder.ins().symbol_value(ptr_type, msg_gv);
                            let set_err_ref = cl_module
                                .declare_func_in_func(func_ids["syntra_set_error"], builder.func);
                            builder.ins().call(set_err_ref, &[msg_ptr]);
                            if let Some(dirty_var) = err_dirty_var {
                                let one8 = builder.ins().iconst(types::I8, 1);
                                builder.def_var(dirty_var, one8);
                            }
                            let zero_val = if cl_ty == types::F64 {
                                builder.ins().f64const(0.0)
                            } else {
                                builder.ins().iconst(cl_ty, 0)
                            };
                            let slow_err = builder.ins().iconst(err_ret_ty, 1);
                            builder.ins().jump(
                                merge_bb,
                                &[
                                    cranelift_codegen::ir::BlockArg::Value(zero_val),
                                    cranelift_codegen::ir::BlockArg::Value(slow_err),
                                ],
                            );

                            builder.switch_to_block(merge_bb);
                            builder.seal_block(merge_bb);
                            cur_block_err_clean = false;
                            let zero_i64 = builder.ins().iconst(types::I64, 0);
                            value_map.insert(inst.result, zero_i64);
                            value_map.insert(mid_inst.result, builder.block_params(merge_bb)[0]);
                            value_map.insert(err_inst.result, builder.block_params(merge_bb)[1]);
                            inst_idx += 3;
                            continue;
                        }
                        Op::SetField {
                            object,
                            offset,
                            val,
                            ..
                        } => {
                            let obj_val = get_cl_val(&value_map, *object)?;
                            let raw_v = get_cl_val(&value_map, *val)?;
                            let store_v = if builder.func.dfg.value_type(raw_v) == types::I8 {
                                builder.ins().uextend(types::I64, raw_v)
                            } else {
                                raw_v
                            };
                            if non_null_vals.contains(object) {
                                builder.ins().store(
                                    MemFlags::trusted(),
                                    store_v,
                                    obj_val,
                                    *offset as i32,
                                );
                                let zero_i64 = builder.ins().iconst(types::I64, 0);
                                let no_err = builder.ins().iconst(err_ret_ty, 0);
                                value_map.insert(inst.result, zero_i64);
                                value_map.insert(mid_inst.result, zero_i64);
                                value_map.insert(err_inst.result, no_err);
                                inst_idx += 3;
                                continue;
                            }
                            let ok_bb = builder.create_block();
                            let null_bb = builder.create_block();
                            let merge_bb = builder.create_block();
                            builder.append_block_param(merge_bb, err_ret_ty);

                            let is_null = builder.ins().icmp_imm(IntCC::Equal, obj_val, 0);
                            builder.ins().brif(is_null, null_bb, &[], ok_bb, &[]);

                            builder.switch_to_block(ok_bb);
                            builder.seal_block(ok_bb);
                            builder.ins().store(
                                MemFlags::trusted(),
                                store_v,
                                obj_val,
                                *offset as i32,
                            );
                            let no_err = builder.ins().iconst(err_ret_ty, 0);
                            builder
                                .ins()
                                .jump(merge_bb, &[cranelift_codegen::ir::BlockArg::Value(no_err)]);

                            builder.switch_to_block(null_bb);
                            builder.seal_block(null_bb);
                            let msg_gv =
                                cl_module.declare_data_in_func(null_deref_did, builder.func);
                            let msg_ptr = builder.ins().symbol_value(ptr_type, msg_gv);
                            let set_err_ref = cl_module
                                .declare_func_in_func(func_ids["syntra_set_error"], builder.func);
                            builder.ins().call(set_err_ref, &[msg_ptr]);
                            if let Some(dirty_var) = err_dirty_var {
                                let one8 = builder.ins().iconst(types::I8, 1);
                                builder.def_var(dirty_var, one8);
                            }
                            let slow_err = builder.ins().iconst(err_ret_ty, 1);
                            builder.ins().jump(
                                merge_bb,
                                &[cranelift_codegen::ir::BlockArg::Value(slow_err)],
                            );

                            builder.switch_to_block(merge_bb);
                            builder.seal_block(merge_bb);
                            cur_block_err_clean = false;
                            let zero_i64 = builder.ins().iconst(types::I64, 0);
                            value_map.insert(inst.result, zero_i64);
                            value_map.insert(mid_inst.result, zero_i64);
                            value_map.insert(err_inst.result, builder.block_params(merge_bb)[0]);
                            inst_idx += 3;
                            continue;
                        }
                        Op::GetIndex { array, index } => {
                            let arr_val = get_cl_val(&value_map, *array)?;
                            let idx_val = get_cl_val(&value_map, *index)?;
                            let res_ty = if mid_inst.ty == Type::Float {
                                types::F64
                            } else if mid_inst.ty == Type::Bool {
                                types::I8
                            } else {
                                types::I64
                            };

                            let len_bb = builder.create_block();
                            let elems_bb = builder.create_block();
                            let load_bb = builder.create_block();
                            let slow_bb = builder.create_block();
                            let merge_bb = builder.create_block();
                            builder.append_block_param(merge_bb, res_ty);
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
                            builder.ins().brif(in_bounds, elems_bb, &[], slow_bb, &[]);

                            builder.switch_to_block(elems_bb);
                            builder.seal_block(elems_bb);
                            let elems =
                                builder
                                    .ins()
                                    .load(ptr_type, MemFlags::trusted(), arr_val, 16);
                            let elems_null = builder.ins().icmp_imm(IntCC::Equal, elems, 0);
                            builder.ins().brif(elems_null, slow_bb, &[], load_bb, &[]);

                            builder.switch_to_block(load_bb);
                            builder.seal_block(load_bb);
                            let byte_off = builder.ins().ishl_imm(idx_val, 3);
                            let elem_ptr = builder.ins().iadd(elems, byte_off);
                            let loaded = if mid_inst.ty == Type::Float {
                                builder
                                    .ins()
                                    .load(types::F64, MemFlags::trusted(), elem_ptr, 0)
                            } else {
                                let raw = builder.ins().load(
                                    types::I64,
                                    MemFlags::trusted(),
                                    elem_ptr,
                                    0,
                                );
                                if mid_inst.ty == Type::Bool {
                                    builder.ins().ireduce(types::I8, raw)
                                } else {
                                    raw
                                }
                            };
                            let no_err = builder.ins().iconst(err_ret_ty, 0);
                            builder.ins().jump(
                                merge_bb,
                                &[
                                    cranelift_codegen::ir::BlockArg::Value(loaded),
                                    cranelift_codegen::ir::BlockArg::Value(no_err),
                                ],
                            );

                            builder.switch_to_block(slow_bb);
                            builder.seal_block(slow_bb);
                            let slow_val = if mid_inst.ty == Type::Float {
                                let get_ref = cl_module.declare_func_in_func(
                                    func_ids["syntra_array_get_checked_float"],
                                    builder.func,
                                );
                                let c = builder.ins().call(get_ref, &[arr_val, idx_val]);
                                builder.inst_results(c)[0]
                            } else {
                                let get_ref = cl_module.declare_func_in_func(
                                    func_ids["syntra_array_get_checked"],
                                    builder.func,
                                );
                                let c = builder.ins().call(get_ref, &[arr_val, idx_val]);
                                let raw = builder.inst_results(c)[0];
                                if mid_inst.ty == Type::Bool {
                                    builder.ins().ireduce(types::I8, raw)
                                } else {
                                    raw
                                }
                            };
                            if let Some(dirty_var) = err_dirty_var {
                                let one8 = builder.ins().iconst(types::I8, 1);
                                builder.def_var(dirty_var, one8);
                            }
                            let slow_err = builder.ins().iconst(err_ret_ty, 1);
                            builder.ins().jump(
                                merge_bb,
                                &[
                                    cranelift_codegen::ir::BlockArg::Value(slow_val),
                                    cranelift_codegen::ir::BlockArg::Value(slow_err),
                                ],
                            );

                            builder.switch_to_block(merge_bb);
                            builder.seal_block(merge_bb);
                            cur_block_err_clean = false;
                            let zero_i64 = builder.ins().iconst(types::I64, 0);
                            value_map.insert(inst.result, zero_i64);
                            value_map.insert(mid_inst.result, builder.block_params(merge_bb)[0]);
                            value_map.insert(err_inst.result, builder.block_params(merge_bb)[1]);
                            inst_idx += 3;
                            continue;
                        }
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
                            let elems_bb = builder.create_block();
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
                            builder.ins().brif(in_bounds, elems_bb, &[], slow_bb, &[]);

                            builder.switch_to_block(elems_bb);
                            builder.seal_block(elems_bb);
                            let elems =
                                builder
                                    .ins()
                                    .load(ptr_type, MemFlags::trusted(), arr_val, 16);
                            let elems_null = builder.ins().icmp_imm(IntCC::Equal, elems, 0);
                            builder.ins().brif(elems_null, slow_bb, &[], store_bb, &[]);

                            builder.switch_to_block(store_bb);
                            builder.seal_block(store_bb);
                            let byte_off = builder.ins().ishl_imm(idx_val, 3);
                            let elem_ptr = builder.ins().iadd(elems, byte_off);
                            builder.ins().store(MemFlags::trusted(), v_val, elem_ptr, 0);
                            let no_err = builder.ins().iconst(err_ret_ty, 0);
                            builder
                                .ins()
                                .jump(merge_bb, &[cranelift_codegen::ir::BlockArg::Value(no_err)]);

                            builder.switch_to_block(slow_bb);
                            builder.seal_block(slow_bb);
                            let set_ref = cl_module
                                .declare_func_in_func(func_ids["syntra_array_set"], builder.func);
                            builder.ins().call(set_ref, &[arr_val, idx_val, v_val]);
                            if let Some(dirty_var) = err_dirty_var {
                                let one8 = builder.ins().iconst(types::I8, 1);
                                builder.def_var(dirty_var, one8);
                            }
                            let slow_err = builder.ins().iconst(err_ret_ty, 1);
                            builder.ins().jump(
                                merge_bb,
                                &[cranelift_codegen::ir::BlockArg::Value(slow_err)],
                            );

                            builder.switch_to_block(merge_bb);
                            builder.seal_block(merge_bb);
                            cur_block_err_clean = false;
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
                            let elems_bb = builder.create_block();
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
                            builder.ins().brif(has_room, elems_bb, &[], slow_bb, &[]);

                            builder.switch_to_block(elems_bb);
                            builder.seal_block(elems_bb);
                            let elems =
                                builder
                                    .ins()
                                    .load(ptr_type, MemFlags::trusted(), arr_val, 16);
                            let elems_null = builder.ins().icmp_imm(IntCC::Equal, elems, 0);
                            builder.ins().brif(elems_null, slow_bb, &[], push_bb, &[]);

                            builder.switch_to_block(push_bb);
                            builder.seal_block(push_bb);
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
                            if let Some(dirty_var) = err_dirty_var {
                                let one8 = builder.ins().iconst(types::I8, 1);
                                builder.def_var(dirty_var, one8);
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
                            cur_block_err_clean = false;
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
                    Op::IntToFloat(val) => {
                        let iv = value_map[val];
                        let iv_ty = builder.func.dfg.value_type(iv);
                        if iv_ty == types::F64 {
                            iv
                        } else {
                            let iv64 = if iv_ty == types::I8 {
                                builder.ins().uextend(types::I64, iv)
                            } else {
                                iv
                            };
                            builder.ins().fcvt_from_sint(types::F64, iv64)
                        }
                    }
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
                                other => {
                                    return Err(BackendError::Module(format!(
                                        "Cranelift codegen error: unsupported floating-point binary operator {other:?}"
                                    )));
                                }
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
                                BinaryOp::Shr => builder.ins().sshr(l, r),
                            }
                        }
                    }
                    Op::Call { func_name, args } => {
                        if let Some(ext) = extern_funcs_map.get(func_name).copied() {
                            if let Some(lib_name) = &ext.library {
                                let lib_did = string_data_ids[lib_name];
                                let sym_did = string_data_ids[&ext.symbol];
                                let lib_gv = cl_module.declare_data_in_func(lib_did, builder.func);
                                let sym_gv = cl_module.declare_data_in_func(sym_did, builder.func);
                                let lib_ptr = builder.ins().global_value(ptr_type, lib_gv);
                                let sym_ptr = builder.ins().global_value(ptr_type, sym_gv);
                                let argc_v = builder.ins().iconst(types::I64, args.len() as i64);
                                let mut f64_mask = 0i64;
                                let mut call_args = Vec::with_capacity(12);
                                call_args.push(lib_ptr);
                                call_args.push(sym_ptr);
                                call_args.push(argc_v);
                                let mut packed = Vec::with_capacity(8);
                                for i in 0..8 {
                                    if let Some(a) = args.get(i) {
                                        let v = get_cl_val(&value_map, *a)?;
                                        let expected_c = ext
                                            .param_c_types
                                            .get(i)
                                            .copied()
                                            .unwrap_or(FfiCType::I64);
                                        match expected_c {
                                            FfiCType::F64 => {
                                                f64_mask |= 1i64 << i;
                                                let fv = coerce_cl_val(&mut builder, v, types::F64);
                                                packed.push(builder.ins().bitcast(
                                                    types::I64,
                                                    MemFlags::new(),
                                                    fv,
                                                ));
                                            }
                                            FfiCType::F32 => {
                                                // Bit i marks float slot; bit 8+i marks 32-bit C float (f32).
                                                f64_mask |= (1i64 << i) | (1i64 << (8 + i));
                                                let fv = coerce_cl_val(&mut builder, v, types::F64);
                                                packed.push(builder.ins().bitcast(
                                                    types::I64,
                                                    MemFlags::new(),
                                                    fv,
                                                ));
                                            }
                                            FfiCType::I32 => {
                                                let v64 =
                                                    coerce_cl_val(&mut builder, v, types::I64);
                                                let v32 = builder.ins().ireduce(types::I32, v64);
                                                packed.push(builder.ins().sextend(types::I64, v32));
                                            }
                                            FfiCType::U32 => {
                                                let v64 =
                                                    coerce_cl_val(&mut builder, v, types::I64);
                                                let v32 = builder.ins().ireduce(types::I32, v64);
                                                packed.push(builder.ins().uextend(types::I64, v32));
                                            }
                                            _ => {
                                                packed.push(coerce_cl_val(
                                                    &mut builder,
                                                    v,
                                                    types::I64,
                                                ));
                                            }
                                        }
                                    } else {
                                        packed.push(builder.ins().iconst(types::I64, 0));
                                    }
                                }
                                let mask_v = builder.ins().iconst(types::I64, f64_mask);
                                call_args.push(mask_v);
                                call_args.extend(packed);

                                let helper_name = match ext.return_c_type {
                                    FfiCType::Void => "syntra_ffi_call_void",
                                    FfiCType::F64 => "syntra_ffi_call_f64",
                                    FfiCType::F32 => "syntra_ffi_call_f32",
                                    FfiCType::CString => "syntra_ffi_call_str",
                                    FfiCType::Bool => "syntra_ffi_call_bool",
                                    FfiCType::I32 => "syntra_ffi_call_i32",
                                    FfiCType::U32 => "syntra_ffi_call_u32",
                                    FfiCType::I64 | FfiCType::Ptr => "syntra_ffi_call_i64",
                                };
                                let callee_ref = cl_module
                                    .declare_func_in_func(func_ids[helper_name], builder.func);
                                let call_inst = builder.ins().call(callee_ref, &call_args);
                                let first_res = builder.inst_results(call_inst).first().copied();
                                match first_res {
                                    None => builder.ins().iconst(types::I64, 0),
                                    Some(r0) if matches!(ext.return_c_type, FfiCType::Bool) => {
                                        let z = builder.ins().iconst(types::I64, 0);
                                        builder.ins().icmp(IntCC::NotEqual, r0, z)
                                    }
                                    Some(r0) => r0,
                                }
                            } else {
                                let fid = direct_extern_fids[&ext.name];
                                let callee_ref = cl_module.declare_func_in_func(fid, builder.func);
                                let mut arg_vals = Vec::with_capacity(args.len());
                                for (i, a) in args.iter().enumerate() {
                                    let v = get_cl_val(&value_map, *a)?;
                                    let expected_c =
                                        ext.param_c_types.get(i).copied().unwrap_or(FfiCType::I64);
                                    if let Some(target_ty) = ffi_c_type_to_cl(expected_c, ptr_type)
                                    {
                                        arg_vals.push(coerce_cl_val(&mut builder, v, target_ty));
                                    }
                                }
                                let call_inst = builder.ins().call(callee_ref, &arg_vals);
                                let first_res = builder.inst_results(call_inst).first().copied();
                                match first_res {
                                    None => builder.ins().iconst(types::I64, 0),
                                    Some(r0) if matches!(ext.return_c_type, FfiCType::CString) => {
                                        let conv_ref = cl_module.declare_func_in_func(
                                            func_ids["syntra_ffi_cstr_to_string"],
                                            builder.func,
                                        );
                                        let conv_inst = builder.ins().call(conv_ref, &[r0]);
                                        builder.inst_results(conv_inst)[0]
                                    }
                                    Some(r0) if matches!(ext.return_c_type, FfiCType::Bool) => {
                                        let z = builder.ins().iconst(types::I8, 0);
                                        builder.ins().icmp(IntCC::NotEqual, r0, z)
                                    }
                                    Some(r0) if matches!(ext.return_c_type, FfiCType::I32) => {
                                        builder.ins().sextend(types::I64, r0)
                                    }
                                    Some(r0) if matches!(ext.return_c_type, FfiCType::U32) => {
                                        builder.ins().uextend(types::I64, r0)
                                    }
                                    Some(r0) if matches!(ext.return_c_type, FfiCType::F32) => {
                                        builder.ins().fpromote(types::F64, r0)
                                    }
                                    Some(r0) => r0,
                                }
                            }
                        } else if func_name == "syntra_concat_str_n" && !args.is_empty() {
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
                            let expected_tys: Vec<types::Type> = builder.func.dfg.signatures
                                [sig_ref]
                                .params
                                .iter()
                                .map(|p| p.value_type)
                                .collect();
                            let mut arg_vals = Vec::with_capacity(args.len());
                            for (i, a) in args.iter().enumerate() {
                                let val = get_cl_val(&value_map, *a)?;
                                let val_ty = builder.func.dfg.value_type(val);
                                let expected_ty = expected_tys.get(i).copied().unwrap_or(val_ty);
                                arg_vals.push(coerce_cl_val(&mut builder, val, expected_ty));
                            }
                            let call_inst = builder.ins().call(callee_ref, &arg_vals);
                            let results = builder.inst_results(call_inst);
                            if results.is_empty() {
                                builder.ins().iconst(types::I64, 0)
                            } else {
                                let res = results[0];
                                let expected_ret_ty = to_cl_type(&inst.ty, ptr_type);
                                coerce_cl_val(&mut builder, res, expected_ret_ty)
                            }
                        } else {
                            return Err(BackendError::Module(format!(
                                "Cranelift codegen error: call to undeclared function '{func_name}'"
                            )));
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
                        if let Some(&callee_id) = func_ids
                            .get(func_name)
                            .or_else(|| direct_extern_fids.get(func_name))
                        {
                            let callee_ref =
                                cl_module.declare_func_in_func(callee_id, builder.func);
                            builder.ins().func_addr(ptr_type, callee_ref)
                        } else {
                            return Err(BackendError::Module(format!(
                                "Cranelift codegen error: function pointer to undeclared symbol '{func_name}'"
                            )));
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
                                    non_null_vals.insert(inst.result);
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
                            let v = builder.use_var(var);
                            let cl_ty = to_cl_type(&inst.ty, ptr_type);
                            coerce_cl_val(&mut builder, v, cl_ty)
                        } else {
                            let p = get_cl_val(&value_map, *ptr)?;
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
                            let raw_v = get_cl_val(&value_map, *val)?;
                            let v = coerce_cl_val(&mut builder, raw_v, var_ty);
                            builder.def_var(var, v);
                            builder.ins().iconst(types::I64, 0)
                        } else {
                            let p = get_cl_val(&value_map, *ptr)?;
                            let raw_v = get_cl_val(&value_map, *val)?;
                            // Zero-extend i8/bool to full 64-bit word so upper 7 bytes are never stale.
                            let v = if builder.func.dfg.value_type(raw_v) == types::I8 {
                                builder.ins().uextend(types::I64, raw_v)
                            } else {
                                raw_v
                            };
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
                        let p = get_cl_val(&value_map, *object)?;
                        let cl_ty = to_cl_type(&inst.ty, ptr_type);
                        if non_null_vals.contains(object) {
                            builder.ins().load(
                                cl_ty,
                                cranelift_codegen::ir::MemFlags::trusted(),
                                p,
                                *offset as i32,
                            )
                        } else {
                            let ok_bb = builder.create_block();
                            let null_bb = builder.create_block();
                            let merge_bb = builder.create_block();
                            builder.append_block_param(merge_bb, cl_ty);
                            let is_null = builder.ins().icmp_imm(IntCC::Equal, p, 0);
                            builder.ins().brif(is_null, null_bb, &[], ok_bb, &[]);

                            builder.switch_to_block(ok_bb);
                            builder.seal_block(ok_bb);
                            let loaded = builder.ins().load(
                                cl_ty,
                                cranelift_codegen::ir::MemFlags::trusted(),
                                p,
                                *offset as i32,
                            );
                            builder
                                .ins()
                                .jump(merge_bb, &[cranelift_codegen::ir::BlockArg::Value(loaded)]);

                            builder.switch_to_block(null_bb);
                            builder.seal_block(null_bb);
                            let msg_gv =
                                cl_module.declare_data_in_func(null_deref_did, builder.func);
                            let msg_ptr = builder.ins().symbol_value(ptr_type, msg_gv);
                            let set_err_ref = cl_module
                                .declare_func_in_func(func_ids["syntra_set_error"], builder.func);
                            builder.ins().call(set_err_ref, &[msg_ptr]);
                            let zero_val = if cl_ty == types::F64 {
                                builder.ins().f64const(0.0)
                            } else {
                                builder.ins().iconst(cl_ty, 0)
                            };
                            builder.ins().jump(
                                merge_bb,
                                &[cranelift_codegen::ir::BlockArg::Value(zero_val)],
                            );

                            builder.switch_to_block(merge_bb);
                            builder.seal_block(merge_bb);
                            builder.block_params(merge_bb)[0]
                        }
                    }
                    Op::SetField {
                        object,
                        offset,
                        val,
                        ..
                    } => {
                        let p = get_cl_val(&value_map, *object)?;
                        let raw_v = get_cl_val(&value_map, *val)?;
                        // Zero-extend i8/bool to full 64-bit word so upper 7 bytes are never stale.
                        let v = if builder.func.dfg.value_type(raw_v) == types::I8 {
                            builder.ins().uextend(types::I64, raw_v)
                        } else {
                            raw_v
                        };
                        if non_null_vals.contains(object) {
                            builder.ins().store(
                                cranelift_codegen::ir::MemFlags::trusted(),
                                v,
                                p,
                                *offset as i32,
                            );
                            builder.ins().iconst(types::I64, 0)
                        } else {
                            let ok_bb = builder.create_block();
                            let null_bb = builder.create_block();
                            let merge_bb = builder.create_block();
                            let is_null = builder.ins().icmp_imm(IntCC::Equal, p, 0);
                            builder.ins().brif(is_null, null_bb, &[], ok_bb, &[]);

                            builder.switch_to_block(ok_bb);
                            builder.seal_block(ok_bb);
                            builder.ins().store(
                                cranelift_codegen::ir::MemFlags::trusted(),
                                v,
                                p,
                                *offset as i32,
                            );
                            builder.ins().jump(merge_bb, &[]);

                            builder.switch_to_block(null_bb);
                            builder.seal_block(null_bb);
                            let msg_gv =
                                cl_module.declare_data_in_func(null_deref_did, builder.func);
                            let msg_ptr = builder.ins().symbol_value(ptr_type, msg_gv);
                            let set_err_ref = cl_module
                                .declare_func_in_func(func_ids["syntra_set_error"], builder.func);
                            builder.ins().call(set_err_ref, &[msg_ptr]);
                            builder.ins().jump(merge_bb, &[]);

                            builder.switch_to_block(merge_bb);
                            builder.seal_block(merge_bb);
                            builder.ins().iconst(types::I64, 0)
                        }
                    }
                    Op::AllocArray { len, .. } => {
                        let alloc_fid = func_ids["syntra_alloc_array"];
                        let callee_ref = cl_module.declare_func_in_func(alloc_fid, builder.func);
                        let len_val = get_cl_val(&value_map, *len)?;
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
                        let elems_bb = builder.create_block();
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
                        builder.ins().brif(in_bounds, elems_bb, &[], oob_bb, &[]);

                        builder.switch_to_block(elems_bb);
                        builder.seal_block(elems_bb);
                        let elems = builder
                            .ins()
                            .load(ptr_type, MemFlags::trusted(), arr_val, 16);
                        let elems_null = builder.ins().icmp_imm(IntCC::Equal, elems, 0);
                        builder.ins().brif(elems_null, oob_bb, &[], load_bb, &[]);

                        builder.switch_to_block(load_bb);
                        builder.seal_block(load_bb);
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
                        let slow_val = if inst.ty == Type::Float {
                            let get_ref = cl_module.declare_func_in_func(
                                func_ids["syntra_array_get_checked_float"],
                                builder.func,
                            );
                            let c = builder.ins().call(get_ref, &[arr_val, idx_val]);
                            builder.inst_results(c)[0]
                        } else {
                            let get_ref = cl_module.declare_func_in_func(
                                func_ids["syntra_array_get_checked"],
                                builder.func,
                            );
                            let c = builder.ins().call(get_ref, &[arr_val, idx_val]);
                            let raw = builder.inst_results(c)[0];
                            if inst.ty == Type::Bool {
                                builder.ins().ireduce(types::I8, raw)
                            } else {
                                raw
                            }
                        };
                        builder.ins().jump(
                            merge_bb,
                            &[cranelift_codegen::ir::BlockArg::Value(slow_val)],
                        );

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
                        let raw_c = get_cl_val(&value_map, *cond)?;
                        let c_val = coerce_cl_cond(&mut builder, raw_c);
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
                if let Some(dirty_var) = err_dirty_var {
                    if matches!(
                        &inst.op,
                        Op::Call { func_name, args }
                            if func_name == "syntra_clear_error" && args.is_empty()
                    ) {
                        let zero8 = builder.ins().iconst(types::I8, 0);
                        builder.def_var(dirty_var, zero8);
                        cur_block_err_clean = true;
                    } else if op_may_set_runtime_error_cl(&inst.op, &non_null_vals) {
                        let one8 = builder.ins().iconst(types::I8, 1);
                        builder.def_var(dirty_var, one8);
                        cur_block_err_clean = false;
                    }
                }
                inst_idx += 1;
            }

            // Terminator
            match &block.terminator {
                Terminator::Return(val, _) => {
                    if let Some(v) = val {
                        if func.return_type == Type::Void {
                            builder.ins().return_(&[]);
                        } else {
                            let raw = get_cl_val(&value_map, *v)?;
                            let expected_ty = to_cl_type(&func.return_type, ptr_type);
                            let ret_val = coerce_cl_val(&mut builder, raw, expected_ty);
                            builder.ins().return_(&[ret_val]);
                        }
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
                    let raw_c = get_cl_val(&value_map, *cond)?;
                    let cond_val = coerce_cl_cond(&mut builder, raw_c);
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
        if let Some(dbg) = debug_info {
            if let Some(compiled) = ctx.compiled_code() {
                let code_len = compiled.code_buffer().len() as u64;
                let srclocs: Vec<(u32, SourceLoc)> = compiled
                    .buffer
                    .get_srclocs_sorted()
                    .iter()
                    .map(|sl| (sl.start, sl.loc))
                    .collect();
                let dbg_file = func_dbg_file
                    .map(|(f, _, _)| f.to_string())
                    .unwrap_or_else(|| dbg.file_name.clone());
                compiled_funcs_debug.push(CompiledFuncDebug {
                    name: func.name.clone(),
                    file_name: dbg_file,
                    fid,
                    code_len,
                    srclocs,
                });
            }
        }
        cl_module.clear_context(&mut ctx);

        if func.name == "main" {
            // Emit the thin exported C ABI entry point `int main()` calling `syn_fn_main(...)`.
            let mut c_main_sig = cl_module.make_signature();
            c_main_sig.call_conv = CallConv::triple_default(cl_module.isa().triple());
            c_main_sig.returns.push(AbiParam::new(types::I32));
            let c_main_fid = cl_module
                .declare_function("main", Linkage::Export, &c_main_sig)
                .map_err(|e| BackendError::Module(e.to_string()))?;

            ctx.func.signature = c_main_sig;
            let mut main_builder = FunctionBuilder::new(&mut ctx.func, &mut func_ctx);
            let entry = main_builder.create_block();
            main_builder.switch_to_block(entry);
            main_builder.seal_block(entry);

            let syn_main_ref = cl_module.declare_func_in_func(fid, main_builder.func);
            let mut default_args = Vec::with_capacity(func.params.len());
            for param in &func.params {
                let pty = to_cl_type(&param.ty, ptr_type);
                let z = if pty == types::F64 {
                    main_builder.ins().f64const(0.0)
                } else {
                    main_builder.ins().iconst(pty, 0)
                };
                default_args.push(z);
            }
            let call_inst = main_builder.ins().call(syn_main_ref, &default_args);
            let results = main_builder.inst_results(call_inst);
            let ret32 = if results.is_empty() {
                main_builder.ins().iconst(types::I32, 0)
            } else {
                let raw = results[0];
                let raw_ty = main_builder.func.dfg.value_type(raw);
                if raw_ty == types::I32 {
                    raw
                } else if raw_ty == types::I8 {
                    main_builder.ins().uextend(types::I32, raw)
                } else if raw_ty == types::F64 {
                    main_builder.ins().fcvt_to_sint_sat(types::I32, raw)
                } else {
                    main_builder.ins().ireduce(types::I32, raw)
                }
            };
            main_builder.ins().return_(&[ret32]);
            main_builder.finalize();

            cl_module
                .define_function(c_main_fid, &mut ctx)
                .map_err(|e| {
                    BackendError::Module(format!("C entry wrapper 'main' compilation error: {e}"))
                })?;
            cl_module.clear_context(&mut ctx);
        }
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

#[cfg(unix)]
fn current_euid() -> u32 {
    extern "C" {
        fn geteuid() -> u32;
    }
    unsafe { geteuid() }
}

#[cfg(unix)]
fn verify_or_create_private_dir(dir: &Path) -> bool {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    let euid = current_euid();
    if !dir.exists() {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        if builder.create(dir).is_err() {
            return false;
        }
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return false;
    }
    if meta.uid() != euid {
        return false;
    }
    if (meta.mode() & 0o077) != 0 {
        // Attempt to tighten permissions if owned by current user, then re-verify.
        if fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).is_err() {
            return false;
        }
        let Ok(meta2) = fs::symlink_metadata(dir) else {
            return false;
        };
        if meta2.file_type().is_symlink()
            || !meta2.is_dir()
            || meta2.uid() != euid
            || (meta2.mode() & 0o077) != 0
        {
            return false;
        }
    }
    true
}

#[cfg(not(unix))]
fn verify_or_create_private_dir(dir: &Path) -> bool {
    fs::create_dir_all(dir).is_ok() && dir.is_dir()
}

fn compiler_version_fingerprint(compiler: &str) -> String {
    let mut parts = format!(
        "{compiler}|{}|{}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    if let Ok(out) = Command::new(compiler).arg("--version").output() {
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        if let Some(line) = stdout.lines().next().or_else(|| stderr.lines().next()) {
            parts.push('|');
            parts.push_str(line.trim());
        }
    }
    parts
}

pub(crate) fn resolve_c_compiler() -> &'static str {
    static COMPILER: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    COMPILER
        .get_or_init(|| {
            for var in ["SYNTRA_CC", "CC"] {
                if let Ok(val) = std::env::var(var) {
                    let trimmed = val.trim();
                    if !trimmed.is_empty() {
                        return trimmed.to_string();
                    }
                }
            }
            let candidates: &[&str] = if cfg!(target_os = "windows") {
                &["clang", "cc", "gcc"]
            } else {
                &["cc", "clang", "gcc"]
            };
            for candidate in candidates {
                if Command::new(candidate)
                    .arg("--version")
                    .output()
                    .is_ok_and(|out| out.status.success())
                {
                    return (*candidate).to_string();
                }
            }
            if cfg!(target_os = "windows") {
                "clang".to_string()
            } else {
                "cc".to_string()
            }
        })
        .as_str()
}

fn cc_version_id() -> &'static str {
    static CC_ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    CC_ID.get_or_init(|| compiler_version_fingerprint(resolve_c_compiler()))
}

fn clang_version_id() -> &'static str {
    static CLANG_ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    CLANG_ID.get_or_init(|| compiler_version_fingerprint("clang"))
}

pub(crate) fn resolve_runtime_cache_dir() -> Option<std::path::PathBuf> {
    static PROBE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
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
    #[cfg(unix)]
    {
        let euid = current_euid();
        candidates.push(std::env::temp_dir().join(format!("syntra_rt_cache_u{euid}")));
    }
    #[cfg(not(unix))]
    {
        candidates.push(std::env::temp_dir().join("syntra_rt_cache"));
    }

    let pid = std::process::id();
    for dir in candidates {
        if verify_or_create_private_dir(&dir) {
            let seq = PROBE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let probe = dir.join(format!(".probe_{pid}_{seq}"));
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
    let host_triple = target_lexicon::Triple::host().to_string();
    let target_key = cross_target.unwrap_or(&host_triple);
    let section_flags = if linux_target { "sections" } else { "default" };
    let key = runtime_cache_fingerprint(&[
        b"syntra_rt_obj_v6",
        name.as_bytes(),
        std::env::consts::OS.as_bytes(),
        std::env::consts::ARCH.as_bytes(),
        cc_version_id().as_bytes(),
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

    let c_compiler = resolve_c_compiler();
    let mut cc = Command::new(c_compiler);
    cc.arg("-c")
        .arg(&tmp_c)
        .arg("-DSYNTRA_ENABLE_TLS")
        .arg("-DSYNTRA_ENABLE_FFI")
        .arg("-DSYNTRA_ENABLE_DB")
        .arg("-DSYNTRA_ENABLE_CRYPTO")
        .arg("-DSYNTRA_ENABLE_IO")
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
        .map_err(|e| BackendError::Linker(format!("Failed to execute '{c_compiler}': {e}")))?;
    let _ = fs::remove_file(&tmp_c);

    if !output.status.success() {
        let _ = fs::remove_file(&tmp_o);
        let err_msg = format_command_diagnostics(&output);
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
    let resolved_cpu = if native_cpu {
        crate::llvm_ir::detect_native_target_cpu().unwrap_or("native-unknown")
    } else {
        "portable"
    };
    let host_triple = target_lexicon::Triple::host().to_string();
    let key = runtime_cache_fingerprint(&[
        b"syntra_rt_thinlto_v7",
        name.as_bytes(),
        std::env::consts::OS.as_bytes(),
        std::env::consts::ARCH.as_bytes(),
        host_triple.as_bytes(),
        clang_version_id().as_bytes(),
        section_flags.as_bytes(),
        resolved_cpu.as_bytes(),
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
        .arg("-DSYNTRA_ENABLE_FFI")
        .arg("-DSYNTRA_ENABLE_DB")
        .arg("-DSYNTRA_ENABLE_CRYPTO")
        .arg("-DSYNTRA_ENABLE_IO")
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
    link_executable_with_libs(obj_path, output_binary, target, &[])
}

pub fn link_executable_with_libs(
    obj_path: &Path,
    output_binary: &Path,
    target: Option<&str>,
    link_libs: &[String],
) -> Result<(), BackendError> {
    const RT_SOURCE: &str = include_str!("../../runtime/native/syntra_rt.c");
    const TLS_SOURCE: &str = include_str!("../../runtime/native/syntra_tls.c");
    const FFI_SOURCE: &str = include_str!("../../runtime/native/syntra_ffi.c");
    const DB_SOURCE: &str = include_str!("../../runtime/native/syntra_db.c");
    const CRYPTO_SOURCE: &str = include_str!("../../runtime/native/syntra_crypto.c");
    const IO_SOURCE: &str = include_str!("../../runtime/native/syntra_io.c");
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
    let cached_ffi =
        ensure_cached_runtime_object("syntra_ffi", FFI_SOURCE, cross_target, linux_target, seq)?;
    let cached_db =
        ensure_cached_runtime_object("syntra_db", DB_SOURCE, cross_target, linux_target, seq)?;
    let cached_crypto = ensure_cached_runtime_object(
        "syntra_crypto",
        CRYPTO_SOURCE,
        cross_target,
        linux_target,
        seq,
    )?;
    let cached_io =
        ensure_cached_runtime_object("syntra_io", IO_SOURCE, cross_target, linux_target, seq)?;

    let c_compiler = resolve_c_compiler();
    let mut temp_sources = Vec::new();
    let mut cmd = Command::new(c_compiler);
    cmd.arg(obj_path);

    if let (Some(rt_o), Some(tls_o), Some(ffi_o), Some(db_o), Some(crypto_o), Some(io_o)) = (
        cached_rt,
        cached_tls,
        cached_ffi,
        cached_db,
        cached_crypto,
        cached_io,
    ) {
        cmd.arg(&rt_o)
            .arg(&tls_o)
            .arg(&ffi_o)
            .arg(&db_o)
            .arg(&crypto_o)
            .arg(&io_o);
    } else {
        let pid = std::process::id();
        let rt_c_path = obj_path.with_file_name(format!("syntra_rt_{pid}_{seq}.c"));
        let tls_c_path = obj_path.with_file_name(format!("syntra_tls_{pid}_{seq}.c"));
        let ffi_c_path = obj_path.with_file_name(format!("syntra_ffi_{pid}_{seq}.c"));
        let db_c_path = obj_path.with_file_name(format!("syntra_db_{pid}_{seq}.c"));
        let crypto_c_path = obj_path.with_file_name(format!("syntra_crypto_{pid}_{seq}.c"));
        let io_c_path = obj_path.with_file_name(format!("syntra_io_{pid}_{seq}.c"));
        fs::write(&rt_c_path, RT_SOURCE)?;
        fs::write(&tls_c_path, TLS_SOURCE)?;
        fs::write(&ffi_c_path, FFI_SOURCE)?;
        fs::write(&db_c_path, DB_SOURCE)?;
        fs::write(&crypto_c_path, CRYPTO_SOURCE)?;
        fs::write(&io_c_path, IO_SOURCE)?;
        cmd.arg(&rt_c_path)
            .arg(&tls_c_path)
            .arg(&ffi_c_path)
            .arg(&db_c_path)
            .arg(&crypto_c_path)
            .arg(&io_c_path)
            .arg("-DSYNTRA_ENABLE_TLS")
            .arg("-DSYNTRA_ENABLE_FFI")
            .arg("-DSYNTRA_ENABLE_DB")
            .arg("-DSYNTRA_ENABLE_CRYPTO")
            .arg("-DSYNTRA_ENABLE_IO")
            .arg("-O3");
        temp_sources.push(rt_c_path);
        temp_sources.push(tls_c_path);
        temp_sources.push(ffi_c_path);
        temp_sources.push(db_c_path);
        temp_sources.push(crypto_c_path);
        temp_sources.push(io_c_path);
    }

    cmd.arg("-o").arg(output_binary);

    if let Some(t) = cross_target {
        cmd.arg(format!("--target={t}"));
    }

    let windows_target = target.is_some_and(|triple| triple.contains("windows"))
        || (target.is_none() && cfg!(target_os = "windows"));
    if windows_target {
        cmd.arg("-lbcrypt").arg("-lws2_32").arg("-lcrypt32");
    }

    let macos_target = target
        .is_some_and(|triple| triple.contains("apple-darwin") || triple.contains("macos"))
        || (target.is_none() && cfg!(target_os = "macos"));

    if linux_target {
        cmd.arg("-lm").arg("-ldl").arg("-lpthread");
        cmd.arg("-Wl,--gc-sections");
    } else if macos_target {
        cmd.arg("-dead_strip");
    } else if !windows_target {
        cmd.arg("-lm").arg("-lpthread");
    }
    for lib in link_libs {
        cmd.arg(format!("-l{lib}"));
    }

    let output = cmd
        .output()
        .map_err(|e| BackendError::Linker(format!("Failed to execute '{c_compiler}': {e}")))?;

    for tmp in temp_sources {
        let _ = fs::remove_file(tmp);
    }

    if !output.status.success() {
        let err_msg = format_command_diagnostics(&output);
        return Err(BackendError::Linker(format!("Linker failed:\n{err_msg}")));
    }

    Ok(())
}

fn format_command_diagnostics(output: &std::process::Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    match (stdout.trim().is_empty(), stderr.trim().is_empty()) {
        (true, true) => String::new(),
        (false, true) => stdout.into_owned(),
        (true, false) => stderr.into_owned(),
        (false, false) => format!("{stdout}\n{stderr}"),
    }
}
