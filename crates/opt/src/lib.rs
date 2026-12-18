pub mod const_fold;
pub mod dce;
pub mod escape_promoter;
pub mod pgo;

pub use const_fold::ConstantFoldingPass;
pub use dce::DeadCodeEliminationPass;
pub use escape_promoter::EscapePromotionPass;
pub use pgo::PgoOptimizationPass;
use syntra_diagnostics::Diagnostic;
use syntra_sir::ir::SirModule;
#[cfg(test)]
use syntra_sir::SirVerifier;

pub trait OptimizationPass {
    fn name(&self) -> &'static str;
    fn run(&self, module: &mut SirModule) -> Result<bool, Vec<Diagnostic>>;
}

pub struct OptimizationPipeline {
    passes: Vec<Box<dyn OptimizationPass>>,
}

/// Deterministic record of optimization passes executed during a pipeline run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptimizationReport {
    /// Ordered list of all optimization passes invoked by the pipeline.
    pub executed_passes: Vec<String>,
    /// Ordered subset of executed passes that mutated the SIR module.
    pub mutated_passes: Vec<String>,
}

struct ConstantFoldingWrapper(ConstantFoldingPass);
impl OptimizationPass for ConstantFoldingWrapper {
    fn name(&self) -> &'static str {
        "ConstantFolding"
    }
    fn run(&self, module: &mut SirModule) -> Result<bool, Vec<Diagnostic>> {
        let mut changed = false;
        for func in &mut module.functions {
            if self.0.run_on_function(func) {
                changed = true;
            }
        }
        Ok(changed)
    }
}

struct DeadCodeEliminationWrapper(DeadCodeEliminationPass);
impl OptimizationPass for DeadCodeEliminationWrapper {
    fn name(&self) -> &'static str {
        "DeadCodeElimination"
    }
    fn run(&self, module: &mut SirModule) -> Result<bool, Vec<Diagnostic>> {
        let call_graph = syntra_analysis::CallGraph::build(module);
        let effects = syntra_analysis::EffectAnalyzer::analyze_module(module, &call_graph);
        let mut changed = false;
        for func in &mut module.functions {
            if self.0.run_on_function_with_effects(func, Some(&effects)) {
                changed = true;
            }
        }
        Ok(changed)
    }
}

struct EscapePromotionWrapper(EscapePromotionPass);
impl OptimizationPass for EscapePromotionWrapper {
    fn name(&self) -> &'static str {
        "EscapePromotion"
    }
    fn run(&self, module: &mut SirModule) -> Result<bool, Vec<Diagnostic>> {
        let promoted = self.0.run_on_module(module);
        Ok(promoted > 0)
    }
}

impl OptimizationPipeline {
    pub fn default_pipeline() -> Self {
        Self {
            passes: vec![
                Box::new(ConstantFoldingWrapper(ConstantFoldingPass::new())),
                Box::new(DeadCodeEliminationWrapper(DeadCodeEliminationPass::new())),
                Box::new(EscapePromotionWrapper(EscapePromotionPass::new())),
            ],
        }
    }

    pub fn empty() -> Self {
        Self { passes: Vec::new() }
    }

    pub fn escape_promotion_only() -> Self {
        Self {
            passes: vec![Box::new(EscapePromotionWrapper(EscapePromotionPass::new()))],
        }
    }

    pub fn constant_folding_dce() -> Self {
        Self {
            passes: vec![
                Box::new(ConstantFoldingWrapper(ConstantFoldingPass::new())),
                Box::new(DeadCodeEliminationWrapper(DeadCodeEliminationPass::new())),
            ],
        }
    }

    pub fn aggressive_combined() -> Self {
        Self {
            passes: vec![
                Box::new(EscapePromotionWrapper(EscapePromotionPass::new())),
                Box::new(ConstantFoldingWrapper(ConstantFoldingPass::new())),
                Box::new(DeadCodeEliminationWrapper(DeadCodeEliminationPass::new())),
            ],
        }
    }

    pub fn with_pgo(pgo_pass: PgoOptimizationPass) -> Self {
        Self {
            passes: vec![
                Box::new(ConstantFoldingWrapper(ConstantFoldingPass::new())),
                Box::new(pgo_pass),
                Box::new(DeadCodeEliminationWrapper(DeadCodeEliminationPass::new())),
                Box::new(EscapePromotionWrapper(EscapePromotionPass::new())),
            ],
        }
    }

    /// Returns the ordered names of all passes configured in this pipeline.
    pub fn pass_names(&self) -> Vec<String> {
        self.passes
            .iter()
            .map(|pass| pass.name().to_string())
            .collect()
    }

    /// Run the optimization passes and return the ordered execution/mutation log.
    /// Enforces invariant verification after every mutating pass!
    pub fn optimize_with_report(
        &self,
        module: &mut SirModule,
    ) -> Result<OptimizationReport, Vec<Diagnostic>> {
        let mut executed_passes = Vec::with_capacity(self.passes.len());
        let mut mutated_passes = Vec::new();

        for pass in &self.passes {
            let pass_name = pass.name().to_string();
            executed_passes.push(pass_name.clone());
            let backup = module.clone();
            let changed = match pass.run(module) {
                Ok(changed) => changed,
                Err(err) => {
                    *module = backup;
                    return Err(err);
                }
            };
            if changed {
                // Specification 03: Deterministic verifier invariant check after every pass
                let err = syntra_sir::verify_module(module);
                if !err.is_empty() {
                    *module = backup;
                    return Err(err);
                }
                mutated_passes.push(pass_name);
            }
        }

        Ok(OptimizationReport {
            executed_passes,
            mutated_passes,
        })
    }

    /// Run the optimization passes. Enforces invariant verification after every mutating pass!
    pub fn optimize(&self, module: &mut SirModule) -> Result<usize, Vec<Diagnostic>> {
        self.optimize_with_report(module)
            .map(|report| report.mutated_passes.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use syntra_diagnostics::Span;
    use syntra_frontend::Type;
    use syntra_sir::ir::*;

    #[test]
    fn test_optimization_pipeline_constructors() {
        let empty = OptimizationPipeline::empty();
        assert_eq!(empty.passes.len(), 0);

        let esc = OptimizationPipeline::escape_promotion_only();
        assert_eq!(esc.passes.len(), 1);
        assert_eq!(esc.passes[0].name(), "EscapePromotion");

        let cfd = OptimizationPipeline::constant_folding_dce();
        assert_eq!(cfd.passes.len(), 2);
        assert_eq!(cfd.passes[0].name(), "ConstantFolding");
        assert_eq!(cfd.passes[1].name(), "DeadCodeElimination");

        let agg = OptimizationPipeline::aggressive_combined();
        assert_eq!(agg.passes.len(), 3);

        let def = OptimizationPipeline::default_pipeline();
        assert_eq!(def.passes.len(), 3);
    }

    #[test]
    fn test_optimize_clean_sir_module() {
        let span = Span::new(0, 10);
        let mut module = SirModule {
            name: "test_opt_module".to_string(),
            functions: vec![SirFunction {
                name: "main".to_string(),
                params: vec![],
                return_type: Type::Int,
                blocks: vec![BasicBlock {
                    id: BlockId(0),
                    params: vec![],
                    instructions: vec![Instruction {
                        result: ValueId(0),
                        ty: Type::Int,
                        op: Op::ConstInt(42),
                        span,
                    }],
                    terminator: Terminator::Return(Some(ValueId(0)), span),
                }],
                entry_block: BlockId(0),
            }],
            class_sizes: std::collections::HashMap::new(),
            extern_funcs: Vec::new(),
            ..Default::default()
        };

        let pipeline = OptimizationPipeline::default_pipeline();
        let res = pipeline.optimize(&mut module);
        assert!(res.is_ok(), "Optimizing valid module must succeed");
    }

    #[test]
    fn dce_preserves_guards_and_trapping_div_and_const_fold_skips_user_min() {
        let span = Span::new(0, 10);
        let mut module = SirModule {
            name: "opt_safety_test".to_string(),
            functions: vec![SirFunction {
                name: "main".to_string(),
                params: vec![],
                return_type: Type::Int,
                blocks: vec![
                    BasicBlock {
                        id: BlockId(0),
                        params: vec![],
                        instructions: vec![
                            Instruction {
                                result: ValueId(0),
                                ty: Type::Int,
                                op: Op::ConstInt(1),
                                span,
                            },
                            Instruction {
                                result: ValueId(1),
                                ty: Type::Int,
                                op: Op::ConstInt(0),
                                span,
                            },
                            Instruction {
                                result: ValueId(2),
                                ty: Type::Bool,
                                op: Op::ConstBool(true),
                                span,
                            },
                            Instruction {
                                result: ValueId(3),
                                ty: Type::Void,
                                op: Op::Guard {
                                    cond: ValueId(2),
                                    deopt_target: BlockId(1),
                                    deopt_args: vec![],
                                    reason: "guard check".to_string(),
                                },
                                span,
                            },
                            Instruction {
                                result: ValueId(4),
                                ty: Type::Int,
                                op: Op::Binary {
                                    op: syntra_syntax::ast::BinaryOp::Div,
                                    left: ValueId(0),
                                    right: ValueId(1),
                                },
                                span,
                            },
                            Instruction {
                                result: ValueId(5),
                                ty: Type::Int,
                                op: Op::Call {
                                    func_name: "min".to_string(),
                                    args: vec![ValueId(0), ValueId(1)],
                                },
                                span,
                            },
                        ],
                        terminator: Terminator::Return(Some(ValueId(5)), span),
                    },
                    BasicBlock {
                        id: BlockId(1),
                        params: vec![],
                        instructions: vec![Instruction {
                            result: ValueId(6),
                            ty: Type::Int,
                            op: Op::ConstInt(99),
                            span,
                        }],
                        terminator: Terminator::Return(Some(ValueId(6)), span),
                    },
                ],
                entry_block: BlockId(0),
            }],
            class_sizes: std::collections::HashMap::new(),
            extern_funcs: Vec::new(),
            ..Default::default()
        };

        let pipeline = OptimizationPipeline::constant_folding_dce();
        pipeline.optimize(&mut module).expect("opt must pass");
        let f = &module.functions[0];
        assert_eq!(f.blocks.len(), 2, "Guard deopt block must stay reachable");
        assert!(f.blocks[0]
            .instructions
            .iter()
            .any(|i| matches!(i.op, Op::Guard { .. })));
        assert!(f.blocks[0]
            .instructions
            .iter()
            .any(|i| matches!(i.op, Op::Binary { .. })));
        assert!(f.blocks[0]
            .instructions
            .iter()
            .any(|i| matches!(&i.op, Op::Call { func_name, .. } if func_name == "min")));
    }

    struct CorruptingPass;
    impl OptimizationPass for CorruptingPass {
        fn name(&self) -> &'static str {
            "CorruptingPass"
        }
        fn run(&self, module: &mut SirModule) -> Result<bool, Vec<Diagnostic>> {
            module.functions[0].blocks[0].terminator =
                Terminator::Branch(BlockId(999), vec![], Span::new(0, 1));
            Ok(true)
        }
    }

    #[test]
    fn optimize_rolls_back_module_when_pass_breaks_verifier() {
        let span = Span::new(0, 5);
        let mut module = SirModule {
            name: "rollback_test".to_string(),
            functions: vec![SirFunction {
                name: "main".to_string(),
                params: vec![],
                return_type: Type::Int,
                blocks: vec![BasicBlock {
                    id: BlockId(0),
                    params: vec![],
                    instructions: vec![Instruction {
                        result: ValueId(0),
                        ty: Type::Int,
                        op: Op::ConstInt(7),
                        span,
                    }],
                    terminator: Terminator::Return(Some(ValueId(0)), span),
                }],
                entry_block: BlockId(0),
            }],
            class_sizes: std::collections::HashMap::new(),
            extern_funcs: Vec::new(),
            ..Default::default()
        };
        let original = module.clone();
        let pipeline = OptimizationPipeline {
            passes: vec![Box::new(CorruptingPass)],
        };
        assert!(pipeline.optimize_with_report(&mut module).is_err());
        assert_eq!(format!("{module:?}"), format!("{original:?}"));
    }

    #[test]
    fn escape_promoter_skips_loop_allocations_and_promotes_acyclic_allocations() {
        let span = Span::new(0, 5);
        let loop_alloc_module = SirModule {
            name: "loop_alloc".to_string(),
            functions: vec![SirFunction {
                name: "main".to_string(),
                params: vec![],
                return_type: Type::Void,
                blocks: vec![
                    BasicBlock {
                        id: BlockId(0),
                        params: vec![],
                        instructions: vec![Instruction {
                            result: ValueId(0),
                            ty: Type::Class("Node".to_string()),
                            op: Op::Alloc {
                                domain: MemoryDomain::TracingManaged,
                                ty: Type::Class("Node".to_string()),
                            },
                            span,
                        }],
                        terminator: Terminator::Branch(BlockId(1), vec![], span),
                    },
                    BasicBlock {
                        id: BlockId(1),
                        params: vec![],
                        instructions: vec![
                            Instruction {
                                result: ValueId(1),
                                ty: Type::Class("Node".to_string()),
                                op: Op::Alloc {
                                    domain: MemoryDomain::TracingManaged,
                                    ty: Type::Class("Node".to_string()),
                                },
                                span,
                            },
                            Instruction {
                                result: ValueId(2),
                                ty: Type::Bool,
                                op: Op::ConstBool(true),
                                span,
                            },
                        ],
                        terminator: Terminator::CondBranch {
                            cond: ValueId(2),
                            then_block: BlockId(1),
                            then_args: vec![],
                            else_block: BlockId(2),
                            else_args: vec![],
                            span,
                        },
                    },
                    BasicBlock {
                        id: BlockId(2),
                        params: vec![],
                        instructions: vec![],
                        terminator: Terminator::Return(None, span),
                    },
                ],
                entry_block: BlockId(0),
            }],
            class_sizes: std::collections::HashMap::from([("Node".to_string(), 16usize)]),
            extern_funcs: Vec::new(),
            ..Default::default()
        };

        let mut mod_clone = loop_alloc_module;
        let promoted = EscapePromotionPass::new().run_on_module(&mut mod_clone);
        assert_eq!(
            promoted, 1,
            "Only acyclic entry allocation should be promoted"
        );
        assert!(matches!(
            mod_clone.functions[0].blocks[0].instructions[0].op,
            Op::Alloc {
                domain: MemoryDomain::Stack,
                ..
            }
        ));
        assert!(matches!(
            mod_clone.functions[0].blocks[1].instructions[0].op,
            Op::Alloc {
                domain: MemoryDomain::TracingManaged,
                ..
            }
        ));
    }

    #[test]
    fn test_escape_promotion_inlines_loop_local_ctor_and_rejects_loop_carried_alias() {
        let code = r#"
class Point {
    int x;
    int y;
    int extra;
    constructor(int x, int y) {
        this.x = x;
        this.y = y;
    }
}

func local_loop(int n): int {
    int sum = 0;
    for (int i = 0; i < n; i = i + 1) {
        Point p = new Point(i, i + 1);
        sum = sum + p.x + p.y + p.extra;
    }
    return sum;
}

func carried_loop(int n): int {
    Point prev = new Point(0, 0);
    int diff = 0;
    for (int i = 0; i < n; i = i + 1) {
        Point p = new Point(i, i + 1);
        if (i > 0) {
            diff = diff + (p.x - prev.x);
        }
        prev = p;
    }
    return diff;
}

func main(): int {
    return local_loop(10) + carried_loop(10);
}
"#;
        let prog = syntra_syntax::parse(code).expect("parse failed");
        let mut module = syntra_sir::lower_and_verify(&prog).expect("sir failed");
        let promoted = EscapePromotionPass::new().run_on_module(&mut module);
        assert!(
            promoted >= 1,
            "Expected loop-local Point constructor to be stack-inlined"
        );
        for func in &module.functions {
            SirVerifier::new(func)
                .with_module(&module)
                .verify()
                .expect("promoted SIR must pass verifier");
        }

        let local_fn = module
            .functions
            .iter()
            .find(|f| f.name == "local_loop")
            .expect("local_loop missing");
        let local_calls_ctor = local_fn.blocks.iter().any(|b| {
            b.instructions
                .iter()
                .any(|i| matches!(&i.op, Op::Call { func_name, .. } if func_name == "Point_new"))
        });
        assert!(
            !local_calls_ctor,
            "local_loop should have stack-inlined Point_new"
        );

        let carried_fn = module
            .functions
            .iter()
            .find(|f| f.name == "carried_loop")
            .expect("carried_loop missing");
        let carried_calls_ctor = carried_fn.blocks.iter().any(|b| {
            b.instructions
                .iter()
                .any(|i| matches!(&i.op, Op::Call { func_name, .. } if func_name == "Point_new"))
        });
        assert!(
            carried_calls_ctor,
            "carried_loop must NOT stack-inline Point_new because prev carries previous iteration's alias"
        );
    }
}
