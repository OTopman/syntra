# Unified CLI Reference (`syn`)

The `syn` binary is the unified command-line interface for the Syntra `v1.0.0` compiler, runtime, package manager, debugger, formatter, doc generator, LSP server, and provenance engine.

---

## 📋 Command Summary

```
Usage: syn [FILE] [ARGS]... [COMMAND]

Commands:
  run          Execute a Syntra source file (interpreter or cached --fast native)
  build        Compile a Syntra source file into a native standalone binary
  check        Check syntax, types, FFI boundaries, and strict memory domains
  test         Discover and run Syntra test suites (--native, --filter)
  debug        Interactive CLI debugger or DAP server (--dap)
  fmt          Lexer-aware idempotent source formatter (--check, --stdin)
  doc          Generate Markdown or standalone HTML API documentation
  lsp          Launch the Language Server Protocol (LSP) server over stdio
  sir          Lower to SIR and run the dominance/type SIR verifier
  opt          Run the optimization pipeline and dump SIR
  analyze      Perform escape analysis and call-graph verification
  init         Initialize a package in the current directory
  new          Create a project in a new directory
  add          Add a dependency
  remove       Remove a dependency
  install      Install dependencies with SHA-256 & Ed25519 verification
  lock         Freeze dependencies and verify lockfile checksums
  pack         Package the project into a deterministic .tar.gz / .synpkg archive
  publish      Sign and publish a release manifest to a registry
  manifest     Compute, sign, and verify canonical BuildIdentity manifests
  plan         Consult the Syntra Intelligence Engine for strategy recommendations
  experiment   Run sandboxed compilation experiments and Pareto ranking
  approve      Approve an optimization candidate strategy
  profile      Profile runtime execution
  tune         Run profile-guided optimization tuning
  learn        Manage SLS models and governance
  mail         Inspect MIME messages and verify SMTP relays
```

The CLI also accepts a source file directly as `syn path/to/file.syn [ARGS]...`.

---

## 🏃 `syn run`
Executes a `.syn` file via the interpreter (or cached native fast path).

```bash
syn run [--fast] [--sar] [--allow-ffi] src/main.syn [args...]
```

* `--fast`: Compiles into a private per-UID `0o700` native binary cache keyed by full SHA-256 + `link_libs`.
* `--sar`: Enables the experimental Self-Adapting Runtime (SAR) W^X JIT governor.
* `--allow-ffi`: Explicitly opts in to `extern "C"` FFI declarations (disabled by default via `[FFI-003]`).

---

## 🏗️ `syn build`
Compiles a Syntra program into a standalone native binary via Cranelift (default) or UB-free LLVM `-O3` + ThinLTO (`--release`).

```bash
syn build [--release] [--cpu=portable|native] [--target <triple>] [--allow-ffi] [--link-lib <name>] [-g] [--debug-map] [--pgo] src/main.syn -o my_app
```

* `--release`: Enables UB-free LLVM `-O3` + cross-module ThinLTO optimization.
* `--cpu=portable|native`: Selects portable machine code (default) or host-tuned SIMD (`AVX2`/`FMA`/`NEON`).
* `-o, --output <path>`: Output executable path.
* `--target <triple>`: Cross-compilation target triple (e.g., `x86_64-apple-darwin`, `aarch64-unknown-linux-gnu`).
* `--allow-ffi` / `--link-lib <name>`: Opts in to safe bounded C FFI and links specified system libraries.
* `-g` / `--debug-map`: Emits DWARF debug sections and source-span debug map sidecar.
* `--pgo` / `--profile <path>`: Enables Profile-Guided Optimization using `profile.synlock`.

---

## 🧪 `syn test`
Discovers `*_test.syn` / `test_*.syn` suites and executes test functions.

```bash
syn test [--native] [--filter <pattern>] [--allow-ffi] [path]
```

* `--native`: Compiles and executes tests natively instead of using the interpreter.
* `--filter <pattern>`: Filters test files and individual `test_*` functions by substring match.

---

## 🐞 `syn debug`
Starts the interactive CLI debugger or the VS Code Debug Adapter Protocol (`--dap`) server.

```bash
syn debug [--dap] [--allow-ffi] src/main.syn
```

Supports live lock-free `setBreakpoints`, function breakpoints, stepping (`next`/`stepIn`/`stepOut`), stack frames, locals inspection, and expression evaluation without deadlocking on EOF or running-state queries.

---

## 🔍 `syn check`, `syn sir`, `syn opt`, `syn analyze`
Static analysis, SIR verification, and optimization inspection:

```bash
syn check [--dump-sir] src/main.syn
syn sir src/main.syn
syn opt src/main.syn
syn analyze src/main.syn
```

---

## 🪄 `syn fmt` & 📚 `syn doc` & 🔌 `syn lsp`
```bash
syn fmt [--check] [--stdin] src/main.syn
syn doc --format html --output docs/api src/
syn lsp
```

* `syn fmt`: Lexer-aware idempotent formatter preserving strings, `$"...{expr}..."` interpolations, and comments.
* `syn doc`: Generates XSS-escaped Markdown or standalone single-file / multi-page HTML documentation.
* `syn lsp`: JSON-RPC Content-Length LSP server with scope-aware rename/references, imported-file diagnostic isolation, and full built-in docs.

---

## 📦 Packages & Provenance (`syn install`, `syn lock`, `syn pack`, `syn publish`, `syn manifest`)

```bash
syn lock [--check]
syn install [--allow-untrusted-signer]
syn pack
syn manifest src/main.syn [--target <triple>] [--sign-key <path>] [--json]
syn manifest --verify-manifest <manifest.json> [--expected-signer <hex_pubkey>] [--require-signature]
```

* `syn install` verifies SHA-256 digests and Ed25519 release signatures in memory before extracting via Syntra's pure-Rust safe `.tar.gz` extractor (rejecting symlinks, hardlinks, traversal, and bombs). Untrusted/self-signed manifests fail closed unless `--allow-untrusted-signer` is explicitly passed.

---

## 💡 `syn plan`, `syn experiment`, `syn approve`, `syn learn`, `syn mail`

* `syn plan src/main.syn`: Runs `TrustedPreconditionVerifier` (including DFS mutual-recursion cycle checks) against AST/SIR facts.
* `syn experiment` / `syn approve`: Runs isolated sandbox experiments (Linux Tier-1 Strict with cgroup v2 + userns + `syntra-sandbox-supervisor`, or macOS/Windows Guarded mode) and writes integrity-bound `.syntra/approved_strategy.json`.
* `syn learn <train|eval|list|rollback|revoke|audit>`: Manages SLS ensemble models with fail-closed finite-metric evaluation gates.
* `syn mail verify --host <host> --port <port> --user <user> [--pass <password>]`: Verifies implicit TLS (`465`) or mandatory `STARTTLS` + `AUTH PLAIN` (supports `SYNTRA_SMTP_PASSWORD` env var).
