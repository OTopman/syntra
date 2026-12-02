# AUD-05 Corrective Remediation — Checked Windows Job Object Teardown & Explicit Handle Scoping

**Audit Finding:** `AUD-05` — Windows Job Object termination ignored `TerminateJobObject` / `WaitForSingleObject` failures, did not verify `ActiveProcesses == 0` or inspect `JobObjectBasicProcessIdList`, and could permit unintended handle inheritance.

---

## 1. Root Cause Eliminated

Treating `TerminateJobObject` as best-effort without verifying kernel Job accounting can leave background descendant processes alive after `verify_and_cleanup()` reports success. Relying solely on default `CreateProcessW` handle inheritance without `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` risks leaking unintended handles to candidates.

## 2. Implemented Code Changes

1. **Pure Job Object Teardown Policy Evaluator ([`security_checks.rs`](file:///Users/Topman/Documents/Projects/aether/crates/sandbox/src/security_checks.rs)):**
   - Implemented `evaluate_windows_job_teardown(term_ok, term_err, wait_signaled, wait_timed_out, active_processes, process_id_list)` rejecting:
     - failed `TerminateJobObject`,
     - timed-out or unsignaled `WaitForSingleObject`,
     - missing `QueryInformationJobObject(JobObjectBasicAccountingInformation)` or non-zero `ActiveProcesses`,
     - non-empty `JobObjectBasicProcessIdList`.
2. **Checked Win32 Teardown & Handle List Scoping ([`windows.rs`](file:///Users/Topman/Documents/Projects/aether/crates/sandbox/src/platform/windows.rs#L82-L478)):**
   - `WindowsProvider::spawn()` fails closed in `EnforcementMode::Strict` (`StrictInvariantViolation`) before creating any process, opens `NUL` for `hStdInput`, and passes only explicit handles via `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` / `STARTUPINFOEXW`.
   - `WindowsChild::kill_tree()` checks both `TerminateJobObject` and `WaitForSingleObject(..., 500)` return values and updates exit status.
   - `WindowsChild::verify_and_cleanup()` invokes `TerminateJobObject`, `WaitForSingleObject`, `query_active_processes()` (`JobObjectBasicAccountingInformation`), and `query_process_id_list()` (`JobObjectBasicProcessIdList`), delegating pass/fail verification to `evaluate_windows_job_teardown()` and surfacing failures as `SandboxError::TeardownFailure`.
3. **Native Windows Smoke Test Stub ([`test_adversarial_isolation.rs`](file:///Users/Topman/Documents/Projects/aether/crates/sandbox/tests/test_adversarial_isolation.rs)):**
   - Added `#[cfg(target_os = "windows")] test_windows_guarded_job_teardown_and_strict_refusal`.

## 3. Verification Status

- **Windows Job Teardown State-Machine Policy Logic:** **PASS** — `security_checks::tests::test_aud05_windows_job_teardown_evaluator` verifies all failure and clean-teardown paths.
- **Native Windows Build & Win32 Execution:** **UNVERIFIED** — macOS x86_64 host lacks `x86_64-pc-windows-*` stdlib and Windows kernel runtime.
