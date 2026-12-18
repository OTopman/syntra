use crate::json::{
    ensure_parent_dir, open_regular_non_symlink_readonly, parse_json_object, push_json_raw_field,
    push_json_string_field, sha256_hex, take_number, take_string, FileLockGuard,
};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_AUDIT_LINE_BYTES: usize = 64 * 1024;
pub const AUDIT_GENESIS_HASH: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";

fn is_valid_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn push_len_prefixed(buf: &mut Vec<u8>, value: &str) {
    buf.extend_from_slice(&(value.len() as u64).to_le_bytes());
    buf.extend_from_slice(value.as_bytes());
}

/// Audit and governance events conforming to Specification 08 Section 4 & 7
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GovernanceAuditEntry {
    pub timestamp_sec: u64,
    pub action: String,
    pub actor: String,
    pub target_digest: String,
    pub details: String,
    pub prev_hash: String,
    pub entry_hash: String,
}

impl GovernanceAuditEntry {
    pub fn new(action: &str, actor: &str, target_digest: &str, details: &str) -> Self {
        let timestamp_sec = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        let mut entry = Self {
            timestamp_sec,
            action: action.to_string(),
            actor: actor.to_string(),
            target_digest: target_digest.to_string(),
            details: details.to_string(),
            prev_hash: AUDIT_GENESIS_HASH.to_string(),
            entry_hash: String::new(),
        };
        entry.entry_hash = entry.compute_hash();
        entry
    }

    pub fn compute_hash(&self) -> String {
        let mut payload = Vec::with_capacity(256);
        payload.extend_from_slice(b"SyntraAuditEntry\0v1");
        push_len_prefixed(&mut payload, &self.prev_hash);
        payload.extend_from_slice(&self.timestamp_sec.to_le_bytes());
        push_len_prefixed(&mut payload, &self.action);
        push_len_prefixed(&mut payload, &self.actor);
        push_len_prefixed(&mut payload, &self.target_digest);
        push_len_prefixed(&mut payload, &self.details);
        sha256_hex(&payload)
    }

    pub fn to_json_line(&self) -> String {
        let mut output = String::with_capacity(256);
        output.push('{');
        let mut first = true;
        push_json_raw_field(
            &mut output,
            &mut first,
            "ts",
            &self.timestamp_sec.to_string(),
        );
        push_json_string_field(&mut output, &mut first, "action", &self.action);
        push_json_string_field(&mut output, &mut first, "actor", &self.actor);
        push_json_string_field(&mut output, &mut first, "digest", &self.target_digest);
        push_json_string_field(&mut output, &mut first, "details", &self.details);
        push_json_string_field(&mut output, &mut first, "prev_hash", &self.prev_hash);
        push_json_string_field(&mut output, &mut first, "entry_hash", &self.entry_hash);
        output.push('}');
        output
    }

    pub fn from_json_line(line: &str) -> Option<Self> {
        let mut fields = parse_json_object(line, MAX_AUDIT_LINE_BYTES, 1)?;
        let timestamp_sec = take_number(&mut fields, "ts")?;
        let action = take_string(&mut fields, "action")?;
        let actor = take_string(&mut fields, "actor")?;
        let target_digest = take_string(&mut fields, "digest")?;
        let details = take_string(&mut fields, "details")?;
        let prev_hash = take_string(&mut fields, "prev_hash")?;
        let entry_hash = take_string(&mut fields, "entry_hash")?;
        if !fields.is_empty()
            || !is_valid_sha256_hex(&prev_hash)
            || !is_valid_sha256_hex(&entry_hash)
        {
            return None;
        }

        let entry = Self {
            timestamp_sec,
            action,
            actor,
            target_digest,
            details,
            prev_hash,
            entry_hash,
        };
        (entry.entry_hash == entry.compute_hash()).then_some(entry)
    }
}

/// Persistent hash-chained audit trail for dataset mutations, model promotion, rollback, and revocation (LEARN-005)
#[derive(Debug, Default)]
pub struct GovernanceAuditLog {
    pub entries: Vec<GovernanceAuditEntry>,
}

impl GovernanceAuditLog {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    pub fn verify_chain(&self) -> Result<(), String> {
        let mut expected_prev = AUDIT_GENESIS_HASH;
        for (idx, entry) in self.entries.iter().enumerate() {
            if entry.prev_hash != expected_prev {
                return Err(format!(
                    "Audit hash-chain mismatch at entry {idx}: expected prev_hash {expected_prev}, got {}",
                    entry.prev_hash
                ));
            }
            let expected_hash = entry.compute_hash();
            if entry.entry_hash != expected_hash {
                return Err(format!(
                    "Audit integrity mismatch at entry {idx}: expected {expected_hash}, got {}",
                    entry.entry_hash
                ));
            }
            expected_prev = &entry.entry_hash;
        }
        Ok(())
    }

    fn lock_path_for(path: &Path) -> PathBuf {
        let mut os = path.as_os_str().to_os_string();
        os.push(".lock");
        PathBuf::from(os)
    }

    pub fn record(
        &mut self,
        mut entry: GovernanceAuditEntry,
        path: Option<&Path>,
    ) -> Result<(), String> {
        let _lock_guard = match path {
            Some(p) => Some(FileLockGuard::acquire_exclusive(&Self::lock_path_for(p))?),
            None => None,
        };

        if let Some(p) = path {
            if p.exists() {
                let existing = Self::load_from_file_unlocked(p)?;
                self.entries = existing.entries;
            }
        }

        entry.prev_hash = self
            .entries
            .last()
            .map_or_else(|| AUDIT_GENESIS_HASH.to_string(), |e| e.entry_hash.clone());
        entry.entry_hash = entry.compute_hash();

        if let Some(p) = path {
            ensure_parent_dir(p, false)?;
            let mut options = OpenOptions::new();
            options.create(true).append(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
            }
            let mut file = options
                .open(p)
                .map_err(|e| format!("Failed to open audit log {}: {}", p.display(), e))?;
            let meta = file
                .metadata()
                .map_err(|e| format!("Failed to stat audit log {}: {}", p.display(), e))?;
            if !meta.file_type().is_file() {
                return Err(format!("Audit log {} must be a regular file", p.display()));
            }
            let line = format!("{}\n", entry.to_json_line());
            file.write_all(line.as_bytes())
                .map_err(|e| format!("Failed to write audit log {}: {}", p.display(), e))?;
            file.sync_data()
                .map_err(|e| format!("Failed to sync audit log {}: {}", p.display(), e))?;
        }

        self.entries.push(entry);
        Ok(())
    }

    pub fn load_from_file(path: &Path) -> Result<Self, String> {
        if !path.exists() {
            return Ok(Self::new());
        }
        let _lock_guard = FileLockGuard::acquire_exclusive(&Self::lock_path_for(path))?;
        Self::load_from_file_unlocked(path)
    }

    fn load_from_file_unlocked(path: &Path) -> Result<Self, String> {
        use std::io::Read as _;
        const MAX_AUDIT_LOG_BYTES: usize = 32 * 1024 * 1024;
        if !path.exists() {
            return Ok(Self::new());
        }
        let file = open_regular_non_symlink_readonly(path, false, "audit log")?;
        let mut raw = Vec::new();
        file.take((MAX_AUDIT_LOG_BYTES as u64).saturating_add(1))
            .read_to_end(&mut raw)
            .map_err(|e| format!("Failed to read audit log {}: {e}", path.display()))?;
        if raw.len() > MAX_AUDIT_LOG_BYTES {
            return Err(format!(
                "Audit log {} exceeds maximum permitted size ({MAX_AUDIT_LOG_BYTES} bytes)",
                path.display()
            ));
        }
        let content = String::from_utf8(raw)
            .map_err(|_| format!("Audit log {} contains invalid UTF-8", path.display()))?;

        let mut entries = Vec::new();
        for (idx, line) in content.lines().enumerate() {
            let entry = GovernanceAuditEntry::from_json_line(line).ok_or_else(|| {
                format!(
                    "Malformed or tampered audit entry at {}:{}",
                    path.display(),
                    idx + 1
                )
            })?;
            entries.push(entry);
        }

        let log = Self { entries };
        log.verify_chain()?;
        Ok(log)
    }
}

/// Reason for segregating a record to the quarantine dataset (Specification 08, LEARN-002)
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuarantineReason {
    SchemaMismatch(String),
    PoisonedData(String),
    ContradictoryVerifierState(String),
    MissingMetadata(String),
    NonPositiveLatency,
    ExtremeAnomalySpeedup(String),
}

impl std::fmt::Display for QuarantineReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SchemaMismatch(s) => write!(f, "Schema mismatch: {s}"),
            Self::PoisonedData(s) => write!(f, "Poisoned data detected: {s}"),
            Self::ContradictoryVerifierState(s) => write!(f, "Contradictory verifier state: {s}"),
            Self::MissingMetadata(s) => write!(f, "Missing metadata: {s}"),
            Self::NonPositiveLatency => write!(f, "Non-positive latency measured"),
            Self::ExtremeAnomalySpeedup(s) => write!(f, "Extreme anomalous speedup: {s}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(prefix: &str) -> Self {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system time should be after epoch")
                .as_nanos();
            let path =
                std::env::temp_dir().join(format!("{prefix}_{}_{}", std::process::id(), unique));
            fs::create_dir_all(&path).expect("temp directory should be created");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn audit_entry_roundtrips_escaped_characters_and_verifies_chain() {
        let dir = TempDir::new("syntra_audit_roundtrip");
        let audit_path = dir.0.join("nested").join("audit.log");

        let mut controls = String::new();
        for b in 0x00u8..=0x1f {
            controls.push(char::from(b));
        }

        let mut log = GovernanceAuditLog::new();
        let entry1 = GovernanceAuditEntry::new(
            "promote\"model",
            "cli\\actor\n1",
            "digest\",\"tamper\":true",
            &format!("details with controls: {controls} and \"quotes\" \\ slashes"),
        );
        let entry2 = GovernanceAuditEntry::new(
            "revoke",
            "admin\t2",
            "digest_2",
            "second \"chained\" entry\r\nline2",
        );

        log.record(entry1, Some(&audit_path))
            .expect("first audit entry should persist");
        log.record(entry2, Some(&audit_path))
            .expect("second audit entry should persist");

        let reloaded =
            GovernanceAuditLog::load_from_file(&audit_path).expect("audit log should reload");
        assert_eq!(reloaded.entries, log.entries);
        assert_eq!(reloaded.entries[0].prev_hash, AUDIT_GENESIS_HASH);
        assert_eq!(
            reloaded.entries[1].prev_hash,
            reloaded.entries[0].entry_hash
        );
    }

    #[test]
    fn audit_log_rejects_tampering_and_propagates_write_errors() {
        let dir = TempDir::new("syntra_audit_errors");
        let audit_path = dir.0.join("audit.log");

        let mut log = GovernanceAuditLog::new();
        log.record(
            GovernanceAuditEntry::new("ingest", "pipeline", "d1", "ok"),
            Some(&audit_path),
        )
        .expect("initial entry should persist");
        log.record(
            GovernanceAuditEntry::new("rollback", "operator", "d2", "rolled back"),
            Some(&audit_path),
        )
        .expect("second entry should persist");

        // Tamper with details without updating hash
        let original = fs::read_to_string(&audit_path).expect("audit file should be readable");
        let tampered = original.replacen("rolled back", "tampered", 1);
        fs::write(&audit_path, tampered).expect("tampered content should write");
        assert!(
            GovernanceAuditLog::load_from_file(&audit_path).is_err(),
            "tampered entry hash must be rejected"
        );

        // Appending after tampering must also fail closed without mutating in-memory entries.
        let before_len = log.entries.len();
        assert!(log
            .record(
                GovernanceAuditEntry::new("revoke", "operator", "d3", "after tamper"),
                Some(&audit_path)
            )
            .is_err());
        assert_eq!(log.entries.len(), before_len);

        // Storage path errors must fail without mutating in-memory entries.
        let blocker = dir.0.join("file_blocker");
        fs::write(&blocker, b"not a directory").expect("blocker should write");
        let unwritable = blocker.join("audit.log");
        assert!(log
            .record(
                GovernanceAuditEntry::new("ingest", "pipeline", "d4", "fail"),
                Some(&unwritable)
            )
            .is_err());
        assert_eq!(log.entries.len(), before_len);
    }
}
