# Syntra v1.0.0 Stability & Compatibility Policy

Syntra follows **Semantic Versioning 2.0.0 (`MAJOR.MINOR.PATCH`)** starting with `v1.0.0`.

## 1. Guaranteed Stable in `1.x`

The following surfaces will not receive breaking changes within the `1.x` series:

- **Core Language Syntax & Semantics:** Functions (`func`/`fn`), classes, inheritance (`extends`), interfaces (`implements`), generics, namespaces, `import` (including `std/` shorthand), lambdas/closures, `async`/`await`, `try`/`catch`/`finally`/`throw`, control flow, interpolated strings (`$"..."`), wrapping 64-bit integer arithmetic, IEEE-754 `float`, and UTF-8 `string` semantics.
- **Memory Safety & Automatic GC:** Automatic Stop-The-World (STW) garbage collection across objects, arrays, strings, and maps; bounds-checked arrays and strings; optional `Arena` / `strict` memory domains (`MEM-001..023`).
- **Standard Library (`std/`):**
  - `std/http.syn`, `std/web.syn`, `std/net.syn` (HTTP/1.1 Keep-Alive, RFC 9112 chunked transfer encoding, text & binary WebSockets, binary socket I/O, inbound/outbound TLS 1.2/1.3 on Unix OpenSSL)
  - `std/sqlite.syn` (native parameterized SQLite3 driver with WAL & ACID transactions)
  - `std/postgres.syn` (pure-Syntra PostgreSQL v3.0 wire driver with TLS, SCRAM-SHA-256, Extended Query `$1..$N`, and `PgPool`)
  - `std/crypto.syn` (SHA-256, SHA-512, HMAC-SHA256, PBKDF2-HMAC-SHA256, HKDF-SHA256, ChaCha20-Poly1305 AEAD, AES-256-GCM AEAD, Ed25519 signatures, Hex, Base64, CSPRNG, constant-time compare/select, secure wipe)
  - `std/concurrency.syn` (`Task`, `Channel` + `Channel.select`, `ThreadPool`, `Mutex`, `AtomicInt`)
  - `std/system.syn` (`System`, `Signal.trapShutdown`, `Signal.shouldShutdown`, `System.secureRandomBytes`)
  - `std/file.syn` (`File`, `Dir`), `std/json.syn` (strict RFC 8259), `std/io.syn`, `std/map.syn`, `std/string_builder.syn`, `std/datetime.syn`, `std/regex.syn`, `std/compress.syn`, `std/cli.syn` (`CliArgs` & `CliParser`), `std/email.syn`
- **CLI Commands & Core Flags:**
  - `syn run [--fast] [--allow-ffi]`
  - `syn build [--release] [--cpu=portable|native] [--allow-ffi] [--link-lib <name>] [--target <triple>] [-g] [--debug-map] [--pgo]`
  - `syn test [--native] [--filter <name>] [--allow-ffi]`
  - `syn debug [--dap] [--allow-ffi]`
  - `syn check`, `syn fmt [--check] [--stdin]`, `syn doc [--format markdown|html]`, `syn lsp`
  - `syn init`, `syn new`, `syn add`, `syn remove`, `syn lock`, `syn install [--allow-untrusted-signer]`, `syn pack`, `syn publish`, `syn manifest`
- **Safe C FFI (`extern "C"`):** ABI type boundary (`[FFI-001]`/`[FFI-002]`) and fail-closed capability gate (`[FFI-003]`).
- **Build Provenance:** Cryptographic `BuildIdentity` SHA-256 digest and constant-time Ed25519 manifest signing (`syn manifest`).

## 2. Experimental / Opt-In Surfaces

The following features are explicitly opt-in and may evolve across minor `1.x` releases:

- `syn run --sar` (Self-Adapting Runtime W^X JIT governor)
- `syn experiment` / `syn plan` / `syn learn` (SECE sandboxed optimization & SLS telemetry)
- Self-hosting compiler source modules (`src/syn_self.syn`, `stdlib/{syntax,checker,sir,codegen,llvm_codegen}.syn`)
- `TcpListener.serveReactor` experimental HTTP reactor (use `App.listenConcurrent` / `App.listenTlsConcurrent` for production HTTP/HTTPS servers)

## 3. Deprecation & Security Fixes

- Deprecated `1.x` APIs emit warnings for at least one minor release before removal in `2.0.0`.
- Security vulnerabilities (e.g., TLS validation bypasses, HTTP smuggling, memory safety bugs, FFI gate escapes, archive traversal) may receive immediate fail-closed fixes in patch releases. See [SECURITY.md](../SECURITY.md).
