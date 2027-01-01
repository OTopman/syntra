use std::fmt;
use syntra_syntax::ast::{TypePostfix, TypeRef};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Type {
    Int,
    Float,
    Bool,
    String,
    Void,
    Null,
    Never,
    Nullable(Box<Type>),
    Array(Box<Type>),
    Class(String),
    Enum(String),
    Interface(String),
    GenericParam(String),
    GenericInstance(String, Vec<Type>),
    Function {
        params: Vec<Type>,
        return_type: Box<Type>,
    },
    Any,
    Unknown,
}

impl Type {
    pub fn from_ast(type_ref: &TypeRef) -> Self {
        let mut base = if let (Some(fn_params), Some(fn_ret)) =
            (&type_ref.fn_params, &type_ref.fn_return)
        {
            Type::Function {
                params: fn_params.iter().map(Type::from_ast).collect(),
                return_type: Box::new(Type::from_ast(fn_ret)),
            }
        } else {
            let generic_args: Vec<Type> =
                type_ref.generic_args.iter().map(Type::from_ast).collect();
            match type_ref.name.as_str() {
                "int" | "i32" | "u32" | "i64" | "c_int" | "c_uint" | "c_ptr" | "ptr" => Type::Int,
                "float" | "f32" | "f64" => Type::Float,
                "bool" | "c_bool" => Type::Bool,
                "string" => Type::String,
                "void" => Type::Void,
                "null" => Type::Null,
                "never" => Type::Never,
                "any" => Type::Any,
                "func" => Type::Unknown,
                custom => {
                    if !generic_args.is_empty() {
                        Type::GenericInstance(custom.to_string(), generic_args)
                    } else {
                        Type::Class(custom.to_string())
                    }
                }
            }
        };

        if !type_ref.postfix_mods.is_empty() {
            for m in &type_ref.postfix_mods {
                match m {
                    TypePostfix::Array => base = Type::Array(Box::new(base)),
                    TypePostfix::Nullable => base = Type::Nullable(Box::new(base)),
                }
            }
        } else {
            let dims = if type_ref.array_dims > 0 {
                type_ref.array_dims
            } else if type_ref.is_array {
                1
            } else {
                0
            };
            for _ in 0..dims {
                base = Type::Array(Box::new(base));
            }
            if type_ref.is_nullable {
                base = Type::Nullable(Box::new(base));
            }
        }
        base
    }

    pub fn is_numeric(&self) -> bool {
        matches!(self, Type::Int | Type::Float)
    }

    pub fn is_nullable(&self) -> bool {
        matches!(self, Type::Nullable(_))
    }

    pub fn unwrap_nullable(&self) -> &Type {
        match self {
            Type::Nullable(inner) => inner,
            other => other,
        }
    }

    pub fn into_nullable(self) -> Type {
        match self {
            Type::Nullable(_) | Type::Null | Type::Unknown | Type::Any => self,
            other => Type::Nullable(Box::new(other)),
        }
    }

    /// Reference types that do not have a valid non-null zero-default and must be
    /// initialized on class instances unless declared nullable (`[NULL-005]`).
    pub fn requires_definite_field_init(&self) -> bool {
        matches!(
            self,
            Type::Class(_)
                | Type::Interface(_)
                | Type::Enum(_)
                | Type::Function { .. }
                | Type::GenericInstance(_, _)
        )
    }

    fn is_invariant_compatible(&self, other: &Type) -> bool {
        if self == other || *self == Type::Unknown || *other == Type::Unknown {
            return true;
        }
        if let (Type::Nullable(a), Type::Nullable(b)) = (self, other) {
            return a.is_invariant_compatible(b);
        }
        if let (Type::Array(a), Type::Array(b)) = (self, other) {
            return a.is_invariant_compatible(b);
        }
        if let (Type::GenericInstance(c1, a1), Type::GenericInstance(c2, a2)) = (self, other) {
            return c1 == c2
                && a1.len() == a2.len()
                && a1
                    .iter()
                    .zip(a2.iter())
                    .all(|(x, y)| x.is_invariant_compatible(y));
        }
        false
    }

    pub fn is_assignable_to(&self, target: &Type) -> bool {
        if self == target
            || *self == Type::Never
            || *self == Type::Unknown
            || *target == Type::Unknown
            || *target == Type::Any
        {
            return true;
        }
        // `Type::Any` is a sound top type only: any value widens to `any`,
        // but `any` NEVER implicitly narrows to a concrete type.
        if *self == Type::Any {
            return false;
        }

        // `null` is only assignable to `T?`, `null`, `any`, or `<unknown>`.
        if *self == Type::Null {
            return matches!(target, Type::Nullable(_));
        }

        // Nullable targets accept `T?` (covariant in inner) or non-null `T` (widening).
        if let Type::Nullable(dst_inner) = target {
            if let Type::Nullable(src_inner) = self {
                return src_inner.is_assignable_to(dst_inner);
            }
            return self.is_assignable_to(dst_inner);
        }

        // A nullable value `T?` NEVER implicitly narrows to a non-nullable target `T`.
        if matches!(self, Type::Nullable(_)) {
            return false;
        }

        if let (Type::GenericParam(p1), Type::GenericParam(p2)) = (self, target) {
            return p1 == p2;
        }

        if let (Type::Array(src_elem), Type::Array(dst_elem)) = (self, target) {
            return src_elem.is_invariant_compatible(dst_elem);
        }

        if let (Type::GenericInstance(cls1, args1), Type::GenericInstance(cls2, args2)) =
            (self, target)
        {
            if cls1 == cls2 && args1.len() == args2.len() {
                return args1
                    .iter()
                    .zip(args2.iter())
                    .all(|(a1, a2)| a1.is_invariant_compatible(a2));
            }
            return false;
        }

        // Allow safe widening ONLY from immutable producer handles (`Task<T>` -> raw `Task`,
        // where raw `Task.join()` / `await Task` returns `Type::Any` and cannot mutate T).
        // Mutable containers (`Map<K, V>`, `Channel<T>`) are strictly invariant and NEVER
        // implicitly erase to raw handles.
        if let (Type::GenericInstance(cls1, _), Type::Class(cls2)) = (self, target) {
            return cls1 == cls2 && cls1 == "Task";
        }

        if let (
            Type::Function {
                params: p1,
                return_type: r1,
            },
            Type::Function {
                params: p2,
                return_type: r2,
            },
        ) = (self, target)
        {
            if p1.len() != p2.len() {
                return false;
            }
            return p1.iter().zip(p2.iter()).all(|(a, b)| b.is_assignable_to(a))
                && r1.is_assignable_to(r2);
        }

        false
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::Int => write!(f, "int"),
            Type::Float => write!(f, "float"),
            Type::Bool => write!(f, "bool"),
            Type::String => write!(f, "string"),
            Type::Void => write!(f, "void"),
            Type::Null => write!(f, "null"),
            Type::Never => write!(f, "never"),
            Type::Nullable(inner) => {
                if matches!(inner.as_ref(), Type::Function { .. }) {
                    write!(f, "({inner})?")
                } else {
                    write!(f, "{inner}?")
                }
            }
            Type::Array(elem) => write!(f, "{elem}[]"),
            Type::Class(name) => write!(f, "{name}"),
            Type::Enum(name) => write!(f, "{name}"),
            Type::Interface(name) => write!(f, "{name}"),
            Type::GenericParam(name) => write!(f, "{name}"),
            Type::GenericInstance(name, args) => {
                let args_str = args
                    .iter()
                    .map(|a| a.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                write!(f, "{name}<{args_str}>")
            }
            Type::Function {
                params,
                return_type,
            } => {
                let params_str = params
                    .iter()
                    .map(|p| p.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                write!(f, "func({params_str}): {return_type}")
            }
            Type::Any => write!(f, "any"),
            Type::Unknown => write!(f, "<unknown>"),
        }
    }
}
