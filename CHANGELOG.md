# Changelog

All notable changes to the Syntra Programming Language are documented in this file.
Syntra follows [Semantic Versioning 2.0.0](https://semver.org/) starting with `v1.0.0` (see [docs/STABILITY.md](docs/STABILITY.md)).

## [1.1.0] - 2027-01-01

### Language & Compiler
- **Module Visibility & Imports:** Strict visibility modifiers (`public`, `private`, package-private default), universal `src/main.syn` entry point, `--bin` selection, and aliased/selective imports across parser, type checker, SIR, interpreter, Cranelift, LLVM, self-hosting compiler, and LSP.
- **Structured Exceptions, Null Safety, Enums & Pattern Matching:** Typed exception hierarchies (`extends Error`, `try`/`catch`/`finally`/`throw`), nullable types (`T?`, null-safe access/coalescing, non-null assertion `!`), algebraic `enum` declarations, and exhaustive `match` expressions with full 3-way execution parity.
- **Async I/O Reactor & Native Runtime Fixes:** Native epoll/kqueue async I/O event loop integration along with GC and native backend stability fixes.

### Package Manager, Trust & Registry
- **Scoped Packages & Lockfile v2:** `@org/pkg` support, deterministic backtracking SemVer solver, `Package.lock` v2, global verified cache, `syn install --locked`/`--offline`, `syn update`, `syn tree`, `syn audit`, and `syn init --lib` / `syn new --lib`.
- **Multi-Author Layered Trust & Hardened S3 Registry:** `trust.toml`, TUF-lite root-signed `index.json.sig`, key rotation/revocation, `syn trust`, `--strict-trust`, multi-tenant RBAC, pure-Rust AWS SigV4 S3 storage, mirror failover, and turnkey `deploy/registry` deployment configs.

### Tooling, IDE & Ecosystem Examples
- **Tier-1 VS Code & Cursor Extension (`v1.1.0`):** Full-workspace indexing, semantic tokens, inlay hints, CodeLens, call/type hierarchy, auto-imports, code actions, and Kestrel `.kestrel` schema language support.
- **Production Deployment Templates & Examples:** Linux Docker/Caddy production deployment template, soak test harness, modular SyntraRide app, and modular Weelbaro v2 mobility API built on the official Syntra packages (`kestrel`, `redis`, `jwt`, `storage`, `telemetry`).

## [1.0.0] - 2026-12-14

### Compiler, Backends & Performance
- **Dual Native Backends:** Fast Cranelift native compilation (`syn build`) and UB-free LLVM `-O3` + cross-module ThinLTO release compilation (`syn build --release`, with opt-in `--cpu=native`).
- **3-Way Semantic Parity:** Full verified parity across the tree-walk interpreter (`syn run`), Cranelift backend (`syn build`), and LLVM release backend (`syn build --release`), including wrapping 64-bit integers, IEEE-754 floats, UTF-8 strings, closures, classes/inheritance/interfaces/generics/namespaces, `async`/`await`, and `try`/`catch`/`finally`.
- **Whole-Program Analysis & Optimizations:** Sound escape-analysis stack promotion, constructor stack-inlining, constant folding, dead-code elimination, and profile-guided optimization (`--pgo`) verified by the SIR dominance/type verifier.
- **Self-Hosting Compiler (`src/syn_self.syn`):** Verified Stage-1 → Stage-2 → Stage-3 deterministic bootstrap convergence across lexer, parser, type checker, SIR lowering, native assembly, and LLVM IR codegen (with the Rust toolchain remaining the primary supported driver).

### Runtime & Memory Safety
- **Automatic Stop-The-World (STW) GC:** Unified thread-safe garbage collector covering objects, arrays, strings, and maps with zero-lock single-threaded fast paths, interior-pointer retention, thread-local small-object pooling, and optional strict `Arena` memory domains (`MEM-001..023`).
- **Concurrency Primitives:** Typed `async func`, `Task.spawn`, capturing closures, bounded `Channel` with `Channel.select`, `ThreadPool`, `Mutex`, `AtomicInt`, and async-signal-safe `Signal.trapShutdown()` / `Signal.shouldShutdown()`.
- **Safe Capability-Gated C FFI:** Statically checked `extern "C"` boundary (`[FFI-001]`/`[FFI-002]`) with default-deny capability enforcement (`[FFI-003]`) across all CLI subcommands and cryptographic `BuildIdentity` hashing.

### Standard Library, Networking, Databases & Cryptography
- **Production Web & TLS (`std/http.syn`, `std/web.syn`, `std/net.syn`):** Inbound & outbound OpenSSL TLS 1.2/1.3 (`TcpListener.listenTls`, `App.listenTlsConcurrent`, `TcpStream.connectTls*`, `startTls*`), RFC 9112 chunked transfer encoding with anti-smuggling validation, bounded HTTP/1.1 Keep-Alive, text & binary WebSocket framing, and binary socket I/O.
- **Production Databases (`std/sqlite.syn`, `std/postgres.syn`):** Parameterized native SQLite3 driver (WAL mode, ACID transactions, prepared statements, BLOB support) and pure-Syntra PostgreSQL Wire Protocol v3.0 driver (`SSLRequest` + TLS, RFC 5802 `SCRAM-SHA-256`, Extended Query `$1..$N`, and `PgPool`).
- **Constant-Time Native Cryptography (`std/crypto.syn`):** SHA-256, SHA-512, HMAC-SHA256, PBKDF2-HMAC-SHA256, HKDF-SHA256, ChaCha20-Poly1305 AEAD, AES-256-GCM AEAD, Ed25519 signatures, OS CSPRNG, constant-time equality/selection, and secure memory zeroization.
- **Hardened Utilities:** Strict RFC 8259 JSON, ReDoS-safe regex (`std/regex.syn`), strict RFC 3629 UTF-8 & deflate/zlib/gzip (`std/compress.syn`), schema-aware `CliParser` (`std/cli.syn`), validated `DateTime` (`std/datetime.syn`), filesystem & `Dir` APIs (`std/file.syn`), and SMTP/API email transports (`std/email.syn`).

### Developer Tooling, Packaging & CI/CD
- **Pure-Rust Safe Package Manager:** Fail-closed Ed25519 signer trust, SHA-256 lockfiles, zero-TOCTOU in-memory verification, and pure-Rust safe `.tar.gz` extraction rejecting symlinks, hardlinks, traversal, and bombs.
- **CLI & IDE Tooling:** Non-deadlocking CLI & DAP debugger (`syn debug --dap`), lexer-aware idempotent formatter (`syn fmt`), standalone HTML & Markdown doc generator (`syn doc`), per-function `syn test --filter`, scope-aware LSP (`syn lsp`), and workspace-trust-gated VS Code/Cursor extension (`v1.0.0`).
- **Cross-Platform CI, Releases & Sanitizers:** GitHub Actions CI across Linux/macOS/Windows, 250,000+ ASan+UBSan mutated fuzz inputs + libFuzzer + TSan + zero-leak soak campaigns, SHA-256 verified POSIX/PowerShell installers, and build provenance attestations.
