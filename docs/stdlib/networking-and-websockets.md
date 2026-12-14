# Networking, TLS, Cryptography & WebSockets

Syntra `v1.0.0` exposes cross-platform TCP sockets (text and binary), verified TLS 1.2/1.3 streams on Unix OpenSSL, a bounded HTTP/1.1 framework with RFC 9112 chunked transfer decoding and Keep-Alive, text and binary WebSocket framing, and constant-time native cryptography.

## TCP, Verified TLS, and HTTP/1.1

* **TCP & Binary I/O:** `TcpListener.listen(port)` / `TcpListener.bind(host, port)` bind listeners and `accept()` returns a `TcpStream`. `TcpStream` supports both UTF-8 (`read`/`write`) and binary (`readBytes`/`writeBytes`) bounded socket I/O with configurable read/write timeouts.
* **Verified Outbound & Inbound TLS 1.2/1.3 (Unix OpenSSL):**
  * Outbound: `TcpStream.connectTls(host, port)`, `TcpStream.connectTlsWithCa(host, port, caPemPath)`, `startTls(host)`, and `startTlsWithCa(host, caPemPath)` enforce TLS 1.2+, X.509 certificate chain validation, SNI, and strict SAN/CN hostname matching (failing closed and invalidating the socket on handshake/upgrade failure).
  * Inbound: `TcpListener.listenTls(port, certPemPath, keyPemPath)` and `App.listenTlsConcurrent(port, certPemPath, keyPemPath, workers)` serve verified HTTPS traffic.
* **HTTP/1.1 Server (`std/web.syn`):**
  * Supports bounded HTTP/1.1 **Keep-Alive** persistent connections, **RFC 9112 chunked transfer decoding**, full UTF-8 and binary request/response bodies, and case-insensitive `HttpRequest.getHeader(name)`.
  * Enforces strict anti-smuggling validation: rejects duplicate `Content-Length`, conflicting `Transfer-Encoding` + `Content-Length`, malformed chunk headers, CRLF header injection, oversized headers (>64 KiB), and oversized bodies (>8 MiB).
* **HTTP Client & Email (`std/http.syn`, `std/email.syn`):**
  * `HttpClient` uses verified TLS automatically for port `443`, rejects CRLF header injection, and exposes `requestTls`, `requestTlsWithCa`, `getTls`, `postTls`, and `*WithHeaders` variants.
  * `SmtpTransport` supports implicit TLS (port `465`) and mandatory `STARTTLS` + `AUTH PLAIN` with pipelined-plaintext anti-stripping; cloud API transports (`ResendTransport`, `SendGridTransport`, `PostmarkTransport`, `MailgunTransport`) transmit credentials strictly over verified HTTPS.

## WebSockets

* Accepts RFC 6455 HTTP/1.1 upgrades (`GET`, `Connection: Upgrade`, `Upgrade: websocket`, version `13`, canonical 16-byte Base64 key).
* Supports both **UTF-8 text frames (`0x1`)** and **binary frames (`0x2`)**, continuation frames, ping/pong, and validated close status codes, capped at 16 MiB per message.
* Server reads require masked client frames; client frames use a fresh OS CSPRNG mask per frame (failing closed if CSPRNG is unavailable).

## Constant-Time Cryptography (`std/crypto.syn` / `syntra_crypto.c`)

* **AEAD Encryption:** `ChaCha20Poly1305.seal` / `.open` (RFC 8439) and `Aes256Gcm.seal` / `.open` (NIST SP 800-38D). Authentication failure fails closed and wipes output buffers.
* **Digital Signatures:** `Ed25519.generateSeed`, `.publicKey`, `.sign`, `.verify` (RFC 8032, constant-time scalar reduction).
* **Hashes & KDFs:** `Sha256`, `Sha512`, `HmacSha256`, `Pbkdf2` (PBKDF2-HMAC-SHA256), and `HkdfSha256` (RFC 5869).
* **Constant-Time & Entropy Primitives:** `SecureRandom.bytes` / `.hex` (OS CSPRNG, capped at 1 MiB), `ConstantTime.equals` / `.equalsHex` / `.select` (backed by native `syntra_crypto_ct_memeq` and `syntra_crypto_ct_select_i64`), and `Zeroize.wipe` (volatile zeroization).

## Platform Boundaries

* **Windows TLS:** Verified native TLS relies on OpenSSL/LibreSSL (`libssl`) on Unix; Windows verified TLS and non-Unix `syn mail` TLS are not yet implemented and fail closed.
* **Experimental HTTP Reactor:** `TcpListener.serveReactor` uses `kqueue` (macOS) / `epoll` (Linux) and is an opt-in experimental surface; use `App.listenConcurrent` / `App.listenTlsConcurrent` for production HTTP/HTTPS workloads.
