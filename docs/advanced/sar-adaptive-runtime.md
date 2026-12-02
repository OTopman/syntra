# Self-Adapting Runtime (SAR)

When enabled via `syn run --sar`, SAR combines telemetry governance with a live, guard-checked Cranelift JIT tier (`crates/runtime/src/jit.rs`, `crates/runtime/native/syntra_jit.c`) backed by strict W^X memory protection (`mmap(RW)` -> `mprotect(RX)` on x86_64/Linux; `MAP_JIT` + `pthread_jit_write_protect_np` on Apple ARM64) and deterministic deoptimization back to the interpreter. OS worker-pool resizing remains advisory-only in telemetry reports.

---

## 🏛️ SAR Architecture

Hot functions (excluding `main`, non-async, scalar signatures/control flow) compile automatically on call threshold (`>= 4` calls) with entry guards registered in `CodeCache`:

```
                  ┌────────────────────────────────────────┐
                  │          Hot Function Call             │
                  └───────────────────┬────────────────────┘
                                      │
                         [Active Code Cache Entry]
                         (TypeGuard + NonNullGuard)
                                      │
                   ┌──────────────────┴──────────────────┐
                   ▼                                     ▼
            [Guards Pass]                        [Guard / Runtime Deopt]
       Execute W^X Cranelift JIT             Return Status 1 / Bailout
       (Div-Zero / Overflow Guarded)                     │
                                               [Deopt Manager]
                                         Reconstruct Frame State
                                         Fall Back to Interpreter
                                                         │
                                        ┌────────────────┴────────────────┐
                                        ▼                                 ▼
                              [Faults >= Threshold]            [Telemetry Evaluation]
                             Retire & Blacklist Entry        Report Pacing/Scale Action
                                                             (worker resize advisory only)
```

Pure/scalar subsets (`int`, `float`, `bool`, `void`, local variables, conditionals, `while`/`for` loops, arithmetic including guarded `i64::MIN / -1` and div/mod-by-zero deopt) execute directly in native JIT code. Functions using objects, calls, exceptions, or async frames fall back cleanly to the interpreter without activating an unsafe specialization. Background synthetic queue entries still reject unverified requests (`SpecialisationUnavailable`).

---

## 🛡️ Dynamic Guards (`crates/runtime/src/guards.rs`)

SAR uses speculative optimization guarded by low-overhead runtime invariant checks:

1. **`TypeGuard`:** Verifies that arguments match the specialized native types (`Int`, `Float`, `Bool`) at entry.
2. **`RangeGuard`:** Verifies that an integer or index remains within predicted bounds (e.g. `0 <= index < length`), eliminating array bounds checks.
3. **`NonNullGuard`:** Asserts that an argument/object reference is non-null.
4. **`MonomorphicReceiverGuard`:** Asserts that a polymorphic method call site dispatches to the single expected receiver class.
5. **`LoopBoundGuard`:** Fails closed and deoptimizes when loop-bound preconditions are absent.

If an entry guard or runtime JIT check (such as division/modulo by zero) fails, SAR records a deopt event and transparently re-executes the call in the interpreter.

---

## ↩️ Deoptimization & State Reconstruction (`crates/runtime/src/deopt.rs`)

When an optimistic assumption is violated:
* The native stub returns status `1` cleanly (`deopt_block`) and the interpreter evaluates the call synchronously (preserving exact runtime errors such as division by zero).
* `DeoptManager` records the event; after repeated faults (`>= 3`), the specialization is retired from `CodeCache` and the function is blacklisted against re-JIT thrashing.

---

## 💾 Code Cache & Active Frame Pinning (`crates/runtime/src/code_cache.rs`)

The `CodeCache` stores specialization metadata with declared size accounting and bounded LRU eviction:
* **Pinning:** Callers can pin entries while frames execute; pinned entries are protected from eviction.
* **Replacement:** Pinned identities cannot be replaced. Capacity or overflow failures preserve the existing cache contents.

---

## 🎛️ Memory Pacing Governor & Worker Scaling (`crates/runtime/src/sar.rs`)

* **Default-Off Safety (RUN-020):** SAR is disabled by default and enabled explicitly via `--sar` in the CLI or `"syntra.sar.enabled": true` in configuration.
* **Worker Scaling:** Computes a suggested worker count from telemetry; the action does not resize an actual pool.
* **Fault Injection:** Includes deterministic fault injection hooks for testing deopt resilience under simulated memory pressure and network latency spikes.
