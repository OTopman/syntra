use crate::capabilities::{
    CapabilityEvidenceRecord, CapabilityVerificationStatus, CleanupVerification,
    PlatformCapabilities,
};
use crate::config::{EnforcementMode, SandboxConfig};
use crate::error::SandboxError;
use crate::security_checks::{
    build_windows_command_line_utf16, build_windows_environment_block,
    evaluate_windows_job_teardown,
};
use crate::security_checks::{
    ensure_private_sandbox_dir, validate_sandbox_binary_path, validate_sandbox_identifier,
};
use crate::traits::{ChildExitStatus, IsolatedChild, SandboxProvider};
use std::ffi::OsStr;
use std::fs;
use std::io::Read;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::FromRawHandle;
use std::path::{Path, PathBuf};
use std::ptr;
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT,
    INVALID_HANDLE_VALUE, TRUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_GENERIC_READ, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicAccountingInformation,
    JobObjectBasicProcessIdList, JobObjectExtendedLimitInformation, QueryInformationJobObject,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
    JOBOBJECT_BASIC_PROCESS_ID_LIST, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_JOB_MEMORY,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess,
    InitializeProcThreadAttributeList, ResumeThread, TerminateProcess, UpdateProcThreadAttribute,
    WaitForSingleObject, CREATE_NEW_PROCESS_GROUP, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
    EXTENDED_STARTUPINFO_PRESENT, PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
    STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

struct OwnedWinHandle(HANDLE);

impl OwnedWinHandle {
    fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedWinHandle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

/// Windows platform provider implementing Job Object resource containment in
/// `Guarded` mode and failing closed in `Strict` mode until a separate
/// AppContainer/WFP security isolation provider is implemented.
pub struct WindowsProvider {
    capabilities: PlatformCapabilities,
}

impl WindowsProvider {
    pub fn probe(execution_id: &str) -> Self {
        Self {
            capabilities: PlatformCapabilities::probe_host(execution_id),
        }
    }
}

impl SandboxProvider for WindowsProvider {
    fn name(&self) -> &'static str {
        "windows_job_guarded"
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
        if config.enforcement_mode == EnforcementMode::Strict {
            self.capabilities.verify_strict_admissibility()?;
            return Err(SandboxError::StrictInvariantViolation {
                missing_invariant: "fs.mount_isolation".to_string(),
                platform_state: "Unavailable".to_string(),
                remediation_hint: "Windows Job Objects provide Resource Containment only (no FS/network/DCOM broker confinement). Strict mode refused fail-closed."
                    .to_string(),
            });
        }

        validate_sandbox_binary_path(binary_path, &config.run_id)
            .map_err(SandboxError::PlatformSetupFailure)?;

        eprintln!(
            "[WARNING: SECE Sandbox Running in Guarded Mode on Windows]\n\
             Job Object enforces Resource Containment (memory, process cap, kill-on-close) only.\n\
             Filesystem, registry, network, and out-of-process COM/WMI broker spawns are NOT isolated.\n\
             Do NOT use Guarded mode for untrusted third-party candidates."
        );

        unsafe { spawn_windows_suspended_job(binary_path, args, config, &self.capabilities) }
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

unsafe fn spawn_windows_suspended_job(
    binary_path: &Path,
    args: &[String],
    config: &SandboxConfig,
    base_caps: &PlatformCapabilities,
) -> Result<Box<dyn IsolatedChild>, SandboxError> {
    let app_name_wide: Vec<u16> = binary_path
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    let mut cmd_line = build_windows_command_line(binary_path, args)?;
    let mut environment = build_windows_environment(config)?;
    let h_job_raw = CreateJobObjectW(ptr::null(), ptr::null());
    if h_job_raw.is_null() {
        return Err(SandboxError::PlatformSetupFailure(format!(
            "CreateJobObjectW failed (Win32 error {})",
            GetLastError()
        )));
    }
    let h_job = OwnedWinHandle(h_job_raw);

    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        | JOB_OBJECT_LIMIT_JOB_MEMORY
        | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
    // Explicitly prohibit breakaway.
    limits.BasicLimitInformation.LimitFlags &= !JOB_OBJECT_LIMIT_BREAKAWAY_OK;
    limits.BasicLimitInformation.LimitFlags &= !JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
    limits.JobMemoryLimit = config.memory_allocation_ceiling_bytes;
    limits.BasicLimitInformation.ActiveProcessLimit = config.max_pids;

    let set_ok: BOOL = SetInformationJobObject(
        h_job.raw(),
        JobObjectExtendedLimitInformation,
        &limits as *const _ as *const _,
        std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
    );
    if set_ok == 0 {
        return Err(SandboxError::PlatformSetupFailure(format!(
            "SetInformationJobObject failed (Win32 error {})",
            GetLastError()
        )));
    }

    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: ptr::null_mut(),
        bInheritHandle: TRUE,
    };

    // Open explicit NUL handle for stdin so child CRT receives valid non-console stdin.
    let nul_wide: Vec<u16> = OsStr::new("NUL").encode_wide().chain(Some(0)).collect();
    let nul_handle = CreateFileW(
        nul_wide.as_ptr(),
        FILE_GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
        &sa,
        OPEN_EXISTING,
        0,
        ptr::null_mut(),
    );
    if nul_handle == INVALID_HANDLE_VALUE || nul_handle.is_null() {
        return Err(SandboxError::PlatformSetupFailure(format!(
            "CreateFileW(NUL) failed (Win32 error {})",
            GetLastError()
        )));
    }
    let nul_guard = OwnedWinHandle(nul_handle);

    let (mut out_read, mut out_write) = (ptr::null_mut(), ptr::null_mut());
    if CreatePipe(&mut out_read, &mut out_write, &sa, 0) == 0 {
        return Err(SandboxError::IoFailure(format!(
            "CreatePipe(stdout) failed (Win32 error {})",
            GetLastError()
        )));
    }
    let out_read_guard = OwnedWinHandle(out_read);
    let out_write_guard = OwnedWinHandle(out_write);
    if SetHandleInformation(out_read, HANDLE_FLAG_INHERIT, 0) == 0 {
        return Err(SandboxError::PlatformSetupFailure(format!(
            "SetHandleInformation(out_read) failed (Win32 error {})",
            GetLastError()
        )));
    }

    let (mut err_read, mut err_write) = (ptr::null_mut(), ptr::null_mut());
    if CreatePipe(&mut err_read, &mut err_write, &sa, 0) == 0 {
        return Err(SandboxError::IoFailure(format!(
            "CreatePipe(stderr) failed (Win32 error {})",
            GetLastError()
        )));
    }
    let err_read_guard = OwnedWinHandle(err_read);
    let err_write_guard = OwnedWinHandle(err_write);
    if SetHandleInformation(err_read, HANDLE_FLAG_INHERIT, 0) == 0 {
        return Err(SandboxError::PlatformSetupFailure(format!(
            "SetHandleInformation(err_read) failed (Win32 error {})",
            GetLastError()
        )));
    }

    let mut attr_size: usize = 0;
    let _ = InitializeProcThreadAttributeList(ptr::null_mut(), 1, 0, &mut attr_size);
    let mut attr_buf = vec![0u8; attr_size.max(1)];
    let attr_list = attr_buf.as_mut_ptr() as *mut _;
    if InitializeProcThreadAttributeList(attr_list, 1, 0, &mut attr_size) == 0 {
        return Err(SandboxError::PlatformSetupFailure(format!(
            "InitializeProcThreadAttributeList failed (Win32 error {})",
            GetLastError()
        )));
    }

    let mut handle_list = [
        nul_guard.raw(),
        out_write_guard.raw(),
        err_write_guard.raw(),
    ];
    let upd_ok = UpdateProcThreadAttribute(
        attr_list,
        0,
        PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
        handle_list.as_mut_ptr() as *const _,
        std::mem::size_of_val(&handle_list),
        ptr::null_mut(),
        ptr::null(),
    );
    if upd_ok == 0 {
        DeleteProcThreadAttributeList(attr_list);
        return Err(SandboxError::PlatformSetupFailure(format!(
            "UpdateProcThreadAttribute failed (Win32 error {})",
            GetLastError()
        )));
    }

    let mut si: STARTUPINFOEXW = std::mem::zeroed();
    si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
    si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    si.StartupInfo.hStdInput = nul_guard.raw();
    si.StartupInfo.hStdOutput = out_write_guard.raw();
    si.StartupInfo.hStdError = err_write_guard.raw();
    si.lpAttributeList = attr_list;

    let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
    let created = CreateProcessW(
        app_name_wide.as_ptr(),
        cmd_line.as_mut_ptr(),
        ptr::null(),
        ptr::null(),
        TRUE, // Scoped strictly by PROC_THREAD_ATTRIBUTE_HANDLE_LIST
        CREATE_SUSPENDED
            | CREATE_NEW_PROCESS_GROUP
            | EXTENDED_STARTUPINFO_PRESENT
            | CREATE_UNICODE_ENVIRONMENT,
        environment.as_mut_ptr() as *const _,
        ptr::null(),
        &si.StartupInfo,
        &mut pi,
    );
    DeleteProcThreadAttributeList(attr_list);

    if created == 0 {
        return Err(SandboxError::PlatformSetupFailure(format!(
            "CreateProcessW failed (Win32 error {})",
            GetLastError()
        )));
    }

    let h_proc = OwnedWinHandle(pi.hProcess);
    let h_thread = OwnedWinHandle(pi.hThread);

    if AssignProcessToJobObject(h_job.raw(), h_proc.raw()) == 0 {
        let err = GetLastError();
        let _ = TerminateProcess(h_proc.raw(), 1);
        return Err(SandboxError::PlatformSetupFailure(format!(
            "AssignProcessToJobObject failed (Win32 error {err}); refusing execution outside Job"
        )));
    }

    let resume_rc = ResumeThread(h_thread.raw());
    if resume_rc == u32::MAX {
        let err = GetLastError();
        let _ = TerminateProcess(h_proc.raw(), 1);
        return Err(SandboxError::PlatformSetupFailure(format!(
            "ResumeThread failed (Win32 error {err})"
        )));
    }

    drop(nul_guard);
    drop(out_write_guard);
    drop(err_write_guard);

    let out_file = std::fs::File::from_raw_handle(out_read_guard.raw());
    std::mem::forget(out_read_guard);
    let err_file = std::fs::File::from_raw_handle(err_read_guard.raw());
    std::mem::forget(err_read_guard);

    let mut caps = base_caps.clone();
    caps.mem_cgroup_accounting.status = CapabilityVerificationStatus::ConfiguredUnverified;
    caps.mem_cgroup_accounting.configuration_result = format!(
        "CREATE_SUSPENDED -> AssignProcessToJobObject -> JobMemoryLimit={} -> ResumeThread",
        config.memory_allocation_ceiling_bytes
    );

    Ok(Box::new(WindowsChild {
        h_job,
        h_proc,
        pid: pi.dwProcessId,
        stdout_reader: Some(Box::new(out_file)),
        stderr_reader: Some(Box::new(err_file)),
        sandbox_base: config.sandbox_base.clone(),
        evidence: caps.all_records(),
        reaped: false,
        exit_status: None,
    }))
}

struct WindowsChild {
    h_job: OwnedWinHandle,
    h_proc: OwnedWinHandle,
    pid: u32,
    stdout_reader: Option<Box<dyn Read + Send>>,
    stderr_reader: Option<Box<dyn Read + Send>>,
    sandbox_base: PathBuf,
    evidence: Vec<CapabilityEvidenceRecord>,
    reaped: bool,
    exit_status: Option<ChildExitStatus>,
}

impl WindowsChild {
    unsafe fn query_active_processes(&self) -> Option<u32> {
        let mut acct: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = std::mem::zeroed();
        let mut ret_len: u32 = 0;
        let ok = QueryInformationJobObject(
            self.h_job.raw(),
            JobObjectBasicAccountingInformation,
            &mut acct as *mut _ as *mut _,
            std::mem::size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
            &mut ret_len,
        );
        if ok == 0 {
            None
        } else {
            Some(acct.ActiveProcesses)
        }
    }

    unsafe fn query_process_id_list(&self) -> Option<Vec<u32>> {
        // Space for header + up to 64 PIDs, properly aligned to `usize` (avoids unaligned UB).
        const MAX_PIDS: usize = 64;
        let header_size = std::mem::size_of::<JOBOBJECT_BASIC_PROCESS_ID_LIST>();
        let buf_bytes = header_size + MAX_PIDS * std::mem::size_of::<usize>();
        let word_count = buf_bytes.div_ceil(std::mem::size_of::<usize>());
        let mut buf = vec![0usize; word_count];
        let mut ret_len: u32 = 0;
        let ok = QueryInformationJobObject(
            self.h_job.raw(),
            JobObjectBasicProcessIdList,
            buf.as_mut_ptr() as *mut _,
            (word_count * std::mem::size_of::<usize>()) as u32,
            &mut ret_len,
        );
        if ok == 0 {
            return None;
        }
        let header = &*(buf.as_ptr() as *const JOBOBJECT_BASIC_PROCESS_ID_LIST);
        let count = (header.NumberOfProcessIdsInList as usize).min(MAX_PIDS + 1);
        let list_ptr = std::ptr::addr_of!(header.ProcessIdList) as *const usize;
        let mut pids = Vec::with_capacity(count);
        for i in 0..count {
            pids.push(std::ptr::read_unaligned(list_ptr.add(i)) as u32);
        }
        Some(pids)
    }
}

impl IsolatedChild for WindowsChild {
    fn root_pid(&self) -> u32 {
        self.pid
    }

    fn try_wait(&mut self) -> Result<Option<ChildExitStatus>, SandboxError> {
        if self.reaped {
            return Ok(self.exit_status);
        }
        unsafe {
            let wait = WaitForSingleObject(self.h_proc.raw(), 0);
            if wait == WAIT_OBJECT_0 {
                let mut code: u32 = 0;
                let parsed = if GetExitCodeProcess(self.h_proc.raw(), &mut code) != 0 {
                    ChildExitStatus::from_code(code as i32)
                } else {
                    ChildExitStatus {
                        code: None,
                        signal: None,
                    }
                };
                self.reaped = true;
                self.exit_status = Some(parsed);
                return Ok(self.exit_status);
            }
            if wait != WAIT_TIMEOUT {
                let err = GetLastError();
                return Err(SandboxError::IoFailure(format!(
                    "WaitForSingleObject failed (result={wait:#x}, Win32 error {err})"
                )));
            }
        }
        Ok(None)
    }

    fn kill_tree(&mut self) -> Result<(), SandboxError> {
        unsafe {
            if TerminateJobObject(self.h_job.raw(), 1) == 0 {
                let err = GetLastError();
                return Err(SandboxError::TeardownFailure(format!(
                    "TerminateJobObject failed (Win32 error {err})"
                )));
            }
            let wait = WaitForSingleObject(self.h_proc.raw(), 500);
            if wait == WAIT_TIMEOUT {
                return Err(SandboxError::TeardownFailure(
                    "Timed out waiting for Job root process termination after TerminateJobObject"
                        .to_string(),
                ));
            }
            if wait != WAIT_OBJECT_0 {
                let err = GetLastError();
                return Err(SandboxError::TeardownFailure(format!(
                    "WaitForSingleObject failed after TerminateJobObject (wait={wait}, err={err})"
                )));
            }
            let mut code: u32 = 0;
            let parsed = if GetExitCodeProcess(self.h_proc.raw(), &mut code) != 0 {
                ChildExitStatus::from_code(code as i32)
            } else {
                ChildExitStatus {
                    code: None,
                    signal: None,
                }
            };
            self.reaped = true;
            self.exit_status = Some(parsed);
        }
        Ok(())
    }

    fn take_stdout_reader(&mut self) -> Option<Box<dyn Read + Send>> {
        self.stdout_reader.take()
    }

    fn take_stderr_reader(&mut self) -> Option<Box<dyn Read + Send>> {
        self.stderr_reader.take()
    }

    fn capability_evidence(&self) -> Vec<CapabilityEvidenceRecord> {
        self.evidence.clone()
    }

    fn verify_and_cleanup(&mut self) -> Result<CleanupVerification, SandboxError> {
        let (term_ok, term_err, wait_sig, wait_to) = unsafe {
            let tok = TerminateJobObject(self.h_job.raw(), 1) != 0;
            let terr = if tok { 0 } else { GetLastError() };
            let wait = WaitForSingleObject(self.h_proc.raw(), 500);
            (tok, terr, wait == WAIT_OBJECT_0, wait == WAIT_TIMEOUT)
        };
        if wait_sig {
            self.reaped = true;
        }
        // Poll briefly for asynchronous descendant Job teardown before final verification.
        let poll_deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
        let mut active = unsafe { self.query_active_processes() };
        while active.is_some_and(|n| n > 0) && std::time::Instant::now() < poll_deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
            active = unsafe { self.query_active_processes() };
        }
        let pid_list = unsafe { self.query_process_id_list() };

        evaluate_windows_job_teardown(
            term_ok,
            term_err,
            wait_sig,
            wait_to,
            active,
            pid_list.as_deref(),
        )
        .map_err(SandboxError::TeardownFailure)?;

        Ok(CleanupVerification {
            cgroup_procs_empty: None,
            cgroup_removed: None,
            temp_dir_removed: !self.sandbox_base.exists(),
            surviving_pids: Vec::new(),
        })
    }
}

fn build_windows_command_line(binary: &Path, args: &[String]) -> Result<Vec<u16>, SandboxError> {
    let executable: Vec<u16> = binary.as_os_str().encode_wide().collect();
    build_windows_command_line_utf16(&executable, args).map_err(SandboxError::PlatformSetupFailure)
}

fn build_windows_environment(config: &SandboxConfig) -> Result<Vec<u16>, SandboxError> {
    let system_root_os = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("WINDIR"))
        .ok_or_else(|| SandboxError::PlatformSetupFailure(
            "Windows SystemRoot is unavailable; refusing to launch with an implicit environment".to_string(),
        ))?;
    let system_root = system_root_os
        .to_str()
        .ok_or_else(|| {
            SandboxError::PlatformSetupFailure(
                "Windows SystemRoot is not valid Unicode".to_string(),
            )
        })?
        .to_string();
    let sandbox_temp = config
        .sandbox_base
        .to_str()
        .ok_or_else(|| {
            SandboxError::PlatformSetupFailure(
                "Sandbox temporary path is not valid Unicode".to_string(),
            )
        })?
        .to_string();
    build_windows_environment_block(&system_root, &sandbox_temp, &config.env_vars)
        .map_err(SandboxError::PlatformSetupFailure)
}
