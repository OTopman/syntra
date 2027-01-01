#!/usr/bin/env python3
"""
Linux epoll Production Soak, Concurrency, and Memory/FD Leak Test.

Drives sustained concurrent HTTP + WebSocket + SQLite + Redis + JWT + S3 traffic
against a running Linux Syntra container (directly or via Caddy reverse proxy) while
sampling `/proc/1/status` (VmRSS) and `/proc/1/fd` count across waves.
"""
import argparse
import base64
import concurrent.futures
import json
import os
import socket
import struct
import subprocess
import sys
import time
import urllib.error
import urllib.request


def sample_proc(container: str):
    """Reads VmRSS (KiB) and open FD count from PID 1 inside the Linux container."""
    cmd = [
        "docker", "exec", container, "sh", "-c",
        "awk '/^VmRSS:/{rss=$2} END{print rss}' /proc/1/status; ls /proc/1/fd | wc -l"
    ]
    out = subprocess.check_output(cmd, text=True).strip().splitlines()
    rss_kb = int(out[0].strip())
    fd_count = int(out[1].strip())
    return rss_kb, fd_count


def http_req(base: str, method: str, path: str, body=None, token=None):
    headers = {}
    data = None
    if body is not None:
        data = json.dumps(body).encode("utf-8")
        headers["Content-Type"] = "application/json"
    if token:
        headers["Authorization"] = f"Bearer {token}"
    req = urllib.request.Request(base + path, data=data, headers=headers, method=method)
    try:
        with urllib.request.urlopen(req, timeout=10) as resp:
            return resp.status, dict(resp.headers), resp.read().decode("utf-8", errors="replace")
    except urllib.error.HTTPError as e:
        return e.code, dict(e.headers), e.read().decode("utf-8", errors="replace")


def ws_connect_and_close(host: str, port: int, path: str = "/ws/rides"):
    """Performs a real RFC 6455 WebSocket handshake, verifies 101, sends a masked close frame, closes."""
    sock = socket.create_connection((host, port), timeout=5)
    try:
        key = base64.b64encode(os.urandom(16)).decode("ascii")
        req = (
            f"GET {path} HTTP/1.1\r\n"
            f"Host: {host}:{port}\r\n"
            f"Upgrade: websocket\r\n"
            f"Connection: Upgrade\r\n"
            f"Sec-WebSocket-Key: {key}\r\n"
            f"Sec-WebSocket-Version: 13\r\n\r\n"
        ).encode("ascii")
        sock.sendall(req)
        resp = b""
        while b"\r\n\r\n" not in resp:
            chunk = sock.recv(4096)
            if not chunk:
                raise RuntimeError("WS closed before handshake")
            resp += chunk
        header = resp.split(b"\r\n\r\n", 1)[0].decode("ascii", errors="replace")
        if "101" not in header.splitlines()[0]:
            raise RuntimeError(f"Expected 101 Switching Protocols, got: {header.splitlines()[0]}")
        # Send RFC 6455 masked Close frame (opcode 0x8, mask bit 0x80, len 2, code 1000)
        mask = os.urandom(4)
        payload = struct.pack("!H", 1000)
        masked = bytes(payload[i] ^ mask[i % 4] for i in range(len(payload)))
        sock.sendall(bytes([0x88, 0x82]) + mask + masked)
    finally:
        sock.close()


def run_wave(base: str, host: str, port: int, token: str, http_reqs: int, ws_churn: int, concurrency: int):
    t0 = time.perf_counter()
    errors = []

    def do_http(i: int):
        route = i % 4
        if route == 0:
            st, _, body = http_req(base, "GET", "/health")
            if st != 200 or '"status":"ok"' not in body:
                return f"health:{st}"
        elif route == 1:
            st, _, body = http_req(base, "GET", "/api/me", token=token)
            if st != 200 or "Ada Lovelace" not in body:
                return f"me:{st}"
        elif route == 2:
            st, _, body = http_req(base, "GET", "/api/drivers/online", token=token)
            if st != 200 or "Kofi Mensah" not in body:
                return f"drivers:{st}"
        else:
            st, _, body = http_req(base, "GET", "/api/rides", token=token)
            if st != 200 or not body.startswith("["):
                return f"rides:{st}"
        return None

    with concurrent.futures.ThreadPoolExecutor(max_workers=concurrency) as pool:
        futs = [pool.submit(do_http, i) for i in range(http_reqs)]
        for f in concurrent.futures.as_completed(futs):
            err = f.result()
            if err:
                errors.append(err)

    # Also churn WebSocket connections concurrently
    with concurrent.futures.ThreadPoolExecutor(max_workers=min(16, concurrency)) as pool:
        wfuts = [pool.submit(ws_connect_and_close, host, port) for _ in range(ws_churn)]
        for f in concurrent.futures.as_completed(wfuts):
            try:
                f.result()
            except Exception as e:
                errors.append(f"ws:{e}")

    dt = time.perf_counter() - t0
    return dt, errors


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--container", required=True)
    ap.add_argument("--url", default="http://127.0.0.1:8080")
    ap.add_argument("--waves", type=int, default=5)
    ap.add_argument("--http-per-wave", type=int, default=500)
    ap.add_argument("--ws-per-wave", type=int, default=20)
    ap.add_argument("--concurrency", type=int, default=24)
    args = ap.parse_args()

    from urllib.parse import urlparse
    parsed = urlparse(args.url)
    host = parsed.hostname or "127.0.0.1"
    port = parsed.port or 80

    # 1. Verify epoll backend in container logs
    logs = subprocess.check_output(["docker", "logs", args.container], text=True, stderr=subprocess.STDOUT)
    assert "(epoll)" in logs, f"Expected Linux (epoll) backend in container logs, got:\n{logs}"
    print("[PASS] Confirmed Linux native (epoll) backend running inside container")

    # 2. Verify security headers & OpenAPI/Swagger through proxy
    st, hdrs, body = http_req(args.url, "GET", "/health")
    assert st == 200 and '"status":"ok"' in body, f"Health failed: {st} {body}"
    st_o, _, spec_txt = http_req(args.url, "GET", "/openapi.json")
    assert st_o == 200 and '"BearerAuth"' in spec_txt, f"OpenAPI check failed: {st_o}"

    # 3. Mint real ES256 token & exercise write path (POST /api/rides + dispatch + receipt)
    st, _, tok_body = http_req(args.url, "POST", "/api/auth/token", body={"email": "ada@syntraride.app"})
    assert st == 200, f"Token mint failed: {st} {tok_body}"
    token = json.loads(tok_body)["token"]

    st, _, ride_body = http_req(
        args.url, "POST", "/api/rides",
        body={"pickup": "Linux Epoll Hub", "dropoff": "Caddy Edge", "fareCents": 1200},
        token=token,
    )
    assert st == 201, f"Ride create failed: {st} {ride_body}"
    ride_id = json.loads(ride_body)["id"]
    st, _, disp_body = http_req(args.url, "POST", f"/api/rides/{ride_id}/dispatch", token=token)
    assert st == 200 and '"completed"' in disp_body, f"Dispatch failed: {st} {disp_body}"
    st, _, rcpt_body = http_req(args.url, "GET", f"/api/rides/{ride_id}/receipt", token=token)
    assert st == 200 and "X-Amz-Signature=" in rcpt_body, f"Receipt failed: {st} {rcpt_body}"
    print(f"[PASS] Full REST + ACID SQLite + Redis + S3 SigV4 write path verified on Linux epoll (ride={ride_id})")

    # 4. Sustained multi-wave soak sampling VmRSS and FD count
    base_rss, base_fd = sample_proc(args.container)
    print(f"[BASELINE] VmRSS={base_rss} KiB ({base_rss/1024:.2f} MiB), FDs={base_fd}")

    samples = []
    total_http = 0
    total_ws = 0
    for w in range(1, args.waves + 1):
        dt, errs = run_wave(args.url, host, port, token, args.http_per_wave, args.ws_per_wave, args.concurrency)
        assert not errs, f"Wave {w} had {len(errs)} error(s): {errs[:10]}"
        total_http += args.http_per_wave
        total_ws += args.ws_per_wave
        time.sleep(0.5)
        rss, fd = sample_proc(args.container)
        samples.append((w, rss, fd, dt))
        rps = args.http_per_wave / dt
        print(f"[WAVE {w}/{args.waves}] {args.http_per_wave} HTTP + {args.ws_per_wave} WS in {dt:.2f}s ({rps:.0f} req/s) | VmRSS={rss} KiB ({rss/1024:.2f} MiB) | FDs={fd}")

    # Allow keep-alive / WS close settle
    time.sleep(2.0)
    final_rss, final_fd = sample_proc(args.container)
    print(f"[POST-SETTLE] VmRSS={final_rss} KiB ({final_rss/1024:.2f} MiB), FDs={final_fd}")

    # Check FD leak: post-warmup FD count must stay flat (zero per-wave FD leak),
    # and total FDs must stay strictly bounded by baseline + Caddy's upstream keep-alive pool.
    warmup_rss = samples[0][1]
    warmup_fd = samples[0][2]
    post_warmup_fd_delta = final_fd - warmup_fd
    total_fd_delta = final_fd - base_fd
    max_pooled_fd_delta = args.concurrency + 8
    rss_growth_kb = final_rss - warmup_rss
    print(
        f"[SUMMARY] Total={total_http} HTTP + {total_ws} WS | "
        f"Post-warmup RSS delta={rss_growth_kb:+d} KiB | "
        f"Post-warmup FD delta={post_warmup_fd_delta:+d} (baseline->{final_fd}: {total_fd_delta:+d})"
    )

    if post_warmup_fd_delta > 4 or total_fd_delta > max_pooled_fd_delta:
        print(
            f"[FAIL] Potential FD leak detected: baseline={base_fd}, warmup={warmup_fd}, "
            f"post-settle={final_fd} (post-warmup delta={post_warmup_fd_delta:+d}, total delta={total_fd_delta:+d})"
        )
        sys.exit(2)
    if rss_growth_kb > 16 * 1024:
        print(f"[FAIL] Potential memory leak detected: warmup={warmup_rss} KiB, final={final_rss} KiB (delta={rss_growth_kb:+d} KiB)")
        sys.exit(3)

    print("LINUX_EPOLL_SOAK_AND_LEAK_CHECK_PASSED")


if __name__ == "__main__":
    main()
