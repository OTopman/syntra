use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

use syntra_frontend::Type;
use syntra_sir::ir::{BlockId, MemoryDomain, Op, SirFunction, SirModule, Terminator, ValueId};
use syntra_syntax::ast::BinaryOp;

use crate::compiler::BackendError;

/// Canonical SSA value type in Syntra's UB-free LLVM IR lowering.
/// All integers and pointers share `I64` at the SIR value level (matching Cranelift's
/// `I64` / `ptr_type` unification) while non-escaping `MemoryDomain::Stack` allocas
/// retain native LLVM `ptr` handles so LLVM `mem2reg`/`SROA` promotes locals to SSA registers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LlvmValTy {
    I64,
    I8,
    F64,
    Void,
}

impl LlvmValTy {
    fn from_sir(ty: &Type) -> Self {
        match ty {
            Type::Float => LlvmValTy::F64,
            Type::Bool => LlvmValTy::I8,
            Type::Void => LlvmValTy::Void,
            _ => LlvmValTy::I64,
        }
    }

    fn as_ir(self) -> &'static str {
        match self {
            LlvmValTy::I64 => "i64",
            LlvmValTy::I8 => "i8",
            LlvmValTy::F64 => "double",
            LlvmValTy::Void => "void",
        }
    }

    fn zero_literal(self) -> &'static str {
        match self {
            LlvmValTy::I64 => "0",
            LlvmValTy::I8 => "0",
            LlvmValTy::F64 => "0.0",
            LlvmValTy::Void => "0",
        }
    }
}

/// C ABI type for external `syntra_*` runtime function declarations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CAbiTy {
    Void,
    I64,
    F64,
    Ptr,
}

impl CAbiTy {
    fn as_ir(self) -> &'static str {
        match self {
            CAbiTy::Void => "void",
            CAbiTy::I64 => "i64",
            CAbiTy::F64 => "double",
            CAbiTy::Ptr => "ptr",
        }
    }
}

#[derive(Debug, Clone)]
struct RuntimeFnSig {
    c_name: String,
    params: Vec<CAbiTy>,
    ret: CAbiTy,
}

/// Returns the exact C ABI signature for a Syntra runtime function, or `None` if not a known builtin.
fn runtime_fn_signature(name: &str, arg_count: usize) -> RuntimeFnSig {
    use CAbiTy::*;
    let canonical = match name {
        "println" => "syntra_println_str",
        "print" => "syntra_print_str",
        other => other,
    };
    let (params, ret): (Vec<CAbiTy>, CAbiTy) = match canonical {
        // Void-returning runtime calls (exact C ABI pointer/int types for ThinLTO inlining)
        "syntra_println_str"
        | "syntra_print_str"
        | "syntra_free"
        | "syntra_set_error"
        | "syntra_map_clear"
        | "syntra_channel_close"
        | "syntra_arena_reset"
        | "syntra_arena_destroy"
        | "syntra_threadpool_shutdown"
        | "syntra_tcp_close"
        | "syntra_tcp_listener_close" => (vec![Ptr], Void),
        "syntra_println_int" | "syntra_system_exit" | "syntra_task_sleep" => (vec![I64], Void),
        "syntra_clear_error" => (vec![], Void),
        "syntra_array_set_len"
        | "syntra_class_layout_register"
        | "syntra_obj_set_type"
        | "syntra_schema_register"
        | "syntra_channel_send"
        | "syntra_tcp_start_tls" => (vec![I64, I64], Void),
        "syntra_array_set" => (vec![Ptr, I64, I64], Void),
        "syntra_tcp_start_tls_ca" | "syntra_tcp_accept_tls" => (vec![I64, I64, I64], Void),
        "syntra_map_set" | "syntra_map_set_bool" => (vec![Ptr, Ptr, I64], Void),
        "syntra_map_set_string" | "syntra_map_set_reference" | "syntra_map_set_map" => {
            (vec![Ptr, Ptr, Ptr], Void)
        }
        "syntra_map_set_float" => (vec![Ptr, Ptr, F64], Void),
        "syntra_map_set_array" => (vec![Ptr, Ptr, Ptr, I64], Void),
        "syntra_map_set_string_slice" => (vec![Ptr, Ptr, Ptr, I64, I64], Void),

        // Hot Allocator / Map / String / Array / Crypto C ABI signatures (exact ptr/i64 match for ThinLTO)
        "syntra_alloc" | "syntra_alloc_array" => (vec![I64], Ptr),
        "syntra_map_new" => (vec![], Ptr),
        "syntra_map_has" | "syntra_map_get" | "syntra_map_remove" => (vec![Ptr, Ptr], I64),
        "syntra_map_get_string" => (vec![Ptr, Ptr], Ptr),
        "syntra_map_len"
        | "syntra_array_len"
        | "syntra_str_len"
        | "syntra_str_byte_len"
        | "syntra_str_is_empty"
        | "syntra_str_to_int" => (vec![Ptr], I64),
        "syntra_map_keys"
        | "syntra_str_trim"
        | "syntra_str_to_lower"
        | "syntra_str_to_upper"
        | "syntra_crypto_sha256" => (vec![Ptr], Ptr),
        "syntra_str_eq"
        | "syntra_str_starts_with"
        | "syntra_str_ends_with"
        | "syntra_str_contains"
        | "syntra_str_index_of" => (vec![Ptr, Ptr], I64),
        "syntra_str_char_code_at" | "syntra_array_get_checked" | "syntra_array_push" => {
            (vec![Ptr, I64], I64)
        }
        "syntra_str_char_at" => (vec![Ptr, I64], Ptr),
        "syntra_str_slice" => (vec![Ptr, I64, I64], Ptr),
        "syntra_int_to_str" | "syntra_bool_to_str" => (vec![I64], Ptr),
        "syntra_concat_str_new" | "syntra_array_join" => (vec![Ptr, Ptr], Ptr),
        "syntra_concat_str_n" => (vec![Ptr, Ptr, I64], Ptr),

        // Float-typed runtime calls
        "syntra_array_get_float" | "syntra_array_get_checked_float" => (vec![Ptr, I64], F64),
        "syntra_map_get_float" => (vec![Ptr, Ptr], F64),
        "syntra_array_min_f64" | "syntra_array_max_f64" => (vec![Ptr], F64),
        "syntra_bits_to_f64" => (vec![I64], F64),
        "syntra_math_abs_f64" | "syntra_math_sqrt_f64" => (vec![F64], F64),
        "syntra_math_min_f64" | "syntra_math_max_f64" | "syntra_math_pow_f64" => {
            (vec![F64, F64], F64)
        }
        "syntra_math_clamp_f64" => (vec![F64, F64, F64], F64),
        "syntra_float_to_str" | "syntra_json_stringify_float" | "syntra_f64_to_bits" => {
            (vec![F64], I64)
        }

        // All other runtime C functions take and return 64-bit integer/pointer values
        _ => (vec![I64; arg_count], I64),
    };
    RuntimeFnSig {
        c_name: canonical.to_string(),
        params,
        ret,
    }
}

fn llvm_symbol(name: &str) -> String {
    if name == "main" {
        "@main".to_string()
    } else {
        format!("@syn_fn_{}", sanitize_ident(name))
    }
}

fn sanitize_ident(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '.' || ch == '$' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    out
}

fn escape_llvm_bytes(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() + 4);
    for &b in bytes {
        if (0x20..=0x7E).contains(&b) && b != b'"' && b != b'\\' {
            out.push(b as char);
        } else {
            let _ = write!(out, "\\{b:02X}");
        }
    }
    out.push_str("\\00");
    out
}

fn format_llvm_f64(v: f64) -> String {
    // Exact 64-bit IEEE-754 hex representation avoids any decimal formatting drift.
    format!("0x{:016X}", v.to_bits())
}

fn extract_class_name<'a>(inst_ty: &'a Type, alloc_ty: &'a Type) -> Option<&'a str> {
    for candidate in [alloc_ty, inst_ty] {
        match candidate {
            Type::Class(name) | Type::GenericInstance(name, _) => return Some(name.as_str()),
            _ => {}
        }
    }
    None
}

fn reject_unsupported_block_arguments(sir_module: &SirModule) -> Result<(), BackendError> {
    for function in &sir_module.functions {
        for block in &function.blocks {
            if !block.params.is_empty() {
                return Err(BackendError::Module(format!(
                    "Function '{}' uses SIR block parameters, which the native LLVM backend does not support",
                    function.name
                )));
            }
            for instruction in &block.instructions {
                if let Op::Guard { deopt_args, .. } = &instruction.op {
                    if !deopt_args.is_empty() {
                        return Err(BackendError::Module(format!(
                            "Function '{}' uses guard deoptimization arguments, which the native LLVM backend does not support",
                            function.name
                        )));
                    }
                }
            }
            match &block.terminator {
                Terminator::Branch(_, args, _) if !args.is_empty() => {
                    return Err(BackendError::Module(format!(
                        "Function '{}' uses branch arguments, which the native LLVM backend does not support",
                        function.name
                    )));
                }
                Terminator::CondBranch {
                    then_args,
                    else_args,
                    ..
                } if !then_args.is_empty() || !else_args.is_empty() => {
                    return Err(BackendError::Module(format!(
                        "Function '{}' uses conditional branch arguments, which the native LLVM backend does not support",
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

#[derive(Debug, Clone)]
struct StackSlotPlan {
    llvm_name: String,
    scalar_ty: Option<LlvmValTy>,
    byte_size: usize,
}

struct FnEmitter<'a> {
    sir_module: &'a SirModule,
    user_sigs: &'a HashMap<String, (Vec<LlvmValTy>, LlvmValTy)>,
    string_globals: &'a HashMap<String, (String, usize)>,
    declared_externs: &'a mut BTreeMap<String, RuntimeFnSig>,
    declared_intrinsics: &'a mut BTreeSet<&'static str>,
    body: String,
    tmp_counter: usize,
    val_regs: HashMap<ValueId, (String, LlvmValTy)>,
    ptr_regs: HashMap<ValueId, String>,
    const_str_lens: HashMap<ValueId, i64>,
    stack_slots: HashMap<ValueId, StackSlotPlan>,
    concat_slots: HashMap<(BlockId, usize), (String, String, usize)>,
}

impl<'a> FnEmitter<'a> {
    fn fresh(&mut self, prefix: &str) -> String {
        let id = self.tmp_counter;
        self.tmp_counter += 1;
        format!("%{prefix}_{id}")
    }

    fn fresh_label(&mut self, prefix: &str) -> String {
        let id = self.tmp_counter;
        self.tmp_counter += 1;
        format!("{prefix}_{id}")
    }

    fn ensure_extern(&mut self, sig: RuntimeFnSig) -> String {
        let c_name = sig.c_name.clone();
        self.declared_externs.entry(c_name.clone()).or_insert(sig);
        format!("@{c_name}")
    }

    fn get_val(&self, id: ValueId) -> (String, LlvmValTy) {
        self.val_regs
            .get(&id)
            .cloned()
            .unwrap_or_else(|| ("0".to_string(), LlvmValTy::I64))
    }

    fn coerce_val(&mut self, reg: String, from: LlvmValTy, to: LlvmValTy) -> String {
        if from == to {
            return reg;
        }
        match (from, to) {
            (LlvmValTy::I8, LlvmValTy::I64) => {
                let dst = self.fresh("zext");
                let _ = writeln!(self.body, "  {dst} = zext i8 {reg} to i64");
                dst
            }
            (LlvmValTy::I64, LlvmValTy::I8) => {
                let dst = self.fresh("trunc");
                let _ = writeln!(self.body, "  {dst} = trunc i64 {reg} to i8");
                dst
            }
            (LlvmValTy::F64, LlvmValTy::I64) => {
                let dst = self.fresh("f2i");
                let _ = writeln!(self.body, "  {dst} = bitcast double {reg} to i64");
                dst
            }
            (LlvmValTy::I64, LlvmValTy::F64) => {
                let dst = self.fresh("sitofp");
                let _ = writeln!(self.body, "  {dst} = sitofp i64 {reg} to double");
                dst
            }
            (LlvmValTy::I8, LlvmValTy::F64) => {
                let ext = self.fresh("zext");
                let dst = self.fresh("sitofp");
                let _ = writeln!(self.body, "  {ext} = zext i8 {reg} to i64");
                let _ = writeln!(self.body, "  {dst} = sitofp i64 {ext} to double");
                dst
            }
            (LlvmValTy::F64, LlvmValTy::I8) => {
                let bits = self.fresh("f2i");
                let dst = self.fresh("trunc");
                let _ = writeln!(self.body, "  {bits} = bitcast double {reg} to i64");
                let _ = writeln!(self.body, "  {dst} = trunc i64 {bits} to i8");
                dst
            }
            (_, LlvmValTy::Void) => "0".to_string(),
            (LlvmValTy::Void, dst_ty) => dst_ty.zero_literal().to_string(),
            _ => reg,
        }
    }

    fn coerce_to_i64_bits(&mut self, reg: String, from: LlvmValTy) -> String {
        match from {
            LlvmValTy::I64 => reg,
            LlvmValTy::I8 => {
                let dst = self.fresh("zext");
                let _ = writeln!(self.body, "  {dst} = zext i8 {reg} to i64");
                dst
            }
            LlvmValTy::F64 => {
                let dst = self.fresh("f2i");
                let _ = writeln!(self.body, "  {dst} = bitcast double {reg} to i64");
                dst
            }
            LlvmValTy::Void => "0".to_string(),
        }
    }

    fn as_ptr(&mut self, id: ValueId) -> String {
        if let Some(slot) = self.stack_slots.get(&id) {
            return slot.llvm_name.clone();
        }
        if let Some(p) = self.ptr_regs.get(&id) {
            return p.clone();
        }
        let (reg, ty) = self.get_val(id);
        let i64_reg = self.coerce_to_i64_bits(reg, ty);
        let ptr_reg = self.fresh("ptr");
        let _ = writeln!(self.body, "  {ptr_reg} = inttoptr i64 {i64_reg} to ptr");
        ptr_reg
    }

    fn plan_entry_allocas(&mut self, func: &SirFunction) -> String {
        // Identify scalar-only non-escaping stack slots vs byte-array stack slots.
        let mut candidates: HashMap<ValueId, (usize, LlvmValTy)> = HashMap::new();
        let mut val_tys: HashMap<ValueId, LlvmValTy> = HashMap::new();
        for p in &func.params {
            val_tys.insert(p.id, LlvmValTy::from_sir(&p.ty));
        }
        for b in &func.blocks {
            for inst in &b.instructions {
                val_tys.insert(inst.result, LlvmValTy::from_sir(&inst.ty));
                if let Op::Alloc {
                    domain: MemoryDomain::Stack,
                    ty,
                } = &inst.op
                {
                    let class_name = extract_class_name(&inst.ty, ty);
                    let raw_size = class_name
                        .and_then(|n| self.sir_module.class_sizes.get(n))
                        .copied()
                        .unwrap_or(8)
                        .max(8);
                    let alloc_size = (raw_size + 7) & !7;
                    let default_ty = match LlvmValTy::from_sir(ty) {
                        LlvmValTy::Void => LlvmValTy::I64,
                        other => other,
                    };
                    candidates.insert(inst.result, (alloc_size, default_ty));
                }
            }
        }

        let mut escaped_or_mixed: HashSet<ValueId> = HashSet::new();
        let mut observed_ty: HashMap<ValueId, LlvmValTy> = HashMap::new();

        let mut mark_escaped = |v: &ValueId| {
            if candidates.contains_key(v) {
                escaped_or_mixed.insert(*v);
            }
        };

        for b in &func.blocks {
            for (inst_idx, inst) in b.instructions.iter().enumerate() {
                match &inst.op {
                    Op::ConstInt(_)
                    | Op::ConstFloat(_)
                    | Op::ConstBool(_)
                    | Op::ConstString(_)
                    | Op::ConstNull
                    | Op::Alloc { .. }
                    | Op::FuncAddr { .. } => {}
                    Op::Binary { left, right, .. } => {
                        mark_escaped(left);
                        mark_escaped(right);
                    }
                    Op::Load { ptr } => {
                        if candidates.contains_key(ptr) {
                            let lty = match LlvmValTy::from_sir(&inst.ty) {
                                LlvmValTy::Void => LlvmValTy::I64,
                                other => other,
                            };
                            match observed_ty.get(ptr).copied() {
                                Some(prev) if prev != lty => mark_escaped(ptr),
                                Some(_) => {}
                                None => {
                                    observed_ty.insert(*ptr, lty);
                                }
                            }
                        }
                    }
                    Op::Store { ptr, val } => {
                        mark_escaped(val);
                        if candidates.contains_key(ptr) {
                            let vty = match val_tys.get(val).copied().unwrap_or(LlvmValTy::I64) {
                                LlvmValTy::Void => LlvmValTy::I64,
                                other => other,
                            };
                            match observed_ty.get(ptr).copied() {
                                Some(prev) if prev != vty => mark_escaped(ptr),
                                Some(_) => {}
                                None => {
                                    observed_ty.insert(*ptr, vty);
                                }
                            }
                        }
                    }
                    Op::GetField { object, .. } => mark_escaped(object),
                    Op::SetField { object, val, .. } => {
                        mark_escaped(object);
                        mark_escaped(val);
                    }
                    Op::AllocArray { len, .. } => mark_escaped(len),
                    Op::GetIndex { array, index } => {
                        mark_escaped(array);
                        mark_escaped(index);
                    }
                    Op::SetIndex { array, index, val } => {
                        mark_escaped(array);
                        mark_escaped(index);
                        mark_escaped(val);
                    }
                    Op::ArrayLength { array } => mark_escaped(array),
                    Op::Call { func_name, args } => {
                        for a in args {
                            mark_escaped(a);
                        }
                        if func_name == "syntra_concat_str_n" && !args.is_empty() {
                            let parts_name = self.fresh("concat_parts");
                            let lens_name = self.fresh("concat_lens");
                            self.concat_slots
                                .insert((b.id, inst_idx), (parts_name, lens_name, args.len()));
                        }
                    }
                    Op::NewObject { args, .. } => {
                        for a in args {
                            mark_escaped(a);
                        }
                    }
                    Op::Guard { cond, .. } => mark_escaped(cond),
                }
            }
            match &b.terminator {
                Terminator::Return(Some(v), _) => mark_escaped(v),
                Terminator::CondBranch { cond, .. } => mark_escaped(cond),
                _ => {}
            }
        }

        let mut entry_ir = String::new();
        // Deterministic ordering by ValueId so emitted LLVM IR is reproducible.
        let mut sorted_slots: Vec<(ValueId, usize, LlvmValTy)> = candidates
            .into_iter()
            .map(|(id, (sz, dt))| (id, sz, dt))
            .collect();
        sorted_slots.sort_by_key(|(id, _, _)| id.0);

        for (slot_id, byte_size, default_ty) in sorted_slots {
            let name = format!("%slot_{}", slot_id.0);
            let scalar_ty = if byte_size <= 8 && !escaped_or_mixed.contains(&slot_id) {
                Some(observed_ty.get(&slot_id).copied().unwrap_or(default_ty))
            } else {
                None
            };
            if let Some(sty) = scalar_ty {
                let _ = writeln!(entry_ir, "  {name} = alloca {}, align 8", sty.as_ir());
                let _ = writeln!(
                    entry_ir,
                    "  store {} {}, ptr {name}, align 8",
                    sty.as_ir(),
                    sty.zero_literal()
                );
            } else {
                let _ = writeln!(entry_ir, "  {name} = alloca [{byte_size} x i8], align 8");
                // Zero-initialize full buffer to prevent any uninitialized reads.
                let words = byte_size.div_ceil(8);
                for w in 0..words {
                    let off = w * 8;
                    if off == 0 {
                        let _ = writeln!(entry_ir, "  store i64 0, ptr {name}, align 8");
                    } else if off + 8 <= byte_size {
                        let gep = format!("%zinit_{}_{}", slot_id.0, w);
                        let _ = writeln!(
                            entry_ir,
                            "  {gep} = getelementptr i8, ptr {name}, i64 {off}"
                        );
                        let _ = writeln!(entry_ir, "  store i64 0, ptr {gep}, align 8");
                    }
                }
            }
            self.stack_slots.insert(
                slot_id,
                StackSlotPlan {
                    llvm_name: name,
                    scalar_ty,
                    byte_size,
                },
            );
        }

        let mut sorted_concats: Vec<_> = self
            .concat_slots
            .iter()
            .map(|(k, v)| (*k, v.clone()))
            .collect();
        sorted_concats.sort_by_key(|((bid, idx), _)| (bid.0, *idx));
        for (_, (parts_name, lens_name, count)) in sorted_concats {
            let _ = writeln!(entry_ir, "  {parts_name} = alloca [{count} x i64], align 8");
            let _ = writeln!(entry_ir, "  {lens_name} = alloca [{count} x i64], align 8");
        }

        entry_ir
    }

    fn emit_function(mut self, func: &SirFunction) -> String {
        let is_main = func.name == "main";
        let fn_ret_ty = if is_main {
            LlvmValTy::I64
        } else {
            LlvmValTy::from_sir(&func.return_type)
        };
        let linkage = if is_main { "" } else { "internal " };
        let sym = llvm_symbol(&func.name);
        let ret_ir = if is_main { "i32" } else { fn_ret_ty.as_ir() };

        let mut params_ir = Vec::with_capacity(func.params.len());
        for p in &func.params {
            let pty = match LlvmValTy::from_sir(&p.ty) {
                LlvmValTy::Void => LlvmValTy::I64,
                other => other,
            };
            let reg = format!("%p_{}", p.id.0);
            self.val_regs.insert(p.id, (reg.clone(), pty));
            params_ir.push(format!("{} {reg}", pty.as_ir()));
        }

        let entry_allocas = self.plan_entry_allocas(func);

        let mut header = String::new();
        let _ = writeln!(
            header,
            "define {linkage}{ret_ir} {sym}({}) #0 {{",
            params_ir.join(", ")
        );
        let _ = writeln!(header, "llvm_entry:");
        header.push_str(&entry_allocas);
        let _ = writeln!(header, "  br label %bb{}", func.entry_block.0);

        // Emit entry_block first, followed by remaining blocks in order.
        let mut ordered_blocks: Vec<&syntra_sir::ir::BasicBlock> =
            Vec::with_capacity(func.blocks.len());
        if let Some(eb) = func.blocks.iter().find(|b| b.id == func.entry_block) {
            ordered_blocks.push(eb);
        }
        for b in &func.blocks {
            if b.id != func.entry_block {
                ordered_blocks.push(b);
            }
        }

        for block in ordered_blocks {
            let _ = writeln!(self.body, "bb{}:", block.id.0);
            let mut inst_idx = 0usize;
            while inst_idx < block.instructions.len() {
                let inst = &block.instructions[inst_idx];

                // Peephole fusion matching Cranelift backend:
                //   syntra_clear_error() ; (SetIndex | syntra_array_push) ; syntra_has_error()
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
                    let err_ret_ty = match LlvmValTy::from_sir(&err_inst.ty) {
                        LlvmValTy::Void => LlvmValTy::I64,
                        other => other,
                    };

                    match &mid_inst.op {
                        Op::SetIndex { array, index, val } => {
                            let arr_ptr = self.as_ptr(*array);
                            let (idx_r, idx_t) = self.get_val(*index);
                            let idx_i64 = self.coerce_to_i64_bits(idx_r, idx_t);
                            let (val_r, val_t) = self.get_val(*val);
                            let val_i64 = self.coerce_to_i64_bits(val_r, val_t);

                            let len_lbl = self.fresh_label("setidx_len");
                            let fast_lbl = self.fresh_label("setidx_fast");
                            let store_lbl = self.fresh_label("setidx_store");
                            let slow_lbl = self.fresh_label("setidx_slow");
                            let merge_lbl = self.fresh_label("setidx_merge");

                            let is_null = self.fresh("isnull");
                            let _ =
                                writeln!(self.body, "  {is_null} = icmp eq ptr {arr_ptr}, null");
                            let _ = writeln!(
                                self.body,
                                "  br i1 {is_null}, label %{slow_lbl}, label %{len_lbl}, !prof !0"
                            );

                            let _ = writeln!(self.body, "{len_lbl}:");
                            let len_val = self.fresh("len");
                            let in_b = self.fresh("inb");
                            let _ = writeln!(
                                self.body,
                                "  {len_val} = load i64, ptr {arr_ptr}, align 8"
                            );
                            let _ =
                                writeln!(self.body, "  {in_b} = icmp ult i64 {idx_i64}, {len_val}");
                            let _ = writeln!(
                                self.body,
                                "  br i1 {in_b}, label %{fast_lbl}, label %{slow_lbl}, !prof !1"
                            );

                            let _ = writeln!(self.body, "{fast_lbl}:");
                            let elems_slot = self.fresh("elemsp");
                            let elems_ptr = self.fresh("eptr");
                            let elems_null = self.fresh("enull");
                            let _ = writeln!(
                                self.body,
                                "  {elems_slot} = getelementptr i8, ptr {arr_ptr}, i64 16"
                            );
                            let _ = writeln!(
                                self.body,
                                "  {elems_ptr} = load ptr, ptr {elems_slot}, align 8"
                            );
                            let _ = writeln!(
                                self.body,
                                "  {elems_null} = icmp eq ptr {elems_ptr}, null"
                            );
                            let _ = writeln!(
                                self.body,
                                "  br i1 {elems_null}, label %{slow_lbl}, label %{store_lbl}, !prof !0"
                            );

                            let _ = writeln!(self.body, "{store_lbl}:");
                            let target_ptr = self.fresh("tptr");
                            let _ = writeln!(
                                self.body,
                                "  {target_ptr} = getelementptr i64, ptr {elems_ptr}, i64 {idx_i64}"
                            );
                            let _ = writeln!(
                                self.body,
                                "  store i64 {val_i64}, ptr {target_ptr}, align 8"
                            );
                            let _ = writeln!(self.body, "  br label %{merge_lbl}");

                            let _ = writeln!(self.body, "{slow_lbl}:");
                            let clr =
                                self.ensure_extern(runtime_fn_signature("syntra_clear_error", 0));
                            let set =
                                self.ensure_extern(runtime_fn_signature("syntra_array_set", 3));
                            let herr =
                                self.ensure_extern(runtime_fn_signature("syntra_has_error", 0));
                            let _ = writeln!(self.body, "  call void {clr}()");
                            let _ = writeln!(
                                self.body,
                                "  call void {set}(ptr {arr_ptr}, i64 {idx_i64}, i64 {val_i64})"
                            );
                            let raw_err = self.fresh("serr");
                            let _ = writeln!(self.body, "  {raw_err} = call i64 {herr}()");
                            let slow_err = self.coerce_val(raw_err, LlvmValTy::I64, err_ret_ty);
                            let _ = writeln!(self.body, "  br label %{merge_lbl}");

                            let _ = writeln!(self.body, "{merge_lbl}:");
                            let err_phi = self.fresh("errphi");
                            let _ = writeln!(
                                self.body,
                                "  {err_phi} = phi {} [ 0, %{store_lbl} ], [ {slow_err}, %{slow_lbl} ]",
                                err_ret_ty.as_ir()
                            );
                            self.val_regs
                                .insert(inst.result, ("0".to_string(), LlvmValTy::I64));
                            self.val_regs
                                .insert(mid_inst.result, ("0".to_string(), LlvmValTy::I64));
                            self.val_regs.insert(err_inst.result, (err_phi, err_ret_ty));
                            inst_idx += 3;
                            continue;
                        }
                        Op::Call { func_name, args }
                            if func_name == "syntra_array_push" && args.len() == 2 =>
                        {
                            let arr_ptr = self.as_ptr(args[0]);
                            let (val_r, val_t) = self.get_val(args[1]);
                            let val_i64 = self.coerce_to_i64_bits(val_r, val_t);

                            let cap_lbl = self.fresh_label("push_cap");
                            let elems_lbl = self.fresh_label("push_elems");
                            let fast_lbl = self.fresh_label("push_fast");
                            let slow_lbl = self.fresh_label("push_slow");
                            let merge_lbl = self.fresh_label("push_merge");

                            let is_null = self.fresh("isnull");
                            let _ =
                                writeln!(self.body, "  {is_null} = icmp eq ptr {arr_ptr}, null");
                            let _ = writeln!(
                                self.body,
                                "  br i1 {is_null}, label %{slow_lbl}, label %{cap_lbl}, !prof !0"
                            );

                            let _ = writeln!(self.body, "{cap_lbl}:");
                            let len_val = self.fresh("len");
                            let cap_slot = self.fresh("capp");
                            let cap_val = self.fresh("cap");
                            let has_room = self.fresh("room");
                            let _ = writeln!(
                                self.body,
                                "  {len_val} = load i64, ptr {arr_ptr}, align 8"
                            );
                            let _ = writeln!(
                                self.body,
                                "  {cap_slot} = getelementptr i8, ptr {arr_ptr}, i64 8"
                            );
                            let _ = writeln!(
                                self.body,
                                "  {cap_val} = load i64, ptr {cap_slot}, align 8"
                            );
                            let _ = writeln!(
                                self.body,
                                "  {has_room} = icmp ult i64 {len_val}, {cap_val}"
                            );
                            let _ = writeln!(
                                self.body,
                                "  br i1 {has_room}, label %{elems_lbl}, label %{slow_lbl}, !prof !1"
                            );

                            let _ = writeln!(self.body, "{elems_lbl}:");
                            let elems_slot = self.fresh("elemsp");
                            let elems_ptr = self.fresh("eptr");
                            let elems_null = self.fresh("enull");
                            let _ = writeln!(
                                self.body,
                                "  {elems_slot} = getelementptr i8, ptr {arr_ptr}, i64 16"
                            );
                            let _ = writeln!(
                                self.body,
                                "  {elems_ptr} = load ptr, ptr {elems_slot}, align 8"
                            );
                            let _ = writeln!(
                                self.body,
                                "  {elems_null} = icmp eq ptr {elems_ptr}, null"
                            );
                            let _ = writeln!(
                                self.body,
                                "  br i1 {elems_null}, label %{slow_lbl}, label %{fast_lbl}, !prof !0"
                            );

                            let _ = writeln!(self.body, "{fast_lbl}:");
                            let dst_ptr = self.fresh("dptr");
                            let new_len = self.fresh("nlen");
                            let _ = writeln!(
                                self.body,
                                "  {dst_ptr} = getelementptr i64, ptr {elems_ptr}, i64 {len_val}"
                            );
                            let _ = writeln!(
                                self.body,
                                "  store i64 {val_i64}, ptr {dst_ptr}, align 8"
                            );
                            let _ = writeln!(self.body, "  {new_len} = add i64 {len_val}, 1");
                            let _ = writeln!(
                                self.body,
                                "  store i64 {new_len}, ptr {arr_ptr}, align 8"
                            );
                            let _ = writeln!(self.body, "  br label %{merge_lbl}");

                            let _ = writeln!(self.body, "{slow_lbl}:");
                            let clr =
                                self.ensure_extern(runtime_fn_signature("syntra_clear_error", 0));
                            let push =
                                self.ensure_extern(runtime_fn_signature("syntra_array_push", 2));
                            let herr =
                                self.ensure_extern(runtime_fn_signature("syntra_has_error", 0));
                            let _ = writeln!(self.body, "  call void {clr}()");
                            let slow_len = self.fresh("slen");
                            let _ = writeln!(
                                self.body,
                                "  {slow_len} = call i64 {push}(ptr {arr_ptr}, i64 {val_i64})"
                            );
                            let raw_err = self.fresh("serr");
                            let _ = writeln!(self.body, "  {raw_err} = call i64 {herr}()");
                            let slow_err = self.coerce_val(raw_err, LlvmValTy::I64, err_ret_ty);
                            let _ = writeln!(self.body, "  br label %{merge_lbl}");

                            let _ = writeln!(self.body, "{merge_lbl}:");
                            let len_phi = self.fresh("lenphi");
                            let err_phi = self.fresh("errphi");
                            let _ = writeln!(
                                self.body,
                                "  {len_phi} = phi i64 [ {new_len}, %{fast_lbl} ], [ {slow_len}, %{slow_lbl} ]"
                            );
                            let _ = writeln!(
                                self.body,
                                "  {err_phi} = phi {} [ 0, %{fast_lbl} ], [ {slow_err}, %{slow_lbl} ]",
                                err_ret_ty.as_ir()
                            );
                            self.val_regs
                                .insert(inst.result, ("0".to_string(), LlvmValTy::I64));
                            self.val_regs
                                .insert(mid_inst.result, (len_phi, LlvmValTy::I64));
                            self.val_regs.insert(err_inst.result, (err_phi, err_ret_ty));
                            inst_idx += 3;
                            continue;
                        }
                        _ => {}
                    }
                }

                let (res_reg, res_ty) = self.emit_instruction(block.id, inst_idx, inst);
                self.val_regs.insert(inst.result, (res_reg, res_ty));
                inst_idx += 1;
            }

            // Terminator
            match &block.terminator {
                Terminator::Return(val_opt, _) => {
                    if is_main {
                        if let Some(v) = val_opt {
                            let (r, t) = self.get_val(*v);
                            let i64_r = self.coerce_to_i64_bits(r, t);
                            let ret32 = self.fresh("mret");
                            let _ = writeln!(self.body, "  {ret32} = trunc i64 {i64_r} to i32");
                            let _ = writeln!(self.body, "  ret i32 {ret32}");
                        } else {
                            let _ = writeln!(self.body, "  ret i32 0");
                        }
                    } else if fn_ret_ty == LlvmValTy::Void {
                        let _ = writeln!(self.body, "  ret void");
                    } else if let Some(v) = val_opt {
                        let (r, t) = self.get_val(*v);
                        let coerced = self.coerce_val(r, t, fn_ret_ty);
                        let _ = writeln!(self.body, "  ret {} {coerced}", fn_ret_ty.as_ir());
                    } else {
                        let _ = writeln!(
                            self.body,
                            "  ret {} {}",
                            fn_ret_ty.as_ir(),
                            fn_ret_ty.zero_literal()
                        );
                    }
                }
                Terminator::Branch(target, _, _) => {
                    let _ = writeln!(self.body, "  br label %bb{}", target.0);
                }
                Terminator::CondBranch {
                    cond,
                    then_block,
                    else_block,
                    ..
                } => {
                    let (cr, ct) = self.get_val(*cond);
                    let cond_i1 = self.fresh("cond");
                    let _ = writeln!(self.body, "  {cond_i1} = icmp ne {} {cr}, 0", ct.as_ir());
                    let _ = writeln!(
                        self.body,
                        "  br i1 {cond_i1}, label %bb{}, label %bb{}",
                        then_block.0, else_block.0
                    );
                }
            }
        }

        header.push_str(&self.body);
        header.push_str("}\n\n");
        header
    }

    fn emit_instruction(
        &mut self,
        block_id: BlockId,
        inst_idx: usize,
        inst: &syntra_sir::ir::Instruction,
    ) -> (String, LlvmValTy) {
        match &inst.op {
            Op::ConstInt(i) => (i.to_string(), LlvmValTy::I64),
            Op::ConstFloat(f) => (format_llvm_f64(*f), LlvmValTy::F64),
            Op::ConstBool(b) => ((if *b { "1" } else { "0" }).to_string(), LlvmValTy::I8),
            Op::ConstNull => ("0".to_string(), LlvmValTy::I64),
            Op::ConstString(s) => {
                let encoded_len = (s.len() as i64) | if s.is_ascii() { 1i64 << 62 } else { 0 };
                self.const_str_lens.insert(inst.result, encoded_len);
                let (sym, _) = &self.string_globals[s];
                self.ptr_regs.insert(inst.result, sym.clone());
                let dst = self.fresh("str");
                let _ = writeln!(self.body, "  {dst} = ptrtoint ptr {sym} to i64");
                (dst, LlvmValTy::I64)
            }
            Op::Binary { op, left, right } => {
                let (lr, lt) = self.get_val(*left);
                let (rr, rt) = self.get_val(*right);
                let is_float = lt == LlvmValTy::F64 || rt == LlvmValTy::F64;
                if is_float {
                    let lf = self.coerce_val(lr, lt, LlvmValTy::F64);
                    let rf = self.coerce_val(rr, rt, LlvmValTy::F64);
                    match op {
                        BinaryOp::Add => {
                            let d = self.fresh("fadd");
                            let _ = writeln!(self.body, "  {d} = fadd double {lf}, {rf}");
                            (d, LlvmValTy::F64)
                        }
                        BinaryOp::Sub => {
                            let d = self.fresh("fsub");
                            let _ = writeln!(self.body, "  {d} = fsub double {lf}, {rf}");
                            (d, LlvmValTy::F64)
                        }
                        BinaryOp::Mul => {
                            let d = self.fresh("fmul");
                            let _ = writeln!(self.body, "  {d} = fmul double {lf}, {rf}");
                            (d, LlvmValTy::F64)
                        }
                        BinaryOp::Div => {
                            let d = self.fresh("fdiv");
                            let _ = writeln!(self.body, "  {d} = fdiv double {lf}, {rf}");
                            (d, LlvmValTy::F64)
                        }
                        BinaryOp::EqualEqual
                        | BinaryOp::NotEqual
                        | BinaryOp::Less
                        | BinaryOp::LessEqual
                        | BinaryOp::Greater
                        | BinaryOp::GreaterEqual => {
                            let pred = match op {
                                BinaryOp::EqualEqual => "oeq",
                                BinaryOp::NotEqual => "une",
                                BinaryOp::Less => "olt",
                                BinaryOp::LessEqual => "ole",
                                BinaryOp::Greater => "ogt",
                                BinaryOp::GreaterEqual => "oge",
                                _ => unreachable!(),
                            };
                            let c = self.fresh("fcmp");
                            let d = self.fresh("fcmp8");
                            let _ = writeln!(self.body, "  {c} = fcmp {pred} double {lf}, {rf}");
                            let _ = writeln!(self.body, "  {d} = zext i1 {c} to i8");
                            (d, LlvmValTy::I8)
                        }
                        _ => ("0".to_string(), LlvmValTy::I64),
                    }
                } else {
                    let op_ty = if lt == LlvmValTy::I8 && rt == LlvmValTy::I8 {
                        LlvmValTy::I8
                    } else {
                        LlvmValTy::I64
                    };
                    let lv = self.coerce_val(lr, lt, op_ty);
                    let rv = self.coerce_val(rr, rt, op_ty);
                    let ty_s = op_ty.as_ir();
                    match op {
                        BinaryOp::Add => {
                            let d = self.fresh("add");
                            let _ = writeln!(self.body, "  {d} = add {ty_s} {lv}, {rv}");
                            (d, op_ty)
                        }
                        BinaryOp::Sub => {
                            let d = self.fresh("sub");
                            let _ = writeln!(self.body, "  {d} = sub {ty_s} {lv}, {rv}");
                            (d, op_ty)
                        }
                        BinaryOp::Mul => {
                            let d = self.fresh("mul");
                            let _ = writeln!(self.body, "  {d} = mul {ty_s} {lv}, {rv}");
                            (d, op_ty)
                        }
                        BinaryOp::Div => {
                            let l64 = self.coerce_val(lv, op_ty, LlvmValTy::I64);
                            let r64 = self.coerce_val(rv, op_ty, LlvmValTy::I64);
                            let f = self.ensure_extern(runtime_fn_signature("syntra_int_div", 2));
                            let d = self.fresh("div");
                            let _ =
                                writeln!(self.body, "  {d} = call i64 {f}(i64 {l64}, i64 {r64})");
                            (d, LlvmValTy::I64)
                        }
                        BinaryOp::Mod => {
                            let l64 = self.coerce_val(lv, op_ty, LlvmValTy::I64);
                            let r64 = self.coerce_val(rv, op_ty, LlvmValTy::I64);
                            let f = self.ensure_extern(runtime_fn_signature("syntra_int_rem", 2));
                            let d = self.fresh("rem");
                            let _ =
                                writeln!(self.body, "  {d} = call i64 {f}(i64 {l64}, i64 {r64})");
                            (d, LlvmValTy::I64)
                        }
                        BinaryOp::EqualEqual
                        | BinaryOp::NotEqual
                        | BinaryOp::Less
                        | BinaryOp::LessEqual
                        | BinaryOp::Greater
                        | BinaryOp::GreaterEqual => {
                            let pred = match op {
                                BinaryOp::EqualEqual => "eq",
                                BinaryOp::NotEqual => "ne",
                                BinaryOp::Less => "slt",
                                BinaryOp::LessEqual => "sle",
                                BinaryOp::Greater => "sgt",
                                BinaryOp::GreaterEqual => "sge",
                                _ => unreachable!(),
                            };
                            let c = self.fresh("icmp");
                            let d = self.fresh("icmp8");
                            let _ = writeln!(self.body, "  {c} = icmp {pred} {ty_s} {lv}, {rv}");
                            let _ = writeln!(self.body, "  {d} = zext i1 {c} to i8");
                            (d, LlvmValTy::I8)
                        }
                        BinaryOp::And | BinaryOp::BitwiseAnd => {
                            let d = self.fresh("and");
                            let _ = writeln!(self.body, "  {d} = and {ty_s} {lv}, {rv}");
                            (d, op_ty)
                        }
                        BinaryOp::Or | BinaryOp::BitwiseOr => {
                            let d = self.fresh("or");
                            let _ = writeln!(self.body, "  {d} = or {ty_s} {lv}, {rv}");
                            (d, op_ty)
                        }
                        BinaryOp::BitwiseXor => {
                            let d = self.fresh("xor");
                            let _ = writeln!(self.body, "  {d} = xor {ty_s} {lv}, {rv}");
                            (d, op_ty)
                        }
                        BinaryOp::Shl => {
                            // Mask shift count to prevent LLVM poison/UB on shift >= width.
                            let mask = if op_ty == LlvmValTy::I8 { 7 } else { 63 };
                            let m = self.fresh("shlm");
                            let d = self.fresh("shl");
                            let _ = writeln!(self.body, "  {m} = and {ty_s} {rv}, {mask}");
                            let _ = writeln!(self.body, "  {d} = shl {ty_s} {lv}, {m}");
                            (d, op_ty)
                        }
                        BinaryOp::Shr => {
                            let mask = if op_ty == LlvmValTy::I8 { 7 } else { 63 };
                            let m = self.fresh("shrm");
                            let d = self.fresh("shr");
                            let _ = writeln!(self.body, "  {m} = and {ty_s} {rv}, {mask}");
                            let _ = writeln!(self.body, "  {d} = lshr {ty_s} {lv}, {m}");
                            (d, op_ty)
                        }
                    }
                }
            }
            Op::Alloc { domain, ty } => {
                if *domain == MemoryDomain::Stack {
                    if let Some(plan) = self.stack_slots.get(&inst.result).cloned() {
                        if let Some(sty) = plan.scalar_ty {
                            let _ = writeln!(
                                self.body,
                                "  store {} {}, ptr {}, align 8",
                                sty.as_ir(),
                                sty.zero_literal(),
                                plan.llvm_name
                            );
                            return ("0".to_string(), LlvmValTy::I64);
                        }
                        // Zero-initialize full stack object on every execution so loop-reused
                        // stack-promoted instances never observe stale fields; LLVM DSE elides
                        // any zero store overwritten by constructor field stores.
                        let words = plan.byte_size / 8;
                        for w in 0..words {
                            let off = w * 8;
                            if off == 0 {
                                let _ = writeln!(
                                    self.body,
                                    "  store i64 0, ptr {}, align 8",
                                    plan.llvm_name
                                );
                            } else {
                                let gep = self.fresh("sz");
                                let _ = writeln!(
                                    self.body,
                                    "  {gep} = getelementptr i8, ptr {}, i64 {off}",
                                    plan.llvm_name
                                );
                                let _ = writeln!(self.body, "  store i64 0, ptr {gep}, align 8");
                            }
                        }
                        let dst = self.fresh("saddr");
                        let _ = writeln!(
                            self.body,
                            "  {dst} = ptrtoint ptr {} to i64",
                            plan.llvm_name
                        );
                        return (dst, LlvmValTy::I64);
                    }
                }
                let class_name = extract_class_name(&inst.ty, ty);
                let alloc_size = class_name
                    .and_then(|n| self.sir_module.class_sizes.get(n))
                    .copied()
                    .unwrap_or(8)
                    .max(64) as i64;
                let f = self.ensure_extern(runtime_fn_signature("syntra_alloc", 1));
                let dp = self.fresh("allocp");
                let d = self.fresh("alloc");
                let _ = writeln!(self.body, "  {dp} = call ptr {f}(i64 {alloc_size})");
                let _ = writeln!(self.body, "  {d} = ptrtoint ptr {dp} to i64");
                self.ptr_regs.insert(inst.result, dp);
                (d, LlvmValTy::I64)
            }
            Op::NewObject { class_name, .. } => {
                let alloc_size = self
                    .sir_module
                    .class_sizes
                    .get(class_name)
                    .copied()
                    .unwrap_or(64)
                    .max(64) as i64;
                let f = self.ensure_extern(runtime_fn_signature("syntra_alloc", 1));
                let dp = self.fresh("newobjp");
                let d = self.fresh("newobj");
                let _ = writeln!(self.body, "  {dp} = call ptr {f}(i64 {alloc_size})");
                let _ = writeln!(self.body, "  {d} = ptrtoint ptr {dp} to i64");
                self.ptr_regs.insert(inst.result, dp);
                (d, LlvmValTy::I64)
            }
            Op::Load { ptr } => {
                let load_ty = match LlvmValTy::from_sir(&inst.ty) {
                    LlvmValTy::Void => LlvmValTy::I64,
                    other => other,
                };
                if let Some(plan) = self.stack_slots.get(ptr).cloned() {
                    if let Some(sty) = plan.scalar_ty {
                        let raw = self.fresh("ld");
                        let _ = writeln!(
                            self.body,
                            "  {raw} = load {}, ptr {}, align 8",
                            sty.as_ir(),
                            plan.llvm_name
                        );
                        let res = self.coerce_val(raw, sty, load_ty);
                        return (res, load_ty);
                    }
                }
                let p = self.as_ptr(*ptr);
                let d = self.fresh("ld");
                let align = if load_ty == LlvmValTy::I8 { 1 } else { 8 };
                let _ = writeln!(
                    self.body,
                    "  {d} = load {}, ptr {p}, align {align}",
                    load_ty.as_ir()
                );
                (d, load_ty)
            }
            Op::Store { ptr, val } => {
                let (vr, vt) = self.get_val(*val);
                if let Some(plan) = self.stack_slots.get(ptr).cloned() {
                    if let Some(sty) = plan.scalar_ty {
                        let coerced = self.coerce_val(vr, vt, sty);
                        let _ = writeln!(
                            self.body,
                            "  store {} {coerced}, ptr {}, align 8",
                            sty.as_ir(),
                            plan.llvm_name
                        );
                        return ("0".to_string(), LlvmValTy::I64);
                    }
                }
                let p = self.as_ptr(*ptr);
                let store_ty = match vt {
                    LlvmValTy::Void => LlvmValTy::I64,
                    other => other,
                };
                let coerced = self.coerce_val(vr, vt, store_ty);
                let align = if store_ty == LlvmValTy::I8 { 1 } else { 8 };
                let _ = writeln!(
                    self.body,
                    "  store {} {coerced}, ptr {p}, align {align}",
                    store_ty.as_ir()
                );
                ("0".to_string(), LlvmValTy::I64)
            }
            Op::GetField { object, offset, .. } => {
                let p = self.as_ptr(*object);
                let field_ty = match LlvmValTy::from_sir(&inst.ty) {
                    LlvmValTy::Void => LlvmValTy::I64,
                    other => other,
                };
                let fp = if *offset == 0 {
                    p
                } else {
                    let g = self.fresh("gf");
                    let _ = writeln!(self.body, "  {g} = getelementptr i8, ptr {p}, i64 {offset}");
                    g
                };
                let d = self.fresh("fval");
                let align = if *offset % 8 == 0 && field_ty != LlvmValTy::I8 {
                    8
                } else {
                    1
                };
                let _ = writeln!(
                    self.body,
                    "  {d} = load {}, ptr {fp}, align {align}",
                    field_ty.as_ir()
                );
                (d, field_ty)
            }
            Op::SetField {
                object,
                offset,
                val,
                ..
            } => {
                let p = self.as_ptr(*object);
                let (vr, vt) = self.get_val(*val);
                let store_ty = match vt {
                    LlvmValTy::Void => LlvmValTy::I64,
                    other => other,
                };
                let coerced = self.coerce_val(vr, vt, store_ty);
                let fp = if *offset == 0 {
                    p
                } else {
                    let g = self.fresh("sf");
                    let _ = writeln!(self.body, "  {g} = getelementptr i8, ptr {p}, i64 {offset}");
                    g
                };
                let align = if *offset % 8 == 0 && store_ty != LlvmValTy::I8 {
                    8
                } else {
                    1
                };
                let _ = writeln!(
                    self.body,
                    "  store {} {coerced}, ptr {fp}, align {align}",
                    store_ty.as_ir()
                );
                ("0".to_string(), LlvmValTy::I64)
            }
            Op::AllocArray { len, .. } => {
                let (lr, lt) = self.get_val(*len);
                let len_i64 = self.coerce_to_i64_bits(lr, lt);
                let f = self.ensure_extern(runtime_fn_signature("syntra_alloc_array", 1));
                let dp = self.fresh("arrp");
                let d = self.fresh("arr");
                let _ = writeln!(self.body, "  {dp} = call ptr {f}(i64 {len_i64})");
                let _ = writeln!(self.body, "  {d} = ptrtoint ptr {dp} to i64");
                self.ptr_regs.insert(inst.result, dp);
                (d, LlvmValTy::I64)
            }
            Op::ArrayLength { array } => {
                let ap = self.as_ptr(*array);
                let non_null = self.fresh_label("alen_ok");
                let null_lbl = self.fresh_label("alen_null");
                let merge_lbl = self.fresh_label("alen_m");
                let is_null = self.fresh("anull");
                let _ = writeln!(self.body, "  {is_null} = icmp eq ptr {ap}, null");
                let _ = writeln!(
                    self.body,
                    "  br i1 {is_null}, label %{null_lbl}, label %{non_null}, !prof !0"
                );
                let _ = writeln!(self.body, "{non_null}:");
                let lv = self.fresh("lv");
                let _ = writeln!(self.body, "  {lv} = load i64, ptr {ap}, align 8");
                let _ = writeln!(self.body, "  br label %{merge_lbl}");
                let _ = writeln!(self.body, "{null_lbl}:");
                let _ = writeln!(self.body, "  br label %{merge_lbl}");
                let _ = writeln!(self.body, "{merge_lbl}:");
                let phi = self.fresh("alen");
                let _ = writeln!(
                    self.body,
                    "  {phi} = phi i64 [ {lv}, %{non_null} ], [ 0, %{null_lbl} ]"
                );
                (phi, LlvmValTy::I64)
            }
            Op::GetIndex { array, index } => {
                let ap = self.as_ptr(*array);
                let (ir, it) = self.get_val(*index);
                let idx_i64 = self.coerce_to_i64_bits(ir, it);
                let res_ty = match LlvmValTy::from_sir(&inst.ty) {
                    LlvmValTy::Void => LlvmValTy::I64,
                    other => other,
                };

                let len_lbl = self.fresh_label("gidx_len");
                let elems_lbl = self.fresh_label("gidx_elems");
                let load_lbl = self.fresh_label("gidx_load");
                let oob_lbl = self.fresh_label("gidx_oob");
                let merge_lbl = self.fresh_label("gidx_m");

                let is_null = self.fresh("anull");
                let _ = writeln!(self.body, "  {is_null} = icmp eq ptr {ap}, null");
                let _ = writeln!(
                    self.body,
                    "  br i1 {is_null}, label %{oob_lbl}, label %{len_lbl}, !prof !0"
                );

                let _ = writeln!(self.body, "{len_lbl}:");
                let len_v = self.fresh("len");
                let in_b = self.fresh("inb");
                let _ = writeln!(self.body, "  {len_v} = load i64, ptr {ap}, align 8");
                let _ = writeln!(self.body, "  {in_b} = icmp ult i64 {idx_i64}, {len_v}");
                let _ = writeln!(
                    self.body,
                    "  br i1 {in_b}, label %{elems_lbl}, label %{oob_lbl}, !prof !1"
                );

                let _ = writeln!(self.body, "{elems_lbl}:");
                let eslot = self.fresh("eslot");
                let eptr = self.fresh("eptr");
                let enull = self.fresh("enull");
                let _ = writeln!(self.body, "  {eslot} = getelementptr i8, ptr {ap}, i64 16");
                let _ = writeln!(self.body, "  {eptr} = load ptr, ptr {eslot}, align 8");
                let _ = writeln!(self.body, "  {enull} = icmp eq ptr {eptr}, null");
                let _ = writeln!(
                    self.body,
                    "  br i1 {enull}, label %{oob_lbl}, label %{load_lbl}, !prof !0"
                );

                let _ = writeln!(self.body, "{load_lbl}:");
                let cell = self.fresh("cell");
                let _ = writeln!(
                    self.body,
                    "  {cell} = getelementptr i64, ptr {eptr}, i64 {idx_i64}"
                );
                let loaded = match res_ty {
                    LlvmValTy::F64 => {
                        let d = self.fresh("fval");
                        let _ = writeln!(self.body, "  {d} = load double, ptr {cell}, align 8");
                        d
                    }
                    LlvmValTy::I8 => {
                        let raw = self.fresh("ival");
                        let d = self.fresh("bval");
                        let _ = writeln!(self.body, "  {raw} = load i64, ptr {cell}, align 8");
                        let _ = writeln!(self.body, "  {d} = trunc i64 {raw} to i8");
                        d
                    }
                    _ => {
                        let d = self.fresh("ival");
                        let _ = writeln!(self.body, "  {d} = load i64, ptr {cell}, align 8");
                        d
                    }
                };
                let _ = writeln!(self.body, "  br label %{merge_lbl}");

                let _ = writeln!(self.body, "{oob_lbl}:");
                let _ = writeln!(self.body, "  br label %{merge_lbl}");

                let _ = writeln!(self.body, "{merge_lbl}:");
                let phi = self.fresh("gidx");
                let _ = writeln!(
                    self.body,
                    "  {phi} = phi {} [ {loaded}, %{load_lbl} ], [ {}, %{oob_lbl} ]",
                    res_ty.as_ir(),
                    res_ty.zero_literal()
                );
                (phi, res_ty)
            }
            Op::SetIndex { array, index, val } => {
                let ap = self.as_ptr(*array);
                let (ir, it) = self.get_val(*index);
                let idx_i64 = self.coerce_to_i64_bits(ir, it);
                let (vr, vt) = self.get_val(*val);
                let val_i64 = self.coerce_to_i64_bits(vr, vt);

                let len_lbl = self.fresh_label("sidx_len");
                let fast_lbl = self.fresh_label("sidx_fast");
                let store_lbl = self.fresh_label("sidx_store");
                let slow_lbl = self.fresh_label("sidx_slow");
                let merge_lbl = self.fresh_label("sidx_m");

                let is_null = self.fresh("anull");
                let _ = writeln!(self.body, "  {is_null} = icmp eq ptr {ap}, null");
                let _ = writeln!(
                    self.body,
                    "  br i1 {is_null}, label %{slow_lbl}, label %{len_lbl}, !prof !0"
                );

                let _ = writeln!(self.body, "{len_lbl}:");
                let len_v = self.fresh("len");
                let in_b = self.fresh("inb");
                let _ = writeln!(self.body, "  {len_v} = load i64, ptr {ap}, align 8");
                let _ = writeln!(self.body, "  {in_b} = icmp ult i64 {idx_i64}, {len_v}");
                let _ = writeln!(
                    self.body,
                    "  br i1 {in_b}, label %{fast_lbl}, label %{slow_lbl}, !prof !1"
                );

                let _ = writeln!(self.body, "{fast_lbl}:");
                let eslot = self.fresh("eslot");
                let eptr = self.fresh("eptr");
                let enull = self.fresh("enull");
                let _ = writeln!(self.body, "  {eslot} = getelementptr i8, ptr {ap}, i64 16");
                let _ = writeln!(self.body, "  {eptr} = load ptr, ptr {eslot}, align 8");
                let _ = writeln!(self.body, "  {enull} = icmp eq ptr {eptr}, null");
                let _ = writeln!(
                    self.body,
                    "  br i1 {enull}, label %{slow_lbl}, label %{store_lbl}, !prof !0"
                );

                let _ = writeln!(self.body, "{store_lbl}:");
                let cell = self.fresh("cell");
                let _ = writeln!(
                    self.body,
                    "  {cell} = getelementptr i64, ptr {eptr}, i64 {idx_i64}"
                );
                let _ = writeln!(self.body, "  store i64 {val_i64}, ptr {cell}, align 8");
                let _ = writeln!(self.body, "  br label %{merge_lbl}");

                let _ = writeln!(self.body, "{slow_lbl}:");
                let set = self.ensure_extern(runtime_fn_signature("syntra_array_set", 3));
                let _ = writeln!(
                    self.body,
                    "  call void {set}(ptr {ap}, i64 {idx_i64}, i64 {val_i64})"
                );
                let _ = writeln!(self.body, "  br label %{merge_lbl}");

                let _ = writeln!(self.body, "{merge_lbl}:");
                ("0".to_string(), LlvmValTy::I64)
            }
            Op::FuncAddr { func_name } => {
                let sym = if self.user_sigs.contains_key(func_name) {
                    llvm_symbol(func_name)
                } else {
                    self.ensure_extern(runtime_fn_signature(func_name, 0))
                };
                let d = self.fresh("fnaddr");
                let _ = writeln!(self.body, "  {d} = ptrtoint ptr {sym} to i64");
                (d, LlvmValTy::I64)
            }
            Op::Guard {
                cond, deopt_target, ..
            } => {
                let (cr, ct) = self.get_val(*cond);
                let c = self.fresh("guard");
                let cont = self.fresh_label("guard_ok");
                let _ = writeln!(self.body, "  {c} = icmp ne {} {cr}, 0", ct.as_ir());
                let _ = writeln!(
                    self.body,
                    "  br i1 {c}, label %{cont}, label %bb{}, !prof !1",
                    deopt_target.0
                );
                let _ = writeln!(self.body, "{cont}:");
                ("0".to_string(), LlvmValTy::I64)
            }
            Op::Call { func_name, args } => {
                // Single-pass N-part string concatenation with compile-time literal lengths.
                if func_name == "syntra_concat_str_n" && !args.is_empty() {
                    let (parts_name, lens_name, count) =
                        self.concat_slots[&(block_id, inst_idx)].clone();
                    for (i, a) in args.iter().enumerate() {
                        let (pr, pt) = self.get_val(*a);
                        let pi64 = self.coerce_to_i64_bits(pr, pt);
                        let known_len = self.const_str_lens.get(a).copied().unwrap_or(-1);
                        let pslot = self.fresh("cp");
                        let lslot = self.fresh("cl");
                        let _ = writeln!(
                            self.body,
                            "  {pslot} = getelementptr i64, ptr {parts_name}, i64 {i}"
                        );
                        let _ = writeln!(self.body, "  store i64 {pi64}, ptr {pslot}, align 8");
                        let _ = writeln!(
                            self.body,
                            "  {lslot} = getelementptr i64, ptr {lens_name}, i64 {i}"
                        );
                        let _ =
                            writeln!(self.body, "  store i64 {known_len}, ptr {lslot}, align 8");
                    }
                    let f = self.ensure_extern(runtime_fn_signature("syntra_concat_str_n", 3));
                    let dp = self.fresh("concatnp");
                    let d = self.fresh("concatn");
                    let _ = writeln!(
                        self.body,
                        "  {dp} = call ptr {f}(ptr {parts_name}, ptr {lens_name}, i64 {count})"
                    );
                    let _ = writeln!(self.body, "  {d} = ptrtoint ptr {dp} to i64");
                    self.ptr_regs.insert(inst.result, dp);
                    return (d, LlvmValTy::I64);
                }

                // Single-instruction UB-free LLVM math intrinsics (exact IEEE-754 & INT64_MIN parity)
                if func_name == "syntra_math_sqrt_f64" && args.len() == 1 {
                    let (ar, at) = self.get_val(args[0]);
                    let af = self.coerce_val(ar, at, LlvmValTy::F64);
                    self.declared_intrinsics.insert(
                        "declare double @llvm.sqrt.f64(double) nounwind willreturn memory(none)",
                    );
                    let d = self.fresh("sqrt");
                    let _ = writeln!(self.body, "  {d} = call double @llvm.sqrt.f64(double {af})");
                    return (d, LlvmValTy::F64);
                }
                if func_name == "syntra_math_abs_f64" && args.len() == 1 {
                    let (ar, at) = self.get_val(args[0]);
                    let af = self.coerce_val(ar, at, LlvmValTy::F64);
                    self.declared_intrinsics.insert(
                        "declare double @llvm.fabs.f64(double) nounwind willreturn memory(none)",
                    );
                    let d = self.fresh("fabs");
                    let _ = writeln!(self.body, "  {d} = call double @llvm.fabs.f64(double {af})");
                    return (d, LlvmValTy::F64);
                }
                if func_name == "syntra_math_min_f64" && args.len() == 2 {
                    let (a0r, a0t) = self.get_val(args[0]);
                    let a0f = self.coerce_val(a0r, a0t, LlvmValTy::F64);
                    let (a1r, a1t) = self.get_val(args[1]);
                    let a1f = self.coerce_val(a1r, a1t, LlvmValTy::F64);
                    self.declared_intrinsics.insert(
                        "declare double @llvm.minimum.f64(double, double) nounwind willreturn memory(none)",
                    );
                    let d = self.fresh("fmin");
                    let _ = writeln!(
                        self.body,
                        "  {d} = call double @llvm.minimum.f64(double {a0f}, double {a1f})"
                    );
                    return (d, LlvmValTy::F64);
                }
                if func_name == "syntra_math_max_f64" && args.len() == 2 {
                    let (a0r, a0t) = self.get_val(args[0]);
                    let a0f = self.coerce_val(a0r, a0t, LlvmValTy::F64);
                    let (a1r, a1t) = self.get_val(args[1]);
                    let a1f = self.coerce_val(a1r, a1t, LlvmValTy::F64);
                    self.declared_intrinsics.insert(
                        "declare double @llvm.maximum.f64(double, double) nounwind willreturn memory(none)",
                    );
                    let d = self.fresh("fmax");
                    let _ = writeln!(
                        self.body,
                        "  {d} = call double @llvm.maximum.f64(double {a0f}, double {a1f})"
                    );
                    return (d, LlvmValTy::F64);
                }
                if func_name == "syntra_math_abs" && args.len() == 1 {
                    let (ar, at) = self.get_val(args[0]);
                    let ai = self.coerce_to_i64_bits(ar, at);
                    self.declared_intrinsics.insert(
                        "declare i64 @llvm.abs.i64(i64, i1 immarg) nounwind willreturn memory(none)",
                    );
                    let d = self.fresh("iabs");
                    let _ = writeln!(
                        self.body,
                        "  {d} = call i64 @llvm.abs.i64(i64 {ai}, i1 false)"
                    );
                    return (d, LlvmValTy::I64);
                }
                if func_name == "syntra_math_min" && args.len() == 2 {
                    let (a0r, a0t) = self.get_val(args[0]);
                    let a0i = self.coerce_to_i64_bits(a0r, a0t);
                    let (a1r, a1t) = self.get_val(args[1]);
                    let a1i = self.coerce_to_i64_bits(a1r, a1t);
                    self.declared_intrinsics.insert(
                        "declare i64 @llvm.smin.i64(i64, i64) nounwind willreturn memory(none)",
                    );
                    let d = self.fresh("imin");
                    let _ = writeln!(
                        self.body,
                        "  {d} = call i64 @llvm.smin.i64(i64 {a0i}, i64 {a1i})"
                    );
                    return (d, LlvmValTy::I64);
                }
                if func_name == "syntra_math_max" && args.len() == 2 {
                    let (a0r, a0t) = self.get_val(args[0]);
                    let a0i = self.coerce_to_i64_bits(a0r, a0t);
                    let (a1r, a1t) = self.get_val(args[1]);
                    let a1i = self.coerce_to_i64_bits(a1r, a1t);
                    self.declared_intrinsics.insert(
                        "declare i64 @llvm.smax.i64(i64, i64) nounwind willreturn memory(none)",
                    );
                    let d = self.fresh("imax");
                    let _ = writeln!(
                        self.body,
                        "  {d} = call i64 @llvm.smax.i64(i64 {a0i}, i64 {a1i})"
                    );
                    return (d, LlvmValTy::I64);
                }

                // Standalone `syntra_array_push` fast path
                if func_name == "syntra_array_push" && args.len() == 2 {
                    let ap = self.as_ptr(args[0]);
                    let (val_r, val_t) = self.get_val(args[1]);
                    let val_i64 = self.coerce_to_i64_bits(val_r, val_t);

                    let cap_lbl = self.fresh_label("apush_cap");
                    let elems_lbl = self.fresh_label("apush_elems");
                    let fast_lbl = self.fresh_label("apush_fast");
                    let slow_lbl = self.fresh_label("apush_slow");
                    let merge_lbl = self.fresh_label("apush_m");

                    let is_null = self.fresh("isnull");
                    let _ = writeln!(self.body, "  {is_null} = icmp eq ptr {ap}, null");
                    let _ = writeln!(
                        self.body,
                        "  br i1 {is_null}, label %{slow_lbl}, label %{cap_lbl}, !prof !0"
                    );

                    let _ = writeln!(self.body, "{cap_lbl}:");
                    let len_v = self.fresh("len");
                    let cap_p = self.fresh("capp");
                    let cap_v = self.fresh("cap");
                    let room = self.fresh("room");
                    let _ = writeln!(self.body, "  {len_v} = load i64, ptr {ap}, align 8");
                    let _ = writeln!(self.body, "  {cap_p} = getelementptr i8, ptr {ap}, i64 8");
                    let _ = writeln!(self.body, "  {cap_v} = load i64, ptr {cap_p}, align 8");
                    let _ = writeln!(self.body, "  {room} = icmp ult i64 {len_v}, {cap_v}");
                    let _ = writeln!(
                        self.body,
                        "  br i1 {room}, label %{elems_lbl}, label %{slow_lbl}, !prof !1"
                    );

                    let _ = writeln!(self.body, "{elems_lbl}:");
                    let eslot = self.fresh("eslot");
                    let eptr = self.fresh("eptr");
                    let enull = self.fresh("enull");
                    let _ = writeln!(self.body, "  {eslot} = getelementptr i8, ptr {ap}, i64 16");
                    let _ = writeln!(self.body, "  {eptr} = load ptr, ptr {eslot}, align 8");
                    let _ = writeln!(self.body, "  {enull} = icmp eq ptr {eptr}, null");
                    let _ = writeln!(
                        self.body,
                        "  br i1 {enull}, label %{slow_lbl}, label %{fast_lbl}, !prof !0"
                    );

                    let _ = writeln!(self.body, "{fast_lbl}:");
                    let cell = self.fresh("cell");
                    let new_len = self.fresh("nlen");
                    let _ = writeln!(
                        self.body,
                        "  {cell} = getelementptr i64, ptr {eptr}, i64 {len_v}"
                    );
                    let _ = writeln!(self.body, "  store i64 {val_i64}, ptr {cell}, align 8");
                    let _ = writeln!(self.body, "  {new_len} = add i64 {len_v}, 1");
                    let _ = writeln!(self.body, "  store i64 {new_len}, ptr {ap}, align 8");
                    let _ = writeln!(self.body, "  br label %{merge_lbl}");

                    let _ = writeln!(self.body, "{slow_lbl}:");
                    let push = self.ensure_extern(runtime_fn_signature("syntra_array_push", 2));
                    let slen = self.fresh("slen");
                    let _ = writeln!(
                        self.body,
                        "  {slen} = call i64 {push}(ptr {ap}, i64 {val_i64})"
                    );
                    let _ = writeln!(self.body, "  br label %{merge_lbl}");

                    let _ = writeln!(self.body, "{merge_lbl}:");
                    let phi = self.fresh("apush");
                    let _ = writeln!(
                        self.body,
                        "  {phi} = phi i64 [ {new_len}, %{fast_lbl} ], [ {slen}, %{slow_lbl} ]"
                    );
                    return (phi, LlvmValTy::I64);
                }

                // Direct user-defined Syntra function call
                if let Some((param_tys, ret_ty)) = self.user_sigs.get(func_name).cloned() {
                    let sym = llvm_symbol(func_name);
                    let mut arg_strs = Vec::with_capacity(args.len());
                    for (i, a) in args.iter().enumerate() {
                        let (ar, at) = self.get_val(*a);
                        let expected = param_tys.get(i).copied().unwrap_or(at);
                        let coerced = self.coerce_val(ar, at, expected);
                        arg_strs.push(format!("{} {coerced}", expected.as_ir()));
                    }
                    if ret_ty == LlvmValTy::Void {
                        let _ = writeln!(self.body, "  call void {sym}({})", arg_strs.join(", "));
                        return ("0".to_string(), LlvmValTy::I64);
                    }
                    let raw = self.fresh("call");
                    let _ = writeln!(
                        self.body,
                        "  {raw} = call {} {sym}({})",
                        ret_ty.as_ir(),
                        arg_strs.join(", ")
                    );
                    let expected_inst_ty = match LlvmValTy::from_sir(&inst.ty) {
                        LlvmValTy::Void => ret_ty,
                        other => other,
                    };
                    let res = self.coerce_val(raw, ret_ty, expected_inst_ty);
                    return (res, expected_inst_ty);
                }

                // External C runtime function call
                let sig = runtime_fn_signature(func_name, args.len());
                let sym = self.ensure_extern(sig.clone());
                let mut arg_strs = Vec::with_capacity(args.len());
                for (i, a) in args.iter().enumerate() {
                    let (ar, at) = self.get_val(*a);
                    let expected = sig.params.get(i).copied().unwrap_or(CAbiTy::I64);
                    match expected {
                        CAbiTy::F64 => {
                            let c = self.coerce_val(ar, at, LlvmValTy::F64);
                            arg_strs.push(format!("double {c}"));
                        }
                        CAbiTy::Ptr => {
                            let p = self.as_ptr(*a);
                            arg_strs.push(format!("ptr {p}"));
                        }
                        CAbiTy::I64 | CAbiTy::Void => {
                            let c = self.coerce_to_i64_bits(ar, at);
                            arg_strs.push(format!("i64 {c}"));
                        }
                    }
                }
                match sig.ret {
                    CAbiTy::Void => {
                        let _ = writeln!(self.body, "  call void {sym}({})", arg_strs.join(", "));
                        ("0".to_string(), LlvmValTy::I64)
                    }
                    CAbiTy::F64 => {
                        let raw = self.fresh("ccall");
                        let _ = writeln!(
                            self.body,
                            "  {raw} = call double {sym}({})",
                            arg_strs.join(", ")
                        );
                        let expected_inst_ty = match LlvmValTy::from_sir(&inst.ty) {
                            LlvmValTy::Void => LlvmValTy::F64,
                            other => other,
                        };
                        let res = self.coerce_val(raw, LlvmValTy::F64, expected_inst_ty);
                        (res, expected_inst_ty)
                    }
                    CAbiTy::Ptr => {
                        let raw = self.fresh("pcall");
                        let as_i64 = self.fresh("p2i");
                        let _ = writeln!(
                            self.body,
                            "  {raw} = call ptr {sym}({})",
                            arg_strs.join(", ")
                        );
                        let _ = writeln!(self.body, "  {as_i64} = ptrtoint ptr {raw} to i64");
                        self.ptr_regs.insert(inst.result, raw);
                        (as_i64, LlvmValTy::I64)
                    }
                    CAbiTy::I64 => {
                        let raw = self.fresh("ccall");
                        let _ = writeln!(
                            self.body,
                            "  {raw} = call i64 {sym}({})",
                            arg_strs.join(", ")
                        );
                        let expected_inst_ty = match LlvmValTy::from_sir(&inst.ty) {
                            LlvmValTy::Void => LlvmValTy::I64,
                            other => other,
                        };
                        let res = self.coerce_val(raw, LlvmValTy::I64, expected_inst_ty);
                        (res, expected_inst_ty)
                    }
                }
            }
        }
    }
}

/// Emits UB-free, bounds-checked opaque-pointer LLVM IR (`.ll`) from a `SirModule`.
pub fn emit_module_llvm_ir(sir_module: &SirModule) -> Result<String, BackendError> {
    emit_module_llvm_ir_with_options(sir_module, None, false)
}

pub(crate) fn native_clang_cpu_flag() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "-mcpu=native"
    } else {
        "-march=native"
    }
}

fn detect_native_target_cpu() -> Option<&'static str> {
    static NATIVE_CPU: OnceLock<Option<String>> = OnceLock::new();
    NATIVE_CPU
        .get_or_init(|| {
            let out = Command::new("clang")
                .arg("-###")
                .arg(native_clang_cpu_flag())
                .arg("-c")
                .arg("-x")
                .arg("c")
                .arg(if cfg!(windows) { "NUL" } else { "/dev/null" })
                .output()
                .ok()?;
            let stderr = String::from_utf8_lossy(&out.stderr);
            let mut tokens = stderr.split_whitespace();
            while let Some(tok) = tokens.next() {
                if tok.trim_matches('"') == "-target-cpu" {
                    if let Some(next_tok) = tokens.next() {
                        let cpu = next_tok.trim_matches('"');
                        if !cpu.is_empty()
                            && cpu.chars().all(|c| {
                                c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.'
                            })
                        {
                            return Some(cpu.to_string());
                        }
                    }
                }
            }
            None
        })
        .as_deref()
}

fn target_cpu_attrs(target: Option<&str>, native_cpu: bool) -> String {
    if native_cpu && resolve_cross_target(target).is_none() {
        if let Some(cpu) = detect_native_target_cpu() {
            return format!("attributes #0 = {{ nounwind \"target-cpu\"=\"{cpu}\" }}");
        }
    }
    let parsed = target.and_then(|t| t.parse::<target_lexicon::Triple>().ok());
    let triple = parsed.unwrap_or_else(target_lexicon::Triple::host);
    match (&triple.architecture, &triple.operating_system) {
        (target_lexicon::Architecture::X86_64, target_lexicon::OperatingSystem::Darwin(_)) => {
            "attributes #0 = { nounwind \"target-cpu\"=\"penryn\" \"tune-cpu\"=\"generic\" }"
                .to_string()
        }
        (target_lexicon::Architecture::Aarch64(_), target_lexicon::OperatingSystem::Darwin(_)) => {
            "attributes #0 = { nounwind \"target-cpu\"=\"apple-m1\" }".to_string()
        }
        (target_lexicon::Architecture::X86_64, _) => {
            "attributes #0 = { nounwind \"target-cpu\"=\"x86-64\" \"tune-cpu\"=\"generic\" }"
                .to_string()
        }
        _ => "attributes #0 = { nounwind \"tune-cpu\"=\"generic\" }".to_string(),
    }
}

/// Emits UB-free, bounds-checked opaque-pointer LLVM IR (`.ll`) with portable target CPU tuning.
pub fn emit_module_llvm_ir_for_target(
    sir_module: &SirModule,
    target: Option<&str>,
) -> Result<String, BackendError> {
    emit_module_llvm_ir_with_options(sir_module, target, false)
}

/// Emits UB-free, bounds-checked opaque-pointer LLVM IR (`.ll`) with optional host-native CPU tuning.
pub fn emit_module_llvm_ir_with_options(
    sir_module: &SirModule,
    target: Option<&str>,
    native_cpu: bool,
) -> Result<String, BackendError> {
    reject_unsupported_block_arguments(sir_module)?;

    // 1. Collect unique string literals in deterministic order.
    let mut string_globals: HashMap<String, (String, usize)> = HashMap::new();
    let mut ordered_strings: Vec<(String, String, usize)> = Vec::new();
    for func in &sir_module.functions {
        for block in &func.blocks {
            for inst in &block.instructions {
                if let Op::ConstString(s) = &inst.op {
                    if !string_globals.contains_key(s) {
                        let idx = ordered_strings.len();
                        let sym = format!("@.str.{idx}");
                        let byte_len = s.len() + 1;
                        string_globals.insert(s.clone(), (sym.clone(), byte_len));
                        ordered_strings.push((sym, s.clone(), byte_len));
                    }
                }
            }
        }
    }

    // 2. Collect all user-defined function signatures.
    let mut user_sigs: HashMap<String, (Vec<LlvmValTy>, LlvmValTy)> = HashMap::new();
    for func in &sir_module.functions {
        let params: Vec<LlvmValTy> = func
            .params
            .iter()
            .map(|p| match LlvmValTy::from_sir(&p.ty) {
                LlvmValTy::Void => LlvmValTy::I64,
                other => other,
            })
            .collect();
        let ret = LlvmValTy::from_sir(&func.return_type);
        user_sigs.insert(func.name.clone(), (params, ret));
    }

    // 3. Emit all functions and gather referenced C runtime declarations & intrinsics.
    let mut declared_externs: BTreeMap<String, RuntimeFnSig> = BTreeMap::new();
    let mut declared_intrinsics: BTreeSet<&'static str> = BTreeSet::new();
    let mut functions_ir = String::new();
    for func in &sir_module.functions {
        let emitter = FnEmitter {
            sir_module,
            user_sigs: &user_sigs,
            string_globals: &string_globals,
            declared_externs: &mut declared_externs,
            declared_intrinsics: &mut declared_intrinsics,
            body: String::new(),
            tmp_counter: 0,
            val_regs: HashMap::new(),
            ptr_regs: HashMap::new(),
            const_str_lens: HashMap::new(),
            stack_slots: HashMap::new(),
            concat_slots: HashMap::new(),
        };
        functions_ir.push_str(&emitter.emit_function(func));
    }

    // 4. Assemble final LLVM IR module.
    let mut ir = String::with_capacity(functions_ir.len() + 4096);
    let _ = writeln!(ir, "; Syntra UB-free LLVM IR (--release backend)");
    let _ = writeln!(
        ir,
        "source_filename = \"{}\"\n",
        sanitize_ident(&sir_module.name)
    );

    for (sym, content, byte_len) in &ordered_strings {
        let escaped = escape_llvm_bytes(content.as_bytes());
        let _ = writeln!(
            ir,
            "{sym} = private unnamed_addr constant [{byte_len} x i8] c\"{escaped}\", align 1"
        );
    }
    if !ordered_strings.is_empty() {
        ir.push('\n');
    }

    for decl in &declared_intrinsics {
        let _ = writeln!(ir, "{decl}");
    }
    for (c_name, sig) in &declared_externs {
        let params: Vec<&str> = sig.params.iter().map(|p| p.as_ir()).collect();
        let attrs = runtime_fn_attrs(c_name);
        let ret_prefix = if sig.ret == CAbiTy::Ptr && is_fresh_allocator_fn(c_name) {
            "noalias "
        } else {
            ""
        };
        let _ = writeln!(
            ir,
            "declare {ret_prefix}{} @{c_name}({}){attrs}",
            sig.ret.as_ir(),
            params.join(", ")
        );
    }
    if !declared_externs.is_empty() || !declared_intrinsics.is_empty() {
        ir.push('\n');
    }

    ir.push_str(&functions_ir);
    let _ = writeln!(ir, "{}", target_cpu_attrs(target, native_cpu));
    if functions_ir.contains("!prof !") {
        let _ = writeln!(ir, "!0 = !{{!\"branch_weights\", i32 1, i32 100000}}");
        let _ = writeln!(ir, "!1 = !{{!\"branch_weights\", i32 100000, i32 1}}");
    }
    Ok(ir)
}

/// Compiles a `SirModule` to a native object file via LLVM `-O3` (`clang -O3 -c -x ir`).
pub fn compile_module_to_object_llvm(
    sir_module: &SirModule,
    output_obj: &Path,
    target: Option<&str>,
) -> Result<(), BackendError> {
    compile_module_to_object_llvm_with_options(sir_module, output_obj, target, false)
}

/// Compiles a `SirModule` to a native object file via LLVM `-O3` with optional host-native CPU tuning.
pub fn compile_module_to_object_llvm_with_options(
    sir_module: &SirModule,
    output_obj: &Path,
    target: Option<&str>,
    native_cpu: bool,
) -> Result<(), BackendError> {
    let ir_text = emit_module_llvm_ir_with_options(sir_module, target, native_cpu)?;
    let ll_path = output_obj.with_extension("ll");
    fs::write(&ll_path, &ir_text)?;

    let cross_target = resolve_cross_target(target);
    let linux_target = target.is_some_and(|t| t.contains("linux"))
        || (target.is_none() && cfg!(target_os = "linux"));
    let windows_target = target.is_some_and(|t| t.contains("windows"))
        || (target.is_none() && cfg!(target_os = "windows"));

    let mut cmd = Command::new("clang");
    cmd.arg("-O3")
        .arg("-c")
        .arg("-x")
        .arg("ir")
        .arg("-Wno-override-module")
        .arg(&ll_path)
        .arg("-o")
        .arg(output_obj);
    if !windows_target {
        cmd.arg("-fPIC");
    }
    if let Some(t) = cross_target {
        cmd.arg(format!("--target={t}"));
    } else if native_cpu {
        cmd.arg(native_clang_cpu_flag());
    }
    if linux_target {
        cmd.arg("-ffunction-sections").arg("-fdata-sections");
    }

    let output = cmd.output().map_err(|e| {
        let _ = fs::remove_file(&ll_path);
        BackendError::Module(format!(
            "Failed to invoke 'clang' for LLVM --release backend: {e}"
        ))
    })?;
    let _ = fs::remove_file(&ll_path);

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(BackendError::Module(format!(
            "LLVM --release compilation failed:\n{stderr}"
        )));
    }

    Ok(())
}

fn is_fresh_allocator_fn(c_name: &str) -> bool {
    matches!(
        c_name,
        "syntra_alloc" | "syntra_alloc_array" | "syntra_map_new"
    )
}

fn runtime_fn_attrs(c_name: &str) -> &'static str {
    match c_name {
        // Verified strictly pure (no memory reads or writes) C helpers in syntra_rt.c.
        "syntra_f64_to_bits"
        | "syntra_bits_to_f64"
        | "syntra_bool_to_i64"
        | "syntra_math_abs"
        | "syntra_math_min"
        | "syntra_math_max"
        | "syntra_math_clamp"
        | "syntra_math_pow"
        | "syntra_math_sqrt"
        | "syntra_math_abs_f64"
        | "syntra_math_min_f64"
        | "syntra_math_max_f64"
        | "syntra_math_clamp_f64"
        | "syntra_math_pow_f64"
        | "syntra_math_sqrt_f64" => " nounwind willreturn memory(none)",
        // Verified strictly read-only, non-mutating (no TLS/global writes), non-aborting C helpers.
        "syntra_array_len"
        | "syntra_map_len"
        | "syntra_str_eq"
        | "syntra_str_is_empty"
        | "syntra_str_contains"
        | "syntra_str_index_of"
        | "syntra_str_starts_with"
        | "syntra_str_ends_with"
        | "syntra_array_min_f64"
        | "syntra_array_max_f64" => " nounwind willreturn memory(read)",
        name if name.starts_with("syntra_") => " nounwind",
        _ => "",
    }
}

fn resolve_cross_target(target: Option<&str>) -> Option<&str> {
    let host = target_lexicon::Triple::host();
    target.and_then(|t| {
        let matches_host = t.parse::<target_lexicon::Triple>().is_ok_and(|parsed| {
            parsed.architecture == host.architecture
                && matches!(
                    (&parsed.operating_system, &host.operating_system),
                    (
                        target_lexicon::OperatingSystem::Darwin(_),
                        target_lexicon::OperatingSystem::Darwin(_)
                    ) | (
                        target_lexicon::OperatingSystem::Linux,
                        target_lexicon::OperatingSystem::Linux
                    ) | (
                        target_lexicon::OperatingSystem::Windows,
                        target_lexicon::OperatingSystem::Windows
                    )
                )
        });
        if matches_host {
            None
        } else {
            Some(t)
        }
    })
}

/// Compiles and links a `SirModule` via UB-free LLVM IR with cross-module ThinLTO
/// runtime inlining (`syntra_rt.c` bitcode + Syntra IR bitcode -> `clang -O3 -flto=thin`).
///
/// Automatically falls back to standard non-LTO LLVM `-O3` compilation + linking if the
/// host toolchain or linker does not support ThinLTO (e.g., Linux `ld.bfd` without `lld`,
/// cross-compilation targets, or Windows toolchains).
///
/// Returns `Ok(true)` when ThinLTO cross-module inlining succeeded, or `Ok(false)` when
/// the non-LTO LLVM `-O3` fallback path was used.
pub fn compile_and_link_llvm_release(
    sir_module: &SirModule,
    output_binary: &Path,
    target: Option<&str>,
) -> Result<bool, BackendError> {
    compile_and_link_llvm_release_with_options(sir_module, output_binary, target, false)
}

/// Compiles and links a `SirModule` via UB-free LLVM IR with optional host-native CPU tuning.
pub fn compile_and_link_llvm_release_with_options(
    sir_module: &SirModule,
    output_binary: &Path,
    target: Option<&str>,
    native_cpu: bool,
) -> Result<bool, BackendError> {
    const RT_SOURCE: &str = include_str!("../../runtime/native/syntra_rt.c");
    const TLS_SOURCE: &str = include_str!("../../runtime/native/syntra_tls.c");
    static RELEASE_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = RELEASE_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);

    let cross_target = resolve_cross_target(target);
    let use_native_cpu = native_cpu && cross_target.is_none();
    let linux_target = target.is_some_and(|t| t.contains("linux"))
        || (target.is_none() && cfg!(target_os = "linux"));
    let macos_target = target.is_some_and(|t| t.contains("apple-darwin") || t.contains("macos"))
        || (target.is_none() && cfg!(target_os = "macos"));
    let windows_target = target.is_some_and(|t| t.contains("windows"))
        || (target.is_none() && cfg!(target_os = "windows"));

    // Try cross-module ThinLTO on native Unix hosts (macOS & Linux).
    if cross_target.is_none() && !windows_target {
        if let Some(rt_lto_o) = crate::compiler::ensure_cached_runtime_thinlto_object(
            "syntra_rt",
            RT_SOURCE,
            linux_target,
            use_native_cpu,
            seq,
        ) {
            let tls_o = crate::compiler::ensure_cached_runtime_object(
                "syntra_tls",
                TLS_SOURCE,
                None,
                linux_target,
                seq,
            )
            .ok()
            .flatten();

            if let Some(tls_o) = tls_o {
                let ir_text = emit_module_llvm_ir_with_options(sir_module, target, use_native_cpu)?;
                let pid = std::process::id();
                let ll_path = output_binary.with_file_name(format!("syntra_lto_{pid}_{seq}.ll"));
                let mod_lto_o =
                    output_binary.with_file_name(format!("syntra_lto_{pid}_{seq}.lto.o"));

                if fs::write(&ll_path, &ir_text).is_ok() {
                    let mut compile_cmd = Command::new("clang");
                    compile_cmd
                        .arg("-O3")
                        .arg("-flto=thin")
                        .arg("-fPIC")
                        .arg("-c")
                        .arg("-x")
                        .arg("ir")
                        .arg("-Wno-override-module")
                        .arg(&ll_path)
                        .arg("-o")
                        .arg(&mod_lto_o);
                    if use_native_cpu {
                        compile_cmd.arg(native_clang_cpu_flag());
                    }
                    if linux_target {
                        compile_cmd
                            .arg("-ffunction-sections")
                            .arg("-fdata-sections");
                    }

                    let compiled_ok = compile_cmd.output().is_ok_and(|o| o.status.success());
                    let _ = fs::remove_file(&ll_path);

                    if compiled_ok {
                        let mut link_cmd = Command::new("clang");
                        link_cmd
                            .arg("-O3")
                            .arg("-flto=thin")
                            .arg(&mod_lto_o)
                            .arg(&rt_lto_o)
                            .arg(&tls_o)
                            .arg("-o")
                            .arg(output_binary);
                        if use_native_cpu {
                            link_cmd.arg(native_clang_cpu_flag());
                        }
                        if linux_target {
                            if Command::new("ld.lld")
                                .arg("--version")
                                .output()
                                .is_ok_and(|o| o.status.success())
                            {
                                link_cmd.arg("-fuse-ld=lld");
                            }
                            link_cmd
                                .arg("-lm")
                                .arg("-ldl")
                                .arg("-lpthread")
                                .arg("-Wl,--gc-sections");
                        } else if macos_target {
                            link_cmd.arg("-dead_strip");
                        } else if windows_target {
                            link_cmd.arg("-lbcrypt").arg("-lws2_32");
                        }

                        let linked_ok = link_cmd.output().is_ok_and(|o| o.status.success());
                        let _ = fs::remove_file(&mod_lto_o);
                        if linked_ok {
                            return Ok(true);
                        }
                    } else {
                        let _ = fs::remove_file(&mod_lto_o);
                    }
                }
            }
        }
    }

    // Standard non-LTO LLVM -O3 fallback path.
    let temp_obj = output_binary.with_extension("o");
    compile_module_to_object_llvm_with_options(sir_module, &temp_obj, target, use_native_cpu)?;
    let link_res = crate::compiler::link_executable_target(&temp_obj, output_binary, target);
    let _ = fs::remove_file(&temp_obj);
    link_res?;
    Ok(false)
}
