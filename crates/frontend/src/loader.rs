use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use syntra_diagnostics::{Diagnostic, SourceFileEntry, Span};
use syntra_syntax::ast::{
    Block, ClassMember, Expr, ImportDecl, ImportKind, Item, MatchArm, MatchArmBody, NamespaceDecl,
    Pattern, PatternBinding, Program, Stmt, TypeRef, Visibility,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PackageDependency {
    pub name: String,
    pub version: Option<String>,
    pub path: Option<String>,
    pub git: Option<String>,
    pub branch: Option<String>,
    pub tag: Option<String>,
    pub rev: Option<String>,
}

impl PackageDependency {
    pub fn is_git(&self) -> bool {
        self.git.is_some()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OptimizationConfig {
    pub pgo: Option<String>,
    pub telemetry_mode: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildConfig {
    pub mode: Option<String>,
    pub memory_domains: Option<String>,
    pub link_libs: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SecurityConfig {
    pub allow_ffi: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NetworkConfig {
    pub tls_provider: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct PackageManifest {
    pub name: String,
    pub version: String,
    pub edition: String,
    pub registry: Option<String>,
    pub dependencies: Vec<PackageDependency>,
    pub optimization: OptimizationConfig,
    pub build: BuildConfig,
    pub security: SecurityConfig,
    pub network: NetworkConfig,
}

impl PackageManifest {
    pub fn strict_memory_domains(&self) -> bool {
        self.build.memory_domains.as_deref() == Some("strict")
    }

    pub fn allow_ffi(&self) -> bool {
        self.security.allow_ffi
    }

    pub fn parse(content: &str) -> Self {
        Self::parse_checked(content)
            .unwrap_or_else(|errors| panic!("Invalid package manifest: {}", errors.join("; ")))
    }

    /// Parses a package manifest without discarding malformed or unknown fields.
    pub fn parse_checked(content: &str) -> Result<Self, Vec<String>> {
        let first = content
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty() && !line.starts_with('#') && !line.starts_with("//"));
        if first.is_some_and(|line| line.starts_with('[')) {
            Self::parse_toml_checked(content)
        } else {
            Self::parse_syntra_dsl_checked(content)
        }
    }

    pub fn parse_toml(content: &str) -> Self {
        Self::parse_toml_checked(content)
            .unwrap_or_else(|errors| panic!("Invalid TOML package manifest: {}", errors.join("; ")))
    }

    pub fn parse_syntra_dsl(content: &str) -> Self {
        Self::parse_syntra_dsl_checked(content).unwrap_or_else(|errors| {
            panic!("Invalid Syntra package manifest: {}", errors.join("; "))
        })
    }

    fn parse_toml_checked(content: &str) -> Result<Self, Vec<String>> {
        let parsed = toml::from_str::<toml::Value>(content)
            .map_err(|e| vec![format!("Invalid TOML package manifest: {e}")])?;
        let root = parsed
            .as_table()
            .ok_or_else(|| vec!["Package manifest must be a TOML table".to_string()])?;
        reject_toml_fields(
            root,
            &[
                "package",
                "dependencies",
                "optimization",
                "build",
                "security",
                "network",
            ],
            "manifest",
        )?;

        let package = root
            .get("package")
            .and_then(toml::Value::as_table)
            .ok_or_else(|| vec!["Manifest is missing its [package] table".to_string()])?;
        reject_toml_fields(
            package,
            &["name", "version", "edition", "registry"],
            "package",
        )?;
        let name = required_toml_string(package, "name", "package")?;
        let version = required_toml_string(package, "version", "package")?;
        validate_manifest_name(&name)?;
        let edition = optional_toml_string(package, "edition", "package")?
            .unwrap_or_else(|| "2026".to_string());
        let registry = optional_toml_string(package, "registry", "package")?;

        let mut manifest = Self {
            name,
            version,
            edition,
            registry,
            ..Default::default()
        };
        if let Some(value) = root.get("dependencies") {
            let dependencies = value
                .as_table()
                .ok_or_else(|| vec!["[dependencies] must be a TOML table".to_string()])?;
            for (name, value) in dependencies {
                validate_manifest_name(name)?;
                let dependency = match value {
                    toml::Value::String(source) => {
                        if source.trim().is_empty() {
                            return Err(vec![format!("Dependency '{name}' has an empty source")]);
                        }
                        if is_git_manifest_source(source) {
                            PackageDependency {
                                name: name.clone(),
                                git: Some(strip_git_manifest_prefix(source)),
                                ..Default::default()
                            }
                        } else {
                            PackageDependency {
                                name: name.clone(),
                                version: Some(source.clone()),
                                ..Default::default()
                            }
                        }
                    }
                    toml::Value::Table(fields) => {
                        reject_toml_fields(
                            fields,
                            &["version", "path", "git", "branch", "tag", "rev"],
                            &format!("dependency '{name}'"),
                        )?;
                        PackageDependency {
                            name: name.clone(),
                            version: optional_toml_string(fields, "version", name)?,
                            path: optional_toml_string(fields, "path", name)?,
                            git: optional_toml_string(fields, "git", name)?
                                .map(|git| strip_git_manifest_prefix(&git)),
                            branch: optional_toml_string(fields, "branch", name)?,
                            tag: optional_toml_string(fields, "tag", name)?,
                            rev: optional_toml_string(fields, "rev", name)?,
                        }
                    }
                    _ => {
                        return Err(vec![format!(
                            "Dependency '{name}' must be a string or inline table"
                        )]);
                    }
                };
                validate_manifest_dependency(&dependency)?;
                manifest.dependencies.push(dependency);
            }
        }

        if let Some(value) = root.get("optimization") {
            let fields = value
                .as_table()
                .ok_or_else(|| vec!["[optimization] must be a TOML table".to_string()])?;
            reject_toml_fields(fields, &["pgo", "telemetry_mode"], "optimization")?;
            manifest.optimization.pgo = optional_toml_string(fields, "pgo", "optimization")?;
            manifest.optimization.telemetry_mode =
                optional_toml_string(fields, "telemetry_mode", "optimization")?;
        }
        if let Some(value) = root.get("build") {
            let fields = value
                .as_table()
                .ok_or_else(|| vec!["[build] must be a TOML table".to_string()])?;
            reject_toml_fields(fields, &["mode", "memory_domains", "link_libs"], "build")?;
            manifest.build.mode = optional_toml_string(fields, "mode", "build")?;
            manifest.build.memory_domains =
                optional_toml_string(fields, "memory_domains", "build")?;
            if let Some(ref domains) = manifest.build.memory_domains {
                if !matches!(domains.as_str(), "strict" | "off") {
                    return Err(vec![format!(
                        "Unsupported build.memory_domains value '{domains}'; expected 'strict' or 'off'"
                    )]);
                }
            }
            if let Some(libs_val) = fields.get("link_libs") {
                let arr = libs_val.as_array().ok_or_else(|| {
                    vec!["build.link_libs must be an array of library names".to_string()]
                })?;
                for elem in arr {
                    let lib = elem.as_str().ok_or_else(|| {
                        vec!["build.link_libs entries must be strings".to_string()]
                    })?;
                    if lib.is_empty()
                        || !lib
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
                    {
                        return Err(vec![format!(
                            "Invalid build.link_libs entry '{lib}': only [A-Za-z0-9_.-] allowed"
                        )]);
                    }
                    manifest.build.link_libs.push(lib.to_string());
                }
            }
        }
        if let Some(value) = root.get("security") {
            let fields = value
                .as_table()
                .ok_or_else(|| vec!["[security] must be a TOML table".to_string()])?;
            reject_toml_fields(fields, &["allow_ffi"], "security")?;
            if let Some(allow_val) = fields.get("allow_ffi") {
                manifest.security.allow_ffi = allow_val.as_bool().ok_or_else(|| {
                    vec!["security.allow_ffi must be a boolean (true or false)".to_string()]
                })?;
            }
        }
        if let Some(value) = root.get("network") {
            let fields = value
                .as_table()
                .ok_or_else(|| vec!["[network] must be a TOML table".to_string()])?;
            reject_toml_fields(fields, &["tls_provider"], "network")?;
            manifest.network.tls_provider =
                optional_toml_string(fields, "tls_provider", "network")?;
        }
        Ok(manifest)
    }

    fn parse_syntra_dsl_checked(content: &str) -> Result<Self, Vec<String>> {
        let mut in_package = false;
        let mut in_dependencies = false;
        let mut in_block_comment = false;
        let mut current_block = "package";
        let mut saw_package = false;
        let mut fields = HashSet::new();
        let mut seen_blocks = HashSet::new();
        let mut values = HashMap::new();
        let mut parsed_dependencies = Vec::new();

        for (index, raw) in content.lines().enumerate() {
            let line_no = index + 1;
            let trimmed = raw.trim();
            if in_block_comment {
                if let Some(end) = trimmed.find("*/") {
                    if !trimmed[end + 2..].trim().is_empty() {
                        return Err(vec![format!(
                            "Unexpected content after block comment on line {line_no}"
                        )]);
                    }
                    in_block_comment = false;
                }
                continue;
            }
            if trimmed.is_empty() || trimmed.starts_with("//") {
                continue;
            }
            if trimmed.starts_with("/*") {
                if let Some(end) = trimmed.find("*/") {
                    if !trimmed[end + 2..].trim().is_empty() {
                        return Err(vec![format!(
                            "Unexpected content after block comment on line {line_no}"
                        )]);
                    }
                } else {
                    in_block_comment = true;
                }
                continue;
            }
            let line = strip_manifest_line_comment(trimmed).trim();
            if line.is_empty() {
                continue;
            }

            if in_dependencies {
                if line == "]" || line == "];" {
                    in_dependencies = false;
                    continue;
                }
                let entry = line.strip_suffix(',').unwrap_or(line).trim();
                let dependency = parse_manifest_dsl_dependency(entry).map_err(|error| {
                    vec![format!(
                        "Invalid dependency on manifest line {line_no}: {error}"
                    )]
                })?;
                validate_manifest_dependency(&dependency).map_err(|errors| {
                    vec![format!(
                        "Invalid dependency on manifest line {line_no}: {}",
                        errors.join("; ")
                    )]
                })?;
                if parsed_dependencies
                    .iter()
                    .any(|existing: &PackageDependency| existing.name == dependency.name)
                {
                    return Err(vec![format!(
                        "Duplicate dependency '{}' on manifest line {line_no}",
                        dependency.name
                    )]);
                }
                parsed_dependencies.push(dependency);
                continue;
            }

            if line.starts_with("package ") && line.ends_with('{') {
                if saw_package || in_package {
                    return Err(vec![format!("Duplicate package block on line {line_no}")]);
                }
                let header = line.trim_end_matches('{').trim();
                let package_id = header.strip_prefix("package ").unwrap_or_default().trim();
                if package_id.split_whitespace().count() != 1 {
                    return Err(vec![format!("Malformed package block on line {line_no}")]);
                }
                validate_manifest_name(package_id)?;
                saw_package = true;
                in_package = true;
                current_block = "package";
                seen_blocks.insert("package");
                continue;
            }
            if line == "}" {
                if current_block != "package" {
                    current_block = "package";
                } else if in_package {
                    in_package = false;
                } else {
                    return Err(vec![format!("Unmatched closing brace on line {line_no}")]);
                }
                continue;
            }
            if line == "optimization {" || line == "build {" || line == "network {" {
                if !in_package {
                    return Err(vec![format!(
                        "Configuration block outside package on line {line_no}"
                    )]);
                }
                current_block = line.split_whitespace().next().unwrap_or("package");
                if !seen_blocks.insert(current_block) {
                    return Err(vec![format!(
                        "Duplicate {current_block} block on line {line_no}"
                    )]);
                }
                continue;
            }
            if line.contains("dependencies") {
                if !in_package || !(line == "dependencies = [" || line == "dependencies = []") {
                    return Err(vec![format!(
                        "Malformed dependencies declaration on line {line_no}"
                    )]);
                }
                if !seen_blocks.insert("dependencies") {
                    return Err(vec![format!(
                        "Duplicate dependencies declaration on line {line_no}"
                    )]);
                }
                in_dependencies = line.ends_with('[');
                continue;
            }
            if line.contains('{') || line.contains('}') {
                return Err(vec![format!("Unsupported block syntax on line {line_no}")]);
            }
            if !in_package {
                return Err(vec![format!(
                    "Unexpected content outside package block on line {line_no}"
                )]);
            }
            let (key, raw_value) = line
                .split_once('=')
                .ok_or_else(|| vec![format!("Malformed field on manifest line {line_no}")])?;
            let key = key.trim();
            let value = parse_manifest_dsl_string(raw_value.trim().trim_end_matches(';').trim())
                .map_err(|error| {
                    vec![format!("Invalid field '{key}' on line {line_no}: {error}")]
                })?;
            if value.trim().is_empty() || value.chars().any(char::is_control) {
                return Err(vec![format!(
                    "Field '{key}' on line {line_no} cannot be empty or contain control characters"
                )]);
            }
            let field_key = format!("{current_block}.{key}");
            if !fields.insert(field_key.clone()) {
                return Err(vec![format!("Duplicate field '{key}' on line {line_no}")]);
            }
            if current_block == "build"
                && key == "memory_domains"
                && !matches!(value.as_str(), "strict" | "off")
            {
                return Err(vec![format!(
                    "Unsupported build.memory_domains value '{value}' on line {line_no}; expected 'strict' or 'off'"
                )]);
            }
            let allowed = match current_block {
                "package" => matches!(key, "name" | "version" | "edition" | "registry"),
                "optimization" => matches!(key, "pgo" | "telemetry_mode"),
                "build" => matches!(key, "mode" | "memory_domains"),
                "network" => key == "tls_provider",
                _ => false,
            };
            if !allowed {
                return Err(vec![format!(
                    "Unknown field '{key}' in {current_block} block"
                )]);
            }
            values.insert(field_key, value);
        }

        if in_block_comment || in_dependencies || in_package || !saw_package {
            return Err(vec!["Package manifest contains an unterminated comment, dependency list, or package block".to_string()]);
        }
        let name = values
            .remove("package.name")
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| vec!["Package manifest requires a non-empty name field".to_string()])?;
        let version = values
            .remove("package.version")
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| {
                vec!["Package manifest requires a non-empty version field".to_string()]
            })?;
        validate_manifest_name(&name)?;
        let mut manifest = Self {
            name,
            version,
            edition: values
                .remove("package.edition")
                .unwrap_or_else(|| "2026".to_string()),
            registry: values.remove("package.registry"),
            dependencies: parsed_dependencies,
            ..Default::default()
        };
        validate_manifest_name(&manifest.name)?;
        manifest.optimization.pgo = values.remove("optimization.pgo");
        manifest.optimization.telemetry_mode = values.remove("optimization.telemetry_mode");
        manifest.build.mode = values.remove("build.mode");
        manifest.build.memory_domains = values.remove("build.memory_domains");
        manifest.network.tls_provider = values.remove("network.tls_provider");
        Ok(manifest)
    }
}

fn reject_toml_fields(
    fields: &toml::Table,
    allowed: &[&str],
    context: &str,
) -> Result<(), Vec<String>> {
    if let Some(unknown) = fields.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(vec![format!("Unknown field '{unknown}' in {context}")]);
    }
    Ok(())
}

fn optional_toml_string(
    fields: &toml::Table,
    key: &str,
    context: &str,
) -> Result<Option<String>, Vec<String>> {
    match fields.get(key) {
        None => Ok(None),
        Some(value) => {
            let value = value
                .as_str()
                .ok_or_else(|| vec![format!("Field '{key}' in {context} must be a string")])?;
            if value.trim().is_empty() || value.chars().any(char::is_control) {
                return Err(vec![format!(
                    "Field '{key}' in {context} cannot be empty or contain control characters"
                )]);
            }
            Ok(Some(value.to_string()))
        }
    }
}

fn required_toml_string(
    fields: &toml::Table,
    key: &str,
    context: &str,
) -> Result<String, Vec<String>> {
    optional_toml_string(fields, key, context)?
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| {
            vec![format!(
                "Field '{key}' in {context} is required and cannot be empty"
            )]
        })
}

fn validate_manifest_name(name: &str) -> Result<(), Vec<String>> {
    if let Some(rest) = name.strip_prefix('@') {
        let Some((scope, pkg)) = rest.split_once('/') else {
            return Err(vec![format!(
                "Invalid scoped package or dependency name '{name}' (expected '@scope/name')"
            )]);
        };
        let valid_scope = !scope.is_empty()
            && scope.len() <= 39
            && scope
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            && scope
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'));
        let valid_pkg = !pkg.is_empty()
            && pkg.len() <= 64
            && pkg
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            && pkg
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'));
        if !valid_scope || !valid_pkg {
            return Err(vec![format!(
                "Invalid scoped package or dependency name '{name}' (must match '@[a-z0-9][a-z0-9_-]*/[a-z0-9][a-z0-9_-]*')"
            )]);
        }
        return Ok(());
    }
    let bytes = name.as_bytes();
    if bytes.is_empty()
        || bytes.len() > 64
        || !bytes[0].is_ascii_alphanumeric()
        || !bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'_' | b'-'))
    {
        return Err(vec![format!("Invalid package or dependency name '{name}'")]);
    }
    Ok(())
}

fn validate_manifest_dependency(dependency: &PackageDependency) -> Result<(), Vec<String>> {
    validate_manifest_name(&dependency.name)?;
    let git_ref_count = [
        dependency.branch.is_some(),
        dependency.tag.is_some(),
        dependency.rev.is_some(),
    ]
    .into_iter()
    .filter(|present| *present)
    .count();
    if dependency.git.is_some() {
        if dependency.version.is_some() || dependency.path.is_some() || git_ref_count > 1 {
            return Err(vec![format!(
                "Dependency '{}' has conflicting git, path, version, or revision sources",
                dependency.name
            )]);
        }
    } else if git_ref_count > 0 || (dependency.version.is_none() && dependency.path.is_none()) {
        return Err(vec![format!(
            "Dependency '{}' requires a version or path; git references require a git source",
            dependency.name
        )]);
    }
    for (field, value) in [
        ("version", &dependency.version),
        ("path", &dependency.path),
        ("git", &dependency.git),
        ("branch", &dependency.branch),
        ("tag", &dependency.tag),
        ("rev", &dependency.rev),
    ] {
        if value.as_ref().is_some_and(|value| value.trim().is_empty()) {
            return Err(vec![format!(
                "Dependency '{}' has an empty {field}",
                dependency.name
            )]);
        }
        if value
            .as_ref()
            .is_some_and(|value| value.chars().any(char::is_control))
        {
            return Err(vec![format!(
                "Dependency '{}' has control characters in {field}",
                dependency.name
            )]);
        }
    }
    if let Some(dep_path) = &dependency.path {
        validate_dependency_path(&dependency.name, dep_path).map_err(|e| vec![e])?;
    }
    if let Some(git_url) = &dependency.git {
        validate_git_url(git_url).map_err(|e| vec![e])?;
    }
    if let Some(branch) = &dependency.branch {
        validate_git_ref("branch", branch).map_err(|e| vec![e])?;
    }
    if let Some(tag) = &dependency.tag {
        validate_git_ref("tag", tag).map_err(|e| vec![e])?;
    }
    if let Some(rev) = &dependency.rev {
        validate_git_ref("rev", rev).map_err(|e| vec![e])?;
    }
    Ok(())
}

fn validate_dependency_path(dep_name: &str, raw_path: &str) -> Result<(), String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(format!(
            "Dependency '{dep_name}' has an empty or invalid path"
        ));
    }
    let p = Path::new(trimmed);
    if p.is_absolute()
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || (trimmed.len() >= 2 && trimmed.as_bytes()[1] == b':')
    {
        return Err(format!(
            "Dependency '{dep_name}' path '{raw_path}' must be relative to the manifest directory"
        ));
    }
    for comp in p.components() {
        match comp {
            std::path::Component::ParentDir
            | std::path::Component::RootDir
            | std::path::Component::Prefix(_) => {
                return Err(format!(
                    "Dependency '{dep_name}' path '{raw_path}' cannot traverse outside the manifest directory"
                ));
            }
            std::path::Component::CurDir | std::path::Component::Normal(_) => {}
        }
    }
    Ok(())
}

fn validate_git_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    let stripped = trimmed.strip_prefix("git+").unwrap_or(trimmed);
    if trimmed.is_empty()
        || stripped.is_empty()
        || trimmed.starts_with('-')
        || stripped.starts_with('-')
        || trimmed.chars().any(char::is_control)
    {
        return Err(format!("Unsafe git source URL rejected: '{url}'"));
    }
    if stripped.starts_with("https://") || stripped.starts_with("ssh://") {
        if trimmed.chars().any(char::is_whitespace) {
            return Err(format!("Whitespace not allowed in remote git URL: '{url}'"));
        }
        return Ok(());
    }
    if let Some(rest) = stripped.strip_prefix("git@") {
        if trimmed.chars().any(char::is_whitespace) {
            return Err(format!("Whitespace not allowed in remote git URL: '{url}'"));
        }
        let Some((host, path)) = rest.split_once(':') else {
            return Err(format!("Malformed scp-style git source URL: '{url}'"));
        };
        if host.is_empty() || host.starts_with('-') || path.is_empty() {
            return Err(format!("Malformed scp-style git source URL: '{url}'"));
        }
        return Ok(());
    }
    if !stripped.contains("://") && !stripped.contains("::") && Path::new(stripped).is_dir() {
        return Ok(());
    }
    Err(format!(
        "Unsupported git transport scheme in '{url}'; allowed: https://, ssh://, git@, or local directory"
    ))
}

fn validate_git_ref(kind: &str, value: &str) -> Result<(), String> {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('-')
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(format!("Invalid git {kind} reference rejected: '{value}'"));
    }
    Ok(())
}

fn is_git_manifest_source(value: &str) -> bool {
    value.starts_with("git+")
        || value.starts_with("https://")
        || value.starts_with("ssh://")
        || value.starts_with("git@")
}

fn strip_git_manifest_prefix(value: &str) -> String {
    value.strip_prefix("git+").unwrap_or(value).to_string()
}

fn strip_manifest_line_comment(line: &str) -> &str {
    let mut quote = None;
    let mut escaped = false;
    for (index, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && quote.is_some() {
            escaped = true;
            continue;
        }
        if quote == Some(ch) {
            quote = None;
            continue;
        }
        if quote.is_none() && matches!(ch, '"' | '\'') {
            quote = Some(ch);
            continue;
        }
        if quote.is_none() && line[index..].starts_with("//") {
            return &line[..index];
        }
    }
    line
}

fn parse_manifest_dsl_string(value: &str) -> Result<String, String> {
    let bytes = value.as_bytes();
    if bytes.len() < 2 || !matches!(bytes[0], b'"' | b'\'') || bytes[bytes.len() - 1] != bytes[0] {
        return Err("expected a quoted string".to_string());
    }
    let quote = bytes[0] as char;
    let mut output = String::with_capacity(value.len() - 2);
    let mut chars = value[1..value.len() - 1].chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('\\') => output.push('\\'),
                Some('"') if quote == '"' => output.push('"'),
                Some('\'') if quote == '\'' => output.push('\''),
                Some('n') => output.push('\n'),
                Some('r') => output.push('\r'),
                Some('t') => output.push('\t'),
                _ => return Err("unsupported escape sequence".to_string()),
            }
        } else if ch == quote {
            return Err("unescaped quote in string".to_string());
        } else {
            output.push(ch);
        }
    }
    Ok(output)
}

fn split_manifest_dsl_args(value: &str) -> Result<Vec<String>, String> {
    let mut result = Vec::new();
    let mut start = 0;
    let mut quote = None;
    let mut escaped = false;
    for (index, ch) in value.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && quote.is_some() {
            escaped = true;
            continue;
        }
        if quote == Some(ch) {
            quote = None;
            continue;
        }
        if quote.is_none() && matches!(ch, '"' | '\'') {
            quote = Some(ch);
            continue;
        }
        if quote.is_none() && ch == ',' {
            result.push(value[start..index].trim().to_string());
            start = index + ch.len_utf8();
        }
    }
    if quote.is_some() {
        return Err("unterminated quoted constructor argument".to_string());
    }
    if !value.trim().is_empty() {
        result.push(value[start..].trim().to_string());
    }
    Ok(result)
}

fn parse_manifest_dsl_dependency(entry: &str) -> Result<PackageDependency, String> {
    if entry.starts_with('"') || entry.starts_with('\'') {
        let value = parse_manifest_dsl_string(entry)?;
        let (name, source) = value
            .split_once(':')
            .or_else(|| value.split_once('='))
            .ok_or_else(|| "string dependency must specify 'name: source'".to_string())?;
        let name = name.trim().to_string();
        let source = source.trim();
        if source.is_empty() {
            return Err("string dependency source cannot be empty".to_string());
        }
        if is_git_manifest_source(source) {
            return Ok(PackageDependency {
                name,
                git: Some(strip_git_manifest_prefix(source)),
                ..Default::default()
            });
        }
        if source.starts_with('.') || source.starts_with('/') {
            return Ok(PackageDependency {
                name,
                path: Some(source.to_string()),
                ..Default::default()
            });
        }
        return Ok(PackageDependency {
            name,
            version: Some(source.to_string()),
            ..Default::default()
        });
    }

    let rest = entry
        .strip_prefix("Dependency.")
        .ok_or_else(|| "expected a Dependency constructor or quoted entry".to_string())?;
    let open = rest
        .find('(')
        .ok_or_else(|| "dependency constructor is missing '('".to_string())?;
    if !rest.ends_with(')') {
        return Err("dependency constructor is missing ')'".to_string());
    }
    let kind = &rest[..open];
    let raw_args = split_manifest_dsl_args(&rest[open + 1..rest.len() - 1])?;
    let args = raw_args
        .iter()
        .map(|argument| parse_manifest_dsl_string(argument))
        .collect::<Result<Vec<_>, _>>()?;
    let wrong_count = |expected: usize| {
        format!(
            "Dependency.{kind} expects {expected} quoted arguments, got {}",
            args.len()
        )
    };
    match (kind, args.as_slice()) {
        ("version", [name, version]) => Ok(PackageDependency {
            name: name.clone(),
            version: Some(version.clone()),
            ..Default::default()
        }),
        ("path", [name, path]) => Ok(PackageDependency {
            name: name.clone(),
            path: Some(path.clone()),
            ..Default::default()
        }),
        ("package", [name, version, path]) => Ok(PackageDependency {
            name: name.clone(),
            version: Some(version.clone()),
            path: Some(path.clone()),
            ..Default::default()
        }),
        ("git", [name, git]) => Ok(PackageDependency {
            name: name.clone(),
            git: Some(strip_git_manifest_prefix(git)),
            ..Default::default()
        }),
        ("gitBranch", [name, git, branch]) => Ok(PackageDependency {
            name: name.clone(),
            git: Some(strip_git_manifest_prefix(git)),
            branch: Some(branch.clone()),
            ..Default::default()
        }),
        ("gitTag", [name, git, tag]) => Ok(PackageDependency {
            name: name.clone(),
            git: Some(strip_git_manifest_prefix(git)),
            tag: Some(tag.clone()),
            ..Default::default()
        }),
        ("gitRev", [name, git, rev]) => Ok(PackageDependency {
            name: name.clone(),
            git: Some(strip_git_manifest_prefix(git)),
            rev: Some(rev.clone()),
            ..Default::default()
        }),
        ("version", _) | ("path", _) | ("git", _) => Err(wrong_count(2)),
        ("package", _) | ("gitBranch", _) | ("gitTag", _) | ("gitRev", _) => Err(wrong_count(3)),
        _ => Err(format!("unknown dependency constructor '{kind}'")),
    }
}

pub fn find_package_manifest(start_dir: &Path) -> Option<PathBuf> {
    let base = if start_dir.is_absolute() {
        start_dir.to_path_buf()
    } else if let Ok(canon) = start_dir.canonicalize() {
        canon
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(start_dir)
    } else {
        start_dir.to_path_buf()
    };
    let mut current = if base.is_file() {
        base.parent()?.to_path_buf()
    } else {
        base
    };
    loop {
        // Look for Package.syn first
        let syn_candidate = current.join("Package.syn");
        if syn_candidate.is_file() {
            return Some(syn_candidate);
        }
        // Fall back to syntra.toml
        let toml_candidate = current.join("syntra.toml");
        if toml_candidate.is_file() {
            return Some(toml_candidate);
        }
        if !current.pop() {
            break;
        }
    }
    None
}

pub fn find_syntra_toml(start_dir: &Path) -> Option<PathBuf> {
    find_package_manifest(start_dir)
}

/// Reads and validates the nearest package manifest. A discovered but unreadable
/// or malformed file is an error rather than an absent package.
pub fn read_package_manifest(
    start_dir: &Path,
) -> Result<Option<(PathBuf, PackageManifest)>, Vec<String>> {
    let Some(path) = find_package_manifest(start_dir) else {
        return Ok(None);
    };
    let content = fs::read_to_string(&path).map_err(|error| {
        vec![format!(
            "Failed to read package manifest '{}': {error}",
            path.display()
        )]
    })?;
    let manifest = PackageManifest::parse_checked(&content).map_err(|errors| {
        errors
            .into_iter()
            .map(|error| format!("Invalid package manifest '{}': {error}", path.display()))
            .collect::<Vec<_>>()
    })?;
    Ok(Some((path, manifest)))
}

/// Computes the deterministic local cache directory for a Git dependency without
/// performing any network or filesystem mutations (safe for read-only LSP queries).
/// Destination path: `<manifest_dir>/.syntra/packages/git/<safe_name>-<short_hash>`
pub fn git_dependency_cache_dir(
    manifest_dir: &Path,
    dep: &PackageDependency,
) -> Result<PathBuf, String> {
    let git_url = dep
        .git
        .as_ref()
        .ok_or_else(|| "Not a git dependency".to_string())?;
    validate_git_url(git_url)?;
    if let Some(branch) = &dep.branch {
        validate_git_ref("branch", branch)?;
    }
    if let Some(tag) = &dep.tag {
        validate_git_ref("tag", tag)?;
    }
    if let Some(rev) = &dep.rev {
        validate_git_ref("rev", rev)?;
    }
    let packages_git_dir = manifest_dir.join(".syntra").join("packages").join("git");

    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    git_url.hash(&mut hasher);
    if let Some(b) = &dep.branch {
        b.hash(&mut hasher);
    }
    if let Some(t) = &dep.tag {
        t.hash(&mut hasher);
    }
    if let Some(r) = &dep.rev {
        r.hash(&mut hasher);
    }
    let short_hash = format!("{:08x}", hasher.finish());

    let safe_name: String = dep
        .name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let safe_name = if safe_name.is_empty() {
        "dep".to_string()
    } else {
        safe_name
    };
    Ok(packages_git_dir.join(format!("{safe_name}-{short_hash}")))
}

/// Resolves, clones, or checks out a remote Git dependency.
/// Destination path: `<manifest_dir>/.syntra/packages/git/<safe_name>-<short_hash>`
pub fn resolve_git_dependency(
    manifest_dir: &Path,
    dep: &PackageDependency,
) -> Result<PathBuf, String> {
    resolve_git_dependency_with_progress(manifest_dir, dep, false).map(|(dir, _)| dir)
}

/// Resolves a git dependency into `<manifest_dir>/.syntra/packages/git/<name>-<hash>`,
/// returning `(resolved_dir, was_cached)`.
/// When `show_progress` is true, `git clone --progress` streams live transfer progress.
pub fn resolve_git_dependency_with_progress(
    manifest_dir: &Path,
    dep: &PackageDependency,
    show_progress: bool,
) -> Result<(PathBuf, bool), String> {
    let dest_dir = git_dependency_cache_dir(manifest_dir, dep)?;
    let git_url = dep
        .git
        .as_ref()
        .ok_or_else(|| "Not a git dependency".to_string())?;
    let clone_url = git_url
        .trim()
        .strip_prefix("git+")
        .unwrap_or(git_url.trim());
    let packages_git_dir = manifest_dir.join(".syntra").join("packages").join("git");
    let dir_name = dest_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("dep");

    if dest_dir.exists() {
        return Ok((dest_dir, true));
    }

    fs::create_dir_all(&packages_git_dir)
        .map_err(|e| format!("Failed to create git packages dir: {e}"))?;

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let staging_dir =
        packages_git_dir.join(format!(".{dir_name}.tmp.{}.{nanos}", std::process::id()));
    if staging_dir.exists() {
        let _ = fs::remove_dir_all(&staging_dir);
    }

    let mut cmd = std::process::Command::new("git");
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    cmd.arg("clone");
    if show_progress {
        cmd.arg("--progress");
    } else {
        cmd.arg("--quiet");
    }

    if let Some(branch) = &dep.branch {
        cmd.arg("--branch").arg(branch);
    } else if let Some(tag) = &dep.tag {
        cmd.arg("--branch").arg(tag);
    }

    cmd.arg("--").arg(clone_url).arg(&staging_dir);

    let status = cmd.status().map_err(|e| {
        let _ = fs::remove_dir_all(&staging_dir);
        format!("Failed to execute 'git clone': {e}")
    })?;
    if !status.success() {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(format!(
            "'git clone' exited with status {status} for {clone_url}"
        ));
    }

    if let Some(rev) = &dep.rev {
        let checkout = std::process::Command::new("git")
            .env("GIT_TERMINAL_PROMPT", "0")
            .current_dir(&staging_dir)
            .args(["checkout", "--quiet", "--", rev])
            .status()
            .map_err(|e| {
                let _ = fs::remove_dir_all(&staging_dir);
                format!("Failed to execute 'git checkout': {e}")
            })?;
        if !checkout.success() {
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(format!("'git checkout' failed for rev '{rev}'"));
        }
    }

    if !dest_dir.exists() {
        if let Err(err) = fs::rename(&staging_dir, &dest_dir) {
            let _ = fs::remove_dir_all(&staging_dir);
            if !dest_dir.exists() {
                return Err(format!(
                    "Failed to finalize cloned git dependency '{}': {err}",
                    dest_dir.display()
                ));
            }
        }
    } else {
        let _ = fs::remove_dir_all(&staging_dir);
    }

    Ok((dest_dir, false))
}

/// Collects `(package_name, package_root_dir)` for all declared dependencies
/// (path, cached git, `.syntra/packages/<name>`, and `packages/<name>`) plus
/// transitive dependencies found in nested manifests. Strictly read-only:
/// never runs `git clone` or mutates the filesystem.
pub fn collect_package_roots_readonly(
    manifest_dir: &Path,
    manifest: &PackageManifest,
) -> Vec<(String, PathBuf)> {
    let mut roots: Vec<(String, PathBuf)> = Vec::new();
    let mut seen_pairs: HashSet<(String, PathBuf)> = HashSet::new();
    let mut visited_manifests: HashSet<PathBuf> = HashSet::new();
    if let Ok(c) = manifest_dir.canonicalize() {
        visited_manifests.insert(c);
    }

    let mut queue: Vec<(PathBuf, PackageManifest)> =
        vec![(manifest_dir.to_path_buf(), manifest.clone())];
    let mut steps = 0usize;

    while let Some((cur_dir, cur_manifest)) = queue.pop() {
        if steps >= 128 {
            break;
        }
        steps += 1;

        let canon_cur = cur_dir.canonicalize().unwrap_or_else(|_| cur_dir.clone());

        for dep in &cur_manifest.dependencies {
            let mut dep_candidates: Vec<PathBuf> = Vec::new();

            if let Some(path) = &dep.path {
                if validate_dependency_path(&dep.name, path).is_ok() {
                    let direct = cur_dir.join(path);
                    if let Ok(canon_dep) = direct.canonicalize() {
                        if canon_dep.starts_with(&canon_cur) && canon_dep.is_dir() {
                            dep_candidates.push(direct);
                        }
                    }
                }
            }

            if dep.git.is_some() {
                if let Ok(git_dir) = git_dependency_cache_dir(manifest_dir, dep) {
                    if git_dir.is_dir() {
                        dep_candidates.push(git_dir);
                    }
                }
                if cur_dir != manifest_dir {
                    if let Ok(git_dir) = git_dependency_cache_dir(&cur_dir, dep) {
                        if git_dir.is_dir() {
                            dep_candidates.push(git_dir);
                        }
                    }
                }
            }

            for dir in [
                manifest_dir
                    .join(".syntra")
                    .join("packages")
                    .join(&dep.name),
                cur_dir.join(".syntra").join("packages").join(&dep.name),
                cur_dir.join("packages").join(&dep.name),
                manifest_dir.join("packages").join(&dep.name),
            ] {
                if dir.is_dir() {
                    dep_candidates.push(dir);
                }
            }

            for root in dep_candidates {
                let canon_root = root.canonicalize().unwrap_or_else(|_| root.clone());
                if seen_pairs.insert((dep.name.clone(), canon_root.clone())) {
                    roots.push((dep.name.clone(), root.clone()));
                    if visited_manifests.insert(canon_root.clone()) {
                        for mf_name in ["Package.syn", "syntra.toml"] {
                            let mf_path = root.join(mf_name);
                            if mf_path.is_file() {
                                if let Ok(content) = fs::read_to_string(&mf_path) {
                                    if let Ok(sub_manifest) =
                                        PackageManifest::parse_checked(&content)
                                    {
                                        queue.push((root.clone(), sub_manifest));
                                    }
                                }
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    roots
}

fn is_safe_relative_subpath(sub: &str) -> bool {
    if sub.is_empty() || sub.starts_with('/') || sub.starts_with('\\') || sub.contains('\0') {
        return false;
    }
    Path::new(sub).components().all(|c| {
        matches!(
            c,
            std::path::Component::Normal(_) | std::path::Component::CurDir
        )
    })
}

/// Resolves an import specifier against a single named package root directory
/// using Syntra's single universal entrypoint convention:
/// - Package root imports (`import "kestrel"` / `import "@acme/kestrel"`):
///   strictly `<pkg_root>/src/main.syn`
/// - Package submodule imports (`import "kestrel/drivers/mysql"`, `import "@acme/kestrel/client"`):
///   strictly `<pkg_root>/src/<subpath>.syn`
///
/// Enforces canonical containment inside `pkg_root`.
pub fn resolve_package_module_file(
    pkg_name: &str,
    pkg_root: &Path,
    import_path: &str,
) -> Option<PathBuf> {
    if import_path.is_empty()
        || import_path.starts_with('/')
        || import_path.starts_with('\\')
        || import_path.contains('\0')
    {
        return None;
    }
    let effective_root = if pkg_root.as_os_str().is_empty() {
        Path::new(".")
    } else {
        pkg_root
    };
    let canon_root = effective_root.canonicalize().ok()?;
    let check_contained = |cand: PathBuf| -> Option<PathBuf> {
        if !cand.is_file() {
            return None;
        }
        let canon = cand.canonicalize().ok()?;
        if canon.starts_with(&canon_root) {
            Some(cand)
        } else {
            None
        }
    };

    let normalized_pkg = pkg_name.replace('-', "_");
    let clean_import = import_path.strip_suffix(".syn").unwrap_or(import_path);

    // 1. Exact package root import: `import "<pkg>"` or `import "@scope/<pkg>"` -> strictly `src/main.syn`
    if clean_import == pkg_name || clean_import == normalized_pkg {
        return check_contained(effective_root.join("src").join("main.syn"));
    }

    // 2. Submodule import: `import "<pkg>/<subpath>"`, `import "@scope/<pkg>/<subpath>"`,
    //    or dot-form `import "<pkg>.<subpath>"` (unscoped) -> strictly `src/<subpath>.syn`
    let mut sub_opt: Option<&str> = None;
    for prefix in [pkg_name, normalized_pkg.as_str()] {
        if let Some(rest) = import_path.strip_prefix(prefix) {
            if let Some(after_slash) = rest.strip_prefix('/') {
                sub_opt = Some(after_slash);
                break;
            }
            if !pkg_name.starts_with('@') {
                if let Some(after_dot) = rest.strip_prefix('.') {
                    sub_opt = Some(after_dot);
                    break;
                }
            }
        }
    }
    let sub_raw = sub_opt?;
    if !is_safe_relative_subpath(sub_raw) {
        return None;
    }

    if sub_raw.ends_with(".syn") {
        return check_contained(effective_root.join("src").join(sub_raw));
    }

    let sub_rel = sub_raw.replace('.', "/");
    if !is_safe_relative_subpath(&sub_rel) {
        return None;
    }
    check_contained(effective_root.join("src").join(format!("{sub_rel}.syn")))
}

/// Returns the primary top-level identifier name and visibility of an AST item (if named).
pub fn item_name_and_visibility(item: &Item) -> Option<(&str, Visibility)> {
    match item {
        Item::Class(c) => Some((c.name.as_str(), c.visibility)),
        Item::Enum(e) => Some((e.name.as_str(), e.visibility)),
        Item::Interface(i) => Some((i.name.as_str(), i.visibility)),
        Item::Function(f) => Some((f.name.as_str(), f.visibility)),
        Item::ExternFunc(e) => Some((e.name.as_str(), e.visibility)),
        Item::Namespace(n) => Some((n.name.as_str(), n.visibility)),
        Item::Import(_) => None,
    }
}

fn rewrite_type_ref(ty: &mut TypeRef, renames: &HashMap<String, String>) {
    if let Some(mapped) = renames.get(&ty.name) {
        ty.name = mapped.clone();
    }
    for g in &mut ty.generic_args {
        rewrite_type_ref(g, renames);
    }
    if let Some(params) = &mut ty.fn_params {
        for p in params {
            rewrite_type_ref(p, renames);
        }
    }
    if let Some(ret) = &mut ty.fn_return {
        rewrite_type_ref(ret, renames);
    }
}

fn rewrite_pattern(
    pat: &mut Pattern,
    renames: &HashMap<String, String>,
    arm_shadow: &mut HashSet<String>,
) {
    match pat {
        Pattern::Wildcard(_)
        | Pattern::Null(_)
        | Pattern::BoolLit(_, _)
        | Pattern::IntLit(_, _)
        | Pattern::StringLit(_, _) => {}
        Pattern::Binding(name, _) => {
            arm_shadow.insert(name.clone());
        }
        Pattern::EnumVariant {
            enum_name,
            generic_args,
            bindings,
            ..
        } => {
            if let Some(mapped) = renames.get(enum_name.as_str()) {
                *enum_name = mapped.clone();
            }
            for g in generic_args {
                rewrite_type_ref(g, renames);
            }
            for b in bindings {
                if let PatternBinding::Ident(name, _) = b {
                    arm_shadow.insert(name.clone());
                }
            }
        }
    }
}

fn rewrite_match_arms(
    arms: &mut [MatchArm],
    renames: &HashMap<String, String>,
    shadowed: &HashSet<String>,
) {
    for arm in arms {
        let mut arm_shadow = shadowed.clone();
        for pat in &mut arm.patterns {
            rewrite_pattern(pat, renames, &mut arm_shadow);
        }
        if let Some(guard) = &mut arm.guard {
            rewrite_expr(guard, renames, &arm_shadow);
        }
        match &mut arm.body {
            MatchArmBody::Expr(e) => rewrite_expr(e, renames, &arm_shadow),
            MatchArmBody::Block {
                stmts, tail_expr, ..
            } => {
                let mut local_shadow = arm_shadow;
                for s in stmts {
                    rewrite_stmt(s, renames, &mut local_shadow);
                }
                if let Some(tail) = tail_expr {
                    rewrite_expr(tail, renames, &local_shadow);
                }
            }
        }
    }
}

fn rewrite_expr(expr: &mut Expr, renames: &HashMap<String, String>, shadowed: &HashSet<String>) {
    match expr {
        Expr::Integer(_, _)
        | Expr::Float(_, _)
        | Expr::StringLit(_, _)
        | Expr::BoolLit(_, _)
        | Expr::Null(_)
        | Expr::This(_)
        | Expr::Super(_) => {}
        Expr::Variable(name, _) => {
            if !shadowed.contains(name.as_str()) {
                if let Some(mapped) = renames.get(name.as_str()) {
                    *name = mapped.clone();
                }
            }
        }
        Expr::Binary { left, right, .. } | Expr::NullCoalesce { left, right, .. } => {
            rewrite_expr(left, renames, shadowed);
            rewrite_expr(right, renames, shadowed);
        }
        Expr::Unary { expr: inner, .. }
        | Expr::Await { expr: inner, .. }
        | Expr::NonNullAssert { expr: inner, .. } => {
            rewrite_expr(inner, renames, shadowed);
        }
        Expr::Call { callee, args, .. } => {
            rewrite_expr(callee, renames, shadowed);
            for a in args {
                rewrite_expr(a, renames, shadowed);
            }
        }
        Expr::MemberAccess { object, .. } | Expr::SafeMemberAccess { object, .. } => {
            rewrite_expr(object, renames, shadowed);
        }
        Expr::GenericMember {
            base, generic_args, ..
        } => {
            if !shadowed.contains(base.as_str()) {
                if let Some(mapped) = renames.get(base.as_str()) {
                    *base = mapped.clone();
                }
            }
            for g in generic_args {
                rewrite_type_ref(g, renames);
            }
        }
        Expr::SafeCall { object, args, .. } => {
            rewrite_expr(object, renames, shadowed);
            for a in args {
                rewrite_expr(a, renames, shadowed);
            }
        }
        Expr::SafeIndex { array, index, .. } => {
            rewrite_expr(array, renames, shadowed);
            rewrite_expr(index, renames, shadowed);
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            rewrite_expr(scrutinee, renames, shadowed);
            rewrite_match_arms(arms, renames, shadowed);
        }
        Expr::New {
            class_name,
            generic_args,
            args,
            ..
        } => {
            if let Some(mapped) = renames.get(class_name.as_str()) {
                *class_name = mapped.clone();
            }
            for g in generic_args {
                rewrite_type_ref(g, renames);
            }
            for a in args {
                rewrite_expr(a, renames, shadowed);
            }
        }
        Expr::ArrayLit { elements, .. } => {
            for e in elements {
                rewrite_expr(e, renames, shadowed);
            }
        }
        Expr::Index { array, index, .. } => {
            rewrite_expr(array, renames, shadowed);
            rewrite_expr(index, renames, shadowed);
        }
        Expr::Lambda {
            params,
            body_expr,
            body_block,
            ..
        } => {
            let mut inner_shadow = shadowed.clone();
            for p in params {
                rewrite_type_ref(&mut p.ty, renames);
                inner_shadow.insert(p.name.clone());
            }
            if let Some(e) = body_expr {
                rewrite_expr(e, renames, &inner_shadow);
            }
            if let Some(b) = body_block {
                rewrite_block(b, renames, &inner_shadow);
            }
        }
    }
}

fn rewrite_stmt(
    stmt: &mut Stmt,
    renames: &HashMap<String, String>,
    shadowed: &mut HashSet<String>,
) {
    match stmt {
        Stmt::VarDecl { ty, name, init, .. } => {
            rewrite_type_ref(ty, renames);
            rewrite_expr(init, renames, shadowed);
            shadowed.insert(name.clone());
        }
        Stmt::Assignment { target, value, .. } | Stmt::CompoundAssign { target, value, .. } => {
            rewrite_expr(target, renames, shadowed);
            rewrite_expr(value, renames, shadowed);
        }
        Stmt::Break { .. } | Stmt::Continue { .. } => {}
        Stmt::If {
            condition,
            then_branch,
            else_branch,
            ..
        } => {
            rewrite_expr(condition, renames, shadowed);
            rewrite_block(then_branch, renames, shadowed);
            if let Some(eb) = else_branch {
                rewrite_block(eb, renames, shadowed);
            }
        }
        Stmt::While {
            condition, body, ..
        } => {
            rewrite_expr(condition, renames, shadowed);
            rewrite_block(body, renames, shadowed);
        }
        Stmt::For {
            init,
            condition,
            update,
            body,
            ..
        } => {
            let mut loop_shadow = shadowed.clone();
            if let Some(i) = init {
                rewrite_stmt(i, renames, &mut loop_shadow);
            }
            if let Some(c) = condition {
                rewrite_expr(c, renames, &loop_shadow);
            }
            if let Some(u) = update {
                rewrite_stmt(u, renames, &mut loop_shadow);
            }
            rewrite_block(body, renames, &loop_shadow);
        }
        Stmt::ForIn {
            item_name,
            iterable,
            body,
            ..
        } => {
            rewrite_expr(iterable, renames, shadowed);
            let mut loop_shadow = shadowed.clone();
            loop_shadow.insert(item_name.clone());
            rewrite_block(body, renames, &loop_shadow);
        }
        Stmt::Return { value, .. } => {
            if let Some(v) = value {
                rewrite_expr(v, renames, shadowed);
            }
        }
        Stmt::TryCatch {
            try_block,
            catches,
            finally_block,
            ..
        } => {
            rewrite_block(try_block, renames, shadowed);
            for clause in catches {
                if let Some(ct) = &mut clause.param_type {
                    rewrite_type_ref(ct, renames);
                }
                let mut catch_shadow = shadowed.clone();
                if let Some(cp) = &clause.param {
                    catch_shadow.insert(cp.clone());
                }
                rewrite_block(&mut clause.body, renames, &catch_shadow);
            }
            if let Some(fb) = finally_block {
                rewrite_block(fb, renames, shadowed);
            }
        }
        Stmt::Throw { expr, .. } => {
            if let Some(e) = expr {
                rewrite_expr(e, renames, shadowed);
            }
        }
        Stmt::Match {
            scrutinee, arms, ..
        } => {
            rewrite_expr(scrutinee, renames, shadowed);
            rewrite_match_arms(arms, renames, shadowed);
        }
        Stmt::Expr { expr, .. } => {
            rewrite_expr(expr, renames, shadowed);
        }
    }
}

fn rewrite_block(
    block: &mut Block,
    renames: &HashMap<String, String>,
    outer_shadow: &HashSet<String>,
) {
    let mut local_shadow = outer_shadow.clone();
    for stmt in &mut block.statements {
        rewrite_stmt(stmt, renames, &mut local_shadow);
    }
}

/// Scope-aware AST symbol renamer used to isolate file-private, package-private,
/// aliased (`import "pkg" as p;`), and selective (`import { A as B } from "pkg";`) items
/// cleanly across Interpreter, Cranelift, and LLVM backends without name collisions.
pub fn rewrite_items_with_renames(items: &mut [Item], renames: &HashMap<String, String>) {
    if renames.is_empty() {
        return;
    }
    for item in items.iter_mut() {
        match item {
            Item::Class(cls) => {
                if let Some(mapped) = renames.get(&cls.name) {
                    cls.name = mapped.clone();
                }
                if let Some(ext) = &mut cls.extends {
                    if let Some(mapped) = renames.get(ext.as_str()) {
                        *ext = mapped.clone();
                    }
                }
                for iface in &mut cls.implements {
                    if let Some(mapped) = renames.get(iface.as_str()) {
                        *iface = mapped.clone();
                    }
                }
                let generic_shadow: HashSet<String> = cls.generic_params.iter().cloned().collect();
                for member in &mut cls.members {
                    match member {
                        ClassMember::Field(f) => {
                            rewrite_type_ref(&mut f.ty, renames);
                            if let Some(init) = &mut f.init {
                                rewrite_expr(init, renames, &generic_shadow);
                            }
                        }
                        ClassMember::Constructor(c) => {
                            let mut shadow = generic_shadow.clone();
                            for p in &mut c.params {
                                rewrite_type_ref(&mut p.ty, renames);
                                shadow.insert(p.name.clone());
                            }
                            rewrite_block(&mut c.body, renames, &shadow);
                        }
                        ClassMember::Method(m) => {
                            let mut shadow = generic_shadow.clone();
                            for gp in &m.func.generic_params {
                                shadow.insert(gp.clone());
                            }
                            for p in &mut m.func.params {
                                rewrite_type_ref(&mut p.ty, renames);
                                shadow.insert(p.name.clone());
                            }
                            if let Some(rt) = &mut m.func.return_type {
                                rewrite_type_ref(rt, renames);
                            }
                            rewrite_block(&mut m.func.body, renames, &shadow);
                        }
                    }
                }
            }
            Item::Enum(en) => {
                if let Some(mapped) = renames.get(&en.name) {
                    en.name = mapped.clone();
                }
                let generic_shadow: HashSet<String> = en.generic_params.iter().cloned().collect();
                for variant in &mut en.variants {
                    for field in &mut variant.fields {
                        rewrite_type_ref(&mut field.ty, renames);
                    }
                }
                for m in &mut en.methods {
                    let mut shadow = generic_shadow.clone();
                    for gp in &m.func.generic_params {
                        shadow.insert(gp.clone());
                    }
                    for p in &mut m.func.params {
                        rewrite_type_ref(&mut p.ty, renames);
                        shadow.insert(p.name.clone());
                    }
                    if let Some(rt) = &mut m.func.return_type {
                        rewrite_type_ref(rt, renames);
                    }
                    rewrite_block(&mut m.func.body, renames, &shadow);
                }
            }
            Item::Interface(iface) => {
                if let Some(mapped) = renames.get(&iface.name) {
                    iface.name = mapped.clone();
                }
                for sig in &mut iface.methods {
                    for p in &mut sig.params {
                        rewrite_type_ref(&mut p.ty, renames);
                    }
                    if let Some(rt) = &mut sig.return_type {
                        rewrite_type_ref(rt, renames);
                    }
                }
            }
            Item::Function(func) => {
                if let Some(mapped) = renames.get(&func.name) {
                    func.name = mapped.clone();
                }
                let mut shadow: HashSet<String> = func.generic_params.iter().cloned().collect();
                for p in &mut func.params {
                    rewrite_type_ref(&mut p.ty, renames);
                    shadow.insert(p.name.clone());
                }
                if let Some(rt) = &mut func.return_type {
                    rewrite_type_ref(rt, renames);
                }
                rewrite_block(&mut func.body, renames, &shadow);
            }
            Item::ExternFunc(ext) => {
                if let Some(mapped) = renames.get(&ext.name) {
                    ext.name = mapped.clone();
                }
                for p in &mut ext.params {
                    rewrite_type_ref(&mut p.ty, renames);
                }
                if let Some(rt) = &mut ext.return_type {
                    rewrite_type_ref(rt, renames);
                }
            }
            Item::Namespace(ns) => {
                if let Some(mapped) = renames.get(&ns.name) {
                    ns.name = mapped.clone();
                }
                rewrite_items_with_renames(&mut ns.items, renames);
            }
            Item::Import(_) => {}
        }
    }
}

/// Wraps top-level items from an imported module using Syntra's canonical module
/// exposure rules: classes, interfaces, and existing namespaces stay top-level,
/// and top-level functions are exposed both under the module's namespace
/// (`module_name.fn()`) and at top level unless a matching namespace already exists.
/// Shared by both `ModuleLoader` and the LSP so compiler and editor semantics stay in lockstep.
pub fn wrap_imported_module_items(
    import_path: &str,
    child_items: Vec<Item>,
    import_span: Span,
) -> Vec<Item> {
    let clean_path = import_path.strip_suffix(".syn").unwrap_or(import_path);
    let mod_part = clean_path.rsplit('/').next().unwrap_or(clean_path);
    let raw_module_name = mod_part.rsplit('.').next().unwrap_or(mod_part);
    let module_name = raw_module_name.replace('-', "_");

    let mut module_items = Vec::new();

    let already_has_matching_namespace = child_items.iter().any(|item| {
        if let Item::Namespace(ns) = item {
            ns.name.eq_ignore_ascii_case(&module_name)
        } else {
            false
        }
    });

    let mut top_level_classes = Vec::new();
    let mut top_level_funcs = Vec::new();
    let mut other_items = Vec::new();

    for item in child_items {
        match item {
            Item::Class(_) | Item::Enum(_) | Item::Interface(_) => {
                top_level_classes.push(item);
            }
            Item::Function(ref f) if !f.name.starts_with("__priv_") => {
                top_level_funcs.push(item);
            }
            _ => {
                other_items.push(item);
            }
        }
    }

    module_items.extend(top_level_classes);
    module_items.extend(other_items);

    if already_has_matching_namespace {
        module_items.extend(top_level_funcs);
    } else if !top_level_funcs.is_empty() {
        module_items.push(Item::Namespace(NamespaceDecl {
            visibility: Visibility::Public,
            name: module_name,
            doc: None,
            items: top_level_funcs.clone(),
            span: import_span,
        }));
        module_items.extend(top_level_funcs);
    }

    module_items
}

/// Multi-file module loader and dependency resolver for Syntra.
pub struct ModuleLoader {
    loaded_files: HashSet<(PathBuf, String)>,
    search_paths: Vec<PathBuf>,
    allowed_roots: Vec<PathBuf>,
    package_roots: Vec<(String, PathBuf)>,
    stdlib_roots: Vec<PathBuf>,
    root_manifest_dir: Option<PathBuf>,
    priv_counter: u64,
    pub sources: HashMap<PathBuf, String>,
    source_files: Vec<SourceFileEntry>,
    source_file_ids: HashMap<PathBuf, u32>,
    package_manifest: Option<(PathBuf, PackageManifest)>,
}

impl Default for ModuleLoader {
    fn default() -> Self {
        Self::new()
    }
}

impl ModuleLoader {
    pub fn new() -> Self {
        // Never seed unconditional CWD `"."` into search_paths / allowed_roots;
        // allowed_roots is explicitly scoped to the entry file's directory, manifest_dir,
        // validated dependency paths, explicit caller search_paths, and verified stdlib dirs.
        let mut search_paths = vec![PathBuf::from("stdlib")];
        if let Ok(env_dir) = std::env::var("SYNTRA_STDLIB_DIR") {
            let p = PathBuf::from(env_dir);
            if p.is_dir() && !search_paths.iter().any(|s| s == &p) {
                search_paths.push(p);
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(exe_dir) = exe.parent() {
                for candidate in [
                    exe_dir.join("stdlib"),
                    exe_dir.join("../share/syntra/stdlib"),
                    exe_dir.join("../stdlib"),
                ] {
                    if candidate.is_dir() && !search_paths.iter().any(|p| p == &candidate) {
                        search_paths.push(candidate);
                    }
                }
            }
            let mut cur = exe.parent();
            for _ in 0..4 {
                if let Some(dir) = cur {
                    let candidate = dir.join("stdlib");
                    if candidate.join("syntax.syn").is_file()
                        && !search_paths.iter().any(|p| p == &candidate)
                    {
                        search_paths.push(candidate);
                        break;
                    }
                    cur = dir.parent();
                } else {
                    break;
                }
            }
        }
        let stdlib_roots: Vec<PathBuf> = search_paths
            .iter()
            .filter_map(|p| p.canonicalize().ok())
            .collect();
        Self {
            loaded_files: HashSet::new(),
            search_paths,
            allowed_roots: Vec::new(),
            package_roots: Vec::new(),
            stdlib_roots,
            root_manifest_dir: None,
            priv_counter: 0,
            sources: HashMap::new(),
            source_files: Vec::new(),
            source_file_ids: HashMap::new(),
            package_manifest: None,
        }
    }

    fn register_source_file(&mut self, canonical: &Path, raw_path: &Path, source: &str) -> u32 {
        if let Some(&existing) = self.source_file_ids.get(canonical) {
            return existing;
        }
        let display_path = self
            .root_manifest_dir
            .as_deref()
            .and_then(|root| canonical.strip_prefix(root).ok())
            .or_else(|| {
                std::env::current_dir()
                    .ok()
                    .and_then(|cwd| cwd.canonicalize().ok())
                    .and_then(|cwd| {
                        canonical
                            .strip_prefix(&cwd)
                            .ok()
                            .map(|rel| rel.to_path_buf())
                    })
                    .as_deref()
                    .map(|_| raw_path)
            })
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|| {
                if let Ok(cwd) = std::env::current_dir().and_then(|c| c.canonicalize()) {
                    if let Ok(rel) = canonical.strip_prefix(&cwd) {
                        return rel.to_string_lossy().replace('\\', "/");
                    }
                }
                raw_path.to_string_lossy().replace('\\', "/")
            });
        self.source_files
            .push(SourceFileEntry::new(display_path, source.to_string()));
        let file_id = self.source_files.len() as u32;
        self.source_file_ids
            .insert(canonical.to_path_buf(), file_id);
        file_id
    }

    pub fn with_search_paths(mut self, paths: Vec<PathBuf>) -> Self {
        self.search_paths.extend(paths);
        self
    }

    /// Supplies the exact parsed manifest already checked by the package
    /// integrity gate, avoiding a second read with different source state.
    pub fn with_package_manifest(
        mut self,
        manifest_path: PathBuf,
        manifest: PackageManifest,
    ) -> Self {
        self.package_manifest = Some((manifest_path, manifest));
        self
    }

    fn refresh_allowed_roots(&mut self, root_path: &Path, manifest_dir: Option<&Path>) {
        self.allowed_roots.clear();
        if let Some(parent) = root_path.parent() {
            let dir = if parent.as_os_str().is_empty() {
                Path::new(".")
            } else {
                parent
            };
            if let Ok(canon) = dir.canonicalize() {
                self.allowed_roots.push(canon);
            }
        }
        if let Some(mdir) = manifest_dir {
            let dir = if mdir.as_os_str().is_empty() {
                Path::new(".")
            } else {
                mdir
            };
            if let Ok(canon) = dir.canonicalize() {
                if !self.allowed_roots.contains(&canon) {
                    self.allowed_roots.push(canon);
                }
            }
        }
        for sp in &self.search_paths {
            if let Ok(canon) = sp.canonicalize() {
                if !self.allowed_roots.contains(&canon) {
                    self.allowed_roots.push(canon);
                }
            }
        }
    }

    fn is_within_allowed_roots(&self, candidate: &Path) -> bool {
        let Ok(canon) = candidate.canonicalize() else {
            return false;
        };
        if self.allowed_roots.is_empty() {
            return false;
        }
        self.allowed_roots
            .iter()
            .any(|root| canon.starts_with(root))
    }

    /// Loads an entry-point Syntra source file and recursively resolves all `import` statements.
    pub fn load_program(&mut self, root_path: &Path) -> Result<Program, Vec<Diagnostic>> {
        let canonical_root = root_path
            .canonicalize()
            .unwrap_or_else(|_| root_path.to_path_buf());
        self.loaded_files
            .insert((canonical_root.clone(), String::new()));

        // Use the already integrity-checked manifest when the caller supplies
        // one. Direct loader users still get strict parsing and read failures.
        let loaded_manifest = match self.package_manifest.take() {
            Some(manifest) => Some(manifest),
            None => read_package_manifest(root_path).map_err(|errors| {
                errors
                    .into_iter()
                    .map(|error| Diagnostic::error("PKG-001", error, Span::default()))
                    .collect::<Vec<_>>()
            })?,
        };
        let mut manifest_dir_opt = None;
        if let Some((manifest_path, manifest)) = loaded_manifest {
            let manifest_dir = manifest_path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            manifest_dir_opt = Some(manifest_dir.to_path_buf());
            let canon_manifest_dir = manifest_dir
                .canonicalize()
                .unwrap_or_else(|_| manifest_dir.to_path_buf());
            self.root_manifest_dir = Some(canon_manifest_dir.clone());
            // Register the current package's own root so integration tests (`tests/*.syn`)
            // and binaries can cleanly `import "<package_name>"` and `import "<package_name>/<submod>"`.
            if !manifest.name.is_empty() {
                self.search_paths.push(manifest_dir.to_path_buf());
                self.search_paths.push(manifest_dir.join("src"));
                self.package_roots
                    .push((manifest.name.clone(), manifest_dir.to_path_buf()));
            }
            for dep in &manifest.dependencies {
                if let Some(path) = &dep.path {
                    validate_dependency_path(&dep.name, path).map_err(|error| {
                        vec![Diagnostic::error("PKG-002", error, Span::default())]
                    })?;
                    let direct = manifest_dir.join(path);
                    if let Ok(canon_dep) = direct.canonicalize() {
                        if !canon_dep.starts_with(&canon_manifest_dir) {
                            return Err(vec![Diagnostic::error(
                                "PKG-002",
                                format!(
                                    "Dependency '{}' path '{}' resolves outside manifest directory",
                                    dep.name, path
                                ),
                                Span::default(),
                            )]);
                        }
                    }
                    self.search_paths.push(direct.clone());
                    self.search_paths.push(direct.join("src"));
                    self.package_roots.push((dep.name.clone(), direct));
                }
                if dep.git.is_some() {
                    let git_path = resolve_git_dependency(manifest_dir, dep).map_err(|error| {
                        vec![Diagnostic::error(
                            "PKG-002",
                            format!(
                                "Failed to resolve declared dependency '{}': {error}",
                                dep.name
                            ),
                            Span::default(),
                        )]
                    })?;
                    self.search_paths.push(git_path.clone());
                    self.search_paths.push(git_path.join("src"));
                    self.package_roots.push((dep.name.clone(), git_path));
                }
                let package_dir = manifest_dir
                    .join(".syntra")
                    .join("packages")
                    .join(&dep.name);
                self.search_paths.push(package_dir.clone());
                self.search_paths.push(package_dir.join("src"));
                if package_dir.is_dir() {
                    self.package_roots.push((dep.name.clone(), package_dir));
                }

                let local_package_dir = manifest_dir.join("packages").join(&dep.name);
                self.search_paths.push(local_package_dir.clone());
                self.search_paths.push(local_package_dir.join("src"));
                if local_package_dir.is_dir() {
                    self.package_roots
                        .push((dep.name.clone(), local_package_dir));
                }
            }
            // Include transitive package roots from resolved dependencies' own manifests.
            for (pkg_name, pkg_root) in collect_package_roots_readonly(manifest_dir, &manifest) {
                let already = self
                    .package_roots
                    .iter()
                    .any(|(n, r)| n == &pkg_name && r == &pkg_root);
                if !already {
                    self.search_paths.push(pkg_root.clone());
                    self.search_paths.push(pkg_root.join("src"));
                    self.package_roots.push((pkg_name, pkg_root));
                }
            }
        }
        self.refresh_allowed_roots(&canonical_root, manifest_dir_opt.as_deref());

        let source = fs::read_to_string(root_path).map_err(|err| {
            vec![Diagnostic::error(
                "LANG-001",
                format!(
                    "Failed to read source file '{}': {}",
                    root_path.display(),
                    err
                ),
                Span::default(),
            )]
        })?;

        let root_file_id = self.register_source_file(&canonical_root, root_path, &source);
        self.sources.insert(canonical_root, source.clone());

        let root_prog = syntra_syntax::parse_with_file_id(&source, root_file_id)?;
        let mut final_items = Vec::new();

        for item in root_prog.items {
            if let Item::Import(import_decl) = &item {
                let imported_items = self.resolve_import(import_decl, root_path)?;
                final_items.extend(imported_items);
            } else {
                final_items.push(item);
            }
        }

        Ok(Program {
            items: final_items,
            source_files: self.source_files.clone(),
        })
    }

    fn next_priv_id(&mut self) -> u64 {
        self.priv_counter += 1;
        self.priv_counter
    }

    /// Identifies the deepest canonical package root owning `file`, used to enforce
    /// strict `Visibility::Package` vs `Visibility::Public` boundaries.
    fn package_root_for_file(&self, file: &Path) -> Option<PathBuf> {
        let canon = file.canonicalize().unwrap_or_else(|_| file.to_path_buf());
        let mut best: Option<PathBuf> = None;
        let mut consider = |root: PathBuf| {
            if canon.starts_with(&root) {
                let replace = match &best {
                    None => true,
                    Some(prev) => root.as_os_str().len() > prev.as_os_str().len(),
                };
                if replace {
                    best = Some(root);
                }
            }
        };
        if let Some(ref rm) = self.root_manifest_dir {
            consider(rm.clone());
        }
        for (_, r) in &self.package_roots {
            if let Ok(cr) = r.canonicalize() {
                consider(cr);
            }
        }
        for sr in &self.stdlib_roots {
            consider(sr.clone());
        }
        best
    }

    fn is_cross_package(&self, importer: &Path, imported: &Path) -> bool {
        let r_from = self.package_root_for_file(importer);
        let r_to = self.package_root_for_file(imported);
        match (r_from, r_to) {
            (Some(a), Some(b)) => a != b,
            (None, Some(_)) | (Some(_), None) => true,
            // Loose standalone scripts with no manifest in the same directory share package scope
            (None, None) => false,
        }
    }

    fn import_cache_key(kind: &ImportKind) -> String {
        match kind {
            ImportKind::Wildcard => String::new(),
            ImportKind::Aliased(a) => format!("as:{a}"),
            ImportKind::Selective(syms) => {
                let mut parts: Vec<String> = syms
                    .iter()
                    .map(|s| match &s.alias {
                        Some(al) => format!("{}={al}", s.name),
                        None => s.name.clone(),
                    })
                    .collect();
                parts.sort();
                format!("sel:{}", parts.join(","))
            }
        }
    }

    /// Loads a module and its intra-package submodules as a cohesive unit, returning:
    /// `(own_pkg_items, hidden_file_private_names, external_transitive_items)`.
    #[allow(clippy::type_complexity)]
    fn load_package_unit(
        &mut self,
        file: &Path,
        unit_pkg_root: Option<&Path>,
        record_wildcard_loaded: bool,
        unit_visited: &mut HashSet<PathBuf>,
        import_span: Span,
    ) -> Result<(Vec<Item>, HashSet<String>, Vec<Item>), Vec<Diagnostic>> {
        let canonical = file.canonicalize().unwrap_or_else(|_| file.to_path_buf());
        if !unit_visited.insert(canonical.clone()) {
            return Ok((Vec::new(), HashSet::new(), Vec::new()));
        }
        if record_wildcard_loaded && !self.loaded_files.insert((canonical.clone(), String::new())) {
            return Ok((Vec::new(), HashSet::new(), Vec::new()));
        }

        let source = fs::read_to_string(file).map_err(|err| {
            vec![Diagnostic::error(
                "LANG-001",
                format!("Failed to read imported file '{}': {}", file.display(), err),
                import_span,
            )]
        })?;
        let unit_file_id = self.register_source_file(&canonical, file, &source);
        self.sources.insert(canonical.clone(), source.clone());

        let prog = syntra_syntax::parse_with_file_id(&source, unit_file_id)?;
        let mut own_file_items = Vec::new();
        let mut file_private_names = HashSet::new();
        let mut file_private_renames = HashMap::new();
        let mut sub_own_items = Vec::new();
        let mut sub_private_names = HashSet::new();
        let mut external_items = Vec::new();

        for item in prog.items {
            if let Item::Import(child_import) = &item {
                let child_file =
                    self.find_module_file(&child_import.path, file)
                        .ok_or_else(|| {
                            vec![Diagnostic::error(
                                "LANG-021",
                                format!(
                                    "Could not resolve import '{}' from '{}'",
                                    child_import.path,
                                    file.display()
                                ),
                                child_import.span,
                            )]
                        })?;
                let child_pkg_root = self.package_root_for_file(&child_file);
                let same_unit = matches!(
                    (unit_pkg_root, child_pkg_root.as_deref()),
                    (Some(a), Some(b)) if a == b
                ) || (unit_pkg_root.is_none() && child_pkg_root.is_none());

                if same_unit && matches!(child_import.kind, ImportKind::Wildcard) {
                    let (so, sp, se) = self.load_package_unit(
                        &child_file,
                        unit_pkg_root,
                        record_wildcard_loaded,
                        unit_visited,
                        child_import.span,
                    )?;
                    sub_own_items.extend(so);
                    sub_private_names.extend(sp);
                    external_items.extend(se);
                } else {
                    let ext = self.resolve_import(child_import, file)?;
                    external_items.extend(ext);
                }
            } else {
                // Always strip top-level `func main()` from imported modules so importing
                // another package's `src/main.syn` never collides with the consumer's `func main()`.
                if let Item::Function(ref f) = item {
                    if f.name == "main" {
                        continue;
                    }
                }
                if let Some((name, Visibility::Private)) = item_name_and_visibility(&item) {
                    let pid = self.next_priv_id();
                    file_private_names.insert(name.to_string());
                    file_private_renames.insert(name.to_string(), format!("__priv_f{pid}_{name}"));
                }
                own_file_items.push(item);
            }
        }

        // Isolate file-private (`private`) symbols inside this file's own AST before combining
        if !file_private_renames.is_empty() {
            rewrite_items_with_renames(&mut own_file_items, &file_private_renames);
        }

        let mut combined_own = sub_own_items;
        combined_own.extend(own_file_items);
        let mut combined_priv = sub_private_names;
        combined_priv.extend(file_private_names);
        Ok((combined_own, combined_priv, external_items))
    }

    fn resolve_import(
        &mut self,
        import_decl: &ImportDecl,
        current_file: &Path,
    ) -> Result<Vec<Item>, Vec<Diagnostic>> {
        let import_path = import_decl.path.as_str();
        let import_span = import_decl.span;
        let resolved_file = self
            .find_module_file(import_path, current_file)
            .ok_or_else(|| {
                vec![Diagnostic::error(
                    "LANG-021",
                    format!(
                        "Could not resolve import '{}' from '{}'",
                        import_path,
                        current_file.display()
                    ),
                    import_span,
                )]
            })?;

        let canonical = resolved_file
            .canonicalize()
            .unwrap_or_else(|_| resolved_file.clone());
        let is_wildcard = matches!(import_decl.kind, ImportKind::Wildcard);
        let cache_key = (canonical.clone(), Self::import_cache_key(&import_decl.kind));
        if self.loaded_files.contains(&cache_key) {
            return Ok(Vec::new());
        }
        if !is_wildcard {
            self.loaded_files.insert(cache_key);
        }

        let is_cross_pkg = self.is_cross_package(current_file, &resolved_file);
        let imported_pkg_root = self.package_root_for_file(&resolved_file);
        let mut unit_visited = HashSet::new();
        let (mut own_items, file_private_names, external_items) = self.load_package_unit(
            &resolved_file,
            imported_pkg_root.as_deref(),
            is_wildcard,
            &mut unit_visited,
            import_span,
        )?;

        // Classify items inside `own_items` as visible vs hidden according to strict Option 1 rules:
        // - Cross-package: ONLY `Visibility::Public` is visible; `Visibility::Package` is hidden.
        // - Same-package: BOTH `Visibility::Public` and `Visibility::Package` are visible.
        // - `Visibility::Private` was already isolated per-file (`__priv_f*`) and tracked in `file_private_names`.
        let mut visible_names: HashSet<String> = HashSet::new();
        let mut pkg_hidden_names: HashSet<String> = HashSet::new();
        let mut renames: HashMap<String, String> = HashMap::new();
        let pkg_scope_id = self.next_priv_id();

        for item in &own_items {
            if let Some((name, vis)) = item_name_and_visibility(item) {
                if name.starts_with("__priv_") {
                    continue;
                }
                if is_cross_pkg && vis != Visibility::Public {
                    pkg_hidden_names.insert(name.to_string());
                    renames.insert(name.to_string(), format!("__priv_p{pkg_scope_id}_{name}"));
                } else {
                    visible_names.insert(name.to_string());
                }
            }
        }

        let mut output_items = external_items;

        match &import_decl.kind {
            ImportKind::Wildcard => {
                if !renames.is_empty() {
                    rewrite_items_with_renames(&mut own_items, &renames);
                }
                output_items.extend(wrap_imported_module_items(
                    import_path,
                    own_items,
                    import_span,
                ));
            }
            ImportKind::Aliased(alias) => {
                for name in &visible_names {
                    renames.insert(name.clone(), format!("{alias}_{name}"));
                }
                rewrite_items_with_renames(&mut own_items, &renames);
                output_items.extend(own_items);
            }
            ImportKind::Selective(symbols) => {
                let mut selected_originals: HashSet<String> = HashSet::new();
                for sym in symbols {
                    if file_private_names.contains(&sym.name) {
                        return Err(vec![Diagnostic::error(
                            "LANG-022",
                            format!(
                                "Cannot import private symbol '{}' from '{}'",
                                sym.name, import_path
                            ),
                            sym.span,
                        )]);
                    }
                    if pkg_hidden_names.contains(&sym.name) {
                        return Err(vec![Diagnostic::error(
                            "LANG-022",
                            format!(
                                "Cannot import package-private symbol '{}' from external package '{}' (mark it `public` to export it)",
                                sym.name, import_path
                            ),
                            sym.span,
                        )]);
                    }
                    if !visible_names.contains(&sym.name) {
                        return Err(vec![Diagnostic::error(
                            "LANG-024",
                            format!("Symbol '{}' not found in '{}'", sym.name, import_path),
                            sym.span,
                        )]);
                    }
                    selected_originals.insert(sym.name.clone());
                    if let Some(ref local_alias) = sym.alias {
                        renames.insert(sym.name.clone(), local_alias.clone());
                    }
                }
                // Hide unselected visible symbols under a private prefix so selected items'
                // method bodies still reference their sibling types cleanly without leaking names.
                for name in &visible_names {
                    if !selected_originals.contains(name) {
                        renames.insert(name.clone(), format!("__priv_s{pkg_scope_id}_{name}"));
                    }
                }
                rewrite_items_with_renames(&mut own_items, &renames);
                output_items.extend(own_items);
            }
        }

        Ok(output_items)
    }

    fn find_module_file(&self, import_path: &str, current_file: &Path) -> Option<PathBuf> {
        let parent_dir = current_file.parent().unwrap_or_else(|| Path::new("."));

        // 0. Shorthand standard library imports: `import "std/http.syn"` or `import "std/sqlite"`
        if let Some(std_rel) = import_path.strip_prefix("std/") {
            let cand_rel = if std_rel.ends_with(".syn") {
                std_rel.to_string()
            } else {
                format!("{std_rel}.syn")
            };
            for sp in &self.search_paths {
                let direct_sp = sp.join(&cand_rel);
                if direct_sp.is_file() && self.is_within_allowed_roots(&direct_sp) {
                    return Some(direct_sp);
                }
            }
        }

        // 0.5. Declared package roots (`import "<pkg>"` -> strictly `src/main.syn`,
        //      and `import "<pkg>/<subpath>"` -> strictly `src/<subpath>.syn`)
        for (pkg_name, pkg_root) in &self.package_roots {
            if let Some(found) = resolve_package_module_file(pkg_name, pkg_root, import_path) {
                if self.is_within_allowed_roots(&found) {
                    return Some(found);
                }
            }
        }

        // 1. Direct relative or search-path `.syn` file path
        if import_path.ends_with(".syn") || import_path.contains('/') || import_path.contains('\\')
        {
            let rel_with_ext = if import_path.ends_with(".syn") {
                import_path.to_string()
            } else {
                format!("{import_path}.syn")
            };
            let direct = parent_dir.join(&rel_with_ext);
            if direct.is_file() && self.is_within_allowed_roots(&direct) {
                return Some(direct);
            }
            for sp in &self.search_paths {
                let direct_sp = sp.join(&rel_with_ext);
                if direct_sp.is_file() && self.is_within_allowed_roots(&direct_sp) {
                    return Some(direct_sp);
                }
            }
        }

        let clean_path = import_path.strip_suffix(".syn").unwrap_or(import_path);
        let rel_str = clean_path.replace('.', "/");
        let syn_name = format!("{rel_str}.syn");

        let direct_rel = parent_dir.join(&syn_name);
        if direct_rel.is_file() && self.is_within_allowed_roots(&direct_rel) {
            return Some(direct_rel);
        }

        for sp in &self.search_paths {
            let c = sp.join(&syn_name);
            if c.is_file() && self.is_within_allowed_roots(&c) {
                return Some(c);
            }
        }

        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_package_manifest_syntra_dsl() {
        let syn_manifest = r#"
        // Package.syn - Syntra Package Manifest
        package Config {
            name = "my_awesome_app";
            version = "1.2.3";
            edition = "2026";

            dependencies = [
                Dependency.version("math_lib", "2.0.0"),
                Dependency.path("helpers", "./libs/helpers"),
                Dependency.package("engine", "0.5.0", "./vendor/engine"),
                "network: 1.0.0",
                "storage = ./libs/storage"
            ];

            optimization {
                pgo = "locked";
                telemetry_mode = "sampling";
            }

            build {
                mode = "native";
            }

            network {
                tls_provider = "pure";
            }
        }
        "#;

        let manifest = PackageManifest::parse(syn_manifest);
        assert_eq!(manifest.name, "my_awesome_app");
        assert_eq!(manifest.version, "1.2.3");
        assert_eq!(manifest.edition, "2026");
        assert_eq!(manifest.dependencies.len(), 5);
        assert_eq!(manifest.optimization.pgo.as_deref(), Some("locked"));
        assert_eq!(
            manifest.optimization.telemetry_mode.as_deref(),
            Some("sampling")
        );
        assert_eq!(manifest.build.mode.as_deref(), Some("native"));
        assert_eq!(manifest.network.tls_provider.as_deref(), Some("pure"));

        assert_eq!(manifest.dependencies[0].name, "math_lib");
        assert_eq!(manifest.dependencies[0].version.as_deref(), Some("2.0.0"));
        assert_eq!(manifest.dependencies[0].path, None);

        assert_eq!(manifest.dependencies[1].name, "helpers");
        assert_eq!(manifest.dependencies[1].version, None);
        assert_eq!(
            manifest.dependencies[1].path.as_deref(),
            Some("./libs/helpers")
        );

        assert_eq!(manifest.dependencies[2].name, "engine");
        assert_eq!(manifest.dependencies[2].version.as_deref(), Some("0.5.0"));
        assert_eq!(
            manifest.dependencies[2].path.as_deref(),
            Some("./vendor/engine")
        );

        assert_eq!(manifest.dependencies[3].name, "network");
        assert_eq!(manifest.dependencies[3].version.as_deref(), Some("1.0.0"));

        assert_eq!(manifest.dependencies[4].name, "storage");
        assert_eq!(
            manifest.dependencies[4].path.as_deref(),
            Some("./libs/storage")
        );
    }

    #[test]
    fn validates_memory_domain_manifest_setting_strict_and_fail_closed() {
        let valid_syntra_strict = r#"
            package Config {
                name = "memory_domain_test"
                version = "0.1.0"
                build {
                    mode = "native"
                    memory_domains = "strict"
                }
            }
        "#;
        let valid_toml_strict = r#"
            [package]
            name = "memory_domain_test"
            version = "0.1.0"

            [build]
            mode = "native"
            memory_domains = "strict"
        "#;
        for manifest_src in [valid_syntra_strict, valid_toml_strict] {
            let parsed = PackageManifest::parse_checked(manifest_src)
                .expect("strict memory_domains must parse cleanly");
            assert!(parsed.strict_memory_domains());
        }

        let valid_off = r#"
            package Config {
                name = "memory_domain_off"
                version = "0.1.0"
                build {
                    memory_domains = "off"
                }
            }
        "#;
        let parsed_off = PackageManifest::parse_checked(valid_off).expect("off parses");
        assert!(!parsed_off.strict_memory_domains());

        let invalid_syntra = r#"
            package Config {
                name = "memory_domain_bad"
                version = "0.1.0"
                build {
                    memory_domains = "relaxed"
                }
            }
        "#;
        let invalid_toml = r#"
            [package]
            name = "memory_domain_bad"
            version = "0.1.0"

            [build]
            memory_domains = "unsafe"
        "#;
        for manifest in [invalid_syntra, invalid_toml] {
            let errors = PackageManifest::parse_checked(manifest)
                .expect_err("unknown memory-domain modes must fail closed");
            assert!(errors
                .iter()
                .any(|error| error.contains("Unsupported build.memory_domains")));
        }
    }

    #[test]
    fn test_package_manifest_toml_backward_compat() {
        let toml_manifest = r#"
        [package]
        name = "legacy_pkg"
        version = "0.9.0"
        edition = "2026"

        [dependencies]
        math = "1.0.0"
        helpers = { path = "./helpers" }

        [optimization]
        pgo = "locked"
        telemetry_mode = "sampling"

        [build]
        mode = "native"

        [network]
        tls_provider = "pure"
        "#;

        let manifest = PackageManifest::parse(toml_manifest);
        assert_eq!(manifest.name, "legacy_pkg");
        assert_eq!(manifest.version, "0.9.0");
        assert_eq!(manifest.dependencies.len(), 2);
        assert_eq!(manifest.optimization.pgo.as_deref(), Some("locked"));
        assert_eq!(
            manifest.optimization.telemetry_mode.as_deref(),
            Some("sampling")
        );
        assert_eq!(manifest.build.mode.as_deref(), Some("native"));
        assert_eq!(manifest.network.tls_provider.as_deref(), Some("pure"));
    }

    #[test]
    fn test_package_manifest_git_dependencies() {
        let syn_manifest = r#"
        package Config {
            name = "git_app";
            version = "1.0.0";
            dependencies = [
                Dependency.git("remote_lib", "https://github.com/syntra-lang/remote-lib.git"),
                Dependency.gitBranch("feature_pkg", "https://github.com/syntra-lang/feature.git", "develop"),
                Dependency.gitTag("stable_pkg", "https://github.com/syntra-lang/stable.git", "v2.0.0"),
                Dependency.gitRev("pinned_pkg", "https://github.com/syntra-lang/pinned.git", "abc1234"),
                "simple_git: git+https://github.com/syntra-lang/simple.git"
            ];
        }
        "#;
        let manifest = PackageManifest::parse(syn_manifest);
        assert_eq!(manifest.dependencies.len(), 5);

        assert_eq!(manifest.dependencies[0].name, "remote_lib");
        assert_eq!(
            manifest.dependencies[0].git.as_deref(),
            Some("https://github.com/syntra-lang/remote-lib.git")
        );
        assert_eq!(manifest.dependencies[0].branch, None);

        assert_eq!(manifest.dependencies[1].name, "feature_pkg");
        assert_eq!(
            manifest.dependencies[1].git.as_deref(),
            Some("https://github.com/syntra-lang/feature.git")
        );
        assert_eq!(manifest.dependencies[1].branch.as_deref(), Some("develop"));

        assert_eq!(manifest.dependencies[2].name, "stable_pkg");
        assert_eq!(
            manifest.dependencies[2].git.as_deref(),
            Some("https://github.com/syntra-lang/stable.git")
        );
        assert_eq!(manifest.dependencies[2].tag.as_deref(), Some("v2.0.0"));

        assert_eq!(manifest.dependencies[3].name, "pinned_pkg");
        assert_eq!(
            manifest.dependencies[3].git.as_deref(),
            Some("https://github.com/syntra-lang/pinned.git")
        );
        assert_eq!(manifest.dependencies[3].rev.as_deref(), Some("abc1234"));

        assert_eq!(manifest.dependencies[4].name, "simple_git");
        assert_eq!(
            manifest.dependencies[4].git.as_deref(),
            Some("https://github.com/syntra-lang/simple.git")
        );

        let toml_manifest = r#"
        [package]
        name = "git_toml"
        version = "1.0.0"

        [dependencies]
        remote = { git = "https://github.com/syntra-lang/remote.git", branch = "main" }
        tagged = { git = "https://github.com/syntra-lang/tagged.git", tag = "v1.0" }
        direct_git = "git+https://github.com/syntra-lang/direct.git"
        "#;
        let toml_parsed = PackageManifest::parse(toml_manifest);
        assert_eq!(toml_parsed.dependencies.len(), 3);
        assert_eq!(toml_parsed.dependencies[0].name, "remote");
        assert_eq!(
            toml_parsed.dependencies[0].git.as_deref(),
            Some("https://github.com/syntra-lang/remote.git")
        );
        assert_eq!(toml_parsed.dependencies[0].branch.as_deref(), Some("main"));
        assert_eq!(toml_parsed.dependencies[1].name, "tagged");
        assert_eq!(toml_parsed.dependencies[1].tag.as_deref(), Some("v1.0"));
        assert_eq!(toml_parsed.dependencies[2].name, "direct_git");
        assert_eq!(
            toml_parsed.dependencies[2].git.as_deref(),
            Some("https://github.com/syntra-lang/direct.git")
        );
    }

    #[test]
    fn checked_manifest_parsers_reject_malformed_dependency_entries() {
        let syn_manifest = r#"
package demo {
    name = "demo"
    version = "1.0.0"
    dependencies = [
        not_a_dependency
    ]
}
"#;
        let toml_manifest = r#"
[package]
name = "demo"
version = "1.0.0"

[dependencies]
dep = []
"#;

        assert!(PackageManifest::parse_checked(syn_manifest).is_err());
        assert!(PackageManifest::parse_checked(toml_manifest).is_err());
    }

    #[test]
    fn rejects_git_flag_injection_unsafe_schemes_and_import_traversal() {
        let mut inj_dep = PackageDependency {
            name: "evil".to_string(),
            version: None,
            path: None,
            git: Some("--upload-pack=touch /tmp/pwned".to_string()),
            branch: None,
            tag: None,
            rev: None,
        };
        assert!(validate_manifest_dependency(&inj_dep).is_err());
        assert!(resolve_git_dependency(Path::new("."), &inj_dep).is_err());

        inj_dep.git = Some("ext::sh -c id".to_string());
        assert!(validate_manifest_dependency(&inj_dep).is_err());

        inj_dep.git = Some("file:///tmp/local_repo".to_string());
        assert!(validate_manifest_dependency(&inj_dep).is_err());

        inj_dep.git = Some("https://github.com/syntra-lang/safe.git".to_string());
        inj_dep.rev = Some("--orphan".to_string());
        assert!(validate_manifest_dependency(&inj_dep).is_err());

        let base =
            std::env::temp_dir().join(format!("syntra_loader_containment_{}", std::process::id()));
        let outside_dir = base.join("outside");
        let project_dir = base.join("project");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&outside_dir).unwrap();
        std::fs::create_dir_all(&project_dir).unwrap();
        let secret_syn = outside_dir.join("secret.syn");
        let main_syn = project_dir.join("main.syn");
        std::fs::write(&secret_syn, "func secret(): int { return 99; }").unwrap();
        std::fs::write(
            &main_syn,
            "import \"../outside/secret.syn\";\nfunc main(): int { return 0; }\n",
        )
        .unwrap();

        let mut loader = ModuleLoader::new();
        let res = loader.load_program(&main_syn);
        let _ = std::fs::remove_dir_all(&base);
        assert!(
            res.is_err(),
            "import escaping project root must be rejected"
        );
    }

    #[test]
    fn resolves_git_path_and_transitive_packages_with_lib_and_submodules() {
        let base = std::env::temp_dir().join(format!(
            "syntra_loader_pkg_resolution_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("src")).unwrap();

        // 1. Pre-populate cached git dependency using exact deterministic cache dir
        let git_dep = PackageDependency {
            name: "remote-kit".to_string(),
            version: None,
            path: None,
            git: Some("https://github.com/example/remote-kit.git".to_string()),
            branch: None,
            tag: None,
            rev: None,
        };
        let git_cache = git_dependency_cache_dir(&base, &git_dep).unwrap();
        std::fs::create_dir_all(git_cache.join("src")).unwrap();
        std::fs::write(
            git_cache.join("src").join("main.syn"),
            r#"public class RemoteClient {
    public string endpoint;
    new(string endpoint) {
        this.endpoint = endpoint;
    }
    public func greet(string who): string {
        return this.endpoint + ":" + who;
    }
}

public func makeClient(string url): RemoteClient {
    return new RemoteClient(url);
}
"#,
        )
        .unwrap();
        std::fs::write(
            git_cache.join("src").join("extra.syn"),
            "public func bonus(int x): int { return x + 10; }\n",
        )
        .unwrap();

        // 2. Local path package with a transitive nested path package
        let local_pkg = base.join("packages").join("local_kit");
        let nested_pkg = local_pkg.join("vendor").join("core_math");
        std::fs::create_dir_all(local_pkg.join("src")).unwrap();
        std::fs::create_dir_all(nested_pkg.join("src")).unwrap();
        std::fs::write(
            nested_pkg.join("src").join("main.syn"),
            "public func doubleVal(int n): int { return n * 2; }\n",
        )
        .unwrap();
        std::fs::write(
            local_pkg.join("Package.syn"),
            r#"package Config {
    name = "local_kit"
    version = "0.1.0"
    dependencies = [
        Dependency.path("core_math", "vendor/core_math")
    ]
}
"#,
        )
        .unwrap();
        std::fs::write(
            local_pkg.join("src").join("main.syn"),
            "import \"core_math\";\npublic func quad(int n): int { return doubleVal(doubleVal(n)); }\n",
        )
        .unwrap();

        // 3. Root Package.syn + valid src/main.syn
        std::fs::write(
            base.join("Package.syn"),
            r#"package Config {
    name = "app"
    version = "0.1.0"
    dependencies = [
        Dependency.git("remote-kit", "https://github.com/example/remote-kit.git"),
        Dependency.path("local_kit", "packages/local_kit")
    ]
}
"#,
        )
        .unwrap();

        let main_ok = base.join("src").join("main.syn");
        std::fs::write(
            &main_ok,
            r#"import "remote-kit";
import "remote-kit/extra";
import "local_kit";

func main(): int {
    RemoteClient c = remote_kit.makeClient("https://api.example.com");
    string msg = c.greet("Ada");
    int score = extra.bonus(quad(3));
    return msg.length() + score;
}
"#,
        )
        .unwrap();

        let mut loader = ModuleLoader::new();
        let prog = loader
            .load_program(&main_ok)
            .expect("git, submodule, path, and transitive package imports must resolve");
        crate::check(&prog).expect("valid typed usage of git/path packages must typecheck cleanly");

        // 4. Verify invalid type usage against the git package IS rejected by the type checker!
        let main_bad = base.join("src").join("bad.syn");
        std::fs::write(
            &main_bad,
            r#"import "remote-kit";

func main(): void {
    RemoteClient c = remote_kit.makeClient("https://api.example.com");
    int wrong = c.greet("Ada");
    c.nonExistentMethod();
}
"#,
        )
        .unwrap();
        let mut bad_loader = ModuleLoader::new();
        let bad_prog = bad_loader.load_program(&main_bad).unwrap();
        let bad_err = crate::check(&bad_prog);
        assert!(
            bad_err.is_err(),
            "type mismatches and unknown methods on git packages must fail typechecking"
        );

        // 5. Verify path traversal inside package submodule import is rejected
        assert!(
            resolve_package_module_file("remote-kit", &git_cache, "remote-kit/../outside")
                .is_none()
        );

        let _ = std::fs::remove_dir_all(&base);
    }
}
