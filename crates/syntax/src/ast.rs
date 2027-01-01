use syntra_diagnostics::{SourceFileEntry, Span};

#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub items: Vec<Item>,
    pub source_files: Vec<SourceFileEntry>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Function(FunctionDecl),
    ExternFunc(ExternFuncDecl),
    Class(ClassDecl),
    Enum(EnumDecl),
    Interface(InterfaceDecl),
    Namespace(NamespaceDecl),
    Import(ImportDecl),
}

/// Top-level declaration visibility (strict, uniform across classes, interfaces, functions, namespaces):
/// - `Public`: visible everywhere, including external packages
/// - `Package` (default when omitted): visible across all files in the same package, hidden from external packages
/// - `Private`: visible only inside the declaring file
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Visibility {
    Public,
    #[default]
    Package,
    Private,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportSymbol {
    pub name: String,
    pub alias: Option<String>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ImportKind {
    Wildcard,
    Aliased(String),
    Selective(Vec<ImportSymbol>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExternFuncDecl {
    pub visibility: Visibility,
    pub abi: String,
    pub library: Option<String>,
    pub symbol: String,
    pub name: String,
    pub doc: Option<String>,
    pub params: Vec<Param>,
    pub return_type: Option<TypeRef>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NamespaceDecl {
    pub visibility: Visibility,
    pub name: String,
    pub doc: Option<String>,
    pub items: Vec<Item>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportDecl {
    pub path: String,
    pub kind: ImportKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FunctionDecl {
    pub visibility: Visibility,
    pub is_async: bool,
    pub name: String,
    pub generic_params: Vec<String>,
    pub doc: Option<String>,
    pub params: Vec<Param>,
    pub return_type: Option<TypeRef>,
    pub body: Block,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub ty: TypeRef,
    pub name: String,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TypePostfix {
    Array,
    Nullable,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TypeRef {
    pub name: String,
    pub generic_args: Vec<TypeRef>,
    pub is_array: bool,
    pub array_dims: usize,
    pub is_nullable: bool,
    pub postfix_mods: Vec<TypePostfix>,
    pub fn_params: Option<Vec<TypeRef>>,
    pub fn_return: Option<Box<TypeRef>>,
    pub span: Span,
}

impl TypeRef {
    pub fn simple(name: impl Into<String>, span: Span) -> Self {
        Self {
            name: name.into(),
            generic_args: Vec::new(),
            is_array: false,
            array_dims: 0,
            is_nullable: false,
            postfix_mods: Vec::new(),
            fn_params: None,
            fn_return: None,
            span,
        }
    }

    pub fn nullable(mut self) -> Self {
        self.is_nullable = true;
        if self.postfix_mods.is_empty() {
            for _ in 0..self.array_dims {
                self.postfix_mods.push(TypePostfix::Array);
            }
        }
        self.postfix_mods.push(TypePostfix::Nullable);
        self
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnumField {
    pub ty: TypeRef,
    pub name: String,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnumVariant {
    pub name: String,
    pub fields: Vec<EnumField>,
    pub doc: Option<String>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnumDecl {
    pub visibility: Visibility,
    pub name: String,
    pub generic_params: Vec<String>,
    pub doc: Option<String>,
    pub variants: Vec<EnumVariant>,
    pub methods: Vec<MethodDecl>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClassDecl {
    pub visibility: Visibility,
    pub name: String,
    pub generic_params: Vec<String>,
    pub doc: Option<String>,
    pub extends: Option<String>,
    pub implements: Vec<String>,
    pub members: Vec<ClassMember>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ClassMember {
    Field(FieldDecl),
    Constructor(ConstructorDecl),
    Method(MethodDecl),
}

#[derive(Debug, Clone, PartialEq)]
pub struct FieldDecl {
    pub is_public: bool,
    pub is_static: bool,
    pub doc: Option<String>,
    pub ty: TypeRef,
    pub name: String,
    pub init: Option<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConstructorDecl {
    pub doc: Option<String>,
    pub params: Vec<Param>,
    pub body: Block,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MethodDecl {
    pub is_public: bool,
    pub is_static: bool,
    pub is_override: bool,
    pub func: FunctionDecl,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InterfaceDecl {
    pub visibility: Visibility,
    pub name: String,
    pub doc: Option<String>,
    pub methods: Vec<FunctionSig>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FunctionSig {
    pub is_async: bool,
    pub name: String,
    pub generic_params: Vec<String>,
    pub doc: Option<String>,
    pub params: Vec<Param>,
    pub return_type: Option<TypeRef>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub statements: Vec<Stmt>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CatchClause {
    pub param: Option<String>,
    pub param_type: Option<TypeRef>,
    pub body: Block,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PatternBinding {
    Wildcard(Span),
    Ident(String, Span),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Pattern {
    Wildcard(Span),
    Null(Span),
    BoolLit(bool, Span),
    IntLit(i64, Span),
    StringLit(String, Span),
    Binding(String, Span),
    EnumVariant {
        enum_name: String,
        generic_args: Vec<TypeRef>,
        variant: String,
        bindings: Vec<PatternBinding>,
        has_parens: bool,
        span: Span,
    },
}

impl Pattern {
    pub fn span(&self) -> Span {
        match self {
            Pattern::Wildcard(s)
            | Pattern::Null(s)
            | Pattern::BoolLit(_, s)
            | Pattern::IntLit(_, s)
            | Pattern::StringLit(_, s)
            | Pattern::Binding(_, s)
            | Pattern::EnumVariant { span: s, .. } => *s,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum MatchArmBody {
    Expr(Box<Expr>),
    Block {
        stmts: Vec<Stmt>,
        tail_expr: Option<Box<Expr>>,
        span: Span,
    },
}

impl MatchArmBody {
    pub fn span(&self) -> Span {
        match self {
            MatchArmBody::Expr(e) => e.span(),
            MatchArmBody::Block { span, .. } => *span,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MatchArm {
    pub patterns: Vec<Pattern>,
    pub guard: Option<Expr>,
    pub body: MatchArmBody,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    VarDecl {
        is_const: bool,
        ty: TypeRef,
        name: String,
        init: Expr,
        span: Span,
    },
    Assignment {
        target: Expr,
        value: Expr,
        span: Span,
    },
    CompoundAssign {
        op: BinaryOp,
        target: Expr,
        value: Expr,
        span: Span,
    },
    Break {
        span: Span,
    },
    Continue {
        span: Span,
    },
    If {
        condition: Expr,
        then_branch: Block,
        else_branch: Option<Block>,
        span: Span,
    },
    While {
        condition: Expr,
        body: Block,
        span: Span,
    },
    For {
        init: Option<Box<Stmt>>,
        condition: Option<Expr>,
        update: Option<Box<Stmt>>,
        body: Block,
        span: Span,
    },
    ForIn {
        item_name: String,
        iterable: Expr,
        body: Block,
        span: Span,
    },
    Return {
        value: Option<Expr>,
        span: Span,
    },
    TryCatch {
        try_block: Block,
        catches: Vec<CatchClause>,
        finally_block: Option<Block>,
        span: Span,
    },
    Throw {
        expr: Option<Expr>,
        span: Span,
    },
    Match {
        scrutinee: Expr,
        arms: Vec<MatchArm>,
        span: Span,
    },
    Expr {
        expr: Expr,
        span: Span,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Integer(i64, Span),
    Float(f64, Span),
    StringLit(String, Span),
    BoolLit(bool, Span),
    Null(Span),
    Variable(String, Span),
    This(Span),
    Super(Span),
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
        span: Span,
    },
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
        span: Span,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<Expr>,
        span: Span,
    },
    MemberAccess {
        object: Box<Expr>,
        member: String,
        span: Span,
    },
    GenericMember {
        base: String,
        generic_args: Vec<TypeRef>,
        member: String,
        span: Span,
    },
    SafeMemberAccess {
        object: Box<Expr>,
        member: String,
        span: Span,
    },
    SafeCall {
        object: Box<Expr>,
        member: String,
        args: Vec<Expr>,
        span: Span,
    },
    SafeIndex {
        array: Box<Expr>,
        index: Box<Expr>,
        span: Span,
    },
    NullCoalesce {
        left: Box<Expr>,
        right: Box<Expr>,
        span: Span,
    },
    NonNullAssert {
        expr: Box<Expr>,
        span: Span,
    },
    Match {
        scrutinee: Box<Expr>,
        arms: Vec<MatchArm>,
        span: Span,
    },
    New {
        class_name: String,
        generic_args: Vec<TypeRef>,
        args: Vec<Expr>,
        span: Span,
    },
    ArrayLit {
        elements: Vec<Expr>,
        span: Span,
    },
    Index {
        array: Box<Expr>,
        index: Box<Expr>,
        span: Span,
    },
    Lambda {
        params: Vec<Param>,
        body_expr: Option<Box<Expr>>,
        body_block: Option<Block>,
        span: Span,
    },
    Await {
        expr: Box<Expr>,
        span: Span,
    },
}

impl Stmt {
    pub fn span(&self) -> Span {
        match self {
            Stmt::VarDecl { span, .. } => *span,
            Stmt::Assignment { span, .. } => *span,
            Stmt::CompoundAssign { span, .. } => *span,
            Stmt::Break { span } => *span,
            Stmt::Continue { span } => *span,
            Stmt::If { span, .. } => *span,
            Stmt::While { span, .. } => *span,
            Stmt::For { span, .. } => *span,
            Stmt::ForIn { span, .. } => *span,
            Stmt::Return { span, .. } => *span,
            Stmt::TryCatch { span, .. } => *span,
            Stmt::Throw { span, .. } => *span,
            Stmt::Match { span, .. } => *span,
            Stmt::Expr { span, .. } => *span,
        }
    }
}

impl Expr {
    pub fn span(&self) -> Span {
        match self {
            Expr::Integer(_, s) => *s,
            Expr::Float(_, s) => *s,
            Expr::StringLit(_, s) => *s,
            Expr::BoolLit(_, s) => *s,
            Expr::Null(s) => *s,
            Expr::Variable(_, s) => *s,
            Expr::This(s) => *s,
            Expr::Super(s) => *s,
            Expr::Binary { span, .. } => *span,
            Expr::Unary { span, .. } => *span,
            Expr::Call { span, .. } => *span,
            Expr::MemberAccess { span, .. } => *span,
            Expr::GenericMember { span, .. } => *span,
            Expr::SafeMemberAccess { span, .. } => *span,
            Expr::SafeCall { span, .. } => *span,
            Expr::SafeIndex { span, .. } => *span,
            Expr::NullCoalesce { span, .. } => *span,
            Expr::NonNullAssert { span, .. } => *span,
            Expr::Match { span, .. } => *span,
            Expr::New { span, .. } => *span,
            Expr::ArrayLit { span, .. } => *span,
            Expr::Index { span, .. } => *span,
            Expr::Lambda { span, .. } => *span,
            Expr::Await { span, .. } => *span,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnaryOp {
    Neg,
    BitNot,
    Not,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    EqualEqual,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    And,
    Or,
    BitwiseAnd,
    BitwiseOr,
    BitwiseXor,
    Shl,
    Shr,
}
