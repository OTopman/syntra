# Security Policy

## Supported Versions

| Version | Supported |
| :--- | :--- |
| `1.0.x` | Yes |
| `< 1.0.0` | No |

## Security Architecture & Fail-Closed Boundaries

Syntra `v1.0.0` enforces defense-in-depth across compilation, runtime execution, networking, cryptography, package management, and editor tooling:

1. **Memory Safety & Runtime Integrity**
   - Array indexing, string indexing, and UTF-8 slicing are bounds-checked across the interpreter, Cranelift backend, and LLVM `-O3` release backend.
   - 64-bit integer arithmetic uses well-defined wrapping semantics (`div`/`rem` reject division by zero and `INT64_MIN / -1` cleanly as catchable runtime errors rather than UB/SIGFPE).
   - Automatic Stop-The-World (STW) garbage collection tracks objects, arrays, strings, and maps with thread-safe root scanning, interior-pointer retention, and zero-leak soak verification.
   - Continuous verification includes 250,000+ ASan+UBSan mutated fuzz inputs (JSON, strings, HTTP/WebSocket, GC/Map, and native cryptography), ThreadSanitizer multithreaded STW GC tests, and C runtime torture suites.

2. **Capability-Gated C FFI (`[FFI-001]` – `[FFI-003]`)**
   - `extern "C"` declarations are **disabled by default** across every `syn` execution path (`run`, `build`, `test`, `profile`, `tune`, `experiment`, `debug`, and DAP).
   - Enabling FFI requires explicit opt-in via `--allow-ffi` or `[security] allow_ffi = true` in `syntra.toml`.
   - Only scalar and borrowed-string ABI types (`int`, `float`, `bool`, `string`, `void`) are permitted (`[FFI-001]`), arity is capped at 8 (`[FFI-002]`), calls run inside STW GC safe regions, returned C strings are copied into GC-managed memory (`NULL -> ""`), and all FFI imports are hashed into the `BuildIdentity` manifest.

3. **Verified TLS, HTTP/1.1 Anti-Smuggling & Database Safety**
   - Outbound and inbound TLS (`TcpStream.connectTls*`, `startTls*`, `TcpListener.listenTls`, `App.listenTlsConcurrent`) require TLS 1.2+ via OpenSSL/LibreSSL (`libssl`) on Unix, with strict X.509 certificate chain validation, SNI, hostname SAN/CN matching, and fail-closed socket teardown on upgrade failure. *(Note: native verified TLS is currently supported on Unix/OpenSSL hosts; Windows verified TLS is not yet implemented and fails closed.)*
   - HTTP/1.1 parsing enforces strict header/body size bounds, rejects duplicate `Content-Length` and conflicting `Transfer-Encoding` headers (anti-smuggling), rejects CRLF header injection, and validates RFC 9112 chunked transfer framing.
   - `std/sqlite.syn` and `std/postgres.syn` enforce parameterized query binding (`?` / `$1..$N`), reject multi-statement injection in prepared statements, and support SCRAM-SHA-256 + TLS for PostgreSQL.

4. **Constant-Time Native Cryptography (`syntra_crypto.c` / `std/crypto.syn`)**
   - Native implementations of SHA-256, SHA-512, HMAC-SHA256, PBKDF2-HMAC-SHA256, HKDF-SHA256, ChaCha20-Poly1305 (RFC 8439), AES-256-GCM (NIST SP 800-38D), and Ed25519 (RFC 8032) use constant-time comparisons (`syntra_crypto_ct_memeq`), branchless scalar reduction, volatile secret zeroization (`syntra_crypto_zeroize_buf`), and OS CSPRNG entropy.
   - AEAD decryption fails closed and wipes output buffers on authentication tag mismatch.

5. **Package Integrity, Pure-Rust Archive Extraction & Provenance**
   - Package installation verifies SHA-256 digests and Ed25519 release signatures **in memory before extraction** (zero TOCTOU).
   - `PackageReleaseManifest::verify` fails closed unless signed by an explicitly trusted key (self-signed untrusted manifests are rejected unless `--allow-untrusted-signer` is explicitly passed).
   - `.tar.gz` archives are extracted by a pure-Rust, zero-dependency extractor (`safe_archive.rs`) that unconditionally rejects symlinks, hardlinks, device nodes, FIFOs, GNU longlinks, PAX `linkpath`, path traversal (`..`, absolute paths, drive prefixes), and decompression/entry bombs, while stripping setuid/setgid/sticky/world-writable permission bits.
   - `syn run` native caches and runtime build caches use private `0o700` per-UID directories verified for ownership and non-symlink status.

6. **SECE Sandbox Platform Boundaries (Honest Scope)**
   - **Linux Strict Mode (`EnforcementMode::Strict`):** Requires delegated cgroup v2, unprivileged user namespaces, and `bin/syntra-sandbox-supervisor` (bundled in Linux release archives) for PID/mount/network namespace, seccomp, and cgroup enforcement.
   - **macOS & Windows (`EnforcementMode::Guarded`):** Provide best-effort process-group/Job-Object teardown, FD sanitization, protected environment isolation, and monotonic timeouts, and **do not provide kernel filesystem or network containment**. Do not run untrusted third-party binaries in Guarded mode; Strict mode fails closed on unsupported hosts.

7. **Editor Workspace Trust**
   - The VS Code extension (`editors/vscode/syntra-lang`) gates spawning local `syn lsp` / `syn debug --dap` executables behind `vscode.workspace.isTrusted`.

## Reporting a Vulnerability

Please **do not** open public GitHub issues for suspected security vulnerabilities.

Instead, report security issues privately using GitHub Security Advisories on [github.com/OTopman/syntra/security/advisories](https://github.com/OTopman/syntra/security/advisories) with:
- Affected Syntra version (`syn --version`) and platform/architecture
- Minimal reproduction case (`.syn` file, command flags, or packet/archive payload)
- Impact assessment and any suggested mitigation

We aim to acknowledge reports within 72 hours and ship fail-closed security fixes in patch releases (`1.0.x`).
