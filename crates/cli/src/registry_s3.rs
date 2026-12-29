//! Pluggable storage backend for Syntra Package Registry:
//! - `LocalFsStorage`: crash-safe atomic filesystem storage with SHA-256 ETags and `0600` `_meta/` files
//! - `S3Storage`: zero-dependency pure-Rust **AWS Signature Version 4 (SigV4)** client over
//!   `syntra_runtime::tls` supporting AWS S3, Cloudflare R2, GCS S3-interop, and MinIO,
//!   including optimistic ETag CAS (`If-Match` / `If-None-Match`) for `_meta/` writes.

use crate::package::{atomic_write_bytes, hash_bytes_sha256, to_hex};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const S3_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const S3_IO_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_S3_RESPONSE_BYTES: usize = 64 * 1024 * 1024;

pub trait StorageBackend: Send + Sync {
    /// Reads object bytes + ETag string (`None` if not found).
    fn get(&self, key: &str) -> Result<Option<(Vec<u8>, String)>, String>;
    /// Atomically writes an object and returns its ETag.
    fn put_atomic(&self, key: &str, bytes: &[u8], content_type: &str) -> Result<String, String>;
    /// Optimistic compare-and-swap write (`expected_etag == None` means create-if-absent).
    /// Returns Err starting with `"CAS conflict:"` on concurrent update mismatch.
    fn put_if_match(
        &self,
        key: &str,
        bytes: &[u8],
        content_type: &str,
        expected_etag: Option<&str>,
    ) -> Result<String, String>;
    /// Returns true if `key` exists.
    fn exists(&self, key: &str) -> Result<bool, String>;
    /// Appends one line to an append-only audit log (best-effort atomic read-append-write on S3,
    /// `O_APPEND` on local filesystem).
    fn append_line(&self, key: &str, line: &str) -> Result<(), String>;
    /// Verifies storage reachability for `/healthz`.
    fn health_check(&self) -> Result<(), String>;
    /// Human-readable storage description.
    fn description(&self) -> String;
}

fn validate_storage_key(key: &str) -> Result<String, String> {
    let trimmed = key.trim_start_matches('/');
    if trimmed.is_empty()
        || trimmed.contains("..")
        || trimmed.contains('\\')
        || trimmed.contains('\0')
    {
        return Err(format!("Invalid storage object key '{key}'"));
    }
    Ok(trimmed.to_string())
}

// ============================================================================
// 1. Local Filesystem Storage Backend
// ============================================================================

pub struct LocalFsStorage {
    root: PathBuf,
}

impl LocalFsStorage {
    pub fn new(root: PathBuf) -> Result<Self, String> {
        fs::create_dir_all(&root).map_err(|e| {
            format!(
                "Failed to initialize local storage directory '{}': {e}",
                root.display()
            )
        })?;
        Ok(Self { root })
    }

    pub fn root_dir(&self) -> &Path {
        &self.root
    }

    fn key_to_path(&self, key: &str) -> Result<PathBuf, String> {
        let clean = validate_storage_key(key)?;
        let mut p = self.root.clone();
        for seg in clean.split('/') {
            if seg.is_empty() || seg == "." || seg == ".." {
                return Err(format!("Invalid storage key segment in '{key}'"));
            }
            p.push(seg);
        }
        Ok(p)
    }

    fn set_meta_perms_if_needed(key: &str, path: &Path) {
        if key.starts_with("_meta/") {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
            }
            #[cfg(not(unix))]
            {
                let _ = path;
            }
        }
    }
}

impl StorageBackend for LocalFsStorage {
    fn get(&self, key: &str) -> Result<Option<(Vec<u8>, String)>, String> {
        let path = self.key_to_path(key)?;
        match fs::read(&path) {
            Ok(bytes) => {
                let etag = format!("\"{}\"", hash_bytes_sha256(&bytes));
                Ok(Some((bytes, etag)))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("Failed reading '{}': {e}", path.display())),
        }
    }

    fn put_atomic(&self, key: &str, bytes: &[u8], _content_type: &str) -> Result<String, String> {
        let path = self.key_to_path(key)?;
        atomic_write_bytes(&path, bytes)
            .map_err(|e| format!("Failed writing '{}': {e}", path.display()))?;
        Self::set_meta_perms_if_needed(key, &path);
        Ok(format!("\"{}\"", hash_bytes_sha256(bytes)))
    }

    fn put_if_match(
        &self,
        key: &str,
        bytes: &[u8],
        content_type: &str,
        expected_etag: Option<&str>,
    ) -> Result<String, String> {
        let current = self.get(key)?;
        match (expected_etag, current) {
            (None, Some(_)) => {
                return Err(format!("CAS conflict: object '{key}' already exists"));
            }
            (Some(exp), Some((_, cur_etag))) if exp != cur_etag => {
                return Err(format!(
                    "CAS conflict: object '{key}' ETag mismatch (expected {exp}, found {cur_etag})"
                ));
            }
            (Some(_), None) => {
                return Err(format!(
                    "CAS conflict: object '{key}' does not exist for conditional update"
                ));
            }
            _ => {}
        }
        self.put_atomic(key, bytes, content_type)
    }

    fn exists(&self, key: &str) -> Result<bool, String> {
        Ok(self.key_to_path(key)?.is_file())
    }

    fn append_line(&self, key: &str, line: &str) -> Result<(), String> {
        let path = self.key_to_path(key)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed creating '{}': {e}", parent.display()))?;
        }
        let mut f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| format!("Failed opening audit log '{}': {e}", path.display()))?;
        writeln!(f, "{line}").map_err(|e| format!("Failed writing audit log: {e}"))?;
        let _ = f.sync_data();
        Self::set_meta_perms_if_needed(key, &path);
        Ok(())
    }

    fn health_check(&self) -> Result<(), String> {
        if self.root.is_dir() {
            Ok(())
        } else {
            Err(format!(
                "Storage directory '{}' is unavailable",
                self.root.display()
            ))
        }
    }

    fn description(&self) -> String {
        format!("local:{}", self.root.display())
    }
}

// ============================================================================
// 2. Pure-Rust HMAC-SHA256 & AWS Signature Version 4 (Zero External Crates)
// ============================================================================

pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut k_block = [0u8; BLOCK];
    if key.len() > BLOCK {
        let hashed = Sha256::digest(key);
        k_block[..32].copy_from_slice(&hashed);
    } else {
        k_block[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; BLOCK];
    let mut opad = [0x5cu8; BLOCK];
    for i in 0..BLOCK {
        ipad[i] ^= k_block[i];
        opad[i] ^= k_block[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(msg);
    let inner_digest = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_digest);
    let out = outer.finalize();
    let mut res = [0u8; 32];
    res.copy_from_slice(&out);
    res
}

fn aws_uri_encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Converts Unix epoch seconds into `(YYYYMMDD, YYYYMMDDTHHMMSSZ)` UTC timestamps.
pub fn format_amz_timestamps(epoch_secs: u64) -> (String, String) {
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm)
    let secs_of_day = epoch_secs % 86_400;
    let hour = secs_of_day / 3600;
    let min = (secs_of_day % 3600) / 60;
    let sec = secs_of_day % 60;

    let z = (epoch_secs / 86_400) as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };

    let date_stamp = format!("{year:04}{month:02}{day:02}");
    let amz_date = format!("{date_stamp}T{hour:02}{min:02}{sec:02}Z");
    (date_stamp, amz_date)
}

#[derive(Debug, Clone)]
pub struct SigV4Output {
    pub authorization: String,
    pub amz_date: String,
    pub payload_sha256: String,
    pub canonical_request: String,
    pub string_to_sign: String,
    pub signature_hex: String,
}

/// Pure-Rust AWS Signature Version 4 signing computation.
#[allow(clippy::too_many_arguments)]
pub fn sign_s3_v4_request(
    method: &str,
    canonical_uri: &str,
    canonical_query: &str,
    host: &str,
    extra_headers: &[(&str, &str)],
    payload: &[u8],
    access_key: &str,
    secret_key: &str,
    region: &str,
    service: &str,
    date_stamp: &str,
    amz_date: &str,
) -> SigV4Output {
    let payload_sha256 = hash_bytes_sha256(payload);

    let mut hdrs: Vec<(String, String)> = vec![
        ("host".to_string(), host.trim().to_string()),
        ("x-amz-content-sha256".to_string(), payload_sha256.clone()),
        ("x-amz-date".to_string(), amz_date.to_string()),
    ];
    for (k, v) in extra_headers {
        let kl = k.trim().to_ascii_lowercase();
        let vl = v.split_whitespace().collect::<Vec<_>>().join(" ");
        if !hdrs.iter().any(|(ek, _)| ek == &kl) {
            hdrs.push((kl, vl));
        }
    }
    hdrs.sort_by(|a, b| a.0.cmp(&b.0));

    let mut canonical_headers = String::new();
    let mut signed_header_names = Vec::with_capacity(hdrs.len());
    for (k, v) in &hdrs {
        canonical_headers.push_str(k);
        canonical_headers.push(':');
        canonical_headers.push_str(v);
        canonical_headers.push('\n');
        signed_header_names.push(k.as_str());
    }
    let signed_headers = signed_header_names.join(";");

    let encoded_uri = aws_uri_encode_path(canonical_uri);
    let canonical_request = format!(
        "{method}\n{encoded_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_sha256}"
    );
    let canonical_req_hash = hash_bytes_sha256(canonical_request.as_bytes());
    let credential_scope = format!("{date_stamp}/{region}/{service}/aws4_request");
    let string_to_sign =
        format!("AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{canonical_req_hash}");

    let k_date = hmac_sha256(
        format!("AWS4{secret_key}").as_bytes(),
        date_stamp.as_bytes(),
    );
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, service.as_bytes());
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let sig_bytes = hmac_sha256(&k_signing, string_to_sign.as_bytes());
    let signature_hex = to_hex(&sig_bytes);

    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={access_key}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature_hex}"
    );

    SigV4Output {
        authorization,
        amz_date: amz_date.to_string(),
        payload_sha256,
        canonical_request,
        string_to_sign,
        signature_hex,
    }
}

// ============================================================================
// 3. S3 / R2 / GCS S3-Interop / MinIO Storage Backend
// ============================================================================

#[derive(Debug, Clone)]
pub struct S3Config {
    pub bucket: String,
    pub prefix: String,
    pub endpoint: String, // e.g. "https://s3.us-east-1.amazonaws.com" or "http://127.0.0.1:9000"
    pub region: String,
    pub access_key: String,
    pub secret_key: String,
    pub session_token: Option<String>,
}

impl S3Config {
    /// Parses `s3://bucket/optional/prefix` combined with optional endpoint/region/env credentials.
    pub fn from_uri(
        uri: &str,
        endpoint_override: Option<&str>,
        region_override: Option<&str>,
    ) -> Result<Self, String> {
        let rest = uri
            .strip_prefix("s3://")
            .ok_or_else(|| format!("S3 storage URI must start with 's3://': '{uri}'"))?;
        let (bucket, prefix) = match rest.split_once('/') {
            Some((b, p)) => (b.trim().to_string(), p.trim_matches('/').to_string()),
            None => (rest.trim().to_string(), String::new()),
        };
        if bucket.is_empty() {
            return Err(format!("Missing S3 bucket name in '{uri}'"));
        }
        let region = region_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| std::env::var("SYNTRA_S3_REGION").ok())
            .or_else(|| std::env::var("AWS_REGION").ok())
            .or_else(|| std::env::var("AWS_DEFAULT_REGION").ok())
            .unwrap_or_else(|| "us-east-1".to_string());

        let endpoint = endpoint_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| std::env::var("SYNTRA_S3_ENDPOINT").ok())
            .or_else(|| std::env::var("AWS_ENDPOINT_URL").ok())
            .unwrap_or_else(|| format!("https://s3.{region}.amazonaws.com"));

        let access_key = std::env::var("SYNTRA_S3_ACCESS_KEY")
            .or_else(|_| std::env::var("AWS_ACCESS_KEY_ID"))
            .map_err(|_| {
                "Missing AWS_ACCESS_KEY_ID / SYNTRA_S3_ACCESS_KEY for S3 storage".to_string()
            })?;
        let secret_key = std::env::var("SYNTRA_S3_SECRET_KEY")
            .or_else(|_| std::env::var("AWS_SECRET_ACCESS_KEY"))
            .map_err(|_| {
                "Missing AWS_SECRET_ACCESS_KEY / SYNTRA_S3_SECRET_KEY for S3 storage".to_string()
            })?;
        let session_token = std::env::var("AWS_SESSION_TOKEN")
            .ok()
            .filter(|s| !s.trim().is_empty());

        Ok(Self {
            bucket,
            prefix,
            endpoint: endpoint.trim_end_matches('/').to_string(),
            region,
            access_key,
            secret_key,
            session_token,
        })
    }
}

pub struct S3Storage {
    cfg: S3Config,
    https: bool,
    host: String,
    port: u16,
    host_header: String,
}

struct S3HttpResp {
    status: u16,
    etag: Option<String>,
    body: Vec<u8>,
}

enum S3Transport {
    Plain(TcpStream),
    Tls(syntra_runtime::tls::TlsTcpStream),
}

impl Read for S3Transport {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(s) => s.read(buf),
            Self::Tls(s) => s.read(buf),
        }
    }
}

impl Write for S3Transport {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Plain(s) => s.write(buf),
            Self::Tls(s) => s.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Plain(s) => s.flush(),
            Self::Tls(s) => s.flush(),
        }
    }
}

impl S3Storage {
    pub fn new(cfg: S3Config) -> Result<Self, String> {
        let (https, rest) = if let Some(r) = cfg.endpoint.strip_prefix("https://") {
            (true, r)
        } else if let Some(r) = cfg.endpoint.strip_prefix("http://") {
            (false, r)
        } else {
            return Err(format!("Invalid S3 endpoint scheme: '{}'", cfg.endpoint));
        };
        let authority = rest.split('/').next().unwrap_or(rest);
        let default_port = if https { 443 } else { 80 };
        let (host, port) = if let Some((h, p_str)) = authority.rsplit_once(':') {
            let p = p_str
                .parse::<u16>()
                .map_err(|_| format!("Invalid port in S3 endpoint '{}'", cfg.endpoint))?;
            (h.to_string(), p)
        } else {
            (authority.to_string(), default_port)
        };
        let host_header = if (https && port == 443) || (!https && port == 80) {
            host.clone()
        } else {
            format!("{host}:{port}")
        };
        Ok(Self {
            cfg,
            https,
            host,
            port,
            host_header,
        })
    }

    fn full_object_path(&self, key: &str) -> Result<String, String> {
        let clean = validate_storage_key(key)?;
        if self.cfg.prefix.is_empty() {
            Ok(format!("/{}/{clean}", self.cfg.bucket))
        } else {
            Ok(format!("/{}/{}/{clean}", self.cfg.bucket, self.cfg.prefix))
        }
    }

    fn send_signed(
        &self,
        method: &str,
        uri_path: &str,
        extra_headers: &[(&str, &str)],
        body: &[u8],
    ) -> Result<S3HttpResp, String> {
        let epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let (date_stamp, amz_date) = format_amz_timestamps(epoch);

        let mut all_extra: Vec<(&str, &str)> = extra_headers.to_vec();
        if let Some(ref st) = self.cfg.session_token {
            all_extra.push(("x-amz-security-token", st.as_str()));
        }

        let sig = sign_s3_v4_request(
            method,
            uri_path,
            "",
            &self.host_header,
            &all_extra,
            body,
            &self.cfg.access_key,
            &self.cfg.secret_key,
            &self.cfg.region,
            "s3",
            &date_stamp,
            &amz_date,
        );

        let addr = (self.host.as_str(), self.port)
            .to_socket_addrs()
            .map_err(|e| format!("Failed resolving S3 endpoint '{}': {e}", self.host))?
            .next()
            .ok_or_else(|| format!("No IP address resolved for S3 host '{}'", self.host))?;

        let tcp = TcpStream::connect_timeout(&addr, S3_CONNECT_TIMEOUT)
            .map_err(|e| format!("Failed connecting to S3 endpoint: {e}"))?;
        let _ = tcp.set_read_timeout(Some(S3_IO_TIMEOUT));
        let _ = tcp.set_write_timeout(Some(S3_IO_TIMEOUT));

        let mut transport = if self.https {
            let ca = std::env::var("SYNTRA_REGISTRY_CA")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from);
            let tls = syntra_runtime::tls::TlsTcpStream::upgrade(tcp, &self.host, ca.as_deref())
                .map_err(|e| format!("S3 TLS handshake failed: {e}"))?;
            S3Transport::Tls(tls)
        } else {
            S3Transport::Plain(tcp)
        };

        let encoded_uri = aws_uri_encode_path(uri_path);
        let mut req = format!(
            "{method} {encoded_uri} HTTP/1.1\r\nHost: {}\r\nContent-Length: {}\r\nx-amz-date: {}\r\nx-amz-content-sha256: {}\r\nAuthorization: {}\r\nConnection: close\r\n",
            self.host_header,
            body.len(),
            sig.amz_date,
            sig.payload_sha256,
            sig.authorization
        );
        for (k, v) in &all_extra {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str("\r\n");

        transport
            .write_all(req.as_bytes())
            .map_err(|e| format!("S3 write failed: {e}"))?;
        if !body.is_empty() {
            transport
                .write_all(body)
                .map_err(|e| format!("S3 body write failed: {e}"))?;
        }
        let _ = transport.flush();

        // Read full HTTP/1.1 response
        let mut buf = Vec::new();
        let mut chunk = [0u8; 8192];
        let header_end;
        loop {
            let n = transport
                .read(&mut chunk)
                .map_err(|e| format!("S3 read header failed: {e}"))?;
            if n == 0 {
                return Err("Unexpected EOF reading S3 HTTP response".to_string());
            }
            buf.extend_from_slice(&chunk[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                header_end = pos + 4;
                break;
            }
            if buf.len() > 64 * 1024 {
                return Err("S3 HTTP response headers exceed 64 KiB".to_string());
            }
        }
        let header_str = std::str::from_utf8(&buf[..header_end - 4])
            .map_err(|_| "S3 response headers not UTF-8".to_string())?;
        let mut lines = header_str.split("\r\n");
        let status_line = lines.next().unwrap_or("");
        let status: u16 = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| format!("Malformed S3 status line: '{status_line}'"))?;
        let mut content_len: Option<usize> = None;
        let mut etag: Option<String> = None;
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                let kl = k.trim().to_ascii_lowercase();
                if kl == "content-length" {
                    content_len = v.trim().parse().ok();
                } else if kl == "etag" {
                    etag = Some(v.trim().to_string());
                }
            }
        }

        let mut resp_body = if method == "HEAD" {
            Vec::new()
        } else {
            buf[header_end..].to_vec()
        };
        if method != "HEAD" {
            if let Some(cl) = content_len {
                if cl > MAX_S3_RESPONSE_BYTES {
                    return Err("S3 object exceeds 64 MiB limit".to_string());
                }
                while resp_body.len() < cl {
                    let n = transport
                        .read(&mut chunk)
                        .map_err(|e| format!("S3 read body failed: {e}"))?;
                    if n == 0 {
                        break;
                    }
                    resp_body.extend_from_slice(&chunk[..n]);
                }
                resp_body.truncate(cl);
            } else {
                loop {
                    let n = transport
                        .read(&mut chunk)
                        .map_err(|e| format!("S3 read body failed: {e}"))?;
                    if n == 0 {
                        break;
                    }
                    resp_body.extend_from_slice(&chunk[..n]);
                    if resp_body.len() > MAX_S3_RESPONSE_BYTES {
                        return Err("S3 object exceeds 64 MiB limit".to_string());
                    }
                }
            }
        }
        Ok(S3HttpResp {
            status,
            etag,
            body: resp_body,
        })
    }
}

impl StorageBackend for S3Storage {
    fn get(&self, key: &str) -> Result<Option<(Vec<u8>, String)>, String> {
        let uri_path = self.full_object_path(key)?;
        let resp = self.send_signed("GET", &uri_path, &[], &[])?;
        match resp.status {
            200 => {
                let etag = resp
                    .etag
                    .unwrap_or_else(|| format!("\"{}\"", hash_bytes_sha256(&resp.body)));
                Ok(Some((resp.body, etag)))
            }
            404 => Ok(None),
            code => Err(format!(
                "S3 GET '{key}' failed (HTTP {code}): {}",
                String::from_utf8_lossy(&resp.body)
            )),
        }
    }

    fn put_atomic(&self, key: &str, bytes: &[u8], content_type: &str) -> Result<String, String> {
        let uri_path = self.full_object_path(key)?;
        let resp = self.send_signed("PUT", &uri_path, &[("content-type", content_type)], bytes)?;
        if resp.status == 200 || resp.status == 201 {
            Ok(resp
                .etag
                .unwrap_or_else(|| format!("\"{}\"", hash_bytes_sha256(bytes))))
        } else {
            Err(format!(
                "S3 PUT '{key}' failed (HTTP {}): {}",
                resp.status,
                String::from_utf8_lossy(&resp.body)
            ))
        }
    }

    fn put_if_match(
        &self,
        key: &str,
        bytes: &[u8],
        content_type: &str,
        expected_etag: Option<&str>,
    ) -> Result<String, String> {
        let uri_path = self.full_object_path(key)?;
        let mut hdrs = vec![("content-type", content_type)];
        match expected_etag {
            Some(et) => hdrs.push(("if-match", et)),
            None => hdrs.push(("if-none-match", "*")),
        }
        let resp = self.send_signed("PUT", &uri_path, &hdrs, bytes)?;
        match resp.status {
            200 | 201 => Ok(resp
                .etag
                .unwrap_or_else(|| format!("\"{}\"", hash_bytes_sha256(bytes)))),
            409 | 412 => Err(format!(
                "CAS conflict: S3 conditional write rejected for '{key}' (HTTP {})",
                resp.status
            )),
            code => Err(format!(
                "S3 conditional PUT '{key}' failed (HTTP {code}): {}",
                String::from_utf8_lossy(&resp.body)
            )),
        }
    }

    fn exists(&self, key: &str) -> Result<bool, String> {
        let uri_path = self.full_object_path(key)?;
        let resp = self.send_signed("HEAD", &uri_path, &[], &[])?;
        match resp.status {
            200 => Ok(true),
            404 => Ok(false),
            code => Err(format!("S3 HEAD '{key}' failed (HTTP {code})")),
        }
    }

    fn append_line(&self, key: &str, line: &str) -> Result<(), String> {
        // Optimistic read-append-CAS retry loop (up to 4 retries)
        for _ in 0..4 {
            let (mut existing, etag_opt) = match self.get(key)? {
                Some((b, e)) => (b, Some(e)),
                None => (Vec::new(), None),
            };
            existing.extend_from_slice(line.as_bytes());
            existing.push(b'\n');
            match self.put_if_match(key, &existing, "application/x-ndjson", etag_opt.as_deref()) {
                Ok(_) => return Ok(()),
                Err(e) if e.starts_with("CAS conflict:") => continue,
                Err(e) => return Err(e),
            }
        }
        Err(format!(
            "CAS conflict: exhausted retries appending to '{key}'"
        ))
    }

    fn health_check(&self) -> Result<(), String> {
        let uri_path = format!("/{}", self.cfg.bucket);
        let resp = self.send_signed("HEAD", &uri_path, &[], &[])?;
        if resp.status == 200 || resp.status == 204 || resp.status == 404 {
            Ok(())
        } else {
            Err(format!("S3 health check failed (HTTP {})", resp.status))
        }
    }

    fn description(&self) -> String {
        if self.cfg.prefix.is_empty() {
            format!("s3://{}/ ({})", self.cfg.bucket, self.cfg.endpoint)
        } else {
            format!(
                "s3://{}/{} ({})",
                self.cfg.bucket, self.cfg.prefix, self.cfg.endpoint
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aws_sigv4_matches_official_aws_s3_get_object_test_vector() {
        // Official AWS S3 Signature Version 4 Example: GET Object
        // Reference: AWS S3 docs "Example: GET Object"
        // AccessKey: AKIAIOSFODNN7EXAMPLE
        // SecretKey: wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY
        // Date: 20130524T000000Z, Region: us-east-1, Service: s3
        // Host: examplebucket.s3.amazonaws.com, URI: /test.txt, Range: bytes=0-9
        let out = sign_s3_v4_request(
            "GET",
            "/test.txt",
            "",
            "examplebucket.s3.amazonaws.com",
            &[("range", "bytes=0-9")],
            b"",
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            "us-east-1",
            "s3",
            "20130524",
            "20130524T000000Z",
        );

        assert_eq!(
            out.payload_sha256,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            out.signature_hex,
            "f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
        assert_eq!(
            out.authorization,
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, SignedHeaders=host;range;x-amz-content-sha256;x-amz-date, Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
    }

    #[test]
    fn amz_timestamp_formatter_produces_exact_utc_calendar_dates() {
        // 2013-05-24T00:00:00Z == 1369353600
        let (d, ts) = format_amz_timestamps(1_369_353_600);
        assert_eq!(d, "20130524");
        assert_eq!(ts, "20130524T000000Z");
        // Leap day 2024-02-29T12:34:56Z == 1709210096
        let (d2, ts2) = format_amz_timestamps(1_709_210_096);
        assert_eq!(d2, "20240229");
        assert_eq!(ts2, "20240229T123456Z");
    }
}
