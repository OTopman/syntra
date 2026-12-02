# Standard Library Reference

The Syntra Standard Library provides modules for systems programming, data processing, networking, and concurrency. Security and performance guarantees are documented per subsystem and remain subject to acceptance review.

---

## 📚 Standard Library Modules

| Module | Namespace | Description |
| :--- | :--- | :--- |
| [**System**](system-and-io.md) | `System` | Standard output, process lifecycle, command-line arguments, environment variables. |
| [**Math**](math-and-file.md) | `Math` | Mathematical functions, IEEE-754 arithmetic, trigonometry, and mathematical constants. |
| [**File**](math-and-file.md) | `File` | Fast synchronous file reading, writing, path existence checks, and deletion. |
| [**Collections & Strings**](collections-and-json.md) | Built-in | Dynamic arrays (`push`, `pop`, `get`, `set`), hash maps, string manipulation. |
| [**Json**](collections-and-json.md) | `Json` | High-speed JSON serialization (`stringify`) and deserialization (`parse`). |
| [**Networking & WebSockets**](networking-and-websockets.md) | `Net` / `Web` | Synchronous TCP/verified TLS (>=1.2), HTTP/1 APIs, WebSocket framing, Base64 encoding, and SHA-1 (`kqueue` on macOS, `epoll` source backend for Linux). |
| [**Concurrency**](concurrency-primitives.md) | `Task` / `Channel` / `ThreadPool` | Structured concurrent tasks, FIFO channels, and worker thread pools. |
| [**Dependency**](../tools/package-manifest.md) | `Dependency` | Package manifest dependency resolution constructors for `Package.syn`. |
