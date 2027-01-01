use crate::symbols::*;
use crate::types::Type;
use std::collections::{HashMap, HashSet};
use syntra_diagnostics::{Diagnostic, Span};
use syntra_syntax::ast::*;

pub struct TypeChecker {
    symbols: SymbolTable,
    diagnostics: Vec<Diagnostic>,
    current_return_type: Option<Type>,
    current_class: Option<String>,
    current_enum: Option<String>,
    current_method_is_static: bool,
    current_generic_params: Vec<String>,
    lambda_returns: Vec<Vec<(Type, Span)>>,
    narrowed_vars: HashMap<String, Type>,
    expected_type: Option<Type>,
    loop_depth: usize,
    catch_depth: usize,
}

impl Default for TypeChecker {
    fn default() -> Self {
        Self::new()
    }
}

impl TypeChecker {
    pub fn new() -> Self {
        let mut checker = Self {
            symbols: SymbolTable::new(),
            diagnostics: Vec::new(),
            current_return_type: None,
            current_class: None,
            current_enum: None,
            current_method_is_static: false,
            current_generic_params: Vec::new(),
            lambda_returns: Vec::new(),
            narrowed_vars: HashMap::new(),
            expected_type: None,
            loop_depth: 0,
            catch_depth: 0,
        };
        checker.register_builtins();
        checker
    }

    fn error_coded(&mut self, code: &'static str, msg: impl Into<String>, span: Span) {
        self.diagnostics.push(Diagnostic::error(code, msg, span));
    }

    fn emit_assign_error(&mut self, src: &Type, dst: &Type, context: &str, span: Span) {
        if *src == Type::Null
            && !matches!(
                dst,
                Type::Nullable(_) | Type::Null | Type::Any | Type::Unknown
            )
        {
            self.error_coded(
                "NULL-001",
                format!(
                    "{context}: cannot assign 'null' to non-nullable type '{dst}' (declare as '{dst}?' if null is intended)"
                ),
                span,
            );
        } else if let Type::Nullable(inner) = src {
            if !matches!(dst, Type::Nullable(_) | Type::Any | Type::Unknown)
                && self.is_assignable(inner, dst)
            {
                self.error_coded(
                    "NULL-002",
                    format!(
                        "{context}: cannot assign nullable type '{src}' to non-nullable type '{dst}' (narrow with 'if (x != null)', provide a fallback with '??', or assert with '!')"
                    ),
                    span,
                );
                return;
            }
            self.error(format!("{context}: expected '{dst}', found '{src}'"), span);
        } else {
            self.error(format!("{context}: expected '{dst}', found '{src}'"), span);
        }
    }

    fn lookup_var_type(&self, name: &str) -> Option<Type> {
        if let Some(narrowed) = self.narrowed_vars.get(name) {
            if self.symbols.lookup_var(name).is_some() {
                return Some(narrowed.clone());
            }
        }
        self.symbols.lookup_var(name).map(|v| v.ty.clone())
    }

    fn check_expression_with_expected(&mut self, expr: &Expr, expected: Option<Type>) -> Type {
        let prev = std::mem::replace(&mut self.expected_type, expected);
        let ty = self.check_expression_inner(expr);
        self.expected_type = prev;
        ty
    }

    fn check_expression(&mut self, expr: &Expr) -> Type {
        self.check_expression_with_expected(expr, None)
    }

    fn unify_types(&self, a: &Type, b: &Type) -> Option<Type> {
        if *a == Type::Never {
            return Some(b.clone());
        }
        if *b == Type::Never {
            return Some(a.clone());
        }
        if *a == Type::Unknown {
            return Some(b.clone());
        }
        if *b == Type::Unknown {
            return Some(a.clone());
        }
        if self.is_assignable(a, b) {
            return Some(b.clone());
        }
        if self.is_assignable(b, a) {
            return Some(a.clone());
        }
        match (a, b) {
            (Type::Null, other) | (other, Type::Null) => Some(other.clone().into_nullable()),
            (Type::Nullable(ia), Type::Nullable(ib)) => {
                self.unify_types(ia, ib).map(Type::into_nullable)
            }
            (Type::Nullable(ia), other) | (other, Type::Nullable(ia)) => {
                self.unify_types(ia, other).map(Type::into_nullable)
            }
            (Type::Class(c1), Type::Class(c2)) => {
                // Find lowest common ancestor class if one exists (e.g., ValueError + IoError -> Error)
                let mut cur = Some(c1.as_str());
                let mut steps = 0usize;
                while let Some(cand) = cur {
                    if self.class_inherits_from(c2, cand) {
                        return Some(Type::Class(cand.to_string()));
                    }
                    steps += 1;
                    if steps > 64 {
                        break;
                    }
                    cur = self
                        .symbols
                        .classes
                        .get(cand)
                        .and_then(|c| c.extends.as_deref());
                }
                None
            }
            _ => None,
        }
    }

    fn resolve_interfaces(&self, ty: Type) -> Type {
        match ty {
            Type::Class(name) if self.symbols.interfaces.contains_key(&name) => {
                Type::Interface(name)
            }
            Type::Class(name) if self.symbols.enums.contains_key(&name) => Type::Enum(name),
            Type::Nullable(inner) => Type::Nullable(Box::new(self.resolve_interfaces(*inner))),
            Type::Array(inner) => Type::Array(Box::new(self.resolve_interfaces(*inner))),
            Type::GenericInstance(name, args) => Type::GenericInstance(
                name,
                args.into_iter()
                    .map(|a| self.resolve_interfaces(a))
                    .collect(),
            ),
            Type::Function {
                params,
                return_type,
            } => Type::Function {
                params: params
                    .into_iter()
                    .map(|p| self.resolve_interfaces(p))
                    .collect(),
                return_type: Box::new(self.resolve_interfaces(*return_type)),
            },
            other => other,
        }
    }

    fn resolve_type(&self, type_ref: &TypeRef) -> Type {
        let bound = bind_generic_params(&Type::from_ast(type_ref), &self.current_generic_params);
        self.resolve_interfaces(bound)
    }

    fn validate_type(&mut self, ty: &Type, span: Span) {
        match ty {
            Type::Int
            | Type::Float
            | Type::Bool
            | Type::String
            | Type::Void
            | Type::Null
            | Type::Never
            | Type::Any
            | Type::Unknown
            | Type::GenericParam(_) => {}
            Type::Nullable(inner) => {
                if **inner == Type::Void {
                    self.error_coded(
                        "NULL-004",
                        "Type 'void?' is not valid; 'void' cannot be nullable",
                        span,
                    );
                } else if matches!(inner.as_ref(), Type::Nullable(_)) {
                    self.error_coded(
                        "NULL-004",
                        "Redundant double-nullable type 'T??' is not allowed; use 'T?'",
                        span,
                    );
                } else {
                    self.validate_type(inner, span);
                }
            }
            Type::Array(inner) => self.validate_type(inner, span),
            Type::Interface(name) => {
                if !self.symbols.interfaces.contains_key(name) {
                    self.error(format!("Undefined interface type '{name}'"), span);
                }
            }
            Type::Enum(name) => {
                if !self.symbols.enums.contains_key(name) {
                    self.error(format!("Undefined enum type '{name}'"), span);
                }
            }
            Type::Class(name) => {
                if self.symbols.classes.contains_key(name)
                    || self.symbols.enums.contains_key(name)
                    || self.symbols.interfaces.contains_key(name)
                    || self.current_generic_params.iter().any(|g| g == name)
                {
                    return;
                }
                self.error(format!("Undefined type '{name}'"), span);
            }
            Type::GenericInstance(name, args) => {
                for a in args {
                    self.validate_type(a, span);
                }
                if let Some(cls) = self.symbols.classes.get(name) {
                    let expected = cls.generic_params.len();
                    if expected != args.len() {
                        self.error(
                            format!(
                                "Generic type '{name}' expects {expected} type argument(s), found {}",
                                args.len()
                            ),
                            span,
                        );
                    }
                } else if let Some(en) = self.symbols.enums.get(name) {
                    let expected = en.generic_params.len();
                    if expected != args.len() {
                        self.error(
                            format!(
                                "Generic enum '{name}' expects {expected} type argument(s), found {}",
                                args.len()
                            ),
                            span,
                        );
                    }
                } else {
                    self.error(format!("Undefined generic type '{name}'"), span);
                }
            }
            Type::Function {
                params,
                return_type,
            } => {
                for p in params {
                    self.validate_type(p, span);
                }
                self.validate_type(return_type, span);
            }
        }
    }

    fn class_inherits_from(&self, child: &str, ancestor: &str) -> bool {
        let mut cur = Some(child);
        let mut steps = 0usize;
        while let Some(name) = cur {
            if name == ancestor {
                return true;
            }
            steps += 1;
            if steps > 64 {
                break;
            }
            cur = self
                .symbols
                .classes
                .get(name)
                .and_then(|c| c.extends.as_deref());
        }
        false
    }

    fn class_implements_interface(&self, cls_name: &str, iface_name: &str) -> bool {
        let mut cur = Some(cls_name);
        let mut steps = 0usize;
        while let Some(name) = cur {
            if let Some(cls) = self.symbols.classes.get(name) {
                if cls.implements.iter().any(|i| i == iface_name) {
                    return true;
                }
                cur = cls.extends.as_deref();
            } else {
                break;
            }
            steps += 1;
            if steps > 64 {
                break;
            }
        }
        false
    }

    fn is_assignable(&self, src: &Type, dst: &Type) -> bool {
        if src.is_assignable_to(dst) {
            return true;
        }
        match (src, dst) {
            (Type::Nullable(s), Type::Nullable(d)) => self.is_assignable(s, d),
            (s, Type::Nullable(d)) if *s != Type::Null && !matches!(s, Type::Nullable(_)) => {
                self.is_assignable(s, d)
            }
            (Type::Class(c_src), Type::Class(c_dst)) => {
                self.class_inherits_from(c_src, c_dst)
                    || (self.symbols.interfaces.contains_key(c_dst)
                        && self.class_implements_interface(c_src, c_dst))
            }
            (Type::Class(c_src), Type::Interface(i_dst))
            | (Type::GenericInstance(c_src, _), Type::Interface(i_dst)) => {
                self.class_implements_interface(c_src, i_dst)
            }
            (Type::GenericInstance(c_src, _), Type::Class(c_dst))
                if self.symbols.interfaces.contains_key(c_dst) =>
            {
                self.class_implements_interface(c_src, c_dst)
            }
            // Mutable arrays are strictly invariant (already handled by `src.is_assignable_to(dst)`).
            _ => false,
        }
    }

    fn register_builtins(&mut self) {
        let mut file_fields = HashMap::new();
        file_fields.insert(
            "path".to_string(),
            FieldSymbol {
                name: "path".to_string(),
                ty: Type::String,
                is_public: true,
                is_static: false,
                span: Span::default(),
            },
        );

        let mut file_methods = HashMap::new();
        file_methods.insert(
            "exists".to_string(),
            MethodSymbol {
                name: "exists".to_string(),
                params: vec![],
                return_type: Type::Bool,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        file_methods.insert(
            "readText".to_string(),
            MethodSymbol {
                name: "readText".to_string(),
                params: vec![],
                return_type: Type::String,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        file_methods.insert(
            "writeText".to_string(),
            MethodSymbol {
                name: "writeText".to_string(),
                params: vec![("content".to_string(), Type::String)],
                return_type: Type::Bool,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        file_methods.insert(
            "appendText".to_string(),
            MethodSymbol {
                name: "appendText".to_string(),
                params: vec![("content".to_string(), Type::String)],
                return_type: Type::Bool,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        file_methods.insert(
            "delete".to_string(),
            MethodSymbol {
                name: "delete".to_string(),
                params: vec![],
                return_type: Type::Bool,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        file_methods.insert(
            "size".to_string(),
            MethodSymbol {
                name: "size".to_string(),
                params: vec![],
                return_type: Type::Int,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        file_methods.insert(
            "getPath".to_string(),
            MethodSymbol {
                name: "getPath".to_string(),
                params: vec![],
                return_type: Type::String,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        file_methods.insert(
            "readLines".to_string(),
            MethodSymbol {
                name: "readLines".to_string(),
                params: vec![],
                return_type: Type::Array(Box::new(Type::String)),
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );

        self.symbols.classes.insert(
            "File".to_string(),
            ClassSymbol {
                name: "File".to_string(),
                generic_params: Vec::new(),
                extends: None,
                implements: vec![],
                fields: file_fields,
                methods: file_methods,
                constructor: Some(ConstructorSymbol {
                    params: vec![("path".to_string(), Type::String)],
                    span: Span::default(),
                }),
                span: Span::default(),
            },
        );

        let mut map_methods = HashMap::new();
        map_methods.insert(
            "set".to_string(),
            MethodSymbol {
                name: "set".to_string(),
                params: vec![
                    ("key".to_string(), Type::String),
                    ("val".to_string(), Type::Any),
                ],
                return_type: Type::Void,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        map_methods.insert(
            "get".to_string(),
            MethodSymbol {
                name: "get".to_string(),
                params: vec![("key".to_string(), Type::String)],
                return_type: Type::Any,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        map_methods.insert(
            "getOrNull".to_string(),
            MethodSymbol {
                name: "getOrNull".to_string(),
                params: vec![("key".to_string(), Type::String)],
                return_type: Type::Nullable(Box::new(Type::Any)),
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        map_methods.insert(
            "has".to_string(),
            MethodSymbol {
                name: "has".to_string(),
                params: vec![("key".to_string(), Type::String)],
                return_type: Type::Bool,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        map_methods.insert(
            "remove".to_string(),
            MethodSymbol {
                name: "remove".to_string(),
                params: vec![("key".to_string(), Type::String)],
                return_type: Type::Bool,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        map_methods.insert(
            "delete".to_string(),
            MethodSymbol {
                name: "delete".to_string(),
                params: vec![("key".to_string(), Type::String)],
                return_type: Type::Bool,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        map_methods.insert(
            "len".to_string(),
            MethodSymbol {
                name: "len".to_string(),
                params: vec![],
                return_type: Type::Int,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        map_methods.insert(
            "size".to_string(),
            MethodSymbol {
                name: "size".to_string(),
                params: vec![],
                return_type: Type::Int,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        map_methods.insert(
            "keys".to_string(),
            MethodSymbol {
                name: "keys".to_string(),
                params: vec![],
                return_type: Type::Array(Box::new(Type::String)),
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        map_methods.insert(
            "values".to_string(),
            MethodSymbol {
                name: "values".to_string(),
                params: vec![],
                return_type: Type::Array(Box::new(Type::Any)),
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        map_methods.insert(
            "clear".to_string(),
            MethodSymbol {
                name: "clear".to_string(),
                params: vec![],
                return_type: Type::Void,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );

        self.symbols.classes.insert(
            "Map".to_string(),
            ClassSymbol {
                name: "Map".to_string(),
                generic_params: vec!["K".to_string(), "V".to_string()],
                extends: None,
                implements: vec![],
                fields: HashMap::new(),
                methods: map_methods,
                constructor: Some(ConstructorSymbol {
                    params: vec![],
                    span: Span::default(),
                }),
                span: Span::default(),
            },
        );

        // Built-in Task class
        let mut task_methods = HashMap::new();
        task_methods.insert(
            "spawn".to_string(),
            MethodSymbol {
                name: "spawn".to_string(),
                params: vec![("func".to_string(), Type::Unknown)],
                return_type: Type::Class("Task".to_string()),
                is_public: true,
                is_static: true,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        task_methods.insert(
            "sleep".to_string(),
            MethodSymbol {
                name: "sleep".to_string(),
                params: vec![("ms".to_string(), Type::Int)],
                return_type: Type::Void,
                is_public: true,
                is_static: true,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        task_methods.insert(
            "join".to_string(),
            MethodSymbol {
                name: "join".to_string(),
                params: vec![],
                return_type: Type::Any,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        task_methods.insert(
            "wait".to_string(),
            MethodSymbol {
                name: "wait".to_string(),
                params: vec![],
                return_type: Type::Any,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        task_methods.insert(
            "await".to_string(),
            MethodSymbol {
                name: "await".to_string(),
                params: vec![],
                return_type: Type::Any,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        task_methods.insert(
            "isDone".to_string(),
            MethodSymbol {
                name: "isDone".to_string(),
                params: vec![],
                return_type: Type::Bool,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        task_methods.insert(
            "isFinished".to_string(),
            MethodSymbol {
                name: "isFinished".to_string(),
                params: vec![],
                return_type: Type::Bool,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );

        self.symbols.classes.insert(
            "Task".to_string(),
            ClassSymbol {
                name: "Task".to_string(),
                generic_params: vec!["T".to_string()],
                extends: None,
                implements: vec![],
                fields: HashMap::new(),
                methods: task_methods,
                constructor: None,
                span: Span::default(),
            },
        );

        // Built-in Channel class
        let mut chan_methods = HashMap::new();
        chan_methods.insert(
            "send".to_string(),
            MethodSymbol {
                name: "send".to_string(),
                params: vec![("val".to_string(), Type::GenericParam("T".to_string()))],
                return_type: Type::Void,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        chan_methods.insert(
            "recv".to_string(),
            MethodSymbol {
                name: "recv".to_string(),
                params: vec![],
                return_type: Type::GenericParam("T".to_string()),
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        chan_methods.insert(
            "receive".to_string(),
            MethodSymbol {
                name: "receive".to_string(),
                params: vec![],
                return_type: Type::GenericParam("T".to_string()),
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        chan_methods.insert(
            "close".to_string(),
            MethodSymbol {
                name: "close".to_string(),
                params: vec![],
                return_type: Type::Void,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        chan_methods.insert(
            "len".to_string(),
            MethodSymbol {
                name: "len".to_string(),
                params: vec![],
                return_type: Type::Int,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        chan_methods.insert(
            "size".to_string(),
            MethodSymbol {
                name: "size".to_string(),
                params: vec![],
                return_type: Type::Int,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        chan_methods.insert(
            "isEmpty".to_string(),
            MethodSymbol {
                name: "isEmpty".to_string(),
                params: vec![],
                return_type: Type::Bool,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        chan_methods.insert(
            "tryRecv".to_string(),
            MethodSymbol {
                name: "tryRecv".to_string(),
                params: vec![],
                return_type: Type::GenericParam("T".to_string()),
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        chan_methods.insert(
            "trySend".to_string(),
            MethodSymbol {
                name: "trySend".to_string(),
                params: vec![("val".to_string(), Type::GenericParam("T".to_string()))],
                return_type: Type::Bool,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        chan_methods.insert(
            "select".to_string(),
            MethodSymbol {
                name: "select".to_string(),
                params: vec![(
                    "channels".to_string(),
                    Type::Array(Box::new(Type::Class("Channel".to_string()))),
                )],
                return_type: Type::Int,
                is_public: true,
                is_static: true,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );

        self.symbols.classes.insert(
            "Channel".to_string(),
            ClassSymbol {
                name: "Channel".to_string(),
                generic_params: vec!["T".to_string()],
                extends: None,
                implements: vec![],
                fields: HashMap::new(),
                methods: chan_methods,
                constructor: Some(ConstructorSymbol {
                    params: vec![],
                    span: Span::default(),
                }),
                span: Span::default(),
            },
        );

        // Built-in ThreadPool class
        let mut tp_methods = HashMap::new();
        tp_methods.insert(
            "submit".to_string(),
            MethodSymbol {
                name: "submit".to_string(),
                params: vec![
                    ("fn".to_string(), Type::Unknown),
                    ("arg".to_string(), Type::Unknown),
                ],
                return_type: Type::Class("Task".to_string()),
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        tp_methods.insert(
            "shutdown".to_string(),
            MethodSymbol {
                name: "shutdown".to_string(),
                params: vec![],
                return_type: Type::Void,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        tp_methods.insert(
            "workers".to_string(),
            MethodSymbol {
                name: "workers".to_string(),
                params: vec![],
                return_type: Type::Int,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );

        tp_methods.insert(
            "trySubmit".to_string(),
            MethodSymbol {
                name: "trySubmit".to_string(),
                params: vec![
                    ("fn".to_string(), Type::Unknown),
                    ("arg".to_string(), Type::Unknown),
                ],
                return_type: Type::Bool,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        self.symbols.classes.insert(
            "ThreadPool".to_string(),
            ClassSymbol {
                name: "ThreadPool".to_string(),
                generic_params: vec![],
                extends: None,
                implements: vec![],
                fields: HashMap::new(),
                methods: tp_methods,
                constructor: Some(ConstructorSymbol {
                    params: vec![("workers".to_string(), Type::Int)],
                    span: Span::default(),
                }),
                span: Span::default(),
            },
        );

        // Built-in TcpListener class
        let mut listener_methods = HashMap::new();
        listener_methods.insert(
            "serveReactor".to_string(),
            MethodSymbol {
                name: "serveReactor".to_string(),
                params: vec![
                    ("port".to_string(), Type::Int),
                    ("workers".to_string(), Type::Int),
                ],
                return_type: Type::Int,
                is_public: true,
                is_static: true,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        listener_methods.insert(
            "listen".to_string(),
            MethodSymbol {
                name: "listen".to_string(),
                params: vec![("port".to_string(), Type::Int)],
                return_type: Type::Class("TcpListener".to_string()),
                is_public: true,
                is_static: true,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        listener_methods.insert(
            "listenTls".to_string(),
            MethodSymbol {
                name: "listenTls".to_string(),
                params: vec![
                    ("port".to_string(), Type::Int),
                    ("certPemPath".to_string(), Type::String),
                    ("keyPemPath".to_string(), Type::String),
                ],
                return_type: Type::Class("TcpListener".to_string()),
                is_public: true,
                is_static: true,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        listener_methods.insert(
            "bind".to_string(),
            MethodSymbol {
                name: "bind".to_string(),
                params: vec![
                    ("host".to_string(), Type::String),
                    ("port".to_string(), Type::Int),
                ],
                return_type: Type::Class("TcpListener".to_string()),
                is_public: true,
                is_static: true,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        listener_methods.insert(
            "bindTls".to_string(),
            MethodSymbol {
                name: "bindTls".to_string(),
                params: vec![
                    ("host".to_string(), Type::String),
                    ("port".to_string(), Type::Int),
                    ("certPemPath".to_string(), Type::String),
                    ("keyPemPath".to_string(), Type::String),
                ],
                return_type: Type::Class("TcpListener".to_string()),
                is_public: true,
                is_static: true,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        listener_methods.insert(
            "acceptRaw".to_string(),
            MethodSymbol {
                name: "acceptRaw".to_string(),
                params: vec![],
                return_type: Type::Class("TcpStream".to_string()),
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        listener_methods.insert(
            "accept".to_string(),
            MethodSymbol {
                name: "accept".to_string(),
                params: vec![],
                return_type: Type::Class("TcpStream".to_string()),
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        listener_methods.insert(
            "port".to_string(),
            MethodSymbol {
                name: "port".to_string(),
                params: vec![],
                return_type: Type::Int,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        listener_methods.insert(
            "close".to_string(),
            MethodSymbol {
                name: "close".to_string(),
                params: vec![],
                return_type: Type::Void,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        listener_methods.insert(
            "setNonBlocking".to_string(),
            MethodSymbol {
                name: "setNonBlocking".to_string(),
                params: vec![("enabled".to_string(), Type::Bool)],
                return_type: Type::Void,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        listener_methods.insert(
            "tryAccept".to_string(),
            MethodSymbol {
                name: "tryAccept".to_string(),
                params: vec![],
                return_type: Type::Nullable(Box::new(Type::Class("TcpStream".to_string()))),
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        self.symbols.classes.insert(
            "TcpListener".to_string(),
            ClassSymbol {
                name: "TcpListener".to_string(),
                generic_params: vec![],
                extends: None,
                implements: vec![],
                fields: HashMap::new(),
                methods: listener_methods,
                constructor: None,
                span: Span::default(),
            },
        );

        // Built-in TcpStream class
        let mut stream_methods = HashMap::new();
        stream_methods.insert(
            "connect".to_string(),
            MethodSymbol {
                name: "connect".to_string(),
                params: vec![
                    ("host".to_string(), Type::String),
                    ("port".to_string(), Type::Int),
                ],
                return_type: Type::Class("TcpStream".to_string()),
                is_public: true,
                is_static: true,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "connectTls".to_string(),
            MethodSymbol {
                name: "connectTls".to_string(),
                params: vec![
                    ("host".to_string(), Type::String),
                    ("port".to_string(), Type::Int),
                ],
                return_type: Type::Class("TcpStream".to_string()),
                is_public: true,
                is_static: true,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "connectTlsWithCa".to_string(),
            MethodSymbol {
                name: "connectTlsWithCa".to_string(),
                params: vec![
                    ("host".to_string(), Type::String),
                    ("port".to_string(), Type::Int),
                    ("caPemPath".to_string(), Type::String),
                ],
                return_type: Type::Class("TcpStream".to_string()),
                is_public: true,
                is_static: true,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "computeWsAccept".to_string(),
            MethodSymbol {
                name: "computeWsAccept".to_string(),
                params: vec![("key".to_string(), Type::String)],
                return_type: Type::String,
                is_public: true,
                is_static: true,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "read".to_string(),
            MethodSymbol {
                name: "read".to_string(),
                params: vec![],
                return_type: Type::String,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "readBytes".to_string(),
            MethodSymbol {
                name: "readBytes".to_string(),
                params: vec![("maxLen".to_string(), Type::Int)],
                return_type: Type::Array(Box::new(Type::Int)),
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "writeBytes".to_string(),
            MethodSymbol {
                name: "writeBytes".to_string(),
                params: vec![("data".to_string(), Type::Array(Box::new(Type::Int)))],
                return_type: Type::Int,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "readWsFrame".to_string(),
            MethodSymbol {
                name: "readWsFrame".to_string(),
                params: vec![],
                return_type: Type::String,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "readWsClientFrame".to_string(),
            MethodSymbol {
                name: "readWsClientFrame".to_string(),
                params: vec![],
                return_type: Type::String,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "readWsBinaryFrame".to_string(),
            MethodSymbol {
                name: "readWsBinaryFrame".to_string(),
                params: vec![],
                return_type: Type::Array(Box::new(Type::Int)),
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "readWsFrameBytes".to_string(),
            MethodSymbol {
                name: "readWsFrameBytes".to_string(),
                params: vec![],
                return_type: Type::Array(Box::new(Type::Int)),
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "readWsClientBinaryFrame".to_string(),
            MethodSymbol {
                name: "readWsClientBinaryFrame".to_string(),
                params: vec![],
                return_type: Type::Array(Box::new(Type::Int)),
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "write".to_string(),
            MethodSymbol {
                name: "write".to_string(),
                params: vec![("data".to_string(), Type::String)],
                return_type: Type::Int,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "writeWsFrame".to_string(),
            MethodSymbol {
                name: "writeWsFrame".to_string(),
                params: vec![("data".to_string(), Type::String)],
                return_type: Type::Int,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "writeWsClientFrame".to_string(),
            MethodSymbol {
                name: "writeWsClientFrame".to_string(),
                params: vec![("data".to_string(), Type::String)],
                return_type: Type::Int,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "writeWsBinaryFrame".to_string(),
            MethodSymbol {
                name: "writeWsBinaryFrame".to_string(),
                params: vec![("data".to_string(), Type::Array(Box::new(Type::Int)))],
                return_type: Type::Int,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "writeWsClientBinaryFrame".to_string(),
            MethodSymbol {
                name: "writeWsClientBinaryFrame".to_string(),
                params: vec![("data".to_string(), Type::Array(Box::new(Type::Int)))],
                return_type: Type::Int,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "writeWsPing".to_string(),
            MethodSymbol {
                name: "writeWsPing".to_string(),
                params: vec![("data".to_string(), Type::String)],
                return_type: Type::Int,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "writeWsPong".to_string(),
            MethodSymbol {
                name: "writeWsPong".to_string(),
                params: vec![("data".to_string(), Type::String)],
                return_type: Type::Int,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "writeWsClose".to_string(),
            MethodSymbol {
                name: "writeWsClose".to_string(),
                params: vec![
                    ("code".to_string(), Type::Int),
                    ("reason".to_string(), Type::String),
                ],
                return_type: Type::Int,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "close".to_string(),
            MethodSymbol {
                name: "close".to_string(),
                params: vec![],
                return_type: Type::Void,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "startTls".to_string(),
            MethodSymbol {
                name: "startTls".to_string(),
                params: vec![("host".to_string(), Type::String)],
                return_type: Type::Void,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "startTlsWithCa".to_string(),
            MethodSymbol {
                name: "startTlsWithCa".to_string(),
                params: vec![
                    ("host".to_string(), Type::String),
                    ("caPemPath".to_string(), Type::String),
                ],
                return_type: Type::Void,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "acceptTls".to_string(),
            MethodSymbol {
                name: "acceptTls".to_string(),
                params: vec![
                    ("certPemPath".to_string(), Type::String),
                    ("keyPemPath".to_string(), Type::String),
                ],
                return_type: Type::Void,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "setReadTimeout".to_string(),
            MethodSymbol {
                name: "setReadTimeout".to_string(),
                params: vec![("ms".to_string(), Type::Int)],
                return_type: Type::Void,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "setWriteTimeout".to_string(),
            MethodSymbol {
                name: "setWriteTimeout".to_string(),
                params: vec![("ms".to_string(), Type::Int)],
                return_type: Type::Void,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "peerAddr".to_string(),
            MethodSymbol {
                name: "peerAddr".to_string(),
                params: vec![],
                return_type: Type::String,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "localAddr".to_string(),
            MethodSymbol {
                name: "localAddr".to_string(),
                params: vec![],
                return_type: Type::String,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "lastReadTimedOut".to_string(),
            MethodSymbol {
                name: "lastReadTimedOut".to_string(),
                params: vec![],
                return_type: Type::Bool,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "setNonBlocking".to_string(),
            MethodSymbol {
                name: "setNonBlocking".to_string(),
                params: vec![("enabled".to_string(), Type::Bool)],
                return_type: Type::Void,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "tryReadBytes".to_string(),
            MethodSymbol {
                name: "tryReadBytes".to_string(),
                params: vec![("maxLen".to_string(), Type::Int)],
                return_type: Type::Nullable(Box::new(Type::Array(Box::new(Type::Int)))),
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "tryWriteBytes".to_string(),
            MethodSymbol {
                name: "tryWriteBytes".to_string(),
                params: vec![
                    ("data".to_string(), Type::Array(Box::new(Type::Int))),
                    ("offset".to_string(), Type::Int),
                    ("len".to_string(), Type::Int),
                ],
                return_type: Type::Int,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "tryWrite".to_string(),
            MethodSymbol {
                name: "tryWrite".to_string(),
                params: vec![
                    ("data".to_string(), Type::String),
                    ("offset".to_string(), Type::Int),
                ],
                return_type: Type::Int,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "startAcceptTls".to_string(),
            MethodSymbol {
                name: "startAcceptTls".to_string(),
                params: vec![
                    ("certPemPath".to_string(), Type::String),
                    ("keyPemPath".to_string(), Type::String),
                ],
                return_type: Type::Int,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "stepTlsHandshake".to_string(),
            MethodSymbol {
                name: "stepTlsHandshake".to_string(),
                params: vec![],
                return_type: Type::Int,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        stream_methods.insert(
            "tlsPendingInterest".to_string(),
            MethodSymbol {
                name: "tlsPendingInterest".to_string(),
                params: vec![],
                return_type: Type::Int,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        self.symbols.classes.insert(
            "TcpStream".to_string(),
            ClassSymbol {
                name: "TcpStream".to_string(),
                generic_params: vec![],
                extends: None,
                implements: vec![],
                fields: HashMap::new(),
                methods: stream_methods,
                constructor: None,
                span: Span::default(),
            },
        );

        // Built-in IoPoller OS event loop multiplexer (kqueue / epoll / IOCP)
        let mut poller_methods = HashMap::new();
        poller_methods.insert(
            "backend".to_string(),
            MethodSymbol {
                name: "backend".to_string(),
                params: vec![],
                return_type: Type::String,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        poller_methods.insert(
            "registerListener".to_string(),
            MethodSymbol {
                name: "registerListener".to_string(),
                params: vec![
                    (
                        "listener".to_string(),
                        Type::Class("TcpListener".to_string()),
                    ),
                    ("token".to_string(), Type::Int),
                    ("interest".to_string(), Type::Int),
                ],
                return_type: Type::Void,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        poller_methods.insert(
            "registerStream".to_string(),
            MethodSymbol {
                name: "registerStream".to_string(),
                params: vec![
                    ("stream".to_string(), Type::Class("TcpStream".to_string())),
                    ("token".to_string(), Type::Int),
                    ("interest".to_string(), Type::Int),
                ],
                return_type: Type::Void,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        poller_methods.insert(
            "modifyStream".to_string(),
            MethodSymbol {
                name: "modifyStream".to_string(),
                params: vec![
                    ("stream".to_string(), Type::Class("TcpStream".to_string())),
                    ("token".to_string(), Type::Int),
                    ("interest".to_string(), Type::Int),
                ],
                return_type: Type::Void,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        poller_methods.insert(
            "deregisterListener".to_string(),
            MethodSymbol {
                name: "deregisterListener".to_string(),
                params: vec![(
                    "listener".to_string(),
                    Type::Class("TcpListener".to_string()),
                )],
                return_type: Type::Void,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        poller_methods.insert(
            "deregisterStream".to_string(),
            MethodSymbol {
                name: "deregisterStream".to_string(),
                params: vec![("stream".to_string(), Type::Class("TcpStream".to_string()))],
                return_type: Type::Void,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        poller_methods.insert(
            "poll".to_string(),
            MethodSymbol {
                name: "poll".to_string(),
                params: vec![
                    ("maxEvents".to_string(), Type::Int),
                    ("timeoutMs".to_string(), Type::Int),
                ],
                return_type: Type::Array(Box::new(Type::Int)),
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        poller_methods.insert(
            "wake".to_string(),
            MethodSymbol {
                name: "wake".to_string(),
                params: vec![],
                return_type: Type::Void,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        poller_methods.insert(
            "close".to_string(),
            MethodSymbol {
                name: "close".to_string(),
                params: vec![],
                return_type: Type::Void,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        self.symbols.classes.insert(
            "IoPoller".to_string(),
            ClassSymbol {
                name: "IoPoller".to_string(),
                generic_params: vec![],
                extends: None,
                implements: vec![],
                fields: HashMap::new(),
                methods: poller_methods,
                constructor: Some(ConstructorSymbol {
                    params: vec![],
                    span: Span::default(),
                }),
                span: Span::default(),
            },
        );

        // Built-in Arena class (Memory Domain - Specification 02)
        let mut arena_methods = HashMap::new();
        arena_methods.insert(
            "create".to_string(),
            MethodSymbol {
                name: "create".to_string(),
                params: vec![],
                return_type: Type::Class("Arena".to_string()),
                is_public: true,
                is_static: true,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        arena_methods.insert(
            "scoped".to_string(),
            MethodSymbol {
                name: "scoped".to_string(),
                params: vec![("action".to_string(), Type::Unknown)],
                return_type: Type::Unknown,
                is_public: true,
                is_static: true,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        arena_methods.insert(
            "alloc".to_string(),
            MethodSymbol {
                name: "alloc".to_string(),
                params: vec![("obj".to_string(), Type::Unknown)],
                return_type: Type::Unknown,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        arena_methods.insert(
            "reset".to_string(),
            MethodSymbol {
                name: "reset".to_string(),
                params: vec![],
                return_type: Type::Void,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        arena_methods.insert(
            "destroy".to_string(),
            MethodSymbol {
                name: "destroy".to_string(),
                params: vec![],
                return_type: Type::Void,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        arena_methods.insert(
            "allocatedBytes".to_string(),
            MethodSymbol {
                name: "allocatedBytes".to_string(),
                params: vec![],
                return_type: Type::Int,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );

        self.symbols.classes.insert(
            "Arena".to_string(),
            ClassSymbol {
                name: "Arena".to_string(),
                generic_params: vec![],
                extends: None,
                implements: vec![],
                fields: HashMap::new(),
                methods: arena_methods,
                constructor: Some(ConstructorSymbol {
                    params: vec![],
                    span: Span::default(),
                }),
                span: Span::default(),
            },
        );

        // Built-in `Sqlite` native database driver static interface
        let mut sqlite_methods = HashMap::new();
        let add_sq = |map: &mut HashMap<String, MethodSymbol>,
                      name: &str,
                      params: Vec<(&str, Type)>,
                      return_type: Type| {
            map.insert(
                name.to_string(),
                MethodSymbol {
                    name: name.to_string(),
                    params: params
                        .into_iter()
                        .map(|(n, t)| (n.to_string(), t))
                        .collect(),
                    return_type,
                    is_public: true,
                    is_static: true,
                    is_override: false,
                    is_async: false,
                    generic_params: Vec::new(),
                    span: Span::default(),
                },
            );
        };
        add_sq(
            &mut sqlite_methods,
            "open",
            vec![("path", Type::String)],
            Type::Int,
        );
        add_sq(
            &mut sqlite_methods,
            "close",
            vec![("handle", Type::Int)],
            Type::Void,
        );
        add_sq(
            &mut sqlite_methods,
            "exec",
            vec![("handle", Type::Int), ("sql", Type::String)],
            Type::Void,
        );
        add_sq(
            &mut sqlite_methods,
            "changes",
            vec![("handle", Type::Int)],
            Type::Int,
        );
        add_sq(
            &mut sqlite_methods,
            "lastInsertRowId",
            vec![("handle", Type::Int)],
            Type::Int,
        );
        add_sq(
            &mut sqlite_methods,
            "prepare",
            vec![("handle", Type::Int), ("sql", Type::String)],
            Type::Int,
        );
        add_sq(
            &mut sqlite_methods,
            "bindInt",
            vec![
                ("stmt", Type::Int),
                ("index", Type::Int),
                ("val", Type::Int),
            ],
            Type::Void,
        );
        add_sq(
            &mut sqlite_methods,
            "bindFloat",
            vec![
                ("stmt", Type::Int),
                ("index", Type::Int),
                ("val", Type::Float),
            ],
            Type::Void,
        );
        add_sq(
            &mut sqlite_methods,
            "bindText",
            vec![
                ("stmt", Type::Int),
                ("index", Type::Int),
                ("val", Type::String),
            ],
            Type::Void,
        );
        add_sq(
            &mut sqlite_methods,
            "bindNull",
            vec![("stmt", Type::Int), ("index", Type::Int)],
            Type::Void,
        );
        add_sq(
            &mut sqlite_methods,
            "step",
            vec![("stmt", Type::Int)],
            Type::Int,
        );
        add_sq(
            &mut sqlite_methods,
            "columnCount",
            vec![("stmt", Type::Int)],
            Type::Int,
        );
        add_sq(
            &mut sqlite_methods,
            "columnName",
            vec![("stmt", Type::Int), ("col", Type::Int)],
            Type::String,
        );
        add_sq(
            &mut sqlite_methods,
            "columnType",
            vec![("stmt", Type::Int), ("col", Type::Int)],
            Type::Int,
        );
        add_sq(
            &mut sqlite_methods,
            "columnInt",
            vec![("stmt", Type::Int), ("col", Type::Int)],
            Type::Int,
        );
        add_sq(
            &mut sqlite_methods,
            "columnFloat",
            vec![("stmt", Type::Int), ("col", Type::Int)],
            Type::Float,
        );
        add_sq(
            &mut sqlite_methods,
            "columnText",
            vec![("stmt", Type::Int), ("col", Type::Int)],
            Type::String,
        );
        add_sq(
            &mut sqlite_methods,
            "bindBlob",
            vec![
                ("stmt", Type::Int),
                ("idx", Type::Int),
                ("val", Type::Array(Box::new(Type::Int))),
            ],
            Type::Void,
        );
        add_sq(
            &mut sqlite_methods,
            "columnBlob",
            vec![("stmt", Type::Int), ("col", Type::Int)],
            Type::Array(Box::new(Type::Int)),
        );
        add_sq(
            &mut sqlite_methods,
            "reset",
            vec![("stmt", Type::Int)],
            Type::Void,
        );
        add_sq(
            &mut sqlite_methods,
            "finalize",
            vec![("stmt", Type::Int)],
            Type::Void,
        );
        self.symbols.classes.insert(
            "Sqlite".to_string(),
            ClassSymbol {
                name: "Sqlite".to_string(),
                generic_params: vec![],
                extends: None,
                implements: vec![],
                fields: HashMap::new(),
                methods: sqlite_methods,
                constructor: None,
                span: Span::default(),
            },
        );

        // Built-in static Crypto native constant-time cryptography bridge
        let int_arr = Type::Array(Box::new(Type::Int));
        let mut crypto_methods = HashMap::new();
        let add_cr = |map: &mut HashMap<String, MethodSymbol>,
                      name: &str,
                      params: Vec<(&str, Type)>,
                      return_type: Type| {
            map.insert(
                name.to_string(),
                MethodSymbol {
                    name: name.to_string(),
                    params: params
                        .into_iter()
                        .map(|(n, t)| (n.to_string(), t))
                        .collect(),
                    return_type,
                    is_public: true,
                    is_static: true,
                    is_override: false,
                    is_async: false,
                    generic_params: Vec::new(),
                    span: Span::default(),
                },
            );
        };
        add_cr(
            &mut crypto_methods,
            "ctEquals",
            vec![("a", int_arr.clone()), ("b", int_arr.clone())],
            Type::Bool,
        );
        add_cr(
            &mut crypto_methods,
            "ctEqualsStr",
            vec![("a", Type::String), ("b", Type::String)],
            Type::Bool,
        );
        add_cr(
            &mut crypto_methods,
            "ctSelect",
            vec![
                ("cond", Type::Int),
                ("ifTrue", Type::Int),
                ("ifFalse", Type::Int),
            ],
            Type::Int,
        );
        add_cr(
            &mut crypto_methods,
            "zeroize",
            vec![("buf", int_arr.clone())],
            Type::Void,
        );
        add_cr(
            &mut crypto_methods,
            "sha256Bytes",
            vec![("data", int_arr.clone())],
            int_arr.clone(),
        );
        add_cr(
            &mut crypto_methods,
            "sha512Bytes",
            vec![("data", int_arr.clone())],
            int_arr.clone(),
        );
        add_cr(
            &mut crypto_methods,
            "sha512Hex",
            vec![("input", Type::String)],
            Type::String,
        );
        add_cr(
            &mut crypto_methods,
            "hmacSha256",
            vec![("key", int_arr.clone()), ("msg", int_arr.clone())],
            int_arr.clone(),
        );
        add_cr(
            &mut crypto_methods,
            "pbkdf2Sha256",
            vec![
                ("password", int_arr.clone()),
                ("salt", int_arr.clone()),
                ("iterations", Type::Int),
                ("dkLen", Type::Int),
            ],
            int_arr.clone(),
        );
        add_cr(
            &mut crypto_methods,
            "hkdfExtract",
            vec![("salt", int_arr.clone()), ("ikm", int_arr.clone())],
            int_arr.clone(),
        );
        add_cr(
            &mut crypto_methods,
            "hkdfExpand",
            vec![
                ("prk", int_arr.clone()),
                ("info", int_arr.clone()),
                ("okmLen", Type::Int),
            ],
            int_arr.clone(),
        );
        add_cr(
            &mut crypto_methods,
            "chacha20Poly1305Seal",
            vec![
                ("key", int_arr.clone()),
                ("nonce", int_arr.clone()),
                ("aad", int_arr.clone()),
                ("plaintext", int_arr.clone()),
            ],
            int_arr.clone(),
        );
        add_cr(
            &mut crypto_methods,
            "chacha20Poly1305Open",
            vec![
                ("key", int_arr.clone()),
                ("nonce", int_arr.clone()),
                ("aad", int_arr.clone()),
                ("ciphertextAndTag", int_arr.clone()),
            ],
            int_arr.clone(),
        );
        add_cr(
            &mut crypto_methods,
            "aes256GcmSeal",
            vec![
                ("key", int_arr.clone()),
                ("nonce", int_arr.clone()),
                ("aad", int_arr.clone()),
                ("plaintext", int_arr.clone()),
            ],
            int_arr.clone(),
        );
        add_cr(
            &mut crypto_methods,
            "aes256GcmOpen",
            vec![
                ("key", int_arr.clone()),
                ("nonce", int_arr.clone()),
                ("aad", int_arr.clone()),
                ("ciphertextAndTag", int_arr.clone()),
            ],
            int_arr.clone(),
        );
        add_cr(
            &mut crypto_methods,
            "ed25519PublicKey",
            vec![("seed", int_arr.clone())],
            int_arr.clone(),
        );
        add_cr(
            &mut crypto_methods,
            "ed25519Sign",
            vec![("seed", int_arr.clone()), ("msg", int_arr.clone())],
            int_arr.clone(),
        );
        add_cr(
            &mut crypto_methods,
            "ed25519Verify",
            vec![
                ("publicKey", int_arr.clone()),
                ("msg", int_arr.clone()),
                ("signature", int_arr.clone()),
            ],
            Type::Bool,
        );
        add_cr(
            &mut crypto_methods,
            "hmacSha512",
            vec![("key", int_arr.clone()), ("msg", int_arr.clone())],
            int_arr.clone(),
        );
        add_cr(
            &mut crypto_methods,
            "rsaSha256Verify",
            vec![
                ("modulus", int_arr.clone()),
                ("exponent", int_arr.clone()),
                ("msg", int_arr.clone()),
                ("signature", int_arr.clone()),
            ],
            Type::Bool,
        );
        add_cr(
            &mut crypto_methods,
            "ecdsaP256PublicKey",
            vec![("privateKey", int_arr.clone())],
            int_arr.clone(),
        );
        add_cr(
            &mut crypto_methods,
            "ecdsaP256Sign",
            vec![("privateKey", int_arr.clone()), ("msg", int_arr.clone())],
            int_arr.clone(),
        );
        add_cr(
            &mut crypto_methods,
            "ecdsaP256Verify",
            vec![
                ("pubX", int_arr.clone()),
                ("pubY", int_arr.clone()),
                ("msg", int_arr.clone()),
                ("signature", int_arr),
            ],
            Type::Bool,
        );
        self.symbols.classes.insert(
            "Crypto".to_string(),
            ClassSymbol {
                name: "Crypto".to_string(),
                generic_params: vec![],
                extends: None,
                implements: vec![],
                fields: HashMap::new(),
                methods: crypto_methods,
                constructor: None,
                span: Span::default(),
            },
        );

        // Built-in Mutex synchronization primitive
        let mut mutex_methods = HashMap::new();
        for (mname, ret) in [
            ("lock", Type::Void),
            ("unlock", Type::Void),
            ("tryLock", Type::Bool),
        ] {
            mutex_methods.insert(
                mname.to_string(),
                MethodSymbol {
                    name: mname.to_string(),
                    params: vec![],
                    return_type: ret,
                    is_public: true,
                    is_static: false,
                    is_override: false,
                    is_async: false,
                    generic_params: Vec::new(),
                    span: Span::default(),
                },
            );
        }
        self.symbols.classes.insert(
            "Mutex".to_string(),
            ClassSymbol {
                name: "Mutex".to_string(),
                generic_params: vec![],
                extends: None,
                implements: vec![],
                fields: HashMap::new(),
                methods: mutex_methods,
                constructor: Some(ConstructorSymbol {
                    params: vec![],
                    span: Span::default(),
                }),
                span: Span::default(),
            },
        );

        // Built-in AtomicInt lock-free synchronization primitive
        let mut atomic_methods = HashMap::new();
        let add_at = |map: &mut HashMap<String, MethodSymbol>,
                      name: &str,
                      params: Vec<(&str, Type)>,
                      return_type: Type| {
            map.insert(
                name.to_string(),
                MethodSymbol {
                    name: name.to_string(),
                    params: params
                        .into_iter()
                        .map(|(n, t)| (n.to_string(), t))
                        .collect(),
                    return_type,
                    is_public: true,
                    is_static: false,
                    is_override: false,
                    is_async: false,
                    generic_params: Vec::new(),
                    span: Span::default(),
                },
            );
        };
        add_at(&mut atomic_methods, "load", vec![], Type::Int);
        add_at(
            &mut atomic_methods,
            "store",
            vec![("val", Type::Int)],
            Type::Void,
        );
        add_at(
            &mut atomic_methods,
            "fetchAdd",
            vec![("delta", Type::Int)],
            Type::Int,
        );
        add_at(
            &mut atomic_methods,
            "fetchSub",
            vec![("delta", Type::Int)],
            Type::Int,
        );
        add_at(
            &mut atomic_methods,
            "compareExchange",
            vec![("expected", Type::Int), ("desired", Type::Int)],
            Type::Bool,
        );
        self.symbols.classes.insert(
            "AtomicInt".to_string(),
            ClassSymbol {
                name: "AtomicInt".to_string(),
                generic_params: vec![],
                extends: None,
                implements: vec![],
                fields: HashMap::new(),
                methods: atomic_methods,
                constructor: Some(ConstructorSymbol {
                    params: vec![("initial".to_string(), Type::Int)],
                    span: Span::default(),
                }),
                span: Span::default(),
            },
        );

        // Built-in static Dir filesystem operations
        let mut dir_methods = HashMap::new();
        add_cr(
            &mut dir_methods,
            "exists",
            vec![("path", Type::String)],
            Type::Bool,
        );
        add_cr(
            &mut dir_methods,
            "create",
            vec![("path", Type::String)],
            Type::Bool,
        );
        add_cr(
            &mut dir_methods,
            "list",
            vec![("path", Type::String)],
            Type::Array(Box::new(Type::String)),
        );
        add_cr(
            &mut dir_methods,
            "remove",
            vec![("path", Type::String)],
            Type::Bool,
        );
        self.symbols.classes.insert(
            "Dir".to_string(),
            ClassSymbol {
                name: "Dir".to_string(),
                generic_params: vec![],
                extends: None,
                implements: vec![],
                fields: HashMap::new(),
                methods: dir_methods,
                constructor: None,
                span: Span::default(),
            },
        );

        // Built-in static Signal handling (SIGINT / SIGTERM)
        let mut sig_methods = HashMap::new();
        add_cr(&mut sig_methods, "trapShutdown", vec![], Type::Void);
        add_cr(&mut sig_methods, "shouldShutdown", vec![], Type::Bool);
        add_cr(&mut sig_methods, "reset", vec![], Type::Void);
        self.symbols.classes.insert(
            "Signal".to_string(),
            ClassSymbol {
                name: "Signal".to_string(),
                generic_params: vec![],
                extends: None,
                implements: vec![],
                fields: HashMap::new(),
                methods: sig_methods,
                constructor: None,
                span: Span::default(),
            },
        );

        // Built-in `StackFrame` class (always in scope for structured stack traces)
        let mut sf_fields = HashMap::new();
        for (fname, fty) in [
            ("function", Type::String),
            ("file", Type::String),
            ("line", Type::Int),
            ("column", Type::Int),
        ] {
            sf_fields.insert(
                fname.to_string(),
                FieldSymbol {
                    name: fname.to_string(),
                    ty: fty,
                    is_public: true,
                    is_static: false,
                    span: Span::default(),
                },
            );
        }
        let mut sf_methods = HashMap::new();
        sf_methods.insert(
            "toString".to_string(),
            MethodSymbol {
                name: "toString".to_string(),
                params: vec![],
                return_type: Type::String,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        self.symbols.classes.insert(
            "StackFrame".to_string(),
            ClassSymbol {
                name: "StackFrame".to_string(),
                generic_params: vec![],
                extends: None,
                implements: vec![],
                fields: sf_fields,
                methods: sf_methods,
                constructor: Some(ConstructorSymbol {
                    params: vec![
                        ("function".to_string(), Type::String),
                        ("file".to_string(), Type::String),
                        ("line".to_string(), Type::Int),
                        ("column".to_string(), Type::Int),
                    ],
                    span: Span::default(),
                }),
                span: Span::default(),
            },
        );

        // Built-in base `Error` class (always in scope; extendable by user classes)
        let mut err_fields = HashMap::new();
        for (fname, fty) in [
            ("name", Type::String),
            ("message", Type::String),
            ("code", Type::String),
            ("stack", Type::String),
            (
                "frames",
                Type::Array(Box::new(Type::Class("StackFrame".to_string()))),
            ),
            (
                "cause",
                Type::Nullable(Box::new(Type::Class("Error".to_string()))),
            ),
        ] {
            err_fields.insert(
                fname.to_string(),
                FieldSymbol {
                    name: fname.to_string(),
                    ty: fty,
                    is_public: true,
                    is_static: false,
                    span: Span::default(),
                },
            );
        }
        let mut err_methods = HashMap::new();
        let err_ty = Type::Class("Error".to_string());
        err_methods.insert(
            "withCode".to_string(),
            MethodSymbol {
                name: "withCode".to_string(),
                params: vec![("code".to_string(), Type::String)],
                return_type: err_ty.clone(),
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        err_methods.insert(
            "withCause".to_string(),
            MethodSymbol {
                name: "withCause".to_string(),
                params: vec![("cause".to_string(), err_ty.clone())],
                return_type: err_ty.clone(),
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        err_methods.insert(
            "hasCause".to_string(),
            MethodSymbol {
                name: "hasCause".to_string(),
                params: vec![],
                return_type: Type::Bool,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        err_methods.insert(
            "toString".to_string(),
            MethodSymbol {
                name: "toString".to_string(),
                params: vec![],
                return_type: Type::String,
                is_public: true,
                is_static: false,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        err_methods.insert(
            "wrap".to_string(),
            MethodSymbol {
                name: "wrap".to_string(),
                params: vec![
                    ("message".to_string(), Type::String),
                    ("cause".to_string(), err_ty.clone()),
                ],
                return_type: err_ty,
                is_public: true,
                is_static: true,
                is_override: false,
                is_async: false,
                generic_params: Vec::new(),
                span: Span::default(),
            },
        );
        self.symbols.classes.insert(
            "Error".to_string(),
            ClassSymbol {
                name: "Error".to_string(),
                generic_params: vec![],
                extends: None,
                implements: vec![],
                fields: err_fields,
                methods: err_methods,
                constructor: Some(ConstructorSymbol {
                    params: vec![("message".to_string(), Type::String)],
                    span: Span::default(),
                }),
                span: Span::default(),
            },
        );

        // Built-in runtime & stdlib Error subclasses (inherit fields/methods via Pass 1.5)
        for sub_name in [
            "NullReferenceError",
            "IndexOutOfBoundsError",
            "DivisionByZeroError",
            "ValueError",
            "IoError",
            "NetworkError",
            "TimeoutError",
            "DatabaseError",
        ] {
            self.symbols.classes.insert(
                sub_name.to_string(),
                ClassSymbol {
                    name: sub_name.to_string(),
                    generic_params: vec![],
                    extends: Some("Error".to_string()),
                    implements: vec![],
                    fields: HashMap::new(),
                    methods: HashMap::new(),
                    constructor: Some(ConstructorSymbol {
                        params: vec![("message".to_string(), Type::String)],
                        span: Span::default(),
                    }),
                    span: Span::default(),
                },
            );
        }
    }

    pub fn check_program(&mut self, program: &Program) -> Result<(), Vec<Diagnostic>> {
        // Pass 1: Collect all top-level symbols (functions, classes, enums, interfaces)
        for item in &program.items {
            match item {
                Item::Interface(iface) => self.register_interface(iface),
                Item::Class(cls) => self.register_class(cls),
                Item::Enum(en) => self.register_enum(en),
                Item::Function(func) => self.register_function(func),
                Item::ExternFunc(ext) => self.register_extern_func(ext),
                Item::Namespace(ns) => self.register_namespace(ns, None),
                Item::Import(_) => {}
            }
        }

        // Pass 1.25: Resolve forward references to enums and interfaces inside all registered signatures
        self.resolve_all_symbol_types();

        // Pass 1.5: Resolve class inheritance (`extends`), detect cycles, inherit fields & methods
        self.resolve_class_inheritance();

        // Pass 2: Check interface conformance for all classes (including nested namespaces)
        self.check_items_interface_conformance(&program.items, None);

        // Pass 3: Type check all bodies (functions, methods, constructors, enums)
        for item in &program.items {
            match item {
                Item::Function(func) => self.check_function(func),
                Item::Class(cls) => self.check_class_body(cls),
                Item::Enum(en) => self.check_enum_body(en),
                Item::Namespace(ns) => self.check_namespace_body(ns, None),
                Item::Interface(_) | Item::Import(_) | Item::ExternFunc(_) => {}
            }
        }

        if self.diagnostics.is_empty() {
            Ok(())
        } else {
            Err(self.diagnostics.clone())
        }
    }

    fn resolve_all_symbol_types(&mut self) {
        let ifaces: HashSet<String> = self.symbols.interfaces.keys().cloned().collect();
        let enums: HashSet<String> = self.symbols.enums.keys().cloned().collect();
        fn fix_ty(ty: Type, ifaces: &HashSet<String>, enums: &HashSet<String>) -> Type {
            match ty {
                Type::Class(name) if ifaces.contains(&name) => Type::Interface(name),
                Type::Class(name) if enums.contains(&name) => Type::Enum(name),
                Type::Nullable(inner) => Type::Nullable(Box::new(fix_ty(*inner, ifaces, enums))),
                Type::Array(inner) => Type::Array(Box::new(fix_ty(*inner, ifaces, enums))),
                Type::GenericInstance(name, args) => Type::GenericInstance(
                    name,
                    args.into_iter().map(|a| fix_ty(a, ifaces, enums)).collect(),
                ),
                Type::Function {
                    params,
                    return_type,
                } => Type::Function {
                    params: params
                        .into_iter()
                        .map(|p| fix_ty(p, ifaces, enums))
                        .collect(),
                    return_type: Box::new(fix_ty(*return_type, ifaces, enums)),
                },
                other => other,
            }
        }

        for cls in self.symbols.classes.values_mut() {
            for f in cls.fields.values_mut() {
                f.ty = fix_ty(f.ty.clone(), &ifaces, &enums);
            }
            if let Some(ctor) = &mut cls.constructor {
                for (_, pt) in &mut ctor.params {
                    *pt = fix_ty(pt.clone(), &ifaces, &enums);
                }
            }
            for m in cls.methods.values_mut() {
                for (_, pt) in &mut m.params {
                    *pt = fix_ty(pt.clone(), &ifaces, &enums);
                }
                m.return_type = fix_ty(m.return_type.clone(), &ifaces, &enums);
            }
        }
        for en in self.symbols.enums.values_mut() {
            for v in &mut en.variants {
                for (_, ft) in &mut v.fields {
                    *ft = fix_ty(ft.clone(), &ifaces, &enums);
                }
            }
            for m in en.methods.values_mut() {
                for (_, pt) in &mut m.params {
                    *pt = fix_ty(pt.clone(), &ifaces, &enums);
                }
                m.return_type = fix_ty(m.return_type.clone(), &ifaces, &enums);
            }
        }
        for iface in self.symbols.interfaces.values_mut() {
            for m in iface.methods.values_mut() {
                for (_, pt) in &mut m.params {
                    *pt = fix_ty(pt.clone(), &ifaces, &enums);
                }
                m.return_type = fix_ty(m.return_type.clone(), &ifaces, &enums);
            }
        }
        for func in self.symbols.functions.values_mut() {
            for (_, pt) in &mut func.params {
                *pt = fix_ty(pt.clone(), &ifaces, &enums);
            }
            func.return_type = fix_ty(func.return_type.clone(), &ifaces, &enums);
        }
    }

    fn resolve_class_inheritance(&mut self) {
        let class_names: Vec<String> = self.symbols.classes.keys().cloned().collect();
        // 1. Validate parent existence & reject cycles
        let mut valid_parents: HashMap<String, String> = HashMap::new();
        for name in &class_names {
            let Some(cls) = self.symbols.classes.get(name) else {
                continue;
            };
            let Some(parent) = cls.extends.clone() else {
                continue;
            };
            let span = cls.span;
            if !self.symbols.classes.contains_key(&parent) {
                self.error(
                    format!("Class '{name}' extends undefined class '{parent}'"),
                    span,
                );
                continue;
            }
            let mut visited = std::collections::HashSet::new();
            visited.insert(name.clone());
            let mut cur = Some(parent.clone());
            let mut has_cycle = false;
            while let Some(p) = cur {
                if !visited.insert(p.clone()) {
                    self.error(
                        format!("Cyclic inheritance detected involving class '{name}'"),
                        span,
                    );
                    has_cycle = true;
                    break;
                }
                cur = self.symbols.classes.get(&p).and_then(|c| c.extends.clone());
            }
            if !has_cycle {
                valid_parents.insert(name.clone(), parent);
            }
        }

        // 2. Topological inheritance propagation: copy parent fields/methods into subclasses
        //    and validate `override` annotations.
        let mut resolved = std::collections::HashSet::new();
        for _ in 0..=class_names.len() {
            let mut progress = false;
            for name in &class_names {
                if resolved.contains(name) {
                    continue;
                }
                let Some(parent_name) = valid_parents.get(name) else {
                    // Root class: validate no spurious `override` methods
                    if let Some(cls) = self.symbols.classes.get(name).cloned() {
                        for m in cls.methods.values() {
                            if m.is_override {
                                self.error(
                                    format!(
                                        "Method '{}' in class '{}' is marked 'override' but '{}' has no parent class",
                                        m.name, name, name
                                    ),
                                    m.span,
                                );
                            }
                        }
                    }
                    resolved.insert(name.clone());
                    progress = true;
                    continue;
                };
                if !resolved.contains(parent_name) {
                    continue;
                }
                let Some(parent_sym) = self.symbols.classes.get(parent_name).cloned() else {
                    resolved.insert(name.clone());
                    progress = true;
                    continue;
                };
                let Some(mut child_sym) = self.symbols.classes.get(name).cloned() else {
                    resolved.insert(name.clone());
                    progress = true;
                    continue;
                };
                // Inherit parent fields; reject subclass field shadowing to prevent layout corruption
                for (fname, fsym) in &parent_sym.fields {
                    if let Some(child_field) = child_sym.fields.get(fname) {
                        self.error(
                            format!(
                                "Field '{fname}' in subclass '{name}' cannot shadow inherited field from parent '{parent_name}'"
                            ),
                            child_field.span,
                        );
                    } else {
                        child_sym.fields.insert(fname.clone(), fsym.clone());
                    }
                }
                // Check override validity on child methods (arity, parameter types, return type,
                // static/async parity, and non-narrowing visibility)
                for (mname, cm) in &child_sym.methods {
                    if let Some(pm) = parent_sym.methods.get(mname) {
                        let params_match = cm.params.len() == pm.params.len()
                            && cm
                                .params
                                .iter()
                                .zip(pm.params.iter())
                                .all(|((_, ct), (_, pt))| ct == pt);
                        let ret_match = cm.return_type == pm.return_type
                            || self.is_assignable(&cm.return_type, &pm.return_type);
                        if !params_match || !ret_match {
                            self.error(
                                format!(
                                    "Method '{mname}' in subclass '{name}' has incompatible signature with parent '{parent_name}'"
                                ),
                                cm.span,
                            );
                        }
                        if cm.is_static != pm.is_static {
                            self.error(
                                format!(
                                    "Method '{mname}' in subclass '{name}' cannot change static modifier of parent '{parent_name}'"
                                ),
                                cm.span,
                            );
                        }
                        if cm.is_async != pm.is_async {
                            self.error(
                                format!(
                                    "Method '{mname}' in subclass '{name}' cannot change async modifier of parent '{parent_name}'"
                                ),
                                cm.span,
                            );
                        }
                        if pm.is_public && !cm.is_public {
                            self.error(
                                format!(
                                    "Method '{mname}' in subclass '{name}' cannot narrow visibility from public to private"
                                ),
                                cm.span,
                            );
                        }
                    } else if cm.is_override {
                        self.error(
                            format!(
                                "Method '{mname}' in class '{name}' is marked 'override' but does not override any method in '{parent_name}'"
                            ),
                            cm.span,
                        );
                    }
                }
                // Inherit parent methods not overridden by child
                for (mname, pm) in &parent_sym.methods {
                    child_sym
                        .methods
                        .entry(mname.clone())
                        .or_insert_with(|| pm.clone());
                }
                self.symbols.classes.insert(name.clone(), child_sym);
                resolved.insert(name.clone());
                progress = true;
            }
            if !progress {
                break;
            }
        }
    }

    fn check_items_interface_conformance(&mut self, items: &[Item], ns_prefix: Option<&str>) {
        for item in items {
            match item {
                Item::Class(cls) => {
                    if let Some(prefix) = ns_prefix {
                        let mut prefixed = cls.clone();
                        prefixed.name = format!("{prefix}_{}", cls.name);
                        self.check_interface_conformance(&prefixed);
                    } else {
                        self.check_interface_conformance(cls);
                    }
                }
                Item::Namespace(ns) => {
                    let next_prefix = match ns_prefix {
                        Some(p) => format!("{p}_{}", ns.name),
                        None => ns.name.clone(),
                    };
                    self.check_items_interface_conformance(&ns.items, Some(&next_prefix));
                }
                _ => {}
            }
        }
    }

    fn register_namespace(&mut self, ns: &NamespaceDecl, parent_prefix: Option<&str>) {
        let prefix = match parent_prefix {
            Some(p) => format!("{p}_{}", ns.name),
            None => ns.name.clone(),
        };
        for item in &ns.items {
            match item {
                Item::Function(func) => {
                    let mut namespaced_func = func.clone();
                    namespaced_func.name = format!("{prefix}_{}", func.name);
                    self.register_function(&namespaced_func);
                }
                Item::ExternFunc(ext) => {
                    let mut namespaced_ext = ext.clone();
                    namespaced_ext.name = format!("{prefix}_{}", ext.name);
                    self.register_extern_func(&namespaced_ext);
                }
                Item::Class(cls) => {
                    let mut namespaced_cls = cls.clone();
                    namespaced_cls.name = format!("{prefix}_{}", cls.name);
                    self.register_class(&namespaced_cls);
                }
                Item::Enum(en) => {
                    let mut namespaced_en = en.clone();
                    namespaced_en.name = format!("{prefix}_{}", en.name);
                    self.register_enum(&namespaced_en);
                }
                Item::Interface(iface) => {
                    let mut namespaced_iface = iface.clone();
                    namespaced_iface.name = format!("{prefix}_{}", iface.name);
                    self.register_interface(&namespaced_iface);
                }
                Item::Namespace(sub_ns) => {
                    self.register_namespace(sub_ns, Some(&prefix));
                }
                Item::Import(_) => {}
            }
        }
    }

    fn check_namespace_body(&mut self, ns: &NamespaceDecl, parent_prefix: Option<&str>) {
        let prefix = match parent_prefix {
            Some(p) => format!("{p}_{}", ns.name),
            None => ns.name.clone(),
        };
        for item in &ns.items {
            match item {
                Item::Function(func) => {
                    let mut namespaced_func = func.clone();
                    namespaced_func.name = format!("{prefix}_{}", func.name);
                    self.check_function(&namespaced_func);
                }
                Item::Class(cls) => {
                    let mut namespaced_cls = cls.clone();
                    namespaced_cls.name = format!("{prefix}_{}", cls.name);
                    self.check_class_body(&namespaced_cls);
                }
                Item::Enum(en) => {
                    let mut namespaced_en = en.clone();
                    namespaced_en.name = format!("{prefix}_{}", en.name);
                    self.check_enum_body(&namespaced_en);
                }
                Item::Namespace(sub_ns) => {
                    self.check_namespace_body(sub_ns, Some(&prefix));
                }
                _ => {}
            }
        }
    }

    pub fn into_symbols(self) -> SymbolTable {
        self.symbols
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

    fn error(&mut self, message: impl Into<String>, span: Span) {
        self.diagnostics
            .push(Diagnostic::error("LANG-020", message, span));
    }

    fn check_member_visibility(
        &mut self,
        class_name: &str,
        member_name: &str,
        is_public: bool,
        span: Span,
    ) {
        if !is_public && self.current_class.as_deref() != Some(class_name) {
            self.error(
                format!("Member '{member_name}' of class '{class_name}' is private"),
                span,
            );
        }
    }

    fn generic_parameter_name<'a>(&self, ty: &'a Type) -> Option<&'a str> {
        match ty {
            Type::GenericParam(name) => Some(name),
            Type::Class(name) => self
                .current_class
                .as_ref()
                .and_then(|class_name| self.symbols.classes.get(class_name))
                .filter(|class| class.generic_params.iter().any(|param| param == name))
                .map(|_| name.as_str()),
            _ => None,
        }
    }

    fn array_element_type_accepts(&self, value_ty: &Type, element_ty: &Type) -> bool {
        if value_ty == &Type::Unknown || element_ty == &Type::Unknown {
            return true;
        }

        let value_param = self.generic_parameter_name(value_ty);
        let element_param = self.generic_parameter_name(element_ty);
        if value_param.is_some() || element_param.is_some() {
            return value_param == element_param;
        }

        match (value_ty, element_ty) {
            (Type::Array(value), Type::Array(element)) => {
                self.array_element_type_accepts(value, element)
            }
            (
                Type::GenericInstance(value_name, value_args),
                Type::GenericInstance(element_name, element_args),
            ) if value_name == element_name && value_args.len() == element_args.len() => value_args
                .iter()
                .zip(element_args)
                .all(|(value_arg, element_arg)| {
                    self.array_element_type_accepts(value_arg, element_arg)
                }),
            _ => value_ty.is_assignable_to(element_ty),
        }
    }

    // --- Pass 1: Registration ---
    fn register_interface(&mut self, iface: &InterfaceDecl) {
        let mut methods = HashMap::new();
        for sig in &iface.methods {
            let params = sig
                .params
                .iter()
                .map(|p| {
                    (
                        p.name.clone(),
                        bind_generic_params(&Type::from_ast(&p.ty), &sig.generic_params),
                    )
                })
                .collect();
            let raw_return_type = if sig.is_async {
                let inner = sig
                    .return_type
                    .as_ref()
                    .map(Type::from_ast)
                    .unwrap_or(Type::Void);
                Type::GenericInstance("Task".to_string(), vec![inner])
            } else {
                sig.return_type
                    .as_ref()
                    .map(Type::from_ast)
                    .unwrap_or(Type::Void)
            };
            let return_type = bind_generic_params(&raw_return_type, &sig.generic_params);

            methods.insert(
                sig.name.clone(),
                MethodSymbol {
                    name: sig.name.clone(),
                    generic_params: sig.generic_params.clone(),
                    params,
                    return_type,
                    is_public: true,
                    is_static: false,
                    is_override: false,
                    is_async: sig.is_async,
                    span: sig.span,
                },
            );
        }

        if self.symbols.interfaces.contains_key(&iface.name) {
            self.error(format!("Duplicate interface '{}'", iface.name), iface.span);
        } else {
            self.symbols.interfaces.insert(
                iface.name.clone(),
                InterfaceSymbol {
                    name: iface.name.clone(),
                    methods,
                    span: iface.span,
                },
            );
        }
    }

    fn register_enum(&mut self, en: &EnumDecl) {
        let generic_params = en.generic_params.clone();
        let mut variants = Vec::new();
        let mut seen_variants = HashSet::new();
        for (idx, v) in en.variants.iter().enumerate() {
            if !seen_variants.insert(v.name.clone()) {
                self.error(
                    format!("Duplicate variant '{}' in enum '{}'", v.name, en.name),
                    v.span,
                );
                continue;
            }
            let fields = v
                .fields
                .iter()
                .map(|f| {
                    let ty = bind_generic_params(&Type::from_ast(&f.ty), &generic_params);
                    (f.name.clone(), ty)
                })
                .collect();
            variants.push(EnumVariantSymbol {
                name: v.name.clone(),
                tag: idx,
                fields,
                span: v.span,
            });
        }

        let mut methods = HashMap::new();
        for m in &en.methods {
            let mut combined_generics = generic_params.clone();
            for gp in &m.func.generic_params {
                if !combined_generics.contains(gp) {
                    combined_generics.push(gp.clone());
                }
            }
            let params = m
                .func
                .params
                .iter()
                .map(|p| {
                    let ty = bind_generic_params(&Type::from_ast(&p.ty), &combined_generics);
                    (p.name.clone(), ty)
                })
                .collect();
            let raw_return_type = if m.func.is_async {
                let inner = m
                    .func
                    .return_type
                    .as_ref()
                    .map(Type::from_ast)
                    .unwrap_or(Type::Void);
                Type::GenericInstance("Task".to_string(), vec![inner])
            } else {
                m.func
                    .return_type
                    .as_ref()
                    .map(Type::from_ast)
                    .unwrap_or(Type::Void)
            };
            let return_type = bind_generic_params(&raw_return_type, &combined_generics);
            if methods.contains_key(&m.func.name) {
                self.error(
                    format!("Duplicate method '{}' in enum '{}'", m.func.name, en.name),
                    m.span,
                );
            } else {
                methods.insert(
                    m.func.name.clone(),
                    MethodSymbol {
                        name: m.func.name.clone(),
                        generic_params: m.func.generic_params.clone(),
                        params,
                        return_type,
                        is_public: m.is_public,
                        is_static: m.is_static,
                        is_override: m.is_override,
                        is_async: m.func.is_async,
                        span: m.span,
                    },
                );
            }
        }

        if self.symbols.enums.contains_key(&en.name)
            || self.symbols.classes.contains_key(&en.name)
            || self.symbols.interfaces.contains_key(&en.name)
        {
            self.diagnostics.push(Diagnostic::error(
                "LANG-023",
                format!("Duplicate or reserved type name '{}'", en.name),
                en.span,
            ));
        } else {
            self.symbols.enums.insert(
                en.name.clone(),
                EnumSymbol {
                    name: en.name.clone(),
                    generic_params,
                    variants,
                    methods,
                    span: en.span,
                },
            );
        }
    }

    fn register_class(&mut self, cls: &ClassDecl) {
        let mut fields = HashMap::new();
        let mut methods = HashMap::new();
        let mut constructor = None;
        let generic_params = cls.generic_params.clone();

        for member in &cls.members {
            match member {
                ClassMember::Field(f) => {
                    let ty = bind_generic_params(&Type::from_ast(&f.ty), &generic_params);
                    let field = FieldSymbol {
                        name: f.name.clone(),
                        ty,
                        is_public: f.is_public,
                        is_static: f.is_static,
                        span: f.span,
                    };
                    if fields.contains_key(&f.name) {
                        self.error(
                            format!("Duplicate field '{}' in class '{}'", f.name, cls.name),
                            f.span,
                        );
                    } else {
                        fields.insert(f.name.clone(), field);
                    }
                }
                ClassMember::Constructor(c) => {
                    let params = c
                        .params
                        .iter()
                        .map(|p| {
                            let ty = bind_generic_params(&Type::from_ast(&p.ty), &generic_params);
                            (p.name.clone(), ty)
                        })
                        .collect();
                    constructor = Some(ConstructorSymbol {
                        params,
                        span: c.span,
                    });
                }
                ClassMember::Method(m) => {
                    let mut combined_generics = generic_params.clone();
                    for gp in &m.func.generic_params {
                        if !combined_generics.contains(gp) {
                            combined_generics.push(gp.clone());
                        }
                    }
                    let params = m
                        .func
                        .params
                        .iter()
                        .map(|p| {
                            let ty =
                                bind_generic_params(&Type::from_ast(&p.ty), &combined_generics);
                            (p.name.clone(), ty)
                        })
                        .collect();
                    let raw_return_type = if m.func.is_async {
                        let inner = m
                            .func
                            .return_type
                            .as_ref()
                            .map(Type::from_ast)
                            .unwrap_or(Type::Void);
                        Type::GenericInstance("Task".to_string(), vec![inner])
                    } else {
                        m.func
                            .return_type
                            .as_ref()
                            .map(Type::from_ast)
                            .unwrap_or(Type::Void)
                    };
                    let return_type = bind_generic_params(&raw_return_type, &combined_generics);

                    let method = MethodSymbol {
                        name: m.func.name.clone(),
                        generic_params: m.func.generic_params.clone(),
                        params,
                        return_type,
                        is_public: m.is_public,
                        is_static: m.is_static,
                        is_override: m.is_override,
                        is_async: m.func.is_async,
                        span: m.span,
                    };
                    if methods.contains_key(&m.func.name) {
                        self.error(
                            format!("Duplicate method '{}' in class '{}'", m.func.name, cls.name),
                            m.span,
                        );
                    } else {
                        methods.insert(m.func.name.clone(), method);
                    }
                }
            }
        }

        if self.symbols.classes.contains_key(&cls.name) {
            self.diagnostics.push(Diagnostic::error(
                "LANG-023",
                format!(
                    "Duplicate or reserved built-in class name '{}' (if imported from multiple packages, use `import \"<pkg>\" as <alias>;` or `import {{ {} as LocalName }} from \"<pkg>\";`)",
                    cls.name, cls.name
                ),
                cls.span,
            ));
        } else {
            self.symbols.classes.insert(
                cls.name.clone(),
                ClassSymbol {
                    name: cls.name.clone(),
                    generic_params: cls.generic_params.clone(),
                    extends: cls.extends.clone(),
                    implements: cls.implements.clone(),
                    fields,
                    methods,
                    constructor,
                    span: cls.span,
                },
            );
        }
    }

    fn register_function(&mut self, func: &FunctionDecl) {
        let params = func
            .params
            .iter()
            .map(|p| {
                (
                    p.name.clone(),
                    bind_generic_params(&Type::from_ast(&p.ty), &func.generic_params),
                )
            })
            .collect();
        let raw_return_type = if func.is_async {
            let inner = func
                .return_type
                .as_ref()
                .map(Type::from_ast)
                .unwrap_or(Type::Void);
            Type::GenericInstance("Task".to_string(), vec![inner])
        } else {
            func.return_type
                .as_ref()
                .map(Type::from_ast)
                .unwrap_or(Type::Void)
        };
        let return_type = bind_generic_params(&raw_return_type, &func.generic_params);

        if self.symbols.functions.contains_key(&func.name) {
            self.error(format!("Duplicate function '{}'", func.name), func.span);
        } else {
            self.symbols.functions.insert(
                func.name.clone(),
                FunctionSymbol {
                    name: func.name.clone(),
                    generic_params: func.generic_params.clone(),
                    params,
                    return_type,
                    span: func.span,
                },
            );
        }
    }

    fn is_ffi_safe_param_type(ty: &Type) -> bool {
        matches!(ty, Type::Int | Type::Float | Type::Bool | Type::String)
    }

    fn is_ffi_safe_return_type(ty: &Type) -> bool {
        matches!(
            ty,
            Type::Int | Type::Float | Type::Bool | Type::String | Type::Void
        )
    }

    fn is_safe_ffi_ident(s: &str) -> bool {
        !s.is_empty()
            && s.len() <= 256
            && !s.contains("..")
            && !s.contains('\0')
            && s.bytes().all(|b| (0x20..=0x7E).contains(&b))
    }

    fn register_extern_func(&mut self, ext: &ExternFuncDecl) {
        if ext.abi != "C" {
            self.diagnostics.push(Diagnostic::error(
                "FFI-001",
                format!(
                    "Unsupported extern ABI '{}' on '{}'; only \"C\" ABI is permitted",
                    ext.abi, ext.name
                ),
                ext.span,
            ));
        }
        if let Some(lib) = &ext.library {
            if !Self::is_safe_ffi_ident(lib) || lib.contains('/') || lib.contains('\\') {
                self.diagnostics.push(Diagnostic::error(
                    "FFI-001",
                    format!(
                        "Invalid extern library name '{}' on '{}': must be a plain library name without path separators or control characters",
                        lib, ext.name
                    ),
                    ext.span,
                ));
            }
        }
        if !Self::is_safe_ffi_ident(&ext.symbol)
            || !ext
                .symbol
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            self.diagnostics.push(Diagnostic::error(
                "FFI-001",
                format!(
                    "Invalid C symbol name '{}' on extern function '{}'",
                    ext.symbol, ext.name
                ),
                ext.span,
            ));
        }
        if ext.params.len() > 8 {
            self.diagnostics.push(Diagnostic::error(
                "FFI-002",
                format!(
                    "Extern C function '{}' declares {} parameters; maximum supported FFI arity is 8",
                    ext.name,
                    ext.params.len()
                ),
                ext.span,
            ));
        }

        let mut params = Vec::with_capacity(ext.params.len());
        for p in &ext.params {
            let pty = Type::from_ast(&p.ty);
            if !Self::is_ffi_safe_param_type(&pty) {
                self.diagnostics.push(Diagnostic::error(
                    "FFI-001",
                    format!(
                        "Extern C parameter '{}' of '{}' has non-FFI-safe type '{}'; only int, float, bool, and string are permitted across C FFI boundaries",
                        p.name, ext.name, pty
                    ),
                    p.span,
                ));
            }
            params.push((p.name.clone(), pty));
        }

        let return_type = ext
            .return_type
            .as_ref()
            .map(Type::from_ast)
            .unwrap_or(Type::Void);
        if !Self::is_ffi_safe_return_type(&return_type) {
            self.diagnostics.push(Diagnostic::error(
                "FFI-001",
                format!(
                    "Extern C function '{}' has non-FFI-safe return type '{}'; only int, float, bool, string, and void are permitted across C FFI boundaries",
                    ext.name, return_type
                ),
                ext.span,
            ));
        }

        if self.symbols.functions.contains_key(&ext.name) {
            self.error(format!("Duplicate function '{}'", ext.name), ext.span);
        } else {
            self.symbols.functions.insert(
                ext.name.clone(),
                FunctionSymbol {
                    name: ext.name.clone(),
                    generic_params: Vec::new(),
                    params,
                    return_type,
                    span: ext.span,
                },
            );
        }
    }

    // --- Pass 2: Interface Conformance ---
    fn check_interface_conformance(&mut self, cls: &ClassDecl) {
        let class_sym = match self.symbols.classes.get(&cls.name).cloned() {
            Some(c) => c,
            None => return,
        };

        for iface_name in &class_sym.implements {
            let iface_sym = match self.symbols.interfaces.get(iface_name).cloned() {
                Some(i) => i,
                None => {
                    self.error(
                        format!(
                            "Class '{}' implements undefined interface '{}'",
                            cls.name, iface_name
                        ),
                        cls.span,
                    );
                    continue;
                }
            };

            for (m_name, req_m) in &iface_sym.methods {
                match class_sym.methods.get(m_name) {
                    Some(cls_m) => {
                        if !cls_m.is_public {
                            self.error(
                                format!(
                                    "Class '{}' implements interface '{}' but method '{}' must be public",
                                    cls.name, iface_name, m_name
                                ),
                                cls_m.span,
                            );
                        }
                        if cls_m.is_static {
                            self.error(
                                format!(
                                    "Class '{}' implements interface '{}' but method '{}' cannot be static",
                                    cls.name, iface_name, m_name
                                ),
                                cls_m.span,
                            );
                        }
                        if cls_m.is_async != req_m.is_async {
                            self.error(
                                format!(
                                    "Class '{}' implements interface '{}' but method '{}' async modifier does not match interface contract",
                                    cls.name, iface_name, m_name
                                ),
                                cls_m.span,
                            );
                        }
                        if cls_m.generic_params.len() != req_m.generic_params.len() {
                            self.error(
                                format!(
                                    "Class '{}' implements interface '{}' but method '{}' generic parameter count ({}) does not match expected ({})",
                                    cls.name, iface_name, m_name, cls_m.generic_params.len(), req_m.generic_params.len()
                                ),
                                cls_m.span,
                            );
                        }
                        if cls_m.return_type != req_m.return_type {
                            self.error(
                                format!(
                                    "Class '{}' implements interface '{}' but method '{}' return type '{}' does not match expected '{}'",
                                    cls.name, iface_name, m_name, cls_m.return_type, req_m.return_type
                                ),
                                cls_m.span,
                            );
                        }
                        if cls_m.params.len() != req_m.params.len() {
                            self.error(
                                format!(
                                    "Class '{}' implements interface '{}' but method '{}' has {} parameters (expected {})",
                                    cls.name, iface_name, m_name, cls_m.params.len(), req_m.params.len()
                                ),
                                cls_m.span,
                            );
                        } else {
                            for ((_, p_cls), (_, p_req)) in cls_m.params.iter().zip(&req_m.params) {
                                if p_cls != p_req {
                                    self.error(
                                        format!(
                                            "Class '{}' method '{}' parameter type '{}' does not match interface contract '{}'",
                                            cls.name, m_name, p_cls, p_req
                                        ),
                                        cls_m.span,
                                    );
                                }
                            }
                        }
                    }
                    None => {
                        self.error(
                            format!(
                                "Class '{}' promises to implement interface '{}' but is missing required method '{}'",
                                cls.name, iface_name, m_name
                            ),
                            cls.span,
                        );
                    }
                }
            }
        }
    }

    fn check_enum_body(&mut self, en: &EnumDecl) {
        self.current_enum = Some(en.name.clone());
        let prev_generics = self.current_generic_params.clone();
        self.current_generic_params = en.generic_params.clone();

        for v in &en.variants {
            for f in &v.fields {
                let ty = self.resolve_type(&f.ty);
                self.validate_type(&ty, f.ty.span);
            }
        }
        for m in &en.methods {
            let prev_static = self.current_method_is_static;
            self.current_method_is_static = m.is_static;
            self.check_function(&m.func);
            self.current_method_is_static = prev_static;
        }

        self.current_generic_params = prev_generics;
        self.current_enum = None;
    }

    // --- Pass 3: Body & Expression Checking ---
    fn check_class_body(&mut self, cls: &ClassDecl) {
        self.current_class = Some(cls.name.clone());
        let prev_generics = self.current_generic_params.clone();
        self.current_generic_params = cls.generic_params.clone();

        let mut required_fields: Vec<(String, Type, Span)> = Vec::new();
        let mut constructor_body: Option<&Block> = None;

        for member in &cls.members {
            match member {
                ClassMember::Constructor(c) => {
                    constructor_body = Some(&c.body);
                    let prev_static = self.current_method_is_static;
                    let prev_narrowed = std::mem::take(&mut self.narrowed_vars);
                    self.current_method_is_static = false;
                    self.symbols.enter_scope();
                    // Inject parameters into scope
                    for p in &c.params {
                        let ty = self.resolve_type(&p.ty);
                        self.validate_type(&ty, p.ty.span);
                        let _ = self.symbols.define_var(VariableSymbol {
                            name: p.name.clone(),
                            ty,
                            is_const: false,
                            span: p.span,
                        });
                    }
                    self.current_return_type = Some(Type::Void);
                    self.check_block(&c.body);
                    self.symbols.exit_scope();
                    self.narrowed_vars = prev_narrowed;
                    self.current_method_is_static = prev_static;
                }
                ClassMember::Method(m) => {
                    let prev_static = self.current_method_is_static;
                    self.current_method_is_static = m.is_static;
                    self.check_function(&m.func);
                    self.current_method_is_static = prev_static;
                }
                ClassMember::Field(f) => {
                    let field_ty = self.resolve_type(&f.ty);
                    self.validate_type(&field_ty, f.ty.span);
                    if let Some(init) = &f.init {
                        let prev_static = self.current_method_is_static;
                        self.current_method_is_static = f.is_static;
                        let init_ty =
                            self.check_expression_with_expected(init, Some(field_ty.clone()));
                        self.current_method_is_static = prev_static;
                        if !self.is_assignable(&init_ty, &field_ty) {
                            self.emit_assign_error(
                                &init_ty,
                                &field_ty,
                                &format!("Cannot initialize field '{}'", f.name),
                                f.span,
                            );
                        }
                    } else if !f.is_static && field_ty.requires_definite_field_init() {
                        required_fields.push((f.name.clone(), field_ty, f.span));
                    }
                }
            }
        }

        // [NULL-005]: Non-nullable reference fields must be definitely initialized either inline
        // or along every non-exiting path through the constructor.
        if !required_fields.is_empty() {
            match constructor_body {
                None => {
                    for (fname, fty, fspan) in required_fields {
                        self.error_coded(
                            "NULL-005",
                            format!(
                                "Non-nullable field '{fname}' of type '{fty}' in class '{}' has no initializer and no constructor to initialize it (add an initializer, initialize in 'new()', or declare as '{fty}?')",
                                cls.name
                            ),
                            fspan,
                        );
                    }
                }
                Some(body) => {
                    if !block_cannot_fall_through(body) {
                        let assigned = definitely_assigned_this_fields(body);
                        for (fname, fty, fspan) in required_fields {
                            if !assigned.contains(&fname) {
                                self.error_coded(
                                    "NULL-005",
                                    format!(
                                        "Non-nullable field '{fname}' of type '{fty}' in class '{}' is not definitely initialized in constructor (initialize 'this.{fname}' or declare as '{fty}?')",
                                        cls.name
                                    ),
                                    fspan,
                                );
                            }
                        }
                    }
                }
            }
        }

        self.current_generic_params = prev_generics;
        self.current_class = None;
    }

    fn check_function(&mut self, func: &FunctionDecl) {
        let prev_generics = self.current_generic_params.clone();
        for gp in &func.generic_params {
            if !self.current_generic_params.contains(gp) {
                self.current_generic_params.push(gp.clone());
            }
        }

        let return_type = func
            .return_type
            .as_ref()
            .map(|t| {
                let resolved = self.resolve_type(t);
                self.validate_type(&resolved, t.span);
                resolved
            })
            .unwrap_or(Type::Void);

        self.current_return_type = Some(return_type.clone());
        let prev_narrowed = std::mem::take(&mut self.narrowed_vars);
        self.symbols.enter_scope();

        // Inject parameters into scope
        for p in &func.params {
            let ty = self.resolve_type(&p.ty);
            self.validate_type(&ty, p.ty.span);
            if let Err(_existing) = self.symbols.define_var(VariableSymbol {
                name: p.name.clone(),
                ty,
                is_const: false,
                span: p.span,
            }) {
                self.error(
                    format!(
                        "Duplicate parameter name '{}' in function '{}'",
                        p.name, func.name
                    ),
                    p.span,
                );
            }
        }

        self.check_block(&func.body);
        if return_type != Type::Void && !block_cannot_fall_through(&func.body) {
            self.error(
                format!(
                    "Non-void function '{}' can reach the end without returning a value",
                    func.name
                ),
                func.span,
            );
        }
        self.symbols.exit_scope();
        self.narrowed_vars = prev_narrowed;
        self.current_return_type = None;
        self.current_generic_params = prev_generics;
    }

    fn check_block(&mut self, block: &Block) {
        for stmt in &block.statements {
            self.check_statement(stmt);
        }
    }

    fn check_statement(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::VarDecl {
                is_const,
                ty,
                name,
                init,
                span,
            } => {
                let is_inferred_func = ty.name == "func"
                    && ty.fn_params.is_none()
                    && ty.generic_args.is_empty()
                    && !ty.is_array
                    && !ty.is_nullable
                    && ty.postfix_mods.is_empty();
                let var_ty = if is_inferred_func {
                    let init_ty = self.check_expression(init);
                    match &init_ty {
                        Type::Function { .. } | Type::Unknown => init_ty,
                        other => {
                            self.error(
                                format!(
                                    "'func' variable '{name}' must be initialized with a function or lambda, found '{other}'"
                                ),
                                *span,
                            );
                            Type::Unknown
                        }
                    }
                } else {
                    let declared_ty = self.resolve_type(ty);
                    self.validate_type(&declared_ty, ty.span);
                    let init_ty =
                        self.check_expression_with_expected(init, Some(declared_ty.clone()));

                    if !self.is_assignable(&init_ty, &declared_ty) {
                        self.emit_assign_error(
                            &init_ty,
                            &declared_ty,
                            &format!("Cannot initialize variable '{name}'"),
                            *span,
                        );
                    }
                    declared_ty
                };

                // Clear any outer smart narrowing for a newly declared/shadowed local name.
                self.narrowed_vars.remove(name);
                if let Err(_existing) = self.symbols.define_var(VariableSymbol {
                    name: name.clone(),
                    ty: var_ty,
                    is_const: *is_const,
                    span: *span,
                }) {
                    self.error(
                        format!("Variable '{name}' is already defined in this scope"),
                        *span,
                    );
                }
            }
            Stmt::Assignment {
                target,
                value,
                span,
            } => {
                if !matches!(
                    target,
                    Expr::Variable(_, _) | Expr::MemberAccess { .. } | Expr::Index { .. }
                ) {
                    self.error(
                        "Invalid assignment target: expected variable, field, or index expression",
                        target.span(),
                    );
                }
                // For variable reassignment, check against the variable's DECLARED type (not any
                // active smart narrowing) so `User? u = ...; if (u != null) { u = null; }` is valid.
                let target_ty = if let Expr::Variable(name, v_span) = target {
                    if let Some(var) = self.symbols.lookup_var(name) {
                        var.ty.clone()
                    } else {
                        self.check_expression(&Expr::Variable(name.clone(), *v_span))
                    }
                } else {
                    self.check_expression(target)
                };
                let value_ty = self.check_expression_with_expected(value, Some(target_ty.clone()));

                if let Expr::Index { array, .. } = target {
                    if self.check_expression(array) == Type::String {
                        self.error(
                            "String values do not support indexed assignment",
                            target.span(),
                        );
                    }
                }

                if !self.is_assignable(&value_ty, &target_ty) {
                    self.emit_assign_error(
                        &value_ty,
                        &target_ty,
                        "Cannot assign value to target",
                        *span,
                    );
                }

                // Check const re-assignment and invalidate smart narrowing on mutation.
                if let Expr::Variable(name, _) = target {
                    self.narrowed_vars.remove(name);
                    if let Some(var) = self.symbols.lookup_var(name) {
                        if var.is_const {
                            self.error(
                                format!("Cannot reassign to constant variable '{name}'"),
                                *span,
                            );
                        }
                    }
                }
            }
            Stmt::If {
                condition,
                then_branch,
                else_branch,
                span,
            } => {
                let cond_ty = self.check_expression(condition);
                if matches!(cond_ty, Type::Nullable(_)) {
                    self.error_coded(
                        "NULL-003",
                        format!("'if' condition cannot be nullable '{cond_ty}'; narrow or coalesce with '??'"),
                        *span,
                    );
                } else if cond_ty != Type::Bool && cond_ty != Type::Unknown {
                    self.error(
                        format!("'if' condition must evaluate to 'bool', found '{cond_ty}'"),
                        *span,
                    );
                }
                let (then_narrow, else_narrow) = self.extract_null_narrowings(condition);
                let saved_narrowed = self.narrowed_vars.clone();

                let mut then_assigned = HashSet::new();
                collect_assigned_vars_in_block(then_branch, &mut then_assigned);
                for (k, v) in &then_narrow {
                    self.narrowed_vars.insert(k.clone(), v.clone());
                }
                self.symbols.enter_scope();
                self.check_block(then_branch);
                self.symbols.exit_scope();
                let then_exits = block_cannot_fall_through_or_jump(then_branch);

                let mut else_assigned = HashSet::new();
                let else_exits = if let Some(else_b) = else_branch {
                    collect_assigned_vars_in_block(else_b, &mut else_assigned);
                    self.narrowed_vars = saved_narrowed.clone();
                    for (k, v) in &else_narrow {
                        self.narrowed_vars.insert(k.clone(), v.clone());
                    }
                    self.symbols.enter_scope();
                    self.check_block(else_b);
                    self.symbols.exit_scope();
                    block_cannot_fall_through_or_jump(else_b)
                } else {
                    false
                };

                // Merge post-branch narrowing soundly:
                // 1. Restore pre-branch narrowing minus any variable mutated in either branch.
                // 2. Apply early-exit narrowing when one branch unconditionally exits.
                self.narrowed_vars = saved_narrowed;
                for mutated in then_assigned.union(&else_assigned) {
                    self.narrowed_vars.remove(mutated);
                }
                if then_exits && !else_exits {
                    for (k, v) in else_narrow {
                        if !else_assigned.contains(&k) {
                            self.narrowed_vars.insert(k, v);
                        }
                    }
                } else if else_exits && !then_exits {
                    for (k, v) in then_narrow {
                        if !then_assigned.contains(&k) {
                            self.narrowed_vars.insert(k, v);
                        }
                    }
                }
            }
            Stmt::While {
                condition,
                body,
                span,
            } => {
                let mut mutated = HashSet::new();
                collect_assigned_vars_in_block(body, &mut mutated);
                // Variables mutated in the loop body cannot rely on pre-loop narrowing across iterations.
                for m in &mutated {
                    self.narrowed_vars.remove(m);
                }
                let cond_ty = self.check_expression(condition);
                if matches!(cond_ty, Type::Nullable(_)) {
                    self.error_coded(
                        "NULL-003",
                        format!("'while' condition cannot be nullable '{cond_ty}'; narrow or coalesce with '??'"),
                        *span,
                    );
                } else if cond_ty != Type::Bool && cond_ty != Type::Unknown {
                    self.error(
                        format!("'while' condition must evaluate to 'bool', found '{cond_ty}'"),
                        *span,
                    );
                }
                let (then_narrow, _else_narrow) = self.extract_null_narrowings(condition);
                let saved_narrowed = self.narrowed_vars.clone();
                for (k, v) in then_narrow {
                    self.narrowed_vars.insert(k, v);
                }
                self.symbols.enter_scope();
                self.loop_depth += 1;
                self.check_block(body);
                self.loop_depth -= 1;
                self.symbols.exit_scope();
                self.narrowed_vars = saved_narrowed;
                for m in &mutated {
                    self.narrowed_vars.remove(m);
                }
            }
            Stmt::For {
                init,
                condition,
                update,
                body,
                span,
            } => {
                let saved_narrowed = self.narrowed_vars.clone();
                let mut mutated = HashSet::new();
                collect_assigned_vars_in_block(body, &mut mutated);
                if let Some(u) = update {
                    collect_assigned_vars_in_stmt(u, &mut mutated);
                }
                for m in &mutated {
                    self.narrowed_vars.remove(m);
                }
                self.symbols.enter_scope();
                if let Some(i) = init {
                    self.check_statement(i);
                }
                if let Some(c) = condition {
                    let cond_ty = self.check_expression(c);
                    if matches!(cond_ty, Type::Nullable(_)) {
                        self.error_coded(
                            "NULL-003",
                            format!("'for' condition cannot be nullable '{cond_ty}'; narrow or coalesce with '??'"),
                            *span,
                        );
                    } else if cond_ty != Type::Bool && cond_ty != Type::Unknown {
                        self.error(
                            format!("'for' condition must evaluate to 'bool', found '{cond_ty}'"),
                            *span,
                        );
                    }
                    let (then_narrow, _) = self.extract_null_narrowings(c);
                    for (k, v) in then_narrow {
                        self.narrowed_vars.insert(k, v);
                    }
                }
                if let Some(u) = update {
                    self.check_statement(u);
                }
                self.loop_depth += 1;
                self.check_block(body);
                self.loop_depth -= 1;
                self.symbols.exit_scope();
                self.narrowed_vars = saved_narrowed;
                for m in &mutated {
                    self.narrowed_vars.remove(m);
                }
            }
            Stmt::ForIn {
                item_name,
                iterable,
                body,
                span,
            } => {
                let iter_ty = self.check_expression(iterable);
                let elem_ty = match iter_ty {
                    Type::Array(inner) => *inner,
                    Type::String => Type::String,
                    Type::Nullable(_) => {
                        self.error_coded(
                            "NULL-003",
                            format!("Cannot iterate directly over nullable '{iter_ty}'; narrow with '!= null' or provide a fallback with '??'"),
                            *span,
                        );
                        Type::Unknown
                    }
                    _ => {
                        self.error(
                            format!("'for..in' loop requires array or iterable, found '{iter_ty}'"),
                            *span,
                        );
                        Type::Unknown
                    }
                };

                let saved_narrowed = self.narrowed_vars.clone();
                let mut mutated = HashSet::new();
                collect_assigned_vars_in_block(body, &mut mutated);
                self.narrowed_vars.remove(item_name);
                for m in &mutated {
                    self.narrowed_vars.remove(m);
                }
                self.symbols.enter_scope();
                if let Err(_existing) = self.symbols.define_var(VariableSymbol {
                    name: item_name.clone(),
                    ty: elem_ty,
                    is_const: false,
                    span: *span,
                }) {
                    self.error(
                        format!("Variable '{item_name}' is already defined in scope"),
                        *span,
                    );
                }
                self.loop_depth += 1;
                self.check_block(body);
                self.loop_depth -= 1;
                self.symbols.exit_scope();
                self.narrowed_vars = saved_narrowed;
                for m in &mutated {
                    self.narrowed_vars.remove(m);
                }
            }
            Stmt::Return { value, span } => {
                let expected_opt = self.current_return_type.clone();
                let val_ty = value
                    .as_ref()
                    .map(|e| self.check_expression_with_expected(e, expected_opt.clone()))
                    .unwrap_or(Type::Void);

                if let Some(active_lambda_returns) = self.lambda_returns.last_mut() {
                    active_lambda_returns.push((val_ty.clone(), *span));
                }

                if let Some(expected) = &expected_opt {
                    if !self.is_assignable(&val_ty, expected) {
                        self.emit_assign_error(&val_ty, expected, "Return type mismatch", *span);
                    }
                }
            }
            Stmt::Match {
                scrutinee,
                arms,
                span,
            } => {
                let _ = self.check_match(scrutinee, arms, *span, false);
            }
            Stmt::Expr { expr, .. } => {
                self.check_expression(expr);
            }
            Stmt::Throw { expr, span } => match expr {
                None => {
                    if self.catch_depth == 0 {
                        self.error_coded(
                            "ERR-002",
                            "Bare 'throw;' re-throw is only valid inside a 'catch' block",
                            *span,
                        );
                    }
                }
                Some(e) => {
                    let thrown_ty = self.check_expression(e);
                    let err_ty = Type::Class("Error".to_string());
                    if thrown_ty != Type::Unknown && !self.is_assignable(&thrown_ty, &err_ty) {
                        self.error_coded(
                            "ERR-001",
                            format!(
                                "Cannot throw value of type '{thrown_ty}'; expected 'Error' or a subclass of 'Error' (use 'throw new Error(...)')"
                            ),
                            *span,
                        );
                    }
                }
            },
            Stmt::TryCatch {
                try_block,
                catches,
                finally_block,
                span: _,
            } => {
                self.symbols.enter_scope();
                self.check_block(try_block);
                self.symbols.exit_scope();

                let mut seen_catch_classes: Vec<String> = Vec::new();
                for clause in catches {
                    self.symbols.enter_scope();
                    let catch_class_name = if let Some(ct) = &clause.param_type {
                        let resolved = self.resolve_type(ct);
                        self.validate_type(&resolved, ct.span);
                        match &resolved {
                            Type::Class(cls_name)
                                if self.class_inherits_from(cls_name, "Error") =>
                            {
                                cls_name.clone()
                            }
                            Type::Unknown => "Error".to_string(),
                            _ => {
                                self.error_coded(
                                    "ERR-003",
                                    format!(
                                        "Catch parameter type must be 'Error' or a subclass of 'Error', found '{resolved}'"
                                    ),
                                    ct.span,
                                );
                                "Error".to_string()
                            }
                        }
                    } else {
                        "Error".to_string()
                    };

                    if let Some(prev) = seen_catch_classes
                        .iter()
                        .find(|prev| self.class_inherits_from(&catch_class_name, prev))
                    {
                        self.error_coded(
                            "ERR-004",
                            format!(
                                "Unreachable catch clause for '{catch_class_name}': already handled by earlier 'catch ({prev})'"
                            ),
                            clause.span,
                        );
                    } else {
                        seen_catch_classes.push(catch_class_name.clone());
                    }

                    if let Some(cp) = &clause.param {
                        if let Err(_existing) = self.symbols.define_var(VariableSymbol {
                            name: cp.clone(),
                            ty: Type::Class(catch_class_name),
                            is_const: false,
                            span: clause.span,
                        }) {
                            self.error(
                                format!("Variable '{cp}' is already defined in catch scope"),
                                clause.span,
                            );
                        }
                    }

                    self.catch_depth += 1;
                    self.check_block(&clause.body);
                    self.catch_depth = self.catch_depth.saturating_sub(1);
                    self.symbols.exit_scope();
                }

                if let Some(fb) = finally_block {
                    self.symbols.enter_scope();
                    self.check_block(fb);
                    self.symbols.exit_scope();
                }
            }
            Stmt::CompoundAssign {
                op,
                target,
                value,
                span,
            } => {
                if !matches!(
                    target,
                    Expr::Variable(_, _) | Expr::MemberAccess { .. } | Expr::Index { .. }
                ) {
                    self.error("Invalid compound assignment target", target.span());
                }
                if let Expr::Variable(name, v_span) = target {
                    if let Some(var) = self.symbols.lookup_var(name) {
                        if var.is_const {
                            self.error(
                                format!("Cannot reassign constant variable '{name}'"),
                                *v_span,
                            );
                        }
                    }
                }
                let lhs_ty = self.check_expression(target);
                let rhs_ty = self.check_expression(value);
                if matches!(lhs_ty, Type::Nullable(_)) || matches!(rhs_ty, Type::Nullable(_)) {
                    self.error_coded(
                        "NULL-003",
                        format!(
                            "Cannot apply compound assignment '{op:?}' on nullable operand(s) ('{lhs_ty}' and '{rhs_ty}')"
                        ),
                        *span,
                    );
                } else if lhs_ty == Type::String && *op == BinaryOp::Add {
                    // String += any displayable value
                } else if (lhs_ty.is_numeric() || lhs_ty == Type::Unknown)
                    && (rhs_ty.is_numeric() || rhs_ty == Type::Unknown)
                {
                    if lhs_ty == Type::Int && rhs_ty == Type::Float {
                        self.error("Cannot compound-assign 'float' into 'int' target", *span);
                    }
                } else {
                    self.error(
                        format!(
                            "Invalid compound assignment '{op:?}' between '{lhs_ty}' and '{rhs_ty}'"
                        ),
                        *span,
                    );
                }
                if let Expr::Variable(name, _) = target {
                    self.narrowed_vars.remove(name);
                }
            }
            Stmt::Break { span } => {
                if self.loop_depth == 0 {
                    self.error("'break' can only be used inside a loop", *span);
                }
            }
            Stmt::Continue { span } => {
                if self.loop_depth == 0 {
                    self.error("'continue' can only be used inside a loop", *span);
                }
            }
        }
    }

    fn check_expression_inner(&mut self, expr: &Expr) -> Type {
        match expr {
            Expr::Integer(_, _) => Type::Int,
            Expr::Float(_, _) => Type::Float,
            Expr::StringLit(_, _) => Type::String,
            Expr::BoolLit(_, _) => Type::Bool,
            Expr::Null(_) => Type::Null,
            Expr::Variable(name, span) => {
                if let Some(ty) = self.lookup_var_type(name) {
                    ty
                } else if self.symbols.classes.contains_key(name) {
                    Type::Class(name.clone())
                } else if self.symbols.enums.contains_key(name) {
                    Type::Enum(name.clone())
                } else if let Some(func) = self.symbols.functions.get(name) {
                    Type::Function {
                        params: func.params.iter().map(|(_, ty)| ty.clone()).collect(),
                        return_type: Box::new(func.return_type.clone()),
                    }
                } else if self.current_class.is_some() {
                    // Check if it's a field on this
                    let cls_name = self.current_class.as_ref().unwrap().clone();
                    if let Some(cls) = self.symbols.classes.get(&cls_name).cloned() {
                        if let Some(field) = cls.fields.get(name) {
                            if self.current_method_is_static && !field.is_static {
                                self.error(
                                    format!(
                                        "Cannot access instance field '{name}' from static method of class '{cls_name}'"
                                    ),
                                    *span,
                                );
                            }
                            return field.ty.clone();
                        }
                    }
                    self.error(format!("Undefined variable or field '{name}'"), *span);
                    Type::Unknown
                } else {
                    self.error(format!("Undefined variable '{name}'"), *span);
                    Type::Unknown
                }
            }
            Expr::This(span) => {
                if self.current_method_is_static {
                    self.error("'this' cannot be used inside a 'static' method or static field initializer", *span);
                    Type::Unknown
                } else if let Some(cls_name) = &self.current_class {
                    if let Some(cls) = self.symbols.classes.get(cls_name) {
                        if !cls.generic_params.is_empty() {
                            return Type::GenericInstance(
                                cls_name.clone(),
                                cls.generic_params
                                    .iter()
                                    .map(|gp| Type::GenericParam(gp.clone()))
                                    .collect(),
                            );
                        }
                    }
                    Type::Class(cls_name.clone())
                } else if let Some(en_name) = &self.current_enum {
                    if let Some(en) = self.symbols.enums.get(en_name) {
                        if !en.generic_params.is_empty() {
                            return Type::GenericInstance(
                                en_name.clone(),
                                en.generic_params
                                    .iter()
                                    .map(|gp| Type::GenericParam(gp.clone()))
                                    .collect(),
                            );
                        }
                    }
                    Type::Enum(en_name.clone())
                } else {
                    self.error(
                        "'this' can only be used inside a class/enum method or constructor",
                        *span,
                    );
                    Type::Unknown
                }
            }
            Expr::Super(span) => {
                if let Some(cls_name) = &self.current_class {
                    if let Some(parent) = self
                        .symbols
                        .classes
                        .get(cls_name)
                        .and_then(|c| c.extends.clone())
                    {
                        Type::Class(parent)
                    } else {
                        self.error(
                            format!(
                                "Class '{cls_name}' does not extend a parent class for 'super'"
                            ),
                            *span,
                        );
                        Type::Unknown
                    }
                } else {
                    self.error(
                        "'super' can only be used inside a subclass method or constructor",
                        *span,
                    );
                    Type::Unknown
                }
            }
            Expr::Unary { op, expr, span } => {
                let operand_ty = self.check_expression(expr);
                if matches!(operand_ty, Type::Nullable(_)) {
                    self.error_coded(
                        "NULL-003",
                        format!("Cannot apply unary operator '{op:?}' directly to nullable type '{operand_ty}'; narrow or coalesce with '??'"),
                        *span,
                    );
                    return match op {
                        UnaryOp::Not => Type::Bool,
                        _ => Type::Unknown,
                    };
                }
                match op {
                    UnaryOp::Neg => {
                        if operand_ty == Type::Int || operand_ty == Type::Float {
                            operand_ty
                        } else if operand_ty == Type::Unknown {
                            Type::Unknown
                        } else {
                            self.error(
                                format!(
                                    "Unary '-' requires numeric operand (int or float), found '{operand_ty}'"
                                ),
                                *span,
                            );
                            Type::Unknown
                        }
                    }
                    UnaryOp::BitNot => {
                        if operand_ty == Type::Int {
                            Type::Int
                        } else if operand_ty == Type::Unknown {
                            Type::Unknown
                        } else {
                            self.error(
                                format!("Bitwise '~' requires 'int' operand, found '{operand_ty}'"),
                                *span,
                            );
                            Type::Unknown
                        }
                    }
                    UnaryOp::Not => {
                        if operand_ty == Type::Bool || operand_ty == Type::Unknown {
                            Type::Bool
                        } else {
                            self.error(
                                format!(
                                    "Logical '!' requires 'bool' operand, found '{operand_ty}'"
                                ),
                                *span,
                            );
                            Type::Bool
                        }
                    }
                }
            }
            Expr::Binary { .. } => self.check_binary_expr(expr),
            Expr::Call { .. } => self.check_call_expr(expr),
            Expr::MemberAccess { .. }
            | Expr::GenericMember { .. }
            | Expr::SafeMemberAccess { .. }
            | Expr::SafeCall { .. }
            | Expr::SafeIndex { .. }
            | Expr::NullCoalesce { .. }
            | Expr::NonNullAssert { .. }
            | Expr::Match { .. }
            | Expr::New { .. }
            | Expr::ArrayLit { .. }
            | Expr::Index { .. }
            | Expr::Lambda { .. }
            | Expr::Await { .. } => self.check_expr_tail(expr),
        }
    }

    #[inline(never)]
    fn check_binary_expr(&mut self, expr: &Expr) -> Type {
        let Expr::Binary {
            op,
            left,
            right,
            span,
        } = expr
        else {
            unreachable!()
        };
        {
            let left_ty = self.check_expression(left);
            // Short-circuit smart narrowing for `x != null && x.foo()` and `x == null || x.foo()`
            let right_ty = if matches!(op, BinaryOp::And | BinaryOp::Or) {
                let (lhs_then, lhs_else) = self.extract_null_narrowings(left);
                let saved = self.narrowed_vars.clone();
                let extra = if *op == BinaryOp::And {
                    lhs_then
                } else {
                    lhs_else
                };
                for (k, v) in extra {
                    self.narrowed_vars.insert(k, v);
                }
                let rt = self.check_expression(right);
                self.narrowed_vars = saved;
                rt
            } else {
                self.check_expression(right)
            };

            match op {
                BinaryOp::Add => {
                    if left_ty == Type::Int && right_ty == Type::Int {
                        Type::Int
                    } else if left_ty == Type::Float && right_ty == Type::Float {
                        Type::Float
                    } else if left_ty == Type::String || right_ty == Type::String {
                        Type::String // String concatenation!
                    } else if matches!(left_ty, Type::Nullable(_))
                        || matches!(right_ty, Type::Nullable(_))
                    {
                        self.error_coded(
                                "NULL-003",
                                format!("Cannot apply '+' directly to nullable operand(s) '{left_ty}' and '{right_ty}'; narrow or coalesce with '??'"),
                                *span,
                            );
                        Type::Unknown
                    } else if left_ty == Type::Unknown || right_ty == Type::Unknown {
                        if left_ty == Type::String || right_ty == Type::String {
                            Type::String
                        } else if left_ty == Type::Float || right_ty == Type::Float {
                            Type::Float
                        } else {
                            Type::Int
                        }
                    } else {
                        self.error(
                            format!("Cannot add types '{left_ty}' and '{right_ty}'"),
                            *span,
                        );
                        Type::Unknown
                    }
                }
                BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div => {
                    if left_ty == Type::Int && right_ty == Type::Int {
                        Type::Int
                    } else if left_ty == Type::Float && right_ty == Type::Float {
                        Type::Float
                    } else if matches!(left_ty, Type::Nullable(_))
                        || matches!(right_ty, Type::Nullable(_))
                    {
                        self.error_coded(
                                "NULL-003",
                                format!("Cannot apply arithmetic operator directly to nullable operand(s) '{left_ty}' and '{right_ty}'; narrow or coalesce with '??'"),
                                *span,
                            );
                        Type::Unknown
                    } else if left_ty == Type::Unknown || right_ty == Type::Unknown {
                        if left_ty == Type::Int || right_ty == Type::Int {
                            Type::Int
                        } else if left_ty == Type::Float || right_ty == Type::Float {
                            Type::Float
                        } else {
                            Type::Unknown
                        }
                    } else {
                        self.error(format!("Arithmetic operation requires numeric types, found '{left_ty}' and '{right_ty}'"), *span);
                        Type::Unknown
                    }
                }
                BinaryOp::EqualEqual | BinaryOp::NotEqual => {
                    if self.is_assignable(&left_ty, &right_ty)
                        || self.is_assignable(&right_ty, &left_ty)
                    {
                        Type::Bool
                    } else {
                        self.error(
                                format!(
                                    "Cannot compare equality between unrelated types '{left_ty}' and '{right_ty}'"
                                ),
                                *span,
                            );
                        Type::Bool
                    }
                }
                BinaryOp::Less
                | BinaryOp::LessEqual
                | BinaryOp::Greater
                | BinaryOp::GreaterEqual => {
                    if matches!(left_ty, Type::Nullable(_)) || matches!(right_ty, Type::Nullable(_))
                    {
                        self.error_coded(
                                "NULL-003",
                                format!("Cannot compare nullable operand(s) '{left_ty}' and '{right_ty}' with ordering operator; narrow or coalesce with '??'"),
                                *span,
                            );
                        Type::Bool
                    } else if (left_ty.is_numeric() || left_ty == Type::Unknown)
                        && (right_ty.is_numeric() || right_ty == Type::Unknown)
                    {
                        Type::Bool
                    } else {
                        self.error(
                                format!(
                                    "Ordering comparison requires numbers, found '{left_ty}' and '{right_ty}'"
                                ),
                                *span,
                            );
                        Type::Bool
                    }
                }
                BinaryOp::And | BinaryOp::Or => {
                    if matches!(left_ty, Type::Nullable(_)) || matches!(right_ty, Type::Nullable(_))
                    {
                        self.error_coded(
                                "NULL-003",
                                format!("Logical operator cannot take nullable operand(s) '{left_ty}' and '{right_ty}'; narrow or coalesce with '??'"),
                                *span,
                            );
                        Type::Bool
                    } else if (left_ty == Type::Bool || left_ty == Type::Unknown)
                        && (right_ty == Type::Bool || right_ty == Type::Unknown)
                    {
                        Type::Bool
                    } else {
                        self.error(format!("Logical operator requires boolean operands, found '{left_ty}' and '{right_ty}'"), *span);
                        Type::Bool
                    }
                }
                BinaryOp::Mod
                | BinaryOp::BitwiseAnd
                | BinaryOp::BitwiseOr
                | BinaryOp::BitwiseXor
                | BinaryOp::Shl
                | BinaryOp::Shr => {
                    if matches!(left_ty, Type::Nullable(_)) || matches!(right_ty, Type::Nullable(_))
                    {
                        self.error_coded(
                                "NULL-003",
                                format!("Bitwise/modulo operator cannot take nullable operand(s) '{left_ty}' and '{right_ty}'; narrow or coalesce with '??'"),
                                *span,
                            );
                        Type::Int
                    } else if (left_ty == Type::Int || left_ty == Type::Unknown)
                        && (right_ty == Type::Int || right_ty == Type::Unknown)
                    {
                        Type::Int
                    } else {
                        self.error(format!("Bitwise/modulo operation requires integer operands, found '{left_ty}' and '{right_ty}'"), *span);
                        Type::Int
                    }
                }
            }
        }
    }

    #[inline(never)]
    fn check_call_expr(&mut self, expr: &Expr) -> Type {
        let Expr::Call { callee, args, span } = expr else {
            unreachable!()
        };
        {
            match callee.as_ref() {
                Expr::Variable(fn_name, fn_span) => {
                    // Built-in functions
                    if fn_name == "println" || fn_name == "print" {
                        for arg in args {
                            self.check_expression(arg);
                        }
                        return Type::Void;
                    }
                    if fn_name == "readln" {
                        return Type::String;
                    }
                    if fn_name == "abs" {
                        if args.len() != 1 {
                            self.error(
                                format!("'abs' expects 1 argument, found {}", args.len()),
                                *span,
                            );
                            return Type::Int;
                        }
                        let arg_ty = self.check_expression(&args[0]);
                        if !arg_ty.is_numeric() && arg_ty != Type::Unknown {
                            self.error(
                                format!("'abs' expects numeric argument, found '{arg_ty}'"),
                                args[0].span(),
                            );
                        }
                        return if arg_ty == Type::Float {
                            Type::Float
                        } else {
                            Type::Int
                        };
                    }
                    if fn_name == "min" || fn_name == "max" {
                        if args.is_empty() {
                            self.error(format!("'{fn_name}' requires at least 1 argument"), *span);
                            return Type::Int;
                        } else if args.len() == 1 {
                            let arg_ty = self.check_expression(&args[0]);
                            if let Type::Array(inner) = &arg_ty {
                                if !inner.is_numeric() && **inner != Type::Unknown {
                                    self.error(
                                            format!(
                                                "'{fn_name}' requires numeric array elements, found '{inner}'"
                                            ),
                                            args[0].span(),
                                        );
                                }
                                return if **inner == Type::Float {
                                    Type::Float
                                } else {
                                    Type::Int
                                };
                            }
                            if !arg_ty.is_numeric() && arg_ty != Type::Unknown {
                                self.error(
                                        format!(
                                            "'{fn_name}' expects numeric arguments or array, found '{arg_ty}'"
                                        ),
                                        args[0].span(),
                                    );
                            }
                            return if arg_ty == Type::Float {
                                Type::Float
                            } else {
                                Type::Int
                            };
                        } else {
                            let mut any_float = false;
                            for arg in args {
                                let arg_ty = self.check_expression(arg);
                                if arg_ty == Type::Float {
                                    any_float = true;
                                }
                                if !arg_ty.is_numeric() && arg_ty != Type::Unknown {
                                    self.error(
                                            format!(
                                                "'{fn_name}' expects numeric arguments, found '{arg_ty}'"
                                            ),
                                            arg.span(),
                                        );
                                }
                            }
                            return if any_float { Type::Float } else { Type::Int };
                        }
                    }

                    // Local variable (e.g. closure) shadows top-level function of the same name.
                    if let Some(var_ty) = self.lookup_var_type(fn_name) {
                        return match &var_ty {
                            Type::Nullable(_) => {
                                for arg in args {
                                    self.check_expression(arg);
                                }
                                self.error_coded(
                                        "NULL-003",
                                        format!(
                                            "Cannot call nullable function '{fn_name}' of type '{var_ty}' directly; narrow with 'if ({fn_name} != null)' first"
                                        ),
                                        *fn_span,
                                    );
                                Type::Unknown
                            }
                            Type::Function {
                                params,
                                return_type,
                            } => {
                                if params.len() != args.len() {
                                    self.error(
                                        format!(
                                            "Callable '{}' expects {} argument(s), but got {}",
                                            fn_name,
                                            params.len(),
                                            args.len()
                                        ),
                                        *span,
                                    );
                                    for arg in args {
                                        self.check_expression(arg);
                                    }
                                } else {
                                    for (arg_expr, param_ty) in args.iter().zip(params.iter()) {
                                        let arg_ty = self.check_expression_with_expected(
                                            arg_expr,
                                            Some(param_ty.clone()),
                                        );
                                        if !self.is_assignable(&arg_ty, param_ty) {
                                            self.emit_assign_error(
                                                &arg_ty,
                                                param_ty,
                                                "Argument type mismatch",
                                                arg_expr.span(),
                                            );
                                        }
                                    }
                                }
                                *return_type.clone()
                            }
                            Type::Unknown => {
                                for arg in args {
                                    self.check_expression(arg);
                                }
                                Type::Unknown
                            }
                            other => {
                                for arg in args {
                                    self.check_expression(arg);
                                }
                                self.error(
                                        format!(
                                            "Cannot call non-callable variable '{fn_name}' of type '{other}'"
                                        ),
                                        *fn_span,
                                    );
                                Type::Unknown
                            }
                        };
                    }

                    if let Some(func) = self.symbols.functions.get(fn_name).cloned() {
                        if func.params.len() != args.len() {
                            self.error(
                                format!(
                                    "Function '{}' expects {} arguments, but got {}",
                                    fn_name,
                                    func.params.len(),
                                    args.len()
                                ),
                                *span,
                            );
                            for arg_expr in args {
                                self.check_expression(arg_expr);
                            }
                            if func.generic_params.is_empty() {
                                func.return_type
                            } else {
                                Type::Unknown
                            }
                        } else if func.generic_params.is_empty() {
                            for (arg_expr, (_, param_ty)) in args.iter().zip(&func.params) {
                                let arg_ty = self.check_expression_with_expected(
                                    arg_expr,
                                    Some(param_ty.clone()),
                                );
                                if !self.is_assignable(&arg_ty, param_ty) {
                                    self.emit_assign_error(
                                        &arg_ty,
                                        param_ty,
                                        "Argument type mismatch",
                                        arg_expr.span(),
                                    );
                                }
                            }
                            func.return_type
                        } else {
                            let arg_types: Vec<Type> =
                                args.iter().map(|a| self.check_expression(a)).collect();
                            let mut mapping = HashMap::new();
                            for ((_, param_ty), (arg_expr, arg_ty)) in
                                func.params.iter().zip(args.iter().zip(arg_types.iter()))
                            {
                                if let Err(msg) = unify_generic_type(
                                    param_ty,
                                    arg_ty,
                                    &func.generic_params,
                                    &mut mapping,
                                ) {
                                    self.error(msg, arg_expr.span());
                                }
                            }
                            let mut all_bound = true;
                            for gp in &func.generic_params {
                                match mapping.get(gp) {
                                    Some(t) if *t != Type::Unknown && *t != Type::Void => {}
                                    _ => {
                                        all_bound = false;
                                        self.error(
                                                format!(
                                                    "Cannot infer concrete type for generic parameter '{gp}' in call to '{fn_name}'"
                                                ),
                                                *span,
                                            );
                                    }
                                }
                            }
                            for ((_, param_ty), (arg_expr, arg_ty)) in
                                func.params.iter().zip(args.iter().zip(arg_types.iter()))
                            {
                                let expected_ty = substitute_type_mapping(param_ty, &mapping);
                                if !matches!(expected_ty, Type::GenericParam(_))
                                    && !self.is_assignable(arg_ty, &expected_ty)
                                {
                                    self.emit_assign_error(
                                        arg_ty,
                                        &expected_ty,
                                        "Argument type mismatch",
                                        arg_expr.span(),
                                    );
                                }
                            }
                            if all_bound {
                                substitute_type_mapping(&func.return_type, &mapping)
                            } else {
                                Type::Unknown
                            }
                        }
                    } else {
                        self.error(format!("Call to undefined function '{fn_name}'"), *fn_span);
                        Type::Unknown
                    }
                }
                Expr::GenericMember {
                    base,
                    generic_args,
                    member,
                    span: gm_span,
                } => {
                    let gen_types: Vec<Type> = generic_args
                        .iter()
                        .map(|t| {
                            let resolved = self.resolve_type(t);
                            self.validate_type(&resolved, t.span);
                            resolved
                        })
                        .collect();
                    self.check_enum_variant_call(
                        base,
                        Some(&gen_types),
                        member,
                        args,
                        *gm_span,
                        *span,
                    )
                }
                Expr::MemberAccess {
                    object,
                    member,
                    span: m_span,
                } => {
                    // Check for static Math namespace
                    if let Expr::Variable(obj_name, _) = object.as_ref() {
                        if obj_name == "Math" {
                            if member == "min" || member == "max" {
                                if args.is_empty() {
                                    self.error(
                                        format!("Math.{member} requires at least 1 argument"),
                                        *span,
                                    );
                                    return Type::Int;
                                }
                                if args.len() == 1 {
                                    let arg_ty = self.check_expression(&args[0]);
                                    if let Type::Array(inner) = &arg_ty {
                                        if !inner.is_numeric() && **inner != Type::Unknown {
                                            self.error(format!("Math.{member} requires numeric array elements, found '{inner}'"), args[0].span());
                                        }
                                        return if **inner == Type::Float {
                                            Type::Float
                                        } else {
                                            Type::Int
                                        };
                                    } else if !arg_ty.is_numeric() && arg_ty != Type::Unknown {
                                        self.error(format!("Math.{member} expects numeric arguments or array, found '{arg_ty}'"), args[0].span());
                                    }
                                    return if arg_ty == Type::Float {
                                        Type::Float
                                    } else {
                                        Type::Int
                                    };
                                } else {
                                    let mut any_float = false;
                                    for arg in args {
                                        let arg_ty = self.check_expression(arg);
                                        if arg_ty == Type::Float {
                                            any_float = true;
                                        }
                                        if !arg_ty.is_numeric() && arg_ty != Type::Unknown {
                                            self.error(format!("Math.{member} expects numeric arguments, found '{arg_ty}'"), arg.span());
                                        }
                                    }
                                    return if any_float { Type::Float } else { Type::Int };
                                }
                            }
                            if member == "abs" {
                                if args.len() != 1 {
                                    self.error(
                                        format!(
                                            "Math.abs expects 1 argument, found {}",
                                            args.len()
                                        ),
                                        *span,
                                    );
                                }
                                let mut ret_ty = Type::Int;
                                if let Some(arg) = args.first() {
                                    let arg_ty = self.check_expression(arg);
                                    if arg_ty == Type::Float {
                                        ret_ty = Type::Float;
                                    }
                                    if !arg_ty.is_numeric() && arg_ty != Type::Unknown {
                                        self.error(
                                                format!(
                                                    "Math.abs expects numeric argument, found '{arg_ty}'"
                                                ),
                                                arg.span(),
                                            );
                                    }
                                }
                                return ret_ty;
                            }
                            if member == "clamp" {
                                if args.len() != 3 {
                                    self.error(format!("Math.clamp expects 3 arguments (val, min, max), found {}", args.len()), *span);
                                }
                                let mut any_float = false;
                                for arg in args {
                                    let arg_ty = self.check_expression(arg);
                                    if arg_ty == Type::Float {
                                        any_float = true;
                                    }
                                    if !arg_ty.is_numeric() && arg_ty != Type::Unknown {
                                        self.error(format!("Math.clamp expects numeric arguments, found '{arg_ty}'"), arg.span());
                                    }
                                }
                                return if any_float { Type::Float } else { Type::Int };
                            }
                            if member == "pow" {
                                if args.len() != 2 {
                                    self.error(
                                        format!(
                                            "Math.pow expects 2 arguments (base, exp), found {}",
                                            args.len()
                                        ),
                                        *span,
                                    );
                                }
                                let mut any_float = false;
                                for arg in args {
                                    let arg_ty = self.check_expression(arg);
                                    if arg_ty == Type::Float {
                                        any_float = true;
                                    }
                                    if !arg_ty.is_numeric() && arg_ty != Type::Unknown {
                                        self.error(format!("Math.pow expects numeric arguments, found '{arg_ty}'"), arg.span());
                                    }
                                }
                                return if any_float { Type::Float } else { Type::Int };
                            }
                            if member == "sqrt" {
                                if args.len() != 1 {
                                    self.error(
                                        format!(
                                            "Math.sqrt expects 1 argument, found {}",
                                            args.len()
                                        ),
                                        *span,
                                    );
                                }
                                let mut ret_ty = Type::Int;
                                if let Some(arg) = args.first() {
                                    let arg_ty = self.check_expression(arg);
                                    if arg_ty == Type::Float {
                                        ret_ty = Type::Float;
                                    }
                                    if !arg_ty.is_numeric() && arg_ty != Type::Unknown {
                                        self.error(format!("Math.sqrt expects numeric argument, found '{arg_ty}'"), arg.span());
                                    }
                                }
                                return ret_ty;
                            }
                            self.error(format!("Unknown method 'Math.{member}'"), *m_span);
                            return Type::Unknown;
                        }

                        // Check for static File namespace
                        if obj_name == "File" {
                            match member.as_str() {
                                "readText" => {
                                    if args.len() != 1 {
                                        self.error("File.readText(path) expects 1 argument", *span);
                                    } else {
                                        let a_ty = self.check_expression(&args[0]);
                                        if !a_ty.is_assignable_to(&Type::String)
                                            && a_ty != Type::Unknown
                                        {
                                            self.error(format!("File.readText expects string path, found '{a_ty}'"), args[0].span());
                                        }
                                    }
                                    return Type::String;
                                }
                                "writeText" => {
                                    if args.len() != 2 {
                                        self.error(
                                            "File.writeText(path, content) expects 2 arguments",
                                            *span,
                                        );
                                    } else {
                                        for a in args {
                                            let a_ty = self.check_expression(a);
                                            if !a_ty.is_assignable_to(&Type::String)
                                                && a_ty != Type::Unknown
                                            {
                                                self.error(format!("File.writeText expects string arguments, found '{a_ty}'"), a.span());
                                            }
                                        }
                                    }
                                    return Type::Bool;
                                }
                                "appendText" => {
                                    if args.len() != 2 {
                                        self.error(
                                            "File.appendText(path, content) expects 2 arguments",
                                            *span,
                                        );
                                    } else {
                                        for a in args {
                                            let a_ty = self.check_expression(a);
                                            if !a_ty.is_assignable_to(&Type::String)
                                                && a_ty != Type::Unknown
                                            {
                                                self.error(format!("File.appendText expects string arguments, found '{a_ty}'"), a.span());
                                            }
                                        }
                                    }
                                    return Type::Bool;
                                }
                                "exists" => {
                                    if args.len() != 1 {
                                        self.error("File.exists(path) expects 1 argument", *span);
                                    } else {
                                        let a_ty = self.check_expression(&args[0]);
                                        if !a_ty.is_assignable_to(&Type::String)
                                            && a_ty != Type::Unknown
                                        {
                                            self.error(format!("File.exists expects string path, found '{a_ty}'"), args[0].span());
                                        }
                                    }
                                    return Type::Bool;
                                }
                                "canonicalPath" => {
                                    if args.len() != 1 {
                                        self.error(
                                            "File.canonicalPath(path) expects 1 argument",
                                            *span,
                                        );
                                    } else {
                                        let a_ty = self.check_expression(&args[0]);
                                        if !a_ty.is_assignable_to(&Type::String)
                                            && a_ty != Type::Unknown
                                        {
                                            self.error(format!("File.canonicalPath expects string path, found '{a_ty}'"), args[0].span());
                                        }
                                    }
                                    return Type::String;
                                }
                                "delete" => {
                                    if args.len() != 1 {
                                        self.error("File.delete(path) expects 1 argument", *span);
                                    } else {
                                        let a_ty = self.check_expression(&args[0]);
                                        if !a_ty.is_assignable_to(&Type::String)
                                            && a_ty != Type::Unknown
                                        {
                                            self.error(format!("File.delete expects string path, found '{a_ty}'"), args[0].span());
                                        }
                                    }
                                    return Type::Bool;
                                }
                                "size" => {
                                    if args.len() != 1 {
                                        self.error("File.size(path) expects 1 argument", *span);
                                    } else {
                                        let a_ty = self.check_expression(&args[0]);
                                        if !a_ty.is_assignable_to(&Type::String)
                                            && a_ty != Type::Unknown
                                        {
                                            self.error(
                                                format!(
                                                    "File.size expects string path, found '{a_ty}'"
                                                ),
                                                args[0].span(),
                                            );
                                        }
                                    }
                                    return Type::Int;
                                }
                                "readLines" => {
                                    if args.len() != 1 {
                                        self.error(
                                            "File.readLines(path) expects 1 argument",
                                            *span,
                                        );
                                    } else {
                                        let a_ty = self.check_expression(&args[0]);
                                        if !a_ty.is_assignable_to(&Type::String)
                                            && a_ty != Type::Unknown
                                        {
                                            self.error(format!("File.readLines expects string path, found '{a_ty}'"), args[0].span());
                                        }
                                    }
                                    return Type::Array(Box::new(Type::String));
                                }
                                "readBytes" => {
                                    if args.len() != 1 {
                                        self.error(
                                            "File.readBytes(path) expects 1 argument",
                                            *span,
                                        );
                                    } else {
                                        let a_ty = self.check_expression(&args[0]);
                                        if !a_ty.is_assignable_to(&Type::String)
                                            && a_ty != Type::Unknown
                                        {
                                            self.error(format!("File.readBytes expects string path, found '{a_ty}'"), args[0].span());
                                        }
                                    }
                                    return Type::Array(Box::new(Type::Int));
                                }
                                "writeBytes" => {
                                    if args.len() != 2 {
                                        self.error(
                                            "File.writeBytes(path, data) expects 2 arguments",
                                            *span,
                                        );
                                        for a in args {
                                            self.check_expression(a);
                                        }
                                    } else {
                                        let p_ty = self.check_expression(&args[0]);
                                        let d_ty = self.check_expression(&args[1]);
                                        if !p_ty.is_assignable_to(&Type::String)
                                            && p_ty != Type::Unknown
                                        {
                                            self.error(format!("File.writeBytes expects string path, found '{p_ty}'"), args[0].span());
                                        }
                                        let int_arr = Type::Array(Box::new(Type::Int));
                                        if !d_ty.is_assignable_to(&int_arr) && d_ty != Type::Unknown
                                        {
                                            self.error(format!("File.writeBytes expects int[] data, found '{d_ty}'"), args[1].span());
                                        }
                                    }
                                    return Type::Bool;
                                }
                                "isFile" | "isDir" => {
                                    if args.len() != 1 {
                                        self.error(
                                            format!("File.{member}(path) expects 1 argument"),
                                            *span,
                                        );
                                    } else {
                                        let a_ty = self.check_expression(&args[0]);
                                        if !a_ty.is_assignable_to(&Type::String)
                                            && a_ty != Type::Unknown
                                        {
                                            self.error(format!("File.{member} expects string path, found '{a_ty}'"), args[0].span());
                                        }
                                    }
                                    return Type::Bool;
                                }
                                "modifiedMs" => {
                                    if args.len() != 1 {
                                        self.error(
                                            "File.modifiedMs(path) expects 1 argument",
                                            *span,
                                        );
                                    } else {
                                        let a_ty = self.check_expression(&args[0]);
                                        if !a_ty.is_assignable_to(&Type::String)
                                            && a_ty != Type::Unknown
                                        {
                                            self.error(format!("File.modifiedMs expects string path, found '{a_ty}'"), args[0].span());
                                        }
                                    }
                                    return Type::Int;
                                }
                                _ => {
                                    self.error(format!("Unknown method 'File.{member}'"), *m_span);
                                    return Type::Unknown;
                                }
                            }
                        }

                        // Check for static System namespace
                        if obj_name == "System" {
                            match member.as_str() {
                                "args" => {
                                    if !args.is_empty() {
                                        self.error("System.args() expects 0 arguments", *span);
                                    }
                                    return Type::Array(Box::new(Type::String));
                                }
                                "free" => {
                                    if args.len() != 1 {
                                        self.error("System.free(ptr) expects 1 argument", *span);
                                    } else {
                                        let arg_ty = self.check_expression(&args[0]);
                                        let is_heap_ref = matches!(
                                            arg_ty,
                                            Type::Class(_)
                                                | Type::GenericInstance(_, _)
                                                | Type::Interface(_)
                                                | Type::Array(_)
                                                | Type::String
                                                | Type::Unknown
                                        );
                                        if !is_heap_ref {
                                            self.error(
                                                    format!(
                                                        "System.free expects a heap-allocated reference (class, array, map, or string), found '{arg_ty}'"
                                                    ),
                                                    args[0].span(),
                                                );
                                        }
                                    }
                                    return Type::Void;
                                }
                                "exit" => {
                                    if args.len() != 1 {
                                        self.error("System.exit(code) expects 1 argument", *span);
                                    } else {
                                        let a_ty = self.check_expression(&args[0]);
                                        if !a_ty.is_assignable_to(&Type::Int)
                                            && a_ty != Type::Unknown
                                        {
                                            self.error(
                                                format!(
                                                    "System.exit expects int code, found '{a_ty}'"
                                                ),
                                                args[0].span(),
                                            );
                                        }
                                    }
                                    return Type::Void;
                                }
                                "exec" => {
                                    if args.len() != 1 {
                                        self.error("System.exec(cmd) expects 1 argument", *span);
                                    } else {
                                        let a_ty = self.check_expression(&args[0]);
                                        if !a_ty.is_assignable_to(&Type::String)
                                            && a_ty != Type::Unknown
                                        {
                                            self.error(format!("System.exec expects string command, found '{a_ty}'"), args[0].span());
                                        }
                                    }
                                    return Type::Int;
                                }
                                "execArgs" => {
                                    if args.len() != 2 {
                                        self.error(
                                            "System.execArgs(program, args) expects 2 arguments",
                                            *span,
                                        );
                                    } else {
                                        let program_ty = self.check_expression(&args[0]);
                                        if !program_ty.is_assignable_to(&Type::String)
                                            && program_ty != Type::Unknown
                                        {
                                            self.error(
                                                    format!("System.execArgs program expects string, found '{program_ty}'"),
                                                    args[0].span(),
                                                );
                                        }
                                        let args_ty = self.check_expression(&args[1]);
                                        let is_string_array = matches!(
                                            &args_ty,
                                            Type::Array(inner) if **inner == Type::String
                                        );
                                        if !is_string_array && args_ty != Type::Unknown {
                                            self.error(
                                                    format!("System.execArgs args expects string[], found '{args_ty}'"),
                                                    args[1].span(),
                                                );
                                        }
                                    }
                                    return Type::Int;
                                }
                                "getEnv" => {
                                    if args.len() != 1 {
                                        self.error("System.getEnv(key) expects 1 argument", *span);
                                    } else {
                                        let a_ty = self.check_expression(&args[0]);
                                        if !a_ty.is_assignable_to(&Type::String)
                                            && a_ty != Type::Unknown
                                        {
                                            self.error(format!("System.getEnv expects string key, found '{a_ty}'"), args[0].span());
                                        }
                                    }
                                    return Type::String;
                                }
                                "getEnvOrNull" => {
                                    if args.len() != 1 {
                                        self.error(
                                            "System.getEnvOrNull(key) expects 1 argument",
                                            *span,
                                        );
                                    } else {
                                        let a_ty = self.check_expression(&args[0]);
                                        if !a_ty.is_assignable_to(&Type::String)
                                            && a_ty != Type::Unknown
                                        {
                                            self.error(format!("System.getEnvOrNull expects string key, found '{a_ty}'"), args[0].span());
                                        }
                                    }
                                    return Type::Nullable(Box::new(Type::String));
                                }
                                "secureRandomBytes" => {
                                    if args.len() != 1 {
                                        self.error(
                                            "System.secureRandomBytes(count) expects 1 argument",
                                            *span,
                                        );
                                    } else {
                                        let arg_ty = self.check_expression(&args[0]);
                                        if !arg_ty.is_assignable_to(&Type::Int)
                                            && arg_ty != Type::Unknown
                                        {
                                            self.error(
                                                    format!(
                                                        "System.secureRandomBytes expects int count, found '{arg_ty}'"
                                                    ),
                                                    args[0].span(),
                                                );
                                        }
                                    }
                                    return Type::Array(Box::new(Type::Int));
                                }
                                "timeMs" | "currentTimeMillis" => {
                                    if !args.is_empty() {
                                        self.error("System.timeMs() expects 0 arguments", *span);
                                    }
                                    return Type::Int;
                                }
                                "monotonicMs" => {
                                    if !args.is_empty() {
                                        self.error(
                                            "System.monotonicMs() expects 0 arguments",
                                            *span,
                                        );
                                    }
                                    return Type::Int;
                                }
                                "arch" => {
                                    if !args.is_empty() {
                                        self.error("System.arch() expects 0 arguments", *span);
                                    }
                                    return Type::String;
                                }
                                "println" => {
                                    for arg in args {
                                        self.check_expression(arg);
                                    }
                                    return Type::Void;
                                }
                                "print" => {
                                    for arg in args {
                                        self.check_expression(arg);
                                    }
                                    return Type::Void;
                                }
                                _ => {
                                    self.error(
                                        format!("Unknown method 'System.{member}'"),
                                        *m_span,
                                    );
                                    return Type::Unknown;
                                }
                            }
                        }

                        if obj_name == "Json" {
                            match member.as_str() {
                                "parse" => {
                                    if args.len() != 1 {
                                        self.error(
                                            "Json.parse(json_str) expects 1 argument",
                                            *span,
                                        );
                                    } else {
                                        let a_ty = self.check_expression(&args[0]);
                                        if !a_ty.is_assignable_to(&Type::String)
                                            && a_ty != Type::Unknown
                                        {
                                            self.error(format!("Json.parse expects string argument, found '{a_ty}'"), args[0].span());
                                        }
                                    }
                                    return Type::GenericInstance(
                                        "Map".to_string(),
                                        vec![Type::String, Type::Any],
                                    );
                                }
                                "parseArray" => {
                                    if args.len() != 1 {
                                        self.error(
                                            "Json.parseArray(json_str) expects 1 argument",
                                            *span,
                                        );
                                    } else {
                                        let a_ty = self.check_expression(&args[0]);
                                        if !a_ty.is_assignable_to(&Type::String)
                                            && a_ty != Type::Unknown
                                        {
                                            self.error(format!("Json.parseArray expects string argument, found '{a_ty}'"), args[0].span());
                                        }
                                    }
                                    return Type::Array(Box::new(Type::Any));
                                }
                                "parseValue" => {
                                    if args.len() != 1 {
                                        self.error(
                                            "Json.parseValue(json_str) expects 1 argument",
                                            *span,
                                        );
                                    } else {
                                        let a_ty = self.check_expression(&args[0]);
                                        if !a_ty.is_assignable_to(&Type::String)
                                            && a_ty != Type::Unknown
                                        {
                                            self.error(format!("Json.parseValue expects string argument, found '{a_ty}'"), args[0].span());
                                        }
                                    }
                                    return Type::GenericInstance(
                                        "Map".to_string(),
                                        vec![Type::String, Type::Any],
                                    );
                                }
                                "stringify" => {
                                    if args.len() != 1 {
                                        self.error("Json.stringify(val) expects 1 argument", *span);
                                    } else {
                                        self.check_expression(&args[0]);
                                    }
                                    return Type::String;
                                }
                                _ => {
                                    self.error(format!("Unknown method 'Json.{member}'"), *m_span);
                                    return Type::Unknown;
                                }
                            }
                        }

                        if obj_name == "String" {
                            match member.as_str() {
                                "fromCharCode" => {
                                    if args.len() != 1 {
                                        self.error(
                                            "String.fromCharCode(code) expects 1 argument",
                                            *span,
                                        );
                                    } else {
                                        let a_ty = self.check_expression(&args[0]);
                                        if !a_ty.is_assignable_to(&Type::Int)
                                            && a_ty != Type::Unknown
                                        {
                                            self.error(format!("String.fromCharCode expects int, found '{a_ty}'"), args[0].span());
                                        }
                                    }
                                    return Type::String;
                                }
                                _ => {
                                    self.error(
                                        format!("Unknown method 'String.{member}'"),
                                        *m_span,
                                    );
                                    return Type::Unknown;
                                }
                            }
                        }

                        // Check for static Schema methods
                        if obj_name == "Schema" {
                            match member.as_str() {
                                "describe" => {
                                    if args.len() != 1 {
                                        self.error(
                                            "Schema.describe(target) expects 1 argument",
                                            *span,
                                        );
                                    } else {
                                        self.check_expression(&args[0]);
                                    }
                                    return Type::String;
                                }
                                _ => {
                                    self.error(
                                        format!("Unknown method 'Schema.{member}'"),
                                        *m_span,
                                    );
                                    return Type::Unknown;
                                }
                            }
                        }

                        if obj_name == "Sha256"
                            && !self.symbols.classes.contains_key("Sha256")
                            && member == "hash"
                        {
                            if args.len() != 1 {
                                self.error("Sha256.hash(input) expects 1 argument", *span);
                            } else {
                                let a_ty = self.check_expression(&args[0]);
                                if !a_ty.is_assignable_to(&Type::String) && a_ty != Type::Unknown {
                                    self.error(
                                        format!("Sha256.hash expects string, found '{a_ty}'"),
                                        args[0].span(),
                                    );
                                }
                            }
                            return Type::String;
                        }

                        if obj_name == "SecureRandom"
                            && !self.symbols.classes.contains_key("SecureRandom")
                        {
                            match member.as_str() {
                                "bytes" | "hex" => {
                                    if args.len() != 1 {
                                        self.error(
                                            format!(
                                                "SecureRandom.{member}(count) expects 1 argument"
                                            ),
                                            *span,
                                        );
                                    } else {
                                        let a_ty = self.check_expression(&args[0]);
                                        if !a_ty.is_assignable_to(&Type::Int)
                                            && a_ty != Type::Unknown
                                        {
                                            self.error(
                                                    format!("SecureRandom.{member} expects int count, found '{a_ty}'"),
                                                    args[0].span(),
                                                );
                                        }
                                    }
                                    return if member == "hex" {
                                        Type::String
                                    } else {
                                        Type::Array(Box::new(Type::Int))
                                    };
                                }
                                _ => {
                                    self.error(
                                        format!("Unknown method 'SecureRandom.{member}'"),
                                        *m_span,
                                    );
                                    return Type::Unknown;
                                }
                            }
                        }

                        // Check user-defined namespace functions
                        let ns_fn_name = format!("{obj_name}_{member}");
                        if let Some(func) = self.symbols.functions.get(&ns_fn_name).cloned() {
                            if func.params.len() != args.len() {
                                self.error(
                                    format!(
                                        "Function '{}.{}' expects {} arguments, but got {}",
                                        obj_name,
                                        member,
                                        func.params.len(),
                                        args.len()
                                    ),
                                    *span,
                                );
                                for arg in args {
                                    self.check_expression(arg);
                                }
                                return func.return_type;
                            } else if func.generic_params.is_empty() {
                                for (arg_expr, (_, param_ty)) in args.iter().zip(&func.params) {
                                    let arg_ty = self.check_expression(arg_expr);
                                    if !self.is_assignable(&arg_ty, param_ty) {
                                        self.error(
                                                format!("Argument type '{arg_ty}' does not match parameter type '{param_ty}'"),
                                                arg_expr.span(),
                                            );
                                    }
                                }
                                return func.return_type;
                            } else {
                                let mut mapping = HashMap::new();
                                let mut arg_types = Vec::with_capacity(args.len());
                                for (arg_expr, (_, param_ty)) in args.iter().zip(&func.params) {
                                    let arg_ty = self.check_expression(arg_expr);
                                    arg_types.push(arg_ty.clone());
                                    if let Err(msg) = unify_generic_type(
                                        param_ty,
                                        &arg_ty,
                                        &func.generic_params,
                                        &mut mapping,
                                    ) {
                                        self.error(msg, arg_expr.span());
                                    }
                                }
                                for ((_, param_ty), (arg_expr, arg_ty)) in
                                    func.params.iter().zip(args.iter().zip(arg_types.iter()))
                                {
                                    let expected_ty = substitute_type_mapping(param_ty, &mapping);
                                    if !matches!(expected_ty, Type::GenericParam(_))
                                        && !self.is_assignable(arg_ty, &expected_ty)
                                    {
                                        self.error(
                                                format!("Argument type '{arg_ty}' does not match instantiated parameter type '{expected_ty}'"),
                                                arg_expr.span(),
                                            );
                                    }
                                }
                                return substitute_type_mapping(&func.return_type, &mapping);
                            }
                        }

                        // Check user-defined enum variant constructors & static methods (when not shadowed by a local var)
                        if self.symbols.lookup_var(obj_name).is_none()
                            && self.symbols.enums.contains_key(obj_name)
                        {
                            return self.check_enum_variant_call(
                                obj_name, None, member, args, *m_span, *span,
                            );
                        }

                        // Check user-defined class static methods (ONLY when `obj_name` is NOT a local variable)
                        if self.symbols.lookup_var(obj_name).is_none() {
                            if let Some(cls) = self.symbols.classes.get(obj_name).cloned() {
                                if let Some(m) = cls.methods.get(member) {
                                    self.check_member_visibility(
                                        obj_name,
                                        member,
                                        m.is_public,
                                        *m_span,
                                    );
                                    if m.is_static {
                                        if obj_name == "Task" && member == "spawn" {
                                            if args.is_empty() || args.len() > 2 {
                                                self.error(
                                                    format!("Static method 'Task.spawn' expects 1 or 2 arguments, but got {}", args.len()),
                                                    *span,
                                                );
                                                for a in args {
                                                    self.check_expression(a);
                                                }
                                                return m.return_type.clone();
                                            }
                                            let user_arg_ty = if args.len() == 2 {
                                                Some(self.check_expression(&args[1]))
                                            } else {
                                                None
                                            };
                                            let cb_ty = match &args[0] {
                                                Expr::Lambda {
                                                    params,
                                                    body_expr,
                                                    body_block,
                                                    span: lam_span,
                                                } if params.len() == 1 && user_arg_ty.is_some() => {
                                                    let exp = vec![user_arg_ty
                                                        .as_ref()
                                                        .expect("checked is_some")
                                                        .clone()];
                                                    self.check_lambda_expr(
                                                        params,
                                                        body_expr.as_deref(),
                                                        body_block.as_ref(),
                                                        *lam_span,
                                                        Some(&exp),
                                                    )
                                                }
                                                _ => self.check_expression(&args[0]),
                                            };
                                            match cb_ty {
                                                Type::Function {
                                                    params,
                                                    return_type,
                                                } => {
                                                    let expected_arity = args.len() - 1;
                                                    if params.len() != expected_arity {
                                                        self.error(
                                                            format!(
                                                                "Static method 'Task.spawn' callback expects {} parameter(s) when called with {} argument(s), found {}",
                                                                expected_arity,
                                                                args.len(),
                                                                params.len()
                                                            ),
                                                            args[0].span(),
                                                        );
                                                    } else if let (
                                                        Some(actual_arg_ty),
                                                        Some(param_ty),
                                                    ) =
                                                        (user_arg_ty.as_ref(), params.first())
                                                    {
                                                        if !actual_arg_ty.is_assignable_to(param_ty)
                                                            && *actual_arg_ty != Type::Unknown
                                                        {
                                                            self.error(
                                                                format!(
                                                                    "Argument type '{actual_arg_ty}' does not match Task.spawn callback parameter type '{param_ty}'"
                                                                ),
                                                                args[1].span(),
                                                            );
                                                        }
                                                    }
                                                    return Type::GenericInstance(
                                                        "Task".to_string(),
                                                        vec![*return_type],
                                                    );
                                                }
                                                Type::Unknown => {}
                                                other => {
                                                    self.error(
                                                        format!(
                                                            "First argument to 'Task.spawn' must be a function or lambda, found '{other}'"
                                                        ),
                                                        args[0].span(),
                                                    );
                                                }
                                            }
                                            return m.return_type.clone();
                                        }
                                        if obj_name == "Channel" && member == "select" {
                                            if args.len() != 1 {
                                                self.error(
                                                    format!("Static method 'Channel.select' expects 1 argument, but got {}", args.len()),
                                                    *span,
                                                );
                                            } else {
                                                let ch_arr_ty = self.check_expression(&args[0]);
                                                let ok = match &ch_arr_ty {
                                                    Type::Unknown => true,
                                                    Type::Array(inner) => match inner.as_ref() {
                                                        Type::Class(c) if c == "Channel" => true,
                                                        Type::GenericInstance(c, _)
                                                            if c == "Channel" =>
                                                        {
                                                            true
                                                        }
                                                        Type::Unknown => true,
                                                        _ => false,
                                                    },
                                                    _ => false,
                                                };
                                                if !ok {
                                                    self.error(
                                                        format!("Static method 'Channel.select' expects an array of Channels, found '{ch_arr_ty}'"),
                                                        args[0].span(),
                                                    );
                                                }
                                            }
                                            return Type::Int;
                                        }
                                        if obj_name == "Arena" && member == "create" {
                                            if args.len() > 1 {
                                                self.error(format!("Static method 'Arena.create' expects 0 or 1 argument, but got {}", args.len()), *span);
                                            } else if !args.is_empty() {
                                                let arg_ty = self.check_expression(&args[0]);
                                                if !arg_ty.is_assignable_to(&Type::Int) {
                                                    self.error(format!("Argument to 'Arena.create' must be an int, found '{arg_ty}'"), args[0].span());
                                                }
                                            }
                                            return m.return_type.clone();
                                        }
                                        if m.params.len() != args.len() {
                                            self.error(
                                                format!("Static method '{}.{}' expects {} arguments, but got {}", obj_name, member, m.params.len(), args.len()),
                                                *span,
                                            );
                                            for arg_expr in args {
                                                self.check_expression(arg_expr);
                                            }
                                        } else {
                                            for (arg_expr, (_, param_ty)) in
                                                args.iter().zip(&m.params)
                                            {
                                                let arg_ty = self.check_expression(arg_expr);
                                                if !self.is_assignable(&arg_ty, param_ty) {
                                                    self.error(
                                                        format!("Argument type '{arg_ty}' does not match parameter type '{param_ty}'"),
                                                        arg_expr.span(),
                                                    );
                                                }
                                            }
                                        }
                                        return m.return_type.clone();
                                    } else {
                                        for a in args {
                                            self.check_expression(a);
                                        }
                                        self.error(
                                            format!(
                                                "Cannot invoke instance method '{member}' on class '{obj_name}' without an instance"
                                            ),
                                            *m_span,
                                        );
                                        return Type::Unknown;
                                    }
                                } else if let Some(field) = cls.fields.get(member) {
                                    if !field.is_static {
                                        for a in args {
                                            self.check_expression(a);
                                        }
                                        self.error(
                                            format!(
                                                "Cannot access instance field '{member}' on class '{obj_name}' without an instance"
                                            ),
                                            *m_span,
                                        );
                                        return Type::Unknown;
                                    }
                                    match &field.ty {
                                        Type::Function {
                                            params,
                                            return_type,
                                        } => {
                                            if params.len() != args.len() {
                                                self.error(
                                                    format!(
                                                        "Callable static field '{obj_name}.{member}' expects {} argument(s), but got {}",
                                                        params.len(),
                                                        args.len()
                                                    ),
                                                    *span,
                                                );
                                                for a in args {
                                                    self.check_expression(a);
                                                }
                                            } else {
                                                for (arg_expr, param_ty) in
                                                    args.iter().zip(params.iter())
                                                {
                                                    let arg_ty = self.check_expression(arg_expr);
                                                    if !self.is_assignable(&arg_ty, param_ty) {
                                                        self.error(
                                                            format!("Argument type '{arg_ty}' does not match parameter type '{param_ty}'"),
                                                            arg_expr.span(),
                                                        );
                                                    }
                                                }
                                            }
                                            return *return_type.clone();
                                        }
                                        Type::Unknown => {
                                            for a in args {
                                                self.check_expression(a);
                                            }
                                            return Type::Unknown;
                                        }
                                        other => {
                                            for a in args {
                                                self.check_expression(a);
                                            }
                                            self.error(
                                                format!(
                                                    "Cannot call non-callable static field '{obj_name}.{member}' of type '{other}'"
                                                ),
                                                *m_span,
                                            );
                                            return Type::Unknown;
                                        }
                                    }
                                } else {
                                    for a in args {
                                        self.check_expression(a);
                                    }
                                    self.error(
                                        format!(
                                            "No static method named '{member}' found on class '{obj_name}'"
                                        ),
                                        *m_span,
                                    );
                                    return Type::Unknown;
                                }
                            }
                        }
                    } else if let Some((root_name, chain_name)) =
                        Self::extract_dotted_ident_chain(object)
                    {
                        // Qualified aliased static class methods & nested namespace functions:
                        // e.g. `alias.Client.connect(...)` -> class `alias_Client`, static method `connect`
                        if self.symbols.lookup_var(&root_name).is_none() {
                            let ns_fn_name = format!("{chain_name}_{member}");
                            if let Some(func) = self.symbols.functions.get(&ns_fn_name).cloned() {
                                if func.params.len() != args.len() {
                                    self.error(
                                        format!(
                                            "Function '{}.{}' expects {} arguments, but got {}",
                                            chain_name,
                                            member,
                                            func.params.len(),
                                            args.len()
                                        ),
                                        *span,
                                    );
                                    for arg in args {
                                        self.check_expression(arg);
                                    }
                                    return func.return_type;
                                }
                                for (arg_expr, (_, param_ty)) in args.iter().zip(&func.params) {
                                    let arg_ty = self.check_expression(arg_expr);
                                    if !self.is_assignable(&arg_ty, param_ty) {
                                        self.error(
                                                format!("Argument type '{arg_ty}' does not match parameter type '{param_ty}'"),
                                                arg_expr.span(),
                                            );
                                    }
                                }
                                return func.return_type;
                            }
                            if self.symbols.enums.contains_key(&chain_name) {
                                return self.check_enum_variant_call(
                                    &chain_name,
                                    None,
                                    member,
                                    args,
                                    *m_span,
                                    *span,
                                );
                            }
                            if let Some(cls) = self.symbols.classes.get(&chain_name).cloned() {
                                if let Some(m) = cls.methods.get(member) {
                                    self.check_member_visibility(
                                        &chain_name,
                                        member,
                                        m.is_public,
                                        *m_span,
                                    );
                                    if m.is_static {
                                        if m.params.len() != args.len() {
                                            self.error(
                                                    format!(
                                                        "Static method '{}.{}' expects {} arguments, but got {}",
                                                        chain_name,
                                                        member,
                                                        m.params.len(),
                                                        args.len()
                                                    ),
                                                    *span,
                                                );
                                            for a in args {
                                                self.check_expression(a);
                                            }
                                        } else {
                                            for (arg_expr, (_, param_ty)) in
                                                args.iter().zip(&m.params)
                                            {
                                                let arg_ty = self.check_expression(arg_expr);
                                                if !self.is_assignable(&arg_ty, param_ty) {
                                                    self.error(
                                                            format!("Argument type '{arg_ty}' does not match parameter type '{param_ty}'"),
                                                            arg_expr.span(),
                                                        );
                                                }
                                            }
                                        }
                                        return m.return_type.clone();
                                    } else {
                                        for a in args {
                                            self.check_expression(a);
                                        }
                                        self.error(
                                                format!(
                                                    "Cannot invoke instance method '{member}' on class '{chain_name}' without an instance"
                                                ),
                                                *m_span,
                                            );
                                        return Type::Unknown;
                                    }
                                } else {
                                    for a in args {
                                        self.check_expression(a);
                                    }
                                    self.error(
                                            format!(
                                                "No static method named '{member}' found on class '{chain_name}'"
                                            ),
                                            *m_span,
                                        );
                                    return Type::Unknown;
                                }
                            }
                        }
                    }

                    let obj_ty = self.check_expression(object);

                    if matches!(obj_ty, Type::Nullable(_)) {
                        for a in args {
                            self.check_expression(a);
                        }
                        self.error_coded(
                                "NULL-003",
                                format!(
                                    "Cannot call method '{member}' directly on nullable type '{obj_ty}'; use '?.{member}(...)', '??', or narrow with '!= null'"
                                ),
                                *m_span,
                            );
                        return Type::Unknown;
                    }

                    if obj_ty == Type::String {
                        match member.as_str() {
                            "length" | "len" => {
                                if !args.is_empty() {
                                    self.error("String.length() expects 0 arguments", *span);
                                }
                                return Type::Int;
                            }
                            "isEmpty" => {
                                if !args.is_empty() {
                                    self.error("String.isEmpty() expects 0 arguments", *span);
                                }
                                return Type::Bool;
                            }
                            "contains" => {
                                if args.len() != 1 {
                                    self.error("String.contains(sub) expects 1 argument", *span);
                                } else {
                                    let a_ty = self.check_expression(&args[0]);
                                    if !a_ty.is_assignable_to(&Type::String)
                                        && a_ty != Type::Unknown
                                    {
                                        self.error(format!("String.contains expects string argument, found '{a_ty}'"), args[0].span());
                                    }
                                }
                                return Type::Bool;
                            }
                            "indexOf" => {
                                if args.len() != 1 {
                                    self.error("String.indexOf(sub) expects 1 argument", *span);
                                } else {
                                    let a_ty = self.check_expression(&args[0]);
                                    if !a_ty.is_assignable_to(&Type::String)
                                        && a_ty != Type::Unknown
                                    {
                                        self.error(format!("String.indexOf expects string argument, found '{a_ty}'"), args[0].span());
                                    }
                                }
                                return Type::Int;
                            }
                            "startsWith" => {
                                if args.len() != 1 {
                                    self.error(
                                        "String.startsWith(prefix) expects 1 argument",
                                        *span,
                                    );
                                } else {
                                    let a_ty = self.check_expression(&args[0]);
                                    if !a_ty.is_assignable_to(&Type::String)
                                        && a_ty != Type::Unknown
                                    {
                                        self.error(format!("String.startsWith expects string argument, found '{a_ty}'"), args[0].span());
                                    }
                                }
                                return Type::Bool;
                            }
                            "endsWith" => {
                                if args.len() != 1 {
                                    self.error("String.endsWith(suffix) expects 1 argument", *span);
                                } else {
                                    let a_ty = self.check_expression(&args[0]);
                                    if !a_ty.is_assignable_to(&Type::String)
                                        && a_ty != Type::Unknown
                                    {
                                        self.error(format!("String.endsWith expects string argument, found '{a_ty}'"), args[0].span());
                                    }
                                }
                                return Type::Bool;
                            }
                            "toUpper" | "toUpperCase" => {
                                if !args.is_empty() {
                                    self.error(
                                        format!("String.{member}() expects 0 arguments"),
                                        *span,
                                    );
                                }
                                return Type::String;
                            }
                            "toLower" | "toLowerCase" => {
                                if !args.is_empty() {
                                    self.error(
                                        format!("String.{member}() expects 0 arguments"),
                                        *span,
                                    );
                                }
                                return Type::String;
                            }
                            "trim" => {
                                if !args.is_empty() {
                                    self.error("String.trim() expects 0 arguments", *span);
                                }
                                return Type::String;
                            }
                            "slice" | "substring" => {
                                if args.len() != 2 {
                                    self.error(
                                        format!("String.{member}(start, end) expects 2 arguments"),
                                        *span,
                                    );
                                } else {
                                    for a in args {
                                        let a_ty = self.check_expression(a);
                                        if a_ty != Type::Int {
                                            self.error(format!("String.{member} expects an int index, found '{a_ty}'"), a.span());
                                        }
                                    }
                                }
                                return Type::String;
                            }
                            "charAt" => {
                                if args.len() != 1 {
                                    self.error("String.charAt(index) expects 1 argument", *span);
                                } else {
                                    let a_ty = self.check_expression(&args[0]);
                                    if a_ty != Type::Int {
                                        self.error(format!("String.charAt expects an int index, found '{a_ty}'"), args[0].span());
                                    }
                                }
                                return Type::String;
                            }
                            "charCodeAt" => {
                                if args.len() != 1 {
                                    self.error(
                                        "String.charCodeAt(index) expects 1 argument",
                                        *span,
                                    );
                                } else {
                                    let a_ty = self.check_expression(&args[0]);
                                    if a_ty != Type::Int {
                                        self.error(format!("String.charCodeAt expects an int index, found '{a_ty}'"), args[0].span());
                                    }
                                }
                                return Type::Int;
                            }
                            "byteLength" => {
                                if !args.is_empty() {
                                    self.error("String.byteLength() takes no arguments", *span);
                                }
                                return Type::Int;
                            }
                            "replace" => {
                                if args.len() != 2 {
                                    self.error(
                                        "String.replace(target, replacement) expects 2 arguments",
                                        *span,
                                    );
                                } else {
                                    for a in args {
                                        let a_ty = self.check_expression(a);
                                        if !a_ty.is_assignable_to(&Type::String)
                                            && a_ty != Type::Unknown
                                        {
                                            self.error(format!("String.replace expects string arguments, found '{a_ty}'"), a.span());
                                        }
                                    }
                                }
                                return Type::String;
                            }
                            "split" => {
                                if args.len() != 1 {
                                    self.error("String.split(delimiter) expects 1 argument", *span);
                                } else {
                                    let a_ty = self.check_expression(&args[0]);
                                    if !a_ty.is_assignable_to(&Type::String)
                                        && a_ty != Type::Unknown
                                    {
                                        self.error(format!("String.split expects string delimiter, found '{a_ty}'"), args[0].span());
                                    }
                                }
                                return Type::Array(Box::new(Type::String));
                            }
                            "toInt" => {
                                if !args.is_empty() {
                                    self.error("String.toInt() expects 0 arguments", *span);
                                }
                                return Type::Int;
                            }
                            _ => {
                                self.error(
                                    format!("No method named '{member}' found on type 'string'"),
                                    *m_span,
                                );
                                return Type::Unknown;
                            }
                        }
                    }

                    if let Type::Array(elem_ty) = &obj_ty {
                        match member.as_str() {
                            "push" => {
                                if args.len() != 1 {
                                    self.error("Array.push(val) expects 1 argument", *span);
                                } else {
                                    let value_ty = self.check_expression(&args[0]);
                                    if !self.array_element_type_accepts(&value_ty, elem_ty) {
                                        self.error(
                                                format!("Array.push value type '{value_ty}' does not match element type '{elem_ty}'"),
                                                args[0].span(),
                                            );
                                    }
                                }
                                return Type::Int;
                            }
                            "get" => {
                                if args.len() != 1 {
                                    self.error("Array.get(index) expects 1 argument", *span);
                                } else {
                                    let index_ty = self.check_expression(&args[0]);
                                    if index_ty != Type::Int {
                                        self.error(
                                                format!("Array.get expects an int index, found '{index_ty}'"),
                                                args[0].span(),
                                            );
                                    }
                                }
                                return (**elem_ty).clone();
                            }
                            "getOrNull" => {
                                if args.len() != 1 {
                                    self.error("Array.getOrNull(index) expects 1 argument", *span);
                                } else {
                                    let index_ty = self.check_expression(&args[0]);
                                    if index_ty != Type::Int {
                                        self.error(
                                                format!("Array.getOrNull expects an int index, found '{index_ty}'"),
                                                args[0].span(),
                                            );
                                    }
                                }
                                return (**elem_ty).clone().into_nullable();
                            }
                            "firstOrNull" | "lastOrNull" => {
                                if !args.is_empty() {
                                    self.error(
                                        format!("Array.{member}() expects 0 arguments"),
                                        *span,
                                    );
                                }
                                return (**elem_ty).clone().into_nullable();
                            }
                            "length" | "len" => {
                                if !args.is_empty() {
                                    self.error("Array.length() expects 0 arguments", *span);
                                }
                                return Type::Int;
                            }
                            "isEmpty" => {
                                if !args.is_empty() {
                                    self.error("Array.isEmpty() expects 0 arguments", *span);
                                }
                                return Type::Bool;
                            }
                            "join" => {
                                if args.len() != 1 {
                                    self.error("Array.join(separator) expects 1 argument", *span);
                                } else {
                                    let a_ty = self.check_expression(&args[0]);
                                    if a_ty != Type::String {
                                        self.error(
                                                format!("Array.join expects a string separator, found '{a_ty}'"),
                                                args[0].span(),
                                            );
                                    }
                                }
                                if elem_ty.as_ref() != &Type::String {
                                    self.error(
                                            format!("Array.join requires string elements, found '{elem_ty}[]'"),
                                            *span,
                                        );
                                }
                                return Type::String;
                            }
                            "map" => {
                                if args.len() != 1 {
                                    self.error("Array.map(fn) expects 1 argument", *span);
                                    return Type::Array(Box::new(Type::Unknown));
                                }
                                let expected_params = [(**elem_ty).clone()];
                                let fn_ty =
                                    self.check_array_callback(&args[0], &expected_params, "map");
                                let ret_elem = match fn_ty {
                                    Type::Function {
                                        params,
                                        return_type,
                                    } => {
                                        if params.len() != 1 {
                                            self.error(
                                                    format!(
                                                        "Array.map callback expects 1 parameter, found {}",
                                                        params.len()
                                                    ),
                                                    args[0].span(),
                                                );
                                        } else if !elem_ty.is_assignable_to(&params[0]) {
                                            self.error(
                                                    format!(
                                                        "Array.map callback parameter type '{}' does not accept element type '{elem_ty}'",
                                                        params[0]
                                                    ),
                                                    args[0].span(),
                                                );
                                        }
                                        if *return_type == Type::Void {
                                            self.error(
                                                "Array.map callback must return a non-void value",
                                                args[0].span(),
                                            );
                                            Type::Unknown
                                        } else {
                                            *return_type
                                        }
                                    }
                                    _ => Type::Unknown,
                                };
                                return Type::Array(Box::new(ret_elem));
                            }
                            "filter" => {
                                if args.len() != 1 {
                                    self.error("Array.filter(predicate) expects 1 argument", *span);
                                } else {
                                    let expected_params = [(**elem_ty).clone()];
                                    let fn_ty = self.check_array_callback(
                                        &args[0],
                                        &expected_params,
                                        "filter",
                                    );
                                    if let Type::Function {
                                        params,
                                        return_type,
                                    } = fn_ty
                                    {
                                        if params.len() != 1 {
                                            self.error(
                                                    format!(
                                                        "Array.filter callback expects 1 parameter, found {}",
                                                        params.len()
                                                    ),
                                                    args[0].span(),
                                                );
                                        } else if !elem_ty.is_assignable_to(&params[0]) {
                                            self.error(
                                                    format!(
                                                        "Array.filter callback parameter type '{}' does not accept element type '{elem_ty}'",
                                                        params[0]
                                                    ),
                                                    args[0].span(),
                                                );
                                        }
                                        if *return_type != Type::Bool
                                            && *return_type != Type::Unknown
                                        {
                                            self.error(
                                                    format!(
                                                        "Array.filter predicate must return bool, found '{return_type}'"
                                                    ),
                                                    args[0].span(),
                                                );
                                        }
                                    }
                                }
                                return Type::Array((*elem_ty).clone());
                            }
                            "reduce" => {
                                if args.len() != 2 {
                                    self.error(
                                        "Array.reduce(reducer, initial) expects 2 arguments",
                                        *span,
                                    );
                                    return Type::Unknown;
                                }
                                let init_ty = self.check_expression(&args[1]);
                                let expected_params = [init_ty.clone(), (**elem_ty).clone()];
                                let fn_ty =
                                    self.check_array_callback(&args[0], &expected_params, "reduce");
                                if let Type::Function {
                                    params,
                                    return_type,
                                } = fn_ty
                                {
                                    if params.len() != 2 {
                                        self.error(
                                                format!(
                                                    "Array.reduce callback expects 2 parameters (acc, elem), found {}",
                                                    params.len()
                                                ),
                                                args[0].span(),
                                            );
                                    } else {
                                        if !init_ty.is_assignable_to(&params[0]) {
                                            self.error(
                                                    format!(
                                                        "Array.reduce accumulator parameter '{}' does not match initial type '{init_ty}'",
                                                        params[0]
                                                    ),
                                                    args[0].span(),
                                                );
                                        }
                                        if !elem_ty.is_assignable_to(&params[1]) {
                                            self.error(
                                                    format!(
                                                        "Array.reduce element parameter '{}' does not accept element type '{elem_ty}'",
                                                        params[1]
                                                    ),
                                                    args[0].span(),
                                                );
                                        }
                                    }
                                    if !return_type.is_assignable_to(&init_ty) {
                                        self.error(
                                                format!(
                                                    "Array.reduce callback return type '{return_type}' does not match accumulator type '{init_ty}'"
                                                ),
                                                args[0].span(),
                                            );
                                    }
                                }
                                return init_ty;
                            }
                            "forEach" => {
                                if args.len() != 1 {
                                    self.error("Array.forEach(fn) expects 1 argument", *span);
                                } else {
                                    let expected_params = [(**elem_ty).clone()];
                                    let fn_ty = self.check_array_callback(
                                        &args[0],
                                        &expected_params,
                                        "forEach",
                                    );
                                    if let Type::Function { params, .. } = fn_ty {
                                        if params.len() != 1 {
                                            self.error(
                                                    format!(
                                                        "Array.forEach callback expects 1 parameter, found {}",
                                                        params.len()
                                                    ),
                                                    args[0].span(),
                                                );
                                        } else if !elem_ty.is_assignable_to(&params[0]) {
                                            self.error(
                                                    format!(
                                                        "Array.forEach callback parameter type '{}' does not accept element type '{elem_ty}'",
                                                        params[0]
                                                    ),
                                                    args[0].span(),
                                                );
                                        }
                                    }
                                }
                                return Type::Void;
                            }
                            _ => {
                                self.error(
                                    format!("No method named '{member}' found on array"),
                                    *m_span,
                                );
                                return Type::Unknown;
                            }
                        }
                    }

                    if let Type::GenericInstance(cls_name, generic_args) = &obj_ty {
                        if cls_name == "Map" {
                            if generic_args.first() != Some(&Type::String) {
                                self.error(
                                        "Map keys must have type string because native maps store string keys",
                                        *span,
                                    );
                            }
                            match member.as_str() {
                                "set" => {
                                    if args.len() != 2 {
                                        self.error(
                                            "Map.set(key, value) expects 2 arguments",
                                            *span,
                                        );
                                    } else {
                                        let k_ty = self.check_expression(&args[0]);
                                        let v_ty = self.check_expression(&args[1]);
                                        let exp_k = generic_args.first().unwrap_or(&Type::String);
                                        let exp_v = generic_args.get(1).unwrap_or(&Type::Unknown);
                                        if k_ty != Type::String || exp_k != &Type::String {
                                            self.error(
                                                format!(
                                                    "Map.set requires a string key, found '{k_ty}'"
                                                ),
                                                args[0].span(),
                                            );
                                        }
                                        if !v_ty.is_assignable_to(exp_v) {
                                            self.error(format!("Map.set value type '{v_ty}' does not match expected '{exp_v}'"), args[1].span());
                                        }
                                    }
                                    return Type::Void;
                                }
                                "get" => {
                                    if args.len() != 1 {
                                        self.error("Map.get(key) expects 1 argument", *span);
                                    } else {
                                        let k_ty = self.check_expression(&args[0]);
                                        let exp_k = generic_args.first().unwrap_or(&Type::String);
                                        if k_ty != Type::String || exp_k != &Type::String {
                                            self.error(
                                                format!(
                                                    "Map.get requires a string key, found '{k_ty}'"
                                                ),
                                                args[0].span(),
                                            );
                                        }
                                    }
                                    return generic_args.get(1).cloned().unwrap_or(Type::Unknown);
                                }
                                "getOrNull" => {
                                    if args.len() != 1 {
                                        self.error("Map.getOrNull(key) expects 1 argument", *span);
                                    } else {
                                        let k_ty = self.check_expression(&args[0]);
                                        let exp_k = generic_args.first().unwrap_or(&Type::String);
                                        if k_ty != Type::String || exp_k != &Type::String {
                                            self.error(format!("Map.getOrNull requires a string key, found '{k_ty}'"), args[0].span());
                                        }
                                    }
                                    return generic_args
                                        .get(1)
                                        .cloned()
                                        .unwrap_or(Type::Any)
                                        .into_nullable();
                                }
                                "has" => {
                                    if args.len() != 1 {
                                        self.error("Map.has(key) expects 1 argument", *span);
                                    } else {
                                        let k_ty = self.check_expression(&args[0]);
                                        if k_ty != Type::String {
                                            self.error(
                                                format!(
                                                    "Map.has requires a string key, found '{k_ty}'"
                                                ),
                                                args[0].span(),
                                            );
                                        }
                                    }
                                    return Type::Bool;
                                }
                                "remove" | "delete" => {
                                    if args.len() != 1 {
                                        self.error("Map.remove(key) expects 1 argument", *span);
                                    } else {
                                        let k_ty = self.check_expression(&args[0]);
                                        if k_ty != Type::String {
                                            self.error(format!("Map.{member} requires a string key, found '{k_ty}'"), args[0].span());
                                        }
                                    }
                                    return Type::Bool;
                                }
                                "len" | "size" => {
                                    if !args.is_empty() {
                                        self.error("Map.len() expects 0 arguments", *span);
                                    }
                                    return Type::Int;
                                }
                                "keys" => {
                                    if !args.is_empty() {
                                        self.error("Map.keys() expects 0 arguments", *span);
                                    }
                                    let k_ty =
                                        generic_args.first().cloned().unwrap_or(Type::String);
                                    return Type::Array(Box::new(k_ty));
                                }
                                "values" => {
                                    if !args.is_empty() {
                                        self.error("Map.values() expects 0 arguments", *span);
                                    }
                                    let v_ty =
                                        generic_args.get(1).cloned().unwrap_or(Type::Unknown);
                                    return Type::Array(Box::new(v_ty));
                                }
                                "clear" => {
                                    if !args.is_empty() {
                                        self.error("Map.clear() expects 0 arguments", *span);
                                    }
                                    return Type::Void;
                                }
                                _ => {
                                    self.error(
                                        format!("No method named '{member}' found on Map"),
                                        *m_span,
                                    );
                                    return Type::Unknown;
                                }
                            }
                        }

                        if cls_name == "Task"
                            && (member == "await" || member == "join" || member == "wait")
                        {
                            if !args.is_empty() {
                                self.error(format!("Task.{member}() expects 0 arguments"), *span);
                            }
                            return generic_args.first().cloned().unwrap_or(Type::Unknown);
                        }

                        if let Some(en) = self.symbols.enums.get(cls_name).cloned() {
                            return self.check_enum_instance_method_call(
                                &en,
                                generic_args,
                                member,
                                args,
                                *m_span,
                                *span,
                            );
                        }

                        if let Some(cls) = self.symbols.classes.get(cls_name).cloned() {
                            if let Some(m) = cls.methods.get(member) {
                                self.check_member_visibility(cls_name, member, m.is_public, *span);
                                if m.is_static {
                                    for a in args {
                                        self.check_expression(a);
                                    }
                                    self.error(
                                            format!(
                                                "Cannot call static method '{member}' on an instance of '{cls_name}'; call '{cls_name}.{member}(...)' instead"
                                            ),
                                            *m_span,
                                        );
                                    return Type::Unknown;
                                }
                                let mut mapping = HashMap::new();
                                for (p, a) in cls.generic_params.iter().zip(generic_args.iter()) {
                                    mapping.insert(p.clone(), a.clone());
                                }
                                if m.params.len() != args.len() {
                                    self.error(
                                            format!("Method '{}' on class '{}' expects {} arguments, but got {}", member, cls_name, m.params.len(), args.len()),
                                            *span,
                                        );
                                    for a in args {
                                        self.check_expression(a);
                                    }
                                } else {
                                    let mut arg_types = Vec::with_capacity(args.len());
                                    for (arg_expr, (_, param_ty)) in args.iter().zip(&m.params) {
                                        let arg_ty = self.check_expression(arg_expr);
                                        arg_types.push(arg_ty.clone());
                                        if !m.generic_params.is_empty() {
                                            let pre_sub =
                                                substitute_type_mapping(param_ty, &mapping);
                                            if let Err(msg) = unify_generic_type(
                                                &pre_sub,
                                                &arg_ty,
                                                &m.generic_params,
                                                &mut mapping,
                                            ) {
                                                self.error(msg, arg_expr.span());
                                            }
                                        }
                                    }
                                    for ((arg_expr, arg_ty), (_, param_ty)) in
                                        args.iter().zip(arg_types.iter()).zip(&m.params)
                                    {
                                        let exp_ty = substitute_type_mapping(param_ty, &mapping);
                                        if !matches!(exp_ty, Type::GenericParam(_))
                                            && !self.is_assignable(arg_ty, &exp_ty)
                                        {
                                            self.emit_assign_error(
                                                arg_ty,
                                                &exp_ty,
                                                "Method argument type mismatch",
                                                arg_expr.span(),
                                            );
                                        }
                                    }
                                }
                                return substitute_type_mapping(&m.return_type, &mapping);
                            } else if let Some(field) = cls.fields.get(member) {
                                self.check_member_visibility(
                                    cls_name,
                                    member,
                                    field.is_public,
                                    *span,
                                );
                                let mut mapping = HashMap::new();
                                for (p, a) in cls.generic_params.iter().zip(generic_args.iter()) {
                                    mapping.insert(p.clone(), a.clone());
                                }
                                let field_ty = substitute_type_mapping(&field.ty, &mapping);
                                match &field_ty {
                                    Type::Function {
                                        params,
                                        return_type,
                                    } => {
                                        if params.len() != args.len() {
                                            self.error(
                                                    format!(
                                                        "Callable field '{cls_name}.{member}' expects {} argument(s), but got {}",
                                                        params.len(),
                                                        args.len()
                                                    ),
                                                    *span,
                                                );
                                            for a in args {
                                                self.check_expression(a);
                                            }
                                        } else {
                                            for (arg_expr, param_ty) in
                                                args.iter().zip(params.iter())
                                            {
                                                let arg_ty = self.check_expression(arg_expr);
                                                if !self.is_assignable(&arg_ty, param_ty) {
                                                    self.error(
                                                            format!("Argument type '{arg_ty}' does not match parameter type '{param_ty}'"),
                                                            arg_expr.span(),
                                                        );
                                                }
                                            }
                                        }
                                        return *return_type.clone();
                                    }
                                    Type::Unknown => {
                                        for a in args {
                                            self.check_expression(a);
                                        }
                                        return Type::Unknown;
                                    }
                                    other => {
                                        for a in args {
                                            self.check_expression(a);
                                        }
                                        self.error(
                                                format!(
                                                    "Cannot call non-callable field '{member}' of type '{other}' on class '{cls_name}'"
                                                ),
                                                *m_span,
                                            );
                                        return Type::Unknown;
                                    }
                                }
                            } else {
                                self.error(
                                    format!(
                                        "No method named '{member}' found on class '{cls_name}'"
                                    ),
                                    *m_span,
                                );
                                return Type::Unknown;
                            }
                        }
                    }

                    if let Type::Class(cls_name) = &obj_ty {
                        if cls_name == "Map" {
                            match member.as_str() {
                                "set" => {
                                    if args.len() != 2 {
                                        self.error(
                                            "Map.set(key, value) expects 2 arguments",
                                            *span,
                                        );
                                    } else {
                                        let key_ty = self.check_expression(&args[0]);
                                        if key_ty != Type::String {
                                            self.error(format!("Map.set requires a string key, found '{key_ty}'"), args[0].span());
                                        }
                                        self.check_expression(&args[1]);
                                    }
                                    return Type::Void;
                                }
                                "get" => {
                                    if args.len() != 1 {
                                        self.error("Map.get(key) expects 1 argument", *span);
                                    } else {
                                        let key_ty = self.check_expression(&args[0]);
                                        if key_ty != Type::String {
                                            self.error(format!("Map.get requires a string key, found '{key_ty}'"), args[0].span());
                                        }
                                    }
                                    return Type::Unknown;
                                }
                                "getOrNull" => {
                                    if args.len() != 1 {
                                        self.error("Map.getOrNull(key) expects 1 argument", *span);
                                    } else {
                                        let key_ty = self.check_expression(&args[0]);
                                        if key_ty != Type::String {
                                            self.error(format!("Map.getOrNull requires a string key, found '{key_ty}'"), args[0].span());
                                        }
                                    }
                                    return Type::Nullable(Box::new(Type::Any));
                                }
                                "has" => {
                                    if args.len() != 1 {
                                        self.error("Map.has(key) expects 1 argument", *span);
                                    } else {
                                        let key_ty = self.check_expression(&args[0]);
                                        if key_ty != Type::String {
                                            self.error(format!("Map.has requires a string key, found '{key_ty}'"), args[0].span());
                                        }
                                    }
                                    return Type::Bool;
                                }
                                "remove" | "delete" => {
                                    if args.len() != 1 {
                                        self.error("Map.remove(key) expects 1 argument", *span);
                                    } else {
                                        let key_ty = self.check_expression(&args[0]);
                                        if key_ty != Type::String {
                                            self.error(format!("Map.{member} requires a string key, found '{key_ty}'"), args[0].span());
                                        }
                                    }
                                    return Type::Bool;
                                }
                                "len" | "size" => {
                                    if !args.is_empty() {
                                        self.error("Map.len() expects 0 arguments", *span);
                                    }
                                    return Type::Int;
                                }
                                "keys" => {
                                    if !args.is_empty() {
                                        self.error("Map.keys() expects 0 arguments", *span);
                                    }
                                    return Type::Array(Box::new(Type::String));
                                }
                                "values" => {
                                    if !args.is_empty() {
                                        self.error("Map.values() expects 0 arguments", *span);
                                    }
                                    return Type::Array(Box::new(Type::Unknown));
                                }
                                "clear" => {
                                    if !args.is_empty() {
                                        self.error("Map.clear() expects 0 arguments", *span);
                                    }
                                    return Type::Void;
                                }
                                _ => {
                                    self.error(
                                        format!("No method named '{member}' found on Map"),
                                        *m_span,
                                    );
                                    return Type::Unknown;
                                }
                            }
                        }

                        if cls_name == "Task"
                            && (member == "await" || member == "join" || member == "wait")
                        {
                            if !args.is_empty() {
                                self.error(format!("Task.{member}() expects 0 arguments"), *span);
                            }
                            return Type::Unknown;
                        }

                        if let Some(cls) = self.symbols.classes.get(cls_name).cloned() {
                            if let Some(m) = cls.methods.get(member) {
                                self.check_member_visibility(cls_name, member, m.is_public, *span);
                                if m.is_static {
                                    for a in args {
                                        self.check_expression(a);
                                    }
                                    self.error(
                                            format!(
                                                "Cannot call static method '{member}' on an instance of '{cls_name}'; call '{cls_name}.{member}(...)' instead"
                                            ),
                                            *m_span,
                                        );
                                    return Type::Unknown;
                                }
                                if cls_name == "ThreadPool" && member == "submit" {
                                    if args.is_empty() || args.len() > 2 {
                                        self.error(
                                                format!("Method 'submit' on class 'ThreadPool' expects 1 or 2 arguments, but got {}", args.len()),
                                                *span,
                                            );
                                        for a in args {
                                            self.check_expression(a);
                                        }
                                        return m.return_type.clone();
                                    }
                                    let cb_ty = self.check_expression(&args[0]);
                                    if args.len() == 2 {
                                        self.check_expression(&args[1]);
                                    }
                                    return match cb_ty {
                                        Type::Function { return_type, .. } => {
                                            Type::GenericInstance(
                                                "Task".to_string(),
                                                vec![*return_type],
                                            )
                                        }
                                        Type::Unknown => m.return_type.clone(),
                                        other => {
                                            self.error(
                                                    format!("First argument to 'ThreadPool.submit' must be a function or lambda, found '{other}'"),
                                                    args[0].span(),
                                                );
                                            m.return_type.clone()
                                        }
                                    };
                                }
                                if cls_name == "ThreadPool" && member == "trySubmit" {
                                    if args.is_empty() || args.len() > 2 {
                                        self.error(
                                                format!("Method 'trySubmit' on class 'ThreadPool' expects 1 or 2 arguments, but got {}", args.len()),
                                                *span,
                                            );
                                        for a in args {
                                            self.check_expression(a);
                                        }
                                        return Type::Bool;
                                    }
                                    let cb_ty = self.check_expression(&args[0]);
                                    if args.len() == 2 {
                                        self.check_expression(&args[1]);
                                    }
                                    if !matches!(cb_ty, Type::Function { .. } | Type::Unknown) {
                                        self.error(
                                                format!("First argument to 'ThreadPool.trySubmit' must be a function or lambda, found '{cb_ty}'"),
                                                args[0].span(),
                                            );
                                    }
                                    return Type::Bool;
                                }
                                if cls_name == "TcpStream" && member == "read" {
                                    if args.len() > 1 {
                                        self.error(
                                                format!("Method 'read' on class 'TcpStream' expects 0 or 1 argument, but got {}", args.len()),
                                                *span,
                                            );
                                    }
                                    for a in args {
                                        let a_ty = self.check_expression(a);
                                        if !a_ty.is_assignable_to(&Type::Int)
                                            && a_ty != Type::Unknown
                                        {
                                            self.error(format!("TcpStream.read max_len must be an int, found '{a_ty}'"), a.span());
                                        }
                                    }
                                    return Type::String;
                                }
                                if cls_name == "Arena" && member == "alloc" {
                                    if args.len() != 1 {
                                        self.error(
                                                format!("Method 'alloc' on class 'Arena' expects 1 argument, but got {}", args.len()),
                                                *span,
                                            );
                                        for a in args {
                                            self.check_expression(a);
                                        }
                                        return Type::Unknown;
                                    }
                                    let arg_ty = self.check_expression(&args[0]);
                                    return arg_ty;
                                }
                                if cls_name == "Route" && cls.fields.contains_key("middlewaresList")
                                {
                                    if member == "with" {
                                        if args.is_empty() {
                                            self.error("Route.with requires at least 1 middleware argument", *span);
                                        }
                                        for a in args {
                                            self.check_expression(a);
                                        }
                                        return Type::Class("Route".to_string());
                                    }
                                    if member == "response" {
                                        if args.is_empty() || args.len() > 3 {
                                            self.error(format!("Route.response expects 1, 2, or 3 arguments, got {}", args.len()), *span);
                                        }
                                        for a in args {
                                            self.check_expression(a);
                                        }
                                        return Type::Class("Route".to_string());
                                    }
                                    if member == "request" || member == "body" {
                                        if args.len() != 1 {
                                            self.error(
                                                format!("Route.{member} expects 1 argument"),
                                                *span,
                                            );
                                        } else {
                                            self.check_expression(&args[0]);
                                        }
                                        return Type::Class("Route".to_string());
                                    }
                                    if member == "tag"
                                        || member == "summary"
                                        || member == "description"
                                    {
                                        if args.len() != 1 {
                                            self.error(
                                                format!("Route.{member} expects 1 argument"),
                                                *span,
                                            );
                                        } else {
                                            let a_ty = self.check_expression(&args[0]);
                                            if !a_ty.is_assignable_to(&Type::String)
                                                && a_ty != Type::Unknown
                                            {
                                                self.error(
                                                    format!(
                                                        "Route.{member} expects a string argument"
                                                    ),
                                                    args[0].span(),
                                                );
                                            }
                                        }
                                        return Type::Class("Route".to_string());
                                    }
                                }
                                let mut raw_builtin_mapping = HashMap::new();
                                if !cls.generic_params.is_empty()
                                    && matches!(cls_name.as_str(), "Channel" | "Task" | "Map")
                                {
                                    for gp in &cls.generic_params {
                                        raw_builtin_mapping.insert(gp.clone(), Type::Any);
                                    }
                                }
                                if m.params.len() != args.len() {
                                    self.error(
                                            format!("Method '{}' on class '{}' expects {} arguments, but got {}", member, cls_name, m.params.len(), args.len()),
                                            *span,
                                        );
                                    for a in args {
                                        self.check_expression(a);
                                    }
                                } else {
                                    let mut arg_types = Vec::with_capacity(args.len());
                                    for (arg_expr, (_, param_ty)) in args.iter().zip(&m.params) {
                                        let arg_ty = self.check_expression(arg_expr);
                                        arg_types.push(arg_ty.clone());
                                        if !m.generic_params.is_empty() {
                                            let pre_sub = substitute_type_mapping(
                                                param_ty,
                                                &raw_builtin_mapping,
                                            );
                                            if let Err(msg) = unify_generic_type(
                                                &pre_sub,
                                                &arg_ty,
                                                &m.generic_params,
                                                &mut raw_builtin_mapping,
                                            ) {
                                                self.error(msg, arg_expr.span());
                                            }
                                        }
                                    }
                                    for ((arg_expr, arg_ty), (_, param_ty)) in
                                        args.iter().zip(arg_types.iter()).zip(&m.params)
                                    {
                                        let expected_ty = if raw_builtin_mapping.is_empty() {
                                            param_ty.clone()
                                        } else {
                                            substitute_type_mapping(param_ty, &raw_builtin_mapping)
                                        };
                                        if !matches!(expected_ty, Type::GenericParam(_))
                                            && !self.is_assignable(arg_ty, &expected_ty)
                                        {
                                            self.emit_assign_error(
                                                arg_ty,
                                                &expected_ty,
                                                "Method argument type mismatch",
                                                arg_expr.span(),
                                            );
                                        }
                                    }
                                }
                                return if raw_builtin_mapping.is_empty() {
                                    m.return_type.clone()
                                } else {
                                    substitute_type_mapping(&m.return_type, &raw_builtin_mapping)
                                };
                            } else if let Some(field) = cls.fields.get(member) {
                                self.check_member_visibility(
                                    cls_name,
                                    member,
                                    field.is_public,
                                    *span,
                                );
                                match &field.ty {
                                    Type::Function {
                                        params,
                                        return_type,
                                    } => {
                                        if params.len() != args.len() {
                                            self.error(
                                                    format!(
                                                        "Callable field '{cls_name}.{member}' expects {} argument(s), but got {}",
                                                        params.len(),
                                                        args.len()
                                                    ),
                                                    *span,
                                                );
                                            for a in args {
                                                self.check_expression(a);
                                            }
                                        } else {
                                            for (arg_expr, param_ty) in
                                                args.iter().zip(params.iter())
                                            {
                                                let arg_ty = self.check_expression(arg_expr);
                                                if !self.is_assignable(&arg_ty, param_ty) {
                                                    self.error(
                                                            format!("Argument type '{arg_ty}' does not match parameter type '{param_ty}'"),
                                                            arg_expr.span(),
                                                        );
                                                }
                                            }
                                        }
                                        return *return_type.clone();
                                    }
                                    Type::Unknown => {
                                        for a in args {
                                            self.check_expression(a);
                                        }
                                        return Type::Unknown;
                                    }
                                    other => {
                                        for a in args {
                                            self.check_expression(a);
                                        }
                                        self.error(
                                                format!(
                                                    "Cannot call non-callable field '{member}' of type '{other}' on class '{cls_name}'"
                                                ),
                                                *m_span,
                                            );
                                        return Type::Unknown;
                                    }
                                }
                            } else {
                                self.error(
                                    format!(
                                        "No method named '{member}' found on class '{cls_name}'"
                                    ),
                                    *m_span,
                                );
                                return Type::Unknown;
                            }
                        }
                    }

                    if let Type::Enum(en_name) = &obj_ty {
                        if let Some(en) = self.symbols.enums.get(en_name).cloned() {
                            return self.check_enum_instance_method_call(
                                &en,
                                &[],
                                member,
                                args,
                                *m_span,
                                *span,
                            );
                        }
                    }

                    if let Type::Interface(iface_name) = &obj_ty {
                        if let Some(iface) = self.symbols.interfaces.get(iface_name).cloned() {
                            if let Some(m) = iface.methods.get(member) {
                                let mut mapping = HashMap::new();
                                if m.params.len() != args.len() {
                                    self.error(
                                            format!(
                                                "Interface method '{iface_name}.{member}' expects {} arguments, but got {}",
                                                m.params.len(),
                                                args.len()
                                            ),
                                            *span,
                                        );
                                    for a in args {
                                        self.check_expression(a);
                                    }
                                } else {
                                    let mut arg_types = Vec::with_capacity(args.len());
                                    for (arg_expr, (_, param_ty)) in args.iter().zip(&m.params) {
                                        let arg_ty = self.check_expression(arg_expr);
                                        arg_types.push(arg_ty.clone());
                                        if !m.generic_params.is_empty() {
                                            if let Err(msg) = unify_generic_type(
                                                param_ty,
                                                &arg_ty,
                                                &m.generic_params,
                                                &mut mapping,
                                            ) {
                                                self.error(msg, arg_expr.span());
                                            }
                                        }
                                    }
                                    for ((arg_expr, arg_ty), (_, param_ty)) in
                                        args.iter().zip(arg_types.iter()).zip(&m.params)
                                    {
                                        let expected_ty =
                                            substitute_type_mapping(param_ty, &mapping);
                                        if !matches!(expected_ty, Type::GenericParam(_))
                                            && !self.is_assignable(arg_ty, &expected_ty)
                                        {
                                            self.error(
                                                    format!("Argument type '{arg_ty}' does not match interface parameter type '{expected_ty}'"),
                                                    arg_expr.span(),
                                                );
                                        }
                                    }
                                }
                                return substitute_type_mapping(&m.return_type, &mapping);
                            } else {
                                self.error(
                                        format!(
                                            "No method named '{member}' found on interface '{iface_name}'"
                                        ),
                                        *m_span,
                                    );
                                return Type::Unknown;
                            }
                        }
                    }

                    if obj_ty == Type::Unknown {
                        for a in args {
                            self.check_expression(a);
                        }
                        return Type::Unknown;
                    }
                    self.error(
                        format!("Cannot invoke method '{member}' on non-class type '{obj_ty}'"),
                        *span,
                    );
                    Type::Unknown
                }
                Expr::Super(s_span) => {
                    if self.current_method_is_static {
                        self.error(
                            "'super(...)' cannot be called inside a static method",
                            *s_span,
                        );
                        return Type::Void;
                    }
                    if let Some(cls_name) = self.current_class.clone() {
                        if let Some(parent_name) = self
                            .symbols
                            .classes
                            .get(&cls_name)
                            .and_then(|c| c.extends.clone())
                        {
                            if let Some(parent_cls) =
                                self.symbols.classes.get(&parent_name).cloned()
                            {
                                if let Some(ctor) = &parent_cls.constructor {
                                    if ctor.params.len() != args.len() {
                                        self.error(
                                                format!(
                                                    "Parent constructor '{parent_name}' expects {} arguments, but got {}",
                                                    ctor.params.len(),
                                                    args.len()
                                                ),
                                                *span,
                                            );
                                        for a in args {
                                            self.check_expression(a);
                                        }
                                    } else {
                                        for (arg_expr, (_, param_ty)) in
                                            args.iter().zip(&ctor.params)
                                        {
                                            let arg_ty = self.check_expression(arg_expr);
                                            if !self.is_assignable(&arg_ty, param_ty) {
                                                self.error(
                                                        format!("Parent constructor argument type '{arg_ty}' does not match parameter type '{param_ty}'"),
                                                        arg_expr.span(),
                                                    );
                                            }
                                        }
                                    }
                                } else if !args.is_empty() {
                                    self.error(
                                            format!(
                                                "Parent class '{parent_name}' has no constructor taking {} arguments",
                                                args.len()
                                            ),
                                            *span,
                                        );
                                }
                                return Type::Void;
                            }
                        }
                        self.error(
                                format!("Class '{cls_name}' does not extend a parent class for 'super(...)'"),
                                *s_span,
                            );
                    } else {
                        self.error(
                            "'super(...)' can only be called inside a subclass constructor",
                            *s_span,
                        );
                    }
                    Type::Void
                }
                _ => {
                    self.error("Invalid call expression", *span);
                    Type::Unknown
                }
            }
        }
    }

    #[inline(never)]
    fn check_expr_tail(&mut self, expr: &Expr) -> Type {
        match expr {
            Expr::MemberAccess {
                object,
                member,
                span,
            } => {
                // Static field access on class name or unit enum variant (`Enum.Variant` / `ns.Enum.Variant`)
                if let Some((root_name, type_name)) = Self::extract_dotted_ident_chain(object) {
                    if self.symbols.lookup_var(&root_name).is_none() {
                        if let Some(en) = self.symbols.enums.get(&type_name).cloned() {
                            return self.check_enum_unit_variant(&en, None, member, *span);
                        }
                        if let Some(cls) = self.symbols.classes.get(&type_name).cloned() {
                            if let Some(field) = cls.fields.get(member) {
                                self.check_member_visibility(
                                    &type_name,
                                    member,
                                    field.is_public,
                                    *span,
                                );
                                if !field.is_static {
                                    self.error(
                                        format!(
                                            "Cannot access instance field '{member}' on class '{type_name}' without an instance"
                                        ),
                                        *span,
                                    );
                                    return Type::Unknown;
                                }
                                return field.ty.clone();
                            } else {
                                self.error(
                                    format!(
                                        "No static field '{member}' found on class '{type_name}'"
                                    ),
                                    *span,
                                );
                                return Type::Unknown;
                            }
                        }
                    }
                }
                let obj_ty = self.check_expression(object);
                if matches!(obj_ty, Type::Nullable(_)) {
                    self.error_coded(
                        "NULL-003",
                        format!(
                            "Cannot access member '{member}' directly on nullable type '{obj_ty}'; use '?.{member}', '??', or narrow with '!= null'"
                        ),
                        *span,
                    );
                    return Type::Unknown;
                }
                if (member == "length" || member == "len")
                    && matches!(obj_ty, Type::Array(_) | Type::String)
                {
                    return Type::Int;
                }
                if let Type::Class(cls_name) = &obj_ty {
                    if cls_name == "Map" && (member == "len" || member == "size") {
                        return Type::Int;
                    }
                    if let Some(cls) = self.symbols.classes.get(cls_name) {
                        if let Some(field) = cls.fields.get(member).cloned() {
                            self.check_member_visibility(cls_name, member, field.is_public, *span);
                            return field.ty.clone();
                        } else {
                            self.error(
                                format!("Field '{member}' not found on class '{cls_name}'"),
                                *span,
                            );
                            return Type::Unknown;
                        }
                    }
                }
                if let Type::GenericInstance(cls_name, gen_args) = &obj_ty {
                    if cls_name == "Map" && (member == "len" || member == "size") {
                        return Type::Int;
                    }
                    if let Some(cls) = self.symbols.classes.get(cls_name).cloned() {
                        if let Some(field) = cls.fields.get(member).cloned() {
                            self.check_member_visibility(cls_name, member, field.is_public, *span);
                            let mut mapping = HashMap::new();
                            for (p, a) in cls.generic_params.iter().zip(gen_args.iter()) {
                                mapping.insert(p.clone(), a.clone());
                            }
                            return substitute_type_mapping(&field.ty, &mapping);
                        } else {
                            self.error(
                                format!("Field '{member}' not found on class '{cls_name}'"),
                                *span,
                            );
                            return Type::Unknown;
                        }
                    }
                }
                if obj_ty == Type::Unknown {
                    return Type::Unknown;
                }
                self.error(
                    format!("Cannot access property '{member}' on non-class type '{obj_ty}'"),
                    *span,
                );
                Type::Unknown
            }
            Expr::GenericMember {
                base,
                generic_args,
                member,
                span,
            } => {
                let gen_types: Vec<Type> = generic_args
                    .iter()
                    .map(|t| {
                        let resolved = self.resolve_type(t);
                        self.validate_type(&resolved, t.span);
                        resolved
                    })
                    .collect();
                if let Some(en) = self.symbols.enums.get(base).cloned() {
                    self.check_enum_unit_variant(&en, Some(&gen_types), member, *span)
                } else {
                    self.error(
                        format!("Undefined generic enum '{base}' for member '.{member}'"),
                        *span,
                    );
                    Type::Unknown
                }
            }
            Expr::SafeMemberAccess {
                object,
                member,
                span,
            } => {
                let obj_ty = self.check_expression(object);
                if obj_ty == Type::Null {
                    return Type::Null;
                }
                if obj_ty == Type::Unknown {
                    return Type::Unknown;
                }
                let base_ty = obj_ty.unwrap_nullable().clone();
                let synth_name = "\0safe_recv";
                self.symbols.enter_scope();
                let _ = self.symbols.define_var(VariableSymbol {
                    name: synth_name.to_string(),
                    ty: base_ty,
                    is_const: true,
                    span: *span,
                });
                let res = self.check_expression(&Expr::MemberAccess {
                    object: Box::new(Expr::Variable(synth_name.to_string(), object.span())),
                    member: member.clone(),
                    span: *span,
                });
                self.symbols.exit_scope();
                res.into_nullable()
            }
            Expr::SafeCall {
                object,
                member,
                args,
                span,
            } => {
                let obj_ty = self.check_expression(object);
                if obj_ty == Type::Null {
                    for a in args {
                        self.check_expression(a);
                    }
                    return Type::Null;
                }
                if obj_ty == Type::Unknown {
                    for a in args {
                        self.check_expression(a);
                    }
                    return Type::Unknown;
                }
                let base_ty = obj_ty.unwrap_nullable().clone();
                let synth_name = "\0safe_recv";
                self.symbols.enter_scope();
                let _ = self.symbols.define_var(VariableSymbol {
                    name: synth_name.to_string(),
                    ty: base_ty,
                    is_const: true,
                    span: *span,
                });
                let res = self.check_expression(&Expr::Call {
                    callee: Box::new(Expr::MemberAccess {
                        object: Box::new(Expr::Variable(synth_name.to_string(), object.span())),
                        member: member.clone(),
                        span: *span,
                    }),
                    args: args.clone(),
                    span: *span,
                });
                self.symbols.exit_scope();
                if res == Type::Void {
                    Type::Void
                } else {
                    res.into_nullable()
                }
            }
            Expr::SafeIndex { array, index, span } => {
                let arr_ty = self.check_expression(array);
                if arr_ty == Type::Null {
                    self.check_expression(index);
                    return Type::Null;
                }
                if arr_ty == Type::Unknown {
                    self.check_expression(index);
                    return Type::Unknown;
                }
                let base_ty = arr_ty.unwrap_nullable().clone();
                let synth_name = "\0safe_recv";
                self.symbols.enter_scope();
                let _ = self.symbols.define_var(VariableSymbol {
                    name: synth_name.to_string(),
                    ty: base_ty,
                    is_const: true,
                    span: *span,
                });
                let res = self.check_expression(&Expr::Index {
                    array: Box::new(Expr::Variable(synth_name.to_string(), array.span())),
                    index: index.clone(),
                    span: *span,
                });
                self.symbols.exit_scope();
                res.into_nullable()
            }
            Expr::NullCoalesce { left, right, span } => {
                let lhs_ty = self.check_expression(left);
                let rhs_hint = match &lhs_ty {
                    Type::Nullable(inner) => Some((**inner).clone()),
                    Type::Null | Type::Unknown => self.expected_type.clone(),
                    other => Some(other.clone()),
                };
                let rhs_ty = self.check_expression_with_expected(right, rhs_hint);
                if lhs_ty == Type::Null || lhs_ty == Type::Unknown {
                    return rhs_ty;
                }
                let lhs_inner = lhs_ty.unwrap_nullable().clone();
                if rhs_ty == Type::Never {
                    return lhs_inner;
                }
                if rhs_ty == Type::Null {
                    return lhs_inner.into_nullable();
                }
                if rhs_ty == Type::Unknown {
                    return lhs_inner;
                }
                if let Type::Nullable(rhs_inner) = &rhs_ty {
                    if let Some(unified) = self.unify_types(&lhs_inner, rhs_inner) {
                        return unified.into_nullable();
                    }
                    self.error(
                        format!(
                            "Incompatible types for '??': left is '{lhs_ty}', right is '{rhs_ty}'"
                        ),
                        *span,
                    );
                    return lhs_inner.into_nullable();
                }
                if let Some(unified) = self.unify_types(&lhs_inner, &rhs_ty) {
                    unified
                } else {
                    self.error(
                        format!(
                            "Incompatible types for '??': left is '{lhs_ty}', right is '{rhs_ty}'"
                        ),
                        *span,
                    );
                    lhs_inner
                }
            }
            Expr::NonNullAssert { expr: inner, span } => {
                let inner_ty = self.check_expression(inner);
                match inner_ty {
                    Type::Nullable(t) => *t,
                    Type::Null => {
                        self.error_coded(
                            "NULL-003",
                            "Non-null assertion '!' on literal 'null' will always throw NullReferenceError",
                            *span,
                        );
                        Type::Unknown
                    }
                    other => other,
                }
            }
            Expr::Match {
                scrutinee,
                arms,
                span,
            } => self.check_match(scrutinee, arms, *span, true),
            Expr::New {
                class_name,
                generic_args,
                args,
                span,
            } => {
                let gen_types: Vec<Type> =
                    generic_args.iter().map(|t| self.resolve_type(t)).collect();
                if class_name == "Map" {
                    if !gen_types.is_empty() {
                        if gen_types.first() != Some(&Type::String) {
                            self.error(
                                "Map keys must have type string because native maps store string keys",
                                *span,
                            );
                        }
                        return Type::GenericInstance("Map".to_string(), gen_types);
                    } else {
                        return Type::Class("Map".to_string());
                    }
                }
                if class_name == "Channel" {
                    if args.len() > 1 {
                        self.error(
                            format!(
                                "Constructor for 'Channel' expects 0 or 1 argument, but got {}",
                                args.len()
                            ),
                            *span,
                        );
                    } else if !args.is_empty() {
                        let arg_ty = self.check_expression(&args[0]);
                        if !arg_ty.is_assignable_to(&Type::Int) {
                            self.error(
                                format!(
                                    "Constructor argument for 'Channel' must be an int, found '{arg_ty}'"
                                ),
                                args[0].span(),
                            );
                        }
                    }
                    if !gen_types.is_empty() {
                        return Type::GenericInstance("Channel".to_string(), gen_types);
                    } else {
                        return Type::Class("Channel".to_string());
                    }
                }
                if class_name == "ThreadPool" {
                    if args.len() > 1 {
                        self.error(
                            format!(
                                "Constructor for 'ThreadPool' expects 0 or 1 argument, but got {}",
                                args.len()
                            ),
                            *span,
                        );
                    } else if !args.is_empty() {
                        let arg_ty = self.check_expression(&args[0]);
                        if !arg_ty.is_assignable_to(&Type::Int) {
                            self.error(format!("Constructor argument for 'ThreadPool' must be an int, found '{arg_ty}'"), args[0].span());
                        }
                    }
                    return Type::Class("ThreadPool".to_string());
                }
                if class_name == "Mutex" {
                    if !args.is_empty() {
                        self.error(
                            format!(
                                "Constructor for 'Mutex' expects 0 arguments, but got {}",
                                args.len()
                            ),
                            *span,
                        );
                    }
                    return Type::Class("Mutex".to_string());
                }
                if class_name == "IoPoller" {
                    if !args.is_empty() {
                        self.error(
                            format!(
                                "Constructor for 'IoPoller' expects 0 arguments, but got {}",
                                args.len()
                            ),
                            *span,
                        );
                    }
                    return Type::Class("IoPoller".to_string());
                }
                if class_name == "AtomicInt" {
                    if args.len() > 1 {
                        self.error(
                            format!(
                                "Constructor for 'AtomicInt' expects 0 or 1 argument, but got {}",
                                args.len()
                            ),
                            *span,
                        );
                    } else if !args.is_empty() {
                        let arg_ty = self.check_expression(&args[0]);
                        if !arg_ty.is_assignable_to(&Type::Int) {
                            self.error(
                                format!("Constructor argument for 'AtomicInt' must be an int, found '{arg_ty}'"),
                                args[0].span(),
                            );
                        }
                    }
                    return Type::Class("AtomicInt".to_string());
                }
                if class_name == "Arena" {
                    if args.len() > 1 {
                        self.error(
                            format!(
                                "Constructor for 'Arena' expects 0 or 1 argument, but got {}",
                                args.len()
                            ),
                            *span,
                        );
                    } else if !args.is_empty() {
                        let arg_ty = self.check_expression(&args[0]);
                        if !arg_ty.is_assignable_to(&Type::Int) {
                            self.error(format!("Constructor argument for 'Arena' capacity must be an int, found '{arg_ty}'"), args[0].span());
                        }
                    }
                    return Type::Class("Arena".to_string());
                }
                if let Some(cls) = self.symbols.classes.get(class_name).cloned() {
                    if !cls.generic_params.is_empty() && gen_types.len() != cls.generic_params.len()
                    {
                        self.error(
                            format!(
                                "Generic class '{}' expects {} type argument(s), found {}",
                                class_name,
                                cls.generic_params.len(),
                                gen_types.len()
                            ),
                            *span,
                        );
                    }
                    let mut mapping = HashMap::new();
                    for (p, a) in cls.generic_params.iter().zip(gen_types.iter()) {
                        mapping.insert(p.clone(), a.clone());
                    }
                    if let Some(ctor) = &cls.constructor {
                        if ctor.params.len() != args.len() {
                            self.error(
                                format!(
                                    "Constructor for '{}' expects {} arguments, but got {}",
                                    class_name,
                                    ctor.params.len(),
                                    args.len()
                                ),
                                *span,
                            );
                        } else {
                            for (arg_expr, (_, param_ty)) in args.iter().zip(&ctor.params) {
                                let exp_ty = substitute_type_mapping(param_ty, &mapping);
                                let arg_ty = self
                                    .check_expression_with_expected(arg_expr, Some(exp_ty.clone()));
                                if !self.is_assignable(&arg_ty, &exp_ty) {
                                    self.emit_assign_error(
                                        &arg_ty,
                                        &exp_ty,
                                        "Constructor argument type mismatch",
                                        arg_expr.span(),
                                    );
                                }
                            }
                        }
                    } else if !args.is_empty() {
                        self.error(
                            format!(
                                "Class '{}' has no constructor taking {} arguments",
                                class_name,
                                args.len()
                            ),
                            *span,
                        );
                    }
                    if !gen_types.is_empty() {
                        Type::GenericInstance(class_name.clone(), gen_types)
                    } else {
                        Type::Class(class_name.clone())
                    }
                } else {
                    self.error(
                        format!("Cannot instantiate undefined class '{class_name}'"),
                        *span,
                    );
                    Type::Unknown
                }
            }
            Expr::ArrayLit { elements, span: _ } => {
                let expected_elem =
                    self.expected_type
                        .as_ref()
                        .and_then(|t| match t.unwrap_nullable() {
                            Type::Array(inner) => Some((**inner).clone()),
                            _ => None,
                        });
                if elements.is_empty() {
                    Type::Array(Box::new(expected_elem.unwrap_or(Type::Unknown)))
                } else if let Some(exp_elem) = expected_elem {
                    for elem in elements {
                        let ty = self.check_expression_with_expected(elem, Some(exp_elem.clone()));
                        if !self.is_assignable(&ty, &exp_elem) {
                            self.emit_assign_error(
                                &ty,
                                &exp_elem,
                                "Array element type mismatch",
                                elem.span(),
                            );
                        }
                    }
                    Type::Array(Box::new(exp_elem))
                } else {
                    let mut elem_ty = self.check_expression(&elements[0]);
                    for elem in &elements[1..] {
                        let ty = self.check_expression(elem);
                        if let Some(unified) = self.unify_types(&elem_ty, &ty) {
                            elem_ty = unified;
                        } else {
                            self.error(
                                format!(
                                    "Array element type '{ty}' does not match expected '{elem_ty}'"
                                ),
                                elem.span(),
                            );
                        }
                    }
                    Type::Array(Box::new(elem_ty))
                }
            }
            Expr::Index { array, index, span } => {
                let arr_ty = self.check_expression(array);
                let idx_ty = self.check_expression(index);
                if matches!(arr_ty, Type::Nullable(_)) {
                    self.error_coded(
                        "NULL-003",
                        format!(
                            "Cannot index directly into nullable type '{arr_ty}'; use '?[index]' or narrow with '!= null'"
                        ),
                        *span,
                    );
                    return Type::Unknown;
                }
                if let Type::GenericInstance(ref name, ref args) = arr_ty {
                    if name == "Map" {
                        let exp_k = args.first().unwrap_or(&Type::String);
                        if exp_k != &Type::String || idx_ty != Type::String {
                            self.error(
                                format!("Map index key must be string, found '{idx_ty}'"),
                                index.span(),
                            );
                        }
                        return args.get(1).cloned().unwrap_or(Type::Unknown);
                    }
                }
                if let Type::Class(ref name) = arr_ty {
                    if name == "Map" {
                        if idx_ty != Type::String {
                            self.error(
                                format!("Map index key must be string, found '{idx_ty}'"),
                                index.span(),
                            );
                        }
                        return Type::Unknown;
                    }
                }
                if matches!(idx_ty, Type::Nullable(_)) {
                    self.error_coded(
                        "NULL-003",
                        format!("Array index cannot be nullable '{idx_ty}'; narrow or coalesce with '??'"),
                        index.span(),
                    );
                } else if idx_ty != Type::Int {
                    self.error(
                        format!("Array index must be 'int', found '{idx_ty}'"),
                        index.span(),
                    );
                }
                match arr_ty {
                    Type::Array(elem_ty) => *elem_ty,
                    Type::String => Type::String,
                    Type::Unknown => Type::Unknown,
                    _ => {
                        self.error(format!("Cannot index non-array type '{arr_ty}'"), *span);
                        Type::Unknown
                    }
                }
            }
            Expr::Lambda {
                params,
                body_expr,
                body_block,
                span,
            } => self.check_lambda_expr(
                params,
                body_expr.as_deref(),
                body_block.as_ref(),
                *span,
                None,
            ),
            Expr::Await { expr, .. } => {
                let inner_ty = self.check_expression(expr);
                if matches!(inner_ty, Type::Nullable(_)) {
                    self.error_coded(
                        "NULL-003",
                        format!(
                            "Cannot 'await' nullable '{inner_ty}'; narrow with '!= null' first"
                        ),
                        expr.span(),
                    );
                    return Type::Unknown;
                }
                match inner_ty {
                    Type::GenericInstance(ref name, ref args)
                        if name == "Task" && !args.is_empty() =>
                    {
                        args[0].clone()
                    }
                    Type::Class(ref name) if name == "Task" => Type::Any,
                    Type::Unknown => Type::Unknown,
                    other => {
                        self.error(
                            format!("'await' expression expects a Task, but found '{other}'"),
                            expr.span(),
                        );
                        Type::Unknown
                    }
                }
            }
            _ => unreachable!(),
        }
    }
    fn check_lambda_expr(
        &mut self,
        params: &[Param],
        body_expr: Option<&Expr>,
        body_block: Option<&Block>,
        span: Span,
        expected_params: Option<&[Type]>,
    ) -> Type {
        // Sound closure capture: non-const outer narrowings cannot cross into a closure
        // because outer variables may be reassigned before/during closure execution.
        let saved_narrowed = std::mem::take(&mut self.narrowed_vars);
        for (k, v) in &saved_narrowed {
            if self.symbols.lookup_var(k).is_some_and(|var| var.is_const) {
                self.narrowed_vars.insert(k.clone(), v.clone());
            }
        }
        let mut lambda_assigned = HashSet::new();
        if let Some(block) = body_block {
            collect_assigned_vars_in_block(block, &mut lambda_assigned);
        }

        self.symbols.enter_scope();
        let mut param_types = Vec::new();
        for (idx, p) in params.iter().enumerate() {
            let is_inferred_any = p.ty.name == "any"
                && !p.ty.is_array
                && !p.ty.is_nullable
                && p.ty.postfix_mods.is_empty()
                && p.ty.generic_args.is_empty();
            let ty = if is_inferred_any {
                expected_params
                    .and_then(|exp| exp.get(idx).cloned())
                    .unwrap_or(Type::Unknown)
            } else {
                let resolved = self.resolve_type(&p.ty);
                self.validate_type(&resolved, p.ty.span);
                resolved
            };
            self.narrowed_vars.remove(&p.name);
            let _ = self.symbols.define_var(crate::symbols::VariableSymbol {
                name: p.name.clone(),
                ty: ty.clone(),
                is_const: false,
                span: p.span,
            });
            param_types.push(ty);
        }
        let ret_type = if let Some(body) = body_expr {
            self.check_expression(body)
        } else if let Some(block) = body_block {
            let prev_ret = self.current_return_type.take();
            let prev_catch_depth = std::mem::replace(&mut self.catch_depth, 0);
            self.current_return_type = Some(Type::Unknown);
            self.lambda_returns.push(Vec::new());
            self.check_block(block);
            self.catch_depth = prev_catch_depth;
            let recorded = self.lambda_returns.pop().unwrap_or_default();
            self.current_return_type = prev_ret;

            if recorded.is_empty() || recorded.iter().all(|(t, _)| *t == Type::Void) {
                Type::Void
            } else {
                let first_non_void = recorded
                    .iter()
                    .find(|(t, _)| *t != Type::Void)
                    .map(|(t, _)| t.clone())
                    .unwrap_or(Type::Void);
                for (rt, rspan) in &recorded {
                    if *rt == Type::Void {
                        self.error(
                            "Lambda block mixes void and value return statements",
                            *rspan,
                        );
                    } else if !self.is_assignable(rt, &first_non_void) {
                        self.error(
                            format!(
                                "Lambda return type '{rt}' is incompatible with '{first_non_void}'"
                            ),
                            *rspan,
                        );
                    }
                }
                if first_non_void != Type::Void
                    && first_non_void != Type::Unknown
                    && !block_cannot_fall_through(block)
                {
                    self.error(
                        "Non-void lambda block can reach the end without returning a value",
                        span,
                    );
                }
                first_non_void
            }
        } else {
            Type::Void
        };
        self.symbols.exit_scope();
        self.narrowed_vars = saved_narrowed;
        for mutated in lambda_assigned {
            self.narrowed_vars.remove(&mutated);
        }
        Type::Function {
            params: param_types,
            return_type: Box::new(ret_type),
        }
    }

    fn extract_null_narrowings(
        &self,
        cond: &Expr,
    ) -> (HashMap<String, Type>, HashMap<String, Type>) {
        match cond {
            Expr::Unary {
                op: UnaryOp::Not,
                expr,
                ..
            } => {
                let (t, e) = self.extract_null_narrowings(expr);
                (e, t)
            }
            Expr::Binary {
                op: BinaryOp::NotEqual,
                left,
                right,
                ..
            } => {
                let mut then_map = HashMap::new();
                let var_name = match (left.as_ref(), right.as_ref()) {
                    (Expr::Variable(n, _), Expr::Null(_))
                    | (Expr::Null(_), Expr::Variable(n, _)) => Some(n.as_str()),
                    _ => None,
                };
                if let Some(name) = var_name {
                    if let Some(Type::Nullable(inner)) = self.lookup_var_type(name) {
                        then_map.insert(name.to_string(), *inner);
                    }
                }
                (then_map, HashMap::new())
            }
            Expr::Binary {
                op: BinaryOp::EqualEqual,
                left,
                right,
                ..
            } => {
                let mut else_map = HashMap::new();
                let var_name = match (left.as_ref(), right.as_ref()) {
                    (Expr::Variable(n, _), Expr::Null(_))
                    | (Expr::Null(_), Expr::Variable(n, _)) => Some(n.as_str()),
                    _ => None,
                };
                if let Some(name) = var_name {
                    if let Some(Type::Nullable(inner)) = self.lookup_var_type(name) {
                        else_map.insert(name.to_string(), *inner);
                    }
                }
                (HashMap::new(), else_map)
            }
            Expr::Binary {
                op: BinaryOp::And,
                left,
                right,
                ..
            } => {
                let (mut lt, _) = self.extract_null_narrowings(left);
                let (rt, _) = self.extract_null_narrowings(right);
                lt.extend(rt);
                (lt, HashMap::new())
            }
            Expr::Binary {
                op: BinaryOp::Or,
                left,
                right,
                ..
            } => {
                let (_, mut le) = self.extract_null_narrowings(left);
                let (_, re) = self.extract_null_narrowings(right);
                le.extend(re);
                (HashMap::new(), le)
            }
            _ => (HashMap::new(), HashMap::new()),
        }
    }

    fn expected_enum_generic_args(&self, enum_name: &str) -> Option<Vec<Type>> {
        let exp = self.expected_type.as_ref()?;
        match exp.unwrap_nullable() {
            Type::GenericInstance(name, args) if name == enum_name => Some(args.clone()),
            _ => None,
        }
    }

    fn check_enum_unit_variant(
        &mut self,
        en: &EnumSymbol,
        explicit_gen_args: Option<&[Type]>,
        variant_name: &str,
        span: Span,
    ) -> Type {
        let Some(variant) = en.variants.iter().find(|v| v.name == variant_name) else {
            self.error(
                format!("Enum '{}' has no variant named '{variant_name}'", en.name),
                span,
            );
            return Type::Unknown;
        };
        if !variant.fields.is_empty() {
            self.error(
                format!(
                    "Enum variant '{}.{variant_name}' requires {} payload argument(s)",
                    en.name,
                    variant.fields.len()
                ),
                span,
            );
            return Type::Unknown;
        }
        if en.generic_params.is_empty() {
            if let Some(ga) = explicit_gen_args {
                if !ga.is_empty() {
                    self.error(
                        format!(
                            "Enum '{}' is not generic and takes no type arguments",
                            en.name
                        ),
                        span,
                    );
                }
            }
            return Type::Enum(en.name.clone());
        }
        let resolved_args = if let Some(ga) = explicit_gen_args {
            if ga.len() != en.generic_params.len() {
                self.error(
                    format!(
                        "Generic enum '{}' expects {} type argument(s), found {}",
                        en.name,
                        en.generic_params.len(),
                        ga.len()
                    ),
                    span,
                );
                return Type::Unknown;
            }
            ga.to_vec()
        } else if let Some(inferred) = self.expected_enum_generic_args(&en.name) {
            inferred
        } else {
            self.error(
                format!(
                    "Cannot infer generic type arguments for unit variant '{}.{variant_name}'; specify them explicitly (e.g. '{}<...>.{variant_name}')",
                    en.name, en.name
                ),
                span,
            );
            return Type::Unknown;
        };
        Type::GenericInstance(en.name.clone(), resolved_args)
    }

    fn check_enum_variant_call(
        &mut self,
        enum_name: &str,
        explicit_gen_args: Option<&[Type]>,
        member: &str,
        args: &[Expr],
        m_span: Span,
        span: Span,
    ) -> Type {
        let Some(en) = self.symbols.enums.get(enum_name).cloned() else {
            for a in args {
                self.check_expression(a);
            }
            self.error(format!("Undefined enum '{enum_name}'"), m_span);
            return Type::Unknown;
        };

        // Check static method on enum if member is not a variant
        if !en.variants.iter().any(|v| v.name == member) {
            if let Some(m) = en.methods.get(member) {
                self.check_member_visibility(enum_name, member, m.is_public, m_span);
                if !m.is_static {
                    for a in args {
                        self.check_expression(a);
                    }
                    self.error(
                        format!(
                            "Cannot invoke instance method '{member}' on enum '{enum_name}' without a value"
                        ),
                        m_span,
                    );
                    return Type::Unknown;
                }
                if m.params.len() != args.len() {
                    self.error(
                        format!(
                            "Static method '{enum_name}.{member}' expects {} argument(s), found {}",
                            m.params.len(),
                            args.len()
                        ),
                        span,
                    );
                    for a in args {
                        self.check_expression(a);
                    }
                } else {
                    for (arg_expr, (_, param_ty)) in args.iter().zip(&m.params) {
                        let arg_ty =
                            self.check_expression_with_expected(arg_expr, Some(param_ty.clone()));
                        if !self.is_assignable(&arg_ty, param_ty) {
                            self.emit_assign_error(
                                &arg_ty,
                                param_ty,
                                "Static method argument type mismatch",
                                arg_expr.span(),
                            );
                        }
                    }
                }
                return m.return_type.clone();
            }
            for a in args {
                self.check_expression(a);
            }
            self.error(
                format!("Enum '{enum_name}' has no variant or static method named '{member}'"),
                m_span,
            );
            return Type::Unknown;
        }

        let variant = en
            .variants
            .iter()
            .find(|v| v.name == member)
            .unwrap()
            .clone();
        if variant.fields.len() != args.len() {
            self.error(
                format!(
                    "Enum variant '{enum_name}.{member}' expects {} argument(s), found {}",
                    variant.fields.len(),
                    args.len()
                ),
                span,
            );
            for a in args {
                self.check_expression(a);
            }
            return if en.generic_params.is_empty() {
                Type::Enum(en.name)
            } else if let Some(ga) = explicit_gen_args {
                Type::GenericInstance(en.name, ga.to_vec())
            } else {
                Type::Unknown
            };
        }

        if en.generic_params.is_empty() {
            if let Some(ga) = explicit_gen_args {
                if !ga.is_empty() {
                    self.error(
                        format!("Enum '{enum_name}' is not generic and takes no type arguments"),
                        m_span,
                    );
                }
            }
            for (arg_expr, (_, field_ty)) in args.iter().zip(&variant.fields) {
                let arg_ty = self.check_expression_with_expected(arg_expr, Some(field_ty.clone()));
                if !self.is_assignable(&arg_ty, field_ty) {
                    self.emit_assign_error(
                        &arg_ty,
                        field_ty,
                        &format!("Enum variant '{enum_name}.{member}' payload type mismatch"),
                        arg_expr.span(),
                    );
                }
            }
            return Type::Enum(en.name);
        }

        // Generic enum variant constructor: use explicit `<T, E>`, or infer from args + expected_type
        let mut mapping: HashMap<String, Type> = HashMap::new();
        if let Some(ga) = explicit_gen_args {
            if ga.len() != en.generic_params.len() {
                self.error(
                    format!(
                        "Generic enum '{enum_name}' expects {} type argument(s), found {}",
                        en.generic_params.len(),
                        ga.len()
                    ),
                    m_span,
                );
                for a in args {
                    self.check_expression(a);
                }
                return Type::Unknown;
            }
            for (gp, ty) in en.generic_params.iter().zip(ga.iter()) {
                mapping.insert(gp.clone(), ty.clone());
            }
            for (arg_expr, (_, field_ty)) in args.iter().zip(&variant.fields) {
                let exp_ty = substitute_type_mapping(field_ty, &mapping);
                let arg_ty = self.check_expression_with_expected(arg_expr, Some(exp_ty.clone()));
                if !self.is_assignable(&arg_ty, &exp_ty) {
                    self.emit_assign_error(
                        &arg_ty,
                        &exp_ty,
                        &format!("Enum variant '{enum_name}.{member}' payload type mismatch"),
                        arg_expr.span(),
                    );
                }
            }
            return Type::GenericInstance(en.name, ga.to_vec());
        }

        // Seed from expected_type if available
        if let Some(exp_args) = self.expected_enum_generic_args(&en.name) {
            for (gp, ty) in en.generic_params.iter().zip(exp_args.iter()) {
                mapping.insert(gp.clone(), ty.clone());
            }
        }
        let mut arg_types = Vec::with_capacity(args.len());
        for (arg_expr, (_, field_ty)) in args.iter().zip(&variant.fields) {
            let hinted = substitute_type_mapping(field_ty, &mapping);
            let hint_opt = if matches!(hinted, Type::GenericParam(_)) {
                None
            } else {
                Some(hinted)
            };
            let arg_ty = self.check_expression_with_expected(arg_expr, hint_opt);
            arg_types.push(arg_ty.clone());
            if let Err(msg) =
                unify_generic_type(field_ty, &arg_ty, &en.generic_params, &mut mapping)
            {
                self.error(msg, arg_expr.span());
            }
        }
        let mut concrete_args = Vec::with_capacity(en.generic_params.len());
        let mut all_bound = true;
        for gp in &en.generic_params {
            if let Some(t) = mapping.get(gp) {
                concrete_args.push(t.clone());
            } else {
                all_bound = false;
                self.error(
                    format!(
                        "Cannot infer generic type parameter '{gp}' for '{enum_name}.{member}'; specify explicit type arguments like '{enum_name}<...>.{member}(...)'"
                    ),
                    span,
                );
                concrete_args.push(Type::Unknown);
            }
        }
        for ((arg_expr, arg_ty), (_, field_ty)) in
            args.iter().zip(arg_types.iter()).zip(&variant.fields)
        {
            let exp_ty = substitute_type_mapping(field_ty, &mapping);
            if !matches!(exp_ty, Type::GenericParam(_)) && !self.is_assignable(arg_ty, &exp_ty) {
                self.emit_assign_error(
                    arg_ty,
                    &exp_ty,
                    &format!("Enum variant '{enum_name}.{member}' payload type mismatch"),
                    arg_expr.span(),
                );
            }
        }
        if all_bound {
            Type::GenericInstance(en.name, concrete_args)
        } else {
            Type::Unknown
        }
    }

    fn check_enum_instance_method_call(
        &mut self,
        en: &EnumSymbol,
        gen_args: &[Type],
        member: &str,
        args: &[Expr],
        m_span: Span,
        span: Span,
    ) -> Type {
        if member == "toString" && !en.methods.contains_key("toString") {
            if !args.is_empty() {
                self.error(format!("{}.toString() expects 0 arguments", en.name), span);
            }
            return Type::String;
        }
        if let Some(m) = en.methods.get(member) {
            self.check_member_visibility(&en.name, member, m.is_public, span);
            if m.is_static {
                for a in args {
                    self.check_expression(a);
                }
                self.error(
                    format!(
                        "Cannot call static method '{member}' on an instance of enum '{}'; call '{}.{member}(...)' instead",
                        en.name, en.name
                    ),
                    m_span,
                );
                return Type::Unknown;
            }
            let mut mapping = HashMap::new();
            for (gp, ga) in en.generic_params.iter().zip(gen_args.iter()) {
                mapping.insert(gp.clone(), ga.clone());
            }
            if m.params.len() != args.len() {
                self.error(
                    format!(
                        "Method '{member}' on enum '{}' expects {} argument(s), found {}",
                        en.name,
                        m.params.len(),
                        args.len()
                    ),
                    span,
                );
                for a in args {
                    self.check_expression(a);
                }
            } else {
                for (arg_expr, (_, param_ty)) in args.iter().zip(&m.params) {
                    let exp_ty = substitute_type_mapping(param_ty, &mapping);
                    let arg_ty =
                        self.check_expression_with_expected(arg_expr, Some(exp_ty.clone()));
                    if !matches!(exp_ty, Type::GenericParam(_))
                        && !self.is_assignable(&arg_ty, &exp_ty)
                    {
                        self.emit_assign_error(
                            &arg_ty,
                            &exp_ty,
                            "Method argument type mismatch",
                            arg_expr.span(),
                        );
                    }
                }
            }
            substitute_type_mapping(&m.return_type, &mapping)
        } else {
            for a in args {
                self.check_expression(a);
            }
            self.error(
                format!("No method named '{member}' found on enum '{}'", en.name),
                m_span,
            );
            Type::Unknown
        }
    }

    fn check_match(
        &mut self,
        scrutinee: &Expr,
        arms: &[MatchArm],
        span: Span,
        is_expr: bool,
    ) -> Type {
        let scrut_ty = self.check_expression(scrutinee);

        // Extract enum info if scrutinee (or its unwrapped nullable inner) is an enum
        let base_scrut = scrut_ty.unwrap_nullable().clone();
        let scrut_enum_info: Option<(EnumSymbol, HashMap<String, Type>)> = match &base_scrut {
            Type::Enum(name) => self
                .symbols
                .enums
                .get(name)
                .cloned()
                .map(|en| (en, HashMap::new())),
            Type::GenericInstance(name, args) => self.symbols.enums.get(name).cloned().map(|en| {
                let mut map = HashMap::new();
                for (gp, ga) in en.generic_params.iter().zip(args.iter()) {
                    map.insert(gp.clone(), ga.clone());
                }
                (en, map)
            }),
            _ => None,
        };

        let mut catch_all_covered = false;
        let mut covered_null = false;
        let mut covered_non_null = false;
        let mut covered_true = false;
        let mut covered_false = false;
        let mut covered_variants: HashSet<String> = HashSet::new();
        let mut seen_int_lits: HashSet<i64> = HashSet::new();
        let mut seen_str_lits: HashSet<String> = HashSet::new();
        let mut unified_result: Option<Type> = None;

        for arm in arms {
            if catch_all_covered {
                self.error_coded(
                    "MATCH-002",
                    "Unreachable match arm: previous arms already cover all possible values",
                    arm.span,
                );
            }

            let is_guarded = arm.guard.is_some();
            let is_or_pattern = arm.patterns.len() > 1;
            let mut bindings_to_define: Vec<(String, Type, Span)> = Vec::new();
            let mut seen_binding_names: HashSet<String> = HashSet::new();

            for pat in &arm.patterns {
                match pat {
                    Pattern::Wildcard(_) => {
                        if !is_guarded {
                            catch_all_covered = true;
                        }
                    }
                    Pattern::Binding(name, sp) => {
                        if is_or_pattern {
                            self.error_coded(
                                "MATCH-003",
                                format!(
                                    "Variable binding '{name}' is not allowed inside '|' or-patterns; use '_' instead"
                                ),
                                *sp,
                            );
                        } else {
                            let bind_ty = if let Type::Nullable(inner) = &scrut_ty {
                                if covered_null {
                                    (**inner).clone()
                                } else {
                                    scrut_ty.clone()
                                }
                            } else {
                                scrut_ty.clone()
                            };
                            if seen_binding_names.insert(name.clone()) {
                                bindings_to_define.push((name.clone(), bind_ty, *sp));
                            }
                        }
                        if !is_guarded {
                            if matches!(scrut_ty, Type::Nullable(_)) && covered_null {
                                covered_non_null = true;
                                catch_all_covered = true;
                            } else {
                                catch_all_covered = true;
                            }
                        }
                    }
                    Pattern::Null(sp) => {
                        if !matches!(
                            scrut_ty,
                            Type::Nullable(_) | Type::Null | Type::Any | Type::Unknown
                        ) {
                            self.error_coded(
                                "MATCH-003",
                                format!(
                                    "Cannot match 'null' pattern against non-nullable type '{scrut_ty}'"
                                ),
                                *sp,
                            );
                        } else if !is_guarded {
                            if covered_null && !catch_all_covered {
                                self.error_coded(
                                    "MATCH-002",
                                    "Duplicate 'null' match arm is unreachable",
                                    *sp,
                                );
                            }
                            covered_null = true;
                            if scrut_ty == Type::Null {
                                catch_all_covered = true;
                            }
                        }
                    }
                    Pattern::BoolLit(b, sp) => {
                        if base_scrut != Type::Bool
                            && scrut_ty != Type::Any
                            && scrut_ty != Type::Unknown
                        {
                            self.error_coded(
                                "MATCH-003",
                                format!(
                                    "Boolean pattern '{b}' does not match scrutinee of type '{scrut_ty}'"
                                ),
                                *sp,
                            );
                        } else if !is_guarded {
                            let already = if *b { covered_true } else { covered_false };
                            if already && !catch_all_covered {
                                self.error_coded(
                                    "MATCH-002",
                                    format!("Duplicate boolean pattern '{b}' is unreachable"),
                                    *sp,
                                );
                            }
                            if *b {
                                covered_true = true;
                            } else {
                                covered_false = true;
                            }
                        }
                    }
                    Pattern::IntLit(v, sp) => {
                        if base_scrut != Type::Int
                            && scrut_ty != Type::Any
                            && scrut_ty != Type::Unknown
                        {
                            self.error_coded(
                                "MATCH-003",
                                format!(
                                    "Integer pattern '{v}' does not match scrutinee of type '{scrut_ty}'"
                                ),
                                *sp,
                            );
                        } else if !is_guarded && !seen_int_lits.insert(*v) && !catch_all_covered {
                            self.error_coded(
                                "MATCH-002",
                                format!("Duplicate integer pattern '{v}' is unreachable"),
                                *sp,
                            );
                        }
                    }
                    Pattern::StringLit(s, sp) => {
                        if base_scrut != Type::String
                            && scrut_ty != Type::Any
                            && scrut_ty != Type::Unknown
                        {
                            self.error_coded(
                                "MATCH-003",
                                format!(
                                    "String pattern \"{s}\" does not match scrutinee of type '{scrut_ty}'"
                                ),
                                *sp,
                            );
                        } else if !is_guarded
                            && !seen_str_lits.insert(s.clone())
                            && !catch_all_covered
                        {
                            self.error_coded(
                                "MATCH-002",
                                format!("Duplicate string pattern \"{s}\" is unreachable"),
                                *sp,
                            );
                        }
                    }
                    Pattern::EnumVariant {
                        enum_name,
                        generic_args,
                        variant,
                        bindings,
                        has_parens,
                        span: p_span,
                    } => {
                        let Some((ref en_sym, ref enum_map)) = scrut_enum_info else {
                            if scrut_ty != Type::Unknown {
                                self.error_coded(
                                    "MATCH-003",
                                    format!(
                                        "Enum pattern '{enum_name}.{variant}' cannot match scrutinee of type '{scrut_ty}'"
                                    ),
                                    *p_span,
                                );
                            }
                            continue;
                        };
                        if en_sym.name != *enum_name {
                            self.error_coded(
                                "MATCH-003",
                                format!(
                                    "Enum pattern '{enum_name}.{variant}' does not match scrutinee enum '{}'",
                                    en_sym.name
                                ),
                                *p_span,
                            );
                            continue;
                        }
                        if !generic_args.is_empty() {
                            if generic_args.len() != en_sym.generic_params.len() {
                                self.error_coded(
                                    "MATCH-003",
                                    format!(
                                        "Enum pattern '{enum_name}' expects {} generic argument(s), found {}",
                                        en_sym.generic_params.len(),
                                        generic_args.len()
                                    ),
                                    *p_span,
                                );
                            } else {
                                for (gp, g_ast) in
                                    en_sym.generic_params.iter().zip(generic_args.iter())
                                {
                                    let pat_g = self.resolve_type(g_ast);
                                    if let Some(scrut_g) = enum_map.get(gp) {
                                        if pat_g != *scrut_g && pat_g != Type::Unknown {
                                            self.error_coded(
                                                "MATCH-003",
                                                format!(
                                                    "Generic argument '{pat_g}' in pattern does not match scrutinee type argument '{scrut_g}'"
                                                ),
                                                g_ast.span,
                                            );
                                        }
                                    }
                                }
                            }
                        }

                        let Some(v_sym) = en_sym.variants.iter().find(|v| v.name == *variant)
                        else {
                            self.error_coded(
                                "MATCH-003",
                                format!("Enum '{}' has no variant named '{variant}'", en_sym.name),
                                *p_span,
                            );
                            continue;
                        };

                        if v_sym.fields.is_empty() {
                            if *has_parens && !bindings.is_empty() {
                                self.error_coded(
                                    "MATCH-003",
                                    format!(
                                        "Unit variant '{}.{variant}' takes no payload bindings",
                                        en_sym.name
                                    ),
                                    *p_span,
                                );
                            }
                        } else if bindings.len() != v_sym.fields.len() {
                            self.error_coded(
                                "MATCH-003",
                                format!(
                                    "Variant '{}.{variant}' has {} field(s), but pattern provides {} binding(s)",
                                    en_sym.name,
                                    v_sym.fields.len(),
                                    bindings.len()
                                ),
                                *p_span,
                            );
                        } else {
                            for (b, (_, f_ty)) in bindings.iter().zip(v_sym.fields.iter()) {
                                if let PatternBinding::Ident(b_name, b_span) = b {
                                    if is_or_pattern {
                                        self.error_coded(
                                            "MATCH-003",
                                            format!(
                                                "Payload binding '{b_name}' is not allowed inside '|' or-patterns; use '_' instead"
                                            ),
                                            *b_span,
                                        );
                                    } else if !seen_binding_names.insert(b_name.clone()) {
                                        self.error_coded(
                                            "MATCH-003",
                                            format!(
                                                "Duplicate pattern binding '{b_name}' in match arm"
                                            ),
                                            *b_span,
                                        );
                                    } else {
                                        let concrete = substitute_type_mapping(f_ty, enum_map);
                                        bindings_to_define.push((
                                            b_name.clone(),
                                            concrete,
                                            *b_span,
                                        ));
                                    }
                                }
                            }
                        }

                        if !is_guarded
                            && !covered_variants.insert(variant.clone())
                            && !catch_all_covered
                        {
                            self.error_coded(
                                "MATCH-002",
                                format!(
                                    "Duplicate variant pattern '{}.{variant}' is unreachable",
                                    en_sym.name
                                ),
                                *p_span,
                            );
                        }
                    }
                }
            }

            // Update catch_all_covered when a finite domain has just become fully covered
            if !catch_all_covered && !is_guarded {
                if let Some((ref en_sym, _)) = scrut_enum_info {
                    let all_variants = en_sym
                        .variants
                        .iter()
                        .all(|v| covered_variants.contains(&v.name));
                    if all_variants && (!scrut_ty.is_nullable() || covered_null) {
                        catch_all_covered = true;
                    }
                } else if base_scrut == Type::Bool
                    && covered_true
                    && covered_false
                    && (!scrut_ty.is_nullable() || covered_null)
                {
                    catch_all_covered = true;
                }
            }

            // Type-check guard and arm body with pattern bindings in scope
            let saved_narrowed = self.narrowed_vars.clone();
            self.symbols.enter_scope();
            for (b_name, b_ty, b_span) in bindings_to_define {
                self.narrowed_vars.remove(&b_name);
                let _ = self.symbols.define_var(VariableSymbol {
                    name: b_name,
                    ty: b_ty,
                    is_const: false,
                    span: b_span,
                });
            }

            if let Some(guard) = &arm.guard {
                let g_ty = self.check_expression(guard);
                if matches!(g_ty, Type::Nullable(_)) {
                    self.error_coded(
                        "NULL-003",
                        format!(
                            "Match guard cannot be nullable '{g_ty}'; narrow or coalesce with '??'"
                        ),
                        guard.span(),
                    );
                } else if g_ty != Type::Bool && g_ty != Type::Unknown {
                    self.error(
                        format!("Match guard must evaluate to 'bool', found '{g_ty}'"),
                        guard.span(),
                    );
                }
            }

            let arm_ty = match &arm.body {
                MatchArmBody::Expr(e) => {
                    let hint = if is_expr {
                        self.expected_type.clone()
                    } else {
                        None
                    };
                    self.check_expression_with_expected(e, hint)
                }
                MatchArmBody::Block {
                    stmts, tail_expr, ..
                } => {
                    for s in stmts {
                        self.check_statement(s);
                    }
                    if let Some(tail) = tail_expr {
                        let hint = if is_expr {
                            self.expected_type.clone()
                        } else {
                            None
                        };
                        self.check_expression_with_expected(tail, hint)
                    } else if stmts.iter().any(statement_cannot_fall_through_or_jump) {
                        Type::Never
                    } else {
                        Type::Void
                    }
                }
            };

            self.symbols.exit_scope();
            self.narrowed_vars = saved_narrowed;

            if is_expr {
                match &unified_result {
                    None => {
                        if arm_ty != Type::Never {
                            unified_result = Some(arm_ty);
                        }
                    }
                    Some(prev) => {
                        if let Some(u) = self.unify_types(prev, &arm_ty) {
                            unified_result = Some(u);
                        } else {
                            self.error_coded(
                                "MATCH-004",
                                format!(
                                    "Match arm produces type '{arm_ty}', which is incompatible with earlier arm type '{prev}'"
                                ),
                                arm.body.span(),
                            );
                        }
                    }
                }
            }
        }

        // [MATCH-001]: Exhaustiveness verification
        if !catch_all_covered && scrut_ty != Type::Unknown {
            if let Some((ref en_sym, _)) = scrut_enum_info {
                let mut missing: Vec<String> = Vec::new();
                if scrut_ty.is_nullable() && !covered_null {
                    missing.push("null".to_string());
                }
                if !covered_non_null {
                    for v in &en_sym.variants {
                        if !covered_variants.contains(&v.name) {
                            missing.push(format!("{}.{}", en_sym.name, v.name));
                        }
                    }
                }
                if !missing.is_empty() {
                    self.error_coded(
                        "MATCH-001",
                        format!(
                            "Non-exhaustive match on '{}'; missing case(s): {}",
                            scrut_ty,
                            missing.join(", ")
                        ),
                        span,
                    );
                }
            } else if base_scrut == Type::Bool {
                let mut missing = Vec::new();
                if scrut_ty.is_nullable() && !covered_null {
                    missing.push("null");
                }
                if !covered_non_null {
                    if !covered_true {
                        missing.push("true");
                    }
                    if !covered_false {
                        missing.push("false");
                    }
                }
                if !missing.is_empty() {
                    self.error_coded(
                        "MATCH-001",
                        format!(
                            "Non-exhaustive match on '{scrut_ty}'; missing case(s): {}",
                            missing.join(", ")
                        ),
                        span,
                    );
                }
            } else if scrut_ty.is_nullable() {
                let mut missing = Vec::new();
                if !covered_null {
                    missing.push("null");
                }
                if !covered_non_null {
                    missing.push("non-null binding (or '_')");
                }
                if !missing.is_empty() {
                    self.error_coded(
                        "MATCH-001",
                        format!(
                            "Non-exhaustive match on nullable '{scrut_ty}'; missing case(s): {}",
                            missing.join(", ")
                        ),
                        span,
                    );
                }
            } else {
                self.error_coded(
                    "MATCH-001",
                    format!(
                        "Non-exhaustive match on '{scrut_ty}'; add a wildcard '_' arm to handle remaining values"
                    ),
                    span,
                );
            }
        }

        if is_expr {
            unified_result.unwrap_or(if arms.is_empty() {
                Type::Void
            } else {
                Type::Never
            })
        } else {
            Type::Void
        }
    }

    fn check_array_callback(
        &mut self,
        cb_expr: &Expr,
        expected_params: &[Type],
        method_name: &str,
    ) -> Type {
        match cb_expr {
            Expr::Lambda {
                params,
                body_expr,
                body_block,
                span,
            } => self.check_lambda_expr(
                params,
                body_expr.as_deref(),
                body_block.as_ref(),
                *span,
                Some(expected_params),
            ),
            Expr::Variable(fn_name, fn_span) => {
                if let Some(func) = self.symbols.functions.get(fn_name).cloned() {
                    if func.generic_params.is_empty() {
                        Type::Function {
                            params: func.params.iter().map(|(_, t)| t.clone()).collect(),
                            return_type: Box::new(func.return_type),
                        }
                    } else {
                        let mut mapping = HashMap::new();
                        for ((_, param_ty), exp_ty) in
                            func.params.iter().zip(expected_params.iter())
                        {
                            if let Err(msg) = unify_generic_type(
                                param_ty,
                                exp_ty,
                                &func.generic_params,
                                &mut mapping,
                            ) {
                                self.error(msg, *fn_span);
                            }
                        }
                        for gp in &func.generic_params {
                            if !mapping.contains_key(gp) {
                                self.error(
                                    format!(
                                        "Cannot infer generic parameter '{gp}' for Array.{method_name} callback '{fn_name}'"
                                    ),
                                    *fn_span,
                                );
                            }
                        }
                        Type::Function {
                            params: func
                                .params
                                .iter()
                                .map(|(_, t)| substitute_type_mapping(t, &mapping))
                                .collect(),
                            return_type: Box::new(substitute_type_mapping(
                                &func.return_type,
                                &mapping,
                            )),
                        }
                    }
                } else {
                    self.error(
                        format!(
                            "Array.{method_name} requires a lambda or top-level function callback, found '{fn_name}'"
                        ),
                        *fn_span,
                    );
                    let _ = self.check_expression(cb_expr);
                    Type::Unknown
                }
            }
            other => {
                self.error(
                    format!("Array.{method_name} requires a lambda or top-level function callback"),
                    other.span(),
                );
                let _ = self.check_expression(other);
                Type::Unknown
            }
        }
    }
}

fn bind_generic_params(ty: &Type, generic_params: &[String]) -> Type {
    if generic_params.is_empty() {
        return ty.clone();
    }
    match ty {
        Type::Class(name) if generic_params.contains(name) => Type::GenericParam(name.clone()),
        Type::Nullable(inner) => {
            Type::Nullable(Box::new(bind_generic_params(inner, generic_params)))
        }
        Type::Array(elem) => Type::Array(Box::new(bind_generic_params(elem, generic_params))),
        Type::GenericInstance(name, args) => Type::GenericInstance(
            name.clone(),
            args.iter()
                .map(|a| bind_generic_params(a, generic_params))
                .collect(),
        ),
        Type::Function {
            params,
            return_type,
        } => Type::Function {
            params: params
                .iter()
                .map(|p| bind_generic_params(p, generic_params))
                .collect(),
            return_type: Box::new(bind_generic_params(return_type, generic_params)),
        },
        other => other.clone(),
    }
}

fn unify_generic_type(
    pattern: &Type,
    actual: &Type,
    generic_params: &[String],
    mapping: &mut HashMap<String, Type>,
) -> Result<(), String> {
    if *actual == Type::Unknown || *actual == Type::Never {
        return Ok(());
    }
    match pattern {
        Type::GenericParam(name) if generic_params.contains(name) => {
            if let Some(existing) = mapping.get(name) {
                if !actual.is_assignable_to(existing) || matches!(existing, Type::GenericParam(_)) {
                    return Err(format!(
                        "Conflicting types inferred for generic parameter '{name}': '{existing}' vs '{actual}'"
                    ));
                }
            } else if *actual != Type::Null {
                mapping.insert(name.clone(), actual.clone());
            }
            Ok(())
        }
        Type::Class(name) if generic_params.contains(name) => {
            if let Some(existing) = mapping.get(name) {
                if !actual.is_assignable_to(existing) {
                    return Err(format!(
                        "Conflicting types inferred for generic parameter '{name}': '{existing}' vs '{actual}'"
                    ));
                }
            } else if *actual != Type::Null {
                mapping.insert(name.clone(), actual.clone());
            }
            Ok(())
        }
        Type::Nullable(pat_inner) => match actual {
            Type::Nullable(act_inner) => {
                unify_generic_type(pat_inner, act_inner, generic_params, mapping)
            }
            Type::Null => Ok(()),
            other => unify_generic_type(pat_inner, other, generic_params, mapping),
        },
        Type::Array(pat_elem) => {
            if let Type::Array(act_elem) = actual {
                unify_generic_type(pat_elem, act_elem, generic_params, mapping)
            } else {
                Ok(())
            }
        }
        Type::GenericInstance(pat_name, pat_args) => {
            if let Type::GenericInstance(act_name, act_args) = actual {
                if pat_name == act_name && pat_args.len() == act_args.len() {
                    for (pa, aa) in pat_args.iter().zip(act_args.iter()) {
                        unify_generic_type(pa, aa, generic_params, mapping)?;
                    }
                }
            }
            Ok(())
        }
        Type::Function {
            params: p_params,
            return_type: p_ret,
        } => {
            if let Type::Function {
                params: a_params,
                return_type: a_ret,
            } = actual
            {
                if p_params.len() == a_params.len() {
                    for (pp, ap) in p_params.iter().zip(a_params.iter()) {
                        unify_generic_type(pp, ap, generic_params, mapping)?;
                    }
                    unify_generic_type(p_ret, a_ret, generic_params, mapping)?;
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn block_cannot_fall_through(block: &Block) -> bool {
    block.statements.iter().any(statement_cannot_fall_through)
}

fn match_arm_body_cannot_fall_through(body: &MatchArmBody) -> bool {
    match body {
        MatchArmBody::Expr(_) => false,
        MatchArmBody::Block {
            stmts, tail_expr, ..
        } => tail_expr.is_none() && stmts.iter().any(statement_cannot_fall_through),
    }
}

fn statement_cannot_fall_through(statement: &Stmt) -> bool {
    match statement {
        Stmt::Return { .. } | Stmt::Throw { .. } => true,
        Stmt::If {
            then_branch,
            else_branch: Some(else_branch),
            ..
        } => block_cannot_fall_through(then_branch) && block_cannot_fall_through(else_branch),
        Stmt::Match { arms, .. } => {
            !arms.is_empty()
                && arms
                    .iter()
                    .all(|arm| match_arm_body_cannot_fall_through(&arm.body))
        }
        Stmt::TryCatch {
            try_block,
            catches,
            finally_block,
            ..
        } => {
            if finally_block
                .as_ref()
                .is_some_and(block_cannot_fall_through)
            {
                true
            } else if !catches.is_empty() {
                block_cannot_fall_through(try_block)
                    && catches
                        .iter()
                        .all(|clause| block_cannot_fall_through(&clause.body))
            } else {
                block_cannot_fall_through(try_block)
            }
        }
        Stmt::VarDecl { .. }
        | Stmt::Assignment { .. }
        | Stmt::CompoundAssign { .. }
        | Stmt::Break { .. }
        | Stmt::Continue { .. }
        | Stmt::If { .. }
        | Stmt::While { .. }
        | Stmt::For { .. }
        | Stmt::ForIn { .. }
        | Stmt::Expr { .. } => false,
    }
}

/// Returns true if a block unconditionally exits the current sequential flow
/// (`return`, `throw`, `break`, or `continue`), used for early-exit smart narrowing.
fn block_cannot_fall_through_or_jump(block: &Block) -> bool {
    block
        .statements
        .iter()
        .any(statement_cannot_fall_through_or_jump)
}

fn statement_cannot_fall_through_or_jump(statement: &Stmt) -> bool {
    match statement {
        Stmt::Return { .. } | Stmt::Throw { .. } | Stmt::Break { .. } | Stmt::Continue { .. } => {
            true
        }
        Stmt::If {
            then_branch,
            else_branch: Some(else_branch),
            ..
        } => {
            block_cannot_fall_through_or_jump(then_branch)
                && block_cannot_fall_through_or_jump(else_branch)
        }
        Stmt::Match { arms, .. } => {
            !arms.is_empty()
                && arms.iter().all(|arm| match &arm.body {
                    MatchArmBody::Expr(_) => false,
                    MatchArmBody::Block {
                        stmts, tail_expr, ..
                    } => {
                        tail_expr.is_none()
                            && stmts.iter().any(statement_cannot_fall_through_or_jump)
                    }
                })
        }
        _ => statement_cannot_fall_through(statement),
    }
}

fn collect_assigned_vars_in_block(block: &Block, out: &mut HashSet<String>) {
    for stmt in &block.statements {
        collect_assigned_vars_in_stmt(stmt, out);
    }
}

fn collect_assigned_vars_in_stmt(stmt: &Stmt, out: &mut HashSet<String>) {
    match stmt {
        Stmt::Assignment { target, value, .. } | Stmt::CompoundAssign { target, value, .. } => {
            if let Expr::Variable(name, _) = target {
                out.insert(name.clone());
            }
            collect_assigned_vars_in_expr(value, out);
        }
        Stmt::VarDecl { init, .. } => collect_assigned_vars_in_expr(init, out),
        Stmt::If {
            condition,
            then_branch,
            else_branch,
            ..
        } => {
            collect_assigned_vars_in_expr(condition, out);
            collect_assigned_vars_in_block(then_branch, out);
            if let Some(eb) = else_branch {
                collect_assigned_vars_in_block(eb, out);
            }
        }
        Stmt::While {
            condition, body, ..
        } => {
            collect_assigned_vars_in_expr(condition, out);
            collect_assigned_vars_in_block(body, out);
        }
        Stmt::For {
            init,
            condition,
            update,
            body,
            ..
        } => {
            if let Some(i) = init {
                collect_assigned_vars_in_stmt(i, out);
            }
            if let Some(c) = condition {
                collect_assigned_vars_in_expr(c, out);
            }
            if let Some(u) = update {
                collect_assigned_vars_in_stmt(u, out);
            }
            collect_assigned_vars_in_block(body, out);
        }
        Stmt::ForIn { iterable, body, .. } => {
            collect_assigned_vars_in_expr(iterable, out);
            collect_assigned_vars_in_block(body, out);
        }
        Stmt::TryCatch {
            try_block,
            catches,
            finally_block,
            ..
        } => {
            collect_assigned_vars_in_block(try_block, out);
            for c in catches {
                collect_assigned_vars_in_block(&c.body, out);
            }
            if let Some(fb) = finally_block {
                collect_assigned_vars_in_block(fb, out);
            }
        }
        Stmt::Match {
            scrutinee, arms, ..
        } => {
            collect_assigned_vars_in_expr(scrutinee, out);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    collect_assigned_vars_in_expr(g, out);
                }
                match &arm.body {
                    MatchArmBody::Expr(e) => collect_assigned_vars_in_expr(e, out),
                    MatchArmBody::Block {
                        stmts, tail_expr, ..
                    } => {
                        for s in stmts {
                            collect_assigned_vars_in_stmt(s, out);
                        }
                        if let Some(t) = tail_expr {
                            collect_assigned_vars_in_expr(t, out);
                        }
                    }
                }
            }
        }
        Stmt::Return { value, .. } | Stmt::Throw { expr: value, .. } => {
            if let Some(v) = value {
                collect_assigned_vars_in_expr(v, out);
            }
        }
        Stmt::Expr { expr, .. } => collect_assigned_vars_in_expr(expr, out),
        Stmt::Break { .. } | Stmt::Continue { .. } => {}
    }
}

fn collect_assigned_vars_in_expr(expr: &Expr, out: &mut HashSet<String>) {
    match expr {
        Expr::Lambda {
            body_expr,
            body_block,
            ..
        } => {
            if let Some(e) = body_expr {
                collect_assigned_vars_in_expr(e, out);
            }
            if let Some(b) = body_block {
                collect_assigned_vars_in_block(b, out);
            }
        }
        Expr::Binary { left, right, .. } | Expr::NullCoalesce { left, right, .. } => {
            collect_assigned_vars_in_expr(left, out);
            collect_assigned_vars_in_expr(right, out);
        }
        Expr::Unary { expr: inner, .. }
        | Expr::Await { expr: inner, .. }
        | Expr::NonNullAssert { expr: inner, .. }
        | Expr::MemberAccess { object: inner, .. }
        | Expr::SafeMemberAccess { object: inner, .. } => {
            collect_assigned_vars_in_expr(inner, out);
        }
        Expr::Call { callee, args, .. } => {
            collect_assigned_vars_in_expr(callee, out);
            for a in args {
                collect_assigned_vars_in_expr(a, out);
            }
        }
        Expr::SafeCall { object, args, .. } => {
            collect_assigned_vars_in_expr(object, out);
            for a in args {
                collect_assigned_vars_in_expr(a, out);
            }
        }
        Expr::Index { array, index, .. } | Expr::SafeIndex { array, index, .. } => {
            collect_assigned_vars_in_expr(array, out);
            collect_assigned_vars_in_expr(index, out);
        }
        Expr::New { args, .. } | Expr::ArrayLit { elements: args, .. } => {
            for a in args {
                collect_assigned_vars_in_expr(a, out);
            }
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            collect_assigned_vars_in_expr(scrutinee, out);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    collect_assigned_vars_in_expr(g, out);
                }
                match &arm.body {
                    MatchArmBody::Expr(e) => collect_assigned_vars_in_expr(e, out),
                    MatchArmBody::Block {
                        stmts, tail_expr, ..
                    } => {
                        for s in stmts {
                            collect_assigned_vars_in_stmt(s, out);
                        }
                        if let Some(t) = tail_expr {
                            collect_assigned_vars_in_expr(t, out);
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

/// Computes the set of `this.<field>` names definitely assigned along every
/// non-exiting control-flow path through a constructor body (`[NULL-005]`).
fn definitely_assigned_this_fields(block: &Block) -> HashSet<String> {
    let mut assigned = HashSet::new();
    for stmt in &block.statements {
        match stmt {
            Stmt::Assignment {
                target: Expr::MemberAccess { object, member, .. },
                ..
            } if matches!(object.as_ref(), Expr::This(_)) => {
                assigned.insert(member.clone());
            }
            Stmt::If {
                then_branch,
                else_branch: Some(else_branch),
                ..
            } => {
                let then_exits = block_cannot_fall_through(then_branch);
                let else_exits = block_cannot_fall_through(else_branch);
                let t_set = definitely_assigned_this_fields(then_branch);
                let e_set = definitely_assigned_this_fields(else_branch);
                if then_exits && !else_exits {
                    assigned.extend(e_set);
                } else if else_exits && !then_exits {
                    assigned.extend(t_set);
                } else if !then_exits && !else_exits {
                    for f in t_set.intersection(&e_set) {
                        assigned.insert(f.clone());
                    }
                }
            }
            Stmt::Match { arms, .. } => {
                let mut common: Option<HashSet<String>> = None;
                for arm in arms {
                    if let MatchArmBody::Block { stmts, .. } = &arm.body {
                        let b = Block {
                            statements: stmts.clone(),
                            span: arm.span,
                        };
                        if block_cannot_fall_through(&b) {
                            continue;
                        }
                        let arm_set = definitely_assigned_this_fields(&b);
                        common = Some(match common {
                            None => arm_set,
                            Some(prev) => prev.intersection(&arm_set).cloned().collect(),
                        });
                    } else {
                        common = Some(HashSet::new());
                    }
                }
                if let Some(c) = common {
                    assigned.extend(c);
                }
            }
            Stmt::TryCatch {
                try_block,
                catches,
                finally_block,
                ..
            } => {
                let t_set = definitely_assigned_this_fields(try_block);
                if catches.is_empty() {
                    assigned.extend(t_set);
                } else {
                    let mut common = t_set;
                    for c in catches {
                        if !block_cannot_fall_through(&c.body) {
                            let c_set = definitely_assigned_this_fields(&c.body);
                            common = common.intersection(&c_set).cloned().collect();
                        }
                    }
                    assigned.extend(common);
                }
                if let Some(fb) = finally_block {
                    assigned.extend(definitely_assigned_this_fields(fb));
                }
            }
            _ => {}
        }
    }
    assigned
}

fn substitute_type_mapping(ty: &Type, mapping: &HashMap<String, Type>) -> Type {
    match ty {
        Type::GenericParam(name) => mapping.get(name).cloned().unwrap_or_else(|| ty.clone()),
        Type::Class(name) if mapping.contains_key(name) => mapping[name].clone(),
        Type::Nullable(inner) => Type::Nullable(Box::new(substitute_type_mapping(inner, mapping))),
        Type::Array(elem) => Type::Array(Box::new(substitute_type_mapping(elem, mapping))),
        Type::GenericInstance(name, args) => {
            let new_args = args
                .iter()
                .map(|a| substitute_type_mapping(a, mapping))
                .collect();
            Type::GenericInstance(name.clone(), new_args)
        }
        Type::Function {
            params,
            return_type,
        } => {
            let new_params = params
                .iter()
                .map(|p| substitute_type_mapping(p, mapping))
                .collect();
            let new_ret = Box::new(substitute_type_mapping(return_type, mapping));
            Type::Function {
                params: new_params,
                return_type: new_ret,
            }
        }
        other => other.clone(),
    }
}

#[cfg(test)]
mod func_var_type_tests {
    fn check_src(src: &str) -> Result<(), Vec<syntra_diagnostics::Diagnostic>> {
        let prog = syntra_syntax::parse(src).expect("should parse");
        crate::check(&prog)
    }

    #[test]
    fn inferred_func_lambda_variables_typecheck_and_enforce_signatures() {
        let valid = r#"
func apply((int) => int f, int x): int {
    return f(x);
}

func main(): int {
    int factor = 3;
    func doubleIt = (int x) => x * 2;
    const func sum = (int a, int b) => {
        return a + b;
    };
    fn scale = (int x) => x * factor;
    func alias = doubleIt;
    doubleIt = (int y) => y + 10;
    return sum(apply(scale, 7), alias(5)) + doubleIt(1);
}
"#;
        assert!(
            check_src(valid).is_ok(),
            "valid func lambda declarations should typecheck: {:?}",
            check_src(valid)
        );

        // Non-function initializer must be rejected
        let non_fn = "func main(): void { func bad = 42; }";
        let errs = check_src(non_fn).expect_err("non-function init must fail");
        assert!(
            errs.iter().any(|d| d
                .message
                .contains("must be initialized with a function or lambda")),
            "unexpected error: {errs:?}"
        );

        // Wrong argument type when calling inferred func variable must be rejected
        let wrong_arg = r#"
func main(): void {
    func doubleIt = (int x) => x * 2;
    int r = doubleIt("bad");
}
"#;
        assert!(
            check_src(wrong_arg).is_err(),
            "calling inferred func variable with wrong argument type must fail"
        );

        // Reassigning const func variable must be rejected
        let const_reassign = r#"
func main(): void {
    const func f = (int x) => x;
    f = (int x) => x + 1;
}
"#;
        assert!(
            check_src(const_reassign).is_err(),
            "reassigning const func must fail"
        );

        // Reassigning incompatible signature must be rejected
        let bad_sig = r#"
func main(): void {
    func f = (int x) => x * 2;
    f = (string s) => s;
}
"#;
        assert!(
            check_src(bad_sig).is_err(),
            "reassigning func with incompatible signature must fail"
        );
    }

    #[test]
    fn enforces_null_safety_diagnostics_and_smart_narrowing() {
        // Valid comprehensive null safety & smart narrowing program
        let valid = r#"
class Profile {
    public string? nickname;
    new(string? nick) { this.nickname = nick; }
    public func label(): string { return this.nickname ?? "anon"; }
}
class User {
    public string name;
    public Profile? profile;
    new(string name, Profile? profile) {
        this.name = name;
        this.profile = profile;
    }
    public func greet(): string { return "Hi " + this.name; }
}

func demo(User? u, int? age, string[]? tags, Map<string, int> scores): string {
    string? nick = u?.profile?.nickname;
    string safeNick = nick ?? "Guest";
    int finalAge = age ?? 18;
    string? first = tags?[0]?.trim();
    int? fromMap = scores.getOrNull("a");
    int?[] arr = [1, null, 3];
    int? arrFirst = arr.firstOrNull();
    int? arrLast = arr.lastOrNull();
    int? arrAt = arr.getOrNull(1);
    string? envVal = System.getEnvOrNull("HOME");

    // Short-circuit && and || narrowing
    bool longName = u != null && u.name.length() > 0;
    bool okOr = u == null || u.greet().length() > 0;

    // Early-exit narrowing
    if (u == null) {
        return safeNick + finalAge + (first ?? "") + (fromMap ?? 0) + (arrFirst ?? 0) + (arrLast ?? 0) + (arrAt ?? 0) + (envVal ?? "");
    }
    // u is narrowed to User here!
    string g = u.greet();

    // Error.cause is Error?
    Error err = new Error("boom");
    string causeMsg = err.cause?.message ?? "none";

    // While loop narrowing
    Profile? cur = u.profile;
    while (cur != null) {
        string lbl = cur.label();
        println(lbl);
        cur = null;
    }

    // Reassignment to null is allowed on nullable var even when narrowed
    if (age != null) {
        int doubled = age * 2;
        println(doubled);
        age = null;
    }

    if (longName && okOr) {
        return g + ":" + causeMsg;
    }
    return g;
}
"#;
        assert!(
            check_src(valid).is_ok(),
            "valid null-safe program must typecheck: {:?}",
            check_src(valid)
        );

        // [NULL-001]: null -> non-nullable
        let e1 = check_src("func f(): void { int x = null; }").expect_err("NULL-001 expected");
        assert!(e1.iter().any(|d| d.code == "NULL-001"), "got {e1:?}");

        // [NULL-002]: T? -> T
        let e2 =
            check_src("func f(string? s): string { return s; }").expect_err("NULL-002 expected");
        assert!(e2.iter().any(|d| d.code == "NULL-002"), "got {e2:?}");

        // [NULL-003]: direct member/op/index on T?
        let e3a = check_src("func f(string? s): int { return s.length(); }")
            .expect_err("NULL-003 on method call");
        assert!(e3a.iter().any(|d| d.code == "NULL-003"), "got {e3a:?}");

        let e3b =
            check_src("func f(int? n): int { return n + 1; }").expect_err("NULL-003 on arithmetic");
        assert!(e3b.iter().any(|d| d.code == "NULL-003"), "got {e3b:?}");

        let e3c =
            check_src("func f(int[]? a): int { return a[0]; }").expect_err("NULL-003 on index");
        assert!(e3c.iter().any(|d| d.code == "NULL-003"), "got {e3c:?}");

        // [NULL-004]: void?
        let e4 = check_src("func f(): void? {}").expect_err("NULL-004 on void?");
        assert!(e4.iter().any(|d| d.code == "NULL-004"), "got {e4:?}");

        // [NULL-005]: uninitialized non-nullable reference field
        let e5a = check_src("class Inner {} class Outer { public Inner inner; }")
            .expect_err("NULL-005 without ctor");
        assert!(e5a.iter().any(|d| d.code == "NULL-005"), "got {e5a:?}");

        let e5b = check_src("class Inner {} class Outer { public Inner inner; new() {} }")
            .expect_err("NULL-005 missing in ctor");
        assert!(e5b.iter().any(|d| d.code == "NULL-005"), "got {e5b:?}");

        // Narrowing invalidation on reassignment
        let e_re = check_src(
            r#"
func f(string? s): int {
    if (s != null) {
        s = null;
        return s.length();
    }
    return 0;
}
"#,
        )
        .expect_err("reassignment must invalidate narrowing");
        assert!(e_re.iter().any(|d| d.code == "NULL-003"), "got {e_re:?}");

        // Sound closure capture: non-const narrowed variable cannot stay narrowed inside closure
        let e_clos = check_src(
            r#"
func f(string? s): void {
    if (s != null) {
        func cb = () => s.length();
        s = null;
        cb();
    }
}
"#,
        )
        .expect_err("mutable closure capture must not trust outer narrowing");
        assert!(
            e_clos.iter().any(|d| d.code == "NULL-003"),
            "got {e_clos:?}"
        );
    }

    #[test]
    fn enforces_enum_and_exhaustive_match_diagnostics() {
        let valid = r#"
public enum Role {
    Rider,
    Driver,
    Admin,
}

public enum RideState {
    Requested(string pickup),
    Assigned(int driverId, int eta),
    Cancelled(string reason),

    public func isDone(): bool {
        return match (this) {
            RideState.Cancelled(_) => true,
            _ => false,
        };
    }
}

public enum Result<T, E> {
    Ok(T value),
    Err(E error),
}

func run(RideState s, bool flag, int? maybe): string {
    Result<int, string> r1 = Result<int, string>.Ok(42);
    Result<int, string> r2 = Result.Err("oops");
    int v = match (r1) {
        Result.Ok(n) => n,
        Result.Err(_) => -1,
    };
    string flagStr = match (flag) {
        true => "yes",
        false => "no",
    };
    int unwrapped = match (maybe) {
        null => throw new ValueError("missing"),
        n => n + v,
    };
    match (s) {
        RideState.Requested(p) => { return p + flagStr + unwrapped; }
        RideState.Assigned(id, eta) if eta > 10 => { return $"late:{id}"; }
        RideState.Assigned(id, _) => { return $"ok:{id}"; }
        RideState.Cancelled(reason) => { return reason + r2.toString(); }
    }
}
"#;
        assert!(
            check_src(valid).is_ok(),
            "valid enum & exhaustive match program must pass: {:?}",
            check_src(valid)
        );

        // [MATCH-001]: missing enum variant (and guarded arm must not count!)
        let m1 = check_src(
            r#"
enum Color { Red, Green, Blue }
func f(Color c): int {
    return match (c) {
        Color.Red => 1,
        Color.Green if true => 2,
    };
}
"#,
        )
        .expect_err("MATCH-001 expected");
        assert!(
            m1.iter().any(|d| d.code == "MATCH-001"
                && d.message.contains("Color.Green")
                && d.message.contains("Color.Blue")),
            "expected missing Color.Green and Color.Blue, got {m1:?}"
        );

        // [MATCH-002]: unreachable arm after wildcard & duplicate variant
        let m2 = check_src(
            r#"
enum Color { Red, Blue }
func f(Color c): int {
    return match (c) {
        _ => 1,
        Color.Red => 2,
    };
}
"#,
        )
        .expect_err("MATCH-002 expected");
        assert!(m2.iter().any(|d| d.code == "MATCH-002"), "got {m2:?}");

        // [MATCH-003]: wrong payload arity & binding inside or-pattern
        let m3a = check_src(
            r#"
enum E { Pair(int a, int b) }
func f(E e): int {
    return match (e) {
        E.Pair(x) => x,
    };
}
"#,
        )
        .expect_err("MATCH-003 arity expected");
        assert!(m3a.iter().any(|d| d.code == "MATCH-003"), "got {m3a:?}");

        let m3b = check_src(
            r#"
enum E { A(int x), B(int y) }
func f(E e): int {
    return match (e) {
        E.A(x) | E.B(_) => x,
    };
}
"#,
        )
        .expect_err("MATCH-003 or-pattern binding expected");
        assert!(m3b.iter().any(|d| d.code == "MATCH-003"), "got {m3b:?}");

        // [MATCH-004]: incompatible arm expression types
        let m4 = check_src(
            r#"
func f(bool b): int {
    return match (b) {
        true => 1,
        false => "nope",
    };
}
"#,
        )
        .expect_err("MATCH-004 expected");
        assert!(m4.iter().any(|d| d.code == "MATCH-004"), "got {m4:?}");
    }
}
