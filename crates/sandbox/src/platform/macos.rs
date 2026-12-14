use crate::capabilities::{
    CapabilityEvidenceRecord, CapabilityVerificationStatus, CleanupVerification,
    PlatformCapabilities,
};
use crate::config::{EnforcementMode, SandboxConfig};
use crate::error::SandboxError;
use crate::security_checks::{
    ensure_private_sandbox_dir, validate_sandbox_binary_path, validate_sandbox_identifier,
};
use crate::traits::{ChildExitStatus, IsolatedChild, SandboxProvider};
use std::fs;
use std::os::unix::io::{FromRawFd, IntoRawFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// macOS platform provider implementing cooperative `Guarded` process supervision
/// and strict fail-closed refusal for `Strict` enforcement.
pub struct MacOsProvider {
    capabilities: PlatformCapabilities,
}

impl MacOsProvider {
    pub fn probe(execution_id: &str) -> Self {
        Self {
            capabilities: PlatformCapabilities::probe_host(execution_id),
        }
    }
}

impl SandboxProvider for MacOsProvider {
    fn name(&self) -> &'static str {
        "macos_guarded"
    }

    fn capabilities(&self) -> &PlatformCapabilities {
        &self.capabilities
    }

    fn spawn(
        &self,
        binary_path: &Path,
        args: &[String],
        config: &SandboxConfig,
    ) -> Result<Box<dyn IsolatedChild>, SandboxError> {
        validate_sandbox_identifier(&config.run_id).map_err(SandboxError::PlatformSetupFailure)?;
        let expected_base = ensure_private_sandbox_dir(&config.run_id)
            .map_err(SandboxError::PlatformSetupFailure)?;
        if config.sandbox_base != expected_base {
            return Err(SandboxError::PlatformSetupFailure(format!(
                "Sandbox base '{}' does not match the validated run directory '{}'",
                config.sandbox_base.display(),
                expected_base.display()
            )));
        }
        // Strict mode is unconditionally refused on native macOS before spawning any process.
        if config.enforcement_mode == EnforcementMode::Strict {
            self.capabilities.verify_strict_admissibility()?;
            return Err(SandboxError::StrictInvariantViolation {
                missing_invariant: "fs.mount_isolation".to_string(),
                platform_state: "Unsupported".to_string(),
                remediation_hint: "Native macOS cannot satisfy Strict zero-trust isolation."
                    .to_string(),
            });
        }

        validate_sandbox_binary_path(binary_path, &config.run_id)
            .map_err(SandboxError::PlatformSetupFailure)?;

        // Guarded mode requires an explicit developer warning banner documenting absent boundaries.
        eprintln!(
            "[WARNING: SECE Sandbox Running in Guarded Mode on macOS Darwin]\n\
             Host platform lacks kernel filesystem, network, memory-tree, and setsid()-immune process-tree isolation.\n\
             Running candidate with best-effort process-group termination, rlimits, FD sanitization, and monotonic timeout only.\n\
             Do NOT use Guarded mode for untrusted third-party candidates."
        );

        let parent_dir = binary_path.parent().unwrap_or(&config.sandbox_base);
        let max_open_fds = config.max_open_fds;
        let max_file_size = config.max_file_size_bytes;
        let cpu_secs = config.wall_clock_timeout.as_secs().max(1);

        // Query actual host RLIMIT_NOFILE so descriptors >= 4096 are also swept cleanly.
        let sweep_upper_bound: libc::c_int = unsafe {
            let mut rl: libc::rlimit = std::mem::zeroed();
            if libc::getrlimit(libc::RLIMIT_NOFILE, &mut rl) == 0 {
                (rl.rlim_cur.clamp(256, 65536)) as libc::c_int
            } else {
                16384
            }
        };

        let mut cmd = Command::new(binary_path);
        cmd.args(args);
        cmd.env_clear();

        let system_path =
            std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin:/usr/local/bin".to_string());
        cmd.env("PATH", system_path);
        cmd.env("TMPDIR", parent_dir);
        cmd.env("HOME", parent_dir);
        cmd.env("USER", "syntra_sandbox");
        cmd.env("LC_ALL", "C");
        for (k, v) in &config.env_vars {
            let upper = k.to_ascii_uppercase();
            if matches!(
                upper.as_str(),
                "PATH"
                    | "HOME"
                    | "TMPDIR"
                    | "TMP"
                    | "TEMP"
                    | "USER"
                    | "LOGNAME"
                    | "LC_ALL"
                    | "IFS"
                    | "ENV"
                    | "BASH_ENV"
            ) || upper.starts_with("LD_")
                || upper.starts_with("DYLD_")
            {
                continue;
            }
            cmd.env(k, v);
        }

        cmd.stdin(Stdio::null());
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        unsafe {
            cmd.pre_exec(move || {
                // Establish isolated session & detach any controlling terminal (blocks TIOCSTI).
                if libc::setsid() < 0 && libc::setpgid(0, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }

                // Prevent background terminal reads/writes from suspending child (RISK-03).
                let _ = libc::signal(libc::SIGTTOU, libc::SIG_IGN);
                let _ = libc::signal(libc::SIGTTIN, libc::SIG_IGN);

                // Ensure FD 0 is unequivocally /dev/null.
                let dev_null = libc::open(c"/dev/null".as_ptr(), libc::O_RDONLY);
                if dev_null >= 0 {
                    if dev_null != 0 {
                        let _ = libc::dup2(dev_null, 0);
                        libc::close(dev_null);
                    }
                } else {
                    return Err(std::io::Error::last_os_error());
                }

                // Mark all inherited descriptors >= 3 up to host NOFILE with FD_CLOEXEC without
                // breaking Rust stdlib's internal exec-error pipe prior to execve.
                set_cloexec_above_stdio(sweep_upper_bound);

                // Cooperative resource limits.
                let fsize = libc::rlimit {
                    rlim_cur: max_file_size,
                    rlim_max: max_file_size,
                };
                let _ = libc::setrlimit(libc::RLIMIT_FSIZE, &fsize);

                let cpu = libc::rlimit {
                    rlim_cur: cpu_secs + 1,
                    rlim_max: cpu_secs + 1,
                };
                let _ = libc::setrlimit(libc::RLIMIT_CPU, &cpu);

                let nofile = libc::rlimit {
                    rlim_cur: max_open_fds,
                    rlim_max: max_open_fds,
                };
                let _ = libc::setrlimit(libc::RLIMIT_NOFILE, &nofile);

                Ok(())
            });
        }

        let mut child = cmd.spawn().map_err(|e| {
            SandboxError::PlatformSetupFailure(format!(
                "Failed to spawn guarded binary '{}': {e}",
                binary_path.display()
            ))
        })?;

        let stdout_fd = child
            .stdout
            .take()
            .map(|s| unsafe { OwnedFd::from_raw_fd(s.into_raw_fd()) });
        let stderr_fd = child
            .stderr
            .take()
            .map(|s| unsafe { OwnedFd::from_raw_fd(s.into_raw_fd()) });

        let mut caps = self.capabilities.clone();
        caps.fd_sanitization.status = CapabilityVerificationStatus::ConfiguredUnverified;
        caps.fd_sanitization.configuration_result =
            "stdin -> /dev/null; setsid(); FD_CLOEXEC sweep on descriptors >= 3".to_string();
        caps.time_wall_clock_timeout.status = CapabilityVerificationStatus::ConfiguredUnverified;
        caps.time_wall_clock_timeout.configuration_result =
            format!("monotonic deadline {:?} active", config.wall_clock_timeout);

        let pid = child.id();
        Ok(Box::new(MacOsChild {
            child,
            pgid: pid,
            stdout_fd,
            stderr_fd,
            sandbox_base: config.sandbox_base.clone(),
            evidence: caps.all_records(),
            reaped: false,
            exit_status: None,
        }))
    }

    fn cleanup_run(&self, run_id: &str) -> Result<(), SandboxError> {
        validate_sandbox_identifier(run_id).map_err(SandboxError::PlatformSetupFailure)?;
        let base =
            ensure_private_sandbox_dir(run_id).map_err(SandboxError::PlatformSetupFailure)?;
        if base.exists() {
            fs::remove_dir_all(&base).map_err(|e| {
                SandboxError::TeardownFailure(format!(
                    "Failed to remove sandbox dir '{}': {e}",
                    base.display()
                ))
            })?;
        }
        Ok(())
    }
}

struct MacOsChild {
    child: Child,
    pgid: u32,
    stdout_fd: Option<OwnedFd>,
    stderr_fd: Option<OwnedFd>,
    sandbox_base: PathBuf,
    evidence: Vec<CapabilityEvidenceRecord>,
    reaped: bool,
    exit_status: Option<ChildExitStatus>,
}

impl IsolatedChild for MacOsChild {
    fn root_pid(&self) -> u32 {
        self.child.id()
    }

    fn try_wait(&mut self) -> Result<Option<ChildExitStatus>, SandboxError> {
        if self.reaped {
            return Ok(self.exit_status);
        }
        match self.child.try_wait() {
            Ok(Some(status)) => {
                self.reaped = true;
                let parsed = ChildExitStatus {
                    code: status.code(),
                    signal: status.signal(),
                };
                self.exit_status = Some(parsed);
                Ok(Some(parsed))
            }
            Ok(None) => Ok(None),
            Err(e) => Err(SandboxError::IoFailure(format!("try_wait failed: {e}"))),
        }
    }

    fn kill_tree(&mut self) -> Result<(), SandboxError> {
        let mut failures = Vec::new();
        let group_signal = unsafe { libc::kill(-(self.pgid as libc::pid_t), libc::SIGKILL) };
        if group_signal < 0 {
            let error = std::io::Error::last_os_error();
            match error.raw_os_error() {
                Some(libc::ESRCH) => {}
                // Darwin returns EPERM when only zombies remain in the group; accept that
                // only after verifying no live (non-zombie) member survives.
                Some(libc::EPERM) => match live_process_group_members(self.pgid) {
                    Ok(live) if live.is_empty() => {}
                    Ok(live) => failures.push(format!(
                        "kill(-pgid, SIGKILL) failed: {error}; live members: {live:?}"
                    )),
                    Err(probe) => failures.push(format!(
                        "kill(-pgid, SIGKILL) failed: {error}; membership probe failed: {probe}"
                    )),
                },
                _ => failures.push(format!("kill(-pgid, SIGKILL) failed: {error}")),
            }
        }

        if !self.reaped {
            match self.child.try_wait() {
                Ok(Some(status)) => {
                    self.reaped = true;
                    self.exit_status = Some(ChildExitStatus {
                        code: status.code(),
                        signal: status.signal(),
                    });
                }
                Ok(None) => {
                    if let Err(error) = self.child.kill() {
                        match self.child.try_wait() {
                            Ok(Some(status)) => {
                                self.reaped = true;
                                self.exit_status = Some(ChildExitStatus {
                                    code: status.code(),
                                    signal: status.signal(),
                                });
                            }
                            Ok(None) => {
                                failures.push(format!("direct child kill failed: {error}"));
                            }
                            Err(wait_error) => failures.push(format!(
                                "direct child kill failed: {error}; wait probe failed: {wait_error}"
                            )),
                        }
                    }
                }
                Err(_) => {}
            }

            if !self.reaped {
                let deadline = Instant::now() + Duration::from_secs(2);
                let mut last_wait_error = None;
                loop {
                    match self.child.try_wait() {
                        Ok(Some(status)) => {
                            self.reaped = true;
                            self.exit_status = Some(ChildExitStatus {
                                code: status.code(),
                                signal: status.signal(),
                            });
                            break;
                        }
                        Ok(None) if Instant::now() < deadline => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Ok(None) => {
                            failures.push(
                                "direct child did not exit within the 2-second cleanup bound"
                                    .to_string(),
                            );
                            break;
                        }
                        Err(error) if Instant::now() < deadline => {
                            last_wait_error = Some(error.to_string());
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(error) => {
                            failures.push(format!(
                                "direct child could not be reaped: {}; last wait error: {}",
                                error,
                                last_wait_error.unwrap_or_else(|| "none".to_string())
                            ));
                            break;
                        }
                    }
                }
            }
        }

        if failures.is_empty() {
            Ok(())
        } else {
            Err(SandboxError::TeardownFailure(failures.join("; ")))
        }
    }

    fn take_stdout_fd(&mut self) -> Option<OwnedFd> {
        self.stdout_fd.take()
    }

    fn take_stderr_fd(&mut self) -> Option<OwnedFd> {
        self.stderr_fd.take()
    }

    fn capability_evidence(&self) -> Vec<CapabilityEvidenceRecord> {
        self.evidence.clone()
    }

    fn verify_and_cleanup(&mut self) -> Result<CleanupVerification, SandboxError> {
        // Always signal the entire process group unconditionally so background
        // descendants cannot outlive a normal exit(0) of the root child.
        self.kill_tree()?;
        let group_deadline = Instant::now() + Duration::from_secs(1);
        loop {
            let result = unsafe { libc::kill(-(self.pgid as libc::pid_t), 0) };
            if result < 0 {
                let error = std::io::Error::last_os_error();
                if error.raw_os_error() == Some(libc::ESRCH) {
                    break;
                }
                if error.raw_os_error() == Some(libc::EPERM) {
                    // Zombie-only group (awaiting launchd reaping) reports EPERM on Darwin.
                    if live_process_group_members(self.pgid)?.is_empty() {
                        break;
                    }
                    if Instant::now() < group_deadline {
                        std::thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                }
                return Err(SandboxError::TeardownFailure(format!(
                    "Cannot verify macOS process group {} teardown: {error}",
                    self.pgid
                )));
            }
            if Instant::now() >= group_deadline {
                // Group still signalable at the deadline: accept only if every
                // remaining member is a zombie awaiting reaping by its new parent.
                if live_process_group_members(self.pgid)?.is_empty() {
                    break;
                }
                return Err(SandboxError::TeardownFailure(format!(
                    "macOS process group {} still exists after bounded cleanup",
                    self.pgid
                )));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(CleanupVerification {
            cgroup_procs_empty: None,
            cgroup_removed: None,
            temp_dir_removed: !self.sandbox_base.exists(),
            surviving_pids: Vec::new(),
        })
    }
}

/// Darwin's `kill(-pgid, sig)` reports `EPERM` (not `ESRCH`) when every remaining
/// member of the process group is an unreaped zombie (e.g. an orphaned descendant
/// awaiting reaping by launchd). This enumerates the group via `proc_listpgrppids`
/// and returns the PIDs of members that are still live (non-zombie).
///
/// Fails closed: if the member list may be truncated, or a member's state cannot be
/// read for any reason other than `ESRCH`, that member is reported as live.
fn live_process_group_members(pgid: u32) -> Result<Vec<u32>, SandboxError> {
    const MAX_PIDS: usize = 4096;
    let mut pids: Vec<libc::pid_t> = vec![0; MAX_PIDS];
    let buf_bytes = (MAX_PIDS * std::mem::size_of::<libc::pid_t>()) as libc::c_int;
    let count = unsafe {
        libc::proc_listpgrppids(
            pgid as libc::pid_t,
            pids.as_mut_ptr() as *mut libc::c_void,
            buf_bytes,
        )
    };
    if count < 0 {
        return Err(SandboxError::TeardownFailure(format!(
            "Cannot enumerate macOS process group {pgid}: {}",
            std::io::Error::last_os_error()
        )));
    }
    let count = count as usize;
    if count >= MAX_PIDS {
        return Err(SandboxError::TeardownFailure(format!(
            "macOS process group {pgid} member list may be truncated ({count} entries)"
        )));
    }

    let mut live = Vec::new();
    for &pid in pids.iter().take(count) {
        if pid <= 0 {
            continue;
        }
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let info_size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
        let ret = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTBSDINFO,
                0,
                &mut info as *mut libc::proc_bsdinfo as *mut libc::c_void,
                info_size,
            )
        };
        if ret == info_size {
            // PID reuse guard: only count members that still belong to this group.
            if info.pbi_pgid == pgid && info.pbi_status != libc::SZOMB {
                live.push(pid as u32);
            }
            continue;
        }
        let error = std::io::Error::last_os_error();
        if ret <= 0 && error.raw_os_error() == Some(libc::ESRCH) {
            // Already fully gone between enumeration and inspection.
            continue;
        }
        // Unknown state: fail closed and treat as live.
        live.push(pid as u32);
    }
    Ok(live)
}

/// Marks all open descriptors >= 3 with `FD_CLOEXEC` using async-signal-safe syscalls.
/// Enumerates active descriptors via stack-allocated `PROC_PIDLISTFDS` (`proc_pidinfo`) in O(#open FDs)
/// so sparse high descriptors (e.g. FD 5000+) are caught in a single syscall without scanning
/// 65,536 FDs sequentially; falls back to bounded `3..upper_bound` if the table fills.
unsafe fn set_cloexec_above_stdio(upper_bound: libc::c_int) {
    const MAX_STACK_FDS: usize = 1024;
    let mut fd_buf: [libc::proc_fdinfo; MAX_STACK_FDS] = [libc::proc_fdinfo {
        proc_fd: 0,
        proc_fdtype: 0,
    }; MAX_STACK_FDS];
    let buf_bytes = std::mem::size_of_val(&fd_buf) as libc::c_int;
    let ret = libc::proc_pidinfo(
        libc::getpid(),
        libc::PROC_PIDLISTFDS,
        0,
        fd_buf.as_mut_ptr() as *mut libc::c_void,
        buf_bytes,
    );
    if ret > 0 && ret < buf_bytes {
        let count = (ret as usize) / std::mem::size_of::<libc::proc_fdinfo>();
        for info in &fd_buf[..count] {
            let fd = info.proc_fd;
            if fd >= 3 {
                let flags = libc::fcntl(fd, libc::F_GETFD);
                if flags >= 0 {
                    let _ = libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
                }
            }
        }
        return;
    }

    for fd in 3..upper_bound {
        let flags = libc::fcntl(fd, libc::F_GETFD);
        if flags >= 0 {
            let _ = libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
        }
    }
}

#[cfg(test)]
mod teardown_tests {
    use super::*;
    use std::os::unix::process::CommandExt;

    #[test]
    fn process_group_cleanup_kills_and_reaps_guarded_child() {
        let mut command = Command::new("/bin/sleep");
        command.arg("30").process_group(0);
        let child = command.spawn().expect("spawn bounded teardown fixture");
        let pgid = child.id();
        let mut isolated = MacOsChild {
            child,
            pgid,
            stdout_fd: None,
            stderr_fd: None,
            sandbox_base: std::env::temp_dir().join(format!(
                "syntra_macos_teardown_nonexistent_{}_{}",
                std::process::id(),
                pgid
            )),
            evidence: Vec::new(),
            reaped: false,
            exit_status: None,
        };

        let cleanup = isolated
            .verify_and_cleanup()
            .expect("process-group cleanup must be verified");
        assert!(cleanup.surviving_pids.is_empty());
        assert!(isolated.reaped, "direct child must be reaped");
    }

    #[test]
    fn repeated_macos_child_teardown_leaves_no_surviving_process_group_members() {
        for iteration in 0..10 {
            let mut command = Command::new("/bin/sleep");
            command.arg("30").process_group(0);
            let child = command.spawn().expect("spawn macOS stress teardown child");
            let pgid = child.id();
            let mut isolated = MacOsChild {
                child,
                pgid,
                stdout_fd: None,
                stderr_fd: None,
                sandbox_base: std::env::temp_dir().join(format!(
                    "syntra_macos_stress_nonexistent_{}_{}_{}",
                    std::process::id(),
                    iteration,
                    pgid
                )),
                evidence: Vec::new(),
                reaped: false,
                exit_status: None,
            };

            if iteration % 2 == 0 {
                isolated
                    .kill_tree()
                    .expect("explicit kill_tree must terminate child process group");
            }
            let cleanup = isolated
                .verify_and_cleanup()
                .expect("stress verify_and_cleanup must succeed");
            assert!(
                cleanup.surviving_pids.is_empty(),
                "iteration {iteration} left surviving pids: {:?}",
                cleanup.surviving_pids
            );
            assert!(isolated.reaped, "iteration {iteration} must reap child");
            let probe = unsafe { libc::kill(-(pgid as libc::pid_t), 0) };
            assert_eq!(probe, -1, "process group {pgid} must not still exist");
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::ESRCH)
            );
        }
    }
}
