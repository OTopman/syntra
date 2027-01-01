//! # Syntra Intermediate Representation (SIR)
//!
//! Strongly typed SSA-like intermediate representation with three-address instructions and
//! basic-block control flow. Verification covers selected structural and type constraints, but
//! per-operation contracts and memory ownership/lifetime checks remain incomplete.

pub mod ir;
pub mod lowering;
pub mod print;
pub mod verifier;

pub use ir::*;
pub use lowering::Lowerer;
pub use print::print_sir_module;
pub use syntra_frontend::Type;
pub use verifier::SirVerifier;

use syntra_diagnostics::Diagnostic;
use syntra_syntax::ast::{ClassMember, Item, Program};

fn validate_native_async_task_abi(program: &Program) -> Vec<Diagnostic> {
    fn check_block_spawns(
        block: &syntra_syntax::ast::Block,
        fn_table: &std::collections::HashMap<String, &syntra_syntax::ast::FunctionDecl>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        for stmt in &block.statements {
            check_stmt_spawns(stmt, fn_table, diagnostics);
        }
    }

    fn check_stmt_spawns(
        stmt: &syntra_syntax::ast::Stmt,
        fn_table: &std::collections::HashMap<String, &syntra_syntax::ast::FunctionDecl>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        use syntra_syntax::ast::Stmt;
        match stmt {
            Stmt::VarDecl { init, .. } => check_expr_spawns(init, fn_table, diagnostics),
            Stmt::Assignment { target, value, .. } | Stmt::CompoundAssign { target, value, .. } => {
                check_expr_spawns(target, fn_table, diagnostics);
                check_expr_spawns(value, fn_table, diagnostics);
            }
            Stmt::Break { .. } | Stmt::Continue { .. } => {}
            Stmt::Expr { expr, .. } => {
                check_expr_spawns(expr, fn_table, diagnostics);
            }
            Stmt::Throw { expr, .. } => {
                if let Some(e) = expr {
                    check_expr_spawns(e, fn_table, diagnostics);
                }
            }
            Stmt::Return {
                value: Some(expr), ..
            } => check_expr_spawns(expr, fn_table, diagnostics),
            Stmt::Return { value: None, .. } => {}
            Stmt::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                check_expr_spawns(condition, fn_table, diagnostics);
                check_block_spawns(then_branch, fn_table, diagnostics);
                if let Some(eb) = else_branch {
                    check_block_spawns(eb, fn_table, diagnostics);
                }
            }
            Stmt::While {
                condition, body, ..
            } => {
                check_expr_spawns(condition, fn_table, diagnostics);
                check_block_spawns(body, fn_table, diagnostics);
            }
            Stmt::For {
                init,
                condition,
                update,
                body,
                ..
            } => {
                if let Some(i) = init {
                    check_stmt_spawns(i, fn_table, diagnostics);
                }
                if let Some(c) = condition {
                    check_expr_spawns(c, fn_table, diagnostics);
                }
                if let Some(u) = update {
                    check_stmt_spawns(u, fn_table, diagnostics);
                }
                check_block_spawns(body, fn_table, diagnostics);
            }
            Stmt::ForIn { iterable, body, .. } => {
                check_expr_spawns(iterable, fn_table, diagnostics);
                check_block_spawns(body, fn_table, diagnostics);
            }
            Stmt::TryCatch {
                try_block,
                catches,
                finally_block,
                ..
            } => {
                check_block_spawns(try_block, fn_table, diagnostics);
                for clause in catches {
                    check_block_spawns(&clause.body, fn_table, diagnostics);
                }
                if let Some(fb) = finally_block {
                    check_block_spawns(fb, fn_table, diagnostics);
                }
            }
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                check_expr_spawns(scrutinee, fn_table, diagnostics);
                for arm in arms {
                    if let Some(g) = &arm.guard {
                        check_expr_spawns(g, fn_table, diagnostics);
                    }
                    match &arm.body {
                        syntra_syntax::ast::MatchArmBody::Expr(e) => {
                            check_expr_spawns(e, fn_table, diagnostics);
                        }
                        syntra_syntax::ast::MatchArmBody::Block {
                            stmts, tail_expr, ..
                        } => {
                            for s in stmts {
                                check_stmt_spawns(s, fn_table, diagnostics);
                            }
                            if let Some(t) = tail_expr {
                                check_expr_spawns(t, fn_table, diagnostics);
                            }
                        }
                    }
                }
            }
        }
    }

    fn check_expr_spawns(
        expr: &syntra_syntax::ast::Expr,
        fn_table: &std::collections::HashMap<String, &syntra_syntax::ast::FunctionDecl>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        use syntra_syntax::ast::Expr;
        match expr {
            Expr::Call { callee, args, span } => {
                if let Expr::MemberAccess { object, member, .. } = callee.as_ref() {
                    if let Expr::Variable(obj_name, _) = object.as_ref() {
                        if obj_name == "Task" && member == "spawn" {
                            if args.is_empty() || args.len() > 2 {
                                diagnostics.push(Diagnostic::error(
                                    "SIR-008",
                                    format!(
                                        "Task.spawn expects 1 or 2 arguments, found {}",
                                        args.len()
                                    ),
                                    *span,
                                ));
                            } else {
                                let expected_arity = args.len() - 1;
                                match &args[0] {
                                    Expr::Variable(fn_name, fn_span) => {
                                        if let Some(decl) = fn_table.get(fn_name) {
                                            if decl.params.len() != expected_arity {
                                                diagnostics.push(Diagnostic::error(
                                                    "SIR-008",
                                                    format!(
                                                        "Task.spawn callback '{fn_name}' expects {expected_arity} parameter(s), found {}",
                                                        decl.params.len()
                                                    ),
                                                    *fn_span,
                                                ));
                                            }
                                        }
                                    }
                                    Expr::Lambda {
                                        params,
                                        span: lam_span,
                                        ..
                                    } if params.len() != expected_arity => {
                                        diagnostics.push(Diagnostic::error(
                                            "SIR-008",
                                            format!(
                                                "Task.spawn lambda callback expects {expected_arity} parameter(s), found {}",
                                                params.len()
                                            ),
                                            *lam_span,
                                        ));
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
                check_expr_spawns(callee, fn_table, diagnostics);
                for a in args {
                    check_expr_spawns(a, fn_table, diagnostics);
                }
            }
            Expr::Binary { left, right, .. } | Expr::NullCoalesce { left, right, .. } => {
                check_expr_spawns(left, fn_table, diagnostics);
                check_expr_spawns(right, fn_table, diagnostics);
            }
            Expr::Await { expr, .. }
            | Expr::Unary { expr, .. }
            | Expr::NonNullAssert { expr, .. } => {
                check_expr_spawns(expr, fn_table, diagnostics);
            }
            Expr::MemberAccess { object, .. } | Expr::SafeMemberAccess { object, .. } => {
                check_expr_spawns(object, fn_table, diagnostics)
            }
            Expr::SafeCall { object, args, .. } => {
                check_expr_spawns(object, fn_table, diagnostics);
                for a in args {
                    check_expr_spawns(a, fn_table, diagnostics);
                }
            }
            Expr::New { args, .. } => {
                for a in args {
                    check_expr_spawns(a, fn_table, diagnostics);
                }
            }
            Expr::ArrayLit { elements, .. } => {
                for e in elements {
                    check_expr_spawns(e, fn_table, diagnostics);
                }
            }
            Expr::Index { array, index, .. } | Expr::SafeIndex { array, index, .. } => {
                check_expr_spawns(array, fn_table, diagnostics);
                check_expr_spawns(index, fn_table, diagnostics);
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                check_expr_spawns(scrutinee, fn_table, diagnostics);
                for arm in arms {
                    if let Some(g) = &arm.guard {
                        check_expr_spawns(g, fn_table, diagnostics);
                    }
                    match &arm.body {
                        syntra_syntax::ast::MatchArmBody::Expr(e) => {
                            check_expr_spawns(e, fn_table, diagnostics);
                        }
                        syntra_syntax::ast::MatchArmBody::Block {
                            stmts, tail_expr, ..
                        } => {
                            for s in stmts {
                                check_stmt_spawns(s, fn_table, diagnostics);
                            }
                            if let Some(t) = tail_expr {
                                check_expr_spawns(t, fn_table, diagnostics);
                            }
                        }
                    }
                }
            }
            Expr::Lambda {
                body_expr,
                body_block,
                ..
            } => {
                if let Some(e) = body_expr {
                    check_expr_spawns(e, fn_table, diagnostics);
                }
                if let Some(b) = body_block {
                    check_block_spawns(b, fn_table, diagnostics);
                }
            }
            Expr::Integer(_, _)
            | Expr::Float(_, _)
            | Expr::StringLit(_, _)
            | Expr::BoolLit(_, _)
            | Expr::Null(_)
            | Expr::GenericMember { .. }
            | Expr::Variable(_, _)
            | Expr::This(_)
            | Expr::Super(_) => {}
        }
    }

    let mut fn_table = std::collections::HashMap::new();
    for item in &program.items {
        if let Item::Function(f) = item {
            fn_table.insert(f.name.clone(), f);
        }
    }

    let mut diagnostics = Vec::new();
    for item in &program.items {
        match item {
            Item::Function(function) => {
                check_block_spawns(&function.body, &fn_table, &mut diagnostics);
            }
            Item::Namespace(namespace) => {
                for nested in &namespace.items {
                    if let Item::Function(function) = nested {
                        check_block_spawns(&function.body, &fn_table, &mut diagnostics);
                    }
                }
            }
            Item::Class(class) => {
                for member in &class.members {
                    if let ClassMember::Method(method) = member {
                        check_block_spawns(&method.func.body, &fn_table, &mut diagnostics);
                    }
                }
            }
            Item::Enum(en) => {
                for method in &en.methods {
                    check_block_spawns(&method.func.body, &fn_table, &mut diagnostics);
                }
            }
            Item::Import(_) | Item::Interface(_) | Item::ExternFunc(_) => {}
        }
    }
    diagnostics
}

/// Lowers an AST program into SSA-form SIR and validates all basic block invariants.
///
/// # Arguments
/// * `program` - The parsed AST program root.
///
/// # Returns
/// * `Ok(SirModule)` - Verified SSA intermediate representation module.
/// * `Err(Vec<Diagnostic>)` - Verification failures or illegal SSA states.
pub fn lower_and_verify(program: &Program) -> Result<SirModule, Vec<Diagnostic>> {
    let task_abi_diagnostics = validate_native_async_task_abi(program);
    if !task_abi_diagnostics.is_empty() {
        return Err(task_abi_diagnostics);
    }

    let mut lowerer = Lowerer::new();
    let module = lowerer.lower_program(program)?;

    let mut diagnostics = Vec::new();
    for func in &module.functions {
        let verifier = SirVerifier::new(func)
            .with_module(&module)
            .with_hierarchy(&lowerer.class_parents, &lowerer.interface_implementors);
        if let Err(errs) = verifier.verify() {
            diagnostics.extend(errs);
        }
    }

    if diagnostics.is_empty() {
        Ok(module)
    } else {
        Err(diagnostics)
    }
}

/// Verifies SSA invariants across all functions within an existing SIR module.
///
/// Checks single-assignment validity, block termination, type agreement, and dominance.
///
/// # Arguments
/// * `module` - The SIR module to verify.
///
/// # Returns
/// List of diagnostics (empty if completely valid).
pub fn verify_module(module: &SirModule) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for func in &module.functions {
        let verifier = SirVerifier::new(func)
            .with_module(module)
            .with_hierarchy(&module.class_parents, &module.interface_implementors);
        if let Err(errs) = verifier.verify() {
            diagnostics.extend(errs);
        }
    }
    diagnostics
}

#[cfg(test)]
mod tests {
    use super::*;
    use syntra_diagnostics::Span;
    use syntra_frontend::Type;

    #[test]
    fn native_async_signatures_outside_old_i64_abi_lower_via_trampoline() {
        let program = syntra_syntax::parse(
            r#"
            async fn seven_args(int a, int b, int c, int d, int e, int f, int g): int {
                return a + b + c + d + e + f + g;
            }
            async fn float_result(float scale): float { return scale * 2.5; }
            async fn void_result(): void { }
            func main(): int { return 0; }
            "#,
        )
        .expect("typed async source should parse");
        let module = lower_and_verify(&program).expect(
            "typed >6/float/void async functions must lower and verify via packed trampolines",
        );
        assert!(module
            .functions
            .iter()
            .any(|f| f.name == "__async_trampoline_seven_args"));
        assert!(module
            .functions
            .iter()
            .any(|f| f.name == "__async_trampoline_float_result"));
        assert!(module
            .functions
            .iter()
            .any(|f| f.name == "__async_trampoline_void_result"));
    }

    #[test]
    fn test_guard_verification() {
        let b0 = BlockId(0);
        let b_deopt = BlockId(1);
        let v_cond = ValueId(0);
        let v_dummy = ValueId(1);

        let block0 = BasicBlock {
            id: b0,
            params: Vec::new(),
            instructions: vec![
                Instruction {
                    result: v_cond,
                    ty: Type::Bool,
                    op: Op::ConstBool(true),
                    span: Span::default(),
                },
                Instruction {
                    result: v_dummy,
                    ty: Type::Void,
                    op: Op::Guard {
                        cond: v_cond,
                        deopt_target: b_deopt,
                        deopt_args: Vec::new(),
                        reason: "Speculative non-null invariant".to_string(),
                    },
                    span: Span::default(),
                },
            ],
            terminator: Terminator::Return(None, Span::default()),
        };

        let block1 = BasicBlock {
            id: b_deopt,
            params: Vec::new(),
            instructions: Vec::new(),
            terminator: Terminator::Return(None, Span::default()),
        };

        let func = SirFunction {
            name: "test_guard".to_string(),
            params: Vec::new(),
            return_type: Type::Void,
            blocks: vec![block0, block1],
            entry_block: b0,
        };

        let verifier = SirVerifier::new(&func);
        assert!(verifier.verify().is_ok());
    }

    fn test_function(blocks: Vec<BasicBlock>, return_type: Type) -> SirFunction {
        SirFunction {
            name: "verifier_regression".to_string(),
            params: Vec::new(),
            return_type,
            blocks,
            entry_block: BlockId(0),
        }
    }

    fn const_int(id: usize, value: i64) -> Instruction {
        Instruction {
            result: ValueId(id),
            ty: Type::Int,
            op: Op::ConstInt(value),
            span: Span::default(),
        }
    }

    fn lower_main_for_scope_test(source: &str) -> SirFunction {
        let program = syntra_syntax::parse(source).expect("scope regression source should parse");
        let module = lower_and_verify(&program).expect("scope regression SIR should verify");
        module
            .functions
            .into_iter()
            .find(|function| function.name == "main")
            .expect("scope regression should lower main")
    }

    fn assert_main_returns_from_outer_int_binding(function: &SirFunction, value: i64) {
        let entry = function
            .blocks
            .iter()
            .find(|block| block.id == function.entry_block)
            .expect("main should have an entry block");
        let initializer = entry
            .instructions
            .iter()
            .find(|instruction| matches!(instruction.op, Op::ConstInt(n) if n == value))
            .expect("outer binding initializer should be present");
        let outer_slot = entry
            .instructions
            .iter()
            .find_map(|instruction| match instruction.op {
                Op::Store { ptr, val } if val == initializer.result => Some(ptr),
                _ => None,
            })
            .expect("outer binding should be stored in its stack slot");
        let returns_outer_binding = function.blocks.iter().any(|block| {
            let Terminator::Return(Some(returned), _) = block.terminator else {
                return false;
            };
            block.instructions.iter().any(|instruction| {
                matches!(instruction.op, Op::Load { ptr } if ptr == outer_slot && instruction.result == returned)
            })
        });
        assert!(
            returns_outer_binding,
            "return must load the outer binding slot"
        );
    }

    #[test]
    fn verifier_rejects_non_dominating_sibling_value_use() {
        let entry = BasicBlock {
            id: BlockId(0),
            params: Vec::new(),
            instructions: vec![Instruction {
                result: ValueId(0),
                ty: Type::Bool,
                op: Op::ConstBool(true),
                span: Span::default(),
            }],
            terminator: Terminator::CondBranch {
                cond: ValueId(0),
                then_block: BlockId(1),
                then_args: Vec::new(),
                else_block: BlockId(2),
                else_args: Vec::new(),
                span: Span::default(),
            },
        };
        let defining_sibling = BasicBlock {
            id: BlockId(1),
            params: Vec::new(),
            instructions: vec![const_int(1, 42)],
            terminator: Terminator::Branch(BlockId(3), Vec::new(), Span::default()),
        };
        let other_sibling = BasicBlock {
            id: BlockId(2),
            params: Vec::new(),
            instructions: Vec::new(),
            terminator: Terminator::Branch(BlockId(3), Vec::new(), Span::default()),
        };
        let join = BasicBlock {
            id: BlockId(3),
            params: Vec::new(),
            instructions: Vec::new(),
            terminator: Terminator::Return(Some(ValueId(1)), Span::default()),
        };

        let diagnostics = SirVerifier::new(&test_function(
            vec![entry, defining_sibling, other_sibling, join],
            Type::Int,
        ))
        .verify()
        .expect_err("a sibling definition must not leak into the join block");
        assert!(diagnostics
            .iter()
            .any(|d| { d.code == "SIR-001" && d.message.contains("does not dominate its use") }));
    }

    #[test]
    fn verifier_rejects_same_block_forward_reference() {
        let block = BasicBlock {
            id: BlockId(0),
            params: Vec::new(),
            instructions: vec![
                Instruction {
                    result: ValueId(1),
                    ty: Type::Int,
                    op: Op::Binary {
                        op: syntra_syntax::ast::BinaryOp::Add,
                        left: ValueId(0),
                        right: ValueId(0),
                    },
                    span: Span::default(),
                },
                const_int(0, 1),
            ],
            terminator: Terminator::Return(Some(ValueId(1)), Span::default()),
        };

        let diagnostics = SirVerifier::new(&test_function(vec![block], Type::Int))
            .verify()
            .expect_err("an instruction cannot use a later definition");
        assert!(diagnostics
            .iter()
            .any(|d| d.code == "SIR-001" && d.message.contains("used before definition")));
    }

    #[test]
    fn verifier_accepts_well_typed_branch_arguments() {
        let entry = BasicBlock {
            id: BlockId(0),
            params: Vec::new(),
            instructions: vec![const_int(0, 7)],
            terminator: Terminator::Branch(BlockId(1), vec![ValueId(0)], Span::default()),
        };
        let target = BasicBlock {
            id: BlockId(1),
            params: vec![(ValueId(1), Type::Int)],
            instructions: Vec::new(),
            terminator: Terminator::Return(Some(ValueId(1)), Span::default()),
        };

        assert!(
            SirVerifier::new(&test_function(vec![entry, target], Type::Int))
                .verify()
                .is_ok()
        );
    }

    #[test]
    fn verifier_accepts_loop_backedge_and_join_uses() {
        let entry = BasicBlock {
            id: BlockId(0),
            params: Vec::new(),
            instructions: vec![const_int(0, 0)],
            terminator: Terminator::Branch(BlockId(1), vec![ValueId(0)], Span::default()),
        };
        let header = BasicBlock {
            id: BlockId(1),
            params: vec![(ValueId(1), Type::Int)],
            instructions: vec![Instruction {
                result: ValueId(2),
                ty: Type::Bool,
                op: Op::ConstBool(true),
                span: Span::default(),
            }],
            terminator: Terminator::CondBranch {
                cond: ValueId(2),
                then_block: BlockId(2),
                then_args: Vec::new(),
                else_block: BlockId(3),
                else_args: Vec::new(),
                span: Span::default(),
            },
        };
        let body = BasicBlock {
            id: BlockId(2),
            params: Vec::new(),
            instructions: Vec::new(),
            terminator: Terminator::Branch(BlockId(1), vec![ValueId(1)], Span::default()),
        };
        let exit = BasicBlock {
            id: BlockId(3),
            params: Vec::new(),
            instructions: Vec::new(),
            terminator: Terminator::Return(Some(ValueId(1)), Span::default()),
        };

        assert!(
            SirVerifier::new(&test_function(vec![entry, header, body, exit], Type::Int))
                .verify()
                .is_ok()
        );
    }

    #[test]
    fn lowering_restores_outer_binding_after_if_branch_shadows() {
        let function = lower_main_for_scope_test(
            r#"
            func main(): int {
                int x = 11;
                if (true) {
                    int x = 21;
                } else {
                    int x = 31;
                }
                return x;
            }
            "#,
        );

        assert_main_returns_from_outer_int_binding(&function, 11);
    }

    #[test]
    fn lowering_restores_outer_binding_after_for_init_scope() {
        let function = lower_main_for_scope_test(
            r#"
            func main(): int {
                int i = 77;
                for (int i = 0; i < 1; i = i + 1) { }
                return i;
            }
            "#,
        );

        assert_main_returns_from_outer_int_binding(&function, 77);
    }

    #[test]
    fn lowering_restores_bindings_after_loop_try_catch_and_finally_scopes() {
        let function = lower_main_for_scope_test(
            r#"
            func main(): int {
                int x = 13;
                int[] values = [1];
                for (int i = 0; i < 1; i = i + 1) {
                    int x = 22;
                }
                for x in values {
                    int y = x;
                }
                try {
                    int x = 33;
                } catch (x) {
                    int ignored = 0;
                } finally {
                    int x = 44;
                }
                return x;
            }
            "#,
        );

        assert_main_returns_from_outer_int_binding(&function, 13);
    }

    #[test]
    fn lowering_captures_outer_values_into_closure_environments() {
        let program = syntra_syntax::parse(
            r#"
            func main(): int {
                int capturedInt = 4;
                bool capturedBool = true;
                string capturedString = "value";
                any intLambda = (int step) => capturedInt + step;
                any boolLambda = (int step) => capturedBool;
                any stringLambda = (int step) => capturedString;
                Task.spawn((int step) => capturedInt + step, 2);
                return 0;
            }
            "#,
        )
        .expect("capture regression source should parse");

        let module = lower_and_verify(&program)
            .expect("capturing closures must lower into explicit closure environments");
        let main_fn = module.functions.iter().find(|f| f.name == "main").unwrap();
        let all_insts: Vec<_> = main_fn
            .blocks
            .iter()
            .flat_map(|b| b.instructions.iter())
            .collect();
        assert!(all_insts.iter().any(
            |i| matches!(&i.op, Op::Call { func_name, .. } if func_name == "syntra_closure_new")
        ));
        assert!(all_insts
            .iter()
            .any(|i| matches!(&i.op, Op::NewObject { class_name, .. } if class_name.starts_with("__ClosureEnv_"))));
    }

    #[test]
    fn lowering_captures_implicit_this_into_closure_environment() {
        let program = syntra_syntax::parse(
            r#"
            class Box {
                int value;
                func read(): int {
                    any readLater = (int ignored) => this.value;
                    return 0;
                }
            }
            func main(): int { return 0; }
            "#,
        )
        .expect("this capture source should parse");

        let module = lower_and_verify(&program)
            .expect("lambdas must cleanly capture enclosing this into closure environment");
        assert!(module
            .functions
            .iter()
            .any(|f| f.name.starts_with("__user_lambda_")
                && f.params.first().is_some_and(|p| p.name == "__env")));
    }

    #[test]
    fn float_arithmetic_returns_float_typed_sir_values() {
        let program = syntra_syntax::parse(
            r#"
            func ratio(): float { return (12.5 + 2.5 * 2.0) / 2.0; }
            func main(): int { return 0; }
            "#,
        )
        .expect("float-return source should parse");
        let module = lower_and_verify(&program).expect("float-return SIR should verify");
        let ratio = module
            .functions
            .iter()
            .find(|function| function.name == "ratio")
            .expect("ratio should be lowered");
        let return_value = ratio
            .blocks
            .iter()
            .find_map(|block| match block.terminator {
                Terminator::Return(Some(value), _) => Some(value),
                _ => None,
            });
        let return_value = return_value.expect("ratio should return a value");
        assert!(
            ratio
                .blocks
                .iter()
                .flat_map(|block| &block.instructions)
                .any(|instruction| instruction.result == return_value
                    && instruction.ty == Type::Float)
        );
    }

    #[test]
    fn verifier_rejects_branch_argument_arity_and_type_mismatches() {
        let entry = BasicBlock {
            id: BlockId(0),
            params: Vec::new(),
            instructions: vec![const_int(0, 7)],
            terminator: Terminator::Branch(BlockId(1), vec![ValueId(0)], Span::default()),
        };
        let target = BasicBlock {
            id: BlockId(1),
            params: vec![(ValueId(1), Type::Bool), (ValueId(2), Type::Int)],
            instructions: Vec::new(),
            terminator: Terminator::Return(None, Span::default()),
        };

        let diagnostics = SirVerifier::new(&test_function(vec![entry, target], Type::Void))
            .verify()
            .expect_err("wrong edge argument arity and type must be rejected");
        assert!(diagnostics
            .iter()
            .any(|d| { d.code == "SIR-003" && d.message.contains("argument count mismatch") }));
        assert!(diagnostics
            .iter()
            .any(|d| d.code == "SIR-003" && d.message.contains("type mismatch")));
    }

    #[test]
    fn verifier_checks_conditional_edges_and_guard_deopt_arguments() {
        let condition = Instruction {
            result: ValueId(0),
            ty: Type::Bool,
            op: Op::ConstBool(true),
            span: Span::default(),
        };
        let value = const_int(1, 9);
        let entry = BasicBlock {
            id: BlockId(0),
            params: Vec::new(),
            instructions: vec![condition, value],
            terminator: Terminator::CondBranch {
                cond: ValueId(0),
                then_block: BlockId(1),
                then_args: vec![ValueId(1)],
                else_block: BlockId(2),
                else_args: Vec::new(),
                span: Span::default(),
            },
        };
        let then_block = BasicBlock {
            id: BlockId(1),
            params: vec![(ValueId(2), Type::Bool)],
            instructions: Vec::new(),
            terminator: Terminator::Return(None, Span::default()),
        };
        let else_block = BasicBlock {
            id: BlockId(2),
            params: vec![(ValueId(3), Type::Int)],
            instructions: Vec::new(),
            terminator: Terminator::Return(None, Span::default()),
        };
        let diagnostics = SirVerifier::new(&test_function(
            vec![entry, then_block, else_block],
            Type::Void,
        ))
        .verify()
        .expect_err("conditional edges must each satisfy their block parameter contract");
        assert!(diagnostics
            .iter()
            .any(|d| d.message.contains("Then branch argument 1 type mismatch")));

        let guarded_entry = BasicBlock {
            id: BlockId(0),
            params: Vec::new(),
            instructions: vec![
                Instruction {
                    result: ValueId(0),
                    ty: Type::Bool,
                    op: Op::ConstBool(true),
                    span: Span::default(),
                },
                const_int(1, 9),
                Instruction {
                    result: ValueId(2),
                    ty: Type::Void,
                    op: Op::Guard {
                        cond: ValueId(0),
                        deopt_target: BlockId(1),
                        deopt_args: vec![ValueId(1)],
                        reason: "regression".to_string(),
                    },
                    span: Span::default(),
                },
            ],
            terminator: Terminator::Return(None, Span::default()),
        };
        let deopt = BasicBlock {
            id: BlockId(1),
            params: vec![(ValueId(3), Type::Bool)],
            instructions: Vec::new(),
            terminator: Terminator::Return(None, Span::default()),
        };
        let diagnostics = SirVerifier::new(&test_function(vec![guarded_entry, deopt], Type::Void))
            .verify()
            .expect_err("deopt arguments must satisfy the target parameter contract");
        assert!(diagnostics
            .iter()
            .any(|d| d.message.contains("Guard deopt argument 1 type mismatch")));
    }

    #[test]
    fn verifier_rejects_instruction_result_type_mismatch() {
        let block = BasicBlock {
            id: BlockId(0),
            params: Vec::new(),
            instructions: vec![Instruction {
                result: ValueId(0),
                ty: Type::Int,
                op: Op::ConstBool(true),
                span: Span::default(),
            }],
            terminator: Terminator::Return(None, Span::default()),
        };

        let diagnostics = SirVerifier::new(&test_function(vec![block], Type::Void))
            .verify()
            .expect_err("constant operation and result type must agree");
        assert!(
            diagnostics
                .iter()
                .any(|d| d.code == "SIR-003"
                    && d.message.contains("Instruction result type mismatch"))
        );

        let float_binary = BasicBlock {
            id: BlockId(0),
            params: Vec::new(),
            instructions: vec![
                Instruction {
                    result: ValueId(0),
                    ty: Type::Float,
                    op: Op::ConstFloat(1.0),
                    span: Span::default(),
                },
                Instruction {
                    result: ValueId(1),
                    ty: Type::Float,
                    op: Op::ConstFloat(2.0),
                    span: Span::default(),
                },
                Instruction {
                    result: ValueId(2),
                    ty: Type::Int,
                    op: Op::Binary {
                        op: syntra_syntax::ast::BinaryOp::Add,
                        left: ValueId(0),
                        right: ValueId(1),
                    },
                    span: Span::default(),
                },
            ],
            terminator: Terminator::Return(None, Span::default()),
        };
        let diagnostics = SirVerifier::new(&test_function(vec![float_binary], Type::Void))
            .verify()
            .expect_err("float arithmetic cannot declare an int result");
        assert!(diagnostics.iter().any(|d| {
            d.code == "SIR-003"
                && d.message.contains("result type mismatch")
                && d.message.contains("expected 'float'")
        }));
    }

    #[test]
    fn verifier_enforces_per_operation_operand_and_result_contracts() {
        let assert_rejected = |label: &str, insts: Vec<Instruction>| {
            let block = BasicBlock {
                id: BlockId(0),
                params: Vec::new(),
                instructions: insts,
                terminator: Terminator::Return(None, Span::default()),
            };
            let result = SirVerifier::new(&test_function(vec![block], Type::Void)).verify();
            assert!(
                result.is_err(),
                "AIRVerifier must reject malformed case: {label}"
            );
        };

        let i0 = const_int(0, 1);
        let b1 = Instruction {
            result: ValueId(1),
            ty: Type::Bool,
            op: Op::ConstBool(true),
            span: Span::default(),
        };
        let s2 = Instruction {
            result: ValueId(2),
            ty: Type::String,
            op: Op::ConstString("hi".to_string()),
            span: Span::default(),
        };
        let v3 = Instruction {
            result: ValueId(3),
            ty: Type::Void,
            op: Op::Call {
                func_name: "noop".to_string(),
                args: Vec::new(),
            },
            span: Span::default(),
        };

        assert_rejected(
            "ConstNull with primitive type",
            vec![Instruction {
                result: ValueId(0),
                ty: Type::Int,
                op: Op::ConstNull,
                span: Span::default(),
            }],
        );
        assert_rejected(
            "Binary Add with string operand",
            vec![
                i0.clone(),
                s2.clone(),
                Instruction {
                    result: ValueId(4),
                    ty: Type::Int,
                    op: Op::Binary {
                        op: syntra_syntax::ast::BinaryOp::Add,
                        left: ValueId(0),
                        right: ValueId(2),
                    },
                    span: Span::default(),
                },
            ],
        );
        assert_rejected(
            "Binary And with int operand",
            vec![
                i0.clone(),
                b1.clone(),
                Instruction {
                    result: ValueId(4),
                    ty: Type::Bool,
                    op: Op::Binary {
                        op: syntra_syntax::ast::BinaryOp::And,
                        left: ValueId(0),
                        right: ValueId(1),
                    },
                    span: Span::default(),
                },
            ],
        );
        assert_rejected(
            "Binary BitwiseAnd with bool operand",
            vec![
                i0.clone(),
                b1.clone(),
                Instruction {
                    result: ValueId(4),
                    ty: Type::Int,
                    op: Op::Binary {
                        op: syntra_syntax::ast::BinaryOp::BitwiseAnd,
                        left: ValueId(0),
                        right: ValueId(1),
                    },
                    span: Span::default(),
                },
            ],
        );
        assert_rejected(
            "Binary Less with string operand",
            vec![
                i0.clone(),
                s2.clone(),
                Instruction {
                    result: ValueId(4),
                    ty: Type::Bool,
                    op: Op::Binary {
                        op: syntra_syntax::ast::BinaryOp::Less,
                        left: ValueId(0),
                        right: ValueId(2),
                    },
                    span: Span::default(),
                },
            ],
        );
        assert_rejected(
            "Binary EqualEqual with incompatible types",
            vec![
                i0.clone(),
                s2.clone(),
                Instruction {
                    result: ValueId(4),
                    ty: Type::Bool,
                    op: Op::Binary {
                        op: syntra_syntax::ast::BinaryOp::EqualEqual,
                        left: ValueId(0),
                        right: ValueId(2),
                    },
                    span: Span::default(),
                },
            ],
        );
        assert_rejected(
            "Alloc void",
            vec![Instruction {
                result: ValueId(0),
                ty: Type::Void,
                op: Op::Alloc {
                    domain: MemoryDomain::Stack,
                    ty: Type::Void,
                },
                span: Span::default(),
            }],
        );
        assert_rejected(
            "Load mismatched result type",
            vec![
                Instruction {
                    result: ValueId(0),
                    ty: Type::Int,
                    op: Op::Alloc {
                        domain: MemoryDomain::Stack,
                        ty: Type::Int,
                    },
                    span: Span::default(),
                },
                Instruction {
                    result: ValueId(1),
                    ty: Type::Float,
                    op: Op::Load { ptr: ValueId(0) },
                    span: Span::default(),
                },
            ],
        );
        assert_rejected(
            "Store mismatched value type",
            vec![
                Instruction {
                    result: ValueId(0),
                    ty: Type::Int,
                    op: Op::Alloc {
                        domain: MemoryDomain::Stack,
                        ty: Type::Int,
                    },
                    span: Span::default(),
                },
                s2.clone(),
                Instruction {
                    result: ValueId(3),
                    ty: Type::Void,
                    op: Op::Store {
                        ptr: ValueId(0),
                        val: ValueId(2),
                    },
                    span: Span::default(),
                },
            ],
        );
        assert_rejected(
            "GetField on primitive int",
            vec![
                i0.clone(),
                Instruction {
                    result: ValueId(1),
                    ty: Type::Int,
                    op: Op::GetField {
                        object: ValueId(0),
                        field_name: "x".to_string(),
                        offset: 0,
                    },
                    span: Span::default(),
                },
            ],
        );
        assert_rejected(
            "SetField with void value",
            vec![
                Instruction {
                    result: ValueId(0),
                    ty: Type::Class("Box".to_string()),
                    op: Op::NewObject {
                        class_name: "Box".to_string(),
                        domain: MemoryDomain::TracingManaged,
                        args: Vec::new(),
                    },
                    span: Span::default(),
                },
                v3.clone(),
                Instruction {
                    result: ValueId(4),
                    ty: Type::Void,
                    op: Op::SetField {
                        object: ValueId(0),
                        field_name: "x".to_string(),
                        offset: 0,
                        val: ValueId(3),
                    },
                    span: Span::default(),
                },
            ],
        );
        assert_rejected(
            "AllocArray mismatched element result type",
            vec![
                i0.clone(),
                Instruction {
                    result: ValueId(1),
                    ty: Type::Array(Box::new(Type::Float)),
                    op: Op::AllocArray {
                        elem_ty: Type::Int,
                        len: ValueId(0),
                    },
                    span: Span::default(),
                },
            ],
        );
        assert_rejected(
            "GetIndex with non-int index",
            vec![
                i0.clone(),
                b1.clone(),
                Instruction {
                    result: ValueId(2),
                    ty: Type::Array(Box::new(Type::Int)),
                    op: Op::AllocArray {
                        elem_ty: Type::Int,
                        len: ValueId(0),
                    },
                    span: Span::default(),
                },
                Instruction {
                    result: ValueId(3),
                    ty: Type::Int,
                    op: Op::GetIndex {
                        array: ValueId(2),
                        index: ValueId(1),
                    },
                    span: Span::default(),
                },
            ],
        );
        assert_rejected(
            "SetIndex with wrong element type",
            vec![
                i0.clone(),
                s2.clone(),
                Instruction {
                    result: ValueId(3),
                    ty: Type::Array(Box::new(Type::Int)),
                    op: Op::AllocArray {
                        elem_ty: Type::Int,
                        len: ValueId(0),
                    },
                    span: Span::default(),
                },
                Instruction {
                    result: ValueId(4),
                    ty: Type::Void,
                    op: Op::SetIndex {
                        array: ValueId(3),
                        index: ValueId(0),
                        val: ValueId(2),
                    },
                    span: Span::default(),
                },
            ],
        );
        assert_rejected(
            "ArrayLength with non-int result",
            vec![
                s2.clone(),
                Instruction {
                    result: ValueId(3),
                    ty: Type::Bool,
                    op: Op::ArrayLength { array: ValueId(2) },
                    span: Span::default(),
                },
            ],
        );
        assert_rejected(
            "NewObject class mismatch",
            vec![Instruction {
                result: ValueId(0),
                ty: Type::Class("Other".to_string()),
                op: Op::NewObject {
                    class_name: "Box".to_string(),
                    domain: MemoryDomain::TracingManaged,
                    args: Vec::new(),
                },
                span: Span::default(),
            }],
        );
        assert_rejected(
            "FuncAddr with float result",
            vec![Instruction {
                result: ValueId(0),
                ty: Type::Float,
                op: Op::FuncAddr {
                    func_name: "helper".to_string(),
                },
                span: Span::default(),
            }],
        );
        assert_rejected(
            "Guard with non-void result",
            vec![
                b1.clone(),
                Instruction {
                    result: ValueId(2),
                    ty: Type::Int,
                    op: Op::Guard {
                        cond: ValueId(1),
                        deopt_target: BlockId(0),
                        deopt_args: Vec::new(),
                        reason: "bad".to_string(),
                    },
                    span: Span::default(),
                },
            ],
        );
        assert_rejected(
            "Call with void argument",
            vec![
                v3.clone(),
                Instruction {
                    result: ValueId(4),
                    ty: Type::Int,
                    op: Op::Call {
                        func_name: "take".to_string(),
                        args: vec![ValueId(3)],
                    },
                    span: Span::default(),
                },
            ],
        );
    }

    #[test]
    fn test_sir_module_verification_and_printing() {
        let b0 = BlockId(0);
        let block0 = BasicBlock {
            id: b0,
            params: Vec::new(),
            instructions: Vec::new(),
            terminator: Terminator::Return(None, Span::default()),
        };

        let func: SirFunction = SirFunction {
            name: "test_sir".to_string(),
            params: Vec::new(),
            return_type: Type::Void,
            blocks: vec![block0],
            entry_block: b0,
        };

        let verifier = SirVerifier::new(&func);
        assert!(verifier.verify().is_ok());

        let module: SirModule = SirModule {
            name: "sir_test_module".to_string(),
            functions: vec![func],
            class_sizes: std::collections::HashMap::new(),
            extern_funcs: Vec::new(),
            ..Default::default()
        };

        let printed = print_sir_module(&module);
        assert!(printed.contains("sir_test_module"));
    }
}
