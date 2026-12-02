# Memory Domains & Safety

Syntra supports optional compile-time memory-domain and ownership verification controlled by `build.memory_domains` in `Package.syn` or `syntra.toml`:

- `"strict"`: Enforces compile-time checks across `syn check`, `syn run`, `syn build`, `syn sir`, and `syn opt`:
  - **`MEM-014` (Lifetime / Use-After-Release):** Rejects use of values allocated from an `Arena` after `.reset()` or `.destroy()`, use of closed `Channel`/`TcpStream` handles, and double-`destroy()` / double-`close()`.
  - **`MEM-023` (Arena Escape):** Rejects escaping arena-allocated or `Arena.scoped(...)` references via `return`, outer variable/field assignments, arrays, or container inserts.
  - **`MEM-002` (Cross-Thread Isolation):** Rejects capturing arena handles or arena-allocated references inside `Task.spawn(...)` or `ThreadPool.submit(...)` lambdas.
- `"off"` (or omitted): Disables strict compile-time domain checks (runtime arena/channel bounds and handle checks still apply).

Unknown `build.memory_domains` values fail closed at manifest load time. Both AST dataflow verification (`syntra_frontend::verify_strict_memory_domains`) and SIR allocation/escape verification (`syntra_analysis::EscapeAnalyzer::verify_strict_domains`) must pass cleanly when `"strict"` is active.

The `MEM-001..004` properties below are design goals, not implemented language modes or guarantees:

- **MEM-001 — Ownership:** resource ownership and deterministic cleanup need conformance evidence.
- **MEM-002 — Domain isolation:** cross-domain access restrictions need implementation and negative-test evidence.
- **MEM-003 — Borrow lifetimes:** use-after-free prevention needs compiler and runtime coverage.
- **MEM-004 — Exclusive mutation:** borrow and mutation rules need language conformance coverage.

See the [package manifest reference](../tools/package-manifest.md) for supported build settings. Do not rely on runtime arena allocation for ownership or isolation. Use the separate OS sandbox only for untrusted workloads; its cross-platform acceptance remains open.
