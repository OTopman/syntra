# Standard Library Reference

The Syntra `v1.0.0` Standard Library (`stdlib/`, importable via `import "std/<module>.syn";`) provides 3-way verified modules (Interpreter, Cranelift, and LLVM `--release` parity) for systems programming, web services, databases, cryptography, data processing, and concurrency.

---

## 📚 Standard Library Modules

| Module | Import / Namespace | Description |
| :--- | :--- | :--- |
| [**System & Signals**](system-and-io.md) | `std/system.syn` (`System`, `Signal`) | Standard I/O, process arguments/env, monotonic clocks, `execArgs`, OS CSPRNG, and async-signal-safe shutdown traps (`Signal.trapShutdown`, `Signal.shouldShutdown`). |
| [**Math, File & Dir**](math-and-file.md) | `Math`, `std/file.syn` (`File`, `Dir`) | IEEE-754 math, synchronous text & binary file I/O, canonical paths, atomic metadata, and directory traversal (`Dir`). |
| [**Collections & JSON**](collections-and-json.md) | `std/map.syn`, `std/json.syn`, `std/string_builder.syn` | Dynamic arrays, hash maps, $O(N)$ `StringBuilder`, and strict RFC 8259 JSON parsing/serialization. |
| [**Networking, TLS & WebSockets**](networking-and-websockets.md) | `std/net.syn`, `std/http.syn`, `std/web.syn`, `std/email.syn` | TCP sockets (text & binary), verified OpenSSL TLS 1.2/1.3 (Unix), HTTP/1.1 Keep-Alive & RFC 9112 chunked encoding, text & binary WebSockets, and SMTP/API email transports. |
| **Databases** | `std/sqlite.syn`, `std/postgres.syn` | Parameterized native SQLite3 driver (WAL, transactions, BLOBs) and pure-Syntra PostgreSQL v3.0 wire driver (`SSLRequest`, `SCRAM-SHA-256`, Extended Query, `PgPool`). |
| **Cryptography** | `std/crypto.syn` (`Crypto`, `ChaCha20Poly1305`, `Aes256Gcm`, `Ed25519`, `HkdfSha256`, `Pbkdf2`, `Sha256`, `Sha512`, `HmacSha256`, `SecureRandom`, `ConstantTime`) | Constant-time native hashes, KDFs, AEAD encryption, Ed25519 signatures, CSPRNG, constant-time compare/select, and volatile zeroization. |
| [**Concurrency**](concurrency-primitives.md) | `std/concurrency.syn` (`Task`, `Channel`, `ThreadPool`, `Mutex`, `AtomicInt`) | Structured concurrent tasks, bounded FIFO channels with `Channel.select`, worker thread pools, mutexes, and atomic integers. |
| **Utilities** | `std/cli.syn`, `std/datetime.syn`, `std/regex.syn`, `std/compress.syn` | Schema-aware `CliParser`, validated `DateTime`, ReDoS-safe regex engine, and deflate/zlib/gzip with strict RFC 3629 UTF-8 decoding. |
| [**Dependency**](../tools/package-manifest.md) | `Dependency` | Package manifest dependency declarations for `Package.syn` and `syntra.toml`. |
