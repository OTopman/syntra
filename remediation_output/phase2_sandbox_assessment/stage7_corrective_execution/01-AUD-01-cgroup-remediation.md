# AUD-01 Corrective Remediation — Fail-Closed Cgroups v2 & Read-Back Verification

**Audit Finding:** `AUD-01` — Stage 7 Linux supervisor ignored cgroup write errors via `let _ = fs::write(...)`, omitted `memory.swap.max`, `memory.oom.group`, and `cpu.max` verification, and lacked post-write read-back checks.

---

## 1. Root Cause Eliminated

In `crates/sandbox/src/bin/syntra_sandbox_supervisor.rs`, cgroup controller configuration could silently fail while returning success (`mem_cgroup_evidence` could be recorded without confirmed enforcement), leaving memory, swap, OOM-group kill, PID, and CPU limits unverified before `clone3(CLONE_INTO_CGROUP)`.

## 2. Implemented Code Changes

1. **Shared Fail-Closed Verifier ([`security_checks.rs`](file:///Users/Topman/Documents/Projects/aether/crates/sandbox/src/security_checks.rs#L10-L92)):**
   - Added `CgroupLimitsSpec`, `validate_cgroup_readback()`, and `configure_and_verify_cgroup_dir()`.
   - `configure_and_verify_cgroup_dir()` writes all five mandatory controls (`memory.max`, `memory.swap.max`, `memory.oom.group`, `pids.max`, `cpu.max`), reads back every control file, verifies exact trimmed value equality via `validate_cgroup_readback()`, and deletes the transient cgroup directory on any write or read-back error.
2. **Tier 1 Supervisor ([`syntra_sandbox_supervisor.rs`](file:///Users/Topman/Documents/Projects/aether/crates/sandbox/src/bin/syntra_sandbox_supervisor.rs#L67-L84)):**
   - Replaced silent writes with `configure_and_verify_cgroup_dir(&cgroup_dir, &cgroup_spec)`.
   - On failure, records `setup_error=cgroup:<reason>` into `spec.evidence_out` and aborts before launching Trusted PID 1 or the candidate.
3. **Linux Provider Telemetry ([`linux.rs`](file:///Users/Topman/Documents/Projects/aether/crates/sandbox/src/platform/linux.rs#L252-L342)):**
   - `capability_evidence()` only promotes `mem_cgroup_accounting` and `mem_swap_elimination` to `EnforcedAndVerified` when verified evidence is present without `setup_error=cgroup:`. When `setup_error=cgroup:` is observed, both capabilities transition explicitly to `CapabilityVerificationStatus::VerificationFailed` with the underlying failure reason.

## 3. Verification Status

- **Pure Validation & Error Cleanup Logic:** **PASS** — `security_checks::tests::test_aud01_cgroup_readback_and_cleanup_on_failure` verifies read-back matching, mismatch rejection, and transient directory removal on missing/unwritable controls.
- **Native Linux Cgroups v2 Kernel Enforcement:** **UNVERIFIED** — macOS x86_64 host lacks a Linux kernel/stdlib and cgroups v2 filesystem; end-to-end execution of `syntra-sandbox-supervisor` must be verified on native Linux with delegated cgroups v2 controllers.
