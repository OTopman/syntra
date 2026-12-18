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
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::{FromRawFd, IntoRawFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Linux Tier 1 provider delegating candidate isolation to the sterile
/// `syntra-sandbox-supervisor` process (Deliverables 08B & 08C).
pub struct LinuxProvider {
    capabilities: PlatformCapabilities,
}

impl LinuxProvider {
    pub fn probe(execution_id: &str) -> Self {
        Self {
            capabilities: PlatformCapabilities::probe_host(execution_id),
        }
    }
}

impl SandboxProvider for LinuxProvider {
    fn name(&self) -> &'static str {
        "linux_two_tier_cgroup_ns"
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
                "Sandbox base '{}' does not match the private run directory '{}'",
                config.sandbox_base.display(),
                expected_base.display()
            )));
        }
        validate_sandbox_binary_path(binary_path, &config.run_id)
            .map_err(SandboxError::PlatformSetupFailure)?;

        if config.enforcement_mode == EnforcementMode::Strict {
            self.capabilities.verify_strict_admissibility()?;
        } else {
            eprintln!(
                "[SECE Sandbox Running in Guarded Mode on Linux]\n\
                 Proceeding with best-effort isolation without failing on missing strict prerequisites."
            );
            if self.capabilities.verify_strict_admissibility().is_err() {
                return spawn_linux_guarded_child(binary_path, args, config, &self.capabilities);
            }
        }

        let supervisor_bin = locate_tier1_supervisor()?;
        static TIER1_RUN_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let run_seq = TIER1_RUN_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let run_nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let spec_path = config.sandbox_base.join(format!(
            "tier1_spec_{}_{run_nonce}_{run_seq}.txt",
            std::process::id()
        ));
        let evidence_out_path = config.sandbox_base.join(format!(
            "tier1_evidence_{}_{run_nonce}_{run_seq}.txt",
            std::process::id()
        ));
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&evidence_out_path)
            .and_then(|file| file.sync_all())
            .map_err(|e| {
                SandboxError::PlatformSetupFailure(format!(
                    "Create private evidence file failed: {e}"
                ))
            })?;
        if let Err(error) =
            write_supervisor_spec(&spec_path, binary_path, args, config, &evidence_out_path)
        {
            let cleanup = fs::remove_file(&evidence_out_path);
            let details = match cleanup {
                Ok(()) => error.to_string(),
                Err(cleanup_error) if cleanup_error.kind() == std::io::ErrorKind::NotFound => {
                    error.to_string()
                }
                Err(cleanup_error) => {
                    format!("{error}; evidence cleanup also failed: {cleanup_error}")
                }
            };
            return Err(SandboxError::PlatformSetupFailure(details));
        }

        // Spawn sterile Tier 1 supervisor process via execve (drops all Tier 0 CoW heap pages).
        let mut cmd = Command::new(&supervisor_bin);
        cmd.arg("--spec").arg(&spec_path);
        cmd.env_clear();
        cmd.env("LC_ALL", "C");
        let Some(temp_root) = config.sandbox_base.parent().and_then(Path::parent) else {
            let _ = fs::remove_file(&spec_path);
            let _ = fs::remove_file(&evidence_out_path);
            return Err(SandboxError::PlatformSetupFailure(
                "Sandbox base has no validated temporary root".to_string(),
            ));
        };
        cmd.env("TMPDIR", temp_root);
        cmd.stdin(Stdio::piped());
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        unsafe {
            cmd.pre_exec(|| {
                // Tier 1 dies immediately if Tier 0 terminates (Finding 1 Layer 1 & Layer 3).
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }

        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(error) => {
                let mut details = format!(
                    "Failed to spawn sterile Tier 1 supervisor '{}': {error}",
                    supervisor_bin.display()
                );
                for path in [&spec_path, &evidence_out_path] {
                    if let Err(cleanup_error) = fs::remove_file(path) {
                        if cleanup_error.kind() != std::io::ErrorKind::NotFound {
                            details.push_str(&format!(
                                "; cleanup of '{}' failed: {cleanup_error}",
                                path.display()
                            ));
                        }
                    }
                }
                return Err(SandboxError::PlatformSetupFailure(details));
            }
        };

        let ctrl_stdin = child.stdin.take();
        let stdout_fd = child
            .stdout
            .take()
            .map(|s| unsafe { OwnedFd::from_raw_fd(s.into_raw_fd()) });
        let stderr_fd = child
            .stderr
            .take()
            .map(|s| unsafe { OwnedFd::from_raw_fd(s.into_raw_fd()) });

        let cgroup_leaf = format!(
            "{}_{}_{run_nonce}_{run_seq}",
            config.run_id,
            std::process::id()
        );
        let cgroup_dir = resolve_cgroup_run_dir(&cgroup_leaf);

        Ok(Box::new(LinuxTier1Handle {
            tier1_child: child,
            _ctrl_stdin: ctrl_stdin,
            stdout_fd,
            stderr_fd,
            cgroup_dir,
            spec_path,
            evidence_out_path,
            sandbox_base: config.sandbox_base.clone(),
            config: config.clone(),
            base_caps: self.capabilities.clone(),
            reaped: false,
            exit_status: None,
        }))
    }

    fn cleanup_run(&self, run_id: &str) -> Result<(), SandboxError> {
        validate_sandbox_identifier(run_id).map_err(SandboxError::PlatformSetupFailure)?;
        let cgroup_dir = resolve_cgroup_run_dir(run_id);
        if cgroup_dir.exists() {
            kill_cgroup_tree(&cgroup_dir)?;
            fs::remove_dir(&cgroup_dir).map_err(|e| {
                SandboxError::TeardownFailure(format!(
                    "Failed to remove cgroup '{}': {e}",
                    cgroup_dir.display()
                ))
            })?;
        }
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

struct LinuxTier1Handle {
    tier1_child: Child,
    // Closing this pipe triggers immediate Tier 1 teardown if Tier 0 drops abnormally.
    _ctrl_stdin: Option<std::process::ChildStdin>,
    stdout_fd: Option<OwnedFd>,
    stderr_fd: Option<OwnedFd>,
    cgroup_dir: PathBuf,
    spec_path: PathBuf,
    evidence_out_path: PathBuf,
    sandbox_base: PathBuf,
    config: SandboxConfig,
    base_caps: PlatformCapabilities,
    reaped: bool,
    exit_status: Option<ChildExitStatus>,
}

impl Drop for LinuxTier1Handle {
    fn drop(&mut self) {
        self._ctrl_stdin.take();
        if !self.reaped {
            let _ = self.kill_tree();
        }
        let _ = fs::remove_file(&self.spec_path);
        let _ = fs::remove_file(&self.evidence_out_path);
    }
}

impl IsolatedChild for LinuxTier1Handle {
    fn root_pid(&self) -> u32 {
        self.tier1_child.id()
    }

    fn try_wait(&mut self) -> Result<Option<ChildExitStatus>, SandboxError> {
        if self.reaped {
            return Ok(self.exit_status);
        }
        match self.tier1_child.try_wait() {
            Ok(Some(status)) => {
                self.reaped = true;
                let mut parsed = ChildExitStatus {
                    code: status.code(),
                    signal: status.signal(),
                };
                if let Ok(ev) = fs::read_to_string(&self.evidence_out_path) {
                    for line in ev.lines() {
                        if let Some(sig_str) = line.strip_prefix("candidate_exit_signal=") {
                            if let Ok(sig) = sig_str.trim().parse::<i32>() {
                                parsed = ChildExitStatus {
                                    code: None,
                                    signal: Some(sig),
                                };
                                break;
                            }
                        } else if let Some(code_str) = line.strip_prefix("candidate_exit_code=") {
                            if let Ok(code) = code_str.trim().parse::<i32>() {
                                parsed = ChildExitStatus {
                                    code: Some(code),
                                    signal: None,
                                };
                            }
                        }
                    }
                }
                self.exit_status = Some(parsed);
                Ok(Some(parsed))
            }
            Ok(None) => Ok(None),
            Err(e) => Err(SandboxError::IoFailure(format!(
                "Tier 1 try_wait failed: {e}"
            ))),
        }
    }

    fn kill_tree(&mut self) -> Result<(), SandboxError> {
        let mut kill_err = None;
        if self.cgroup_dir.exists() {
            if let Err(e) = kill_cgroup_tree(&self.cgroup_dir) {
                kill_err = Some(e);
            }
        }
        if !self.reaped {
            let _ = self.tier1_child.kill();
            let wait_deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
            while std::time::Instant::now() < wait_deadline {
                match self.tier1_child.try_wait() {
                    Ok(Some(status)) => {
                        self.reaped = true;
                        self.exit_status = Some(ChildExitStatus {
                            code: status.code(),
                            signal: status.signal(),
                        });
                        break;
                    }
                    Ok(None) => std::thread::sleep(std::time::Duration::from_millis(5)),
                    Err(_) => break,
                }
            }
        }
        if !self.reaped {
            return Err(SandboxError::TeardownFailure(
                "Tier 1 supervisor process remained unreaped after SIGKILL".to_string(),
            ));
        }
        if let Some(err) = kill_err {
            return Err(err);
        }
        Ok(())
    }

    fn take_stdout_fd(&mut self) -> Option<OwnedFd> {
        self.stdout_fd.take()
    }

    fn take_stderr_fd(&mut self) -> Option<OwnedFd> {
        self.stderr_fd.take()
    }

    fn post_run_telemetry(&mut self) -> Option<SandboxError> {
        // AUD-04: Distinguish Tier 1/PID 1/Tier 2 infrastructure setup failures from candidate exit codes.
        if let Ok(raw) = fs::read_to_string(&self.evidence_out_path) {
            for line in raw.lines() {
                if let Some(msg) = line.strip_prefix("setup_error=") {
                    if msg.starts_with("netlink:") {
                        return Some(SandboxError::NetworkBoundaryCompromised(msg.to_string()));
                    }
                    return Some(SandboxError::PlatformSetupFailure(msg.to_string()));
                }
            }
        }

        let events_path = self.cgroup_dir.join("memory.events");
        if let Ok(content) = fs::read_to_string(&events_path) {
            let mut oom_count: u64 = 0;
            for line in content.lines() {
                let mut parts = line.split_whitespace();
                if let (Some(k), Some(v)) = (parts.next(), parts.next()) {
                    if matches!(k, "oom" | "oom_kill" | "oom_group_kill") {
                        oom_count += v.parse::<u64>().unwrap_or(0);
                    }
                }
            }
            if oom_count > 0 {
                let observed = fs::read_to_string(self.cgroup_dir.join("memory.peak"))
                    .ok()
                    .and_then(|s| s.trim().parse::<usize>().ok());
                return Some(SandboxError::MemoryExceeded {
                    ceiling_bytes: self.config.memory_allocation_ceiling_bytes,
                    observed_bytes: observed,
                    evidence: content.replace('\n', "; "),
                });
            }
        }
        None
    }

    fn capability_evidence(&self) -> Vec<CapabilityEvidenceRecord> {
        let mut caps = self.base_caps.clone();
        let mut setup_err: Option<String> = None;
        let mut seccomp_verified = false;
        if let Ok(raw) = fs::read_to_string(&self.evidence_out_path) {
            for line in raw.lines() {
                if let Some((k, v)) = line.split_once('=') {
                    match k {
                        "setup_error" => {
                            setup_err = Some(v.to_string());
                        }
                        "mem_cgroup_evidence" => {
                            caps.mem_cgroup_accounting.status =
                                CapabilityVerificationStatus::EnforcedAndVerified;
                            caps.mem_cgroup_accounting.configuration_result = v.to_string();
                            caps.mem_cgroup_accounting
                                .kernel_observed_enforcement_evidence =
                                format!("cgroup={}; {v}", self.cgroup_dir.display());
                            caps.mem_cgroup_accounting
                                .independent_adversarial_verification =
                                "runtime read-back verified before clone3".to_string();
                            caps.mem_swap_elimination.status =
                                CapabilityVerificationStatus::EnforcedAndVerified;
                            caps.mem_swap_elimination.configuration_result =
                                "memory.swap.max=0".to_string();
                            caps.mem_swap_elimination
                                .kernel_observed_enforcement_evidence =
                                format!("cgroup={}", self.cgroup_dir.display());
                        }
                        "net_audit_evidence" => {
                            caps.net_egress_isolation.status =
                                CapabilityVerificationStatus::EnforcedAndVerified;
                            caps.net_egress_isolation.configuration_result =
                                "CLONE_NEWNET unshared".to_string();
                            caps.net_egress_isolation
                                .kernel_observed_enforcement_evidence = v.to_string();
                            caps.net_egress_isolation
                                .independent_adversarial_verification =
                                "RTM_GETLINK + RTM_GETROUTE verified".to_string();
                        }
                        "fs_pivot_evidence" => {
                            caps.fs_mount_isolation.status =
                                CapabilityVerificationStatus::EnforcedAndVerified;
                            caps.fs_mount_isolation.configuration_result =
                                "allowlist pivot_root + RO / + RO /proc/sys + bounded /tmp"
                                    .to_string();
                            caps.fs_mount_isolation.kernel_observed_enforcement_evidence =
                                v.to_string();
                            caps.fs_mount_isolation.independent_adversarial_verification =
                                "/proc/self/mountinfo verified".to_string();
                        }
                        "seccomp" if v == "verified" => {
                            seccomp_verified = true;
                            caps.seccomp_syscall_filtering.status =
                                CapabilityVerificationStatus::EnforcedAndVerified;
                            caps.seccomp_syscall_filtering.configuration_result =
                                "PR_SET_NO_NEW_PRIVS + Seccomp-BPF filter".to_string();
                            caps.seccomp_syscall_filtering
                                .kernel_observed_enforcement_evidence =
                                "exec_err_pipe closed atomically at execve".to_string();
                        }
                        "seccomp" if v == "unavailable" => {
                            caps.seccomp_syscall_filtering.status =
                                CapabilityVerificationStatus::VerificationFailed;
                            caps.seccomp_syscall_filtering.failure_reason = Some(
                                "Seccomp-BPF filter installation failed; Guarded execution continued without syscall filtering".to_string(),
                            );
                        }
                        "fd_sanitized" if v == "verified" => {
                            caps.fd_sanitization.status =
                                CapabilityVerificationStatus::EnforcedAndVerified;
                            caps.fd_sanitization.configuration_result =
                                "setsid + /dev/null stdin + close_range/proc-fd sweep".to_string();
                        }
                        _ => {}
                    }
                }
            }
        }
        if let Some(err) = setup_err {
            if err.starts_with("cgroup:") {
                caps.mem_cgroup_accounting.status =
                    CapabilityVerificationStatus::VerificationFailed;
                caps.mem_cgroup_accounting.failure_reason = Some(err.clone());
                caps.mem_swap_elimination.status = CapabilityVerificationStatus::VerificationFailed;
                caps.mem_swap_elimination.failure_reason = Some(err.clone());
            } else if err.starts_with("rootfs:") {
                caps.fs_mount_isolation.status = CapabilityVerificationStatus::VerificationFailed;
                caps.fs_mount_isolation.failure_reason = Some(err.clone());
            } else if err.starts_with("netlink:") {
                caps.net_egress_isolation.status = CapabilityVerificationStatus::VerificationFailed;
                caps.net_egress_isolation.failure_reason = Some(err.clone());
            } else if err.starts_with("tier2:") && !seccomp_verified {
                caps.seccomp_syscall_filtering.status =
                    CapabilityVerificationStatus::VerificationFailed;
                caps.seccomp_syscall_filtering.failure_reason = Some(format!(
                    "Tier 2 setup failed before verified seccomp evidence was received: {err}"
                ));
            }
        }
        caps.all_records()
    }

    fn verify_and_cleanup(&mut self) -> Result<CleanupVerification, SandboxError> {
        let mut surviving = Vec::new();
        if self.cgroup_dir.exists() {
            kill_cgroup_tree(&self.cgroup_dir)?;
            if let Ok(procs) = fs::read_to_string(self.cgroup_dir.join("cgroup.procs")) {
                for line in procs.lines() {
                    if let Ok(pid) = line.trim().parse::<u32>() {
                        surviving.push(pid);
                    }
                }
            }
            if !surviving.is_empty() {
                return Err(SandboxError::TeardownFailure(format!(
                    "Sandbox cgroup '{}' still contains surviving PIDs: {surviving:?}",
                    self.cgroup_dir.display()
                )));
            }
            if let Err(e) = fs::remove_dir(&self.cgroup_dir) {
                return Err(SandboxError::TeardownFailure(format!(
                    "Failed to remove sandbox cgroup '{}': {e}",
                    self.cgroup_dir.display()
                )));
            }
        }

        if !self.reaped {
            let _ = self.tier1_child.kill();
            let wait_deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
            while std::time::Instant::now() < wait_deadline {
                match self.tier1_child.try_wait() {
                    Ok(Some(_)) => {
                        self.reaped = true;
                        break;
                    }
                    Ok(None) => std::thread::sleep(std::time::Duration::from_millis(5)),
                    Err(e) => {
                        return Err(SandboxError::TeardownFailure(format!(
                            "Failed reaping Tier 1 supervisor: {e}"
                        )));
                    }
                }
            }
            if !self.reaped {
                return Err(SandboxError::TeardownFailure(
                    "Tier 1 supervisor process remained unreaped during teardown".to_string(),
                ));
            }
        }
        let _ = fs::remove_file(&self.spec_path);
        let _ = fs::remove_file(&self.evidence_out_path);

        Ok(CleanupVerification {
            cgroup_procs_empty: Some(surviving.is_empty()),
            cgroup_removed: Some(!self.cgroup_dir.exists()),
            temp_dir_removed: !self.sandbox_base.exists(),
            surviving_pids: surviving,
        })
    }
}

fn spawn_linux_guarded_child(
    binary_path: &Path,
    args: &[String],
    config: &SandboxConfig,
    base_caps: &PlatformCapabilities,
) -> Result<Box<dyn IsolatedChild>, SandboxError> {
    let parent_dir = binary_path.parent().unwrap_or(&config.sandbox_base);
    let max_open_fds = config.max_open_fds;
    let max_file_size = config.max_file_size_bytes;
    let cpu_secs = config.wall_clock_timeout.as_secs().max(1);

    let sweep_upper_bound: libc::c_int = unsafe {
        let mut rl: libc::rlimit = std::mem::zeroed();
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut rl) == 0 {
            rl.rlim_cur.clamp(256, 65536) as libc::c_int
        } else {
            16384
        }
    };

    let mut cmd = Command::new(binary_path);
    cmd.current_dir(parent_dir);
    cmd.args(args);
    cmd.env_clear();

    cmd.env("PATH", "/usr/bin:/bin");
    cmd.env("TMPDIR", parent_dir);
    cmd.env("HOME", parent_dir);
    cmd.env("USER", "syntra_sandbox");
    cmd.env("LC_ALL", "C");
    for (k, v) in &config.env_vars {
        if crate::security_checks::is_blocked_sandbox_env_key(k) {
            continue;
        }
        cmd.env(k, v);
    }

    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());

    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::setsid() < 0 && libc::setpgid(0, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }

            let _ = libc::signal(libc::SIGTTOU, libc::SIG_IGN);
            let _ = libc::signal(libc::SIGTTIN, libc::SIG_IGN);

            let dev_null = libc::open(c"/dev/null".as_ptr(), libc::O_RDONLY);
            if dev_null >= 0 {
                if dev_null != 0 {
                    let _ = libc::dup2(dev_null, 0);
                    libc::close(dev_null);
                }
            } else {
                return Err(std::io::Error::last_os_error());
            }

            const CLOSE_RANGE_CLOEXEC: libc::c_uint = 1 << 2;
            let cr_rc = libc::syscall(
                libc::SYS_close_range,
                3 as libc::c_uint,
                libc::c_uint::MAX,
                CLOSE_RANGE_CLOEXEC,
            );
            if cr_rc != 0 {
                for fd in 3..sweep_upper_bound {
                    let flags = libc::fcntl(fd, libc::F_GETFD);
                    if flags >= 0 {
                        let _ = libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
                    }
                }
            }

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

    let mut caps = base_caps.clone();
    caps.fd_sanitization.status = CapabilityVerificationStatus::ConfiguredUnverified;
    caps.fd_sanitization.configuration_result =
        "stdin -> /dev/null; setsid(); FD_CLOEXEC sweep on descriptors >= 3".to_string();
    caps.time_wall_clock_timeout.status = CapabilityVerificationStatus::ConfiguredUnverified;
    caps.time_wall_clock_timeout.configuration_result =
        format!("monotonic deadline {:?} active", config.wall_clock_timeout);

    let pid = child.id();
    Ok(Box::new(LinuxGuardedChild {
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

struct LinuxGuardedChild {
    child: Child,
    pgid: u32,
    stdout_fd: Option<OwnedFd>,
    stderr_fd: Option<OwnedFd>,
    sandbox_base: PathBuf,
    evidence: Vec<CapabilityEvidenceRecord>,
    reaped: bool,
    exit_status: Option<ChildExitStatus>,
}

impl Drop for LinuxGuardedChild {
    fn drop(&mut self) {
        if !self.reaped {
            unsafe {
                let _ = libc::kill(-(self.pgid as libc::pid_t), libc::SIGKILL);
            }
            let _ = self.child.kill();
            let _ = self.child.wait();
            self.reaped = true;
        }
    }
}

impl IsolatedChild for LinuxGuardedChild {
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
            if error.raw_os_error() != Some(libc::ESRCH) {
                failures.push(format!("kill(-pgid, SIGKILL) failed: {error}"));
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
                                "direct child could not be reaped: {error}; last wait error: {}",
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
        self.kill_tree()?;
        let group_deadline = Instant::now() + Duration::from_secs(1);
        loop {
            let result = unsafe { libc::kill(-(self.pgid as libc::pid_t), 0) };
            if result < 0 {
                let error = std::io::Error::last_os_error();
                if error.raw_os_error() == Some(libc::ESRCH) {
                    break;
                }
                return Err(SandboxError::TeardownFailure(format!(
                    "Cannot verify Linux process group {} teardown: {error}",
                    self.pgid
                )));
            }
            if Instant::now() >= group_deadline {
                return Err(SandboxError::TeardownFailure(format!(
                    "Linux process group {} still exists after bounded cleanup",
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

fn locate_tier1_supervisor() -> Result<PathBuf, SandboxError> {
    if let Some(path) = option_env!("CARGO_BIN_EXE_syntra-sandbox-supervisor") {
        let candidate = Path::new(path);
        if candidate.is_file() {
            return Ok(candidate.to_path_buf());
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors().skip(1).take(8) {
            let candidate = ancestor.join("syntra-sandbox-supervisor");
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    Err(SandboxError::PlatformSetupFailure(
        "Sterile Tier 1 binary 'syntra-sandbox-supervisor' not found next to executable"
            .to_string(),
    ))
}

fn resolve_cgroup_run_dir(run_id: &str) -> PathBuf {
    let root = Path::new("/sys/fs/cgroup");
    if let Ok(self_cg) = fs::read_to_string("/proc/self/cgroup") {
        for line in self_cg.lines() {
            if let Some(rel) = line.strip_prefix("0::") {
                let parent = root.join(rel.trim_start_matches('/'));
                if parent.is_dir() {
                    return parent.join(format!("syntra_sece_{run_id}"));
                }
            }
        }
    }
    root.join("syntra_sandbox").join(run_id)
}

fn kill_cgroup_tree(cgroup_dir: &Path) -> Result<(), SandboxError> {
    let kill_file = cgroup_dir.join("cgroup.kill");
    if kill_file.exists() {
        fs::write(&kill_file, "1").map_err(|e| {
            SandboxError::TeardownFailure(format!("Failed writing cgroup.kill: {e}"))
        })?;
        return wait_cgroup_empty(cgroup_dir);
    }
    // Fallback freeze + iterative SIGKILL loop for pre-5.14 kernels.
    let freeze_file = cgroup_dir.join("cgroup.freeze");
    if freeze_file.exists() {
        fs::write(&freeze_file, "1").map_err(|e| {
            SandboxError::TeardownFailure(format!("Failed freezing cgroup before cleanup: {e}"))
        })?;
    }
    let kill_result = (|| -> Result<(), SandboxError> {
        for _ in 0..8 {
            let procs = fs::read_to_string(cgroup_dir.join("cgroup.procs")).map_err(|e| {
                SandboxError::TeardownFailure(format!("Failed reading cgroup.procs: {e}"))
            })?;
            let pids: Vec<libc::pid_t> = procs
                .lines()
                .map(|line| {
                    line.trim().parse::<libc::pid_t>().map_err(|e| {
                        SandboxError::TeardownFailure(format!(
                            "Invalid PID in cgroup.procs during cleanup: {e}"
                        ))
                    })
                })
                .collect::<Result<_, _>>()?;
            if pids.is_empty() {
                return Ok(());
            }
            for pid in pids {
                if unsafe { libc::kill(pid, libc::SIGKILL) } < 0 {
                    let error = std::io::Error::last_os_error();
                    if error.raw_os_error() != Some(libc::ESRCH) {
                        return Err(SandboxError::TeardownFailure(format!(
                            "Failed to kill cgroup process {pid}: {error}"
                        )));
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        wait_cgroup_empty(cgroup_dir)
    })();
    let unfreeze_result = if freeze_file.exists() {
        fs::write(&freeze_file, "0").map_err(|e| {
            SandboxError::TeardownFailure(format!("Failed unfreezing cgroup after cleanup: {e}"))
        })
    } else {
        Ok(())
    };
    match (kill_result, unfreeze_result) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error),
        (Err(kill), Err(unfreeze)) => {
            Err(SandboxError::TeardownFailure(format!("{kill}; {unfreeze}")))
        }
    }
}

fn wait_cgroup_empty(cgroup_dir: &Path) -> Result<(), SandboxError> {
    let procs_path = cgroup_dir.join("cgroup.procs");
    for _ in 0..8 {
        let procs = fs::read_to_string(&procs_path).map_err(|e| {
            SandboxError::TeardownFailure(format!("Failed verifying cgroup.procs: {e}"))
        })?;
        if procs.lines().all(|line| line.trim().is_empty()) {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    Err(SandboxError::TeardownFailure(format!(
        "Cgroup '{}' still contains processes after bounded cleanup",
        cgroup_dir.display()
    )))
}

fn write_supervisor_spec(
    spec_path: &Path,
    binary_path: &Path,
    args: &[String],
    config: &SandboxConfig,
    evidence_out: &Path,
) -> Result<(), SandboxError> {
    const MAX_SPEC_BYTES: usize = 1024 * 1024;
    validate_sandbox_identifier(&config.run_id).map_err(SandboxError::PlatformSetupFailure)?;
    if config.allow_read_only_lib_files.len() > 256
        || config.env_vars.len() > 256
        || args.len() > 256
    {
        return Err(SandboxError::PlatformSetupFailure(
            "Supervisor spec exceeds a list field limit of 256 entries".to_string(),
        ));
    }
    let mut estimated_size = 512usize;
    let mut add_encoded_size = |byte_len: usize, overhead: usize| {
        estimated_size = estimated_size
            .saturating_add(byte_len.saturating_mul(2))
            .saturating_add(overhead);
    };
    add_encoded_size(config.run_id.len(), 16);
    add_encoded_size(binary_path.as_os_str().as_bytes().len(), 16);
    add_encoded_size(config.sandbox_base.as_os_str().as_bytes().len(), 24);
    add_encoded_size(evidence_out.as_os_str().as_bytes().len(), 24);
    for lib_path in &config.allow_read_only_lib_files {
        add_encoded_size(lib_path.as_os_str().as_bytes().len(), 16);
    }
    for (key, value) in &config.env_vars {
        add_encoded_size(key.len().saturating_add(value.len()), 20);
    }
    for arg in args {
        add_encoded_size(arg.len(), 12);
    }
    if estimated_size > MAX_SPEC_BYTES {
        return Err(SandboxError::PlatformSetupFailure(format!(
            "Supervisor spec would exceed the {MAX_SPEC_BYTES}-byte limit"
        )));
    }

    let mut spec = String::with_capacity(estimated_size);
    spec.push_str("protocol_version=1\n");
    spec.push_str(&format!(
        "run_id_hex={}\n",
        hex_encode(config.run_id.as_bytes())
    ));
    spec.push_str(&format!(
        "binary_hex={}\n",
        hex_encode(binary_path.as_os_str().as_bytes())
    ));
    spec.push_str(&format!(
        "sandbox_base_hex={}\n",
        hex_encode(config.sandbox_base.as_os_str().as_bytes())
    ));
    spec.push_str(&format!(
        "evidence_out_hex={}\n",
        hex_encode(evidence_out.as_os_str().as_bytes())
    ));
    spec.push_str(&format!(
        "memory_max={}\n",
        config.memory_allocation_ceiling_bytes
    ));
    spec.push_str(&format!("pids_max={}\n", config.max_pids));
    spec.push_str(&format!("cpu_quota={}\n", config.cpu_quota_percent));
    spec.push_str(&format!("max_open_fds={}\n", config.max_open_fds));
    spec.push_str(&format!("max_disk_bytes={}\n", config.max_disk_bytes));
    spec.push_str(&format!("max_file_size={}\n", config.max_file_size_bytes));
    spec.push_str(&format!(
        "strict={}\n",
        matches!(config.enforcement_mode, EnforcementMode::Strict)
    ));
    let mut unique_libs: HashSet<&[u8]> = HashSet::new();
    for lib_path in &config.allow_read_only_lib_files {
        if !unique_libs.insert(lib_path.as_os_str().as_bytes()) {
            return Err(SandboxError::PlatformSetupFailure(format!(
                "Duplicate read-only runtime library path '{}'",
                lib_path.display()
            )));
        }
        spec.push_str(&format!(
            "ro_lib_hex={}\n",
            hex_encode(lib_path.as_os_str().as_bytes())
        ));
    }
    let mut unique_env_keys = HashSet::new();
    for (key, value) in &config.env_vars {
        if key.is_empty() || key.contains('=') || key.contains('\0') || value.contains('\0') {
            return Err(SandboxError::PlatformSetupFailure(
                "Supervisor environment contains an invalid key or NUL byte".to_string(),
            ));
        }
        if crate::security_checks::is_blocked_sandbox_env_key(key) {
            continue;
        }
        if !unique_env_keys.insert(key.as_str()) {
            return Err(SandboxError::PlatformSetupFailure(format!(
                "Duplicate supervisor environment key '{key}'"
            )));
        }
        spec.push_str(&format!(
            "env_hex={}:{}\n",
            hex_encode(key.as_bytes()),
            hex_encode(value.as_bytes())
        ));
    }
    for arg in args {
        if arg.contains('\0') {
            return Err(SandboxError::PlatformSetupFailure(
                "Supervisor argument contains a NUL byte".to_string(),
            ));
        }
        spec.push_str(&format!("arg_hex={}\n", hex_encode(arg.as_bytes())));
    }
    if spec.len() > MAX_SPEC_BYTES {
        return Err(SandboxError::PlatformSetupFailure(format!(
            "Supervisor spec exceeds the {MAX_SPEC_BYTES}-byte limit"
        )));
    }

    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(spec_path)
        .map_err(|e| {
            SandboxError::PlatformSetupFailure(format!("Create private spec failed: {e}"))
        })?;
    file.write_all(spec.as_bytes())
        .and_then(|_| file.sync_all())
        .map_err(|e| {
            SandboxError::PlatformSetupFailure(format!("Write supervisor spec failed: {e}"))
        })
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len().saturating_mul(2));
    for &byte in bytes {
        encoded.push(HEX[(byte >> 4) as usize] as char);
        encoded.push(HEX[(byte & 0x0f) as usize] as char);
    }
    encoded
}
