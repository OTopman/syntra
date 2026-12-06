# Syntra Documentation Book

Welcome to the official documentation for the **Syntra Programming Language** (Edition 2026).

Syntra is an experimental programming language with native compilation, structured concurrency, runtime and strict compile-time memory-domain checks (`build.memory_domains = "strict"`), and self-optimization prototypes.

---

## 🗺️ Documentation Map

### [1. Getting Started](getting-started/quickstart.md)
* [**Installation Guide**](getting-started/installation.md): Building the compiler from source, setting up the PATH, and platform support.
* [**Quickstart Tutorial**](getting-started/quickstart.md): Creating your first project, running programs, and compiling standalone native binaries.
* [**Editor Setup**](getting-started/editor-setup.md): Installing and configuring the VS Code & Cursor extension with TypeScript IntelliSense.

### [2. Language Reference Manual](language/index.md)
* [**Lexical Structure**](language/lexical-structure.md): Tokens, keywords, comments, string interpolation, and operators.
* [**Type System**](language/type-system.md): Primitives (`int`, `float`, `bool`, `string`, `void`), generics (`Array<T>`, `Map<K, V>`), explicit local types, and `const`.
* [**Control Flow**](language/control-flow.md): Conditionals, iteration loops (`while`, `for`, `for ... in`), and exception handling (`try`/`catch`/`finally`).
* [**Functions & Closures**](language/functions-and-closures.md): Named functions (`func`/`fn`), arrow lambdas (`=>`), closures, and parameter passing.
* [**Object-Oriented Programming**](language/object-oriented.md): Classes, constructors (`new`), visibility (`public`/`private`), interfaces, and polymorphism.
* [**Structured Concurrency**](language/async-and-concurrency.md): Asynchronous tasks (`Task.spawn`), bounded FIFO channels (`new Channel(...)`, `Channel.select`), and thread pools.
* [**Memory Domains & Safety**](language/memory-domains.md): Runtime `Arena` APIs and strict compile-time domain verification (`MEM-002`, `MEM-014`, `MEM-023`).

### [3. Standard Library Reference](stdlib/index.md)
* [**System & I/O**](stdlib/system-and-io.md): Standard output, process lifecycle, command-line arguments, environment variables.
* [**Math & File Operations**](stdlib/math-and-file.md): IEEE-754 arithmetic, trigonometry, file reading and writing.
* [**Collections & JSON**](stdlib/collections-and-json.md): Dynamic arrays, hash maps, high-speed JSON serialization and deserialization.
* [**Networking & WebSockets**](stdlib/networking-and-websockets.md): Synchronous HTTP/TCP APIs, WebSocket framing, Base64, and SHA-1, with current platform and TLS limits.
* [**Concurrency Primitives**](stdlib/concurrency-primitives.md): In-depth guide to `Task`, `Channel`, and `ThreadPool`.

### [4. Toolchain & Package Management](tools/cli-reference.md)
* [**CLI Reference**](tools/cli-reference.md): Reference for the `syn` commands and their supported options.
* [**Package Manifest Specification**](tools/package-manifest.md): Complete guide to `Package.syn`, `Package.lock`, dependency formats (version, path, Git), and build flags.

### [5. Advanced Subsystems & Architecture](advanced/sar-adaptive-runtime.md)
* [**Self-Adapting Runtime (SAR)**](advanced/sar-adaptive-runtime.md): Dynamic guard validation, deoptimization, frame reconstruction, code cache LRU, and worker scaling.
* [**Syntra Learning System (SLS)**](advanced/sls-learning-system.md): Supervised ensemble models, ECE calibration, dataset governance, model promotion gate, and rollback.
* [**Autonomous Experimentation (SECE)**](advanced/sece-autonomous-experimentation.md): Sandboxed candidate generation, isolated process benchmarks, and Pareto frontier tuning.
* [**Syntra Intermediate Representation (SIR)**](advanced/sir-intermediate-representation.md): AST lowering, SSA-like intermediate representation, and the current verifier coverage and gaps.
* [**Native Cranelift Backend**](advanced/cranelift-native-backend.md): Low-level machine code emission, Mach-O and ELF generation, ABI conventions.
* [**Whole-Program Analysis**](advanced/whole-program-analysis.md): Interprocedural call graphs, escape analysis, effect analysis, and incremental invalidation.
* [**Self-Hosting Compiler**](advanced/self-hosting.md): Status of the experimental compiler components and open bootstrap acceptance work.
