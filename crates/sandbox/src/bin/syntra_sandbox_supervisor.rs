#[cfg(target_os = "linux")]
mod linux_supervisor {
    use std::collections::HashSet;
    use std::ffi::CString;
    use std::fs;
    use std::io::Read;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::os::unix::io::{AsRawFd, FromRawFd, OwnedFd};
    use std::path::{Path, PathBuf};
    use syntra_sandbox::security_checks::{
        build_netlink_getlink_request, build_netlink_getroute_request, build_seccomp_bpf_filter,
        configure_and_verify_cgroup_dir, ensure_private_sandbox_dir, parse_netlink_links,
        parse_netlink_routes, validate_allowlist_path, validate_approved_system_library_path,
        validate_bpf_program, validate_sandbox_identifier, verify_mountinfo_topology,
        verify_netlink_isolation, CgroupLimitsSpec, SockFilter, TargetArch,
    };

    struct Spec {
        run_id: String,
        binary: PathBuf,
        sandbox_base: PathBuf,
        evidence_out: PathBuf,
        memory_max: usize,
        pids_max: u32,
        cpu_quota: u32,
        max_open_fds: u64,
        max_disk_bytes: usize,
        max_file_size: u64,
        strict: bool,
        ro_libs: Vec<PathBuf>,
        envs: Vec<String>,
        args: Vec<String>,
    }

    #[repr(C)]
    #[derive(Default)]
    struct CloneArgs {
        flags: u64,
        pidfd: u64,
        child_tid: u64,
        parent_tid: u64,
        exit_signal: u64,
        stack: u64,
        stack_size: u64,
        tls: u64,
        set_tid: u64,
        set_tid_size: u64,
        cgroup: u64,
    }

    pub fn run(args: Vec<String>) -> Result<i32, String> {
        let mut spec_path = None;
        let mut i = 0;
        while i < args.len() {
            if args[i] == "--spec" && i + 1 < args.len() {
                spec_path = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            } else {
                i += 1;
            }
        }
        let spec_path = spec_path.ok_or_else(|| "Missing --spec argument".to_string())?;
        let spec = parse_spec(&spec_path)?;

        // Ensure evidence starts clean; stale evidence must never be reused.
        fs::write(&spec.evidence_out, "")
            .map_err(|e| format!("Failed clearing evidence file: {e}"))?;

        // AUD-01: Pre-create and strictly verify every mandatory cgroup v2 control.
        let spec_suffix = spec_path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_prefix("tier1_spec"))
            .and_then(|n| n.strip_suffix(".txt"))
            .unwrap_or("");
        let cgroup_leaf = format!("{}{}", spec.run_id, spec_suffix);
        let cgroup_dir = resolve_cgroup_run_dir(&cgroup_leaf);
        let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) as usize;
        let aligned_memory_max = (spec.memory_max / page_size).max(1) * page_size;
        let cgroup_spec = CgroupLimitsSpec {
            memory_max: aligned_memory_max,
            swap_max: 0,
            oom_group: 1,
            pids_max: spec.pids_max,
            cpu_quota_us: (spec.cpu_quota as u64) * 1000,
            cpu_period_us: 100_000,
        };
        let cgroup_ev = match configure_and_verify_cgroup_dir(&cgroup_dir, &cgroup_spec) {
            Ok(ev) => ev,
            Err(err) => {
                let _ = fs::write(&spec.evidence_out, format!("setup_error=cgroup:{err}\n"));
                return Err(err);
            }
        };

        let mut run_res = run_with_cgroup(&spec, &cgroup_dir, &cgroup_ev);
        let cleanup_res = kill_cgroup_tree(&cgroup_dir);
        if let Some(err) = run_res.as_ref().err().cloned() {
            // Preserve first specific setup_error if Trusted PID 1 didn't already write one.
            let existing = fs::read_to_string(&spec.evidence_out).unwrap_or_default();
            if !existing.contains("setup_error=") {
                if let Err(write_error) = fs::write(
                    &spec.evidence_out,
                    format!("{existing}setup_error=tier1:{err}\n"),
                ) {
                    run_res = Err(format!(
                        "{err}; failed recording setup evidence: {write_error}"
                    ));
                }
            }
        }
        match (run_res, cleanup_res) {
            (Ok(code), Ok(())) => Ok(code),
            (Err(run_error), Ok(())) => Err(run_error),
            (Ok(_), Err(cleanup_error)) => Err(cleanup_error),
            (Err(run_error), Err(cleanup_error)) => Err(format!(
                "{run_error}; cgroup process-tree cleanup also failed: {cleanup_error}"
            )),
        }
    }

    fn run_with_cgroup(spec: &Spec, cgroup_dir: &Path, cgroup_ev: &str) -> Result<i32, String> {
        let cgroup_fd = open_dir_cloexec(cgroup_dir)?;
        let (sync_r, sync_w) = create_cloexec_pipe()?;
        let (probe_r, probe_w) = create_cloexec_pipe()?;

        let host_uid = unsafe { libc::getuid() };
        let host_gid = unsafe { libc::getgid() };

        // Clone Trusted PID 1 directly into target cgroup + isolated namespaces.
        let (pid1_host, pidfd_pid1) = spawn_pid1_in_cgroup(&cgroup_fd)?;

        if pid1_host == 0 {
            // --- EXECUTING INSIDE TRUSTED PID 1 ---
            drop(sync_w);
            drop(probe_r);
            drop(cgroup_fd);
            run_trusted_pid1(spec, cgroup_ev, sync_r, probe_w);
            unsafe { libc::_exit(126) };
        }

        // --- EXECUTING INSIDE TIER 1 SUPERVISOR ---
        drop(sync_r);
        drop(probe_w);

        let setup_res = write_userns_maps(pid1_host, host_uid, host_gid)
            .and_then(|()| write_all_fd(sync_w.as_raw_fd(), &[0x01]));
        drop(sync_w);
        if let Err(setup_err) = setup_res {
            unsafe {
                libc::kill(pid1_host, libc::SIGKILL);
            }
            let _ = wait_pidfd_and_reap(pidfd_pid1.as_raw_fd(), pid1_host);
            return Err(setup_err);
        }

        const MAX_PROBE_BYTES: u64 = 256 * 1024;
        let mut probe_msg = String::new();
        let probe_file = unsafe { fs::File::from_raw_fd(probe_r.as_raw_fd()) };
        std::mem::forget(probe_r);
        let _ = probe_file
            .take(MAX_PROBE_BYTES)
            .read_to_string(&mut probe_msg);
        fs::write(&spec.evidence_out, &probe_msg).map_err(|e| {
            format!(
                "Failed writing evidence '{}': {e}",
                spec.evidence_out.display()
            )
        })?;

        let status = wait_pidfd_and_reap(pidfd_pid1.as_raw_fd(), pid1_host)?;
        // Append final truthful exit status if PID 1 did not already write a candidate_exit_* line.
        if probe_msg.contains("setup_error=") || (probe_msg.trim().is_empty() && status != 0) {
            return Err("Trusted PID 1 / Tier 2 isolation setup failed".to_string());
        }
        Ok(status)
    }

    fn spawn_pid1_in_cgroup(cgroup_fd: &OwnedFd) -> Result<(libc::pid_t, OwnedFd), String> {
        // Linux <linux/sched.h>: CLONE_INTO_CGROUP is 0x200000000 (libc's c_int constant overflows/is deprecated).
        const CLONE_INTO_CGROUP: u64 = 0x2_0000_0000;
        let mut pidfd_raw: libc::c_int = -1;
        let mut cargs = CloneArgs {
            flags: CLONE_INTO_CGROUP
                | (libc::CLONE_PIDFD as u64)
                | (libc::CLONE_NEWUSER as u64)
                | (libc::CLONE_NEWNS as u64)
                | (libc::CLONE_NEWNET as u64)
                | (libc::CLONE_NEWPID as u64),
            pidfd: (&mut pidfd_raw as *mut libc::c_int) as u64,
            exit_signal: libc::SIGCHLD as u64,
            cgroup: cgroup_fd.as_raw_fd() as u64,
            ..Default::default()
        };

        let rc = unsafe {
            libc::syscall(
                libc::SYS_clone3,
                &mut cargs as *mut CloneArgs,
                std::mem::size_of::<CloneArgs>(),
            )
        };
        if rc >= 0 {
            let pid = rc as libc::pid_t;
            let pidfd = if pid == 0 {
                let dup_fd = unsafe { libc::dup(0) };
                if dup_fd < 0 {
                    return Err(format!(
                        "dup(0) failed in child placeholder pidfd: {}",
                        std::io::Error::last_os_error()
                    ));
                }
                unsafe { OwnedFd::from_raw_fd(dup_fd) }
            } else {
                if pidfd_raw < 0 {
                    return Err("clone3 returned invalid pidfd".to_string());
                }
                unsafe { OwnedFd::from_raw_fd(pidfd_raw) }
            };
            return Ok((pid, pidfd));
        }

        let err = std::io::Error::last_os_error();
        Err(format!(
            "clone3(CLONE_INTO_CGROUP | CLONE_PIDFD) failed: {err}"
        ))
    }

    fn run_trusted_pid1(spec: &Spec, cgroup_ev: &str, sync_r: OwnedFd, probe_w: OwnedFd) {
        unsafe {
            let _ = libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            let _ = libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0);
        }

        let mut token = [0u8; 1];
        if read_exact_fd(sync_r.as_raw_fd(), &mut token).is_err() || token[0] != 0x01 {
            unsafe { libc::_exit(126) };
        }
        drop(sync_r);

        let mut evidence = format!("mem_cgroup_evidence={cgroup_ev}\n");

        // AUD-02: Strict fail-closed rootfs allowlist construction & mountinfo verification.
        match setup_allowlist_rootfs(spec) {
            Ok(fs_ev) => {
                evidence.push_str(&format!("fs_pivot_evidence={fs_ev}\n"));
            }
            Err(err) => {
                evidence.push_str(&format!("setup_error=rootfs:{err}\n"));
                let _ = write_all_fd(probe_w.as_raw_fd(), evidence.as_bytes());
                drop(probe_w);
                unsafe { libc::_exit(126) };
            }
        }

        // AUD-03: Empirical Netlink RTM_GETLINK + RTM_GETROUTE audit (never fail-open).
        match probe_netlink_isolation() {
            Ok(net_ev) => {
                evidence.push_str(&format!("net_audit_evidence={net_ev}\n"));
            }
            Err(err) => {
                evidence.push_str(&format!("setup_error=netlink:{err}\n"));
                let _ = write_all_fd(probe_w.as_raw_fd(), evidence.as_bytes());
                drop(probe_w);
                unsafe { libc::_exit(126) };
            }
        }

        // S5 -> S6: Fork Tier 2 Trusted Bootstrap (PID 2+ inside PID namespace).
        let Ok((exec_r, exec_w)) = create_cloexec_pipe() else {
            evidence.push_str("setup_error=exec_pipe:pipe2_failed\n");
            let _ = write_all_fd(probe_w.as_raw_fd(), evidence.as_bytes());
            drop(probe_w);
            unsafe { libc::_exit(126) };
        };

        let child_pid = unsafe { libc::fork() };
        if child_pid < 0 {
            evidence.push_str("setup_error=fork_tier2:fork_failed\n");
            let _ = write_all_fd(probe_w.as_raw_fd(), evidence.as_bytes());
            drop(probe_w);
            unsafe { libc::_exit(126) };
        }
        if child_pid == 0 {
            drop(exec_r);
            drop(probe_w);
            apply_tier2_policies_and_exec(spec, exec_w.as_raw_fd());
            unsafe { libc::_exit(127) };
        }

        drop(exec_w);
        let mut tier2_err = Vec::new();
        let mut tmp = [0u8; 128];
        loop {
            let n = unsafe {
                libc::read(
                    exec_r.as_raw_fd(),
                    tmp.as_mut_ptr() as *mut libc::c_void,
                    tmp.len(),
                )
            };
            if n > 0 {
                if tier2_err.len().saturating_add(n as usize) > 4096 {
                    tier2_err.extend_from_slice(b"tier2_status_overflow");
                    break;
                }
                tier2_err.extend_from_slice(&tmp[..n as usize]);
            } else if n == 0 {
                break;
            } else if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            } else {
                tier2_err.extend_from_slice(b"exec_pipe_read_error");
                break;
            }
        }
        drop(exec_r);

        let status_text = String::from_utf8_lossy(&tier2_err);
        let mut fatal_status = Vec::new();
        let mut seccomp_status = None;
        let mut fd_status = None;
        for line in status_text.lines() {
            match line {
                "seccomp=verified" => seccomp_status = Some("verified"),
                "seccomp=unavailable" => seccomp_status = Some("unavailable"),
                "fd_sanitized=verified" => fd_status = Some("verified"),
                "" => {}
                _ => fatal_status.push(line),
            }
        }
        if !fatal_status.is_empty() {
            let msg = fatal_status.join(";");
            match seccomp_status {
                Some("verified") => evidence.push_str("seccomp=verified\n"),
                Some("unavailable") => evidence.push_str("seccomp=unavailable\n"),
                _ => {}
            }
            if fd_status == Some("verified") {
                evidence.push_str("fd_sanitized=verified\n");
            }
            evidence.push_str(&format!("setup_error=tier2:{msg}\n"));
            let _ = write_all_fd(probe_w.as_raw_fd(), evidence.as_bytes());
            drop(probe_w);
            let mut st: libc::c_int = 0;
            unsafe { libc::waitpid(child_pid, &mut st, 0) };
            unsafe { libc::_exit(126) };
        }
        match seccomp_status {
            Some("verified") => evidence.push_str("seccomp=verified\n"),
            Some("unavailable") => evidence.push_str("seccomp=unavailable\n"),
            _ => {
                evidence.push_str("setup_error=tier2:missing_seccomp_evidence\n");
                let _ = write_all_fd(probe_w.as_raw_fd(), evidence.as_bytes());
                drop(probe_w);
                let mut st: libc::c_int = 0;
                unsafe { libc::waitpid(child_pid, &mut st, 0) };
                unsafe { libc::_exit(126) };
            }
        }
        if fd_status != Some("verified") {
            evidence.push_str("setup_error=tier2:missing_fd_evidence\n");
            let _ = write_all_fd(probe_w.as_raw_fd(), evidence.as_bytes());
            drop(probe_w);
            let mut st: libc::c_int = 0;
            unsafe { libc::waitpid(child_pid, &mut st, 0) };
            unsafe { libc::_exit(126) };
        }
        // S7 -> S10: Trusted PID 1 reaps PID 2 and all orphaned descendants until ECHILD.
        let mut candidate_code = 1;
        let mut candidate_signal: Option<i32> = None;
        loop {
            let mut status: libc::c_int = 0;
            let pid = unsafe { libc::waitpid(-1, &mut status, 0) };
            if pid == child_pid {
                if libc::WIFEXITED(status) {
                    candidate_code = libc::WEXITSTATUS(status);
                    candidate_signal = None;
                } else if libc::WIFSIGNALED(status) {
                    let sig = libc::WTERMSIG(status);
                    candidate_signal = Some(sig);
                    candidate_code = 128 + sig;
                }
            } else if pid < 0 {
                let err = std::io::Error::last_os_error();
                if err.raw_os_error() == Some(libc::ECHILD) {
                    break;
                }
                if err.raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                break;
            }
        }
        // Record truthful candidate termination status on probe pipe before closing it.
        if let Some(sig) = candidate_signal {
            evidence.push_str(&format!("candidate_exit_signal={sig}\n"));
        } else {
            evidence.push_str(&format!("candidate_exit_code={candidate_code}\n"));
        }
        let _ = write_all_fd(probe_w.as_raw_fd(), evidence.as_bytes());
        drop(probe_w);
        unsafe { libc::_exit(candidate_code) };
    }

    fn setup_allowlist_rootfs(spec: &Spec) -> Result<String, String> {
        unsafe {
            if libc::mount(
                std::ptr::null(),
                c"/".as_ptr(),
                std::ptr::null(),
                libc::MS_REC | libc::MS_PRIVATE,
                std::ptr::null(),
            ) < 0
            {
                return Err(format!(
                    "MS_PRIVATE on / failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
        }

        let rootfs = spec.sandbox_base.join("rootfs");
        let put_old = rootfs.join(".pivot_old");
        fs::create_dir_all(&rootfs)
            .map_err(|e| format!("create rootfs '{}' failed: {e}", rootfs.display()))?;

        let root_opts = CString::new(format!(
            "size={},nr_inodes=2048,mode=0755",
            spec.max_disk_bytes
        ))
        .map_err(|e| e.to_string())?;
        let root_c = CString::new(rootfs.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
        unsafe {
            if libc::mount(
                c"tmpfs".as_ptr(),
                root_c.as_ptr(),
                c"tmpfs".as_ptr(),
                libc::MS_NOSUID | libc::MS_NODEV,
                root_opts.as_ptr() as *const libc::c_void,
            ) < 0
            {
                return Err(format!(
                    "tmpfs mount rootfs failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
        }

        for sub in ["candidate", "tmp", "proc", "dev", ".pivot_old"] {
            let p = rootfs.join(sub);
            fs::create_dir_all(&p)
                .map_err(|e| format!("create_dir_all '{}' failed: {e}", p.display()))?;
        }

        // Mount isolated bounded /tmp with noexec, nosuid, nodev.
        let tmp_dir = rootfs.join("tmp");
        let tmp_c = CString::new(tmp_dir.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
        let tmp_opts = CString::new("size=16777216,nr_inodes=512,mode=1777").unwrap();
        unsafe {
            if libc::mount(
                c"tmpfs".as_ptr(),
                tmp_c.as_ptr(),
                c"tmpfs".as_ptr(),
                libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC,
                tmp_opts.as_ptr() as *const libc::c_void,
            ) < 0
            {
                return Err(format!(
                    "mount /tmp tmpfs failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
        }

        // Mount minimal /dev tmpfs + bind ONLY /dev/null, /dev/zero, /dev/urandom character devices.
        let dev_dir = rootfs.join("dev");
        let dev_c = CString::new(dev_dir.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
        unsafe {
            if libc::mount(
                c"tmpfs".as_ptr(),
                dev_c.as_ptr(),
                c"tmpfs".as_ptr(),
                libc::MS_NOSUID | libc::MS_NOEXEC,
                c"size=65536,nr_inodes=64,mode=0755".as_ptr() as *const libc::c_void,
            ) < 0
            {
                return Err(format!(
                    "mount /dev tmpfs failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
        }
        for dev_name in ["null", "zero", "urandom"] {
            let host_dev = PathBuf::from(format!("/dev/{dev_name}"));
            let meta = fs::symlink_metadata(&host_dev)
                .map_err(|e| format!("stat '{}' failed: {e}", host_dev.display()))?;
            if !meta.file_type().is_char_device() {
                return Err(format!(
                    "Host '{}' is not a char device (refusing symlink/non-char node)",
                    host_dev.display()
                ));
            }
            let target_dev = dev_dir.join(dev_name);
            fs::File::create(&target_dev)
                .map_err(|e| format!("create '{}' failed: {e}", target_dev.display()))?;
            let src_c = CString::new(host_dev.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
            let dst_c =
                CString::new(target_dev.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
            unsafe {
                if libc::mount(
                    src_c.as_ptr(),
                    dst_c.as_ptr(),
                    std::ptr::null(),
                    libc::MS_BIND | libc::MS_NOSUID | libc::MS_NOEXEC,
                    std::ptr::null(),
                ) < 0
                {
                    return Err(format!(
                        "bind mount '/dev/{dev_name}' failed: {}",
                        std::io::Error::last_os_error()
                    ));
                }
            }
        }
        let sysrq_mask_source = dev_dir.join("sysrq-mask");
        fs::File::create(&sysrq_mask_source)
            .map_err(|e| format!("create sysrq mask file failed: {e}"))?;
        fs::set_permissions(&sysrq_mask_source, fs::Permissions::from_mode(0o444))
            .map_err(|e| format!("restrict sysrq mask file failed: {e}"))?;
        // Remount /dev read-only so mapped UID 0 candidate cannot create files or unlink masks.
        unsafe {
            let _ = libc::mount(
                std::ptr::null(),
                dev_c.as_ptr(),
                std::ptr::null(),
                libc::MS_BIND
                    | libc::MS_REMOUNT
                    | libc::MS_RDONLY
                    | libc::MS_NOSUID
                    | libc::MS_NOEXEC,
                std::ptr::null(),
            );
        }

        // Open candidate binary ONCE with O_NOFOLLOW | O_CLOEXEC and copy from the verified FD
        // to eliminate TOCTOU symlink swaps between validation and execution.
        let target_bin = rootfs.join("candidate/bin");
        {
            let bin_c =
                CString::new(spec.binary.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
            let src_fd = unsafe {
                libc::open(
                    bin_c.as_ptr(),
                    libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            };
            if src_fd < 0 {
                return Err(format!(
                    "open candidate '{}' with O_NOFOLLOW failed: {}",
                    spec.binary.display(),
                    std::io::Error::last_os_error()
                ));
            }
            let mut src_file = unsafe { fs::File::from_raw_fd(src_fd) };
            let mut dst_file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o555)
                .open(&target_bin)
                .map_err(|e| format!("create '{}' failed: {e}", target_bin.display()))?;
            std::io::copy(&mut src_file, &mut dst_file).map_err(|e| {
                format!(
                    "copy candidate '{}' to '{}' failed: {e}",
                    spec.binary.display(),
                    target_bin.display()
                )
            })?;
            dst_file
                .set_permissions(fs::Permissions::from_mode(0o555))
                .map_err(|e| format!("fchmod 0555 '{}' failed: {e}", target_bin.display()))?;
        }

        // Strictly mount every requested allowlisted runtime shared object read-only.
        let mut mounted_ro_libs: Vec<PathBuf> = Vec::new();
        for lib in &spec.ro_libs {
            validate_allowlist_path(lib)?;
            let canon = fs::canonicalize(lib)
                .map_err(|e| format!("canonicalize ro_lib '{}' failed: {e}", lib.display()))?;
            validate_approved_system_library_path(&canon)?;
            let lib_meta = fs::metadata(&canon)
                .map_err(|e| format!("stat runtime library '{}' failed: {e}", canon.display()))?;
            if !lib_meta.is_file() || lib_meta.uid() != 0 || lib_meta.mode() & 0o022 != 0 {
                return Err(format!(
                    "Runtime library '{}' must be a root-owned regular file not writable by group or others",
                    canon.display()
                ));
            }
            let rel = canon
                .to_str()
                .ok_or_else(|| format!("Non-UTF8 ro_lib path '{}'", canon.display()))?
                .trim_start_matches('/');
            let dst = rootfs.join(rel);
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("mkdir '{}' failed: {e}", parent.display()))?;
            }
            fs::File::create(&dst)
                .map_err(|e| format!("create mountpoint '{}' failed: {e}", dst.display()))?;
            let src_c = CString::new(canon.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
            let dst_c = CString::new(dst.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
            unsafe {
                if libc::mount(
                    src_c.as_ptr(),
                    dst_c.as_ptr(),
                    std::ptr::null(),
                    libc::MS_BIND,
                    std::ptr::null(),
                ) < 0
                {
                    return Err(format!(
                        "ro_lib bind mount '{}' failed: {}",
                        canon.display(),
                        std::io::Error::last_os_error()
                    ));
                }
                if libc::mount(
                    std::ptr::null(),
                    dst_c.as_ptr(),
                    std::ptr::null(),
                    libc::MS_BIND
                        | libc::MS_REMOUNT
                        | libc::MS_RDONLY
                        | libc::MS_NODEV
                        | libc::MS_NOSUID,
                    std::ptr::null(),
                ) < 0
                {
                    return Err(format!(
                        "ro_lib read-only remount '{}' failed: {}",
                        canon.display(),
                        std::io::Error::last_os_error()
                    ));
                }
            }
            mounted_ro_libs.push(canon);
        }

        // pivot_root into isolated tmpfs and detach old host root strictly.
        let old_c = CString::new(put_old.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
        unsafe {
            if libc::syscall(libc::SYS_pivot_root, root_c.as_ptr(), old_c.as_ptr()) < 0 {
                return Err(format!(
                    "pivot_root failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
            if libc::chdir(c"/".as_ptr()) < 0 {
                return Err(format!(
                    "chdir(/) failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
            if libc::umount2(c"/.pivot_old".as_ptr(), libc::MNT_DETACH) < 0 {
                return Err(format!(
                    "umount2(/.pivot_old) failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
        }
        fs::remove_dir("/.pivot_old")
            .map_err(|e| format!("remove_dir(/.pivot_old) failed: {e}"))?;

        // Mount container-private /proc with /proc/sys strictly read-only.
        unsafe {
            if libc::mount(
                c"proc".as_ptr(),
                c"/proc".as_ptr(),
                c"proc".as_ptr(),
                libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC,
                std::ptr::null(),
            ) < 0
            {
                return Err(format!(
                    "mount /proc failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
            if libc::mount(
                c"/dev/sysrq-mask".as_ptr(),
                c"/proc/sysrq-trigger".as_ptr(),
                std::ptr::null(),
                libc::MS_BIND,
                std::ptr::null(),
            ) < 0
            {
                return Err(format!(
                    "mask /proc/sysrq-trigger failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
            if libc::mount(
                std::ptr::null(),
                c"/proc/sysrq-trigger".as_ptr(),
                std::ptr::null(),
                libc::MS_BIND
                    | libc::MS_REMOUNT
                    | libc::MS_RDONLY
                    | libc::MS_NOSUID
                    | libc::MS_NODEV
                    | libc::MS_NOEXEC,
                std::ptr::null(),
            ) < 0
            {
                return Err(format!(
                    "remount /proc/sysrq-trigger mask read-only failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
            if libc::mount(
                c"tmpfs".as_ptr(),
                c"/proc/sys".as_ptr(),
                c"tmpfs".as_ptr(),
                libc::MS_RDONLY | libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC,
                c"size=0".as_ptr() as *const libc::c_void,
            ) < 0
            {
                return Err(format!(
                    "mount /proc/sys RO mask failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
            // Remount root filesystem read-only after submounts are established.
            if libc::mount(
                std::ptr::null(),
                c"/".as_ptr(),
                std::ptr::null(),
                libc::MS_REMOUNT | libc::MS_RDONLY | libc::MS_NOSUID | libc::MS_NODEV,
                std::ptr::null(),
            ) < 0
            {
                return Err(format!(
                    "MS_REMOUNT|MS_RDONLY on / failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
        }

        // Verify actual kernel /proc/self/mountinfo matches expected topology before passing.
        let mountinfo = fs::read_to_string("/proc/self/mountinfo")
            .map_err(|e| format!("read /proc/self/mountinfo failed: {e}"))?;
        let ro_refs: Vec<&Path> = mounted_ro_libs.iter().map(PathBuf::as_path).collect();
        verify_mountinfo_topology(&mountinfo, &ro_refs)
    }

    fn probe_netlink_isolation() -> Result<String, String> {
        let fd_raw = unsafe {
            libc::socket(
                libc::AF_NETLINK,
                libc::SOCK_RAW | libc::SOCK_CLOEXEC,
                libc::NETLINK_ROUTE,
            )
        };
        if fd_raw < 0 {
            return Err(format!(
                "socket(AF_NETLINK, NETLINK_ROUTE) failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        let nl_fd = unsafe { OwnedFd::from_raw_fd(fd_raw) };

        let tv = libc::timeval {
            tv_sec: 2,
            tv_usec: 0,
        };
        if unsafe {
            libc::setsockopt(
                nl_fd.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_RCVTIMEO,
                &tv as *const libc::timeval as *const libc::c_void,
                std::mem::size_of::<libc::timeval>() as libc::socklen_t,
            )
        } < 0
        {
            return Err(format!(
                "setsockopt(AF_NETLINK, SO_RCVTIMEO) failed: {}",
                std::io::Error::last_os_error()
            ));
        }

        let mut addr: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
        addr.nl_family = libc::AF_NETLINK as libc::sa_family_t;
        addr.nl_pid = 0;
        addr.nl_groups = 0;
        if unsafe {
            libc::bind(
                nl_fd.as_raw_fd(),
                &addr as *const libc::sockaddr_nl as *const libc::sockaddr,
                std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t,
            )
        } < 0
        {
            return Err(format!(
                "bind(AF_NETLINK) failed: {}",
                std::io::Error::last_os_error()
            ));
        }

        let links_req = build_netlink_getlink_request(1);
        let link_dump = netlink_dump_exchange(nl_fd.as_raw_fd(), &links_req, 1)?;
        let (links, links_done) = parse_netlink_links(&link_dump)?;
        if !links_done {
            return Err("Incomplete Netlink RTM_GETLINK response (missing NLMSG_DONE)".to_string());
        }

        let routes_req = build_netlink_getroute_request(2);
        let route_dump = netlink_dump_exchange(nl_fd.as_raw_fd(), &routes_req, 2)?;
        let (routes, routes_done) = parse_netlink_routes(&route_dump)?;
        if !routes_done {
            return Err(
                "Incomplete Netlink RTM_GETROUTE response (missing NLMSG_DONE)".to_string(),
            );
        }

        drop(nl_fd);
        verify_netlink_isolation(&links, &routes)
    }

    fn netlink_dump_exchange(
        fd: libc::c_int,
        req: &[u8],
        expected_seq: u32,
    ) -> Result<Vec<u8>, String> {
        let sent = unsafe { libc::send(fd, req.as_ptr() as *const libc::c_void, req.len(), 0) };
        if sent < 0 || sent as usize != req.len() {
            return Err(format!(
                "Netlink send failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        const MAX_NETLINK_DUMP_BYTES: usize = 4 * 1024 * 1024;
        let mut all = Vec::new();
        let mut parsed_off = 0usize;
        let mut buf = [0u8; 8192];
        loop {
            let n = unsafe { libc::recv(fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len(), 0) };
            if n < 0 {
                let err = std::io::Error::last_os_error();
                if err.raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                return Err(format!("Netlink recv failed: {err}"));
            }
            if n == 0 {
                break;
            }
            let chunk = &buf[..n as usize];
            if all.len().saturating_add(chunk.len()) > MAX_NETLINK_DUMP_BYTES {
                return Err("Netlink dump exceeded maximum safety buffer (4 MiB)".to_string());
            }
            all.extend_from_slice(chunk);
            // Stop reading once NLMSG_DONE or NLMSG_ERROR terminates the multi-part dump.
            let mut ended = false;
            while parsed_off + 16 <= all.len() {
                let msg_len =
                    u32::from_ne_bytes(all[parsed_off..parsed_off + 4].try_into().unwrap())
                        as usize;
                let msg_type =
                    u16::from_ne_bytes(all[parsed_off + 4..parsed_off + 6].try_into().unwrap());
                let msg_seq =
                    u32::from_ne_bytes(all[parsed_off + 8..parsed_off + 12].try_into().unwrap());
                if msg_len < 16 {
                    return Err(format!("Corrupt netlink message length {msg_len} < 16"));
                }
                if msg_seq != expected_seq {
                    return Err(format!(
                        "Unexpected netlink sequence {msg_seq} (expected {expected_seq})"
                    ));
                }
                let Some(end) = parsed_off.checked_add(msg_len) else {
                    return Err("Netlink message length overflow".to_string());
                };
                if end > all.len() {
                    break;
                }
                let Some(aligned) = msg_len.checked_add(3).map(|v| v & !3) else {
                    return Err("Netlink aligned length overflow".to_string());
                };
                parsed_off = parsed_off
                    .checked_add(aligned)
                    .ok_or_else(|| "Netlink offset overflow".to_string())?;
                if msg_type == syntra_sandbox::security_checks::NLMSG_DONE
                    || msg_type == syntra_sandbox::security_checks::NLMSG_ERROR
                {
                    ended = true;
                    break;
                }
            }
            if ended {
                break;
            }
        }
        Ok(all)
    }

    #[repr(C)]
    struct SockFprog {
        len: u16,
        filter: *const SockFilter,
    }

    unsafe fn install_seccomp_filter() -> Result<(), String> {
        #[cfg(target_arch = "x86_64")]
        let arch = TargetArch::X86_64;
        #[cfg(target_arch = "aarch64")]
        let arch = TargetArch::Aarch64;
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        return Err(format!(
            "Unsupported Linux seccomp architecture '{}'",
            std::env::consts::ARCH
        ));

        let prog = build_seccomp_bpf_filter(arch, libc::EPERM as u32);
        validate_bpf_program(&prog)?;
        let fprog = SockFprog {
            len: prog.len() as u16,
            filter: prog.as_ptr(),
        };
        if libc::prctl(
            libc::PR_SET_SECCOMP,
            libc::SECCOMP_MODE_FILTER,
            &fprog as *const SockFprog,
        ) < 0
        {
            return Err(format!(
                "prctl(PR_SET_SECCOMP) failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }

    unsafe fn sanitize_fds_above_stdio(exec_err_w: libc::c_int) -> Result<(), String> {
        // Prefer Linux 5.11+ atomic close_range(3, ~0U, CLOSE_RANGE_CLOEXEC).
        const CLOSE_RANGE_CLOEXEC: u32 = 4;
        let rc = libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, CLOSE_RANGE_CLOEXEC);
        if rc == 0 {
            return Ok(());
        }

        // Fallback: enumerate isolated /proc/self/fd (never silently cap at 4096).
        let dir_ptr = libc::opendir(c"/proc/self/fd".as_ptr());
        if dir_ptr.is_null() {
            return Err(format!(
                "close_range unavailable and opendir(/proc/self/fd) failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        let dir_fd = libc::dirfd(dir_ptr);
        loop {
            let ent = libc::readdir(dir_ptr);
            if ent.is_null() {
                break;
            }
            let name = std::ffi::CStr::from_ptr((*ent).d_name.as_ptr());
            if let Ok(s) = name.to_str() {
                if let Ok(fd) = s.parse::<libc::c_int>() {
                    if fd >= 3 && fd != dir_fd && fd != exec_err_w {
                        let flags = libc::fcntl(fd, libc::F_GETFD);
                        if flags >= 0 {
                            let _ = libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
                        }
                    }
                }
            }
        }
        libc::closedir(dir_ptr);
        Ok(())
    }

    unsafe fn drop_all_capabilities() -> Result<(), String> {
        const LINUX_CAPABILITY_VERSION_3: u32 = 0x2008_0522;
        #[repr(C)]
        struct CapUserHeader {
            version: u32,
            pid: libc::c_int,
        }
        #[repr(C)]
        #[derive(Clone, Copy)]
        struct CapUserData {
            effective: u32,
            permitted: u32,
            inheritable: u32,
        }

        for cap in 0..=63u64 {
            let _ = libc::prctl(libc::PR_CAPBSET_DROP, cap as libc::c_ulong, 0, 0, 0);
        }
        let _ = libc::prctl(
            libc::PR_CAP_AMBIENT,
            libc::PR_CAP_AMBIENT_CLEAR_ALL as libc::c_ulong,
            0,
            0,
            0,
        );

        let mut hdr = CapUserHeader {
            version: LINUX_CAPABILITY_VERSION_3,
            pid: 0,
        };
        let data = [
            CapUserData {
                effective: 0,
                permitted: 0,
                inheritable: 0,
            },
            CapUserData {
                effective: 0,
                permitted: 0,
                inheritable: 0,
            },
        ];
        if libc::syscall(
            libc::SYS_capset,
            &mut hdr as *mut CapUserHeader,
            data.as_ptr(),
        ) < 0
        {
            return Err(format!("capset_failed:{}", std::io::Error::last_os_error()));
        }
        Ok(())
    }

    fn apply_tier2_policies_and_exec(spec: &Spec, exec_err_w: libc::c_int) {
        unsafe {
            let _ = libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            let _ = libc::setsid();

            let dev_null = libc::open(c"/dev/null".as_ptr(), libc::O_RDONLY);
            if dev_null < 0 {
                let _ = write_all_fd(exec_err_w, b"open_dev_null_failed");
                return;
            }
            if dev_null != 0 {
                if libc::dup2(dev_null, 0) < 0 {
                    let _ = write_all_fd(exec_err_w, b"dup2_stdin_failed");
                    libc::close(dev_null);
                    return;
                }
                libc::close(dev_null);
            }

            let nofile = libc::rlimit {
                rlim_cur: spec.max_open_fds,
                rlim_max: spec.max_open_fds,
            };
            if libc::setrlimit(libc::RLIMIT_NOFILE, &nofile) < 0 && spec.strict {
                let _ = write_all_fd(exec_err_w, b"rlimit_nofile_failed");
                return;
            }
            let fsize = libc::rlimit {
                rlim_cur: spec.max_file_size,
                rlim_max: spec.max_file_size,
            };
            if libc::setrlimit(libc::RLIMIT_FSIZE, &fsize) < 0 && spec.strict {
                let _ = write_all_fd(exec_err_w, b"rlimit_fsize_failed");
                return;
            }

            if let Err(err) = drop_all_capabilities() {
                if spec.strict {
                    let _ = write_all_fd(exec_err_w, err.as_bytes());
                    return;
                }
            }

            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) < 0 {
                let _ = write_all_fd(exec_err_w, b"no_new_privs_failed");
                return;
            }

            if let Err(err) = install_seccomp_filter() {
                let _ = write_all_fd(exec_err_w, b"seccomp=unavailable\n");
                if spec.strict {
                    let _ = write_all_fd(
                        exec_err_w,
                        format!("strict_seccomp_required:{err}").as_bytes(),
                    );
                    return;
                }
            } else if write_all_fd(exec_err_w, b"seccomp=verified\n").is_err() {
                return;
            }

            if let Err(err) = sanitize_fds_above_stdio(exec_err_w) {
                let _ = write_all_fd(exec_err_w, err.as_bytes());
                return;
            }
            if write_all_fd(exec_err_w, b"fd_sanitized=verified\n").is_err() {
                return;
            }

            let bin_c = CString::new("/candidate/bin").unwrap();
            let mut argv_c = vec![bin_c.clone()];
            for a in &spec.args {
                if let Ok(c) = CString::new(a.as_str()) {
                    argv_c.push(c);
                }
            }
            let mut argv_ptrs: Vec<*const libc::c_char> =
                argv_c.iter().map(|c| c.as_ptr()).collect();
            argv_ptrs.push(std::ptr::null());

            let env_c: Vec<CString> = spec
                .envs
                .iter()
                .filter_map(|e| CString::new(e.as_str()).ok())
                .collect();
            let mut env_ptrs: Vec<*const libc::c_char> = env_c.iter().map(|c| c.as_ptr()).collect();
            env_ptrs.push(std::ptr::null());

            libc::execve(bin_c.as_ptr(), argv_ptrs.as_ptr(), env_ptrs.as_ptr());
            let _ = write_all_fd(
                exec_err_w,
                format!("execve_failed:{}", std::io::Error::last_os_error()).as_bytes(),
            );
        }
    }

    fn parse_number<T: std::str::FromStr>(name: &str, value: &str) -> Result<T, String> {
        value
            .parse::<T>()
            .map_err(|_| format!("Invalid numeric supervisor spec field '{name}'"))
    }

    fn decode_hex(value: &str, name: &str) -> Result<Vec<u8>, String> {
        if !value.len().is_multiple_of(2) {
            return Err(format!(
                "Malformed hex encoding for supervisor field '{name}'"
            ));
        }
        let mut bytes = Vec::with_capacity(value.len() / 2);
        for pair in value.as_bytes().as_chunks::<2>().0 {
            let digit = |b: u8| match b {
                b'0'..=b'9' => Some(b - b'0'),
                b'a'..=b'f' => Some(b - b'a' + 10),
                b'A'..=b'F' => Some(b - b'A' + 10),
                _ => None,
            };
            let hi = digit(pair[0])
                .ok_or_else(|| format!("Invalid hex in supervisor field '{name}'"))?;
            let lo = digit(pair[1])
                .ok_or_else(|| format!("Invalid hex in supervisor field '{name}'"))?;
            bytes.push((hi << 4) | lo);
        }
        Ok(bytes)
    }

    fn decode_utf8_hex(value: &str, name: &str) -> Result<String, String> {
        String::from_utf8(decode_hex(value, name)?)
            .map_err(|_| format!("Supervisor field '{name}' is not valid UTF-8"))
    }

    fn decode_path_hex(value: &str, name: &str) -> Result<PathBuf, String> {
        let bytes = decode_hex(value, name)?;
        if bytes.contains(&0) {
            return Err(format!("NUL byte in supervisor path field '{name}'"));
        }
        Ok(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
    }

    fn parse_spec(path: &Path) -> Result<Spec, String> {
        const MAX_SPEC_BYTES: u64 = 1024 * 1024;
        const MAX_LIST_ITEMS: usize = 256;
        let metadata =
            fs::symlink_metadata(path).map_err(|e| format!("Inspect spec failed: {e}"))?;
        if !metadata.file_type().is_file()
            || metadata.len() > MAX_SPEC_BYTES
            || metadata.uid() != unsafe { libc::geteuid() }
            || metadata.mode() & 0o077 != 0
        {
            return Err("Supervisor spec must be a regular file no larger than 1 MiB".to_string());
        }
        let mut raw = String::new();
        fs::File::open(path)
            .and_then(|file| file.take(MAX_SPEC_BYTES + 1).read_to_string(&mut raw))
            .map_err(|e| format!("Read spec failed: {e}"))?;
        if raw.len() as u64 > MAX_SPEC_BYTES {
            return Err("Supervisor spec exceeds the 1 MiB limit".to_string());
        }

        let mut singleton = HashSet::new();
        let mut protocol_version = None;
        let mut run_id = None;
        let mut binary = None;
        let mut sandbox_base = None;
        let mut evidence_out = None;
        let mut memory_max = None;
        let mut pids_max = None;
        let mut cpu_quota = None;
        let mut max_open_fds = None;
        let mut max_disk_bytes = None;
        let mut max_file_size = None;
        let mut strict = None;
        let mut ro_libs = Vec::new();
        let mut envs = Vec::new();
        let mut args = Vec::new();
        let mut unique_ro_libs = HashSet::new();
        let mut unique_env_keys = HashSet::new();

        for (line_no, line) in raw.lines().enumerate() {
            let (key, value) = line.split_once('=').ok_or_else(|| {
                format!("Malformed supervisor spec record on line {}", line_no + 1)
            })?;
            match key {
                "protocol_version" | "run_id_hex" | "binary_hex" | "sandbox_base_hex"
                | "evidence_out_hex" | "memory_max" | "pids_max" | "cpu_quota" | "max_open_fds"
                | "max_disk_bytes" | "max_file_size" | "strict" => {
                    if !singleton.insert(key) {
                        return Err(format!("Duplicate supervisor spec field '{key}'"));
                    }
                }
                "ro_lib_hex" | "env_hex" | "arg_hex" => {}
                _ => return Err(format!("Unknown supervisor spec field '{key}'")),
            }
            match key {
                "protocol_version" => protocol_version = Some(parse_number::<u32>(key, value)?),
                "run_id_hex" => run_id = Some(decode_utf8_hex(value, key)?),
                "binary_hex" => binary = Some(decode_path_hex(value, key)?),
                "sandbox_base_hex" => sandbox_base = Some(decode_path_hex(value, key)?),
                "evidence_out_hex" => evidence_out = Some(decode_path_hex(value, key)?),
                "memory_max" => memory_max = Some(parse_number::<usize>(key, value)?),
                "pids_max" => pids_max = Some(parse_number::<u32>(key, value)?),
                "cpu_quota" => cpu_quota = Some(parse_number::<u32>(key, value)?),
                "max_open_fds" => max_open_fds = Some(parse_number::<u64>(key, value)?),
                "max_disk_bytes" => max_disk_bytes = Some(parse_number::<usize>(key, value)?),
                "max_file_size" => max_file_size = Some(parse_number::<u64>(key, value)?),
                "strict" => {
                    strict = Some(match value {
                        "true" => true,
                        "false" => false,
                        _ => return Err("Spec field 'strict' must be true or false".to_string()),
                    });
                }
                "ro_lib_hex" => {
                    if ro_libs.len() >= MAX_LIST_ITEMS {
                        return Err(
                            "Too many read-only library entries in supervisor spec".to_string()
                        );
                    }
                    let path = decode_path_hex(value, key)?;
                    if !unique_ro_libs.insert(path.clone()) {
                        return Err(
                            "Duplicate read-only library path in supervisor spec".to_string()
                        );
                    }
                    ro_libs.push(path);
                }
                "env_hex" => {
                    if envs.len() >= MAX_LIST_ITEMS {
                        return Err("Too many environment entries in supervisor spec".to_string());
                    }
                    let (key_hex, value_hex) = value.split_once(':').ok_or_else(|| {
                        "Malformed environment entry in supervisor spec".to_string()
                    })?;
                    let env_key = decode_utf8_hex(key_hex, "environment key")?;
                    let env_value = decode_utf8_hex(value_hex, "environment value")?;
                    if env_key.is_empty()
                        || env_key.contains('=')
                        || env_key.contains('\0')
                        || env_value.contains('\0')
                        || syntra_sandbox::security_checks::is_blocked_sandbox_env_key(&env_key)
                    {
                        return Err(format!(
                            "Invalid or protected environment key '{env_key}' in supervisor spec"
                        ));
                    }
                    if !unique_env_keys.insert(env_key.clone()) {
                        return Err(format!(
                            "Duplicate environment key '{env_key}' in supervisor spec"
                        ));
                    }
                    envs.push(format!("{env_key}={env_value}"));
                }
                "arg_hex" => {
                    if args.len() >= MAX_LIST_ITEMS {
                        return Err("Too many argument entries in supervisor spec".to_string());
                    }
                    let arg = decode_utf8_hex(value, key)?;
                    if arg.contains('\0') {
                        return Err("NUL byte in supervisor argument".to_string());
                    }
                    args.push(arg);
                }
                _ => unreachable!(),
            }
        }

        let protocol_version =
            protocol_version.ok_or_else(|| "Missing protocol_version".to_string())?;
        if protocol_version != 1 {
            return Err(format!(
                "Unsupported supervisor protocol version {protocol_version}"
            ));
        }
        let run_id = run_id.ok_or_else(|| "Missing run_id_hex".to_string())?;
        validate_sandbox_identifier(&run_id)?;
        let binary = binary.ok_or_else(|| "Missing binary_hex".to_string())?;
        let sandbox_base = sandbox_base.ok_or_else(|| "Missing sandbox_base_hex".to_string())?;
        let evidence_out = evidence_out.ok_or_else(|| "Missing evidence_out_hex".to_string())?;
        if !binary.is_absolute() || !sandbox_base.is_absolute() || !evidence_out.is_absolute() {
            return Err("Supervisor spec paths must be absolute".to_string());
        }
        let expected_base = ensure_private_sandbox_dir(&run_id)?;
        let spec_name_ok = path.parent() == Some(expected_base.as_path())
            && path.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                syntra_sandbox::security_checks::is_valid_tier1_run_filename(n, "tier1_spec")
            });
        let ev_name_ok = evidence_out.parent() == Some(expected_base.as_path())
            && evidence_out
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| {
                    syntra_sandbox::security_checks::is_valid_tier1_run_filename(
                        n,
                        "tier1_evidence",
                    )
                });
        if sandbox_base != expected_base || !spec_name_ok || !ev_name_ok {
            return Err(
                "Supervisor spec paths do not match the validated run directory".to_string(),
            );
        }
        let memory_max = memory_max.ok_or_else(|| "Missing memory_max".to_string())?;
        let pids_max = pids_max.ok_or_else(|| "Missing pids_max".to_string())?;
        let cpu_quota = cpu_quota.ok_or_else(|| "Missing cpu_quota".to_string())?;
        let max_open_fds = max_open_fds.ok_or_else(|| "Missing max_open_fds".to_string())?;
        if memory_max == 0 || pids_max == 0 || cpu_quota == 0 || max_open_fds == 0 {
            return Err("Supervisor resource limits must be strictly positive".to_string());
        }
        let binary_meta = fs::symlink_metadata(&binary)
            .map_err(|e| format!("Inspect candidate binary failed: {e}"))?;
        if !binary_meta.file_type().is_file() {
            return Err(
                "Candidate binary must be a regular file, not a symlink or special file"
                    .to_string(),
            );
        }
        let canonical_base = fs::canonicalize(&sandbox_base)
            .map_err(|e| format!("Resolve sandbox run directory failed: {e}"))?;
        let canonical_binary = fs::canonicalize(&binary)
            .map_err(|e| format!("Resolve candidate binary failed: {e}"))?;
        if !canonical_binary.starts_with(&canonical_base) {
            return Err(
                "Candidate binary resolves outside the validated run directory".to_string(),
            );
        }
        Ok(Spec {
            run_id,
            binary,
            sandbox_base,
            evidence_out,
            memory_max,
            pids_max,
            cpu_quota,
            max_open_fds,
            max_disk_bytes: max_disk_bytes.ok_or_else(|| "Missing max_disk_bytes".to_string())?,
            max_file_size: max_file_size.ok_or_else(|| "Missing max_file_size".to_string())?,
            strict: strict.ok_or_else(|| "Missing strict".to_string())?,
            ro_libs,
            envs,
            args,
        })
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

    fn write_userns_maps(
        pid: libc::pid_t,
        uid: libc::uid_t,
        gid: libc::gid_t,
    ) -> Result<(), String> {
        let base = PathBuf::from(format!("/proc/{pid}"));
        fs::write(base.join("setgroups"), "deny").map_err(|e| format!("setgroups failed: {e}"))?;
        fs::write(base.join("uid_map"), format!("0 {uid} 1"))
            .map_err(|e| format!("uid_map failed: {e}"))?;
        fs::write(base.join("gid_map"), format!("0 {gid} 1"))
            .map_err(|e| format!("gid_map failed: {e}"))?;
        Ok(())
    }

    fn open_dir_cloexec(path: &Path) -> Result<OwnedFd, String> {
        let c = CString::new(path.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
        let fd = unsafe {
            libc::open(
                c.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(format!("open('{}') failed", path.display()));
        }
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    fn create_cloexec_pipe() -> Result<(OwnedFd, OwnedFd), String> {
        let mut fds = [0 as libc::c_int; 2];
        if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } < 0 {
            return Err("pipe2 failed".to_string());
        }
        Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
    }

    fn write_all_fd(fd: libc::c_int, buf: &[u8]) -> Result<(), String> {
        let mut written = 0usize;
        while written < buf.len() {
            let n = unsafe {
                libc::write(
                    fd,
                    buf[written..].as_ptr() as *const libc::c_void,
                    buf.len() - written,
                )
            };
            if n < 0 {
                if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                return Err(format!("write failed: {}", std::io::Error::last_os_error()));
            }
            if n == 0 {
                return Err("write returned 0 bytes before buffer completion".to_string());
            }
            written += n as usize;
        }
        Ok(())
    }

    fn read_exact_fd(fd: libc::c_int, buf: &mut [u8]) -> Result<(), ()> {
        let mut read_total = 0usize;
        while read_total < buf.len() {
            let n = unsafe {
                libc::read(
                    fd,
                    buf[read_total..].as_mut_ptr() as *mut libc::c_void,
                    buf.len() - read_total,
                )
            };
            if n < 0 {
                if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                return Err(());
            }
            if n == 0 {
                return Err(());
            }
            read_total += n as usize;
        }
        Ok(())
    }

    fn wait_pidfd_and_reap(pidfd: libc::c_int, pid: libc::pid_t) -> Result<i32, String> {
        let mut pfds = [
            libc::pollfd {
                fd: pidfd,
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: 0, // Tier 0 control pipe: POLLHUP triggers immediate teardown on Tier 0 drop
                events: libc::POLLIN | libc::POLLHUP,
                revents: 0,
            },
        ];
        loop {
            let rc = unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as libc::nfds_t, -1) };
            if rc < 0 {
                if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                return Err("poll(pidfd) failed".to_string());
            }
            if (pfds[0].revents & (libc::POLLIN | libc::POLLERR | libc::POLLHUP)) != 0 {
                break;
            }
            if (pfds[1].revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL)) != 0 {
                unsafe {
                    libc::kill(pid, libc::SIGKILL);
                }
                break;
            }
        }
        let mut status: libc::c_int = 0;
        loop {
            let wrc = unsafe { libc::waitpid(pid, &mut status, 0) };
            if wrc < 0 {
                if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                return Err(format!(
                    "waitpid({pid}) failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
            break;
        }
        if libc::WIFEXITED(status) {
            Ok(libc::WEXITSTATUS(status))
        } else {
            Ok(1)
        }
    }

    fn kill_cgroup_tree(cgroup_dir: &Path) -> Result<(), String> {
        if !cgroup_dir.exists() {
            return Ok(());
        }
        let kill_file = cgroup_dir.join("cgroup.kill");
        if kill_file.exists() {
            fs::write(&kill_file, "1").map_err(|e| format!("Failed writing cgroup.kill: {e}"))?;
            let procs_file = cgroup_dir.join("cgroup.procs");
            for _ in 0..8 {
                let procs = fs::read_to_string(&procs_file)
                    .map_err(|e| format!("Failed verifying cgroup.procs after kill: {e}"))?;
                if procs.lines().all(|line| line.trim().is_empty()) {
                    return Ok(());
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            return Err("cgroup still contains processes after cgroup.kill".to_string());
        }

        let procs_file = cgroup_dir.join("cgroup.procs");
        for _ in 0..8 {
            let procs = fs::read_to_string(&procs_file)
                .map_err(|e| format!("Failed reading cgroup.procs during cleanup: {e}"))?;
            let pids: Vec<libc::pid_t> = procs
                .lines()
                .map(|line| {
                    line.trim()
                        .parse::<libc::pid_t>()
                        .map_err(|e| format!("Invalid PID in cgroup.procs during cleanup: {e}"))
                })
                .collect::<Result<_, _>>()?;
            if pids.is_empty() {
                return Ok(());
            }
            for pid in pids {
                if unsafe { libc::kill(pid, libc::SIGKILL) } < 0 {
                    let error = std::io::Error::last_os_error();
                    if error.raw_os_error() != Some(libc::ESRCH) {
                        return Err(format!("Failed to kill cgroup process {pid}: {error}"));
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let remaining = fs::read_to_string(procs_file)
            .map_err(|e| format!("Failed verifying cgroup.procs after cleanup: {e}"))?;
        if remaining.lines().any(|line| !line.trim().is_empty()) {
            return Err("cgroup still contains processes after bounded cleanup".to_string());
        }
        Ok(())
    }
}

fn main() {
    #[cfg(target_os = "linux")]
    {
        let args: Vec<String> = std::env::args().skip(1).collect();
        match linux_supervisor::run(args) {
            Ok(code) => std::process::exit(code),
            Err(err) => {
                eprintln!("syntra-sandbox-supervisor error: {err}");
                std::process::exit(126);
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        eprintln!(
            "syntra-sandbox-supervisor is only active on Linux hosts (current OS: {})",
            std::env::consts::OS
        );
        std::process::exit(1);
    }
}
