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
  init         Initialize a package or publish-ready library (--lib) in the current directory
  new          Create a project or publish-ready library (--lib) in a new directory
  add          Add a dependency
  remove       Remove a dependency
  install      Install dependencies with SemVer solver, Ed25519 trust, --locked, --offline, --strict-trust
  update       Update dependencies to latest SemVer-compatible versions and rewrite Package.lock
  tree         Display resolved direct and transitive dependency tree
  audit        Audit locked dependencies for security advisories, yanked releases, and revoked signers
  trust        Manage trusted Ed25519 signers, @org scopes, registry root keys, rotations, and revocations
  token        Create, list, and revoke scoped multi-tenant registry API tokens
  owner        Manage package co-owners and server-pinned Ed25519 signers on a remote registry
  lock         Freeze dependencies and verify lockfile checksums
  pack         Package the project into a deterministic .tar.gz / .synpkg archive
  publish      Sign and publish a release to a local directory or HTTP(S) registry
  keygen       Generate an Ed25519 publisher signing keypair
  login        Save a Bearer token for a remote HTTP(S) Syntra Registry
  logout       Remove saved credentials for a remote Syntra Registry
  search       Search packages in a Syntra Package Registry
  info         Inspect package versions, checksums, and Ed25519 signers
  yank         Yank or un-yank a published release (`<name>@<version>`)
  registry     Host and administer a production-hardened HTTP/HTTPS Syntra Package Registry server + web portal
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
Executes a `.syn` file via the interpreter (or cached native fast path). Defaults to `src/main.syn` when no file is provided.

```bash
syn run [--bin <name>] [--fast] [--sar] [--allow-ffi] [file.syn] [args...]
```

* `--bin <name>`: Runs a named project binary from `src/bin/<name>.syn`.
* `--fast`: Compiles into a private per-UID `0o700` native binary cache keyed by full SHA-256 + `link_libs`.
* `--sar`: Enables the experimental Self-Adapting Runtime (SAR) W^X JIT governor.
* `--allow-ffi`: Explicitly opts in to `extern "C"` FFI declarations (disabled by default via `[FFI-003]`).

---

## 🏗️ `syn build`
Compiles a Syntra program into a standalone native binary via Cranelift (default) or UB-free LLVM `-O3` + ThinLTO (`--release`). Defaults to `src/main.syn` when no file is provided.

```bash
syn build [--bin <name>] [--release] [--cpu=portable|native] [--target <triple>] [--allow-ffi] [--link-lib <name>] [-g] [--debug-map] [--pgo] [file.syn] -o my_app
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

## 📦 Packages, Registry, Trust & Provenance

```bash
# Scaffolding & publishing
syn init [--lib] [name]
syn new [--lib] <path>
syn keygen [--out syntra-publisher.key]
syn login --registry https://registry.example.com --token <token>
syn publish --registry https://registry.example.com --sign-key syntra-publisher.key --description "..."
syn search <query> [--registry <dir-or-url>]
syn info <package> [--registry <dir-or-url>]
syn yank <name>@<version> [--registry <dir-or-url>] [--undo]

# Dependency resolution, offline CI, updates & auditing
syn install [--registry <dir-or-url>] [--locked] [--offline] [--strict-trust] [--expected-signer <hex_pubkey>] [--allow-untrusted-signer]
syn update [package] [--registry <dir-or-url>] [--strict-trust]
syn tree
syn audit [--registry <dir-or-url>] [--fail-on low|medium|high|critical]
syn lock [--check]
syn pack

# Cryptographic trust store (`.syntra/trust.toml` & `~/.syntra/trust.toml`)
syn trust add [--project] <pkg-or-@scope> <ed25519_pub_hex>
syn trust add [--project] --registry <url-or-dir> <root_pub_hex>
syn trust list [--project]
syn trust rotate [--project] <package> <new_ed25519_pub_hex>
syn trust revoke [--project] <compromised_ed25519_pub_hex>
syn trust verify

# Production multi-tenant registry server & administration
syn registry serve --dir ./syntra-registry [--storage s3://bucket/prefix --s3-endpoint <url> --s3-region <region>] \
    --bind 0.0.0.0:8787 --token <admin_secret> [--root-sign-key root.key] \
    [--workers 32 --max-queue 256 --rate-limit 600 --trust-proxy] \
    [--tls-cert cert.pem --tls-key key.pem]
syn registry user add <username> --role user|admin [--org @acme] --registry <url>
syn registry advisory add <package> --id SYN-2026-0001 --severity high --affected "<1.2.3" --title "..." --registry <url>
syn token create <name> --scope publish --scope yank [--package @acme/sdk] [--days 30] [--user <username>]
syn token list
syn token revoke <token_id>
syn owner list <package>
syn owner add <package> <username>
syn owner remove <package> <username>
syn owner add-signer <package> <ed25519_pub_hex>

# Build provenance manifests
syn manifest src/main.syn [--target <triple>] [--sign-key <path>] [--json]
syn manifest --verify-manifest <manifest.json> [--expected-signer <hex_pubkey>] [--require-signature]
```

* **Universal Package Entry & Strict Visibility:** Every Syntra app and library uses strictly `src/main.syn` as its entry point (importing another package automatically strips its top-level `func main()`). Visibility follows Option 1: `private` is file-private, unannotated declarations are package-private (blocked across packages with `[LANG-022]`), and `public` exports symbols across package boundaries. Aliased (`import "pkg" as p;`) and selective (`import { A, B as C } from "pkg";`) imports are supported across all three backends and `syn lsp`.
* **Transitive SemVer Solver, Scoped Packages & Global Config:** `syn install` solves full transitive dependency graphs (including scoped `@org/pkg` packages and diamond ranges) using deterministic backtracking, writes `Package.lock` v2 (`signer`, `archive_sha256`, transitive edges), caches verified artifacts in `~/.syntra/cache/packages/<sha256>/`, and resolves registries via `--registry` -> `SYNTRA_REGISTRY_URL`/`DIR` -> `Package.syn` `registry` -> `~/.syntra/config.toml` `[registry].default` with automatic cryptographically verified failover across `[registry].mirrors`.
* **Layered Trust & TUF-Lite Verification:** Enforces strict fail-closed precedence (revocations -> CLI `--expected-signer` -> `Package.lock` v2 continuity pin -> `.syntra/trust.toml` / `~/.syntra/trust.toml` -> TUF-lite root-signed `index.json.sig` first install). Every release is verified via Ed25519 + SHA-256 before extraction through Syntra's pure-Rust safe `.tar.gz` extractor.


---

## 💡 `syn plan`, `syn experiment`, `syn approve`, `syn learn`, `syn mail`

* `syn plan src/main.syn`: Runs `TrustedPreconditionVerifier` (including DFS mutual-recursion cycle checks) against AST/SIR facts.
* `syn experiment` / `syn approve`: Runs isolated sandbox experiments (Linux Tier-1 Strict with cgroup v2 + userns + `syntra-sandbox-supervisor`, or macOS/Windows Guarded mode) and writes integrity-bound `.syntra/approved_strategy.json`.
* `syn learn <train|eval|list|rollback|revoke|audit>`: Manages SLS ensemble models with fail-closed finite-metric evaluation gates.
* `syn mail verify --host <host> --port <port> --user <user> [--pass <password>]`: Verifies implicit TLS (`465`) or mandatory `STARTTLS` + `AUTH PLAIN` (supports `SYNTRA_SMTP_PASSWORD` env var).
