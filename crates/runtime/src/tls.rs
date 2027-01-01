//! Verified TLS client and server transport backed by OpenSSL/LibreSSL dynamic libraries.

#[cfg(any(unix, windows))]
use std::ffi::{c_char, c_int, CString};
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::path::Path;

#[cfg(any(unix, windows))]
#[repr(C)]
struct SyntraTlsConn {
    _private: [u8; 0],
}

#[cfg(any(unix, windows))]
#[repr(C)]
struct SyntraTlsServerCtx {
    _private: [u8; 0],
}

#[cfg(any(unix, windows))]
extern "C" {
    fn syntra_tls_connect_fd(
        fd: isize,
        host: *const c_char,
        ca_pem_path: *const c_char,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> *mut SyntraTlsConn;
    fn syntra_tls_server_ctx_new(
        cert_pem_path: *const c_char,
        key_pem_path: *const c_char,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> *mut SyntraTlsServerCtx;
    fn syntra_tls_server_ctx_free(server_ctx: *mut SyntraTlsServerCtx);
    fn syntra_tls_accept_fd(
        server_ctx: *mut SyntraTlsServerCtx,
        fd: isize,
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
    fn syntra_tls_accept_nb_begin(
        server_ctx: *mut SyntraTlsServerCtx,
        fd: isize,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> *mut SyntraTlsConn;
    fn syntra_tls_handshake_step(
        conn: *mut SyntraTlsConn,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn syntra_tls_try_read(
        conn: *mut SyntraTlsConn,
        buf: *mut c_char,
        cap: usize,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn syntra_tls_try_write(
        conn: *mut SyntraTlsConn,
        buf: *const c_char,
        len: usize,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> c_int;
}

/// Outcome of a single non-blocking TLS read or write attempt.
pub enum TlsNbIo {
    Bytes(usize),
    Eof,
    WantRead,
    WantWrite,
}

#[cfg(any(unix, windows))]
fn c_err_to_string(buf: &[u8]) -> String {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).trim().to_string()
}

#[cfg(any(unix, windows))]
fn raw_socket_handle(socket: &TcpStream) -> isize {
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        socket.as_raw_fd() as isize
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket;
        socket.as_raw_socket() as isize
    }
}

/// Reusable TLS 1.2+ server context owning loaded certificate chain and private key.
pub struct TlsServerContext {
    #[cfg(any(unix, windows))]
    ctx: *mut SyntraTlsServerCtx,
    #[cfg(not(any(unix, windows)))]
    _unsupported: (),
}

// SAFETY: OpenSSL SSL_CTX is immutable after configuration (cert/key/min-proto loaded once in
// `TlsServerContext::new`) and safe to share across threads for `SSL_new` / `SSL_accept`.
unsafe impl Send for TlsServerContext {}
unsafe impl Sync for TlsServerContext {}

impl TlsServerContext {
    pub fn new(cert_pem_path: &Path, key_pem_path: &Path) -> Result<Self, String> {
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (cert_pem_path, key_pem_path);
            Err("TLS server is unsupported on this target OS".to_string())
        }

        #[cfg(any(unix, windows))]
        {
            let cert_str = cert_pem_path
                .to_str()
                .ok_or_else(|| "TLS certificate path is not valid UTF-8".to_string())?;
            let key_str = key_pem_path
                .to_str()
                .ok_or_else(|| "TLS private key path is not valid UTF-8".to_string())?;
            let cert_c = CString::new(cert_str)
                .map_err(|_| "TLS certificate path contains interior NUL byte".to_string())?;
            let key_c = CString::new(key_str)
                .map_err(|_| "TLS private key path contains interior NUL byte".to_string())?;
            let mut err_buf = [0u8; 512];
            let ctx = unsafe {
                syntra_tls_server_ctx_new(
                    cert_c.as_ptr(),
                    key_c.as_ptr(),
                    err_buf.as_mut_ptr().cast::<c_char>(),
                    err_buf.len(),
                )
            };
            if ctx.is_null() {
                let msg = c_err_to_string(&err_buf);
                return Err(if msg.is_empty() {
                    "failed to initialize TLS server context".to_string()
                } else {
                    msg
                });
            }
            Ok(Self { ctx })
        }
    }
}

impl Drop for TlsServerContext {
    fn drop(&mut self) {
        #[cfg(any(unix, windows))]
        {
            if !self.ctx.is_null() {
                unsafe {
                    syntra_tls_server_ctx_free(self.ctx);
                }
                self.ctx = std::ptr::null_mut();
            }
        }
    }
}

#[cfg(any(unix, windows))]
enum TlsSocketBacking {
    Tcp(TcpStream),
    #[cfg(unix)]
    #[allow(dead_code)]
    Owned(std::os::fd::OwnedFd),
}

/// Verified TLS stream owning its underlying socket.
pub struct TlsTcpStream {
    #[cfg(any(unix, windows))]
    backing: TlsSocketBacking,
    #[cfg(any(unix, windows))]
    conn: *mut SyntraTlsConn,
    #[cfg(not(any(unix, windows)))]
    _unsupported: (),
}

// SAFETY: Ownership of `conn` is uniquely held inside `TlsTcpStream` (guarded by `&mut self` or
// `Mutex` in callers like `TcpStreamHandle`), and OpenSSL sessions tolerate synchronized
// cross-thread transfer cleanly.
unsafe impl Send for TlsTcpStream {}

impl TlsTcpStream {
    #[cfg(any(unix, windows))]
    fn upgrade_backing(
        raw_fd: isize,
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

    /// Upgrades an already-connected `TcpStream` to verified client TLS with hostname and X.509 trust validation.
    pub fn upgrade(
        socket: TcpStream,
        host: &str,
        ca_pem_path: Option<&Path>,
    ) -> Result<Self, String> {
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (socket, host, ca_pem_path);
            Err("verified TLS is unsupported on this target OS".to_string())
        }

        #[cfg(any(unix, windows))]
        {
            let raw_fd = raw_socket_handle(&socket);
            Self::upgrade_backing(raw_fd, TlsSocketBacking::Tcp(socket), host, ca_pem_path)
        }
    }

    /// Performs an inbound TLS 1.2+ server handshake (`SSL_accept`) on an accepted `TcpStream`.
    pub fn accept(socket: TcpStream, server_ctx: &TlsServerContext) -> Result<Self, String> {
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (socket, server_ctx);
            Err("TLS server is unsupported on this target OS".to_string())
        }

        #[cfg(any(unix, windows))]
        {
            let raw_fd = raw_socket_handle(&socket);
            let mut err_buf = [0u8; 512];
            let conn = unsafe {
                syntra_tls_accept_fd(
                    server_ctx.ctx,
                    raw_fd,
                    err_buf.as_mut_ptr().cast::<c_char>(),
                    err_buf.len(),
                )
            };
            if conn.is_null() {
                let msg = c_err_to_string(&err_buf);
                return Err(if msg.is_empty() {
                    "TLS server handshake failed".to_string()
                } else {
                    msg
                });
            }
            Ok(Self {
                backing: TlsSocketBacking::Tcp(socket),
                conn,
            })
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
        let raw_fd = fd.as_raw_fd() as isize;
        Self::upgrade_backing(raw_fd, TlsSocketBacking::Owned(fd), host, ca_pem_path)
    }

    /// Performs an inbound TLS 1.2+ server handshake (`SSL_accept`) on an owned descriptor (`TcpStream` or `UnixStream`).
    #[cfg(unix)]
    pub fn accept_fd(
        fd: std::os::fd::OwnedFd,
        server_ctx: &TlsServerContext,
    ) -> Result<Self, String> {
        use std::os::fd::AsRawFd;
        let raw_fd = fd.as_raw_fd() as isize;
        let mut err_buf = [0u8; 512];
        let conn = unsafe {
            syntra_tls_accept_fd(
                server_ctx.ctx,
                raw_fd,
                err_buf.as_mut_ptr().cast::<c_char>(),
                err_buf.len(),
            )
        };
        if conn.is_null() {
            let msg = c_err_to_string(&err_buf);
            return Err(if msg.is_empty() {
                "TLS server handshake failed".to_string()
            } else {
                msg
            });
        }
        Ok(Self {
            backing: TlsSocketBacking::Owned(fd),
            conn,
        })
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

    pub fn try_clone_raw(&self) -> Option<TcpStream> {
        #[cfg(any(unix, windows))]
        {
            match &self.backing {
                TlsSocketBacking::Tcp(tcp) => tcp.try_clone().ok(),
                #[cfg(unix)]
                TlsSocketBacking::Owned(_) => None,
            }
        }
        #[cfg(not(any(unix, windows)))]
        {
            None
        }
    }

    pub fn raw_handle(&self) -> Result<isize, String> {
        #[cfg(any(unix, windows))]
        {
            match &self.backing {
                TlsSocketBacking::Tcp(tcp) => Ok(raw_socket_handle(tcp)),
                #[cfg(unix)]
                TlsSocketBacking::Owned(fd) => {
                    use std::os::fd::AsRawFd;
                    Ok(fd.as_raw_fd() as isize)
                }
            }
        }
        #[cfg(not(any(unix, windows)))]
        {
            Err("TLS raw socket handle is unsupported on this OS".to_string())
        }
    }

    pub fn accept_nb_begin(
        stream: TcpStream,
        server_ctx: &TlsServerContext,
    ) -> Result<Self, String> {
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (stream, server_ctx);
            Err("TLS server is unsupported on this target OS".to_string())
        }

        #[cfg(any(unix, windows))]
        {
            let fd = raw_socket_handle(&stream);
            let mut err_buf = [0u8; 512];
            let conn = unsafe {
                syntra_tls_accept_nb_begin(
                    server_ctx.ctx,
                    fd,
                    err_buf.as_mut_ptr().cast::<c_char>(),
                    err_buf.len(),
                )
            };
            if conn.is_null() {
                let msg = c_err_to_string(&err_buf);
                return Err(if msg.is_empty() {
                    "non-blocking TLS server init failed".to_string()
                } else {
                    msg
                });
            }
            Ok(Self {
                backing: TlsSocketBacking::Tcp(stream),
                conn,
            })
        }
    }

    /// Advances non-blocking server TLS handshake: 0 = done, 1 = WANT_READ, 2 = WANT_WRITE.
    pub fn handshake_step(&mut self) -> Result<i64, String> {
        #[cfg(not(any(unix, windows)))]
        {
            Err("TLS server is unsupported on this target OS".to_string())
        }
        #[cfg(any(unix, windows))]
        {
            if self.conn.is_null() {
                return Err("TLS stream is closed".to_string());
            }
            let mut err_buf = [0u8; 512];
            let rc = unsafe {
                syntra_tls_handshake_step(
                    self.conn,
                    err_buf.as_mut_ptr().cast::<c_char>(),
                    err_buf.len(),
                )
            };
            if rc >= 0 {
                Ok(rc as i64)
            } else {
                let msg = c_err_to_string(&err_buf);
                Err(if msg.is_empty() {
                    "non-blocking TLS handshake failed".to_string()
                } else {
                    msg
                })
            }
        }
    }

    pub fn try_read(&mut self, buf: &mut [u8]) -> Result<TlsNbIo, String> {
        #[cfg(not(any(unix, windows)))]
        {
            let _ = buf;
            Err("TLS is unsupported on this target OS".to_string())
        }
        #[cfg(any(unix, windows))]
        {
            if self.conn.is_null() {
                return Err("TLS stream is closed".to_string());
            }
            if buf.is_empty() {
                return Ok(TlsNbIo::Bytes(0));
            }
            let mut err_buf = [0u8; 512];
            let n = unsafe {
                syntra_tls_try_read(
                    self.conn,
                    buf.as_mut_ptr().cast::<c_char>(),
                    buf.len(),
                    err_buf.as_mut_ptr().cast::<c_char>(),
                    err_buf.len(),
                )
            };
            if n > 0 {
                Ok(TlsNbIo::Bytes(n as usize))
            } else if n == 0 {
                Ok(TlsNbIo::Eof)
            } else if n == -3 {
                Ok(TlsNbIo::WantRead)
            } else if n == -4 {
                Ok(TlsNbIo::WantWrite)
            } else {
                let msg = c_err_to_string(&err_buf);
                Err(if msg.is_empty() {
                    "non-blocking TLS read failed".to_string()
                } else {
                    msg
                })
            }
        }
    }

    pub fn try_write(&mut self, buf: &[u8]) -> Result<TlsNbIo, String> {
        #[cfg(not(any(unix, windows)))]
        {
            let _ = buf;
            Err("TLS is unsupported on this target OS".to_string())
        }
        #[cfg(any(unix, windows))]
        {
            if self.conn.is_null() {
                return Err("TLS stream is closed".to_string());
            }
            if buf.is_empty() {
                return Ok(TlsNbIo::Bytes(0));
            }
            let mut err_buf = [0u8; 512];
            let n = unsafe {
                syntra_tls_try_write(
                    self.conn,
                    buf.as_ptr().cast::<c_char>(),
                    buf.len(),
                    err_buf.as_mut_ptr().cast::<c_char>(),
                    err_buf.len(),
                )
            };
            if n >= 0 {
                Ok(TlsNbIo::Bytes(n as usize))
            } else if n == -3 {
                Ok(TlsNbIo::WantRead)
            } else if n == -4 {
                Ok(TlsNbIo::WantWrite)
            } else {
                let msg = c_err_to_string(&err_buf);
                Err(if msg.is_empty() {
                    "non-blocking TLS write failed".to_string()
                } else {
                    msg
                })
            }
        }
    }

    pub fn shutdown(&mut self) {
        #[cfg(any(unix, windows))]
        {
            if !self.conn.is_null() {
                unsafe {
                    syntra_tls_close(self.conn);
                }
                self.conn = std::ptr::null_mut();
            }
            match &self.backing {
                TlsSocketBacking::Tcp(tcp) => {
                    let _ = tcp.shutdown(std::net::Shutdown::Both);
                }
                #[cfg(unix)]
                TlsSocketBacking::Owned(_) => {}
            }
        }
    }
}

impl Read for TlsTcpStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        #[cfg(not(any(unix, windows)))]
        {
            let _ = buf;
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "verified TLS is unsupported on this target OS",
            ))
        }

        #[cfg(any(unix, windows))]
        {
            if self.conn.is_null() || buf.is_empty() {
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
        #[cfg(not(any(unix, windows)))]
        {
            let _ = buf;
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "verified TLS is unsupported on this target OS",
            ))
        }

        #[cfg(any(unix, windows))]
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
        #[cfg(any(unix, windows))]
        {
            match &mut self.backing {
                TlsSocketBacking::Tcp(tcp) => tcp.flush(),
                #[cfg(unix)]
                TlsSocketBacking::Owned(_) => Ok(()),
            }
        }
        #[cfg(not(any(unix, windows)))]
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
