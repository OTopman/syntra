# AUD-06 Corrective Remediation — Honest Empirical Capability Probes & Evidence Reporting

**Audit Finding:** `AUD-06` — Linux capability probes omitted `CLONE_NEWPID`, tested cgroup root instead of the caller's delegated subtree/writable control read-backs, inferred `clone3(CLONE_INTO_CGROUP)` support from `/proc/sys/kernel/osrelease` version parsing instead of testing the syscall empirically, and `LinuxTier1Handle` lacked structured failure status propagation.

---

## 1. Root Cause Eliminated

String-parsing kernel version numbers gives false positives when container seccomp policies (e.g., older Docker/OCI profiles) block `clone3`, and checking `/sys/fs/cgroup/cgroup.controllers` gives false positives when the current unprivileged user lacks delegation under `/proc/self/cgroup`.

## 2. Implemented Code Changes

1. **Full Tuple User/Mount/Net/PID Namespace Probe ([`capabilities.rs`](file:///Users/Topman/Documents/Projects/aether/crates/sandbox/src/capabilities.rs#L781-L804)):**
   - `probe_linux_userns_authorized()` forks a test child and invokes `unshare(CLONE_NEWUSER | CLONE_NEWNET | CLONE_NEWNS | CLONE_NEWPID)`.
2. **Delegated Subtree + Read-Back + Empirical `clone3` Probe ([`capabilities.rs`](file:///Users/Topman/Documents/Projects/aether/crates/sandbox/src/capabilities.rs#L806-L940)):**
   - `probe_linux_cgroup_v2_controllers()` resolves the current delegated cgroup path from `/proc/self/cgroup`, reads delegated parent `cgroup.controllers`, creates a transient `probe_dir`, performs real write + read-back tests on `memory.max`, `memory.oom.group`, `memory.swap.max`, `pids.max`, and `cpu.max`, and executes `probe_clone_into_cgroup_syscall(&probe_dir)` via `libc::syscall(libc::SYS_clone3, ..., CLONE_INTO_CGROUP)`.
   - Removes kernel version string heuristics (`osrelease`).
3. **Truthful Linux Evidence Attribution ([`linux.rs`](file:///Users/Topman/Documents/Projects/aether/crates/sandbox/src/platform/linux.rs#L252-L342)):**
   - Maps `setup_error=` fields in supervisor telemetry back into capability evidence records (`VerificationFailed`) rather than reporting false passes or stale probe results.

## 3. Verification Status

- **Host Admissibility Policy & Evidence JSON Serialization Tests:** **PASS** — `capabilities::tests::test_host_capabilities_strict_admissibility_honest` and `capabilities::tests::test_evidence_report_json_serialization` verify honest refusal on non-Linux hosts and exact evidence schema serialization.
- **Native Linux Empirical `clone3` / Delegated Cgroup2 Probe:** **UNVERIFIED** — Pending native Linux execution.
