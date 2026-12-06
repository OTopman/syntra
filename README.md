# The Syntra Programming Language

[![Language Edition](https://img.shields.io/badge/edition-2026-blue.svg)](specifications/01-master-language-specification.md)
[![License](https://img.shields.io/badge/license-MIT-purple.svg)](Cargo.toml)
[![VS Code Extension](https://img.shields.io/badge/vscode-TypeScript%20IntelliSense-blueviolet.svg)](editors/vscode/syntra-lang/)

**Syntra** is an experimental systems and general-purpose programming language with **native compilation, structured concurrency, runtime arena APIs, and self-optimization prototypes**.

Syntra combines object-oriented and functional language features with systems APIs. Its compiler intelligence and adaptive runtime features are experimental and remain under correctness and security review.

---

## 🌟 Key Highlights

* **🧠 Optimization prototypes (SLS & SAR):** The repository includes learning and runtime adaptation commands. Their outputs and activation paths are still being validated.
* **🔬 Experiment runner (SECE):** `syn experiment` provides candidate evaluation workflows. `Guarded` sandbox mode is verified across Linux, macOS, and Windows CI; Linux `Strict` mode requires a bare-metal or delegated cgroup v2 + unprivileged user-namespace host.
* **🛡️ Memory domains & ownership:** Setting `build.memory_domains = "strict"` in `Package.syn` or `syntra.toml` enables compile-time verification across `syn check`, `syn run`, `syn build`, `syn sir`, and `syn opt` (`MEM-014` use-after-reset/destroy/close and double-release, `MEM-023` arena/scoped-arena escape, and `MEM-002` cross-thread arena capture in `Task.spawn` / `ThreadPool.submit`). Unknown modes fail closed (`"strict"` or `"off"`).
* **⚡ Live SAR JIT & Native compilation:** `syn build` uses Cranelift to produce native executables with `syn manifest` SHA-256 / Ed25519 signing, while `syn run --sar` activates guard-checked W^X Cranelift native JIT compilation for hot pure/scalar functions with automatic interpreter deopt fallback (scalar types & local control flow; non-scalar or guarded ops fall back cleanly).
* **🧠 Intelligence verifier (`syn plan`):** `TrustedPreconditionVerifier` validates compiler/optimization strategy preconditions directly against AST/SIR facts (`Plan-Verified`), while unverified prose/SLS suggestions remain non-authoritative and fail closed.
* **🧵 Concurrency & closures:** Typed `async func` and `Task.spawn` support `int`, `float`, `bool`, `string`, `Class` references, `void`, >6 parameters, capturing closures, and worker exception propagation across both interpreter and native compilation. Bounded channels and `ThreadPool` are also available and exercised across the 3-OS test matrix (Linux, macOS, Windows).
* **🌐 Networking, TLS & Email:** Synchronous TCP, verified TLS >=1.2 (`TcpStream.connectTls`/`connectTlsWithCa`/`startTls`/`startTlsWithCa` via `libssl`), `HttpClient` custom headers with CRLF rejection and automatic TLS on `443`, `SmtpTransport` (implicit TLS port `465` and mandatory `STARTTLS` + `AUTH PLAIN`), cloud email transports (`ResendTransport`, `SendGridTransport`, `PostmarkTransport`, `MailgunTransport`), and WebSocket framing are verified on Linux and macOS (native HTTP reactor uses `kqueue` on macOS and `epoll` on Linux; Windows HTTP/TLS reactor backends remain unsupported).
* **🧰 Developer tooling:** The repository includes a TypeScript VS Code/Cursor extension, formatter (`syn fmt`), language server (`syn lsp`), documentation generator (`syn doc`), and package tools (`syn lock`, `Package.syn`). Feature coverage is still being reconciled with the implementation.

---

## 🚀 Quick Start

### 1. Build & Install the `syn` Toolchain

Syntra requires Rust 1.75+ (Cargo).

```bash
# Clone the repository
git clone https://github.com/syntra-lang/syntra.git
cd syntra

# Build the toolchain binary
cargo build --release --bin syn

# (Optional) Link to your PATH
cp target/release/syn ~/.cargo/bin/syn
```

### 2. Verify Installation

```bash
syn --version
# Output: syntra 0.1.0 (syntra-lang 2026 edition)
```

### 3. Create and Run Your First Project

```bash
# Initialize a new package
syn init my_project
cd my_project

# Run the program
syn run src/main.syn

# Compile to a native standalone binary
syn build src/main.syn --output my_app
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
                          [syntra_sir]        (Syntra Intermediate Representation & Invariants)
                                │
                         [syntra_opt]         (Optimization Pipeline, DCE, Inlining)
                                │
                   ┌────────────┴────────────┐
                   ▼                         ▼
         [syntra_runtime]          [syntra_backend_cranelift]
      (Interpreter, Domains,           (Native Machine Code,
      SAR Governor, WebSockets)        Mach-O / ELF Binaries)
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
                        [syntra_sandbox]      (SECE Autonomous Experimentation)
                                │
                      [syntra_provenance]     (Reproducible Build Manifests)
                                │
                          [syntra_cli]        (Unified CLI: syn)
```

### Workspace Crates Directory

| Crate | Path | Description |
| :--- | :--- | :--- |
| `syntra_syntax` | [`crates/syntax/`](crates/syntax/) | Lexer, AST nodes, tokens, and recursive-descent parser. |
| `syntra_diagnostics` | [`crates/diagnostics/`](crates/diagnostics/) | Source code spans, formatted terminal errors, and diagnostic reporting. |
| `syntra_frontend` | [`crates/frontend/`](crates/frontend/) | Type checker, symbol tables, module resolver, and manifest loader. |
| `syntra_sir` | [`crates/sir/`](crates/sir/) | Syntra Intermediate Representation, SSA lowering, and SIR verifier. |
| `syntra_opt` | [`crates/opt/`](crates/opt/) | Optimization pipeline, constant folding, dead-code elimination, and inlining. |
| `syntra_runtime` | [`crates/runtime/`](crates/runtime/) | Interpreter, runtime APIs, arena allocation, and WebSockets. |
| `syntra_backend_cranelift`| [`crates/backend_cranelift/`](crates/backend_cranelift/) | Native machine code compilation for supported targets. |
| `syntra_analysis` | [`crates/analysis/`](crates/analysis/) | Whole-program call graph, escape analysis, and incremental invalidation. |
| `syntra_intelligence` | [`crates/intelligence/`](crates/intelligence/) | Learning, governance, planning, and evaluation components under review. |
| `syntra_sandbox` | [`crates/sandbox/`](crates/sandbox/) | Candidate evaluation and scoring workflows; sandbox enforcement has not passed acceptance. |
| `syntra_provenance` | [`crates/provenance/`](crates/provenance/) | Build fingerprints and provenance manifests; reproducibility claims remain under review. |
| `syntra_cli` | [`crates/cli/`](crates/cli/) | Main CLI driver binary (`syn`) integrating subcommands. |

---

## 🛠️ Unified CLI Reference (`syn`)

```bash
syn [FILE] [ARGS]... [COMMAND]
```

* `syn run <file>`: Execute a source file with the interpreter; `--sar` enables the SAR path.
* `syn build <file>`: Compile a source file to a native executable; supports `--target` and PGO options.
* `syn check <file>`: Check syntax and types; `--dump-sir` prints lowered SIR.
* `syn sir <file>` / `syn opt <file>`: Lower and verify SIR, or run the optimizer and print SIR.
* `syn fmt [file]`: Format files, check formatting, or format stdin with `--stdin`.
* `syn lsp`: Start the language server.
* `syn doc <file>`: Generate Markdown or HTML API documentation.
* `syn plan <file>` / `syn experiment <file>`: Request strategy recommendations or run candidate experiments.
* `syn learn <command>`: Manage SLS model training, evaluation, registry, and governance.
* `syn init`, `new`, `add`, `remove`, `install`, `lock`, and `pack`: Package and dependency workflows.
* `syn analyze`, `approve`, `profile`, `tune`, `debug`, `manifest`, and `mail`: Additional analysis and development tools.

---

## 🧩 VS Code & Cursor Extension (`editors/vscode/syntra-lang/`)

Syntra includes a TypeScript editor extension with language and package-manifest features:

* **Syntax Highlighting & Grammar:** Comprehensive TextMate grammar covering keywords, types, lambdas, strings, and interpolation.
* **Context-Aware Autocomplete:** Automatic completions for standard libraries (`System`, `Math`, `File`, `Json`, `Task`, `Channel`, `ThreadPool`), member access methods, types, and keywords.
* **Package Manifest IntelliSense:** Dedicated auto-completion, parameter hints, and hover docs inside `Package.syn`.
* **Hover Documentation:** Instant Markdown API docs and code examples on hover.
* **Signature Help:** Real-time parameter hints when calling functions and methods.
* **Document Outline & Breadcrumbs:** Structured navigation for classes, interfaces, methods, and manifest blocks.
* **Integrated Commands Palette:** Quick commands for checking, running, building, and formatting.

To install the extension locally:
```bash
./install_extension.sh
```

---

## 📚 Comprehensive Documentation

Full documentation is available in the [`docs/`](docs/) directory:

* [**Getting Started Guide**](docs/getting-started/quickstart.md)
* [**Installation & Toolchain Setup**](docs/getting-started/installation.md)
* [**Language Reference Manual**](docs/language/index.md)
* [**Standard Library API Documentation**](docs/stdlib/index.md)
* [**Package Manager & Package.syn Specification**](docs/tools/package-manifest.md)
* [**Self-Adapting Runtime (SAR) Internals**](docs/advanced/sar-adaptive-runtime.md)
* [**Syntra Learning System (SLS) Architecture**](docs/advanced/sls-learning-system.md)
* [**Autonomous Experimentation (SECE) Guide**](docs/advanced/sece-autonomous-experimentation.md)
* [**Self-Hosting Compiler Guide**](docs/advanced/self-hosting.md)

---

## 🧪 Testing the Workspace

To run the complete test suite across all workspace crates:

```bash
cargo test --workspace
```

---

## 📄 License

Syntra is open-source software licensed under the MIT License.
