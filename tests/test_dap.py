#!/usr/bin/env python3
"""Bounded DAP smoke harness with guaranteed child-process cleanup."""

import json
import os
import queue
import subprocess
import threading
import time

MAX_HEADER_BYTES = 8192
MAX_BODY_BYTES = 4 * 1024 * 1024
OVERALL_TIMEOUT_SECONDS = 45
READ_TIMEOUT_SECONDS = 5


def send_msg(proc, obj):
    if proc.poll() is not None:
        raise RuntimeError(f"DAP server exited with status {proc.returncode}")
    body = json.dumps(obj, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    if len(body) > MAX_BODY_BYTES:
        raise ValueError("outgoing DAP frame exceeds the configured size limit")
    proc.stdin.write(f"Content-Length: {len(body)}\r\n\r\n".encode("ascii") + body)
    proc.stdin.flush()


def read_exact(stream, length):
    chunks = []
    remaining = length
    while remaining:
        chunk = stream.read(min(remaining, 64 * 1024))
        if not chunk:
            raise EOFError("DAP server closed the stream before the frame was complete")
        chunks.append(chunk)
        remaining -= len(chunk)
    return b"".join(chunks)


def read_msg(stream):
    header = bytearray()
    while not header.endswith(b"\r\n\r\n"):
        byte = stream.read(1)
        if not byte:
            if not header:
                return None
            raise EOFError("DAP server closed the stream in the middle of a header")
        header.extend(byte)
        if len(header) > MAX_HEADER_BYTES:
            raise ValueError("DAP response header exceeds the configured size limit")

    headers = header[:-4].decode("ascii", errors="strict").split("\r\n")
    content_lengths = []
    for line in headers:
        name, separator, value = line.partition(":")
        if not separator:
            raise ValueError(f"malformed DAP response header: {line!r}")
        if name.strip().lower() == "content-length":
            content_lengths.append(value.strip())
    if len(content_lengths) != 1 or not content_lengths[0].isascii() or not content_lengths[0].isdigit():
        raise ValueError("DAP response must contain one valid Content-Length header")

    length = int(content_lengths[0])
    if length > MAX_BODY_BYTES:
        raise ValueError("DAP response body exceeds the configured size limit")
    payload = read_exact(stream, length)
    return json.loads(payload.decode("utf-8", errors="strict"))


def start_reader(proc, messages):
    def read_loop():
        try:
            while True:
                message = read_msg(proc.stdout)
                if message is None:
                    messages.put(("eof", None))
                    return
                messages.put(("message", message))
        except Exception as error:  # Forward reader failures to the main thread.
            messages.put(("error", error))

    thread = threading.Thread(target=read_loop, name="dap-frame-reader", daemon=True)
    thread.start()
    return thread


def next_msg(messages, deadline):
    timeout = min(READ_TIMEOUT_SECONDS, deadline - time.monotonic())
    if timeout <= 0:
        raise TimeoutError("DAP smoke test exceeded its overall deadline")
    try:
        kind, value = messages.get(timeout=timeout)
    except queue.Empty as error:
        raise TimeoutError("timed out waiting for a DAP response") from error
    if kind == "error":
        raise RuntimeError(f"failed to read DAP response: {value}") from value
    if kind == "eof":
        raise EOFError("DAP server closed stdout before the expected response")
    return value


def cleanup(proc):
    if proc.poll() is None:
        proc.terminate()
    try:
        proc.wait(timeout=2)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait(timeout=2)
    for stream in (proc.stdin, proc.stdout):
        if stream:
            stream.close()


def main():
    print("Testing Syntra DAP Server...")
    syn_bin = os.path.join("target", "debug", "syn.exe" if os.name == "nt" else "syn")
    proc = subprocess.Popen(
        [syn_bin, "debug", "--dap"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        bufsize=0,
    )
    messages = queue.Queue(maxsize=16)
    start_reader(proc, messages)
    deadline = time.monotonic() + OVERALL_TIMEOUT_SECONDS

    try:
        send_msg(proc, {
            "seq": 1,
            "type": "request",
            "command": "initialize",
            "arguments": {"adapterID": "syntra"},
        })
        init_resp = next_msg(messages, deadline)
        print("Initialize Response:", init_resp)
        assert init_resp["command"] == "initialize" and init_resp["success"] is True

        init_ev = next_msg(messages, deadline)
        print("Initialized Event:", init_ev)
        assert init_ev["event"] == "initialized"

        send_msg(proc, {
            "seq": 2,
            "type": "request",
            "command": "launch",
            "arguments": {"program": "examples/test_debug.syn", "stopOnEntry": False},
        })
        launch_resp = next_msg(messages, deadline)
        print("Launch Response:", launch_resp)
        assert launch_resp["command"] == "launch" and launch_resp["success"] is True

        send_msg(proc, {
            "seq": 3,
            "type": "request",
            "command": "setBreakpoints",
            "arguments": {
                "source": {"path": "examples/test_debug.syn"},
                "breakpoints": [{"line": 3}, {"line": 7}, {"line": 999}],
            },
        })
        bp_resp = next_msg(messages, deadline)
        print("SetBreakpoints Response:", bp_resp)
        assert bp_resp["command"] == "setBreakpoints" and bp_resp["success"] is True
        bps = bp_resp["body"]["breakpoints"]
        assert bps[0]["verified"] is True
        assert bps[1]["verified"] is False
        assert bps[2]["verified"] is False

        send_msg(proc, {"seq": 4, "type": "request", "command": "configurationDone"})
        conf_resp = next_msg(messages, deadline)
        print("ConfigurationDone Response:", conf_resp)
        assert conf_resp["command"] == "configurationDone" and conf_resp["success"] is True

        stop_ev = next_msg(messages, deadline)
        print("Stopped Event:", stop_ev)
        assert stop_ev["event"] == "stopped"
        assert stop_ev["body"]["reason"] == "breakpoint"

        send_msg(proc, {"seq": 5, "type": "request", "command": "threads"})
        threads_resp = next_msg(messages, deadline)
        print("Threads Response:", threads_resp)
        assert len(threads_resp["body"]["threads"]) > 0

        send_msg(proc, {
            "seq": 6,
            "type": "request",
            "command": "stackTrace",
            "arguments": {"threadId": 1},
        })
        st_resp = next_msg(messages, deadline)
        print("StackTrace Response:", st_resp)
        frames = st_resp["body"]["stackFrames"]
        assert len(frames) >= 2
        assert frames[0]["name"] == "compute" and frames[0]["line"] == 3
        assert frames[1]["name"] == "main"

        send_msg(proc, {
            "seq": 7,
            "type": "request",
            "command": "scopes",
            "arguments": {"frameId": 0},
        })
        scopes_resp = next_msg(messages, deadline)
        print("Scopes Response:", scopes_resp)
        local_variables_ref = scopes_resp["body"]["scopes"][0]["variablesReference"]

        send_msg(proc, {
            "seq": 8,
            "type": "request",
            "command": "variables",
            "arguments": {"variablesReference": local_variables_ref},
        })
        vars_resp = next_msg(messages, deadline)
        print("Variables Response:", vars_resp)
        vars_map = {value["name"]: value["value"] for value in vars_resp["body"]["variables"]}
        assert vars_map.get("a") == "5" and vars_map.get("b") == "7" and vars_map.get("x") == "10"

        send_msg(proc, {
            "seq": 9,
            "type": "request",
            "command": "evaluate",
            "arguments": {"expression": "x * 100", "frameId": 0},
        })
        eval_resp = next_msg(messages, deadline)
        print("Evaluate Response:", eval_resp)
        assert eval_resp["body"]["result"] == "1000"

        send_msg(proc, {
            "seq": 10,
            "type": "request",
            "command": "scopes",
            "arguments": {"frameId": 1},
        })
        caller_scopes_resp = next_msg(messages, deadline)
        caller_variables_ref = caller_scopes_resp["body"]["scopes"][0]["variablesReference"]

        send_msg(proc, {
            "seq": 11,
            "type": "request",
            "command": "variables",
            "arguments": {"variablesReference": caller_variables_ref},
        })
        caller_vars_resp = next_msg(messages, deadline)
        caller_vars = {
            value["name"]: value["value"]
            for value in caller_vars_resp["body"]["variables"]
        }
        assert caller_vars.get("total") == "0"
        assert "x" not in caller_vars

        send_msg(proc, {
            "seq": 12,
            "type": "request",
            "command": "evaluate",
            "arguments": {"expression": "total", "frameId": 1},
        })
        caller_eval_resp = next_msg(messages, deadline)
        assert caller_eval_resp["body"]["result"] == "0"

        send_msg(proc, {
            "seq": 13,
            "type": "request",
            "command": "next",
            "arguments": {"threadId": 1},
        })
        next_resp = next_msg(messages, deadline)
        print("Next Response:", next_resp)
        step_ev = next_msg(messages, deadline)
        print("Step Event:", step_ev)
        assert step_ev["event"] == "stopped"

        send_msg(proc, {
            "seq": 14,
            "type": "request",
            "command": "variables",
            "arguments": {"variablesReference": local_variables_ref},
        })
        vars_resp2 = next_msg(messages, deadline)
        print("Variables after step:", vars_resp2)
        vars_map2 = {value["name"]: value["value"] for value in vars_resp2["body"]["variables"]}
        assert vars_map2.get("y") == "17"

        send_msg(proc, {
            "seq": 15,
            "type": "request",
            "command": "continue",
            "arguments": {"threadId": 1},
        })
        cont_resp = next_msg(messages, deadline)
        print("Continue Response:", cont_resp)
        term_ev = next_msg(messages, deadline)
        print("Terminated Event:", term_ev)
        assert term_ev["event"] == "terminated"

        send_msg(proc, {"seq": 16, "type": "request", "command": "disconnect"})
        disc_resp = next_msg(messages, deadline)
        print("Disconnect Response:", disc_resp)
        print("DAP server protocol verification passed.")
    finally:
        cleanup(proc)


if __name__ == "__main__":
    main()
