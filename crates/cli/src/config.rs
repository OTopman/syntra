//! Global Syntra CLI configuration (`~/.syntra/config.toml`), default registry selection,
//! and automatic mirror failover for read-only registry operations.

use crate::package::atomic_write_file;
use crate::registry::RegistryTarget;
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistryConfigSection {
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub mirrors: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GlobalSyntraConfig {
    #[serde(default)]
    pub registry: RegistryConfigSection,
}

pub fn global_config_file_path() -> Result<PathBuf, String> {
    if let Ok(custom) = std::env::var("SYNTRA_CONFIG_FILE") {
        if !custom.trim().is_empty() {
            return Ok(PathBuf::from(custom.trim()));
        }
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .map_err(|_| "Cannot locate home directory for ~/.syntra/config.toml".to_string())?;
    Ok(PathBuf::from(home).join(".syntra").join("config.toml"))
}

impl GlobalSyntraConfig {
    pub fn parse(raw: &str) -> Result<Self, String> {
        toml::from_str(raw).map_err(|e| format!("Invalid ~/.syntra/config.toml: {e}"))
    }

    pub fn load_default() -> Self {
        global_config_file_path()
            .ok()
            .filter(|p| p.is_file())
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|raw| Self::parse(&raw).ok())
            .unwrap_or_default()
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        fn esc(s: &str) -> String {
            format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
        }
        let mut out = String::from("# Syntra Global Configuration\n[registry]\n");
        if let Some(ref def) = self.registry.default {
            out.push_str(&format!("default = {}\n", esc(def)));
        }
        if !self.registry.mirrors.is_empty() {
            let ms: Vec<String> = self.registry.mirrors.iter().map(|m| esc(m)).collect();
            out.push_str(&format!("mirrors = [{}]\n", ms.join(", ")));
        }
        atomic_write_file(path, &out)
            .map_err(|e| format!("Failed to write '{}': {e}", path.display()))
    }

    /// Resolves ordered candidate registry targets (primary first, followed by configured mirrors)
    /// using precedence:
    /// 1. Explicit CLI `--registry`
    /// 2. `SYNTRA_REGISTRY_URL` / `SYNTRA_REGISTRY_DIR`
    /// 3. Project manifest `registry` field (if provided)
    /// 4. `~/.syntra/config.toml` `[registry].default`
    ///
    /// Plus any configured `[registry].mirrors` appended as read-only failover targets.
    pub fn resolve_targets(
        cli_arg: Option<&str>,
        manifest_registry: Option<&str>,
    ) -> Result<Vec<RegistryTarget>, String> {
        let cfg = Self::load_default();
        let mut raw_list: Vec<String> = Vec::new();
        if let Some(cli) = cli_arg.map(str::trim).filter(|s| !s.is_empty()) {
            raw_list.push(cli.to_string());
        } else if let Ok(url) = std::env::var("SYNTRA_REGISTRY_URL") {
            if !url.trim().is_empty() {
                raw_list.push(url.trim().to_string());
            }
        } else if let Ok(dir) = std::env::var("SYNTRA_REGISTRY_DIR") {
            if !dir.trim().is_empty() {
                raw_list.push(dir.trim().to_string());
            }
        } else if let Some(mf_reg) = manifest_registry.map(str::trim).filter(|s| !s.is_empty()) {
            raw_list.push(mf_reg.to_string());
        } else if let Some(ref def) = cfg.registry.default {
            if !def.trim().is_empty() {
                raw_list.push(def.trim().to_string());
            }
        }

        for m in &cfg.registry.mirrors {
            let trimmed = m.trim();
            if !trimmed.is_empty() && !raw_list.iter().any(|x| x == trimmed) {
                raw_list.push(trimmed.to_string());
            }
        }

        let mut targets = Vec::with_capacity(raw_list.len());
        for raw in raw_list {
            targets.push(RegistryTarget::parse(&raw)?);
        }
        Ok(targets)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_global_config_with_default_and_mirrors() {
        let raw = r#"
[registry]
default = "https://registry.syntralang.org"
mirrors = ["https://mirror-eu.syntralang.org", "https://mirror-ap.syntralang.org"]
"#;
        let cfg = GlobalSyntraConfig::parse(raw).unwrap();
        assert_eq!(
            cfg.registry.default.as_deref(),
            Some("https://registry.syntralang.org")
        );
        assert_eq!(cfg.registry.mirrors.len(), 2);
    }
}
