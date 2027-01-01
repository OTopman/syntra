use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

use syntra_frontend::Type;
use syntra_sir::ir::{
    BlockId, FfiCType, MemoryDomain, Op, SirExternFunc, SirFunction, SirModule, Terminator, ValueId,
};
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

/// C ABI type for external `syntra_*` runtime and FFI function declarations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CAbiTy {
    Void,
    I8,
    I32,
    I64,
    F32,
    F64,
    Ptr,
}

impl CAbiTy {
    fn as_ir(self) -> &'static str {
        match self {
            CAbiTy::Void => "void",
            CAbiTy::I8 => "i8",
            CAbiTy::I32 => "i32",
            CAbiTy::I64 => "i64",
            CAbiTy::F32 => "float",
            CAbiTy::F64 => "double",
            CAbiTy::Ptr => "ptr",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RuntimeFnSig {
    pub(crate) c_name: String,
    pub(crate) params: Vec<CAbiTy>,
    pub(crate) ret: CAbiTy,
}

/// Returns the exact C ABI signature for every exported Syntra runtime function.
/// Returns `Err` for unknown runtime symbols so ThinLTO never sees a mismatched UB catch-all.
pub(crate) fn runtime_fn_signature(name: &str) -> Result<RuntimeFnSig, BackendError> {
    use CAbiTy::*;
    let canonical = match name {
        "println" => "syntra_println_str",
        "print" => "syntra_print_str",
        "abs" => "syntra_math_abs",
        "min" => "syntra_math_min",
        "max" => "syntra_math_max",
        other => other,
    };
    let (params, ret): (Vec<CAbiTy>, CAbiTy) = match canonical {
        // Void-returning runtime calls
        "syntra_clear_error"
        | "syntra_gc_collect"
        | "syntra_gc_pop_root"
        | "syntra_gc_enter_safe_region"
        | "syntra_gc_exit_safe_region" => (vec![], Void),
        "syntra_println_str"
        | "syntra_print_str"
        | "syntra_free"
        | "syntra_set_error"
        | "syntra_rethrow_error"
        | "syntra_print_unhandled_error"
        | "syntra_gc_push_root"
        | "syntra_map_clear"
        | "syntra_channel_close"
        | "syntra_arena_reset"
        | "syntra_arena_destroy"
        | "syntra_threadpool_shutdown"
        | "syntra_tcp_close"
        | "syntra_tcp_listener_close"
        | "syntra_iopoller_wake"
        | "syntra_iopoller_close"
        | "syntra_crypto_zeroize"
        | "syntra_mutex_lock"
        | "syntra_mutex_unlock" => (vec![Ptr], Void),
        "syntra_signal_trap_shutdown" | "syntra_signal_reset" => (vec![], Void),
        "syntra_println_int"
        | "syntra_system_exit"
        | "syntra_task_sleep"
        | "syntra_gc_set_threshold"
        | "syntra_sqlite_close"
        | "syntra_sqlite_reset"
        | "syntra_sqlite_finalize" => (vec![I64], Void),
        "syntra_test_force_array_realloc_fail" | "syntra_ws_test_random_enable" => {
            (vec![I32], Void)
        }
        "syntra_static_set" | "syntra_sqlite_bind_null" => (vec![I64, I64], Void),
        "syntra_sqlite_exec" => (vec![I64, Ptr], Void),
        "syntra_array_set_len"
        | "syntra_channel_send"
        | "syntra_atomic_store"
        | "syntra_tcp_set_read_timeout"
        | "syntra_tcp_set_write_timeout"
        | "syntra_tcp_listener_set_nonblocking"
        | "syntra_tcp_set_nonblocking" => (vec![Ptr, I64], Void),
        "syntra_class_layout_register"
        | "syntra_class_register_parent"
        | "syntra_obj_set_type"
        | "syntra_schema_register"
        | "syntra_tcp_start_tls"
        | "syntra_iopoller_deregister_listener"
        | "syntra_iopoller_deregister_stream" => (vec![Ptr, Ptr], Void),
        "syntra_iopoller_register_listener"
        | "syntra_iopoller_register_stream"
        | "syntra_iopoller_modify_stream" => (vec![Ptr, Ptr, I64, I64], Void),
        "syntra_set_typed_error" => (vec![Ptr, Ptr, Ptr], Void),
        "syntra_trace_push" => (vec![Ptr, Ptr, I64, I64], Void),
        "syntra_throw_error" => (vec![Ptr, Ptr, Ptr, I64, I64], Void),
        "syntra_array_set" => (vec![Ptr, I64, I64], Void),
        "syntra_sqlite_bind_int" => (vec![I64, I64, I64], Void),
        "syntra_sqlite_bind_float" => (vec![I64, I64, F64], Void),
        "syntra_sqlite_bind_text" | "syntra_sqlite_bind_blob" => (vec![I64, I64, Ptr], Void),
        "syntra_tcp_start_tls_ca" | "syntra_tcp_accept_tls" => (vec![Ptr, Ptr, Ptr], Void),
        "syntra_map_set" | "syntra_map_set_bool" => (vec![Ptr, Ptr, I64], Void),
        "syntra_map_set_typed" => (vec![Ptr, Ptr, I64, I32], Void),
        "syntra_map_set_string" | "syntra_map_set_reference" | "syntra_map_set_map" => {
            (vec![Ptr, Ptr, Ptr], Void)
        }
        "syntra_map_set_float" => (vec![Ptr, Ptr, F64], Void),
        "syntra_map_set_array" => (vec![Ptr, Ptr, Ptr, I64], Void),
        "syntra_map_set_string_slice" => (vec![Ptr, Ptr, Ptr, I64, I64], Void),

        // Zero-arg returning calls
        "syntra_map_new"
        | "syntra_readln"
        | "syntra_system_args"
        | "syntra_system_arch"
        | "syntra_get_error"
        | "syntra_get_error_obj"
        | "syntra_json_stringify_unsupported"
        | "syntra_mutex_new"
        | "syntra_iopoller_new" => (vec![], Ptr),
        "syntra_memory_allocated_bytes"
        | "syntra_gc_live_strings"
        | "syntra_gc_live_maps"
        | "syntra_gc_total_live_bytes"
        | "syntra_gc_total_collections"
        | "syntra_system_time_ms"
        | "syntra_system_monotonic_ms"
        | "syntra_has_error"
        | "syntra_signal_should_shutdown" => (vec![], I64),

        // Single-arg returning calls
        "syntra_alloc"
        | "syntra_alloc_array"
        | "syntra_arena_create"
        | "syntra_int_to_str"
        | "syntra_bool_to_str"
        | "syntra_any_to_str"
        | "syntra_string_from_char_code"
        | "syntra_json_stringify_int"
        | "syntra_json_stringify_bool"
        | "syntra_threadpool_new"
        | "syntra_channel_new"
        | "syntra_tcp_listen"
        | "syntra_crypto_secure_random"
        | "syntra_crypto_secure_random_hex"
        | "syntra_atomic_new" => (vec![I64], Ptr),
        "syntra_tcp_test_wrap_fd" => (vec![I32], Ptr),
        "syntra_try_free_pooled_map" => (vec![Ptr], I32),
        "syntra_static_get"
        | "syntra_math_abs"
        | "syntra_math_sqrt"
        | "syntra_bool_to_i64"
        | "syntra_sqlite_changes"
        | "syntra_sqlite_last_insert_rowid"
        | "syntra_sqlite_step"
        | "syntra_sqlite_column_count" => (vec![I64], I64),
        "syntra_bits_to_f64" => (vec![I64], F64),
        "syntra_math_abs_f64" | "syntra_math_sqrt_f64" => (vec![F64], F64),
        "syntra_float_to_str" | "syntra_json_stringify_float" => (vec![F64], Ptr),
        "syntra_f64_to_bits" => (vec![F64], I64),
        "syntra_arena_bytes_allocated"
        | "syntra_array_len"
        | "syntra_array_min"
        | "syntra_array_max"
        | "syntra_str_len"
        | "syntra_str_scalar_len"
        | "syntra_str_byte_len"
        | "syntra_str_is_empty"
        | "syntra_str_to_int"
        | "syntra_file_exists"
        | "syntra_file_delete"
        | "syntra_file_size"
        | "File_exists"
        | "File_delete"
        | "File_size"
        | "syntra_system_exec"
        | "syntra_map_len"
        | "syntra_invoke_fn0"
        | "syntra_task_join"
        | "syntra_task_is_done"
        | "syntra_channel_recv"
        | "syntra_channel_len"
        | "syntra_channel_try_recv"
        | "syntra_channel_select"
        | "syntra_tcp_listener_port"
        | "syntra_sqlite_open"
        | "syntra_error_has_cause" => (vec![Ptr], I64),
        "syntra_obj_is_instance" => (vec![Ptr, Ptr], I64),
        "syntra_error_new"
        | "syntra_error_with_code"
        | "syntra_error_with_cause"
        | "syntra_error_wrap" => (vec![Ptr, Ptr], Ptr),
        "syntra_array_min_f64" | "syntra_array_max_f64" => (vec![Ptr], F64),
        "syntra_crypto_sha256"
        | "syntra_str_to_upper"
        | "syntra_str_to_lower"
        | "syntra_str_trim"
        | "syntra_str_to_chars"
        | "syntra_file_canonical_path"
        | "syntra_file_read_text"
        | "syntra_file_read_lines"
        | "File_new"
        | "File_readText"
        | "File_getPath"
        | "File_readLines"
        | "syntra_system_getenv"
        | "syntra_system_getenv_or_null"
        | "syntra_map_keys"
        | "syntra_map_values"
        | "syntra_json_parse"
        | "syntra_json_parse_array_root"
        | "syntra_json_parse_value_root"
        | "syntra_obj_get_type"
        | "syntra_obj_to_str"
        | "syntra_error_to_string"
        | "syntra_stack_frame_to_string"
        | "syntra_json_stringify_object"
        | "syntra_json_stringify"
        | "syntra_json_stringify_str"
        | "syntra_schema_describe"
        | "syntra_tcp_accept"
        | "syntra_ws_compute_accept"
        | "syntra_tcp_read_ws_frame"
        | "syntra_tcp_read_ws_client_frame"
        | "syntra_tcp_read_ws_binary_frame"
        | "syntra_tcp_read_ws_client_binary_frame"
        | "syntra_ffi_cstr_to_string" => (vec![Ptr], Ptr),

        // Two-arg returning calls
        "syntra_concat_str"
        | "syntra_concat_str_new"
        | "syntra_str_split"
        | "syntra_array_join"
        | "syntra_map_get_string"
        | "syntra_closure_new"
        | "syntra_task_spawn" => (vec![Ptr, Ptr], Ptr),
        "syntra_str_contains"
        | "syntra_str_index_of"
        | "syntra_str_starts_with"
        | "syntra_str_ends_with"
        | "syntra_str_eq"
        | "syntra_file_write_text"
        | "syntra_file_append_text"
        | "File_writeText"
        | "File_appendText"
        | "syntra_system_exec_args"
        | "syntra_map_get"
        | "syntra_map_has"
        | "syntra_map_remove"
        | "syntra_invoke_fn_var"
        | "syntra_tcp_write"
        | "syntra_tcp_write_bytes"
        | "syntra_tcp_write_ws_frame"
        | "syntra_tcp_write_ws_client_frame"
        | "syntra_tcp_write_ws_binary_frame"
        | "syntra_tcp_write_ws_client_binary_frame"
        | "syntra_tcp_write_ws_ping"
        | "syntra_tcp_write_ws_pong" => (vec![Ptr, Ptr], I64),
        "syntra_map_get_float" => (vec![Ptr, Ptr], F64),
        "syntra_arena_alloc"
        | "syntra_str_char_at"
        | "syntra_str_index"
        | "syntra_json_stringify_array"
        | "syntra_tcp_read"
        | "syntra_tcp_read_bytes"
        | "syntra_tcp_try_read_bytes"
        | "syntra_tcp_connect"
        | "syntra_tcp_connect_tls" => (vec![Ptr, I64], Ptr),
        "syntra_array_get"
        | "syntra_array_get_checked"
        | "syntra_array_push"
        | "syntra_str_char_code_at"
        | "syntra_any_str_eq"
        | "syntra_invoke_fn1"
        | "syntra_channel_try_send" => (vec![Ptr, I64], I64),
        "syntra_array_get_float" | "syntra_array_get_checked_float" => (vec![Ptr, I64], F64),
        "syntra_math_min"
        | "syntra_math_max"
        | "syntra_math_pow"
        | "syntra_int_div"
        | "syntra_int_rem"
        | "syntra_http_serve_reactor"
        | "syntra_sqlite_column_type"
        | "syntra_sqlite_column_int" => (vec![I64, I64], I64),
        "syntra_sqlite_column_name" | "syntra_sqlite_column_text" | "syntra_sqlite_column_blob" => {
            (vec![I64, I64], Ptr)
        }
        "syntra_sqlite_column_float" => (vec![I64, I64], F64),
        "syntra_sqlite_prepare" => (vec![I64, Ptr], I64),
        "syntra_math_min_f64" | "syntra_math_max_f64" | "syntra_math_pow_f64" => {
            (vec![F64, F64], F64)
        }

        // Three-arg returning calls
        "syntra_concat_str3"
        | "syntra_concat_str_append3"
        | "syntra_str_replace"
        | "syntra_threadpool_submit" => (vec![Ptr, Ptr, Ptr], Ptr),
        "syntra_concat_str_n" => (vec![Ptr, Ptr, I64], Ptr),
        "syntra_str_slice" | "syntra_task_spawn_closure" | "syntra_iopoller_poll" => {
            (vec![Ptr, I64, I64], Ptr)
        }
        "syntra_tcp_try_write" => (vec![Ptr, Ptr, I64], I64),
        "syntra_tcp_try_write_bytes" => (vec![Ptr, Ptr, I64, I64], I64),
        "syntra_tcp_start_accept_tls" => (vec![Ptr, Ptr, Ptr], I64),
        "syntra_invoke_fn2" => (vec![Ptr, I64, I64], I64),
        "syntra_tcp_listen_tls" => (vec![I64, Ptr, Ptr], Ptr),
        "syntra_tcp_connect_tls_ca" => (vec![Ptr, I64, Ptr], Ptr),
        "syntra_tcp_write_ws_close" => (vec![Ptr, I64, Ptr], I64),
        "syntra_math_clamp" => (vec![I64, I64, I64], I64),
        "syntra_math_clamp_f64" => (vec![F64, F64, F64], F64),

        // Four-or-more-arg returning calls
        "syntra_concat_str4" | "syntra_concat_str_append4" => (vec![Ptr, Ptr, Ptr, Ptr], Ptr),
        "syntra_threadpool_submit_closure" => (vec![Ptr, Ptr, I64, I64], Ptr),
        "syntra_invoke_fn3" => (vec![Ptr, I64, I64, I64], I64),
        "syntra_invoke_fn4" => (vec![Ptr, I64, I64, I64, I64], I64),
        "syntra_invoke_fn5" => (vec![Ptr, I64, I64, I64, I64, I64], I64),
        "syntra_invoke_fn6" => (vec![Ptr, I64, I64, I64, I64, I64, I64], I64),
        "syntra_task_spawn_n" => (vec![Ptr, I64, I64, I64, I64, I64, I64, I64], Ptr),

        // Phase 3A sync, sockets, File/Dir helpers
        "syntra_mutex_try_lock"
        | "syntra_atomic_load"
        | "syntra_threadpool_workers"
        | "syntra_tcp_last_read_timed_out"
        | "syntra_tcp_step_tls_handshake"
        | "syntra_tcp_tls_pending_interest"
        | "syntra_file_is_file"
        | "syntra_file_is_dir"
        | "syntra_file_modified_ms"
        | "syntra_dir_exists"
        | "syntra_dir_create"
        | "syntra_dir_remove" => (vec![Ptr], I64),
        "syntra_tcp_accept_raw"
        | "syntra_tcp_try_accept"
        | "syntra_iopoller_backend"
        | "syntra_tcp_peer_addr"
        | "syntra_tcp_local_addr"
        | "syntra_file_read_bytes"
        | "syntra_dir_list" => (vec![Ptr], Ptr),
        "syntra_file_write_bytes" => (vec![Ptr, Ptr], I64),
        "syntra_atomic_fetch_add" | "syntra_atomic_fetch_sub" => (vec![Ptr, I64], I64),
        "syntra_atomic_compare_exchange" => (vec![Ptr, I64, I64], I64),
        "syntra_tcp_bind" => (vec![Ptr, I64], Ptr),
        "syntra_tcp_bind_tls" => (vec![Ptr, I64, Ptr, Ptr], Ptr),
        "syntra_threadpool_try_submit_closure" => (vec![Ptr, Ptr, I64, I64], I64),

        // Phase 3E native constant-time crypto helpers
        "syntra_crypto_sha256_bytes"
        | "syntra_crypto_sha512_bytes"
        | "syntra_crypto_sha512_str"
        | "syntra_crypto_ed25519_public_key"
        | "syntra_crypto_ecdsa_p256_public_key" => (vec![Ptr], Ptr),
        "syntra_crypto_hmac_sha256"
        | "syntra_crypto_hmac_sha512"
        | "syntra_crypto_hkdf_extract"
        | "syntra_crypto_ed25519_sign"
        | "syntra_crypto_ecdsa_p256_sign" => (vec![Ptr, Ptr], Ptr),
        "syntra_crypto_ct_eq" | "syntra_crypto_ct_eq_str" => (vec![Ptr, Ptr], I64),
        "syntra_crypto_ct_select" => (vec![I64, I64, I64], I64),
        "syntra_crypto_hkdf_expand" => (vec![Ptr, Ptr, I64], Ptr),
        "syntra_crypto_ed25519_verify" => (vec![Ptr, Ptr, Ptr], I64),
        "syntra_crypto_rsa_sha256_verify" | "syntra_crypto_ecdsa_p256_verify" => {
            (vec![Ptr, Ptr, Ptr, Ptr], I64)
        }
        "syntra_crypto_pbkdf2_sha256" => (vec![Ptr, Ptr, I64, I64], Ptr),
        "syntra_crypto_chacha20poly1305_seal"
        | "syntra_crypto_chacha20poly1305_open"
        | "syntra_crypto_aes256gcm_seal"
        | "syntra_crypto_aes256gcm_open" => (vec![Ptr, Ptr, Ptr, Ptr], Ptr),

        // Dynamic C FFI bridge helpers
        "syntra_ffi_call_i64"
        | "syntra_ffi_call_i32"
        | "syntra_ffi_call_u32"
        | "syntra_ffi_call_bool" => (
            vec![Ptr, Ptr, I64, I64, I64, I64, I64, I64, I64, I64, I64, I64],
            I64,
        ),
        "syntra_ffi_call_f64" | "syntra_ffi_call_f32" => (
            vec![Ptr, Ptr, I64, I64, I64, I64, I64, I64, I64, I64, I64, I64],
            F64,
        ),
        "syntra_ffi_call_str" => (
            vec![Ptr, Ptr, I64, I64, I64, I64, I64, I64, I64, I64, I64, I64],
            Ptr,
        ),
        "syntra_ffi_call_void" => (
            vec![Ptr, Ptr, I64, I64, I64, I64, I64, I64, I64, I64, I64, I64],
            Void,
        ),

        unknown => {
            return Err(BackendError::Module(format!(
                "Unknown runtime symbol '{unknown}' in LLVM backend (missing explicit C ABI signature)"
            )));
        }
    };
    Ok(RuntimeFnSig {
        c_name: canonical.to_string(),
        params,
        ret,
    })
}

fn llvm_symbol(name: &str) -> String {
    format!("@syn_fn_{}", sanitize_ident(name))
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
            Type::Class(name) | Type::Enum(name) | Type::GenericInstance(name, _) => {
                return Some(name.as_str())
            }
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
    extern_sigs: &'a HashMap<String, &'a SirExternFunc>,
    string_globals: &'a HashMap<String, (String, usize)>,
    null_deref_sym: &'a str,
    declared_externs: &'a mut BTreeMap<String, RuntimeFnSig>,
    declared_intrinsics: &'a mut BTreeSet<&'static str>,
    body: String,
    tmp_counter: usize,
    val_regs: HashMap<ValueId, (String, LlvmValTy)>,
    ptr_regs: HashMap<ValueId, String>,
    non_null_vals: HashSet<ValueId>,
    const_str_lens: HashMap<ValueId, i64>,
    stack_slots: HashMap<ValueId, StackSlotPlan>,
    concat_slots: HashMap<(BlockId, usize), (String, String, usize)>,
    has_fused_ops: bool,
    cur_block_err_clean: bool,
}

pub(crate) fn func_has_fused_error_ops(func: &SirFunction) -> bool {
    for block in &func.blocks {
        if block.instructions.len() < 3 {
            continue;
        }
        for idx in 0..(block.instructions.len() - 2) {
            if matches!(
                &block.instructions[idx].op,
                Op::Call { func_name, args } if func_name == "syntra_clear_error" && args.is_empty()
            ) && matches!(
                &block.instructions[idx + 2].op,
                Op::Call { func_name, args } if func_name == "syntra_has_error" && args.is_empty()
            ) {
                match &block.instructions[idx + 1].op {
                    Op::GetField { .. }
                    | Op::SetField { .. }
                    | Op::GetIndex { .. }
                    | Op::SetIndex { .. } => return true,
                    Op::Call { func_name, args }
                        if func_name == "syntra_array_push" && args.len() == 2 =>
                    {
                        return true;
                    }
                    _ => {}
                }
            }
        }
    }
    false
}

fn compute_rpo_blocks(func: &SirFunction) -> Vec<&syntra_sir::ir::BasicBlock> {
    let block_map: HashMap<BlockId, &syntra_sir::ir::BasicBlock> =
        func.blocks.iter().map(|b| (b.id, b)).collect();
    let mut visited: HashSet<BlockId> = HashSet::with_capacity(func.blocks.len());
    let mut postorder: Vec<BlockId> = Vec::with_capacity(func.blocks.len());

    fn dfs(
        bid: BlockId,
        block_map: &HashMap<BlockId, &syntra_sir::ir::BasicBlock>,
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

    let mut ordered: Vec<&syntra_sir::ir::BasicBlock> = Vec::with_capacity(func.blocks.len());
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

    fn get_val(&self, id: ValueId) -> Result<(String, LlvmValTy), BackendError> {
        self.val_regs.get(&id).cloned().ok_or_else(|| {
            BackendError::Module(format!(
                "LLVM codegen error: reference to undefined SIR value v{}",
                id.0
            ))
        })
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
                // Boxed float values travel across generics/`any`/closures/maps as raw IEEE-754
                // bit patterns in `i64`; numeric int->float conversions emit explicit `Op::IntToFloat`.
                let dst = self.fresh("i2f_bits");
                let _ = writeln!(self.body, "  {dst} = bitcast i64 {reg} to double");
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

    /// Numeric conversion to `double` for mixed `int`/`bool` + `float` arithmetic.
    /// Unlike `coerce_val` (which bitcasts boxed `i64` floats), numeric `I64` operands
    /// in floating-point `Op::Binary` must be converted with `sitofp`.
    fn coerce_numeric_to_f64(&mut self, reg: String, from: LlvmValTy) -> String {
        match from {
            LlvmValTy::F64 => reg,
            LlvmValTy::I64 => {
                let dst = self.fresh("sitofp");
                let _ = writeln!(self.body, "  {dst} = sitofp i64 {reg} to double");
                dst
            }
            LlvmValTy::I8 => {
                let ext = self.fresh("zext");
                let dst = self.fresh("sitofp");
                let _ = writeln!(self.body, "  {ext} = zext i8 {reg} to i64");
                let _ = writeln!(self.body, "  {dst} = sitofp i64 {ext} to double");
                dst
            }
            LlvmValTy::Void => "0.0".to_string(),
        }
    }

    fn emit_ensure_err_clean(&mut self) -> Result<(), BackendError> {
        if !self.has_fused_ops || self.cur_block_err_clean {
            return Ok(());
        }
        let clr = self.ensure_extern(runtime_fn_signature("syntra_clear_error")?);
        let ed = self.fresh("errdirty");
        let do_lbl = self.fresh_label("errclr_do");
        let skip_lbl = self.fresh_label("errclr_skip");
        let _ = writeln!(self.body, "  {ed} = load i1, ptr %err_dirty, align 1");
        let _ = writeln!(
            self.body,
            "  br i1 {ed}, label %{do_lbl}, label %{skip_lbl}, !prof !0"
        );
        let _ = writeln!(self.body, "{do_lbl}:");
        let _ = writeln!(self.body, "  call void {clr}()");
        let _ = writeln!(self.body, "  store i1 false, ptr %err_dirty, align 1");
        let _ = writeln!(self.body, "  br label %{skip_lbl}");
        let _ = writeln!(self.body, "{skip_lbl}:");
        self.cur_block_err_clean = true;
        Ok(())
    }

    fn op_may_set_runtime_error(&self, op: &Op) -> bool {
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
                !self.non_null_vals.contains(object)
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

    fn as_ptr(&mut self, id: ValueId) -> Result<String, BackendError> {
        if let Some(slot) = self.stack_slots.get(&id) {
            return Ok(slot.llvm_name.clone());
        }
        if let Some(p) = self.ptr_regs.get(&id) {
            return Ok(p.clone());
        }
        let (reg, ty) = self.get_val(id)?;
        let i64_reg = self.coerce_to_i64_bits(reg, ty);
        let ptr_reg = self.fresh("ptr");
        let _ = writeln!(self.body, "  {ptr_reg} = inttoptr i64 {i64_reg} to ptr");
        Ok(ptr_reg)
    }

    fn emit_cond_i1(&mut self, reg: String, ty: LlvmValTy) -> String {
        let cond_i1 = self.fresh("cond");
        if ty == LlvmValTy::F64 {
            let _ = writeln!(self.body, "  {cond_i1} = fcmp one double {reg}, 0.0");
        } else {
            let _ = writeln!(self.body, "  {cond_i1} = icmp ne {} {reg}, 0", ty.as_ir());
        }
        cond_i1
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
                    | Op::IntToFloat(_)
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

        for (slot_id, object_byte_size, default_ty) in sorted_slots {
            let name = format!("%slot_{}", slot_id.0);
            // A stack slot that is ONLY accessed via `Load`/`Store` (never `GetField`/`SetField`
            // or address-escaped) is a local variable slot holding a single 8-byte scalar/pointer —
            // even when its Syntra type is a large `Class(...)`. Promote it to a scalar `alloca`
            // so LLVM `mem2reg` eliminates stack frame bloat and keeps it in a register.
            let is_pure_local_slot = !escaped_or_mixed.contains(&slot_id);
            let byte_size = if is_pure_local_slot {
                8
            } else {
                object_byte_size
            };
            let scalar_ty = if is_pure_local_slot {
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

    fn emit_function(mut self, func: &SirFunction) -> Result<String, BackendError> {
        let is_main = func.name == "main";
        let fn_ret_ty = LlvmValTy::from_sir(&func.return_type);
        let sym = llvm_symbol(&func.name);
        let ret_ir = fn_ret_ty.as_ir();
        self.has_fused_ops = func_has_fused_error_ops(func);

        let mut params_ir = Vec::with_capacity(func.params.len());
        let mut param_tys = Vec::with_capacity(func.params.len());
        for p in &func.params {
            let pty = match LlvmValTy::from_sir(&p.ty) {
                LlvmValTy::Void => LlvmValTy::I64,
                other => other,
            };
            let reg = format!("%p_{}", p.id.0);
            self.val_regs.insert(p.id, (reg.clone(), pty));
            params_ir.push(format!("{} {reg}", pty.as_ir()));
            param_tys.push(pty);
        }

        let entry_allocas = self.plan_entry_allocas(func);

        let mut header = String::new();
        let _ = writeln!(
            header,
            "define internal {ret_ir} {sym}({}) #0 {{",
            params_ir.join(", ")
        );
        let _ = writeln!(header, "llvm_entry:");
        header.push_str(&entry_allocas);
        if self.has_fused_ops {
            let _ = writeln!(header, "  %err_dirty = alloca i1, align 1");
            let _ = writeln!(header, "  store i1 true, ptr %err_dirty, align 1");
        }
        let _ = writeln!(header, "  br label %bb{}", func.entry_block.0);

        // Emit blocks in Reverse Post-Order so every dominating SSA definition precedes its uses.
        let ordered_blocks = compute_rpo_blocks(func);

        for block in ordered_blocks {
            let _ = writeln!(self.body, "bb{}:", block.id.0);
            self.cur_block_err_clean = false;
            let mut inst_idx = 0usize;
            while inst_idx < block.instructions.len() {
                let inst = &block.instructions[inst_idx];

                // Peephole fusion matching Cranelift backend:
                //   syntra_clear_error() ; (GetIndex | SetIndex | GetField | SetField | syntra_array_push) ; syntra_has_error()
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
                        Op::GetField { object, offset, .. } => {
                            self.emit_ensure_err_clean()?;
                            let obj_ptr = self.as_ptr(*object)?;
                            let field_ty = match LlvmValTy::from_sir(&mid_inst.ty) {
                                LlvmValTy::Void => LlvmValTy::I64,
                                other => other,
                            };
                            if self.non_null_vals.contains(object) {
                                let fp = if *offset == 0 {
                                    obj_ptr
                                } else {
                                    let g = self.fresh("gf");
                                    let _ = writeln!(
                                        self.body,
                                        "  {g} = getelementptr i8, ptr {obj_ptr}, i64 {offset}"
                                    );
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
                                self.val_regs
                                    .insert(inst.result, ("0".to_string(), LlvmValTy::I64));
                                self.val_regs.insert(mid_inst.result, (d, field_ty));
                                self.val_regs
                                    .insert(err_inst.result, ("0".to_string(), err_ret_ty));
                                inst_idx += 3;
                                continue;
                            }
                            let ok_lbl = self.fresh_label("gf_ok");
                            let null_lbl = self.fresh_label("gf_null");
                            let merge_lbl = self.fresh_label("gf_m");

                            let is_null = self.fresh("isnull");
                            let _ =
                                writeln!(self.body, "  {is_null} = icmp eq ptr {obj_ptr}, null");
                            let _ = writeln!(
                                self.body,
                                "  br i1 {is_null}, label %{null_lbl}, label %{ok_lbl}, !prof !0"
                            );

                            let _ = writeln!(self.body, "{ok_lbl}:");
                            let fp = if *offset == 0 {
                                obj_ptr
                            } else {
                                let g = self.fresh("gf");
                                let _ = writeln!(
                                    self.body,
                                    "  {g} = getelementptr i8, ptr {obj_ptr}, i64 {offset}"
                                );
                                g
                            };
                            let loaded = self.fresh("fval");
                            let align = if *offset % 8 == 0 && field_ty != LlvmValTy::I8 {
                                8
                            } else {
                                1
                            };
                            let _ = writeln!(
                                self.body,
                                "  {loaded} = load {}, ptr {fp}, align {align}",
                                field_ty.as_ir()
                            );
                            let _ = writeln!(self.body, "  br label %{merge_lbl}");

                            let _ = writeln!(self.body, "{null_lbl}:");
                            let set_err =
                                self.ensure_extern(runtime_fn_signature("syntra_set_error")?);
                            let _ = writeln!(
                                self.body,
                                "  call void {set_err}(ptr {})",
                                self.null_deref_sym
                            );
                            let _ = writeln!(self.body, "  store i1 true, ptr %err_dirty, align 1");
                            let _ = writeln!(self.body, "  br label %{merge_lbl}");

                            let _ = writeln!(self.body, "{merge_lbl}:");
                            self.cur_block_err_clean = false;
                            let val_phi = self.fresh("gfp");
                            let err_phi = self.fresh("errphi");
                            let _ = writeln!(
                                self.body,
                                "  {val_phi} = phi {} [ {loaded}, %{ok_lbl} ], [ {}, %{null_lbl} ]",
                                field_ty.as_ir(),
                                field_ty.zero_literal()
                            );
                            let _ = writeln!(
                                self.body,
                                "  {err_phi} = phi {} [ 0, %{ok_lbl} ], [ 1, %{null_lbl} ]",
                                err_ret_ty.as_ir()
                            );
                            self.val_regs
                                .insert(inst.result, ("0".to_string(), LlvmValTy::I64));
                            self.val_regs.insert(mid_inst.result, (val_phi, field_ty));
                            self.val_regs.insert(err_inst.result, (err_phi, err_ret_ty));
                            inst_idx += 3;
                            continue;
                        }
                        Op::SetField {
                            object,
                            offset,
                            val,
                            ..
                        } => {
                            self.emit_ensure_err_clean()?;
                            let obj_ptr = self.as_ptr(*object)?;
                            let (vr, vt) = self.get_val(*val)?;
                            let (store_ty, coerced) = match vt {
                                LlvmValTy::F64 => (LlvmValTy::F64, vr),
                                _ => (LlvmValTy::I64, self.coerce_to_i64_bits(vr, vt)),
                            };
                            if self.non_null_vals.contains(object) {
                                let fp = if *offset == 0 {
                                    obj_ptr
                                } else {
                                    let g = self.fresh("sf");
                                    let _ = writeln!(
                                        self.body,
                                        "  {g} = getelementptr i8, ptr {obj_ptr}, i64 {offset}"
                                    );
                                    g
                                };
                                let align = if *offset % 8 == 0 { 8 } else { 1 };
                                let _ = writeln!(
                                    self.body,
                                    "  store {} {coerced}, ptr {fp}, align {align}",
                                    store_ty.as_ir()
                                );
                                self.val_regs
                                    .insert(inst.result, ("0".to_string(), LlvmValTy::I64));
                                self.val_regs
                                    .insert(mid_inst.result, ("0".to_string(), LlvmValTy::I64));
                                self.val_regs
                                    .insert(err_inst.result, ("0".to_string(), err_ret_ty));
                                inst_idx += 3;
                                continue;
                            }
                            let ok_lbl = self.fresh_label("sf_ok");
                            let null_lbl = self.fresh_label("sf_null");
                            let merge_lbl = self.fresh_label("sf_m");

                            let is_null = self.fresh("isnull");
                            let _ =
                                writeln!(self.body, "  {is_null} = icmp eq ptr {obj_ptr}, null");
                            let _ = writeln!(
                                self.body,
                                "  br i1 {is_null}, label %{null_lbl}, label %{ok_lbl}, !prof !0"
                            );

                            let _ = writeln!(self.body, "{ok_lbl}:");
                            let fp = if *offset == 0 {
                                obj_ptr
                            } else {
                                let g = self.fresh("sf");
                                let _ = writeln!(
                                    self.body,
                                    "  {g} = getelementptr i8, ptr {obj_ptr}, i64 {offset}"
                                );
                                g
                            };
                            let align = if *offset % 8 == 0 { 8 } else { 1 };
                            let _ = writeln!(
                                self.body,
                                "  store {} {coerced}, ptr {fp}, align {align}",
                                store_ty.as_ir()
                            );
                            let _ = writeln!(self.body, "  br label %{merge_lbl}");

                            let _ = writeln!(self.body, "{null_lbl}:");
                            let set_err =
                                self.ensure_extern(runtime_fn_signature("syntra_set_error")?);
                            let _ = writeln!(
                                self.body,
                                "  call void {set_err}(ptr {})",
                                self.null_deref_sym
                            );
                            let _ = writeln!(self.body, "  store i1 true, ptr %err_dirty, align 1");
                            let _ = writeln!(self.body, "  br label %{merge_lbl}");

                            let _ = writeln!(self.body, "{merge_lbl}:");
                            self.cur_block_err_clean = false;
                            let err_phi = self.fresh("errphi");
                            let _ = writeln!(
                                self.body,
                                "  {err_phi} = phi {} [ 0, %{ok_lbl} ], [ 1, %{null_lbl} ]",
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
                        Op::GetIndex { array, index } => {
                            self.emit_ensure_err_clean()?;
                            let arr_ptr = self.as_ptr(*array)?;
                            let (idx_r, idx_t) = self.get_val(*index)?;
                            let idx_i64 = self.coerce_to_i64_bits(idx_r, idx_t);
                            let res_ty = match LlvmValTy::from_sir(&mid_inst.ty) {
                                LlvmValTy::Void => LlvmValTy::I64,
                                other => other,
                            };

                            let len_lbl = self.fresh_label("getidx_len");
                            let elems_lbl = self.fresh_label("getidx_elems");
                            let load_lbl = self.fresh_label("getidx_load");
                            let slow_lbl = self.fresh_label("getidx_slow");
                            let merge_lbl = self.fresh_label("getidx_merge");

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
                                "  br i1 {in_b}, label %{elems_lbl}, label %{slow_lbl}, !prof !1"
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
                                "  br i1 {elems_null}, label %{slow_lbl}, label %{load_lbl}, !prof !0"
                            );

                            let _ = writeln!(self.body, "{load_lbl}:");
                            let cell = self.fresh("cell");
                            let _ = writeln!(
                                self.body,
                                "  {cell} = getelementptr i64, ptr {elems_ptr}, i64 {idx_i64}"
                            );
                            let loaded = match res_ty {
                                LlvmValTy::F64 => {
                                    let d = self.fresh("fval");
                                    let _ = writeln!(
                                        self.body,
                                        "  {d} = load double, ptr {cell}, align 8"
                                    );
                                    d
                                }
                                LlvmValTy::I8 => {
                                    let raw = self.fresh("ival");
                                    let d = self.fresh("bval");
                                    let _ = writeln!(
                                        self.body,
                                        "  {raw} = load i64, ptr {cell}, align 8"
                                    );
                                    let _ = writeln!(self.body, "  {d} = trunc i64 {raw} to i8");
                                    d
                                }
                                _ => {
                                    let d = self.fresh("ival");
                                    let _ = writeln!(
                                        self.body,
                                        "  {d} = load i64, ptr {cell}, align 8"
                                    );
                                    d
                                }
                            };
                            let _ = writeln!(self.body, "  br label %{merge_lbl}");

                            let _ = writeln!(self.body, "{slow_lbl}:");
                            // Entered strictly on null array, null elements buffer, or OOB index:
                            // syntra_array_get_checked ALWAYS sets the runtime error, so
                            // slow_err is guaranteed 1 -> LLVM JumpThreading proves slow_lbl
                            // exits directly to the error block, preserving LICM + vectorization.
                            let slow_val = if res_ty == LlvmValTy::F64 {
                                let getf = self.ensure_extern(runtime_fn_signature(
                                    "syntra_array_get_checked_float",
                                )?);
                                let sv = self.fresh("sgf");
                                let _ = writeln!(
                                    self.body,
                                    "  {sv} = call double {getf}(ptr {arr_ptr}, i64 {idx_i64})"
                                );
                                sv
                            } else {
                                let geti = self.ensure_extern(runtime_fn_signature(
                                    "syntra_array_get_checked",
                                )?);
                                let raw = self.fresh("sgi");
                                let _ = writeln!(
                                    self.body,
                                    "  {raw} = call i64 {geti}(ptr {arr_ptr}, i64 {idx_i64})"
                                );
                                self.coerce_val(raw, LlvmValTy::I64, res_ty)
                            };
                            let _ = writeln!(self.body, "  store i1 true, ptr %err_dirty, align 1");
                            let _ = writeln!(self.body, "  br label %{merge_lbl}");

                            let _ = writeln!(self.body, "{merge_lbl}:");
                            self.cur_block_err_clean = false;
                            let val_phi = self.fresh("gidx");
                            let err_phi = self.fresh("errphi");
                            let _ = writeln!(
                                self.body,
                                "  {val_phi} = phi {} [ {loaded}, %{load_lbl} ], [ {slow_val}, %{slow_lbl} ]",
                                res_ty.as_ir()
                            );
                            let _ = writeln!(
                                self.body,
                                "  {err_phi} = phi {} [ 0, %{load_lbl} ], [ 1, %{slow_lbl} ]",
                                err_ret_ty.as_ir()
                            );
                            self.val_regs
                                .insert(inst.result, ("0".to_string(), LlvmValTy::I64));
                            self.val_regs.insert(mid_inst.result, (val_phi, res_ty));
                            self.val_regs.insert(err_inst.result, (err_phi, err_ret_ty));
                            inst_idx += 3;
                            continue;
                        }
                        Op::SetIndex { array, index, val } => {
                            self.emit_ensure_err_clean()?;
                            let arr_ptr = self.as_ptr(*array)?;
                            let (idx_r, idx_t) = self.get_val(*index)?;
                            let idx_i64 = self.coerce_to_i64_bits(idx_r, idx_t);
                            let (val_r, val_t) = self.get_val(*val)?;
                            let val_i64 = self.coerce_to_i64_bits(val_r, val_t);

                            let len_lbl = self.fresh_label("setidx_len");
                            let elems_lbl = self.fresh_label("setidx_elems");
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
                                "  br i1 {in_b}, label %{elems_lbl}, label %{slow_lbl}, !prof !1"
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
                            let set = self.ensure_extern(runtime_fn_signature("syntra_array_set")?);
                            let _ = writeln!(
                                self.body,
                                "  call void {set}(ptr {arr_ptr}, i64 {idx_i64}, i64 {val_i64})"
                            );
                            let _ = writeln!(self.body, "  store i1 true, ptr %err_dirty, align 1");
                            let _ = writeln!(self.body, "  br label %{merge_lbl}");

                            let _ = writeln!(self.body, "{merge_lbl}:");
                            self.cur_block_err_clean = false;
                            let err_phi = self.fresh("errphi");
                            let _ = writeln!(
                                self.body,
                                "  {err_phi} = phi {} [ 0, %{store_lbl} ], [ 1, %{slow_lbl} ]",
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
                            self.emit_ensure_err_clean()?;
                            let arr_ptr = self.as_ptr(args[0])?;
                            let (val_r, val_t) = self.get_val(args[1])?;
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
                            let push =
                                self.ensure_extern(runtime_fn_signature("syntra_array_push")?);
                            let herr =
                                self.ensure_extern(runtime_fn_signature("syntra_has_error")?);
                            let slow_len = self.fresh("slen");
                            let _ = writeln!(
                                self.body,
                                "  {slow_len} = call i64 {push}(ptr {arr_ptr}, i64 {val_i64})"
                            );
                            let raw_err = self.fresh("serr");
                            let _ = writeln!(self.body, "  {raw_err} = call i64 {herr}()");
                            let slow_err = self.coerce_val(raw_err, LlvmValTy::I64, err_ret_ty);
                            let _ = writeln!(self.body, "  store i1 true, ptr %err_dirty, align 1");
                            let _ = writeln!(self.body, "  br label %{merge_lbl}");

                            let _ = writeln!(self.body, "{merge_lbl}:");
                            self.cur_block_err_clean = false;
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

                let (res_reg, res_ty) = self.emit_instruction(block.id, inst_idx, inst)?;
                self.val_regs.insert(inst.result, (res_reg, res_ty));
                if self.has_fused_ops {
                    if matches!(
                        &inst.op,
                        Op::Call { func_name, args }
                            if func_name == "syntra_clear_error" && args.is_empty()
                    ) {
                        let _ = writeln!(self.body, "  store i1 false, ptr %err_dirty, align 1");
                        self.cur_block_err_clean = true;
                    } else if self.op_may_set_runtime_error(&inst.op) {
                        let _ = writeln!(self.body, "  store i1 true, ptr %err_dirty, align 1");
                        self.cur_block_err_clean = false;
                    }
                }
                inst_idx += 1;
            }

            // Terminator
            match &block.terminator {
                Terminator::Return(val_opt, _) => {
                    if fn_ret_ty == LlvmValTy::Void {
                        let _ = writeln!(self.body, "  ret void");
                    } else if let Some(v) = val_opt {
                        let (r, t) = self.get_val(*v)?;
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
                    let (cr, ct) = self.get_val(*cond)?;
                    let cond_i1 = self.emit_cond_i1(cr, ct);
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

        if is_main {
            // Emit the C entry point wrapper `i32 @main()` calling internal `@syn_fn_main(...)`
            // so recursive/internal calls to `main` preserve Syntra's full SIR signature.
            let default_args: Vec<String> = param_tys
                .iter()
                .map(|pty| format!("{} {}", pty.as_ir(), pty.zero_literal()))
                .collect();
            let _ = writeln!(header, "define i32 @main() #0 {{");
            let _ = writeln!(header, "entry:");
            match fn_ret_ty {
                LlvmValTy::Void => {
                    let _ = writeln!(header, "  call void {sym}({})", default_args.join(", "));
                    let _ = writeln!(header, "  ret i32 0");
                }
                LlvmValTy::I64 => {
                    let _ = writeln!(
                        header,
                        "  %mret64 = call i64 {sym}({})",
                        default_args.join(", ")
                    );
                    let _ = writeln!(header, "  %mret32 = trunc i64 %mret64 to i32");
                    let _ = writeln!(header, "  ret i32 %mret32");
                }
                LlvmValTy::I8 => {
                    let _ = writeln!(
                        header,
                        "  %mret8 = call i8 {sym}({})",
                        default_args.join(", ")
                    );
                    let _ = writeln!(header, "  %mret32 = zext i8 %mret8 to i32");
                    let _ = writeln!(header, "  ret i32 %mret32");
                }
                LlvmValTy::F64 => {
                    let _ = writeln!(
                        header,
                        "  %mretf = call double {sym}({})",
                        default_args.join(", ")
                    );
                    let _ = writeln!(header, "  %mret32 = fptosi double %mretf to i32");
                    let _ = writeln!(header, "  ret i32 %mret32");
                }
            }
            header.push_str("}\n\n");
        }

        Ok(header)
    }

    fn emit_instruction(
        &mut self,
        block_id: BlockId,
        inst_idx: usize,
        inst: &syntra_sir::ir::Instruction,
    ) -> Result<(String, LlvmValTy), BackendError> {
        let out = match &inst.op {
            Op::ConstInt(i) => (i.to_string(), LlvmValTy::I64),
            Op::ConstFloat(f) => (format_llvm_f64(*f), LlvmValTy::F64),
            Op::ConstBool(b) => ((if *b { "1" } else { "0" }).to_string(), LlvmValTy::I8),
            Op::ConstNull => ("0".to_string(), LlvmValTy::I64),
            Op::IntToFloat(val) => {
                let (vr, vt) = self.get_val(*val)?;
                if vt == LlvmValTy::F64 {
                    (vr, LlvmValTy::F64)
                } else {
                    let i64_r = self.coerce_to_i64_bits(vr, vt);
                    let f = self.fresh("i2f");
                    let _ = writeln!(self.body, "  {f} = sitofp i64 {i64_r} to double");
                    (f, LlvmValTy::F64)
                }
            }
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
                let (lr, lt) = self.get_val(*left)?;
                let (rr, rt) = self.get_val(*right)?;
                let is_float = lt == LlvmValTy::F64 || rt == LlvmValTy::F64;
                if is_float {
                    let lf = self.coerce_numeric_to_f64(lr, lt);
                    let rf = self.coerce_numeric_to_f64(rr, rt);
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
                        other => {
                            return Err(BackendError::Module(format!(
                                "LLVM codegen error: unsupported floating-point binary operator {other:?}"
                            )));
                        }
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
                            let f = self.ensure_extern(runtime_fn_signature("syntra_int_div")?);
                            let d = self.fresh("div");
                            let _ =
                                writeln!(self.body, "  {d} = call i64 {f}(i64 {l64}, i64 {r64})");
                            (d, LlvmValTy::I64)
                        }
                        BinaryOp::Mod => {
                            let l64 = self.coerce_val(lv, op_ty, LlvmValTy::I64);
                            let r64 = self.coerce_val(rv, op_ty, LlvmValTy::I64);
                            let f = self.ensure_extern(runtime_fn_signature("syntra_int_rem")?);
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
                            let _ = writeln!(self.body, "  {d} = ashr {ty_s} {lv}, {m}");
                            (d, op_ty)
                        }
                    }
                }
            }
            Op::Alloc { domain, ty } => {
                if *domain == MemoryDomain::Stack {
                    if let Some(plan) = self.stack_slots.get(&inst.result).cloned() {
                        self.non_null_vals.insert(inst.result);
                        if let Some(sty) = plan.scalar_ty {
                            let _ = writeln!(
                                self.body,
                                "  store {} {}, ptr {}, align 8",
                                sty.as_ir(),
                                sty.zero_literal(),
                                plan.llvm_name
                            );
                            return Ok(("0".to_string(), LlvmValTy::I64));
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
                        return Ok((dst, LlvmValTy::I64));
                    }
                }
                let class_name = extract_class_name(&inst.ty, ty);
                let alloc_size = class_name
                    .and_then(|n| self.sir_module.class_sizes.get(n))
                    .copied()
                    .unwrap_or(8)
                    .max(64) as i64;
                let f = self.ensure_extern(runtime_fn_signature("syntra_alloc")?);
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
                let f = self.ensure_extern(runtime_fn_signature("syntra_alloc")?);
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
                        return Ok((res, load_ty));
                    }
                }
                let p = self.as_ptr(*ptr)?;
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
                let (vr, vt) = self.get_val(*val)?;
                if let Some(plan) = self.stack_slots.get(ptr).cloned() {
                    if let Some(sty) = plan.scalar_ty {
                        let coerced = self.coerce_val(vr, vt, sty);
                        let _ = writeln!(
                            self.body,
                            "  store {} {coerced}, ptr {}, align 8",
                            sty.as_ir(),
                            plan.llvm_name
                        );
                        return Ok(("0".to_string(), LlvmValTy::I64));
                    }
                }
                let p = self.as_ptr(*ptr)?;
                // Zero-extend i8/bool to full 64-bit word so upper 7 bytes are never stale garbage.
                let (store_ty, coerced) = match vt {
                    LlvmValTy::F64 => (LlvmValTy::F64, vr),
                    _ => (LlvmValTy::I64, self.coerce_to_i64_bits(vr, vt)),
                };
                let _ = writeln!(
                    self.body,
                    "  store {} {coerced}, ptr {p}, align 8",
                    store_ty.as_ir()
                );
                ("0".to_string(), LlvmValTy::I64)
            }
            Op::GetField { object, offset, .. } => {
                let p = self.as_ptr(*object)?;
                let field_ty = match LlvmValTy::from_sir(&inst.ty) {
                    LlvmValTy::Void => LlvmValTy::I64,
                    other => other,
                };
                if self.non_null_vals.contains(object) {
                    let fp = if *offset == 0 {
                        p
                    } else {
                        let g = self.fresh("gf");
                        let _ =
                            writeln!(self.body, "  {g} = getelementptr i8, ptr {p}, i64 {offset}");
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
                    return Ok((d, field_ty));
                }
                let ok_lbl = self.fresh_label("gf_ok");
                let null_lbl = self.fresh_label("gf_null");
                let merge_lbl = self.fresh_label("gf_m");
                let is_null = self.fresh("isnull");
                let _ = writeln!(self.body, "  {is_null} = icmp eq ptr {p}, null");
                let _ = writeln!(
                    self.body,
                    "  br i1 {is_null}, label %{null_lbl}, label %{ok_lbl}, !prof !0"
                );
                let _ = writeln!(self.body, "{ok_lbl}:");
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
                let _ = writeln!(self.body, "  br label %{merge_lbl}");
                let _ = writeln!(self.body, "{null_lbl}:");
                let set_err = self.ensure_extern(runtime_fn_signature("syntra_set_error")?);
                let _ = writeln!(
                    self.body,
                    "  call void {set_err}(ptr {})",
                    self.null_deref_sym
                );
                let _ = writeln!(self.body, "  br label %{merge_lbl}");
                let _ = writeln!(self.body, "{merge_lbl}:");
                let phi = self.fresh("gfp");
                let _ = writeln!(
                    self.body,
                    "  {phi} = phi {} [ {d}, %{ok_lbl} ], [ {}, %{null_lbl} ]",
                    field_ty.as_ir(),
                    field_ty.zero_literal()
                );
                (phi, field_ty)
            }
            Op::SetField {
                object,
                offset,
                val,
                ..
            } => {
                let p = self.as_ptr(*object)?;
                let (vr, vt) = self.get_val(*val)?;
                // Always write a full 64-bit word (zero-extending bool i8 -> i64) so upper 7 bytes
                // of 8-byte object slots never retain stale garbage.
                let (store_ty, coerced) = match vt {
                    LlvmValTy::F64 => (LlvmValTy::F64, vr),
                    _ => (LlvmValTy::I64, self.coerce_to_i64_bits(vr, vt)),
                };
                if self.non_null_vals.contains(object) {
                    let fp = if *offset == 0 {
                        p
                    } else {
                        let g = self.fresh("sf");
                        let _ =
                            writeln!(self.body, "  {g} = getelementptr i8, ptr {p}, i64 {offset}");
                        g
                    };
                    let align = if *offset % 8 == 0 { 8 } else { 1 };
                    let _ = writeln!(
                        self.body,
                        "  store {} {coerced}, ptr {fp}, align {align}",
                        store_ty.as_ir()
                    );
                    return Ok(("0".to_string(), LlvmValTy::I64));
                }
                let ok_lbl = self.fresh_label("sf_ok");
                let null_lbl = self.fresh_label("sf_null");
                let merge_lbl = self.fresh_label("sf_m");
                let is_null = self.fresh("isnull");
                let _ = writeln!(self.body, "  {is_null} = icmp eq ptr {p}, null");
                let _ = writeln!(
                    self.body,
                    "  br i1 {is_null}, label %{null_lbl}, label %{ok_lbl}, !prof !0"
                );
                let _ = writeln!(self.body, "{ok_lbl}:");
                let fp = if *offset == 0 {
                    p
                } else {
                    let g = self.fresh("sf");
                    let _ = writeln!(self.body, "  {g} = getelementptr i8, ptr {p}, i64 {offset}");
                    g
                };
                let align = if *offset % 8 == 0 { 8 } else { 1 };
                let _ = writeln!(
                    self.body,
                    "  store {} {coerced}, ptr {fp}, align {align}",
                    store_ty.as_ir()
                );
                let _ = writeln!(self.body, "  br label %{merge_lbl}");
                let _ = writeln!(self.body, "{null_lbl}:");
                let set_err = self.ensure_extern(runtime_fn_signature("syntra_set_error")?);
                let _ = writeln!(
                    self.body,
                    "  call void {set_err}(ptr {})",
                    self.null_deref_sym
                );
                let _ = writeln!(self.body, "  br label %{merge_lbl}");
                let _ = writeln!(self.body, "{merge_lbl}:");
                ("0".to_string(), LlvmValTy::I64)
            }
            Op::AllocArray { len, .. } => {
                let (lr, lt) = self.get_val(*len)?;
                let len_i64 = self.coerce_to_i64_bits(lr, lt);
                let f = self.ensure_extern(runtime_fn_signature("syntra_alloc_array")?);
                let dp = self.fresh("arrp");
                let d = self.fresh("arr");
                let _ = writeln!(self.body, "  {dp} = call ptr {f}(i64 {len_i64})");
                let _ = writeln!(self.body, "  {d} = ptrtoint ptr {dp} to i64");
                self.ptr_regs.insert(inst.result, dp);
                (d, LlvmValTy::I64)
            }
            Op::ArrayLength { array } => {
                let ap = self.as_ptr(*array)?;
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
                let ap = self.as_ptr(*array)?;
                let (ir, it) = self.get_val(*index)?;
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
                let slow_val = if res_ty == LlvmValTy::F64 {
                    let getf =
                        self.ensure_extern(runtime_fn_signature("syntra_array_get_checked_float")?);
                    let sv = self.fresh("sgf");
                    let _ = writeln!(
                        self.body,
                        "  {sv} = call double {getf}(ptr {ap}, i64 {idx_i64})"
                    );
                    sv
                } else {
                    let geti =
                        self.ensure_extern(runtime_fn_signature("syntra_array_get_checked")?);
                    let raw = self.fresh("sgi");
                    let _ = writeln!(
                        self.body,
                        "  {raw} = call i64 {geti}(ptr {ap}, i64 {idx_i64})"
                    );
                    self.coerce_val(raw, LlvmValTy::I64, res_ty)
                };
                let _ = writeln!(self.body, "  br label %{merge_lbl}");

                let _ = writeln!(self.body, "{merge_lbl}:");
                let phi = self.fresh("gidx");
                let _ = writeln!(
                    self.body,
                    "  {phi} = phi {} [ {loaded}, %{load_lbl} ], [ {slow_val}, %{oob_lbl} ]",
                    res_ty.as_ir(),
                );
                (phi, res_ty)
            }
            Op::SetIndex { array, index, val } => {
                let ap = self.as_ptr(*array)?;
                let (ir, it) = self.get_val(*index)?;
                let idx_i64 = self.coerce_to_i64_bits(ir, it);
                let (vr, vt) = self.get_val(*val)?;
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
                let set = self.ensure_extern(runtime_fn_signature("syntra_array_set")?);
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
                } else if let Some(ext) = self.extern_sigs.get(func_name).copied() {
                    if ext.library.is_none() {
                        let c_params = ext
                            .param_c_types
                            .iter()
                            .map(|ct| ffi_c_type_to_cabi(*ct))
                            .collect();
                        let c_ret = ffi_c_type_to_cabi(ext.return_c_type);
                        self.ensure_extern(RuntimeFnSig {
                            c_name: ext.symbol.clone(),
                            params: c_params,
                            ret: c_ret,
                        })
                    } else {
                        return Err(BackendError::Module(format!(
                            "Cannot take direct function pointer to dynamically-loaded extern '{}'",
                            ext.name
                        )));
                    }
                } else {
                    self.ensure_extern(runtime_fn_signature(func_name)?)
                };
                let d = self.fresh("fnaddr");
                let _ = writeln!(self.body, "  {d} = ptrtoint ptr {sym} to i64");
                (d, LlvmValTy::I64)
            }
            Op::Guard {
                cond, deopt_target, ..
            } => {
                let (cr, ct) = self.get_val(*cond)?;
                let c = self.emit_cond_i1(cr, ct);
                let cont = self.fresh_label("guard_ok");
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
                        let (pr, pt) = self.get_val(*a)?;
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
                    let f = self.ensure_extern(runtime_fn_signature("syntra_concat_str_n")?);
                    let dp = self.fresh("concatnp");
                    let d = self.fresh("concatn");
                    let _ = writeln!(
                        self.body,
                        "  {dp} = call ptr {f}(ptr {parts_name}, ptr {lens_name}, i64 {count})"
                    );
                    let _ = writeln!(self.body, "  {d} = ptrtoint ptr {dp} to i64");
                    self.ptr_regs.insert(inst.result, dp);
                    return Ok((d, LlvmValTy::I64));
                }

                // Single-instruction UB-free LLVM math intrinsics (exact IEEE-754 & INT64_MIN parity)
                if func_name == "syntra_math_sqrt_f64" && args.len() == 1 {
                    let (ar, at) = self.get_val(args[0])?;
                    let af = self.coerce_val(ar, at, LlvmValTy::F64);
                    self.declared_intrinsics.insert(
                        "declare double @llvm.sqrt.f64(double) nounwind willreturn memory(none)",
                    );
                    let d = self.fresh("sqrt");
                    let _ = writeln!(self.body, "  {d} = call double @llvm.sqrt.f64(double {af})");
                    return Ok((d, LlvmValTy::F64));
                }
                if func_name == "syntra_math_abs_f64" && args.len() == 1 {
                    let (ar, at) = self.get_val(args[0])?;
                    let af = self.coerce_val(ar, at, LlvmValTy::F64);
                    self.declared_intrinsics.insert(
                        "declare double @llvm.fabs.f64(double) nounwind willreturn memory(none)",
                    );
                    let d = self.fresh("fabs");
                    let _ = writeln!(self.body, "  {d} = call double @llvm.fabs.f64(double {af})");
                    return Ok((d, LlvmValTy::F64));
                }
                if func_name == "syntra_math_min_f64" && args.len() == 2 {
                    let (a0r, a0t) = self.get_val(args[0])?;
                    let a0f = self.coerce_val(a0r, a0t, LlvmValTy::F64);
                    let (a1r, a1t) = self.get_val(args[1])?;
                    let a1f = self.coerce_val(a1r, a1t, LlvmValTy::F64);
                    self.declared_intrinsics.insert(
                        "declare double @llvm.minimum.f64(double, double) nounwind willreturn memory(none)",
                    );
                    let d = self.fresh("fmin");
                    let _ = writeln!(
                        self.body,
                        "  {d} = call double @llvm.minimum.f64(double {a0f}, double {a1f})"
                    );
                    return Ok((d, LlvmValTy::F64));
                }
                if func_name == "syntra_math_max_f64" && args.len() == 2 {
                    let (a0r, a0t) = self.get_val(args[0])?;
                    let a0f = self.coerce_val(a0r, a0t, LlvmValTy::F64);
                    let (a1r, a1t) = self.get_val(args[1])?;
                    let a1f = self.coerce_val(a1r, a1t, LlvmValTy::F64);
                    self.declared_intrinsics.insert(
                        "declare double @llvm.maximum.f64(double, double) nounwind willreturn memory(none)",
                    );
                    let d = self.fresh("fmax");
                    let _ = writeln!(
                        self.body,
                        "  {d} = call double @llvm.maximum.f64(double {a0f}, double {a1f})"
                    );
                    return Ok((d, LlvmValTy::F64));
                }
                if func_name == "syntra_math_abs" && args.len() == 1 {
                    let (ar, at) = self.get_val(args[0])?;
                    let ai = self.coerce_to_i64_bits(ar, at);
                    self.declared_intrinsics.insert(
                        "declare i64 @llvm.abs.i64(i64, i1 immarg) nounwind willreturn memory(none)",
                    );
                    let d = self.fresh("iabs");
                    let _ = writeln!(
                        self.body,
                        "  {d} = call i64 @llvm.abs.i64(i64 {ai}, i1 false)"
                    );
                    return Ok((d, LlvmValTy::I64));
                }
                if func_name == "syntra_math_min" && args.len() == 2 {
                    let (a0r, a0t) = self.get_val(args[0])?;
                    let a0i = self.coerce_to_i64_bits(a0r, a0t);
                    let (a1r, a1t) = self.get_val(args[1])?;
                    let a1i = self.coerce_to_i64_bits(a1r, a1t);
                    self.declared_intrinsics.insert(
                        "declare i64 @llvm.smin.i64(i64, i64) nounwind willreturn memory(none)",
                    );
                    let d = self.fresh("imin");
                    let _ = writeln!(
                        self.body,
                        "  {d} = call i64 @llvm.smin.i64(i64 {a0i}, i64 {a1i})"
                    );
                    return Ok((d, LlvmValTy::I64));
                }
                if func_name == "syntra_math_max" && args.len() == 2 {
                    let (a0r, a0t) = self.get_val(args[0])?;
                    let a0i = self.coerce_to_i64_bits(a0r, a0t);
                    let (a1r, a1t) = self.get_val(args[1])?;
                    let a1i = self.coerce_to_i64_bits(a1r, a1t);
                    self.declared_intrinsics.insert(
                        "declare i64 @llvm.smax.i64(i64, i64) nounwind willreturn memory(none)",
                    );
                    let d = self.fresh("imax");
                    let _ = writeln!(
                        self.body,
                        "  {d} = call i64 @llvm.smax.i64(i64 {a0i}, i64 {a1i})"
                    );
                    return Ok((d, LlvmValTy::I64));
                }

                // Standalone `syntra_array_push` fast path
                if func_name == "syntra_array_push" && args.len() == 2 {
                    let ap = self.as_ptr(args[0])?;
                    let (val_r, val_t) = self.get_val(args[1])?;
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
                    let push = self.ensure_extern(runtime_fn_signature("syntra_array_push")?);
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
                    return Ok((phi, LlvmValTy::I64));
                }

                // Declared `extern "C"` FFI function call
                if let Some(ext) = self.extern_sigs.get(func_name).copied() {
                    if let Some(lib_name) = &ext.library {
                        // Dynamic shared-library call via portable syntra_ffi_call_* bridge
                        let lib_sym = self.string_globals[lib_name].0.clone();
                        let sym_sym = self.string_globals[&ext.symbol].0.clone();
                        let mut f64_mask = 0i64;
                        let mut packed = Vec::with_capacity(8);
                        for i in 0..8 {
                            if let Some(a) = args.get(i) {
                                let (ar, at) = self.get_val(*a)?;
                                let expected_c =
                                    ext.param_c_types.get(i).copied().unwrap_or(FfiCType::I64);
                                match expected_c {
                                    FfiCType::F64 => {
                                        f64_mask |= 1i64 << i;
                                        let fval = self.coerce_val(ar, at, LlvmValTy::F64);
                                        let bits = self.coerce_to_i64_bits(fval, LlvmValTy::F64);
                                        packed.push(bits);
                                    }
                                    FfiCType::F32 => {
                                        // Bit i marks float slot; bit 8+i marks 32-bit C float (f32).
                                        f64_mask |= (1i64 << i) | (1i64 << (8 + i));
                                        let fval = self.coerce_val(ar, at, LlvmValTy::F64);
                                        let bits = self.coerce_to_i64_bits(fval, LlvmValTy::F64);
                                        packed.push(bits);
                                    }
                                    FfiCType::I32 => {
                                        let i64v = self.coerce_to_i64_bits(ar, at);
                                        let t32 = self.fresh("ffi_t32");
                                        let s64 = self.fresh("ffi_s64");
                                        let _ = writeln!(
                                            self.body,
                                            "  {t32} = trunc i64 {i64v} to i32"
                                        );
                                        let _ =
                                            writeln!(self.body, "  {s64} = sext i32 {t32} to i64");
                                        packed.push(s64);
                                    }
                                    FfiCType::U32 => {
                                        let i64v = self.coerce_to_i64_bits(ar, at);
                                        let t32 = self.fresh("ffi_u32");
                                        let z64 = self.fresh("ffi_z64");
                                        let _ = writeln!(
                                            self.body,
                                            "  {t32} = trunc i64 {i64v} to i32"
                                        );
                                        let _ =
                                            writeln!(self.body, "  {z64} = zext i32 {t32} to i64");
                                        packed.push(z64);
                                    }
                                    _ => {
                                        packed.push(self.coerce_to_i64_bits(ar, at));
                                    }
                                }
                            } else {
                                packed.push("0".to_string());
                            }
                        }
                        let argc = args.len() as i64;
                        let call_args = format!(
                            "ptr {lib_sym}, ptr {sym_sym}, i64 {argc}, i64 {f64_mask}, i64 {}, i64 {}, i64 {}, i64 {}, i64 {}, i64 {}, i64 {}, i64 {}",
                            packed[0], packed[1], packed[2], packed[3],
                            packed[4], packed[5], packed[6], packed[7]
                        );
                        return Ok(match ext.return_c_type {
                            FfiCType::Void => {
                                let f = self
                                    .ensure_extern(runtime_fn_signature("syntra_ffi_call_void")?);
                                let _ = writeln!(self.body, "  call void {f}({call_args})");
                                ("0".to_string(), LlvmValTy::I64)
                            }
                            FfiCType::F64 => {
                                let f = self
                                    .ensure_extern(runtime_fn_signature("syntra_ffi_call_f64")?);
                                let r = self.fresh("ffif");
                                let _ = writeln!(self.body, "  {r} = call double {f}({call_args})");
                                (r, LlvmValTy::F64)
                            }
                            FfiCType::F32 => {
                                let f = self
                                    .ensure_extern(runtime_fn_signature("syntra_ffi_call_f32")?);
                                let r = self.fresh("ffif32");
                                let _ = writeln!(self.body, "  {r} = call double {f}({call_args})");
                                (r, LlvmValTy::F64)
                            }
                            FfiCType::CString => {
                                let f = self
                                    .ensure_extern(runtime_fn_signature("syntra_ffi_call_str")?);
                                let rp = self.fresh("ffisp");
                                let r = self.fresh("ffis");
                                let _ = writeln!(self.body, "  {rp} = call ptr {f}({call_args})");
                                let _ = writeln!(self.body, "  {r} = ptrtoint ptr {rp} to i64");
                                self.ptr_regs.insert(inst.result, rp);
                                (r, LlvmValTy::I64)
                            }
                            FfiCType::Bool => {
                                let f = self
                                    .ensure_extern(runtime_fn_signature("syntra_ffi_call_bool")?);
                                let r = self.fresh("ffib");
                                let c = self.fresh("ffibc");
                                let b = self.fresh("ffib8");
                                let _ = writeln!(self.body, "  {r} = call i64 {f}({call_args})");
                                let _ = writeln!(self.body, "  {c} = icmp ne i64 {r}, 0");
                                let _ = writeln!(self.body, "  {b} = zext i1 {c} to i8");
                                (b, LlvmValTy::I8)
                            }
                            FfiCType::I32 => {
                                let f = self
                                    .ensure_extern(runtime_fn_signature("syntra_ffi_call_i32")?);
                                let r = self.fresh("ffii32");
                                let _ = writeln!(self.body, "  {r} = call i64 {f}({call_args})");
                                (r, LlvmValTy::I64)
                            }
                            FfiCType::U32 => {
                                let f = self
                                    .ensure_extern(runtime_fn_signature("syntra_ffi_call_u32")?);
                                let r = self.fresh("ffiu32");
                                let _ = writeln!(self.body, "  {r} = call i64 {f}({call_args})");
                                (r, LlvmValTy::I64)
                            }
                            FfiCType::I64 | FfiCType::Ptr => {
                                let f = self
                                    .ensure_extern(runtime_fn_signature("syntra_ffi_call_i64")?);
                                let r = self.fresh("ffii");
                                let _ = writeln!(self.body, "  {r} = call i64 {f}({call_args})");
                                (r, LlvmValTy::I64)
                            }
                        });
                    } else {
                        // Direct statically/system-linked C ABI call (exact width types, zero overhead)
                        let c_params: Vec<CAbiTy> = ext
                            .param_c_types
                            .iter()
                            .map(|ct| ffi_c_type_to_cabi(*ct))
                            .collect();
                        let c_ret = ffi_c_type_to_cabi(ext.return_c_type);
                        let sym = self.ensure_extern(RuntimeFnSig {
                            c_name: ext.symbol.clone(),
                            params: c_params.clone(),
                            ret: c_ret,
                        });
                        let mut arg_strs = Vec::with_capacity(args.len());
                        for (i, a) in args.iter().enumerate() {
                            let (ar, at) = self.get_val(*a)?;
                            match c_params.get(i).copied().unwrap_or(CAbiTy::I64) {
                                CAbiTy::F64 => {
                                    let c = self.coerce_val(ar, at, LlvmValTy::F64);
                                    arg_strs.push(format!("double {c}"));
                                }
                                CAbiTy::F32 => {
                                    let f64v = self.coerce_val(ar, at, LlvmValTy::F64);
                                    let f32v = self.fresh("ffif32a");
                                    let _ = writeln!(
                                        self.body,
                                        "  {f32v} = fptrunc double {f64v} to float"
                                    );
                                    arg_strs.push(format!("float {f32v}"));
                                }
                                CAbiTy::Ptr => {
                                    let p = self.as_ptr(*a)?;
                                    arg_strs.push(format!("ptr {p}"));
                                }
                                CAbiTy::I8 => {
                                    let c = self.coerce_val(ar, at, LlvmValTy::I8);
                                    arg_strs.push(format!("i8 {c}"));
                                }
                                CAbiTy::I32 => {
                                    let i64v = self.coerce_to_i64_bits(ar, at);
                                    let i32v = self.fresh("ffii32a");
                                    let _ =
                                        writeln!(self.body, "  {i32v} = trunc i64 {i64v} to i32");
                                    arg_strs.push(format!("i32 {i32v}"));
                                }
                                CAbiTy::I64 | CAbiTy::Void => {
                                    let c = self.coerce_to_i64_bits(ar, at);
                                    arg_strs.push(format!("i64 {c}"));
                                }
                            }
                        }
                        return Ok(match ext.return_c_type {
                            FfiCType::Void => {
                                let _ = writeln!(
                                    self.body,
                                    "  call void {sym}({})",
                                    arg_strs.join(", ")
                                );
                                ("0".to_string(), LlvmValTy::I64)
                            }
                            FfiCType::F64 => {
                                let r = self.fresh("ffif");
                                let _ = writeln!(
                                    self.body,
                                    "  {r} = call double {sym}({})",
                                    arg_strs.join(", ")
                                );
                                (r, LlvmValTy::F64)
                            }
                            FfiCType::F32 => {
                                let r32 = self.fresh("ffif32r");
                                let r64 = self.fresh("ffif64r");
                                let _ = writeln!(
                                    self.body,
                                    "  {r32} = call float {sym}({})",
                                    arg_strs.join(", ")
                                );
                                let _ =
                                    writeln!(self.body, "  {r64} = fpext float {r32} to double");
                                (r64, LlvmValTy::F64)
                            }
                            FfiCType::CString => {
                                let raw = self.fresh("ffic");
                                let _ = writeln!(
                                    self.body,
                                    "  {raw} = call ptr {sym}({})",
                                    arg_strs.join(", ")
                                );
                                let conv = self.ensure_extern(runtime_fn_signature(
                                    "syntra_ffi_cstr_to_string",
                                )?);
                                let owned = self.fresh("ffis");
                                let as_i64 = self.fresh("ffisi");
                                let _ =
                                    writeln!(self.body, "  {owned} = call ptr {conv}(ptr {raw})");
                                let _ =
                                    writeln!(self.body, "  {as_i64} = ptrtoint ptr {owned} to i64");
                                self.ptr_regs.insert(inst.result, owned);
                                (as_i64, LlvmValTy::I64)
                            }
                            FfiCType::Ptr => {
                                let raw = self.fresh("ffip");
                                let as_i64 = self.fresh("ffipi");
                                let _ = writeln!(
                                    self.body,
                                    "  {raw} = call ptr {sym}({})",
                                    arg_strs.join(", ")
                                );
                                let _ =
                                    writeln!(self.body, "  {as_i64} = ptrtoint ptr {raw} to i64");
                                self.ptr_regs.insert(inst.result, raw);
                                (as_i64, LlvmValTy::I64)
                            }
                            FfiCType::Bool => {
                                let raw = self.fresh("ffib");
                                let c = self.fresh("ffibc");
                                let b = self.fresh("ffib8");
                                let _ = writeln!(
                                    self.body,
                                    "  {raw} = call i8 {sym}({})",
                                    arg_strs.join(", ")
                                );
                                let _ = writeln!(self.body, "  {c} = icmp ne i8 {raw}, 0");
                                let _ = writeln!(self.body, "  {b} = zext i1 {c} to i8");
                                (b, LlvmValTy::I8)
                            }
                            FfiCType::I32 => {
                                let r32 = self.fresh("ffii32r");
                                let r64 = self.fresh("ffii64r");
                                let _ = writeln!(
                                    self.body,
                                    "  {r32} = call i32 {sym}({})",
                                    arg_strs.join(", ")
                                );
                                let _ = writeln!(self.body, "  {r64} = sext i32 {r32} to i64");
                                (r64, LlvmValTy::I64)
                            }
                            FfiCType::U32 => {
                                let r32 = self.fresh("ffiu32r");
                                let r64 = self.fresh("ffiu64r");
                                let _ = writeln!(
                                    self.body,
                                    "  {r32} = call i32 {sym}({})",
                                    arg_strs.join(", ")
                                );
                                let _ = writeln!(self.body, "  {r64} = zext i32 {r32} to i64");
                                (r64, LlvmValTy::I64)
                            }
                            FfiCType::I64 => {
                                let r = self.fresh("ffii");
                                let _ = writeln!(
                                    self.body,
                                    "  {r} = call i64 {sym}({})",
                                    arg_strs.join(", ")
                                );
                                (r, LlvmValTy::I64)
                            }
                        });
                    }
                }

                // Direct user-defined Syntra function call
                if let Some((param_tys, ret_ty)) = self.user_sigs.get(func_name).cloned() {
                    let sym = llvm_symbol(func_name);
                    let mut arg_strs = Vec::with_capacity(args.len());
                    for (i, a) in args.iter().enumerate() {
                        let (ar, at) = self.get_val(*a)?;
                        let expected = param_tys.get(i).copied().unwrap_or(at);
                        let coerced = self.coerce_val(ar, at, expected);
                        arg_strs.push(format!("{} {coerced}", expected.as_ir()));
                    }
                    if ret_ty == LlvmValTy::Void {
                        let _ = writeln!(self.body, "  call void {sym}({})", arg_strs.join(", "));
                        return Ok(("0".to_string(), LlvmValTy::I64));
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
                    return Ok((res, expected_inst_ty));
                }

                // External C runtime function call
                let sig = runtime_fn_signature(func_name)?;
                if sig.params.len() != args.len() {
                    return Err(BackendError::Module(format!(
                        "LLVM codegen error: runtime call '{}' expects {} arguments, got {}",
                        sig.c_name,
                        sig.params.len(),
                        args.len()
                    )));
                }
                let sym = self.ensure_extern(sig.clone());
                let mut arg_strs = Vec::with_capacity(args.len());
                for (i, a) in args.iter().enumerate() {
                    let (ar, at) = self.get_val(*a)?;
                    let expected = sig.params[i];
                    match expected {
                        CAbiTy::F64 => {
                            let c = self.coerce_val(ar, at, LlvmValTy::F64);
                            arg_strs.push(format!("double {c}"));
                        }
                        CAbiTy::F32 => {
                            let f64v = self.coerce_val(ar, at, LlvmValTy::F64);
                            let f32v = self.fresh("f32arg");
                            let _ =
                                writeln!(self.body, "  {f32v} = fptrunc double {f64v} to float");
                            arg_strs.push(format!("float {f32v}"));
                        }
                        CAbiTy::Ptr => {
                            let p = self.as_ptr(*a)?;
                            arg_strs.push(format!("ptr {p}"));
                        }
                        CAbiTy::I8 => {
                            let c = self.coerce_val(ar, at, LlvmValTy::I8);
                            arg_strs.push(format!("i8 {c}"));
                        }
                        CAbiTy::I32 => {
                            let i64v = self.coerce_to_i64_bits(ar, at);
                            let i32v = self.fresh("i32arg");
                            let _ = writeln!(self.body, "  {i32v} = trunc i64 {i64v} to i32");
                            arg_strs.push(format!("i32 {i32v}"));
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
                    CAbiTy::F32 => {
                        let raw = self.fresh("ccallf32");
                        let f64v = self.fresh("ccallf64");
                        let _ = writeln!(
                            self.body,
                            "  {raw} = call float {sym}({})",
                            arg_strs.join(", ")
                        );
                        let _ = writeln!(self.body, "  {f64v} = fpext float {raw} to double");
                        let expected_inst_ty = match LlvmValTy::from_sir(&inst.ty) {
                            LlvmValTy::Void => LlvmValTy::F64,
                            other => other,
                        };
                        let res = self.coerce_val(f64v, LlvmValTy::F64, expected_inst_ty);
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
                    CAbiTy::I8 => {
                        let raw = self.fresh("ccallb");
                        let _ = writeln!(
                            self.body,
                            "  {raw} = call i8 {sym}({})",
                            arg_strs.join(", ")
                        );
                        let expected_inst_ty = match LlvmValTy::from_sir(&inst.ty) {
                            LlvmValTy::Void => LlvmValTy::I8,
                            other => other,
                        };
                        let res = self.coerce_val(raw, LlvmValTy::I8, expected_inst_ty);
                        (res, expected_inst_ty)
                    }
                    CAbiTy::I32 => {
                        let raw = self.fresh("ccalli32");
                        let ext = self.fresh("ccalli64");
                        let _ = writeln!(
                            self.body,
                            "  {raw} = call i32 {sym}({})",
                            arg_strs.join(", ")
                        );
                        let _ = writeln!(self.body, "  {ext} = sext i32 {raw} to i64");
                        let expected_inst_ty = match LlvmValTy::from_sir(&inst.ty) {
                            LlvmValTy::Void => LlvmValTy::I64,
                            other => other,
                        };
                        let res = self.coerce_val(ext, LlvmValTy::I64, expected_inst_ty);
                        (res, expected_inst_ty)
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
        };
        Ok(out)
    }
}

fn ffi_c_type_to_cabi(ct: FfiCType) -> CAbiTy {
    match ct {
        FfiCType::Void => CAbiTy::Void,
        FfiCType::I32 | FfiCType::U32 => CAbiTy::I32,
        FfiCType::I64 => CAbiTy::I64,
        FfiCType::F32 => CAbiTy::F32,
        FfiCType::F64 => CAbiTy::F64,
        FfiCType::Bool => CAbiTy::I8,
        FfiCType::Ptr | FfiCType::CString => CAbiTy::Ptr,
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

pub(crate) fn detect_native_target_cpu() -> Option<&'static str> {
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
        // Do NOT pin a generic `"target-cpu"="x86-64"` when `-march=native` / `-mcpu=native`
        // was requested and probing failed, as function attributes override clang's CLI flags.
        return "attributes #0 = { nounwind }".to_string();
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
    for ext in &sir_module.extern_funcs {
        for s in ext.library.iter().chain(std::iter::once(&ext.symbol)) {
            if !string_globals.contains_key(s) {
                let idx = ordered_strings.len();
                let sym = format!("@.str.{idx}");
                let byte_len = s.len() + 1;
                string_globals.insert(s.clone(), (sym.clone(), byte_len));
                ordered_strings.push((sym, s.clone(), byte_len));
            }
        }
    }
    let null_deref_msg = "Null object dereference".to_string();
    let null_deref_sym = if let Some((sym, _)) = string_globals.get(&null_deref_msg) {
        sym.clone()
    } else {
        let idx = ordered_strings.len();
        let sym = format!("@.str.{idx}");
        let byte_len = null_deref_msg.len() + 1;
        string_globals.insert(null_deref_msg.clone(), (sym.clone(), byte_len));
        ordered_strings.push((sym.clone(), null_deref_msg, byte_len));
        sym
    };

    // 2. Collect all user-defined and extern function signatures.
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
    let extern_sigs: HashMap<String, &SirExternFunc> = sir_module
        .extern_funcs
        .iter()
        .map(|e| (e.name.clone(), e))
        .collect();

    // 3. Emit all functions and gather referenced C runtime declarations & intrinsics.
    let mut declared_externs: BTreeMap<String, RuntimeFnSig> = BTreeMap::new();
    let mut declared_intrinsics: BTreeSet<&'static str> = BTreeSet::new();
    let mut functions_ir = String::new();
    for func in &sir_module.functions {
        let emitter = FnEmitter {
            sir_module,
            user_sigs: &user_sigs,
            extern_sigs: &extern_sigs,
            string_globals: &string_globals,
            null_deref_sym: &null_deref_sym,
            declared_externs: &mut declared_externs,
            declared_intrinsics: &mut declared_intrinsics,
            body: String::new(),
            tmp_counter: 0,
            val_regs: HashMap::new(),
            ptr_regs: HashMap::new(),
            non_null_vals: HashSet::new(),
            const_str_lens: HashMap::new(),
            stack_slots: HashMap::new(),
            concat_slots: HashMap::new(),
            has_fused_ops: false,
            cur_block_err_clean: false,
        };
        functions_ir.push_str(&emitter.emit_function(func)?);
    }

    // 4. Assemble final LLVM IR module.
    let mut ir = String::with_capacity(functions_ir.len() + 4096);
    let _ = writeln!(ir, "; Syntra UB-free LLVM IR (--release backend)");
    let _ = writeln!(
        ir,
        "source_filename = \"{}\"",
        sanitize_ident(&sir_module.name)
    );
    let triple_str = target
        .map(|t| t.to_string())
        .unwrap_or_else(|| target_lexicon::Triple::host().to_string());
    let _ = writeln!(ir, "target triple = \"{triple_str}\"\n");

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
    static OBJ_LL_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = OBJ_LL_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let pid = std::process::id();
    let ir_text = emit_module_llvm_ir_with_options(sir_module, target, native_cpu)?;
    let stem = output_obj
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("syntra_mod");
    let ll_path = output_obj.with_file_name(format!(".{stem}.{pid}.{seq}.tmp.ll"));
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
        | "syntra_math_clamp_f64" => " nounwind willreturn memory(none)",
        // libm pow/sqrt may touch errno on domain errors, so omit memory(none).
        "syntra_math_pow_f64" | "syntra_math_sqrt_f64" => " nounwind willreturn",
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
    compile_and_link_llvm_release_full(sir_module, output_binary, target, native_cpu, &[])
}

/// Compiles and links a `SirModule` via UB-free LLVM IR with optional host-native CPU tuning and extra C libraries.
pub fn compile_and_link_llvm_release_full(
    sir_module: &SirModule,
    output_binary: &Path,
    target: Option<&str>,
    native_cpu: bool,
    link_libs: &[String],
) -> Result<bool, BackendError> {
    const RT_SOURCE: &str = include_str!("../../runtime/native/syntra_rt.c");
    const TLS_SOURCE: &str = include_str!("../../runtime/native/syntra_tls.c");
    const FFI_SOURCE: &str = include_str!("../../runtime/native/syntra_ffi.c");
    const DB_SOURCE: &str = include_str!("../../runtime/native/syntra_db.c");
    const CRYPTO_SOURCE: &str = include_str!("../../runtime/native/syntra_crypto.c");
    const IO_SOURCE: &str = include_str!("../../runtime/native/syntra_io.c");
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
            let ffi_o = crate::compiler::ensure_cached_runtime_object(
                "syntra_ffi",
                FFI_SOURCE,
                None,
                linux_target,
                seq,
            )
            .ok()
            .flatten();
            let db_o = crate::compiler::ensure_cached_runtime_object(
                "syntra_db",
                DB_SOURCE,
                None,
                linux_target,
                seq,
            )
            .ok()
            .flatten();
            let crypto_o = crate::compiler::ensure_cached_runtime_object(
                "syntra_crypto",
                CRYPTO_SOURCE,
                None,
                linux_target,
                seq,
            )
            .ok()
            .flatten();
            let io_o = crate::compiler::ensure_cached_runtime_object(
                "syntra_io",
                IO_SOURCE,
                None,
                linux_target,
                seq,
            )
            .ok()
            .flatten();

            if let (Some(tls_o), Some(ffi_o), Some(db_o), Some(crypto_o), Some(io_o)) =
                (tls_o, ffi_o, db_o, crypto_o, io_o)
            {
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
                            .arg(&ffi_o)
                            .arg(&db_o)
                            .arg(&crypto_o)
                            .arg(&io_o)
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
                            link_cmd.arg("-lbcrypt").arg("-lws2_32").arg("-lcrypt32");
                        } else {
                            link_cmd.arg("-lm").arg("-lpthread");
                        }
                        for lib in link_libs {
                            link_cmd.arg(format!("-l{lib}"));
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

    // Standard non-LTO LLVM -O3 fallback path (unique temp object file to avoid parallel races).
    let pid = std::process::id();
    let bin_stem = output_binary
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("syntra_bin");
    let temp_obj = output_binary.with_file_name(format!(".{bin_stem}.{pid}.{seq}.tmp.o"));
    compile_module_to_object_llvm_with_options(sir_module, &temp_obj, target, use_native_cpu)?;
    let link_res =
        crate::compiler::link_executable_with_libs(&temp_obj, output_binary, target, link_libs);
    let _ = fs::remove_file(&temp_obj);
    link_res?;
    Ok(false)
}
