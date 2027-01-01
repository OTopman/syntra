use ariadne::{Color, Label, Report, ReportKind, Source};
use std::ops::Range;

/// Represents a source code location span `[start, end)` byte indices within `file_id`.
/// `file_id == 0` refers to the primary/unnamed source buffer; `file_id >= 1` indexes into
/// `Program::source_files[file_id - 1]` populated by `ModuleLoader`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub file_id: u32,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Self {
        Self {
            start,
            end,
            file_id: 0,
        }
    }

    pub fn with_file(start: usize, end: usize, file_id: u32) -> Self {
        Self {
            start,
            end,
            file_id,
        }
    }

    pub fn to_range(&self) -> Range<usize> {
        self.start..self.end
    }

    pub fn merge(&self, other: Span) -> Span {
        let file_id = if self.file_id != 0 {
            self.file_id
        } else {
            other.file_id
        };
        Span {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
            file_id,
        }
    }
}

impl From<Range<usize>> for Span {
    fn from(r: Range<usize>) -> Self {
        Span {
            start: r.start,
            end: r.end,
            file_id: 0,
        }
    }
}

/// Source file entry stored on `Program::source_files` for accurate multi-file runtime stack traces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFileEntry {
    pub path: String,
    pub source: String,
    pub line_starts: Vec<usize>,
}

impl SourceFileEntry {
    pub fn new(path: impl Into<String>, source: impl Into<String>) -> Self {
        let path = path.into();
        let source = source.into();
        let mut line_starts = vec![0usize];
        for (idx, b) in source.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(idx + 1);
            }
        }
        Self {
            path,
            source,
            line_starts,
        }
    }

    /// Converts a UTF-8 byte offset into 1-based `(line, column)`.
    pub fn line_col(&self, offset: usize) -> (usize, usize) {
        let clamped = offset.min(self.source.len());
        let line_idx = match self.line_starts.binary_search(&clamped) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };
        let line_start = self.line_starts.get(line_idx).copied().unwrap_or(0);
        let prefix = self.source.get(line_start..clamped).unwrap_or("");
        let col = prefix.chars().count() + 1;
        (line_idx + 1, col)
    }

    /// Returns the raw line text (without trailing `\r`/`\n`) for a 1-based line number.
    pub fn line_text(&self, line_1based: usize) -> Option<&str> {
        if line_1based == 0 {
            return None;
        }
        let idx = line_1based - 1;
        let start = *self.line_starts.get(idx)?;
        let end = self
            .line_starts
            .get(idx + 1)
            .copied()
            .unwrap_or(self.source.len());
        let raw = self.source.get(start..end)?;
        Some(raw.trim_end_matches(['\r', '\n']))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedLocation<'a> {
    pub file: &'a str,
    pub line: usize,
    pub column: usize,
    pub line_text: &'a str,
    pub underline_len: usize,
}

/// Resolves a `Span` against `Program::source_files` into `(file, line, column, source line)`.
pub fn resolve_span(files: &[SourceFileEntry], span: Span) -> Option<ResolvedLocation<'_>> {
    let idx = if span.file_id > 0 {
        (span.file_id - 1) as usize
    } else {
        0
    };
    let entry = files.get(idx)?;
    let (line, column) = entry.line_col(span.start);
    let line_text = entry.line_text(line).unwrap_or("");
    let span_bytes = span.end.saturating_sub(span.start);
    let end_clamped = span.end.min(entry.source.len());
    let start_clamped = span.start.min(end_clamped);
    let raw_slice = entry.source.get(start_clamped..end_clamped).unwrap_or("");
    let first_line_slice = raw_slice.split('\n').next().unwrap_or("");
    let underline_len = if span_bytes == 0 {
        1
    } else {
        first_line_slice.chars().count().max(1)
    };
    Some(ResolvedLocation {
        file: &entry.path,
        line,
        column,
        line_text,
        underline_len,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceFrameInfo {
    pub function: String,
    pub file: String,
    pub line: usize,
    pub column: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CauseTraceInfo {
    pub name: String,
    pub code: String,
    pub message: String,
    pub frames: Vec<TraceFrameInfo>,
}

/// Formats a canonical multi-line Syntra stack trace block (`  at fn (file:line:col)`).
pub fn format_stack_frames(frames: &[TraceFrameInfo]) -> String {
    if frames.is_empty() {
        return String::new();
    }
    let max_fn_len = frames
        .iter()
        .map(|f| f.function.len())
        .max()
        .unwrap_or(0)
        .min(36);
    let mut out = String::new();
    for (idx, frame) in frames.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let pad = max_fn_len.saturating_sub(frame.function.len());
        out.push_str(&format!(
            "  at {}{} ({}:{}:{})",
            frame.function,
            " ".repeat(pad),
            frame.file,
            frame.line,
            frame.column
        ));
    }
    out
}

/// Renders an expressive unhandled exception diagnostic with source snippet + caret,
/// formatted call stack, and recursive `Caused by:` chain.
pub fn format_unhandled_error(
    name: &str,
    code: &str,
    message: &str,
    frames: &[TraceFrameInfo],
    files: &[SourceFileEntry],
    throw_span: Option<Span>,
    causes: &[CauseTraceInfo],
) -> String {
    let mut out = String::new();
    let display_name = if name.is_empty() { "Error" } else { name };
    if code.is_empty() {
        out.push_str(&format!("Unhandled {display_name}: {message}"));
    } else {
        out.push_str(&format!("Unhandled {display_name} [{code}]: {message}"));
    }

    if let Some(span) = throw_span {
        if let Some(loc) = resolve_span(files, span) {
            let line_str = loc.line.to_string();
            let gutter = " ".repeat(line_str.len());
            let caret_pad = " ".repeat(loc.column.saturating_sub(1));
            let carets = "^".repeat(loc.underline_len.min(80));
            out.push_str(&format!(
                "\n{gutter} ┌─ {}:{}:{}\n{gutter} │\n{line_str} │ {}\n{gutter} │ {caret_pad}{carets}",
                loc.file, loc.line, loc.column, loc.line_text
            ));
        }
    }

    if !frames.is_empty() {
        out.push_str("\nStack trace (most recent call first):\n");
        out.push_str(&format_stack_frames(frames));
    }

    for cause in causes {
        let cname = if cause.name.is_empty() {
            "Error"
        } else {
            cause.name.as_str()
        };
        if cause.code.is_empty() {
            out.push_str(&format!("\n\nCaused by: {cname}: {}", cause.message));
        } else {
            out.push_str(&format!(
                "\n\nCaused by: {cname} [{}]: {}",
                cause.code, cause.message
            ));
        }
        if !cause.frames.is_empty() {
            out.push('\n');
            out.push_str(&format_stack_frames(&cause.frames));
        }
    }

    out
}

/// A structured diagnostic message conforming to Syntra specifications.
#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub code: &'static str,
    pub message: String,
    pub span: Span,
    pub label: Option<String>,
    pub note: Option<String>,
}

impl Diagnostic {
    pub fn error(code: &'static str, message: impl Into<String>, span: Span) -> Self {
        Self {
            code,
            message: message.into(),
            span,
            label: None,
            note: None,
        }
    }

    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// Render this diagnostic to standard error using Ariadne formatting.
    pub fn emit(&self, filename: &str, source: &str) {
        let mut report = Report::build(ReportKind::Error, filename, self.span.start)
            .with_code(self.code)
            .with_message(&self.message);

        let label_text = self.label.as_deref().unwrap_or(&self.message);
        report.add_label(
            Label::new((filename, self.span.to_range()))
                .with_message(label_text)
                .with_color(Color::Red),
        );

        if let Some(note) = &self.note {
            report.set_note(note);
        }

        let _ = report.finish().eprint((filename, Source::from(source)));
    }

    /// Render this diagnostic using the exact imported file from `source_files` when
    /// `self.span.file_id >= 1`, falling back to `(fallback_filename, fallback_source)`.
    pub fn emit_with_sources(
        &self,
        fallback_filename: &str,
        fallback_source: &str,
        source_files: &[SourceFileEntry],
    ) {
        if let Some(entry) = self
            .span
            .file_id
            .checked_sub(1)
            .and_then(|idx| source_files.get(idx as usize))
        {
            self.emit(&entry.path, &entry.source);
        } else {
            self.emit(fallback_filename, fallback_source);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_span_creation_and_merge() {
        let s1 = Span::new(5, 10);
        let s2 = Span::new(8, 20);
        let merged = s1.merge(s2);
        assert_eq!(merged.start, 5);
        assert_eq!(merged.end, 20);
        assert_eq!(merged.to_range(), 5..20);

        let from_range = Span::from(3..15);
        assert_eq!(from_range.start, 3);
        assert_eq!(from_range.end, 15);
    }

    #[test]
    fn test_diagnostic_builder_and_fields() {
        let span = Span::new(10, 25);
        let diag = Diagnostic::error("DIAG-001", "Invalid token encountered", span)
            .with_label("unexpected identifier here")
            .with_note("consider using 'func' instead of 'def'");

        assert_eq!(diag.code, "DIAG-001");
        assert_eq!(diag.message, "Invalid token encountered");
        assert_eq!(diag.span, span);
        assert_eq!(diag.label, Some("unexpected identifier here".to_string()));
        assert_eq!(
            diag.note,
            Some("consider using 'func' instead of 'def'".to_string())
        );
    }
}
