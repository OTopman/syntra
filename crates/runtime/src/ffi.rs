use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};
use syntra_syntax::ast::ExternFuncDecl;

use crate::value::Value;

extern "C" {
    fn syntra_ffi_resolve_symbol(
        library: *const c_char,
        symbol: *const c_char,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> *mut c_void;

    fn syntra_ffi_invoke_raw(
        fn_ptr: *mut c_void,
        argc: c_int,
        f64_mask: u32,
        ret_kind: c_int,
        i_args: *const i64,
        f_args: *const f64,
        out_i64: *mut i64,
        out_f64: *mut f64,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> c_int;
}

fn c_err_to_string(buf: &[c_char]) -> String {
    let bytes: Vec<u8> = buf
        .iter()
        .take_while(|&&b| b != 0)
        .map(|&b| b as u8)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Safely invokes a declared `extern "C"` function from the interpreter.
pub fn invoke_extern_func(ext: &ExternFuncDecl, args: &[Value]) -> Result<Value, String> {
    if ext.abi != "C" {
        return Err(format!("Unsupported extern ABI '{}'", ext.abi));
    }
    if args.len() != ext.params.len() {
        return Err(format!(
            "Extern C function '{}' expects {} arguments, got {}",
            ext.name,
            ext.params.len(),
            args.len()
        ));
    }
    if args.len() > 8 {
        return Err(format!(
            "Extern C function '{}' exceeds maximum FFI arity of 8",
            ext.name
        ));
    }

    let c_lib = match &ext.library {
        Some(lib) => Some(CString::new(lib.as_str()).map_err(|_| "Invalid FFI library name")?),
        None => None,
    };
    let c_sym = CString::new(ext.symbol.as_str()).map_err(|_| "Invalid FFI symbol name")?;

    let mut err_buf = [0 as c_char; 512];
    let fn_ptr = unsafe {
        syntra_ffi_resolve_symbol(
            c_lib.as_ref().map_or(std::ptr::null(), |s| s.as_ptr()),
            c_sym.as_ptr(),
            err_buf.as_mut_ptr(),
            err_buf.len(),
        )
    };
    if fn_ptr.is_null() {
        return Err(c_err_to_string(&err_buf));
    }

    // Keep owned CString buffers alive across the C call.
    let mut owned_cstrs: Vec<CString> = Vec::new();
    let mut i_args = [0i64; 8];
    let mut f_args = [0.0f64; 8];
    let mut f64_mask = 0u32;

    for (idx, (param, val)) in ext.params.iter().zip(args.iter()).enumerate() {
        match param.ty.name.as_str() {
            "float" | "f64" => {
                f64_mask |= 1u32 << idx;
                f_args[idx] = match val {
                    Value::Float(f) => *f,
                    Value::Int(i) => *i as f64,
                    _ => {
                        return Err(format!(
                            "FFI parameter '{}' of '{}' expects float",
                            param.name, ext.name
                        ));
                    }
                };
            }
            "f32" => {
                // Bit `idx` marks floating-point slot; bit `8 + idx` marks 32-bit C `float` (f32).
                f64_mask |= (1u32 << idx) | (1u32 << (8 + idx));
                f_args[idx] = match val {
                    Value::Float(f) => *f,
                    Value::Int(i) => *i as f64,
                    _ => {
                        return Err(format!(
                            "FFI parameter '{}' of '{}' expects f32",
                            param.name, ext.name
                        ));
                    }
                };
            }
            "int" | "i64" | "c_ptr" | "ptr" => {
                i_args[idx] = match val {
                    Value::Int(i) => *i,
                    Value::Bool(b) => i64::from(*b),
                    _ => {
                        return Err(format!(
                            "FFI parameter '{}' of '{}' expects int",
                            param.name, ext.name
                        ));
                    }
                };
            }
            "i32" | "c_int" => {
                i_args[idx] = match val {
                    Value::Int(i) => (*i as i32) as i64,
                    Value::Bool(b) => i64::from(*b),
                    _ => {
                        return Err(format!(
                            "FFI parameter '{}' of '{}' expects i32",
                            param.name, ext.name
                        ));
                    }
                };
            }
            "u32" | "c_uint" => {
                i_args[idx] = match val {
                    Value::Int(i) => (*i as u32) as i64,
                    Value::Bool(b) => i64::from(*b),
                    _ => {
                        return Err(format!(
                            "FFI parameter '{}' of '{}' expects u32",
                            param.name, ext.name
                        ));
                    }
                };
            }
            "bool" | "c_bool" => {
                i_args[idx] = match val {
                    Value::Bool(b) => i64::from(*b),
                    Value::Int(i) => i64::from(*i != 0),
                    _ => {
                        return Err(format!(
                            "FFI parameter '{}' of '{}' expects bool",
                            param.name, ext.name
                        ));
                    }
                };
            }
            "string" => {
                let s = match val {
                    Value::String(s) => s.as_str(),
                    _ => {
                        return Err(format!(
                            "FFI parameter '{}' of '{}' expects string",
                            param.name, ext.name
                        ));
                    }
                };
                let cs = CString::new(s).map_err(|_| {
                    format!(
                        "FFI string argument '{}' of '{}' contains interior NUL byte",
                        param.name, ext.name
                    )
                })?;
                i_args[idx] = cs.as_ptr() as usize as i64;
                owned_cstrs.push(cs);
            }
            other => {
                return Err(format!(
                    "Unsupported FFI parameter type '{other}' in '{}'",
                    ext.name
                ));
            }
        }
    }

    let ret_name = ext
        .return_type
        .as_ref()
        .map(|t| t.name.as_str())
        .unwrap_or("void");
    let ret_kind: c_int = match ret_name {
        "void" => 0,
        "int" | "i64" => 1,
        "float" | "f64" => 2,
        "i32" | "c_int" => 3,
        "u32" | "c_uint" => 4,
        "bool" | "c_bool" => 5,
        "string" | "c_ptr" | "ptr" => 6,
        "f32" => 7,
        other => {
            return Err(format!(
                "Unsupported FFI return type '{other}' in '{}'",
                ext.name
            ));
        }
    };

    let mut out_i64 = 0i64;
    let mut out_f64 = 0.0f64;
    let ok = unsafe {
        syntra_ffi_invoke_raw(
            fn_ptr,
            args.len() as c_int,
            f64_mask,
            ret_kind,
            i_args.as_ptr(),
            f_args.as_ptr(),
            &mut out_i64,
            &mut out_f64,
            err_buf.as_mut_ptr(),
            err_buf.len(),
        )
    };
    drop(owned_cstrs);

    if ok == 0 {
        return Err(c_err_to_string(&err_buf));
    }

    match ret_name {
        "void" => Ok(Value::Void),
        "int" | "i64" | "i32" | "c_int" | "u32" | "c_uint" | "c_ptr" | "ptr" => {
            Ok(Value::Int(out_i64))
        }
        "bool" | "c_bool" => Ok(Value::Bool(out_i64 != 0)),
        "float" | "f64" | "f32" => Ok(Value::Float(out_f64)),
        "string" => {
            let ptr = out_i64 as usize as *const c_char;
            if ptr.is_null() {
                Ok(Value::String(String::new()))
            } else {
                let s = unsafe { CStr::from_ptr(ptr) }
                    .to_string_lossy()
                    .into_owned();
                Ok(Value::String(s))
            }
        }
        _ => Ok(Value::Void),
    }
}
