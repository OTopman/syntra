# Whole-Program Analysis

The Whole-Program Analysis subsystem (`crates/analysis/`) performs interprocedural static analysis across all files and modules in a Syntra package.

---

## 🔍 Interprocedural Call Graph

The call graph builder traverses the entire program AST to identify:
* Direct and indirect function call chains.
* Recursive functions and call cycle SCCs (Strongly Connected Components).
* Root entry points (`main`) and dead or unreferenced functions.

```rust
let callgraph = CallGraphBuilder::build(&program);
let callers = callgraph.get_callers("Worker.process");
```

---

## 🏃 Escape Analysis

Escape analysis currently uses a local alias-flow heuristic to classify allocation candidates:
* **No escape detected:** The heuristic did not find one of its modeled escape paths. The optimizer may use this result to change an allocation to a stack slot; unmodeled aliases or operations can make the classification incomplete. The analysis report labels these results as candidates, not proofs.
* **Escape detected:** The heuristic found a modeled return, store, or call path. It does not enforce ownership transfer, cloning, or memory-domain isolation.

Treat these results as optimization analysis, not as a memory-safety proof. Compile-time ownership and borrow-lifetime checks are not implemented.

The intelligence subsystem does not recommend arena recycling while reference-lifetime checks are unavailable. Stack-promotion classifications remain heuristic; agent-generated strategies are currently rejected because no trusted production verifier can mark them verified.

---

## ⚡ Effect Analysis & I/O Detection

The effect analyzer classifies functions according to their side effects:
* **Pure Functions:** Functions that perform only deterministic mathematical computations without modifying external state or performing I/O. Safe for memoization, speculative execution, and aggressive constant folding.
* **I/O Functions:** Functions that interact with the filesystem (`File.*`), network (`Web.*`), or system clock (`System.*`). The optimizer guarantees that I/O operations are never reordered or eliminated across sequence points.

---

## 🔄 Incremental Invalidation Cache

To ensure fast compilation during active development:
* The analysis engine computes cryptographic SHA-256 digests of each source module.
* When a file changes, the **Incremental Invalidation Cache** marks only affected dependent functions for re-analysis, avoiding redundant whole-program sweeps.
