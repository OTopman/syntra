# Networking and WebSockets

Syntra's standard library exposes TCP sockets, verified TLS (>=1.2) streams, a bounded HTTP/1 request parser, a small web framework, and text WebSocket framing. The APIs are synchronous.

## TCP, Verified TLS, and HTTP

`TcpListener.listen(port)` binds a listener and `accept()` returns a `TcpStream`. `TcpStream.connectTls(host, port)` and `TcpStream.connectTlsWithCa(host, port, caPemPath)` establish verified TLS >=1.2 connections using dynamically loaded OpenSSL/LibreSSL (`libssl`) with X.509 certificate chain validation, SNI, and strict SAN/CN hostname matching (failing closed on untrusted certificates or hostname mismatches). Connected plaintext streams can upgrade in-place via `startTls(host)` or `startTlsWithCa(host, caPemPath)` (invalidating/closing the underlying socket fail-closed on upgrade failure). `TcpStream.read(maxBytes)` performs one bounded socket read; it does not promise to fill the buffer. The `App.listen()` HTTP server accumulates reads until the request headers and declared `Content-Length` body are complete, with an 8 MiB request limit, a 64 KiB header limit, and a 10-second request assembly deadline. It rejects duplicate headers, malformed lengths, transfer encoding, incomplete requests, and non-ASCII request bodies. Chunked requests and persistent connections are not supported by this API.

`HttpRequest.getHeader(name)` compares header names without regard to ASCII case. `HttpClient` uses verified TLS automatically for port `443`, enforces CRLF header-injection rejection, and exposes `requestTls`, `requestTlsWithCa`, `getTls`, `postTls`, `requestWithHeaders`, `requestTlsWithHeaders`, `requestTlsWithCaHeaders`, and `postTlsWithHeaders`. Plain HTTP remains explicit via non-443 `request`/`get`/`post`. In `stdlib/email.syn`, `SmtpTransport` supports implicit TLS on port `465` and mandatory `STARTTLS` + `AUTH PLAIN` on submission ports, while `ResendTransport`, `SendGridTransport`, `PostmarkTransport`, and `MailgunTransport` transmit `Authorization` / API-key headers over verified HTTPS with JSON/form escaping (non-Unix verified TLS remains unsupported).

The native `serveHttpReactor` entry point implements a multi-worker HTTP reactor using `kqueue` on macOS and `epoll` on Linux (the Linux path is implemented in source and remains untested on a Linux host; other targets return an unsupported-platform error). It is not the `App` framework's general-purpose server.

## WebSockets

The web framework accepts only GET HTTP/1.1 upgrades with `Connection: Upgrade`, `Upgrade: websocket`, version 13, and a canonical Base64 key encoding 16 bytes. Text frame reads are synchronous, require masked client frames, validate UTF-8 and close status/reason, and cap individual and assembled messages at 16 MiB. Binary messages are rejected. `WebSocket.receive()` reads directly from the socket; no background reader populates the optional caller-managed channel.

Client frames use a fresh operating-system random mask for each frame. If secure randomness is unavailable, the frame is not sent.

## Cryptographic boundaries

`SecureRandom.bytes()` and `.hex()` use the operating-system CSPRNG and reject requests over 1 MiB. The legacy `ConstantTime` helpers do not guarantee constant-time execution. Use a reviewed cryptographic provider where that property is required.

## Current limitations

- Verified TLS requires OpenSSL/LibreSSL shared libraries (`libssl`) on Unix; Windows verified TLS and `syn mail` non-Unix transport support remain unimplemented.
- HTTP chunked framing and binary request bodies are rejected.
- WebSocket message delivery is synchronous and text-only.
- Linux `epoll` HTTP reactor and Linux `libssl` paths are implemented in source but remain untested on a Linux host; Windows native HTTP reactor backends are unavailable.
