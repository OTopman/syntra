use crate::code_cache::SpecialisationIdentity;
use crate::guards::{DynamicGuard, GuardManager, TypeTag};
use crate::value::Value;
use cranelift_codegen::control::ControlPlane;
use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::{
    types, AbiParam, InstBuilder, MemFlags, UserFuncName, Value as ClValue,
};
use cranelift_codegen::isa::CallConv;
use cranelift_codegen::settings::{self, Configurable};
use cranelift_codegen::Context;
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Arc;
use syntra_syntax::ast::{BinaryOp, Block, Expr, FunctionDecl, Stmt, TypeRef, UnaryOp};

extern "C" {
    fn syntra_jit_alloc_exec(code: *const u8, len: usize) -> *mut c_void;
    fn syntra_jit_free_exec(ptr: *mut c_void, len: usize);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JitScalarType {
    Int,
    Float,
    Bool,
    Void,
}

impl JitScalarType {
    fn from_typeref(ty: &TypeRef) -> Option<Self> {
        if ty.is_array || !ty.generic_args.is_empty() {
            return None;
        }
        match ty.name.as_str() {
            "int" => Some(Self::Int),
            "float" => Some(Self::Float),
            "bool" => Some(Self::Bool),
            "void" => Some(Self::Void),
            _ => None,
        }
    }

    fn cl_type(self) -> types::Type {
        match self {
            Self::Int => types::I64,
            Self::Float => types::F64,
            Self::Bool => types::I8,
            Self::Void => types::I64,
        }
    }

    fn guard_tag(self) -> Option<TypeTag> {
        match self {
            Self::Int => Some(TypeTag::Int),
            Self::Float => Some(TypeTag::Float),
            Self::Bool => Some(TypeTag::Bool),
            Self::Void => None,
        }
    }

    fn encode_arg(self, val: &Value) -> Option<i64> {
        match (self, val) {
            (Self::Int, Value::Int(i)) => Some(*i),
            (Self::Float, Value::Float(f)) => Some(f.to_bits() as i64),
            (Self::Bool, Value::Bool(b)) => Some(i64::from(*b)),
            _ => None,
        }
    }

    fn decode_result(self, raw: i64) -> Value {
        match self {
            Self::Int => Value::Int(raw),
            Self::Float => Value::Float(f64::from_bits(raw as u64)),
            Self::Bool => Value::Bool(raw != 0),
            Self::Void => Value::Void,
        }
    }
}

#[derive(Debug)]
struct JitExecRegion {
    ptr: *mut c_void,
    len: usize,
}

// SAFETY: Compiled JIT code is pure immutable RX machine code freed once on final Arc drop.
unsafe impl Send for JitExecRegion {}
unsafe impl Sync for JitExecRegion {}

impl Drop for JitExecRegion {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe {
                syntra_jit_free_exec(self.ptr, self.len);
            }
            self.ptr = std::ptr::null_mut();
        }
    }
}

/// Real Cranelift-compiled native specialization stored in W^X executable memory.
#[derive(Debug, Clone)]
pub struct CompiledJitFunction {
    pub identity: SpecialisationIdentity,
    pub param_types: Vec<JitScalarType>,
    pub return_type: JitScalarType,
    pub guards: Vec<DynamicGuard>,
    pub code_size_bytes: usize,
    region: Arc<JitExecRegion>,
}

impl CompiledJitFunction {
    /// Executes the specialized native function.
    /// Returns `Some(Value)` on clean execution, or `None` if a runtime safety guard
    /// (such as division/modulo by zero) triggers a deoptimization fallback.
    pub fn execute(&self, args: &[Value]) -> Option<Value> {
        if args.len() != self.param_types.len() {
            return None;
        }
        let mut packed = [0i64; 16];
        if args.len() > packed.len() {
            return None;
        }
        for (idx, (ty, val)) in self.param_types.iter().zip(args.iter()).enumerate() {
            packed[idx] = ty.encode_arg(val)?;
        }
        let mut out_raw: i64 = 0;
        let entry: extern "C" fn(*const i64, *mut i64) -> i64 =
            unsafe { std::mem::transmute(self.region.ptr) };
        let status = entry(packed.as_ptr(), &mut out_raw);
        if status != 0 {
            return None;
        }
        Some(self.return_type.decode_result(out_raw))
    }
}

struct JitVar {
    cl_var: Variable,
    ty: JitScalarType,
}

struct AstJitLowerer<'a> {
    builder: FunctionBuilder<'a>,
    ptr_type: types::Type,
    out_ptr: ClValue,
    deopt_block: cranelift_codegen::ir::Block,
    return_type: JitScalarType,
    next_var_id: usize,
    scopes: Vec<HashMap<String, JitVar>>,
    terminated: bool,
}

impl<'a> AstJitLowerer<'a> {
    fn new(
        mut builder: FunctionBuilder<'a>,
        ptr_type: types::Type,
        args_ptr: ClValue,
        out_ptr: ClValue,
        params: &[(String, JitScalarType)],
        return_type: JitScalarType,
    ) -> Result<Self, ()> {
        let entry_bb = builder.create_block();
        let body_bb = builder.create_block();
        let deopt_bb = builder.create_block();
        builder.append_block_params_for_function_params(entry_bb);
        builder.switch_to_block(entry_bb);

        // Extract entry parameters from packed args_ptr[i].
        let entry_params = builder.block_params(entry_bb);
        let args_val = entry_params[0];
        let out_val = entry_params[1];
        let _ = (args_ptr, out_ptr);

        let mut scope = HashMap::new();
        let mut next_var_id = 0usize;
        for (idx, (name, ty)) in params.iter().enumerate() {
            let var = builder.declare_var(ty.cl_type());
            next_var_id += 1;
            let raw = builder
                .ins()
                .load(types::I64, MemFlags::new(), args_val, (idx as i32) * 8);
            let typed = match ty {
                JitScalarType::Int => raw,
                JitScalarType::Float => builder.ins().bitcast(types::F64, MemFlags::new(), raw),
                JitScalarType::Bool => builder.ins().ireduce(types::I8, raw),
                JitScalarType::Void => return Err(()),
            };
            builder.def_var(var, typed);
            scope.insert(
                name.clone(),
                JitVar {
                    cl_var: var,
                    ty: *ty,
                },
            );
        }
        builder.ins().jump(body_bb, &[]);

        // Build deopt exit block returning status 1.
        builder.switch_to_block(deopt_bb);
        let one = builder.ins().iconst(types::I64, 1);
        builder.ins().return_(&[one]);

        builder.switch_to_block(body_bb);
        Ok(Self {
            builder,
            ptr_type,
            out_ptr: out_val,
            deopt_block: deopt_bb,
            return_type,
            next_var_id,
            scopes: vec![scope],
            terminated: false,
        })
    }

    fn declare(&mut self, name: &str, ty: JitScalarType) -> Variable {
        let var = self.builder.declare_var(ty.cl_type());
        self.next_var_id += 1;
        if let Some(top) = self.scopes.last_mut() {
            top.insert(name.to_string(), JitVar { cl_var: var, ty });
        }
        var
    }

    fn lookup(&self, name: &str) -> Option<(Variable, JitScalarType)> {
        for scope in self.scopes.iter().rev() {
            if let Some(v) = scope.get(name) {
                return Some((v.cl_var, v.ty));
            }
        }
        None
    }

    fn lower_block(&mut self, block: &Block) -> Result<(), ()> {
        let _ = self.ptr_type;
        self.scopes.push(HashMap::new());
        for stmt in &block.statements {
            if self.terminated {
                break;
            }
            self.lower_stmt(stmt)?;
        }
        self.scopes.pop();
        Ok(())
    }

    fn lower_stmt(&mut self, stmt: &Stmt) -> Result<(), ()> {
        match stmt {
            Stmt::VarDecl { ty, name, init, .. } => {
                let (val, val_ty) = self.lower_expr(init)?;
                let decl_ty = if matches!(ty.name.as_str(), "var" | "any" | "")
                    && !ty.is_array
                    && ty.generic_args.is_empty()
                {
                    if val_ty == JitScalarType::Void {
                        return Err(());
                    }
                    val_ty
                } else {
                    let explicit = JitScalarType::from_typeref(ty).ok_or(())?;
                    if explicit == JitScalarType::Void {
                        return Err(());
                    }
                    explicit
                };
                let coerced = self.coerce(val, val_ty, decl_ty)?;
                let var = self.declare(name, decl_ty);
                self.builder.def_var(var, coerced);
                Ok(())
            }
            Stmt::Assignment { target, value, .. } => {
                let Expr::Variable(name, _) = target else {
                    return Err(());
                };
                let (var, var_ty) = self.lookup(name).ok_or(())?;
                let (val, val_ty) = self.lower_expr(value)?;
                let coerced = self.coerce(val, val_ty, var_ty)?;
                self.builder.def_var(var, coerced);
                Ok(())
            }
            Stmt::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                let (cond_val, cond_ty) = self.lower_expr(condition)?;
                let cond_i8 = self.coerce(cond_val, cond_ty, JitScalarType::Bool)?;
                let then_bb = self.builder.create_block();
                let else_bb = self.builder.create_block();
                let merge_bb = self.builder.create_block();
                self.builder.ins().brif(cond_i8, then_bb, &[], else_bb, &[]);

                self.builder.switch_to_block(then_bb);
                self.terminated = false;
                self.lower_block(then_branch)?;
                let then_term = self.terminated;
                if !then_term {
                    self.builder.ins().jump(merge_bb, &[]);
                }

                self.builder.switch_to_block(else_bb);
                self.terminated = false;
                if let Some(eb) = else_branch {
                    self.lower_block(eb)?;
                }
                let else_term = self.terminated;
                if !else_term {
                    self.builder.ins().jump(merge_bb, &[]);
                }

                self.builder.seal_block(then_bb);
                self.builder.seal_block(else_bb);
                if then_term && else_term {
                    self.builder.seal_block(merge_bb);
                    self.terminated = true;
                } else {
                    self.builder.switch_to_block(merge_bb);
                    self.builder.seal_block(merge_bb);
                    self.terminated = false;
                }
                Ok(())
            }
            Stmt::While {
                condition, body, ..
            } => {
                let head_bb = self.builder.create_block();
                let body_bb = self.builder.create_block();
                let exit_bb = self.builder.create_block();

                self.builder.ins().jump(head_bb, &[]);
                self.builder.switch_to_block(head_bb);
                let (cond_val, cond_ty) = self.lower_expr(condition)?;
                let cond_i8 = self.coerce(cond_val, cond_ty, JitScalarType::Bool)?;
                self.builder.ins().brif(cond_i8, body_bb, &[], exit_bb, &[]);

                self.builder.switch_to_block(body_bb);
                self.terminated = false;
                self.lower_block(body)?;
                if !self.terminated {
                    self.builder.ins().jump(head_bb, &[]);
                }
                self.builder.seal_block(body_bb);
                self.builder.seal_block(head_bb);

                self.builder.switch_to_block(exit_bb);
                self.builder.seal_block(exit_bb);
                self.terminated = false;
                Ok(())
            }
            Stmt::For {
                init,
                condition,
                update,
                body,
                ..
            } => {
                self.scopes.push(HashMap::new());
                if let Some(i) = init {
                    self.lower_stmt(i)?;
                    if self.terminated {
                        self.scopes.pop();
                        return Ok(());
                    }
                }
                let head_bb = self.builder.create_block();
                let body_bb = self.builder.create_block();
                let exit_bb = condition.as_ref().map(|_| self.builder.create_block());

                self.builder.ins().jump(head_bb, &[]);
                self.builder.switch_to_block(head_bb);
                if let Some(c) = condition {
                    let (cond_val, cond_ty) = self.lower_expr(c)?;
                    let cond_i8 = self.coerce(cond_val, cond_ty, JitScalarType::Bool)?;
                    self.builder.ins().brif(
                        cond_i8,
                        body_bb,
                        &[],
                        exit_bb.expect("exit_bb present with condition"),
                        &[],
                    );
                } else {
                    self.builder.ins().jump(body_bb, &[]);
                }

                self.builder.switch_to_block(body_bb);
                self.terminated = false;
                self.lower_block(body)?;
                if !self.terminated {
                    if let Some(u) = update {
                        self.lower_stmt(u)?;
                    }
                    if !self.terminated {
                        self.builder.ins().jump(head_bb, &[]);
                    }
                }
                self.builder.seal_block(body_bb);
                self.builder.seal_block(head_bb);

                if let Some(ebb) = exit_bb {
                    self.builder.switch_to_block(ebb);
                    self.builder.seal_block(ebb);
                    self.terminated = false;
                } else {
                    self.terminated = true;
                }
                self.scopes.pop();
                Ok(())
            }
            Stmt::Return { value, .. } => {
                self.emit_return(value.as_ref())?;
                self.terminated = true;
                Ok(())
            }
            Stmt::Expr { expr, .. } => {
                let _ = self.lower_expr(expr)?;
                Ok(())
            }
            Stmt::ForIn { .. }
            | Stmt::TryCatch { .. }
            | Stmt::Throw { .. }
            | Stmt::CompoundAssign { .. }
            | Stmt::Break { .. }
            | Stmt::Continue { .. }
            | Stmt::Match { .. } => Err(()),
        }
    }

    fn emit_return(&mut self, value: Option<&Expr>) -> Result<(), ()> {
        let out_i64 = match (self.return_type, value) {
            (JitScalarType::Void, None) => self.builder.ins().iconst(types::I64, 0),
            (ret_ty, Some(expr)) if ret_ty != JitScalarType::Void => {
                let (val, val_ty) = self.lower_expr(expr)?;
                let coerced = self.coerce(val, val_ty, ret_ty)?;
                match ret_ty {
                    JitScalarType::Int => coerced,
                    JitScalarType::Float => {
                        self.builder
                            .ins()
                            .bitcast(types::I64, MemFlags::new(), coerced)
                    }
                    JitScalarType::Bool => self.builder.ins().uextend(types::I64, coerced),
                    JitScalarType::Void => unreachable!(),
                }
            }
            _ => return Err(()),
        };
        self.builder
            .ins()
            .store(MemFlags::new(), out_i64, self.out_ptr, 0);
        let zero = self.builder.ins().iconst(types::I64, 0);
        self.builder.ins().return_(&[zero]);
        Ok(())
    }

    fn coerce(
        &mut self,
        val: ClValue,
        from: JitScalarType,
        to: JitScalarType,
    ) -> Result<ClValue, ()> {
        if from == to {
            Ok(val)
        } else {
            Err(())
        }
    }

    fn lower_expr(&mut self, expr: &Expr) -> Result<(ClValue, JitScalarType), ()> {
        match expr {
            Expr::Integer(i, _) => Ok((
                self.builder.ins().iconst(types::I64, *i),
                JitScalarType::Int,
            )),
            Expr::Float(f, _) => {
                let bits = self.builder.ins().iconst(types::I64, f.to_bits() as i64);
                let fval = self
                    .builder
                    .ins()
                    .bitcast(types::F64, MemFlags::new(), bits);
                Ok((fval, JitScalarType::Float))
            }
            Expr::BoolLit(b, _) => Ok((
                self.builder.ins().iconst(types::I8, i64::from(*b)),
                JitScalarType::Bool,
            )),
            Expr::Variable(name, _) => {
                let (var, ty) = self.lookup(name).ok_or(())?;
                Ok((self.builder.use_var(var), ty))
            }
            Expr::Binary {
                op, left, right, ..
            } => self.lower_binary(*op, left, right),
            Expr::Unary { op, expr, .. } => {
                let (val, ty) = self.lower_expr(expr)?;
                match op {
                    UnaryOp::Neg => match ty {
                        JitScalarType::Int => {
                            Ok((self.builder.ins().ineg(val), JitScalarType::Int))
                        }
                        JitScalarType::Float => {
                            Ok((self.builder.ins().fneg(val), JitScalarType::Float))
                        }
                        _ => Err(()),
                    },
                    UnaryOp::BitNot => match ty {
                        JitScalarType::Int => {
                            Ok((self.builder.ins().bnot(val), JitScalarType::Int))
                        }
                        _ => Err(()),
                    },
                    UnaryOp::Not => match ty {
                        JitScalarType::Bool => Ok((
                            self.builder.ins().icmp_imm(IntCC::Equal, val, 0),
                            JitScalarType::Bool,
                        )),
                        _ => Err(()),
                    },
                }
            }
            _ => Err(()),
        }
    }

    fn lower_binary(
        &mut self,
        op: BinaryOp,
        left: &Expr,
        right: &Expr,
    ) -> Result<(ClValue, JitScalarType), ()> {
        // Short-circuit logical ops
        if matches!(op, BinaryOp::And | BinaryOp::Or) {
            let (lhs, lt) = self.lower_expr(left)?;
            let lhs_b = self.coerce(lhs, lt, JitScalarType::Bool)?;
            let rhs_bb = self.builder.create_block();
            let short_bb = self.builder.create_block();
            let merge_bb = self.builder.create_block();
            let res_param = self.builder.append_block_param(merge_bb, types::I8);

            if op == BinaryOp::And {
                self.builder.ins().brif(lhs_b, rhs_bb, &[], short_bb, &[]);
            } else {
                self.builder.ins().brif(lhs_b, short_bb, &[], rhs_bb, &[]);
            }

            self.builder.switch_to_block(short_bb);
            let short_val = self
                .builder
                .ins()
                .iconst(types::I8, i64::from(op == BinaryOp::Or));
            self.builder.ins().jump(merge_bb, &[short_val.into()]);

            self.builder.switch_to_block(rhs_bb);
            let (rhs, rt) = self.lower_expr(right)?;
            let rhs_b = self.coerce(rhs, rt, JitScalarType::Bool)?;
            self.builder.ins().jump(merge_bb, &[rhs_b.into()]);

            self.builder.seal_block(short_bb);
            self.builder.seal_block(rhs_bb);
            self.builder.switch_to_block(merge_bb);
            self.builder.seal_block(merge_bb);
            return Ok((res_param, JitScalarType::Bool));
        }

        let (lhs_raw, lt) = self.lower_expr(left)?;
        let (rhs_raw, rt) = self.lower_expr(right)?;
        let is_float = lt == JitScalarType::Float || rt == JitScalarType::Float;

        if is_float {
            let lhs = self.coerce(lhs_raw, lt, JitScalarType::Float)?;
            let rhs = self.coerce(rhs_raw, rt, JitScalarType::Float)?;
            let val = match op {
                BinaryOp::Add => (self.builder.ins().fadd(lhs, rhs), JitScalarType::Float),
                BinaryOp::Sub => (self.builder.ins().fsub(lhs, rhs), JitScalarType::Float),
                BinaryOp::Mul => (self.builder.ins().fmul(lhs, rhs), JitScalarType::Float),
                BinaryOp::Div => (self.builder.ins().fdiv(lhs, rhs), JitScalarType::Float),
                BinaryOp::EqualEqual => (
                    self.builder.ins().fcmp(FloatCC::Equal, lhs, rhs),
                    JitScalarType::Bool,
                ),
                BinaryOp::NotEqual => (
                    self.builder.ins().fcmp(FloatCC::NotEqual, lhs, rhs),
                    JitScalarType::Bool,
                ),
                BinaryOp::Less => (
                    self.builder.ins().fcmp(FloatCC::LessThan, lhs, rhs),
                    JitScalarType::Bool,
                ),
                BinaryOp::LessEqual => (
                    self.builder.ins().fcmp(FloatCC::LessThanOrEqual, lhs, rhs),
                    JitScalarType::Bool,
                ),
                BinaryOp::Greater => (
                    self.builder.ins().fcmp(FloatCC::GreaterThan, lhs, rhs),
                    JitScalarType::Bool,
                ),
                BinaryOp::GreaterEqual => (
                    self.builder
                        .ins()
                        .fcmp(FloatCC::GreaterThanOrEqual, lhs, rhs),
                    JitScalarType::Bool,
                ),
                _ => return Err(()),
            };
            return Ok(val);
        }

        if lt == JitScalarType::Bool && rt == JitScalarType::Bool {
            let val = match op {
                BinaryOp::EqualEqual => self.builder.ins().icmp(IntCC::Equal, lhs_raw, rhs_raw),
                BinaryOp::NotEqual => self.builder.ins().icmp(IntCC::NotEqual, lhs_raw, rhs_raw),
                _ => return Err(()),
            };
            return Ok((val, JitScalarType::Bool));
        }

        let lhs = self.coerce(lhs_raw, lt, JitScalarType::Int)?;
        let rhs = self.coerce(rhs_raw, rt, JitScalarType::Int)?;

        if matches!(op, BinaryOp::Div | BinaryOp::Mod) {
            // Safe deopt on division/modulo by zero, plus i64::MIN / -1 wrapping guard (no SIGFPE).
            let zero = self.builder.ins().iconst(types::I64, 0);
            let is_zero = self.builder.ins().icmp(IntCC::Equal, rhs, zero);
            let nonzero_bb = self.builder.create_block();
            self.builder
                .ins()
                .brif(is_zero, self.deopt_block, &[], nonzero_bb, &[]);
            self.builder.switch_to_block(nonzero_bb);
            self.builder.seal_block(nonzero_bb);

            let min_val = self.builder.ins().iconst(types::I64, i64::MIN);
            let neg_one = self.builder.ins().iconst(types::I64, -1);
            let is_min = self.builder.ins().icmp(IntCC::Equal, lhs, min_val);
            let is_neg1 = self.builder.ins().icmp(IntCC::Equal, rhs, neg_one);
            let is_overflow = self.builder.ins().band(is_min, is_neg1);
            let safe_bb = self.builder.create_block();
            let overflow_bb = self.builder.create_block();
            let join_bb = self.builder.create_block();
            let join_param = self.builder.append_block_param(join_bb, types::I64);
            self.builder
                .ins()
                .brif(is_overflow, overflow_bb, &[], safe_bb, &[]);

            self.builder.switch_to_block(overflow_bb);
            let ov_res = if op == BinaryOp::Div {
                self.builder.ins().iconst(types::I64, i64::MIN)
            } else {
                self.builder.ins().iconst(types::I64, 0)
            };
            self.builder.ins().jump(join_bb, &[ov_res.into()]);

            self.builder.switch_to_block(safe_bb);
            let div_res = if op == BinaryOp::Div {
                self.builder.ins().sdiv(lhs, rhs)
            } else {
                self.builder.ins().srem(lhs, rhs)
            };
            self.builder.ins().jump(join_bb, &[div_res.into()]);

            self.builder.seal_block(overflow_bb);
            self.builder.seal_block(safe_bb);
            self.builder.switch_to_block(join_bb);
            self.builder.seal_block(join_bb);
            return Ok((join_param, JitScalarType::Int));
        }

        let res = match op {
            BinaryOp::Add => (self.builder.ins().iadd(lhs, rhs), JitScalarType::Int),
            BinaryOp::Sub => (self.builder.ins().isub(lhs, rhs), JitScalarType::Int),
            BinaryOp::Mul => (self.builder.ins().imul(lhs, rhs), JitScalarType::Int),
            BinaryOp::BitwiseAnd => (self.builder.ins().band(lhs, rhs), JitScalarType::Int),
            BinaryOp::BitwiseOr => (self.builder.ins().bor(lhs, rhs), JitScalarType::Int),
            BinaryOp::BitwiseXor => (self.builder.ins().bxor(lhs, rhs), JitScalarType::Int),
            BinaryOp::Shl => (self.builder.ins().ishl(lhs, rhs), JitScalarType::Int),
            BinaryOp::Shr => (self.builder.ins().sshr(lhs, rhs), JitScalarType::Int),
            BinaryOp::EqualEqual => (
                self.builder.ins().icmp(IntCC::Equal, lhs, rhs),
                JitScalarType::Bool,
            ),
            BinaryOp::NotEqual => (
                self.builder.ins().icmp(IntCC::NotEqual, lhs, rhs),
                JitScalarType::Bool,
            ),
            BinaryOp::Less => (
                self.builder.ins().icmp(IntCC::SignedLessThan, lhs, rhs),
                JitScalarType::Bool,
            ),
            BinaryOp::LessEqual => (
                self.builder
                    .ins()
                    .icmp(IntCC::SignedLessThanOrEqual, lhs, rhs),
                JitScalarType::Bool,
            ),
            BinaryOp::Greater => (
                self.builder.ins().icmp(IntCC::SignedGreaterThan, lhs, rhs),
                JitScalarType::Bool,
            ),
            BinaryOp::GreaterEqual => (
                self.builder
                    .ins()
                    .icmp(IntCC::SignedGreaterThanOrEqual, lhs, rhs),
                JitScalarType::Bool,
            ),
            BinaryOp::Div | BinaryOp::Mod | BinaryOp::And | BinaryOp::Or => unreachable!(),
        };
        Ok(res)
    }

    fn finish(mut self) -> Result<(), ()> {
        if !self.terminated {
            if self.return_type == JitScalarType::Void {
                self.emit_return(None)?;
            } else {
                // Non-void fallthrough safety fallback: deopt cleanly
                self.builder.ins().jump(self.deopt_block, &[]);
            }
        }
        self.builder.seal_all_blocks();
        self.builder.finalize();
        Ok(())
    }
}

pub(crate) fn ast_function_digest(func: &FunctionDecl) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("{func:?}").as_bytes());
    let digest = hasher.finalize();
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn ast_function_key(func: &FunctionDecl) -> String {
    format!("{}::{}", func.name, ast_function_digest(func))
}

/// Attempts to Cranelift-JIT compile `func` into immutable W^X machine code with entry guards.
pub fn try_compile_function(func: &FunctionDecl) -> Option<CompiledJitFunction> {
    if func.is_async || !func.generic_params.is_empty() || func.params.len() > 16 {
        return None;
    }

    let mut params = Vec::with_capacity(func.params.len());
    let mut guards = Vec::with_capacity(func.params.len() * 2);
    for (idx, p) in func.params.iter().enumerate() {
        let ty = JitScalarType::from_typeref(&p.ty)?;
        if let Some(tag) = ty.guard_tag() {
            guards.push(DynamicGuard::NonNullGuard { param_idx: idx });
            guards.push(DynamicGuard::TypeGuard {
                param_idx: idx,
                expected_tag: tag,
            });
        }
        params.push((p.name.clone(), ty));
    }

    let return_type = match &func.return_type {
        Some(rt) => JitScalarType::from_typeref(rt)?,
        None => JitScalarType::Void,
    };

    let mut flag_builder = settings::builder();
    flag_builder.set("opt_level", "speed").ok()?;
    let isa_builder = cranelift_native::builder().ok()?;
    let isa = isa_builder
        .finish(settings::Flags::new(flag_builder))
        .ok()?;
    let ptr_type = isa.pointer_type();

    let mut sig = cranelift_codegen::ir::Signature::new(CallConv::triple_default(isa.triple()));
    sig.params.push(AbiParam::new(ptr_type));
    sig.params.push(AbiParam::new(ptr_type));
    sig.returns.push(AbiParam::new(types::I64));

    let mut cl_func =
        cranelift_codegen::ir::Function::with_name_signature(UserFuncName::user(0, 0), sig);
    let mut builder_ctx = FunctionBuilderContext::new();
    let builder = FunctionBuilder::new(&mut cl_func, &mut builder_ctx);

    let dummy = ClValue::from_u32(0);
    let mut lowerer =
        AstJitLowerer::new(builder, ptr_type, dummy, dummy, &params, return_type).ok()?;
    lowerer.lower_block(&func.body).ok()?;
    lowerer.finish().ok()?;

    let mut ctx = Context::for_function(cl_func);
    let mut ctrl = ControlPlane::default();
    let compiled = ctx.compile(&*isa, &mut ctrl).ok()?;
    if !compiled.buffer.relocs().is_empty() {
        return None;
    }

    let code_bytes = compiled.code_buffer();
    if code_bytes.is_empty() {
        return None;
    }
    let exec_ptr = unsafe { syntra_jit_alloc_exec(code_bytes.as_ptr(), code_bytes.len()) };
    if exec_ptr.is_null() {
        return None;
    }

    let guard_fp = GuardManager::with_guards(guards.clone()).fingerprint();
    let func_digest = ast_function_digest(func);
    let identity = SpecialisationIdentity::new(
        &func.name,
        "CraneliftSarJit",
        &func_digest,
        std::env::consts::ARCH,
        &guard_fp,
    );

    Some(CompiledJitFunction {
        identity,
        param_types: params.into_iter().map(|(_, t)| t).collect(),
        return_type,
        guards,
        code_size_bytes: code_bytes.len(),
        region: Arc::new(JitExecRegion {
            ptr: exec_ptr,
            len: code_bytes.len(),
        }),
    })
}
