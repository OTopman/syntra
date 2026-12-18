use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::exit;

/// Formats a byte slice into a lowercase hexadecimal string
pub fn to_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// Computes a standard SHA-256 digest of raw byte data as a lowercase hex string
pub fn hash_bytes_sha256(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    to_hex(&hasher.finalize())
}

/// Canonical entry collected during deterministic directory tree hashing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanonicalEntry {
    /// Normalized relative path with forward slashes (e.g. "src/lib.syn")
    pub rel_path: String,
    /// Type of filesystem entry
    pub is_symlink: bool,
    /// Target path string if this is a symlink
    pub symlink_target: Option<String>,
    /// Whether executable permission bit is set
    pub is_executable: bool,
    /// Raw byte content for regular files
    pub content: Vec<u8>,
}

#[cfg(unix)]
pub fn is_executable(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
pub fn is_executable(_metadata: &fs::Metadata) -> bool {
    false
}

/// Evaluates narrow, package-root-relative exclusions.
/// Files are never excluded merely by extension (.so, .dylib, .dll, .a, .o, .lock, .exe are all included).
/// Only top-level VCS, build, and package cache directories, along with OS metadata and editor swap files, are excluded.
pub fn should_exclude(rel_path_str: &str, file_name: &str) -> bool {
    // 1. Root-relative toolchain, build, and VCS directories
    if rel_path_str == ".git"
        || rel_path_str.starts_with(".git/")
        || rel_path_str == ".syntra"
        || rel_path_str.starts_with(".syntra/")
        || rel_path_str == "target"
        || rel_path_str.starts_with("target/")
    {
        return true;
    }

    // 2. OS metadata files anywhere in tree
    if file_name == ".DS_Store" || file_name == "Thumbs.db" || file_name.starts_with("._") {
        return true;
    }

    // 3. Editor swap and backup files anywhere in tree
    if file_name.ends_with(".swp") || file_name.ends_with('~') {
        return true;
    }

    // 4. Standalone package archive at root (e.g. foo-0.1.0.synpkg)
    if rel_path_str.ends_with(".synpkg") && !rel_path_str.contains('/') {
        return true;
    }

    false
}

pub fn validate_and_normalize_symlink_target(
    root_dir: &Path,
    symlink_path: &Path,
    target: &Path,
) -> Result<String, String> {
    if target.is_absolute() {
        return Err(format!(
            "Absolute symlink rejected in package: '{}' points to '{}'",
            symlink_path.display(),
            target.display()
        ));
    }

    let parent = symlink_path.parent().unwrap_or(root_dir);
    let mut stack = Vec::new();

    if let Ok(rel_parent) = parent.strip_prefix(root_dir) {
        for comp in rel_parent.components() {
            if let std::path::Component::Normal(c) = comp {
                let s = c
                    .to_str()
                    .ok_or_else(|| "Non-UTF8 path component in symlink parent".to_string())?;
                stack.push(s.to_string());
            }
        }
    }

    for comp in target.components() {
        match comp {
            std::path::Component::Normal(c) => {
                let s = c
                    .to_str()
                    .ok_or_else(|| "Non-UTF8 path component in symlink target".to_string())?;
                stack.push(s.to_string());
            }
            std::path::Component::ParentDir => {
                if stack.is_empty() {
                    return Err(format!(
                        "Path traversal attempt: symlink '{}' escapes package root with target '{}'",
                        symlink_path.display(),
                        target.display()
                    ));
                }
                stack.pop();
            }
            std::path::Component::CurDir => {}
            _ => {
                return Err(format!(
                    "Unsupported path component in symlink target '{}'",
                    target.display()
                ));
            }
        }
    }

    let target_str = target
        .to_str()
        .ok_or_else(|| "Non-UTF8 symlink target".to_string())?
        .replace('\\', "/");
    if target_str.contains('\n') || target_str.contains('\r') || target_str.contains('\0') {
        return Err(format!(
            "Invalid newline or control character in symlink target '{}'",
            target.display()
        ));
    }
    Ok(target_str)
}

fn collect_canonical_entries(
    current_dir: &Path,
    root_dir: &Path,
    list: &mut Vec<CanonicalEntry>,
) -> Result<(), String> {
    let read_dir = fs::read_dir(current_dir).map_err(|e| {
        format!(
            "Failed to read directory '{}' during tree hashing: {e}",
            current_dir.display()
        )
    })?;

    for entry_res in read_dir {
        let entry = entry_res.map_err(|e| {
            format!(
                "Failed to read directory entry in '{}' during tree hashing: {e}",
                current_dir.display()
            )
        })?;

        let path = entry.path();
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();

        let rel_path = path
            .strip_prefix(root_dir)
            .map_err(|e| format!("Failed to strip prefix for '{}': {e}", path.display()))?;

        // Normalize relative path components to UTF-8 with forward slashes
        let mut components = Vec::new();
        for comp in rel_path.components() {
            match comp {
                std::path::Component::Normal(c) => {
                    let s = c.to_str().ok_or_else(|| {
                        format!("Non-UTF8 path component in '{}'", path.display())
                    })?;
                    if s.contains('\n') || s.contains('\r') || s.contains('\0') {
                        return Err(format!(
                            "Invalid newline or control character in path component '{}'",
                            path.display()
                        ));
                    }
                    components.push(s);
                }
                std::path::Component::ParentDir => {
                    return Err(format!(
                        "Path traversal component '..' found in relative path '{}'",
                        path.display()
                    ));
                }
                std::path::Component::CurDir => {}
                _ => {
                    return Err(format!("Invalid path component in '{}'", path.display()));
                }
            }
        }
        let normalized_rel = components.join("/");

        if should_exclude(&normalized_rel, &file_name) {
            continue;
        }

        let sym_meta = fs::symlink_metadata(&path).map_err(|e| {
            format!(
                "Failed to read metadata for '{}' during tree hashing: {e}",
                path.display()
            )
        })?;

        let ft = sym_meta.file_type();
        if ft.is_dir() {
            collect_canonical_entries(&path, root_dir, list)?;
        } else if ft.is_symlink() {
            let target = fs::read_link(&path).map_err(|e| {
                format!(
                    "Failed to read symlink target for '{}': {e}",
                    path.display()
                )
            })?;

            let normalized_target =
                validate_and_normalize_symlink_target(root_dir, &path, &target)?;

            list.push(CanonicalEntry {
                rel_path: normalized_rel,
                is_symlink: true,
                symlink_target: Some(normalized_target),
                is_executable: false,
                content: Vec::new(),
            });
        } else if ft.is_file() {
            let is_exec = is_executable(&sym_meta);
            let content = fs::read(&path).map_err(|e| {
                format!(
                    "Failed to read file '{}' during tree hashing: {e}",
                    path.display()
                )
            })?;

            list.push(CanonicalEntry {
                rel_path: normalized_rel,
                is_symlink: false,
                symlink_target: None,
                is_executable: is_exec,
                content,
            });
        } else {
            return Err(format!(
                "Unsupported filesystem object '{}' (special device, socket, or fifo) in package tree",
                path.display()
            ));
        }
    }

    Ok(())
}

/// Computes a deterministic canonical SHA-256 tree hash over a directory.
/// Accounts for normalized relative paths, file contents, entry types, symlink targets,
/// and executable permissions, with strict lexicographical ordering.
pub fn hash_directory_tree_sha256(dir: &Path) -> Result<String, String> {
    if !dir.exists() {
        return Err(format!("Directory '{}' does not exist", dir.display()));
    }
    if dir.is_file() {
        let content =
            fs::read(dir).map_err(|e| format!("Failed to read file '{}': {e}", dir.display()))?;
        return Ok(hash_bytes_sha256(&content));
    }

    let mut entries = Vec::new();
    collect_canonical_entries(dir, dir, &mut entries)?;

    // Strict lexicographical sort by normalized relative path
    entries.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));

    let mut hasher = Sha256::new();
    for entry in entries {
        hasher.update(b"ENTRY\n");

        hasher.update(b"path_len:");
        hasher.update(entry.rel_path.len().to_string().as_bytes());
        hasher.update(b"\npath:");
        hasher.update(entry.rel_path.as_bytes());
        hasher.update(b"\n");

        hasher.update(b"mode:");
        if entry.is_executable {
            hasher.update(b"0755\n");
        } else {
            hasher.update(b"0644\n");
        }

        if entry.is_symlink {
            hasher.update(b"type:symlink\n");
            let target = entry.symlink_target.as_deref().unwrap_or("");
            hasher.update(b"target_len:");
            hasher.update(target.len().to_string().as_bytes());
            hasher.update(b"\ntarget:");
            hasher.update(target.as_bytes());
            hasher.update(b"\n");
        } else {
            hasher.update(b"type:file\n");
            hasher.update(b"size:");
            hasher.update(entry.content.len().to_string().as_bytes());
            hasher.update(b"\n");
            hasher.update(&entry.content);
            hasher.update(b"\n");
        }

        hasher.update(b"END_ENTRY\n");
    }

    Ok(to_hex(&hasher.finalize()))
}

/// Restores writable permissions across a package store directory so updates or
/// cleanups can proceed safely after prior read-only hardening.
/// Never follows symlinks.
pub fn make_tree_writable(dir: &Path) -> Result<(), String> {
    let root_meta = match fs::symlink_metadata(dir) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("Metadata error for '{}': {e}", dir.display())),
    };
    if root_meta.file_type().is_symlink() {
        return Err(format!(
            "Refusing to modify permissions on symlink '{}'",
            dir.display()
        ));
    }
    if !root_meta.is_dir() {
        return Ok(());
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("Failed to restore permissions on '{}': {e}", dir.display()))?;
    }

    let entries = fs::read_dir(dir)
        .map_err(|e| format!("Failed to read directory '{}': {e}", dir.display()))?;
    for entry_res in entries {
        let entry = entry_res.map_err(|e| format!("Directory iteration error: {e}"))?;
        let p = entry.path();
        let sym_meta = fs::symlink_metadata(&p)
            .map_err(|e| format!("Metadata error for '{}': {e}", p.display()))?;
        if sym_meta.file_type().is_symlink() {
            continue;
        }
        if sym_meta.is_dir() {
            make_tree_writable(&p)?;
        } else if sym_meta.is_file() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = if is_executable(&sym_meta) {
                    0o755
                } else {
                    0o644
                };
                fs::set_permissions(&p, fs::Permissions::from_mode(mode)).map_err(|e| {
                    format!("Failed to restore permissions on '{}': {e}", p.display())
                })?;
            }
            #[cfg(not(unix))]
            #[allow(clippy::permissions_set_readonly_false)]
            {
                let mut perms = sym_meta.permissions();
                perms.set_readonly(false);
                fs::set_permissions(&p, perms).map_err(|e| {
                    format!("Failed to restore permissions on '{}': {e}", p.display())
                })?;
            }
        }
    }
    Ok(())
}

/// Hardens an installed package tree by setting read-only permissions on all files and directories,
/// mitigating Time-of-Check / Time-of-Use (TOCTOU) mutations between verification and compilation.
/// Never follows symlinks.
pub fn protect_package_store_readonly(dir: &Path) -> Result<(), String> {
    let root_meta = match fs::symlink_metadata(dir) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => {
            return Err(format!(
                "Metadata read error during permission hardening for '{}': {e}",
                dir.display()
            ))
        }
    };
    if root_meta.file_type().is_symlink() {
        return Err(format!(
            "Refusing to harden permissions on symlink '{}'",
            dir.display()
        ));
    }
    if !root_meta.is_dir() {
        return Ok(());
    }

    let entries = fs::read_dir(dir).map_err(|e| {
        format!(
            "Failed to read directory '{}' during permission hardening: {e}",
            dir.display()
        )
    })?;

    for entry_res in entries {
        let entry = entry_res
            .map_err(|e| format!("Directory traversal error during permission hardening: {e}"))?;
        let p = entry.path();
        let sym_meta = fs::symlink_metadata(&p)
            .map_err(|e| format!("Metadata read error during permission hardening: {e}"))?;
        if sym_meta.file_type().is_symlink() {
            continue;
        }

        if sym_meta.is_dir() {
            protect_package_store_readonly(&p)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&p, fs::Permissions::from_mode(0o555)).map_err(|e| {
                    format!(
                        "Failed to set read-only permissions on '{}': {e}",
                        p.display()
                    )
                })?;
            }
        } else if sym_meta.is_file() {
            let mut perms = sym_meta.permissions();
            perms.set_readonly(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = if is_executable(&sym_meta) {
                    0o555
                } else {
                    0o444
                };
                fs::set_permissions(&p, fs::Permissions::from_mode(mode)).map_err(|e| {
                    format!(
                        "Failed to set read-only permissions on '{}': {e}",
                        p.display()
                    )
                })?;
            }
            #[cfg(not(unix))]
            {
                fs::set_permissions(&p, perms).map_err(|e| {
                    format!(
                        "Failed to set read-only permissions on '{}': {e}",
                        p.display()
                    )
                })?;
            }
        }
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o555)).map_err(|e| {
            format!(
                "Failed to set read-only permissions on '{}': {e}",
                dir.display()
            )
        })?;
    }

    Ok(())
}

/// Atomically writes raw bytes to a file using temporary file creation and atomic rename.
/// Flushes and syncs contents to disk before atomic replacement.
pub fn atomic_write_bytes(target_path: &Path, bytes: &[u8]) -> Result<(), io::Error> {
    static ATOMIC_NONCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let parent = target_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    let file_name = target_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");

    let mut last_err = None;
    let mut created = None;
    for _ in 0..32 {
        let seq = ATOMIC_NONCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp_name = format!(
            ".{file_name}.tmp.{}.{}.{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
            seq
        );
        let tmp_path = parent.join(tmp_name);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
        {
            Ok(file) => {
                created = Some((tmp_path, file));
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                last_err = Some(e);
            }
            Err(e) => return Err(e),
        }
    }
    let (tmp_path, mut file) = created.ok_or_else(|| {
        last_err.unwrap_or_else(|| io::Error::new(io::ErrorKind::AlreadyExists, "tmp collision"))
    })?;
    let write_result = (|| {
        file.write_all(bytes)?;
        file.sync_all()
    })();
    drop(file);
    if let Err(error) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(error);
    }

    if let Err(e) = fs::rename(&tmp_path, target_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }

    Ok(())
}

/// Atomically writes UTF-8 text content to a file using `atomic_write_bytes`.
pub fn atomic_write_file(target_path: &Path, content: &str) -> Result<(), io::Error> {
    atomic_write_bytes(target_path, content.as_bytes())
}

/// Atomically writes the primary lockfile and companion backward-compatibility syntra.lock.
pub fn write_lockfile_atomic(
    manifest_dir: &Path,
    primary_lock: &str,
    content: &str,
    is_syn: bool,
) -> Result<(), io::Error> {
    let lock_path = manifest_dir.join(primary_lock);
    atomic_write_file(&lock_path, content)?;
    if is_syn {
        let _ = atomic_write_file(&manifest_dir.join("syntra.lock"), content);
    }
    Ok(())
}

/// Parses and unescapes a TOML string literal according to standard TOML string escaping rules.
pub fn parse_toml_string(raw: &str, line_num: usize) -> Result<String, String> {
    let trimmed = raw.trim();
    if !trimmed.starts_with('"') || !trimmed.ends_with('"') || trimmed.len() < 2 {
        return Err(format!(
            "Line {line_num}: Expected string literal enclosed in double quotes, found '{trimmed}'"
        ));
    }
    let inner = &trimmed[1..trimmed.len() - 1];
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars().peekable();

    while let Some(c) = chars.next() {
        if c == '\\' {
            let esc = chars.next().ok_or_else(|| {
                format!("Line {line_num}: Incomplete escape sequence in string literal")
            })?;
            match esc {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'b' => out.push('\x08'),
                'f' => out.push('\x0C'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    let mut hex = String::with_capacity(4);
                    for _ in 0..4 {
                        let h = chars.next().ok_or_else(|| {
                            format!("Line {line_num}: Incomplete \\u unicode escape")
                        })?;
                        hex.push(h);
                    }
                    let code = u32::from_str_radix(&hex, 16).map_err(|_| {
                        format!("Line {line_num}: Invalid \\u unicode hex sequence '{hex}'")
                    })?;
                    let ch = char::from_u32(code).ok_or_else(|| {
                        format!("Line {line_num}: Invalid unicode codepoint 'U+{code:04X}'")
                    })?;
                    out.push(ch);
                }
                'U' => {
                    let mut hex = String::with_capacity(8);
                    for _ in 0..8 {
                        let h = chars.next().ok_or_else(|| {
                            format!("Line {line_num}: Incomplete \\U unicode escape")
                        })?;
                        hex.push(h);
                    }
                    let code = u32::from_str_radix(&hex, 16).map_err(|_| {
                        format!("Line {line_num}: Invalid \\U unicode hex sequence '{hex}'")
                    })?;
                    let ch = char::from_u32(code).ok_or_else(|| {
                        format!("Line {line_num}: Invalid unicode codepoint 'U+{code:08X}'")
                    })?;
                    out.push(ch);
                }
                other => {
                    return Err(format!(
                        "Line {line_num}: Invalid TOML escape sequence '\\{other}'"
                    ));
                }
            }
        } else if c.is_control() && c != '\t' {
            return Err(format!(
                "Line {line_num}: Unescaped control character in string literal"
            ));
        } else {
            out.push(c);
        }
    }
    Ok(out)
}

/// Structured representation of a package recorded in the lockfile
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockPackageEntry {
    pub name: String,
    pub version: String,
    pub source: String,
    #[serde(default)]
    pub commit: Option<String>,
    pub checksum: String,
}

/// Root package declaration in lockfile
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockRootPackage {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct LockfileSchema {
    pub version: u32,
    pub package: LockRootPackage,
    #[serde(default)]
    pub packages: Vec<LockPackageEntry>,
}

/// Fully parsed, validated schema representation of a Syntra lockfile
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lockfile {
    pub version: u32,
    pub package: LockRootPackage,
    pub packages: Vec<LockPackageEntry>,
}

impl Lockfile {
    pub fn parse(input: &str) -> Result<Self, String> {
        let mut schema: LockfileSchema =
            toml::from_str(input).map_err(|e| format!("Lockfile schema validation failed: {e}"))?;

        if schema.version != 1 {
            return Err(format!(
                "Unsupported lockfile schema version '{}'; expected version = 1",
                schema.version
            ));
        }

        let mut seen_packages = HashSet::new();
        for pkg in &schema.packages {
            if !seen_packages.insert(pkg.name.clone()) {
                return Err(format!(
                    "Duplicate package entry in lockfile: '{}'",
                    pkg.name
                ));
            }
        }

        for pkg in &mut schema.packages {
            let clean_csum = if let Some(stripped) = pkg.checksum.strip_prefix("sha256:") {
                stripped
            } else {
                &pkg.checksum
            };
            if clean_csum.len() != 64 || !clean_csum.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(format!(
                    "Malformed SHA-256 checksum '{}' for package '{}' (must be 64 hexadecimal characters)",
                    pkg.checksum, pkg.name
                ));
            }
            pkg.checksum = clean_csum.to_lowercase();

            if pkg.source.starts_with("git+") {
                if let Some(commit) = &pkg.commit {
                    if commit.len() != 40 || !commit.chars().all(|c| c.is_ascii_hexdigit()) {
                        return Err(format!(
                            "Invalid git commit hash '{commit}' for package '{}' (must be 40 hexadecimal characters)",
                            pkg.name
                        ));
                    }
                } else {
                    return Err(format!(
                        "Missing 'commit' for git dependency '{}'",
                        pkg.name
                    ));
                }
            }
        }

        Ok(Lockfile {
            version: schema.version,
            package: schema.package,
            packages: schema.packages,
        })
    }

    pub fn to_canonical_string(&self) -> String {
        fn escape_toml(s: &str) -> String {
            let mut out = String::with_capacity(s.len() + 2);
            out.push('"');
            for ch in s.chars() {
                match ch {
                    '\\' => out.push_str("\\\\"),
                    '"' => out.push_str("\\\""),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    '\u{08}' => out.push_str("\\b"),
                    '\u{0C}' => out.push_str("\\f"),
                    c if (c as u32) < 0x20 || c == '\u{7F}' => {
                        out.push_str(&format!("\\u{:04X}", c as u32));
                    }
                    c => out.push(c),
                }
            }
            out.push('"');
            out
        }

        let mut out = String::new();
        out.push_str("# This file is automatically generated by Syntra package manager.\n");
        out.push_str("# Do not edit manually.\n\n");
        out.push_str(&format!("version = {}\n\n", self.version));
        out.push_str("[package]\n");
        out.push_str(&format!("name = {}\n", escape_toml(&self.package.name)));
        out.push_str(&format!(
            "version = {}\n\n",
            escape_toml(&self.package.version)
        ));

        let mut pkgs = self.packages.clone();
        pkgs.sort_by(|a, b| a.name.cmp(&b.name));

        for p in &pkgs {
            out.push_str("[[packages]]\n");
            out.push_str(&format!("name = {}\n", escape_toml(&p.name)));
            out.push_str(&format!("version = {}\n", escape_toml(&p.version)));
            out.push_str(&format!("source = {}\n", escape_toml(&p.source)));
            if let Some(commit) = &p.commit {
                out.push_str(&format!("commit = {}\n", escape_toml(commit)));
            }
            out.push_str(&format!("checksum = {}\n\n", escape_toml(&p.checksum)));
        }
        out
    }
}

/// Computes a cryptographic SHA-256 checksum and metadata for a dependency.
/// NEVER falls back to URL, name, or metadata hashing if actual package contents
/// cannot be inspected.
pub fn compute_dependency_checksum(
    manifest_dir: &Path,
    dep: &syntra_frontend::PackageDependency,
) -> Result<LockPackageEntry, String> {
    let ver = dep.version.as_deref().unwrap_or("0.1.0");

    if let Some(git) = &dep.git {
        let ref_info = if let Some(b) = &dep.branch {
            format!("#{b}")
        } else if let Some(t) = &dep.tag {
            format!("#tag:{t}")
        } else if let Some(r) = &dep.rev {
            format!("#rev:{r}")
        } else {
            String::new()
        };

        let git_dir = syntra_frontend::resolve_git_dependency(manifest_dir, dep)
            .map_err(|e| format!("Failed to resolve git dependency '{}': {e}", dep.name))?;

        if !git_dir.is_dir() || !git_dir.join(".git").exists() {
            return Err(format!(
                "Git dependency directory for '{}' is missing a valid .git repository at '{}'",
                dep.name,
                git_dir.display()
            ));
        }

        let commit_out = std::process::Command::new("git")
            .current_dir(&git_dir)
            .args(["rev-parse", "HEAD"])
            .output()
            .map_err(|e| {
                format!(
                    "Failed to execute 'git rev-parse HEAD' for dependency '{}': {e}",
                    dep.name
                )
            })?;

        if !commit_out.status.success() {
            return Err(format!(
                "'git rev-parse HEAD' failed for dependency '{}': {}",
                dep.name,
                String::from_utf8_lossy(&commit_out.stderr).trim()
            ));
        }

        let commit = String::from_utf8_lossy(&commit_out.stdout)
            .trim()
            .to_string();
        if commit.len() != 40 || !commit.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(format!(
                "Invalid git commit hash '{commit}' returned for dependency '{}'",
                dep.name
            ));
        }

        let tree_hash = hash_directory_tree_sha256(&git_dir).map_err(|e| {
            format!(
                "Failed to compute content hash for git dependency '{}': {e}",
                dep.name
            )
        })?;

        Ok(LockPackageEntry {
            name: dep.name.clone(),
            version: ver.to_string(),
            source: format!("git+{git}{ref_info}"),
            commit: Some(commit),
            checksum: tree_hash,
        })
    } else if let Some(p) = &dep.path {
        let resolved_path = manifest_dir.join(p);
        if !resolved_path.exists() {
            return Err(format!(
                "Local path dependency '{}' does not exist at '{}'",
                dep.name,
                resolved_path.display()
            ));
        }
        if !resolved_path.is_dir() {
            return Err(format!(
                "Local path dependency '{}' at '{}' is not a directory",
                dep.name,
                resolved_path.display()
            ));
        }

        let tree_hash = hash_directory_tree_sha256(&resolved_path).map_err(|e| {
            format!(
                "Failed to compute content hash for path dependency '{}': {e}",
                dep.name
            )
        })?;

        Ok(LockPackageEntry {
            name: dep.name.clone(),
            version: ver.to_string(),
            source: format!("path:{p}"),
            commit: None,
            checksum: tree_hash,
        })
    } else {
        let pkg_dir = manifest_dir
            .join(".syntra")
            .join("packages")
            .join(&dep.name);

        if !pkg_dir.is_dir() {
            return Err(format!(
                "Registry package '{}' is not installed in '{}'. Run 'syn install' first.",
                dep.name,
                pkg_dir.display()
            ));
        }

        let tree_hash = hash_directory_tree_sha256(&pkg_dir).map_err(|e| {
            format!(
                "Failed to compute content hash for registry package '{}': {e}",
                dep.name
            )
        })?;

        Ok(LockPackageEntry {
            name: dep.name.clone(),
            version: ver.to_string(),
            source: "registry:syntra".to_string(),
            commit: None,
            checksum: tree_hash,
        })
    }
}

/// Generates lockfile content for dependencies specified in manifest.
/// Returns Ok((lock_content, resolved_count)) on success, or Err on failure.
pub fn generate_lock_content(
    manifest_dir: &Path,
    manifest: &syntra_frontend::PackageManifest,
) -> Result<(String, usize), String> {
    let mut packages = Vec::with_capacity(manifest.dependencies.len());

    for dep in &manifest.dependencies {
        let entry = compute_dependency_checksum(manifest_dir, dep)?;
        packages.push(entry);
    }

    let lockfile = Lockfile {
        version: 1,
        package: LockRootPackage {
            name: manifest.name.clone(),
            version: manifest.version.clone(),
        },
        packages,
    };

    let count = lockfile.packages.len();
    Ok((lockfile.to_canonical_string(), count))
}

/// Verifies that dependencies in the workspace match the complete recorded dependency identity
/// (Root name & version, dependency name, version, source URI, Git revision, and canonical SHA-256 content checksum).
/// Returns Ok(()) on verification success, or Err(mismatches) if any discrepancy is detected.
pub fn verify_locked_dependencies(
    manifest_dir: &Path,
    manifest: &syntra_frontend::PackageManifest,
    lock_content: &str,
) -> Result<(), Vec<String>> {
    let mut mismatches = Vec::new();

    let lockfile = match Lockfile::parse(lock_content) {
        Ok(l) => l,
        Err(e) => {
            return Err(vec![format!("Lockfile schema validation failed: {e}")]);
        }
    };

    // 0. Verify root package identity matches manifest
    if lockfile.package.name != manifest.name {
        mismatches.push(format!(
            "Lockfile root package name mismatch: lockfile records '{}', but manifest requires '{}'",
            lockfile.package.name, manifest.name
        ));
    }
    if lockfile.package.version != manifest.version {
        mismatches.push(format!(
            "Lockfile root package version mismatch: lockfile records '{}', but manifest requires '{}'",
            lockfile.package.version, manifest.version
        ));
    }

    let mut locked_map: HashMap<String, LockPackageEntry> = HashMap::new();
    for pkg in lockfile.packages {
        locked_map.insert(pkg.name.clone(), pkg);
    }

    // 1. Check for missing dependencies
    for dep in &manifest.dependencies {
        if !locked_map.contains_key(&dep.name) {
            mismatches.push(format!(
                "Dependency '{}' is present in manifest but missing from lockfile.",
                dep.name
            ));
        }
    }

    // 2. Check for unexpected dependencies
    let manifest_dep_names: HashSet<&str> = manifest
        .dependencies
        .iter()
        .map(|d| d.name.as_str())
        .collect();
    for pkg_name in locked_map.keys() {
        if !manifest_dep_names.contains(pkg_name.as_str()) {
            mismatches.push(format!(
                "Lockfile contains unexpected dependency '{pkg_name}' not declared in package manifest."
            ));
        }
    }

    // 3. Verify each declared dependency's complete identity and content checksum
    for dep in &manifest.dependencies {
        let locked_entry = match locked_map.get(&dep.name) {
            Some(e) => e,
            None => continue,
        };

        let actual_entry = match compute_dependency_checksum(manifest_dir, dep) {
            Ok(entry) => entry,
            Err(e) => {
                mismatches.push(format!("Failed to inspect dependency '{}': {e}", dep.name));
                continue;
            }
        };

        // 3a. Verify dependency version
        if locked_entry.version != actual_entry.version {
            mismatches.push(format!(
                "Dependency '{}' version mismatch: lockfile recorded '{}', but resolved dependency version is '{}'",
                dep.name, locked_entry.version, actual_entry.version
            ));
        }

        // 3b. Verify dependency source
        if locked_entry.source != actual_entry.source {
            mismatches.push(format!(
                "Dependency '{}' source mismatch: lockfile recorded '{}', but resolved dependency source is '{}'",
                dep.name, locked_entry.source, actual_entry.source
            ));
        }

        // 3c. Verify content checksum
        if locked_entry.checksum != actual_entry.checksum {
            mismatches.push(format!(
                "Tampering or modification detected for dependency '{}': expected lockfile checksum '{}', but computed actual content checksum '{}'",
                dep.name, locked_entry.checksum, actual_entry.checksum
            ));
        }

        // 3d. Verify Git commit (for Git dependencies)
        if dep.git.is_some() {
            match (&locked_entry.commit, &actual_entry.commit) {
                (Some(expected_commit), Some(actual_commit))
                    if expected_commit != actual_commit =>
                {
                    mismatches.push(format!(
                        "Git revision mismatch for dependency '{}': lockfile recorded commit '{}', but repository is at '{}'",
                        dep.name, expected_commit, actual_commit
                    ));
                }
                (None, Some(actual_commit)) => {
                    mismatches.push(format!(
                        "Lockfile missing commit hash for Git dependency '{}' (current HEAD is '{}')",
                        dep.name, actual_commit
                    ));
                }
                _ => {}
            }
        }
    }

    if mismatches.is_empty() {
        Ok(())
    } else {
        Err(mismatches)
    }
}

/// Discovers the active lockfile in a package directory, checking 'Package.lock' first then 'syntra.lock'.
pub fn find_lockfile(manifest_dir: &Path) -> Option<PathBuf> {
    let pkg_lock = manifest_dir.join("Package.lock");
    if pkg_lock.is_file() {
        return Some(pkg_lock);
    }
    let syn_lock = manifest_dir.join("syntra.lock");
    if syn_lock.is_file() {
        return Some(syn_lock);
    }
    None
}

/// Verifies package dependencies at compiler consumption time.
/// Ensures that if a package manifest declares dependencies, a valid lockfile exists
/// and every dependency on disk matches its recorded content hash and identity.
pub fn verify_package_consumption(file: &Path) -> Result<(), Vec<String>> {
    load_verified_package_manifest(file).map(|_| ())
}

fn parse_manifest_or_exit(content: &str, manifest_path: &Path) -> syntra_frontend::PackageManifest {
    match syntra_frontend::PackageManifest::parse_checked(content) {
        Ok(manifest) => manifest,
        Err(errors) => {
            for error in errors {
                eprintln!(
                    "❌ Invalid package manifest '{}': {error}",
                    manifest_path.display()
                );
            }
            exit(1);
        }
    }
}

/// Loads the same strictly parsed manifest used by module resolution and
/// verifies its lock before returning that representation to the caller.
/// Read-only package manifest parser for interactive tooling (LSP).
/// Never verifies lockfiles, never touches disk, and never invokes `git` or network I/O.
pub fn load_readonly_package_manifest(
    file: &Path,
) -> Result<Option<(PathBuf, syntra_frontend::PackageManifest)>, Vec<String>> {
    syntra_frontend::read_package_manifest(file)
}

pub fn load_verified_package_manifest(
    file: &Path,
) -> Result<Option<(PathBuf, syntra_frontend::PackageManifest)>, Vec<String>> {
    let Some((manifest_path, manifest)) = syntra_frontend::read_package_manifest(file)? else {
        return Ok(None);
    };
    let manifest_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));
    if !manifest.dependencies.is_empty() {
        let lock_path = find_lockfile(manifest_dir).ok_or_else(|| {
            vec![format!(
                "Package manifest declares {} dependenc{} but no lockfile ('Package.lock' or 'syntra.lock') was found. Run 'syn install' or 'syn lock' first.",
                manifest.dependencies.len(),
                if manifest.dependencies.len() == 1 { "y" } else { "ies" }
            )]
        })?;
        let lock_content = fs::read_to_string(&lock_path).map_err(|error| {
            vec![format!(
                "Failed to read lockfile '{}': {error}",
                lock_path.display()
            )]
        })?;
        verify_locked_dependencies(manifest_dir, &manifest, &lock_content)?;
    }
    Ok(Some((manifest_path, manifest)))
}

/// Freeze and verify dependencies (syn lock [--check])
pub fn lock_dependencies(check: bool) {
    let manifest_path = match syntra_frontend::find_package_manifest(Path::new(".")) {
        Some(p) => p,
        None => {
            eprintln!("❌ Error: No package manifest found ('Package.syn' or 'syntra.toml'). Run 'syn init' first.");
            exit(1);
        }
    };

    let content = match fs::read_to_string(&manifest_path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!(
                "❌ Failed to read manifest {}: {e}",
                manifest_path.display()
            );
            exit(1);
        }
    };

    let manifest = parse_manifest_or_exit(&content, &manifest_path);
    let manifest_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));

    let is_syn = manifest_path
        .file_name()
        .map(|n| n == "Package.syn")
        .unwrap_or(false);
    let primary_lock = if is_syn {
        "Package.lock"
    } else {
        "syntra.lock"
    };
    let lock_path = manifest_dir.join(primary_lock);

    if check {
        if !lock_path.exists() {
            eprintln!(
                "❌ Error: Lockfile '{primary_lock}' does not exist. Run 'syn lock' to create it."
            );
            exit(1);
        }
        let existing = match fs::read_to_string(&lock_path) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("❌ Error: Failed to read lockfile '{primary_lock}': {e}");
                exit(1);
            }
        };

        if let Err(mismatches) = verify_locked_dependencies(manifest_dir, &manifest, &existing) {
            for m in &mismatches {
                eprintln!("❌ Error: {m}");
            }
            eprintln!("❌ Error: Lockfile '{primary_lock}' integrity verification failed.");
            exit(1);
        }

        match generate_lock_content(manifest_dir, &manifest) {
            Ok((expected_lock, count)) => {
                if existing.trim() == expected_lock.trim() {
                    println!(
                        "✅ Lockfile '{}' is up to date and verified ({} dependenc{}).",
                        primary_lock,
                        count,
                        if count == 1 { "y" } else { "ies" }
                    );
                } else {
                    eprintln!(
                        "❌ Error: Lockfile '{primary_lock}' is out of sync with current package tree or manifest. Run 'syn lock' to update."
                    );
                    exit(1);
                }
            }
            Err(e) => {
                eprintln!("❌ Error verifying dependencies against package tree: {e}");
                exit(1);
            }
        }
    } else {
        let (lock_content, count) = match generate_lock_content(manifest_dir, &manifest) {
            Ok(res) => res,
            Err(e) => {
                eprintln!("❌ Error generating lockfile: {e}");
                exit(1);
            }
        };

        if let Err(e) = write_lockfile_atomic(manifest_dir, primary_lock, &lock_content, is_syn) {
            eprintln!("❌ Failed to write {primary_lock} atomically: {e}");
            exit(1);
        }
        println!(
            "🔒 Successfully locked {} dependenc{} into {}.",
            count,
            if count == 1 { "y" } else { "ies" },
            primary_lock
        );
    }
}

struct TempStageDir(PathBuf);

impl TempStageDir {
    fn create(parent: &Path, label: &str) -> Result<Self, String> {
        static STAGE_NONCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        fs::create_dir_all(parent).map_err(|e| {
            format!(
                "Failed to create staging parent '{}': {e}",
                parent.display()
            )
        })?;
        let safe_label: String = label
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .take(32)
            .collect();
        let safe_label = if safe_label.is_empty() {
            "stage"
        } else {
            &safe_label
        };

        for _ in 0..32 {
            let seq = STAGE_NONCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let nonce = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let dir = parent.join(format!(
                ".staging_{safe_label}_{}_{nonce}_{seq}",
                std::process::id()
            ));
            match fs::create_dir(&dir) {
                Ok(()) => {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).map_err(
                            |e| {
                                let _ = fs::remove_dir(&dir);
                                format!("Failed to lock down staging dir '{}': {e}", dir.display())
                            },
                        )?;
                    }
                    return Ok(Self(dir));
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    return Err(format!(
                        "Failed to create staging dir '{}': {e}",
                        dir.display()
                    ))
                }
            }
        }
        Err("Failed to allocate unique private staging directory".to_string())
    }
}

impl Drop for TempStageDir {
    fn drop(&mut self) {
        if let Ok(meta) = fs::symlink_metadata(&self.0) {
            if !meta.file_type().is_symlink() && meta.is_dir() {
                let _ = make_tree_writable(&self.0);
                let _ = fs::remove_dir_all(&self.0);
            }
        }
    }
}

fn validate_package_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 128
        || name.starts_with('-')
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(format!("Invalid package name '{name}'"));
    }
    Ok(())
}

fn validate_package_version(version: &str) -> Result<(), String> {
    if version.is_empty()
        || version.len() > 64
        || version.starts_with('-')
        || version.starts_with('.')
        || version.contains("..")
        || !version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'))
    {
        return Err(format!("Invalid package version '{version}'"));
    }
    Ok(())
}

fn absolutize_path(path: &Path) -> Result<PathBuf, String> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(std::env::current_dir()
            .map_err(|e| format!("Failed to resolve current working directory: {e}"))?
            .join(path))
    }
}

fn create_verified_package_archive(
    manifest_dir: &Path,
    manifest_path: &Path,
    lock_path: &Path,
    archive_path: &Path,
    vendor: bool,
) -> Result<(usize, String), String> {
    let canonical_root = manifest_dir
        .canonicalize()
        .unwrap_or_else(|_| manifest_dir.to_path_buf());
    let mut raw_files: Vec<PathBuf> = Vec::new();
    if manifest_path.exists() {
        raw_files.push(manifest_path.to_path_buf());
    }
    if lock_path.exists() {
        raw_files.push(lock_path.to_path_buf());
    }

    for sub in ["src", "stdlib"] {
        let sub_dir = manifest_dir.join(sub);
        if sub_dir.is_dir() {
            collect_files_recursive(&sub_dir, &mut raw_files)?;
        }
    }
    for doc in ["README.md", "README", "LICENSE", "LICENSE.md"] {
        let p = manifest_dir.join(doc);
        if p.is_file() {
            raw_files.push(p);
        }
    }
    if vendor {
        let vendor_dir = manifest_dir.join(".syntra").join("packages");
        if vendor_dir.is_dir() {
            collect_files_recursive(&vendor_dir, &mut raw_files)?;
        }
    }

    let mut rel_paths: Vec<String> = Vec::with_capacity(raw_files.len());
    let mut seen = HashSet::new();
    for file in raw_files {
        let sym_meta = fs::symlink_metadata(&file)
            .map_err(|e| format!("Failed to stat '{}': {e}", file.display()))?;
        if sym_meta.file_type().is_symlink() {
            return Err(format!(
                "Symlink '{}' rejected during packaging (safe_archive unconditionally forbids symlinks)",
                file.display()
            ));
        } else if !sym_meta.is_file() {
            return Err(format!(
                "Unsupported non-regular file in package: '{}'",
                file.display()
            ));
        } else {
            let canon_file = file
                .canonicalize()
                .map_err(|e| format!("Failed to canonicalize '{}': {e}", file.display()))?;
            if !canon_file.starts_with(&canonical_root) {
                return Err(format!(
                    "File '{}' escapes package directory '{}'",
                    file.display(),
                    manifest_dir.display()
                ));
            }
        }

        let rel = file.strip_prefix(manifest_dir).map_err(|_| {
            format!(
                "File '{}' is not inside package directory '{}'",
                file.display(),
                manifest_dir.display()
            )
        })?;
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if rel_str.is_empty()
            || rel_str.starts_with('-')
            || rel_str.starts_with('/')
            || rel_str.contains('\0')
            || rel_str.bytes().any(|b| b < 0x20)
            || rel
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err(format!("Unsafe relative path in package: '{rel_str}'"));
        }
        if seen.insert(rel_str.clone()) {
            rel_paths.push(rel_str);
        }
    }
    rel_paths.sort();

    let abs_archive = absolutize_path(archive_path)?;
    #[cfg(not(windows))]
    if abs_archive.to_string_lossy().contains(':') {
        return Err(format!(
            "Archive output path '{}' must not contain ':' (prevents GNU tar remote host syntax)",
            abs_archive.display()
        ));
    }
    if let Some(parent) = abs_archive.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            format!(
                "Failed to create archive output directory '{}': {e}",
                parent.display()
            )
        })?;
    }

    let mut tar_cmd = std::process::Command::new("tar");
    tar_cmd
        .env("COPYFILE_DISABLE", "1")
        .current_dir(manifest_dir)
        .arg("-czf")
        .arg(&abs_archive)
        .arg("--");
    for rel in &rel_paths {
        tar_cmd.arg(rel);
    }

    let output = tar_cmd
        .output()
        .map_err(|e| format!("Error executing tar: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "Failed to create archive: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }

    let bytes = fs::read(&abs_archive).map_err(|e| {
        format!(
            "Failed to read packaged archive '{}': {e}",
            abs_archive.display()
        )
    })?;
    Ok((rel_paths.len(), hash_bytes_sha256(&bytes)))
}

#[derive(Debug, Clone)]
pub struct PackageReleaseManifest {
    pub format_version: u32,
    pub name: String,
    pub version: String,
    pub archive_file: String,
    pub archive_sha256: String,
    pub tree_sha256: String,
    pub signer_public_key: Option<String>,
    pub signature: Option<String>,
}

impl PackageReleaseManifest {
    pub fn signing_payload(&self) -> String {
        format!(
            "syntra-package-release-v1\nname={}\nversion={}\narchive_file={}\narchive_sha256={}\ntree_sha256={}\n",
            self.name, self.version, self.archive_file, self.archive_sha256, self.tree_sha256
        )
    }

    pub fn sign_with_seed_hex(&mut self, seed_hex: &str) -> Result<(), String> {
        let keypair = syntra_provenance::ed25519::Ed25519KeyPair::from_seed_hex(seed_hex.trim())?;
        let sig = keypair.sign(self.signing_payload().as_bytes());
        self.signer_public_key = Some(keypair.public_key_hex());
        self.signature = Some(syntra_provenance::ed25519::to_hex_bytes(&sig));
        Ok(())
    }

    pub fn verify(&self, expected_signer: Option<&str>) -> Result<(), String> {
        self.verify_with_policy(expected_signer, false)
    }

    pub fn verify_with_policy(
        &self,
        expected_signer: Option<&str>,
        allow_untrusted_signer: bool,
    ) -> Result<(), String> {
        if self.format_version != 1 {
            return Err(format!(
                "Unsupported package release manifest version: {}",
                self.format_version
            ));
        }
        validate_package_name(&self.name)?;
        validate_package_version(&self.version)?;
        let expected_archive = format!("{}-{}.synpkg", self.name, self.version);
        if self.archive_file != expected_archive {
            return Err(format!(
                "Release manifest archive_file '{}' does not match expected '{}'",
                self.archive_file, expected_archive
            ));
        }
        syntra_provenance::ed25519::parse_fixed_hex::<32>(&self.archive_sha256, "archive_sha256")?;
        syntra_provenance::ed25519::parse_fixed_hex::<32>(&self.tree_sha256, "tree_sha256")?;

        let signer_hex = self.signer_public_key.as_deref().ok_or_else(|| {
            "Release manifest is unsigned (missing signer_public_key)".to_string()
        })?;
        let sig_hex = self
            .signature
            .as_deref()
            .ok_or_else(|| "Release manifest is unsigned (missing signature)".to_string())?;

        match expected_signer.map(str::trim).filter(|s| !s.is_empty()) {
            Some(expected) => {
                let exp_bytes =
                    syntra_provenance::ed25519::parse_fixed_hex::<32>(expected, "expected_signer")?;
                let act_bytes = syntra_provenance::ed25519::parse_fixed_hex::<32>(
                    signer_hex,
                    "signer_public_key",
                )?;
                if exp_bytes != act_bytes {
                    return Err(format!(
                        "Untrusted package signer '{signer_hex}' (expected '{}')",
                        syntra_provenance::ed25519::to_hex_bytes(&exp_bytes)
                    ));
                }
            }
            None if !allow_untrusted_signer => {
                return Err(
                    "Refusing to trust self-supplied package signer without an expected signer key (pass --expected-signer, set SYNTRA_REGISTRY_SIGNER, or pass --allow-untrusted-signer)"
                        .to_string(),
                );
            }
            None => {}
        }

        let pk =
            syntra_provenance::ed25519::parse_fixed_hex::<32>(signer_hex, "signer_public_key")?;
        let sig = syntra_provenance::ed25519::parse_fixed_hex::<64>(sig_hex, "signature")?;
        syntra_provenance::ed25519::verify_ed25519_signature(
            &pk,
            self.signing_payload().as_bytes(),
            &sig,
        )
    }

    pub fn to_json(&self) -> String {
        use crate::lsp::JsonValue;
        let mut root = HashMap::new();
        root.insert(
            "format_version".to_string(),
            JsonValue::Number(f64::from(self.format_version)),
        );
        root.insert("name".to_string(), JsonValue::String(self.name.clone()));
        root.insert(
            "version".to_string(),
            JsonValue::String(self.version.clone()),
        );
        root.insert(
            "archive_file".to_string(),
            JsonValue::String(self.archive_file.clone()),
        );
        root.insert(
            "archive_sha256".to_string(),
            JsonValue::String(self.archive_sha256.clone()),
        );
        root.insert(
            "tree_sha256".to_string(),
            JsonValue::String(self.tree_sha256.clone()),
        );
        if let Some(ref pk) = self.signer_public_key {
            root.insert(
                "signer_public_key".to_string(),
                JsonValue::String(pk.clone()),
            );
        }
        if let Some(ref sig) = self.signature {
            root.insert("signature".to_string(), JsonValue::String(sig.clone()));
        }
        JsonValue::Object(root).to_json_string()
    }

    pub fn from_json(raw: &str) -> Result<Self, String> {
        use crate::lsp::JsonParser;
        let parsed =
            JsonParser::parse(raw).map_err(|e| format!("Invalid release manifest JSON: {e}"))?;
        let obj = parsed
            .as_object()
            .ok_or_else(|| "Release manifest JSON root must be an object".to_string())?;

        for key in obj.keys() {
            if !matches!(
                key.as_str(),
                "format_version"
                    | "name"
                    | "version"
                    | "archive_file"
                    | "archive_sha256"
                    | "tree_sha256"
                    | "signer_public_key"
                    | "signature"
            ) {
                return Err(format!("Unknown field '{key}' in package release manifest"));
            }
        }

        let fmt_i64 = obj
            .get("format_version")
            .and_then(|v| v.as_i64())
            .ok_or_else(|| "Missing or invalid 'format_version' in release manifest".to_string())?;
        let format_version =
            u32::try_from(fmt_i64).map_err(|_| "Invalid 'format_version'".to_string())?;

        let req_str = |k: &str| -> Result<String, String> {
            obj.get(k)
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .ok_or_else(|| format!("Missing or non-string '{k}' in release manifest"))
        };

        Ok(Self {
            format_version,
            name: req_str("name")?,
            version: req_str("version")?,
            archive_file: req_str("archive_file")?,
            archive_sha256: req_str("archive_sha256")?,
            tree_sha256: req_str("tree_sha256")?,
            signer_public_key: obj
                .get("signer_public_key")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            signature: obj
                .get("signature")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
        })
    }
}

/// Publishes the current project as a cryptographically signed `.synpkg` release
/// into a static registry directory (`<registry>/<name>/<version>/`).
pub fn publish_package(
    registry_dir: &Path,
    sign_key_path: &Path,
    vendor: bool,
) -> Result<(PathBuf, PathBuf, String), String> {
    let manifest_path =
        syntra_frontend::find_package_manifest(Path::new(".")).ok_or_else(|| {
            "No package manifest found ('Package.syn' or 'syntra.toml'). Run 'syn init' first."
                .to_string()
        })?;
    let content = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("Failed to read manifest '{}': {e}", manifest_path.display()))?;
    let manifest = syntra_frontend::PackageManifest::parse_checked(&content).map_err(|errs| {
        format!(
            "Invalid package manifest '{}': {}",
            manifest_path.display(),
            errs.join("; ")
        )
    })?;
    validate_package_name(&manifest.name)?;
    validate_package_version(&manifest.version)?;

    let manifest_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));
    let is_syn = manifest_path
        .file_name()
        .map(|n| n == "Package.syn")
        .unwrap_or(false);
    let primary_lock = if is_syn {
        "Package.lock"
    } else {
        "syntra.lock"
    };
    let lock_path = manifest_dir.join(primary_lock);
    if !manifest.dependencies.is_empty() && !lock_path.exists() {
        return Err(format!(
            "Cannot publish package '{}' with declared dependencies without a lockfile ('{}'). Run 'syn lock' first.",
            manifest.name, primary_lock
        ));
    }
    if lock_path.exists() {
        let lock_str = fs::read_to_string(&lock_path)
            .map_err(|e| format!("Failed to read '{}': {e}", lock_path.display()))?;
        verify_locked_dependencies(manifest_dir, &manifest, &lock_str).map_err(|mismatches| {
            format!("Lockfile verification failed: {}", mismatches.join("; "))
        })?;
    }

    let seed_hex = fs::read_to_string(sign_key_path).map_err(|e| {
        format!(
            "Failed to read signing key '{}': {e}",
            sign_key_path.display()
        )
    })?;

    let stage_root = TempStageDir::create(registry_dir, "publish")?;
    let archive_name = format!("{}-{}.synpkg", manifest.name, manifest.version);
    let stage_archive = stage_root.0.join(&archive_name);
    let (_, _) = create_verified_package_archive(
        manifest_dir,
        &manifest_path,
        &lock_path,
        &stage_archive,
        vendor,
    )?;

    let archive_bytes =
        fs::read(&stage_archive).map_err(|e| format!("Failed to read staged archive: {e}"))?;
    let archive_sha256 = hash_bytes_sha256(&archive_bytes);

    let extract_dir = stage_root.0.join("extracted");
    fs::create_dir(&extract_dir)
        .map_err(|e| format!("Failed to create publish extraction dir: {e}"))?;
    crate::safe_archive::extract_verified_targz_bytes(&archive_bytes, &extract_dir)?;
    let tree_sha256 = hash_directory_tree_sha256(&extract_dir)?;

    let mut release = PackageReleaseManifest {
        format_version: 1,
        name: manifest.name.clone(),
        version: manifest.version.clone(),
        archive_file: archive_name.clone(),
        archive_sha256,
        tree_sha256,
        signer_public_key: None,
        signature: None,
    };
    release.sign_with_seed_hex(&seed_hex)?;
    let signer_pub = release.signer_public_key.clone().unwrap_or_default();

    let dest_dir = registry_dir.join(&manifest.name).join(&manifest.version);
    let dest_archive = dest_dir.join(&archive_name);
    let dest_sig = dest_dir.join(format!("{archive_name}.sig.json"));

    atomic_write_bytes(&dest_archive, &archive_bytes)
        .map_err(|e| format!("Failed to write '{}': {e}", dest_archive.display()))?;
    atomic_write_file(&dest_sig, &release.to_json())
        .map_err(|e| format!("Failed to write '{}': {e}", dest_sig.display()))?;

    Ok((dest_archive, dest_sig, signer_pub))
}

/// Verifies and installs a signed package dependency from a static registry directory
/// into `<manifest_dir>/.syntra/packages/<name>` using verify-before-extract & staging.
pub fn install_registry_dependency(
    manifest_dir: &Path,
    dep: &syntra_frontend::PackageDependency,
    registry_dir: &Path,
    expected_signer: Option<&str>,
) -> Result<(), String> {
    install_registry_dependency_with_policy(manifest_dir, dep, registry_dir, expected_signer, false)
}

/// Verifies and installs a signed package dependency with an explicit untrusted-signer policy.
pub fn install_registry_dependency_with_policy(
    manifest_dir: &Path,
    dep: &syntra_frontend::PackageDependency,
    registry_dir: &Path,
    expected_signer: Option<&str>,
    allow_untrusted_signer: bool,
) -> Result<(), String> {
    validate_package_name(&dep.name)?;
    let version = dep.version.as_deref().ok_or_else(|| {
        format!(
            "Registry dependency '{}' must declare an explicit version",
            dep.name
        )
    })?;
    validate_package_version(version)?;

    let release_dir = registry_dir.join(&dep.name).join(version);
    let archive_name = format!("{}-{}.synpkg", dep.name, version);
    let sig_path = release_dir.join(format!("{archive_name}.sig.json"));
    let archive_path = release_dir.join(&archive_name);

    let sig_raw = fs::read_to_string(&sig_path).map_err(|e| {
        format!(
            "Missing signed release manifest '{}': {e}",
            sig_path.display()
        )
    })?;
    let release = PackageReleaseManifest::from_json(&sig_raw)?;
    if release.name != dep.name || release.version != version {
        return Err(format!(
            "Release manifest identity ({}@{}) does not match requested '{}@{}'",
            release.name, release.version, dep.name, version
        ));
    }
    release.verify_with_policy(expected_signer, allow_untrusted_signer)?;

    // Read archive bytes ONCE to prevent TOCTOU swaps between SHA-256 verification and extraction.
    let archive_bytes = fs::read(&archive_path)
        .map_err(|e| format!("Missing package archive '{}': {e}", archive_path.display()))?;
    let actual_archive_sha = hash_bytes_sha256(&archive_bytes);
    if actual_archive_sha != release.archive_sha256 {
        return Err(format!(
            "Archive SHA-256 mismatch for '{}': expected {}, got {}",
            archive_name, release.archive_sha256, actual_archive_sha
        ));
    }

    let packages_dir = manifest_dir.join(".syntra").join("packages");
    fs::create_dir_all(&packages_dir).map_err(|e| {
        format!(
            "Failed to prepare package store '{}': {e}",
            packages_dir.display()
        )
    })?;
    // Unlock ONLY the top-level `.syntra/packages` directory (never sibling packages)
    // so previously installed packages remain strictly read-only.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = fs::symlink_metadata(&packages_dir) {
            if meta.file_type().is_dir() {
                let mut perms = meta.permissions();
                perms.set_mode(perms.mode() | 0o700);
                let _ = fs::set_permissions(&packages_dir, perms);
            }
        }
    }

    let stage_dir = TempStageDir::create(&packages_dir, &dep.name)?;
    crate::safe_archive::extract_verified_targz_bytes(&archive_bytes, &stage_dir.0)?;

    let actual_tree_sha = hash_directory_tree_sha256(&stage_dir.0)?;
    if actual_tree_sha != release.tree_sha256 {
        return Err(format!(
            "Extracted package tree SHA-256 mismatch for '{}': expected {}, got {}",
            dep.name, release.tree_sha256, actual_tree_sha
        ));
    }

    let dest_dir = packages_dir.join(&dep.name);
    let mut backup_dir: Option<PathBuf> = None;
    if let Ok(meta) = fs::symlink_metadata(&dest_dir) {
        if meta.file_type().is_symlink() {
            return Err(format!(
                "Refusing to overwrite symlink package installation '{}'",
                dest_dir.display()
            ));
        }
        make_tree_writable(&dest_dir)?;
        let backup = packages_dir.join(format!(
            ".backup_{}_{}_{}",
            dep.name,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::rename(&dest_dir, &backup).map_err(|e| {
            format!(
                "Failed to move previous installation '{}' to backup: {e}",
                dest_dir.display()
            )
        })?;
        backup_dir = Some(backup);
    }

    if let Err(e) = fs::rename(&stage_dir.0, &dest_dir) {
        if let Some(ref backup) = backup_dir {
            let _ = fs::rename(backup, &dest_dir);
            let _ = protect_package_store_readonly(&dest_dir);
        }
        return Err(format!(
            "Failed to install staged package to '{}': {e}",
            dest_dir.display()
        ));
    }
    if let Err(e) = protect_package_store_readonly(&dest_dir) {
        if let Some(ref backup) = backup_dir {
            let _ = make_tree_writable(&dest_dir);
            let _ = fs::remove_dir_all(&dest_dir);
            let _ = fs::rename(backup, &dest_dir);
            let _ = protect_package_store_readonly(&dest_dir);
        }
        return Err(e);
    }
    if let Some(backup) = backup_dir {
        let _ = make_tree_writable(&backup);
        let _ = fs::remove_dir_all(&backup);
    }
    Ok(())
}

/// Package current project into a distributable .synpkg archive (syn pack)
pub fn pack_project(out: Option<PathBuf>, vendor: bool) {
    let manifest_path = match syntra_frontend::find_package_manifest(Path::new(".")) {
        Some(p) => p,
        None => {
            eprintln!("❌ Error: No package manifest found ('Package.syn' or 'syntra.toml'). Run 'syn init' first.");
            exit(1);
        }
    };

    let content = match fs::read_to_string(&manifest_path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!(
                "❌ Failed to read manifest {}: {e}",
                manifest_path.display()
            );
            exit(1);
        }
    };

    let manifest = parse_manifest_or_exit(&content, &manifest_path);
    if let Err(e) = validate_package_name(&manifest.name) {
        eprintln!("❌ {e}");
        exit(1);
    }
    if let Err(e) = validate_package_version(&manifest.version) {
        eprintln!("❌ {e}");
        exit(1);
    }
    let manifest_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));

    let is_syn = manifest_path
        .file_name()
        .map(|n| n == "Package.syn")
        .unwrap_or(false);
    let primary_lock = if is_syn {
        "Package.lock"
    } else {
        "syntra.lock"
    };
    let lock_path = manifest_dir.join(primary_lock);
    if !manifest.dependencies.is_empty() && !lock_path.exists() {
        eprintln!(
            "❌ Cannot package '{}' with declared dependencies without a lockfile ('{}'). Run 'syn lock' first.",
            manifest.name, primary_lock
        );
        exit(1);
    }
    if lock_path.exists() {
        let lock_str = match fs::read_to_string(&lock_path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("❌ Failed to read '{}': {e}", lock_path.display());
                exit(1);
            }
        };
        if let Err(mismatches) = verify_locked_dependencies(manifest_dir, &manifest, &lock_str) {
            eprintln!(
                "❌ Lockfile verification failed before packaging: {}",
                mismatches.join("; ")
            );
            exit(1);
        }
    } else {
        let (lock_content, _) = match generate_lock_content(manifest_dir, &manifest) {
            Ok(res) => res,
            Err(e) => {
                eprintln!("❌ Failed to generate lockfile before packaging: {e}");
                exit(1);
            }
        };
        if let Err(e) = write_lockfile_atomic(manifest_dir, primary_lock, &lock_content, is_syn) {
            eprintln!("❌ Failed to write lockfile atomically before packaging: {e}");
            exit(1);
        }
    }

    let default_name = format!("{}-{}.synpkg", manifest.name, manifest.version);
    let archive_path = out.unwrap_or_else(|| PathBuf::from(&default_name));

    println!(
        "📦 Packaging Syntra project '{}' v{}...",
        manifest.name, manifest.version
    );

    if vendor {
        let vendor_dir = manifest_dir.join(".syntra").join("packages");
        if vendor_dir.is_dir() {
            println!("   Bundling vendored dependencies from .syntra/packages (offline mode)...");
        }
    }

    match create_verified_package_archive(
        manifest_dir,
        &manifest_path,
        &lock_path,
        &archive_path,
        vendor,
    ) {
        Ok((file_count, hash_hex)) => {
            let size = fs::metadata(&archive_path).map(|m| m.len()).unwrap_or(0);
            println!(
                "✅ Successfully created package archive: {}",
                archive_path.display()
            );
            println!("   Files packaged: {file_count}");
            println!("   Archive size:   {size} bytes");
            println!("   Checksum:       sha256:{hash_hex}");
        }
        Err(err) => {
            eprintln!("❌ {err}");
            exit(1);
        }
    }
}

fn collect_files_recursive(dir: &Path, list: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(dir)
        .map_err(|e| format!("Failed to read directory '{}': {e}", dir.display()))?;
    for entry in entries {
        let entry = entry
            .map_err(|e| format!("Failed to read directory entry in '{}': {e}", dir.display()))?;
        let p = entry.path();
        let sym_meta = fs::symlink_metadata(&p)
            .map_err(|e| format!("Failed to read metadata for '{}': {e}", p.display()))?;
        if sym_meta.is_dir() {
            collect_files_recursive(&p, list)?;
        } else if sym_meta.is_file() || sym_meta.is_symlink() {
            list.push(p);
        }
    }
    Ok(())
}
