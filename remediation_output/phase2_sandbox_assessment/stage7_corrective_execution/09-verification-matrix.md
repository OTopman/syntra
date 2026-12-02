# Stage 7 Corrective Remediation — Verification Matrix

**Verification Timestamp:** 2026-11-25  
**Host Platform Verified Locally:** `macOS Darwin 24.6.0 x86_64` (`rustc 1.88.0`, `x86_64-apple-darwin` target stdlib only)  
**Verified Baseline Commit:** `60acaaab11951d33b5265697a5af4f013b91e521` (`OTopman/syntra` branch `develop`)

---

## 1. Local Command Execution Evidence (`task-5527`)

- `cargo fmt --all -- --check`: **PASS** (exit code `0`)
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: **PASS** (exit code `0`, 0 warnings)
- `cargo test --workspace --offline`: **PASS** (`137 passed; 0 failed; 0 ignored`)
  - `syntra_air` (lib): 2 passed
  - `syntra_analysis` (lib): 3 passed
  - `syntra_backend_cranelift` (lib): 9 passed
  - `syntra_cli` (lib + `test_approval_integration` + `test_package_integrity` + `test_self_hosting`): 3 + 2 + 31 + 1 = 37 passed
  - `syntra_diagnostics` (lib): 2 passed
  - `syntra_frontend` (lib): 13 passed
  - `syntra_intelligence` (lib): 8 passed
  - `syntra_opt` (lib): 2 passed
  - `syntra_provenance` (lib): 2 passed
  - `syntra_runtime` (lib): 22 passed
  - `syntra_sandbox` (lib + `test_adversarial_isolation` + `test_sandbox_isolation`): 13 + 10 + 5 = 28 passed
  - `syntra_syntax` (lib): 9 passed

---

## 2. Multi-Layer Audit Remediation Matrix (`AUD-01` – `AUD-08`)

| Finding | Control / Mechanism | Pure Logic Unit Tests (macOS) | macOS Runtime Tests | Linux Target Compile & Runtime | Windows Target Compile & Runtime |
|---|---|---|---|---|---|
| `AUD-01` | Fail-closed cgroups v2 write + read-back (`memory.max`, `memory.swap.max`, `memory.oom.group`, `pids.max`, `cpu.max`) & cleanup on failure | **PASS** (`test_aud01_cgroup_readback_and_cleanup_on_failure`) | **NOT APPLICABLE** (macOS has no cgroups v2) | **UNVERIFIED** (no Linux stdlib / kernel on host) | **NOT APPLICABLE** |
| `AUD-02` | Allowlist path canonicalization, char-device check `/dev/{null,zero,urandom}`, `chmod 0555`, `/tmp` `noexec,nosuid,nodev`, RO `/` remount & `/proc/self/mountinfo` check | **PASS** (`test_aud02_mountinfo_topology_validation`) | **NOT APPLICABLE** | **UNVERIFIED** | **NOT APPLICABLE** |
| `AUD-03` | Pure Netlink `AF_NETLINK` `RTM_GETLINK` + `RTM_GETROUTE` dump validation (no `/sys/class/net` fail-open) | **PASS** (`test_aud03_netlink_wire_parsing_and_fail_closed_checks`) | **NOT APPLICABLE** | **UNVERIFIED** | **NOT APPLICABLE** |
| `AUD-04` | Seccomp-BPF jump displacement builder + validator (`x86_64`/`aarch64`), unbounded FD sweep (`close_range` + `/proc/self/fd`), Tier 1 `setup_error=` reporting | **PASS** (`test_aud04_seccomp_bpf_structure_jumps_and_simulation`) | **NOT APPLICABLE** (Linux BPF/close_range; see `AUD-07` for macOS) | **UNVERIFIED** | **NOT APPLICABLE** |
| `AUD-05` | Strict refusal on Windows, `NUL` stdin + `PROC_THREAD_ATTRIBUTE_HANDLE_LIST`, checked `TerminateJobObject`/`WaitForSingleObject` + `ActiveProcesses`/`ProcessIdList` query | **PASS** (`test_aud05_windows_job_teardown_evaluator`) | **NOT APPLICABLE** | **NOT APPLICABLE** | **UNVERIFIED** (`test_windows_guarded_job_teardown_and_strict_refusal` pending native Windows host) |
| `AUD-06` | Empirical Linux `unshare(CLONE_NEWPID...)`, delegated parent `/proc/self/cgroup` read-back probe (`memory/oom/swap/pids/cpu`), `clone3(CLONE_INTO_CGROUP)` syscall probe, evidence attribution | **PASS** (`test_host_capabilities_strict_admissibility_honest`, `test_evidence_report_json_serialization`) | **PASS** (`adv09a`, `adv09b`) | **UNVERIFIED** | **UNVERIFIED** |
| `AUD-07` | Propagated `kill_tree()` errors (`supervise_unix`), non-blocking chunked `supervise_generic`, macOS async-signal-safe `proc_pidinfo(PROC_PIDLISTFDS)` high-FD sweep (`>4096`) | N/A | **PASS** (`adv08a`, `adv08b`, `adv06`, `aud07`, `flt06/08`) | **UNVERIFIED** | **UNVERIFIED** (`supervise_generic` pending Windows) |
| `AUD-08` | `ExperimentalCompilationEngine` overflow rejection + `SandboxRunner::cleanup_verified()` failure propagation + truthful evidence updates | N/A (`test_candidate_generation`, `test_pareto_dominance`) | **PASS** (`aud08_truthful_cleanup_reporting`, `aud08_cleanup_failure_propagated_until_resolved`, `aud08_overflow_state_recorded_and_reset`) | **UNVERIFIED** (`run_experiment` full Linux `Strict` run pending native Linux) | **UNVERIFIED** |

---

## 3. Native Target Verification Commands Required Before Sign-Off

When executed on native **Linux (`x86_64-unknown-linux-gnu` with cgroups v2 delegation & unprivileged userns)** and native **Windows (`x86_64-pc-windows-msvc`)**:

- **Linux host:**
  ```sh
  cargo build --release -p syntra_sandbox --bin syntra-sandbox-supervisor --offline
  cargo test -p syntra_sandbox --offline
  ```
- **Windows host:**
  ```powershell
  cargo test -p syntra_sandbox --offline
  ```
