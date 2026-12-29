//! Multi-author cryptographic trust keyring, TUF-lite root-signed sparse index
//! attestation (`index.json.sig`), signer continuity pinning, and key revocation (`syn trust`).
//!
//! Fail-closed trust resolution precedence for a package release:
//! 1. Revocation check (`revoked_signers` in local/project trust store OR root-attested registry index sig) -> ALWAYS REJECT.
//! 2. Explicit CLI `--expected-signer <hex>` (or `SYNTRA_REGISTRY_SIGNER`).
//! 3. `Package.lock` v2 signer continuity pin (prevents silent key-swap attacks unless rotated via `syn trust rotate`).
//! 4. Project `.syntra/trust.toml` -> User `~/.syntra/trust.toml` (`[packages]`, then `[scopes]`).
//! 5. TUF-lite Registry Root-Attested First Install (`<pkg>/index.json.sig` verified against configured registry `root_keys`,
//!    non-expired, SHA-256 matching `index.json`, and matching the attested release `signer_public_key`) — disabled under `--strict-trust`.
//! 6. Explicit `--allow-untrusted-signer` (local dev only; disabled under `--strict-trust`).
//! 7. Fail closed.

use crate::lsp::{JsonParser, JsonValue};
use crate::package::{atomic_write_file, hash_bytes_sha256, package_scope};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_INDEX_SIG_TTL_MS: u64 = 30 * 24 * 60 * 60 * 1000; // 30 days

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustSettings {
    #[serde(default)]
    pub strict: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistryTrustEntry {
    #[serde(default)]
    pub root_keys: Vec<String>,
}

/// Persistent trust policy stored in `.syntra/trust.toml` (project) or `~/.syntra/trust.toml` (user).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustStore {
    #[serde(default)]
    pub settings: TrustSettings,
    #[serde(default)]
    pub registries: BTreeMap<String, RegistryTrustEntry>,
    #[serde(default)]
    pub scopes: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub packages: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub revoked_signers: Vec<String>,
    /// Explicit package key rotations (`pkg -> new_pub_hex`) authorized via `syn trust rotate`.
    #[serde(default)]
    pub rotations: BTreeMap<String, String>,
}

pub fn validate_ed25519_pub_hex(raw: &str, label: &str) -> Result<String, String> {
    let trimmed = raw.trim().to_lowercase();
    syntra_provenance::ed25519::parse_fixed_hex::<32>(&trimmed, label)?;
    Ok(trimmed)
}

pub fn normalize_registry_key(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.trim_end_matches('/').to_string()
    } else {
        Path::new(trimmed)
            .canonicalize()
            .unwrap_or_else(|_| PathBuf::from(trimmed))
            .display()
            .to_string()
    }
}

pub fn user_trust_file_path() -> Result<PathBuf, String> {
    if let Ok(custom) = std::env::var("SYNTRA_TRUST_FILE") {
        if !custom.trim().is_empty() {
            return Ok(PathBuf::from(custom.trim()));
        }
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .map_err(|_| "Cannot locate home directory for ~/.syntra/trust.toml".to_string())?;
    Ok(PathBuf::from(home).join(".syntra").join("trust.toml"))
}

pub fn project_trust_file_path(manifest_dir: &Path) -> PathBuf {
    manifest_dir.join(".syntra").join("trust.toml")
}

impl TrustStore {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let mut store: Self =
            toml::from_str(raw).map_err(|e| format!("Invalid trust.toml schema: {e}"))?;
        // Normalize and validate all hex keys strictly
        for entry in store.registries.values_mut() {
            for k in &mut entry.root_keys {
                *k = validate_ed25519_pub_hex(k, "registry root_key")?;
            }
        }
        for keys in store.scopes.values_mut() {
            for k in keys {
                *k = validate_ed25519_pub_hex(k, "scope signer key")?;
            }
        }
        for keys in store.packages.values_mut() {
            for k in keys {
                *k = validate_ed25519_pub_hex(k, "package signer key")?;
            }
        }
        for k in &mut store.revoked_signers {
            *k = validate_ed25519_pub_hex(k, "revoked signer key")?;
        }
        for k in store.rotations.values_mut() {
            *k = validate_ed25519_pub_hex(k, "rotation signer key")?;
        }
        Ok(store)
    }

    pub fn load_if_exists(path: &Path) -> Result<Self, String> {
        if !path.is_file() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("Failed to read '{}': {e}", path.display()))?;
        Self::parse(&raw)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let rendered = self.to_toml_string();
        atomic_write_file(path, &rendered)
            .map_err(|e| format!("Failed to write '{}': {e}", path.display()))
    }

    pub fn to_toml_string(&self) -> String {
        fn esc(s: &str) -> String {
            format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
        }
        fn fmt_list(items: &[String]) -> String {
            let mut uniq: Vec<String> = items.to_vec();
            uniq.sort();
            uniq.dedup();
            let quoted: Vec<String> = uniq.iter().map(|s| esc(s)).collect();
            format!("[{}]", quoted.join(", "))
        }

        let mut out = String::from("# Syntra Cryptographic Trust Keyring\n");
        if !self.revoked_signers.is_empty() {
            out.push_str(&format!(
                "revoked_signers = {}\n\n",
                fmt_list(&self.revoked_signers)
            ));
        }
        out.push_str("[settings]\n");
        out.push_str(&format!("strict = {}\n\n", self.settings.strict));

        for (reg, entry) in &self.registries {
            if entry.root_keys.is_empty() {
                continue;
            }
            out.push_str(&format!("[registries.{}]\n", esc(reg)));
            out.push_str(&format!("root_keys = {}\n\n", fmt_list(&entry.root_keys)));
        }

        if !self.scopes.is_empty() {
            out.push_str("[scopes]\n");
            for (scope, keys) in &self.scopes {
                if !keys.is_empty() {
                    out.push_str(&format!("{} = {}\n", esc(scope), fmt_list(keys)));
                }
            }
            out.push('\n');
        }

        if !self.packages.is_empty() {
            out.push_str("[packages]\n");
            for (pkg, keys) in &self.packages {
                if !keys.is_empty() {
                    out.push_str(&format!("{} = {}\n", esc(pkg), fmt_list(keys)));
                }
            }
            out.push('\n');
        }

        if !self.rotations.is_empty() {
            out.push_str("[rotations]\n");
            for (pkg, key) in &self.rotations {
                out.push_str(&format!("{} = {}\n", esc(pkg), esc(key)));
            }
            out.push('\n');
        }
        out
    }

    pub fn add_registry_root_key(&mut self, registry: &str, pub_hex: &str) -> Result<(), String> {
        let key = validate_ed25519_pub_hex(pub_hex, "root_key")?;
        let norm = normalize_registry_key(registry);
        let entry = self.registries.entry(norm).or_default();
        if !entry.root_keys.contains(&key) {
            entry.root_keys.push(key);
        }
        Ok(())
    }

    pub fn add_target_key(&mut self, target: &str, pub_hex: &str) -> Result<(), String> {
        let key = validate_ed25519_pub_hex(pub_hex, "signer_key")?;
        if target.starts_with('@') && !target.contains('/') {
            let entry = self.scopes.entry(target.to_string()).or_default();
            if !entry.contains(&key) {
                entry.push(key);
            }
        } else {
            let entry = self.packages.entry(target.to_string()).or_default();
            if !entry.contains(&key) {
                entry.push(key);
            }
        }
        Ok(())
    }

    pub fn remove_target_key(&mut self, target: &str, pub_hex: &str) -> Result<bool, String> {
        let key = validate_ed25519_pub_hex(pub_hex, "signer_key")?;
        let mut removed = false;
        if target.starts_with('@') && !target.contains('/') {
            if let Some(list) = self.scopes.get_mut(target) {
                let before = list.len();
                list.retain(|k| k != &key);
                removed = list.len() != before;
                if list.is_empty() {
                    self.scopes.remove(target);
                }
            }
        } else {
            let norm_reg = normalize_registry_key(target);
            if let Some(entry) = self.registries.get_mut(&norm_reg) {
                let before = entry.root_keys.len();
                entry.root_keys.retain(|k| k != &key);
                removed = entry.root_keys.len() != before;
                if entry.root_keys.is_empty() {
                    self.registries.remove(&norm_reg);
                }
            } else if let Some(list) = self.packages.get_mut(target) {
                let before = list.len();
                list.retain(|k| k != &key);
                removed = list.len() != before;
                if list.is_empty() {
                    self.packages.remove(target);
                }
            }
        }
        Ok(removed)
    }

    pub fn rotate_package_key(&mut self, pkg: &str, new_pub_hex: &str) -> Result<(), String> {
        let key = validate_ed25519_pub_hex(new_pub_hex, "new_signer_key")?;
        self.packages.insert(pkg.to_string(), vec![key.clone()]);
        self.rotations.insert(pkg.to_string(), key);
        Ok(())
    }

    pub fn revoke_key(&mut self, pub_hex: &str) -> Result<(), String> {
        let key = validate_ed25519_pub_hex(pub_hex, "revoked_key")?;
        if !self.revoked_signers.contains(&key) {
            self.revoked_signers.push(key);
        }
        Ok(())
    }
}

/// TUF-lite root-signed attestation sidecar (`<pkg>/index.json.sig` or `index.json.sig`).
#[derive(Debug, Clone)]
pub struct IndexSignature {
    pub format_version: u32,
    pub target: String,
    pub index_sha256: String,
    pub timestamp_ms: u64,
    pub expires_at_ms: u64,
    pub revoked_signers: Vec<String>,
    pub root_public_key: String,
    pub signature: String,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl IndexSignature {
    pub fn signing_payload(&self) -> String {
        let mut s = format!(
            "syntra-index-sig-v1\ntarget={}\nindex_sha256={}\ntimestamp_ms={}\nexpires_at_ms={}\n",
            self.target, self.index_sha256, self.timestamp_ms, self.expires_at_ms
        );
        let mut rev = self.revoked_signers.clone();
        rev.sort();
        rev.dedup();
        for r in rev {
            s.push_str(&format!("revoked={r}\n"));
        }
        s
    }

    pub fn sign_index_bytes(
        target: &str,
        index_bytes: &[u8],
        revoked_signers: Vec<String>,
        root_seed_hex: &str,
        ttl_ms: Option<u64>,
    ) -> Result<Self, String> {
        let kp = syntra_provenance::ed25519::Ed25519KeyPair::from_seed_hex(root_seed_hex.trim())?;
        let ts = now_ms();
        let exp = ts.saturating_add(ttl_ms.unwrap_or(DEFAULT_INDEX_SIG_TTL_MS));
        let mut norm_rev = Vec::new();
        for r in revoked_signers {
            norm_rev.push(validate_ed25519_pub_hex(&r, "revoked_signer")?);
        }
        norm_rev.sort();
        norm_rev.dedup();

        let mut sig = Self {
            format_version: 1,
            target: target.to_string(),
            index_sha256: hash_bytes_sha256(index_bytes),
            timestamp_ms: ts,
            expires_at_ms: exp,
            revoked_signers: norm_rev,
            root_public_key: kp.public_key_hex(),
            signature: String::new(),
        };
        let raw_sig = kp.sign(sig.signing_payload().as_bytes());
        sig.signature = syntra_provenance::ed25519::to_hex_bytes(&raw_sig);
        Ok(sig)
    }

    pub fn verify_against(
        &self,
        expected_target: &str,
        index_bytes: &[u8],
        trusted_root_keys: &[String],
    ) -> Result<(), String> {
        if self.format_version != 1 {
            return Err(format!(
                "Unsupported index signature version: {}",
                self.format_version
            ));
        }
        if self.target != expected_target {
            return Err(format!(
                "Index signature target mismatch: signed for '{}', expected '{expected_target}'",
                self.target
            ));
        }
        let actual_sha = hash_bytes_sha256(index_bytes);
        if self.index_sha256.to_lowercase() != actual_sha {
            return Err(format!(
                "Index SHA-256 mismatch for '{expected_target}': index was tampered with or stale"
            ));
        }
        let current = now_ms();
        if current > self.expires_at_ms {
            return Err(format!(
                "Index signature for '{expected_target}' has EXPIRED (expires_at_ms={}, now={current}) — possible freeze/replay attack",
                self.expires_at_ms
            ));
        }
        let root_key_norm =
            validate_ed25519_pub_hex(&self.root_public_key, "index root_public_key")?;
        if !trusted_root_keys
            .iter()
            .any(|k| k.eq_ignore_ascii_case(&root_key_norm))
        {
            return Err(format!(
                "Registry index root key '{root_key_norm}' is not trusted in trust.toml"
            ));
        }
        let pk = syntra_provenance::ed25519::parse_fixed_hex::<32>(&root_key_norm, "root_key")?;
        let sig = syntra_provenance::ed25519::parse_fixed_hex::<64>(&self.signature, "signature")?;
        syntra_provenance::ed25519::verify_ed25519_signature(
            &pk,
            self.signing_payload().as_bytes(),
            &sig,
        )
    }

    pub fn to_json(&self) -> String {
        let mut root = HashMap::new();
        root.insert(
            "format_version".to_string(),
            JsonValue::Number(f64::from(self.format_version)),
        );
        root.insert("target".to_string(), JsonValue::String(self.target.clone()));
        root.insert(
            "index_sha256".to_string(),
            JsonValue::String(self.index_sha256.clone()),
        );
        root.insert(
            "timestamp_ms".to_string(),
            JsonValue::Number(self.timestamp_ms as f64),
        );
        root.insert(
            "expires_at_ms".to_string(),
            JsonValue::Number(self.expires_at_ms as f64),
        );
        root.insert(
            "revoked_signers".to_string(),
            JsonValue::Array(
                self.revoked_signers
                    .iter()
                    .map(|r| JsonValue::String(r.clone()))
                    .collect(),
            ),
        );
        root.insert(
            "root_public_key".to_string(),
            JsonValue::String(self.root_public_key.clone()),
        );
        root.insert(
            "signature".to_string(),
            JsonValue::String(self.signature.clone()),
        );
        JsonValue::Object(root).to_json_string()
    }

    pub fn from_json(raw: &str) -> Result<Self, String> {
        let parsed =
            JsonParser::parse(raw).map_err(|e| format!("Invalid index.json.sig JSON: {e}"))?;
        let obj = parsed
            .as_object()
            .ok_or_else(|| "index.json.sig root must be a JSON object".to_string())?;
        let req_str = |k: &str| -> Result<String, String> {
            obj.get(k)
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .ok_or_else(|| format!("index.json.sig missing '{k}'"))
        };
        let format_version = obj
            .get("format_version")
            .and_then(|v| v.as_i64())
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(1);
        let timestamp_ms = obj
            .get("timestamp_ms")
            .and_then(|v| v.as_i64())
            .and_then(|n| u64::try_from(n).ok())
            .ok_or_else(|| "index.json.sig missing 'timestamp_ms'".to_string())?;
        let expires_at_ms = obj
            .get("expires_at_ms")
            .and_then(|v| v.as_i64())
            .and_then(|n| u64::try_from(n).ok())
            .ok_or_else(|| "index.json.sig missing 'expires_at_ms'".to_string())?;
        let revoked_signers = obj
            .get("revoked_signers")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();

        Ok(Self {
            format_version,
            target: req_str("target")?,
            index_sha256: req_str("index_sha256")?,
            timestamp_ms,
            expires_at_ms,
            revoked_signers,
            root_public_key: req_str("root_public_key")?,
            signature: req_str("signature")?,
        })
    }
}

/// Combined trust evaluation context loaded from project `.syntra/trust.toml`,
/// user `~/.syntra/trust.toml`, CLI flags, and `Package.lock` v2 continuity pins.
#[derive(Debug, Clone, Default)]
pub struct LayeredTrustContext {
    pub project: TrustStore,
    pub user: TrustStore,
    pub strict_trust: bool,
    pub cli_expected_signer: Option<String>,
    pub allow_untrusted_signer: bool,
    pub locked_signers: HashMap<String, String>,
    pub registry_revoked_signers: BTreeSet<String>,
}

impl LayeredTrustContext {
    pub fn load(
        manifest_dir: &Path,
        cli_expected_signer: Option<String>,
        allow_untrusted_signer: bool,
        strict_trust_cli: bool,
        locked_signers: HashMap<String, String>,
    ) -> Result<Self, String> {
        let project = TrustStore::load_if_exists(&project_trust_file_path(manifest_dir))?;
        let user = match user_trust_file_path() {
            Ok(p) => TrustStore::load_if_exists(&p)?,
            Err(_) => TrustStore::default(),
        };
        let strict_trust = strict_trust_cli || project.settings.strict || user.settings.strict;
        let cli_norm = match cli_expected_signer
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(k) => Some(validate_ed25519_pub_hex(k, "expected_signer")?),
            None => None,
        };
        Ok(Self {
            project,
            user,
            strict_trust,
            cli_expected_signer: cli_norm,
            allow_untrusted_signer,
            locked_signers,
            registry_revoked_signers: BTreeSet::new(),
        })
    }

    pub fn trusted_root_keys_for_registry(&self, registry_display: &str) -> Vec<String> {
        let norm = normalize_registry_key(registry_display);
        let mut keys = Vec::new();
        for store in [&self.project, &self.user] {
            if let Some(e) = store.registries.get(&norm) {
                for k in &e.root_keys {
                    if !keys.contains(k) {
                        keys.push(k.clone());
                    }
                }
            }
            if let Some(e) = store.registries.get(registry_display) {
                for k in &e.root_keys {
                    if !keys.contains(k) {
                        keys.push(k.clone());
                    }
                }
            }
        }
        keys
    }

    pub fn is_signer_revoked(&self, signer_hex: &str) -> bool {
        let norm = signer_hex.trim().to_lowercase();
        self.project
            .revoked_signers
            .iter()
            .any(|k| k.eq_ignore_ascii_case(&norm))
            || self
                .user
                .revoked_signers
                .iter()
                .any(|k| k.eq_ignore_ascii_case(&norm))
            || self.registry_revoked_signers.contains(&norm)
    }

    /// Evaluates the full layered trust policy for `pkg_name` given the candidate release's
    /// `actual_signer_hex` and optional TUF-lite root-attested signer key from verified `index.json`.
    /// Returns `Ok(expected_signer_opt)` to pass to `PackageReleaseManifest::verify_with_policy`
    /// (with `allow_untrusted_signer = false` unless explicitly permitted by dev policy).
    pub fn authorize_release_signer(
        &self,
        pkg_name: &str,
        actual_signer_hex: &str,
        root_attested_signer: Option<&str>,
    ) -> Result<(Option<String>, bool), String> {
        let actual = validate_ed25519_pub_hex(actual_signer_hex, "signer_public_key")?;

        // 1. Revocation ALWAYS wins (fail closed)
        if self.is_signer_revoked(&actual) {
            return Err(format!(
                "Security Error: Signer '{actual}' for package '{pkg_name}' has been REVOKED!"
            ));
        }

        // 2. Explicit CLI --expected-signer
        if let Some(ref cli_key) = self.cli_expected_signer {
            if cli_key != &actual {
                return Err(format!(
                    "Untrusted package signer '{actual}' for '{pkg_name}' (expected CLI signer '{cli_key}')"
                ));
            }
            return Ok((Some(cli_key.clone()), false));
        }

        // 3. Lockfile v2 signer continuity pin (stops silent key-swap attacks!)
        if let Some(locked_key) = self.locked_signers.get(pkg_name) {
            // Check if user/project explicitly rotated this package via `syn trust rotate`
            let rotation_override = self
                .project
                .rotations
                .get(pkg_name)
                .or_else(|| self.user.rotations.get(pkg_name));
            if let Some(rot_key) = rotation_override {
                if rot_key == &actual {
                    return Ok((Some(rot_key.clone()), false));
                }
                return Err(format!(
                    "Signer key '{actual}' for '{pkg_name}' does not match rotated key '{rot_key}'"
                ));
            }
            if !locked_key.eq_ignore_ascii_case(&actual) {
                return Err(format!(
                    "Security Error: Signer continuity violation for '{pkg_name}'! Package.lock pins '{locked_key}', but release is signed by '{actual}'. If this key rotation is legitimate, run `syn trust rotate {pkg_name} {actual}`."
                ));
            }
            return Ok((Some(locked_key.to_lowercase()), false));
        }

        // 4. Project `.syntra/trust.toml` -> User `~/.syntra/trust.toml` (`[packages]` then `[scopes]`)
        let scope = package_scope(pkg_name);
        let mut pinned_allowed: Vec<String> = Vec::new();
        for store in [&self.project, &self.user] {
            if let Some(keys) = store.packages.get(pkg_name) {
                pinned_allowed.extend(keys.iter().cloned());
            }
        }
        if pinned_allowed.is_empty() {
            if let Some(sc) = scope {
                for store in [&self.project, &self.user] {
                    if let Some(keys) = store.scopes.get(sc) {
                        pinned_allowed.extend(keys.iter().cloned());
                    }
                }
            }
        }
        if !pinned_allowed.is_empty() {
            if pinned_allowed
                .iter()
                .any(|k| k.eq_ignore_ascii_case(&actual))
            {
                return Ok((Some(actual), false));
            }
            return Err(format!(
                "Untrusted signer '{actual}' for '{pkg_name}': not in configured trust.toml allowlist [{}]",
                pinned_allowed.join(", ")
            ));
        }

        // 5. TUF-lite Registry Root-Attested First Install (disabled in --strict-trust mode)
        if !self.strict_trust {
            if let Some(attested) = root_attested_signer {
                let attested_norm = validate_ed25519_pub_hex(attested, "root_attested_signer")?;
                if attested_norm == actual {
                    return Ok((Some(actual), false));
                }
                return Err(format!(
                    "Release signer '{actual}' for '{pkg_name}' does not match registry root-attested signer '{attested_norm}'"
                ));
            }
        } else if root_attested_signer.is_some() {
            return Err(format!(
                "Strict trust mode (--strict-trust): refusing unpinned first-install of '{pkg_name}' (signer '{actual}'). Pin it first with `syn trust add {pkg_name} {actual} --project`."
            ));
        }

        // 6. Explicit local-dev bypass (never allowed in --strict-trust mode)
        if self.allow_untrusted_signer && !self.strict_trust {
            return Ok((None, true));
        }

        // 7. Fail closed
        Err(format!(
            "Refusing to trust unpinned signer '{actual}' for '{pkg_name}'. Pin it via `syn trust add {pkg_name} {actual}`, configure a registry root key via `syn trust add --registry <url> <root_pub_hex>`, or pass `--expected-signer {actual}`."
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trust_store_roundtrip_and_layered_precedence() {
        let kp_a = syntra_provenance::ed25519::Ed25519KeyPair::from_seed([1u8; 32]);
        let kp_b = syntra_provenance::ed25519::Ed25519KeyPair::from_seed([2u8; 32]);
        let kp_root = syntra_provenance::ed25519::Ed25519KeyPair::from_seed([9u8; 32]);

        let mut store = TrustStore::default();
        store
            .add_registry_root_key("https://reg.example.com/", &kp_root.public_key_hex())
            .unwrap();
        store
            .add_target_key("@acme", &kp_a.public_key_hex())
            .unwrap();
        store
            .add_target_key("kestrel", &kp_b.public_key_hex())
            .unwrap();

        let toml_str = store.to_toml_string();
        let parsed = TrustStore::parse(&toml_str).unwrap();
        assert_eq!(
            parsed.scopes.get("@acme").unwrap(),
            &vec![kp_a.public_key_hex()]
        );
        assert_eq!(
            parsed.packages.get("kestrel").unwrap(),
            &vec![kp_b.public_key_hex()]
        );

        // Continuity pin blocks attacker key swap even if root attested attacker key!
        let mut ctx = LayeredTrustContext {
            project: parsed,
            ..Default::default()
        };
        ctx.locked_signers
            .insert("kestrel".to_string(), kp_b.public_key_hex());
        let swap_err = ctx
            .authorize_release_signer(
                "kestrel",
                &kp_a.public_key_hex(),
                Some(&kp_a.public_key_hex()),
            )
            .unwrap_err();
        assert!(swap_err.contains("Signer continuity violation"));

        // Explicit rotation authorizes the new key cleanly
        ctx.project
            .rotate_package_key("kestrel", &kp_a.public_key_hex())
            .unwrap();
        assert!(ctx
            .authorize_release_signer("kestrel", &kp_a.public_key_hex(), None)
            .is_ok());

        // Revocation ALWAYS overrides everything
        ctx.project.revoke_key(&kp_a.public_key_hex()).unwrap();
        let rev_err = ctx
            .authorize_release_signer("kestrel", &kp_a.public_key_hex(), None)
            .unwrap_err();
        assert!(rev_err.contains("REVOKED"));
    }

    #[test]
    fn tuf_lite_index_signature_detects_tamper_and_expiry() {
        let seed_hex = "33".repeat(32);
        let kp = syntra_provenance::ed25519::Ed25519KeyPair::from_seed_hex(&seed_hex).unwrap();
        let index_bytes = br#"{"name":"demo","versions":[]}"#;

        let sig = IndexSignature::sign_index_bytes(
            "packages/demo/index.json",
            index_bytes,
            vec![],
            &seed_hex,
            Some(60_000),
        )
        .unwrap();
        let json = sig.to_json();
        let parsed = IndexSignature::from_json(&json).unwrap();

        assert!(parsed
            .verify_against(
                "packages/demo/index.json",
                index_bytes,
                &[kp.public_key_hex()]
            )
            .is_ok());
        // Tampered index bytes rejected
        assert!(parsed
            .verify_against("packages/demo/index.json", b"{}", &[kp.public_key_hex()])
            .is_err());
        // Expired signature rejected (anti-freeze attack)
        let mut expired = parsed.clone();
        expired.expires_at_ms = 1;
        let raw_sig = kp.sign(expired.signing_payload().as_bytes());
        expired.signature = syntra_provenance::ed25519::to_hex_bytes(&raw_sig);
        let exp_err = expired
            .verify_against(
                "packages/demo/index.json",
                index_bytes,
                &[kp.public_key_hex()],
            )
            .unwrap_err();
        assert!(exp_err.contains("EXPIRED"));
    }
}
