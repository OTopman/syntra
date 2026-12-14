# Syntra v1.0.0 Production Deployment Guide

See [SECURITY.md](../SECURITY.md) for Syntra's security model and [STABILITY.md](STABILITY.md) for SemVer guarantees.

## 1. Building Production Native Binaries

Syntra ships with two native compilation modes:

- **Fast dev builds (Cranelift):**
  ```bash
  syn build src/main.syn -o my_service
  ```
- **Maximum-speed portable release builds (UB-free LLVM `-O3` + cross-module ThinLTO):**
  ```bash
  syn build --release src/main.syn -o my_service
  ```
- **Host-tuned SIMD release builds (`--cpu=native`, AVX2/FMA/NEON — deploy on matching CPUs):**
  ```bash
  syn build --release --cpu=native src/main.syn -o my_service
  ```

All modes preserve **100% memory safety**: array bounds checks, null guards, wrapping integer semantics, and automatic STW garbage collection remain active.

## 2. Production HTTPS / HTTP/1.1 Web Services & Graceful Shutdown

Use `std/web.syn` with bounded HTTP/1.1 Keep-Alive, RFC 9112 chunked transfer decoding, native OpenSSL TLS 1.2/1.3 (Unix), and async-signal-safe shutdown hooks (`Signal.trapShutdown()` / `Signal.shouldShutdown()`):

```syntra
import "std/web.syn";

func main(): int {
    Signal.trapShutdown();
    App app = new App();
    app.get("/health", (Context ctx) => {
        ctx.json("{\"status\":\"ok\"}");
    });
    if (Signal.shouldShutdown()) {
        return 0;
    }
    // Concurrent TLS 1.2/1.3 server with 8 worker threads:
    app.listenTlsConcurrent(8443, "/etc/certs/fullchain.pem", "/etc/certs/privkey.pem", 8);
    return 0;
}
```

## 3. Constant-Time Authenticated Encryption & Ed25519 Signing (`std/crypto.syn`)

```syntra
import "std/crypto.syn";

func main(): int {
    int[] key = SecureRandom.bytes(32);
    int[] nonce = SecureRandom.bytes(12);
    int[] aad = Sha256.utf8Bytes("v1-header");
    int[] plain = Sha256.utf8Bytes("sensitive-payload");

    int[] sealed = ChaCha20Poly1305.seal(key, nonce, aad, plain);
    int[] opened = ChaCha20Poly1305.open(key, nonce, aad, sealed);
    if (!ConstantTime.equals(opened, plain)) {
        return 1;
    }

    int[] seed = Ed25519.generateSeed();
    int[] pubKey = Ed25519.publicKey(seed);
    int[] sig = Ed25519.sign(seed, plain);
    if (!Ed25519.verify(pubKey, plain, sig)) {
        return 2;
    }

    Zeroize.wipe(key);
    Zeroize.wipe(seed);
    return 0;
}
```

## 4. Production Databases (SQLite3 & PostgreSQL)

### SQLite3 (`std/sqlite.syn`)
```syntra
import "std/sqlite.syn";

func main(): int {
    SqliteDb db = SqliteDb.open("app.db");
    db.enableWal();
    db.exec("CREATE TABLE IF NOT EXISTS events (id INTEGER PRIMARY KEY, kind TEXT, payload TEXT);");
    db.begin();
    db.executeParams("INSERT INTO events (kind, payload) VALUES (?, ?)", ["signup", "alice@example.com"]);
    db.commit();
    Map<string, string>[] rows = db.query("SELECT id, payload FROM events WHERE kind = ?", ["signup"]);
    println("count=" + rows.length());
    db.close();
    return 0;
}
```

### PostgreSQL v3.0 (`std/postgres.syn`)
```syntra
import "std/postgres.syn";

func main(): int {
    PgPool pool = new PgPool("db.internal", 5432, "app_user", "secret", "prod_db", 8)
        .withTls("/etc/ssl/certs/ca-bundle.crt");
    PgClient client = pool.acquire();
    PgResult res = client.query("SELECT id, email FROM users WHERE active = $1", ["true"]);
    println("rows=" + res.rowCount);
    pool.release(client);
    pool.closeAll();
    return 0;
}
```

## 5. Safe Bounded C FFI (`extern "C"`)

`extern "C"` declarations are **disabled by default** (`[FFI-003]`) across every `syn` subcommand. Enable explicitly via CLI (`--allow-ffi`) or `syntra.toml`:

```toml
[package]
name = "my_service"
version = "1.0.0"

[build]
link_libs = ["m"]

[security]
allow_ffi = true
```

```syntra
extern "C" "libm" as "hypot" func c_hypot(float x, float y): float;

func main(): int {
    println(c_hypot(3.0, 4.0));
    return 0;
}
```

Only FFI-safe scalar/borrowed-string types (`int`, `float`, `bool`, `string`, `void`) are permitted across the C boundary (`[FFI-001]`), arity is capped at 8 (`[FFI-002]`), returned C strings are copied into GC-managed strings (`NULL -> ""`), and all FFI imports are hashed into the `BuildIdentity` manifest.

## 6. Continuous Security & Sanitizers

Before cutting a production release, run:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
python3 tests/run_soak_and_fuzz.py --fuzz-iters 50000
cargo test --workspace --all-targets -- --test-threads=1
```

This runs 250,000+ ASan + UBSan fuzz inputs across the JSON, string, HTTP/WS, GC/Map, and native cryptography engines, ThreadSanitizer multi-threaded STW GC stress, single/multi-threaded zero-leak soak verification, and all Rust/C/VS Code integration gates.
