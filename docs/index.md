# Syntra Documentation Book

Welcome to the official documentation for the **Syntra Programming Language (`v1.0.0`, Edition 2026)**.

Syntra is a memory-safe, natively compiled systems and web programming language with dual native backends (Cranelift dev + UB-free LLVM `-O3` ThinLTO release), automatic Stop-The-World (STW) garbage collection, optional strict compile-time memory-domain checks (`build.memory_domains = "strict"`), verified TLS 1.2/1.3 networking, native SQLite3 & PostgreSQL v3.0 drivers, constant-time cryptography, and capability-gated C FFI.

---

## 🗺️ Documentation Map

### [0. Production, Stability & Security](PRODUCTION_GUIDE.md)
* [**Production Deployment Guide**](PRODUCTION_GUIDE.md): Release builds (`--release`), HTTPS servers, graceful shutdown, SQLite3/PostgreSQL, AEAD/Ed25519 crypto, and safe C FFI.
* [**v1.0.0 Stability & SemVer Policy**](STABILITY.md): Guaranteed stable `1.x` language, stdlib, and CLI surfaces.
* [**Security Policy**](../SECURITY.md): Fail-closed security boundaries, sandbox modes, and vulnerability reporting.

### [1. Getting Started](getting-started/quickstart.md)
* [**Installation Guide**](getting-started/installation.md): SHA-256 verified installers for macOS, Linux (`x86_64` & `arm64`), and Windows (`x86_64`), plus building from source.
* [**Quickstart Tutorial**](getting-started/quickstart.md): Creating your first project, running programs, and compiling standalone native binaries.
* [**Editor Setup**](getting-started/editor-setup.md): Installing and configuring the VS Code & Cursor extension with workspace-trust-gated LSP and DAP debugging.

### [2. Language Reference Manual](language/index.md)
* [**Lexical Structure**](language/lexical-structure.md): Tokens, keywords, comments, string interpolation (`$"..."`), and operators.
* [**Type System**](language/type-system.md): Primitives (`int`, `float`, `bool`, `string`, `void`), generics (`Array<T>`, `Map<K, V>`), explicit local types, and `const`.
* [**Control Flow**](language/control-flow.md): Conditionals, iteration loops (`while`, `for`, `for ... in`), and exception handling (`try`/`catch`/`finally`).
* [**Functions & Closures**](language/functions-and-closures.md): Named functions (`func`/`fn`), arrow lambdas (`=>`), closures, and parameter passing.
* [**Object-Oriented Programming**](language/object-oriented.md): Classes, inheritance (`extends`), constructors (`new`), visibility (`public`/`private`), interfaces (`implements`), and polymorphism.
* [**Structured Concurrency**](language/async-and-concurrency.md): Asynchronous tasks (`Task.spawn`), bounded FIFO channels (`new Channel(...)`, `Channel.select`), `ThreadPool`, `Mutex`, and `AtomicInt`.
* [**Memory Domains & Safety**](language/memory-domains.md): Automatic STW GC, runtime `Arena` APIs, and strict compile-time domain verification (`MEM-002`, `MEM-014`, `MEM-023`).

### [3. Standard Library Reference](stdlib/index.md)
* [**System & I/O**](stdlib/system-and-io.md): Standard output, process lifecycle, command-line arguments, environment variables, CSPRNG, and shutdown signals.
* [**Math & File Operations**](stdlib/math-and-file.md): IEEE-754 arithmetic, trigonometry, file & directory (`Dir`) operations.
* [**Collections & JSON**](stdlib/collections-and-json.md): Dynamic arrays, hash maps, and strict RFC 8259 JSON serialization/deserialization.
* [**Networking, TLS, Crypto & WebSockets**](stdlib/networking-and-websockets.md): HTTP/1.1 Keep-Alive, RFC 9112 chunked transfer encoding, verified TLS 1.2/1.3, text & binary WebSockets, and constant-time cryptography.
* [**Concurrency Primitives**](stdlib/concurrency-primitives.md): In-depth guide to `Task`, `Channel`, `ThreadPool`, `Mutex`, and `AtomicInt`.

### [4. Toolchain & Package Management](tools/cli-reference.md)
* [**CLI Reference**](tools/cli-reference.md): Reference for `syn` commands, build flags (`--release`, `--cpu`, `--allow-ffi`), testing (`syn test --filter`), debugging (`syn debug --dap`), and provenance (`syn manifest`).
* [**Package Manifest Specification**](tools/package-manifest.md): Complete guide to `syntra.toml` / `Package.syn`, lockfiles, Ed25519 signing, and safe pure-Rust `.tar.gz` extraction.

### [5. Advanced Subsystems & Architecture](advanced/sar-adaptive-runtime.md)
* [**Self-Adapting Runtime (SAR)**](advanced/sar-adaptive-runtime.md): Dynamic guard validation, deoptimization, frame reconstruction, code cache LRU, and worker scaling.
* [**Syntra Learning System (SLS)**](advanced/sls-learning-system.md): Supervised ensemble models, ECE calibration, dataset governance, model promotion gate, and rollback.
* [**Autonomous Experimentation (SECE)**](advanced/sece-autonomous-experimentation.md): Sandboxed candidate generation, isolated process benchmarks, and Pareto frontier tuning.
* [**Syntra Intermediate Representation (SIR)**](advanced/sir-intermediate-representation.md): AST lowering, SSA intermediate representation, and dominance/type SIR verification.
* [**Native Backends (Cranelift & LLVM)**](advanced/cranelift-native-backend.md): Cranelift dev codegen, LLVM `-O3` + ThinLTO release codegen, DWARF debug sections, and ABI conventions.
* [**Whole-Program Analysis**](advanced/whole-program-analysis.md): Interprocedural call graphs, escape analysis, effect analysis, and incremental invalidation.
* [**Self-Hosting Compiler**](advanced/self-hosting.md): Architecture and verified Stage-1/2/3 bootstrap convergence of `src/syn_self.syn`.
