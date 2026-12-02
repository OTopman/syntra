# AUD-08 Corrective Remediation — Overflow Rejection in ExperimentalCompilationEngine & Truthful Cleanup Reporting

**Audit Finding:** `AUD-08` — `ExperimentalCompilationEngine::run_experiment()` ignored `stream_overflow` flags on baseline, candidate, and benchmark runs (permitting truncated outputs to pass differential equivalence or benchmarks), and `SandboxRunner` / `ExecutionEvidenceReport` could report cleanup status untruthfully or mask filesystem teardown errors.

---

## 1. Root Cause Eliminated

Differential equivalence checking (`verify_differential_equivalence`) compared truncated `RunOutput` strings without checking whether the supervisor killed the run due to stdout/stderr cap violation, and calling `cleanup()` (`let _ = remove_dir_all(...)`) ignored permission or lock errors during teardown.

## 2. Implemented Code Changes

1. **Stream Overflow Latch & Verified Cleanup ([`runner.rs`](file:///Users/Topman/Documents/Projects/aether/crates/sandbox/src/runner.rs#L196-L284)):**
   - Recorded `supervised.stream_overflow` per execution in `SandboxRunner::last_overflow` (resetting cleanly on subsequent bounded runs) exposed via `SandboxRunner::last_stream_overflow()`.
   - Added `SandboxRunner::cleanup_verified() -> Result<CleanupVerification, SandboxError>`, which fails explicitly (`TeardownFailure`) on `fs::remove_dir_all` error or post-removal directory existence and sets `rep.cleanup.temp_dir_removed = true` in `last_evidence` only after deletion is verified.
2. **Engine Overflow Rejection ([`lib.rs`](file:///Users/Topman/Documents/Projects/aether/crates/sandbox/src/lib.rs#L200-L321)):**
   - Updated `ExperimentalCompilationEngine::run_experiment()` to inspect `runner.last_stream_overflow()` after:
     - baseline execution (returns `Err(...)`),
     - candidate differential execution (marks candidate invalid and records failure reason + error),
     - candidate benchmark closure runs (returns `Err(...)` to abort benchmark measurement).
3. **Adversarial & Regression Coverage ([`test_adversarial_isolation.rs`](file:///Users/Topman/Documents/Projects/aether/crates/sandbox/tests/test_adversarial_isolation.rs#L361-L500)):**
   - Added `test_adversarial_aud08_truthful_cleanup_reporting` (verifying `temp_dir_removed == false` pre-cleanup and `true` post-`cleanup_verified()`).
   - Added `test_adversarial_aud08_cleanup_failure_propagated_until_resolved` (verifying `TeardownFailure` is returned and `temp_dir_removed` stays `false` when deletion fails, then succeeds once permissions are restored).
   - Added `test_adversarial_aud08_overflow_state_recorded_and_reset` (verifying `last_stream_overflow()` records truncation and resets on a clean subsequent run).

## 3. Verification Status

- **Truthful Cleanup, Teardown Failure Propagation & Overflow Recording Tests:** **PASS** on macOS x86_64.
- **Full End-to-End `ExperimentalCompilationEngine::run_experiment` under Linux `Strict` Mode:** **UNVERIFIED** (because `SandboxRunner::new` uses `EnforcementMode::Strict`, which fails closed on macOS and requires a native Linux host with cgroup2 delegation and userns).
