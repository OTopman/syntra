//! Syntra Package Registry client, SemVer resolver, credential store, and built-in HTTP/HTTPS
//! sparse registry server + web portal (`syn registry serve`).
//!
//! Supports both static local registry directories and remote HTTP/HTTPS registries with:
//! - SemVer 2.0 parsing and range resolution (`^`, `~`, `>=`, `>`, `<=`, `<`, `=`, `*`, `latest`)
//! - Ed25519 cryptographic release verification + SHA-256 archive & directory-tree verification
//! - Immutable published releases (`409 Conflict` on overwrite) and version yanking (`syn yank`)
//! - Built-in zero-dependency HTTP/1.1 + native TLS 1.2+ transport (`syntra_runtime::tls`)

use crate::lsp::{JsonParser, JsonValue};
use crate::package::{
    atomic_write_bytes, atomic_write_file, build_signed_package_release, cache_verified_release,
    extract_and_install_verified_package, hash_bytes_sha256, load_cached_verified_release,
    package_archive_file_name, package_rel_path, validate_package_name, validate_package_version,
    PackageReleaseManifest, RegistryDepSpec,
};
use crate::registry_auth::{
    AuthPrincipal, RegistryAuthStore, OWNERS_META_KEY, REVOKED_META_KEY, TOKENS_META_KEY,
    USERS_META_KEY,
};
use crate::registry_s3::{LocalFsStorage, S3Config, S3Storage, StorageBackend};
use std::cmp::Ordering;
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering as AtomicOrdering};
use std::sync::{mpsc, Arc, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_HTTP_HEADER_BYTES: usize = 64 * 1024;
const MAX_HTTP_BODY_BYTES: usize = 64 * 1024 * 1024;
const HTTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const HTTP_HEADER_TIMEOUT: Duration = Duration::from_secs(10);
const HTTP_IO_TIMEOUT: Duration = Duration::from_secs(30);
const AUDIT_LOG_KEY: &str = "_meta/audit.jsonl";

// ============================================================================
// 1. SemVer 2.0 & Version Requirement Resolution
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Option<String>,
    pub raw: String,
}

impl SemVer {
    pub fn parse(input: &str) -> Result<Self, String> {
        let trimmed = input.trim();
        let no_build = trimmed.split('+').next().unwrap_or(trimmed);
        let (core, pre) = match no_build.split_once('-') {
            Some((c, p)) if !p.is_empty() => (c, Some(p.to_string())),
            Some(_) => return Err(format!("Invalid SemVer prerelease in '{input}'")),
            None => (no_build, None),
        };
        let parts: Vec<&str> = core.split('.').collect();
        if parts.len() != 3 {
            return Err(format!(
                "Invalid SemVer '{input}': expected MAJOR.MINOR.PATCH"
            ));
        }
        let major = parts[0]
            .parse::<u64>()
            .map_err(|_| format!("Invalid SemVer major in '{input}'"))?;
        let minor = parts[1]
            .parse::<u64>()
            .map_err(|_| format!("Invalid SemVer minor in '{input}'"))?;
        let patch = parts[2]
            .parse::<u64>()
            .map_err(|_| format!("Invalid SemVer patch in '{input}'"))?;
        Ok(Self {
            major,
            minor,
            patch,
            pre,
            raw: trimmed.to_string(),
        })
    }

    pub fn is_prerelease(&self) -> bool {
        self.pre.is_some()
    }
}

fn cmp_prerelease(a: &str, b: &str) -> Ordering {
    let mut ai = a.split('.');
    let mut bi = b.split('.');
    loop {
        match (ai.next(), bi.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let ord = match (x.parse::<u64>(), y.parse::<u64>()) {
                    (Ok(xn), Ok(yn)) => xn.cmp(&yn),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => x.cmp(y),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (Some(a), Some(b)) => cmp_prerelease(a, b),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Clone)]
enum VersionComp {
    Exact(SemVer),
    ExactRaw(String),
    Caret(SemVer),
    Tilde(SemVer),
    Ge(SemVer),
    Gt(SemVer),
    Le(SemVer),
    Lt(SemVer),
    Wildcard,
    WildcardMajor(u64),
    WildcardMinor(u64, u64),
}

impl VersionComp {
    fn matches(&self, v: &SemVer) -> bool {
        match self {
            Self::Exact(target) => v.cmp(target) == Ordering::Equal,
            Self::ExactRaw(raw) => v.raw == *raw,
            Self::Caret(base) => {
                if v < base {
                    return false;
                }
                if v.is_prerelease() && !base.is_prerelease() {
                    return false;
                }
                if base.major > 0 {
                    v.major == base.major
                } else if base.minor > 0 {
                    v.major == 0 && v.minor == base.minor
                } else {
                    v.major == 0 && v.minor == 0 && v.patch == base.patch
                }
            }
            Self::Tilde(base) => {
                if v < base {
                    return false;
                }
                if v.is_prerelease() && !base.is_prerelease() {
                    return false;
                }
                v.major == base.major && v.minor == base.minor
            }
            Self::Ge(base) => {
                if v.is_prerelease() && !base.is_prerelease() {
                    return false;
                }
                v >= base
            }
            Self::Gt(base) => {
                if v.is_prerelease() && !base.is_prerelease() {
                    return false;
                }
                v > base
            }
            Self::Le(base) => {
                if v.is_prerelease() && !base.is_prerelease() {
                    return false;
                }
                v <= base
            }
            Self::Lt(base) => {
                if v.is_prerelease() && !base.is_prerelease() {
                    return false;
                }
                v < base
            }
            Self::Wildcard => !v.is_prerelease(),
            Self::WildcardMajor(maj) => !v.is_prerelease() && v.major == *maj,
            Self::WildcardMinor(maj, min) => {
                !v.is_prerelease() && v.major == *maj && v.minor == *min
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct VersionReq {
    raw: String,
    comps: Vec<VersionComp>,
    is_exact: bool,
}

impl VersionReq {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.len() > 128 {
            return Err(format!("Invalid version requirement '{raw}'"));
        }
        if trimmed == "*" || trimmed.eq_ignore_ascii_case("latest") {
            return Ok(Self {
                raw: trimmed.to_string(),
                comps: vec![VersionComp::Wildcard],
                is_exact: false,
            });
        }

        let mut comps = Vec::new();
        let mut is_exact = true;
        for part in trimmed.split(',') {
            let p = part.trim();
            if p.is_empty() {
                return Err(format!("Empty comparator in version requirement '{raw}'"));
            }
            let comp = if let Some(rest) = p.strip_prefix(">=") {
                is_exact = false;
                VersionComp::Ge(SemVer::parse(rest)?)
            } else if let Some(rest) = p.strip_prefix("<=") {
                is_exact = false;
                VersionComp::Le(SemVer::parse(rest)?)
            } else if let Some(rest) = p.strip_prefix('>') {
                is_exact = false;
                VersionComp::Gt(SemVer::parse(rest)?)
            } else if let Some(rest) = p.strip_prefix('<') {
                is_exact = false;
                VersionComp::Lt(SemVer::parse(rest)?)
            } else if let Some(rest) = p.strip_prefix('^') {
                is_exact = false;
                VersionComp::Caret(SemVer::parse(rest)?)
            } else if let Some(rest) = p.strip_prefix('~') {
                is_exact = false;
                VersionComp::Tilde(SemVer::parse(rest)?)
            } else if let Some(rest) = p.strip_prefix('=') {
                VersionComp::Exact(SemVer::parse(rest)?)
            } else if p == "*" {
                is_exact = false;
                VersionComp::Wildcard
            } else if let Some(prefix) = p.strip_suffix(".*") {
                is_exact = false;
                if let Some((maj_s, min_s)) = prefix.split_once('.') {
                    let maj = maj_s
                        .parse::<u64>()
                        .map_err(|_| format!("Invalid wildcard version '{p}'"))?;
                    let min = min_s
                        .parse::<u64>()
                        .map_err(|_| format!("Invalid wildcard version '{p}'"))?;
                    VersionComp::WildcardMinor(maj, min)
                } else {
                    let maj = prefix
                        .parse::<u64>()
                        .map_err(|_| format!("Invalid wildcard version '{p}'"))?;
                    VersionComp::WildcardMajor(maj)
                }
            } else if let Ok(sv) = SemVer::parse(p) {
                VersionComp::Exact(sv)
            } else {
                validate_package_version(p)?;
                VersionComp::ExactRaw(p.to_string())
            };
            comps.push(comp);
        }
        if comps.len() > 1 {
            is_exact = false;
        }
        Ok(Self {
            raw: trimmed.to_string(),
            comps,
            is_exact,
        })
    }

    pub fn is_exact(&self) -> bool {
        self.is_exact
    }

    pub fn exact_version(&self) -> Option<&str> {
        if self.is_exact {
            Some(self.raw.strip_prefix('=').unwrap_or(&self.raw).trim())
        } else {
            None
        }
    }

    pub fn matches_str(&self, version: &str) -> bool {
        if let Ok(sv) = SemVer::parse(version) {
            return self.comps.iter().all(|c| c.matches(&sv));
        }
        if self.comps.len() == 1 {
            if let VersionComp::ExactRaw(ref r) = self.comps[0] {
                return r == version;
            }
        }
        false
    }

    /// Selects the highest matching non-yanked version. For exact pinned requirements,
    /// an exact match is still accepted even if yanked (matching lockfile reproducibility).
    pub fn select_best(&self, versions: &[(&str, bool)]) -> Option<String> {
        let mut parsed_candidates: Vec<(SemVer, String)> = Vec::new();
        let mut raw_exact: Option<String> = None;

        for &(ver_str, yanked) in versions {
            if yanked && !self.is_exact {
                continue;
            }
            if !self.matches_str(ver_str) {
                continue;
            }
            if let Ok(sv) = SemVer::parse(ver_str) {
                parsed_candidates.push((sv, ver_str.to_string()));
            } else if raw_exact.is_none() {
                raw_exact = Some(ver_str.to_string());
            }
        }

        parsed_candidates.sort_by(|a, b| b.0.cmp(&a.0));
        parsed_candidates
            .into_iter()
            .next()
            .map(|(_, s)| s)
            .or(raw_exact)
    }
}

// ============================================================================
// 2. Registry Index Data Models (Sparse Index + Global Catalog)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecurityAdvisory {
    pub id: String,
    pub severity: String,
    pub affected_req: String,
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone)]
pub struct PackageVersionIndexEntry {
    pub version: String,
    pub yanked: bool,
    pub archive_file: String,
    pub archive_sha256: String,
    pub tree_sha256: String,
    pub signer_public_key: String,
    pub published_at_ms: u64,
    pub dependencies: Vec<RegistryDepSpec>,
}

#[derive(Debug, Clone)]
pub struct PackageIndex {
    pub format_version: u32,
    pub name: String,
    pub description: String,
    pub versions: Vec<PackageVersionIndexEntry>,
    pub advisories: Vec<SecurityAdvisory>,
}

#[derive(Debug, Clone)]
pub struct GlobalCatalogEntry {
    pub name: String,
    pub latest: String,
    pub description: String,
    pub versions_count: usize,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone)]
pub struct GlobalCatalog {
    pub format_version: u32,
    pub packages: Vec<GlobalCatalogEntry>,
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl PackageIndex {
    pub fn to_json(&self) -> String {
        let mut root = HashMap::new();
        root.insert(
            "format_version".to_string(),
            JsonValue::Number(f64::from(self.format_version)),
        );
        root.insert("name".to_string(), JsonValue::String(self.name.clone()));
        root.insert(
            "description".to_string(),
            JsonValue::String(self.description.clone()),
        );
        let versions_arr = self
            .versions
            .iter()
            .map(|v| {
                let mut m = HashMap::new();
                m.insert("version".to_string(), JsonValue::String(v.version.clone()));
                m.insert("yanked".to_string(), JsonValue::Bool(v.yanked));
                m.insert(
                    "archive_file".to_string(),
                    JsonValue::String(v.archive_file.clone()),
                );
                m.insert(
                    "archive_sha256".to_string(),
                    JsonValue::String(v.archive_sha256.clone()),
                );
                m.insert(
                    "tree_sha256".to_string(),
                    JsonValue::String(v.tree_sha256.clone()),
                );
                m.insert(
                    "signer_public_key".to_string(),
                    JsonValue::String(v.signer_public_key.clone()),
                );
                m.insert(
                    "published_at_ms".to_string(),
                    JsonValue::Number(v.published_at_ms as f64),
                );
                if !v.dependencies.is_empty() {
                    let deps_arr = v
                        .dependencies
                        .iter()
                        .map(|d| {
                            let mut dm = HashMap::new();
                            dm.insert("name".to_string(), JsonValue::String(d.name.clone()));
                            dm.insert(
                                "version_req".to_string(),
                                JsonValue::String(d.version_req.clone()),
                            );
                            JsonValue::Object(dm)
                        })
                        .collect();
                    m.insert("dependencies".to_string(), JsonValue::Array(deps_arr));
                }
                JsonValue::Object(m)
            })
            .collect();
        root.insert("versions".to_string(), JsonValue::Array(versions_arr));
        if !self.advisories.is_empty() {
            let adv_arr = self
                .advisories
                .iter()
                .map(|a| {
                    let mut am = HashMap::new();
                    am.insert("id".to_string(), JsonValue::String(a.id.clone()));
                    am.insert(
                        "severity".to_string(),
                        JsonValue::String(a.severity.clone()),
                    );
                    am.insert(
                        "affected_req".to_string(),
                        JsonValue::String(a.affected_req.clone()),
                    );
                    am.insert("title".to_string(), JsonValue::String(a.title.clone()));
                    am.insert("url".to_string(), JsonValue::String(a.url.clone()));
                    JsonValue::Object(am)
                })
                .collect();
            root.insert("advisories".to_string(), JsonValue::Array(adv_arr));
        }
        JsonValue::Object(root).to_json_string()
    }

    pub fn from_json(raw: &str) -> Result<Self, String> {
        let parsed =
            JsonParser::parse(raw).map_err(|e| format!("Invalid package index JSON: {e}"))?;
        let obj = parsed
            .as_object()
            .ok_or_else(|| "Package index JSON root must be an object".to_string())?;
        let format_version = obj
            .get("format_version")
            .and_then(|v| v.as_i64())
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(1);
        let name = obj
            .get("name")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "Package index missing 'name'".to_string())?
            .to_string();
        let description = obj
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let mut versions = Vec::new();
        if let Some(arr) = obj.get("versions").and_then(|v| v.as_array()) {
            for item in arr {
                let Some(vo) = item.as_object() else {
                    continue;
                };
                let version = vo
                    .get("version")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                if version.is_empty() {
                    continue;
                }
                let yanked = vo
                    .get("yanked")
                    .and_then(|v| match v {
                        JsonValue::Bool(b) => Some(*b),
                        _ => None,
                    })
                    .unwrap_or(false);
                let archive_file = vo
                    .get("archive_file")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                let archive_sha256 = vo
                    .get("archive_sha256")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                let tree_sha256 = vo
                    .get("tree_sha256")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                let signer_public_key = vo
                    .get("signer_public_key")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                let published_at_ms = vo
                    .get("published_at_ms")
                    .and_then(|v| v.as_i64())
                    .and_then(|n| u64::try_from(n).ok())
                    .unwrap_or(0);
                let mut dependencies = Vec::new();
                if let Some(d_arr) = vo.get("dependencies").and_then(|v| v.as_array()) {
                    for ditem in d_arr {
                        if let Some(dobj) = ditem.as_object() {
                            let dname = dobj
                                .get("name")
                                .and_then(|v| v.as_str())
                                .unwrap_or_default()
                                .to_string();
                            let dreq = dobj
                                .get("version_req")
                                .and_then(|v| v.as_str())
                                .unwrap_or_default()
                                .to_string();
                            if !dname.is_empty() && !dreq.is_empty() {
                                dependencies.push(RegistryDepSpec {
                                    name: dname,
                                    version_req: dreq,
                                });
                            }
                        }
                    }
                }
                versions.push(PackageVersionIndexEntry {
                    version,
                    yanked,
                    archive_file,
                    archive_sha256,
                    tree_sha256,
                    signer_public_key,
                    published_at_ms,
                    dependencies,
                });
            }
        }
        let mut advisories = Vec::new();
        if let Some(a_arr) = obj.get("advisories").and_then(|v| v.as_array()) {
            for aitem in a_arr {
                if let Some(ao) = aitem.as_object() {
                    let id = ao
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    if id.is_empty() {
                        continue;
                    }
                    advisories.push(SecurityAdvisory {
                        id,
                        severity: ao
                            .get("severity")
                            .and_then(|v| v.as_str())
                            .unwrap_or("medium")
                            .to_string(),
                        affected_req: ao
                            .get("affected_req")
                            .and_then(|v| v.as_str())
                            .unwrap_or("*")
                            .to_string(),
                        title: ao
                            .get("title")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_string(),
                        url: ao
                            .get("url")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_string(),
                    });
                }
            }
        }
        Ok(Self {
            format_version,
            name,
            description,
            versions,
            advisories,
        })
    }

    pub fn latest_non_yanked(&self) -> Option<String> {
        let pairs: Vec<(&str, bool)> = self
            .versions
            .iter()
            .map(|v| (v.version.as_str(), v.yanked))
            .collect();
        let any_req = VersionReq::parse("*").ok()?;
        any_req
            .select_best(&pairs)
            .or_else(|| {
                self.versions
                    .iter()
                    .rev()
                    .find(|v| !v.yanked)
                    .map(|v| v.version.clone())
            })
            .or_else(|| self.versions.last().map(|v| v.version.clone()))
    }
}

impl GlobalCatalog {
    pub fn to_json(&self) -> String {
        let mut root = HashMap::new();
        root.insert(
            "format_version".to_string(),
            JsonValue::Number(f64::from(self.format_version)),
        );
        let arr = self
            .packages
            .iter()
            .map(|p| {
                let mut m = HashMap::new();
                m.insert("name".to_string(), JsonValue::String(p.name.clone()));
                m.insert("latest".to_string(), JsonValue::String(p.latest.clone()));
                m.insert(
                    "description".to_string(),
                    JsonValue::String(p.description.clone()),
                );
                m.insert(
                    "versions_count".to_string(),
                    JsonValue::Number(p.versions_count as f64),
                );
                m.insert(
                    "updated_at_ms".to_string(),
                    JsonValue::Number(p.updated_at_ms as f64),
                );
                JsonValue::Object(m)
            })
            .collect();
        root.insert("packages".to_string(), JsonValue::Array(arr));
        JsonValue::Object(root).to_json_string()
    }

    pub fn from_json(raw: &str) -> Result<Self, String> {
        let parsed =
            JsonParser::parse(raw).map_err(|e| format!("Invalid registry catalog JSON: {e}"))?;
        let obj = parsed
            .as_object()
            .ok_or_else(|| "Registry catalog JSON root must be an object".to_string())?;
        let format_version = obj
            .get("format_version")
            .and_then(|v| v.as_i64())
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(1);
        let mut packages = Vec::new();
        if let Some(arr) = obj.get("packages").and_then(|v| v.as_array()) {
            for item in arr {
                let Some(po) = item.as_object() else {
                    continue;
                };
                let name = po
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                if name.is_empty() {
                    continue;
                }
                let latest = po
                    .get("latest")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                let description = po
                    .get("description")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                let versions_count = po
                    .get("versions_count")
                    .and_then(|v| v.as_i64())
                    .and_then(|n| usize::try_from(n).ok())
                    .unwrap_or(0);
                let updated_at_ms = po
                    .get("updated_at_ms")
                    .and_then(|v| v.as_i64())
                    .and_then(|n| u64::try_from(n).ok())
                    .unwrap_or(0);
                packages.push(GlobalCatalogEntry {
                    name,
                    latest,
                    description,
                    versions_count,
                    updated_at_ms,
                });
            }
        }
        Ok(Self {
            format_version,
            packages,
        })
    }
}

// ============================================================================
// 3. Registry Target & Credentials / Keygen
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryTarget {
    LocalDir(PathBuf),
    Http(String),
}

impl RegistryTarget {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("Registry target cannot be empty".to_string());
        }
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            let normalized = trimmed.trim_end_matches('/').to_string();
            parse_http_url(&normalized)?;
            Ok(Self::Http(normalized))
        } else {
            Ok(Self::LocalDir(PathBuf::from(trimmed)))
        }
    }

    pub fn display_str(&self) -> String {
        match self {
            Self::LocalDir(p) => p.display().to_string(),
            Self::Http(u) => u.clone(),
        }
    }
}

pub fn resolve_registry_targets(
    cli_arg: Option<&str>,
    manifest_registry: Option<&str>,
) -> Result<Vec<RegistryTarget>, String> {
    crate::config::GlobalSyntraConfig::resolve_targets(cli_arg, manifest_registry)
}

pub fn resolve_registry_target(cli_arg: Option<&str>) -> Result<Option<RegistryTarget>, String> {
    let targets = resolve_registry_targets(cli_arg, None)?;
    Ok(targets.into_iter().next())
}

pub fn resolve_registry_target_with_manifest(
    cli_arg: Option<&str>,
    manifest_registry: Option<&str>,
) -> Result<Option<RegistryTarget>, String> {
    let targets = resolve_registry_targets(cli_arg, manifest_registry)?;
    Ok(targets.into_iter().next())
}

fn credentials_file_path() -> Result<PathBuf, String> {
    if let Ok(custom) = std::env::var("SYNTRA_CREDENTIALS_FILE") {
        if !custom.trim().is_empty() {
            return Ok(PathBuf::from(custom.trim()));
        }
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .map_err(|_| "Cannot locate home directory for ~/.syntra/credentials.toml".to_string())?;
    Ok(PathBuf::from(home).join(".syntra").join("credentials.toml"))
}

fn set_owner_only_file_mode(path: &Path) {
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

fn read_credentials_map() -> Result<HashMap<String, String>, String> {
    let path = credentials_file_path()?;
    if !path.is_file() {
        return Ok(HashMap::new());
    }
    let raw = fs::read_to_string(&path)
        .map_err(|e| format!("Failed to read '{}': {e}", path.display()))?;
    let mut map = HashMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('[') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim().trim_matches('"').to_string();
            let val = v.trim().trim_matches('"').to_string();
            if !key.is_empty() && !val.is_empty() {
                map.insert(key, val);
            }
        }
    }
    Ok(map)
}

fn write_credentials_map(map: &HashMap<String, String>) -> Result<PathBuf, String> {
    let path = credentials_file_path()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create '{}': {e}", parent.display()))?;
    }
    let mut keys: Vec<&String> = map.keys().collect();
    keys.sort();
    let mut out = String::from("# Syntra Registry Credentials (owner-readable only)\n[tokens]\n");
    for k in keys {
        if let Some(v) = map.get(k) {
            out.push_str(&format!(
                "\"{}\" = \"{}\"\n",
                k.replace('\\', "\\\\").replace('"', "\\\""),
                v.replace('\\', "\\\\").replace('"', "\\\"")
            ));
        }
    }
    atomic_write_file(&path, &out)
        .map_err(|e| format!("Failed to write '{}': {e}", path.display()))?;
    set_owner_only_file_mode(&path);
    Ok(path)
}

pub fn save_registry_token(registry_url: &str, token: &str) -> Result<PathBuf, String> {
    let target = RegistryTarget::parse(registry_url)?;
    let RegistryTarget::Http(normalized) = target else {
        return Err("Login requires an http:// or https:// registry URL".to_string());
    };
    let clean_token = token.trim();
    if clean_token.is_empty() || clean_token.contains('\n') || clean_token.contains('\r') {
        return Err("Registry token must be a non-empty single-line string".to_string());
    }
    let mut map = read_credentials_map()?;
    map.insert(normalized, clean_token.to_string());
    write_credentials_map(&map)
}

pub fn remove_registry_token(registry_url: &str) -> Result<bool, String> {
    let target = RegistryTarget::parse(registry_url)?;
    let RegistryTarget::Http(normalized) = target else {
        return Err("Logout requires an http:// or https:// registry URL".to_string());
    };
    let mut map = read_credentials_map()?;
    let removed = map.remove(&normalized).is_some();
    if removed {
        write_credentials_map(&map)?;
    }
    Ok(removed)
}

pub fn resolve_registry_token(registry_url: &str, cli_token: Option<&str>) -> Option<String> {
    if let Some(t) = cli_token.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(t.to_string());
    }
    if let Ok(env_t) = std::env::var("SYNTRA_REGISTRY_TOKEN") {
        if !env_t.trim().is_empty() {
            return Some(env_t.trim().to_string());
        }
    }
    let normalized = registry_url.trim().trim_end_matches('/');
    read_credentials_map()
        .ok()
        .and_then(|m| m.get(normalized).cloned())
}

/// Generates a fresh Ed25519 signing keypair using OS CSPRNG, writes the 64-hex seed
/// with owner-only permissions (`0600` on Unix), and returns `(key_path, public_key_hex)`.
pub fn generate_signing_keypair(out_path: &Path) -> Result<(PathBuf, String), String> {
    let seed_vec = syntra_runtime::value::secure_random_bytes(32)?;
    let mut seed = [0u8; 32];
    seed.copy_from_slice(&seed_vec[..32]);
    let seed_hex = syntra_provenance::ed25519::to_hex_bytes(&seed);
    let keypair = syntra_provenance::ed25519::Ed25519KeyPair::from_seed(seed);
    let pub_hex = keypair.public_key_hex();

    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create '{}': {e}", parent.display()))?;
        }
    }
    atomic_write_file(out_path, &format!("{seed_hex}\n"))
        .map_err(|e| format!("Failed to write '{}': {e}", out_path.display()))?;
    set_owner_only_file_mode(out_path);
    Ok((out_path.to_path_buf(), pub_hex))
}

// ============================================================================
// 4. Minimal Pure-Rust HTTP/1.1 + Native TLS 1.2+ Client
// ============================================================================

struct ParsedHttpUrl {
    https: bool,
    host: String,
    port: u16,
    path_and_query: String,
}

fn parse_http_url(url: &str) -> Result<ParsedHttpUrl, String> {
    let (https, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(format!("Unsupported registry URL scheme: '{url}'"));
    };
    let (authority, path_and_query) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].to_string()),
        None => (rest, "/".to_string()),
    };
    if authority.is_empty()
        || authority.contains('@')
        || authority.contains('\r')
        || authority.contains('\n')
    {
        return Err(format!("Invalid authority in registry URL '{url}'"));
    }
    let default_port = if https { 443 } else { 80 };
    let (host, port) =
        if let Some(bracket_end) = authority.strip_prefix('[').and_then(|s| s.find(']')) {
            let host_part = &authority[1..=bracket_end];
            let after = &authority[bracket_end + 2..];
            let port = if let Some(p_str) = after.strip_prefix(':') {
                p_str
                    .parse::<u16>()
                    .map_err(|_| format!("Invalid port in URL '{url}'"))?
            } else {
                default_port
            };
            (host_part.to_string(), port)
        } else if let Some((h, p_str)) = authority.rsplit_once(':') {
            let port = p_str
                .parse::<u16>()
                .map_err(|_| format!("Invalid port in URL '{url}'"))?;
            (h.to_string(), port)
        } else {
            (authority.to_string(), default_port)
        };
    if host.is_empty() {
        return Err(format!("Missing host in registry URL '{url}'"));
    }
    Ok(ParsedHttpUrl {
        https,
        host,
        port,
        path_and_query,
    })
}

struct HttpResponse {
    status: u16,
    body: Vec<u8>,
}

enum ClientTransport {
    Plain(TcpStream),
    Tls(syntra_runtime::tls::TlsTcpStream),
}

impl Read for ClientTransport {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(s) => s.read(buf),
            Self::Tls(s) => s.read(buf),
        }
    }
}

impl Write for ClientTransport {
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

fn read_http_response(stream: &mut dyn Read) -> Result<HttpResponse, String> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let header_end;
    loop {
        let n = stream
            .read(&mut chunk)
            .map_err(|e| format!("Failed reading HTTP response headers: {e}"))?;
        if n == 0 {
            return Err("Unexpected EOF while reading HTTP response headers".to_string());
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if buf.len() > MAX_HTTP_HEADER_BYTES {
            return Err("HTTP response headers exceed 64 KiB limit".to_string());
        }
    }

    let header_str = std::str::from_utf8(&buf[..header_end - 4])
        .map_err(|_| "HTTP response headers are not valid UTF-8".to_string())?;
    let mut lines = header_str.split("\r\n");
    let status_line = lines
        .next()
        .ok_or_else(|| "Empty HTTP response status line".to_string())?;
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("Malformed HTTP status line: '{status_line}'"))?;

    let mut content_length: Option<usize> = None;
    let mut is_chunked = false;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let kl = k.trim().to_ascii_lowercase();
            let vl = v.trim();
            if kl == "content-length" {
                content_length = vl.parse::<usize>().ok();
            } else if kl == "transfer-encoding" && vl.to_ascii_lowercase().contains("chunked") {
                is_chunked = true;
            }
        }
    }

    let mut raw_body = buf[header_end..].to_vec();
    if let Some(expected) = content_length {
        if expected > MAX_HTTP_BODY_BYTES {
            return Err(format!(
                "HTTP response body ({expected} bytes) exceeds 64 MiB limit"
            ));
        }
        while raw_body.len() < expected {
            let n = stream
                .read(&mut chunk)
                .map_err(|e| format!("Failed reading HTTP response body: {e}"))?;
            if n == 0 {
                break;
            }
            raw_body.extend_from_slice(&chunk[..n]);
        }
        raw_body.truncate(expected);
        return Ok(HttpResponse {
            status,
            body: raw_body,
        });
    }

    loop {
        let n = stream
            .read(&mut chunk)
            .map_err(|e| format!("Failed reading HTTP response body: {e}"))?;
        if n == 0 {
            break;
        }
        if raw_body.len() + n > MAX_HTTP_BODY_BYTES {
            return Err("HTTP response body exceeds 64 MiB limit".to_string());
        }
        raw_body.extend_from_slice(&chunk[..n]);
    }

    let body = if is_chunked {
        decode_chunked_body(&raw_body)?
    } else {
        raw_body
    };
    Ok(HttpResponse { status, body })
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn decode_chunked_body(raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < raw.len() {
        let Some(crlf) = find_subslice(&raw[pos..], b"\r\n") else {
            return Err("Malformed chunked HTTP response".to_string());
        };
        let size_str = std::str::from_utf8(&raw[pos..pos + crlf])
            .map_err(|_| "Invalid chunk size line".to_string())?
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let size = usize::from_str_radix(size_str, 16)
            .map_err(|_| format!("Invalid hex chunk size '{size_str}'"))?;
        pos += crlf + 2;
        if size == 0 {
            break;
        }
        if pos + size > raw.len() {
            return Err("Truncated chunked HTTP response".to_string());
        }
        if out.len() + size > MAX_HTTP_BODY_BYTES {
            return Err("Chunked HTTP response exceeds 64 MiB limit".to_string());
        }
        out.extend_from_slice(&raw[pos..pos + size]);
        pos += size;
        if raw[pos..].starts_with(b"\r\n") {
            pos += 2;
        }
    }
    Ok(out)
}

fn http_request(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> Result<HttpResponse, String> {
    let parsed = parse_http_url(url)?;
    let addr = format!("{}:{}", parsed.host, parsed.port)
        .to_socket_addrs()
        .map_err(|e| format!("Failed to resolve registry host '{}': {e}", parsed.host))?
        .next()
        .ok_or_else(|| format!("No addresses resolved for registry host '{}'", parsed.host))?;

    let tcp = TcpStream::connect_timeout(&addr, HTTP_CONNECT_TIMEOUT)
        .map_err(|e| format!("Failed to connect to registry '{url}': {e}"))?;
    let _ = tcp.set_read_timeout(Some(HTTP_IO_TIMEOUT));
    let _ = tcp.set_write_timeout(Some(HTTP_IO_TIMEOUT));

    let mut transport = if parsed.https {
        let ca_path = std::env::var("SYNTRA_REGISTRY_CA")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from);
        let tls = syntra_runtime::tls::TlsTcpStream::upgrade(tcp, &parsed.host, ca_path.as_deref())
            .map_err(|e| format!("TLS handshake failed for registry '{url}': {e}"))?;
        ClientTransport::Tls(tls)
    } else {
        ClientTransport::Plain(tcp)
    };

    let host_hdr = if (parsed.https && parsed.port == 443) || (!parsed.https && parsed.port == 80) {
        parsed.host.clone()
    } else {
        format!("{}:{}", parsed.host, parsed.port)
    };

    let mut req = format!(
        "{method} {} HTTP/1.1\r\nHost: {host_hdr}\r\nUser-Agent: syntra-cli/1.0\r\nConnection: close\r\nContent-Length: {}\r\n",
        parsed.path_and_query,
        body.len()
    );
    for (k, v) in headers {
        if k.contains('\r') || k.contains('\n') || v.contains('\r') || v.contains('\n') {
            return Err("Invalid control characters in HTTP header".to_string());
        }
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");

    transport
        .write_all(req.as_bytes())
        .map_err(|e| format!("Failed writing HTTP request to '{url}': {e}"))?;
    if !body.is_empty() {
        transport
            .write_all(body)
            .map_err(|e| format!("Failed writing HTTP request body to '{url}': {e}"))?;
    }
    let _ = transport.flush();

    read_http_response(&mut transport)
}

fn percent_encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

// ============================================================================
// 5. Local Index Persistence & Publish / Install / Search / Info / Yank
// ============================================================================

/// Packs `[4-byte big-endian manifest_len][manifest_json][archive_bytes]` for HTTP publish.
fn encode_publish_payload(manifest_json: &str, archive_bytes: &[u8]) -> Result<Vec<u8>, String> {
    let m_bytes = manifest_json.as_bytes();
    let m_len = u32::try_from(m_bytes.len())
        .map_err(|_| "Release manifest exceeds 4 GiB framing limit".to_string())?;
    let mut buf = Vec::with_capacity(4 + m_bytes.len() + archive_bytes.len());
    buf.extend_from_slice(&m_len.to_be_bytes());
    buf.extend_from_slice(m_bytes);
    buf.extend_from_slice(archive_bytes);
    Ok(buf)
}

fn decode_publish_payload(body: &[u8]) -> Result<(String, Vec<u8>), String> {
    if body.len() < 4 {
        return Err("Publish payload is truncated (missing manifest length)".to_string());
    }
    let m_len = u32::from_be_bytes([body[0], body[1], body[2], body[3]]) as usize;
    if m_len == 0 || m_len > 1024 * 1024 || 4 + m_len > body.len() {
        return Err("Invalid manifest length in publish payload".to_string());
    }
    let manifest_json = std::str::from_utf8(&body[4..4 + m_len])
        .map_err(|_| "Publish payload manifest is not valid UTF-8".to_string())?
        .to_string();
    let archive_bytes = body[4 + m_len..].to_vec();
    Ok((manifest_json, archive_bytes))
}

/// Atomically stores a verified release into a static registry directory and updates
/// both `<registry>/<name>/index.json` and `<registry>/index.json`.
/// Enforces release immutability: refuses to overwrite an already-published version.
pub fn store_release_in_local_registry(
    registry_dir: &Path,
    release: &PackageReleaseManifest,
    archive_bytes: &[u8],
    description: &str,
) -> Result<(PathBuf, PathBuf), String> {
    validate_package_name(&release.name)?;
    validate_package_version(&release.version)?;

    let pkg_rel = package_rel_path(&release.name);
    let dest_dir = registry_dir.join(&pkg_rel).join(&release.version);
    let dest_archive = dest_dir.join(&release.archive_file);
    let dest_sig = dest_dir.join(format!("{}.sig.json", release.archive_file));

    if dest_archive.exists() || dest_sig.exists() {
        return Err(format!(
            "Version '{}@{}' is already published (published releases are immutable)",
            release.name, release.version
        ));
    }

    atomic_write_bytes(&dest_archive, archive_bytes)
        .map_err(|e| format!("Failed to write '{}': {e}", dest_archive.display()))?;
    atomic_write_file(&dest_sig, &release.to_json())
        .map_err(|e| format!("Failed to write '{}': {e}", dest_sig.display()))?;

    let now_ms = now_epoch_ms();
    let pkg_index_path = registry_dir.join(&pkg_rel).join("index.json");
    let mut pkg_index = if pkg_index_path.is_file() {
        let raw = fs::read_to_string(&pkg_index_path)
            .map_err(|e| format!("Failed to read '{}': {e}", pkg_index_path.display()))?;
        PackageIndex::from_json(&raw)?
    } else {
        PackageIndex {
            format_version: 2,
            name: release.name.clone(),
            description: description.to_string(),
            versions: Vec::new(),
            advisories: Vec::new(),
        }
    };
    if !description.trim().is_empty() {
        pkg_index.description = description.trim().to_string();
    }
    pkg_index.versions.retain(|v| v.version != release.version);
    pkg_index.versions.push(PackageVersionIndexEntry {
        version: release.version.clone(),
        yanked: false,
        archive_file: release.archive_file.clone(),
        archive_sha256: release.archive_sha256.clone(),
        tree_sha256: release.tree_sha256.clone(),
        signer_public_key: release.signer_public_key.clone().unwrap_or_default(),
        published_at_ms: now_ms,
        dependencies: release.dependencies.clone(),
    });
    atomic_write_file(&pkg_index_path, &pkg_index.to_json())
        .map_err(|e| format!("Failed to write '{}': {e}", pkg_index_path.display()))?;

    let catalog_path = registry_dir.join("index.json");
    let mut catalog = if catalog_path.is_file() {
        let raw = fs::read_to_string(&catalog_path)
            .map_err(|e| format!("Failed to read '{}': {e}", catalog_path.display()))?;
        GlobalCatalog::from_json(&raw)?
    } else {
        GlobalCatalog {
            format_version: 1,
            packages: Vec::new(),
        }
    };
    let latest = pkg_index
        .latest_non_yanked()
        .unwrap_or_else(|| release.version.clone());
    catalog.packages.retain(|p| p.name != release.name);
    catalog.packages.push(GlobalCatalogEntry {
        name: release.name.clone(),
        latest,
        description: pkg_index.description.clone(),
        versions_count: pkg_index.versions.len(),
        updated_at_ms: now_ms,
    });
    catalog.packages.sort_by(|a, b| a.name.cmp(&b.name));
    atomic_write_file(&catalog_path, &catalog.to_json())
        .map_err(|e| format!("Failed to write '{}': {e}", catalog_path.display()))?;

    Ok((dest_archive, dest_sig))
}

fn yank_in_local_registry(
    registry_dir: &Path,
    pkg_name: &str,
    version: &str,
    yanked: bool,
) -> Result<(), String> {
    validate_package_name(pkg_name)?;
    validate_package_version(version)?;

    let pkg_index_path = registry_dir
        .join(package_rel_path(pkg_name))
        .join("index.json");
    if !pkg_index_path.is_file() {
        return Err(format!("Package '{pkg_name}' not found in registry"));
    }
    let raw = fs::read_to_string(&pkg_index_path)
        .map_err(|e| format!("Failed to read '{}': {e}", pkg_index_path.display()))?;
    let mut pkg_index = PackageIndex::from_json(&raw)?;
    let mut found = false;
    for entry in &mut pkg_index.versions {
        if entry.version == version {
            entry.yanked = yanked;
            found = true;
        }
    }
    if !found {
        return Err(format!(
            "Version '{pkg_name}@{version}' not found in registry"
        ));
    }
    atomic_write_file(&pkg_index_path, &pkg_index.to_json())
        .map_err(|e| format!("Failed to write '{}': {e}", pkg_index_path.display()))?;

    let catalog_path = registry_dir.join("index.json");
    if catalog_path.is_file() {
        let cat_raw = fs::read_to_string(&catalog_path)
            .map_err(|e| format!("Failed to read '{}': {e}", catalog_path.display()))?;
        let mut catalog = GlobalCatalog::from_json(&cat_raw)?;
        let latest = pkg_index.latest_non_yanked().unwrap_or_default();
        for p in &mut catalog.packages {
            if p.name == pkg_name {
                p.latest = latest.clone();
                p.updated_at_ms = now_epoch_ms();
            }
        }
        atomic_write_file(&catalog_path, &catalog.to_json())
            .map_err(|e| format!("Failed to write '{}': {e}", catalog_path.display()))?;
    }
    Ok(())
}

/// Publishes the current Syntra project to either a local static registry directory
/// or a remote HTTP/HTTPS Syntra Registry server.
pub fn publish_to_registry(
    target: &RegistryTarget,
    sign_key_path: &Path,
    description: &str,
    cli_token: Option<&str>,
    vendor: bool,
) -> Result<(String, String, String), String> {
    let (release, archive_bytes, signer_pub) = build_signed_package_release(sign_key_path, vendor)?;

    match target {
        RegistryTarget::LocalDir(dir) => {
            let (dest_archive, _) =
                store_release_in_local_registry(dir, &release, &archive_bytes, description)?;
            Ok((
                format!("{}@{}", release.name, release.version),
                dest_archive.display().to_string(),
                signer_pub,
            ))
        }
        RegistryTarget::Http(base_url) => {
            let payload = encode_publish_payload(&release.to_json(), &archive_bytes)?;
            let url = format!(
                "{base_url}/api/v1/packages/{}/{}",
                release.name, release.version
            );
            let mut hdr_storage: Vec<(String, String)> = vec![(
                "Content-Type".to_string(),
                "application/octet-stream".to_string(),
            )];
            if !description.trim().is_empty() {
                hdr_storage.push((
                    "X-Syntra-Description".to_string(),
                    description.trim().replace(['\r', '\n'], " "),
                ));
            }
            if let Some(tok) = resolve_registry_token(base_url, cli_token) {
                hdr_storage.push(("Authorization".to_string(), format!("Bearer {tok}")));
            }
            let hdr_refs: Vec<(&str, &str)> = hdr_storage
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            let resp = http_request("PUT", &url, &hdr_refs, &payload)?;
            if resp.status == 200 || resp.status == 201 {
                Ok((
                    format!("{}@{}", release.name, release.version),
                    url,
                    signer_pub,
                ))
            } else {
                let msg = String::from_utf8_lossy(&resp.body).trim().to_string();
                Err(format!(
                    "Registry rejected publish of '{}@{}' (HTTP {}): {}",
                    release.name, release.version, resp.status, msg
                ))
            }
        }
    }
}

/// Signs `<pkg>/index.json.sig` and `<registry>/index.json.sig` in a local registry directory
/// using the registry's Ed25519 root signing seed (TUF-lite metadata attestation).
pub fn sign_local_registry_indexes(
    registry_dir: &Path,
    pkg_name: &str,
    root_seed_hex: &str,
    revoked_signers: &[String],
) -> Result<(), String> {
    validate_package_name(pkg_name)?;
    let pkg_rel = package_rel_path(pkg_name);
    let pkg_idx_path = registry_dir.join(&pkg_rel).join("index.json");
    if pkg_idx_path.is_file() {
        let bytes = fs::read(&pkg_idx_path)
            .map_err(|e| format!("Failed reading '{}': {e}", pkg_idx_path.display()))?;
        let target_label = format!("packages/{pkg_name}/index.json");
        let sig = crate::trust::IndexSignature::sign_index_bytes(
            &target_label,
            &bytes,
            revoked_signers.to_vec(),
            root_seed_hex,
            None,
        )?;
        let sig_path = registry_dir.join(&pkg_rel).join("index.json.sig");
        atomic_write_file(&sig_path, &sig.to_json())
            .map_err(|e| format!("Failed writing '{}': {e}", sig_path.display()))?;
    }
    let cat_path = registry_dir.join("index.json");
    if cat_path.is_file() {
        let bytes = fs::read(&cat_path)
            .map_err(|e| format!("Failed reading '{}': {e}", cat_path.display()))?;
        let sig = crate::trust::IndexSignature::sign_index_bytes(
            "index.json",
            &bytes,
            revoked_signers.to_vec(),
            root_seed_hex,
            None,
        )?;
        let sig_path = registry_dir.join("index.json.sig");
        atomic_write_file(&sig_path, &sig.to_json())
            .map_err(|e| format!("Failed writing '{}': {e}", sig_path.display()))?;
    }
    Ok(())
}

/// Fetches a package's sparse `index.json`, and when `trusted_root_keys` is non-empty,
/// fetches and cryptographically verifies its TUF-lite `index.json.sig` sidecar
/// (checking Ed25519 signature, SHA-256 hash match, and non-expiration).
pub fn fetch_verified_package_index(
    target: &RegistryTarget,
    pkg_name: &str,
    trusted_root_keys: &[String],
) -> Result<(PackageIndex, Option<crate::trust::IndexSignature>), String> {
    validate_package_name(pkg_name)?;
    let (raw_bytes, sig_raw_opt) = match target {
        RegistryTarget::LocalDir(dir) => {
            let pkg_dir = dir.join(package_rel_path(pkg_name));
            let idx_path = pkg_dir.join("index.json");
            if !idx_path.is_file() {
                return Err(format!("Package '{pkg_name}' not found in registry"));
            }
            let raw_bytes = fs::read(&idx_path)
                .map_err(|e| format!("Failed to read '{}': {e}", idx_path.display()))?;
            let sig_path = pkg_dir.join("index.json.sig");
            let sig_raw = if sig_path.is_file() {
                Some(
                    fs::read_to_string(&sig_path)
                        .map_err(|e| format!("Failed to read '{}': {e}", sig_path.display()))?,
                )
            } else {
                None
            };
            (raw_bytes, sig_raw)
        }
        RegistryTarget::Http(base_url) => {
            let url = format!("{base_url}/packages/{pkg_name}/index.json");
            let resp = http_request("GET", &url, &[], &[])?;
            let resp = if resp.status == 404 {
                let alt_url = format!("{base_url}/{pkg_name}/index.json");
                http_request("GET", &alt_url, &[], &[])?
            } else {
                resp
            };
            if resp.status != 200 {
                return Err(format!(
                    "Package '{pkg_name}' not found (HTTP {})",
                    resp.status
                ));
            }
            let sig_raw = if !trusted_root_keys.is_empty() {
                let sig_url = format!("{base_url}/packages/{pkg_name}/index.json.sig");
                let s_resp = http_request("GET", &sig_url, &[], &[])?;
                let s_resp = if s_resp.status == 404 {
                    let alt_sig = format!("{base_url}/{pkg_name}/index.json.sig");
                    http_request("GET", &alt_sig, &[], &[])?
                } else {
                    s_resp
                };
                if s_resp.status == 200 {
                    Some(
                        String::from_utf8(s_resp.body)
                            .map_err(|_| "index.json.sig is not valid UTF-8".to_string())?,
                    )
                } else {
                    None
                }
            } else {
                None
            };
            (resp.body, sig_raw)
        }
    };

    let verified_sig = if !trusted_root_keys.is_empty() {
        let sig_str = sig_raw_opt.ok_or_else(|| {
            format!(
                "Security Error: Registry root keys are configured, but '{pkg_name}/index.json.sig' is missing!"
            )
        })?;
        let sig = crate::trust::IndexSignature::from_json(&sig_str)?;
        let expected_target = format!("packages/{pkg_name}/index.json");
        sig.verify_against(&expected_target, &raw_bytes, trusted_root_keys)?;
        Some(sig)
    } else {
        None
    };

    let raw_str = String::from_utf8(raw_bytes)
        .map_err(|_| "Package index response is not valid UTF-8".to_string())?;
    let parsed = PackageIndex::from_json(&raw_str)?;
    Ok((parsed, verified_sig))
}

/// Fetches a cryptographically verified sparse package index across ordered registry targets
/// (primary + configured mirrors), failing over automatically on network error, 5xx, corrupt JSON,
/// or tampered mirror signature while enforcing primary root-key attestation on every mirror.
pub fn fetch_verified_package_index_with_mirrors(
    targets: &[RegistryTarget],
    pkg_name: &str,
    trust_ctx: &crate::trust::LayeredTrustContext,
) -> Result<
    (
        PackageIndex,
        Option<crate::trust::IndexSignature>,
        RegistryTarget,
    ),
    String,
> {
    if targets.is_empty() {
        return Err(format!(
            "No registry configured to fetch index for '{pkg_name}'"
        ));
    }
    let primary_root_keys = trust_ctx.trusted_root_keys_for_registry(&targets[0].display_str());
    let mut errors = Vec::new();
    for (idx, target) in targets.iter().enumerate() {
        let mut root_keys = trust_ctx.trusted_root_keys_for_registry(&target.display_str());
        if root_keys.is_empty() && !primary_root_keys.is_empty() {
            root_keys.clone_from(&primary_root_keys);
        }
        match fetch_verified_package_index(target, pkg_name, &root_keys) {
            Ok((parsed, sig)) => return Ok((parsed, sig, target.clone())),
            Err(e) => {
                if idx + 1 < targets.len() {
                    eprintln!(
                        "  ⚠️  Mirror '{}' failed for '{pkg_name}' index ({e}); failing over to next mirror...",
                        target.display_str()
                    );
                }
                errors.push(format!("{}: {e}", target.display_str()));
            }
        }
    }
    Err(format!(
        "All registry mirrors failed for '{pkg_name}': {}",
        errors.join(" | ")
    ))
}

/// Installs a single resolved package version across primary + mirror targets, checking the
/// global verified cache first and automatically failing over if a mirror serves a broken or
/// tampered archive/signature — every mirror still faces full Ed25519 + SHA-256 + trust checks.
#[allow(clippy::too_many_arguments)]
pub fn install_resolved_package_with_mirrors(
    manifest_dir: &Path,
    pkg_name: &str,
    resolved_version: &str,
    expected_archive_sha256: Option<&str>,
    expected_index_deps: Option<&[RegistryDepSpec]>,
    root_attested_signer: Option<&str>,
    targets: &[RegistryTarget],
    trust_ctx: &crate::trust::LayeredTrustContext,
    offline: bool,
) -> Result<(String, String), String> {
    if offline || targets.is_empty() {
        return install_resolved_package_with_trust(
            manifest_dir,
            pkg_name,
            resolved_version,
            expected_archive_sha256,
            expected_index_deps,
            root_attested_signer,
            targets.first(),
            trust_ctx,
            offline,
        );
    }
    let mut errors = Vec::new();
    for (idx, target) in targets.iter().enumerate() {
        match install_resolved_package_with_trust(
            manifest_dir,
            pkg_name,
            resolved_version,
            expected_archive_sha256,
            expected_index_deps,
            root_attested_signer,
            Some(target),
            trust_ctx,
            false,
        ) {
            Ok(res) => return Ok(res),
            Err(e) => {
                if idx + 1 < targets.len() {
                    eprintln!(
                        "  ⚠️  Mirror '{}' failed verification/download for '{pkg_name}@{resolved_version}' ({e}); failing over to next mirror...",
                        target.display_str()
                    );
                }
                errors.push(format!("{}: {e}", target.display_str()));
            }
        }
    }
    Err(errors.join(" | "))
}

/// Installs a single resolved package version with full layered trust authorization
/// (`LayeredTrustContext`), verifying revocation, CLI `--expected-signer`, lockfile
/// continuity pinning, `.syntra/trust.toml` / `~/.syntra/trust.toml`, and TUF-lite
/// root-attested first-install trust BEFORE extracting any bytes.
#[allow(clippy::too_many_arguments)]
pub fn install_resolved_package_with_trust(
    manifest_dir: &Path,
    pkg_name: &str,
    resolved_version: &str,
    expected_archive_sha256: Option<&str>,
    expected_index_deps: Option<&[RegistryDepSpec]>,
    root_attested_signer: Option<&str>,
    target: Option<&RegistryTarget>,
    trust_ctx: &crate::trust::LayeredTrustContext,
    offline: bool,
) -> Result<(String, String), String> {
    validate_package_name(pkg_name)?;
    validate_package_version(resolved_version)?;

    let archive_name = package_archive_file_name(pkg_name, resolved_version);
    let sig_name = format!("{archive_name}.sig.json");

    let cached =
        expected_archive_sha256.and_then(|sha| load_cached_verified_release(sha, &archive_name));

    let (sig_raw, archive_bytes, from_cache) = if let Some((s, b)) = cached {
        (s, b, true)
    } else if offline {
        return Err(format!(
            "Offline mode (--offline): package '{pkg_name}@{resolved_version}' is not present in the global verified cache (~/.syntra/cache/packages)."
        ));
    } else {
        let reg_target = target.ok_or_else(|| {
            format!(
                "No registry configured to download '{pkg_name}@{resolved_version}' (pass --registry, set SYNTRA_REGISTRY_URL, or configure ~/.syntra/config.toml)"
            )
        })?;
        let (s, b) = fetch_release_artifacts(
            reg_target,
            pkg_name,
            resolved_version,
            &sig_name,
            &archive_name,
        )?;
        (s, b, false)
    };

    let release = PackageReleaseManifest::from_json(&sig_raw)?;
    if release.name != pkg_name || release.version != resolved_version {
        return Err(format!(
            "Release manifest identity ({}@{}) does not match requested '{pkg_name}@{resolved_version}'",
            release.name, release.version
        ));
    }

    if let Some(idx_deps) = expected_index_deps {
        let mut signed_sorted = release.dependencies.clone();
        signed_sorted.sort_by(|a, b| a.name.cmp(&b.name));
        let mut idx_sorted = idx_deps.to_vec();
        idx_sorted.sort_by(|a, b| a.name.cmp(&b.name));
        if signed_sorted != idx_sorted {
            return Err(format!(
                "Security Error: Sparse index dependency list for '{pkg_name}@{resolved_version}' does not match publisher's Ed25519-signed release manifest!"
            ));
        }
    }

    let actual_signer = release.signer_public_key.as_deref().ok_or_else(|| {
        format!("Release manifest for '{pkg_name}@{resolved_version}' is unsigned")
    })?;
    let (authorized_signer, allow_untrusted) =
        trust_ctx.authorize_release_signer(pkg_name, actual_signer, root_attested_signer)?;

    extract_and_install_verified_package(
        manifest_dir,
        pkg_name,
        &release,
        &archive_bytes,
        authorized_signer.as_deref(),
        allow_untrusted,
    )?;

    if !from_cache {
        let _ = cache_verified_release(&release, &archive_bytes);
    }

    let signer_pub = release.signer_public_key.unwrap_or_default();
    Ok((signer_pub, release.archive_sha256))
}

fn fetch_release_artifacts(
    reg_target: &RegistryTarget,
    pkg_name: &str,
    resolved_version: &str,
    sig_name: &str,
    archive_name: &str,
) -> Result<(String, Vec<u8>), String> {
    match reg_target {
        RegistryTarget::LocalDir(dir) => {
            let release_dir = dir.join(package_rel_path(pkg_name)).join(resolved_version);
            let sig_path = release_dir.join(sig_name);
            let archive_path = release_dir.join(archive_name);
            let sig_raw = fs::read_to_string(&sig_path).map_err(|e| {
                format!(
                    "Missing signed release manifest '{}': {e}",
                    sig_path.display()
                )
            })?;
            let archive_bytes = fs::read(&archive_path).map_err(|e| {
                format!("Missing package archive '{}': {e}", archive_path.display())
            })?;
            Ok((sig_raw, archive_bytes))
        }
        RegistryTarget::Http(base_url) => {
            let sig_url = format!("{base_url}/packages/{pkg_name}/{resolved_version}/{sig_name}");
            let sig_resp = http_request("GET", &sig_url, &[], &[])?;
            let sig_resp = if sig_resp.status == 404 {
                let alt_url = format!("{base_url}/{pkg_name}/{resolved_version}/{sig_name}");
                http_request("GET", &alt_url, &[], &[])?
            } else {
                sig_resp
            };
            if sig_resp.status != 200 {
                return Err(format!(
                    "Failed to download signed manifest for '{pkg_name}@{resolved_version}' (HTTP {})",
                    sig_resp.status
                ));
            }
            let sig_raw = String::from_utf8(sig_resp.body)
                .map_err(|_| "Downloaded release manifest is not valid UTF-8".to_string())?;

            let arch_url =
                format!("{base_url}/packages/{pkg_name}/{resolved_version}/{archive_name}");
            let arch_resp = http_request("GET", &arch_url, &[], &[])?;
            let arch_resp = if arch_resp.status == 404 {
                let alt_url = format!("{base_url}/{pkg_name}/{resolved_version}/{archive_name}");
                http_request("GET", &alt_url, &[], &[])?
            } else {
                arch_resp
            };
            if arch_resp.status != 200 {
                return Err(format!(
                    "Failed to download archive for '{pkg_name}@{resolved_version}' (HTTP {})",
                    arch_resp.status
                ));
            }
            Ok((sig_raw, arch_resp.body))
        }
    }
}

/// Installs a single resolved package version (from global verified cache when available,
/// or fetched from `target` if not offline), verifies Ed25519 signature, SHA-256 hashes,
/// and signed dependency-list consistency, caches it, and extracts read-only into
/// `<manifest_dir>/.syntra/packages/<pkg_name>`.
/// Returns `(signer_public_key_hex, archive_sha256_hex)`.
#[allow(clippy::too_many_arguments)]
pub fn install_resolved_package(
    manifest_dir: &Path,
    pkg_name: &str,
    resolved_version: &str,
    expected_archive_sha256: Option<&str>,
    expected_index_deps: Option<&[RegistryDepSpec]>,
    target: Option<&RegistryTarget>,
    expected_signer: Option<&str>,
    allow_untrusted_signer: bool,
    offline: bool,
) -> Result<(String, String), String> {
    validate_package_name(pkg_name)?;
    validate_package_version(resolved_version)?;

    let archive_name = package_archive_file_name(pkg_name, resolved_version);
    let sig_name = format!("{archive_name}.sig.json");

    let cached =
        expected_archive_sha256.and_then(|sha| load_cached_verified_release(sha, &archive_name));

    let (sig_raw, archive_bytes, from_cache) = if let Some((s, b)) = cached {
        (s, b, true)
    } else if offline {
        return Err(format!(
            "Offline mode (--offline): package '{pkg_name}@{resolved_version}' is not present in the global verified cache (~/.syntra/cache/packages)."
        ));
    } else {
        let reg_target = target.ok_or_else(|| {
            format!(
                "No registry configured to download '{pkg_name}@{resolved_version}' (pass --registry, set SYNTRA_REGISTRY_URL, or configure ~/.syntra/config.toml)"
            )
        })?;
        let (s, b) = match reg_target {
            RegistryTarget::LocalDir(dir) => {
                let release_dir = dir.join(package_rel_path(pkg_name)).join(resolved_version);
                let sig_path = release_dir.join(&sig_name);
                let archive_path = release_dir.join(&archive_name);
                let sig_raw = fs::read_to_string(&sig_path).map_err(|e| {
                    format!(
                        "Missing signed release manifest '{}': {e}",
                        sig_path.display()
                    )
                })?;
                let archive_bytes = fs::read(&archive_path).map_err(|e| {
                    format!("Missing package archive '{}': {e}", archive_path.display())
                })?;
                (sig_raw, archive_bytes)
            }
            RegistryTarget::Http(base_url) => {
                let sig_url =
                    format!("{base_url}/packages/{pkg_name}/{resolved_version}/{sig_name}");
                let sig_resp = http_request("GET", &sig_url, &[], &[])?;
                let sig_resp = if sig_resp.status == 404 {
                    let alt_url = format!("{base_url}/{pkg_name}/{resolved_version}/{sig_name}");
                    http_request("GET", &alt_url, &[], &[])?
                } else {
                    sig_resp
                };
                if sig_resp.status != 200 {
                    return Err(format!(
                        "Failed to download signed manifest for '{pkg_name}@{resolved_version}' (HTTP {})",
                        sig_resp.status
                    ));
                }
                let sig_raw = String::from_utf8(sig_resp.body)
                    .map_err(|_| "Downloaded release manifest is not valid UTF-8".to_string())?;

                let arch_url =
                    format!("{base_url}/packages/{pkg_name}/{resolved_version}/{archive_name}");
                let arch_resp = http_request("GET", &arch_url, &[], &[])?;
                let arch_resp = if arch_resp.status == 404 {
                    let alt_url =
                        format!("{base_url}/{pkg_name}/{resolved_version}/{archive_name}");
                    http_request("GET", &alt_url, &[], &[])?
                } else {
                    arch_resp
                };
                if arch_resp.status != 200 {
                    return Err(format!(
                        "Failed to download archive for '{pkg_name}@{resolved_version}' (HTTP {})",
                        arch_resp.status
                    ));
                }
                (sig_raw, arch_resp.body)
            }
        };
        (s, b, false)
    };

    let release = PackageReleaseManifest::from_json(&sig_raw)?;
    if release.name != pkg_name || release.version != resolved_version {
        return Err(format!(
            "Release manifest identity ({}@{}) does not match requested '{pkg_name}@{resolved_version}'",
            release.name, release.version
        ));
    }

    // Cross-check signed dependency metadata against sparse index to prevent a compromised
    // registry server from injecting or omitting transitive dependencies.
    if let Some(idx_deps) = expected_index_deps {
        let mut signed_sorted = release.dependencies.clone();
        signed_sorted.sort_by(|a, b| a.name.cmp(&b.name));
        let mut idx_sorted = idx_deps.to_vec();
        idx_sorted.sort_by(|a, b| a.name.cmp(&b.name));
        if signed_sorted != idx_sorted {
            return Err(format!(
                "Security Error: Sparse index dependency list for '{pkg_name}@{resolved_version}' does not match publisher's Ed25519-signed release manifest!"
            ));
        }
    }

    extract_and_install_verified_package(
        manifest_dir,
        pkg_name,
        &release,
        &archive_bytes,
        expected_signer,
        allow_untrusted_signer,
    )?;

    if !from_cache {
        let _ = cache_verified_release(&release, &archive_bytes);
    }

    let signer_pub = release.signer_public_key.unwrap_or_default();
    Ok((signer_pub, release.archive_sha256))
}

/// Resolves a version requirement (`1.0.0`, `^1.0.0`, `~0.2.0`, `latest`, etc.),
/// downloads/reads the signed release, verifies Ed25519 + SHA-256 hashes, and
/// installs read-only into `<manifest_dir>/.syntra/packages/<name>`.
/// Returns the exact resolved version string.
pub fn install_from_registry(
    manifest_dir: &Path,
    dep: &syntra_frontend::PackageDependency,
    target: &RegistryTarget,
    expected_signer: Option<&str>,
    allow_untrusted_signer: bool,
) -> Result<String, String> {
    validate_package_name(&dep.name)?;
    let raw_req = dep.version.as_deref().ok_or_else(|| {
        format!(
            "Registry dependency '{}' must declare a version or SemVer requirement",
            dep.name
        )
    })?;
    let req = VersionReq::parse(raw_req)?;

    let (resolved_version, archive_sha_opt, idx_deps_opt) =
        match info_registry_package(target, &dep.name) {
            Ok(pkg_index) => {
                let pairs: Vec<(&str, bool)> = pkg_index
                    .versions
                    .iter()
                    .map(|v| (v.version.as_str(), v.yanked))
                    .collect();
                let chosen = req.select_best(&pairs).ok_or_else(|| {
                    format!(
                        "No published version of '{}' satisfies requirement '{}'",
                        dep.name, raw_req
                    )
                })?;
                let meta = pkg_index.versions.iter().find(|v| v.version == chosen);
                let sha = meta
                    .map(|m| m.archive_sha256.clone())
                    .filter(|s| s.len() == 64);
                let deps = meta.map(|m| m.dependencies.clone());
                (chosen, sha, deps)
            }
            Err(_) if req.is_exact() => (
                req.exact_version()
                    .ok_or_else(|| format!("Invalid version '{raw_req}' for '{}'", dep.name))?
                    .to_string(),
                None,
                None,
            ),
            Err(e) => {
                return Err(format!(
                    "Failed to fetch package index for '{}' to resolve '{}': {e}",
                    dep.name, raw_req
                ));
            }
        };

    install_resolved_package(
        manifest_dir,
        &dep.name,
        &resolved_version,
        archive_sha_opt.as_deref(),
        idx_deps_opt.as_deref(),
        Some(target),
        expected_signer,
        allow_untrusted_signer,
        false,
    )?;

    Ok(resolved_version)
}

pub fn search_registry(
    target: &RegistryTarget,
    query: &str,
) -> Result<Vec<GlobalCatalogEntry>, String> {
    let q_lower = query.trim().to_ascii_lowercase();
    let catalog = match target {
        RegistryTarget::LocalDir(dir) => {
            let cat_path = dir.join("index.json");
            if !cat_path.is_file() {
                return Ok(Vec::new());
            }
            let raw = fs::read_to_string(&cat_path)
                .map_err(|e| format!("Failed to read '{}': {e}", cat_path.display()))?;
            GlobalCatalog::from_json(&raw)?
        }
        RegistryTarget::Http(base_url) => {
            let api_url = format!(
                "{base_url}/api/v1/search?q={}",
                percent_encode_query(query.trim())
            );
            let resp = http_request("GET", &api_url, &[], &[])?;
            let resp = if resp.status == 404 {
                let static_url = format!("{base_url}/index.json");
                http_request("GET", &static_url, &[], &[])?
            } else {
                resp
            };
            if resp.status != 200 {
                return Err(format!(
                    "Registry search failed (HTTP {}): {}",
                    resp.status,
                    String::from_utf8_lossy(&resp.body).trim()
                ));
            }
            let raw = String::from_utf8(resp.body)
                .map_err(|_| "Registry search response is not valid UTF-8".to_string())?;
            GlobalCatalog::from_json(&raw)?
        }
    };

    if q_lower.is_empty() {
        return Ok(catalog.packages);
    }
    Ok(catalog
        .packages
        .into_iter()
        .filter(|p| {
            p.name.to_ascii_lowercase().contains(&q_lower)
                || p.description.to_ascii_lowercase().contains(&q_lower)
        })
        .collect())
}

pub fn info_registry_package(
    target: &RegistryTarget,
    pkg_name: &str,
) -> Result<PackageIndex, String> {
    validate_package_name(pkg_name)?;
    match target {
        RegistryTarget::LocalDir(dir) => {
            let idx_path = dir.join(package_rel_path(pkg_name)).join("index.json");
            if !idx_path.is_file() {
                return Err(format!("Package '{pkg_name}' not found in registry"));
            }
            let raw = fs::read_to_string(&idx_path)
                .map_err(|e| format!("Failed to read '{}': {e}", idx_path.display()))?;
            PackageIndex::from_json(&raw)
        }
        RegistryTarget::Http(base_url) => {
            let url = format!("{base_url}/packages/{pkg_name}/index.json");
            let resp = http_request("GET", &url, &[], &[])?;
            let resp = if resp.status == 404 {
                let alt_url = format!("{base_url}/{pkg_name}/index.json");
                http_request("GET", &alt_url, &[], &[])?
            } else {
                resp
            };
            if resp.status != 200 {
                return Err(format!(
                    "Package '{pkg_name}' not found (HTTP {})",
                    resp.status
                ));
            }
            let raw = String::from_utf8(resp.body)
                .map_err(|_| "Package index response is not valid UTF-8".to_string())?;
            PackageIndex::from_json(&raw)
        }
    }
}

pub fn yank_registry_package(
    target: &RegistryTarget,
    pkg_name: &str,
    version: &str,
    undo: bool,
    cli_token: Option<&str>,
) -> Result<(), String> {
    validate_package_name(pkg_name)?;
    validate_package_version(version)?;
    match target {
        RegistryTarget::LocalDir(dir) => yank_in_local_registry(dir, pkg_name, version, !undo),
        RegistryTarget::Http(base_url) => {
            let action = if undo { "unyank" } else { "yank" };
            let url = format!("{base_url}/api/v1/packages/{pkg_name}/{version}/{action}");
            let mut hdr_storage = Vec::new();
            if let Some(tok) = resolve_registry_token(base_url, cli_token) {
                hdr_storage.push(("Authorization".to_string(), format!("Bearer {tok}")));
            }
            let hdr_refs: Vec<(&str, &str)> = hdr_storage
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            let resp = http_request("POST", &url, &hdr_refs, &[])?;
            if resp.status == 200 {
                Ok(())
            } else {
                Err(format!(
                    "Registry rejected {action} for '{pkg_name}@{version}' (HTTP {}): {}",
                    resp.status,
                    String::from_utf8_lossy(&resp.body).trim()
                ))
            }
        }
    }
}

// ============================================================================
// 5.5 Phase 4 & 6 Authenticated Management Client Helpers
// ============================================================================

fn authed_json_request(
    method: &str,
    base_url: &str,
    path: &str,
    cli_token: Option<&str>,
    body_json: Option<&str>,
) -> Result<(u16, String), String> {
    let url = format!("{}{}", base_url.trim_end_matches('/'), path);
    let mut hdr_storage: Vec<(String, String)> = Vec::new();
    if body_json.is_some() {
        hdr_storage.push(("Content-Type".to_string(), "application/json".to_string()));
    }
    if let Some(tok) = resolve_registry_token(base_url, cli_token) {
        hdr_storage.push(("Authorization".to_string(), format!("Bearer {tok}")));
    }
    let hdr_refs: Vec<(&str, &str)> = hdr_storage
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let resp = http_request(method, &url, &hdr_refs, body_json.unwrap_or("").as_bytes())?;
    let text = String::from_utf8_lossy(&resp.body).to_string();
    Ok((resp.status, text))
}

pub fn api_create_user(
    base_url: &str,
    username: &str,
    role: &str,
    orgs: &[String],
    cli_token: Option<&str>,
) -> Result<String, String> {
    let mut m = HashMap::new();
    m.insert(
        "username".to_string(),
        JsonValue::String(username.to_string()),
    );
    m.insert("role".to_string(), JsonValue::String(role.to_string()));
    m.insert(
        "orgs".to_string(),
        JsonValue::Array(orgs.iter().map(|o| JsonValue::String(o.clone())).collect()),
    );
    let body = JsonValue::Object(m).to_json_string();
    let (status, text) = authed_json_request(
        "POST",
        base_url,
        "/api/v1/admin/users",
        cli_token,
        Some(&body),
    )?;
    if status == 200 || status == 201 {
        Ok(text)
    } else {
        Err(format!("Create user failed (HTTP {status}): {text}"))
    }
}

pub fn api_create_token(
    base_url: &str,
    name: &str,
    scopes: &[String],
    packages: &[String],
    ttl_days: Option<u64>,
    for_user: Option<&str>,
    cli_token: Option<&str>,
) -> Result<String, String> {
    let mut m = HashMap::new();
    m.insert("name".to_string(), JsonValue::String(name.to_string()));
    m.insert(
        "scopes".to_string(),
        JsonValue::Array(
            scopes
                .iter()
                .map(|s| JsonValue::String(s.clone()))
                .collect(),
        ),
    );
    m.insert(
        "packages".to_string(),
        JsonValue::Array(
            packages
                .iter()
                .map(|p| JsonValue::String(p.clone()))
                .collect(),
        ),
    );
    if let Some(d) = ttl_days {
        m.insert("ttl_days".to_string(), JsonValue::Number(d as f64));
    }
    if let Some(u) = for_user {
        m.insert("username".to_string(), JsonValue::String(u.to_string()));
    }
    let body = JsonValue::Object(m).to_json_string();
    let (status, text) =
        authed_json_request("POST", base_url, "/api/v1/tokens", cli_token, Some(&body))?;
    if status == 200 || status == 201 {
        Ok(text)
    } else {
        Err(format!("Create token failed (HTTP {status}): {text}"))
    }
}

pub fn api_list_tokens(base_url: &str, cli_token: Option<&str>) -> Result<String, String> {
    let (status, text) = authed_json_request("GET", base_url, "/api/v1/tokens", cli_token, None)?;
    if status == 200 {
        Ok(text)
    } else {
        Err(format!("List tokens failed (HTTP {status}): {text}"))
    }
}

pub fn api_revoke_token(
    base_url: &str,
    token_id: &str,
    cli_token: Option<&str>,
) -> Result<String, String> {
    let (status, text) = authed_json_request(
        "DELETE",
        base_url,
        &format!("/api/v1/tokens/{token_id}"),
        cli_token,
        None,
    )?;
    if status == 200 {
        Ok(text)
    } else {
        Err(format!("Revoke token failed (HTTP {status}): {text}"))
    }
}

pub fn api_list_owners(base_url: &str, pkg_name: &str) -> Result<String, String> {
    validate_package_name(pkg_name)?;
    let (status, text) = authed_json_request(
        "GET",
        base_url,
        &format!("/api/v1/packages/{pkg_name}/owners"),
        None,
        None,
    )?;
    if status == 200 {
        Ok(text)
    } else {
        Err(format!("List owners failed (HTTP {status}): {text}"))
    }
}

pub fn api_add_owner(
    base_url: &str,
    pkg_name: &str,
    username: &str,
    cli_token: Option<&str>,
) -> Result<String, String> {
    validate_package_name(pkg_name)?;
    let mut m = HashMap::new();
    m.insert(
        "username".to_string(),
        JsonValue::String(username.to_string()),
    );
    let body = JsonValue::Object(m).to_json_string();
    let (status, text) = authed_json_request(
        "POST",
        base_url,
        &format!("/api/v1/packages/{pkg_name}/owners"),
        cli_token,
        Some(&body),
    )?;
    if status == 200 || status == 201 {
        Ok(text)
    } else {
        Err(format!("Add owner failed (HTTP {status}): {text}"))
    }
}

pub fn api_remove_owner(
    base_url: &str,
    pkg_name: &str,
    username: &str,
    cli_token: Option<&str>,
) -> Result<String, String> {
    validate_package_name(pkg_name)?;
    let (status, text) = authed_json_request(
        "DELETE",
        base_url,
        &format!("/api/v1/packages/{pkg_name}/owners/{username}"),
        cli_token,
        None,
    )?;
    if status == 200 {
        Ok(text)
    } else {
        Err(format!("Remove owner failed (HTTP {status}): {text}"))
    }
}

pub fn api_add_signer(
    base_url: &str,
    pkg_name: &str,
    pub_hex: &str,
    cli_token: Option<&str>,
) -> Result<String, String> {
    validate_package_name(pkg_name)?;
    let mut m = HashMap::new();
    m.insert(
        "signer_public_key".to_string(),
        JsonValue::String(pub_hex.to_string()),
    );
    let body = JsonValue::Object(m).to_json_string();
    let (status, text) = authed_json_request(
        "POST",
        base_url,
        &format!("/api/v1/packages/{pkg_name}/signers"),
        cli_token,
        Some(&body),
    )?;
    if status == 200 || status == 201 {
        Ok(text)
    } else {
        Err(format!("Add signer failed (HTTP {status}): {text}"))
    }
}

pub fn api_add_advisory(
    base_url: &str,
    pkg_name: &str,
    advisory: &SecurityAdvisory,
    cli_token: Option<&str>,
) -> Result<String, String> {
    validate_package_name(pkg_name)?;
    let mut m = HashMap::new();
    m.insert(
        "package".to_string(),
        JsonValue::String(pkg_name.to_string()),
    );
    m.insert("id".to_string(), JsonValue::String(advisory.id.clone()));
    m.insert(
        "severity".to_string(),
        JsonValue::String(advisory.severity.clone()),
    );
    m.insert(
        "affected_req".to_string(),
        JsonValue::String(advisory.affected_req.clone()),
    );
    m.insert(
        "title".to_string(),
        JsonValue::String(advisory.title.clone()),
    );
    m.insert("url".to_string(), JsonValue::String(advisory.url.clone()));
    let body = JsonValue::Object(m).to_json_string();
    let (status, text) = authed_json_request(
        "POST",
        base_url,
        "/api/v1/admin/advisories",
        cli_token,
        Some(&body),
    )?;
    if status == 200 || status == 201 {
        Ok(text)
    } else {
        Err(format!("Add advisory failed (HTTP {status}): {text}"))
    }
}

// ============================================================================
// 6. Production-Hardened HTTP/HTTPS Sparse Registry Server & Web Portal
// ============================================================================

#[derive(Debug, Clone)]
pub struct RegistryServerConfig {
    pub storage_dir: PathBuf,
    pub storage_uri: Option<String>,
    pub s3_endpoint: Option<String>,
    pub s3_region: Option<String>,
    pub bind_addr: String,
    pub auth_token: Option<String>,
    pub root_sign_key: Option<PathBuf>,
    pub tls_cert: Option<PathBuf>,
    pub tls_key: Option<PathBuf>,
    pub workers: usize,
    pub max_queue: usize,
    pub rate_limit_per_min: usize,
    pub trust_proxy: bool,
}

impl Default for RegistryServerConfig {
    fn default() -> Self {
        Self {
            storage_dir: PathBuf::from("./registry_data"),
            storage_uri: None,
            s3_endpoint: None,
            s3_region: None,
            bind_addr: "127.0.0.1:8787".to_string(),
            auth_token: None,
            root_sign_key: None,
            tls_cert: None,
            tls_key: None,
            workers: 32,
            max_queue: 256,
            rate_limit_per_min: 600,
            trust_proxy: false,
        }
    }
}

struct RegistryMetrics {
    requests_total: AtomicU64,
    publish_total: AtomicU64,
    download_total: AtomicU64,
    rate_limited_total: AtomicU64,
    auth_failures_total: AtomicU64,
    active_workers: AtomicU64,
}

impl Default for RegistryMetrics {
    fn default() -> Self {
        Self {
            requests_total: AtomicU64::new(0),
            publish_total: AtomicU64::new(0),
            download_total: AtomicU64::new(0),
            rate_limited_total: AtomicU64::new(0),
            auth_failures_total: AtomicU64::new(0),
            active_workers: AtomicU64::new(0),
        }
    }
}

struct SlidingWindowRateLimiter {
    limit_per_min: usize,
    buckets: Mutex<HashMap<String, VecDeque<Instant>>>,
}

impl SlidingWindowRateLimiter {
    fn new(limit_per_min: usize) -> Self {
        Self {
            limit_per_min,
            buckets: Mutex::new(HashMap::new()),
        }
    }

    fn check(&self, key: &str) -> (bool, usize, usize) {
        if self.limit_per_min == 0 {
            return (true, 0, 0);
        }
        let now = Instant::now();
        let window = Duration::from_secs(60);
        let mut map = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() > 8192 {
            map.retain(|_, q| q.back().is_some_and(|t| now.duration_since(*t) < window));
        }
        let q = map.entry(key.to_string()).or_default();
        while q.front().is_some_and(|t| now.duration_since(*t) >= window) {
            q.pop_front();
        }
        if q.len() >= self.limit_per_min {
            return (false, self.limit_per_min, 0);
        }
        q.push_back(now);
        let remaining = self.limit_per_min.saturating_sub(q.len());
        (true, self.limit_per_min, remaining)
    }
}

struct RegistryServerState {
    storage: Arc<dyn StorageBackend>,
    auth_token: Option<String>,
    root_sign_seed: Option<String>,
    trust_proxy: bool,
    auth_store: RwLock<RegistryAuthStore>,
    write_lock: Mutex<()>,
    rate_limiter: SlidingWindowRateLimiter,
    metrics: RegistryMetrics,
}

pub struct RegistryServerHandle {
    pub addr: std::net::SocketAddr,
    shutdown_flag: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl RegistryServerHandle {
    pub fn shutdown(&mut self) {
        self.shutdown_flag.store(true, AtomicOrdering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for RegistryServerHandle {
    fn drop(&mut self) {
        self.shutdown_flag.store(true, AtomicOrdering::SeqCst);
    }
}

fn load_auth_store_from_storage(storage: &dyn StorageBackend) -> Result<RegistryAuthStore, String> {
    let mut store = RegistryAuthStore::default();
    if let Some((bytes, _)) = storage.get(USERS_META_KEY)? {
        let raw = String::from_utf8(bytes).map_err(|_| "users.json not UTF-8".to_string())?;
        store.load_users_json(&raw)?;
    }
    if let Some((bytes, _)) = storage.get(TOKENS_META_KEY)? {
        let raw = String::from_utf8(bytes).map_err(|_| "tokens.json not UTF-8".to_string())?;
        store.load_tokens_json(&raw)?;
    }
    if let Some((bytes, _)) = storage.get(OWNERS_META_KEY)? {
        let raw = String::from_utf8(bytes).map_err(|_| "owners.json not UTF-8".to_string())?;
        store.load_owners_json(&raw)?;
    }
    if let Some((bytes, _)) = storage.get(REVOKED_META_KEY)? {
        let raw =
            String::from_utf8(bytes).map_err(|_| "revoked_signers.json not UTF-8".to_string())?;
        store.load_revoked_json(&raw)?;
    }
    Ok(store)
}

fn persist_meta_cas(storage: &dyn StorageBackend, key: &str, json: &str) -> Result<(), String> {
    let etag_opt = storage.get(key)?.map(|(_, e)| e);
    match storage.put_if_match(
        key,
        json.as_bytes(),
        "application/json",
        etag_opt.as_deref(),
    ) {
        Ok(_) => Ok(()),
        Err(e) if e.starts_with("CAS conflict:") => {
            // Fallback atomic write under server write_lock on retry
            storage
                .put_atomic(key, json.as_bytes(), "application/json")
                .map(|_| ())
        }
        Err(e) => Err(e),
    }
}

fn save_auth_store_to_storage(
    storage: &dyn StorageBackend,
    store: &RegistryAuthStore,
) -> Result<(), String> {
    persist_meta_cas(storage, USERS_META_KEY, &store.users_to_json())?;
    persist_meta_cas(storage, TOKENS_META_KEY, &store.tokens_to_json())?;
    persist_meta_cas(storage, OWNERS_META_KEY, &store.owners_to_json())?;
    persist_meta_cas(storage, REVOKED_META_KEY, &store.revoked_to_json())?;
    Ok(())
}

fn sign_storage_indexes_if_configured(
    storage: &dyn StorageBackend,
    pkg_name: Option<&str>,
    root_seed: Option<&str>,
    revoked_signers: &[String],
) -> Result<(), String> {
    let Some(seed) = root_seed else {
        return Ok(());
    };
    if let Some(name) = pkg_name {
        let idx_key = format!("{name}/index.json");
        if let Some((bytes, _)) = storage.get(&idx_key)? {
            let sig = crate::trust::IndexSignature::sign_index_bytes(
                &format!("packages/{name}/index.json"),
                &bytes,
                revoked_signers.to_vec(),
                seed,
                None,
            )?;
            let sig_key = format!("{name}/index.json.sig");
            storage.put_atomic(&sig_key, sig.to_json().as_bytes(), "application/json")?;
        }
    }
    if let Some((bytes, _)) = storage.get("index.json")? {
        let sig = crate::trust::IndexSignature::sign_index_bytes(
            "index.json",
            &bytes,
            revoked_signers.to_vec(),
            seed,
            None,
        )?;
        storage.put_atomic(
            "index.json.sig",
            sig.to_json().as_bytes(),
            "application/json",
        )?;
    }
    Ok(())
}

fn store_release_in_storage(
    storage: &dyn StorageBackend,
    release: &PackageReleaseManifest,
    archive_bytes: &[u8],
    description: &str,
    root_seed: Option<&str>,
    revoked_signers: &[String],
) -> Result<(), String> {
    validate_package_name(&release.name)?;
    validate_package_version(&release.version)?;

    let archive_key = format!(
        "{}/{}/{}",
        release.name, release.version, release.archive_file
    );
    let sig_key = format!("{archive_key}.sig.json");
    if storage.exists(&archive_key)? || storage.exists(&sig_key)? {
        return Err(format!(
            "Version '{}@{}' is already published (published releases are immutable)",
            release.name, release.version
        ));
    }

    storage.put_atomic(&archive_key, archive_bytes, "application/octet-stream")?;
    storage.put_atomic(&sig_key, release.to_json().as_bytes(), "application/json")?;

    let now_ms = now_epoch_ms();
    let idx_key = format!("{}/index.json", release.name);
    let mut pkg_index = if let Some((bytes, _)) = storage.get(&idx_key)? {
        let raw = String::from_utf8(bytes).map_err(|_| "Package index not UTF-8".to_string())?;
        PackageIndex::from_json(&raw)?
    } else {
        PackageIndex {
            format_version: 2,
            name: release.name.clone(),
            description: description.to_string(),
            versions: Vec::new(),
            advisories: Vec::new(),
        }
    };
    if !description.trim().is_empty() {
        pkg_index.description = description.trim().to_string();
    }
    pkg_index.versions.retain(|v| v.version != release.version);
    pkg_index.versions.push(PackageVersionIndexEntry {
        version: release.version.clone(),
        yanked: false,
        archive_file: release.archive_file.clone(),
        archive_sha256: release.archive_sha256.clone(),
        tree_sha256: release.tree_sha256.clone(),
        signer_public_key: release.signer_public_key.clone().unwrap_or_default(),
        published_at_ms: now_ms,
        dependencies: release.dependencies.clone(),
    });
    storage.put_atomic(&idx_key, pkg_index.to_json().as_bytes(), "application/json")?;

    let mut catalog = if let Some((bytes, _)) = storage.get("index.json")? {
        let raw = String::from_utf8(bytes).map_err(|_| "Catalog index not UTF-8".to_string())?;
        GlobalCatalog::from_json(&raw)?
    } else {
        GlobalCatalog {
            format_version: 1,
            packages: Vec::new(),
        }
    };
    let latest = pkg_index
        .latest_non_yanked()
        .unwrap_or_else(|| release.version.clone());
    catalog.packages.retain(|p| p.name != release.name);
    catalog.packages.push(GlobalCatalogEntry {
        name: release.name.clone(),
        latest,
        description: pkg_index.description.clone(),
        versions_count: pkg_index.versions.len(),
        updated_at_ms: now_ms,
    });
    catalog.packages.sort_by(|a, b| a.name.cmp(&b.name));
    storage.put_atomic(
        "index.json",
        catalog.to_json().as_bytes(),
        "application/json",
    )?;

    sign_storage_indexes_if_configured(storage, Some(&release.name), root_seed, revoked_signers)?;
    Ok(())
}

fn yank_in_storage(
    storage: &dyn StorageBackend,
    pkg_name: &str,
    version: &str,
    yanked: bool,
    root_seed: Option<&str>,
    revoked_signers: &[String],
) -> Result<(), String> {
    validate_package_name(pkg_name)?;
    validate_package_version(version)?;
    let idx_key = format!("{pkg_name}/index.json");
    let Some((bytes, _)) = storage.get(&idx_key)? else {
        return Err(format!("Package '{pkg_name}' not found in registry"));
    };
    let raw = String::from_utf8(bytes).map_err(|_| "Index not UTF-8".to_string())?;
    let mut pkg_index = PackageIndex::from_json(&raw)?;
    let mut found = false;
    for entry in &mut pkg_index.versions {
        if entry.version == version {
            entry.yanked = yanked;
            found = true;
        }
    }
    if !found {
        return Err(format!(
            "Version '{pkg_name}@{version}' not found in registry"
        ));
    }
    storage.put_atomic(&idx_key, pkg_index.to_json().as_bytes(), "application/json")?;

    if let Some((cat_bytes, _)) = storage.get("index.json")? {
        if let Ok(cat_raw) = String::from_utf8(cat_bytes) {
            if let Ok(mut catalog) = GlobalCatalog::from_json(&cat_raw) {
                let latest = pkg_index.latest_non_yanked().unwrap_or_default();
                for p in &mut catalog.packages {
                    if p.name == pkg_name {
                        p.latest = latest.clone();
                        p.updated_at_ms = now_epoch_ms();
                    }
                }
                let _ = storage.put_atomic(
                    "index.json",
                    catalog.to_json().as_bytes(),
                    "application/json",
                );
            }
        }
    }
    sign_storage_indexes_if_configured(storage, Some(pkg_name), root_seed, revoked_signers)?;
    Ok(())
}

fn add_advisory_in_storage(
    storage: &dyn StorageBackend,
    pkg_name: &str,
    advisory: SecurityAdvisory,
    root_seed: Option<&str>,
    revoked_signers: &[String],
) -> Result<(), String> {
    validate_package_name(pkg_name)?;
    let idx_key = format!("{pkg_name}/index.json");
    let Some((bytes, _)) = storage.get(&idx_key)? else {
        return Err(format!("Package '{pkg_name}' not found in registry"));
    };
    let raw = String::from_utf8(bytes).map_err(|_| "Index not UTF-8".to_string())?;
    let mut pkg_index = PackageIndex::from_json(&raw)?;
    pkg_index.advisories.retain(|a| a.id != advisory.id);
    pkg_index.advisories.push(advisory);
    storage.put_atomic(&idx_key, pkg_index.to_json().as_bytes(), "application/json")?;
    sign_storage_indexes_if_configured(storage, Some(pkg_name), root_seed, revoked_signers)?;
    Ok(())
}

fn search_storage(
    storage: &dyn StorageBackend,
    query: &str,
) -> Result<Vec<GlobalCatalogEntry>, String> {
    let Some((bytes, _)) = storage.get("index.json")? else {
        return Ok(Vec::new());
    };
    let raw = String::from_utf8(bytes).map_err(|_| "Catalog not UTF-8".to_string())?;
    let catalog = GlobalCatalog::from_json(&raw)?;
    let q_lower = query.trim().to_ascii_lowercase();
    if q_lower.is_empty() {
        return Ok(catalog.packages);
    }
    Ok(catalog
        .packages
        .into_iter()
        .filter(|p| {
            p.name.to_ascii_lowercase().contains(&q_lower)
                || p.description.to_ascii_lowercase().contains(&q_lower)
        })
        .collect())
}

fn info_storage_package(
    storage: &dyn StorageBackend,
    pkg_name: &str,
) -> Result<PackageIndex, String> {
    validate_package_name(pkg_name)?;
    let idx_key = format!("{pkg_name}/index.json");
    let Some((bytes, _)) = storage.get(&idx_key)? else {
        return Err(format!("Package '{pkg_name}' not found in registry"));
    };
    let raw = String::from_utf8(bytes).map_err(|_| "Package index not UTF-8".to_string())?;
    PackageIndex::from_json(&raw)
}

fn append_audit_event(
    state: &RegistryServerState,
    event: &str,
    actor: &str,
    ip: &str,
    target: &str,
    status: u16,
) {
    let mut m = HashMap::new();
    m.insert(
        "ts_ms".to_string(),
        JsonValue::Number(now_epoch_ms() as f64),
    );
    m.insert("event".to_string(), JsonValue::String(event.to_string()));
    m.insert("actor".to_string(), JsonValue::String(actor.to_string()));
    m.insert("ip".to_string(), JsonValue::String(ip.to_string()));
    m.insert("target".to_string(), JsonValue::String(target.to_string()));
    m.insert("status".to_string(), JsonValue::Number(f64::from(status)));
    let line = JsonValue::Object(m).to_json_string();
    let _ = state.storage.append_line(AUDIT_LOG_KEY, &line);
}

fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn render_portal_index_html(catalog: &GlobalCatalog, query: &str) -> String {
    let q_esc = escape_html(query);
    let mut cards = String::new();
    for p in &catalog.packages {
        let name = escape_html(&p.name);
        let latest = escape_html(&p.latest);
        let desc = if p.description.is_empty() {
            "Syntra community package".to_string()
        } else {
            escape_html(&p.description)
        };
        cards.push_str(&format!(
            "<a class=\"card\" href=\"/packages/{name}\">\
             <div class=\"card-head\"><strong>{name}</strong><span class=\"badge\">v{latest}</span></div>\
             <p>{desc}</p>\
             <div class=\"meta\">{} release(s) &middot; Ed25519 verified</div>\
             </a>",
            p.versions_count
        ));
    }
    if cards.is_empty() {
        cards.push_str("<div class=\"empty\">No packages match this query yet. Publish one with <code>syn publish --registry &lt;url&gt; --sign-key &lt;key&gt;</code>.</div>");
    }
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>Syntra Package Registry</title>\
         <style>\
         body{{font-family:system-ui,-apple-system,sans-serif;background:#0b1020;color:#e5e7eb;margin:0;padding:2rem;}}\
         .wrap{{max-width:900px;margin:0 auto;}}\
         h1{{margin:0 0 .25rem;font-size:1.9rem;color:#fff;}}\
         .sub{{color:#94a3b8;margin-bottom:1.5rem;}}\
         form{{display:flex;gap:.5rem;margin-bottom:1.5rem;}}\
         input{{flex:1;padding:.7rem 1rem;border-radius:8px;border:1px solid #334155;background:#111827;color:#fff;font-size:1rem;}}\
         button{{padding:.7rem 1.2rem;border-radius:8px;border:0;background:#6366f1;color:#fff;font-weight:600;cursor:pointer;}}\
         .grid{{display:grid;gap:1rem;}}\
         .card{{display:block;text-decoration:none;color:inherit;background:#111827;border:1px solid #1f2937;border-radius:10px;padding:1rem 1.2rem;}}\
         .card:hover{{border-color:#6366f1;}}\
         .card-head{{display:flex;justify-content:space-between;align-items:center;margin-bottom:.4rem;}}\
         .badge{{background:#1e1b4b;color:#a5b4fc;padding:.15rem .55rem;border-radius:999px;font-size:.85rem;}}\
         .meta{{color:#94a3b8;font-size:.85rem;margin-top:.5rem;}}\
         .empty{{background:#111827;border:1px dashed #334155;border-radius:10px;padding:1.5rem;color:#94a3b8;}}\
         code{{background:#1e293b;padding:.15rem .35rem;border-radius:4px;}}\
         </style></head><body><div class=\"wrap\">\
         <h1>Syntra Package Registry</h1>\
         <div class=\"sub\">Cryptographically signed Ed25519 packages for the Syntra ecosystem</div>\
         <form method=\"get\" action=\"/\"><input name=\"q\" value=\"{q_esc}\" placeholder=\"Search packages...\"><button type=\"submit\">Search</button></form>\
         <div class=\"grid\">{cards}</div>\
         </div></body></html>"
    )
}

fn render_portal_package_html(pkg: &PackageIndex) -> String {
    let name = escape_html(&pkg.name);
    let desc = if pkg.description.is_empty() {
        "Syntra community package".to_string()
    } else {
        escape_html(&pkg.description)
    };
    let latest = escape_html(&pkg.latest_non_yanked().unwrap_or_default());
    let mut rows = String::new();
    for v in pkg.versions.iter().rev() {
        let ver = escape_html(&v.version);
        let sha = escape_html(&v.archive_sha256);
        let signer = escape_html(&v.signer_public_key);
        let status = if v.yanked {
            "<span class=\"yanked\">YANKED</span>"
        } else {
            "<span class=\"ok\">ACTIVE</span>"
        };
        rows.push_str(&format!(
            "<tr><td><code>{ver}</code></td><td>{status}</td><td><code>{}</code></td><td><code>{}</code></td></tr>",
            &sha[..sha.len().min(16)],
            &signer[..signer.len().min(16)]
        ));
    }
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>{name} — Syntra Package Registry</title>\
         <style>\
         body{{font-family:system-ui,-apple-system,sans-serif;background:#0b1020;color:#e5e7eb;margin:0;padding:2rem;}}\
         .wrap{{max-width:900px;margin:0 auto;}} a{{color:#818cf8;}}\
         pre{{background:#111827;border:1px solid #1f2937;padding:1rem;border-radius:8px;overflow:auto;}}\
         table{{width:100%;border-collapse:collapse;background:#111827;border-radius:8px;overflow:hidden;}}\
         th,td{{padding:.65rem .9rem;border-bottom:1px solid #1f2937;text-align:left;}}\
         .ok{{color:#34d399;font-weight:600;}} .yanked{{color:#f87171;font-weight:600;}}\
         </style></head><body><div class=\"wrap\">\
         <p><a href=\"/\">&larr; Back to registry</a></p>\
         <h1>{name}</h1><p>{desc}</p>\
         <h3>Install in <code>Package.syn</code></h3>\
         <pre>dependencies = [\n    Dependency.version(\"{name}\", \"^{latest}\")\n]</pre>\
         <h3>Published Releases</h3>\
         <table><thead><tr><th>Version</th><th>Status</th><th>Archive SHA-256</th><th>Ed25519 Signer</th></tr></thead><tbody>{rows}</tbody></table>\
         </div></body></html>"
    )
}

fn send_http_response_ext(
    stream: &mut dyn Write,
    status: u16,
    reason: &str,
    content_type: &str,
    extra_headers: &[(&str, &str)],
    body: &[u8],
    is_head: bool,
) {
    let mut head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nX-Content-Type-Options: nosniff\r\n",
        body.len()
    );
    for (k, v) in extra_headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("Connection: close\r\n\r\n");
    let _ = stream.write_all(head.as_bytes());
    if !is_head && !body.is_empty() {
        let _ = stream.write_all(body);
    }
    let _ = stream.flush();
}

fn send_http_response(
    stream: &mut dyn Write,
    status: u16,
    reason: &str,
    content_type: &str,
    body: &[u8],
) {
    send_http_response_ext(stream, status, reason, content_type, &[], body, false);
}

struct IncomingHttpRequest {
    method: String,
    target: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn read_http_request<S: Read>(
    stream: &mut S,
    set_body_timeout: impl FnOnce(&mut S),
) -> Result<IncomingHttpRequest, (u16, String)> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let header_end;
    let header_deadline = Instant::now() + HTTP_HEADER_TIMEOUT;
    loop {
        if Instant::now() > header_deadline {
            return Err((
                408,
                "Request Header Timeout (Slowloris protection)".to_string(),
            ));
        }
        let n = match stream.read(&mut chunk) {
            Ok(n) => n,
            Err(e)
                if e.kind() == io::ErrorKind::TimedOut || e.kind() == io::ErrorKind::WouldBlock =>
            {
                return Err((408, "Request Header Timeout".to_string()));
            }
            Err(e) => return Err((400, format!("Failed reading request: {e}"))),
        };
        if n == 0 {
            return Err((400, "Empty HTTP request".to_string()));
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if buf.len() > MAX_HTTP_HEADER_BYTES {
            return Err((431, "Request headers too large".to_string()));
        }
    }

    set_body_timeout(stream);

    let head_str = std::str::from_utf8(&buf[..header_end - 4])
        .map_err(|_| (400, "Non-UTF8 request headers".to_string()))?;
    let mut lines = head_str.split("\r\n");
    let req_line = lines
        .next()
        .ok_or_else(|| (400, "Missing request line".to_string()))?;
    let mut parts = req_line.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| (400, "Missing HTTP method".to_string()))?
        .to_string();
    let target = parts
        .next()
        .ok_or_else(|| (400, "Missing request target".to_string()))?
        .to_string();

    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let content_len = match headers.get("content-length") {
        Some(v) => v
            .parse::<usize>()
            .map_err(|_| (400, "Invalid Content-Length header".to_string()))?,
        None => 0,
    };
    if content_len > MAX_HTTP_BODY_BYTES {
        return Err((413, "Request payload exceeds 64 MiB limit".to_string()));
    }

    let mut body = buf[header_end..].to_vec();
    while body.len() < content_len {
        let n = stream
            .read(&mut chunk)
            .map_err(|e| (400, format!("Failed reading request body: {e}")))?;
        if n == 0 {
            return Err((400, "Truncated request body".to_string()));
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(content_len);

    Ok(IncomingHttpRequest {
        method,
        target,
        headers,
        body,
    })
}

fn authenticate_request(
    state: &RegistryServerState,
    headers: &HashMap<String, String>,
) -> Option<AuthPrincipal> {
    let store = state.auth_store.read().unwrap_or_else(|e| e.into_inner());
    let auth_configured =
        state.auth_token.is_some() || !store.users.is_empty() || !store.tokens.is_empty();
    if !auth_configured {
        return Some(AuthPrincipal::legacy_admin());
    }
    let auth = headers.get("authorization")?;
    let provided = auth.strip_prefix("Bearer ").map(str::trim)?;
    store.authenticate_bearer(provided, state.auth_token.as_deref())
}

fn extract_client_ip(
    peer_ip: &str,
    headers: &HashMap<String, String>,
    trust_proxy: bool,
) -> String {
    if trust_proxy {
        if let Some(cf) = headers.get("cf-connecting-ip").map(|s| s.trim()) {
            if !cf.is_empty() {
                return cf.to_string();
            }
        }
        if let Some(xff) = headers.get("x-forwarded-for") {
            if let Some(first) = xff.split(',').next().map(str::trim) {
                if !first.is_empty() {
                    return first.to_string();
                }
            }
        }
    }
    peer_ip.to_string()
}

fn handle_registry_connection<S: Read + Write>(
    mut stream: S,
    peer_ip: &str,
    state: &RegistryServerState,
    set_body_timeout: impl FnOnce(&mut S),
) {
    state
        .metrics
        .requests_total
        .fetch_add(1, AtomicOrdering::Relaxed);
    let req = match read_http_request(&mut stream, set_body_timeout) {
        Ok(r) => r,
        Err((code, msg)) => {
            let reason = if code == 408 {
                "Request Timeout"
            } else {
                "Bad Request"
            };
            send_http_response(
                &mut stream,
                code,
                reason,
                "text/plain; charset=utf-8",
                msg.as_bytes(),
            );
            return;
        }
    };

    let client_ip = extract_client_ip(peer_ip, &req.headers, state.trust_proxy);
    let (path, query_str) = match req.target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (req.target.as_str(), ""),
    };
    if path.contains("..") || path.contains('\\') || path.contains('\0') {
        send_http_response(
            &mut stream,
            400,
            "Bad Request",
            "text/plain; charset=utf-8",
            b"Invalid path",
        );
        return;
    }

    // Observability endpoints bypass rate limiting so probes & Prometheus scrapes always succeed
    if (req.method == "GET" || req.method == "HEAD") && path == "/healthz" {
        let is_head = req.method == "HEAD";
        match state.storage.health_check() {
            Ok(()) => {
                let body = format!(
                    "{{\"status\":\"ok\",\"storage\":\"{}\"}}",
                    state.storage.description().replace('"', "\\\"")
                );
                send_http_response_ext(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    &[],
                    body.as_bytes(),
                    is_head,
                );
            }
            Err(e) => {
                send_http_response_ext(
                    &mut stream,
                    503,
                    "Service Unavailable",
                    "text/plain",
                    &[],
                    e.as_bytes(),
                    is_head,
                );
            }
        }
        return;
    }
    if (req.method == "GET" || req.method == "HEAD") && path == "/metrics" {
        let is_head = req.method == "HEAD";
        let m = &state.metrics;
        let body = format!(
            "# HELP syntra_registry_requests_total Total HTTP requests handled\n\
             # TYPE syntra_registry_requests_total counter\n\
             syntra_registry_requests_total {}\n\
             # HELP syntra_registry_publish_total Total packages published\n\
             # TYPE syntra_registry_publish_total counter\n\
             syntra_registry_publish_total {}\n\
             # HELP syntra_registry_download_total Total package downloads served\n\
             # TYPE syntra_registry_download_total counter\n\
             syntra_registry_download_total {}\n\
             # HELP syntra_registry_rate_limited_total Requests rejected with HTTP 429\n\
             # TYPE syntra_registry_rate_limited_total counter\n\
             syntra_registry_rate_limited_total {}\n\
             # HELP syntra_registry_auth_failures_total Requests rejected with HTTP 401/403\n\
             # TYPE syntra_registry_auth_failures_total counter\n\
             syntra_registry_auth_failures_total {}\n\
             # HELP syntra_registry_active_workers Currently busy worker threads\n\
             # TYPE syntra_registry_active_workers gauge\n\
             syntra_registry_active_workers {}\n",
            m.requests_total.load(AtomicOrdering::Relaxed),
            m.publish_total.load(AtomicOrdering::Relaxed),
            m.download_total.load(AtomicOrdering::Relaxed),
            m.rate_limited_total.load(AtomicOrdering::Relaxed),
            m.auth_failures_total.load(AtomicOrdering::Relaxed),
            m.active_workers.load(AtomicOrdering::Relaxed),
        );
        send_http_response_ext(
            &mut stream,
            200,
            "OK",
            "text/plain; version=0.0.4; charset=utf-8",
            &[],
            body.as_bytes(),
            is_head,
        );
        return;
    }

    // Sliding-window rate limit check (per client IP)
    let (allowed, rl_limit, rl_rem) = state.rate_limiter.check(&client_ip);
    let rl_limit_s = rl_limit.to_string();
    let rl_rem_s = rl_rem.to_string();
    if !allowed {
        state
            .metrics
            .rate_limited_total
            .fetch_add(1, AtomicOrdering::Relaxed);
        send_http_response_ext(
            &mut stream,
            429,
            "Too Many Requests",
            "text/plain",
            &[
                ("Retry-After", "60"),
                ("X-RateLimit-Limit", &rl_limit_s),
                ("X-RateLimit-Remaining", "0"),
            ],
            b"Rate limit exceeded",
            req.method == "HEAD",
        );
        return;
    }

    let query_param = |key: &str| -> String {
        for pair in query_str.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                if k == key {
                    return percent_decode(v);
                }
            }
        }
        String::new()
    };

    let segs: Vec<&str> = path
        .trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();

    fn split_pkg_tail<'a>(slice: &[&'a str]) -> Option<(String, Vec<&'a str>)> {
        if let Some((&first, rest)) = slice.split_first() {
            if first.starts_with('@') {
                let (&second, tail) = rest.split_first()?;
                return Some((format!("{first}/{second}"), tail.to_vec()));
            }
            return Some((first.to_string(), rest.to_vec()));
        }
        None
    }

    let is_head = req.method == "HEAD";
    let is_read = req.method == "GET" || is_head;

    // 1. Web portal root
    if is_read && segs.is_empty() {
        let q = query_param("q");
        let packages = search_storage(state.storage.as_ref(), &q).unwrap_or_default();
        let catalog = GlobalCatalog {
            format_version: 1,
            packages,
        };
        let html = render_portal_index_html(&catalog, &q);
        send_http_response_ext(
            &mut stream,
            200,
            "OK",
            "text/html; charset=utf-8",
            &[],
            html.as_bytes(),
            is_head,
        );
        return;
    }

    // 2. Global catalog JSON (`GET/HEAD /index.json` with ETag / 304) and `/index.json.sig`
    if is_read && segs == ["index.json"] {
        let (body, etag) = match state.storage.get("index.json") {
            Ok(Some((b, e))) => (b, e),
            _ => {
                let empty = GlobalCatalog {
                    format_version: 1,
                    packages: Vec::new(),
                }
                .to_json()
                .into_bytes();
                let et = format!("\"{}\"", hash_bytes_sha256(&empty));
                (empty, et)
            }
        };
        if req
            .headers
            .get("if-none-match")
            .is_some_and(|inm| inm.trim() == etag)
        {
            send_http_response_ext(
                &mut stream,
                304,
                "Not Modified",
                "application/json",
                &[("ETag", &etag), ("Cache-Control", "public, max-age=60")],
                b"",
                true,
            );
            return;
        }
        send_http_response_ext(
            &mut stream,
            200,
            "OK",
            "application/json",
            &[("ETag", &etag), ("Cache-Control", "public, max-age=60")],
            &body,
            is_head,
        );
        return;
    }
    if is_read && segs == ["index.json.sig"] {
        match state.storage.get("index.json.sig") {
            Ok(Some((bytes, etag))) => {
                send_http_response_ext(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    &[("ETag", &etag)],
                    &bytes,
                    is_head,
                );
            }
            _ => send_http_response_ext(
                &mut stream,
                404,
                "Not Found",
                "text/plain",
                &[],
                b"Index signature not found",
                is_head,
            ),
        }
        return;
    }

    // 3. Search API JSON
    if is_read && segs == ["api", "v1", "search"] {
        let q = query_param("q");
        match search_storage(state.storage.as_ref(), &q) {
            Ok(packages) => {
                let json = GlobalCatalog {
                    format_version: 1,
                    packages,
                }
                .to_json();
                send_http_response_ext(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    &[],
                    json.as_bytes(),
                    is_head,
                );
            }
            Err(e) => send_http_response_ext(
                &mut stream,
                500,
                "Internal Server Error",
                "text/plain",
                &[],
                e.as_bytes(),
                is_head,
            ),
        }
        return;
    }

    // 4. Phase 4 Admin & Token API routes (`/api/v1/admin/*`, `/api/v1/tokens*`)
    if req.method == "POST" && segs == ["api", "v1", "admin", "users"] {
        let Some(actor) = authenticate_request(state, &req.headers) else {
            state
                .metrics
                .auth_failures_total
                .fetch_add(1, AtomicOrdering::Relaxed);
            append_audit_event(
                state,
                "admin.user.add",
                "anonymous",
                &client_ip,
                "users",
                401,
            );
            send_http_response(
                &mut stream,
                401,
                "Unauthorized",
                "text/plain",
                b"Unauthorized",
            );
            return;
        };
        if !actor.is_admin() {
            state
                .metrics
                .auth_failures_total
                .fetch_add(1, AtomicOrdering::Relaxed);
            append_audit_event(
                state,
                "admin.user.add",
                &actor.username,
                &client_ip,
                "users",
                403,
            );
            send_http_response(
                &mut stream,
                403,
                "Forbidden",
                "text/plain",
                b"Admin role required",
            );
            return;
        }
        let body_str = String::from_utf8_lossy(&req.body);
        let Ok(parsed) = JsonParser::parse(&body_str) else {
            send_http_response(
                &mut stream,
                400,
                "Bad Request",
                "text/plain",
                b"Invalid JSON",
            );
            return;
        };
        let Some(obj) = parsed.as_object() else {
            send_http_response(
                &mut stream,
                400,
                "Bad Request",
                "text/plain",
                b"Expected JSON object",
            );
            return;
        };
        let username = obj.get("username").and_then(|v| v.as_str()).unwrap_or("");
        let role = obj.get("role").and_then(|v| v.as_str()).unwrap_or("user");
        let orgs: Vec<String> = obj
            .get("orgs")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();

        let _guard = state.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut store = state.auth_store.write().unwrap_or_else(|e| e.into_inner());
        match store.add_or_update_user(username, role, orgs) {
            Ok(user) => {
                if let Err(e) = save_auth_store_to_storage(state.storage.as_ref(), &store) {
                    send_http_response(
                        &mut stream,
                        500,
                        "Internal Server Error",
                        "text/plain",
                        e.as_bytes(),
                    );
                    return;
                }
                append_audit_event(
                    state,
                    "admin.user.add",
                    &actor.username,
                    &client_ip,
                    &user.username,
                    201,
                );
                let resp = format!(
                    "{{\"status\":\"ok\",\"username\":\"{}\",\"role\":\"{}\"}}",
                    user.username, user.role
                );
                send_http_response(
                    &mut stream,
                    201,
                    "Created",
                    "application/json",
                    resp.as_bytes(),
                );
            }
            Err(e) => {
                send_http_response(&mut stream, 400, "Bad Request", "text/plain", e.as_bytes())
            }
        }
        return;
    }

    if req.method == "POST" && segs == ["api", "v1", "admin", "revoked-signers"] {
        let Some(actor) = authenticate_request(state, &req.headers) else {
            state
                .metrics
                .auth_failures_total
                .fetch_add(1, AtomicOrdering::Relaxed);
            send_http_response(
                &mut stream,
                401,
                "Unauthorized",
                "text/plain",
                b"Unauthorized",
            );
            return;
        };
        if !actor.is_admin() {
            state
                .metrics
                .auth_failures_total
                .fetch_add(1, AtomicOrdering::Relaxed);
            send_http_response(
                &mut stream,
                403,
                "Forbidden",
                "text/plain",
                b"Admin role required",
            );
            return;
        }
        let body_str = String::from_utf8_lossy(&req.body);
        let pub_hex = JsonParser::parse(&body_str)
            .ok()
            .and_then(|v| {
                v.as_object()
                    .and_then(|o| o.get("signer_public_key"))
                    .and_then(|s| s.as_str())
                    .map(str::to_string)
            })
            .unwrap_or_default();
        let _guard = state.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut store = state.auth_store.write().unwrap_or_else(|e| e.into_inner());
        match store.revoke_signer_globally(&pub_hex) {
            Ok(()) => {
                let _ = save_auth_store_to_storage(state.storage.as_ref(), &store);
                let _ = sign_storage_indexes_if_configured(
                    state.storage.as_ref(),
                    None,
                    state.root_sign_seed.as_deref(),
                    &store.revoked_signers,
                );
                append_audit_event(
                    state,
                    "admin.signer.revoke",
                    &actor.username,
                    &client_ip,
                    &pub_hex,
                    200,
                );
                send_http_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    b"{\"status\":\"revoked\"}",
                );
            }
            Err(e) => {
                send_http_response(&mut stream, 400, "Bad Request", "text/plain", e.as_bytes())
            }
        }
        return;
    }

    if req.method == "POST" && segs == ["api", "v1", "admin", "advisories"] {
        let Some(actor) = authenticate_request(state, &req.headers) else {
            state
                .metrics
                .auth_failures_total
                .fetch_add(1, AtomicOrdering::Relaxed);
            send_http_response(
                &mut stream,
                401,
                "Unauthorized",
                "text/plain",
                b"Unauthorized",
            );
            return;
        };
        if !actor.is_admin() {
            state
                .metrics
                .auth_failures_total
                .fetch_add(1, AtomicOrdering::Relaxed);
            send_http_response(
                &mut stream,
                403,
                "Forbidden",
                "text/plain",
                b"Admin role required",
            );
            return;
        }
        let body_str = String::from_utf8_lossy(&req.body);
        let Ok(parsed) = JsonParser::parse(&body_str) else {
            send_http_response(
                &mut stream,
                400,
                "Bad Request",
                "text/plain",
                b"Invalid JSON",
            );
            return;
        };
        let Some(obj) = parsed.as_object() else {
            send_http_response(
                &mut stream,
                400,
                "Bad Request",
                "text/plain",
                b"Expected object",
            );
            return;
        };
        let pkg = obj.get("package").and_then(|v| v.as_str()).unwrap_or("");
        let adv = SecurityAdvisory {
            id: obj
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            severity: obj
                .get("severity")
                .and_then(|v| v.as_str())
                .unwrap_or("high")
                .to_string(),
            affected_req: obj
                .get("affected_req")
                .and_then(|v| v.as_str())
                .unwrap_or("*")
                .to_string(),
            title: obj
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            url: obj
                .get("url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
        };
        if pkg.is_empty() || adv.id.is_empty() {
            send_http_response(
                &mut stream,
                400,
                "Bad Request",
                "text/plain",
                b"Missing package or advisory id",
            );
            return;
        }
        let _guard = state.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        let revoked = state
            .auth_store
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .revoked_signers
            .clone();
        match add_advisory_in_storage(
            state.storage.as_ref(),
            pkg,
            adv.clone(),
            state.root_sign_seed.as_deref(),
            &revoked,
        ) {
            Ok(()) => {
                append_audit_event(
                    state,
                    "admin.advisory.add",
                    &actor.username,
                    &client_ip,
                    &format!("{pkg}:{}", adv.id),
                    201,
                );
                send_http_response(
                    &mut stream,
                    201,
                    "Created",
                    "application/json",
                    b"{\"status\":\"created\"}",
                );
            }
            Err(e) if e.contains("not found") => {
                send_http_response(&mut stream, 404, "Not Found", "text/plain", e.as_bytes());
            }
            Err(e) => {
                send_http_response(&mut stream, 400, "Bad Request", "text/plain", e.as_bytes())
            }
        }
        return;
    }

    if segs == ["api", "v1", "tokens"] {
        let Some(actor) = authenticate_request(state, &req.headers) else {
            state
                .metrics
                .auth_failures_total
                .fetch_add(1, AtomicOrdering::Relaxed);
            send_http_response(
                &mut stream,
                401,
                "Unauthorized",
                "text/plain",
                b"Unauthorized",
            );
            return;
        };
        if req.method == "GET" {
            let store = state.auth_store.read().unwrap_or_else(|e| e.into_inner());
            let items: Vec<JsonValue> = store
                .tokens
                .iter()
                .filter(|t| actor.is_admin() || t.username == actor.username)
                .map(|t| {
                    let mut m = HashMap::new();
                    m.insert("id".to_string(), JsonValue::String(t.id.clone()));
                    m.insert(
                        "username".to_string(),
                        JsonValue::String(t.username.clone()),
                    );
                    m.insert("name".to_string(), JsonValue::String(t.name.clone()));
                    m.insert(
                        "scopes".to_string(),
                        JsonValue::Array(
                            t.scopes
                                .iter()
                                .map(|s| JsonValue::String(s.clone()))
                                .collect(),
                        ),
                    );
                    m.insert("revoked".to_string(), JsonValue::Bool(t.revoked));
                    JsonValue::Object(m)
                })
                .collect();
            let mut root = HashMap::new();
            root.insert("tokens".to_string(), JsonValue::Array(items));
            let json = JsonValue::Object(root).to_json_string();
            send_http_response(&mut stream, 200, "OK", "application/json", json.as_bytes());
            return;
        }
        if req.method == "POST" {
            let body_str = String::from_utf8_lossy(&req.body);
            let parsed = JsonParser::parse(&body_str).unwrap_or(JsonValue::Object(HashMap::new()));
            let obj = parsed.as_object();
            let target_user = obj
                .and_then(|o| o.get("username"))
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| actor.username.clone());
            if target_user != actor.username && !actor.is_admin() {
                state
                    .metrics
                    .auth_failures_total
                    .fetch_add(1, AtomicOrdering::Relaxed);
                send_http_response(
                    &mut stream,
                    403,
                    "Forbidden",
                    "text/plain",
                    b"Cannot mint tokens for another user",
                );
                return;
            }
            let name = obj
                .and_then(|o| o.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("default");
            let scopes: Vec<String> = obj
                .and_then(|o| o.get("scopes"))
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_else(|| vec!["publish".to_string()]);
            let packages: Vec<String> = obj
                .and_then(|o| o.get("packages"))
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let ttl_days = obj
                .and_then(|o| o.get("ttl_days"))
                .and_then(|v| v.as_i64())
                .and_then(|n| u64::try_from(n).ok());

            let _guard = state.write_lock.lock().unwrap_or_else(|e| e.into_inner());
            let mut store = state.auth_store.write().unwrap_or_else(|e| e.into_inner());
            match store.create_token(&target_user, name, scopes, packages, ttl_days) {
                Ok((rec, raw_secret)) => {
                    if let Err(e) = save_auth_store_to_storage(state.storage.as_ref(), &store) {
                        send_http_response(
                            &mut stream,
                            500,
                            "Internal Server Error",
                            "text/plain",
                            e.as_bytes(),
                        );
                        return;
                    }
                    append_audit_event(
                        state,
                        "token.create",
                        &actor.username,
                        &client_ip,
                        &rec.id,
                        201,
                    );
                    let mut m = HashMap::new();
                    m.insert("id".to_string(), JsonValue::String(rec.id));
                    m.insert("username".to_string(), JsonValue::String(rec.username));
                    m.insert("token".to_string(), JsonValue::String(raw_secret));
                    m.insert(
                        "scopes".to_string(),
                        JsonValue::Array(rec.scopes.into_iter().map(JsonValue::String).collect()),
                    );
                    let resp = JsonValue::Object(m).to_json_string();
                    send_http_response(
                        &mut stream,
                        201,
                        "Created",
                        "application/json",
                        resp.as_bytes(),
                    );
                }
                Err(e) => {
                    send_http_response(&mut stream, 400, "Bad Request", "text/plain", e.as_bytes())
                }
            }
            return;
        }
    }

    if req.method == "DELETE"
        && segs.len() == 4
        && segs[0] == "api"
        && segs[1] == "v1"
        && segs[2] == "tokens"
    {
        let token_id = segs[3];
        let Some(actor) = authenticate_request(state, &req.headers) else {
            state
                .metrics
                .auth_failures_total
                .fetch_add(1, AtomicOrdering::Relaxed);
            send_http_response(
                &mut stream,
                401,
                "Unauthorized",
                "text/plain",
                b"Unauthorized",
            );
            return;
        };
        let _guard = state.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut store = state.auth_store.write().unwrap_or_else(|e| e.into_inner());
        match store.revoke_token(token_id, &actor) {
            Ok(()) => {
                let _ = save_auth_store_to_storage(state.storage.as_ref(), &store);
                append_audit_event(
                    state,
                    "token.revoke",
                    &actor.username,
                    &client_ip,
                    token_id,
                    200,
                );
                send_http_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    b"{\"status\":\"revoked\"}",
                );
            }
            Err(e) if e.starts_with("Forbidden") => {
                state
                    .metrics
                    .auth_failures_total
                    .fetch_add(1, AtomicOrdering::Relaxed);
                send_http_response(&mut stream, 403, "Forbidden", "text/plain", e.as_bytes());
            }
            Err(e) => send_http_response(&mut stream, 404, "Not Found", "text/plain", e.as_bytes()),
        }
        return;
    }

    // 5. Authenticated Package API routes under `/api/v1/packages/<pkg>/...`
    if segs.len() >= 4 && segs[0] == "api" && segs[1] == "v1" && segs[2] == "packages" {
        if let Some((pkg_name, tail)) = split_pkg_tail(&segs[3..]) {
            match (req.method.as_str(), tail.as_slice()) {
                ("GET", ["owners"]) => {
                    let store = state.auth_store.read().unwrap_or_else(|e| e.into_inner());
                    let (owners, signers) = match store.owners.get(&pkg_name) {
                        Some(rec) => (rec.owners.clone(), rec.allowed_signers.clone()),
                        None => (Vec::new(), Vec::new()),
                    };
                    let mut m = HashMap::new();
                    m.insert("name".to_string(), JsonValue::String(pkg_name));
                    m.insert(
                        "owners".to_string(),
                        JsonValue::Array(owners.into_iter().map(JsonValue::String).collect()),
                    );
                    m.insert(
                        "allowed_signers".to_string(),
                        JsonValue::Array(signers.into_iter().map(JsonValue::String).collect()),
                    );
                    let json = JsonValue::Object(m).to_json_string();
                    send_http_response(&mut stream, 200, "OK", "application/json", json.as_bytes());
                    return;
                }
                ("POST", ["owners"]) => {
                    let Some(actor) = authenticate_request(state, &req.headers) else {
                        state
                            .metrics
                            .auth_failures_total
                            .fetch_add(1, AtomicOrdering::Relaxed);
                        send_http_response(
                            &mut stream,
                            401,
                            "Unauthorized",
                            "text/plain",
                            b"Unauthorized",
                        );
                        return;
                    };
                    let body_str = String::from_utf8_lossy(&req.body);
                    let new_owner = JsonParser::parse(&body_str)
                        .ok()
                        .and_then(|v| {
                            v.as_object()
                                .and_then(|o| o.get("username"))
                                .and_then(|s| s.as_str())
                                .map(str::to_string)
                        })
                        .unwrap_or_default();
                    let _guard = state.write_lock.lock().unwrap_or_else(|e| e.into_inner());
                    let mut store = state.auth_store.write().unwrap_or_else(|e| e.into_inner());
                    if let Err((code, msg)) = store.authorize_owner_mutation(&actor, &pkg_name) {
                        state
                            .metrics
                            .auth_failures_total
                            .fetch_add(1, AtomicOrdering::Relaxed);
                        append_audit_event(
                            state,
                            "owner.add",
                            &actor.username,
                            &client_ip,
                            &pkg_name,
                            code,
                        );
                        send_http_response(
                            &mut stream,
                            code,
                            "Forbidden",
                            "text/plain",
                            msg.as_bytes(),
                        );
                        return;
                    }
                    match store.add_owner(&pkg_name, &new_owner) {
                        Ok(()) => {
                            let _ = save_auth_store_to_storage(state.storage.as_ref(), &store);
                            append_audit_event(
                                state,
                                "owner.add",
                                &actor.username,
                                &client_ip,
                                &format!("{pkg_name}:{new_owner}"),
                                200,
                            );
                            send_http_response(
                                &mut stream,
                                200,
                                "OK",
                                "application/json",
                                b"{\"status\":\"ok\"}",
                            );
                        }
                        Err(e) => send_http_response(
                            &mut stream,
                            400,
                            "Bad Request",
                            "text/plain",
                            e.as_bytes(),
                        ),
                    }
                    return;
                }
                ("DELETE", ["owners", target_user]) => {
                    let Some(actor) = authenticate_request(state, &req.headers) else {
                        state
                            .metrics
                            .auth_failures_total
                            .fetch_add(1, AtomicOrdering::Relaxed);
                        send_http_response(
                            &mut stream,
                            401,
                            "Unauthorized",
                            "text/plain",
                            b"Unauthorized",
                        );
                        return;
                    };
                    let _guard = state.write_lock.lock().unwrap_or_else(|e| e.into_inner());
                    let mut store = state.auth_store.write().unwrap_or_else(|e| e.into_inner());
                    if let Err((code, msg)) = store.authorize_owner_mutation(&actor, &pkg_name) {
                        state
                            .metrics
                            .auth_failures_total
                            .fetch_add(1, AtomicOrdering::Relaxed);
                        send_http_response(
                            &mut stream,
                            code,
                            "Forbidden",
                            "text/plain",
                            msg.as_bytes(),
                        );
                        return;
                    }
                    match store.remove_owner(&pkg_name, target_user) {
                        Ok(()) => {
                            let _ = save_auth_store_to_storage(state.storage.as_ref(), &store);
                            append_audit_event(
                                state,
                                "owner.remove",
                                &actor.username,
                                &client_ip,
                                &format!("{pkg_name}:{target_user}"),
                                200,
                            );
                            send_http_response(
                                &mut stream,
                                200,
                                "OK",
                                "application/json",
                                b"{\"status\":\"ok\"}",
                            );
                        }
                        Err(e) => send_http_response(
                            &mut stream,
                            400,
                            "Bad Request",
                            "text/plain",
                            e.as_bytes(),
                        ),
                    }
                    return;
                }
                ("POST", ["signers"]) => {
                    let Some(actor) = authenticate_request(state, &req.headers) else {
                        state
                            .metrics
                            .auth_failures_total
                            .fetch_add(1, AtomicOrdering::Relaxed);
                        send_http_response(
                            &mut stream,
                            401,
                            "Unauthorized",
                            "text/plain",
                            b"Unauthorized",
                        );
                        return;
                    };
                    let body_str = String::from_utf8_lossy(&req.body);
                    let pub_hex = JsonParser::parse(&body_str)
                        .ok()
                        .and_then(|v| {
                            v.as_object()
                                .and_then(|o| o.get("signer_public_key"))
                                .and_then(|s| s.as_str())
                                .map(str::to_string)
                        })
                        .unwrap_or_default();
                    let _guard = state.write_lock.lock().unwrap_or_else(|e| e.into_inner());
                    let mut store = state.auth_store.write().unwrap_or_else(|e| e.into_inner());
                    if let Err((code, msg)) = store.authorize_owner_mutation(&actor, &pkg_name) {
                        state
                            .metrics
                            .auth_failures_total
                            .fetch_add(1, AtomicOrdering::Relaxed);
                        send_http_response(
                            &mut stream,
                            code,
                            "Forbidden",
                            "text/plain",
                            msg.as_bytes(),
                        );
                        return;
                    }
                    match store.add_allowed_signer(&pkg_name, &pub_hex) {
                        Ok(()) => {
                            let _ = save_auth_store_to_storage(state.storage.as_ref(), &store);
                            append_audit_event(
                                state,
                                "signer.add",
                                &actor.username,
                                &client_ip,
                                &pkg_name,
                                200,
                            );
                            send_http_response(
                                &mut stream,
                                200,
                                "OK",
                                "application/json",
                                b"{\"status\":\"ok\"}",
                            );
                        }
                        Err(e) => send_http_response(
                            &mut stream,
                            400,
                            "Bad Request",
                            "text/plain",
                            e.as_bytes(),
                        ),
                    }
                    return;
                }
                ("PUT", [version]) => {
                    let Some(actor) = authenticate_request(state, &req.headers) else {
                        state
                            .metrics
                            .auth_failures_total
                            .fetch_add(1, AtomicOrdering::Relaxed);
                        append_audit_event(
                            state,
                            "package.publish",
                            "anonymous",
                            &client_ip,
                            &format!("{pkg_name}@{version}"),
                            401,
                        );
                        send_http_response(
                            &mut stream,
                            401,
                            "Unauthorized",
                            "text/plain",
                            b"Invalid or missing Bearer token",
                        );
                        return;
                    };
                    if validate_package_name(&pkg_name).is_err()
                        || validate_package_version(version).is_err()
                    {
                        send_http_response(
                            &mut stream,
                            400,
                            "Bad Request",
                            "text/plain",
                            b"Invalid package name or version",
                        );
                        return;
                    }
                    let (manifest_json, archive_bytes) = match decode_publish_payload(&req.body) {
                        Ok(v) => v,
                        Err(e) => {
                            send_http_response(
                                &mut stream,
                                400,
                                "Bad Request",
                                "text/plain",
                                e.as_bytes(),
                            );
                            return;
                        }
                    };
                    let release = match PackageReleaseManifest::from_json(&manifest_json) {
                        Ok(r) => r,
                        Err(e) => {
                            send_http_response(
                                &mut stream,
                                400,
                                "Bad Request",
                                "text/plain",
                                e.as_bytes(),
                            );
                            return;
                        }
                    };
                    if release.name != pkg_name || release.version != *version {
                        send_http_response(
                            &mut stream,
                            400,
                            "Bad Request",
                            "text/plain",
                            b"Release manifest name/version does not match URL path",
                        );
                        return;
                    }
                    if let Err(e) = release.verify_with_policy(None, true) {
                        send_http_response(
                            &mut stream,
                            400,
                            "Bad Request",
                            "text/plain",
                            format!("Signature verification failed: {e}").as_bytes(),
                        );
                        return;
                    }
                    let actual_sha = hash_bytes_sha256(&archive_bytes);
                    if actual_sha != release.archive_sha256 {
                        send_http_response(
                            &mut stream,
                            400,
                            "Bad Request",
                            "text/plain",
                            b"Archive SHA-256 does not match signed release manifest",
                        );
                        return;
                    }
                    let description = req
                        .headers
                        .get("x-syntra-description")
                        .map(String::as_str)
                        .unwrap_or("");
                    let signer_pub = release.signer_public_key.as_deref().unwrap_or("");

                    let _guard = state.write_lock.lock().unwrap_or_else(|e| e.into_inner());
                    let revoked_snapshot = {
                        let mut store = state.auth_store.write().unwrap_or_else(|e| e.into_inner());
                        let is_multi_tenant = !store.users.is_empty() || !store.tokens.is_empty();
                        if is_multi_tenant {
                            if let Err((code, msg)) =
                                store.authorize_and_claim_publish(&actor, &pkg_name, signer_pub)
                            {
                                state
                                    .metrics
                                    .auth_failures_total
                                    .fetch_add(1, AtomicOrdering::Relaxed);
                                append_audit_event(
                                    state,
                                    "package.publish",
                                    &actor.username,
                                    &client_ip,
                                    &format!("{pkg_name}@{version}"),
                                    code,
                                );
                                send_http_response(
                                    &mut stream,
                                    code,
                                    "Forbidden",
                                    "text/plain",
                                    msg.as_bytes(),
                                );
                                return;
                            }
                            let _ = save_auth_store_to_storage(state.storage.as_ref(), &store);
                        }
                        store.revoked_signers.clone()
                    };

                    match store_release_in_storage(
                        state.storage.as_ref(),
                        &release,
                        &archive_bytes,
                        description,
                        state.root_sign_seed.as_deref(),
                        &revoked_snapshot,
                    ) {
                        Ok(()) => {
                            state
                                .metrics
                                .publish_total
                                .fetch_add(1, AtomicOrdering::Relaxed);
                            append_audit_event(
                                state,
                                "package.publish",
                                &actor.username,
                                &client_ip,
                                &format!("{pkg_name}@{version}"),
                                201,
                            );
                            let resp_body = format!(
                                "{{\"status\":\"published\",\"name\":\"{}\",\"version\":\"{}\"}}",
                                release.name, release.version
                            );
                            send_http_response(
                                &mut stream,
                                201,
                                "Created",
                                "application/json",
                                resp_body.as_bytes(),
                            );
                        }
                        Err(e) if e.contains("already published") => {
                            send_http_response(
                                &mut stream,
                                409,
                                "Conflict",
                                "text/plain",
                                e.as_bytes(),
                            );
                        }
                        Err(e) => {
                            send_http_response(
                                &mut stream,
                                500,
                                "Internal Server Error",
                                "text/plain",
                                e.as_bytes(),
                            );
                        }
                    }
                    return;
                }
                ("POST", [version, action @ ("yank" | "unyank")]) => {
                    let Some(actor) = authenticate_request(state, &req.headers) else {
                        state
                            .metrics
                            .auth_failures_total
                            .fetch_add(1, AtomicOrdering::Relaxed);
                        append_audit_event(
                            state,
                            "package.yank",
                            "anonymous",
                            &client_ip,
                            &format!("{pkg_name}@{version}"),
                            401,
                        );
                        send_http_response(
                            &mut stream,
                            401,
                            "Unauthorized",
                            "text/plain",
                            b"Invalid or missing Bearer token",
                        );
                        return;
                    };
                    let _guard = state.write_lock.lock().unwrap_or_else(|e| e.into_inner());
                    let revoked_snapshot = {
                        let store = state.auth_store.read().unwrap_or_else(|e| e.into_inner());
                        let is_multi_tenant = !store.users.is_empty() || !store.tokens.is_empty();
                        if is_multi_tenant {
                            if let Err((code, msg)) = store.authorize_yank(&actor, &pkg_name) {
                                state
                                    .metrics
                                    .auth_failures_total
                                    .fetch_add(1, AtomicOrdering::Relaxed);
                                append_audit_event(
                                    state,
                                    "package.yank",
                                    &actor.username,
                                    &client_ip,
                                    &format!("{pkg_name}@{version}"),
                                    code,
                                );
                                send_http_response(
                                    &mut stream,
                                    code,
                                    "Forbidden",
                                    "text/plain",
                                    msg.as_bytes(),
                                );
                                return;
                            }
                        }
                        store.revoked_signers.clone()
                    };
                    match yank_in_storage(
                        state.storage.as_ref(),
                        &pkg_name,
                        version,
                        *action == "yank",
                        state.root_sign_seed.as_deref(),
                        &revoked_snapshot,
                    ) {
                        Ok(()) => {
                            append_audit_event(
                                state,
                                &format!("package.{action}"),
                                &actor.username,
                                &client_ip,
                                &format!("{pkg_name}@{version}"),
                                200,
                            );
                            send_http_response(
                                &mut stream,
                                200,
                                "OK",
                                "application/json",
                                b"{\"status\":\"ok\"}",
                            );
                        }
                        Err(e) if e.contains("not found") => {
                            send_http_response(
                                &mut stream,
                                404,
                                "Not Found",
                                "text/plain",
                                e.as_bytes(),
                            );
                        }
                        Err(e) => {
                            send_http_response(
                                &mut stream,
                                400,
                                "Bad Request",
                                "text/plain",
                                e.as_bytes(),
                            );
                        }
                    }
                    return;
                }
                _ => {}
            }
        }
    }

    // 6. Read-only package routes (`GET` and `HEAD`): `/packages/<pkg>...` or static sparse `/<pkg>...`
    if is_read {
        let (is_portal_prefix, pkg_slice) = if segs.first().copied() == Some("packages") {
            (true, &segs[1..])
        } else {
            (false, segs.as_slice())
        };
        if let Some((pkg_name, tail)) = split_pkg_tail(pkg_slice) {
            match tail.as_slice() {
                [] if is_portal_prefix => {
                    if validate_package_name(&pkg_name).is_err() {
                        send_http_response_ext(
                            &mut stream,
                            400,
                            "Bad Request",
                            "text/plain",
                            &[],
                            b"Invalid package name",
                            is_head,
                        );
                        return;
                    }
                    match info_storage_package(state.storage.as_ref(), &pkg_name) {
                        Ok(idx) => {
                            let html = render_portal_package_html(&idx);
                            send_http_response_ext(
                                &mut stream,
                                200,
                                "OK",
                                "text/html; charset=utf-8",
                                &[],
                                html.as_bytes(),
                                is_head,
                            );
                        }
                        Err(_) => send_http_response_ext(
                            &mut stream,
                            404,
                            "Not Found",
                            "text/plain",
                            &[],
                            b"Package not found",
                            is_head,
                        ),
                    }
                    return;
                }
                ["index.json.sig"] => {
                    if validate_package_name(&pkg_name).is_err() {
                        send_http_response_ext(
                            &mut stream,
                            400,
                            "Bad Request",
                            "text/plain",
                            &[],
                            b"Invalid package name",
                            is_head,
                        );
                        return;
                    }
                    match state.storage.get(&format!("{pkg_name}/index.json.sig")) {
                        Ok(Some((bytes, etag))) => {
                            send_http_response_ext(
                                &mut stream,
                                200,
                                "OK",
                                "application/json",
                                &[("ETag", &etag)],
                                &bytes,
                                is_head,
                            );
                        }
                        _ => send_http_response_ext(
                            &mut stream,
                            404,
                            "Not Found",
                            "text/plain",
                            &[],
                            b"Index signature not found",
                            is_head,
                        ),
                    }
                    return;
                }
                ["index.json"] => {
                    if validate_package_name(&pkg_name).is_err() {
                        send_http_response_ext(
                            &mut stream,
                            400,
                            "Bad Request",
                            "text/plain",
                            &[],
                            b"Invalid package name",
                            is_head,
                        );
                        return;
                    }
                    match state.storage.get(&format!("{pkg_name}/index.json")) {
                        Ok(Some((bytes, etag))) => {
                            if req
                                .headers
                                .get("if-none-match")
                                .is_some_and(|inm| inm.trim() == etag)
                            {
                                send_http_response_ext(
                                    &mut stream,
                                    304,
                                    "Not Modified",
                                    "application/json",
                                    &[("ETag", &etag), ("Cache-Control", "public, max-age=60")],
                                    b"",
                                    true,
                                );
                                return;
                            }
                            send_http_response_ext(
                                &mut stream,
                                200,
                                "OK",
                                "application/json",
                                &[
                                    ("ETag", &etag),
                                    ("Cache-Control", "public, max-age=60"),
                                    ("X-RateLimit-Limit", &rl_limit_s),
                                    ("X-RateLimit-Remaining", &rl_rem_s),
                                ],
                                &bytes,
                                is_head,
                            );
                        }
                        _ => send_http_response_ext(
                            &mut stream,
                            404,
                            "Not Found",
                            "text/plain",
                            &[],
                            b"Package not found",
                            is_head,
                        ),
                    }
                    return;
                }
                [version, file] => {
                    if validate_package_name(&pkg_name).is_err()
                        || validate_package_version(version).is_err()
                    {
                        send_http_response_ext(
                            &mut stream,
                            400,
                            "Bad Request",
                            "text/plain",
                            &[],
                            b"Invalid package coordinates",
                            is_head,
                        );
                        return;
                    }
                    let expected_arch = package_archive_file_name(&pkg_name, version);
                    let expected_sig = format!("{expected_arch}.sig.json");
                    if *file != expected_arch && *file != expected_sig {
                        send_http_response_ext(
                            &mut stream,
                            404,
                            "Not Found",
                            "text/plain",
                            &[],
                            b"Artifact not found",
                            is_head,
                        );
                        return;
                    }
                    let obj_key = format!("{pkg_name}/{version}/{file}");
                    match state.storage.get(&obj_key) {
                        Ok(Some((bytes, etag))) => {
                            state
                                .metrics
                                .download_total
                                .fetch_add(1, AtomicOrdering::Relaxed);
                            let ctype = if file.ends_with(".json") {
                                "application/json"
                            } else {
                                "application/octet-stream"
                            };
                            send_http_response_ext(
                                &mut stream,
                                200,
                                "OK",
                                ctype,
                                &[
                                    ("ETag", &etag),
                                    ("Cache-Control", "public, max-age=31536000, immutable"),
                                ],
                                &bytes,
                                is_head,
                            );
                        }
                        _ => send_http_response_ext(
                            &mut stream,
                            404,
                            "Not Found",
                            "text/plain",
                            &[],
                            b"Artifact not found",
                            is_head,
                        ),
                    }
                    return;
                }
                _ => {}
            }
        }
    }

    send_http_response_ext(
        &mut stream,
        404,
        "Not Found",
        "text/plain",
        &[],
        b"Not Found",
        is_head,
    );
}

fn build_storage_backend(config: &RegistryServerConfig) -> Result<Arc<dyn StorageBackend>, String> {
    if let Some(ref uri) = config.storage_uri {
        if uri.starts_with("s3://") {
            let s3_cfg = S3Config::from_uri(
                uri,
                config.s3_endpoint.as_deref(),
                config.s3_region.as_deref(),
            )?;
            let s3 = S3Storage::new(s3_cfg)?;
            return Ok(Arc::new(s3));
        }
        return Ok(Arc::new(LocalFsStorage::new(PathBuf::from(uri))?));
    }
    Ok(Arc::new(LocalFsStorage::new(config.storage_dir.clone())?))
}

/// Starts a production-hardened registry server with a bounded worker pool, Slowloris header
/// timeout, sliding-window rate limiter, graceful shutdown, and pluggable LocalFS/S3 storage.
pub fn spawn_registry_server_managed(
    config: RegistryServerConfig,
) -> Result<RegistryServerHandle, String> {
    let storage = build_storage_backend(&config)?;
    let initial_auth = load_auth_store_from_storage(storage.as_ref())?;

    let root_sign_seed = match &config.root_sign_key {
        Some(path) => {
            let raw = fs::read_to_string(path).map_err(|e| {
                format!(
                    "Failed to read registry --root-sign-key '{}': {e}",
                    path.display()
                )
            })?;
            let trimmed = raw.trim().to_string();
            // Validate Ed25519 seed upfront
            let _ = syntra_provenance::ed25519::Ed25519KeyPair::from_seed_hex(&trimmed)?;
            Some(trimmed)
        }
        None => None,
    };

    let tls_ctx = match (&config.tls_cert, &config.tls_key) {
        (Some(cert), Some(key)) => Some(Arc::new(
            syntra_runtime::tls::TlsServerContext::new(cert, key)
                .map_err(|e| format!("Failed to load registry TLS certificate/key: {e}"))?,
        )),
        (None, None) => None,
        _ => {
            return Err("Both --tls-cert and --tls-key must be provided together".to_string());
        }
    };

    let listener = TcpListener::bind(&config.bind_addr).map_err(|e| {
        format!(
            "Failed to bind registry server on '{}': {e}",
            config.bind_addr
        )
    })?;
    let local_addr = listener
        .local_addr()
        .map_err(|e| format!("Failed to inspect bound address: {e}"))?;
    let _ = listener.set_nonblocking(true);

    let workers = config.workers.clamp(1, 256);
    let max_queue = config.max_queue.clamp(1, 4096);

    let state = Arc::new(RegistryServerState {
        storage,
        auth_token: config.auth_token,
        root_sign_seed,
        trust_proxy: config.trust_proxy,
        auth_store: RwLock::new(initial_auth),
        write_lock: Mutex::new(()),
        rate_limiter: SlidingWindowRateLimiter::new(config.rate_limit_per_min),
        metrics: RegistryMetrics::default(),
    });

    let shutdown_flag = Arc::new(AtomicBool::new(false));
    let shutdown_loop = Arc::clone(&shutdown_flag);

    let handle = thread::spawn(move || {
        let (tx, rx) = mpsc::sync_channel::<TcpStream>(max_queue);
        let shared_rx = Arc::new(Mutex::new(rx));
        let mut worker_handles = Vec::with_capacity(workers);

        for _ in 0..workers {
            let rx_clone = Arc::clone(&shared_rx);
            let st_clone = Arc::clone(&state);
            let tls_clone = tls_ctx.clone();
            worker_handles.push(thread::spawn(move || loop {
                let tcp = {
                    let guard = rx_clone.lock().unwrap_or_else(|e| e.into_inner());
                    match guard.recv() {
                        Ok(s) => s,
                        Err(_) => break,
                    }
                };
                st_clone
                    .metrics
                    .active_workers
                    .fetch_add(1, AtomicOrdering::Relaxed);
                let peer_ip = tcp
                    .peer_addr()
                    .map(|a| a.ip().to_string())
                    .unwrap_or_else(|_| "unknown".to_string());
                let _ = tcp.set_nonblocking(false);
                let _ = tcp.set_nodelay(true);
                let _ = tcp.set_read_timeout(Some(HTTP_HEADER_TIMEOUT));
                let _ = tcp.set_write_timeout(Some(HTTP_IO_TIMEOUT));

                if let Some(ref ctx) = tls_clone {
                    if let Ok(tls_stream) = syntra_runtime::tls::TlsTcpStream::accept(tcp, ctx) {
                        handle_registry_connection(tls_stream, &peer_ip, &st_clone, |_| {});
                    }
                } else {
                    handle_registry_connection(tcp, &peer_ip, &st_clone, |s| {
                        let _ = s.set_read_timeout(Some(HTTP_IO_TIMEOUT));
                    });
                }
                st_clone
                    .metrics
                    .active_workers
                    .fetch_sub(1, AtomicOrdering::Relaxed);
            }));
        }

        while !shutdown_loop.load(AtomicOrdering::SeqCst) {
            match listener.accept() {
                Ok((mut tcp, _)) => match tx.try_send(tcp) {
                    Ok(()) => {}
                    Err(mpsc::TrySendError::Full(mut rejected)) => {
                        let _ = rejected.set_nonblocking(false);
                        let _ = rejected.set_write_timeout(Some(Duration::from_secs(2)));
                        send_http_response_ext(
                            &mut rejected,
                            503,
                            "Service Unavailable",
                            "text/plain",
                            &[("Retry-After", "5")],
                            b"Registry worker queue saturated; retry shortly",
                            false,
                        );
                    }
                    Err(mpsc::TrySendError::Disconnected(rejected)) => {
                        tcp = rejected;
                        drop(tcp);
                        break;
                    }
                },
                Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => {
                    thread::sleep(Duration::from_millis(20));
                }
            }
        }
        // Drop sender so all worker threads drain in-flight requests cleanly and exit.
        drop(tx);
        for wh in worker_handles {
            let _ = wh.join();
        }
    });

    Ok(RegistryServerHandle {
        addr: local_addr,
        shutdown_flag,
        handle: Some(handle),
    })
}

/// Backward-compatible server spawner returning `(SocketAddr, JoinHandle)`.
pub fn spawn_registry_server(
    config: RegistryServerConfig,
) -> Result<(std::net::SocketAddr, thread::JoinHandle<()>), String> {
    let mut managed = spawn_registry_server_managed(config)?;
    let addr = managed.addr;
    // Leak shutdown_flag handle reference intentionally? No — detach cleanly by keeping flag false
    let handle = managed.handle.take().unwrap();
    std::mem::forget(managed);
    Ok((addr, handle))
}

pub fn serve_registry_blocking(config: RegistryServerConfig) -> Result<(), String> {
    let is_tls = config.tls_cert.is_some();
    let scheme = if is_tls { "https" } else { "http" };
    let storage_display = config
        .storage_uri
        .clone()
        .unwrap_or_else(|| config.storage_dir.display().to_string());
    let auth_enabled = config.auth_token.is_some();
    let workers = config.workers;
    let max_queue = config.max_queue;
    let mut managed = spawn_registry_server_managed(config)?;
    println!(
        "🚀 Syntra Package Registry listening on {scheme}://{}",
        managed.addr
    );
    println!("   Storage backend:   {storage_display}");
    println!("   Worker pool:       {workers} workers (max queue {max_queue})");
    println!(
        "   Publish auth:      {}",
        if auth_enabled {
            "Multi-tenant RBAC + Admin Bearer token"
        } else {
            "Multi-tenant RBAC (or open until first user/token is created)"
        }
    );
    println!("   Web portal:        {scheme}://{}/", managed.addr);
    println!(
        "   Health & Metrics:  {scheme}://{}/healthz  |  /metrics",
        managed.addr
    );
    let _ = io::stdout().flush();
    if let Some(h) = managed.handle.take() {
        let _ = h.join();
    }
    Ok(())
}

/// Helper used by `package.rs` to check whether an installed exact version satisfies
/// a manifest dependency's version requirement (exact or SemVer range).
pub fn version_satisfies_req(installed_version: &str, manifest_req: &str) -> bool {
    VersionReq::parse(manifest_req)
        .map(|req| req.matches_str(installed_version))
        .unwrap_or_else(|_| installed_version == manifest_req)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_parsing_ordering_and_range_resolution() {
        let versions = vec![
            ("0.9.0", false),
            ("1.0.0", false),
            ("1.2.0", false),
            ("1.2.5", false),
            ("1.3.0", true), // yanked
            ("2.0.0-alpha.1", false),
            ("2.0.0", false),
        ];

        assert_eq!(
            VersionReq::parse("^1.0.0").unwrap().select_best(&versions),
            Some("1.2.5".to_string())
        );
        assert_eq!(
            VersionReq::parse("~1.2.0").unwrap().select_best(&versions),
            Some("1.2.5".to_string())
        );
        assert_eq!(
            VersionReq::parse(">=1.0.0, <1.2.5")
                .unwrap()
                .select_best(&versions),
            Some("1.2.0".to_string())
        );
        assert_eq!(
            VersionReq::parse("latest").unwrap().select_best(&versions),
            Some("2.0.0".to_string())
        );
        // Exact pinned yanked version still resolves for lockfile reproducibility
        assert_eq!(
            VersionReq::parse("1.3.0").unwrap().select_best(&versions),
            Some("1.3.0".to_string())
        );
    }

    #[test]
    fn http_url_parser_and_payload_framing() {
        let parsed = parse_http_url("https://registry.syntralang.org/api/v1").unwrap();
        assert!(parsed.https);
        assert_eq!(parsed.host, "registry.syntralang.org");
        assert_eq!(parsed.port, 443);
        assert_eq!(parsed.path_and_query, "/api/v1");

        let encoded = encode_publish_payload("{\"name\":\"kestrel\"}", b"tarbytes").unwrap();
        let (manifest, bytes) = decode_publish_payload(&encoded).unwrap();
        assert_eq!(manifest, "{\"name\":\"kestrel\"}");
        assert_eq!(bytes, b"tarbytes");
    }
}
