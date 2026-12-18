use crate::governance::{GovernanceAuditEntry, GovernanceAuditLog, QuarantineReason};
use crate::json::{
    atomic_write_file, create_private_file_if_absent, ensure_parent_dir, hmac_sha256,
    open_regular_non_symlink_readonly, parse_json_object, push_json_f64_field, push_json_raw_field,
    push_json_string_field, sha256_hex, take_bool, take_finite_f64, take_number, take_string,
    to_hex, zeroize_bytes, JsonValue,
};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::OnceLock;

/// Precise failure label for optimization candidates conforming to Specification 08 Section 3
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FailureReason {
    InvalidPrecondition,
    VerifierFailure,
    SemanticMismatch,
    CompileBudgetExceeded,
    PoorPerformance,
    MemoryBudgetExceeded,
    TargetIncompatibility,
    Custom(String),
}

impl FailureReason {
    pub fn as_str(&self) -> &str {
        match self {
            Self::InvalidPrecondition => "InvalidPrecondition",
            Self::VerifierFailure => "VerifierFailure",
            Self::SemanticMismatch => "SemanticMismatch",
            Self::CompileBudgetExceeded => "CompileBudgetExceeded",
            Self::PoorPerformance => "PoorPerformance",
            Self::MemoryBudgetExceeded => "MemoryBudgetExceeded",
            Self::TargetIncompatibility => "TargetIncompatibility",
            Self::Custom(s) => s.as_str(),
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Self {
        match s {
            "InvalidPrecondition" => Self::InvalidPrecondition,
            "VerifierFailure" => Self::VerifierFailure,
            "SemanticMismatch" => Self::SemanticMismatch,
            "CompileBudgetExceeded" => Self::CompileBudgetExceeded,
            "PoorPerformance" => Self::PoorPerformance,
            "MemoryBudgetExceeded" => Self::MemoryBudgetExceeded,
            "TargetIncompatibility" => Self::TargetIncompatibility,
            other => Self::Custom(other.to_string()),
        }
    }
}

impl std::fmt::Display for FailureReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

/// Extracted structural and syntactic features from SIR
#[derive(Debug, Clone, PartialEq)]
pub struct ProgramFeatures {
    pub total_functions: usize,
    pub total_instructions: usize,
    pub total_allocations: usize,
    pub loop_count: usize,
    pub call_count: usize,
}

impl ProgramFeatures {
    pub fn extract_from_sir(module: &syntra_sir::ir::SirModule) -> Self {
        let total_functions = module.functions.len();
        let mut total_instructions = 0;
        let mut total_allocations = 0;
        let mut call_count = 0;
        let mut loop_count = 0;

        for func in &module.functions {
            for (idx, block) in func.blocks.iter().enumerate() {
                total_instructions += block.instructions.len();
                for inst in &block.instructions {
                    if matches!(
                        inst.op,
                        syntra_sir::Op::Alloc { .. }
                            | syntra_sir::Op::NewObject { .. }
                            | syntra_sir::Op::AllocArray { .. }
                    ) {
                        total_allocations += 1;
                    }
                    if matches!(inst.op, syntra_sir::Op::Call { .. }) {
                        call_count += 1;
                    }
                }
                match &block.terminator {
                    syntra_sir::Terminator::Branch(target, _, _) if target.0 <= idx => {
                        loop_count += 1;
                    }
                    syntra_sir::Terminator::CondBranch {
                        then_block,
                        else_block,
                        ..
                    } if then_block.0 <= idx || else_block.0 <= idx => {
                        loop_count += 1;
                    }
                    _ => {}
                }
            }
        }

        Self {
            total_functions,
            total_instructions,
            total_allocations,
            loop_count,
            call_count,
        }
    }

    pub fn allocation_density(&self) -> f64 {
        if self.total_instructions > 0 {
            self.total_allocations as f64 / self.total_instructions as f64
        } else {
            0.0
        }
    }

    pub fn call_density(&self) -> f64 {
        if self.total_instructions > 0 {
            self.call_count as f64 / self.total_instructions as f64
        } else {
            0.0
        }
    }

    pub fn loop_density(&self) -> f64 {
        if self.total_instructions > 0 {
            self.loop_count as f64 / self.total_instructions as f64
        } else {
            0.0
        }
    }
}

pub const DEFAULT_PRIVACY_KEY_PATH: &str = ".syntra/datasets/privacy.key";
pub const PRIVACY_KEY_BYTES: usize = 32;

fn generate_privacy_key() -> Result<[u8; PRIVACY_KEY_BYTES], String> {
    for _ in 0..4 {
        let bytes = syntra_runtime::value::secure_random_bytes(PRIVACY_KEY_BYTES)?;
        let mut key = [0u8; PRIVACY_KEY_BYTES];
        key.copy_from_slice(&bytes);
        if key.iter().any(|&b| b != 0) {
            return Ok(key);
        }
    }
    Err("operating system random source produced an all-zero privacy key".to_string())
}

fn parse_privacy_key_hex(text: &str) -> Result<[u8; PRIVACY_KEY_BYTES], String> {
    let trimmed = text.trim();
    if trimmed.len() != PRIVACY_KEY_BYTES * 2 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!(
            "privacy key must be {} ASCII hexadecimal characters, got {}",
            PRIVACY_KEY_BYTES * 2,
            trimmed.len()
        ));
    }

    let mut key = [0u8; PRIVACY_KEY_BYTES];
    for (idx, chunk) in trimmed.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        let hex_pair = std::str::from_utf8(chunk)
            .map_err(|_| "privacy key contains non-UTF-8 bytes".to_string())?;
        key[idx] = u8::from_str_radix(hex_pair, 16)
            .map_err(|_| "privacy key contains non-hexadecimal characters".to_string())?;
    }

    if key.iter().all(|&b| b == 0) {
        return Err("privacy key must not be all zeros".to_string());
    }
    Ok(key)
}

fn read_privacy_key_file(key_path: &Path) -> Result<[u8; PRIVACY_KEY_BYTES], String> {
    use std::io::Read as _;
    const MAX_PRIVACY_KEY_FILE_BYTES: usize = 256;
    let file = open_regular_non_symlink_readonly(key_path, true, "privacy key")?;
    let mut raw = Vec::new();
    file.take((MAX_PRIVACY_KEY_FILE_BYTES as u64).saturating_add(1))
        .read_to_end(&mut raw)
        .map_err(|e| format!("Failed to read privacy key {}: {e}", key_path.display()))?;
    if raw.len() > MAX_PRIVACY_KEY_FILE_BYTES {
        zeroize_bytes(&mut raw);
        return Err(format!(
            "privacy key '{}' exceeds maximum permitted size ({MAX_PRIVACY_KEY_FILE_BYTES} bytes)",
            key_path.display()
        ));
    }
    let result = std::str::from_utf8(&raw)
        .map_err(|_| {
            format!(
                "privacy key '{}' contains invalid UTF-8",
                key_path.display()
            )
        })
        .and_then(parse_privacy_key_hex);
    zeroize_bytes(&mut raw);
    result
}

/// Loads the workspace pseudonymization key or creates one atomically from OS entropy (`0o600` on Unix).
pub fn load_or_create_privacy_key(key_path: &Path) -> Result<[u8; PRIVACY_KEY_BYTES], String> {
    if key_path.symlink_metadata().is_ok() {
        return read_privacy_key_file(key_path);
    }

    let mut key = generate_privacy_key()?;
    let mut encoded = format!("{}\n", to_hex(&key)).into_bytes();
    let created = create_private_file_if_absent(key_path, &encoded);
    zeroize_bytes(&mut encoded);
    if created? {
        return Ok(key);
    }
    zeroize_bytes(&mut key);
    read_privacy_key_file(key_path)
}

/// Rotates the workspace pseudonymization key with fresh OS entropy (`0o600` on Unix).
pub fn rotate_privacy_key(key_path: &Path) -> Result<[u8; PRIVACY_KEY_BYTES], String> {
    let key = generate_privacy_key()?;
    let mut encoded = format!("{}\n", to_hex(&key)).into_bytes();
    let write_res = atomic_write_file(key_path, &encoded, true);
    zeroize_bytes(&mut encoded);
    write_res?;
    Ok(key)
}

/// Computes a domain-separated 256-bit HMAC-SHA256 pseudonym for `raw` under `key`.
pub fn keyed_privacy_identifier(key: &[u8], raw: &str) -> String {
    const DOMAIN: &[u8] = b"SyntraPrivacyId\0v1";
    let mut payload = Vec::with_capacity(DOMAIN.len() + raw.len());
    payload.extend_from_slice(DOMAIN);
    payload.extend_from_slice(raw.as_bytes());
    to_hex(&hmac_sha256(key, &payload))
}

/// Computes a 256-bit keyed HMAC-SHA256 pseudonym using the persisted key at `key_path`.
pub fn privacy_safe_identifier_with_key_path(raw: &str, key_path: &Path) -> Result<String, String> {
    let mut key = load_or_create_privacy_key(key_path)?;
    let out = keyed_privacy_identifier(&key, raw);
    zeroize_bytes(&mut key);
    Ok(out)
}

/// Computes a 256-bit deterministic SHA-256 content digest for non-secret identifiers.
pub fn sha256_identifier(raw: &str) -> String {
    sha256_hex(raw.as_bytes())
}

fn ephemeral_process_privacy_key() -> &'static [u8; PRIVACY_KEY_BYTES] {
    static PROCESS_KEY: OnceLock<[u8; PRIVACY_KEY_BYTES]> = OnceLock::new();
    PROCESS_KEY.get_or_init(|| {
        generate_privacy_key().unwrap_or_else(|_| {
            // Non-panicking fallback if OS randomness is unavailable in restricted containers.
            let mut seed = Vec::with_capacity(64);
            seed.extend_from_slice(b"syntra.privacy.ephemeral.fallback.v1:");
            seed.extend_from_slice(&std::process::id().to_le_bytes());
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            seed.extend_from_slice(&now.to_le_bytes());
            let stack_addr = (&seed as *const Vec<u8>) as usize;
            seed.extend_from_slice(&stack_addr.to_le_bytes());
            crate::json::sha256_bytes(&seed)
        })
    })
}

fn read_bounded_utf8_file(path: &Path, max_bytes: usize, label: &str) -> Result<String, String> {
    use std::io::Read as _;
    let file = fs::File::open(path)
        .map_err(|e| format!("Failed to open {label} '{}': {e}", path.display()))?;
    let mut buf = Vec::new();
    file.take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| format!("Failed to read {label} '{}': {e}", path.display()))?;
    if buf.len() > max_bytes {
        return Err(format!(
            "{label} '{}' exceeds maximum permitted size ({max_bytes} bytes)",
            path.display()
        ));
    }
    String::from_utf8(buf)
        .map_err(|_| format!("{label} '{}' contains invalid UTF-8", path.display()))
}

/// Generates a keyed cryptographic pseudonym (Specification 08, LEARN-004).
/// Uses `.syntra/datasets/privacy.key` when a workspace `.syntra` directory or key exists,
/// falling back to a process-scoped OS-random key when no workspace store is present.
pub fn privacy_safe_identifier(raw: &str) -> String {
    let key_path = Path::new(DEFAULT_PRIVACY_KEY_PATH);
    if key_path.is_file() || Path::new(".syntra").is_dir() {
        if let Ok(mut key) = load_or_create_privacy_key(key_path) {
            let out = keyed_privacy_identifier(&key, raw);
            zeroize_bytes(&mut key);
            return out;
        }
    }
    keyed_privacy_identifier(ephemeral_process_privacy_key(), raw)
}

/// A structured training record conforming strictly to Specification 08 Section 3
#[derive(Debug, Clone, PartialEq)]
pub struct TrainingRecord {
    pub feature_schema_version: String,
    pub experiment_id: String,
    pub candidate_digest: String,
    pub program_digest: String,
    pub workload_id: String,
    pub features: ProgramFeatures,
    pub target_os: String,
    pub target_arch: String,
    pub candidate_id: String,
    pub strategy_name: String,
    pub correctness_passed: bool,
    pub compile_time_ms: u64,
    pub mean_latency_us: f64,
    pub speedup_factor: f64,
    pub binary_size_bytes: u64,
    pub sample_count: usize,
    pub measurement_uncertainty: f64,
    pub is_pareto_optimal: bool,
    pub failure_reason: Option<FailureReason>,
}

const MAX_TRAINING_RECORD_LINE_BYTES: usize = 64 * 1024;

impl TrainingRecord {
    /// Validates the training record for schema integrity, poison detection, and logical consistency (LEARN-002)
    pub fn validate(&self) -> Result<(), QuarantineReason> {
        if self.feature_schema_version != "1.0.0" {
            return Err(QuarantineReason::SchemaMismatch(
                self.feature_schema_version.clone(),
            ));
        }

        for (field, value) in [
            ("experiment_id", self.experiment_id.as_str()),
            ("candidate_digest", self.candidate_digest.as_str()),
            ("program_digest", self.program_digest.as_str()),
            ("workload_id", self.workload_id.as_str()),
            ("target_os", self.target_os.as_str()),
            ("target_arch", self.target_arch.as_str()),
            ("candidate_id", self.candidate_id.as_str()),
            ("strategy_name", self.strategy_name.as_str()),
        ] {
            if value.is_empty() {
                return Err(QuarantineReason::MissingMetadata(format!(
                    "{field} is empty"
                )));
            }
        }

        if self.sample_count == 0 {
            return Err(QuarantineReason::MissingMetadata(
                "sample_count is zero".to_string(),
            ));
        }

        if !self.mean_latency_us.is_finite() || self.mean_latency_us <= 0.0 {
            return Err(QuarantineReason::NonPositiveLatency);
        }

        if !self.speedup_factor.is_finite()
            || self.speedup_factor <= 0.0
            || self.speedup_factor > 250.0
        {
            return Err(QuarantineReason::ExtremeAnomalySpeedup(format!(
                "{:.2}x",
                self.speedup_factor
            )));
        }

        if !self.measurement_uncertainty.is_finite() || self.measurement_uncertainty < 0.0 {
            return Err(QuarantineReason::PoisonedData(
                "measurement_uncertainty must be finite and non-negative".to_string(),
            ));
        }

        // Check for verifier / semantic contradictions
        if self.correctness_passed {
            if let Some(fail) = &self.failure_reason {
                if matches!(
                    fail,
                    FailureReason::VerifierFailure | FailureReason::SemanticMismatch
                ) {
                    return Err(QuarantineReason::ContradictoryVerifierState(format!(
                        "correctness is marked passed but failure label is {fail:?}"
                    )));
                }
            }
        } else if self.failure_reason.is_none() {
            return Err(QuarantineReason::PoisonedData(
                "Failed candidate lacks failure_reason label".to_string(),
            ));
        }

        Ok(())
    }

    pub fn to_json_line(&self) -> String {
        let mut output = String::with_capacity(384);
        output.push('{');
        let mut first = true;

        push_json_string_field(
            &mut output,
            &mut first,
            "schema",
            &self.feature_schema_version,
        );
        push_json_string_field(&mut output, &mut first, "exp_id", &self.experiment_id);
        push_json_string_field(
            &mut output,
            &mut first,
            "cand_digest",
            &self.candidate_digest,
        );
        push_json_string_field(&mut output, &mut first, "digest", &self.program_digest);
        push_json_string_field(&mut output, &mut first, "workload", &self.workload_id);
        push_json_raw_field(
            &mut output,
            &mut first,
            "funcs",
            &self.features.total_functions.to_string(),
        );
        push_json_raw_field(
            &mut output,
            &mut first,
            "insts",
            &self.features.total_instructions.to_string(),
        );
        push_json_raw_field(
            &mut output,
            &mut first,
            "allocs",
            &self.features.total_allocations.to_string(),
        );
        push_json_raw_field(
            &mut output,
            &mut first,
            "loops",
            &self.features.loop_count.to_string(),
        );
        push_json_raw_field(
            &mut output,
            &mut first,
            "calls",
            &self.features.call_count.to_string(),
        );
        push_json_string_field(&mut output, &mut first, "os", &self.target_os);
        push_json_string_field(&mut output, &mut first, "arch", &self.target_arch);
        push_json_string_field(&mut output, &mut first, "cand", &self.candidate_id);
        push_json_string_field(&mut output, &mut first, "strat", &self.strategy_name);
        push_json_raw_field(
            &mut output,
            &mut first,
            "valid",
            if self.correctness_passed {
                "true"
            } else {
                "false"
            },
        );
        push_json_raw_field(
            &mut output,
            &mut first,
            "compile_ms",
            &self.compile_time_ms.to_string(),
        );
        push_json_f64_field(&mut output, &mut first, "latency_us", self.mean_latency_us);
        push_json_f64_field(&mut output, &mut first, "speedup", self.speedup_factor);
        push_json_raw_field(
            &mut output,
            &mut first,
            "size",
            &self.binary_size_bytes.to_string(),
        );
        push_json_raw_field(
            &mut output,
            &mut first,
            "samples",
            &self.sample_count.to_string(),
        );
        push_json_f64_field(
            &mut output,
            &mut first,
            "uncertainty",
            self.measurement_uncertainty,
        );
        push_json_raw_field(
            &mut output,
            &mut first,
            "pareto",
            if self.is_pareto_optimal {
                "true"
            } else {
                "false"
            },
        );
        match &self.failure_reason {
            Some(reason) => {
                push_json_string_field(&mut output, &mut first, "fail", reason.as_str())
            }
            None => push_json_raw_field(&mut output, &mut first, "fail", "null"),
        }

        output.push('}');
        output
    }

    pub fn from_json_line(line: &str) -> Option<Self> {
        let mut fields = parse_json_object(line, MAX_TRAINING_RECORD_LINE_BYTES, 1)?;

        let feature_schema_version = take_string(&mut fields, "schema")?;
        let experiment_id = take_string(&mut fields, "exp_id")?;
        let candidate_digest = take_string(&mut fields, "cand_digest")?;
        let program_digest = take_string(&mut fields, "digest")?;
        let workload_id = take_string(&mut fields, "workload")?;

        let total_functions = take_number(&mut fields, "funcs")?;
        let total_instructions = take_number(&mut fields, "insts")?;
        let total_allocations = take_number(&mut fields, "allocs")?;
        let loop_count = take_number(&mut fields, "loops")?;
        let call_count = take_number(&mut fields, "calls")?;

        let target_os = take_string(&mut fields, "os")?;
        let target_arch = take_string(&mut fields, "arch")?;
        let candidate_id = take_string(&mut fields, "cand")?;
        let strategy_name = take_string(&mut fields, "strat")?;
        let correctness_passed = take_bool(&mut fields, "valid")?;
        let compile_time_ms = take_number(&mut fields, "compile_ms")?;
        let mean_latency_us = take_finite_f64(&mut fields, "latency_us")?;
        let speedup_factor = take_finite_f64(&mut fields, "speedup")?;
        let binary_size_bytes = take_number(&mut fields, "size")?;
        let sample_count = take_number(&mut fields, "samples")?;
        let measurement_uncertainty = take_finite_f64(&mut fields, "uncertainty")?;
        let is_pareto_optimal = take_bool(&mut fields, "pareto")?;

        let failure_reason = match fields.remove("fail")? {
            JsonValue::Null => None,
            JsonValue::String(reason) => Some(FailureReason::from_str(&reason)),
            _ => return None,
        };

        if !fields.is_empty() {
            return None;
        }

        Some(Self {
            feature_schema_version,
            experiment_id,
            candidate_digest,
            program_digest,
            workload_id,
            features: ProgramFeatures {
                total_functions,
                total_instructions,
                total_allocations,
                loop_count,
                call_count,
            },
            target_os,
            target_arch,
            candidate_id,
            strategy_name,
            correctness_passed,
            compile_time_ms,
            mean_latency_us,
            speedup_factor,
            binary_size_bytes,
            sample_count,
            measurement_uncertainty,
            is_pareto_optimal,
            failure_reason,
        })
    }
}

/// Manages training and benchmark dataset ingestion, quarantining, and leakage-free splitting
#[derive(Debug, Default)]
pub struct OptimizationDataset {
    pub records: Vec<TrainingRecord>,
}

impl OptimizationDataset {
    pub fn new() -> Self {
        Self {
            records: Vec::new(),
        }
    }

    pub fn append(&mut self, record: TrainingRecord) {
        self.records.push(record);
    }

    pub fn append_to_file(&self, record: &TrainingRecord, path: &Path) -> Result<(), String> {
        self.append_batch_to_file(std::slice::from_ref(record), path)
    }

    /// Appends a group of complete JSONL records and syncs them before reporting success.
    /// A failed write is returned to the caller; any partial final line is ignored by the loader.
    pub fn append_batch_to_file(
        &self,
        records: &[TrainingRecord],
        path: &Path,
    ) -> Result<(), String> {
        if records.is_empty() {
            return Ok(());
        }

        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent).map_err(|e| {
                format!(
                    "Failed to create dataset directory {}: {}",
                    parent.display(),
                    e
                )
            })?;
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| format!("Failed to open dataset file {}: {}", path.display(), e))?;

        let mut batch = String::new();
        for record in records {
            batch.push_str(&record.to_json_line());
            batch.push('\n');
        }
        file.write_all(batch.as_bytes())
            .map_err(|e| format!("Failed to write to dataset {}: {}", path.display(), e))?;
        file.sync_data()
            .map_err(|e| format!("Failed to sync dataset {}: {}", path.display(), e))
    }

    pub fn load_from_file(path: &Path) -> Result<Self, String> {
        const MAX_DATASET_FILE_BYTES: usize = 64 * 1024 * 1024;
        if !path.exists() {
            return Ok(Self::new());
        }
        let content = read_bounded_utf8_file(path, MAX_DATASET_FILE_BYTES, "dataset file")?;

        let mut records = Vec::new();
        for line in content.lines() {
            if let Some(rec) = TrainingRecord::from_json_line(line) {
                records.push(rec);
            }
        }
        Ok(Self { records })
    }

    /// Loads records from a JSONL file and retains only entries that pass schema and domain validation.
    pub fn load_validated_from_file(path: &Path) -> Result<Self, String> {
        let mut dataset = Self::load_from_file(path)?;
        dataset.records.retain(|record| record.validate().is_ok());
        Ok(dataset)
    }

    /// Loads records strictly for security-critical approval evidence: fails closed on any
    /// malformed JSONL line or invalid record rather than silently skipping tampered entries.
    pub fn load_validated_strict_from_file(path: &Path) -> Result<Self, String> {
        const MAX_DATASET_FILE_BYTES: usize = 64 * 1024 * 1024;
        if !path.exists() {
            return Ok(Self::new());
        }
        let content = read_bounded_utf8_file(path, MAX_DATASET_FILE_BYTES, "dataset file")?;
        let mut records = Vec::new();
        for (idx, line) in content.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let rec = TrainingRecord::from_json_line(line).ok_or_else(|| {
                format!(
                    "Malformed dataset JSONL record at {}:{}",
                    path.display(),
                    idx + 1
                )
            })?;
            rec.validate().map_err(|reason| {
                format!(
                    "Invalid dataset record at {}:{}: {reason}",
                    path.display(),
                    idx + 1
                )
            })?;
            records.push(rec);
        }
        Ok(Self { records })
    }

    /// Ingests records with validation, immediately segregating invalid/poisoned records to quarantine (LEARN-002).
    pub fn ingest_with_quarantine_checked(
        &mut self,
        incoming: Vec<TrainingRecord>,
        quarantine_path: Option<&Path>,
        audit_log: &mut GovernanceAuditLog,
        audit_path: Option<&Path>,
    ) -> Result<(usize, usize), String> {
        let mut accepted = 0;
        let mut quarantined = 0;

        for record in incoming {
            match record.validate() {
                Ok(()) => {
                    self.records.push(record);
                    accepted += 1;
                }
                Err(reason) => {
                    quarantined += 1;
                    if let Some(qp) = quarantine_path {
                        ensure_parent_dir(qp, false)?;
                        let mut file = OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(qp)
                            .map_err(|e| {
                                format!("Failed to open quarantine file {}: {}", qp.display(), e)
                            })?;
                        let mut quarantine_line = String::new();
                        quarantine_line.push('{');
                        let mut first = true;
                        push_json_string_field(
                            &mut quarantine_line,
                            &mut first,
                            "reason",
                            &reason.to_string(),
                        );
                        push_json_raw_field(
                            &mut quarantine_line,
                            &mut first,
                            "record",
                            &record.to_json_line(),
                        );
                        quarantine_line.push_str("}\n");
                        file.write_all(quarantine_line.as_bytes()).map_err(|e| {
                            format!("Failed to write quarantine file {}: {}", qp.display(), e)
                        })?;
                        file.sync_data().map_err(|e| {
                            format!("Failed to sync quarantine file {}: {}", qp.display(), e)
                        })?;
                    }
                    audit_log.record(
                        GovernanceAuditEntry::new(
                            "quarantine",
                            "dataset_validator",
                            &record.candidate_digest,
                            &format!("Quarantined: {reason}"),
                        ),
                        audit_path,
                    )?;
                }
            }
        }

        audit_log.record(
            GovernanceAuditEntry::new(
                "ingest",
                "dataset_pipeline",
                &format!("batch_{}", accepted + quarantined),
                &format!("Ingested {accepted} accepted records, {quarantined} quarantined"),
            ),
            audit_path,
        )?;

        Ok((accepted, quarantined))
    }

    /// Ingests records with validation, segregating invalid/poisoned records to quarantine (LEARN-002).
    pub fn ingest_with_quarantine(
        &mut self,
        incoming: Vec<TrainingRecord>,
        quarantine_path: Option<&Path>,
        audit_log: &mut GovernanceAuditLog,
        audit_path: Option<&Path>,
    ) -> (usize, usize) {
        self.ingest_with_quarantine_checked(incoming, quarantine_path, audit_log, audit_path)
            .unwrap_or((0, 0))
    }

    /// Splits records into training and test sets strictly by connected `(workload_id, program_digest)`
    /// identity groups so neither workload nor program digest leaks across splits (LEARN-003).
    pub fn split_train_test(&self, test_ratio: f64) -> (OptimizationDataset, OptimizationDataset) {
        let n = self.records.len();
        if n == 0 {
            return (OptimizationDataset::new(), OptimizationDataset::new());
        }

        // Union-Find over record indices linking records that share workload_id OR program_digest.
        let mut parent: Vec<usize> = (0..n).collect();
        fn find(parent: &mut [usize], mut x: usize) -> usize {
            while parent[x] != x {
                parent[x] = parent[parent[x]];
                x = parent[x];
            }
            x
        }
        fn union(parent: &mut [usize], a: usize, b: usize) {
            let ra = find(parent, a);
            let rb = find(parent, b);
            if ra != rb {
                parent[rb] = ra;
            }
        }

        let mut by_workload: HashMap<&str, usize> = HashMap::new();
        let mut by_program: HashMap<&str, usize> = HashMap::new();
        for (idx, rec) in self.records.iter().enumerate() {
            if let Some(&prev) = by_workload.get(rec.workload_id.as_str()) {
                union(&mut parent, prev, idx);
            } else {
                by_workload.insert(rec.workload_id.as_str(), idx);
            }
            if let Some(&prev) = by_program.get(rec.program_digest.as_str()) {
                union(&mut parent, prev, idx);
            } else {
                by_program.insert(rec.program_digest.as_str(), idx);
            }
        }

        let mut grouped: HashMap<usize, Vec<usize>> = HashMap::new();
        for idx in 0..n {
            let root = find(&mut parent, idx);
            grouped.entry(root).or_default().push(idx);
        }

        // Assign each group a deterministic canonical sort key: min (workload_id, program_digest).
        let mut groups: Vec<(String, Vec<usize>)> = grouped
            .into_values()
            .map(|indices| {
                let key = indices
                    .iter()
                    .map(|&i| {
                        format!(
                            "{}\0{}",
                            self.records[i].workload_id, self.records[i].program_digest
                        )
                    })
                    .min()
                    .unwrap_or_default();
                (key, indices)
            })
            .collect();
        groups.sort_by(|a, b| a.0.cmp(&b.0));

        if groups.len() < 2 {
            // Cannot hold out an independent test group without leaking program/workload identity.
            return (
                OptimizationDataset {
                    records: self.records.clone(),
                },
                OptimizationDataset::new(),
            );
        }

        let ratio = if test_ratio.is_finite() {
            test_ratio.clamp(0.1, 0.9)
        } else {
            0.2
        };
        let test_count = ((groups.len() as f64 * ratio).round() as usize)
            .max(1)
            .min(groups.len() - 1);
        let split_idx = groups.len() - test_count;

        let mut train_records = Vec::new();
        let mut test_records = Vec::new();
        for (group_idx, (_, indices)) in groups.into_iter().enumerate() {
            let target = if group_idx >= split_idx {
                &mut test_records
            } else {
                &mut train_records
            };
            for rec_idx in indices {
                target.push(self.records[rec_idx].clone());
            }
        }

        (
            OptimizationDataset {
                records: train_records,
            },
            OptimizationDataset {
                records: test_records,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn sample_record() -> TrainingRecord {
        TrainingRecord {
            feature_schema_version: "1.0.0".to_string(),
            experiment_id: "exp_test_01".to_string(),
            candidate_digest: "cand_digest_99".to_string(),
            program_digest: "digest123".to_string(),
            workload_id: "workload_alpha".to_string(),
            features: ProgramFeatures {
                total_functions: 5,
                total_instructions: 120,
                total_allocations: 15,
                loop_count: 2,
                call_count: 8,
            },
            target_os: "macos".to_string(),
            target_arch: "x86_64".to_string(),
            candidate_id: "cand_1".to_string(),
            strategy_name: "EscapePromoted".to_string(),
            correctness_passed: true,
            compile_time_ms: 45,
            mean_latency_us: 123.45,
            speedup_factor: 1.25,
            binary_size_bytes: 40960,
            sample_count: 10,
            measurement_uncertainty: 0.015,
            is_pareto_optimal: true,
            failure_reason: None,
        }
    }

    #[test]
    fn test_training_record_roundtrip() {
        let rec = sample_record();

        assert!(rec.validate().is_ok());

        let json_line = rec.to_json_line();
        let parsed = TrainingRecord::from_json_line(&json_line).expect("failed to parse json line");
        assert_eq!(parsed, rec);
    }

    #[test]
    fn training_record_roundtrips_reserved_and_control_characters() {
        let mut all_controls = String::new();
        for byte in 0x00u8..=0x1f {
            all_controls.push(char::from(byte));
        }

        let mut rec = sample_record();
        rec.experiment_id = "exp\"quote\\slash\nline\rcarriage\ttab".to_string();
        rec.candidate_digest = format!("cand_{all_controls}_end");
        rec.program_digest = "prog\",\"valid\":true,\"fail\":null".to_string();
        rec.workload_id = "work\u{0008}\u{000c}🚀_escaped".to_string();
        rec.target_os = "mac\"os\\15".to_string();
        rec.target_arch = "x86_64\narm64".to_string();
        rec.candidate_id = "cand_{}[]\":,".to_string();
        rec.strategy_name = "Escape\\Promoted\"v2".to_string();
        rec.mean_latency_us = 123.456789123;
        rec.speedup_factor = 1.23456789;
        rec.measurement_uncertainty = 0.0123456789;
        rec.correctness_passed = false;
        rec.failure_reason = Some(FailureReason::Custom(format!(
            "bad\"reason\\with\ncontrols:{all_controls}"
        )));

        assert!(rec.validate().is_ok());
        let json_line = rec.to_json_line();
        assert!(!json_line.contains('\n') && !json_line.contains('\r'));
        let parsed = TrainingRecord::from_json_line(&json_line)
            .expect("escaped record with control characters should round-trip");
        assert_eq!(parsed, rec);

        // Distinguish JSON `null` from a literal `"null"` failure reason string.
        let mut literal_null_reason = sample_record();
        literal_null_reason.correctness_passed = false;
        literal_null_reason.failure_reason = Some(FailureReason::Custom("null".to_string()));
        let parsed_literal_null =
            TrainingRecord::from_json_line(&literal_null_reason.to_json_line())
                .expect("literal 'null' failure reason should round-trip");
        assert_eq!(parsed_literal_null, literal_null_reason);

        // Parser also accepts escaped keys and UTF-16 surrogate pairs.
        let escaped_line = rec
            .to_json_line()
            .replacen("\"schema\"", "\"\\u0073chema\"", 1)
            .replacen("🚀", "\\ud83d\\ude80", 1);
        assert_eq!(TrainingRecord::from_json_line(&escaped_line), Some(rec));
    }

    #[test]
    fn training_record_parser_rejects_malformed_and_invalid_json() {
        let base_json = sample_record().to_json_line();

        // Duplicate keys (literal and via escape sequence)
        let dup_key = base_json.replacen("{", "{\"schema\":\"1.0.0\",", 1);
        assert!(TrainingRecord::from_json_line(&dup_key).is_none());
        let escaped_dup_key = base_json.replacen("{", "{\"\\u0073chema\":\"1.0.0\",", 1);
        assert!(TrainingRecord::from_json_line(&escaped_dup_key).is_none());

        // Unexpected extra field
        let extra_field = base_json.replacen("}", ",\"extra\":1}", 1);
        assert!(TrainingRecord::from_json_line(&extra_field).is_none());

        // Missing any required field must reject rather than apply defaults
        let parsed_fields = parse_json_object(&base_json, MAX_TRAINING_RECORD_LINE_BYTES, 1)
            .expect("sample JSON should parse");
        let keys: Vec<String> = parsed_fields.keys().cloned().collect();
        assert_eq!(keys.len(), 23);
        for omitted_key in &keys {
            let mut partial = String::from("{");
            let mut first = true;
            for (k, v) in &parsed_fields {
                if k == omitted_key {
                    continue;
                }
                match v {
                    JsonValue::String(s) => push_json_string_field(&mut partial, &mut first, k, s),
                    JsonValue::Number(n) => push_json_raw_field(&mut partial, &mut first, k, n),
                    JsonValue::Bool(b) => push_json_raw_field(
                        &mut partial,
                        &mut first,
                        k,
                        if *b { "true" } else { "false" },
                    ),
                    JsonValue::Null => push_json_raw_field(&mut partial, &mut first, k, "null"),
                    JsonValue::Array(_) | JsonValue::Object(_) => unreachable!(),
                }
            }
            partial.push('}');
            assert!(
                TrainingRecord::from_json_line(&partial).is_none(),
                "omitting '{omitted_key}' should be rejected"
            );
        }

        // Wrong field types, non-finite numbers, malformed JSON, unescaped controls, trailing bytes
        let invalid_cases = [
            "".to_string(),
            "   ".to_string(),
            "[]".to_string(),
            "{}".to_string(),
            format!("{base_json} trailing"),
            format!("{base_json}{base_json}"),
            base_json.replacen('}', ",}", 1),
            base_json.replacen("\"1.0.0\"", "100", 1),
            base_json.replacen("\"1.0.0\"", "null", 1),
            base_json.replacen("\"funcs\":5", "\"funcs\":\"5\"", 1),
            base_json.replacen("\"funcs\":5", "\"funcs\":5.5", 1),
            base_json.replacen("\"funcs\":5", "\"funcs\":-1", 1),
            base_json.replacen("\"valid\":true", "\"valid\":\"true\"", 1),
            base_json.replacen("\"valid\":true", "\"valid\":1", 1),
            base_json.replacen("\"latency_us\":123.45", "\"latency_us\":\"123.45\"", 1),
            base_json.replacen("\"latency_us\":123.45", "\"latency_us\":null", 1),
            base_json.replacen("\"latency_us\":123.45", "\"latency_us\":1e500", 1),
            base_json.replacen("\"speedup\":1.25", "\"speedup\":NaN", 1),
            base_json.replacen("\"fail\":null", "\"fail\":123", 1),
            base_json.replacen("\"fail\":null", "\"fail\":true", 1),
            base_json.replacen("\"fail\":null", "\"fail\":[]", 1),
            base_json.replacen("\"fail\":null", "\"fail\":{}", 1),
            base_json.replacen("\"cand_1\"", "\"cand_\n1\"", 1),
            base_json.replacen("\"cand_1\"", "\"cand_\x00\"", 1),
            base_json.replacen("\"cand_1\"", "\"cand_\x1f\"", 1),
            base_json.replacen("\"cand_1\"", "\"cand_\\x41\"", 1),
            base_json.replacen("\"cand_1\"", "\"cand_\\u123g\"", 1),
            base_json.replacen("\"cand_1\"", "\"cand_\\ud800\"", 1),
            base_json.replacen("\"cand_1\"", "\"cand_\\udc00\"", 1),
            base_json.replacen("\"funcs\":5", "\"funcs\":05", 1),
            base_json.replacen("\"speedup\":1.25", "\"speedup\":1.", 1),
            base_json.replacen("\"speedup\":1.25", "\"speedup\":1e", 1),
            format!("{}a", " ".repeat(MAX_TRAINING_RECORD_LINE_BYTES)),
            format!(
                "{}{}",
                " ".repeat(MAX_TRAINING_RECORD_LINE_BYTES),
                base_json
            ),
        ];

        for invalid in &invalid_cases {
            assert!(
                TrainingRecord::from_json_line(invalid).is_none(),
                "expected rejection for invalid line: {invalid:?}"
            );
        }
    }

    #[test]
    fn quarantine_writer_escapes_reason_and_non_finite_records() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time should be after epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "syntra_quarantine_escape_{}_{}",
            std::process::id(),
            unique
        ));
        fs::create_dir_all(&root).expect("temp root should be created");
        let quarantine_path = root.join("quarantine.jsonl");

        let mut bad_schema = sample_record();
        bad_schema.feature_schema_version = "bad\"schema\n\\1".to_string();

        let mut nan_latency = sample_record();
        nan_latency.mean_latency_us = f64::NAN;
        nan_latency.speedup_factor = f64::INFINITY;

        let mut dataset = OptimizationDataset::new();
        let mut audit_log = GovernanceAuditLog::new();
        let (acc, quar) = dataset.ingest_with_quarantine(
            vec![bad_schema, nan_latency],
            Some(&quarantine_path),
            &mut audit_log,
            None,
        );
        assert_eq!(acc, 0);
        assert_eq!(quar, 2);

        let contents = fs::read_to_string(&quarantine_path).expect("quarantine log should exist");
        let lines: Vec<&str> = contents.lines().collect();
        assert_eq!(lines.len(), 2);

        for (line, expected_reason_prefix, expect_parsed_record) in [
            (lines[0], "Schema mismatch: bad\"schema\n\\1", true),
            (lines[1], "Non-positive latency measured", false),
        ] {
            let (reason_prefix, record_json) = line
                .split_once(",\"record\":")
                .expect("quarantine entry should contain reason and record");
            let reason_obj = parse_json_object(
                &format!("{reason_prefix}}}"),
                MAX_TRAINING_RECORD_LINE_BYTES,
                1,
            )
            .expect("quarantine reason should be valid escaped JSON");
            assert_eq!(
                reason_obj.get("reason"),
                Some(&JsonValue::String(expected_reason_prefix.to_string()))
            );
            let record_json = record_json
                .strip_suffix('}')
                .expect("quarantine entry should close outer object");
            let parsed_record_fields =
                parse_json_object(record_json, MAX_TRAINING_RECORD_LINE_BYTES, 1)
                    .expect("quarantined record should be valid JSON even with non-finite floats");
            if expect_parsed_record {
                assert!(TrainingRecord::from_json_line(record_json).is_some());
            } else {
                assert_eq!(
                    parsed_record_fields.get("latency_us"),
                    Some(&JsonValue::Null)
                );
                assert_eq!(parsed_record_fields.get("speedup"), Some(&JsonValue::Null));
                assert!(TrainingRecord::from_json_line(record_json).is_none());
            }
        }

        fs::remove_dir_all(root).expect("temp root should be cleaned up");
    }

    #[test]
    fn malformed_and_invalid_records_cannot_reach_model_training() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time should be after epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "syntra_dataset_training_gate_{}_{}",
            std::process::id(),
            unique
        ));
        fs::create_dir_all(&root).expect("temp root should be created");
        let path = root.join("training_records.jsonl");

        let valid_json = sample_record().to_json_line();
        let missing_exp_id = valid_json.replacen("\"exp_id\":\"exp_test_01\",", "", 1);
        let malformed_valid_bool = valid_json.replacen("\"valid\":true", "\"valid\":oops", 1);
        let wrong_type_speedup = valid_json.replacen("\"speedup\":1.25", "\"speedup\":\"fast\"", 1);
        let duplicate_key = valid_json.replacen("{", "{\"schema\":\"1.0.0\",", 1);
        let trailing_garbage = format!("{valid_json} garbage");

        let mut wrong_schema = sample_record();
        wrong_schema.feature_schema_version = "0.9.0".to_string();
        let mut anomalous_speedup = sample_record();
        anomalous_speedup.speedup_factor = 999.0;
        let mut empty_metadata = sample_record();
        empty_metadata.experiment_id.clear();

        let content = [
            "{broken json",
            &missing_exp_id,
            &malformed_valid_bool,
            &wrong_type_speedup,
            &duplicate_key,
            &trailing_garbage,
            &wrong_schema.to_json_line(),
            &anomalous_speedup.to_json_line(),
            &empty_metadata.to_json_line(),
        ]
        .join("\n");
        fs::write(&path, format!("{content}\n")).expect("dataset should be written");

        let raw_loaded =
            OptimizationDataset::load_from_file(&path).expect("raw dataset load should succeed");
        assert_eq!(
            raw_loaded.records.len(),
            3,
            "only syntactically valid JSON records should parse"
        );
        assert!(
            crate::registry::ModelPredictor::train_from_dataset(&raw_loaded).is_none(),
            "poisoned/schema-invalid records must never train a model"
        );

        let validated = OptimizationDataset::load_validated_from_file(&path)
            .expect("validated dataset load should succeed");
        assert!(
            validated.records.is_empty(),
            "schema-invalid and poisoned records must be excluded"
        );
        assert!(crate::registry::ModelPredictor::train_from_dataset(&validated).is_none());

        // Appending one valid record yields exactly that record on validated load and training.
        fs::write(&path, format!("{content}\n{valid_json}\n"))
            .expect("dataset with valid record should be written");
        let validated_with_one = OptimizationDataset::load_validated_from_file(&path)
            .expect("validated dataset load should succeed");
        assert_eq!(validated_with_one.records, vec![sample_record()]);
        let trained = crate::registry::ModelPredictor::train_from_dataset(&validated_with_one)
            .expect("single valid record should train candidate model");
        assert_eq!(trained.metadata.version, "1.1.1-empirical");

        fs::remove_dir_all(root).expect("temp root should be cleaned up");
    }

    #[test]
    fn dataset_append_batch_reports_storage_errors() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time should be after epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "syntra_dataset_error_{}_{}",
            std::process::id(),
            unique
        ));
        fs::create_dir_all(&root).expect("temp root should be created");

        let blocker = root.join("file-not-directory");
        fs::write(&blocker, b"blocker").expect("blocker file should be written");
        let nested_path = blocker.join("training_records.jsonl");
        let error = OptimizationDataset::new()
            .append_to_file(&sample_record(), &nested_path)
            .expect_err("parent-directory creation failure should be returned");
        assert!(error.contains("Failed to create dataset directory"));

        let directory_target = root.join("is-a-directory.jsonl");
        fs::create_dir(&directory_target).expect("directory target should be created");
        let error = OptimizationDataset::new()
            .append_to_file(&sample_record(), &directory_target)
            .expect_err("open failure should be returned");
        assert!(error.contains("Failed to open dataset file"));

        fs::remove_dir_all(root).expect("temp root should be cleaned up");
    }

    #[test]
    fn dataset_append_batch_writes_complete_records_and_syncs() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time should be after epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "syntra_dataset_batch_{}_{}",
            std::process::id(),
            unique
        ));
        fs::create_dir_all(&root).expect("temp root should be created");
        let path = root.join("nested").join("training_records.jsonl");
        let dataset = OptimizationDataset::new();
        dataset
            .append_batch_to_file(&[sample_record(), sample_record()], &path)
            .expect("batch persistence should succeed");

        let loaded = OptimizationDataset::load_from_file(&path).expect("records should load");
        assert_eq!(loaded.records.len(), 2);
        fs::remove_dir_all(root).expect("temp root should be cleaned up");
    }

    #[test]
    fn test_poison_data_quarantine() {
        let mut audit_log = GovernanceAuditLog::new();
        let mut dataset = OptimizationDataset::new();

        let valid_rec = TrainingRecord {
            feature_schema_version: "1.0.0".to_string(),
            experiment_id: "exp_01".to_string(),
            candidate_digest: "cd_01".to_string(),
            program_digest: "prog_01".to_string(),
            workload_id: "w_01".to_string(),
            features: ProgramFeatures {
                total_functions: 1,
                total_instructions: 10,
                total_allocations: 0,
                loop_count: 0,
                call_count: 0,
            },
            target_os: "macos".to_string(),
            target_arch: "x86_64".to_string(),
            candidate_id: "c1".to_string(),
            strategy_name: "ConstFold".to_string(),
            correctness_passed: true,
            compile_time_ms: 10,
            mean_latency_us: 50.0,
            speedup_factor: 1.05,
            binary_size_bytes: 1000,
            sample_count: 5,
            measurement_uncertainty: 0.01,
            is_pareto_optimal: true,
            failure_reason: None,
        };

        let mut poisoned_rec = valid_rec.clone();
        poisoned_rec.speedup_factor = 999.0; // Extreme anomaly

        let mut contradictory_rec = valid_rec.clone();
        contradictory_rec.correctness_passed = true;
        contradictory_rec.failure_reason = Some(FailureReason::VerifierFailure); // Contradiction

        let (acc, quar) = dataset.ingest_with_quarantine(
            vec![valid_rec, poisoned_rec, contradictory_rec],
            None,
            &mut audit_log,
            None,
        );

        assert_eq!(acc, 1);
        assert_eq!(quar, 2);
        assert_eq!(dataset.records.len(), 1);
    }

    #[test]
    fn test_leakage_free_split() {
        let mut dataset = OptimizationDataset::new();
        for i in 0..10 {
            let workload = format!("workload_{}", i / 2); // 5 distinct workloads
            dataset.append(TrainingRecord {
                feature_schema_version: "1.0.0".to_string(),
                experiment_id: format!("exp_{i}"),
                candidate_digest: format!("cd_{i}"),
                program_digest: format!("prog_{i}"),
                workload_id: workload,
                features: ProgramFeatures {
                    total_functions: 1,
                    total_instructions: 10,
                    total_allocations: 0,
                    loop_count: 0,
                    call_count: 0,
                },
                target_os: "macos".to_string(),
                target_arch: "x86_64".to_string(),
                candidate_id: format!("c_{i}"),
                strategy_name: "ConstFold".to_string(),
                correctness_passed: true,
                compile_time_ms: 10,
                mean_latency_us: 50.0,
                speedup_factor: 1.05,
                binary_size_bytes: 1000,
                sample_count: 5,
                measurement_uncertainty: 0.01,
                is_pareto_optimal: true,
                failure_reason: None,
            });
        }

        let (train, test) = dataset.split_train_test(0.3);
        let train_workloads: HashSet<_> = train.records.iter().map(|r| &r.workload_id).collect();
        let test_workloads: HashSet<_> = test.records.iter().map(|r| &r.workload_id).collect();

        // Strict zero-intersection guarantee
        for tw in test_workloads {
            assert!(
                !train_workloads.contains(tw),
                "Leakage detected: {tw} exists in both train and test!"
            );
        }
    }

    #[test]
    fn privacy_identifier_uses_keyed_hmac_sha256_and_manages_key_lifecycle() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time should be after epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "syntra_privacy_key_{}_{}",
            std::process::id(),
            unique
        ));
        fs::create_dir_all(&root).expect("temp root should be created");
        let key_path = root.join("privacy").join("privacy.key");

        // Deterministic fixed-key vector (HMAC-SHA256([0x42; 32], b"SyntraPrivacyId\0v1/Users/alice/secret.syn"))
        let fixed_key = [0x42u8; PRIVACY_KEY_BYTES];
        let digest_a = keyed_privacy_identifier(&fixed_key, "/Users/alice/secret.syn");
        assert_eq!(digest_a.len(), 64);
        assert_eq!(
            digest_a,
            "cc83bc715e474e11c4cea81653ceb515a64f923fab887246ff1533d592a15eaa"
        );
        let other_key = [0x43u8; PRIVACY_KEY_BYTES];
        assert_ne!(
            digest_a,
            keyed_privacy_identifier(&other_key, "/Users/alice/secret.syn")
        );

        // Key creation, reload stability, permissions (0o600 on Unix), and rotation
        let loaded_key =
            load_or_create_privacy_key(&key_path).expect("privacy key should be created");
        assert_eq!(
            load_or_create_privacy_key(&key_path).expect("privacy key should reload identically"),
            loaded_key
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&key_path)
                .expect("key metadata should exist")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        let raw_path = "/Users/alice/private_repo/token_signing_service.syn";
        let raw_symbol = "token_signing_service";
        let pseudo_before = privacy_safe_identifier_with_key_path(raw_path, &key_path)
            .expect("pseudonymization should succeed");
        assert_eq!(pseudo_before.len(), 64);
        assert!(!pseudo_before.contains("alice"));
        assert!(!pseudo_before.contains(raw_symbol));

        // Data-flow test: stored JSONL record contains only pseudonyms and no raw path/symbol text.
        let mut rec = sample_record();
        rec.program_digest = pseudo_before.clone();
        rec.workload_id = pseudo_before.clone();
        let dataset_path = root.join("training_records.jsonl");
        OptimizationDataset::new()
            .append_to_file(&rec, &dataset_path)
            .expect("record should persist");
        let stored = fs::read_to_string(&dataset_path).expect("dataset should be readable");
        assert!(!stored.contains("alice"));
        assert!(!stored.contains("private_repo"));
        assert!(!stored.contains(raw_symbol));
        assert!(stored.contains(&pseudo_before));

        // Rotating key invalidates old key and produces distinct pseudonyms.
        let rotated_key = rotate_privacy_key(&key_path).expect("key rotation should succeed");
        assert_ne!(rotated_key, loaded_key);
        let pseudo_after = privacy_safe_identifier_with_key_path(raw_path, &key_path)
            .expect("pseudonymization after rotation should succeed");
        assert_ne!(pseudo_after, pseudo_before);

        // Malformed or all-zero key files are rejected.
        fs::write(&key_path, "00".repeat(PRIVACY_KEY_BYTES)).expect("zero key should write");
        assert!(load_or_create_privacy_key(&key_path).is_err());
        fs::write(&key_path, "not-valid-hex").expect("bad key should write");
        assert!(load_or_create_privacy_key(&key_path).is_err());

        fs::remove_dir_all(root).expect("temp root should be cleaned up");
    }
}
