use std::fs;
use std::path::{Component, Path};

/// Accepts only opaque, single-component sandbox identifiers. These IDs are
/// used in filesystem and cgroup paths, so path syntax is never meaningful.
pub fn validate_sandbox_identifier(value: &str) -> Result<(), String> {
    let bytes = value.as_bytes();
    if bytes.is_empty()
        || bytes.len() > 128
        || !bytes[0].is_ascii_alphanumeric()
        || !bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
    {
        return Err("sandbox identifier must be 1-128 ASCII letters, digits, '_' or '-' and start with a letter or digit".to_string());
    }
    Ok(())
}

/// Creates and verifies an owner-only `/tmp/syntra_sandbox/<run_id>` tree.
/// Refuses symlinks and directories owned by another user before any child
/// artifact is written beneath this location.
pub fn ensure_private_sandbox_dir(run_id: &str) -> Result<std::path::PathBuf, String> {
    validate_sandbox_identifier(run_id)?;
    let root = std::env::temp_dir().join("syntra_sandbox");
    ensure_owned_private_dir(&root)?;
    let run_dir = root.join(run_id);
    ensure_owned_private_dir(&run_dir)?;
    Ok(run_dir)
}

/// Creates a private candidate directory below an already validated run.
pub fn ensure_private_candidate_dir(
    run_id: &str,
    candidate_id: &str,
) -> Result<std::path::PathBuf, String> {
    validate_sandbox_identifier(candidate_id)?;
    let run_dir = ensure_private_sandbox_dir(run_id)?;
    let candidate_dir = run_dir.join(candidate_id);
    ensure_owned_private_dir(&candidate_dir)?;
    Ok(candidate_dir)
}

/// Verifies a candidate executable is a regular, non-symlink file contained in
/// the validated private run directory.
pub fn validate_sandbox_binary_path(binary_path: &Path, run_id: &str) -> Result<(), String> {
    let run_dir = ensure_private_sandbox_dir(run_id)?;
    let metadata = fs::symlink_metadata(binary_path).map_err(|e| {
        format!(
            "Cannot inspect candidate binary '{}': {e}",
            binary_path.display()
        )
    })?;
    if !metadata.file_type().is_file() {
        return Err(format!(
            "Candidate binary '{}' must be a regular file, not a symlink or special file",
            binary_path.display()
        ));
    }
    let canonical_run_dir = fs::canonicalize(&run_dir).map_err(|e| {
        format!(
            "Cannot resolve sandbox directory '{}': {e}",
            run_dir.display()
        )
    })?;
    let canonical_binary = fs::canonicalize(binary_path).map_err(|e| {
        format!(
            "Cannot resolve candidate binary '{}': {e}",
            binary_path.display()
        )
    })?;
    if !canonical_binary.starts_with(&canonical_run_dir) {
        return Err(format!(
            "Candidate binary '{}' is outside the sandbox run directory",
            binary_path.display()
        ));
    }
    Ok(())
}

#[cfg(unix)]
fn ensure_owned_private_dir(path: &Path) -> Result<(), String> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::DirBuilderExt;

    let open_and_verify = |path: &Path| -> Result<(), String> {
        let c_path = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| format!("NUL byte in sandbox directory '{}'", path.display()))?;
        let fd = unsafe {
            libc::open(
                c_path.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(format!(
                "Cannot securely open sandbox directory '{}' without following symlinks: {}",
                path.display(),
                std::io::Error::last_os_error()
            ));
        }
        let res = unsafe {
            let mut st: libc::stat = std::mem::zeroed();
            if libc::fstat(fd, &mut st) != 0 {
                Err(format!(
                    "Cannot fstat sandbox directory '{}': {}",
                    path.display(),
                    std::io::Error::last_os_error()
                ))
            } else if (st.st_mode & libc::S_IFMT) != libc::S_IFDIR {
                Err(format!(
                    "Sandbox path '{}' is not a real directory",
                    path.display()
                ))
            } else if st.st_uid != libc::geteuid() {
                Err(format!(
                    "Sandbox directory '{}' is not owned by the current user",
                    path.display()
                ))
            } else if libc::fchmod(fd, 0o700) != 0 {
                Err(format!(
                    "Cannot restrict sandbox directory '{}': {}",
                    path.display(),
                    std::io::Error::last_os_error()
                ))
            } else {
                Ok(())
            }
        };
        unsafe {
            libc::close(fd);
        }
        res
    };

    match fs::symlink_metadata(path) {
        Ok(_) => open_and_verify(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut builder = fs::DirBuilder::new();
            builder.mode(0o700);
            match builder.create(path) {
                Ok(()) => {}
                Err(create_err) if create_err.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(create_err) => {
                    return Err(format!(
                        "Cannot create sandbox directory '{}': {create_err}",
                        path.display()
                    ));
                }
            }
            open_and_verify(path)
        }
        Err(e) => Err(format!(
            "Cannot inspect sandbox directory '{}': {e}",
            path.display()
        )),
    }
}

/// Returns `true` if `key` is a protected host/linker/runtime environment variable that
/// candidate processes must never override inside a sandbox.
pub fn is_blocked_sandbox_env_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    matches!(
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
            | "GLIBC_TUNABLES"
            | "GCONV_PATH"
            | "HOSTALIASES"
            | "NODE_OPTIONS"
            | "SHELLOPTS"
            | "PS4"
    ) || upper.starts_with("LD_")
        || upper.starts_with("DYLD_")
        || upper.starts_with("PYTHON")
}

/// Validates a per-run Tier 1 spec or evidence filename of the form
/// `<prefix>_<pid>_<nonce>_<seq>.txt` (or exact `<prefix>.txt`).
pub fn is_valid_tier1_run_filename(file_name: &str, prefix: &str) -> bool {
    if file_name == format!("{prefix}.txt") {
        return true;
    }
    let Some(rest) = file_name.strip_prefix(&format!("{prefix}_")) else {
        return false;
    };
    let Some(body) = rest.strip_suffix(".txt") else {
        return false;
    };
    let mut parts = body.split('_');
    let (Some(p1), Some(p2), Some(p3), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    !p1.is_empty()
        && !p2.is_empty()
        && !p3.is_empty()
        && p1.bytes().all(|b| b.is_ascii_digit())
        && p2.bytes().all(|b| b.is_ascii_digit())
        && p3.bytes().all(|b| b.is_ascii_digit())
}

#[cfg(not(unix))]
fn ensure_owned_private_dir(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_dir() => Ok(()),
        Ok(_) => Err(format!(
            "Sandbox path '{}' is not a real directory",
            path.display()
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => fs::create_dir(path)
            .map_err(|e| format!("Cannot create sandbox directory '{}': {e}", path.display())),
        Err(e) => Err(format!(
            "Cannot inspect sandbox directory '{}': {e}",
            path.display()
        )),
    }
}

// ============================================================================
// AUD-01: Fail-Closed Cgroups v2 Configuration & Read-Back Verification
// ============================================================================

/// Mandatory cgroups v2 ceilings and controls required for Linux sandbox runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CgroupLimitsSpec {
    pub memory_max: usize,
    pub swap_max: usize,
    pub oom_group: u8,
    pub pids_max: u32,
    pub cpu_quota_us: u64,
    pub cpu_period_us: u64,
}

impl CgroupLimitsSpec {
    pub fn cpu_max_string(&self) -> String {
        format!("{} {}", self.cpu_quota_us, self.cpu_period_us)
    }
}

/// Validates that a cgroup control file read-back matches the configured value.
pub fn validate_cgroup_readback(
    control_name: &str,
    expected: &str,
    observed_raw: &str,
) -> Result<(), String> {
    let observed = observed_raw.trim();
    if observed != expected.trim() {
        return Err(format!(
            "cgroup control '{control_name}' read-back mismatch: expected '{}', observed '{}'",
            expected.trim(),
            observed
        ));
    }
    Ok(())
}

/// Creates a cgroup directory, writes every mandatory control file, reads back
/// and verifies every effective value, and cleans up on any failure.
pub fn configure_and_verify_cgroup_dir(
    cgroup_dir: &Path,
    spec: &CgroupLimitsSpec,
) -> Result<String, String> {
    if let Err(error) = fs::create_dir_all(cgroup_dir) {
        let primary = format!("Failed creating cgroup '{}': {error}", cgroup_dir.display());
        return match remove_partial_cgroup(cgroup_dir) {
            Ok(()) => Err(primary),
            Err(cleanup) if cleanup.kind() == std::io::ErrorKind::NotFound => Err(primary),
            Err(cleanup) => Err(format!(
                "{primary}; cleanup of partially created cgroup '{}' also failed: {cleanup}",
                cgroup_dir.display()
            )),
        };
    }

    let result = (|| -> Result<String, String> {
        let mem_str = spec.memory_max.to_string();
        let swap_str = spec.swap_max.to_string();
        let oom_str = spec.oom_group.to_string();
        let pids_str = spec.pids_max.to_string();
        let cpu_str = spec.cpu_max_string();

        let controls = [
            ("memory.max", mem_str.as_str()),
            ("memory.swap.max", swap_str.as_str()),
            ("memory.oom.group", oom_str.as_str()),
            ("pids.max", pids_str.as_str()),
            ("cpu.max", cpu_str.as_str()),
        ];

        for (name, expected) in controls {
            let path = cgroup_dir.join(name);
            fs::write(&path, expected).map_err(|e| {
                format!(
                    "Failed writing mandatory cgroup control '{}': {e}",
                    path.display()
                )
            })?;
            let read_back = fs::read_to_string(&path).map_err(|e| {
                format!(
                    "Failed reading back mandatory cgroup control '{}': {e}",
                    path.display()
                )
            })?;
            validate_cgroup_readback(name, expected, &read_back)?;
        }

        Ok(format!(
            "memory.max={mem_str};memory.swap.max={swap_str};memory.oom.group={oom_str};pids.max={pids_str};cpu.max={cpu_str}"
        ))
    })();

    match result {
        Ok(evidence) => Ok(evidence),
        Err(primary) => match remove_partial_cgroup(cgroup_dir) {
            Ok(()) => Err(primary),
            Err(cleanup) if cleanup.kind() == std::io::ErrorKind::NotFound => Err(primary),
            Err(cleanup) => Err(format!(
                "{primary}; cleanup of partial cgroup '{}' also failed: {cleanup}",
                cgroup_dir.display()
            )),
        },
    }
}

fn remove_partial_cgroup(cgroup_dir: &Path) -> std::io::Result<()> {
    match fs::remove_dir(cgroup_dir) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        // Cgroup cleanup must never recurse: a populated cgroup or a cleanup
        // failure has to remain visible to the caller and supervisor evidence.
        Err(error) => Err(error),
    }
}

/// Removes an empty capability-probe cgroup and surfaces cleanup failures.
/// Unlike fixture cleanup, this never recursively removes entries from cgroupfs.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn cleanup_probe_cgroup_dir(cgroup_dir: &Path) -> Result<(), String> {
    match fs::remove_dir(cgroup_dir) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "Cannot remove cgroup probe directory '{}': {error}",
            cgroup_dir.display()
        )),
    }
}

// ============================================================================
// AUD-02: Root Filesystem Allowlist Validation & Mount Topology Verification
// ============================================================================

/// Rejects non-canonical or traversal-containing paths before mount operations.
pub fn validate_allowlist_path(path: &Path) -> Result<(), String> {
    if !path.is_absolute() {
        return Err(format!(
            "Allowlist path '{}' must be absolute",
            path.display()
        ));
    }
    for comp in path.components() {
        if matches!(comp, Component::ParentDir | Component::CurDir) {
            return Err(format!(
                "Allowlist path '{}' contains forbidden traversal component",
                path.display()
            ));
        }
    }
    Ok(())
}

/// Restricts runtime library mounts to canonical system library roots.
/// Callers must canonicalize the input first so symlink targets are checked.
pub fn validate_approved_system_library_path(path: &Path) -> Result<(), String> {
    validate_allowlist_path(path)?;
    const APPROVED_ROOTS: [&str; 4] = ["/lib", "/lib64", "/usr/lib", "/usr/lib64"];
    if APPROVED_ROOTS.iter().any(|root| path.starts_with(root)) {
        Ok(())
    } else {
        Err(format!(
            "Runtime library '{}' is outside approved system library roots",
            path.display()
        ))
    }
}

/// Builds a sorted Unicode environment block for Windows guarded children.
/// Only base runtime values and explicit caller values are included; inherited
/// process variables are never copied. The returned block is double-NUL-terminated.
pub fn build_windows_environment_block(
    system_root: &str,
    sandbox_temp: &str,
    configured: &[(String, String)],
) -> Result<Vec<u16>, String> {
    use std::collections::BTreeMap;

    if system_root.is_empty()
        || system_root.contains('\0')
        || sandbox_temp.is_empty()
        || sandbox_temp.contains('\0')
    {
        return Err("Windows runtime environment contains an invalid path value".to_string());
    }

    let mut vars: BTreeMap<String, (String, String)> = BTreeMap::new();
    for (key, value) in [
        ("SystemRoot", system_root.to_string()),
        ("WINDIR", system_root.to_string()),
        ("PATH", format!("{system_root}\\System32")),
        ("TEMP", sandbox_temp.to_string()),
        ("TMP", sandbox_temp.to_string()),
    ] {
        vars.insert(key.to_ascii_lowercase(), (key.to_string(), value));
    }

    for (key, value) in configured {
        let valid_key = !key.is_empty()
            && key.bytes().enumerate().all(|(i, byte)| {
                if i == 0 {
                    byte.is_ascii_alphabetic() || byte == b'_'
                } else {
                    byte.is_ascii_alphanumeric() || byte == b'_'
                }
            });
        if !valid_key || value.contains('\0') {
            return Err(
                "Configured Windows environment contains an invalid name or NUL value".to_string(),
            );
        }
        let folded = key.to_ascii_lowercase();
        if matches!(
            folded.as_str(),
            "systemroot" | "windir" | "path" | "temp" | "tmp"
        ) {
            return Err(format!(
                "Configured environment variable '{key}' overrides a protected Windows runtime variable"
            ));
        }
        if vars.contains_key(&folded) {
            return Err(format!(
                "Duplicate configured Windows environment variable '{key}'"
            ));
        }
        vars.insert(folded, (key.clone(), value.clone()));
    }

    let mut required_units = 1usize;
    for (key, value) in vars.values() {
        required_units = required_units
            .saturating_add(key.encode_utf16().count())
            .saturating_add(1)
            .saturating_add(value.encode_utf16().count())
            .saturating_add(1);
        if required_units > 32_767 {
            return Err(
                "Windows environment block exceeds the 32,767 UTF-16 code-unit limit".to_string(),
            );
        }
    }

    let mut block = Vec::with_capacity(required_units);
    for (_, (key, value)) in vars {
        block.extend(key.encode_utf16());
        block.push(b'=' as u16);
        block.extend(value.encode_utf16());
        block.push(0);
    }
    block.push(0);
    Ok(block)
}

/// Builds a NUL-terminated UTF-16 Windows command line conforming to the
/// Microsoft C/C++ runtime and `CommandLineToArgvW` quoting rules:
/// - Every argument (including empty strings) is wrapped in double quotes so
///   whitespace, tabs, and empty arguments preserve exact boundaries.
/// - Runs of `N` backslashes immediately preceding `"` are emitted as `2*N + 1`
///   backslashes followed by `"`.
/// - Runs of `N` trailing backslashes at the end of an argument are emitted as
///   `2*N` backslashes before the closing `"`.
/// - Runs of backslashes not followed by `"` are emitted literally.
/// - Rejects embedded NULs and enforces the 32,767 UTF-16 code-unit Win32 limit
///   (including the terminating NUL).
pub fn build_windows_command_line_utf16(
    executable_utf16: &[u16],
    args: &[String],
) -> Result<Vec<u16>, String> {
    fn quoted_len(units: impl Iterator<Item = u16>) -> usize {
        let mut len = 2usize; // Opening and closing quotes.
        let mut slash_run = 0usize;
        for unit in units {
            len = len.saturating_add(1);
            if unit == b'\\' as u16 {
                slash_run = slash_run.saturating_add(1);
            } else if unit == b'"' as u16 {
                len = len.saturating_add(slash_run.saturating_add(1));
                slash_run = 0;
            } else {
                slash_run = 0;
            }
        }
        len.saturating_add(slash_run)
    }

    fn append_quoted(arg: &[u16], out: &mut Vec<u16>) {
        out.push(b'"' as u16);
        let mut slashes = 0usize;
        for &unit in arg {
            if unit == b'\\' as u16 {
                slashes += 1;
                continue;
            }
            if unit == b'"' as u16 {
                out.extend(std::iter::repeat_n(
                    b'\\' as u16,
                    slashes.saturating_mul(2) + 1,
                ));
                out.push(unit);
            } else {
                out.extend(std::iter::repeat_n(b'\\' as u16, slashes));
                out.push(unit);
            }
            slashes = 0;
        }
        out.extend(std::iter::repeat_n(b'\\' as u16, slashes.saturating_mul(2)));
        out.push(b'"' as u16);
    }

    if executable_utf16.is_empty() {
        return Err("Windows executable path cannot be empty".to_string());
    }
    if executable_utf16.contains(&0) || args.iter().any(|arg| arg.contains('\0')) {
        return Err("Windows executable path or argument contains a NUL character".to_string());
    }

    let mut command_len = quoted_len(executable_utf16.iter().copied());
    for arg in args {
        command_len = command_len
            .saturating_add(1) // Space separator.
            .saturating_add(quoted_len(arg.encode_utf16()));
    }
    if command_len > 32_766 {
        return Err("Windows command line exceeds the 32,767 UTF-16 code-unit limit".to_string());
    }

    let mut command = Vec::with_capacity(command_len + 1);
    append_quoted(executable_utf16, &mut command);
    for arg in args {
        command.push(b' ' as u16);
        let wide: Vec<u16> = arg.encode_utf16().collect();
        append_quoted(&wide, &mut command);
    }
    command.push(0);
    Ok(command)
}

#[derive(Debug, Clone)]
pub struct MountInfoEntry {
    pub root: String,
    pub mount_point: String,
    pub mount_options: Vec<String>,
    pub fs_type: String,
    pub source: String,
    pub super_options: Vec<String>,
}

impl MountInfoEntry {
    pub fn has_option(&self, opt: &str) -> bool {
        self.mount_options.iter().any(|o| o == opt) || self.super_options.iter().any(|o| o == opt)
    }
}

/// Parses Linux `/proc/self/mountinfo` entries.
pub fn parse_mountinfo(raw: &str) -> Result<Vec<MountInfoEntry>, String> {
    let mut entries = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((lhs, rhs)) = trimmed.split_once(" - ") else {
            return Err(format!(
                "Malformed mountinfo line (missing ' - '): {trimmed}"
            ));
        };
        let lfields: Vec<&str> = lhs.split_whitespace().collect();
        let rfields: Vec<&str> = rhs.split_whitespace().collect();
        if lfields.len() < 6 || rfields.len() < 3 {
            return Err(format!("Malformed mountinfo fields: {trimmed}"));
        }
        entries.push(MountInfoEntry {
            root: lfields[3].to_string(),
            mount_point: lfields[4].to_string(),
            mount_options: lfields[5].split(',').map(ToString::to_string).collect(),
            fs_type: rfields[0].to_string(),
            source: rfields[1].to_string(),
            super_options: rfields[2].split(',').map(ToString::to_string).collect(),
        });
    }
    Ok(entries)
}

/// Verifies the final pivoted container mount topology against `AUD-02` invariants.
pub fn verify_mountinfo_topology(
    mountinfo_raw: &str,
    expected_ro_libs: &[&Path],
) -> Result<String, String> {
    let entries = parse_mountinfo(mountinfo_raw)?;
    if entries.iter().any(|e| e.mount_point == "/.pivot_old") {
        return Err("Host pivot directory '/.pivot_old' is still mounted".to_string());
    }

    let root = entries
        .iter()
        .rfind(|e| e.mount_point == "/")
        .ok_or_else(|| "Container root '/' mount entry missing".to_string())?;
    if root.fs_type != "tmpfs" || !root.has_option("ro") {
        return Err(format!(
            "Container root '/' must be read-only tmpfs (found fs={}, opts={:?}, super={:?})",
            root.fs_type, root.mount_options, root.super_options
        ));
    }

    let tmp_mnt = entries
        .iter()
        .rfind(|e| e.mount_point == "/tmp")
        .ok_or_else(|| "Isolated '/tmp' mount missing".to_string())?;
    if tmp_mnt.fs_type != "tmpfs"
        || !tmp_mnt.has_option("noexec")
        || !tmp_mnt.has_option("nosuid")
        || !tmp_mnt.has_option("nodev")
    {
        return Err(format!(
            "'/tmp' must be tmpfs with noexec,nosuid,nodev (found fs={}, opts={:?})",
            tmp_mnt.fs_type, tmp_mnt.mount_options
        ));
    }

    let proc_mnt = entries
        .iter()
        .rfind(|e| e.mount_point == "/proc")
        .ok_or_else(|| "Isolated '/proc' mount missing".to_string())?;
    if proc_mnt.fs_type != "proc"
        || !proc_mnt.has_option("noexec")
        || !proc_mnt.has_option("nosuid")
        || !proc_mnt.has_option("nodev")
    {
        return Err(format!(
            "'/proc' must be proc with noexec,nosuid,nodev (found fs={}, opts={:?})",
            proc_mnt.fs_type, proc_mnt.mount_options
        ));
    }

    let proc_sys = entries
        .iter()
        .rfind(|e| e.mount_point == "/proc/sys")
        .ok_or_else(|| "'/proc/sys' read-only mask mount missing".to_string())?;
    if !proc_sys.has_option("ro") {
        return Err("'/proc/sys' is not mounted read-only".to_string());
    }

    let sysrq_mask = entries
        .iter()
        .rfind(|e| e.mount_point == "/proc/sysrq-trigger")
        .ok_or_else(|| "'/proc/sysrq-trigger' mask mount missing".to_string())?;
    if sysrq_mask.fs_type != "tmpfs"
        || sysrq_mask.root != "/sysrq-mask"
        || !sysrq_mask.has_option("ro")
        || !sysrq_mask.has_option("nodev")
        || !sysrq_mask.has_option("nosuid")
        || !sysrq_mask.has_option("noexec")
    {
        return Err(format!(
            "'/proc/sysrq-trigger' must be masked by a read-only tmpfs file (found root={}, fs={}, opts={:?})",
            sysrq_mask.root, sysrq_mask.fs_type, sysrq_mask.mount_options
        ));
    }

    let dev_mnt = entries
        .iter()
        .rfind(|e| e.mount_point == "/dev")
        .ok_or_else(|| "Minimal '/dev' tmpfs mount missing".to_string())?;
    if dev_mnt.fs_type != "tmpfs" || !dev_mnt.has_option("nosuid") || !dev_mnt.has_option("noexec")
    {
        return Err(format!(
            "'/dev' must be tmpfs with nosuid,noexec (found fs={}, opts={:?})",
            dev_mnt.fs_type, dev_mnt.mount_options
        ));
    }

    for dev_node in ["/dev/null", "/dev/zero", "/dev/urandom"] {
        if !entries.iter().any(|e| e.mount_point == dev_node) {
            return Err(format!("Minimal device mount '{dev_node}' missing"));
        }
    }

    for lib in expected_ro_libs {
        let lib_str = lib.to_string_lossy();
        let found = entries
            .iter()
            .rfind(|e| e.mount_point == lib_str.as_ref())
            .ok_or_else(|| format!("Allowlisted library '{lib_str}' not mounted"))?;
        if !found.has_option("ro") {
            return Err(format!(
                "Allowlisted library '{lib_str}' is not mounted read-only"
            ));
        }
    }

    Ok(format!(
        "mounts={};root=ro_tmpfs;/tmp=noexec_nosuid_nodev;/proc/sys=ro;/proc/sysrq-trigger=masked_ro;/dev=minimal",
        entries.len()
    ))
}

// ============================================================================
// AUD-03: Pure Netlink Wire Request Builders & Verification Parsers
// ============================================================================

pub const NLMSG_NOOP: u16 = 1;
pub const NLMSG_ERROR: u16 = 2;
pub const NLMSG_DONE: u16 = 3;
pub const RTM_NEWLINK: u16 = 16;
pub const RTM_GETLINK: u16 = 18;
pub const RTM_NEWROUTE: u16 = 24;
pub const RTM_GETROUTE: u16 = 26;
pub const NLM_F_REQUEST: u16 = 0x01;
pub const NLM_F_DUMP: u16 = 0x300;
pub const IFLA_IFNAME: u16 = 3;
pub const IFF_UP: u32 = 0x1;
pub const IFF_RUNNING: u32 = 0x40;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetlinkLinkInfo {
    pub index: i32,
    pub flags: u32,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetlinkRouteInfo {
    pub family: u8,
    pub dst_len: u8,
    pub table: u8,
    pub route_type: u8,
}

pub fn build_netlink_getlink_request(seq: u32) -> Vec<u8> {
    // nlmsghdr (16 bytes) + ifinfomsg (16 bytes) = 32 bytes
    let mut buf = Vec::with_capacity(32);
    buf.extend_from_slice(&32u32.to_ne_bytes());
    buf.extend_from_slice(&RTM_GETLINK.to_ne_bytes());
    buf.extend_from_slice(&(NLM_F_REQUEST | NLM_F_DUMP).to_ne_bytes());
    buf.extend_from_slice(&seq.to_ne_bytes());
    buf.extend_from_slice(&0u32.to_ne_bytes()); // nlmsg_pid = 0 (kernel)
    buf.resize(32, 0);
    buf
}

pub fn build_netlink_getroute_request(seq: u32) -> Vec<u8> {
    // nlmsghdr (16 bytes) + rtmsg (12 bytes) = 28 bytes
    let mut buf = Vec::with_capacity(28);
    buf.extend_from_slice(&28u32.to_ne_bytes());
    buf.extend_from_slice(&RTM_GETROUTE.to_ne_bytes());
    buf.extend_from_slice(&(NLM_F_REQUEST | NLM_F_DUMP).to_ne_bytes());
    buf.extend_from_slice(&seq.to_ne_bytes());
    buf.extend_from_slice(&0u32.to_ne_bytes());
    buf.resize(28, 0);
    buf
}

/// Parses Netlink `RTM_GETLINK` dump responses, returning `(links, saw_done)`.
pub fn parse_netlink_links(buf: &[u8]) -> Result<(Vec<NetlinkLinkInfo>, bool), String> {
    let mut links = Vec::new();
    let mut saw_done = false;
    let mut off = 0usize;

    while off + 16 <= buf.len() {
        let len = u32::from_ne_bytes(buf[off..off + 4].try_into().unwrap()) as usize;
        let msg_type = u16::from_ne_bytes(buf[off + 4..off + 6].try_into().unwrap());
        if len < 16 || off + len > buf.len() {
            return Err(format!(
                "Truncated or invalid Netlink link header at offset {off} (len={len}, buf={})",
                buf.len()
            ));
        }

        let payload = &buf[off + 16..off + len];
        match msg_type {
            NLMSG_NOOP => {}
            NLMSG_DONE => {
                saw_done = true;
                break;
            }
            NLMSG_ERROR => {
                if payload.len() < 4 {
                    return Err("Malformed NLMSG_ERROR frame".to_string());
                }
                let errno = i32::from_ne_bytes(payload[0..4].try_into().unwrap());
                if errno != 0 {
                    return Err(format!("Netlink RTM_GETLINK kernel error: {errno}"));
                }
            }
            RTM_NEWLINK => {
                if payload.len() < 16 {
                    return Err("Truncated ifinfomsg payload".to_string());
                }
                let ifi_index = i32::from_ne_bytes(payload[4..8].try_into().unwrap());
                let ifi_flags = u32::from_ne_bytes(payload[8..12].try_into().unwrap());
                let mut ifname = None;

                let mut aoff = 16usize;
                while aoff + 4 <= payload.len() {
                    let rta_len =
                        u16::from_ne_bytes(payload[aoff..aoff + 2].try_into().unwrap()) as usize;
                    let rta_type =
                        u16::from_ne_bytes(payload[aoff + 2..aoff + 4].try_into().unwrap());
                    if rta_len < 4 || aoff + rta_len > payload.len() {
                        return Err("Truncated Netlink link attribute".to_string());
                    }
                    if rta_type == IFLA_IFNAME {
                        let raw_name = &payload[aoff + 4..aoff + rta_len];
                        let trimmed = raw_name.split(|&b| b == 0).next().unwrap_or(&[]);
                        ifname = Some(String::from_utf8_lossy(trimmed).into_owned());
                    }
                    aoff += (rta_len + 3) & !3;
                }

                let name = ifname.ok_or_else(|| {
                    format!("RTM_NEWLINK for interface index {ifi_index} missing IFLA_IFNAME")
                })?;
                links.push(NetlinkLinkInfo {
                    index: ifi_index,
                    flags: ifi_flags,
                    name,
                });
            }
            other => {
                return Err(format!(
                    "Unexpected Netlink message type {other} in link dump"
                ));
            }
        }

        off += (len + 3) & !3;
    }

    if off < buf.len() && !saw_done {
        return Err("Trailing unparsed bytes in Netlink link dump".to_string());
    }

    Ok((links, saw_done))
}

/// Parses Netlink `RTM_GETROUTE` dump responses, returning `(routes, saw_done)`.
pub fn parse_netlink_routes(buf: &[u8]) -> Result<(Vec<NetlinkRouteInfo>, bool), String> {
    let mut routes = Vec::new();
    let mut saw_done = false;
    let mut off = 0usize;

    while off + 16 <= buf.len() {
        let len = u32::from_ne_bytes(buf[off..off + 4].try_into().unwrap()) as usize;
        let msg_type = u16::from_ne_bytes(buf[off + 4..off + 6].try_into().unwrap());
        if len < 16 || off + len > buf.len() {
            return Err(format!(
                "Truncated or invalid Netlink route header at offset {off}"
            ));
        }
        let payload = &buf[off + 16..off + len];
        match msg_type {
            NLMSG_NOOP => {}
            NLMSG_DONE => {
                saw_done = true;
                break;
            }
            NLMSG_ERROR => {
                if payload.len() < 4 {
                    return Err("Malformed NLMSG_ERROR in route dump".to_string());
                }
                let errno = i32::from_ne_bytes(payload[0..4].try_into().unwrap());
                if errno != 0 {
                    return Err(format!("Netlink RTM_GETROUTE kernel error: {errno}"));
                }
            }
            RTM_NEWROUTE => {
                if payload.len() < 12 {
                    return Err("Truncated rtmsg payload".to_string());
                }
                routes.push(NetlinkRouteInfo {
                    family: payload[0],
                    dst_len: payload[1],
                    table: payload[4],
                    route_type: payload[7],
                });
            }
            other => {
                return Err(format!(
                    "Unexpected Netlink message type {other} in route dump"
                ));
            }
        }
        off += (len + 3) & !3;
    }

    if off < buf.len() && !saw_done {
        return Err("Trailing unparsed bytes in Netlink route dump".to_string());
    }

    Ok((routes, saw_done))
}

/// Strictly verifies that only `lo` exists, `lo` is DOWN (`IFF_UP` & `IFF_RUNNING` cleared),
/// and zero routes exist in the namespace.
pub fn verify_netlink_isolation(
    links: &[NetlinkLinkInfo],
    routes: &[NetlinkRouteInfo],
) -> Result<String, String> {
    if links.len() != 1 {
        let names: Vec<&str> = links.iter().map(|l| l.name.as_str()).collect();
        return Err(format!(
            "Expected strictly 1 interface ('lo'), observed {}: {:?}",
            links.len(),
            names
        ));
    }
    let lo = &links[0];
    if lo.name != "lo" {
        return Err(format!(
            "Expected interface 'lo', observed unexpected interface '{}'",
            lo.name
        ));
    }
    if (lo.flags & (IFF_UP | IFF_RUNNING)) != 0 {
        return Err(format!(
            "Loopback interface 'lo' must remain DOWN, observed flags=0x{:x}",
            lo.flags
        ));
    }
    if !routes.is_empty() {
        return Err(format!(
            "Network namespace routing table must be empty, observed {} route(s): {:?}",
            routes.len(),
            routes
        ));
    }
    Ok(format!(
        "netlink_links=[lo(flags=0x{:x})];netlink_routes=0",
        lo.flags
    ))
}

// ============================================================================
// AUD-04: Symbolic Seccomp-BPF Builder, Static Structural Validator & Simulator
// ============================================================================

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SockFilter {
    pub code: u16,
    pub jt: u8,
    pub jf: u8,
    pub k: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetArch {
    X86_64,
    Aarch64,
}

impl TargetArch {
    pub fn audit_arch(self) -> u32 {
        match self {
            Self::X86_64 => 0xC000_003E,
            Self::Aarch64 => 0xC000_00B7,
        }
    }

    pub fn denied_syscalls(self) -> &'static [u32] {
        match self {
            // io_uring_setup/enter/register, ptrace, process_vm_readv/writev,
            // bpf, unshare, setns, mount, umount2, pivot_root, kexec_load, kexec_file_load,
            // userfaultfd, open_tree, move_mount, fsopen, fsconfig, fsmount, fspick, clone3,
            // mount_setattr, memfd_create, execveat, chroot, add_key, request_key, keyctl,
            // perf_event_open, open_by_handle_at, personality
            Self::X86_64 => &[
                425, 426, 427, 101, 310, 311, 321, 272, 308, 165, 166, 155, 246, 320, 323, 428,
                429, 430, 431, 432, 433, 435, 442, 319, 322, 161, 248, 249, 250, 298, 304, 135,
            ],
            Self::Aarch64 => &[
                425, 426, 427, 117, 270, 271, 280, 97, 268, 40, 39, 41, 104, 294, 282, 428, 429,
                430, 431, 432, 433, 435, 442, 279, 281, 51, 217, 218, 219, 241, 265, 92,
            ],
        }
    }

    pub fn sys_socket(self) -> u32 {
        match self {
            Self::X86_64 => 41,
            Self::Aarch64 => 198,
        }
    }

    pub fn sys_clone(self) -> u32 {
        match self {
            Self::X86_64 => 56,
            Self::Aarch64 => 220,
        }
    }
}

pub const BPF_LD: u16 = 0x00;
pub const BPF_W: u16 = 0x00;
pub const BPF_ABS: u16 = 0x20;
pub const BPF_JMP: u16 = 0x05;
pub const BPF_JEQ: u16 = 0x10;
pub const BPF_JSET: u16 = 0x40;
pub const BPF_K: u16 = 0x00;
pub const BPF_RET: u16 = 0x06;
pub const SECCOMP_RET_ALLOW: u32 = 0x7FFF_0000;
pub const SECCOMP_RET_ERRNO_EPERM: u32 = 0x0005_0001; // SECCOMP_RET_ERRNO | EPERM(1)
/// Linux x86_64 x32 ABI syscall bit (`__X32_SYSCALL_BIT`).
pub const X32_SYSCALL_BIT: u32 = 0x4000_0000;
/// Bitmask of all Linux `CLONE_NEW*` namespace-creation flags (`NEWNS|NEWCGROUP|NEWUTS|NEWIPC|NEWUSER|NEWPID|NEWNET|NEWTIME`).
pub const CLONE_NEW_NAMESPACE_MASK: u32 = 0x7E02_0080;

enum SymbolicInsn {
    LdAbs(u32),
    Jeq { k: u32, jt: usize, jf: usize },
    Jset { k: u32, jt: usize, jf: usize },
    Ret(u32),
}

/// Builds a Seccomp-BPF filter verifying `AUDIT_ARCH`, rejecting x32 ABI syscalls on x86_64,
/// denying dangerous syscalls with `EPERM`, blocking `clone(CLONE_NEW*)` namespace escapes,
/// and restricting `socket()` strictly to `AF_UNIX` (domain 1).
pub fn build_seccomp_bpf_filter(arch: TargetArch, eperm_errno: u32) -> Vec<SockFilter> {
    let deny_ret = 0x0005_0000 | (eperm_errno & 0xFFFF);
    let deny_list = arch.denied_syscalls();
    const AF_UNIX_DOMAIN: u32 = 1;
    let check_x32 = matches!(arch, TargetArch::X86_64);

    // Compute exact label indices.
    let arch_load_idx = 0usize;
    let arch_check_idx = 1usize;
    let nr_load_idx = 2usize;
    let x32_check_idx = 3usize;
    let deny_start_idx = if check_x32 { 4usize } else { 3usize };
    let clone_cmp_idx = deny_start_idx + deny_list.len();
    let clone_arg0_load_idx = clone_cmp_idx + 1;
    let clone_ns_check_idx = clone_arg0_load_idx + 1;
    let socket_cmp_idx = clone_ns_check_idx + 1;
    let arg0_load_idx = socket_cmp_idx + 1;
    let domain_allow_check_idx = arg0_load_idx + 1;
    let allow_idx = domain_allow_check_idx + 1;
    let deny_idx = allow_idx + 1;

    let mut sym = Vec::with_capacity(deny_idx + 1);
    debug_assert_eq!(sym.len(), arch_load_idx);
    sym.push(SymbolicInsn::LdAbs(4)); // seccomp_data.arch
    debug_assert_eq!(sym.len(), arch_check_idx);
    sym.push(SymbolicInsn::Jeq {
        k: arch.audit_arch(),
        jt: nr_load_idx,
        jf: deny_idx,
    });
    debug_assert_eq!(sym.len(), nr_load_idx);
    sym.push(SymbolicInsn::LdAbs(0)); // seccomp_data.nr

    if check_x32 {
        debug_assert_eq!(sym.len(), x32_check_idx);
        sym.push(SymbolicInsn::Jset {
            k: X32_SYSCALL_BIT,
            jt: deny_idx,
            jf: deny_start_idx,
        });
    }

    for (i, &nr) in deny_list.iter().enumerate() {
        let next = deny_start_idx + i + 1;
        sym.push(SymbolicInsn::Jeq {
            k: nr,
            jt: deny_idx,
            jf: next,
        });
    }

    debug_assert_eq!(sym.len(), clone_cmp_idx);
    sym.push(SymbolicInsn::Jeq {
        k: arch.sys_clone(),
        jt: clone_arg0_load_idx,
        jf: socket_cmp_idx,
    });
    debug_assert_eq!(sym.len(), clone_arg0_load_idx);
    sym.push(SymbolicInsn::LdAbs(16)); // seccomp_data.args[0] (clone flags)
    debug_assert_eq!(sym.len(), clone_ns_check_idx);
    sym.push(SymbolicInsn::Jset {
        k: CLONE_NEW_NAMESPACE_MASK,
        jt: deny_idx,
        jf: allow_idx,
    });

    debug_assert_eq!(sym.len(), socket_cmp_idx);
    sym.push(SymbolicInsn::Jeq {
        k: arch.sys_socket(),
        jt: arg0_load_idx,
        jf: allow_idx,
    });
    debug_assert_eq!(sym.len(), arg0_load_idx);
    sym.push(SymbolicInsn::LdAbs(16)); // seccomp_data.args[0] (low 32-bit c_int domain on LE)
    debug_assert_eq!(sym.len(), domain_allow_check_idx);
    sym.push(SymbolicInsn::Jeq {
        k: AF_UNIX_DOMAIN,
        jt: allow_idx,
        jf: deny_idx,
    });

    debug_assert_eq!(sym.len(), allow_idx);
    sym.push(SymbolicInsn::Ret(SECCOMP_RET_ALLOW));
    debug_assert_eq!(sym.len(), deny_idx);
    sym.push(SymbolicInsn::Ret(deny_ret));

    sym.iter()
        .enumerate()
        .map(|(cur, insn)| match *insn {
            SymbolicInsn::LdAbs(k) => SockFilter {
                code: BPF_LD | BPF_W | BPF_ABS,
                jt: 0,
                jf: 0,
                k,
            },
            SymbolicInsn::Jeq { k, jt, jf } => SockFilter {
                code: BPF_JMP | BPF_JEQ | BPF_K,
                jt: (jt - (cur + 1)) as u8,
                jf: (jf - (cur + 1)) as u8,
                k,
            },
            SymbolicInsn::Jset { k, jt, jf } => SockFilter {
                code: BPF_JMP | BPF_JSET | BPF_K,
                jt: (jt - (cur + 1)) as u8,
                jf: (jf - (cur + 1)) as u8,
                k,
            },
            SymbolicInsn::Ret(k) => SockFilter {
                code: BPF_RET | BPF_K,
                jt: 0,
                jf: 0,
                k,
            },
        })
        .collect()
}

/// Validates that every jump target inside a BPF program stays strictly within bounds
/// and every execution path terminates in a `BPF_RET` instruction.
pub fn validate_bpf_program(prog: &[SockFilter]) -> Result<(), String> {
    if prog.is_empty() || prog.len() > 4096 {
        return Err(format!("Invalid BPF program length {}", prog.len()));
    }
    for (idx, insn) in prog.iter().enumerate() {
        let class = insn.code & 0x07;
        if class == BPF_JMP {
            let t_target = idx + 1 + insn.jt as usize;
            let f_target = idx + 1 + insn.jf as usize;
            if t_target >= prog.len() || f_target >= prog.len() {
                return Err(format!(
                    "BPF jump out of bounds at insn {idx}: jt->{t_target}, jf->{f_target}, len={}",
                    prog.len()
                ));
            }
        }
    }
    let last_class = prog[prog.len() - 1].code & 0x07;
    if last_class != BPF_RET {
        return Err("BPF program does not end with BPF_RET".to_string());
    }
    Ok(())
}

/// Pure software evaluator simulating Linux kernel Seccomp-BPF execution.
pub fn eval_seccomp_bpf(prog: &[SockFilter], arch: u32, nr: u32, arg0: u32) -> Result<u32, String> {
    validate_bpf_program(prog)?;
    let mut pc = 0usize;
    let mut reg_a = 0u32;
    let mut steps = 0usize;
    while pc < prog.len() {
        steps += 1;
        if steps > prog.len() + 2 {
            return Err("BPF interpreter step limit exceeded".to_string());
        }
        let insn = prog[pc];
        match insn.code {
            c if c == (BPF_LD | BPF_W | BPF_ABS) => {
                reg_a = match insn.k {
                    0 => nr,
                    4 => arch,
                    16 => arg0,
                    other => return Err(format!("Unexpected seccomp_data offset {other}")),
                };
                pc += 1;
            }
            c if c == (BPF_JMP | BPF_JEQ | BPF_K) => {
                let jump = if reg_a == insn.k { insn.jt } else { insn.jf } as usize;
                pc = pc + 1 + jump;
            }
            c if c == (BPF_JMP | BPF_JSET | BPF_K) => {
                let jump = if (reg_a & insn.k) != 0 {
                    insn.jt
                } else {
                    insn.jf
                } as usize;
                pc = pc + 1 + jump;
            }
            c if c == (BPF_RET | BPF_K) => return Ok(insn.k),
            other => return Err(format!("Unsupported BPF opcode 0x{other:x}")),
        }
    }
    Err("BPF fell off end without RET".to_string())
}

// ============================================================================
// AUD-05: Windows Job Object Teardown Policy Evaluator
// ============================================================================

/// Evaluates observed Windows Job Object termination and accounting state fail-closed.
pub fn evaluate_windows_job_teardown(
    terminate_ok: bool,
    terminate_err: u32,
    wait_signaled: bool,
    wait_timed_out: bool,
    active_processes: Option<u32>,
    pid_list: Option<&[u32]>,
) -> Result<Vec<u32>, String> {
    if !terminate_ok {
        return Err(format!(
            "TerminateJobObject failed (Win32 error {terminate_err})"
        ));
    }
    if wait_timed_out || !wait_signaled {
        return Err(
            "WaitForSingleObject did not confirm root process termination (WAIT_TIMEOUT/error)"
                .to_string(),
        );
    }
    let active = active_processes.ok_or_else(|| {
        "QueryInformationJobObject(JobObjectBasicAccountingInformation) failed".to_string()
    })?;
    let pids = pid_list.ok_or_else(|| {
        "QueryInformationJobObject(JobObjectBasicProcessIdList) failed".to_string()
    })?;
    if active > 0 || !pids.is_empty() {
        return Err(format!(
            "Windows Job teardown incomplete: ActiveProcesses={active}, surviving_pids={pids:?}"
        ));
    }
    Ok(Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sandbox_identifiers_reject_path_components_before_filesystem_use() {
        assert!(validate_sandbox_identifier("run_123-safe").is_ok());
        let invalid_identifiers = [
            "".to_string(),
            "../escape".to_string(),
            "/absolute".to_string(),
            "nested/path".to_string(),
            r"nested\path".to_string(),
            "line\nbreak".to_string(),
            "-leading".to_string(),
            "a".repeat(129),
        ];
        for invalid in invalid_identifiers {
            assert!(
                validate_sandbox_identifier(&invalid).is_err(),
                "identifier should be rejected: {invalid:?}"
            );
        }

        assert!(ensure_private_sandbox_dir("../escape").is_err());
        assert!(ensure_private_candidate_dir("run-safe", "../escape").is_err());

        let runner = crate::runner::SandboxRunner::new("../escape".to_string());
        assert_eq!(
            runner.sandbox_base().file_name().unwrap(),
            "__invalid_run_id__"
        );
        let candidate_path = runner.candidate_dir("../escape");
        assert!(candidate_path.starts_with(runner.sandbox_base()));
        assert_eq!(
            candidate_path.file_name().unwrap(),
            "__invalid_candidate_id__"
        );
    }

    #[test]
    fn test_invalid_run_id_drop_preserves_outside_sentinel() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock after epoch")
            .as_nanos();
        let outside_name = format!("sec002-{}-{unique}", std::process::id());
        let outside_dir = std::env::temp_dir().join(&outside_name);
        fs::create_dir(&outside_dir).expect("create isolated sentinel directory");
        let sentinel = outside_dir.join("must-survive");
        fs::write(&sentinel, b"preserve").expect("create sentinel file");

        let runner = crate::runner::SandboxRunner::new(format!("../{outside_name}"));
        assert!(runner.cleanup_verified().is_err());
        drop(runner);

        assert_eq!(
            fs::read(&sentinel).expect("sentinel must survive"),
            b"preserve"
        );
        fs::remove_dir_all(&outside_dir).expect("remove isolated sentinel directory");
    }

    #[test]
    fn test_candidate_traversal_is_rejected_before_compilation_filesystem_use() {
        use crate::candidate::{Candidate, StrategyKind};

        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock after epoch")
            .as_nanos();
        let run_id = format!("sec005-{}-{unique}", std::process::id());
        let run_dir = std::env::temp_dir().join("syntra_sandbox").join(&run_id);
        assert!(!run_dir.exists(), "test run path should be unique");

        let candidate = Candidate {
            id: "../outside".to_string(),
            name: "TraversalProbe".to_string(),
            strategy: StrategyKind::Baseline,
            description: "invalid candidate identifier must fail before compile".to_string(),
            sir_module: syntra_sir::ir::SirModule {
                name: "TraversalProbe".to_string(),
                functions: Vec::new(),
                class_sizes: std::collections::HashMap::new(),
                extern_funcs: Vec::new(),
                ..Default::default()
            },
        };
        let runner = crate::runner::SandboxRunner::new(run_id);
        let error = runner
            .compile_candidate(&candidate)
            .expect_err("candidate traversal must be rejected");
        assert!(error.contains("sandbox identifier"));
        assert!(
            !run_dir.exists(),
            "invalid candidate must not create a sandbox or output path"
        );
    }

    #[test]
    fn test_windows_environment_block_is_explicit_sorted_and_unicode_safe() {
        let configured = vec![("SYNTRA_TOKEN".to_string(), "sëcret\nvalue=kept".to_string())];
        let block = build_windows_environment_block("C:\\Windows", "C:\\sandbox\\tmp", &configured)
            .expect("explicit environment block should build");
        assert!(block.ends_with(&[0, 0]));

        let entries = block
            .split(|unit| *unit == 0)
            .take_while(|entry| !entry.is_empty())
            .map(|entry| String::from_utf16(entry).expect("valid UTF-16 environment entry"))
            .collect::<Vec<_>>();
        assert!(entries
            .iter()
            .any(|entry| entry == "SystemRoot=C:\\Windows"));
        assert!(entries
            .iter()
            .any(|entry| entry == "PATH=C:\\Windows\\System32"));
        assert!(entries
            .iter()
            .any(|entry| entry == "SYNTRA_TOKEN=sëcret\nvalue=kept"));
        assert!(!entries
            .iter()
            .any(|entry| entry.starts_with("PARENT_ONLY_SECRET=")));
        assert!(entries.windows(2).all(|pair| {
            pair[0].split_once('=').unwrap().0.to_ascii_lowercase()
                < pair[1].split_once('=').unwrap().0.to_ascii_lowercase()
        }));

        assert!(build_windows_environment_block(
            "C:\\Windows",
            "C:\\tmp",
            &[("PATH".to_string(), "attacker-path".to_string())]
        )
        .is_err());
        assert!(build_windows_environment_block(
            "C:\\Windows",
            "C:\\tmp",
            &[("SAFE".to_string(), "bad\0value".to_string())]
        )
        .is_err());
        assert!(build_windows_environment_block(
            "C:\\Windows",
            "C:\\tmp",
            &[
                ("Safe".to_string(), "one".to_string()),
                ("SAFE".to_string(), "two".to_string()),
            ]
        )
        .is_err());
    }

    #[test]
    fn test_aud01_cgroup_readback_and_cleanup_on_failure() {
        let base = std::env::temp_dir().join(format!("syntra_aud01_unit_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);

        // 1. Valid readback succeeds cleanly when writable control files exist.
        let good = base.join("good_cg");
        fs::create_dir_all(&good).unwrap();
        let spec = CgroupLimitsSpec {
            memory_max: 67_108_864,
            swap_max: 0,
            oom_group: 1,
            pids_max: 16,
            cpu_quota_us: 100_000,
            cpu_period_us: 100_000,
        };
        let ev = configure_and_verify_cgroup_dir(&good, &spec).expect("valid mock cgroup");
        assert!(ev.contains("memory.swap.max=0"));
        assert!(ev.contains("memory.oom.group=1"));

        // 2. Read-back mismatch must fail closed.
        let mismatch = validate_cgroup_readback("memory.swap.max", "0", "max\n");
        assert!(mismatch.is_err());

        // 3. A setup failure and cleanup failure are both reported. Use a
        // directory at a control-file path so this is deterministic even when
        // the test process can bypass ordinary read-only file permissions.
        let partial = base.join("partial_cg");
        fs::create_dir_all(&partial).unwrap();
        let swap_path = partial.join("memory.swap.max");
        fs::create_dir(&swap_path).unwrap();
        let fail = configure_and_verify_cgroup_dir(&partial, &spec);
        let error = fail.expect_err("directory at a control path must fail configuration");
        assert!(error.contains("Failed writing mandatory cgroup control"));
        assert!(error.contains("cleanup of partial cgroup"));
        assert!(
            swap_path.is_dir(),
            "failed non-recursive cleanup is preserved"
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_cgroup_probe_cleanup_reports_non_empty_directory() {
        let base = std::env::temp_dir().join(format!(
            "syntra_cgroup_probe_cleanup_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).expect("create probe fixture");
        fs::write(base.join("child"), "still present").expect("create child fixture");

        let error = cleanup_probe_cgroup_dir(&base).expect_err("non-empty cgroup is not removed");
        assert!(error.contains("Cannot remove cgroup probe directory"));
        assert!(base.join("child").exists(), "cleanup must not recurse");

        fs::remove_dir_all(&base).expect("remove test fixture");
    }

    #[test]
    fn test_aud02_mountinfo_topology_validation() {
        let valid = "\
101 100 0:50 / / ro,nosuid,nodev shared:1 - tmpfs tmpfs rw,size=32768k\n\
102 101 0:51 / /tmp rw,nosuid,nodev,noexec - tmpfs tmpfs rw,size=16384k\n\
103 101 0:52 / /proc rw,nosuid,nodev,noexec - proc proc rw\n\
104 103 0:53 / /proc/sys ro,nosuid,nodev,noexec - tmpfs tmpfs ro,size=0k\n\
109 103 0:55 /sysrq-mask /proc/sysrq-trigger ro,nosuid,nodev,noexec - tmpfs tmpfs ro,size=4k\n\
105 101 0:54 / /dev rw,nosuid,noexec - tmpfs tmpfs rw,size=64k\n\
106 105 0:6 /null /dev/null rw,nosuid,noexec - devtmpfs udev rw\n\
107 105 0:6 /zero /dev/zero rw,nosuid,noexec - devtmpfs udev rw\n\
108 105 0:6 /urandom /dev/urandom rw,nosuid,noexec - devtmpfs udev rw\n";
        let res = verify_mountinfo_topology(valid, &[]);
        assert!(res.is_ok(), "Expected valid mountinfo to pass: {res:?}");

        // Reject if /proc/sys is rw instead of ro
        let bad_procsys = valid.replace(
            "/proc/sys ro,nosuid,nodev,noexec - tmpfs tmpfs ro,size=0k",
            "/proc/sys rw,nosuid,nodev,noexec - tmpfs tmpfs rw,size=0k",
        );
        assert!(verify_mountinfo_topology(&bad_procsys, &[]).is_err());

        // Reject a missing sysrq-trigger mask and a writable replacement.
        let missing_sysrq_mask = valid.replace("/proc/sysrq-trigger", "/sysrq-hidden");
        assert!(verify_mountinfo_topology(&missing_sysrq_mask, &[]).is_err());
        let writable_sysrq_mask = valid.replace(
            "/proc/sysrq-trigger ro,nosuid,nodev,noexec - tmpfs tmpfs ro,size=4k",
            "/proc/sysrq-trigger rw,nosuid,nodev,noexec - tmpfs tmpfs rw,size=4k",
        );
        assert!(verify_mountinfo_topology(&writable_sysrq_mask, &[]).is_err());

        // Reject if /tmp allows exec
        let bad_tmp = valid.replace("/tmp rw,nosuid,nodev,noexec", "/tmp rw,nosuid,nodev");
        assert!(verify_mountinfo_topology(&bad_tmp, &[]).is_err());

        // Reject if /.pivot_old remains
        let bad_pivot = format!("{valid}109 101 8:1 / /.pivot_old rw - ext4 /dev/sda1 rw\n");
        assert!(verify_mountinfo_topology(&bad_pivot, &[]).is_err());

        // Reject missing /dev/null
        let no_dev_null = valid.replace("/dev/null", "/dev/missing");
        assert!(verify_mountinfo_topology(&no_dev_null, &[]).is_err());

        // Reject traversal path in allowlist
        #[cfg(unix)]
        {
            assert!(validate_allowlist_path(Path::new("/lib/../etc/passwd")).is_err());
            assert!(validate_allowlist_path(Path::new("relative/libfoo.so")).is_err());
            assert!(validate_allowlist_path(Path::new("/lib64/libc.so.6")).is_ok());
            assert!(validate_approved_system_library_path(Path::new("/lib/libc.so.6")).is_ok());
            assert!(
                validate_approved_system_library_path(Path::new("/usr/lib64/libsyntra.so")).is_ok()
            );
            assert!(validate_approved_system_library_path(Path::new("/etc/passwd")).is_err());
            assert!(
                validate_approved_system_library_path(Path::new("/liberty/libbad.so")).is_err()
            );
        }
        #[cfg(windows)]
        {
            assert!(validate_allowlist_path(Path::new(r"C:\Windows\..\evil.dll")).is_err());
            assert!(validate_allowlist_path(Path::new(r"relative\libfoo.dll")).is_err());
            assert!(
                validate_allowlist_path(Path::new(r"C:\Windows\System32\kernel32.dll")).is_ok()
            );
            assert!(validate_approved_system_library_path(Path::new(
                r"C:\Windows\System32\kernel32.dll"
            ))
            .is_err());
        }
    }

    fn mk_nl_link_msg(ifindex: i32, flags: u32, name: &str) -> Vec<u8> {
        let name_bytes = name.as_bytes();
        let rta_len = 4 + name_bytes.len() + 1;
        let rta_aligned = (rta_len + 3) & !3;
        let total_len = 16 + 16 + rta_aligned;
        let mut out = vec![0u8; total_len];
        out[0..4].copy_from_slice(&(total_len as u32).to_ne_bytes());
        out[4..6].copy_from_slice(&RTM_NEWLINK.to_ne_bytes());
        // ifinfomsg starts at 16
        out[20..24].copy_from_slice(&ifindex.to_ne_bytes());
        out[24..28].copy_from_slice(&flags.to_ne_bytes());
        // rtattr at 32
        out[32..34].copy_from_slice(&(rta_len as u16).to_ne_bytes());
        out[34..36].copy_from_slice(&IFLA_IFNAME.to_ne_bytes());
        out[36..36 + name_bytes.len()].copy_from_slice(name_bytes);
        out
    }

    fn mk_nl_done() -> Vec<u8> {
        let mut out = vec![0u8; 16];
        out[0..4].copy_from_slice(&16u32.to_ne_bytes());
        out[4..6].copy_from_slice(&NLMSG_DONE.to_ne_bytes());
        out
    }

    #[test]
    fn test_aud03_netlink_wire_parsing_and_fail_closed_checks() {
        let mut clean_links = mk_nl_link_msg(1, 0, "lo");
        clean_links.extend_from_slice(&mk_nl_done());
        let (links, done) = parse_netlink_links(&clean_links).unwrap();
        assert!(done);
        let (routes, rdone) = parse_netlink_routes(&mk_nl_done()).unwrap();
        assert!(rdone);
        assert!(verify_netlink_isolation(&links, &routes).is_ok());

        // Loopback UP must fail closed
        let mut lo_up = mk_nl_link_msg(1, IFF_UP | IFF_RUNNING, "lo");
        lo_up.extend_from_slice(&mk_nl_done());
        let (up_links, _) = parse_netlink_links(&lo_up).unwrap();
        assert!(verify_netlink_isolation(&up_links, &routes).is_err());

        // Unexpected interface eth0 must fail closed
        let mut two = mk_nl_link_msg(1, 0, "lo");
        two.extend_from_slice(&mk_nl_link_msg(2, IFF_UP, "eth0"));
        two.extend_from_slice(&mk_nl_done());
        let (extra_links, _) = parse_netlink_links(&two).unwrap();
        assert!(verify_netlink_isolation(&extra_links, &routes).is_err());

        // Non-empty route must fail closed
        let non_empty_routes = vec![NetlinkRouteInfo {
            family: 2,
            dst_len: 0,
            table: 254,
            route_type: 1,
        }];
        assert!(verify_netlink_isolation(&links, &non_empty_routes).is_err());

        // Truncated packet must fail closed
        assert!(parse_netlink_links(&clean_links[..20]).is_err());
    }

    #[test]
    fn test_aud04_seccomp_bpf_structure_jumps_and_simulation() {
        for arch in [TargetArch::X86_64, TargetArch::Aarch64] {
            let prog = build_seccomp_bpf_filter(arch, 1);
            validate_bpf_program(&prog).expect("All BPF jumps must be in bounds");

            let audit = arch.audit_arch();
            // Wrong arch must be denied (prevents 32-bit compat syscall confusion)
            let wrong_arch = match arch {
                TargetArch::X86_64 => TargetArch::Aarch64.audit_arch(),
                TargetArch::Aarch64 => TargetArch::X86_64.audit_arch(),
            };
            assert_eq!(
                eval_seccomp_bpf(&prog, wrong_arch, 0, 0).unwrap(),
                SECCOMP_RET_ERRNO_EPERM
            );

            // Every denied syscall must evaluate to EPERM
            for &nr in arch.denied_syscalls() {
                assert_eq!(
                    eval_seccomp_bpf(&prog, audit, nr, 0).unwrap(),
                    SECCOMP_RET_ERRNO_EPERM,
                    "Syscall {nr} on {arch:?} must return EPERM"
                );
            }

            // Non-AF_UNIX socket domains (AF_UNSPEC=0, AF_INET=2, AF_INET6=10, AF_NETLINK=16, AF_PACKET=17, AF_VSOCK=40) -> EPERM
            for dom in [0u32, 2, 10, 16, 17, 40] {
                assert_eq!(
                    eval_seccomp_bpf(&prog, audit, arch.sys_socket(), dom).unwrap(),
                    SECCOMP_RET_ERRNO_EPERM
                );
            }

            // Allowed AF_UNIX=1 socket and benign syscalls -> ALLOW
            assert_eq!(
                eval_seccomp_bpf(&prog, audit, arch.sys_socket(), 1).unwrap(),
                SECCOMP_RET_ALLOW
            );
            let benign_read = match arch {
                TargetArch::X86_64 => 0,
                TargetArch::Aarch64 => 63,
            };
            assert_eq!(
                eval_seccomp_bpf(&prog, audit, benign_read, 0).unwrap(),
                SECCOMP_RET_ALLOW
            );
        }
    }

    #[test]
    fn test_aud05_windows_job_teardown_evaluator() {
        assert!(evaluate_windows_job_teardown(true, 0, true, false, Some(0), Some(&[])).is_ok());
        assert!(evaluate_windows_job_teardown(false, 5, true, false, Some(0), Some(&[])).is_err());
        assert!(evaluate_windows_job_teardown(true, 0, false, true, Some(0), Some(&[])).is_err());
        assert!(evaluate_windows_job_teardown(true, 0, true, false, Some(1), Some(&[])).is_err());
        assert!(
            evaluate_windows_job_teardown(true, 0, true, false, Some(0), Some(&[4242])).is_err()
        );
        assert!(evaluate_windows_job_teardown(true, 0, true, false, None, Some(&[])).is_err());
    }

    /// Reference implementation of Win32 `CommandLineToArgvW` / Microsoft CRT argv parsing
    /// over a NUL-terminated UTF-16 command line (for round-trip verification of TOOL-011).
    fn parse_windows_command_line_utf16(cmd_with_nul: &[u16]) -> Vec<Vec<u16>> {
        assert_eq!(
            cmd_with_nul.last(),
            Some(&0),
            "command line must be NUL-terminated"
        );
        let units = &cmd_with_nul[..cmd_with_nul.len() - 1];
        assert!(!units.contains(&0), "embedded NUL forbidden");

        let mut args = Vec::new();
        let mut i = 0usize;

        // Parse argv[0] (quoted executable path)
        if i < units.len() && units[i] == b'"' as u16 {
            i += 1;
            let mut exe = Vec::new();
            while i < units.len() && units[i] != b'"' as u16 {
                exe.push(units[i]);
                i += 1;
            }
            if i < units.len() && units[i] == b'"' as u16 {
                i += 1;
            }
            args.push(exe);
        }

        while i < units.len() {
            while i < units.len() && (units[i] == b' ' as u16 || units[i] == b'\t' as u16) {
                i += 1;
            }
            if i >= units.len() {
                break;
            }
            let mut cur = Vec::new();
            let mut in_quotes = false;
            while i < units.len() {
                let c = units[i];
                if !in_quotes && (c == b' ' as u16 || c == b'\t' as u16) {
                    break;
                }
                if c == b'\\' as u16 {
                    let mut slashes = 0usize;
                    while i < units.len() && units[i] == b'\\' as u16 {
                        slashes += 1;
                        i += 1;
                    }
                    if i < units.len() && units[i] == b'"' as u16 {
                        cur.extend(std::iter::repeat_n(b'\\' as u16, slashes / 2));
                        if slashes.is_multiple_of(2) {
                            in_quotes = !in_quotes;
                        } else {
                            cur.push(b'"' as u16);
                        }
                        i += 1;
                    } else {
                        cur.extend(std::iter::repeat_n(b'\\' as u16, slashes));
                    }
                } else if c == b'"' as u16 {
                    if in_quotes && i + 1 < units.len() && units[i + 1] == b'"' as u16 {
                        cur.push(b'"' as u16);
                        i += 2;
                    } else {
                        in_quotes = !in_quotes;
                        i += 1;
                    }
                } else {
                    cur.push(c);
                    i += 1;
                }
            }
            args.push(cur);
        }

        args
    }

    #[test]
    fn test_tool011_windows_command_line_quoting_roundtrip_and_bounds() {
        let exe = r"C:\Program Files\Syntra Toolchain\candidate_bin.exe";
        let exe_utf16: Vec<u16> = exe.encode_utf16().collect();
        let raw_args = vec![
            String::new(),
            "simple".to_string(),
            "spaces   and\ttabs".to_string(),
            r#"embedded"quote"#.to_string(),
            r#""fully quoted""#.to_string(),
            r"C:\trailing\slash\".to_string(),
            r"C:\two\trailing\\".to_string(),
            r#"slash\"quote"#.to_string(),
            r#"two_slashes\\"quote"#.to_string(),
            r#"three_slashes\\\"quote"#.to_string(),
            r"literal\middle\slashes".to_string(),
            r#"cmd & whoami | calc > out < in %PATH% !TEMP! ^ (x)"#.to_string(),
            "Unicode_λ_🚀_テスト".to_string(),
        ];

        let encoded = build_windows_command_line_utf16(&exe_utf16, &raw_args)
            .expect("valid arguments must encode cleanly");
        let decoded = parse_windows_command_line_utf16(&encoded);
        assert_eq!(decoded.len(), 1 + raw_args.len());
        assert_eq!(String::from_utf16(&decoded[0]).unwrap(), exe);
        for (idx, expected) in raw_args.iter().enumerate() {
            assert_eq!(
                String::from_utf16(&decoded[idx + 1]).unwrap(),
                *expected,
                "argument {idx} failed Windows CRT round-trip"
            );
        }

        // Empty executable and NULs must be rejected.
        assert!(build_windows_command_line_utf16(&[], &[]).is_err());
        assert!(build_windows_command_line_utf16(&[b'a' as u16, 0], &[]).is_err());
        assert!(build_windows_command_line_utf16(&exe_utf16, &["bad\0arg".to_string()]).is_err());

        // Exact 32,766 UTF-16 code units (32,767 including terminating NUL) succeeds; +1 fails.
        let short_exe: Vec<u16> = "a".encode_utf16().collect(); // quoted = 3 units ("a")
                                                                // Total = 3 ("a") + 1 (space) + (2 + N) ("...") = N + 6. For 32,766 => N = 32,760.
        let exact_arg = "x".repeat(32_760);
        let exact = build_windows_command_line_utf16(&short_exe, &[exact_arg])
            .expect("exact 32,767 UTF-16 buffer including NUL must succeed");
        assert_eq!(exact.len(), 32_767);

        let over_arg = "x".repeat(32_761);
        assert!(
            build_windows_command_line_utf16(&short_exe, &[over_arg]).is_err(),
            "command line exceeding 32,767 UTF-16 units must be rejected"
        );
    }
}
