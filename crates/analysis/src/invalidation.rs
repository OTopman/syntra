use crate::callgraph::CallGraph;
use crate::effects::{EffectAnalyzer, EffectSet};
use crate::escape::{AllocationFact, EscapeAnalyzer};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use syntra_sir::ir::{SirFunction, SirModule};

/// Cached facts for an individual SIR function
#[derive(Debug, Clone)]
pub struct CachedFunctionFacts {
    pub function_name: String,
    pub content_hash: u64,
    pub escape_facts: Vec<AllocationFact>,
    pub effects: EffectSet,
    pub callees: HashSet<String>,
}

/// Incremental Invalidation Report (Specification Phase 4)
#[derive(Debug, Clone, Default)]
pub struct InvalidationReport {
    pub total_functions: usize,
    pub cache_hits: usize,
    pub invalidated_and_recomputed: usize,
    pub invalidated_functions: Vec<String>,
}

/// AnalysisCache maintains incrementally invalidated program facts
#[derive(Debug, Clone, Default)]
pub struct AnalysisCache {
    pub entries: HashMap<String, CachedFunctionFacts>,
}

impl AnalysisCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Computes a structural content hash for an SIR function
    pub fn compute_function_hash(func: &SirFunction) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        func.hash(&mut hasher);
        hasher.finish()
    }

    /// Incrementally updates facts, invalidating only modified functions and their callers
    pub fn update(&mut self, module: &SirModule, call_graph: &CallGraph) -> InvalidationReport {
        let mut report = InvalidationReport {
            total_functions: module.functions.len(),
            ..Default::default()
        };

        // 1. Identify directly modified or newly introduced functions
        let mut directly_modified = HashSet::new();
        let mut current_hashes = HashMap::new();

        for func in &module.functions {
            let h = Self::compute_function_hash(func);
            current_hashes.insert(func.name.clone(), h);
            match self.entries.get(&func.name) {
                Some(cached) if cached.content_hash == h => {}
                _ => {
                    directly_modified.insert(func.name.clone());
                }
            }
        }

        // Functions removed from the module must not leave stale facts reachable
        // through the public cache map.
        let current_names: HashSet<&str> = module
            .functions
            .iter()
            .map(|function| function.name.as_str())
            .collect();
        self.entries
            .retain(|name, _| current_names.contains(name.as_str()));

        // 2. Transitive invalidation: Invalidate all callers of modified functions
        let mut to_invalidate = HashSet::new();
        let mut queue: Vec<String> = directly_modified.into_iter().collect();

        while let Some(func_name) = queue.pop() {
            if to_invalidate.insert(func_name.clone()) {
                if let Some(node) = call_graph.nodes.get(&func_name) {
                    for caller in &node.callers {
                        if !to_invalidate.contains(caller) {
                            queue.push(caller.clone());
                        }
                    }
                }
            }
        }

        // 3. Purge invalidated entries from cache
        for name in &to_invalidate {
            self.entries.remove(name);
            report.invalidated_functions.push(name.clone());
        }
        report.invalidated_functions.sort();
        report.invalidated_and_recomputed = to_invalidate.len();
        report.cache_hits = module.functions.len().saturating_sub(to_invalidate.len());

        // 4. Recompute facts for invalidated functions (compute module effects ONCE -> O(N))
        let module_effects = if to_invalidate.is_empty() {
            None
        } else {
            Some(EffectAnalyzer::analyze_module(module, call_graph))
        };
        for func in &module.functions {
            if to_invalidate.contains(&func.name) {
                let escape_facts = EscapeAnalyzer::analyze_function(func, module);
                let effects = module_effects
                    .as_ref()
                    .map(|report| report.get_effects(&func.name))
                    .unwrap_or_else(EffectSet::effectful);

                let callees = call_graph
                    .nodes
                    .get(&func.name)
                    .map(|n| n.callees.clone())
                    .unwrap_or_default();

                let hash = current_hashes.get(&func.name).copied().unwrap_or(0);

                self.entries.insert(
                    func.name.clone(),
                    CachedFunctionFacts {
                        function_name: func.name.clone(),
                        content_hash: hash,
                        escape_facts,
                        effects,
                        callees,
                    },
                );
            }
        }

        report
    }
}

#[cfg(test)]
mod tests {
    use super::AnalysisCache;
    use crate::CallGraph;
    use syntra_sir::ir::{BlockId, Op};
    use syntra_sir::lower_and_verify;
    use syntra_syntax::parse;

    fn lower(source: &str) -> syntra_sir::ir::SirModule {
        let program = parse(source).expect("test source should parse");
        lower_and_verify(&program).expect("test source should lower to valid SIR")
    }

    fn function_hash(source: &str) -> u64 {
        let module = lower(source);
        AnalysisCache::compute_function_hash(&module.functions[0])
    }

    #[test]
    fn function_hash_includes_operations_operands_and_types() {
        let add = "func f(int a, int b): int { return a + b; }";
        let subtract = "func f(int a, int b): int { return a - b; }";
        let reversed = "func f(int a, int b): int { return b + a; }";

        let add_hash = function_hash(add);
        assert_ne!(add_hash, function_hash(subtract));
        assert_ne!(add_hash, function_hash(reversed));

        let mut type_changed = lower(add).functions[0].clone();
        type_changed.params[0].ty = syntra_frontend::Type::Float;
        assert_ne!(
            add_hash,
            AnalysisCache::compute_function_hash(&type_changed)
        );
    }

    #[test]
    fn function_hash_includes_block_arguments_and_terminator_targets() {
        let mut module =
            lower("func f(int value): int { if value > 0 { return 1; } else { return 2; } }");
        let function = &module.functions[0];
        let initial_hash = AnalysisCache::compute_function_hash(function);

        let mut block_args_changed = function.clone();
        block_args_changed.blocks[0]
            .params
            .push((syntra_sir::ir::ValueId(999), syntra_frontend::Type::Int));
        assert_ne!(
            initial_hash,
            AnalysisCache::compute_function_hash(&block_args_changed)
        );

        let function = &mut module.functions[0];
        let branch = function
            .blocks
            .iter_mut()
            .find(|block| {
                matches!(
                    &block.terminator,
                    syntra_sir::ir::Terminator::CondBranch { .. }
                )
            })
            .expect("if lowering should produce a conditional branch");
        if let syntra_sir::ir::Terminator::CondBranch { then_block, .. } = &mut branch.terminator {
            *then_block = BlockId(usize::MAX);
        }
        assert_ne!(
            initial_hash,
            AnalysisCache::compute_function_hash(&module.functions[0])
        );

        // Also ensure that an operation's embedded string or numeric payload contributes.
        let module_with_constant = lower("func g(): int { return 1; }");
        let mut changed_constant = module_with_constant.functions[0].clone();
        let instruction = changed_constant.blocks[0]
            .instructions
            .iter_mut()
            .find(|instruction| matches!(&instruction.op, Op::ConstInt(_)))
            .expect("constant instruction should exist");
        instruction.op = Op::ConstInt(2);
        assert_ne!(
            AnalysisCache::compute_function_hash(&module_with_constant.functions[0]),
            AnalysisCache::compute_function_hash(&changed_constant)
        );
    }

    #[test]
    fn changed_callee_invalidates_callers_and_removed_functions_are_purged() {
        let first = lower(
            "func callee(): int { return 1; } func main(): int { return callee(); } func removed(): int { return 9; }",
        );
        let second =
            lower("func callee(): int { return 2; } func main(): int { return callee(); }");
        let mut cache = AnalysisCache::new();
        cache.update(&first, &CallGraph::build(&first));
        assert!(cache.entries.contains_key("removed"));

        let report = cache.update(&second, &CallGraph::build(&second));
        assert_eq!(report.invalidated_and_recomputed, 2);
        assert!(report.invalidated_functions.contains(&"callee".to_string()));
        assert!(report.invalidated_functions.contains(&"main".to_string()));
        assert!(!cache.entries.contains_key("removed"));
    }
}
