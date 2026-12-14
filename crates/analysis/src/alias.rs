use std::collections::{HashMap, HashSet, VecDeque};
use syntra_sir::ir::{BlockId, Op, SirFunction, SirModule, Terminator, ValueId};

/// Relationship between two pointer / reference values
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AliasResult {
    /// Provably disjoint memory locations; a store to one cannot affect a load from the other
    NoAlias,
    /// Provably identical memory locations
    MustAlias,
    /// Memory locations may overlap or alias
    MayAlias,
}

/// The provenance origin of a pointer value
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PointerOrigin {
    LocalAlloc(ValueId), // Globally unique SSA result of Alloc/NewObject
    Field {
        base: ValueId,
        field_name: String,
        offset: usize,
    },
    Index {
        base: ValueId,
        index: ValueId,
    },
    Parameter(usize),
    CallResult(String),
    Unknown,
}

/// Intra- and inter-procedural alias analyzer
#[derive(Debug, Clone, Default)]
pub struct AliasReport {
    pub total_pointer_pairs_queried: usize,
    pub proven_no_alias: usize,
    pub must_alias: usize,
    pub may_alias: usize,
}

pub struct AliasAnalyzer;

impl AliasAnalyzer {
    fn compute_loop_blocks(func: &SirFunction) -> HashSet<BlockId> {
        let mut succs: HashMap<BlockId, Vec<BlockId>> = HashMap::new();
        for block in &func.blocks {
            let mut edges = match &block.terminator {
                Terminator::Return(_, _) => Vec::new(),
                Terminator::Branch(target, _, _) => vec![*target],
                Terminator::CondBranch {
                    then_block,
                    else_block,
                    ..
                } => vec![*then_block, *else_block],
            };
            for inst in &block.instructions {
                if let Op::Guard { deopt_target, .. } = &inst.op {
                    edges.push(*deopt_target);
                }
            }
            succs.insert(block.id, edges);
        }
        let mut loop_blocks = HashSet::new();
        for block in &func.blocks {
            let Some(start) = succs.get(&block.id) else {
                continue;
            };
            let mut visited = HashSet::new();
            let mut q: VecDeque<BlockId> = start.iter().copied().collect();
            while let Some(cur) = q.pop_front() {
                if cur == block.id {
                    loop_blocks.insert(block.id);
                    break;
                }
                if visited.insert(cur) {
                    if let Some(nexts) = succs.get(&cur) {
                        for &n in nexts {
                            q.push_back(n);
                        }
                    }
                }
            }
        }
        loop_blocks
    }

    fn defining_block(func: &SirFunction, val: ValueId) -> Option<BlockId> {
        for block in &func.blocks {
            if block.instructions.iter().any(|i| i.result == val) {
                return Some(block.id);
            }
        }
        None
    }

    pub fn query_alias(func: &SirFunction, v1: ValueId, v2: ValueId) -> AliasResult {
        if v1 == v2 {
            // An allocation site inside a loop represents distinct runtime objects across
            // loop iterations, so conservatively report MayAlias rather than MustAlias.
            if matches!(Self::trace_origin(func, v1), PointerOrigin::LocalAlloc(_)) {
                if let Some(def_bb) = Self::defining_block(func, v1) {
                    if Self::compute_loop_blocks(func).contains(&def_bb) {
                        return AliasResult::MayAlias;
                    }
                }
            }
            return AliasResult::MustAlias;
        }

        let origin1 = Self::trace_origin(func, v1);
        let origin2 = Self::trace_origin(func, v2);

        match (&origin1, &origin2) {
            (PointerOrigin::LocalAlloc(v1), PointerOrigin::LocalAlloc(v2)) => {
                if v1 != v2 {
                    AliasResult::NoAlias
                } else {
                    AliasResult::MustAlias
                }
            }
            (PointerOrigin::LocalAlloc(_), PointerOrigin::Parameter(_))
            | (PointerOrigin::Parameter(_), PointerOrigin::LocalAlloc(_)) => {
                // A newly allocated local object cannot alias a parameter upon creation
                AliasResult::NoAlias
            }
            (PointerOrigin::Field { .. }, PointerOrigin::Field { .. }) => {
                // Distinct field loads can yield pointers to the same heap allocation, and reading
                // the same field across intervening writes may alias other values.
                AliasResult::MayAlias
            }
            _ => AliasResult::MayAlias,
        }
    }

    pub fn trace_origin(func: &SirFunction, val: ValueId) -> PointerOrigin {
        for block in &func.blocks {
            for inst in &block.instructions {
                if inst.result == val {
                    return match &inst.op {
                        Op::Alloc { .. } | Op::AllocArray { .. } | Op::NewObject { .. } => {
                            PointerOrigin::LocalAlloc(inst.result)
                        }
                        Op::GetField {
                            object,
                            field_name,
                            offset,
                        } => PointerOrigin::Field {
                            base: *object,
                            field_name: field_name.clone(),
                            offset: *offset,
                        },
                        Op::GetIndex { array, index } => PointerOrigin::Index {
                            base: *array,
                            index: *index,
                        },
                        Op::Call { func_name, .. } => PointerOrigin::CallResult(func_name.clone()),
                        _ => PointerOrigin::Unknown,
                    };
                }
            }
        }

        // Check if value is a parameter
        for (i, p) in func.params.iter().enumerate() {
            if p.id == val {
                return PointerOrigin::Parameter(i);
            }
        }

        PointerOrigin::Unknown
    }

    pub fn analyze_module(module: &SirModule) -> AliasReport {
        let mut report = AliasReport::default();

        for func in &module.functions {
            let mut pointers = Vec::new();
            for block in &func.blocks {
                for inst in &block.instructions {
                    match &inst.op {
                        Op::Alloc { .. }
                        | Op::AllocArray { .. }
                        | Op::NewObject { .. }
                        | Op::GetField { .. } => {
                            pointers.push(inst.result);
                        }
                        _ => {}
                    }
                }
            }

            for i in 0..pointers.len() {
                for j in (i + 1)..pointers.len() {
                    report.total_pointer_pairs_queried += 1;
                    match Self::query_alias(func, pointers[i], pointers[j]) {
                        AliasResult::NoAlias => report.proven_no_alias += 1,
                        AliasResult::MustAlias => report.must_alias += 1,
                        AliasResult::MayAlias => report.may_alias += 1,
                    }
                }
            }
        }

        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use syntra_diagnostics::Span;
    use syntra_frontend::Type;
    use syntra_sir::ir::{BasicBlock, Instruction, MemoryDomain, Terminator};

    fn allocation(result: usize) -> Instruction {
        Instruction {
            result: ValueId(result),
            ty: Type::Class("Box".to_string()),
            op: Op::Alloc {
                domain: MemoryDomain::TracingManaged,
                ty: Type::Class("Box".to_string()),
            },
            span: Span::default(),
        }
    }

    fn function_with_block_local_allocations() -> SirFunction {
        SirFunction {
            name: "allocations".to_string(),
            params: Vec::new(),
            return_type: Type::Void,
            blocks: vec![
                BasicBlock {
                    id: syntra_sir::ir::BlockId(0),
                    params: Vec::new(),
                    instructions: vec![allocation(1), allocation(3)],
                    terminator: Terminator::Return(None, Span::default()),
                },
                BasicBlock {
                    id: syntra_sir::ir::BlockId(1),
                    params: Vec::new(),
                    instructions: vec![allocation(2)],
                    terminator: Terminator::Return(None, Span::default()),
                },
            ],
            entry_block: syntra_sir::ir::BlockId(0),
        }
    }

    #[test]
    fn distinct_allocations_do_not_alias_across_or_within_blocks() {
        let function = function_with_block_local_allocations();

        assert_eq!(
            AliasAnalyzer::query_alias(&function, ValueId(1), ValueId(2)),
            AliasResult::NoAlias,
            "same-index allocations in separate blocks are distinct"
        );
        assert_eq!(
            AliasAnalyzer::query_alias(&function, ValueId(1), ValueId(3)),
            AliasResult::NoAlias,
            "distinct allocations in one block are distinct"
        );
        assert_eq!(
            AliasAnalyzer::query_alias(&function, ValueId(1), ValueId(1)),
            AliasResult::MustAlias
        );
    }

    #[test]
    fn field_loads_conservatively_may_alias() {
        let span = Span::default();
        let function = SirFunction {
            name: "field_loads".to_string(),
            params: vec![],
            return_type: Type::Void,
            blocks: vec![BasicBlock {
                id: syntra_sir::ir::BlockId(0),
                params: vec![],
                instructions: vec![
                    allocation(1),
                    Instruction {
                        result: ValueId(2),
                        ty: Type::Class("Box".to_string()),
                        op: Op::GetField {
                            object: ValueId(1),
                            field_name: "left".to_string(),
                            offset: 0,
                        },
                        span,
                    },
                    Instruction {
                        result: ValueId(3),
                        ty: Type::Class("Box".to_string()),
                        op: Op::GetField {
                            object: ValueId(1),
                            field_name: "right".to_string(),
                            offset: 8,
                        },
                        span,
                    },
                ],
                terminator: Terminator::Return(None, span),
            }],
            entry_block: syntra_sir::ir::BlockId(0),
        };

        assert_eq!(
            AliasAnalyzer::query_alias(&function, ValueId(2), ValueId(3)),
            AliasResult::MayAlias
        );
    }
}
