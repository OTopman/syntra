//! Verified TLS client transport backed by platform system trust stores and hostname checks.

use std::ffi::{c_char, c_int, c_void, CString};
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::path::Path;

#[repr(C)]
struct SyntraTlsConn {
    _private: [u8; 0],
}

#[cfg(unix)]
extern "C" {
    fn syntra_tls_connect_fd(
        fd: c_int,
        host: *const c_char,
        ca_pem_path: *const c_char,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> *mut SyntraTlsConn;
    fn syntra_tls_read(
        conn: *mut SyntraTlsConn,
        buf: *mut c_char,
        cap: usize,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn syntra_tls_write(
        conn: *mut SyntraTlsConn,
        buf: *const c_char,
        len: usize,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn syntra_tls_close(conn: *mut SyntraTlsConn);
}

fn c_err_to_string(buf: &[u8]) -> String {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).trim().to_string()
}

#[cfg(unix)]
enum TlsSocketBacking {
    Tcp(TcpStream),
    #[allow(dead_code)]
    Owned(std::os::fd::OwnedFd),
}

/// Verified TLS stream owning its underlying socket.
pub struct TlsTcpStream {
    #[cfg(unix)]
    backing: TlsSocketBacking,
    #[cfg(unix)]
    conn: *mut SyntraTlsConn,
    #[cfg(not(unix))]
    _unsupported: (),
}

// SAFETY: Ownership of `conn` is uniquely held inside `TlsTcpStream` (guarded by `&mut self` or
// `Mutex` in callers like `TcpStreamHandle`), and Security.framework / OpenSSL sessions tolerate
// synchronized cross-thread transfer cleanly.
unsafe impl Send for TlsTcpStream {}

impl TlsTcpStream {
    #[cfg(unix)]
    fn upgrade_backing(
        raw_fd: std::os::fd::RawFd,
        backing: TlsSocketBacking,
        host: &str,
        ca_pem_path: Option<&Path>,
    ) -> Result<Self, String> {
        let host_c = CString::new(host)
            .map_err(|_| "TLS hostname contains interior NUL byte".to_string())?;
        let ca_c = match ca_pem_path {
            Some(path) => {
                let s = path
                    .to_str()
                    .ok_or_else(|| "TLS CA certificate path is not valid UTF-8".to_string())?;
                Some(
                    CString::new(s)
                        .map_err(|_| "TLS CA path contains interior NUL byte".to_string())?,
                )
            }
            None => None,
        };
        let mut err_buf = [0u8; 512];
        let conn = unsafe {
            syntra_tls_connect_fd(
                raw_fd,
                host_c.as_ptr(),
                ca_c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()),
                err_buf.as_mut_ptr().cast::<c_char>(),
                err_buf.len(),
            )
        };
        if conn.is_null() {
            let msg = c_err_to_string(&err_buf);
            return Err(if msg.is_empty() {
                "TLS verification failed".to_string()
            } else {
                msg
            });
        }
        Ok(Self { backing, conn })
    }

    /// Upgrades an already-connected `TcpStream` to verified TLS with hostname and X.509 trust validation.
    pub fn upgrade(
        socket: TcpStream,
        host: &str,
        ca_pem_path: Option<&Path>,
    ) -> Result<Self, String> {
        #[cfg(not(unix))]
        {
            let _ = (socket, host, ca_pem_path);
            return Err("verified TLS is unsupported on this target OS".to_string());
        }

        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let raw_fd = socket.as_raw_fd();
            Self::upgrade_backing(raw_fd, TlsSocketBacking::Tcp(socket), host, ca_pem_path)
        }
    }

    /// Upgrades an already-connected owned stream descriptor (`TcpStream` or `UnixStream`) to verified TLS.
    #[cfg(unix)]
    pub fn upgrade_fd(
        fd: std::os::fd::OwnedFd,
        host: &str,
        ca_pem_path: Option<&Path>,
    ) -> Result<Self, String> {
        use std::os::fd::AsRawFd;
        let raw_fd = fd.as_raw_fd();
        Self::upgrade_backing(raw_fd, TlsSocketBacking::Owned(fd), host, ca_pem_path)
    }

    pub fn connect(host: &str, port: u16, ca_pem_path: Option<&Path>) -> Result<Self, String> {
        use std::net::ToSocketAddrs;
        use std::time::Duration;

        if host.trim().is_empty() || host.contains('\r') || host.contains('\n') {
            return Err("invalid TLS destination host".to_string());
        }
        let addrs: Vec<_> = (host, port)
            .to_socket_addrs()
            .map_err(|e| format!("failed to resolve '{host}:{port}': {e}"))?
            .collect();
        if addrs.is_empty() {
            return Err(format!("no addresses resolved for '{host}:{port}'"));
        }
        let mut last_err = None;
        for addr in addrs {
            match TcpStream::connect_timeout(&addr, Duration::from_secs(10)) {
                Ok(stream) => {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));
                    let _ = stream.set_nodelay(true);
                    return Self::upgrade(stream, host, ca_pem_path);
                }
                Err(e) => last_err = Some(e),
            }
        }
        Err(format!(
            "failed to connect to '{host}:{port}': {}",
            last_err
                .map(|e| e.to_string())
                .unwrap_or_else(|| "unknown connection error".to_string())
        ))
    }

    pub fn shutdown(&mut self) {
        #[cfg(unix)]
        {
            if !self.conn.is_null() {
                unsafe {
                    syntra_tls_close(self.conn);
                }
                self.conn = std::ptr::null_mut();
            }
            if let TlsSocketBacking::Tcp(ref tcp) = self.backing {
                let _ = tcp.shutdown(std::net::Shutdown::Both);
            }
        }
    }
}

impl Read for TlsTcpStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        #[cfg(not(unix))]
        {
            let _ = buf;
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "verified TLS is unsupported on this target OS",
            ));
        }

        #[cfg(unix)]
        {
            if self.conn.is_null() {
                return Ok(0);
            }
            if buf.is_empty() {
                return Ok(0);
            }
            let mut err_buf = [0u8; 512];
            let n = unsafe {
                syntra_tls_read(
                    self.conn,
                    buf.as_mut_ptr().cast::<c_char>(),
                    buf.len(),
                    err_buf.as_mut_ptr().cast::<c_char>(),
                    err_buf.len(),
                )
            };
            if n == -2 {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "TLS stream read timed out",
                ));
            }
            if n < 0 {
                let msg = c_err_to_string(&err_buf);
                return Err(io::Error::other(if msg.is_empty() {
                    "TLS read failed".to_string()
                } else {
                    msg
                }));
            }
            Ok(n as usize)
        }
    }
}

impl Write for TlsTcpStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        #[cfg(not(unix))]
        {
            let _ = buf;
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "verified TLS is unsupported on this target OS",
            ));
        }

        #[cfg(unix)]
        {
            if self.conn.is_null() {
                return Err(io::Error::new(
                    io::ErrorKind::NotConnected,
                    "TLS stream is closed",
                ));
            }
            let mut err_buf = [0u8; 512];
            let n = unsafe {
                syntra_tls_write(
                    self.conn,
                    buf.as_ptr().cast::<c_char>(),
                    buf.len(),
                    err_buf.as_mut_ptr().cast::<c_char>(),
                    err_buf.len(),
                )
            };
            if n == -2 {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "TLS stream write timed out",
                ));
            }
            if n < 0 {
                let msg = c_err_to_string(&err_buf);
                return Err(io::Error::other(if msg.is_empty() {
                    "TLS write failed".to_string()
                } else {
                    msg
                }));
            }
            Ok(n as usize)
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        #[cfg(unix)]
        {
            match &mut self.backing {
                TlsSocketBacking::Tcp(tcp) => tcp.flush(),
                TlsSocketBacking::Owned(_) => Ok(()),
            }
        }
        #[cfg(not(unix))]
        {
            Ok(())
        }
    }
}

impl Drop for TlsTcpStream {
    fn drop(&mut self) {
        self.shutdown();
    }
}

const _: *const c_void = std::ptr::null();
