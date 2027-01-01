pub mod ast;
pub mod parser;
pub mod token;

pub use ast::*;
pub use parser::Parser;
pub use token::Token;

use logos::Logos;
use syntra_diagnostics::{Diagnostic, Span};

pub fn tokenize(source: &str) -> (Vec<(Token, Span)>, Vec<Diagnostic>) {
    tokenize_with_file_id(source, 0)
}

pub fn tokenize_with_file_id(source: &str, file_id: u32) -> (Vec<(Token, Span)>, Vec<Diagnostic>) {
    let mut lexer = Token::lexer(source);
    let mut tokens = Vec::new();
    let mut diagnostics = Vec::new();

    while let Some(res) = lexer.next() {
        let range = lexer.span();
        let span = Span::with_file(range.start, range.end, file_id);
        match res {
            Ok(Token::Comment) => {} // Skip regular trivia comments
            Ok(token) => tokens.push((token, span)),
            Err(_) => {
                diagnostics.push(
                    Diagnostic::error("LANG-010", "Unrecognized character or token", span)
                        .with_label("Syntax error here"),
                );
            }
        }
    }

    (tokens, diagnostics)
}

pub fn parse(source: &str) -> Result<Program, Vec<Diagnostic>> {
    parse_with_file_id(source, 0)
}

pub fn parse_with_file_id(source: &str, file_id: u32) -> Result<Program, Vec<Diagnostic>> {
    let (tokens, mut diagnostics) = tokenize_with_file_id(source, file_id);
    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }

    let end_span = Span::with_file(source.len(), source.len(), file_id);
    let mut parser = Parser::new(&tokens, end_span);

    match parser.parse_program_recovering() {
        Ok(program) => Ok(program),
        Err(errs) => {
            diagnostics.extend(errs);
            Err(diagnostics)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_arrays_and_loops() {
        let src = r#"
        func main(): int {
            int[] nums = [10, 20, 30];
            nums[1] = 99;
            int total = 0;
            for n in nums {
                total = total + n;
            }
            return total;
        }
        "#;
        let prog = parse(src).expect("Should parse array program");
        assert_eq!(prog.items.len(), 1);
    }

    #[test]
    fn test_parse_control_flow_variants() {
        let src = r#"
        func test(int x): int {
            if x > 10 {
                return 1;
            }
            if (x < 5) {
                return 2;
            }
            return 0;
        }
        "#;
        let prog = parse(src).expect("Should parse both if styles");
        assert_eq!(prog.items.len(), 1);
    }

    #[test]
    fn test_parse_doc_comments_and_namespace() {
        let src = r#"
        /// Math utilities namespace
        namespace Util {
            /// Calculates double of x
            func double_it(int x): int {
                return x * 2;
            }
        }
        "#;
        let prog = parse(src).expect("Should parse namespace with docs");
        assert_eq!(prog.items.len(), 1);
        if let Item::Namespace(ns) = &prog.items[0] {
            assert_eq!(ns.name, "Util");
            assert_eq!(ns.doc.as_deref(), Some("Math utilities namespace"));
            if let Item::Function(f) = &ns.items[0] {
                assert_eq!(f.name, "double_it");
                assert_eq!(f.doc.as_deref(), Some("Calculates double of x"));
            } else {
                panic!("Expected function inside namespace");
            }
        } else {
            panic!("Expected namespace item");
        }
    }

    #[test]
    fn test_parse_try_catch_finally_and_interpolation() {
        let src = r#"
        func main(): int {
            string name = "Syntra";
            string msg = $"Welcome to {name}! Math: {1 + 2}";
            try {
                throw "error message";
            } catch (err) {
                println(err);
            } finally {
                println("cleanup");
            }
            return 0;
        }
        "#;
        let prog = parse(src).expect("Should parse try/catch/finally and interpolation");
        assert_eq!(prog.items.len(), 1);
    }

    #[test]
    fn interpolation_rejects_trailing_tokens() {
        let src = r#"func main(): string { return $"bad {1 2}"; }"#;
        let errors = parse(src).expect_err("interpolation must consume its complete expression");
        assert!(errors[0].message.contains("after interpolation expression"));
    }

    #[test]
    fn test_parse_generics_and_lambdas() {
        let src = r#"
        class Box<T> {
            public T val;
            new(T v) { this.val = v; }
            public func get(): T { return this.val; }
        }

        func main(): int {
            Box<int> b = new Box<int>(42);
            int[] nums = [1, 2, 3];
            int[] d = nums.map((int x) => x * 2);
            int[] e = nums.filter(x => x > 1);
            int s = nums.reduce((int acc, int x) => acc + x, 0);
            return b.get();
        }
        "#;
        let prog = parse(src).expect("Should parse generics and lambdas");
        assert_eq!(prog.items.len(), 2);
    }

    #[test]
    fn test_parse_async_await() {
        let src = r#"
        async fn fetch_user(int id): string {
            return "User#" + id;
        }

        class Service {
            public async func process(int x): int {
                return x * 10;
            }
        }

        fn main(): void {
            string user = await fetch_user(42);
            Service svc = new Service();
            int res = await svc.process(5);
        }
        "#;
        let prog = parse(src).expect("Should parse async fn and await expression");
        assert_eq!(prog.items.len(), 3);
        if let ast::Item::Function(f) = &prog.items[0] {
            assert!(f.is_async);
            assert_eq!(f.name, "fetch_user");
        } else {
            panic!("Expected async function");
        }
    }

    #[test]
    fn test_parse_await_precedence() {
        let src = r#"
        fn main(): void {
            int total = await a + await b;
        }
        "#;
        let prog = parse(src).expect("Should parse");
        if let ast::Item::Function(f) = &prog.items[0] {
            if let ast::Stmt::VarDecl { init, .. } = &f.body.statements[0] {
                match init {
                    ast::Expr::Binary {
                        op, left, right, ..
                    } => {
                        assert_eq!(*op, ast::BinaryOp::Add);
                        assert!(matches!(**left, ast::Expr::Await { .. }));
                        assert!(matches!(**right, ast::Expr::Await { .. }));
                    }
                    other => panic!("Expected BinaryOp::Add, got {other:?}"),
                }
            } else {
                panic!("Expected VarDecl");
            }
        } else {
            panic!("Expected function");
        }
    }

    #[test]
    fn test_parse_custom_dto() {
        let src = r#"
        custom User {
            name: string
            age: int
        }

        struct Product {
            title: string;
            price: float;
        }

        class Standard {
            public string desc;
        }
        "#;
        let prog = parse(src).expect("Should parse custom and struct types with flexible fields");
        assert_eq!(prog.items.len(), 3);
        if let ast::Item::Class(u) = &prog.items[0] {
            assert_eq!(u.name, "User");
            assert_eq!(u.members.len(), 2);
            if let ast::ClassMember::Field(f) = &u.members[0] {
                assert_eq!(f.name, "name");
                assert_eq!(f.ty.name, "string");
                assert!(f.is_public);
            }
            if let ast::ClassMember::Field(f) = &u.members[1] {
                assert_eq!(f.name, "age");
                assert_eq!(f.ty.name, "int");
                assert!(f.is_public);
            }
        } else {
            panic!("Expected ClassDecl for User");
        }
    }

    #[test]
    fn test_class_member_visibility_defaults() {
        let source = r#"
        class Example {
            int hiddenField;
            public int exposedField;
            func exposedMethod(): int { return 1; }
            private func hiddenMethod(): int { return 2; }
        }
        "#;
        let program = parse(source).expect("class visibility defaults should parse");
        let Item::Class(class) = &program.items[0] else {
            panic!("expected class declaration");
        };

        let ClassMember::Field(hidden_field) = &class.members[0] else {
            panic!("expected field declaration");
        };
        assert!(!hidden_field.is_public, "class fields default to private");

        let ClassMember::Field(exposed_field) = &class.members[1] else {
            panic!("expected field declaration");
        };
        assert!(exposed_field.is_public, "public modifier exposes the field");

        let ClassMember::Method(exposed_method) = &class.members[2] else {
            panic!("expected method declaration");
        };
        assert!(exposed_method.is_public, "class methods default to public");

        let ClassMember::Method(hidden_method) = &class.members[3] else {
            panic!("expected method declaration");
        };
        assert!(
            !hidden_method.is_public,
            "private modifier hides the method"
        );
    }

    #[test]
    fn test_parse_stdlib_http() {
        let http_src = std::fs::read_to_string("../../stdlib/http.syn").expect("read http.syn");
        let prog = parse(&http_src).expect("Should parse http.syn");
        assert!(!prog.items.is_empty());
    }

    #[test]
    fn test_parse_unary_postfix_and_generic_lookahead() {
        let src = r#"
        fn main(): void {
            int a = -obj.field;
            int b = -arr[0];
            int c = ~flags[1];
            bool ok = a < b && c > d;
        }
        "#;
        let prog = parse(src).expect("Unary postfix and generic-like comparison should parse");
        let Item::Function(f) = &prog.items[0] else {
            panic!("expected function");
        };
        assert_eq!(f.body.statements.len(), 4);
        let Stmt::VarDecl { init: init0, .. } = &f.body.statements[0] else {
            panic!("expected first VarDecl");
        };
        assert!(matches!(
            init0,
            ast::Expr::Unary {
                op: ast::UnaryOp::Neg,
                expr,
                ..
            } if matches!(**expr, ast::Expr::MemberAccess { .. })
        ));
        let Stmt::VarDecl { init: init1, .. } = &f.body.statements[1] else {
            panic!("expected second VarDecl");
        };
        assert!(matches!(
            init1,
            ast::Expr::Unary {
                op: ast::UnaryOp::Neg,
                expr,
                ..
            } if matches!(**expr, ast::Expr::Index { .. })
        ));
        let Stmt::VarDecl { init: init2, .. } = &f.body.statements[2] else {
            panic!("expected third VarDecl");
        };
        assert!(matches!(
            init2,
            ast::Expr::Unary {
                op: ast::UnaryOp::BitNot,
                expr,
                ..
            } if matches!(**expr, ast::Expr::Index { .. })
        ));
    }

    #[test]
    fn test_parse_nullable_types_and_null_operators() {
        let src = r#"
        func demo(int? a, int?[] b, int[]? c, int?[]? d, Map<string, User?> m, ((int) => string)? f): string? {
            string? x = null;
            string? y = a?.toString();
            int? z = b?[0];
            string w = x ?? y ?? "fallback";
            int raw = z!;
            bool eq = x == null || y != null;
            int prec = a ?? 1 + 2;
            return w;
        }
        "#;
        let prog = parse(src).expect("Nullable types and operators should parse");
        let Item::Function(f) = &prog.items[0] else {
            panic!("expected function");
        };
        assert_eq!(f.params.len(), 6);
        assert!(f.params[0].ty.is_nullable);
        assert_eq!(
            f.params[0].ty.postfix_mods,
            vec![ast::TypePostfix::Nullable]
        );
        assert_eq!(
            f.params[1].ty.postfix_mods,
            vec![ast::TypePostfix::Nullable, ast::TypePostfix::Array]
        );
        assert!(!f.params[1].ty.is_nullable);
        assert_eq!(
            f.params[2].ty.postfix_mods,
            vec![ast::TypePostfix::Array, ast::TypePostfix::Nullable]
        );
        assert!(f.params[2].ty.is_nullable);
        assert_eq!(
            f.params[3].ty.postfix_mods,
            vec![
                ast::TypePostfix::Nullable,
                ast::TypePostfix::Array,
                ast::TypePostfix::Nullable
            ]
        );
        assert!(f.params[3].ty.is_nullable);
        assert!(f.params[4].ty.generic_args[1].is_nullable);
        assert!(f.params[5].ty.is_nullable);
        assert!(f.params[5].ty.fn_params.is_some());
        assert!(f.return_type.as_ref().unwrap().is_nullable);

        // Verify `x ?? y ?? "fallback"` is right-associative: x ?? (y ?? "fallback")
        let Stmt::VarDecl { init: w_init, .. } = &f.body.statements[3] else {
            panic!("expected VarDecl for w");
        };
        assert!(matches!(
            w_init,
            ast::Expr::NullCoalesce { right, .. } if matches!(**right, ast::Expr::NullCoalesce { .. })
        ));

        // Verify `a ?? 1 + 2` binds `+` tighter than `??`: a ?? (1 + 2)
        let Stmt::VarDecl {
            init: prec_init, ..
        } = &f.body.statements[6]
        else {
            panic!("expected VarDecl for prec");
        };
        assert!(matches!(
            prec_init,
            ast::Expr::NullCoalesce { right, .. } if matches!(**right, ast::Expr::Binary { op: ast::BinaryOp::Add, .. })
        ));

        // Verify `int??` is rejected with [NULL-004]
        let bad = parse("func bad(int?? x): void {}").expect_err("T?? must be rejected");
        assert!(
            bad.iter().any(|d| d.code == "NULL-004"),
            "expected NULL-004, got {bad:?}"
        );
    }

    #[test]
    fn test_parse_enums_match_and_contextual_router_match() {
        let src = r#"
        public enum Role {
            Rider,
            Driver,
            Admin
        }

        enum RideState {
            Requested,
            Assigned(int driverId, int etaSeconds),
            Cancelled(string),

            public func isTerminal(): bool {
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

        func handle(RideState s, int? maybe, Router router): int {
            Result<int, string> r = Result<int, string>.Ok(200);
            bool matched = router.match("GET", "/health", []);
            int code = match s {
                RideState.Requested => 0,
                RideState.Assigned(d, eta) if eta > 0 => {
                    int bonus = d + eta;
                    bonus
                }
                RideState.Assigned(_, _) | RideState.Cancelled(_) => -1,
            };
            match (maybe) {
                null => throw new ValueError("missing"),
                n => {
                    println(n);
                }
            }
            return code;
        }
        "#;
        let prog = parse(src).expect("Enums, match expr/stmt, and router.match must parse cleanly");
        assert_eq!(prog.items.len(), 4);
        let Item::Enum(role) = &prog.items[0] else {
            panic!("expected Role enum");
        };
        assert_eq!(role.visibility, ast::Visibility::Public);
        assert_eq!(role.variants.len(), 3);

        let Item::Enum(ride) = &prog.items[1] else {
            panic!("expected RideState enum");
        };
        assert_eq!(ride.variants.len(), 3);
        assert_eq!(ride.variants[1].fields.len(), 2);
        assert_eq!(ride.variants[1].fields[0].name, "driverId");
        assert_eq!(ride.variants[2].fields.len(), 1);
        assert_eq!(ride.methods.len(), 1);

        let Item::Enum(res) = &prog.items[2] else {
            panic!("expected Result enum");
        };
        assert_eq!(res.generic_params, vec!["T".to_string(), "E".to_string()]);

        let Item::Function(h) = &prog.items[3] else {
            panic!("expected handle function");
        };
        // stmt 0: Result<int, string>.Ok(200)
        let Stmt::VarDecl { init: r_init, .. } = &h.body.statements[0] else {
            panic!("expected Result VarDecl");
        };
        assert!(matches!(
            r_init,
            ast::Expr::Call { callee, .. } if matches!(**callee, ast::Expr::GenericMember { .. })
        ));
        // stmt 1: router.match(...) remains a normal Call on MemberAccess
        let Stmt::VarDecl { init: m_init, .. } = &h.body.statements[1] else {
            panic!("expected router.match VarDecl");
        };
        assert!(matches!(
            m_init,
            ast::Expr::Call { callee, .. }
                if matches!(**callee, ast::Expr::MemberAccess { ref member, .. } if member == "match")
        ));
        // stmt 2: match expression
        let Stmt::VarDecl {
            init: code_init, ..
        } = &h.body.statements[2]
        else {
            panic!("expected code VarDecl");
        };
        assert!(matches!(code_init, ast::Expr::Match { arms, .. } if arms.len() == 3));
        // stmt 3: match statement
        assert!(matches!(h.body.statements[3], ast::Stmt::Match { .. }));
    }
}
