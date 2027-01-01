use crate::ast::*;
use crate::token::Token;
use syntra_diagnostics::{Diagnostic, Span};

const MAX_PARSE_DEPTH: usize = 128;
const MAX_TYPE_DEPTH: usize = 64;
const MAX_ARRAY_DIMS: usize = 32;
const MAX_EXPR_CHAIN_DEPTH: usize = 256;

pub struct Parser<'a> {
    tokens: &'a [(Token, Span)],
    cursor: usize,
    file_end_span: Span,
    split_greater: Option<Span>,
    depth: usize,
    type_depth: usize,
    errors: Vec<Diagnostic>,
}

impl<'a> Parser<'a> {
    pub fn new(tokens: &'a [(Token, Span)], file_end_span: Span) -> Self {
        Self {
            tokens,
            cursor: 0,
            file_end_span,
            split_greater: None,
            depth: 0,
            type_depth: 0,
            errors: Vec::new(),
        }
    }

    fn enter_depth(&mut self, span: Span) -> Result<(), Diagnostic> {
        if self.depth >= MAX_PARSE_DEPTH {
            return Err(Diagnostic::error(
                "LANG-010",
                format!("Maximum syntax nesting depth ({MAX_PARSE_DEPTH}) exceeded"),
                span,
            ));
        }
        self.depth += 1;
        Ok(())
    }

    fn exit_depth(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    pub fn parse_program(&mut self) -> Result<Program, Diagnostic> {
        match self.parse_program_recovering() {
            Ok(prog) => Ok(prog),
            Err(mut errs) => Err(errs.remove(0)),
        }
    }

    pub fn parse_program_recovering(&mut self) -> Result<Program, Vec<Diagnostic>> {
        let mut items = Vec::new();
        while !self.is_at_end() {
            let start_cursor = self.cursor;
            match self.parse_item() {
                Ok(item) => items.push(item),
                Err(diag) => {
                    self.errors.push(diag);
                    self.synchronize_item();
                    if self.cursor == start_cursor && !self.is_at_end() {
                        self.advance();
                    }
                }
            }
        }
        if self.errors.is_empty() {
            Ok(Program {
                items,
                source_files: Vec::new(),
            })
        } else {
            Err(std::mem::take(&mut self.errors))
        }
    }

    fn synchronize_item(&mut self) {
        let mut brace_depth = 0usize;
        while !self.is_at_end() {
            match self.peek_token() {
                Some(Token::LBrace) => {
                    brace_depth += 1;
                    self.advance();
                }
                Some(Token::RBrace) => {
                    self.advance();
                    if brace_depth == 0 {
                        return;
                    }
                    brace_depth -= 1;
                    if brace_depth == 0 {
                        return;
                    }
                }
                Some(Token::Semicolon) if brace_depth == 0 => {
                    self.advance();
                    return;
                }
                Some(
                    Token::Func
                    | Token::Async
                    | Token::Extern
                    | Token::Class
                    | Token::Enum
                    | Token::Custom
                    | Token::Struct
                    | Token::Interface
                    | Token::Namespace
                    | Token::Import,
                ) if brace_depth == 0 => {
                    return;
                }
                _ => self.advance(),
            }
        }
    }

    fn synchronize_statement(&mut self) {
        while !self.is_at_end() {
            match self.peek_token() {
                Some(Token::Semicolon) => {
                    self.advance();
                    return;
                }
                Some(Token::RBrace) => return,
                Some(
                    Token::Const
                    | Token::Return
                    | Token::Break
                    | Token::Continue
                    | Token::If
                    | Token::While
                    | Token::For
                    | Token::Try
                    | Token::Throw,
                ) => return,
                _ => self.advance(),
            }
        }
    }

    fn parse_doc_comments(&mut self) -> Option<String> {
        let mut lines = Vec::new();
        while let Some(Token::DocComment(line)) = self.peek_token() {
            lines.push(line.clone());
            self.advance();
        }
        if lines.is_empty() {
            None
        } else {
            Some(lines.join("\n"))
        }
    }

    fn parse_item(&mut self) -> Result<Item, Diagnostic> {
        self.enter_depth(self.peek_span())?;
        let res = self.parse_item_inner();
        self.exit_depth();
        res
    }

    fn parse_item_inner(&mut self) -> Result<Item, Diagnostic> {
        let doc = self.parse_doc_comments();
        let (visibility, has_vis) = if self.match_token(&Token::Public) {
            (Visibility::Public, true)
        } else if self.match_token(&Token::Private) {
            (Visibility::Private, true)
        } else {
            (Visibility::Package, false)
        };
        let is_async = self.match_token(&Token::Async);
        if self.check(&Token::Func) {
            Ok(Item::Function(
                self.parse_function(doc, is_async, visibility)?,
            ))
        } else if is_async {
            let span = self.peek_span();
            Err(Diagnostic::error(
                "LANG-010",
                format!(
                    "Expected 'fn' or 'func' after 'async', found {:?}",
                    self.peek_token()
                ),
                span,
            ))
        } else if self.check(&Token::Extern) {
            Ok(Item::ExternFunc(self.parse_extern_func(doc, visibility)?))
        } else if self.check(&Token::Class)
            || self.check(&Token::Custom)
            || self.check(&Token::Struct)
        {
            Ok(Item::Class(self.parse_class(doc, visibility)?))
        } else if self.check(&Token::Enum) {
            Ok(Item::Enum(self.parse_enum(doc, visibility)?))
        } else if self.check(&Token::Interface) {
            Ok(Item::Interface(self.parse_interface(doc, visibility)?))
        } else if self.check(&Token::Namespace) {
            Ok(Item::Namespace(self.parse_namespace(doc, visibility)?))
        } else if self.check(&Token::Import) {
            if has_vis {
                return Err(Diagnostic::error(
                    "LANG-010",
                    "Import statements cannot have 'public' or 'private' modifiers",
                    self.peek_span(),
                ));
            }
            Ok(Item::Import(self.parse_import()?))
        } else {
            let span = self.peek_span();
            Err(Diagnostic::error(
                "LANG-010",
                format!("Expected top-level declaration ('namespace', 'import', 'extern', 'class', 'interface', or 'func'), found {:?}", self.peek_token()),
                span,
            ))
        }
    }

    // --- Extern C FFI Declaration Parsing ---
    // Forms:
    //   extern "C" func foo(int x): int;
    //   extern "C" "libm" func hypot(float x, float y): float;
    //   extern "C" as "abs" func c_abs(int x): int;
    //   extern "C" "libm" as "hypot" func c_hypot(float x, float y): float;
    fn parse_extern_func(
        &mut self,
        doc: Option<String>,
        visibility: Visibility,
    ) -> Result<ExternFuncDecl, Diagnostic> {
        let extern_span = self.expect(&Token::Extern, "Expected 'extern'")?;

        let abi = match self.peek_token().cloned() {
            Some(Token::StringLit(s)) => {
                self.advance();
                s
            }
            other => {
                return Err(Diagnostic::error(
                    "LANG-010",
                    format!(
                        "Expected ABI string literal (e.g. \"C\") after 'extern', found {other:?}"
                    ),
                    self.peek_span(),
                ));
            }
        };

        let library = if let Some(Token::StringLit(lib)) = self.peek_token().cloned() {
            self.advance();
            Some(lib)
        } else {
            None
        };

        let explicit_symbol = if matches!(self.peek_token(), Some(Token::Ident(s)) if s == "as") {
            self.advance();
            match self.peek_token().cloned() {
                Some(Token::StringLit(sym)) => {
                    self.advance();
                    Some(sym)
                }
                other => {
                    return Err(Diagnostic::error(
                        "LANG-010",
                        format!("Expected C symbol string literal after 'as', found {other:?}"),
                        self.peek_span(),
                    ));
                }
            }
        } else {
            None
        };

        self.expect(
            &Token::Func,
            "Expected 'func' or 'fn' in extern declaration",
        )?;
        let (name, _) = self.expect_ident("Expected function name in extern declaration")?;
        self.expect(&Token::LParen, "Expected '(' after extern function name")?;
        let params = self.parse_param_list()?;
        self.expect(&Token::RParen, "Expected ')' after extern parameter list")?;

        let return_type = if self.match_token(&Token::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };

        let semi_span = self.expect(&Token::Semicolon, "Expected ';' after extern declaration")?;
        let symbol = explicit_symbol.unwrap_or_else(|| name.clone());

        Ok(ExternFuncDecl {
            visibility,
            abi,
            library,
            symbol,
            name,
            doc,
            params,
            return_type,
            span: extern_span.merge(semi_span),
        })
    }

    // --- Namespace Parsing ---
    fn parse_namespace(
        &mut self,
        doc: Option<String>,
        visibility: Visibility,
    ) -> Result<NamespaceDecl, Diagnostic> {
        let ns_span = self.expect(&Token::Namespace, "Expected 'namespace'")?;
        let (name, _) = self.expect_ident("Expected namespace name")?;
        self.expect(&Token::LBrace, "Expected '{' after namespace name")?;

        let mut items = Vec::new();
        while !self.check(&Token::RBrace) && !self.is_at_end() {
            items.push(self.parse_item()?);
        }

        let rbrace_span = self.expect(&Token::RBrace, "Expected '}' to close namespace")?;
        Ok(NamespaceDecl {
            visibility,
            name,
            doc,
            items,
            span: ns_span.merge(rbrace_span),
        })
    }

    // --- Import Parsing ---
    // Forms:
    //   import "pkg";
    //   import "pkg" as alias;
    //   import { Sym, Other as Local } from "pkg";
    //   import mod.sub [as alias];
    fn parse_import(&mut self) -> Result<ImportDecl, Diagnostic> {
        let import_span = self.expect(&Token::Import, "Expected 'import'")?;

        // Selective import: `import { A, B as C } from "pkg";`
        if self.match_token(&Token::LBrace) {
            let mut symbols = Vec::new();
            while !self.check(&Token::RBrace) && !self.is_at_end() {
                let (sym_name, sym_span) =
                    self.expect_ident("Expected symbol name inside 'import { ... }'")?;
                let (alias, end_span) = if matches!(self.peek_token(), Some(Token::Ident(s)) if s == "as")
                {
                    self.advance();
                    let (al, al_span) =
                        self.expect_ident("Expected alias identifier after 'as'")?;
                    (Some(al), al_span)
                } else {
                    (None, sym_span)
                };
                symbols.push(ImportSymbol {
                    name: sym_name,
                    alias,
                    span: sym_span.merge(end_span),
                });
                if !self.match_token(&Token::Comma) {
                    break;
                }
            }
            if symbols.is_empty() {
                return Err(Diagnostic::error(
                    "LANG-010",
                    "Selective import 'import { ... }' must list at least one symbol",
                    self.peek_span(),
                ));
            }
            self.expect(&Token::RBrace, "Expected '}' after selective import list")?;
            if matches!(self.peek_token(), Some(Token::Ident(s)) if s == "from") {
                self.advance();
            } else {
                return Err(Diagnostic::error(
                    "LANG-010",
                    "Expected 'from' after 'import { ... }'",
                    self.peek_span(),
                ));
            }
            let path = self.parse_import_path()?;
            let semi_span =
                self.expect(&Token::Semicolon, "Expected ';' after import statement")?;
            return Ok(ImportDecl {
                path,
                kind: ImportKind::Selective(symbols),
                span: import_span.merge(semi_span),
            });
        }

        let path = self.parse_import_path()?;
        let kind = if matches!(self.peek_token(), Some(Token::Ident(s)) if s == "as") {
            self.advance();
            let (alias, _) = self.expect_ident("Expected namespace alias identifier after 'as'")?;
            ImportKind::Aliased(alias)
        } else {
            ImportKind::Wildcard
        };
        let semi_span = self.expect(&Token::Semicolon, "Expected ';' after import statement")?;
        Ok(ImportDecl {
            path,
            kind,
            span: import_span.merge(semi_span),
        })
    }

    fn parse_import_path(&mut self) -> Result<String, Diagnostic> {
        if let Some(Token::StringLit(s)) = self.peek_token() {
            let s = s.clone();
            self.advance();
            Ok(s)
        } else {
            let mut path_parts = Vec::new();
            let (first, _) =
                self.expect_ident("Expected module path string or name after 'import'")?;
            path_parts.push(first);
            while self.match_token(&Token::Dot) {
                let (part, _) = self.expect_ident("Expected identifier after '.'")?;
                path_parts.push(part);
            }
            Ok(path_parts.join("."))
        }
    }

    // --- Interface Parsing ---
    fn parse_interface(
        &mut self,
        doc: Option<String>,
        visibility: Visibility,
    ) -> Result<InterfaceDecl, Diagnostic> {
        let iface_span = self.expect(&Token::Interface, "Expected 'interface'")?;
        let (name, _) = self.expect_ident("Expected interface name")?;
        self.expect(&Token::LBrace, "Expected '{' after interface name")?;

        let mut methods = Vec::new();
        while !self.check(&Token::RBrace) && !self.is_at_end() {
            let m_doc = self.parse_doc_comments();
            let leading_async = self.match_token(&Token::Async);
            let async_span = if leading_async {
                Some(self.prev_span())
            } else {
                None
            };
            let func_span = self.expect(&Token::Func, "Expected 'func' for interface method")?;
            let m_start = async_span.unwrap_or(func_span);
            let trailing_async = !leading_async && self.match_token(&Token::Async);
            let is_async = leading_async || trailing_async;
            let (m_name, _) = self.expect_ident("Expected method name")?;
            let mut generic_params = Vec::new();
            if self.match_token(&Token::Less) {
                loop {
                    let (gp, _) = self.expect_ident("Expected generic parameter name")?;
                    generic_params.push(gp);
                    if !self.match_token(&Token::Comma) {
                        break;
                    }
                }
                self.expect(&Token::Greater, "Expected '>' after generic parameters")?;
            }
            self.expect(&Token::LParen, "Expected '(' after method name")?;
            let params = self.parse_param_list()?;
            self.expect(&Token::RParen, "Expected ')' after parameter list")?;

            let return_type = if self.match_token(&Token::Colon) {
                Some(self.parse_type()?)
            } else {
                None
            };
            let semi_span = self.expect(
                &Token::Semicolon,
                "Expected ';' after interface method signature",
            )?;

            methods.push(FunctionSig {
                is_async,
                name: m_name,
                generic_params,
                doc: m_doc,
                params,
                return_type,
                span: Span::new(m_start.start, semi_span.end),
            });
        }

        let rbrace_span = self.expect(&Token::RBrace, "Expected '}' to close interface")?;
        Ok(InterfaceDecl {
            visibility,
            name,
            doc,
            methods,
            span: iface_span.merge(rbrace_span),
        })
    }

    // --- Class / Custom / Struct Parsing ---
    fn parse_class(
        &mut self,
        doc: Option<String>,
        visibility: Visibility,
    ) -> Result<ClassDecl, Diagnostic> {
        let is_custom_or_struct = self.check(&Token::Custom) || self.check(&Token::Struct);
        let class_span = if self.match_token(&Token::Class)
            || self.match_token(&Token::Custom)
            || self.match_token(&Token::Struct)
        {
            self.prev_span()
        } else {
            return Err(Diagnostic::error(
                "LANG-010",
                "Expected 'class', 'custom', or 'struct'",
                self.peek_span(),
            ));
        };
        let (name, _) = self.expect_ident("Expected type name")?;

        let mut generic_params = Vec::new();
        if self.match_token(&Token::Less) {
            loop {
                let (gp, _) = self.expect_ident("Expected generic parameter name")?;
                generic_params.push(gp);
                if !self.match_token(&Token::Comma) {
                    break;
                }
            }
            self.expect(&Token::Greater, "Expected '>' after generic parameters")?;
        }

        let extends = if self.match_token(&Token::Extends) {
            let (parent, _) = self.expect_ident("Expected parent class name after 'extends'")?;
            Some(parent)
        } else {
            None
        };

        let mut implements = Vec::new();
        if self.match_token(&Token::Implements) {
            loop {
                let (iface, _) = self.expect_ident("Expected interface name after 'implements'")?;
                implements.push(iface);
                if !self.match_token(&Token::Comma) {
                    break;
                }
            }
        }

        self.expect(&Token::LBrace, "Expected '{' after type declaration")?;

        let mut members = Vec::new();
        while !self.check(&Token::RBrace) && !self.is_at_end() {
            members.push(self.parse_class_member(is_custom_or_struct)?);
        }

        let rbrace_span = self.expect(&Token::RBrace, "Expected '}' to close type declaration")?;
        Ok(ClassDecl {
            visibility,
            name,
            generic_params,
            doc,
            extends,
            implements,
            members,
            span: class_span.merge(rbrace_span),
        })
    }

    fn parse_class_member(&mut self, is_custom_or_struct: bool) -> Result<ClassMember, Diagnostic> {
        let doc = self.parse_doc_comments();
        let mut is_public = is_custom_or_struct;
        let mut has_explicit_visibility = false;
        let mut is_static = false;
        let mut is_override = false;

        // Parse modifiers: public, private, static, override
        loop {
            if self.match_token(&Token::Public) {
                is_public = true;
                has_explicit_visibility = true;
            } else if self.match_token(&Token::Private) {
                is_public = false;
                has_explicit_visibility = true;
            } else if self.match_token(&Token::Static) {
                is_static = true;
            } else if self.match_token(&Token::Override) {
                is_override = true;
            } else {
                break;
            }
        }

        // Check if constructor: new(...) { ... } or constructor(...) { ... }
        let is_ctor = self.check(&Token::New)
            || (matches!(self.tokens.get(self.cursor).map(|(t, _)| t), Some(Token::Ident(id)) if id == "constructor")
                && self
                    .tokens
                    .get(self.cursor + 1)
                    .map(|(t, _)| t == &Token::LParen)
                    .unwrap_or(false));
        if is_ctor {
            let start_span = self.peek_span();
            if (has_explicit_visibility && !is_public) || is_static || is_override {
                return Err(Diagnostic::error(
                    "LANG-010",
                    "Constructors cannot have 'private', 'static', or 'override' modifiers",
                    start_span,
                ));
            }
            self.advance();
            self.expect(&Token::LParen, "Expected '(' for constructor parameters")?;
            let params = self.parse_param_list()?;
            self.expect(&Token::RParen, "Expected ')' after constructor parameters")?;
            let body = self.parse_block()?;
            let span = start_span.merge(body.span);
            return Ok(ClassMember::Constructor(ConstructorDecl {
                doc,
                params,
                body,
                span,
            }));
        }

        // Check if method: [async] func name(...) ...
        let is_async = self.match_token(&Token::Async);
        if self.check(&Token::Func) {
            let fn_span = self.peek_span();
            let effective_public = if has_explicit_visibility {
                is_public
            } else {
                true
            };
            let func_vis = if effective_public {
                Visibility::Public
            } else {
                Visibility::Private
            };
            let func = self.parse_function(doc, is_async, func_vis)?;
            let span = fn_span.merge(func.span);
            return Ok(ClassMember::Method(MethodDecl {
                // Methods default to public in every type form. Fields retain
                // the type-specific default: private in classes, public in
                // custom and struct declarations.
                is_public: effective_public,
                is_static,
                is_override,
                func,
                span,
            }));
        }

        if is_async {
            return Err(Diagnostic::error(
                "LANG-010",
                "Field declarations cannot be marked 'async'",
                self.prev_span(),
            ));
        }
        if is_override {
            return Err(Diagnostic::error(
                "LANG-010",
                "Field declarations cannot be marked 'override'",
                self.peek_span(),
            ));
        }

        // Otherwise, it must be a field:
        // Supports:
        // 1. `Type name [= init];`
        // 2. `name: Type [= init];` (with optional semicolon)
        let is_name_colon = matches!(
            self.tokens.get(self.cursor).map(|(t, _)| t),
            Some(Token::Ident(_))
        ) && self
            .tokens
            .get(self.cursor + 1)
            .map(|(t, _)| t == &Token::Colon)
            .unwrap_or(false);

        let (ty, field_name, field_span) = if is_name_colon {
            let (field_name, field_span) = self.expect_ident("Expected field name")?;
            self.expect(&Token::Colon, "Expected ':' after field name")?;
            let ty = self.parse_type()?;
            (ty, field_name, field_span)
        } else {
            let ty = self.parse_type()?;
            let (field_name, field_span) = self.expect_ident("Expected field name")?;
            (ty, field_name, field_span)
        };

        let init = if self.match_token(&Token::Assign) {
            Some(self.parse_expression(0)?)
        } else {
            None
        };
        let semi_span = if self.match_token(&Token::Semicolon) {
            self.prev_span()
        } else {
            ty.span
        };

        Ok(ClassMember::Field(FieldDecl {
            is_public,
            is_static,
            doc,
            ty,
            name: field_name,
            init,
            span: field_span.merge(semi_span),
        }))
    }

    // --- Tagged Union / Enum Parsing ---
    fn parse_enum(
        &mut self,
        doc: Option<String>,
        visibility: Visibility,
    ) -> Result<EnumDecl, Diagnostic> {
        let enum_span = self.expect(&Token::Enum, "Expected 'enum'")?;
        let (name, _) = self.expect_ident("Expected enum name")?;

        let mut generic_params = Vec::new();
        if self.match_token(&Token::Less) {
            loop {
                let (gp, _) = self.expect_ident("Expected generic parameter name")?;
                generic_params.push(gp);
                if !self.match_token(&Token::Comma) {
                    break;
                }
            }
            self.expect(&Token::Greater, "Expected '>' after generic parameters")?;
        }

        self.expect(&Token::LBrace, "Expected '{' to open enum body")?;

        let mut variants = Vec::new();
        let mut methods = Vec::new();

        while !self.check(&Token::RBrace) && !self.is_at_end() {
            let member_doc = self.parse_doc_comments();
            if self.check(&Token::RBrace) {
                break;
            }

            // Check if this entry is a method on the enum
            if matches!(
                self.peek_token(),
                Some(
                    Token::Public
                        | Token::Private
                        | Token::Static
                        | Token::Override
                        | Token::Async
                        | Token::Func
                )
            ) {
                let mut is_public = true;
                let mut is_static = false;
                let mut is_override = false;
                loop {
                    if self.match_token(&Token::Public) {
                        is_public = true;
                    } else if self.match_token(&Token::Private) {
                        is_public = false;
                    } else if self.match_token(&Token::Static) {
                        is_static = true;
                    } else if self.match_token(&Token::Override) {
                        is_override = true;
                    } else {
                        break;
                    }
                }
                let is_async = self.match_token(&Token::Async);
                let fn_span = self.peek_span();
                let func_vis = if is_public {
                    Visibility::Public
                } else {
                    Visibility::Private
                };
                let func = self.parse_function(member_doc, is_async, func_vis)?;
                let span = fn_span.merge(func.span);
                methods.push(MethodDecl {
                    is_public,
                    is_static,
                    is_override,
                    func,
                    span,
                });
                continue;
            }

            // Enum variant: `VariantName` or `VariantName(Type name, Type name2)` or `VariantName(Type, Type)`
            let (v_name, v_start) = self.expect_ident("Expected enum variant name")?;
            let mut fields = Vec::new();
            let mut v_end = v_start;
            if self.match_token(&Token::LParen) {
                let mut field_idx = 0usize;
                while !self.check(&Token::RParen) && !self.is_at_end() {
                    let f_ty = self.parse_type()?;
                    let (f_name, f_span) = if let Some(Token::Ident(_)) = self.peek_token() {
                        let (id, sp) = self.expect_ident("Expected enum payload field name")?;
                        (id, f_ty.span.merge(sp))
                    } else {
                        (format!("_{field_idx}"), f_ty.span)
                    };
                    fields.push(EnumField {
                        ty: f_ty,
                        name: f_name,
                        span: f_span,
                    });
                    field_idx += 1;
                    if !self.match_token(&Token::Comma) {
                        break;
                    }
                }
                v_end = self.expect(&Token::RParen, "Expected ')' after enum variant payload")?;
            }
            if !self.match_token(&Token::Comma) {
                let _ = self.match_token(&Token::Semicolon);
            }
            variants.push(EnumVariant {
                name: v_name,
                fields,
                doc: member_doc,
                span: v_start.merge(v_end),
            });
        }

        let rbrace_span = self.expect(&Token::RBrace, "Expected '}' to close enum body")?;
        Ok(EnumDecl {
            visibility,
            name,
            generic_params,
            doc,
            variants,
            methods,
            span: enum_span.merge(rbrace_span),
        })
    }

    // --- Function Parsing ---
    fn parse_function(
        &mut self,
        doc: Option<String>,
        is_async: bool,
        visibility: Visibility,
    ) -> Result<FunctionDecl, Diagnostic> {
        let func_span = self.expect(&Token::Func, "Expected 'func'")?;
        let (name, _) = self.expect_ident("Expected function name")?;
        let mut generic_params = Vec::new();
        if self.match_token(&Token::Less) {
            loop {
                let (gp, _) = self.expect_ident("Expected generic parameter name")?;
                generic_params.push(gp);
                if !self.match_token(&Token::Comma) {
                    break;
                }
            }
            self.expect(&Token::Greater, "Expected '>' after generic parameters")?;
        }
        self.expect(&Token::LParen, "Expected '(' after function name")?;
        let params = self.parse_param_list()?;
        self.expect(&Token::RParen, "Expected ')' after parameters")?;

        let return_type = if self.match_token(&Token::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };

        let body = self.parse_block()?;
        let span = func_span.merge(body.span);

        Ok(FunctionDecl {
            visibility,
            is_async,
            name,
            generic_params,
            doc,
            params,
            return_type,
            body,
            span,
        })
    }

    fn parse_param_list(&mut self) -> Result<Vec<Param>, Diagnostic> {
        let mut params = Vec::new();
        while !self.check(&Token::RParen) && !self.is_at_end() {
            if self.check(&Token::Dot)
                && matches!(
                    self.tokens.get(self.cursor + 1).map(|(t, _)| t),
                    Some(Token::Dot)
                )
                && matches!(
                    self.tokens.get(self.cursor + 2).map(|(t, _)| t),
                    Some(Token::Dot)
                )
            {
                let start = self.peek_span();
                self.advance();
                self.advance();
                let end = self.peek_span();
                self.advance();
                return Err(Diagnostic::error(
                    "FFI-004",
                    "Variadic parameters ('...') are not supported; wrap variadic C functions in a fixed-arity C helper",
                    start.merge(end),
                ));
            }
            let ty = self.parse_type()?;
            let (param_name, p_span) = self.expect_ident("Expected parameter name")?;
            params.push(Param {
                ty,
                name: param_name,
                span: p_span,
            });
            if !self.match_token(&Token::Comma) {
                break;
            }
        }
        Ok(params)
    }

    fn parse_type(&mut self) -> Result<TypeRef, Diagnostic> {
        let span = self.peek_span();
        if self.type_depth >= MAX_TYPE_DEPTH {
            return Err(Diagnostic::error(
                "LANG-010",
                format!("Maximum type nesting depth ({MAX_TYPE_DEPTH}) exceeded"),
                span,
            ));
        }
        self.enter_depth(span)?;
        self.type_depth += 1;
        let res = self.parse_type_inner();
        self.type_depth = self.type_depth.saturating_sub(1);
        self.exit_depth();
        res
    }

    fn parse_type_postfix(
        &mut self,
        start_span: Span,
        array_dims: &mut usize,
        postfix_mods: &mut Vec<TypePostfix>,
    ) -> Result<Span, Diagnostic> {
        let mut end_span = start_span;
        loop {
            if self.match_token(&Token::LBracket) {
                let rb_span = self.expect(&Token::RBracket, "Expected ']' for array type")?;
                *array_dims += 1;
                postfix_mods.push(TypePostfix::Array);
                end_span = rb_span;
                if *array_dims > MAX_ARRAY_DIMS {
                    return Err(Diagnostic::error(
                        "LANG-010",
                        format!("Maximum array nesting dimensions ({MAX_ARRAY_DIMS}) exceeded"),
                        rb_span,
                    ));
                }
            } else if self.match_token(&Token::Question) {
                let q_span = self.prev_span();
                if postfix_mods.last() == Some(&TypePostfix::Nullable) {
                    return Err(Diagnostic::error(
                        "NULL-004",
                        "Redundant double-nullable type 'T??' is not allowed; use 'T?'",
                        q_span,
                    ));
                }
                postfix_mods.push(TypePostfix::Nullable);
                end_span = q_span;
            } else if self.check(&Token::QuestionBracket) {
                // `T?[]` lexes as `?[`, `]` because `?[ ` is a single token for safe indexing.
                let qb_span = self.peek_span();
                if postfix_mods.last() == Some(&TypePostfix::Nullable) {
                    return Err(Diagnostic::error(
                        "NULL-004",
                        "Redundant double-nullable type 'T??' is not allowed; use 'T?'",
                        qb_span,
                    ));
                }
                self.advance();
                let rb_span = self.expect(&Token::RBracket, "Expected ']' after '?[' in type")?;
                postfix_mods.push(TypePostfix::Nullable);
                postfix_mods.push(TypePostfix::Array);
                *array_dims += 1;
                end_span = rb_span;
                if *array_dims > MAX_ARRAY_DIMS {
                    return Err(Diagnostic::error(
                        "LANG-010",
                        format!("Maximum array nesting dimensions ({MAX_ARRAY_DIMS}) exceeded"),
                        rb_span,
                    ));
                }
            } else if self.check(&Token::QuestionQuestion) {
                let qq_span = self.peek_span();
                return Err(Diagnostic::error(
                    "NULL-004",
                    "Redundant double-nullable type 'T??' is not allowed; use 'T?'",
                    qq_span,
                ));
            } else {
                break;
            }
        }
        Ok(end_span)
    }

    fn parse_type_inner(&mut self) -> Result<TypeRef, Diagnostic> {
        let span = self.peek_span();

        // Function type syntax: (T1, T2) => RetType, or grouped type: ((T1) => RetType)[] / ((T1) => RetType)?
        if self.match_token(&Token::LParen) {
            let mut fn_params = Vec::new();
            if !self.check(&Token::RParen) {
                loop {
                    fn_params.push(self.parse_type()?);
                    if !self.match_token(&Token::Comma) {
                        break;
                    }
                    if self.check(&Token::RParen) {
                        break;
                    }
                }
            }
            let rparen_span = self.expect(&Token::RParen, "Expected ')' in function type")?;
            if fn_params.len() == 1
                && !self.check(&Token::FatArrow)
                && matches!(
                    self.peek_token(),
                    Some(
                        Token::LBracket
                            | Token::Question
                            | Token::QuestionBracket
                            | Token::QuestionQuestion
                    )
                )
            {
                let mut grouped = fn_params.remove(0);
                if grouped.postfix_mods.is_empty() {
                    for _ in 0..grouped.array_dims {
                        grouped.postfix_mods.push(TypePostfix::Array);
                    }
                    if grouped.is_nullable {
                        grouped.postfix_mods.push(TypePostfix::Nullable);
                    }
                }
                let end_span = self.parse_type_postfix(
                    rparen_span,
                    &mut grouped.array_dims,
                    &mut grouped.postfix_mods,
                )?;
                grouped.is_nullable = grouped.postfix_mods.last() == Some(&TypePostfix::Nullable);
                grouped.is_array = grouped.array_dims > 0 && !grouped.is_nullable;
                grouped.span = span.merge(end_span);
                return Ok(grouped);
            }
            self.expect(&Token::FatArrow, "Expected '=>' in function type")?;
            let ret = self.parse_type()?;
            let mut end_span = ret.span;
            let mut array_dims = 0usize;
            let mut postfix_mods = Vec::new();
            if matches!(self.peek_token(), Some(Token::LBracket)) {
                end_span = self.parse_type_postfix(end_span, &mut array_dims, &mut postfix_mods)?;
            }
            let is_nullable = postfix_mods.last() == Some(&TypePostfix::Nullable);
            return Ok(TypeRef {
                name: "__fn".to_string(),
                generic_args: Vec::new(),
                is_array: array_dims > 0 && !is_nullable,
                array_dims,
                is_nullable,
                postfix_mods,
                fn_params: Some(fn_params),
                fn_return: Some(Box::new(ret)),
                span: span.merge(end_span),
            });
        }

        let name = match self.peek_token() {
            Some(Token::IntType) => {
                self.advance();
                "int".to_string()
            }
            Some(Token::FloatType) => {
                self.advance();
                "float".to_string()
            }
            Some(Token::BoolType) => {
                self.advance();
                "bool".to_string()
            }
            Some(Token::StringType) => {
                self.advance();
                "string".to_string()
            }
            Some(Token::VoidType) => {
                self.advance();
                "void".to_string()
            }
            Some(Token::Ident(custom)) => {
                let mut c = custom.clone();
                self.advance();
                while self.match_token(&Token::Dot) {
                    let (seg, _) = self.expect_ident("Expected type name segment after '.'")?;
                    c.push('_');
                    c.push_str(&seg);
                }
                c
            }
            _ => {
                return Err(Diagnostic::error(
                    "LANG-010",
                    format!("Expected type name (int, float, bool, string, void, function type, or custom class), found {:?}", self.peek_token()),
                    span,
                ));
            }
        };

        let mut generic_args = Vec::new();
        if self.match_token(&Token::Less) {
            loop {
                generic_args.push(self.parse_type()?);
                if !self.match_token(&Token::Comma) {
                    break;
                }
            }
            self.expect_generic_close("Expected '>' after generic type arguments")?;
        }

        let mut array_dims = 0usize;
        let mut postfix_mods = Vec::new();
        let end_span =
            self.parse_type_postfix(self.prev_span(), &mut array_dims, &mut postfix_mods)?;
        let is_nullable = postfix_mods.last() == Some(&TypePostfix::Nullable);

        Ok(TypeRef {
            name,
            generic_args,
            is_array: array_dims > 0 && !is_nullable,
            array_dims,
            is_nullable,
            postfix_mods,
            fn_params: None,
            fn_return: None,
            span: span.merge(end_span),
        })
    }

    fn parse_block(&mut self) -> Result<Block, Diagnostic> {
        self.enter_depth(self.peek_span())?;
        let res = self.parse_block_inner();
        self.exit_depth();
        res
    }

    fn parse_block_inner(&mut self) -> Result<Block, Diagnostic> {
        let lbrace_span = self.expect(&Token::LBrace, "Expected '{'")?;
        let mut statements = Vec::new();

        while !self.check(&Token::RBrace) && !self.is_at_end() {
            let start_cursor = self.cursor;
            match self.parse_statement() {
                Ok(stmt) => statements.push(stmt),
                Err(diag) => {
                    // Fail fast when hitting max nesting depth to avoid cascading errors.
                    if diag.message.contains("Maximum syntax nesting depth") {
                        return Err(diag);
                    }
                    self.errors.push(diag);
                    self.synchronize_statement();
                    if self.cursor == start_cursor && !self.is_at_end() {
                        self.advance();
                    }
                }
            }
        }

        let rbrace_span = self.expect(&Token::RBrace, "Expected '}'")?;
        Ok(Block {
            statements,
            span: lbrace_span.merge(rbrace_span),
        })
    }

    fn match_compound_assign_op(&mut self) -> Option<BinaryOp> {
        let op = match self.peek_token() {
            Some(Token::PlusEq) => BinaryOp::Add,
            Some(Token::MinusEq) => BinaryOp::Sub,
            Some(Token::StarEq) => BinaryOp::Mul,
            Some(Token::SlashEq) => BinaryOp::Div,
            Some(Token::PercentEq) => BinaryOp::Mod,
            _ => return None,
        };
        self.advance();
        Some(op)
    }

    // --- Statement Parsing ---
    fn parse_statement(&mut self) -> Result<Stmt, Diagnostic> {
        self.enter_depth(self.peek_span())?;
        let res = self.parse_statement_inner();
        self.exit_depth();
        res
    }

    fn parse_statement_inner(&mut self) -> Result<Stmt, Diagnostic> {
        // 1. Const variable declaration: `const int MAX = 100;` or `const func f = (int x) => x * 2;`
        if self.match_token(&Token::Const) {
            let ty = if self.match_token(&Token::Func) {
                TypeRef::simple("func", self.prev_span())
            } else {
                self.parse_type()?
            };
            let (name, name_span) = self.expect_ident("Expected variable name after 'const'")?;
            self.expect(&Token::Assign, "Expected '=' in variable declaration")?;
            let init = self.parse_expression(0)?;
            let semi_span =
                self.expect(&Token::Semicolon, "Expected ';' after variable declaration")?;
            return Ok(Stmt::VarDecl {
                is_const: true,
                ty,
                name,
                init,
                span: name_span.merge(semi_span),
            });
        }

        // 2. Return, Break, Continue statements
        if self.match_token(&Token::Return) {
            let ret_span = self.prev_span();
            let value = if !self.check(&Token::Semicolon) {
                Some(self.parse_expression(0)?)
            } else {
                None
            };
            let semi_span = self.expect(&Token::Semicolon, "Expected ';' after return")?;
            return Ok(Stmt::Return {
                value,
                span: ret_span.merge(semi_span),
            });
        }

        if self.match_token(&Token::Break) {
            let brk_span = self.prev_span();
            let semi_span = self.expect(&Token::Semicolon, "Expected ';' after break")?;
            return Ok(Stmt::Break {
                span: brk_span.merge(semi_span),
            });
        }

        if self.match_token(&Token::Continue) {
            let cont_span = self.prev_span();
            let semi_span = self.expect(&Token::Semicolon, "Expected ';' after continue")?;
            return Ok(Stmt::Continue {
                span: cont_span.merge(semi_span),
            });
        }

        // Throw statement: `throw <expr>;` or bare re-throw `throw;`
        if self.match_token(&Token::Throw) {
            let throw_span = self.prev_span();
            if self.match_token(&Token::Semicolon) {
                return Ok(Stmt::Throw {
                    expr: None,
                    span: throw_span.merge(self.prev_span()),
                });
            }
            let expr = self.parse_expression(0)?;
            let semi_span = self.expect(&Token::Semicolon, "Expected ';' after throw")?;
            return Ok(Stmt::Throw {
                expr: Some(expr),
                span: throw_span.merge(semi_span),
            });
        }

        // Try / Catch+ / Finally statement
        if self.match_token(&Token::Try) {
            let try_span = self.prev_span();
            let try_block = self.parse_block()?;

            let mut catches = Vec::new();
            while self.match_token(&Token::Catch) {
                let catch_kw_span = self.prev_span();
                let mut param = None;
                let mut param_type = None;
                if self.match_token(&Token::LParen) {
                    if self.is_start_of_type_decl(false) {
                        param_type = Some(self.parse_type()?);
                    }
                    let (p_name, _) =
                        self.expect_ident("Expected identifier for catch parameter")?;
                    param = Some(p_name);
                    self.expect(&Token::RParen, "Expected ')' after catch parameter")?;
                }
                let body = self.parse_block()?;
                let c_span = catch_kw_span.merge(body.span);
                catches.push(CatchClause {
                    param,
                    param_type,
                    body,
                    span: c_span,
                });
            }

            let mut finally_block = None;
            if self.match_token(&Token::Finally) {
                finally_block = Some(self.parse_block()?);
            }

            if catches.is_empty() && finally_block.is_none() {
                return Err(Diagnostic::error(
                    "LANG-010",
                    "Expected 'catch' or 'finally' block after 'try'",
                    try_span,
                ));
            }

            let end_span = if let Some(ref fb) = finally_block {
                fb.span
            } else if let Some(last_c) = catches.last() {
                last_c.span
            } else {
                try_block.span
            };

            return Ok(Stmt::TryCatch {
                try_block,
                catches,
                finally_block,
                span: try_span.merge(end_span),
            });
        }

        // 3. If statement
        if self.match_token(&Token::If) {
            let if_span = self.prev_span();
            let condition = self.parse_expression(0)?;
            let then_branch = self.parse_block()?;
            let else_branch = if self.match_token(&Token::Else) {
                if self.check(&Token::If) {
                    // else if ...
                    let nested_if = self.parse_statement()?;
                    Some(Block {
                        statements: vec![nested_if],
                        span: self.prev_span(),
                    })
                } else {
                    Some(self.parse_block()?)
                }
            } else {
                None
            };
            let span = if_span.merge(self.prev_span());
            return Ok(Stmt::If {
                condition,
                then_branch,
                else_branch,
                span,
            });
        }

        // 4. While loop
        if self.match_token(&Token::While) {
            let while_span = self.prev_span();
            let condition = self.parse_expression(0)?;
            let body = self.parse_block()?;
            let span = while_span.merge(body.span);
            return Ok(Stmt::While {
                condition,
                body,
                span,
            });
        }

        // 5. For loop
        if self.match_token(&Token::For) {
            let for_span = self.prev_span();
            let has_paren = self.match_token(&Token::LParen);

            // Check if it's "for item in iterable" or "for (item in iterable)"
            let is_for_in = if let Some(Token::Ident(_)) = self.peek_token() {
                self.tokens
                    .get(self.cursor + 1)
                    .is_some_and(|(t, _)| *t == Token::In)
            } else {
                false
            };

            if is_for_in {
                let (item_name, _) = self.expect_ident("Expected identifier in for-in loop")?;
                self.expect(&Token::In, "Expected 'in' in for-in loop")?;
                let iterable = self.parse_expression(0)?;
                if has_paren {
                    self.expect(&Token::RParen, "Expected ')' after for-in loop")?;
                }
                let body = self.parse_block()?;
                let span = for_span.merge(body.span);
                return Ok(Stmt::ForIn {
                    item_name,
                    iterable,
                    body,
                    span,
                });
            }

            // Standard for: for [init]; [cond]; [update] { body }
            let init = if self.match_token(&Token::Semicolon) {
                None
            } else if self.is_start_of_type_decl(true) {
                let ty = self.parse_type()?;
                let (name, name_span) = self.expect_ident("Expected variable name")?;
                self.expect(&Token::Assign, "Expected '=' in variable declaration")?;
                let init_expr = self.parse_expression(0)?;
                let semi_span = self.expect(&Token::Semicolon, "Expected ';' after for init")?;
                Some(Box::new(Stmt::VarDecl {
                    is_const: false,
                    ty,
                    name,
                    init: init_expr,
                    span: name_span.merge(semi_span),
                }))
            } else {
                let expr = self.parse_expression(0)?;
                if self.match_token(&Token::Assign) {
                    let val = self.parse_expression(0)?;
                    let semi_span =
                        self.expect(&Token::Semicolon, "Expected ';' after assignment")?;
                    Some(Box::new(Stmt::Assignment {
                        target: expr,
                        value: val,
                        span: semi_span,
                    }))
                } else if let Some(op) = self.match_compound_assign_op() {
                    let val = self.parse_expression(0)?;
                    let semi_span =
                        self.expect(&Token::Semicolon, "Expected ';' after compound assignment")?;
                    let span = expr.span().merge(semi_span);
                    Some(Box::new(Stmt::CompoundAssign {
                        op,
                        target: expr,
                        value: val,
                        span,
                    }))
                } else {
                    let semi_span =
                        self.expect(&Token::Semicolon, "Expected ';' after expression")?;
                    Some(Box::new(Stmt::Expr {
                        expr,
                        span: semi_span,
                    }))
                }
            };

            let condition = if self.check(&Token::Semicolon) {
                None
            } else {
                Some(self.parse_expression(0)?)
            };
            self.expect(&Token::Semicolon, "Expected ';' after for condition")?;

            let update = if (has_paren && self.check(&Token::RParen))
                || (!has_paren && self.check(&Token::LBrace))
            {
                None
            } else {
                let expr = self.parse_expression(0)?;
                if self.match_token(&Token::Assign) {
                    let val = self.parse_expression(0)?;
                    Some(Box::new(Stmt::Assignment {
                        target: expr,
                        value: val,
                        span: self.prev_span(),
                    }))
                } else if let Some(op) = self.match_compound_assign_op() {
                    let val = self.parse_expression(0)?;
                    let span = expr.span().merge(val.span());
                    Some(Box::new(Stmt::CompoundAssign {
                        op,
                        target: expr,
                        value: val,
                        span,
                    }))
                } else {
                    Some(Box::new(Stmt::Expr {
                        expr,
                        span: self.prev_span(),
                    }))
                }
            };

            if has_paren {
                self.expect(&Token::RParen, "Expected ')' after for loop header")?;
            }

            let body = self.parse_block()?;
            let span = for_span.merge(body.span);
            return Ok(Stmt::For {
                init,
                condition,
                update,
                body,
                span,
            });
        }

        // 5a-0. Contextual `match` statement: `match (expr) { ... }` or `match expr { ... }`
        if self.is_start_of_match() {
            let (scrutinee, arms, span) = self.parse_match_common()?;
            let _ = self.match_token(&Token::Semicolon);
            return Ok(Stmt::Match {
                scrutinee,
                arms,
                span,
            });
        }

        // 5a. Inferred function/lambda variable declaration: `func doubleIt = (int x) => x * 2;`
        if self.check(&Token::Func)
            && matches!(
                self.tokens.get(self.cursor + 1).map(|(t, _)| t),
                Some(Token::Ident(_))
            )
            && self.tokens.get(self.cursor + 2).map(|(t, _)| t) == Some(&Token::Assign)
        {
            let func_span = self.peek_span();
            self.advance();
            let ty = TypeRef::simple("func", func_span);
            let (name, name_span) = self.expect_ident("Expected variable name")?;
            self.expect(&Token::Assign, "Expected '=' in variable declaration")?;
            let init = self.parse_expression(0)?;
            let semi_span =
                self.expect(&Token::Semicolon, "Expected ';' after variable declaration")?;
            return Ok(Stmt::VarDecl {
                is_const: false,
                ty,
                name,
                init,
                span: func_span.merge(name_span).merge(semi_span),
            });
        }

        // 5b. Check if it's a typed variable declaration: e.g. "int x = 10;" or "Player p = ...;"
        if self.is_start_of_type_decl(true) {
            let ty = self.parse_type()?;
            let (name, name_span) = self.expect_ident("Expected variable name")?;
            self.expect(&Token::Assign, "Expected '=' in variable declaration")?;
            let init = self.parse_expression(0)?;
            let semi_span =
                self.expect(&Token::Semicolon, "Expected ';' after variable declaration")?;
            return Ok(Stmt::VarDecl {
                is_const: false,
                ty,
                name,
                init,
                span: name_span.merge(semi_span),
            });
        }

        // 6. Otherwise, it is an Expression, Assignment, or Compound Assignment statement:
        let expr = self.parse_expression(0)?;
        if self.match_token(&Token::Assign) {
            let val = self.parse_expression(0)?;
            let semi_span = self.expect(&Token::Semicolon, "Expected ';' after assignment")?;
            let span = expr.span().merge(semi_span);
            return Ok(Stmt::Assignment {
                target: expr,
                value: val,
                span,
            });
        }
        if let Some(op) = self.match_compound_assign_op() {
            let val = self.parse_expression(0)?;
            let semi_span =
                self.expect(&Token::Semicolon, "Expected ';' after compound assignment")?;
            let span = expr.span().merge(semi_span);
            return Ok(Stmt::CompoundAssign {
                op,
                target: expr,
                value: val,
                span,
            });
        }

        let semi_span = self.expect(&Token::Semicolon, "Expected ';' after expression")?;
        let span = expr.span().merge(semi_span);
        Ok(Stmt::Expr { expr, span })
    }

    /// Lookahead for a type syntax starting at `idx`, returning the index immediately after
    /// the type if it parses syntactically as a type.
    fn scan_type_end(&self, idx: usize) -> Option<usize> {
        self.scan_type_end_depth(idx, 0)
    }

    fn scan_type_end_depth(&self, mut idx: usize, type_depth: usize) -> Option<usize> {
        if type_depth >= MAX_TYPE_DEPTH {
            return None;
        }
        let tok = self.tokens.get(idx).map(|(t, _)| t)?;
        match tok {
            Token::LParen => {
                // Function type: (T1, T2) => RetType, or grouped function-type array: ((T1) => RetType)[]
                idx += 1;
                let mut item_count = 0usize;
                if self.tokens.get(idx).map(|(t, _)| t) != Some(&Token::RParen) {
                    loop {
                        idx = self.scan_type_end_depth(idx, type_depth + 1)?;
                        item_count += 1;
                        if self.tokens.get(idx).map(|(t, _)| t) == Some(&Token::Comma) {
                            idx += 1;
                            if self.tokens.get(idx).map(|(t, _)| t) == Some(&Token::RParen) {
                                break;
                            }
                        } else {
                            break;
                        }
                    }
                }
                if self.tokens.get(idx).map(|(t, _)| t) != Some(&Token::RParen) {
                    return None;
                }
                idx += 1;
                if self.tokens.get(idx).map(|(t, _)| t) == Some(&Token::FatArrow) {
                    idx += 1;
                    idx = self.scan_type_end_depth(idx, type_depth + 1)?;
                } else if item_count == 1
                    && matches!(
                        self.tokens.get(idx).map(|(t, _)| t),
                        Some(
                            Token::LBracket
                                | Token::Question
                                | Token::QuestionBracket
                                | Token::QuestionQuestion
                        )
                    )
                {
                    // Grouped type with postfix `[]` / `?` / `?[]`: e.g. `((Context) => void)[]`, `((int) => string)?`
                } else {
                    return None;
                }
            }
            Token::IntType
            | Token::FloatType
            | Token::BoolType
            | Token::StringType
            | Token::VoidType => {
                idx += 1;
            }
            Token::Ident(_) => {
                idx += 1;
                while self.tokens.get(idx).map(|(t, _)| t) == Some(&Token::Dot)
                    && matches!(
                        self.tokens.get(idx + 1).map(|(t, _)| t),
                        Some(Token::Ident(_))
                    )
                {
                    idx += 2;
                }
                if self.tokens.get(idx).map(|(t, _)| t) == Some(&Token::Less) {
                    let mut depth: i32 = 1;
                    idx += 1;
                    while idx < self.tokens.len() && depth > 0 {
                        if depth > MAX_TYPE_DEPTH as i32 {
                            return None;
                        }
                        match &self.tokens[idx].0 {
                            Token::Less => depth += 1,
                            Token::Greater => depth -= 1,
                            Token::GreaterGreater => {
                                if depth >= 2 {
                                    depth -= 2;
                                } else {
                                    return None;
                                }
                            }
                            Token::Ident(_)
                            | Token::Dot
                            | Token::IntType
                            | Token::FloatType
                            | Token::BoolType
                            | Token::StringType
                            | Token::VoidType
                            | Token::Comma
                            | Token::LBracket
                            | Token::RBracket
                            | Token::LParen
                            | Token::RParen
                            | Token::FatArrow
                            | Token::Question
                            | Token::QuestionBracket
                            | Token::QuestionQuestion => {}
                            _ => return None,
                        }
                        idx += 1;
                    }
                    if depth != 0 {
                        return None;
                    }
                }
            }
            _ => return None,
        }
        let mut dims = 0usize;
        loop {
            if self.tokens.get(idx).map(|(t, _)| t) == Some(&Token::LBracket)
                && self.tokens.get(idx + 1).map(|(t, _)| t) == Some(&Token::RBracket)
            {
                dims += 1;
                if dims > MAX_ARRAY_DIMS {
                    return None;
                }
                idx += 2;
            } else if self.tokens.get(idx).map(|(t, _)| t) == Some(&Token::Question) {
                idx += 1;
            } else if self.tokens.get(idx).map(|(t, _)| t) == Some(&Token::QuestionBracket)
                && self.tokens.get(idx + 1).map(|(t, _)| t) == Some(&Token::RBracket)
            {
                dims += 1;
                if dims > MAX_ARRAY_DIMS {
                    return None;
                }
                idx += 2;
            } else if self.tokens.get(idx).map(|(t, _)| t) == Some(&Token::QuestionQuestion) {
                idx += 1;
            } else {
                break;
            }
        }
        Some(idx)
    }

    /// Lookahead for `<TypeArgs>.Variant` starting at `start_idx` (which must point to `Token::Less`).
    /// Returns `Some(after_gt_idx)` only when balanced `<...>` of type tokens is immediately
    /// followed by `.Ident`, guaranteeing zero ambiguity with `<` comparisons.
    fn try_scan_generic_args_before_dot(&self, start_idx: usize) -> Option<usize> {
        if self.tokens.get(start_idx).map(|(t, _)| t) != Some(&Token::Less) {
            return None;
        }
        let mut idx = start_idx + 1;
        let mut depth: i32 = 1;
        while idx < self.tokens.len() && depth > 0 {
            if depth > MAX_TYPE_DEPTH as i32 {
                return None;
            }
            match &self.tokens[idx].0 {
                Token::Less => depth += 1,
                Token::Greater => depth -= 1,
                Token::GreaterGreater => {
                    if depth >= 2 {
                        depth -= 2;
                    } else {
                        return None;
                    }
                }
                Token::Ident(_)
                | Token::Dot
                | Token::IntType
                | Token::FloatType
                | Token::BoolType
                | Token::StringType
                | Token::VoidType
                | Token::Comma
                | Token::LBracket
                | Token::RBracket
                | Token::LParen
                | Token::RParen
                | Token::FatArrow
                | Token::Question
                | Token::QuestionBracket => {}
                _ => return None,
            }
            idx += 1;
        }
        if depth != 0 {
            return None;
        }
        if self.tokens.get(idx).map(|(t, _)| t) == Some(&Token::Dot)
            && matches!(
                self.tokens.get(idx + 1).map(|(t, _)| t),
                Some(Token::Ident(_))
            )
        {
            Some(idx)
        } else {
            None
        }
    }

    /// Contextual lookahead for `match (expr) { ... }` or `match expr { ... }`.
    /// Keeps `match` usable as a method/field/variable identifier (`router.match(...)`).
    fn is_start_of_match(&self) -> bool {
        let Some(Token::Ident(kw)) = self.peek_token() else {
            return false;
        };
        if kw != "match" {
            return false;
        }
        let Some((next_tok, _)) = self.tokens.get(self.cursor + 1) else {
            return false;
        };
        if *next_tok == Token::LParen {
            let mut idx = self.cursor + 2;
            let mut depth = 1usize;
            while idx < self.tokens.len() && depth > 0 {
                match &self.tokens[idx].0 {
                    Token::LParen => depth += 1,
                    Token::RParen => depth -= 1,
                    _ => {}
                }
                idx += 1;
            }
            return depth == 0 && self.tokens.get(idx).map(|(t, _)| t) == Some(&Token::LBrace);
        }
        // Unparenthesized form: `match expr { ... }`
        let starts_expr = matches!(
            next_tok,
            Token::Ident(_)
                | Token::This
                | Token::Super
                | Token::IntegerLit(_)
                | Token::FloatLit(_)
                | Token::StringLit(_)
                | Token::InterpolatedStringLit(_)
                | Token::True
                | Token::False
                | Token::Null
                | Token::New
                | Token::Await
                | Token::Minus
                | Token::Bang
                | Token::Tilde
                | Token::LBracket
        );
        if !starts_expr {
            return false;
        }
        let mut idx = self.cursor + 1;
        let mut paren = 0usize;
        let mut bracket = 0usize;
        while idx < self.tokens.len() {
            match &self.tokens[idx].0 {
                Token::LParen => paren += 1,
                Token::RParen => {
                    if paren == 0 {
                        return false;
                    }
                    paren -= 1;
                }
                Token::LBracket | Token::QuestionBracket => bracket += 1,
                Token::RBracket => {
                    if bracket == 0 {
                        return false;
                    }
                    bracket -= 1;
                }
                Token::LBrace if paren == 0 && bracket == 0 => return true,
                Token::Semicolon | Token::RBrace | Token::Comma | Token::FatArrow
                    if paren == 0 && bracket == 0 =>
                {
                    return false;
                }
                _ => {}
            }
            idx += 1;
        }
        false
    }

    #[inline(never)]
    fn parse_match_common(&mut self) -> Result<(Expr, Vec<MatchArm>, Span), Diagnostic> {
        self.enter_depth(self.peek_span())?;
        let res = self.parse_match_common_inner();
        self.exit_depth();
        res
    }

    fn parse_match_common_inner(&mut self) -> Result<(Expr, Vec<MatchArm>, Span), Diagnostic> {
        let match_span = self.peek_span();
        self.advance(); // consume contextual 'match'

        let scrutinee = if self.match_token(&Token::LParen) {
            let e = self.parse_expression(0)?;
            self.expect(&Token::RParen, "Expected ')' after match scrutinee")?;
            e
        } else {
            self.parse_expression(0)?
        };

        self.expect(&Token::LBrace, "Expected '{' to open match arms")?;
        let mut arms = Vec::new();
        while !self.check(&Token::RBrace) && !self.is_at_end() {
            let arm_start = self.peek_span();
            let mut patterns = vec![self.parse_pattern()?];
            while self.match_token(&Token::Pipe) {
                patterns.push(self.parse_pattern()?);
            }

            let guard = if self.match_token(&Token::If) {
                Some(self.parse_expression(0)?)
            } else {
                None
            };

            self.expect(&Token::FatArrow, "Expected '=>' after match pattern")?;

            let body = if self.check(&Token::LBrace) {
                self.parse_match_arm_block()?
            } else if self.check(&Token::Throw)
                || self.check(&Token::Return)
                || self.check(&Token::Break)
                || self.check(&Token::Continue)
            {
                // Allow concise diverging arms like `null => throw ...`, `0 => return 1`, `2 => break,`
                let st_start = self.peek_span();
                let stmt = if self.match_token(&Token::Throw) {
                    if self.check(&Token::Comma)
                        || self.check(&Token::Semicolon)
                        || self.check(&Token::RBrace)
                    {
                        Stmt::Throw {
                            expr: None,
                            span: st_start,
                        }
                    } else {
                        let e = self.parse_expression(0)?;
                        let sp = st_start.merge(e.span());
                        Stmt::Throw {
                            expr: Some(e),
                            span: sp,
                        }
                    }
                } else if self.match_token(&Token::Break) {
                    Stmt::Break { span: st_start }
                } else if self.match_token(&Token::Continue) {
                    Stmt::Continue { span: st_start }
                } else {
                    self.advance(); // consume return
                    if self.check(&Token::Comma)
                        || self.check(&Token::Semicolon)
                        || self.check(&Token::RBrace)
                    {
                        Stmt::Return {
                            value: None,
                            span: st_start,
                        }
                    } else {
                        let e = self.parse_expression(0)?;
                        let sp = st_start.merge(e.span());
                        Stmt::Return {
                            value: Some(e),
                            span: sp,
                        }
                    }
                };
                let sp = stmt.span();
                MatchArmBody::Block {
                    stmts: vec![stmt],
                    tail_expr: None,
                    span: sp,
                }
            } else {
                MatchArmBody::Expr(Box::new(self.parse_expression(0)?))
            };

            let arm_end = body.span();
            let _ = self.match_token(&Token::Comma) || self.match_token(&Token::Semicolon);
            arms.push(MatchArm {
                patterns,
                guard,
                body,
                span: arm_start.merge(arm_end),
            });
        }
        let rbrace_span = self.expect(&Token::RBrace, "Expected '}' to close match expression")?;
        Ok((scrutinee, arms, match_span.merge(rbrace_span)))
    }

    fn parse_pattern(&mut self) -> Result<Pattern, Diagnostic> {
        let span = self.peek_span();
        match self.peek_token().cloned() {
            Some(Token::Null) => {
                self.advance();
                Ok(Pattern::Null(span))
            }
            Some(Token::True) => {
                self.advance();
                Ok(Pattern::BoolLit(true, span))
            }
            Some(Token::False) => {
                self.advance();
                Ok(Pattern::BoolLit(false, span))
            }
            Some(Token::IntegerLit(v)) => {
                self.advance();
                if v > i64::MAX as u64 {
                    return Err(Diagnostic::error(
                        "LANG-010",
                        format!("Integer pattern '{v}' overflows signed 64-bit integer range"),
                        span,
                    ));
                }
                Ok(Pattern::IntLit(v as i64, span))
            }
            Some(Token::Minus) => {
                self.advance();
                if let Some(Token::IntegerLit(v)) = self.peek_token().cloned() {
                    let end = self.peek_span();
                    self.advance();
                    let val = if v == 9223372036854775808u64 {
                        i64::MIN
                    } else if v <= i64::MAX as u64 {
                        -(v as i64)
                    } else {
                        return Err(Diagnostic::error(
                            "LANG-010",
                            format!("Integer pattern '-{v}' overflows signed 64-bit integer range"),
                            span.merge(end),
                        ));
                    };
                    Ok(Pattern::IntLit(val, span.merge(end)))
                } else {
                    Err(Diagnostic::error(
                        "LANG-010",
                        "Expected integer literal after '-' in match pattern",
                        self.peek_span(),
                    ))
                }
            }
            Some(Token::StringLit(s)) => {
                self.advance();
                Ok(Pattern::StringLit(s, span))
            }
            Some(Token::Ident(name)) => {
                self.advance();
                if name == "_" {
                    return Ok(Pattern::Wildcard(span));
                }

                // Check for Enum.Variant or ns.Enum.Variant or Enum<T, E>.Variant
                let mut generic_args = Vec::new();
                if self.try_scan_generic_args_before_dot(self.cursor).is_some() {
                    self.advance(); // consume '<'
                    loop {
                        generic_args.push(self.parse_type()?);
                        if !self.match_token(&Token::Comma) {
                            break;
                        }
                    }
                    self.expect_generic_close("Expected '>' after generic enum pattern arguments")?;
                }

                if self.match_token(&Token::Dot) {
                    let mut segments = vec![name];
                    let (seg, mut end_span) =
                        self.expect_ident("Expected variant name after '.' in pattern")?;
                    segments.push(seg);
                    while self.match_token(&Token::Dot) {
                        let (next_seg, next_sp) =
                            self.expect_ident("Expected identifier after '.' in pattern")?;
                        segments.push(next_seg);
                        end_span = next_sp;
                    }
                    let variant = segments.pop().unwrap();
                    let enum_name = segments.join("_");

                    let mut bindings = Vec::new();
                    let mut has_parens = false;
                    if self.match_token(&Token::LParen) {
                        has_parens = true;
                        while !self.check(&Token::RParen) && !self.is_at_end() {
                            let (b_name, b_span) = self.expect_ident(
                                "Expected binding identifier or '_' in enum variant pattern",
                            )?;
                            if b_name == "_" {
                                bindings.push(PatternBinding::Wildcard(b_span));
                            } else {
                                bindings.push(PatternBinding::Ident(b_name, b_span));
                            }
                            if !self.match_token(&Token::Comma) {
                                break;
                            }
                        }
                        end_span = self
                            .expect(&Token::RParen, "Expected ')' after enum pattern bindings")?;
                    }
                    return Ok(Pattern::EnumVariant {
                        enum_name,
                        generic_args,
                        variant,
                        bindings,
                        has_parens,
                        span: span.merge(end_span),
                    });
                }

                Ok(Pattern::Binding(name, span))
            }
            other => Err(Diagnostic::error(
                "LANG-010",
                format!("Expected match pattern, found {other:?}"),
                span,
            )),
        }
    }

    fn parse_match_arm_block(&mut self) -> Result<MatchArmBody, Diagnostic> {
        let lbrace = self.expect(&Token::LBrace, "Expected '{' for match arm block")?;
        let mut stmts = Vec::new();
        let mut tail_expr = None;

        while !self.check(&Token::RBrace) && !self.is_at_end() {
            if self.is_start_of_match() {
                let (scrutinee, arms, sp) = self.parse_match_common()?;
                if self.check(&Token::RBrace) {
                    tail_expr = Some(Box::new(Expr::Match {
                        scrutinee: Box::new(scrutinee),
                        arms,
                        span: sp,
                    }));
                    break;
                }
                let _ = self.match_token(&Token::Semicolon);
                stmts.push(Stmt::Match {
                    scrutinee,
                    arms,
                    span: sp,
                });
                continue;
            }
            let is_stmt_start = matches!(
                self.peek_token(),
                Some(
                    Token::Const
                        | Token::Return
                        | Token::Break
                        | Token::Continue
                        | Token::If
                        | Token::While
                        | Token::For
                        | Token::Try
                        | Token::Throw
                )
            ) || (self.check(&Token::Func)
                && matches!(
                    self.tokens.get(self.cursor + 1).map(|(t, _)| t),
                    Some(Token::Ident(_))
                )
                && self.tokens.get(self.cursor + 2).map(|(t, _)| t) == Some(&Token::Assign))
                || self.is_start_of_type_decl(true);

            if is_stmt_start {
                stmts.push(self.parse_statement()?);
                continue;
            }

            let expr = self.parse_expression(0)?;
            if self.match_token(&Token::Assign) {
                let val = self.parse_expression(0)?;
                let semi = self.expect(&Token::Semicolon, "Expected ';' after assignment")?;
                let sp = expr.span().merge(semi);
                stmts.push(Stmt::Assignment {
                    target: expr,
                    value: val,
                    span: sp,
                });
            } else if let Some(op) = self.match_compound_assign_op() {
                let val = self.parse_expression(0)?;
                let semi =
                    self.expect(&Token::Semicolon, "Expected ';' after compound assignment")?;
                let sp = expr.span().merge(semi);
                stmts.push(Stmt::CompoundAssign {
                    op,
                    target: expr,
                    value: val,
                    span: sp,
                });
            } else if self.match_token(&Token::Semicolon) {
                let semi = self.prev_span();
                let sp = expr.span().merge(semi);
                stmts.push(Stmt::Expr { expr, span: sp });
            } else if self.check(&Token::RBrace) {
                tail_expr = Some(Box::new(expr));
                break;
            } else {
                return Err(Diagnostic::error(
                    "LANG-010",
                    "Expected ';' or '}' after expression in match arm block",
                    self.peek_span(),
                ));
            }
        }

        let rbrace = self.expect(&Token::RBrace, "Expected '}' to close match arm block")?;
        Ok(MatchArmBody::Block {
            stmts,
            tail_expr,
            span: lbrace.merge(rbrace),
        })
    }

    /// Returns true if the current position starts a typed declaration (`Type name ...`).
    /// When `require_assign` is true (statement / for-init), requires `=` after `name`
    /// so expressions like `a < b > c;` are never misclassified as generic variable declarations.
    fn is_start_of_type_decl(&self, require_assign: bool) -> bool {
        if matches!(
            self.peek_token(),
            Some(Token::IntType | Token::FloatType | Token::BoolType | Token::StringType)
        ) {
            return true;
        }
        let Some(after_type) = self.scan_type_end(self.cursor) else {
            return false;
        };
        if !matches!(
            self.tokens.get(after_type).map(|(t, _)| t),
            Some(Token::Ident(_))
        ) {
            return false;
        }
        if require_assign {
            self.tokens.get(after_type + 1).map(|(t, _)| t) == Some(&Token::Assign)
        } else {
            matches!(
                self.tokens.get(after_type + 1).map(|(t, _)| t),
                Some(Token::Comma | Token::RParen)
            )
        }
    }

    // --- Pratt Parser for Expressions ---
    fn parse_expression(&mut self, min_bp: u8) -> Result<Expr, Diagnostic> {
        self.enter_depth(self.peek_span())?;
        let res = self.parse_expression_inner(min_bp);
        self.exit_depth();
        res
    }

    fn parse_expression_inner(&mut self, min_bp: u8) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_primary()?;
        let mut chain_steps: usize = 0;

        loop {
            // Bound iterative left-leaning chains (e.g. `1+1+1+...` or `a.b.c...`) so
            // downstream recursive AST passes & `Drop for Expr` can never stack-overflow.
            if self.depth + chain_steps >= MAX_EXPR_CHAIN_DEPTH {
                return Err(Diagnostic::error(
                    "LANG-010",
                    format!(
                        "Maximum expression nesting/chain depth ({MAX_EXPR_CHAIN_DEPTH}) exceeded"
                    ),
                    self.peek_span(),
                ));
            }

            // Check for member access / method call: object.member or object.method(args)
            if self.match_token(&Token::Dot) {
                chain_steps += 1;
                let (member, m_span) =
                    self.expect_ident("Expected property or method name after '.'")?;
                if self.match_token(&Token::LParen) {
                    let args = self.parse_arg_list()?;
                    let rparen_span =
                        self.expect(&Token::RParen, "Expected ')' after method arguments")?;
                    let span = left.span().merge(rparen_span);
                    left = Expr::Call {
                        callee: Box::new(Expr::MemberAccess {
                            object: Box::new(left),
                            member,
                            span: m_span,
                        }),
                        args,
                        span,
                    };
                } else {
                    let span = left.span().merge(m_span);
                    left = Expr::MemberAccess {
                        object: Box::new(left),
                        member,
                        span,
                    };
                }
                continue;
            }

            // Check for direct function call: foo(a, b)
            if self.match_token(&Token::LParen) {
                chain_steps += 1;
                let args = self.parse_arg_list()?;
                let rparen_span =
                    self.expect(&Token::RParen, "Expected ')' after function arguments")?;
                let span = left.span().merge(rparen_span);
                left = Expr::Call {
                    callee: Box::new(left),
                    args,
                    span,
                };
                continue;
            }

            // Check for index access: arr[i]
            if self.match_token(&Token::LBracket) {
                chain_steps += 1;
                let index = self.parse_expression(0)?;
                let rbracket_span = self.expect(&Token::RBracket, "Expected ']' after index")?;
                let span = left.span().merge(rbracket_span);
                left = Expr::Index {
                    array: Box::new(left),
                    index: Box::new(index),
                    span,
                };
                continue;
            }

            // Check for safe navigation: object?.member or object?.method(args)
            if self.match_token(&Token::QuestionDot) {
                chain_steps += 1;
                let (member, m_span) =
                    self.expect_ident("Expected property or method name after '?.'")?;
                if self.match_token(&Token::LParen) {
                    let args = self.parse_arg_list()?;
                    let rparen_span =
                        self.expect(&Token::RParen, "Expected ')' after safe method arguments")?;
                    let span = left.span().merge(rparen_span);
                    left = Expr::SafeCall {
                        object: Box::new(left),
                        member,
                        args,
                        span,
                    };
                } else {
                    let span = left.span().merge(m_span);
                    left = Expr::SafeMemberAccess {
                        object: Box::new(left),
                        member,
                        span,
                    };
                }
                continue;
            }

            // Check for safe index access: arr?[i]
            if self.match_token(&Token::QuestionBracket) {
                chain_steps += 1;
                let index = self.parse_expression(0)?;
                let rbracket_span =
                    self.expect(&Token::RBracket, "Expected ']' after safe index")?;
                let span = left.span().merge(rbracket_span);
                left = Expr::SafeIndex {
                    array: Box::new(left),
                    index: Box::new(index),
                    span,
                };
                continue;
            }

            // Check for postfix non-null assertion: expr!
            if self.match_token(&Token::Bang) {
                chain_steps += 1;
                let bang_span = self.prev_span();
                let span = left.span().merge(bang_span);
                left = Expr::NonNullAssert {
                    expr: Box::new(left),
                    span,
                };
                continue;
            }

            // Check for short-circuiting null coalescing: lhs ?? rhs (right-associative, below ||)
            if self.check(&Token::QuestionQuestion) {
                let (l_bp, r_bp) = (2u8, 1u8);
                if l_bp < min_bp {
                    break;
                }
                self.advance();
                chain_steps += 1;
                let right = self.parse_expression(r_bp)?;
                let span = left.span().merge(right.span());
                left = Expr::NullCoalesce {
                    left: Box::new(left),
                    right: Box::new(right),
                    span,
                };
                continue;
            }

            // Check for binary operators
            let op = match self.peek_token() {
                Some(Token::Plus) => BinaryOp::Add,
                Some(Token::Minus) => BinaryOp::Sub,
                Some(Token::Star) => BinaryOp::Mul,
                Some(Token::Slash) => BinaryOp::Div,
                Some(Token::Percent) => BinaryOp::Mod,
                Some(Token::Amp) => BinaryOp::BitwiseAnd,
                Some(Token::Pipe) => BinaryOp::BitwiseOr,
                Some(Token::Caret) => BinaryOp::BitwiseXor,
                Some(Token::LessLess) => BinaryOp::Shl,
                Some(Token::GreaterGreater) => BinaryOp::Shr,
                Some(Token::EqualEqual) => BinaryOp::EqualEqual,
                Some(Token::NotEqual) => BinaryOp::NotEqual,
                Some(Token::Less) => BinaryOp::Less,
                Some(Token::LessEqual) => BinaryOp::LessEqual,
                Some(Token::Greater) => BinaryOp::Greater,
                Some(Token::GreaterEqual) => BinaryOp::GreaterEqual,
                Some(Token::AmpAmp) => BinaryOp::And,
                Some(Token::PipePipe) => BinaryOp::Or,
                _ => break,
            };

            let (l_bp, r_bp) = self.infix_binding_power(op);
            if l_bp < min_bp {
                break;
            }

            self.advance(); // consume operator
            chain_steps += 1;
            let right = self.parse_expression(r_bp)?;
            let span = left.span().merge(right.span());
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
                span,
            };
        }

        Ok(left)
    }

    fn infix_binding_power(&self, op: BinaryOp) -> (u8, u8) {
        match op {
            BinaryOp::Or => (3, 4),
            BinaryOp::And => (5, 6),
            BinaryOp::BitwiseOr => (7, 8),
            BinaryOp::BitwiseXor => (9, 10),
            BinaryOp::BitwiseAnd => (11, 12),
            BinaryOp::EqualEqual | BinaryOp::NotEqual => (13, 14),
            BinaryOp::Less | BinaryOp::LessEqual | BinaryOp::Greater | BinaryOp::GreaterEqual => {
                (15, 16)
            }
            BinaryOp::Shl | BinaryOp::Shr => (17, 18),
            BinaryOp::Add | BinaryOp::Sub => (19, 20),
            BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod => (21, 22),
        }
    }

    fn parse_primary(&mut self) -> Result<Expr, Diagnostic> {
        let span = self.peek_span();
        match self.peek_token() {
            Some(Token::IntegerLit(val)) => {
                let val = *val;
                self.advance();
                if val > i64::MAX as u64 {
                    return Err(Diagnostic::error(
                        "LANG-010",
                        format!("Integer literal '{val}' overflows signed 64-bit integer range"),
                        span,
                    ));
                }
                Ok(Expr::Integer(val as i64, span))
            }
            Some(Token::FloatLit(val)) => {
                let val = *val;
                self.advance();
                Ok(Expr::Float(val, span))
            }
            Some(Token::StringLit(val)) => {
                let s = val.clone();
                self.advance();
                Ok(Expr::StringLit(s, span))
            }
            Some(Token::InterpolatedStringLit(val)) => {
                let s = val.clone();
                self.advance();
                self.parse_interpolated_string(&s, span)
            }
            Some(Token::Await) => {
                let await_span = self.peek_span();
                self.advance(); // consume 'await'
                let expr = self.parse_expression(23)?;
                let span = await_span.merge(expr.span());
                Ok(Expr::Await {
                    expr: Box::new(expr),
                    span,
                })
            }
            Some(Token::Minus) => {
                let minus_span = self.peek_span();
                self.advance(); // consume '-'
                                // Handle i64::MIN (-9223372036854775808) cleanly before overflow check.
                if let Some(Token::IntegerLit(9223372036854775808u64)) = self.peek_token() {
                    let lit_span = self.peek_span();
                    self.advance();
                    return Ok(Expr::Integer(i64::MIN, minus_span.merge(lit_span)));
                }
                let expr = self.parse_expression(23)?;
                match expr {
                    Expr::Integer(val, span) => {
                        Ok(Expr::Integer(val.wrapping_neg(), minus_span.merge(span)))
                    }
                    Expr::Float(val, span) => Ok(Expr::Float(-val, minus_span.merge(span))),
                    other => {
                        let span = minus_span.merge(other.span());
                        Ok(Expr::Unary {
                            op: UnaryOp::Neg,
                            expr: Box::new(other),
                            span,
                        })
                    }
                }
            }
            Some(Token::Bang) => {
                let bang_span = self.peek_span();
                self.advance(); // consume '!'
                let expr = self.parse_expression(23)?;
                let span = bang_span.merge(expr.span());
                Ok(Expr::Unary {
                    op: UnaryOp::Not,
                    expr: Box::new(expr),
                    span,
                })
            }
            Some(Token::Tilde) => {
                let tilde_span = self.peek_span();
                self.advance(); // consume '~'
                let expr = self.parse_expression(23)?;
                let span = tilde_span.merge(expr.span());
                Ok(Expr::Unary {
                    op: UnaryOp::BitNot,
                    expr: Box::new(expr),
                    span,
                })
            }
            Some(Token::True) => {
                self.advance();
                Ok(Expr::BoolLit(true, span))
            }
            Some(Token::False) => {
                self.advance();
                Ok(Expr::BoolLit(false, span))
            }
            Some(Token::Null) => {
                self.advance();
                Ok(Expr::Null(span))
            }
            Some(Token::This) => {
                self.advance();
                Ok(Expr::This(span))
            }
            Some(Token::Super) => {
                self.advance();
                Ok(Expr::Super(span))
            }
            Some(Token::New) => self.parse_new_expr(span),
            Some(Token::Ident(name)) => {
                // Contextual match expression: `match (x) { ... }` or `match x { ... }`
                if name == "match" && self.is_start_of_match() {
                    let (scrutinee, arms, sp) = self.parse_match_common()?;
                    return Ok(Expr::Match {
                        scrutinee: Box::new(scrutinee),
                        arms,
                        span: sp,
                    });
                }
                if let Some(next_tok) = self.tokens.get(self.cursor + 1).map(|(t, _)| t) {
                    if *next_tok == Token::FatArrow {
                        let name = name.clone();
                        return self.parse_single_ident_lambda(name, span);
                    }
                }
                // Generic enum/type member access: `Result<int, string>.Ok`
                if self
                    .try_scan_generic_args_before_dot(self.cursor + 1)
                    .is_some()
                {
                    let base = name.clone();
                    return self.parse_generic_member_expr(base, span);
                }
                let name = name.clone();
                self.advance();
                Ok(Expr::Variable(name, span))
            }
            Some(Token::LParen) => {
                let is_lambda = {
                    let mut depth = 1;
                    let mut idx = self.cursor + 1;
                    while idx < self.tokens.len() && depth > 0 {
                        if self.tokens[idx].0 == Token::LParen {
                            depth += 1;
                        } else if self.tokens[idx].0 == Token::RParen {
                            depth -= 1;
                        }
                        idx += 1;
                    }
                    depth == 0 && idx < self.tokens.len() && self.tokens[idx].0 == Token::FatArrow
                };

                if is_lambda {
                    return self.parse_paren_lambda_expr(span);
                }

                self.advance();
                let expr = self.parse_expression(0)?;
                self.expect(&Token::RParen, "Expected ')'")?;
                Ok(expr)
            }
            Some(Token::LBracket) => {
                let lbracket_span = self.peek_span();
                self.advance(); // consume '['
                let mut elements = Vec::new();
                while !self.check(&Token::RBracket) && !self.is_at_end() {
                    elements.push(self.parse_expression(0)?);
                    if !self.match_token(&Token::Comma) {
                        break;
                    }
                }
                let rbracket_span =
                    self.expect(&Token::RBracket, "Expected ']' at end of array literal")?;
                Ok(Expr::ArrayLit {
                    elements,
                    span: lbracket_span.merge(rbracket_span),
                })
            }
            _ => Err(Diagnostic::error(
                "LANG-010",
                format!("Expected expression, found {:?}", self.peek_token()),
                span,
            )),
        }
    }

    #[inline(never)]
    fn parse_new_expr(&mut self, span: Span) -> Result<Expr, Diagnostic> {
        self.advance(); // consume 'new'
        let (mut class_name, _) = self.expect_ident("Expected class name after 'new'")?;
        while self.match_token(&Token::Dot) {
            let (seg, _) = self.expect_ident("Expected class name segment after '.'")?;
            class_name.push('_');
            class_name.push_str(&seg);
        }
        let mut generic_args = Vec::new();
        if self.match_token(&Token::Less) {
            loop {
                generic_args.push(self.parse_type()?);
                if !self.match_token(&Token::Comma) {
                    break;
                }
            }
            self.expect_generic_close("Expected '>' after generic type arguments")?;
        }
        self.expect(&Token::LParen, "Expected '(' for constructor arguments")?;
        let args = self.parse_arg_list()?;
        let rparen_span =
            self.expect(&Token::RParen, "Expected ')' after constructor arguments")?;
        Ok(Expr::New {
            class_name,
            generic_args,
            args,
            span: span.merge(rparen_span),
        })
    }

    #[inline(never)]
    fn parse_single_ident_lambda(
        &mut self,
        name: String,
        id_span: Span,
    ) -> Result<Expr, Diagnostic> {
        self.advance(); // consume ident
        self.advance(); // consume '=>'
        let (body_expr, body_block) = if self.check(&Token::LBrace) {
            (None, Some(self.parse_block()?))
        } else {
            (Some(Box::new(self.parse_expression(0)?)), None)
        };
        let end_span = body_expr
            .as_ref()
            .map(|e| e.span())
            .unwrap_or_else(|| body_block.as_ref().unwrap().span);
        Ok(Expr::Lambda {
            params: vec![Param {
                ty: TypeRef::simple("any", id_span),
                name,
                span: id_span,
            }],
            body_expr,
            body_block,
            span: id_span.merge(end_span),
        })
    }

    #[inline(never)]
    fn parse_generic_member_expr(&mut self, base: String, span: Span) -> Result<Expr, Diagnostic> {
        self.advance(); // consume ident
        self.advance(); // consume '<'
        let mut generic_args = Vec::new();
        loop {
            generic_args.push(self.parse_type()?);
            if !self.match_token(&Token::Comma) {
                break;
            }
        }
        self.expect_generic_close("Expected '>' after generic type arguments")?;
        self.expect(&Token::Dot, "Expected '.' after generic type arguments")?;
        let (member, m_span) = self.expect_ident("Expected variant or member name after '.'")?;
        Ok(Expr::GenericMember {
            base,
            generic_args,
            member,
            span: span.merge(m_span),
        })
    }

    #[inline(never)]
    fn parse_paren_lambda_expr(&mut self, lparen_span: Span) -> Result<Expr, Diagnostic> {
        self.advance(); // consume '('
        let mut params = Vec::new();
        if !self.check(&Token::RParen) {
            loop {
                if self.is_start_of_type_decl(false) {
                    let ty = self.parse_type()?;
                    let (p_name, p_span) = self.expect_ident("Expected parameter name")?;
                    params.push(Param {
                        ty,
                        name: p_name,
                        span: p_span,
                    });
                } else {
                    let (p_name, p_span) = self.expect_ident("Expected parameter name")?;
                    params.push(Param {
                        ty: TypeRef::simple("any", p_span),
                        name: p_name,
                        span: p_span,
                    });
                }
                if !self.match_token(&Token::Comma) {
                    break;
                }
                if self.check(&Token::RParen) {
                    break;
                }
            }
        }
        self.expect(&Token::RParen, "Expected ')' after lambda parameters")?;
        self.expect(&Token::FatArrow, "Expected '=>' in lambda")?;

        let (body_expr, body_block) = if self.check(&Token::LBrace) {
            (None, Some(self.parse_block()?))
        } else {
            (Some(Box::new(self.parse_expression(0)?)), None)
        };
        let end_span = body_expr
            .as_ref()
            .map(|e| e.span())
            .unwrap_or_else(|| body_block.as_ref().unwrap().span);
        Ok(Expr::Lambda {
            params,
            body_expr,
            body_block,
            span: lparen_span.merge(end_span),
        })
    }

    fn parse_interpolated_string(&mut self, raw: &str, span: Span) -> Result<Expr, Diagnostic> {
        self.enter_depth(span)?;
        let res = self.parse_interpolated_string_inner(raw, span);
        self.exit_depth();
        res
    }

    fn parse_interpolated_string_inner(
        &mut self,
        raw: &str,
        span: Span,
    ) -> Result<Expr, Diagnostic> {
        let mut pieces: Vec<Expr> = Vec::new();
        let mut chars = raw.char_indices().peekable();
        let mut lit_raw = String::new();
        // Raw content inside $"..." starts 2 bytes after span.start (`$"`)
        let content_base = span.start.saturating_add(2);

        while let Some((byte_idx, c)) = chars.next() {
            if c == '\\' {
                lit_raw.push('\\');
                if let Some((_, next_c)) = chars.next() {
                    lit_raw.push(next_c);
                }
            } else if c == '{' {
                if !lit_raw.is_empty() {
                    let unescaped =
                        crate::token::unescape_string_body(&lit_raw, true).ok_or_else(|| {
                            Diagnostic::error(
                                "LANG-010",
                                "Invalid escape sequence in interpolated string",
                                span,
                            )
                        })?;
                    pieces.push(Expr::StringLit(unescaped, span));
                    lit_raw.clear();
                }
                let expr_start_offset = content_base.saturating_add(byte_idx + 1);
                let mut expr_str = String::new();
                let mut depth = 1usize;
                let mut in_quotes = false;
                while let Some((_, ec)) = chars.next() {
                    if ec == '\\' {
                        match chars.next() {
                            Some((_, '"')) => {
                                in_quotes = !in_quotes;
                                expr_str.push('"');
                            }
                            Some((_, escaped)) => {
                                expr_str.push('\\');
                                expr_str.push(escaped);
                            }
                            None => expr_str.push('\\'),
                        }
                    } else if ec == '"' {
                        in_quotes = !in_quotes;
                        expr_str.push('"');
                    } else if !in_quotes && ec == '{' {
                        depth += 1;
                        expr_str.push('{');
                    } else if !in_quotes && ec == '}' {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                        expr_str.push('}');
                    } else {
                        expr_str.push(ec);
                    }
                }

                if depth != 0 {
                    return Err(Diagnostic::error(
                        "LANG-010",
                        "Unterminated '{' in interpolated string",
                        span,
                    ));
                }

                let (mut sub_tokens, sub_diags) = crate::tokenize(&expr_str);
                for (_, tok_span) in &mut sub_tokens {
                    tok_span.start = expr_start_offset.saturating_add(tok_span.start);
                    tok_span.end = expr_start_offset.saturating_add(tok_span.end);
                }
                if let Some(mut d) = sub_diags.into_iter().next() {
                    d.span.start = expr_start_offset.saturating_add(d.span.start);
                    d.span.end = expr_start_offset.saturating_add(d.span.end);
                    return Err(d);
                }
                let mut sub_parser = Parser::new(&sub_tokens, span);
                sub_parser.depth = self.depth;
                let expr = sub_parser.parse_expression(0)?;
                if !sub_parser.is_at_end() {
                    return Err(Diagnostic::error(
                        "LANG-010",
                        format!(
                            "Unexpected token {:?} after interpolation expression",
                            sub_parser.peek_token()
                        ),
                        sub_parser.peek_span(),
                    ));
                }
                pieces.push(expr);
            } else {
                lit_raw.push(c);
            }
        }

        if !lit_raw.is_empty() {
            let unescaped =
                crate::token::unescape_string_body(&lit_raw, true).ok_or_else(|| {
                    Diagnostic::error(
                        "LANG-010",
                        "Invalid escape sequence in interpolated string",
                        span,
                    )
                })?;
            pieces.push(Expr::StringLit(unescaped, span));
        }

        if pieces.is_empty() {
            return Ok(Expr::StringLit("".to_string(), span));
        }
        if pieces.len() == 1 {
            if let Expr::StringLit(..) = &pieces[0] {
                return Ok(pieces.remove(0));
            }
        }

        let mut iter = pieces.into_iter();
        let first = iter.next().unwrap();
        let mut acc = match first {
            Expr::StringLit(..) => first,
            other => Expr::Binary {
                op: BinaryOp::Add,
                left: Box::new(Expr::StringLit("".to_string(), span)),
                right: Box::new(other),
                span,
            },
        };

        for next in iter {
            acc = Expr::Binary {
                op: BinaryOp::Add,
                left: Box::new(acc),
                right: Box::new(next),
                span,
            };
        }

        Ok(acc)
    }

    fn parse_arg_list(&mut self) -> Result<Vec<Expr>, Diagnostic> {
        let mut args = Vec::new();
        while !self.check(&Token::RParen) && !self.is_at_end() {
            args.push(self.parse_expression(0)?);
            if !self.match_token(&Token::Comma) {
                break;
            }
        }
        Ok(args)
    }

    // Helper functions
    fn check(&self, expected: &Token) -> bool {
        self.peek_token() == Some(expected)
    }

    fn match_token(&mut self, expected: &Token) -> bool {
        if self.check(expected) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, expected: &Token, err_msg: &str) -> Result<Span, Diagnostic> {
        if self.check(expected) {
            let span = self.peek_span();
            self.advance();
            Ok(span)
        } else {
            Err(Diagnostic::error("LANG-010", err_msg, self.peek_span()))
        }
    }

    fn expect_generic_close(&mut self, err_msg: &str) -> Result<Span, Diagnostic> {
        if let Some(sp) = self.split_greater.take() {
            self.cursor += 1;
            return Ok(sp);
        }
        if self.check(&Token::Greater) {
            let span = self.peek_span();
            self.advance();
            return Ok(span);
        }
        if self.check(&Token::GreaterGreater) {
            let full = self.peek_span();
            let mid = full.start.saturating_add(1).min(full.end);
            self.split_greater = Some(Span::with_file(mid, full.end, full.file_id));
            return Ok(Span::with_file(full.start, mid, full.file_id));
        }
        Err(Diagnostic::error("LANG-010", err_msg, self.peek_span()))
    }

    fn expect_ident(&mut self, err_msg: &str) -> Result<(String, Span), Diagnostic> {
        match self.peek_token() {
            Some(Token::Ident(name)) => {
                let name = name.clone();
                let span = self.peek_span();
                self.advance();
                Ok((name, span))
            }
            Some(Token::Await) => {
                let span = self.peek_span();
                self.advance();
                Ok(("await".to_string(), span))
            }
            _ => Err(Diagnostic::error("LANG-010", err_msg, self.peek_span())),
        }
    }

    fn peek_token(&self) -> Option<&Token> {
        if self.split_greater.is_some() {
            return Some(&Token::Greater);
        }
        self.tokens.get(self.cursor).map(|(t, _)| t)
    }

    fn peek_span(&self) -> Span {
        if let Some(sp) = self.split_greater {
            return sp;
        }
        self.tokens
            .get(self.cursor)
            .map(|(_, s)| *s)
            .unwrap_or(self.file_end_span)
    }

    fn prev_span(&self) -> Span {
        if let Some(sp) = self.split_greater {
            let start = sp.start.saturating_sub(1);
            return Span::with_file(start, sp.start, sp.file_id);
        }
        if self.cursor > 0 {
            self.tokens[self.cursor - 1].1
        } else {
            Span::default()
        }
    }

    fn advance(&mut self) {
        if self.split_greater.take().is_some() {
            self.cursor += 1;
            return;
        }
        if self.cursor < self.tokens.len() {
            self.cursor += 1;
        }
    }

    fn is_at_end(&self) -> bool {
        self.cursor >= self.tokens.len()
    }
}
