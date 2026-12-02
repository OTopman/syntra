# Autonomous Experimentation Engine (SECE)

The Syntra Experimental Compilation Engine (SECE) is a prototype candidate generator and benchmark runner implemented in `crates/sandbox/`. It currently compares four fixed SIR variants; it does not search arbitrary compiler strategies or deploy generated binaries.

---

## 🔬 How SECE Works

The current generator emits these candidates:

```
                       ┌─────────────────────────┐
                       │   Syntra Source (.syn)  │
                       └────────────┬────────────┘
                                    │
                       [Candidate Generation Engine]
                      (fixed SIR transformations)
                                    │
                                    ├─── Baseline
                                    ├─── EscapePromoted
                                    ├─── ConstantFolded
                                    └─── AggressiveCombined
                                    │
                         [Process Sandbox Runner]
                        (platform sandbox provider,
                         timeout and output limits)
                                    │
                     [Multi-Objective Metrics Collector]
                    (runtime, code size, compile time)
                                    │
                       [Pareto Frontier Optimizer]
                    (Selects non-dominated solutions)
                                    │
                       [Experiment Report]
```

`EscapePromoted` applies the current escape-promotion pass. `ConstantFolded` applies constant folding and dead-code elimination. `AggressiveCombined` applies both. These names describe the current SIR passes; SECE does not currently generate loop-unrolling, vectorization, or memory-domain variants.

---

## 🛡️ Sandbox Process Isolation

Each candidate is compiled and executed as a child process through the configured sandbox provider. The runner defaults to strict enforcement, a five-second timeout, a 128 MiB memory ceiling, and 1 MiB stdout/stderr limits. Strict mode refuses to launch when the host cannot verify the required controls. Native Linux and Windows sandbox acceptance remains open; this runner has not passed the cross-platform security gate. Do not use it for hostile programs or assume that process separation alone isolates the host.

---

## 📊 Pareto Frontier Optimization

SECE currently records:
1. **Execution time:** Per-candidate mean, minimum, p95, and standard deviation across samples. Benchmark samples must match the verified run's exit status, stdout, and stderr.
2. **Binary size:** Compiled executable size in bytes.
3. **Compile time:** Compilation duration in milliseconds.

A candidate $A$ dominates candidate $B$ if it is no worse in mean execution time, binary size, and compile time, and strictly better in at least one. SECE marks the non-dominated candidates as Pareto optimal. It does not measure peak memory or energy, and it does not select using deployment profiles.

---

## 💻 Running SECE via CLI

To run autonomous experimentation on any source file:

```bash
syn experiment examples/hello.syn
```

The report lists each candidate ID and strategy, verification status, mean latency, relative speedup, binary size, and Pareto status. It recommends a candidate only from measured Pareto results; this recommendation is experimental evidence, not a deployment approval. The CLI's `--iterations` option controls benchmark sample count (minimum three in the experiment path).
