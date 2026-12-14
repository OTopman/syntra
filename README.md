# The Syntra Programming Language (`v1.0.0`)

[![Release](https://img.shields.io/badge/version-1.0.0-brightgreen.svg)](docs/STABILITY.md)
[![Language Edition](https://img.shields.io/badge/edition-2026-blue.svg)](specifications/01-master-language-specification.md)
[![License](https://img.shields.io/badge/license-MIT%20%7C%20Apache--2.0-purple.svg)](LICENSE-MIT)
[![Security Policy](https://img.shields.io/badge/security-SECURITY.md-teal.svg)](SECURITY.md)
[![VS Code Extension](https://img.shields.io/badge/vscode-TypeScript%20IntelliSense-blueviolet.svg)](editors/vscode/syntra-lang/)

**Syntra** is a fast, memory-safe, natively compiled systems and web programming language featuring **UB-free LLVM `-O3` + ThinLTO release builds, automatic Stop-The-World (STW) garbage collection, native HTTPS/TLS 1.2+, parameterized SQLite3 & PostgreSQL v3.0 drivers, constant-time native cryptography, safe capability-gated C FFI, and cryptographic build provenance**.

---

## 🌟 v1.0.0 Production Highlights

* **⚡ Native Dual-Backend Compilation:** Fast Cranelift builds (`syn build`) plus UB-free LLVM `-O3` + cross-module ThinLTO release builds (`syn build --release`, with opt-in `--cpu=native` host SIMD tuning). Escape-analysis stack promotion and constructor stack-inlining eliminate short-lived heap allocations automatically without sacrificing bounds or null safety.
* **♻️ Unified Automatic Memory Management:** Thread-safe Stop-The-World (STW) garbage collection across objects, arrays, strings, and maps with zero-lock single-threaded fast paths, thread-local small-object pooling, and optional strict `Arena` memory domains (`MEM-001..023`). Verified under ASan, UBSan (250,000+ mutated fuzz inputs), TSan, and sustained zero-leak soak tests.
* **🌐 Production Web, HTTP/1.1 & Native TLS 1.2/1.3:** Cross-platform networking (Linux, macOS, Windows Winsock2) with verified outbound & inbound OpenSSL TLS on Unix (`TcpListener.listenTls`, `App.listenTlsConcurrent`), RFC 9112 chunked transfer encoding with anti-smuggling validation, bounded HTTP/1.1 Keep-Alive, text & binary WebSocket framing, and cloud/SMTP email transports.
* **🔐 Constant-Time Native Cryptography (`std/crypto.syn`):** Native SHA-256, SHA-512, HMAC-SHA256, PBKDF2-HMAC-SHA256, HKDF-SHA256, ChaCha20-Poly1305 AEAD, AES-256-GCM AEAD, Ed25519 signatures, OS CSPRNG, constant-time comparison, and secure zeroization.
* **🗄️ Production Databases (`std/sqlite.syn` & `std/postgres.syn`):** Zero-dependency dynamic SQLite3 driver (parameterized prepared statements, WAL mode, ACID transactions, safe opaque handles) and a pure-Syntra PostgreSQL Wire Protocol v3.0 driver (`SSLRequest` + TLS, RFC 5802 `SCRAM-SHA-256`, Extended Query `$1..$N` binding, transactions, and `PgPool`).
* **🔌 Safe Bounded C FFI (`extern "C"`):** Statically enforced FFI-safe ABI type boundary (`[FFI-001]`/`[FFI-002]`), fail-closed capability opt-in (`--allow-ffi` or `[security] allow_ffi = true`) enforced across all CLI subcommands, STW GC safe-region wrapping, NULL-safe string copying, and cryptographic `BuildIdentity` FFI import hashing.
* **🧵 Concurrency & Signals:** Typed `async func`, `Task.spawn`, capturing closures, bounded `Channel` with `Channel.select`, `ThreadPool`, `Mutex`, `AtomicInt`, and async-signal-safe `Signal.trapShutdown()` / `Signal.shouldShutdown()`.
* **🧰 Complete Developer Tooling:** Workspace-trust-gated VS Code/Cursor extension (`v1.0.0`), scope-aware LSP (`syn lsp`), interactive CLI & DAP debugger (`syn debug --dap`), lexer-aware formatter (`syn fmt`), standalone HTML/Markdown doc generator (`syn doc`), per-function `syn test --filter`, and pure-Rust safe package extraction with SHA-256 lockfiles and fail-closed Ed25519 signing (`syn install`, `syn publish`, `syn manifest`).

See [docs/STABILITY.md](docs/STABILITY.md), [docs/PRODUCTION_GUIDE.md](docs/PRODUCTION_GUIDE.md), [SECURITY.md](SECURITY.md), and [CHANGELOG.md](CHANGELOG.md) for SemVer guarantees, security boundaries, and production recipes.

---

## 🚀 Quick Start

### 1. Install the `syn` Toolchain

**macOS / Linux (`x86_64` & `arm64`, SHA-256 verified POSIX installer):**
```sh
curl -fsSL https://raw.githubusercontent.com/OTopman/syntra/main/scripts/install.sh | sh
```

**Windows PowerShell (`x86_64`, SHA-256 verified installer):**
```powershell
irm https://raw.githubusercontent.com/OTopman/syntra/main/scripts/install.ps1 | iex
```

**Or build from source (Rust 1.75+):**
```bash
git clone https://github.com/OTopman/syntra.git
cd syntra
cargo build --release --bin syn
```

### 2. Verify Installation

```bash
syn --version
# Output: syn 1.0.0
```

### 3. Create, Build & Run Your First Project

```bash
syn init my_project
cd my_project

# Interpret directly
syn run src/main.syn

# Compile to a maximum-speed portable native binary (LLVM -O3 + ThinLTO)
syn build --release src/main.syn -o my_app
./my_app
```

---

## 💻 Language Tour at a Glance

### Hello World & Standard I/O

```syntra
// examples/hello.syn
namespace Main {
    func main(): void {
        System.println("Hello, Syntra 2026!");
    }
}
```

### Object-Oriented Programming & Interfaces

```syntra
interface Printable {
    func describe(): string;
}

class User implements Printable {
    public int id;
    public string username;
    private bool active;

    new(int id, string username) {
        this.id = id;
        this.username = username;
        this.active = true;
    }

    public func describe(): string {
        return "User #" + this.id + ": " + this.username;
    }
}

func main(): void {
    User user = new User(101, "alex");
    System.println(user.describe());
}
```

### Structured Concurrency (Tasks & Channels)

```syntra
func worker(Channel ch, int id): void {
    ch.send(id * 10);
}

func main(): void {
    Channel ch = new Channel(5);

    Task.spawn(() => {
        worker(ch, 1);
    });
    Task.spawn(() => {
        worker(ch, 2);
    });
    Task.spawn(() => {
        worker(ch, 3);
    });

    for (int i = 0; i < 3; i = i + 1) {
        int value = ch.recv();
        System.println("Received: " + value);
    }
}
```

### Real-Time WebSocket Hub & Routes

```syntra
import "web";

func main(): void {
    App app = new App();
    WebSocketHub hub = new WebSocketHub();

    app.ws("/live", (WebSocket ws) => {
        hub.register(ws);
    });
    System.println("Registered '/live', active clients: " + hub.count());
}
```

---

## 🏛️ System Architecture

Syntra is organized into 12 workspace crates:

```
                    ┌────────────────────────┐
                    │      Source (.syn)     │
                    └───────────┬────────────┘
                                │
                        [syntra_syntax]       (Lexer, Parser, AST, Tokens)
                                │
                        [syntra_frontend]     (Type Checker, Symbols, Loader)
                                │
                          [syntra_sir]        (Syntra Intermediate Representation & Verifier)
                                │
                         [syntra_opt]         (Escape Promotion, ConstFold, DCE, PGO Inlining)
                                │
                   ┌────────────┴────────────┐
                   ▼                         ▼
         [syntra_runtime]          [syntra_backend_cranelift]
      (Interpreter, STW GC,          (Cranelift Dev + LLVM -O3
      Crypto, DB, TLS, FFI)          ThinLTO Native Binaries)
                   ▲                         ▲
                   └────────────┬────────────┘
                                │
              ┌─────────────────┴─────────────────┐
              │                                   │
      [syntra_analysis]                  [syntra_intelligence]
 (Whole-Program Call Graph,          (Multi-Agent Planner, SLS Models,
  Escape, Effect Analysis)           Dataset Governance, ECE Eval)
              │                                   │
              └─────────────────┬─────────────────┘
                                │
                        [syntra_sandbox]      (SECE Sandbox: Linux Strict / Guarded)
                                │
                      [syntra_provenance]     (BuildIdentity & Constant-Time Ed25519)
                                │
                          [syntra_cli]        (Unified CLI: syn, LSP, DAP, PkgMgr)
```

### Workspace Crates Directory

| Crate | Path | Description |
| :--- | :--- | :--- |
| `syntra_syntax` | [`crates/syntax/`](crates/syntax/) | Lexer, AST nodes, tokens, and recursive-descent parser. |
| `syntra_diagnostics` | [`crates/diagnostics/`](crates/diagnostics/) | Source code spans, formatted terminal errors, and diagnostic reporting. |
| `syntra_frontend` | [`crates/frontend/`](crates/frontend/) | Type checker, FFI boundary checks, memory-domain verification, symbol tables, and module loader. |
| `syntra_sir` | [`crates/sir/`](crates/sir/) | Syntra Intermediate Representation, SSA lowering, and dominance/type SIR verifier. |
| `syntra_opt` | [`crates/opt/`](crates/opt/) | Escape-analysis stack promotion, constant folding, DCE, and PGO inlining. |
| `syntra_runtime` | [`crates/runtime/`](crates/runtime/) | Tree-walk interpreter, STW GC native C runtime, TLS, SQLite3, FFI, and constant-time cryptography. |
| `syntra_backend_cranelift`| [`crates/backend_cranelift/`](crates/backend_cranelift/) | Cranelift native backend and UB-free LLVM `-O3` + ThinLTO release codegen with DWARF debug info. |
| `syntra_analysis` | [`crates/analysis/`](crates/analysis/) | Whole-program call graph, alias/escape/effect analysis, and incremental invalidation. |
| `syntra_intelligence` | [`crates/intelligence/`](crates/intelligence/) | Supervised ensemble models, NaN-safe evaluation gates, DFS recursion verification, and dataset governance. |
| `syntra_sandbox` | [`crates/sandbox/`](crates/sandbox/) | SECE candidate runner: Linux Tier-1 Strict isolation (requires delegated cgroup v2 + userns + `syntra-sandbox-supervisor`) and best-effort Guarded mode on macOS/Windows. |
| `syntra_provenance` | [`crates/provenance/`](crates/provenance/) | Canonical `BuildIdentity` SHA-256 digests and constant-time Ed25519 manifest signing/verification. |
| `syntra_cli` | [`crates/cli/`](crates/cli/) | Unified `syn` CLI, pure-Rust safe archive extractor & package manager, LSP, DAP debugger, formatter, and doc generator. |

---

## 🛠️ Unified CLI Reference (`syn`)

```bash
syn [FILE] [ARGS]... [COMMAND]
```

* `syn run [--fast] [--sar] [--allow-ffi] <file>`: Execute a source file with the interpreter (or cached native fast mode).
* `syn build [--release] [--cpu=portable|native] [--target <triple>] [--allow-ffi] [--link-lib <name>] [-g] [--debug-map] [--pgo] <file>`: Compile to a standalone native binary via Cranelift or LLVM `-O3` + ThinLTO.
* `syn check <file>`: Static syntax, type, FFI-boundary, and strict memory-domain verification (`--dump-sir` prints lowered SIR).
* `syn test [--native] [--filter <name>] [--allow-ffi] [path]`: Discover and run test suites with per-function filtering.
* `syn debug [--dap] [--allow-ffi] <file>`: Interactive CLI debugger or VS Code Debug Adapter Protocol server.
* `syn fmt [--check] [--stdin] [file]`: Lexer-aware idempotent source formatter.
* `syn doc [--format markdown|html] [--output <path>] <path>`: Generate Markdown or standalone HTML API documentation.
* `syn lsp`: Start the Language Server Protocol (LSP) server over stdio.
* `syn sir <file>` / `syn opt <file>` / `syn analyze <file>`: Lower/verify SIR, run optimizer passes, or run escape/call-graph analysis.
* `syn init`, `new`, `add`, `remove`, `install`, `lock`, `pack`, `publish`, `manifest`: Verified package and cryptographic provenance workflows.
* `syn plan`, `experiment`, `approve`, `profile`, `tune`, `learn`, `mail`: SECE/SLS experimentation, PGO profiling, and MIME/SMTP tooling.

---

## 🧩 VS Code & Cursor Extension (`editors/vscode/syntra-lang/`)

Syntra ships a workspace-trust-gated TypeScript editor extension (`v1.0.0`):

* **Syntax Highlighting & Grammar:** TextMate grammar covering keywords, interpolated strings (`$"...{expr}..."`), nested comments, `0o` octal literals, compound/bitwise operators, and Phase 3/4 standard types.
* **Context-Aware IntelliSense:** Completions, hover docs, and signature help for `System`, `Math`, `File`, `Dir`, `Json`, `Crypto`, `Sqlite`, `TcpListener`, `TcpStream`, `WebSocket`, `Task`, `Channel`, `ThreadPool`, `Mutex`, `AtomicInt`, `Signal`, and local/class members via live `syn lsp`.
* **Manifest IntelliSense:** Dedicated completions, diagnostics, and hover docs for both `syntra.toml` (including `[security] allow_ffi` and `[build] link_libs`) and `Package.syn`.
* **Integrated Debugging & Test Explorer:** Native DAP debugging (`syn debug --dap`), clickable Test Explorer, document outline, scope-aware rename/references, and format-on-save.

To install the extension locally:
```bash
./install_extension.sh
```

---

## 📚 Documentation

* [**Production Deployment Guide**](docs/PRODUCTION_GUIDE.md)
* [**v1.0.0 Stability & SemVer Policy**](docs/STABILITY.md)
* [**Security Policy & Threat Model**](SECURITY.md)
* [**Changelog**](CHANGELOG.md)
* [**Getting Started & Installation**](docs/getting-started/installation.md)
* [**Quickstart Tutorial**](docs/getting-started/quickstart.md)
* [**Editor Setup (VS Code & Cursor)**](docs/getting-started/editor-setup.md)
* [**Language Reference Manual**](docs/language/index.md)
* [**Standard Library Reference**](docs/stdlib/index.md)
* [**CLI Reference**](docs/tools/cli-reference.md)
* [**Package Manifest Specification**](docs/tools/package-manifest.md)
* [**Self-Hosting Compiler Guide**](docs/advanced/self-hosting.md)

---

## 🧪 Testing & Verification

Run the full Rust workspace suite, C sanitizers/fuzzers, and VS Code extension tests:

```bash
# Full workspace test suite (all crates and integration targets)
cargo test --workspace --all-targets -- --test-threads=1

# 250,000+ ASan+UBSan mutated fuzz inputs, TSan STW GC stress, soak & C torture suite
python3 tests/run_soak_and_fuzz.py --fuzz-iters 50000

# VS Code extension unit + live LSP/DAP integration tests
cargo build -p syntra_cli --bin syn
(cd editors/vscode/syntra-lang && SYNTRA_REQUIRE_LIVE_BIN=1 npm test)
```

---

## 📄 License

Syntra is dual-licensed under the **MIT License** ([LICENSE-MIT](LICENSE-MIT)) or **Apache License, Version 2.0** ([LICENSE-APACHE](LICENSE-APACHE)), at your option.
