# AUD-07 Corrective Remediation — Supervisor Error Propagation, Bounded Stream Polling & O(#open FDs) macOS Hygiene

**Audit Finding:** `AUD-07` — `ProcessSupervisor::supervise_unix()` swallowed `child.kill_tree()` errors (`let _ = child.kill_tree()`), `supervise_generic()` blocked in `Read::take()` without chunked timeout/overflow preemption, and FD sweeping needed to cover descriptors `>= 4096` without introducing severe spawn latency under concurrent execution.

---

## 1. Root Cause Eliminated

Discarding `kill_tree()` errors hides orphaned child trees behind a nominally successful execution return; blocking `Read::take()` readers can hang beyond wall-clock or overflow deadlines on non-Unix hosts; and brute-force scanning `3..65536` `fcntl` syscalls in `Command::pre_exec` caused timeout regressions (`adv08b` timing out at 3.0s) under parallel test execution on macOS.

## 2. Implemented Code Changes

1. **Propagated Kill-Tree Errors ([`supervisor.rs`](file:///Users/Topman/Documents/Projects/aether/crates/sandbox/src/supervisor.rs#L151-L184)):**
   - `supervise_unix()` captures the first `kill_error` returned by `child.kill_tree()` on timeout or overflow and returns `Err(err)` after evidence/cleanup collection completes cleanly rather than silently ignoring kill failure.
2. **Non-Unix Incremental Chunk Supervisor ([`supervisor.rs`](file:///Users/Topman/Documents/Projects/aether/crates/sandbox/src/supervisor.rs#L198-L250)):**
   - Replaced blocking `Read::take()` drain in `supervise_generic()` with bounded `StreamChunk::{Data, Overflow, Eof}` channel polling against wall-clock deadlines and immediate `child.kill_tree()` upon `terminate_on_overflow`.
3. **Async-Signal-Safe O(#open FDs) macOS FD Sanitization ([`macos.rs`](file:///Users/Topman/Documents/Projects/aether/crates/sandbox/src/platform/macos.rs#L74-L82)) & ([`macos.rs`](file:///Users/Topman/Documents/Projects/aether/crates/sandbox/src/platform/macos.rs#L286-L320)):**
   - Updated `set_cloexec_above_stdio()` in `pre_exec` to enumerate active process descriptors using stack-allocated `libc::proc_pidinfo(libc::getpid(), libc::PROC_PIDLISTFDS, ...)` (`MAX_STACK_FDS = 1024`), marking all open FDs `>= 3` (including sparse FDs above `4096`) with `FD_CLOEXEC` in one allocation-free syscall, with a bounded `3..upper_bound` `fcntl` fallback only if the stack table overflows.

## 3. Verification Status

- **macOS Adversarial Stream Flood, Hung Pipe Holder Drain Deadline & High-FD (>4096) Tests:** **PASS** on macOS x86_64 (`adv08a`, `adv08b`, `adv06`, `aud07`, `flt06/08`).
- **Non-Unix `supervise_generic` Windows Execution:** **UNVERIFIED** (pending native Windows host run).
