# Memory Domains & Safety

Syntra supports optional compile-time memory-domain and ownership verification controlled by `build.memory_domains` in `Package.syn` or `syntra.toml`:

- `"strict"`: Enforces compile-time checks across `syn check`, `syn run`, `syn build`, `syn sir`, and `syn opt`:
  - **`MEM-014` (Lifetime / Use-After-Release):** Rejects use of values allocated from an `Arena` after `.reset()` or `.destroy()`, use of closed `Channel`/`TcpStream` handles, and double-`destroy()` / double-`close()`.
  - **`MEM-023` (Arena Escape):** Rejects escaping arena-allocated or `Arena.scoped(...)` references via `return`, outer variable/field assignments, arrays, or container inserts.
  - **`MEM-002` (Cross-Thread Isolation):** Rejects capturing arena handles or arena-allocated references inside `Task.spawn(...)` or `ThreadPool.submit(...)` lambdas.
- `"off"` (or omitted): Disables strict compile-time domain checks (runtime arena/channel bounds and handle checks still apply).

Unknown `build.memory_domains` values fail closed at manifest load time. Both AST dataflow verification (`syntra_frontend::verify_strict_memory_domains`) and SIR allocation/escape verification (`syntra_analysis::EscapeAnalyzer::verify_strict_domains`) must pass cleanly when `"strict"` is active.

When `build.memory_domains` is `"strict"`, `MEM-002` (cross-thread arena capture), `MEM-014` (use-after-reset/destroy/close and double-release), and `MEM-023` (arena/scoped-arena escape) are actively enforced at compile time. Additional Rust-style ownership and exclusive-borrow rules remain future design goals rather than implemented language modes:

- **MEM-001 — Ownership:** General RAII move/ownership tracking beyond `Arena`, `Channel`, and `TcpStream` handles needs future language design and conformance evidence.
- **MEM-003 — Generalized Borrow Lifetimes:** General reference/borrow lifetimes outside `Arena` and `Arena.scoped(...)` require compiler and runtime design work.
- **MEM-004 — Exclusive Mutation:** Read/write borrow exclusivity rules (`&mut` / exclusive references) remain a future language goal.

See the [package manifest reference](../tools/package-manifest.md) for supported build settings. Do not rely on `"off"` mode for compile-time ownership or isolation guarantees. For untrusted candidate workloads, use the separate OS sandbox (`Guarded` mode is verified across Linux, macOS, and Windows CI; Linux `Strict` mode requires a delegated cgroup v2 and unprivileged user-namespace host).
