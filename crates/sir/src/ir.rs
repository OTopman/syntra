use std::collections::HashMap;
use std::fmt;
use std::hash::{Hash, Hasher};
use syntra_diagnostics::Span;
use syntra_frontend::Type;
use syntra_syntax::ast::BinaryOp;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ValueId(pub usize);

impl fmt::Display for ValueId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "v{}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BlockId(pub usize);

impl fmt::Display for BlockId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "bb{}", self.0)
    }
}

/// Syntra Memory Domain classification (Specification 02)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MemoryDomain {
    Stack,
    Arena,
    ReferenceCounted,
    TracingManaged,
    Static,
}

impl fmt::Display for MemoryDomain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MemoryDomain::Stack => write!(f, "stack"),
            MemoryDomain::Arena => write!(f, "arena"),
            MemoryDomain::ReferenceCounted => write!(f, "rc"),
            MemoryDomain::TracingManaged => write!(f, "gc"),
            MemoryDomain::Static => write!(f, "static"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FfiCType {
    Void,
    I32,
    U32,
    I64,
    F32,
    F64,
    Bool,
    Ptr,
    CString,
}

impl FfiCType {
    pub fn from_type_name(name: &str) -> Self {
        match name {
            "void" => FfiCType::Void,
            "i32" | "c_int" => FfiCType::I32,
            "u32" | "c_uint" => FfiCType::U32,
            "f32" => FfiCType::F32,
            "float" | "f64" => FfiCType::F64,
            "bool" | "c_bool" => FfiCType::Bool,
            "c_ptr" | "ptr" => FfiCType::Ptr,
            "string" => FfiCType::CString,
            _ => FfiCType::I64,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SirExternFunc {
    pub name: String,
    pub abi: String,
    pub library: Option<String>,
    pub symbol: String,
    pub params: Vec<Type>,
    pub return_type: Type,
    pub param_c_types: Vec<FfiCType>,
    pub return_c_type: FfiCType,
}

#[derive(Debug, Clone, Default)]
pub struct SirModule {
    pub name: String,
    pub functions: Vec<SirFunction>,
    pub class_sizes: HashMap<String, usize>,
    pub extern_funcs: Vec<SirExternFunc>,
    pub class_parents: HashMap<String, String>,
    pub interface_implementors: HashMap<String, Vec<String>>,
}

#[derive(Debug, Clone, Hash)]
pub struct SirFunction {
    pub name: String,
    pub params: Vec<SirParam>,
    pub return_type: Type,
    pub blocks: Vec<BasicBlock>,
    pub entry_block: BlockId,
}

#[derive(Debug, Clone, Hash)]
pub struct SirParam {
    pub id: ValueId,
    pub name: String,
    pub ty: Type,
}

#[derive(Debug, Clone, Hash)]
pub struct BasicBlock {
    pub id: BlockId,
    pub params: Vec<(ValueId, Type)>, // Block arguments for SSA phi elimination
    pub instructions: Vec<Instruction>,
    pub terminator: Terminator,
}

#[derive(Debug, Clone, Hash)]
pub struct Instruction {
    pub result: ValueId,
    pub ty: Type,
    pub op: Op,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum Op {
    ConstInt(i64),
    ConstFloat(f64),
    ConstBool(bool),
    ConstString(String),
    ConstNull,
    IntToFloat(ValueId),
    Binary {
        op: BinaryOp,
        left: ValueId,
        right: ValueId,
    },
    Alloc {
        domain: MemoryDomain,
        ty: Type,
    },
    Load {
        ptr: ValueId,
    },
    Store {
        ptr: ValueId,
        val: ValueId,
    },
    GetField {
        object: ValueId,
        field_name: String,
        offset: usize,
    },
    SetField {
        object: ValueId,
        field_name: String,
        offset: usize,
        val: ValueId,
    },
    AllocArray {
        elem_ty: Type,
        len: ValueId,
    },
    GetIndex {
        array: ValueId,
        index: ValueId,
    },
    SetIndex {
        array: ValueId,
        index: ValueId,
        val: ValueId,
    },
    ArrayLength {
        array: ValueId,
    },
    Call {
        func_name: String,
        args: Vec<ValueId>,
    },
    FuncAddr {
        func_name: String,
    },
    NewObject {
        class_name: String,
        domain: MemoryDomain,
        args: Vec<ValueId>,
    },
    /// Speculative invariant guard (RUN-022, RUN-023, SAFE-011)
    /// If `cond` is false at runtime, execution bails out to `deopt_target`
    Guard {
        cond: ValueId,
        deopt_target: BlockId,
        deopt_args: Vec<ValueId>,
        reason: String,
    },
}

impl Hash for Op {
    fn hash<H: Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        match self {
            Op::ConstInt(value) => value.hash(state),
            Op::ConstFloat(value) => value.to_bits().hash(state),
            Op::ConstBool(value) => value.hash(state),
            Op::ConstString(value) => value.hash(state),
            Op::ConstNull => {}
            Op::IntToFloat(val) => val.hash(state),
            Op::Binary { op, left, right } => {
                op.hash(state);
                left.hash(state);
                right.hash(state);
            }
            Op::Alloc { domain, ty } => {
                domain.hash(state);
                ty.hash(state);
            }
            Op::Load { ptr } => ptr.hash(state),
            Op::Store { ptr, val } => {
                ptr.hash(state);
                val.hash(state);
            }
            Op::GetField {
                object,
                field_name,
                offset,
            } => {
                object.hash(state);
                field_name.hash(state);
                offset.hash(state);
            }
            Op::SetField {
                object,
                field_name,
                offset,
                val,
            } => {
                object.hash(state);
                field_name.hash(state);
                offset.hash(state);
                val.hash(state);
            }
            Op::AllocArray { elem_ty, len } => {
                elem_ty.hash(state);
                len.hash(state);
            }
            Op::GetIndex { array, index } => {
                array.hash(state);
                index.hash(state);
            }
            Op::SetIndex { array, index, val } => {
                array.hash(state);
                index.hash(state);
                val.hash(state);
            }
            Op::ArrayLength { array } => array.hash(state),
            Op::Call { func_name, args } => {
                func_name.hash(state);
                args.hash(state);
            }
            Op::FuncAddr { func_name } => func_name.hash(state),
            Op::NewObject {
                class_name,
                domain,
                args,
            } => {
                class_name.hash(state);
                domain.hash(state);
                args.hash(state);
            }
            Op::Guard {
                cond,
                deopt_target,
                deopt_args,
                reason,
            } => {
                cond.hash(state);
                deopt_target.hash(state);
                deopt_args.hash(state);
                reason.hash(state);
            }
        }
    }
}

#[derive(Debug, Clone, Hash)]
pub enum Terminator {
    Return(Option<ValueId>, Span),
    Branch(BlockId, Vec<ValueId>, Span),
    CondBranch {
        cond: ValueId,
        then_block: BlockId,
        then_args: Vec<ValueId>,
        else_block: BlockId,
        else_args: Vec<ValueId>,
        span: Span,
    },
}
