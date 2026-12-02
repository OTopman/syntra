# AUD-04 Corrective Remediation — Seccomp-BPF Jump Offsets, Unbounded FD Hygiene & Tier 1 Error Reporting

**Audit Finding:** `AUD-04` — Hand-counted Seccomp-BPF branch jump offsets were miscalculated (risking architecture check bypasses or unintended allows), Linux FD sanitization stopped at FD 4096, and child setup errors were lost instead of propagating cleanly.

---

## 1. Root Cause Eliminated

Hand-encoded relative jump counts in BPF programs break silently whenever rules are inserted or reordered; hard-coded `3..4096` loops leave descriptors above 4095 open across `execve`; and silent `prctl`/`dup2`/`rlimit` failures prevented `LinuxTier1Handle` from surfacing setup failures truthfully.

## 2. Implemented Code Changes

1. **Validated Seccomp-BPF Builder & Simulator ([`security_checks.rs`](file:///Users/Topman/Documents/Projects/aether/crates/sandbox/src/security_checks.rs)):**
   - Implemented `SockFilter`, `TargetArch` (`X86_64` and `Aarch64`), `build_seccomp_bpf_filter()`, `validate_bpf_program()`, and `eval_seccomp_bpf()`.
   - Program structure validates syscall architecture (`AUDIT_ARCH`), blocks sensitive syscalls (`ptrace`, `bpf`, `userfaultfd`, `kexec_*`, `mount`, `umount2`, `pivot_root`, `unshare`, `setns`, `clone`/`clone3` as configured, etc.), inspects `socket(domain, ...)` for forbidden families (`AF_INET`, `AF_INET6`, `AF_NETLINK`, `AF_PACKET`), computes relative jump displacements from resolved label indices, and validates all forward jump bounds and terminal `RET` invariants via `validate_bpf_program()` prior to installation.
2. **Tier 2 Seccomp, Resource Limits & Unbounded FD Sweep ([`syntra_sandbox_supervisor.rs`](file:///Users/Topman/Documents/Projects/aether/crates/sandbox/src/bin/syntra_sandbox_supervisor.rs#L668-L783)):**
   - `install_seccomp_filter()` validates the generated filter with `validate_bpf_program(&prog)` before `prctl(PR_SET_SECCOMP, SECCOMP_MODE_FILTER, ...)`.
   - `sanitize_fds_above_stdio()` invokes `syscall(SYS_close_range, 3u32, u32::MAX, CLOSE_RANGE_CLOEXEC)` first, with an explicit `/proc/self/fd` directory enumeration fallback (`opendir`/`readdir`) setting `FD_CLOEXEC` on every descriptor `>= 3` other than `dir_fd` and `exec_err_w` (removing the 4096 ceiling).
   - `apply_tier2_policies_and_exec()` checks `open("/dev/null")`, `dup2(dev_null, 0)`, `setrlimit(RLIMIT_NOFILE / RLIMIT_FSIZE)` in `strict` mode, and `PR_SET_NO_NEW_PRIVS`, streaming exact error messages over `exec_err_w` and handling `EINTR`.
3. **Structured Setup Error Attribution ([`linux.rs`](file:///Users/Topman/Documents/Projects/aether/crates/sandbox/src/platform/linux.rs#L252-L342)):**
   - `LinuxTier1Handle::capability_evidence()` and `post_run_telemetry()` surface `setup_error=` codes (`cgroup:`, `rootfs:`, `netlink:`, `tier2:`) directly on the affected capability records as `VerificationFailed`.

## 3. Verification Status

- **BPF Builder, Structural Jump Validator & Seccomp VM Simulation:** **PASS** — `security_checks::tests::test_aud04_seccomp_bpf_structure_jumps_and_simulation` checks both x86_64 and aarch64 architectures, mismatched `AUDIT_ARCH` rejection, blocked syscalls, `socket(AF_INET/AF_INET6/AF_NETLINK/AF_PACKET)` denial, and `socket(AF_UNIX)` allow.
- **Native Linux `prctl(PR_SET_SECCOMP)` & `close_range` Runtime:** **UNVERIFIED** — Pending execution on a native Linux host.
