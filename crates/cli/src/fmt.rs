use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::exit;
use std::sync::atomic::{AtomicU64, Ordering};

static FORMAT_TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);
const MAX_STDIN_SOURCE_BYTES: u64 = 8 * 1024 * 1024;

/// Formats one bounded source buffer from stdin and writes the result to stdout.
/// This mode does not read or modify any filesystem path.
pub fn format_stdin() -> Result<(), String> {
    let mut bytes = Vec::new();
    std::io::stdin()
        .take(MAX_STDIN_SOURCE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Failed to read source from stdin: {error}"))?;
    if bytes.len() as u64 > MAX_STDIN_SOURCE_BYTES {
        return Err(format!(
            "stdin source exceeds the {MAX_STDIN_SOURCE_BYTES} byte limit"
        ));
    }
    let source = String::from_utf8(bytes)
        .map_err(|error| format!("stdin source is not valid UTF-8: {error}"))?;
    std::io::stdout()
        .write_all(format_source(&source).as_bytes())
        .map_err(|error| format!("Failed to write formatted source: {error}"))
}

/// Canonical Syntra source code formatter
pub fn format_source(source: &str) -> String {
    let mut out = String::new();
    let mut indent_level: usize = 0;
    let mut consecutive_blank_lines = 0;

    for line in source.lines() {
        let trimmed = line.trim();

        // Handle blank lines: allow at most one consecutive blank line
        if trimmed.is_empty() {
            if consecutive_blank_lines == 0 && !out.is_empty() {
                out.push('\n');
                consecutive_blank_lines += 1;
            }
            continue;
        }
        consecutive_blank_lines = 0;

        // Preserve comments with proper indentation
        if trimmed.starts_with("//") {
            append_indent(&mut out, indent_level);
            out.push_str(trimmed);
            out.push('\n');
            continue;
        }

        // Adjust indent for closing brace before writing line
        let starts_with_close = trimmed.starts_with('}') || trimmed.starts_with(']');
        if starts_with_close && indent_level > 0 {
            indent_level -= 1;
        }

        append_indent(&mut out, indent_level);

        // Format the line tokens with proper spacing
        let formatted_line = format_line(trimmed);
        out.push_str(&formatted_line);
        out.push('\n');

        // Check if line opens a block without closing it on the same line
        let opens = count_char(trimmed, '{');
        let closes = count_char(trimmed, '}');
        if opens > closes {
            indent_level += opens - closes;
        } else if closes > opens && !starts_with_close {
            indent_level = indent_level.saturating_sub(closes - opens);
        }
    }

    out
}

fn append_indent(buf: &mut String, level: usize) {
    for _ in 0..level {
        buf.push_str("    ");
    }
}

fn count_char(s: &str, ch: char) -> usize {
    s.chars().filter(|&c| c == ch).count()
}

/// Formats a single line of Syntra code ensuring canonical spacing
fn format_line(line: &str) -> String {
    let mut res = String::new();
    let chars: Vec<char> = line.chars().collect();
    let len = chars.len();
    let mut i = 0;
    let mut in_string = false;

    while i < len {
        let ch = chars[i];

        if ch == '"' && (i == 0 || chars[i - 1] != '\\') {
            in_string = !in_string;
            res.push(ch);
            i += 1;
            continue;
        }

        if in_string {
            res.push(ch);
            i += 1;
            continue;
        }

        // Commas: ensure comma is followed by space
        if ch == ',' {
            res.push(',');
            if i + 1 < len && chars[i + 1] != ' ' && chars[i + 1] != '\n' {
                res.push(' ');
            }
            i += 1;
            continue;
        }

        // Semicolons: no space before semicolon
        if ch == ';' {
            let trimmed_end = res.trim_end();
            let trailing = res.len() - trimmed_end.len();
            for _ in 0..trailing {
                res.pop();
            }
            res.push(';');
            i += 1;
            continue;
        }

        // Opening brace '{': ensure preceded by space if not at start
        if ch == '{' {
            if !res.is_empty() && !res.ends_with(' ') {
                res.push(' ');
            }
            res.push('{');
            i += 1;
            continue;
        }

        res.push(ch);
        i += 1;
    }

    res
}

/// Recursively formats a file or all .syn files in the project
pub fn format_files(target: Option<PathBuf>, check: bool) {
    let mut files = Vec::new();
    let selected_root;

    if let Some(path) = target {
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) => {
                eprintln!("❌ Cannot inspect '{}': {error}", path.display());
                exit(1);
            }
        };
        if metadata.file_type().is_symlink() {
            eprintln!("❌ Refusing to format a symlink: {}", path.display());
            exit(1);
        } else if metadata.is_file() {
            if path.extension().is_some_and(|extension| extension == "syn") {
                let canonical = match path.canonicalize() {
                    Ok(path) => path,
                    Err(error) => {
                        eprintln!("❌ Cannot resolve '{}': {error}", path.display());
                        exit(1);
                    }
                };
                selected_root = canonical.parent().unwrap_or(Path::new(".")).to_path_buf();
                files.push(canonical);
            } else {
                eprintln!(
                    "❌ Target is not a Syntra (.syn) source file: {}",
                    path.display()
                );
                exit(1);
            }
        } else if metadata.is_dir() {
            selected_root = match path.canonicalize() {
                Ok(path) => path,
                Err(error) => {
                    eprintln!("❌ Cannot resolve '{}': {error}", path.display());
                    exit(1);
                }
            };
            if let Err(error) = collect_syn_files(&selected_root, &selected_root, &mut files) {
                eprintln!("❌ Failed to discover Syntra files: {error}");
                exit(1);
            }
        } else {
            eprintln!(
                "❌ Target is neither a regular file nor directory: {}",
                path.display()
            );
            exit(1);
        }
    } else {
        selected_root = match Path::new(".").canonicalize() {
            Ok(path) => path,
            Err(error) => {
                eprintln!("❌ Cannot resolve project directory: {error}");
                exit(1);
            }
        };
        if let Err(error) = collect_syn_files(&selected_root, &selected_root, &mut files) {
            eprintln!("❌ Failed to discover Syntra files: {error}");
            exit(1);
        }
    }

    if files.is_empty() {
        println!("No Syntra (.syn) files found to format.");
        return;
    }

    let mut unformatted_count = 0;
    let mut formatted_count = 0;

    for file in &files {
        let metadata = match fs::symlink_metadata(file) {
            Ok(metadata) if metadata.file_type().is_file() => metadata,
            Ok(_) => {
                eprintln!(
                    "❌ Refusing to format non-regular or symlink target: {}",
                    file.display()
                );
                exit(1);
            }
            Err(error) => {
                eprintln!("❌ Cannot inspect '{}': {error}", file.display());
                exit(1);
            }
        };
        let canonical = match file.canonicalize() {
            Ok(canonical) if canonical.starts_with(&selected_root) => canonical,
            Ok(_) => {
                eprintln!(
                    "❌ Refusing to format a file outside the selected root: {}",
                    file.display()
                );
                exit(1);
            }
            Err(error) => {
                eprintln!("❌ Cannot resolve '{}': {error}", file.display());
                exit(1);
            }
        };
        let src = match fs::read_to_string(file) {
            Ok(s) => s,
            Err(error) => {
                eprintln!("❌ Failed to read '{}': {error}", file.display());
                exit(1);
            }
        };

        let formatted = format_source(&src);

        if src != formatted {
            unformatted_count += 1;
            if check {
                println!("⚠️  Unformatted: {}", file.display());
            } else {
                if let Err(error) = replace_file_atomically(
                    &canonical,
                    formatted.as_bytes(),
                    &metadata.permissions(),
                ) {
                    eprintln!("❌ Failed to write '{}': {error}", canonical.display());
                    exit(1);
                }
                println!("✨ Formatted: {}", canonical.display());
                formatted_count += 1;
            }
        }
    }

    if check {
        if unformatted_count > 0 {
            eprintln!(
                "\n❌ {unformatted_count} file(s) require formatting. Run 'syn fmt' to apply."
            );
            exit(1);
        } else {
            println!(
                "✅ All {} files conform to canonical Syntra formatting.",
                files.len()
            );
        }
    } else {
        println!(
            "🎉 Formatting complete ({} file(s) formatted out of {}).",
            formatted_count,
            files.len()
        );
    }
}

fn replace_file_atomically(
    path: &Path,
    contents: &[u8],
    permissions: &fs::Permissions,
) -> std::io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = path.file_name().unwrap_or_default().to_string_lossy();
    let (temp_path, mut temp_file) = loop {
        let sequence = FORMAT_TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temp_path = parent.join(format!(
            ".{file_name}.syntra-fmt-{}-{sequence}.tmp",
            std::process::id()
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)
        {
            Ok(file) => break (temp_path, file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };

    let result = (|| {
        temp_file.write_all(contents)?;
        temp_file.set_permissions(permissions.clone())?;
        temp_file.sync_all()?;
        drop(temp_file);
        fs::rename(&temp_path, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result
}

fn collect_syn_files(root: &Path, dir: &Path, list: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(dir)
        .map_err(|error| format!("Failed to read '{}': {error}", dir.display()))?;
    for entry in entries {
        let entry = entry
            .map_err(|error| format!("Failed to read an entry in '{}': {error}", dir.display()))?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| format!("Failed to inspect '{}': {error}", path.display()))?;
        if metadata.file_type().is_symlink() {
            continue;
        }
        if metadata.is_dir() {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            if name.starts_with('.') || name == "target" {
                continue;
            }
            collect_syn_files(root, &path, list)?;
        } else if metadata.is_file() && path.extension().is_some_and(|extension| extension == "syn")
        {
            let canonical = path
                .canonicalize()
                .map_err(|error| format!("Failed to resolve '{}': {error}", path.display()))?;
            if canonical.starts_with(root) {
                list.push(canonical);
            }
        }
    }
    Ok(())
}
