use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP_FILE_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, PartialEq)]
pub enum JsonValue {
    String(String),
    Number(String),
    Bool(bool),
    Null,
    Array(Vec<JsonValue>),
    Object(HashMap<String, JsonValue>),
}

struct JsonParser<'a> {
    input: &'a str,
    cursor: usize,
    max_depth: usize,
}

impl<'a> JsonParser<'a> {
    fn parse_top_object(
        input: &'a str,
        max_bytes: usize,
        max_depth: usize,
    ) -> Option<HashMap<String, JsonValue>> {
        if input.len() > max_bytes || max_depth == 0 {
            return None;
        }

        let mut parser = Self {
            input,
            cursor: 0,
            max_depth,
        };
        parser.skip_whitespace();
        let object = parser.parse_object(1)?;
        parser.skip_whitespace();
        (parser.cursor == input.len()).then_some(object)
    }

    fn skip_whitespace(&mut self) {
        while self
            .input
            .as_bytes()
            .get(self.cursor)
            .is_some_and(|byte| matches!(byte, b' ' | b'\n' | b'\r' | b'\t'))
        {
            self.cursor += 1;
        }
    }

    fn consume(&mut self, expected: u8) -> bool {
        if self.input.as_bytes().get(self.cursor) == Some(&expected) {
            self.cursor += 1;
            true
        } else {
            false
        }
    }

    fn parse_object(&mut self, depth: usize) -> Option<HashMap<String, JsonValue>> {
        if depth > self.max_depth || !self.consume(b'{') {
            return None;
        }

        let mut fields = HashMap::new();
        self.skip_whitespace();
        if !self.consume(b'}') {
            loop {
                self.skip_whitespace();
                let key = self.parse_string()?;
                self.skip_whitespace();
                if !self.consume(b':') {
                    return None;
                }
                self.skip_whitespace();
                let value = self.parse_value(depth)?;
                if fields.insert(key, value).is_some() {
                    return None;
                }

                self.skip_whitespace();
                if self.consume(b'}') {
                    break;
                }
                if !self.consume(b',') {
                    return None;
                }
            }
        }
        Some(fields)
    }

    fn parse_array(&mut self, depth: usize) -> Option<Vec<JsonValue>> {
        if depth > self.max_depth || !self.consume(b'[') {
            return None;
        }

        let mut items = Vec::new();
        self.skip_whitespace();
        if !self.consume(b']') {
            loop {
                self.skip_whitespace();
                items.push(self.parse_value(depth)?);
                self.skip_whitespace();
                if self.consume(b']') {
                    break;
                }
                if !self.consume(b',') {
                    return None;
                }
            }
        }
        Some(items)
    }

    fn parse_value(&mut self, depth: usize) -> Option<JsonValue> {
        match self.input.as_bytes().get(self.cursor).copied()? {
            b'"' => self.parse_string().map(JsonValue::String),
            b'{' => self.parse_object(depth + 1).map(JsonValue::Object),
            b'[' => self.parse_array(depth + 1).map(JsonValue::Array),
            b't' if self.consume_literal(b"true") => Some(JsonValue::Bool(true)),
            b'f' if self.consume_literal(b"false") => Some(JsonValue::Bool(false)),
            b'n' if self.consume_literal(b"null") => Some(JsonValue::Null),
            b'-' | b'0'..=b'9' => self.parse_number().map(JsonValue::Number),
            _ => None,
        }
    }

    fn parse_string(&mut self) -> Option<String> {
        if !self.consume(b'"') {
            return None;
        }
        let mut output = String::new();

        while let Some(byte) = self.input.as_bytes().get(self.cursor).copied() {
            match byte {
                b'"' => {
                    self.cursor += 1;
                    return Some(output);
                }
                b'\\' => {
                    self.cursor += 1;
                    let escape = self.input.as_bytes().get(self.cursor).copied()?;
                    self.cursor += 1;
                    match escape {
                        b'"' => output.push('"'),
                        b'\\' => output.push('\\'),
                        b'/' => output.push('/'),
                        b'b' => output.push('\u{0008}'),
                        b'f' => output.push('\u{000c}'),
                        b'n' => output.push('\n'),
                        b'r' => output.push('\r'),
                        b't' => output.push('\t'),
                        b'u' => {
                            let first = self.parse_hex_quad()?;
                            let codepoint = if (0xd800..=0xdbff).contains(&first) {
                                if !self.consume(b'\\') || !self.consume(b'u') {
                                    return None;
                                }
                                let second = self.parse_hex_quad()?;
                                if !(0xdc00..=0xdfff).contains(&second) {
                                    return None;
                                }
                                0x1_0000
                                    + (((u32::from(first) - 0xd800) << 10)
                                        | (u32::from(second) - 0xdc00))
                            } else if (0xdc00..=0xdfff).contains(&first) {
                                return None;
                            } else {
                                u32::from(first)
                            };
                            output.push(char::from_u32(codepoint)?);
                        }
                        _ => return None,
                    }
                }
                0x00..=0x1f => return None,
                _ => {
                    let character = self.input.get(self.cursor..)?.chars().next()?;
                    output.push(character);
                    self.cursor += character.len_utf8();
                }
            }
        }

        None
    }

    fn parse_hex_quad(&mut self) -> Option<u16> {
        let end = self.cursor.checked_add(4)?;
        let bytes = self.input.as_bytes().get(self.cursor..end)?;
        let text = std::str::from_utf8(bytes).ok()?;
        if !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        self.cursor = end;
        u16::from_str_radix(text, 16).ok()
    }

    fn consume_literal(&mut self, literal: &[u8]) -> bool {
        if self.input.as_bytes()[self.cursor..].starts_with(literal) {
            self.cursor += literal.len();
            true
        } else {
            false
        }
    }

    fn parse_number(&mut self) -> Option<String> {
        let bytes = self.input.as_bytes();
        let start = self.cursor;
        self.consume(b'-');

        match bytes.get(self.cursor).copied()? {
            b'0' => {
                self.cursor += 1;
                if bytes.get(self.cursor).is_some_and(u8::is_ascii_digit) {
                    return None;
                }
            }
            b'1'..=b'9' => {
                self.cursor += 1;
                while bytes.get(self.cursor).is_some_and(u8::is_ascii_digit) {
                    self.cursor += 1;
                }
            }
            _ => return None,
        }

        if self.consume(b'.') {
            let fraction_start = self.cursor;
            while bytes.get(self.cursor).is_some_and(u8::is_ascii_digit) {
                self.cursor += 1;
            }
            if self.cursor == fraction_start {
                return None;
            }
        }

        if bytes
            .get(self.cursor)
            .is_some_and(|byte| matches!(byte, b'e' | b'E'))
        {
            self.cursor += 1;
            if bytes
                .get(self.cursor)
                .is_some_and(|byte| matches!(byte, b'+' | b'-'))
            {
                self.cursor += 1;
            }
            let exponent_start = self.cursor;
            while bytes.get(self.cursor).is_some_and(u8::is_ascii_digit) {
                self.cursor += 1;
            }
            if self.cursor == exponent_start {
                return None;
            }
        }

        std::str::from_utf8(&bytes[start..self.cursor])
            .ok()
            .map(str::to_string)
    }
}

pub fn parse_json_object(
    input: &str,
    max_bytes: usize,
    max_depth: usize,
) -> Option<HashMap<String, JsonValue>> {
    JsonParser::parse_top_object(input, max_bytes, max_depth)
}

pub fn take_string(fields: &mut HashMap<String, JsonValue>, key: &str) -> Option<String> {
    match fields.remove(key)? {
        JsonValue::String(value) => Some(value),
        _ => None,
    }
}

pub(crate) fn take_optional_string(
    fields: &mut HashMap<String, JsonValue>,
    key: &str,
) -> Option<Option<String>> {
    match fields.remove(key)? {
        JsonValue::Null => Some(None),
        JsonValue::String(value) => Some(Some(value)),
        _ => None,
    }
}

pub fn take_number<T: std::str::FromStr>(
    fields: &mut HashMap<String, JsonValue>,
    key: &str,
) -> Option<T> {
    match fields.remove(key)? {
        JsonValue::Number(value) => value.parse().ok(),
        _ => None,
    }
}

pub(crate) fn take_finite_f64(fields: &mut HashMap<String, JsonValue>, key: &str) -> Option<f64> {
    let value: f64 = take_number(fields, key)?;
    value.is_finite().then_some(value)
}

pub(crate) fn take_bool(fields: &mut HashMap<String, JsonValue>, key: &str) -> Option<bool> {
    match fields.remove(key)? {
        JsonValue::Bool(value) => Some(value),
        _ => None,
    }
}

pub(crate) fn take_array(
    fields: &mut HashMap<String, JsonValue>,
    key: &str,
) -> Option<Vec<JsonValue>> {
    match fields.remove(key)? {
        JsonValue::Array(items) => Some(items),
        _ => None,
    }
}

pub(crate) fn take_object(
    fields: &mut HashMap<String, JsonValue>,
    key: &str,
) -> Option<HashMap<String, JsonValue>> {
    match fields.remove(key)? {
        JsonValue::Object(map) => Some(map),
        _ => None,
    }
}

pub fn push_json_string(output: &mut String, value: &str) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    output.push('"');
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\u{0008}' => output.push_str("\\b"),
            '\u{000c}' => output.push_str("\\f"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            character if character <= '\u{001f}' => {
                let value = character as u8;
                output.push_str("\\u00");
                output.push(char::from(HEX[usize::from(value >> 4)]));
                output.push(char::from(HEX[usize::from(value & 0x0f)]));
            }
            character => output.push(character),
        }
    }
    output.push('"');
}

pub(crate) fn push_json_field_prefix(output: &mut String, first: &mut bool, key: &str) {
    if !*first {
        output.push(',');
    }
    *first = false;
    push_json_string(output, key);
    output.push(':');
}

pub fn push_json_string_field(output: &mut String, first: &mut bool, key: &str, value: &str) {
    push_json_field_prefix(output, first, key);
    push_json_string(output, value);
}

pub fn push_json_raw_field(output: &mut String, first: &mut bool, key: &str, value: &str) {
    push_json_field_prefix(output, first, key);
    output.push_str(value);
}

pub(crate) fn push_json_f64_field(output: &mut String, first: &mut bool, key: &str, value: f64) {
    if value.is_finite() {
        push_json_raw_field(output, first, key, &value.to_string());
    } else {
        push_json_raw_field(output, first, key, "null");
    }
}

pub(crate) fn to_hex(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(output, "{byte:02x}");
    }
    output
}

pub(crate) fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize().into()
}

pub fn sha256_hex(data: &[u8]) -> String {
    to_hex(&sha256_bytes(data))
}

pub(crate) fn zeroize_bytes(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        unsafe {
            std::ptr::write_volatile(b, 0);
        }
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

/// Computes standard RFC 2104 HMAC-SHA256 over the supplied data and zeroizes key material.
pub(crate) fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let mut key_block = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let mut hashed = sha256_bytes(key);
        key_block[..32].copy_from_slice(&hashed);
        zeroize_bytes(&mut hashed);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0x36u8; BLOCK_SIZE];
    let mut opad = [0x5cu8; BLOCK_SIZE];
    for idx in 0..BLOCK_SIZE {
        ipad[idx] ^= key_block[idx];
        opad[idx] ^= key_block[idx];
    }

    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(data);
    let mut inner_digest: [u8; 32] = inner.finalize_reset().into();
    inner.update([0u8; BLOCK_SIZE]);
    let _ = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_digest);
    let out: [u8; 32] = outer.finalize_reset().into();
    outer.update([0u8; BLOCK_SIZE]);
    let _ = outer.finalize();

    zeroize_bytes(&mut key_block);
    zeroize_bytes(&mut ipad);
    zeroize_bytes(&mut opad);
    zeroize_bytes(&mut inner_digest);
    out
}

/// Opens a regular non-symlink file read-only, optionally enforcing Unix `0o600` ownership.
pub(crate) fn open_regular_non_symlink_readonly(
    path: &Path,
    require_private_mode: bool,
    label: &str,
) -> Result<fs::File, String> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    let file = options
        .open(path)
        .map_err(|e| format!("Failed to open {label} '{}': {e}", path.display()))?;
    let meta = file
        .metadata()
        .map_err(|e| format!("Failed to stat {label} '{}': {e}", path.display()))?;
    if !meta.file_type().is_file() {
        return Err(format!(
            "{label} '{}' must be a regular file",
            path.display()
        ));
    }
    #[cfg(unix)]
    if require_private_mode {
        use std::os::unix::fs::MetadataExt;
        let mode = meta.mode() & 0o777;
        if (mode & 0o077) != 0 {
            return Err(format!(
                "{label} '{}' has insecure permissions ({mode:03o}); expected owner-only (0600)",
                path.display()
            ));
        }
        let euid = unsafe { libc::geteuid() };
        if meta.uid() != euid {
            return Err(format!(
                "{label} '{}' is owned by uid {}, expected current euid {euid}",
                path.display(),
                meta.uid()
            ));
        }
    }
    let _ = require_private_mode;
    Ok(file)
}

/// Advisory exclusive file lock guard using `flock` (Unix) or `LockFile` (Windows).
pub(crate) struct FileLockGuard {
    file: fs::File,
}

impl FileLockGuard {
    pub(crate) fn acquire_exclusive(lock_path: &Path) -> Result<Self, String> {
        ensure_parent_dir(lock_path, false)?;
        let mut options = OpenOptions::new();
        options.create(true).read(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
            options.mode(0o600);
        }
        let file = options
            .open(lock_path)
            .map_err(|e| format!("Failed to open lock file '{}': {e}", lock_path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            loop {
                let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
                if rc == 0 {
                    break;
                }
                let err = std::io::Error::last_os_error();
                if err.raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                return Err(format!(
                    "Failed to acquire exclusive lock on '{}': {err}",
                    lock_path.display()
                ));
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Storage::FileSystem::LockFile;
            let rc = unsafe { LockFile(file.as_raw_handle() as _, 0, 0, 1, 0) };
            if rc == 0 {
                return Err(format!(
                    "Failed to acquire exclusive lock on '{}': {}",
                    lock_path.display(),
                    std::io::Error::last_os_error()
                ));
            }
        }
        Ok(Self { file })
    }
}

impl Drop for FileLockGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            unsafe {
                let _ = libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Storage::FileSystem::UnlockFile;
            unsafe {
                let _ = UnlockFile(self.file.as_raw_handle() as _, 0, 0, 1, 0);
            }
        }
    }
}

pub(crate) fn ensure_parent_dir(path: &Path, private_mode: bool) -> Result<(), String> {
    let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) else {
        return Ok(());
    };
    if parent.is_dir() {
        return Ok(());
    }

    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    if private_mode {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    let _ = private_mode;
    builder
        .create(parent)
        .map_err(|e| format!("Failed to create directory {}: {}", parent.display(), e))
}

fn open_temp_file(
    parent: &Path,
    file_name: &str,
    private_mode: bool,
) -> Result<(std::path::PathBuf, fs::File), String> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = TEMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(".{file_name}.tmp.{}.{}.{}", std::process::id(), nanos, seq);
    let tmp_path = parent.join(tmp_name);

    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if private_mode {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let _ = private_mode;

    let file = options.open(&tmp_path).map_err(|e| {
        format!(
            "Failed to create temporary file {}: {}",
            tmp_path.display(),
            e
        )
    })?;
    Ok((tmp_path, file))
}

/// Atomically writes `content` using a sibling temporary file, fsync, and rename.
pub fn atomic_write_file(
    target_path: &Path,
    content: &[u8],
    private_mode: bool,
) -> Result<(), String> {
    ensure_parent_dir(target_path, private_mode)?;
    let parent = target_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = target_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");

    let (tmp_path, mut file) = open_temp_file(parent, file_name, private_mode)?;
    let write_res = (|| {
        file.write_all(content)
            .map_err(|e| format!("Failed to write {}: {}", tmp_path.display(), e))?;
        file.sync_all()
            .map_err(|e| format!("Failed to sync {}: {}", tmp_path.display(), e))
    })();
    drop(file);
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    fs::rename(&tmp_path, target_path).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        format!(
            "Failed to atomically replace {}: {}",
            target_path.display(),
            e
        )
    })
}

/// Atomically creates `target_path` with `0o600` (on Unix) only if it does not already exist.
/// Returns `Ok(true)` when newly created, or `Ok(false)` when an existing file prevented overwrite.
pub(crate) fn create_private_file_if_absent(
    target_path: &Path,
    content: &[u8],
) -> Result<bool, String> {
    ensure_parent_dir(target_path, true)?;
    let parent = target_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = target_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");

    let (tmp_path, mut file) = open_temp_file(parent, file_name, true)?;
    let write_res = (|| {
        file.write_all(content)
            .map_err(|e| format!("Failed to write {}: {}", tmp_path.display(), e))?;
        file.sync_all()
            .map_err(|e| format!("Failed to sync {}: {}", tmp_path.display(), e))
    })();
    drop(file);
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    match fs::hard_link(&tmp_path, target_path) {
        Ok(()) => {
            let _ = fs::remove_file(&tmp_path);
            Ok(true)
        }
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            let _ = fs::remove_file(&tmp_path);
            Ok(false)
        }
        Err(err) if err.kind() == std::io::ErrorKind::Unsupported => {
            let _ = fs::remove_file(&tmp_path);
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            match options.open(target_path) {
                Ok(mut f) => {
                    f.write_all(content)
                        .and_then(|()| f.sync_all())
                        .map_err(|e| format!("Failed to write {}: {}", target_path.display(), e))?;
                    Ok(true)
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
                Err(e) => Err(format!("Failed to create {}: {}", target_path.display(), e)),
            }
        }
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            Err(format!("Failed to link {}: {err}", target_path.display()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_sha256_matches_rfc_4231_test_vectors() {
        // RFC 4231 Test Case 1
        let key1 = [0x0bu8; 20];
        assert_eq!(
            to_hex(&hmac_sha256(&key1, b"Hi There")),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );

        // RFC 4231 Test Case 2
        assert_eq!(
            to_hex(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );

        // RFC 4231 Test Case 6 (key longer than SHA-256 block size)
        let key6 = [0xaau8; 131];
        assert_eq!(
            to_hex(&hmac_sha256(
                &key6,
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }
}
