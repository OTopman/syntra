# Unified CLI Reference (`syn`)

The `syn` binary is the unified command-line interface for the Syntra compiler, runtime, package manager, intelligence engine, and developer tooling.

---

## 📋 Command Summary

```
Usage: syn [FILE] [ARGS]... [COMMAND]

Commands:
  run          Fast-execute a Syntra source file
  build        Compile a Syntra source file into a native standalone binary
  check        Check a Syntra source file for syntax and type errors
  sir          Lower to SIR and verify
  opt          Optimize a source file and dump SIR
  plan         Consult the Syntra Intelligence Engine for strategy recommendations
  manifest     Inspect a cryptographic BuildIdentity manifest
  doc          Generate API documentation from AST doc-comments
  init         Initialize a package in the current directory
  new          Create a project in a new directory
  add          Add a dependency
  remove       Remove a dependency
  install      Install dependencies and generate syntra.lock
  lock         Freeze dependencies and verify Package.lock checksums
  pack         Package the project into a .synpkg archive
  fmt          Format Syntra source files
  lsp          Launch the Language Server
  analyze      Perform escape analysis and call-graph verification
  experiment   Run sandboxed compilation experiments and Pareto ranking
  approve      Approve an optimization candidate strategy
  profile      Profile runtime execution
  tune         Run profile-guided optimization tuning
  debug        Debug a Syntra program
  learn        Manage SLS models and governance
  mail         Inspect MIME messages and verify SMTP relays
```

The CLI also accepts a source file directly as `syn path/to/file.syn [ARGS]...`.

---

## 🏃 `syn run`
Executes a `.syn` file using the interpreter.

```bash
syn run [--sar] src/main.syn [args...]
```

### Options:
* `--sar`: Enables the Self-Adapting Runtime (SAR) governor with live W^X Cranelift JIT specialization (`--target` host ISA) and dynamic entry/arithmetic guard checks for hot pure/scalar functions, automatically deoptimizing back to the interpreter on guard faults.

---

## 🏗️ `syn build`
Compiles a Syntra program into a stripped, standalone native machine binary using Cranelift.

```bash
syn build src/main.syn -o my_app
```

### Options:
* `-o, --output <path>`: Output executable name.
* `--target <triple>`: Target triple, such as `x86_64-apple-darwin` or `aarch64-unknown-linux-gnu`.
* `--pgo`: Enable PGO using `profile.synlock`.
* `--profile <path>`: Use a custom profile snapshot or lockfile for PGO.

---

## 🔍 `syn check`
Performs lexical parsing, AST generation, static type checking, symbol resolution, and strict memory-domain verification (`MEM-014`, `MEM-023`, `MEM-002` when `build.memory_domains = "strict"` is configured) without running the code.

```bash
syn check src/main.syn
```

---

## 🧱 `syn sir` and `syn opt`

`syn sir <file>` lowers a source file to SIR and verifies it. `syn opt <file>` runs the optimization pipeline and prints SIR.

```bash
syn sir src/main.syn
syn opt src/main.syn
```

---

## 🪄 `syn fmt`
Reformats Syntra source files with standardized indentation, brace style, and spacing:

```bash
syn fmt [--check] src/main.syn
```

Use `--stdin` to format one source buffer from standard input and write the result to standard output.

---

## 📚 `syn doc`
Extracts API documentation from `///` comments. Markdown is the default; HTML is also available.

```bash
syn doc --format markdown --output docs/api.md src/main.syn
```

---

## 🔌 `syn lsp`
Starts the standard Language Server Protocol (LSP) over stdio with JSON-RPC Content-Length framing. Used by VS Code, Cursor, Neovim, and other editors:

```bash
syn lsp
```

---

## 💡 `syn plan`
Consults the Syntra Intelligence Engine (AIE) for strategy recommendations:

```bash
syn plan src/main.syn
```

`TrustedPreconditionVerifier` (`crates/intelligence/src/verifier.rs`) checks each proposed strategy directly against AST/SIR facts (`Plan-Verified` holds only verifier-certified strategies such as pure DCE, constant propagation/folding, tail-call self-recursion, local stack promotion, or host ISA targets). Unverified/opaque strategies and advisory `SLS-ML-*` weights fail closed into `Plan-Recommended`.

---

## 🔬 `syn experiment` and `syn approve`
Runs candidate compilation experiments with sandbox differential verification and Pareto ranking. Sandbox enforcement and cross-platform acceptance remain under review.

```bash
syn experiment src/main.syn
syn experiment --iterations 10 src/main.syn
syn approve <candidate_id> [--dir <project_dir>] [--source src/main.syn]
```

`syn approve` requires matching, passing experiment evidence in `.syntra/datasets/training_records.jsonl` for the current host OS/architecture and writes an integrity-checked `.syntra/approved_strategy.json` bound to the source, target, and post-optimization SIR digest.

---

## 📜 `syn manifest`
Computes, signs, verifies, and prints canonical SHA-256 `BuildIdentity` manifests using the same preparation, optimization, and provenance pipeline as `syn build`:

```bash
syn manifest src/main.syn [--target <triple>] [--pgo] [--profile <path>] [--sign-key <path>] [--json]
syn manifest --verify-manifest <manifest.json> [--expected-signer <hex_pubkey>] [--require-signature]
```

* `--sign-key <path>`: Sign the manifest using an RFC 8032 Ed25519 seed (32-byte hex or PEM PKCS#8).
* `--verify-manifest <path>`: Verify canonical fields and any Ed25519 signature (failing closed on tamper or missing signature when `--require-signature` is passed).

---

## ✉️ `syn mail verify`
Verifies SMTP relay handshakes over implicit TLS (port `465`) or mandatory `STARTTLS` + `AUTH PLAIN`, failing closed before credentials are transmitted if `STARTTLS` or certificate/hostname verification fails:

```bash
syn mail verify --host <host> --port <port> --user <user> --pass <password> [--ca-cert <pem_path>]
```

---

## 🧠 `syn learn`
Manages the Syntra Learning System (SLS) models and governance:

Subcommands are `train`, `eval`, `list`, `rollback`, `revoke`, and `audit`. Use `syn learn <COMMAND> --help` for the arguments accepted by each subcommand.

---

## 🔒 `syn lock`
Resolves external dependencies declared in `Package.syn` and writes the deterministic `Package.lock` file:

```bash
syn lock
syn lock --check  # Check the existing lockfile without updating it
```
