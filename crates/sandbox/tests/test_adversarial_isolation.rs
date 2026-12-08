use std::fs;
#[cfg(unix)]
use std::path::PathBuf;
use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;
#[cfg(all(unix, not(target_os = "linux")))]
use syntra_sandbox::capabilities::CapabilityVerificationStatus;
#[cfg(target_os = "linux")]
use syntra_sandbox::capabilities::PlatformCapabilities;
use syntra_sandbox::config::EnforcementMode;
use syntra_sandbox::runner::SandboxRunner;

#[cfg(unix)]
fn write_executable(path: &PathBuf, content: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, content).expect("write script");
    let mut perms = fs::metadata(path).expect("metadata").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).expect("chmod 0755");
}

/// ADV-09A: Verify default Strict mode fails closed on non-Linux hosts (macOS/Windows)
/// without spawning any process or creating candidate side effects.
#[test]
fn test_adversarial_adv09a_strict_mode_fails_closed_without_spawning() {
    let run_id = format!("adv09a_{}", std::process::id());
    let runner = SandboxRunner::new(run_id);
    assert_eq!(runner.enforcement_mode(), EnforcementMode::Strict);

    let dir = runner.candidate_dir("cand_adv09a");
    fs::create_dir_all(&dir).unwrap();
    let marker = dir.join("spawned_marker.txt");
    let script = dir.join("should_not_run.sh");

    #[cfg(unix)]
    write_executable(
        &script,
        &format!("#!/bin/sh\necho PWNED > {}\n", marker.display()),
    );
    #[cfg(windows)]
    fs::write(&script, "echo PWNED").unwrap();

    #[cfg(not(target_os = "linux"))]
    {
        let res = runner.execute_binary(&script, &[]);
        assert!(
            res.is_err(),
            "Strict mode must refuse execution fail-closed on unsupported host OS"
        );
        let err = res.unwrap_err();
        assert!(
            err.contains("Strict Invariant Violation"),
            "Error must clearly report Strict Invariant Violation: {err}"
        );
        assert!(
            !marker.exists(),
            "Fail-closed Strict mode must spawn zero child processes"
        );
    }

    #[cfg(target_os = "linux")]
    {
        let caps = PlatformCapabilities::probe_host("adv09a_probe");
        if caps.verify_strict_admissibility().is_err() {
            let res = runner.execute_binary(&script, &[]);
            assert!(res.is_err());
            assert!(!marker.exists());
        }
    }
}

/// ADV-09B: Verify Guarded mode accurately reports partial/unsupported host boundaries
/// in its structured ExecutionEvidenceReport and executes deterministic cleanup.
#[cfg(unix)]
#[test]
fn test_adversarial_adv09b_guarded_mode_evidence_and_teardown() {
    let run_id = format!("adv09b_{}", std::process::id());
    let base_path: PathBuf;
    let evidence_json: String;
    {
        let runner = SandboxRunner::new(run_id.clone())
            .with_enforcement_mode(EnforcementMode::Guarded)
            .with_timeout(Duration::from_secs(3));
        base_path = runner.sandbox_base().to_path_buf();

        let dir = runner.candidate_dir("cand_adv09b");
        fs::create_dir_all(&dir).unwrap();
        let script = dir.join("benign.sh");
        #[cfg(unix)]
        write_executable(&script, "#!/bin/sh\necho guarded_ok\n");

        let out = runner.execute_binary(&script, &[]).expect("Guarded run");
        assert!(
            out.stdout.contains("guarded_ok"),
            "Expected guarded_ok in stdout; got out={out:?}"
        );
        assert_eq!(out.exit_code, Some(0));

        let report = runner
            .last_evidence_report()
            .expect("ExecutionEvidenceReport must be recorded");
        assert_eq!(report.execution_id, run_id);
        assert_eq!(report.enforcement_mode, EnforcementMode::Guarded);
        assert!(report.cleanup.surviving_pids.is_empty());

        #[cfg(not(target_os = "linux"))]
        {
            let fs_cap = report
                .capabilities
                .iter()
                .find(|c| c.capability_id == "fs.mount_isolation")
                .expect("fs capability present");
            assert!(
                matches!(
                    fs_cap.status,
                    CapabilityVerificationStatus::Unsupported
                        | CapabilityVerificationStatus::Unavailable
                ),
                "Non-Linux host must never claim fs.mount_isolation verified"
            );
        }

        evidence_json = report.to_json_string();
        assert!(evidence_json.contains("\"schema_version\": \"1.0.0\""));
        assert!(evidence_json.contains("\"enforcement_mode\": \"Guarded\""));
    }

    assert!(
        !base_path.exists(),
        "Sandbox directory must be cleaned up deterministically on Drop"
    );
}

/// ADV-06A/B/C: Verify inherited host file descriptors (regular files, pipes, directory FDs)
/// opened in the parent process without CLOEXEC do not leak past execve into the candidate.
#[cfg(unix)]
#[test]
fn test_adversarial_adv06_inherited_fd_and_dirfd_sanitization() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::io::{FromRawFd, OwnedFd};

    let run_id = format!("adv06_{}", std::process::id());
    let runner = SandboxRunner::new(run_id)
        .with_enforcement_mode(EnforcementMode::Guarded)
        .with_timeout(Duration::from_secs(5));

    let dir = runner.candidate_dir("cand_adv06");
    fs::create_dir_all(&dir).unwrap();
    let secret_file = dir.join("host_secret_fd.txt");
    fs::write(&secret_file, "TOP_SECRET_FD_TOKEN_987654").unwrap();

    // Open both a regular secret file FD and an O_DIRECTORY FD WITHOUT O_CLOEXEC
    // to prove pre-exec sanitization closes inherited descriptors >= 3.
    let secret_c = CString::new(secret_file.as_os_str().as_bytes()).unwrap();
    let dir_c = CString::new("/etc").unwrap();
    let (raw_secret_fd, raw_dir_fd) = unsafe {
        let f1 = libc::open(secret_c.as_ptr(), libc::O_RDONLY);
        let f2 = libc::open(dir_c.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY);
        assert!(f1 >= 3 && f2 >= 3);
        (f1, f2)
    };
    let _guard1 = unsafe { OwnedFd::from_raw_fd(raw_secret_fd) };
    let _guard2 = unsafe { OwnedFd::from_raw_fd(raw_dir_fd) };

    let script = dir.join("probe_fds.sh");
    write_executable(
        &script,
        &format!(
            "#!/bin/sh\ncat /dev/fd/{raw_secret_fd} 2>/dev/null || echo SECRET_FD_CLOSED\nls /dev/fd/{raw_dir_fd} >/dev/null 2>&1 && echo DIR_FD_LEAKED || echo DIR_FD_CLOSED\n"
        ),
    );

    let out = runner.execute_binary(&script, &[]).expect("Run ADV-06");
    assert!(
        !out.stdout.contains("TOP_SECRET_FD_TOKEN_987654"),
        "Candidate must NEVER read leaked secret FD: {out:?}"
    );
    assert!(
        !out.stdout.contains("DIR_FD_LEAKED"),
        "Candidate must NEVER inherit parent directory FD: {out:?}"
    );
    assert!(
        out.stdout.contains("SECRET_FD_CLOSED"),
        "Expected SECRET_FD_CLOSED; got out={out:?}"
    );
    assert!(
        out.stdout.contains("DIR_FD_CLOSED"),
        "Expected DIR_FD_CLOSED; got out={out:?}"
    );
}

/// ADV-08A: Simultaneous stdout + stderr continuous flood must respect independent
/// byte limits and terminate promptly without pipe deadlocks.
#[cfg(unix)]
#[test]
fn test_adversarial_adv08a_simultaneous_stdout_stderr_flood_bounded() {
    let run_id = format!("adv08a_{}", std::process::id());
    let runner = SandboxRunner::new(run_id)
        .with_enforcement_mode(EnforcementMode::Guarded)
        .with_max_output_bytes(512)
        .with_timeout(Duration::from_secs(10));

    let dir = runner.candidate_dir("cand_adv08a");
    fs::create_dir_all(&dir).unwrap();
    let script = dir.join("flood_both.sh");
    write_executable(
        &script,
        "#!/bin/sh\ni=0\nwhile [ $i -lt 5000 ]; do\n  echo \"STDOUT_LINE_0123456789ABCDEF\"\n  echo \"STDERR_LINE_0123456789ABCDEF\" >&2\n  i=$((i+1))\ndone\n",
    );

    let t0 = Instant::now();
    let out = runner.execute_binary(&script, &[]).expect("Run ADV-08A");
    let elapsed = t0.elapsed();

    assert!(
        !out.timed_out,
        "ADV-08A must terminate on stream overflow, not wall-clock timeout"
    );
    assert!(
        out.stdout.len() <= 512,
        "stdout exceeded 512 bytes: {}",
        out.stdout.len()
    );
    assert!(
        out.stderr.len() <= 512,
        "stderr exceeded 512 bytes: {}",
        out.stderr.len()
    );
    assert!(
        runner.last_stream_overflow().is_some(),
        "Stream overflow must be flagged in supervisor metadata"
    );
    assert!(
        elapsed < Duration::from_secs(5),
        "Overflow termination must not wait for 10s timeout (took {elapsed:?})"
    );
}

/// ADV-08B: Descendant holding stdout pipe open must NOT hang the supervisor
/// indefinitely; post-exit drain must finish within the 500ms drain window.
#[cfg(unix)]
#[test]
fn test_adversarial_adv08b_hung_pipe_holder_respects_drain_deadline() {
    let run_id = format!("adv08b_{}", std::process::id());
    let runner = SandboxRunner::new(run_id)
        .with_enforcement_mode(EnforcementMode::Guarded)
        .with_timeout(Duration::from_secs(3));

    let dir = runner.candidate_dir("cand_adv08b");
    fs::create_dir_all(&dir).unwrap();
    let script = dir.join("hung_pipe.sh");
    // Child exits cleanly at once, leaving background sleep holding stdout write FD open.
    write_executable(
        &script,
        "#!/bin/sh\n(sleep 10) &\necho child_exited\nexit 0\n",
    );

    let t0 = Instant::now();
    let out = runner.execute_binary(&script, &[]).expect("Run ADV-08B");
    let elapsed = t0.elapsed();

    assert!(
        out.stdout.contains("child_exited"),
        "Expected child_exited in stdout; got out={out:?}"
    );
    assert!(
        !out.timed_out,
        "Child exited 0 cleanly; only pipe drain should bound post-exit wait"
    );
    assert!(
        elapsed < Duration::from_secs(4),
        "Supervisor must enforce bounded 500ms drain instead of waiting 10s (took {elapsed:?})"
    );
}

/// FLT-06 & FLT-08: Concurrent sandbox execution isolation and fail-closed missing binary check.
#[cfg(unix)]
#[test]
fn test_fault_injection_concurrent_runs_and_missing_binary() {
    let missing_runner = SandboxRunner::new(format!("flt08_{}", std::process::id()))
        .with_enforcement_mode(EnforcementMode::Guarded);
    let missing_err = missing_runner.execute_binary(std::path::Path::new("/nonexistent/bin"), &[]);
    assert!(missing_err.is_err());

    let mut handles = Vec::new();
    for idx in 0..4 {
        handles.push(std::thread::spawn(move || {
            let run_id = format!("flt06_{}_{}", std::process::id(), idx);
            let runner = SandboxRunner::new(run_id)
                .with_enforcement_mode(EnforcementMode::Guarded)
                .with_timeout(Duration::from_secs(10));
            let dir = runner.candidate_dir("cand");
            fs::create_dir_all(&dir).unwrap();
            let script = dir.join("ok.sh");
            write_executable(&script, &format!("#!/bin/sh\necho worker_{idx}\n"));
            let out = runner.execute_binary(&script, &[]).expect("concurrent run");
            assert!(
                out.stdout.contains(&format!("worker_{idx}")),
                "Expected worker_{idx}; got out={out:?}"
            );
            runner.sandbox_base().to_path_buf()
        }));
    }

    for h in handles {
        let dir = h.join().expect("thread join");
        assert!(
            !dir.exists(),
            "Concurrent sandbox dir must be removed on drop"
        );
    }
}

/// AUD-07: Verify descriptors above 4096 (e.g. FD 5000) opened without CLOEXEC in parent
/// are swept cleanly before execve on macOS/Unix instead of being missed by hardcoded 4096 cap.
#[cfg(unix)]
#[test]
fn test_adversarial_aud07_high_fd_above_4096_sanitized() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::io::{FromRawFd, OwnedFd};

    let run_id = format!("aud07_highfd_{}", std::process::id());
    let runner = SandboxRunner::new(run_id)
        .with_enforcement_mode(EnforcementMode::Guarded)
        .with_timeout(Duration::from_secs(5));

    let dir = runner.candidate_dir("cand_aud07");
    fs::create_dir_all(&dir).unwrap();
    let secret_file = dir.join("high_fd_secret.txt");
    fs::write(&secret_file, "HIGH_FD_5000_SECRET_LEAK").unwrap();

    // Ensure current test process permits FD 5000.
    unsafe {
        let mut rl: libc::rlimit = std::mem::zeroed();
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut rl) == 0 && rl.rlim_cur < 5100 {
            let new_cur = rl.rlim_max.min(6000);
            if new_cur >= 5100 {
                rl.rlim_cur = new_cur;
                let _ = libc::setrlimit(libc::RLIMIT_NOFILE, &rl);
            }
        }
    }

    let secret_c = CString::new(secret_file.as_os_str().as_bytes()).unwrap();
    let base_fd = unsafe { libc::open(secret_c.as_ptr(), libc::O_RDONLY) };
    assert!(base_fd >= 3);
    let _base_guard = unsafe { OwnedFd::from_raw_fd(base_fd) };

    let high_fd = unsafe { libc::dup2(base_fd, 5000) };
    if high_fd == 5000 {
        let _high_guard = unsafe { OwnedFd::from_raw_fd(high_fd) };
        let script = dir.join("probe_high_fd.sh");
        write_executable(
            &script,
            "#!/bin/sh\ncat /dev/fd/5000 2>/dev/null || echo HIGH_FD_CLOSED\n",
        );
        let out = runner.execute_binary(&script, &[]).expect("Run AUD-07");
        assert!(
            !out.stdout.contains("HIGH_FD_5000_SECRET_LEAK"),
            "Candidate must NEVER read descriptor >= 4096: {out:?}"
        );
        assert!(
            out.stdout.contains("HIGH_FD_CLOSED"),
            "Expected HIGH_FD_CLOSED; got out={out:?}"
        );
    }
}

/// AUD-08: Verify cleanup_verified() truthfully reflects directory presence before vs after cleanup
/// and updates ExecutionEvidenceReport only after removal is verified.
#[cfg(unix)]
#[test]
fn test_adversarial_aud08_truthful_cleanup_reporting() {
    let run_id = format!("aud08_cleanup_{}", std::process::id());
    let runner = SandboxRunner::new(run_id)
        .with_enforcement_mode(EnforcementMode::Guarded)
        .with_timeout(Duration::from_secs(5));

    let dir = runner.candidate_dir("cand_aud08");
    fs::create_dir_all(&dir).unwrap();
    let script = dir.join("ok.sh");
    #[cfg(unix)]
    write_executable(&script, "#!/bin/sh\necho ok\n");

    let out = runner.execute_binary(&script, &[]).expect("Run ok");
    assert!(out.stdout.contains("ok"));

    // Mid-lifecycle report before Drop/cleanup_verified must report false because sandbox_base exists.
    let pre_cleanup = runner.last_evidence_report().expect("report present");
    assert!(runner.sandbox_base().exists());
    assert!(
        !pre_cleanup.cleanup.temp_dir_removed,
        "temp_dir_removed must NOT be reported true while sandbox_base still exists"
    );

    // Explicit verified cleanup removes sandbox_base and updates evidence report.
    let verified = runner.cleanup_verified().expect("cleanup_verified ok");
    assert!(verified.temp_dir_removed);
    assert!(!runner.sandbox_base().exists());

    let post_cleanup = runner
        .last_evidence_report()
        .expect("updated report present");
    assert!(post_cleanup.cleanup.temp_dir_removed);
}

/// AUD-08: Verify cleanup_verified() propagates filesystem teardown failures (never masking them)
/// and keeps `temp_dir_removed == false` until cleanup genuinely succeeds.
#[cfg(unix)]
#[test]
fn test_adversarial_aud08_cleanup_failure_propagated_until_resolved() {
    use std::os::unix::fs::PermissionsExt;

    if unsafe { libc::geteuid() == 0 } {
        // Root bypasses directory write permission bits on unlink.
        return;
    }

    let run_id = format!("aud08_fail_{}", std::process::id());
    let runner = SandboxRunner::new(run_id)
        .with_enforcement_mode(EnforcementMode::Guarded)
        .with_timeout(Duration::from_secs(5));

    let dir = runner.candidate_dir("cand_locked");
    fs::create_dir_all(&dir).unwrap();
    let script = dir.join("ok.sh");
    write_executable(&script, "#!/bin/sh\necho ok\n");
    let locked_sub = dir.join("locked_sub");
    fs::create_dir_all(&locked_sub).unwrap();
    fs::write(locked_sub.join("pinned.txt"), "keep").unwrap();

    let out = runner.execute_binary(&script, &[]).expect("Run ok");
    assert!(out.stdout.contains("ok"));

    // Make locked_sub read-only so remove_dir_all cannot unlink pinned.txt inside it.
    let mut ro = fs::metadata(&locked_sub).unwrap().permissions();
    ro.set_mode(0o555);
    fs::set_permissions(&locked_sub, ro).unwrap();

    let fail_res = runner.cleanup_verified();
    assert!(
        fail_res.is_err(),
        "cleanup_verified must propagate directory removal errors instead of masking them"
    );
    let mid_report = runner.last_evidence_report().expect("report present");
    assert!(
        !mid_report.cleanup.temp_dir_removed,
        "temp_dir_removed must stay false after failed cleanup"
    );

    // Restore write permission and verify cleanup_verified now succeeds.
    let mut rw = fs::metadata(&locked_sub).unwrap().permissions();
    rw.set_mode(0o755);
    fs::set_permissions(&locked_sub, rw).unwrap();

    let ok_res = runner
        .cleanup_verified()
        .expect("cleanup_verified must succeed once blocker is removed");
    assert!(ok_res.temp_dir_removed);
    assert!(!runner.sandbox_base().exists());
}

/// AUD-08: Verify SandboxRunner::last_stream_overflow() records overflow events and resets on
/// subsequent clean executions.
#[cfg(unix)]
#[test]
fn test_adversarial_aud08_overflow_state_recorded_and_reset() {
    let run_id = format!("aud08_overflow_{}", std::process::id());
    let runner = SandboxRunner::new(run_id)
        .with_enforcement_mode(EnforcementMode::Guarded)
        .with_max_output_bytes(4096)
        .with_timeout(Duration::from_secs(5));

    let dir = runner.candidate_dir("cand_ovf");
    fs::create_dir_all(&dir).unwrap();
    let flood = dir.join("flood.sh");
    write_executable(&flood, "#!/bin/sh\nyes AAAA 2>/dev/null\n");
    let clean = dir.join("clean.sh");
    write_executable(&clean, "#!/bin/sh\necho clean_ok\n");

    let _ = runner.execute_binary(&flood, &[]).expect("flood bounded");
    let overflow = runner.last_stream_overflow();
    assert!(
        overflow.is_some(),
        "Expected SandboxRunner::last_stream_overflow() to record truncated stream limit"
    );

    let ok_out = runner.execute_binary(&clean, &[]).expect("clean ok");
    assert!(ok_out.stdout.contains("clean_ok"));
    assert_eq!(
        runner.last_stream_overflow(),
        None,
        "Overflow latch must reset on subsequent bounded run"
    );
}

// =============================================================================
// Linux-only Kernel Enforcement Adversarial Tests (ADV-01..05, ADV-07, ADV-10)
// Executed only on Linux hosts with cgroup2 delegation and unprivileged userns.
// =============================================================================
#[cfg(target_os = "linux")]
#[test]
fn test_linux_strict_capability_probe_and_isolation_smoke() {
    let run_id = format!("linux_adv_smoke_{}", std::process::id());
    let caps = PlatformCapabilities::probe_host(&run_id);
    let require_strict = std::env::var("SYNTRA_REQUIRE_STRICT_SANDBOX")
        .ok()
        .as_deref()
        == Some("1");

    if let Err(err) = caps.verify_strict_admissibility() {
        assert!(
            !require_strict,
            "SYNTRA_REQUIRE_STRICT_SANDBOX=1 set, but host failed strict admissibility: {err}"
        );
        // Host lacks cgroup delegation or userns: Strict mode must refuse fail-closed.
        let runner = SandboxRunner::new(run_id);
        let dir = runner.candidate_dir("cand");
        fs::create_dir_all(&dir).unwrap();
        let script = dir.join("noop.sh");
        write_executable(&script, "#!/bin/sh\nexit 0\n");
        assert!(runner.execute_binary(&script, &[]).is_err());
        return;
    }

    // Capable Linux host with delegated cgroup v2 + unprivileged userns:
    // Verify full Strict mode execution, timeout killing, env stripping, truncation, and teardown.
    let runner = SandboxRunner::new(format!("{run_id}_ok"))
        .with_enforcement_mode(EnforcementMode::Strict)
        .with_timeout(Duration::from_secs(5));
    let dir = runner.candidate_dir("cand_ok");
    fs::create_dir_all(&dir).unwrap();
    let ok_script = dir.join("strict_ok.sh");
    let secret_var = "SYNTRA_STRICT_HOST_SECRET";
    std::env::set_var(secret_var, "strict_secret_sentinel_value");
    write_executable(
        &ok_script,
        &format!("#!/bin/sh\necho STRICT_OK\necho LEAK=${{{secret_var}}}\n"),
    );
    let out = runner
        .execute_binary(&ok_script, &[])
        .expect("Strict mode executes cleanly on capable Linux host");
    std::env::remove_var(secret_var);
    assert_eq!(out.exit_code, Some(0));
    assert!(out.stdout.contains("STRICT_OK"));
    assert!(
        !out.stdout.contains("strict_secret_sentinel_value"),
        "Strict mode leaked ambient host secret: {}",
        out.stdout
    );
    let report = runner
        .last_evidence_report()
        .expect("Strict evidence report must be recorded");
    assert_eq!(report.enforcement_mode, EnforcementMode::Strict);
    let cleanup = runner
        .cleanup_verified()
        .expect("Strict cleanup verification must succeed");
    assert_eq!(cleanup.cgroup_procs_empty, Some(true));
    assert_eq!(cleanup.cgroup_removed, Some(true));
    assert!(cleanup.temp_dir_removed);
    assert!(cleanup.surviving_pids.is_empty());

    // Strict timeout & runaway output bounding verification.
    let timeout_runner = SandboxRunner::new(format!("{run_id}_timeout"))
        .with_enforcement_mode(EnforcementMode::Strict)
        .with_timeout(Duration::from_secs(1))
        .with_max_output_bytes(256);
    let t_dir = timeout_runner.candidate_dir("cand_timeout");
    fs::create_dir_all(&t_dir).unwrap();
    let spin_script = t_dir.join("spin.sh");
    write_executable(
        &spin_script,
        "#!/bin/sh\nwhile true; do printf '0123456789abcdef'; done\n",
    );
    let t_out = timeout_runner
        .execute_binary(&spin_script, &[])
        .expect("Strict timeout run returns bounded ExecutionOutput");
    assert!(t_out.timed_out, "Infinite loop must time out under Strict");
    assert!(t_out.stdout.len() <= 256);
    let t_cleanup = timeout_runner
        .cleanup_verified()
        .expect("Strict timeout cleanup verification must succeed");
    assert_eq!(t_cleanup.cgroup_procs_empty, Some(true));
    assert_eq!(t_cleanup.cgroup_removed, Some(true));
    assert!(t_cleanup.surviving_pids.is_empty());
}

// =============================================================================
// Windows-only Guarded Job Object & Handle-List Smoke Test (AUD-05)
// Executed only on native Windows hosts.
// =============================================================================
#[cfg(target_os = "windows")]
#[test]
fn test_windows_guarded_job_teardown_and_strict_refusal() {
    let run_id = format!("win_adv_{}", std::process::id());
    let strict_runner = SandboxRunner::new(format!("{run_id}_strict"));
    let strict_dir = strict_runner.candidate_dir("cand");
    fs::create_dir_all(&strict_dir).unwrap();
    let noop = strict_dir.join("noop.bat");
    fs::write(&noop, "@echo off\r\necho NOOP\r\n").unwrap();
    assert!(
        strict_runner.execute_binary(&noop, &[]).is_err(),
        "Strict mode must refuse fail-closed on Windows"
    );

    let guarded_runner = SandboxRunner::new(format!("{run_id}_guarded"))
        .with_enforcement_mode(EnforcementMode::Guarded)
        .with_timeout(Duration::from_secs(5));
    let guarded_dir = guarded_runner.candidate_dir("cand");
    fs::create_dir_all(&guarded_dir).unwrap();
    let bat = guarded_dir.join("hello.bat");
    fs::write(&bat, "@echo off\r\necho WIN_OK\r\n").unwrap();
    let out = guarded_runner
        .execute_binary(&bat, &[])
        .expect("Guarded mode executes on Windows");
    assert!(out.stdout.contains("WIN_OK"));
    let report = guarded_runner
        .last_evidence_report()
        .expect("evidence report present");
    assert!(report.cleanup.surviving_pids.is_empty());
    let verified = guarded_runner.cleanup_verified().expect("cleanup ok");
    assert!(verified.temp_dir_removed);
    assert!(verified.surviving_pids.is_empty());
}
