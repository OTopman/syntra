use crate::capabilities::{CapabilityEvidenceRecord, CleanupVerification};
use crate::config::StreamBudgetConfig;
use crate::error::SandboxError;
use crate::traits::IsolatedChild;
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::unix::io::{AsRawFd, OwnedFd};

/// Outcome returned by `ProcessSupervisor::supervise`.
#[derive(Debug)]
pub struct SupervisedExecution {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
    pub exit_signal: Option<i32>,
    pub duration: Duration,
    pub timed_out: bool,
    pub stream_overflow: Option<(&'static str, usize)>,
    pub telemetry_error: Option<SandboxError>,
    pub evidence: Vec<CapabilityEvidenceRecord>,
    pub cleanup: CleanupVerification,
}

/// Platform-agnostic process lifecycle and bounded non-blocking I/O supervisor.
pub struct ProcessSupervisor;

impl ProcessSupervisor {
    /// Supervises an active `IsolatedChild`, collecting bounded stdout/stderr via
    /// non-blocking `poll()` without cross-thread descriptor close races, enforcing
    /// wall-clock deadlines, and executing deterministic teardown and cleanup.
    pub fn supervise(
        child: &mut dyn IsolatedChild,
        streams: &StreamBudgetConfig,
        wall_clock_timeout: Duration,
    ) -> Result<SupervisedExecution, SandboxError> {
        let result = {
            #[cfg(unix)]
            {
                Self::supervise_unix(child, streams, wall_clock_timeout)
            }
            #[cfg(not(unix))]
            {
                Self::supervise_generic(child, streams, wall_clock_timeout)
            }
        };

        match result {
            Ok(execution) => Ok(execution),
            Err(primary) => {
                // Inner supervision can fail during poll/read/wait before its normal
                // teardown point. Retry both process-tree termination and verified
                // cleanup here, retaining every failure alongside the original cause.
                let kill_error = child.kill_tree().err();
                let cleanup_error = child.verify_and_cleanup().err();
                if kill_error.is_some() || cleanup_error.is_some() {
                    let mut details = format!("supervision failed: {primary}");
                    if let Some(error) = kill_error {
                        details.push_str(&format!(
                            "; emergency process-tree termination failed: {error}"
                        ));
                    }
                    if let Some(error) = cleanup_error {
                        details.push_str(&format!("; emergency verified cleanup failed: {error}"));
                    }
                    Err(SandboxError::TeardownFailure(details))
                } else {
                    Err(primary)
                }
            }
        }
    }

    #[cfg(unix)]
    fn supervise_unix(
        child: &mut dyn IsolatedChild,
        streams: &StreamBudgetConfig,
        wall_clock_timeout: Duration,
    ) -> Result<SupervisedExecution, SandboxError> {
        let t0 = Instant::now();
        let wall_deadline = t0 + wall_clock_timeout;

        let mut stdout_fd = child.take_stdout_fd();
        let mut stderr_fd = child.take_stderr_fd();

        if let Some(ref fd) = stdout_fd {
            set_nonblocking(fd.as_raw_fd())?;
        }
        if let Some(ref fd) = stderr_fd {
            set_nonblocking(fd.as_raw_fd())?;
        }

        let mut stdout_buf = Vec::new();
        let mut stderr_buf = Vec::new();
        let mut stdout_overflow = false;
        let mut stderr_overflow = false;
        let mut stream_overflow: Option<(&'static str, usize)> = None;
        let mut timed_out = false;
        let mut exit_code: Option<i32> = None;
        let mut exit_signal: Option<i32> = None;

        loop {
            let now = Instant::now();
            if now >= wall_deadline {
                timed_out = true;
                child.kill_tree()?;
                break;
            }

            let remaining = wall_deadline.saturating_duration_since(now);
            let slice_ms = remaining.as_millis().min(20) as libc::c_int;
            poll_and_drain_once(
                &mut stdout_fd,
                &mut stderr_fd,
                &mut stdout_buf,
                &mut stderr_buf,
                streams,
                &mut stdout_overflow,
                &mut stderr_overflow,
                slice_ms,
            )?;

            if stdout_overflow && stream_overflow.is_none() {
                stream_overflow = Some(("stdout", streams.stdout_limit_bytes));
                if streams.terminate_on_overflow {
                    child.kill_tree()?;
                    break;
                }
            }
            if stderr_overflow && stream_overflow.is_none() {
                stream_overflow = Some(("stderr", streams.stderr_limit_bytes));
                if streams.terminate_on_overflow {
                    child.kill_tree()?;
                    break;
                }
            }

            match child.try_wait()? {
                Some(status) => {
                    exit_code = status.code;
                    exit_signal = status.signal;
                    break;
                }
                None => {
                    // Wait only occurred if both pipes closed early; keep CPU idle briefly.
                    if stdout_fd.is_none() && stderr_fd.is_none() {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
            }
        }

        // Bounded post-exit / post-kill drain window (default 500 ms).
        let mut kill_error: Option<SandboxError> = None;
        let drain_deadline = Instant::now() + streams.drain_timeout;
        while (stdout_fd.is_some() || stderr_fd.is_some()) && Instant::now() < drain_deadline {
            let rem = drain_deadline.saturating_duration_since(Instant::now());
            let slice_ms = rem.as_millis().min(25) as libc::c_int;
            poll_and_drain_once(
                &mut stdout_fd,
                &mut stderr_fd,
                &mut stdout_buf,
                &mut stderr_buf,
                streams,
                &mut stdout_overflow,
                &mut stderr_overflow,
                slice_ms,
            )?;
            if stdout_overflow && stream_overflow.is_none() {
                stream_overflow = Some(("stdout", streams.stdout_limit_bytes));
                if streams.terminate_on_overflow {
                    if let Err(e) = child.kill_tree() {
                        kill_error = Some(e);
                    }
                }
            }
            if stderr_overflow && stream_overflow.is_none() {
                stream_overflow = Some(("stderr", streams.stderr_limit_bytes));
                if streams.terminate_on_overflow {
                    if let Err(e) = child.kill_tree() {
                        kill_error = Some(e);
                    }
                }
            }
        }

        // Same thread explicitly drops OwnedFds at exit of drain loop — zero cross-thread close race.
        drop(stdout_fd);
        drop(stderr_fd);

        // If the process timed out or overflowed and wasn't reaped yet, ensure termination + cleanup.
        if exit_code.is_none() && exit_signal.is_none() {
            if let Ok(Some(status)) = child.try_wait() {
                exit_code = status.code;
                exit_signal = status.signal;
            } else {
                if let Err(e) = child.kill_tree() {
                    if kill_error.is_none() {
                        kill_error = Some(e);
                    }
                }
                if let Ok(Some(status)) = child.try_wait() {
                    exit_code = status.code;
                    exit_signal = status.signal;
                }
            }
        }

        let duration = t0.elapsed();
        let telemetry_error = child.post_run_telemetry();
        let evidence = child.capability_evidence();
        let cleanup = child.verify_and_cleanup()?;
        if let Some(err) = kill_error {
            return Err(err);
        }

        Ok(SupervisedExecution {
            stdout: String::from_utf8_lossy(&stdout_buf).into_owned(),
            stderr: String::from_utf8_lossy(&stderr_buf).into_owned(),
            exit_code,
            exit_signal,
            duration,
            timed_out,
            stream_overflow,
            telemetry_error,
            evidence,
            cleanup,
        })
    }

    #[cfg(not(unix))]
    fn supervise_generic(
        child: &mut dyn IsolatedChild,
        streams: &StreamBudgetConfig,
        wall_clock_timeout: Duration,
    ) -> Result<SupervisedExecution, SandboxError> {
        use std::sync::mpsc;

        enum StreamChunk {
            Data(Vec<u8>),
            Overflow,
            Eof,
        }

        fn spawn_bounded_reader(
            mut reader: Option<Box<dyn std::io::Read + Send>>,
            limit: usize,
        ) -> (
            mpsc::Receiver<StreamChunk>,
            Option<std::thread::JoinHandle<()>>,
        ) {
            let (tx, rx) = mpsc::channel();
            if let Some(mut r) = reader.take() {
                let handle = std::thread::spawn(move || {
                    let mut total = 0usize;
                    let mut tmp = [0u8; 4096];
                    loop {
                        match r.read(&mut tmp) {
                            Ok(0) | Err(_) => {
                                let _ = tx.send(StreamChunk::Eof);
                                break;
                            }
                            Ok(n) => {
                                let rem = limit.saturating_sub(total);
                                if rem == 0 {
                                    let _ = tx.send(StreamChunk::Overflow);
                                    break;
                                }
                                let take = n.min(rem);
                                total += take;
                                if tx.send(StreamChunk::Data(tmp[..take].to_vec())).is_err() {
                                    break;
                                }
                                if n > rem {
                                    let _ = tx.send(StreamChunk::Overflow);
                                    break;
                                }
                            }
                        }
                    }
                });
                (rx, Some(handle))
            } else {
                let _ = tx.send(StreamChunk::Eof);
                (rx, None)
            }
        }

        let t0 = Instant::now();
        let wall_deadline = t0 + wall_clock_timeout;
        let stdout_limit = streams.stdout_limit_bytes;
        let stderr_limit = streams.stderr_limit_bytes;

        let (rx_out, h_out) = spawn_bounded_reader(child.take_stdout_reader(), stdout_limit);
        let (rx_err, h_err) = spawn_bounded_reader(child.take_stderr_reader(), stderr_limit);

        let mut stdout_buf = Vec::new();
        let mut stderr_buf = Vec::new();
        let mut out_eof = false;
        let mut err_eof = false;
        let mut stream_overflow: Option<(&'static str, usize)> = None;
        let mut timed_out = false;
        let mut exit_code = None;
        let mut exit_signal: Option<i32> = None;

        let drain_channel = |rx: &mpsc::Receiver<StreamChunk>,
                             buf: &mut Vec<u8>,
                             eof: &mut bool,
                             name: &'static str,
                             limit: usize,
                             ov: &mut Option<(&'static str, usize)>| {
            while let Ok(evt) = rx.try_recv() {
                match evt {
                    StreamChunk::Data(chunk) => buf.extend_from_slice(&chunk),
                    StreamChunk::Overflow => {
                        if ov.is_none() {
                            *ov = Some((name, limit));
                        }
                        *eof = true;
                        break;
                    }
                    StreamChunk::Eof => {
                        *eof = true;
                        break;
                    }
                }
            }
        };

        loop {
            drain_channel(
                &rx_out,
                &mut stdout_buf,
                &mut out_eof,
                "stdout",
                stdout_limit,
                &mut stream_overflow,
            );
            drain_channel(
                &rx_err,
                &mut stderr_buf,
                &mut err_eof,
                "stderr",
                stderr_limit,
                &mut stream_overflow,
            );

            if stream_overflow.is_some() && streams.terminate_on_overflow {
                child.kill_tree()?;
                break;
            }
            if Instant::now() >= wall_deadline {
                timed_out = true;
                child.kill_tree()?;
                break;
            }
            if let Some(status) = child.try_wait()? {
                exit_code = status.code;
                exit_signal = status.signal;
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }

        let drain_deadline = Instant::now() + streams.drain_timeout;
        while (!out_eof || !err_eof) && Instant::now() < drain_deadline {
            drain_channel(
                &rx_out,
                &mut stdout_buf,
                &mut out_eof,
                "stdout",
                stdout_limit,
                &mut stream_overflow,
            );
            drain_channel(
                &rx_err,
                &mut stderr_buf,
                &mut err_eof,
                "stderr",
                stderr_limit,
                &mut stream_overflow,
            );
            if !out_eof || !err_eof {
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        // Verify cleanup (which kills Job / process tree, closing child pipe ends so readers finish).
        // Always drop receivers and join reader threads even if `verify_and_cleanup()` returns Err.
        let duration = t0.elapsed();
        let telemetry_error = child.post_run_telemetry();
        let evidence = child.capability_evidence();
        let cleanup_res = child.verify_and_cleanup();

        drop(rx_out);
        drop(rx_err);
        if let Some(h) = h_out {
            let _ = h.join();
        }
        if let Some(h) = h_err {
            let _ = h.join();
        }
        let cleanup = cleanup_res?;

        Ok(SupervisedExecution {
            stdout: String::from_utf8_lossy(&stdout_buf).into_owned(),
            stderr: String::from_utf8_lossy(&stderr_buf).into_owned(),
            exit_code,
            exit_signal,
            duration,
            timed_out,
            stream_overflow,
            telemetry_error,
            evidence,
            cleanup,
        })
    }
}

#[cfg(unix)]
fn set_nonblocking(fd: libc::c_int) -> Result<(), SandboxError> {
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags < 0 {
            return Err(SandboxError::IoFailure(format!(
                "fcntl(F_GETFL) failed: {}",
                std::io::Error::last_os_error()
            )));
        }
        if libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
            return Err(SandboxError::IoFailure(format!(
                "fcntl(F_SETFL, O_NONBLOCK) failed: {}",
                std::io::Error::last_os_error()
            )));
        }
    }
    Ok(())
}

#[cfg(all(test, unix))]
thread_local! {
    static TEST_SUPERVISOR_IO_FAULT: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

#[cfg(unix)]
fn take_injected_io_fault(expected: u8) -> bool {
    #[cfg(test)]
    {
        TEST_SUPERVISOR_IO_FAULT.with(|cell| {
            if cell.get() == expected {
                cell.set(0);
                true
            } else {
                false
            }
        })
    }
    #[cfg(not(test))]
    {
        let _ = expected;
        false
    }
}

#[cfg(unix)]
#[allow(clippy::too_many_arguments)]
fn poll_and_drain_once(
    stdout_fd: &mut Option<OwnedFd>,
    stderr_fd: &mut Option<OwnedFd>,
    stdout_buf: &mut Vec<u8>,
    stderr_buf: &mut Vec<u8>,
    streams: &StreamBudgetConfig,
    stdout_overflow: &mut bool,
    stderr_overflow: &mut bool,
    timeout_ms: libc::c_int,
) -> Result<(), SandboxError> {
    let mut fds = Vec::with_capacity(2);
    let mut is_stdout = [false; 2];

    if let Some(ref fd) = stdout_fd {
        is_stdout[fds.len()] = true;
        fds.push(libc::pollfd {
            fd: fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        });
    }
    if let Some(ref fd) = stderr_fd {
        is_stdout[fds.len()] = false;
        fds.push(libc::pollfd {
            fd: fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        });
    }

    if fds.is_empty() {
        return Ok(());
    }

    if take_injected_io_fault(1) {
        return Err(SandboxError::IoFailure("injected poll failure".to_string()));
    }

    let rc = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout_ms) };
    if rc < 0 {
        let err = std::io::Error::last_os_error();
        if err.kind() == std::io::ErrorKind::Interrupted {
            return Ok(());
        }
        return Err(SandboxError::IoFailure(format!("poll() failed: {err}")));
    }

    for (idx, pfd) in fds.iter().enumerate() {
        if pfd.revents == 0 {
            continue;
        }
        if is_stdout[idx] {
            let eof_or_ov = drain_nonblocking_fd(
                pfd.fd,
                stdout_buf,
                streams.stdout_limit_bytes,
                stdout_overflow,
            )?;
            // Only close on confirmed EOF/overflow or fatal poll error — never prematurely on POLLHUP
            // alone when drain_nonblocking_fd returned EAGAIN with kernel pipe data still pending.
            if eof_or_ov || (pfd.revents & (libc::POLLERR | libc::POLLNVAL)) != 0 {
                *stdout_fd = None;
            }
        } else {
            let eof_or_ov = drain_nonblocking_fd(
                pfd.fd,
                stderr_buf,
                streams.stderr_limit_bytes,
                stderr_overflow,
            )?;
            if eof_or_ov || (pfd.revents & (libc::POLLERR | libc::POLLNVAL)) != 0 {
                *stderr_fd = None;
            }
        }
    }

    Ok(())
}

#[cfg(unix)]
fn drain_nonblocking_fd(
    fd: libc::c_int,
    out: &mut Vec<u8>,
    limit_bytes: usize,
    overflow_flag: &mut bool,
) -> Result<bool, SandboxError> {
    let mut chunk = [0u8; 4096];
    loop {
        if take_injected_io_fault(2) {
            return Err(SandboxError::IoFailure(
                "injected pipe read failure".to_string(),
            ));
        }
        let rem = limit_bytes.saturating_sub(out.len());
        let max_read = if rem == 0 { 1 } else { chunk.len().min(rem) };
        let n = unsafe { libc::read(fd, chunk.as_mut_ptr() as *mut libc::c_void, max_read) };
        if n > 0 {
            let n = n as usize;
            if rem == 0 {
                *overflow_flag = true;
                return Ok(true);
            }
            out.extend_from_slice(&chunk[..n]);
        } else if n == 0 {
            return Ok(true); // EOF
        } else {
            let err = std::io::Error::last_os_error();
            match err.raw_os_error() {
                Some(code) if code == libc::EAGAIN || code == libc::EWOULDBLOCK => {
                    return Ok(false);
                }
                Some(code) if code == libc::EINTR => continue,
                _ => return Err(SandboxError::IoFailure(format!("read(pipe) failed: {err}"))),
            }
        }
    }
}

#[cfg(all(test, unix))]
mod emergency_teardown_tests {
    use super::*;
    use crate::capabilities::CapabilityEvidenceRecord;
    use crate::config::StreamBudgetConfig;
    use crate::traits::ChildExitStatus;
    use std::os::unix::io::OwnedFd;

    struct FailingWaitChild {
        kill_calls: usize,
        cleanup_calls: usize,
        fail_kill: bool,
        fail_cleanup: bool,
    }

    impl IsolatedChild for FailingWaitChild {
        fn root_pid(&self) -> u32 {
            42
        }

        fn try_wait(&mut self) -> Result<Option<ChildExitStatus>, SandboxError> {
            Err(SandboxError::IoFailure("injected wait failure".to_string()))
        }

        fn kill_tree(&mut self) -> Result<(), SandboxError> {
            self.kill_calls += 1;
            if self.fail_kill {
                Err(SandboxError::TeardownFailure(
                    "injected process-tree kill failure".to_string(),
                ))
            } else {
                Ok(())
            }
        }

        fn take_stdout_fd(&mut self) -> Option<OwnedFd> {
            None
        }

        fn take_stderr_fd(&mut self) -> Option<OwnedFd> {
            None
        }

        fn capability_evidence(&self) -> Vec<CapabilityEvidenceRecord> {
            Vec::new()
        }

        fn verify_and_cleanup(&mut self) -> Result<CleanupVerification, SandboxError> {
            self.cleanup_calls += 1;
            if self.fail_cleanup {
                Err(SandboxError::TeardownFailure(
                    "injected verified-cleanup failure".to_string(),
                ))
            } else {
                Ok(CleanupVerification {
                    cgroup_procs_empty: None,
                    cgroup_removed: None,
                    temp_dir_removed: true,
                    surviving_pids: Vec::new(),
                })
            }
        }
    }

    #[test]
    fn post_spawn_wait_failure_runs_and_reports_emergency_teardown() {
        let mut child = FailingWaitChild {
            kill_calls: 0,
            cleanup_calls: 0,
            fail_kill: false,
            fail_cleanup: false,
        };
        let error = ProcessSupervisor::supervise(
            &mut child,
            &StreamBudgetConfig::default(),
            Duration::from_secs(1),
        )
        .expect_err("injected wait failure should reach the caller");
        assert!(
            matches!(error, SandboxError::IoFailure(message) if message.contains("injected wait failure"))
        );
        assert_eq!(child.kill_calls, 1, "emergency process-tree kill must run");
        assert_eq!(child.cleanup_calls, 1, "verified cleanup must run");

        let mut cleanup_failure = FailingWaitChild {
            kill_calls: 0,
            cleanup_calls: 0,
            fail_kill: true,
            fail_cleanup: true,
        };
        let error = ProcessSupervisor::supervise(
            &mut cleanup_failure,
            &StreamBudgetConfig::default(),
            Duration::from_secs(1),
        )
        .expect_err("teardown failures must not be swallowed");
        let message = error.to_string();
        assert!(message.contains("injected wait failure"));
        assert!(message.contains("injected process-tree kill failure"));
        assert!(message.contains("injected verified-cleanup failure"));
        assert_eq!(cleanup_failure.kill_calls, 1);
        assert_eq!(cleanup_failure.cleanup_calls, 1);
    }

    struct PipeStreamFaultChild {
        stdout_fd: Option<OwnedFd>,
        _write_keepalive: OwnedFd,
        kill_calls: usize,
        cleanup_calls: usize,
        fail_kill: bool,
        fail_cleanup: bool,
    }

    impl PipeStreamFaultChild {
        fn with_initial_byte(initial: Option<&[u8]>, fail_kill: bool, fail_cleanup: bool) -> Self {
            use std::os::unix::io::FromRawFd;
            let mut fds = [0 as libc::c_int; 2];
            assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
            let read_fd = unsafe { OwnedFd::from_raw_fd(fds[0]) };
            let write_fd = unsafe { OwnedFd::from_raw_fd(fds[1]) };
            if let Some(bytes) = initial {
                let written = unsafe {
                    libc::write(
                        write_fd.as_raw_fd(),
                        bytes.as_ptr() as *const libc::c_void,
                        bytes.len(),
                    )
                };
                assert_eq!(written, bytes.len() as isize);
            }
            Self {
                stdout_fd: Some(read_fd),
                _write_keepalive: write_fd,
                kill_calls: 0,
                cleanup_calls: 0,
                fail_kill,
                fail_cleanup,
            }
        }
    }

    impl IsolatedChild for PipeStreamFaultChild {
        fn root_pid(&self) -> u32 {
            43
        }

        fn try_wait(&mut self) -> Result<Option<ChildExitStatus>, SandboxError> {
            Ok(None)
        }

        fn kill_tree(&mut self) -> Result<(), SandboxError> {
            self.kill_calls += 1;
            if self.fail_kill {
                Err(SandboxError::TeardownFailure(
                    "injected pipe-fault kill failure".to_string(),
                ))
            } else {
                Ok(())
            }
        }

        fn take_stdout_fd(&mut self) -> Option<OwnedFd> {
            self.stdout_fd.take()
        }

        fn take_stderr_fd(&mut self) -> Option<OwnedFd> {
            None
        }

        fn capability_evidence(&self) -> Vec<CapabilityEvidenceRecord> {
            Vec::new()
        }

        fn verify_and_cleanup(&mut self) -> Result<CleanupVerification, SandboxError> {
            self.cleanup_calls += 1;
            if self.fail_cleanup {
                Err(SandboxError::TeardownFailure(
                    "injected pipe-fault cleanup failure".to_string(),
                ))
            } else {
                Ok(CleanupVerification {
                    cgroup_procs_empty: None,
                    cgroup_removed: None,
                    temp_dir_removed: true,
                    surviving_pids: Vec::new(),
                })
            }
        }
    }

    #[test]
    fn poll_and_read_failures_run_and_preserve_emergency_teardown() {
        TEST_SUPERVISOR_IO_FAULT.with(|c| c.set(1));
        let mut poll_child = PipeStreamFaultChild::with_initial_byte(None, false, false);
        let poll_err = ProcessSupervisor::supervise(
            &mut poll_child,
            &StreamBudgetConfig::default(),
            Duration::from_secs(1),
        )
        .expect_err("poll failure must abort supervision");
        assert!(
            matches!(poll_err, SandboxError::IoFailure(msg) if msg.contains("injected poll failure"))
        );
        assert_eq!(poll_child.kill_calls, 1);
        assert_eq!(poll_child.cleanup_calls, 1);

        TEST_SUPERVISOR_IO_FAULT.with(|c| c.set(2));
        let mut read_child = PipeStreamFaultChild::with_initial_byte(Some(b"hi"), false, false);
        let read_err = ProcessSupervisor::supervise(
            &mut read_child,
            &StreamBudgetConfig::default(),
            Duration::from_secs(1),
        )
        .expect_err("pipe read failure must abort supervision");
        assert!(
            matches!(read_err, SandboxError::IoFailure(msg) if msg.contains("injected pipe read failure"))
        );
        assert_eq!(read_child.kill_calls, 1);
        assert_eq!(read_child.cleanup_calls, 1);

        TEST_SUPERVISOR_IO_FAULT.with(|c| c.set(2));
        let mut read_teardown_fail =
            PipeStreamFaultChild::with_initial_byte(Some(b"hi"), true, true);
        let combined = ProcessSupervisor::supervise(
            &mut read_teardown_fail,
            &StreamBudgetConfig::default(),
            Duration::from_secs(1),
        )
        .expect_err("teardown failure after read failure must combine both errors");
        let combined_msg = combined.to_string();
        assert!(combined_msg.contains("injected pipe read failure"));
        assert!(combined_msg.contains("injected pipe-fault kill failure"));
        assert!(combined_msg.contains("injected pipe-fault cleanup failure"));
        assert_eq!(read_teardown_fail.kill_calls, 1);
        assert_eq!(read_teardown_fail.cleanup_calls, 1);
    }
}
