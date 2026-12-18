use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use syntra_diagnostics::{Diagnostic, Span};
use syntra_syntax::ast::{Item, NamespaceDecl, Program};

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
        reject_toml_fields(package, &["name", "version", "edition"], "package")?;
        let name = required_toml_string(package, "name", "package")?;
        let version = required_toml_string(package, "version", "package")?;
        validate_manifest_name(&name)?;
        let edition = optional_toml_string(package, "edition", "package")?
            .unwrap_or_else(|| "2026".to_string());

        let mut manifest = Self {
            name,
            version,
            edition,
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
                "package" => matches!(key, "name" | "version" | "edition"),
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
    let bytes = name.as_bytes();
    if bytes.is_empty()
        || bytes.len() > 128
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
    let mut current = if start_dir.is_file() {
        start_dir.parent()?.to_path_buf()
    } else {
        start_dir.to_path_buf()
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

/// Resolves, clones, or checks out a remote Git dependency.
/// Destination path: `<manifest_dir>/.syntra/packages/git/<safe_name>-<short_hash>`
pub fn resolve_git_dependency(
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
    let dest_dir = packages_git_dir.join(format!("{safe_name}-{short_hash}"));

    if !dest_dir.exists() {
        fs::create_dir_all(&packages_git_dir)
            .map_err(|e| format!("Failed to create git packages dir: {e}"))?;

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let staging_dir = packages_git_dir.join(format!(
            ".{safe_name}-{short_hash}.tmp.{}.{nanos}",
            std::process::id()
        ));
        if staging_dir.exists() {
            let _ = fs::remove_dir_all(&staging_dir);
        }

        let mut cmd = std::process::Command::new("git");
        cmd.arg("clone").arg("--quiet");

        if let Some(branch) = &dep.branch {
            cmd.arg("--branch").arg(branch);
        } else if let Some(tag) = &dep.tag {
            cmd.arg("--branch").arg(tag);
        }

        cmd.arg("--").arg(git_url).arg(&staging_dir);

        let status = cmd.status().map_err(|e| {
            let _ = fs::remove_dir_all(&staging_dir);
            format!("Failed to execute 'git clone': {e}")
        })?;
        if !status.success() {
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(format!(
                "'git clone' exited with status {status} for {git_url}"
            ));
        }

        if let Some(rev) = &dep.rev {
            let checkout = std::process::Command::new("git")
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
    }

    Ok(dest_dir)
}

/// Multi-file module loader and dependency resolver for Syntra.
pub struct ModuleLoader {
    loaded_files: HashSet<PathBuf>,
    search_paths: Vec<PathBuf>,
    allowed_roots: Vec<PathBuf>,
    pub sources: HashMap<PathBuf, String>,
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
        Self {
            loaded_files: HashSet::new(),
            search_paths,
            allowed_roots: Vec::new(),
            sources: HashMap::new(),
            package_manifest: None,
        }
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
        self.loaded_files.insert(canonical_root.clone());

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
            let manifest_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));
            manifest_dir_opt = Some(manifest_dir.to_path_buf());
            let canon_manifest_dir = manifest_dir
                .canonicalize()
                .unwrap_or_else(|_| manifest_dir.to_path_buf());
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
                }
                let package_dir = manifest_dir
                    .join(".syntra")
                    .join("packages")
                    .join(&dep.name);
                self.search_paths.push(package_dir.clone());
                self.search_paths.push(package_dir.join("src"));

                let local_package_dir = manifest_dir.join("packages").join(&dep.name);
                self.search_paths.push(local_package_dir.clone());
                self.search_paths.push(local_package_dir.join("src"));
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

        self.sources.insert(canonical_root, source.clone());

        let root_prog = syntra_syntax::parse(&source)?;
        let mut final_items = Vec::new();

        for item in root_prog.items {
            if let Item::Import(import_decl) = &item {
                let imported_items =
                    self.resolve_import(&import_decl.path, root_path, import_decl.span)?;
                final_items.extend(imported_items);
            } else {
                final_items.push(item);
            }
        }

        Ok(Program { items: final_items })
    }

    fn resolve_import(
        &mut self,
        import_path: &str,
        current_file: &Path,
        import_span: Span,
    ) -> Result<Vec<Item>, Vec<Diagnostic>> {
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
        if self.loaded_files.contains(&canonical) {
            // Already loaded (prevents duplicate compilation and circular import loops)
            return Ok(Vec::new());
        }
        self.loaded_files.insert(canonical.clone());

        let source = fs::read_to_string(&resolved_file).map_err(|err| {
            vec![Diagnostic::error(
                "LANG-001",
                format!(
                    "Failed to read imported file '{}': {}",
                    resolved_file.display(),
                    err
                ),
                import_span,
            )]
        })?;

        self.sources.insert(canonical, source.clone());

        let prog = syntra_syntax::parse(&source)?;

        let mut child_items = Vec::new();
        for item in prog.items {
            if let Item::Import(child_import) = &item {
                let nested =
                    self.resolve_import(&child_import.path, &resolved_file, child_import.span)?;
                child_items.extend(nested);
            } else {
                child_items.push(item);
            }
        }

        // Determine module name (e.g., from "utils.geometry" -> "geometry", "math.syn" -> "math")
        let clean_path = import_path.strip_suffix(".syn").unwrap_or(import_path);
        let mod_part = clean_path.rsplit('/').next().unwrap_or(clean_path);
        let module_name = mod_part.rsplit('.').next().unwrap_or(mod_part);

        let mut module_items = Vec::new();

        // 1. Check if the file already defines a namespace matching this module name
        let already_has_matching_namespace = child_items.iter().any(|item| {
            if let Item::Namespace(ns) = item {
                ns.name.eq_ignore_ascii_case(module_name)
            } else {
                false
            }
        });

        // 2. Separate top-level items
        let mut top_level_classes = Vec::new();
        let mut top_level_funcs = Vec::new();
        let mut other_items = Vec::new();

        for item in child_items {
            match item {
                Item::Class(_) | Item::Interface(_) => {
                    top_level_classes.push(item);
                }
                Item::Function(_) => {
                    top_level_funcs.push(item);
                }
                _ => {
                    other_items.push(item);
                }
            }
        }

        // Always make classes/interfaces and other namespaces available at top-level
        module_items.extend(top_level_classes.clone());
        module_items.extend(other_items);

        if already_has_matching_namespace {
            // If already in a namespace, keep functions as-is
            module_items.extend(top_level_funcs);
        } else {
            // Expose functions under module namespace: geometry.calculate_circle_area()
            if !top_level_funcs.is_empty() {
                module_items.push(Item::Namespace(NamespaceDecl {
                    name: module_name.to_string(),
                    doc: None,
                    items: top_level_funcs.clone(),
                    span: import_span,
                }));
                // Also expose at top level for convenience
                module_items.extend(top_level_funcs);
            }
        }

        Ok(module_items)
    }

    fn find_module_file(&self, import_path: &str, current_file: &Path) -> Option<PathBuf> {
        let parent_dir = current_file.parent().unwrap_or_else(|| Path::new("."));

        // 0. Shorthand standard library imports: `import "std/http.syn"` or `import "std/sqlite"`
        if let Some(std_rel) = import_path.strip_prefix("std/") {
            let candidates = if std_rel.ends_with(".syn") {
                vec![std_rel.to_string()]
            } else {
                vec![format!("{std_rel}.syn"), format!("{std_rel}/mod.syn")]
            };
            for sp in &self.search_paths {
                for cand_rel in &candidates {
                    let direct_sp = sp.join(cand_rel);
                    if direct_sp.is_file() && self.is_within_allowed_roots(&direct_sp) {
                        return Some(direct_sp);
                    }
                }
            }
        }

        // 1. If path is a direct file path ending in an extension or containing slashes
        if import_path.ends_with(".syn")
            || import_path.ends_with(".sy")
            || import_path.ends_with(".ae")
            || import_path.contains('/')
            || import_path.contains('\\')
        {
            let direct = parent_dir.join(import_path);
            if direct.is_file() && self.is_within_allowed_roots(&direct) {
                return Some(direct);
            }
            for sp in &self.search_paths {
                let direct_sp = sp.join(import_path);
                if direct_sp.is_file() && self.is_within_allowed_roots(&direct_sp) {
                    return Some(direct_sp);
                }
            }
        }

        let clean_path = if let Some(stripped) = import_path.strip_suffix(".syn") {
            stripped
        } else if let Some(stripped) = import_path.strip_suffix(".sy") {
            stripped
        } else if let Some(stripped) = import_path.strip_suffix(".ae") {
            stripped
        } else {
            import_path
        };

        // Convert dot notation to path: e.g. "utils.geometry" -> "utils/geometry"
        let rel_str = clean_path.replace('.', "/");
        let syn_name = format!("{rel_str}.syn");
        let syn_mod = format!("{rel_str}/mod.syn");
        let sy_name = format!("{rel_str}.sy");
        let sy_mod = format!("{rel_str}/mod.sy");
        let ae_name = format!("{rel_str}.ae");
        let ae_mod = format!("{rel_str}/mod.ae");

        let candidates = [
            parent_dir.join(&syn_name),
            parent_dir.join(&syn_mod),
            parent_dir.join(&sy_name),
            parent_dir.join(&sy_mod),
            parent_dir.join(&ae_name),
            parent_dir.join(&ae_mod),
        ];

        for c in &candidates {
            if c.is_file() && self.is_within_allowed_roots(c) {
                return Some(c.clone());
            }
        }

        // 2. Check search paths
        for sp in &self.search_paths {
            let sp_candidates = [
                sp.join(&syn_name),
                sp.join(&syn_mod),
                sp.join(&sy_name),
                sp.join(&sy_mod),
                sp.join(&ae_name),
                sp.join(&ae_mod),
            ];
            for c in &sp_candidates {
                if c.is_file() && self.is_within_allowed_roots(c) {
                    return Some(c.clone());
                }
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
}
