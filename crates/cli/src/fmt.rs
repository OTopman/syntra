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

/// Canonical Syntra source code formatter.
/// Properly tracks string literals (with `\\` escape pairs), interpolated strings (`$"...{expr}..."`),
/// line comments (`//`), and nested block comments (`/* ... */`) so indentation and token spacing
/// never corrupt code, strings, comments, `} else {`, `}}`, `({`, or `[{`.
pub fn format_source(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut indent_level: usize = 0;
    let mut consecutive_blank_lines = 0usize;
    let mut block_comment_depth: usize = 0;
    let mut str_mode = ScanStringMode::None;

    for raw_line in source.lines() {
        if str_mode != ScanStringMode::None {
            let scan = format_and_scan_line(raw_line, &mut block_comment_depth, &mut str_mode);
            out.push_str(&scan.formatted);
            out.push('\n');
            consecutive_blank_lines = 0;
            continue;
        }

        let trimmed_end = raw_line.trim_end();
        let trimmed = trimmed_end.trim_start();

        if block_comment_depth > 0 {
            if trimmed.is_empty() {
                out.push('\n');
            } else {
                append_indent(&mut out, indent_level);
                if trimmed.starts_with('*') {
                    out.push(' ');
                }
                out.push_str(trimmed);
                out.push('\n');
            }
            // Scan only for nested `/*` and `*/` to track block comment termination.
            let chars: Vec<char> = trimmed.chars().collect();
            let mut i = 0;
            while i < chars.len() {
                if i + 1 < chars.len() && chars[i] == '/' && chars[i + 1] == '*' {
                    block_comment_depth += 1;
                    i += 2;
                } else if i + 1 < chars.len() && chars[i] == '*' && chars[i + 1] == '/' {
                    block_comment_depth = block_comment_depth.saturating_sub(1);
                    i += 2;
                } else {
                    i += 1;
                }
            }
            consecutive_blank_lines = 0;
            continue;
        }

        // Handle blank lines: allow at most one consecutive blank line.
        if trimmed.is_empty() {
            if consecutive_blank_lines == 0 && !out.is_empty() {
                out.push('\n');
                consecutive_blank_lines += 1;
            }
            continue;
        }
        consecutive_blank_lines = 0;

        // Pure line comment: preserve text verbatim with current indentation.
        if trimmed.starts_with("//") {
            append_indent(&mut out, indent_level);
            out.push_str(trimmed);
            out.push('\n');
            continue;
        }

        let scan = format_and_scan_line(trimmed, &mut block_comment_depth, &mut str_mode);

        // Dedent for all leading closing braces/brackets before emitting this line
        // (handles `}`, `}}`, `} else {`, `} catch (e) {`, `} finally {`, `]`, `]);`).
        indent_level = indent_level.saturating_sub(scan.leading_closers);

        append_indent(&mut out, indent_level);
        out.push_str(&scan.formatted);
        out.push('\n');

        // Apply net remaining open/close delta from the rest of the line.
        let remaining_closes = scan.total_closes.saturating_sub(scan.leading_closers);
        indent_level = indent_level
            .saturating_add(scan.total_opens)
            .saturating_sub(remaining_closes);
    }

    out
}

/// Formats only lines `start_line..=end_line` (0-based, inclusive) while computing true
/// brace/string/comment indentation context from all preceding lines.
pub fn format_line_range(source: &str, start_line: usize, end_line: usize) -> String {
    let mut out = String::new();
    let mut indent_level: usize = 0;
    let mut block_comment_depth: usize = 0;
    let mut str_mode = ScanStringMode::None;

    for (idx, raw_line) in source.lines().enumerate() {
        if idx > end_line {
            break;
        }
        let in_range = idx >= start_line;
        if in_range && idx > start_line {
            out.push('\n');
        }

        if str_mode != ScanStringMode::None {
            let scan = format_and_scan_line(raw_line, &mut block_comment_depth, &mut str_mode);
            if in_range {
                out.push_str(&scan.formatted);
            }
            continue;
        }

        let trimmed_end = raw_line.trim_end();
        let trimmed = trimmed_end.trim_start();

        if block_comment_depth > 0 {
            if in_range && !trimmed.is_empty() {
                append_indent(&mut out, indent_level);
                if trimmed.starts_with('*') {
                    out.push(' ');
                }
                out.push_str(trimmed);
            }
            let chars: Vec<char> = trimmed.chars().collect();
            let mut i = 0;
            while i < chars.len() {
                if i + 1 < chars.len() && chars[i] == '/' && chars[i + 1] == '*' {
                    block_comment_depth += 1;
                    i += 2;
                } else if i + 1 < chars.len() && chars[i] == '*' && chars[i + 1] == '/' {
                    block_comment_depth = block_comment_depth.saturating_sub(1);
                    i += 2;
                } else {
                    i += 1;
                }
            }
            continue;
        }

        if trimmed.is_empty() {
            continue;
        }

        if trimmed.starts_with("//") {
            if in_range {
                append_indent(&mut out, indent_level);
                out.push_str(trimmed);
            }
            continue;
        }

        let scan = format_and_scan_line(trimmed, &mut block_comment_depth, &mut str_mode);
        indent_level = indent_level.saturating_sub(scan.leading_closers);

        if in_range {
            append_indent(&mut out, indent_level);
            out.push_str(&scan.formatted);
        }

        let remaining_closes = scan.total_closes.saturating_sub(scan.leading_closers);
        indent_level = indent_level
            .saturating_add(scan.total_opens)
            .saturating_sub(remaining_closes);
    }

    out
}

fn append_indent(buf: &mut String, level: usize) {
    for _ in 0..level {
        buf.push_str("    ");
    }
}

struct LineScanResult {
    formatted: String,
    leading_closers: usize,
    total_opens: usize,
    total_closes: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScanStringMode {
    None,
    Regular,
    CharLit,
    Interpolated { brace_depth: usize },
}

/// Formats a single line while strictly respecting strings, char literals, interpolated strings,
/// line comments, and nested block comments.
fn format_and_scan_line(
    line: &str,
    block_comment_depth: &mut usize,
    str_mode: &mut ScanStringMode,
) -> LineScanResult {
    let mut res = String::with_capacity(line.len() + 8);
    let chars: Vec<char> = line.chars().collect();
    let len = chars.len();
    let mut i = 0usize;
    let mut in_interp_expr_string = false;
    let started_in_string = *str_mode != ScanStringMode::None;

    let mut at_line_start = true;
    let mut leading_closers = 0usize;
    let mut total_opens = 0usize;
    let mut total_closes = 0usize;

    while i < len {
        let ch = chars[i];

        // Inside a block comment started on this line.
        if *block_comment_depth > 0 {
            if i + 1 < len && ch == '/' && chars[i + 1] == '*' {
                *block_comment_depth += 1;
                res.push('/');
                res.push('*');
                i += 2;
            } else if i + 1 < len && ch == '*' && chars[i + 1] == '/' {
                *block_comment_depth -= 1;
                res.push('*');
                res.push('/');
                i += 2;
            } else {
                res.push(ch);
                i += 1;
            }
            continue;
        }

        match *str_mode {
            ScanStringMode::Regular => {
                if ch == '\\' && i + 1 < len {
                    res.push(ch);
                    res.push(chars[i + 1]);
                    i += 2;
                    continue;
                }
                if ch == '"' {
                    *str_mode = ScanStringMode::None;
                }
                res.push(ch);
                i += 1;
                continue;
            }
            ScanStringMode::CharLit => {
                if ch == '\\' && i + 1 < len {
                    res.push(ch);
                    res.push(chars[i + 1]);
                    i += 2;
                    continue;
                }
                if ch == '\'' {
                    *str_mode = ScanStringMode::None;
                }
                res.push(ch);
                i += 1;
                continue;
            }
            ScanStringMode::Interpolated { brace_depth } => {
                if brace_depth == 0 {
                    if ch == '\\' && i + 1 < len {
                        res.push(ch);
                        res.push(chars[i + 1]);
                        i += 2;
                        continue;
                    }
                    if ch == '{' && i + 1 < len && chars[i + 1] == '{' {
                        res.push('{');
                        res.push('{');
                        i += 2;
                        continue;
                    }
                    if ch == '}' && i + 1 < len && chars[i + 1] == '}' {
                        res.push('}');
                        res.push('}');
                        i += 2;
                        continue;
                    }
                    if ch == '{' {
                        *str_mode = ScanStringMode::Interpolated { brace_depth: 1 };
                        res.push(ch);
                        i += 1;
                        continue;
                    }
                    if ch == '"' {
                        *str_mode = ScanStringMode::None;
                    }
                    res.push(ch);
                    i += 1;
                    continue;
                } else {
                    if in_interp_expr_string {
                        if ch == '\\' && i + 1 < len {
                            res.push(ch);
                            res.push(chars[i + 1]);
                            i += 2;
                            continue;
                        }
                        if ch == '"' {
                            in_interp_expr_string = false;
                        }
                        res.push(ch);
                        i += 1;
                        continue;
                    }
                    if ch == '"' {
                        in_interp_expr_string = true;
                        res.push(ch);
                        i += 1;
                        continue;
                    }
                    if ch == '{' {
                        *str_mode = ScanStringMode::Interpolated {
                            brace_depth: brace_depth + 1,
                        };
                    } else if ch == '}' {
                        *str_mode = ScanStringMode::Interpolated {
                            brace_depth: brace_depth - 1,
                        };
                    }
                    res.push(ch);
                    i += 1;
                    continue;
                }
            }
            ScanStringMode::None => {}
        }

        // Start of line comment: emit remainder verbatim.
        if i + 1 < len && ch == '/' && chars[i + 1] == '/' {
            for &c in &chars[i..] {
                res.push(c);
            }
            break;
        }

        // Start of block comment.
        if i + 1 < len && ch == '/' && chars[i + 1] == '*' {
            at_line_start = false;
            *block_comment_depth += 1;
            res.push('/');
            res.push('*');
            i += 2;
            continue;
        }

        // Start of interpolated string `$"..."`.
        if i + 1 < len && ch == '$' && chars[i + 1] == '"' {
            at_line_start = false;
            *str_mode = ScanStringMode::Interpolated { brace_depth: 0 };
            res.push('$');
            res.push('"');
            i += 2;
            continue;
        }

        // Start of regular string `"..."`.
        if ch == '"' {
            at_line_start = false;
            *str_mode = ScanStringMode::Regular;
            res.push('"');
            i += 1;
            continue;
        }

        // Start of single-quoted character literal `'...'`.
        if ch == '\'' {
            at_line_start = false;
            *str_mode = ScanStringMode::CharLit;
            res.push('\'');
            i += 1;
            continue;
        }

        // Track leading closers vs interior opens/closes.
        if ch == '}' || ch == ']' {
            total_closes += 1;
            if at_line_start {
                leading_closers += 1;
            }
            res.push(ch);
            i += 1;
            continue;
        }

        if ch == '{' || ch == '[' {
            at_line_start = false;
            total_opens += 1;
            if ch == '{' {
                if let Some(prev) = res.chars().last() {
                    if !matches!(prev, ' ' | '\t' | '(' | '[' | '{' | '!') {
                        res.push(' ');
                    }
                }
            }
            res.push(ch);
            i += 1;
            continue;
        }

        if !ch.is_whitespace() {
            at_line_start = false;
        }

        // Commas: ensure comma is followed by a single space unless followed by closer/newline.
        if ch == ',' {
            res.push(',');
            if i + 1 < len && !matches!(chars[i + 1], ' ' | '\t' | '\n' | ')' | ']' | '}') {
                res.push(' ');
            }
            i += 1;
            continue;
        }

        // Semicolons: no space immediately before semicolon.
        if ch == ';' {
            while res.ends_with(' ') {
                res.pop();
            }
            res.push(';');
            i += 1;
            continue;
        }

        res.push(ch);
        i += 1;
    }

    if *str_mode == ScanStringMode::CharLit {
        *str_mode = ScanStringMode::None;
    }

    LineScanResult {
        formatted: if started_in_string {
            res
        } else {
            res.trim_end().to_string()
        },
        leading_closers,
        total_opens,
        total_closes,
    }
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
