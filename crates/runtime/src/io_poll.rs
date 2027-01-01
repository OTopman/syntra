//! Safe Rust FFI wrapper over `native/syntra_io.c` (kqueue / epoll / IOCP).

use std::ffi::{c_char, c_int, CStr};

#[repr(C)]
struct SyntraIoPoller {
    _private: [u8; 0],
}

extern "C" {
    fn syntra_io_poller_backend() -> *const c_char;
    fn syntra_io_poller_create(err_buf: *mut c_char, err_cap: usize) -> *mut SyntraIoPoller;
    fn syntra_io_poller_destroy(p: *mut SyntraIoPoller);
    fn syntra_io_poller_register(
        p: *mut SyntraIoPoller,
        fd: isize,
        token: i64,
        interest: c_int,
        is_listener: c_int,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn syntra_io_poller_modify(
        p: *mut SyntraIoPoller,
        fd: isize,
        token: i64,
        interest: c_int,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn syntra_io_poller_deregister(
        p: *mut SyntraIoPoller,
        fd: isize,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn syntra_io_poller_wake(p: *mut SyntraIoPoller, err_buf: *mut c_char, err_cap: usize)
        -> c_int;
    fn syntra_io_poller_poll(
        p: *mut SyntraIoPoller,
        out_tokens: *mut i64,
        out_flags: *mut i64,
        max_events: c_int,
        timeout_ms: c_int,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn syntra_io_set_nonblocking(
        fd: isize,
        enabled: c_int,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn syntra_io_raise_nofile_limit(desired: i64);
}

pub fn raise_nofile_limit(desired: i64) {
    unsafe {
        syntra_io_raise_nofile_limit(desired);
    }
}

fn c_err_to_string(buf: &[u8]) -> String {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).trim().to_string()
}

pub fn set_fd_nonblocking(fd: isize, enabled: bool) -> Result<(), String> {
    let mut err_buf = [0u8; 256];
    let rc = unsafe {
        syntra_io_set_nonblocking(
            fd,
            if enabled { 1 } else { 0 },
            err_buf.as_mut_ptr().cast::<c_char>(),
            err_buf.len(),
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        let msg = c_err_to_string(&err_buf);
        Err(if msg.is_empty() {
            "IoPoller failed to update socket non-blocking mode".to_string()
        } else {
            msg
        })
    }
}

pub fn backend_name() -> String {
    unsafe {
        let ptr = syntra_io_poller_backend();
        if ptr.is_null() {
            "unsupported".to_string()
        } else {
            CStr::from_ptr(ptr).to_string_lossy().into_owned()
        }
    }
}

/// Thread-safe handle around the native C `syntra_io_poller_t`.
/// `syntra_io.c` internally synchronizes registration/wake/poll/close with a platform mutex.
pub struct NativeIoPoller {
    raw: *mut SyntraIoPoller,
}

unsafe impl Send for NativeIoPoller {}
unsafe impl Sync for NativeIoPoller {}

impl NativeIoPoller {
    pub fn new() -> Result<Self, String> {
        let mut err_buf = [0u8; 256];
        let raw = unsafe {
            syntra_io_poller_create(err_buf.as_mut_ptr().cast::<c_char>(), err_buf.len())
        };
        if raw.is_null() {
            let msg = c_err_to_string(&err_buf);
            return Err(if msg.is_empty() {
                "IoPoller creation failed".to_string()
            } else {
                msg
            });
        }
        Ok(Self { raw })
    }

    pub fn register(
        &self,
        fd: isize,
        token: i64,
        interest: i32,
        is_listener: bool,
    ) -> Result<(), String> {
        let mut err_buf = [0u8; 256];
        let rc = unsafe {
            syntra_io_poller_register(
                self.raw,
                fd,
                token,
                interest as c_int,
                if is_listener { 1 } else { 0 },
                err_buf.as_mut_ptr().cast::<c_char>(),
                err_buf.len(),
            )
        };
        if rc == 0 {
            Ok(())
        } else {
            let msg = c_err_to_string(&err_buf);
            Err(if msg.is_empty() {
                "IoPoller.register failed".to_string()
            } else {
                msg
            })
        }
    }

    pub fn modify(&self, fd: isize, token: i64, interest: i32) -> Result<(), String> {
        let mut err_buf = [0u8; 256];
        let rc = unsafe {
            syntra_io_poller_modify(
                self.raw,
                fd,
                token,
                interest as c_int,
                err_buf.as_mut_ptr().cast::<c_char>(),
                err_buf.len(),
            )
        };
        if rc == 0 {
            Ok(())
        } else {
            let msg = c_err_to_string(&err_buf);
            Err(if msg.is_empty() {
                "IoPoller.modify failed".to_string()
            } else {
                msg
            })
        }
    }

    pub fn deregister(&self, fd: isize) -> Result<(), String> {
        let mut err_buf = [0u8; 256];
        let rc = unsafe {
            syntra_io_poller_deregister(
                self.raw,
                fd,
                err_buf.as_mut_ptr().cast::<c_char>(),
                err_buf.len(),
            )
        };
        if rc == 0 {
            Ok(())
        } else {
            let msg = c_err_to_string(&err_buf);
            Err(if msg.is_empty() {
                "IoPoller.deregister failed".to_string()
            } else {
                msg
            })
        }
    }

    pub fn wake(&self) -> Result<(), String> {
        let mut err_buf = [0u8; 256];
        let rc = unsafe {
            syntra_io_poller_wake(
                self.raw,
                err_buf.as_mut_ptr().cast::<c_char>(),
                err_buf.len(),
            )
        };
        if rc == 0 {
            Ok(())
        } else {
            let msg = c_err_to_string(&err_buf);
            Err(if msg.is_empty() {
                "IoPoller.wake failed".to_string()
            } else {
                msg
            })
        }
    }

    pub fn poll(&self, max_events: usize, timeout_ms: i32) -> Result<Vec<i64>, String> {
        let cap = max_events.clamp(1, 4096);
        let mut tokens = vec![0i64; cap];
        let mut flags = vec![0i64; cap];
        let mut err_buf = [0u8; 256];
        let n = unsafe {
            syntra_io_poller_poll(
                self.raw,
                tokens.as_mut_ptr(),
                flags.as_mut_ptr(),
                cap as c_int,
                timeout_ms as c_int,
                err_buf.as_mut_ptr().cast::<c_char>(),
                err_buf.len(),
            )
        };
        if n < 0 {
            let msg = c_err_to_string(&err_buf);
            return Err(if msg.is_empty() {
                "IoPoller.poll failed".to_string()
            } else {
                msg
            });
        }
        let count = n as usize;
        let mut packed = Vec::with_capacity(count * 2);
        for i in 0..count {
            packed.push(tokens[i]);
            packed.push(flags[i]);
        }
        Ok(packed)
    }
}

impl Drop for NativeIoPoller {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe {
                syntra_io_poller_destroy(self.raw);
            }
            self.raw = std::ptr::null_mut();
        }
    }
}
