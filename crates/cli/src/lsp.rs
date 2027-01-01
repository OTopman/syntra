use std::collections::HashMap;
use std::io::{self, BufRead, Write};

mod advanced;

const MAX_JSONRPC_HEADER_BYTES: usize = 8192;
const MAX_JSONRPC_BODY_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<JsonValue>),
    Object(HashMap<String, JsonValue>),
}

impl JsonValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&HashMap<String, JsonValue>> {
        match self {
            JsonValue::Object(map) => Some(map),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&Vec<JsonValue>> {
        match self {
            JsonValue::Array(arr) => Some(arr),
            _ => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        self.as_object().and_then(|m| m.get(key))
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            JsonValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            JsonValue::Number(n)
                if n.is_finite()
                    && n.fract() == 0.0
                    && *n >= i64::MIN as f64
                    && *n < i64::MAX as f64 =>
            {
                Some(*n as i64)
            }
            _ => None,
        }
    }

    pub fn to_json_string(&self) -> String {
        match self {
            JsonValue::Null => "null".to_string(),
            JsonValue::Bool(b) => b.to_string(),
            JsonValue::Number(n) => {
                if !n.is_finite() {
                    "null".to_string()
                } else if n.fract() == 0.0 {
                    format!("{n:.0}")
                } else {
                    n.to_string()
                }
            }
            JsonValue::String(s) => json_string(s),
            JsonValue::Array(arr) => {
                let items: Vec<String> = arr.iter().map(|v| v.to_json_string()).collect();
                format!("[{}]", items.join(","))
            }
            JsonValue::Object(map) => {
                let mut pairs: Vec<String> = map
                    .iter()
                    .map(|(k, v)| format!("{}:{}", json_string(k), v.to_json_string()))
                    .collect();
                pairs.sort();
                format!("{{{}}}", pairs.join(","))
            }
        }
    }
}

fn json_u32(value: &JsonValue) -> Option<u32> {
    u32::try_from(value.as_i64()?).ok()
}

fn json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch <= '\u{1f}' => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

pub struct JsonParser<'a> {
    input: &'a str,
    position: usize,
    depth: usize,
}

impl<'a> JsonParser<'a> {
    pub fn parse(input: &'a str) -> Result<JsonValue, String> {
        let mut p = Self {
            input,
            position: 0,
            depth: 0,
        };
        let val = p.parse_value()?;
        p.skip_whitespace();
        if p.position != input.len() {
            return Err("Trailing content after JSON value".to_string());
        }
        Ok(val)
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek_byte(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.position += 1;
        }
    }

    fn parse_value(&mut self) -> Result<JsonValue, String> {
        self.skip_whitespace();
        match self.peek_byte() {
            Some(b'{') => self.parse_compound(true),
            Some(b'[') => self.parse_compound(false),
            Some(b'"') => self.parse_string().map(JsonValue::String),
            Some(b't') => self.parse_literal(b"true", JsonValue::Bool(true)),
            Some(b'f') => self.parse_literal(b"false", JsonValue::Bool(false)),
            Some(b'n') => self.parse_literal(b"null", JsonValue::Null),
            Some(b'-' | b'0'..=b'9') => self.parse_number(),
            Some(other) => Err(format!("Unexpected byte 0x{other:02x} in JSON value")),
            None => Err("Expected a JSON value, found end of input".to_string()),
        }
    }

    fn parse_compound(&mut self, object: bool) -> Result<JsonValue, String> {
        self.depth += 1;
        if self.depth > 128 {
            self.depth -= 1;
            return Err("JSON nesting exceeds the 128-level limit".to_string());
        }
        let result = if object {
            self.parse_object()
        } else {
            self.parse_array()
        };
        self.depth -= 1;
        result
    }

    fn parse_object(&mut self) -> Result<JsonValue, String> {
        self.position += 1; // consume '{'
        let mut map = HashMap::new();
        self.skip_whitespace();
        if self.peek_byte() == Some(b'}') {
            self.position += 1;
            return Ok(JsonValue::Object(map));
        }
        loop {
            self.skip_whitespace();
            let key = self.parse_string()?;
            self.skip_whitespace();
            if self.peek_byte() != Some(b':') {
                return Err("Expected ':' after JSON object key".to_string());
            }
            self.position += 1;
            let val = self.parse_value()?;
            if map.insert(key.clone(), val).is_some() {
                return Err(format!("Duplicate JSON object key '{key}'"));
            }
            self.skip_whitespace();
            match self.peek_byte() {
                Some(b',') => {
                    self.position += 1;
                    self.skip_whitespace();
                    if self.peek_byte() == Some(b'}') {
                        return Err("Trailing comma in JSON object".to_string());
                    }
                }
                Some(b'}') => {
                    self.position += 1;
                    break;
                }
                _ => return Err("Expected ',' or '}' after JSON object member".to_string()),
            }
        }
        Ok(JsonValue::Object(map))
    }

    fn parse_array(&mut self) -> Result<JsonValue, String> {
        self.position += 1; // consume '['
        let mut arr = Vec::new();
        self.skip_whitespace();
        if self.peek_byte() == Some(b']') {
            self.position += 1;
            return Ok(JsonValue::Array(arr));
        }
        loop {
            let val = self.parse_value()?;
            arr.push(val);
            self.skip_whitespace();
            match self.peek_byte() {
                Some(b',') => {
                    self.position += 1;
                    self.skip_whitespace();
                    if self.peek_byte() == Some(b']') {
                        return Err("Trailing comma in JSON array".to_string());
                    }
                }
                Some(b']') => {
                    self.position += 1;
                    break;
                }
                _ => return Err("Expected ',' or ']' after JSON array value".to_string()),
            }
        }
        Ok(JsonValue::Array(arr))
    }

    fn parse_string(&mut self) -> Result<String, String> {
        if self.peek_byte() != Some(b'"') {
            return Err("Expected a quoted JSON string".to_string());
        }
        self.position += 1;
        let mut output = String::new();
        loop {
            let byte = self
                .peek_byte()
                .ok_or_else(|| "Unterminated JSON string".to_string())?;
            match byte {
                b'"' => {
                    self.position += 1;
                    return Ok(output);
                }
                b'\\' => {
                    self.position += 1;
                    let escape = self
                        .peek_byte()
                        .ok_or_else(|| "Unterminated JSON string escape".to_string())?;
                    self.position += 1;
                    match escape {
                        b'"' => output.push('"'),
                        b'\\' => output.push('\\'),
                        b'/' => output.push('/'),
                        b'b' => output.push('\u{08}'),
                        b'f' => output.push('\u{0c}'),
                        b'n' => output.push('\n'),
                        b'r' => output.push('\r'),
                        b't' => output.push('\t'),
                        b'u' => {
                            let first = self.parse_hex_quad()?;
                            let codepoint = if (0xd800..=0xdbff).contains(&first) {
                                if self.input.as_bytes().get(self.position..self.position + 2)
                                    != Some(&b"\\u"[..])
                                {
                                    return Err("High surrogate lacks a low surrogate".to_string());
                                }
                                self.position += 2;
                                let second = self.parse_hex_quad()?;
                                if !(0xdc00..=0xdfff).contains(&second) {
                                    return Err("Invalid low surrogate in JSON string".to_string());
                                }
                                0x10000
                                    + (((first as u32 - 0xd800) << 10) | (second as u32 - 0xdc00))
                            } else if (0xdc00..=0xdfff).contains(&first) {
                                return Err("Unexpected low surrogate in JSON string".to_string());
                            } else {
                                first as u32
                            };
                            output.push(char::from_u32(codepoint).ok_or_else(|| {
                                "Invalid Unicode escape in JSON string".to_string()
                            })?);
                        }
                        _ => return Err("Invalid escape sequence in JSON string".to_string()),
                    }
                }
                0x00..=0x1f => return Err("Unescaped control byte in JSON string".to_string()),
                _ => {
                    let ch = self.input[self.position..]
                        .chars()
                        .next()
                        .ok_or_else(|| "Invalid UTF-8 in JSON string".to_string())?;
                    output.push(ch);
                    self.position += ch.len_utf8();
                }
            }
        }
    }

    fn parse_hex_quad(&mut self) -> Result<u16, String> {
        let end = self.position + 4;
        let digits = self
            .input
            .as_bytes()
            .get(self.position..end)
            .ok_or_else(|| "Incomplete Unicode escape in JSON string".to_string())?;
        if !digits.iter().all(u8::is_ascii_hexdigit) {
            return Err("Invalid Unicode escape in JSON string".to_string());
        }
        let parsed = u16::from_str_radix(std::str::from_utf8(digits).unwrap(), 16)
            .map_err(|_| "Invalid Unicode escape in JSON string".to_string())?;
        self.position = end;
        Ok(parsed)
    }

    fn parse_number(&mut self) -> Result<JsonValue, String> {
        let start = self.position;
        if self.peek_byte() == Some(b'-') {
            self.position += 1;
        }
        match self.peek_byte() {
            Some(b'0') => {
                self.position += 1;
                if self.peek_byte().is_some_and(|byte| byte.is_ascii_digit()) {
                    return Err("Leading zero in JSON number".to_string());
                }
            }
            Some(b'1'..=b'9') => {
                self.position += 1;
                while self.peek_byte().is_some_and(|byte| byte.is_ascii_digit()) {
                    self.position += 1;
                }
            }
            _ => return Err("Invalid JSON number integer part".to_string()),
        }
        if self.peek_byte() == Some(b'.') {
            self.position += 1;
            let fraction_start = self.position;
            while self.peek_byte().is_some_and(|byte| byte.is_ascii_digit()) {
                self.position += 1;
            }
            if self.position == fraction_start {
                return Err("JSON number fraction has no digits".to_string());
            }
        }
        if matches!(self.peek_byte(), Some(b'e' | b'E')) {
            self.position += 1;
            if matches!(self.peek_byte(), Some(b'+' | b'-')) {
                self.position += 1;
            }
            let exponent_start = self.position;
            while self.peek_byte().is_some_and(|byte| byte.is_ascii_digit()) {
                self.position += 1;
            }
            if self.position == exponent_start {
                return Err("JSON number exponent has no digits".to_string());
            }
        }
        let num: f64 = self.input[start..self.position]
            .parse()
            .map_err(|_| "JSON number is outside the supported numeric range".to_string())?;
        if !num.is_finite() {
            return Err("JSON number is outside the supported numeric range".to_string());
        }
        Ok(JsonValue::Number(num))
    }

    fn parse_literal(&mut self, literal: &[u8], value: JsonValue) -> Result<JsonValue, String> {
        if self
            .input
            .as_bytes()
            .get(self.position..self.position + literal.len())
            != Some(literal)
        {
            return Err("Invalid JSON literal".to_string());
        }
        self.position += literal.len();
        Ok(value)
    }

    fn peek_byte(&self) -> Option<u8> {
        self.input.as_bytes().get(self.position).copied()
    }
}

/// Reads one bounded Content-Length framed JSON-RPC message.
pub fn read_jsonrpc_frame<R: BufRead>(reader: &mut R) -> io::Result<Option<JsonValue>> {
    let mut header = Vec::with_capacity(128);
    loop {
        let mut byte = [0u8; 1];
        let read = reader.read(&mut byte)?;
        if read == 0 {
            if header.is_empty() {
                return Ok(None);
            }
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "EOF inside JSON-RPC header",
            ));
        }
        header.push(byte[0]);
        if header.len() > MAX_JSONRPC_HEADER_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "JSON-RPC header exceeds the 8 KiB limit",
            ));
        }
        if header.ends_with(b"\r\n\r\n") {
            break;
        }
    }

    if header.iter().any(|byte| !byte.is_ascii()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "JSON-RPC header contains non-ASCII bytes",
        ));
    }
    let header_text = std::str::from_utf8(&header[..header.len() - 4])
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let mut content_length = None;
    for line in header_text.split("\r\n") {
        let (name, value) = line.split_once(':').ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "Malformed JSON-RPC header")
        })?;
        if name.trim().eq_ignore_ascii_case("content-length") {
            if content_length.is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Duplicate JSON-RPC Content-Length header",
                ));
            }
            let value = value.trim();
            if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Invalid JSON-RPC Content-Length header",
                ));
            }
            let parsed = value
                .parse::<usize>()
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            if parsed > MAX_JSONRPC_BODY_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "JSON-RPC body exceeds the 8 MiB limit",
                ));
            }
            content_length = Some(parsed);
        }
    }
    let length = content_length.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "Missing JSON-RPC Content-Length header",
        )
    })?;
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body)?;
    let body = String::from_utf8(body)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    JsonParser::parse(&body)
        .map(Some)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

pub fn offset_to_position(source: &str, offset: usize) -> (u32, u32) {
    let mut line: u32 = 0;
    let mut col: u32 = 0;
    let clamped_offset = offset.min(source.len());
    let mut skip_lf = false;

    for (idx, ch) in source.char_indices() {
        if idx >= clamped_offset {
            break;
        }
        if skip_lf && ch == '\n' {
            skip_lf = false;
            continue;
        }
        skip_lf = false;
        match ch {
            '\r' => {
                line = line.saturating_add(1);
                col = 0;
                skip_lf = source.as_bytes().get(idx + 1) == Some(&b'\n');
            }
            '\n' => {
                line = line.saturating_add(1);
                col = 0;
            }
            _ => {
                if idx + ch.len_utf8() > clamped_offset {
                    break;
                }
                col = col.saturating_add(ch.len_utf16() as u32);
            }
        }
    }

    (line, col)
}

pub fn position_to_offset(source: &str, line: u32, col: u32) -> usize {
    let mut cur_line = 0;
    let mut line_start = 0;
    let mut skip_lf = false;

    for (idx, ch) in source.char_indices() {
        if skip_lf && ch == '\n' {
            skip_lf = false;
            continue;
        }
        skip_lf = false;
        if ch == '\r' || ch == '\n' {
            if cur_line == line {
                return position_in_line(source, line_start, idx, col);
            }
            cur_line = cur_line.saturating_add(1);
            line_start = idx + ch.len_utf8();
            if ch == '\r' && source.as_bytes().get(idx + 1) == Some(&b'\n') {
                line_start += 1;
                skip_lf = true;
            }
        } else {
            continue;
        }
    }

    if cur_line == line {
        position_in_line(source, line_start, source.len(), col)
    } else {
        source.len()
    }
}

fn position_in_line(source: &str, line_start: usize, line_end: usize, col: u32) -> usize {
    let mut current_col = 0u32;
    for (relative_idx, ch) in source[line_start..line_end].char_indices() {
        if col <= current_col {
            return line_start + relative_idx;
        }
        let next_col = current_col.saturating_add(ch.len_utf16() as u32);
        if col < next_col {
            // A position inside a UTF-16 surrogate pair resolves to the start
            // of the scalar value instead of an invalid UTF-8 byte.
            return line_start + relative_idx;
        }
        if col == next_col {
            return line_start + relative_idx + ch.len_utf8();
        }
        current_col = next_col;
    }
    line_end
}

type CachedParsedFile = (
    std::time::SystemTime,
    u64,
    String,
    syntra_syntax::ast::Program,
);

type DiskStamp = (std::time::SystemTime, u64);
type FileStamp = (std::path::PathBuf, Option<u64>, Option<DiskStamp>);
type LoadedProgramList = std::sync::Arc<Vec<(String, String, syntra_syntax::ast::Program)>>;

struct CachedImportBundle {
    file_stamps: Vec<FileStamp>,
    manifest_stamp: Option<(std::path::PathBuf, Option<DiskStamp>)>,
    loaded: LoadedProgramList,
    import_errors: Vec<syntra_diagnostics::Diagnostic>,
}

type ImportBundleKey = (String, Vec<(String, String)>);

pub struct LspServer {
    documents: HashMap<String, String>,
    last_good_programs: HashMap<String, syntra_syntax::ast::Program>,
    file_parse_cache: std::cell::RefCell<HashMap<std::path::PathBuf, CachedParsedFile>>,
    import_bundle_cache: std::cell::RefCell<HashMap<ImportBundleKey, CachedImportBundle>>,
    workspace_roots: Vec<std::path::PathBuf>,
    supports_definition_link: bool,
    shutdown_requested: bool,
}

impl Default for LspServer {
    fn default() -> Self {
        Self::new()
    }
}

impl LspServer {
    pub fn new() -> Self {
        Self {
            documents: HashMap::new(),
            last_good_programs: HashMap::new(),
            file_parse_cache: std::cell::RefCell::new(HashMap::new()),
            import_bundle_cache: std::cell::RefCell::new(HashMap::new()),
            workspace_roots: Vec::new(),
            supports_definition_link: false,
            shutdown_requested: false,
        }
    }

    fn jsonrpc_ok(id: Option<JsonValue>, result: JsonValue) -> Option<JsonValue> {
        let req_id = id?;
        let mut resp = HashMap::new();
        resp.insert("jsonrpc".to_string(), JsonValue::String("2.0".to_string()));
        resp.insert("id".to_string(), req_id);
        resp.insert("result".to_string(), result);
        Some(JsonValue::Object(resp))
    }

    fn jsonrpc_err(id: Option<JsonValue>, code: i64, message: &str) -> Option<JsonValue> {
        let req_id = id?;
        let mut err = HashMap::new();
        err.insert("code".to_string(), JsonValue::Number(code as f64));
        err.insert(
            "message".to_string(),
            JsonValue::String(message.to_string()),
        );
        let mut resp = HashMap::new();
        resp.insert("jsonrpc".to_string(), JsonValue::String("2.0".to_string()));
        resp.insert("id".to_string(), req_id);
        resp.insert("error".to_string(), JsonValue::Object(err));
        Some(JsonValue::Object(resp))
    }

    fn write_jsonrpc_message(writer: &mut impl Write, resp: &JsonValue) -> bool {
        let resp_str = resp.to_json_string();
        let header = format!("Content-Length: {}\r\n\r\n", resp_str.len());
        writer.write_all(header.as_bytes()).is_ok()
            && writer.write_all(resp_str.as_bytes()).is_ok()
            && writer.flush().is_ok()
    }

    fn apply_document_change(&mut self, params: &JsonValue) -> Option<String> {
        let doc = params.get("textDocument")?;
        let changes = params.get("contentChanges").and_then(|c| c.as_array())?;
        let uri = doc.get("uri").and_then(|u| u.as_str())?;
        let mut text = self.documents.get(uri).cloned().unwrap_or_default();
        for change in changes {
            let replacement = change.get("text").and_then(|t| t.as_str())?;
            if let Some(range) = change.get("range") {
                let start = range.get("start")?;
                let end = range.get("end")?;
                let (Some(start_line), Some(start_character), Some(end_line), Some(end_character)) = (
                    start.get("line").and_then(json_u32),
                    start.get("character").and_then(json_u32),
                    end.get("line").and_then(json_u32),
                    end.get("character").and_then(json_u32),
                ) else {
                    return None;
                };
                let range_start = position_to_offset(&text, start_line, start_character);
                let range_end = position_to_offset(&text, end_line, end_character);
                if range_start > range_end || range_end > text.len() {
                    return None;
                }
                text.replace_range(range_start..range_end, replacement);
            } else {
                text.clear();
                text.push_str(replacement);
            }
        }
        self.store_document(uri.to_string(), text);
        Some(uri.to_string())
    }

    pub fn run(&mut self) {
        enum ReaderEvent {
            Message(JsonValue),
            Eof,
            Error(String),
        }

        const DIAG_DEBOUNCE_MS: u64 = 150;
        let (tx, rx) = std::sync::mpsc::channel::<ReaderEvent>();
        std::thread::spawn(move || {
            let stdin = io::stdin();
            let mut reader = stdin.lock();
            loop {
                match read_jsonrpc_frame(&mut reader) {
                    Ok(Some(req)) => {
                        if tx.send(ReaderEvent::Message(req)).is_err() {
                            return;
                        }
                    }
                    Ok(None) => {
                        let _ = tx.send(ReaderEvent::Eof);
                        return;
                    }
                    Err(error) => {
                        let _ = tx.send(ReaderEvent::Error(error.to_string()));
                        return;
                    }
                }
            }
        });

        let stdout = io::stdout();
        let mut writer = stdout.lock();
        let mut queue: std::collections::VecDeque<JsonValue> = std::collections::VecDeque::new();
        let mut cancelled_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut pending_diags: HashMap<String, std::time::Instant> = HashMap::new();
        let mut reader_closed = false;

        loop {
            // 1. Wait for next message or nearest debounced diagnostic deadline.
            if queue.is_empty() && !reader_closed {
                let next_deadline = pending_diags.values().copied().min();
                let ev = match next_deadline {
                    Some(deadline) => {
                        let wait = deadline.saturating_duration_since(std::time::Instant::now());
                        match rx.recv_timeout(wait) {
                            Ok(ev) => Some(ev),
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
                            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                                Some(ReaderEvent::Eof)
                            }
                        }
                    }
                    None => match rx.recv() {
                        Ok(ev) => Some(ev),
                        Err(_) => Some(ReaderEvent::Eof),
                    },
                };
                if let Some(event) = ev {
                    match event {
                        ReaderEvent::Message(m) => queue.push_back(m),
                        ReaderEvent::Eof => reader_closed = true,
                        ReaderEvent::Error(e) => {
                            eprintln!("LSP transport rejected an invalid frame: {e}");
                            return;
                        }
                    }
                }
            }

            // 2. Drain all already-buffered messages so rapid `didChange` edits coalesce
            //    and `$/cancelRequest` cancels queued requests before we do wasted work.
            while let Ok(event) = rx.try_recv() {
                match event {
                    ReaderEvent::Message(m) => queue.push_back(m),
                    ReaderEvent::Eof => reader_closed = true,
                    ReaderEvent::Error(e) => {
                        eprintln!("LSP transport rejected an invalid frame: {e}");
                        return;
                    }
                }
            }

            // 3. Pre-scan queued control messages (`$/cancelRequest` and `textDocument/didChange`).
            let mut ready_msgs: std::collections::VecDeque<JsonValue> =
                std::collections::VecDeque::with_capacity(queue.len());
            while let Some(msg) = queue.pop_front() {
                let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
                match method {
                    "$/cancelRequest" => {
                        if let Some(cid) = msg.get("params").and_then(|p| p.get("id")) {
                            cancelled_ids.insert(cid.to_json_string());
                        }
                    }
                    "textDocument/didChange" => {
                        if let Some(params) = msg.get("params") {
                            if let Some(uri) = self.apply_document_change(params) {
                                pending_diags.insert(
                                    uri,
                                    std::time::Instant::now()
                                        + std::time::Duration::from_millis(DIAG_DEBOUNCE_MS),
                                );
                            }
                        }
                    }
                    _ => ready_msgs.push_back(msg),
                }
            }

            // 4. Process interactive requests & lifecycle notifications immediately.
            while let Some(msg) = ready_msgs.pop_front() {
                // Re-drain `$/cancelRequest` that may have arrived during the previous request.
                while let Ok(event) = rx.try_recv() {
                    match event {
                        ReaderEvent::Message(m) => {
                            if m.get("method").and_then(|v| v.as_str()) == Some("$/cancelRequest") {
                                if let Some(cid) = m.get("params").and_then(|p| p.get("id")) {
                                    cancelled_ids.insert(cid.to_json_string());
                                }
                            } else {
                                queue.push_back(m);
                            }
                        }
                        ReaderEvent::Eof => reader_closed = true,
                        ReaderEvent::Error(e) => {
                            eprintln!("LSP transport rejected an invalid frame: {e}");
                            return;
                        }
                    }
                }

                if let Some(req_id) = msg.get("id") {
                    if cancelled_ids.remove(&req_id.to_json_string()) {
                        if let Some(err_resp) =
                            Self::jsonrpc_err(Some(req_id.clone()), -32800, "Request cancelled")
                        {
                            if !Self::write_jsonrpc_message(&mut writer, &err_resp) {
                                return;
                            }
                        }
                        continue;
                    }
                }

                let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
                if matches!(
                    method,
                    "textDocument/didOpen" | "textDocument/didSave" | "textDocument/didClose"
                ) {
                    if let Some(u) = msg
                        .get("params")
                        .and_then(|p| p.get("textDocument"))
                        .and_then(|d| d.get("uri"))
                        .and_then(|u| u.as_str())
                    {
                        pending_diags.remove(u);
                    }
                }

                if method == "workspace/didChangeWatchedFiles" {
                    let params = msg.get("params").cloned().unwrap_or(JsonValue::Null);
                    for notif in self.handle_watched_files_changed(&params) {
                        if !Self::write_jsonrpc_message(&mut writer, &notif) {
                            return;
                        }
                    }
                    continue;
                }

                if let Some(resp) = self.handle_message(&msg) {
                    if !Self::write_jsonrpc_message(&mut writer, &resp) {
                        return;
                    }
                }
            }

            // 5. Flush debounced diagnostics whose deadline has elapsed.
            if queue.is_empty() && !pending_diags.is_empty() {
                let now = std::time::Instant::now();
                let due: Vec<String> = pending_diags
                    .iter()
                    .filter(|(_, &dl)| dl <= now)
                    .map(|(u, _)| u.clone())
                    .collect();
                for u in due {
                    pending_diags.remove(&u);
                    if let Some(text) = self.documents.get(&u).cloned() {
                        if let Some(notif) = self.publish_diagnostics(&u, &text) {
                            if !Self::write_jsonrpc_message(&mut writer, &notif) {
                                return;
                            }
                        }
                    }
                }
            }

            if reader_closed && queue.is_empty() {
                return;
            }
        }
    }

    pub fn handle_message(&mut self, msg: &JsonValue) -> Option<JsonValue> {
        let method = msg.get("method").and_then(|m| m.as_str())?;
        let id = msg.get("id").cloned();
        let params = msg.get("params").cloned().unwrap_or(JsonValue::Null);

        match method {
            "initialize" => {
                self.supports_definition_link = params
                    .get("capabilities")
                    .and_then(|c| c.get("textDocument"))
                    .and_then(|td| td.get("definition"))
                    .and_then(|d| d.get("linkSupport"))
                    .and_then(|b| b.as_bool())
                    .unwrap_or(false);

                self.workspace_roots.clear();
                if let Some(folders) = params.get("workspaceFolders").and_then(|f| f.as_array()) {
                    for folder in folders {
                        if let Some(u) = folder.get("uri").and_then(|v| v.as_str()) {
                            if let Some(p) = uri_to_path(u) {
                                if !self.workspace_roots.contains(&p) {
                                    self.workspace_roots.push(p);
                                }
                            }
                        }
                    }
                }
                if self.workspace_roots.is_empty() {
                    if let Some(root_uri) = params.get("rootUri").and_then(|v| v.as_str()) {
                        if let Some(p) = uri_to_path(root_uri) {
                            self.workspace_roots.push(p);
                        }
                    } else if let Some(root_path) = params.get("rootPath").and_then(|v| v.as_str())
                    {
                        self.workspace_roots
                            .push(std::path::PathBuf::from(root_path));
                    }
                }

                let mut capabilities = HashMap::new();
                let mut save_opts = HashMap::new();
                save_opts.insert("includeText".to_string(), JsonValue::Bool(true));
                let mut sync_opts = HashMap::new();
                sync_opts.insert("openClose".to_string(), JsonValue::Bool(true));
                sync_opts.insert("change".to_string(), JsonValue::Number(2.0));
                sync_opts.insert("save".to_string(), JsonValue::Object(save_opts));
                capabilities.insert("textDocumentSync".to_string(), JsonValue::Object(sync_opts));

                capabilities.insert("hoverProvider".to_string(), JsonValue::Bool(true));
                capabilities.insert("definitionProvider".to_string(), JsonValue::Bool(true));
                capabilities.insert("typeDefinitionProvider".to_string(), JsonValue::Bool(true));
                capabilities.insert("implementationProvider".to_string(), JsonValue::Bool(true));
                capabilities.insert("referencesProvider".to_string(), JsonValue::Bool(true));
                capabilities.insert("documentSymbolProvider".to_string(), JsonValue::Bool(true));
                capabilities.insert("workspaceSymbolProvider".to_string(), JsonValue::Bool(true));
                capabilities.insert(
                    "documentHighlightProvider".to_string(),
                    JsonValue::Bool(true),
                );
                capabilities.insert("foldingRangeProvider".to_string(), JsonValue::Bool(true));
                capabilities.insert("selectionRangeProvider".to_string(), JsonValue::Bool(true));
                capabilities.insert(
                    "documentFormattingProvider".to_string(),
                    JsonValue::Bool(true),
                );
                capabilities.insert(
                    "documentRangeFormattingProvider".to_string(),
                    JsonValue::Bool(true),
                );
                capabilities.insert("codeActionProvider".to_string(), JsonValue::Bool(true));
                capabilities.insert("inlayHintProvider".to_string(), JsonValue::Bool(true));
                capabilities.insert("callHierarchyProvider".to_string(), JsonValue::Bool(true));
                capabilities.insert("typeHierarchyProvider".to_string(), JsonValue::Bool(true));

                let mut codelens_opts = HashMap::new();
                codelens_opts.insert("resolveProvider".to_string(), JsonValue::Bool(false));
                capabilities.insert(
                    "codeLensProvider".to_string(),
                    JsonValue::Object(codelens_opts),
                );

                let mut rename_opts = HashMap::new();
                rename_opts.insert("prepareProvider".to_string(), JsonValue::Bool(true));
                capabilities.insert("renameProvider".to_string(), JsonValue::Object(rename_opts));

                let mut completion = HashMap::new();
                completion.insert(
                    "triggerCharacters".to_string(),
                    JsonValue::Array(vec![
                        JsonValue::String(".".to_string()),
                        JsonValue::String(":".to_string()),
                        JsonValue::String("\"".to_string()),
                    ]),
                );
                capabilities.insert(
                    "completionProvider".to_string(),
                    JsonValue::Object(completion),
                );

                let mut sig_help = HashMap::new();
                sig_help.insert(
                    "triggerCharacters".to_string(),
                    JsonValue::Array(vec![
                        JsonValue::String("(".to_string()),
                        JsonValue::String(",".to_string()),
                    ]),
                );
                capabilities.insert(
                    "signatureHelpProvider".to_string(),
                    JsonValue::Object(sig_help),
                );

                let mut legend = HashMap::new();
                legend.insert(
                    "tokenTypes".to_string(),
                    JsonValue::Array(
                        SEMANTIC_TOKEN_TYPES
                            .iter()
                            .map(|t| JsonValue::String((*t).to_string()))
                            .collect(),
                    ),
                );
                legend.insert(
                    "tokenModifiers".to_string(),
                    JsonValue::Array(
                        SEMANTIC_TOKEN_MODIFIERS
                            .iter()
                            .map(|m| JsonValue::String((*m).to_string()))
                            .collect(),
                    ),
                );
                let mut sem_opts = HashMap::new();
                sem_opts.insert("legend".to_string(), JsonValue::Object(legend));
                sem_opts.insert("full".to_string(), JsonValue::Bool(true));
                capabilities.insert(
                    "semanticTokensProvider".to_string(),
                    JsonValue::Object(sem_opts),
                );

                let mut server_info = HashMap::new();
                server_info.insert(
                    "name".to_string(),
                    JsonValue::String("syntra-lsp".to_string()),
                );
                server_info.insert(
                    "version".to_string(),
                    JsonValue::String(env!("CARGO_PKG_VERSION").to_string()),
                );

                let mut result = HashMap::new();
                result.insert("capabilities".to_string(), JsonValue::Object(capabilities));
                result.insert("serverInfo".to_string(), JsonValue::Object(server_info));

                Self::jsonrpc_ok(id, JsonValue::Object(result))
            }
            "initialized" | "$/cancelRequest" | "$/setTrace" => None,
            "textDocument/didOpen" => {
                if let Some(doc) = params.get("textDocument") {
                    if let (Some(uri), Some(text)) = (
                        doc.get("uri").and_then(|u| u.as_str()),
                        doc.get("text").and_then(|t| t.as_str()),
                    ) {
                        self.store_document(uri.to_string(), text.to_string());
                        return self.publish_diagnostics(uri, text);
                    }
                }
                None
            }
            "textDocument/didChange" => {
                if let Some(uri) = self.apply_document_change(&params) {
                    if let Some(text) = self.documents.get(&uri).cloned() {
                        return self.publish_diagnostics(&uri, &text);
                    }
                }
                None
            }
            "workspace/didChangeWorkspaceFolders" => {
                if let Some(event) = params.get("event") {
                    if let Some(removed) = event.get("removed").and_then(|r| r.as_array()) {
                        for f in removed {
                            if let Some(p) =
                                f.get("uri").and_then(|u| u.as_str()).and_then(uri_to_path)
                            {
                                self.workspace_roots.retain(|r| r != &p);
                            }
                        }
                    }
                    if let Some(added) = event.get("added").and_then(|a| a.as_array()) {
                        for f in added {
                            if let Some(p) =
                                f.get("uri").and_then(|u| u.as_str()).and_then(uri_to_path)
                            {
                                if !self.workspace_roots.contains(&p) {
                                    self.workspace_roots.push(p);
                                }
                            }
                        }
                    }
                }
                None
            }
            "workspace/didChangeWatchedFiles" => self
                .handle_watched_files_changed(&params)
                .into_iter()
                .next(),
            "textDocument/didSave" => {
                if let Some(doc) = params.get("textDocument") {
                    if let Some(uri) = doc.get("uri").and_then(|u| u.as_str()) {
                        if let Some(saved_text) = params.get("text").and_then(|t| t.as_str()) {
                            self.store_document(uri.to_string(), saved_text.to_string());
                        }
                        if let Some(text) = self.documents.get(uri).cloned() {
                            return self.publish_diagnostics(uri, &text);
                        }
                    }
                }
                None
            }
            "textDocument/didClose" => {
                if let Some(doc) = params.get("textDocument") {
                    if let Some(uri) = doc.get("uri").and_then(|u| u.as_str()) {
                        self.documents.remove(uri);
                        self.last_good_programs.remove(uri);
                        return self.clear_diagnostics(uri);
                    }
                }
                None
            }
            "textDocument/hover" => {
                let hover_val = (|| -> Option<JsonValue> {
                    let uri = params
                        .get("textDocument")
                        .and_then(|d| d.get("uri"))
                        .and_then(|u| u.as_str())?;
                    let pos = params.get("position")?;
                    let line = pos.get("line").and_then(json_u32)?;
                    let col = pos.get("character").and_then(json_u32)?;
                    let text = self.documents.get(uri)?;
                    let info = self.compute_hover(uri, text, line, col)?;
                    let mut contents = HashMap::new();
                    contents.insert(
                        "kind".to_string(),
                        JsonValue::String("markdown".to_string()),
                    );
                    contents.insert("value".to_string(), JsonValue::String(info));
                    let mut res = HashMap::new();
                    res.insert("contents".to_string(), JsonValue::Object(contents));
                    Some(JsonValue::Object(res))
                })();
                Self::jsonrpc_ok(id, hover_val.unwrap_or(JsonValue::Null))
            }
            "textDocument/completion" => {
                let uri = params
                    .get("textDocument")
                    .and_then(|d| d.get("uri"))
                    .and_then(|u| u.as_str());
                let pos = params.get("position");
                let line = pos.and_then(|p| p.get("line")).and_then(json_u32);
                let col = pos.and_then(|p| p.get("character")).and_then(json_u32);

                let completions = self.compute_completions(uri, line, col);
                let mut comp_list = HashMap::new();
                comp_list.insert("isIncomplete".to_string(), JsonValue::Bool(false));
                comp_list.insert("items".to_string(), JsonValue::Array(completions));
                Self::jsonrpc_ok(id, JsonValue::Object(comp_list))
            }
            "textDocument/definition" => {
                let def_val = (|| -> Option<JsonValue> {
                    let uri = params
                        .get("textDocument")
                        .and_then(|d| d.get("uri"))
                        .and_then(|u| u.as_str())?;
                    let pos = params.get("position")?;
                    let line = pos.get("line").and_then(json_u32)?;
                    let col = pos.get("character").and_then(json_u32)?;
                    let text = self.documents.get(uri)?;
                    self.compute_definition(uri, text, line, col)
                })();
                Self::jsonrpc_ok(id, def_val.unwrap_or(JsonValue::Null))
            }
            "textDocument/typeDefinition" => {
                let def_val = (|| -> Option<JsonValue> {
                    let uri = params
                        .get("textDocument")
                        .and_then(|d| d.get("uri"))
                        .and_then(|u| u.as_str())?;
                    let pos = params.get("position")?;
                    let line = pos.get("line").and_then(json_u32)?;
                    let col = pos.get("character").and_then(json_u32)?;
                    let text = self.documents.get(uri)?;
                    self.compute_type_definition(uri, text, line, col)
                })();
                Self::jsonrpc_ok(id, def_val.unwrap_or(JsonValue::Null))
            }
            "textDocument/implementation" => {
                let impls = (|| -> Option<Vec<JsonValue>> {
                    let uri = params
                        .get("textDocument")
                        .and_then(|d| d.get("uri"))
                        .and_then(|u| u.as_str())?;
                    let pos = params.get("position")?;
                    let line = pos.get("line").and_then(json_u32)?;
                    let col = pos.get("character").and_then(json_u32)?;
                    let text = self.documents.get(uri)?;
                    Some(self.compute_implementation(uri, text, line, col))
                })()
                .unwrap_or_default();
                Self::jsonrpc_ok(id, JsonValue::Array(impls))
            }
            "textDocument/references" => {
                let refs = (|| -> Option<Vec<JsonValue>> {
                    let uri = params
                        .get("textDocument")
                        .and_then(|d| d.get("uri"))
                        .and_then(|u| u.as_str())?;
                    let pos = params.get("position")?;
                    let line = pos.get("line").and_then(json_u32)?;
                    let col = pos.get("character").and_then(json_u32)?;
                    let include_decl = params
                        .get("context")
                        .and_then(|c| c.get("includeDeclaration"))
                        .and_then(|b| b.as_bool())
                        .unwrap_or(true);
                    let text = self.documents.get(uri)?;
                    Some(self.compute_references_semantic(uri, text, line, col, include_decl))
                })()
                .unwrap_or_default();
                Self::jsonrpc_ok(id, JsonValue::Array(refs))
            }
            "textDocument/prepareRename" => {
                let prep = (|| -> Option<JsonValue> {
                    let uri = params
                        .get("textDocument")
                        .and_then(|d| d.get("uri"))
                        .and_then(|u| u.as_str())?;
                    let pos = params.get("position")?;
                    let line = pos.get("line").and_then(json_u32)?;
                    let col = pos.get("character").and_then(json_u32)?;
                    let text = self.documents.get(uri)?;
                    self.compute_prepare_rename_semantic(uri, text, line, col)
                })();
                Self::jsonrpc_ok(id, prep.unwrap_or(JsonValue::Null))
            }
            "textDocument/rename" => {
                let edit = (|| -> Option<JsonValue> {
                    let uri = params
                        .get("textDocument")
                        .and_then(|d| d.get("uri"))
                        .and_then(|u| u.as_str())?;
                    let pos = params.get("position")?;
                    let line = pos.get("line").and_then(json_u32)?;
                    let col = pos.get("character").and_then(json_u32)?;
                    let new_name = params.get("newName").and_then(|n| n.as_str())?;
                    let text = self.documents.get(uri)?;
                    self.compute_rename_semantic(uri, text, line, col, new_name)
                })();
                Self::jsonrpc_ok(id, edit.unwrap_or(JsonValue::Null))
            }
            "textDocument/documentSymbol" => {
                let symbols = params
                    .get("textDocument")
                    .and_then(|d| d.get("uri"))
                    .and_then(|u| u.as_str())
                    .and_then(|uri| self.documents.get(uri))
                    .map(|text| self.compute_document_symbols(text))
                    .unwrap_or_default();
                Self::jsonrpc_ok(id, JsonValue::Array(symbols))
            }
            "workspace/symbol" => {
                let query = params.get("query").and_then(|q| q.as_str()).unwrap_or("");
                let symbols = self.compute_workspace_symbols_indexed(query);
                Self::jsonrpc_ok(id, JsonValue::Array(symbols))
            }
            "textDocument/documentHighlight" => {
                let highlights = (|| -> Option<Vec<JsonValue>> {
                    let uri = params
                        .get("textDocument")
                        .and_then(|d| d.get("uri"))
                        .and_then(|u| u.as_str())?;
                    let pos = params.get("position")?;
                    let line = pos.get("line").and_then(json_u32)?;
                    let col = pos.get("character").and_then(json_u32)?;
                    let text = self.documents.get(uri)?;
                    Some(self.compute_document_highlights(text, line, col))
                })()
                .unwrap_or_default();
                Self::jsonrpc_ok(id, JsonValue::Array(highlights))
            }
            "textDocument/foldingRange" => {
                let ranges = params
                    .get("textDocument")
                    .and_then(|d| d.get("uri"))
                    .and_then(|u| u.as_str())
                    .and_then(|uri| self.documents.get(uri))
                    .map(|text| self.compute_folding_ranges(text))
                    .unwrap_or_default();
                Self::jsonrpc_ok(id, JsonValue::Array(ranges))
            }
            "textDocument/selectionRange" => {
                let ranges = (|| -> Option<Vec<JsonValue>> {
                    let uri = params
                        .get("textDocument")
                        .and_then(|d| d.get("uri"))
                        .and_then(|u| u.as_str())?;
                    let text = self.documents.get(uri)?;
                    let positions: Vec<(u32, u32)> = params
                        .get("positions")
                        .and_then(|p| p.as_array())?
                        .iter()
                        .filter_map(|p| {
                            Some((
                                p.get("line").and_then(json_u32)?,
                                p.get("character").and_then(json_u32)?,
                            ))
                        })
                        .collect();
                    Some(self.compute_selection_ranges(text, &positions))
                })()
                .unwrap_or_default();
                Self::jsonrpc_ok(id, JsonValue::Array(ranges))
            }
            "textDocument/formatting" => {
                let edits = params
                    .get("textDocument")
                    .and_then(|d| d.get("uri"))
                    .and_then(|u| u.as_str())
                    .and_then(|uri| self.documents.get(uri))
                    .map(|text| self.compute_formatting(text))
                    .unwrap_or_default();
                Self::jsonrpc_ok(id, JsonValue::Array(edits))
            }
            "textDocument/rangeFormatting" => {
                let edits = (|| -> Option<Vec<JsonValue>> {
                    let uri = params
                        .get("textDocument")
                        .and_then(|d| d.get("uri"))
                        .and_then(|u| u.as_str())?;
                    let text = self.documents.get(uri)?;
                    let range = params.get("range")?;
                    let sl = range
                        .get("start")
                        .and_then(|p| p.get("line"))
                        .and_then(json_u32)?;
                    let el = range
                        .get("end")
                        .and_then(|p| p.get("line"))
                        .and_then(json_u32)?;
                    Some(self.compute_range_formatting(text, sl, el))
                })()
                .unwrap_or_default();
                Self::jsonrpc_ok(id, JsonValue::Array(edits))
            }
            "textDocument/signatureHelp" => {
                let sig = (|| -> Option<JsonValue> {
                    let uri = params
                        .get("textDocument")
                        .and_then(|d| d.get("uri"))
                        .and_then(|u| u.as_str())?;
                    let pos = params.get("position")?;
                    let line = pos.get("line").and_then(json_u32)?;
                    let col = pos.get("character").and_then(json_u32)?;
                    let text = self.documents.get(uri)?;
                    self.compute_signature_help(uri, text, line, col)
                })();
                Self::jsonrpc_ok(id, sig.unwrap_or(JsonValue::Null))
            }
            "textDocument/codeAction" => {
                let actions = (|| -> Option<Vec<JsonValue>> {
                    let uri = params
                        .get("textDocument")
                        .and_then(|d| d.get("uri"))
                        .and_then(|u| u.as_str())?;
                    let text = self.documents.get(uri)?;
                    Some(self.compute_code_actions(uri, text, &params))
                })()
                .unwrap_or_default();
                Self::jsonrpc_ok(id, JsonValue::Array(actions))
            }
            "textDocument/inlayHint" => {
                let hints = (|| -> Option<Vec<JsonValue>> {
                    let uri = params
                        .get("textDocument")
                        .and_then(|d| d.get("uri"))
                        .and_then(|u| u.as_str())?;
                    let text = self.documents.get(uri)?;
                    let range = params.get("range");
                    let sl = range
                        .and_then(|r| r.get("start"))
                        .and_then(|p| p.get("line"))
                        .and_then(json_u32)
                        .unwrap_or(0);
                    let el = range
                        .and_then(|r| r.get("end"))
                        .and_then(|p| p.get("line"))
                        .and_then(json_u32)
                        .unwrap_or(u32::MAX / 2);
                    Some(self.compute_inlay_hints(uri, text, sl, el))
                })()
                .unwrap_or_default();
                Self::jsonrpc_ok(id, JsonValue::Array(hints))
            }
            "textDocument/codeLens" => {
                let lenses = params
                    .get("textDocument")
                    .and_then(|d| d.get("uri"))
                    .and_then(|u| u.as_str())
                    .and_then(|uri| {
                        self.documents
                            .get(uri)
                            .map(|text| self.compute_code_lenses(uri, text))
                    })
                    .unwrap_or_default();
                Self::jsonrpc_ok(id, JsonValue::Array(lenses))
            }
            "textDocument/prepareCallHierarchy" => {
                let items = (|| -> Option<Vec<JsonValue>> {
                    let uri = params
                        .get("textDocument")
                        .and_then(|d| d.get("uri"))
                        .and_then(|u| u.as_str())?;
                    let pos = params.get("position")?;
                    let line = pos.get("line").and_then(json_u32)?;
                    let col = pos.get("character").and_then(json_u32)?;
                    let text = self.documents.get(uri)?;
                    Some(self.compute_prepare_call_hierarchy(uri, text, line, col))
                })()
                .unwrap_or_default();
                Self::jsonrpc_ok(id, JsonValue::Array(items))
            }
            "callHierarchy/incomingCalls" => {
                let calls = params
                    .get("item")
                    .map(|item| self.compute_incoming_calls(item))
                    .unwrap_or_default();
                Self::jsonrpc_ok(id, JsonValue::Array(calls))
            }
            "callHierarchy/outgoingCalls" => {
                let calls = params
                    .get("item")
                    .map(|item| self.compute_outgoing_calls(item))
                    .unwrap_or_default();
                Self::jsonrpc_ok(id, JsonValue::Array(calls))
            }
            "textDocument/prepareTypeHierarchy" => {
                let items = (|| -> Option<Vec<JsonValue>> {
                    let uri = params
                        .get("textDocument")
                        .and_then(|d| d.get("uri"))
                        .and_then(|u| u.as_str())?;
                    let pos = params.get("position")?;
                    let line = pos.get("line").and_then(json_u32)?;
                    let col = pos.get("character").and_then(json_u32)?;
                    let text = self.documents.get(uri)?;
                    Some(self.compute_prepare_type_hierarchy(uri, text, line, col))
                })()
                .unwrap_or_default();
                Self::jsonrpc_ok(id, JsonValue::Array(items))
            }
            "typeHierarchy/supertypes" => {
                let items = params
                    .get("item")
                    .map(|item| self.compute_supertypes(item))
                    .unwrap_or_default();
                Self::jsonrpc_ok(id, JsonValue::Array(items))
            }
            "typeHierarchy/subtypes" => {
                let items = params
                    .get("item")
                    .map(|item| self.compute_subtypes(item))
                    .unwrap_or_default();
                Self::jsonrpc_ok(id, JsonValue::Array(items))
            }
            "textDocument/semanticTokens/full" => {
                let data = params
                    .get("textDocument")
                    .and_then(|d| d.get("uri"))
                    .and_then(|u| u.as_str())
                    .and_then(|uri| {
                        self.documents
                            .get(uri)
                            .map(|text| self.compute_semantic_tokens_full(uri, text))
                    })
                    .unwrap_or_default();
                let mut res = HashMap::new();
                res.insert(
                    "data".to_string(),
                    JsonValue::Array(
                        data.into_iter()
                            .map(|n| JsonValue::Number(n as f64))
                            .collect(),
                    ),
                );
                Self::jsonrpc_ok(id, JsonValue::Object(res))
            }
            "shutdown" => {
                self.shutdown_requested = true;
                Self::jsonrpc_ok(id, JsonValue::Null)
            }
            "exit" => {
                std::process::exit(if self.shutdown_requested { 0 } else { 1 });
            }
            _ => Self::jsonrpc_err(id, -32601, &format!("Method not found: {method}")),
        }
    }

    fn discover_stdlib_dirs(
        base_dir: Option<&std::path::Path>,
    ) -> (Option<std::path::PathBuf>, Vec<std::path::PathBuf>) {
        let mut workspace_root: Option<std::path::PathBuf> = None;
        let mut stdlib_dirs = Vec::new();
        let mut cur = base_dir;
        while let Some(dir) = cur {
            if workspace_root.is_none()
                && (dir.join("Package.syn").is_file() || dir.join("syntra.toml").is_file())
            {
                workspace_root = Some(dir.to_path_buf());
            }
            let candidate = dir.join("stdlib");
            if candidate.is_dir() && !stdlib_dirs.contains(&candidate) {
                stdlib_dirs.push(candidate);
            }
            cur = dir.parent();
        }
        if let Ok(env_dir) = std::env::var("SYNTRA_STDLIB_DIR") {
            let candidate = std::path::PathBuf::from(env_dir);
            if candidate.is_dir() && !stdlib_dirs.contains(&candidate) {
                stdlib_dirs.push(candidate);
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(exe_dir) = exe.parent() {
                for candidate in [
                    exe_dir.join("stdlib"),
                    exe_dir.join("../share/syntra/stdlib"),
                    exe_dir.join("../stdlib"),
                ] {
                    if candidate.is_dir() && !stdlib_dirs.contains(&candidate) {
                        stdlib_dirs.push(candidate);
                    }
                }
            }
        }
        if let Ok(cwd) = std::env::current_dir() {
            let candidate = cwd.join("stdlib");
            if candidate.is_dir() && !stdlib_dirs.contains(&candidate) {
                stdlib_dirs.push(candidate);
            }
        }
        (workspace_root, stdlib_dirs)
    }

    fn hash_str(s: &str) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        s.len().hash(&mut h);
        s.hash(&mut h);
        h.finish()
    }

    fn disk_stamp(path: &std::path::Path) -> Option<(std::time::SystemTime, u64)> {
        let meta = std::fs::metadata(path).ok()?;
        Some((meta.modified().ok()?, meta.len()))
    }

    fn open_doc_hash(&self, canonical: &std::path::Path) -> Option<u64> {
        let uri = path_to_uri(canonical);
        self.documents.get(&uri).map(|s| Self::hash_str(s))
    }

    #[allow(clippy::type_complexity)]
    fn load_imported_programs(
        &self,
        uri: &str,
        prog: &syntra_syntax::ast::Program,
    ) -> (LoadedProgramList, Vec<syntra_diagnostics::Diagnostic>) {
        let imports: Vec<syntra_syntax::ast::ImportDecl> = prog
            .items
            .iter()
            .filter_map(|item| {
                if let syntra_syntax::ast::Item::Import(imp) = item {
                    Some(imp.clone())
                } else {
                    None
                }
            })
            .collect();
        self.load_imported_programs_from_imports(uri, imports)
    }

    fn discover_workspace_package_roots(
        doc_path: &std::path::Path,
        workspace_root: Option<&std::path::Path>,
    ) -> Vec<(String, std::path::PathBuf)> {
        let mut roots: Vec<(String, std::path::PathBuf)> = Vec::new();
        let mut seen: std::collections::HashSet<(String, std::path::PathBuf)> =
            std::collections::HashSet::new();

        let mut push_root = |name: String, dir: std::path::PathBuf| {
            if !dir.is_dir() {
                return;
            }
            let canon = dir.canonicalize().unwrap_or_else(|_| dir.clone());
            if seen.insert((name.clone(), canon)) {
                roots.push((name, dir));
            }
        };

        // 1. Authoritative read-only manifest resolution (path, cached git, registry, transitive deps).
        if let Ok(Some((manifest_path, manifest))) =
            crate::package::load_readonly_package_manifest(doc_path)
        {
            let manifest_dir = manifest_path
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."));
            if !manifest.name.is_empty() {
                push_root(manifest.name.clone(), manifest_dir.to_path_buf());
            }
            for (pkg_name, pkg_root) in
                syntra_frontend::collect_package_roots_readonly(manifest_dir, &manifest)
            {
                push_root(pkg_name, pkg_root);
            }
        }

        // 2. Resilient filesystem fallback when Package.syn is mid-edit or absent.
        if let Some(ws_root) = workspace_root {
            let pkg_store = ws_root.join(".syntra").join("packages");
            if let Ok(entries) = std::fs::read_dir(&pkg_store) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if !p.is_dir() {
                        continue;
                    }
                    let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    if name == "git" || name.starts_with('.') {
                        continue;
                    }
                    if name.starts_with('@') {
                        if let Ok(scoped_entries) = std::fs::read_dir(&p) {
                            for se in scoped_entries.flatten() {
                                let sp = se.path();
                                if sp.is_dir() {
                                    if let Some(child_name) =
                                        sp.file_name().and_then(|n| n.to_str())
                                    {
                                        if !child_name.starts_with('.') {
                                            push_root(format!("{name}/{child_name}"), sp);
                                        }
                                    }
                                }
                            }
                        }
                        continue;
                    }
                    push_root(name.to_string(), p);
                }
            }
            let git_store = pkg_store.join("git");
            if let Ok(entries) = std::fs::read_dir(&git_store) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if !p.is_dir() {
                        continue;
                    }
                    let Some(dir_name) = p.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    if dir_name.starts_with('.') {
                        continue;
                    }
                    // Cached git dirs are named `<safe_name>-<8hex>`
                    let pkg_name = match dir_name.rsplit_once('-') {
                        Some((prefix, hash))
                            if !prefix.is_empty()
                                && hash.len() == 8
                                && hash.chars().all(|c| c.is_ascii_hexdigit()) =>
                        {
                            prefix
                        }
                        _ => dir_name,
                    };
                    push_root(pkg_name.to_string(), p);
                }
            }
            let local_pkgs = ws_root.join("packages");
            if let Ok(entries) = std::fs::read_dir(&local_pkgs) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if !p.is_dir() {
                        continue;
                    }
                    let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    if name.starts_with('.') {
                        continue;
                    }
                    push_root(name.to_string(), p);
                }
            }
        }

        roots
    }

    fn resolve_lsp_import_path(
        imp_path: &str,
        origin_dir: &std::path::Path,
        base_dir: &std::path::Path,
        workspace_root: Option<&std::path::Path>,
        package_roots: &[(String, std::path::PathBuf)],
        stdlib_dirs: &[std::path::PathBuf],
    ) -> Option<std::path::PathBuf> {
        if imp_path.is_empty()
            || imp_path.starts_with('/')
            || imp_path.starts_with('\\')
            || imp_path.contains('\0')
        {
            return None;
        }

        // 0. Shorthand stdlib imports (`import "std/http"`)
        if let Some(std_rel) = imp_path.strip_prefix("std/") {
            let cand = if std_rel.ends_with(".syn") {
                std_rel.to_string()
            } else {
                format!("{std_rel}.syn")
            };
            for sd in stdlib_dirs {
                let p = sd.join(&cand);
                if p.is_file() {
                    return Some(p);
                }
            }
        }

        // 1. Declared / cached package roots (`git`, `path`, `.syntra/packages`, `packages/`):
        //    strictly resolves `import "<pkg>"` -> src/main.syn,
        //    and `import "<pkg>/<subpath>"` -> src/<subpath>.syn
        for (pkg_name, pkg_root) in package_roots {
            if let Some(found) =
                syntra_frontend::resolve_package_module_file(pkg_name, pkg_root, imp_path)
            {
                return Some(found);
            }
        }

        // 2. Relative, workspace, package-internal, and stdlib paths (strictly `.syn`)
        let clean = imp_path.strip_prefix("std/").unwrap_or(imp_path);
        let rel_path = if clean.ends_with(".syn") {
            clean.to_string()
        } else if clean.contains('/') || clean.contains('\\') {
            format!("{clean}.syn")
        } else {
            format!("{}.syn", clean.replace('.', "/"))
        };

        let mut search_dirs: Vec<std::path::PathBuf> = vec![origin_dir.to_path_buf()];
        if origin_dir != base_dir {
            search_dirs.push(base_dir.to_path_buf());
        }
        if let Some(ws_root) = workspace_root {
            search_dirs.push(ws_root.join("src"));
            search_dirs.push(ws_root.to_path_buf());
        }
        for (_, pkg_root) in package_roots {
            search_dirs.push(pkg_root.join("src"));
            search_dirs.push(pkg_root.clone());
        }
        for sd in stdlib_dirs {
            search_dirs.push(sd.clone());
        }

        for dir in search_dirs {
            let p = dir.join(&rel_path);
            if p.is_file() {
                return Some(p);
            }
        }

        None
    }

    fn lsp_package_root_for_file(
        file: &std::path::Path,
        root_manifest_dir: Option<&std::path::Path>,
        package_roots: &[(String, std::path::PathBuf)],
        stdlib_dirs: &[std::path::PathBuf],
    ) -> Option<std::path::PathBuf> {
        let canon = file.canonicalize().unwrap_or_else(|_| file.to_path_buf());
        let mut best: Option<std::path::PathBuf> = None;
        let mut consider = |root: std::path::PathBuf| {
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
        if let Some(rm) = root_manifest_dir {
            consider(rm.canonicalize().unwrap_or_else(|_| rm.to_path_buf()));
        }
        for (_, r) in package_roots {
            if let Ok(cr) = r.canonicalize() {
                consider(cr);
            }
        }
        for sd in stdlib_dirs {
            if let Ok(cs) = sd.canonicalize() {
                consider(cs);
            }
        }
        best
    }

    fn lsp_import_cache_key(kind: &syntra_syntax::ast::ImportKind) -> String {
        match kind {
            syntra_syntax::ast::ImportKind::Wildcard => String::new(),
            syntra_syntax::ast::ImportKind::Aliased(a) => format!("as:{a}"),
            syntra_syntax::ast::ImportKind::Selective(syms) => {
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

    #[allow(clippy::type_complexity)]
    fn parse_cached_file(
        &self,
        canonical: &std::path::Path,
    ) -> Result<(String, syntra_syntax::ast::Program), (String, Vec<syntra_diagnostics::Diagnostic>)>
    {
        let target_uri = path_to_uri(canonical);
        if let Some(open_src) = self.documents.get(&target_uri) {
            return match syntra_syntax::parse(open_src) {
                Ok(prog) => Ok((open_src.clone(), prog)),
                Err(diags) => Err((open_src.clone(), diags)),
            };
        }

        let meta_key = std::fs::metadata(canonical)
            .ok()
            .and_then(|m| Some((m.modified().ok()?, m.len())));
        if let Some((mtime, len)) = meta_key {
            if let Some((c_mtime, c_len, c_src, c_prog)) =
                self.file_parse_cache.borrow().get(canonical)
            {
                if *c_mtime == mtime && *c_len == len {
                    return Ok((c_src.clone(), c_prog.clone()));
                }
            }
        }

        let Ok(src) = std::fs::read_to_string(canonical) else {
            return Err((String::new(), Vec::new()));
        };
        match syntra_syntax::parse(&src) {
            Ok(prog) => {
                if let Some((mtime, len)) = meta_key {
                    let mut cache = self.file_parse_cache.borrow_mut();
                    if cache.len() >= 512 && !cache.contains_key(canonical) {
                        cache.clear();
                    }
                    cache.insert(
                        canonical.to_path_buf(),
                        (mtime, len, src.clone(), prog.clone()),
                    );
                }
                Ok((src, prog))
            }
            Err(diags) => Err((src, diags)),
        }
    }

    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    fn load_lsp_package_unit(
        &self,
        canonical: &std::path::Path,
        unit_pkg_root: Option<&std::path::Path>,
        record_wildcard_loaded: bool,
        root_import_span: syntra_diagnostics::Span,
        base_dir: &std::path::Path,
        workspace_root: Option<&std::path::Path>,
        root_manifest_dir: Option<&std::path::Path>,
        package_roots: &[(String, std::path::PathBuf)],
        stdlib_dirs: &[std::path::PathBuf],
        allowed_roots: &[std::path::PathBuf],
        unit_visited: &mut std::collections::HashSet<std::path::PathBuf>,
        global_visited: &mut std::collections::HashSet<(std::path::PathBuf, String)>,
        priv_counter: &mut u64,
        count: &mut usize,
        loaded: &mut Vec<(String, String, syntra_syntax::ast::Program)>,
        import_errors: &mut Vec<syntra_diagnostics::Diagnostic>,
    ) -> (
        Vec<(String, String, Vec<syntra_syntax::ast::Item>)>,
        std::collections::HashSet<String>,
    ) {
        if *count >= 512 || !unit_visited.insert(canonical.to_path_buf()) {
            return (Vec::new(), std::collections::HashSet::new());
        }
        if record_wildcard_loaded
            && !global_visited.insert((canonical.to_path_buf(), String::new()))
        {
            return (Vec::new(), std::collections::HashSet::new());
        }
        *count += 1;

        let target_uri = path_to_uri(canonical);
        let (src, sub_prog) = match self.parse_cached_file(canonical) {
            Ok(parsed) => parsed,
            Err((bad_src, parse_diags)) => {
                if let Some(first_err) = parse_diags.first() {
                    let (el, _) =
                        offset_to_position(&bad_src, first_err.span.start.min(bad_src.len()));
                    let file_label = canonical
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("imported file");
                    import_errors.push(syntra_diagnostics::Diagnostic::error(
                        first_err.code,
                        format!(
                            "Syntax error in imported file '{}' (line {}): {}",
                            file_label,
                            el + 1,
                            first_err.message
                        ),
                        root_import_span,
                    ));
                }
                return (Vec::new(), std::collections::HashSet::new());
            }
        };
        let sub_dir = canonical
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(|| base_dir.to_path_buf());

        let mut own_file_items = Vec::new();
        let mut file_private_names = std::collections::HashSet::new();
        let mut file_private_renames = HashMap::new();
        let mut sub_unit_files: Vec<(String, String, Vec<syntra_syntax::ast::Item>)> = Vec::new();
        let mut sub_priv_names = std::collections::HashSet::new();

        for item in sub_prog.items {
            if let syntra_syntax::ast::Item::Import(child_imp) = item {
                if let Some(child_resolved) = Self::resolve_lsp_import_path(
                    &child_imp.path,
                    &sub_dir,
                    base_dir,
                    workspace_root,
                    package_roots,
                    stdlib_dirs,
                ) {
                    if let Ok(child_canon) = child_resolved.canonicalize() {
                        if allowed_roots.iter().any(|r| child_canon.starts_with(r)) {
                            let child_pkg_root = Self::lsp_package_root_for_file(
                                &child_canon,
                                root_manifest_dir,
                                package_roots,
                                stdlib_dirs,
                            );
                            let same_unit = matches!(
                                (unit_pkg_root, child_pkg_root.as_deref()),
                                (Some(a), Some(b)) if a == b
                            ) || (unit_pkg_root.is_none()
                                && child_pkg_root.is_none());

                            if same_unit
                                && matches!(
                                    child_imp.kind,
                                    syntra_syntax::ast::ImportKind::Wildcard
                                )
                            {
                                let (sub_files, sp) = self.load_lsp_package_unit(
                                    &child_canon,
                                    unit_pkg_root,
                                    record_wildcard_loaded,
                                    root_import_span,
                                    base_dir,
                                    workspace_root,
                                    root_manifest_dir,
                                    package_roots,
                                    stdlib_dirs,
                                    allowed_roots,
                                    unit_visited,
                                    global_visited,
                                    priv_counter,
                                    count,
                                    loaded,
                                    import_errors,
                                );
                                sub_unit_files.extend(sub_files);
                                sub_priv_names.extend(sp);
                            } else {
                                self.load_import_recursive(
                                    &child_imp,
                                    canonical,
                                    false,
                                    root_import_span,
                                    &sub_dir,
                                    base_dir,
                                    workspace_root,
                                    root_manifest_dir,
                                    package_roots,
                                    stdlib_dirs,
                                    allowed_roots,
                                    global_visited,
                                    priv_counter,
                                    count,
                                    loaded,
                                    import_errors,
                                );
                            }
                        }
                    }
                }
            } else {
                // Strip imported `func main()` so importing a library's `src/main.syn` never collides.
                if let syntra_syntax::ast::Item::Function(ref f) = item {
                    if f.name == "main" {
                        continue;
                    }
                }
                if let Some((name, syntra_syntax::ast::Visibility::Private)) =
                    syntra_frontend::item_name_and_visibility(&item)
                {
                    *priv_counter += 1;
                    let pid = *priv_counter;
                    file_private_names.insert(name.to_string());
                    file_private_renames.insert(name.to_string(), format!("__priv_f{pid}_{name}"));
                }
                own_file_items.push(item);
            }
        }

        if !file_private_renames.is_empty() {
            syntra_frontend::rewrite_items_with_renames(&mut own_file_items, &file_private_renames);
        }

        sub_unit_files.push((target_uri, src, own_file_items));
        let mut combined_priv = sub_priv_names;
        combined_priv.extend(file_private_names);
        (sub_unit_files, combined_priv)
    }

    #[allow(clippy::too_many_arguments)]
    fn load_import_recursive(
        &self,
        import_decl: &syntra_syntax::ast::ImportDecl,
        importer_file: &std::path::Path,
        importer_is_active_doc: bool,
        root_import_span: syntra_diagnostics::Span,
        origin_dir: &std::path::Path,
        base_dir: &std::path::Path,
        workspace_root: Option<&std::path::Path>,
        root_manifest_dir: Option<&std::path::Path>,
        package_roots: &[(String, std::path::PathBuf)],
        stdlib_dirs: &[std::path::PathBuf],
        allowed_roots: &[std::path::PathBuf],
        visited: &mut std::collections::HashSet<(std::path::PathBuf, String)>,
        priv_counter: &mut u64,
        count: &mut usize,
        loaded: &mut Vec<(String, String, syntra_syntax::ast::Program)>,
        import_errors: &mut Vec<syntra_diagnostics::Diagnostic>,
    ) {
        if *count >= 512 {
            return;
        }
        let imp_path = import_decl.path.as_str();
        let Some(resolved_path) = Self::resolve_lsp_import_path(
            imp_path,
            origin_dir,
            base_dir,
            workspace_root,
            package_roots,
            stdlib_dirs,
        ) else {
            if importer_is_active_doc {
                import_errors.push(syntra_diagnostics::Diagnostic::error(
                    "LANG-023",
                    format!(
                        "Cannot resolve import '{imp_path}' — check the module path or Package.syn and run 'syn install'"
                    ),
                    import_decl.span,
                ));
            }
            return;
        };
        let Ok(canonical) = resolved_path.canonicalize() else {
            return;
        };
        if !allowed_roots.iter().any(|r| canonical.starts_with(r)) {
            return;
        }
        let is_wildcard = matches!(import_decl.kind, syntra_syntax::ast::ImportKind::Wildcard);
        let cache_key = (
            canonical.clone(),
            Self::lsp_import_cache_key(&import_decl.kind),
        );
        if visited.contains(&cache_key) {
            return;
        }
        if !is_wildcard {
            visited.insert(cache_key);
        }

        let importer_pkg = Self::lsp_package_root_for_file(
            importer_file,
            root_manifest_dir,
            package_roots,
            stdlib_dirs,
        );
        let imported_pkg = Self::lsp_package_root_for_file(
            &canonical,
            root_manifest_dir,
            package_roots,
            stdlib_dirs,
        );
        let is_cross_pkg = match (importer_pkg.as_deref(), imported_pkg.as_deref()) {
            (Some(a), Some(b)) => a != b,
            (None, Some(_)) | (Some(_), None) => true,
            (None, None) => false,
        };

        let effective_span = if importer_is_active_doc {
            import_decl.span
        } else {
            root_import_span
        };

        let mut unit_visited = std::collections::HashSet::new();
        let (unit_files, file_private_names) = self.load_lsp_package_unit(
            &canonical,
            imported_pkg.as_deref(),
            is_wildcard,
            effective_span,
            base_dir,
            workspace_root,
            root_manifest_dir,
            package_roots,
            stdlib_dirs,
            allowed_roots,
            &mut unit_visited,
            visited,
            priv_counter,
            count,
            loaded,
            import_errors,
        );

        let mut visible_names = std::collections::HashSet::new();
        let mut pkg_hidden_names = std::collections::HashSet::new();
        let mut renames: HashMap<String, String> = HashMap::new();
        *priv_counter += 1;
        let pkg_scope_id = *priv_counter;

        for (_, _, file_items) in &unit_files {
            for item in file_items {
                if let Some((name, vis)) = syntra_frontend::item_name_and_visibility(item) {
                    if name.starts_with("__priv_") {
                        continue;
                    }
                    if is_cross_pkg && vis != syntra_syntax::ast::Visibility::Public {
                        pkg_hidden_names.insert(name.to_string());
                        renames.insert(name.to_string(), format!("__priv_p{pkg_scope_id}_{name}"));
                    } else {
                        visible_names.insert(name.to_string());
                    }
                }
            }
        }

        match &import_decl.kind {
            syntra_syntax::ast::ImportKind::Wildcard => {
                let clean_path = imp_path.strip_suffix(".syn").unwrap_or(imp_path);
                let mod_part = clean_path.rsplit('/').next().unwrap_or(clean_path);
                let raw_module_name = mod_part.rsplit('.').next().unwrap_or(mod_part);
                let module_name = raw_module_name.replace('-', "_");
                let already_has_matching_ns = unit_files.iter().any(|(_, _, items)| {
                    items.iter().any(|item| {
                        matches!(
                            item,
                            syntra_syntax::ast::Item::Namespace(ns)
                                if ns.name.eq_ignore_ascii_case(&module_name)
                        )
                    })
                });
                for (file_uri, file_src, mut file_items) in unit_files {
                    if !renames.is_empty() {
                        syntra_frontend::rewrite_items_with_renames(&mut file_items, &renames);
                    }
                    let final_items = if already_has_matching_ns {
                        file_items
                    } else {
                        syntra_frontend::wrap_imported_module_items(
                            imp_path,
                            file_items,
                            syntra_diagnostics::Span::default(),
                        )
                    };
                    if !final_items.is_empty() {
                        loaded.push((
                            file_uri,
                            file_src,
                            syntra_syntax::ast::Program {
                                items: final_items,
                                source_files: Vec::new(),
                            },
                        ));
                    }
                }
            }
            syntra_syntax::ast::ImportKind::Aliased(alias) => {
                for name in &visible_names {
                    renames.insert(name.clone(), format!("{alias}_{name}"));
                }
                for (file_uri, file_src, mut file_items) in unit_files {
                    if !renames.is_empty() {
                        syntra_frontend::rewrite_items_with_renames(&mut file_items, &renames);
                    }
                    if !file_items.is_empty() {
                        loaded.push((
                            file_uri,
                            file_src,
                            syntra_syntax::ast::Program {
                                items: file_items,
                                source_files: Vec::new(),
                            },
                        ));
                    }
                }
            }
            syntra_syntax::ast::ImportKind::Selective(symbols) => {
                let mut selected_originals = std::collections::HashSet::new();
                for sym in symbols {
                    if file_private_names.contains(&sym.name) {
                        import_errors.push(syntra_diagnostics::Diagnostic::error(
                            "LANG-022",
                            format!(
                                "Cannot import private symbol '{}' from '{}'",
                                sym.name, imp_path
                            ),
                            sym.span,
                        ));
                        continue;
                    }
                    if pkg_hidden_names.contains(&sym.name) {
                        import_errors.push(syntra_diagnostics::Diagnostic::error(
                            "LANG-022",
                            format!(
                                "Cannot import package-private symbol '{}' from external package '{}' (mark it `public` to export it)",
                                sym.name, imp_path
                            ),
                            sym.span,
                        ));
                        continue;
                    }
                    if !visible_names.contains(&sym.name) {
                        import_errors.push(syntra_diagnostics::Diagnostic::error(
                            "LANG-024",
                            format!("Symbol '{}' not found in '{}'", sym.name, imp_path),
                            sym.span,
                        ));
                        continue;
                    }
                    selected_originals.insert(sym.name.clone());
                    if let Some(ref local_alias) = sym.alias {
                        renames.insert(sym.name.clone(), local_alias.clone());
                    }
                }
                for name in &visible_names {
                    if !selected_originals.contains(name) {
                        renames.insert(name.clone(), format!("__priv_s{pkg_scope_id}_{name}"));
                    }
                }
                for (file_uri, file_src, mut file_items) in unit_files {
                    if !renames.is_empty() {
                        syntra_frontend::rewrite_items_with_renames(&mut file_items, &renames);
                    }
                    if !file_items.is_empty() {
                        loaded.push((
                            file_uri,
                            file_src,
                            syntra_syntax::ast::Program {
                                items: file_items,
                                source_files: Vec::new(),
                            },
                        ));
                    }
                }
            }
        }
    }

    #[allow(clippy::type_complexity)]
    fn load_imported_programs_from_imports(
        &self,
        uri: &str,
        imports: Vec<syntra_syntax::ast::ImportDecl>,
    ) -> (LoadedProgramList, Vec<syntra_diagnostics::Diagnostic>) {
        let import_keys: Vec<(String, String)> = imports
            .iter()
            .map(|imp| (imp.path.clone(), Self::lsp_import_cache_key(&imp.kind)))
            .collect();

        let bundle_key: ImportBundleKey = (uri.to_string(), import_keys);

        // Fast-path: return Arc-shared import bundle when imports, manifest, and all
        // contributing files are unchanged (0 AST clones, 0 disk reads, 0 rewrites).
        {
            let cache = self.import_bundle_cache.borrow();
            if let Some(bundle) = cache.get(&bundle_key) {
                if bundle.import_errors.is_empty() {
                    let manifest_ok = match &bundle.manifest_stamp {
                        None => true,
                        Some((mp, stamp)) => &Self::disk_stamp(mp) == stamp,
                    };
                    let files_ok = manifest_ok
                        && bundle.file_stamps.iter().all(|(p, open_h, disk_s)| {
                            let cur_open = self.open_doc_hash(p);
                            if cur_open != *open_h {
                                return false;
                            }
                            if cur_open.is_some() {
                                true
                            } else {
                                &Self::disk_stamp(p) == disk_s
                            }
                        });
                    if files_ok {
                        return (std::sync::Arc::clone(&bundle.loaded), Vec::new());
                    }
                }
            }
        }

        let mut loaded = Vec::new();
        let mut import_errors = Vec::new();
        let mut visited: std::collections::HashSet<(std::path::PathBuf, String)> =
            std::collections::HashSet::new();
        let Some(doc_path) = uri_to_path(uri) else {
            return (std::sync::Arc::new(loaded), import_errors);
        };
        let canon_doc = doc_path.canonicalize().unwrap_or_else(|_| doc_path.clone());
        visited.insert((canon_doc.clone(), String::new()));
        let base_dir = doc_path
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(|| std::path::PathBuf::from("."));

        let (workspace_root, stdlib_dirs) = Self::discover_stdlib_dirs(Some(base_dir.as_path()));
        let manifest_path_opt = crate::package::load_readonly_package_manifest(&doc_path)
            .ok()
            .flatten()
            .map(|(mp, _)| mp);
        let root_manifest_dir = manifest_path_opt
            .as_deref()
            .and_then(|mp| mp.parent().map(std::path::Path::to_path_buf));
        let package_roots =
            Self::discover_workspace_package_roots(&doc_path, workspace_root.as_deref());

        let mut allowed_roots: Vec<std::path::PathBuf> = Vec::new();
        allowed_roots.push(base_dir.canonicalize().unwrap_or_else(|_| base_dir.clone()));
        if let Some(ref ws) = workspace_root {
            if let Ok(c) = ws.canonicalize() {
                allowed_roots.push(c);
            }
        }
        if let Some(ref rm) = root_manifest_dir {
            if let Ok(c) = rm.canonicalize() {
                if !allowed_roots.contains(&c) {
                    allowed_roots.push(c);
                }
            }
        }
        for sd in &stdlib_dirs {
            if let Ok(c) = sd.canonicalize() {
                allowed_roots.push(c);
            }
        }
        for (_, pr) in &package_roots {
            if let Ok(c) = pr.canonicalize() {
                if !allowed_roots.contains(&c) {
                    allowed_roots.push(c);
                }
            }
        }

        let mut priv_counter = 0u64;
        let mut count = 0usize;
        for imp_decl in imports {
            self.load_import_recursive(
                &imp_decl,
                &canon_doc,
                true,
                imp_decl.span,
                &base_dir,
                &base_dir,
                workspace_root.as_deref(),
                root_manifest_dir.as_deref(),
                &package_roots,
                &stdlib_dirs,
                &allowed_roots,
                &mut visited,
                &mut priv_counter,
                &mut count,
                &mut loaded,
                &mut import_errors,
            );
        }

        let loaded_arc = std::sync::Arc::new(loaded);
        if import_errors.is_empty() {
            let mut seen_paths = std::collections::HashSet::new();
            let mut file_stamps = Vec::new();
            for (f_uri, _, _) in loaded_arc.iter() {
                if let Some(p) = uri_to_path(f_uri) {
                    let canon = p.canonicalize().unwrap_or(p);
                    if seen_paths.insert(canon.clone()) {
                        let open_h = self.open_doc_hash(&canon);
                        let disk_s = Self::disk_stamp(&canon);
                        file_stamps.push((canon, open_h, disk_s));
                    }
                }
            }
            for (p, _) in &visited {
                if p != &canon_doc && seen_paths.insert(p.clone()) {
                    let open_h = self.open_doc_hash(p);
                    let disk_s = Self::disk_stamp(p);
                    file_stamps.push((p.clone(), open_h, disk_s));
                }
            }
            let manifest_stamp = manifest_path_opt.map(|mp| {
                let s = Self::disk_stamp(&mp);
                (mp, s)
            });
            let mut cache = self.import_bundle_cache.borrow_mut();
            if cache.len() >= 64 && !cache.contains_key(&bundle_key) {
                cache.clear();
            }
            cache.insert(
                bundle_key,
                CachedImportBundle {
                    file_stamps,
                    manifest_stamp,
                    loaded: std::sync::Arc::clone(&loaded_arc),
                    import_errors: Vec::new(),
                },
            );
        }

        (loaded_arc, import_errors)
    }

    fn load_unimported_stdlib_catalog(
        &self,
        uri: Option<&str>,
        already_imported_specs: &std::collections::HashSet<String>,
    ) -> Vec<(String, syntra_syntax::ast::Program)> {
        const USER_STDLIB_MODULES: &[&str] = &[
            "web",
            "http",
            "sqlite",
            "postgres",
            "json",
            "crypto",
            "email",
            "regex",
            "cli",
            "datetime",
            "compress",
            "file",
            "io",
            "map",
            "net",
            "event_loop",
            "system",
            "concurrency",
            "string_builder",
        ];
        let base_dir = uri
            .and_then(uri_to_path)
            .and_then(|p| p.parent().map(std::path::Path::to_path_buf));
        let (_, stdlib_dirs) = Self::discover_stdlib_dirs(base_dir.as_deref());
        let mut catalog = Vec::new();
        for &module_name in USER_STDLIB_MODULES {
            if already_imported_specs.contains(module_name)
                || already_imported_specs.contains(&format!("{module_name}.syn"))
                || already_imported_specs.contains(&format!("std/{module_name}"))
                || already_imported_specs.contains(&format!("std/{module_name}.syn"))
            {
                continue;
            }
            let file_name = format!("{module_name}.syn");
            let found = stdlib_dirs
                .iter()
                .map(|sd| sd.join(&file_name))
                .find(|p| p.is_file());
            let Some(path) = found else {
                continue;
            };
            let canon = path.canonicalize().unwrap_or(path);
            if let Ok((_, prog)) = self.parse_cached_file(&canon) {
                catalog.push((module_name.to_string(), prog));
            }
        }
        catalog
    }

    fn resolve_document_context(
        &self,
        uri: Option<&str>,
        text: &str,
        offset: usize,
    ) -> DocumentContext {
        let recovered = parse_with_recovery(text, offset);
        let prog_opt = recovered
            .clone()
            .or_else(|| uri.and_then(|u| self.last_good_programs.get(u)).cloned());

        let mut import_decls: Vec<syntra_syntax::ast::ImportDecl> = Vec::new();
        let mut import_keys: std::collections::HashSet<(String, String)> =
            std::collections::HashSet::new();
        let mut import_set: std::collections::HashSet<String> = std::collections::HashSet::new();
        if let Some(ref p) = prog_opt {
            for item in &p.items {
                if let syntra_syntax::ast::Item::Import(imp) = item {
                    let key = (imp.path.clone(), Self::lsp_import_cache_key(&imp.kind));
                    if import_keys.insert(key) {
                        import_set.insert(imp.path.clone());
                        import_decls.push(imp.clone());
                    }
                }
            }
        }
        for raw_imp in extract_import_decls_from_text(text) {
            let key = (
                raw_imp.path.clone(),
                Self::lsp_import_cache_key(&raw_imp.kind),
            );
            if import_keys.insert(key) {
                import_set.insert(raw_imp.path.clone());
                import_decls.push(raw_imp);
            }
        }

        let current = prog_opt.as_ref().map(|p| {
            (
                uri.unwrap_or_default().to_string(),
                text.to_string(),
                p.clone(),
            )
        });
        let imported = if let Some(u) = uri {
            let (imp_arc, _) = self.load_imported_programs_from_imports(u, import_decls);
            for (imp_uri, _, _) in imp_arc.iter() {
                if let Some(path) = uri_to_path(imp_uri) {
                    if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                        import_set.insert(stem.to_string());
                    }
                }
            }
            imp_arc
        } else {
            std::sync::Arc::new(Vec::new())
        };

        let mut all_progs: Vec<&syntra_syntax::ast::Program> =
            Vec::with_capacity(imported.len() + 1);
        if let Some((_, _, ref p)) = current {
            all_progs.push(p);
        }
        for (_, _, p) in imported.iter() {
            all_progs.push(p);
        }

        let (mut enclosing_class, mut locals) = prog_opt.as_ref().map_or_else(
            || (None, Vec::new()),
            |p| collect_scope_at_offset(p, offset, &all_progs),
        );

        // Merge lightweight lexical bindings when AST recovery dropped the cursor's
        // enclosing declaration or fell back to a stale cached AST.
        let (lex_class, lex_locals) = scan_lexical_locals_before(text, offset);
        if enclosing_class.is_none() {
            enclosing_class = lex_class;
        }
        let existing_names: std::collections::HashSet<String> =
            locals.iter().map(|b| b.name.clone()).collect();
        for b in lex_locals {
            if !existing_names.contains(&b.name) {
                locals.push(b);
            }
        }

        DocumentContext {
            current,
            imported,
            enclosing_class,
            locals,
            import_set,
        }
    }

    fn store_document(&mut self, uri: String, text: String) {
        const MAX_OPEN_DOCS: usize = 256;
        const MAX_TOTAL_DOC_BYTES: usize = 32 * 1024 * 1024;
        if text.len() > MAX_TOTAL_DOC_BYTES {
            return;
        }
        if let Ok(prog) = syntra_syntax::parse(&text) {
            self.last_good_programs.insert(uri.clone(), prog);
        }
        self.documents.insert(uri.clone(), text);
        while self.documents.len() > MAX_OPEN_DOCS
            || self.documents.values().map(String::len).sum::<usize>() > MAX_TOTAL_DOC_BYTES
        {
            if let Some(evict_key) = self.documents.keys().find(|k| *k != &uri).cloned() {
                self.documents.remove(&evict_key);
                self.last_good_programs.remove(&evict_key);
            } else {
                break;
            }
        }
    }

    fn publish_diagnostics(&self, uri: &str, text: &str) -> Option<JsonValue> {
        let mut diag_items = Vec::new();
        // Strictly read-only manifest lookup: never triggers lockfile tree hashing or `git clone`.
        let strict_domains = uri_to_path(uri)
            .and_then(|path| crate::package::load_readonly_package_manifest(&path).ok())
            .flatten()
            .is_some_and(|(_, manifest)| manifest.strict_memory_domains());

        match syntra_syntax::parse(text) {
            Ok(program) => {
                let (imported, import_diags) = self.load_imported_programs(uri, &program);
                for d in import_diags {
                    diag_items.push(self.create_diagnostic(
                        text,
                        &d.message,
                        Some(d.code),
                        d.span.start,
                        d.span.end,
                        1,
                    ));
                }
                let mut merged_items = Vec::new();
                for (_, _, sub_prog) in imported.iter() {
                    for item in &sub_prog.items {
                        if !matches!(item, syntra_syntax::ast::Item::Import(_)) {
                            merged_items.push(item.clone());
                        }
                    }
                }
                let imported_count = merged_items.len();
                merged_items.extend(program.items.clone());
                let merged_program = syntra_syntax::ast::Program {
                    items: merged_items,
                    source_files: Vec::new(),
                };

                match syntra_frontend::check_with_domains(&merged_program, strict_domains) {
                    Ok(()) => {
                        if strict_domains {
                            if let Ok(sir_module) = syntra_sir::lower_and_verify(&merged_program) {
                                if let Err(escape_errors) =
                                    syntra_analysis::EscapeAnalyzer::verify_strict_domains(
                                        &sir_module,
                                    )
                                {
                                    for msg in escape_errors {
                                        diag_items.push(self.create_diagnostic(
                                            text,
                                            &msg,
                                            Some("MEM-STRICT"),
                                            0,
                                            1,
                                            1,
                                        ));
                                    }
                                }
                            }
                        }
                    }
                    Err(type_diags) => {
                        // Isolate diagnostics that originate inside imported modules so they are never
                        // misattributed to unrelated byte spans in the active document.
                        let mut imported_diag_keys: std::collections::HashSet<(
                            String,
                            usize,
                            usize,
                        )> = std::collections::HashSet::new();
                        if imported_count > 0 {
                            let imported_only = syntra_syntax::ast::Program {
                                items: merged_program.items[..imported_count].to_vec(),
                                source_files: Vec::new(),
                            };
                            if let Err(imp_diags) =
                                syntra_frontend::check_with_domains(&imported_only, strict_domains)
                            {
                                for id in imp_diags {
                                    imported_diag_keys.insert((
                                        id.message.clone(),
                                        id.span.start,
                                        id.span.end,
                                    ));
                                }
                            }
                        }
                        let first_import_span = program.items.iter().find_map(|item| {
                            if let syntra_syntax::ast::Item::Import(imp) = item {
                                Some(imp.span)
                            } else {
                                None
                            }
                        });
                        let mut reported_import_err = false;
                        for d in type_diags {
                            let is_from_import = imported_count > 0
                                && (d.span.end > text.len()
                                    || imported_diag_keys.contains(&(
                                        d.message.clone(),
                                        d.span.start,
                                        d.span.end,
                                    )));
                            if is_from_import {
                                if !reported_import_err {
                                    if let Some(imp_span) = first_import_span {
                                        let clean_msg = sanitize_internal_mangled_names(&d.message);
                                        diag_items.push(self.create_diagnostic(
                                            text,
                                            &format!("Error in imported module: {clean_msg}"),
                                            Some(d.code),
                                            imp_span.start,
                                            imp_span.end,
                                            1,
                                        ));
                                        reported_import_err = true;
                                    }
                                }
                                continue;
                            }
                            let clean_msg = sanitize_internal_mangled_names(&d.message);
                            diag_items.push(self.create_diagnostic(
                                text,
                                &clean_msg,
                                Some(d.code),
                                d.span.start,
                                d.span.end,
                                1,
                            ));
                        }
                    }
                }
            }
            Err(parse_diags) => {
                for d in parse_diags {
                    diag_items.push(self.create_diagnostic(
                        text,
                        &d.message,
                        Some(d.code),
                        d.span.start,
                        d.span.end,
                        1,
                    ));
                }
            }
        }

        let mut params = HashMap::new();
        params.insert("uri".to_string(), JsonValue::String(uri.to_string()));
        params.insert("diagnostics".to_string(), JsonValue::Array(diag_items));

        let mut notif = HashMap::new();
        notif.insert("jsonrpc".to_string(), JsonValue::String("2.0".to_string()));
        notif.insert(
            "method".to_string(),
            JsonValue::String("textDocument/publishDiagnostics".to_string()),
        );
        notif.insert("params".to_string(), JsonValue::Object(params));

        Some(JsonValue::Object(notif))
    }

    fn clear_diagnostics(&self, uri: &str) -> Option<JsonValue> {
        let mut params = HashMap::new();
        params.insert("uri".to_string(), JsonValue::String(uri.to_string()));
        params.insert("diagnostics".to_string(), JsonValue::Array(Vec::new()));

        let mut notif = HashMap::new();
        notif.insert("jsonrpc".to_string(), JsonValue::String("2.0".to_string()));
        notif.insert(
            "method".to_string(),
            JsonValue::String("textDocument/publishDiagnostics".to_string()),
        );
        notif.insert("params".to_string(), JsonValue::Object(params));

        Some(JsonValue::Object(notif))
    }

    fn create_diagnostic(
        &self,
        text: &str,
        msg: &str,
        code: Option<&str>,
        start_byte: usize,
        end_byte: usize,
        severity: i64,
    ) -> JsonValue {
        let clamped_start = start_byte.min(text.len());
        let clamped_end = end_byte
            .max(clamped_start.saturating_add(1))
            .min(text.len());
        let (s_line, s_col) = offset_to_position(text, clamped_start);
        let (e_line, e_col) = offset_to_position(text, clamped_end);

        let mut diag = HashMap::new();
        diag.insert(
            "range".to_string(),
            make_range(s_line, s_col, e_line, e_col),
        );
        diag.insert("severity".to_string(), JsonValue::Number(severity as f64));
        if let Some(c) = code {
            if !c.is_empty() {
                diag.insert("code".to_string(), JsonValue::String(c.to_string()));
            }
        }
        diag.insert("message".to_string(), JsonValue::String(msg.to_string()));
        diag.insert(
            "source".to_string(),
            JsonValue::String("syntra".to_string()),
        );

        JsonValue::Object(diag)
    }

    fn compute_hover(&self, uri: &str, text: &str, line: u32, col: u32) -> Option<String> {
        let offset = position_to_offset(text, line, col);
        let (word_start, _word_end, word) = extract_word_span_at(text, offset)?;

        let doc_ctx = self.resolve_document_context(Some(uri), text, offset);
        let all_progs = doc_ctx.all_progs();
        let enclosing_class = doc_ctx.enclosing_class.as_deref();
        let locals = &doc_ctx.locals;

        // Check if preceded by '.' (member access hover: hero.health, this.score, ctx.json, items[i].toJson, obj!.field)
        if let Some(chain) = extract_dot_chain_before(text, word_start) {
            if let Some(resolved) = resolve_chain_type(&chain, enclosing_class, locals, &all_progs)
            {
                if let Some(doc) = find_member_hover(&all_progs, &resolved.type_name, word) {
                    return Some(doc);
                }
            }
        }

        if word == "this" {
            if let Some(cls_name) = enclosing_class {
                return Some(format!(
                    "```syntra\n(this) {cls_name}\n```\nCurrent instance of class `{cls_name}`."
                ));
            }
        }

        if let Some(local) = locals.iter().rev().find(|b| b.name == word) {
            let ty_display = format_binding_type(
                &local.type_name,
                &local.generic_args,
                local.is_array,
                local.is_nullable,
            );
            if local.is_const {
                return Some(format!("```syntra\nconst {ty_display} {}\n```", local.name));
            }
            if local.is_param {
                return Some(format!(
                    "```syntra\n(parameter) {ty_display} {}\n```",
                    local.name
                ));
            }
            return Some(format!(
                "```syntra\n(local) {ty_display} {}\n```",
                local.name
            ));
        }

        // Check if hovering an import alias (`import "pkg" as alias;`)
        if let Some((_, _, cur_prog)) = doc_ctx.current.as_ref() {
            for item in &cur_prog.items {
                if let syntra_syntax::ast::Item::Import(imp) = item {
                    if let syntra_syntax::ast::ImportKind::Aliased(ref alias) = imp.kind {
                        if alias == word {
                            return Some(format!(
                                "```syntra\nimport \"{}\" as {alias}\n```\nAliased module namespace for `{}`.",
                                imp.path, imp.path
                            ));
                        }
                    }
                }
            }
        }

        // 1. Built-in global functions, keywords & core types
        match word {
            "println" => return Some("```syntra\nfunc println(any value): void\n```\nPrints a value to standard output followed by a newline.".to_string()),
            "print" => return Some("```syntra\nfunc print(any value): void\n```\nPrints a value to standard output without a trailing newline.".to_string()),
            "readln" => return Some("```syntra\nfunc readln(): string\n```\nReads a single line from standard input.".to_string()),
            "abs" => return Some("```syntra\nfunc abs(int | float x): int | float\n```\nReturns the absolute value of a numeric argument.".to_string()),
            "Task" => return Some("```syntra\nclass Task\n```\nSyntra Task concurrency primitive (`Task.spawn`, `Task.sleep`, `join()`).".to_string()),
            "Channel" => return Some("```syntra\nclass Channel<T>\n```\nSyntra thread-safe synchronization channel (`send`, `recv`, `trySend`, `tryRecv`, `Channel.select`, `close`, `len`).".to_string()),
            "ThreadPool" => return Some("```syntra\nclass ThreadPool\n```\nSyntra thread pool task executor (`new ThreadPool(workers)`, `submit(fn, arg)`, `trySubmit(fn, arg)`, `shutdown()`, `workers()`).".to_string()),
            "Mutex" => return Some("```syntra\nclass Mutex\n```\nGC-safe mutual exclusion lock (`new Mutex()`, `lock()`, `unlock()`, `tryLock()`).".to_string()),
            "AtomicInt" => return Some("```syntra\nclass AtomicInt\n```\nLock-free 64-bit atomic integer (`new AtomicInt(initial)`, `load()`, `store(v)`, `fetchAdd(d)`, `fetchSub(d)`, `compareExchange(expected, desired)`).".to_string()),
            "Crypto" => return Some("```syntra\nnamespace Crypto\n```\nConstant-time native cryptography (`sha256`, `sha512`, `hmacSha256`, `hmacSha512`, `pbkdf2Sha256`, `hkdfSha256`, `constantTimeEquals`, `aeadEncrypt`/`Decrypt`, `aesGcmEncrypt`/`Decrypt`, `ed25519Keypair`/`Sign`/`Verify`, `randomBytes`).".to_string()),
            "Dir" => return Some("```syntra\nnamespace Dir\n```\nDirectory operations (`Dir.exists`, `Dir.create`, `Dir.list`, `Dir.remove`).".to_string()),
            "Signal" => return Some("```syntra\nnamespace Signal\n```\nAsync-signal-safe OS shutdown signal handling (`Signal.trapShutdown`, `Signal.shouldShutdown`, `Signal.reset`).".to_string()),
            "TcpListener" => return Some("```syntra\nclass TcpListener\n```\nIPv4/IPv6 TCP & TLS server socket (`bind`, `bindTls`, `listen`, `listenTls`, `accept`, `acceptRaw`, `setNonBlocking`, `tryAccept`, `port`, `close`).".to_string()),
            "TcpStream" => return Some("```syntra\nclass TcpStream\n```\nTCP/TLS/WebSocket client & peer socket (`connect`, `connectTls`, `startTls`, `startTlsWithCa`, `acceptTls`, `setNonBlocking`, `tryReadBytes`, `tryWriteBytes`, `tryWrite`, `startAcceptTls`, `stepTlsHandshake`, `tlsPendingInterest`, `setReadTimeout`, `setWriteTimeout`, `peerAddr`, `localAddr`, `lastReadTimedOut`, `read`, `readBytes`, `write`, `writeBytes`, `readWsFrame`, `writeWsFrame`, `close`).".to_string()),
            "IoPoller" => return Some("```syntra\nclass IoPoller\n```\nCross-platform OS event-loop multiplexer (`kqueue` on macOS, `epoll` on Linux, `iocp` on Windows) with `backend()`, `registerListener`, `registerStream`, `modifyStream`, `deregisterListener`, `deregisterStream`, `poll(maxEvents, timeoutMs)`, `wake()`, and `close()`.".to_string()),
            "Map" => return Some("```syntra\nclass Map<K, V>\n```\nSyntra high-performance hash map collection (`set`, `get`, `has`, `delete`, `remove`, `len`, `keys`, `values`, `clear`).".to_string()),
            "File" => return Some("```syntra\nclass File\n```\nSyntra File I/O subsystem (`readText`, `writeText`, `appendText`, `readBytes`, `writeBytes`, `exists`, `isFile`, `isDir`, `delete`, `size`, `modifiedMs`, `readLines`, `canonicalPath`).".to_string()),
            "System" => return Some("```syntra\nnamespace System\n```\nSyntra operating system interface (`println`, `print`, `args`, `exit`, `getEnv`, `timeMs`, `monotonicMs`, `arch`, `secureRandomBytes`).".to_string()),
            "Math" => return Some("```syntra\nnamespace Math\n```\nSyntra standard mathematical utilities (`min`, `max`, `abs`, `clamp`, `pow`, `sqrt`).".to_string()),
            "Json" => return Some("```syntra\nnamespace Json\n```\nSyntra RFC 8259 JSON serialization engine (`Json.parse`, `Json.parseObject`, `Json.parseArray`, `Json.parseValue`, `Json.stringify`).".to_string()),
            "Error" => return Some("```syntra\nclass Error\n```\nBuilt-in base exception class (always in scope). Fields: `name`, `message`, `code`, `stack`, `frames: StackFrame[]`, `cause: Error`. Methods: `withCode(code)`, `withCause(cause)`, `hasCause()`, `toString()`, static `Error.wrap(message, cause)`.".to_string()),
            "StackFrame" => return Some("```syntra\nclass StackFrame\n```\nStructured stack frame captured on every thrown `Error` (`function: string`, `file: string`, `line: int`, `column: int`, `toString(): string`).".to_string()),
            "NullReferenceError" => return Some("```syntra\nclass NullReferenceError extends Error\n```\nBuilt-in exception thrown on null object or handle dereference.".to_string()),
            "IndexOutOfBoundsError" => return Some("```syntra\nclass IndexOutOfBoundsError extends Error\n```\nBuilt-in exception thrown when an array, string, or positional index is out of bounds.".to_string()),
            "DivisionByZeroError" => return Some("```syntra\nclass DivisionByZeroError extends Error\n```\nBuilt-in exception thrown on integer division or modulo by zero.".to_string()),
            "ValueError" => return Some("```syntra\nclass ValueError extends Error\n```\nBuilt-in exception thrown for invalid arguments, parsing failures, or domain constraints.".to_string()),
            "IoError" => return Some("```syntra\nclass IoError extends Error\n```\nBuilt-in exception thrown for filesystem read, write, open, or directory failures.".to_string()),
            "NetworkError" => return Some("```syntra\nclass NetworkError extends Error\n```\nBuilt-in exception thrown for TCP, TLS, HTTP, WebSocket, or SMTP transport failures.".to_string()),
            "TimeoutError" => return Some("```syntra\nclass TimeoutError extends Error\n```\nBuilt-in exception thrown when an I/O, network, or pool operation times out.".to_string()),
            "DatabaseError" => return Some("```syntra\nclass DatabaseError extends Error\n```\nBuilt-in exception thrown for SQLite, PostgreSQL, or MySQL driver and query failures.".to_string()),
            "CliArgs" => return Some("```syntra\nclass CliArgs (stdlib/cli.syn)\n```\nTyped CLI flag, option, and positional argument parser (`CliArgs.parse(argv)`).".to_string()),
            "DateTime" => return Some("```syntra\nclass DateTime (stdlib/datetime.syn)\n```\nUTC calendar, ISO-8601 parsing/formatting, and duration arithmetic.".to_string()),
            "Regex" => return Some("```syntra\nclass Regex (stdlib/regex.syn)\n```\nLinear-time Thompson-NFA regular expression matcher (ReDoS-immune).".to_string()),
            "Crc32" | "Adler32" | "LzCodec" => return Some(format!("```syntra\nclass {word} (stdlib/compress.syn)\n```\nPure-Syntra checksum and bounded SLZ1 stream compression codec.")),
            "Sqlite" | "SqliteDb" | "SqliteStmt" => return Some(format!("```syntra\nclass {word} (std/sqlite.syn)\n```\nProduction native SQLite3 driver with parameterized prepared statements, WAL mode, and ACID transactions.")),
            "PgClient" | "PgPool" | "PgResult" => return Some(format!("```syntra\nclass {word} (std/postgres.syn)\n```\nPure-Syntra PostgreSQL v3.0 wire driver with TLS, SCRAM-SHA-256 authentication, Extended Query binding, and connection pooling.")),
            "int" | "float" | "bool" | "string" | "void" => {
                return Some(format!("```syntra\nprimitive type {word}\n```"));
            }
            "fn" | "func" => return Some("```syntra\nfunc name(Type arg): ReturnType\n```\nDeclares a top-level or member function.".to_string()),
            "class" => return Some("```syntra\nclass Name { ... }\n```\nDeclares an object-oriented class.".to_string()),
            "interface" => return Some("```syntra\ninterface Name { ... }\n```\nDeclares a structural/nominal interface contract.".to_string()),
            _ => {}
        }

        // 2. Program symbols from AST (current file + imported modules)
        for p in &all_progs {
            if let Some(doc) = Self::find_hover_in_program(p, word) {
                return Some(doc);
            }
        }

        None
    }

    fn find_hover_in_program(prog: &syntra_syntax::ast::Program, word: &str) -> Option<String> {
        Self::find_hover_in_items(&prog.items, word)
    }

    fn find_hover_in_items(items: &[syntra_syntax::ast::Item], word: &str) -> Option<String> {
        for item in items {
            match item {
                syntra_syntax::ast::Item::Function(f) => {
                    if f.name == word {
                        let params_str = f
                            .params
                            .iter()
                            .map(|p| format!("{} {}", format_type_ref(&p.ty), p.name))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let ret_str = f
                            .return_type
                            .as_ref()
                            .map_or_else(|| "void".to_string(), format_type_ref);
                        let doc_str = f
                            .doc
                            .as_ref()
                            .map(|d| format!("\n\n{d}"))
                            .unwrap_or_default();
                        let async_kw = if f.is_async { "async " } else { "" };
                        return Some(format!(
                            "```syntra\n{async_kw}func {}({}): {}\n```{doc_str}",
                            f.name, params_str, ret_str
                        ));
                    }
                    for p in &f.params {
                        if p.name == word {
                            return Some(format!(
                                "```syntra\n(parameter) {} {}\n```",
                                format_type_ref(&p.ty),
                                p.name
                            ));
                        }
                    }
                }
                syntra_syntax::ast::Item::Class(cls) => {
                    if cls.name == word {
                        let doc_str = cls
                            .doc
                            .as_ref()
                            .map(|d| format!("\n\n{d}"))
                            .unwrap_or_default();
                        return Some(format!("```syntra\nclass {}\n```{doc_str}", cls.name));
                    }
                    for m in &cls.members {
                        match m {
                            syntra_syntax::ast::ClassMember::Method(method)
                                if method.func.name == word =>
                            {
                                let params_str = method
                                    .func
                                    .params
                                    .iter()
                                    .map(|p| format!("{} {}", format_type_ref(&p.ty), p.name))
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                let ret_str = method
                                    .func
                                    .return_type
                                    .as_ref()
                                    .map_or_else(|| "void".to_string(), format_type_ref);
                                let prefix = if method.is_static {
                                    "static func"
                                } else {
                                    "func"
                                };
                                let doc_str = method
                                    .func
                                    .doc
                                    .as_ref()
                                    .map(|d| format!("\n\n{d}"))
                                    .unwrap_or_default();
                                return Some(format!(
                                    "```syntra\n{prefix} {}.{}({}): {}\n```{doc_str}",
                                    cls.name, method.func.name, params_str, ret_str
                                ));
                            }
                            syntra_syntax::ast::ClassMember::Field(field) if field.name == word => {
                                let vis = if field.is_public { "public" } else { "private" };
                                let doc_str = field
                                    .doc
                                    .as_ref()
                                    .map(|d| format!("\n\n{d}"))
                                    .unwrap_or_default();
                                return Some(format!(
                                    "```syntra\n(field) {vis} {} {}.{}\n```{doc_str}",
                                    format_type_ref(&field.ty),
                                    cls.name,
                                    field.name
                                ));
                            }
                            _ => {}
                        }
                    }
                }
                syntra_syntax::ast::Item::Interface(iface) if iface.name == word => {
                    let doc_str = iface
                        .doc
                        .as_ref()
                        .map(|d| format!("\n\n{d}"))
                        .unwrap_or_default();
                    return Some(format!("```syntra\ninterface {}\n```{doc_str}", iface.name));
                }
                syntra_syntax::ast::Item::Enum(en) => {
                    if en.name == word {
                        let gen = if en.generic_params.is_empty() {
                            String::new()
                        } else {
                            format!("<{}>", en.generic_params.join(", "))
                        };
                        let vars: Vec<String> = en
                            .variants
                            .iter()
                            .map(|v| {
                                if v.fields.is_empty() {
                                    format!("    {},", v.name)
                                } else {
                                    let fs: Vec<String> = v
                                        .fields
                                        .iter()
                                        .map(|f| format!("{} {}", format_type_ref(&f.ty), f.name))
                                        .collect();
                                    format!("    {}({}),", v.name, fs.join(", "))
                                }
                            })
                            .collect();
                        let doc_str = en
                            .doc
                            .as_ref()
                            .map(|d| format!("\n\n{d}"))
                            .unwrap_or_default();
                        return Some(format!(
                            "```syntra\nenum {}{gen} {{\n{}\n}}\n```{doc_str}",
                            en.name,
                            vars.join("\n")
                        ));
                    }
                    for v in &en.variants {
                        if v.name == word {
                            let payload = if v.fields.is_empty() {
                                String::new()
                            } else {
                                let fs: Vec<String> = v
                                    .fields
                                    .iter()
                                    .map(|f| format!("{} {}", format_type_ref(&f.ty), f.name))
                                    .collect();
                                format!("({})", fs.join(", "))
                            };
                            let doc_str = v
                                .doc
                                .as_ref()
                                .map(|d| format!("\n\n{d}"))
                                .unwrap_or_default();
                            return Some(format!(
                                "```syntra\n(enum variant) {}.{row}{payload}\n```{doc_str}",
                                en.name,
                                row = v.name
                            ));
                        }
                    }
                    for m in &en.methods {
                        if m.func.name == word {
                            let params_str = m
                                .func
                                .params
                                .iter()
                                .map(|p| format!("{} {}", format_type_ref(&p.ty), p.name))
                                .collect::<Vec<_>>()
                                .join(", ");
                            let ret_str = m
                                .func
                                .return_type
                                .as_ref()
                                .map_or_else(|| "void".to_string(), format_type_ref);
                            let doc_str = m
                                .func
                                .doc
                                .as_ref()
                                .map(|d| format!("\n\n{d}"))
                                .unwrap_or_default();
                            return Some(format!(
                                "```syntra\n(method) func {}.{}({params_str}): {ret_str}\n```{doc_str}",
                                en.name, m.func.name
                            ));
                        }
                    }
                }
                syntra_syntax::ast::Item::Namespace(ns) => {
                    if ns.name == word {
                        let doc_str = ns
                            .doc
                            .as_ref()
                            .map(|d| format!("\n\n{d}"))
                            .unwrap_or_default();
                        return Some(format!("```syntra\nnamespace {}\n```{doc_str}", ns.name));
                    }
                    if let Some(doc) = Self::find_hover_in_items(&ns.items, word) {
                        return Some(doc);
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn make_completion_item_full(
        label: &str,
        detail: &str,
        kind: i64,
        doc: Option<&str>,
        additional_edits: Option<Vec<JsonValue>>,
        sort_prefix: Option<&str>,
    ) -> JsonValue {
        let mut item = HashMap::new();
        item.insert("label".to_string(), JsonValue::String(label.to_string()));
        item.insert("detail".to_string(), JsonValue::String(detail.to_string()));
        item.insert("kind".to_string(), JsonValue::Number(kind as f64));
        if let Some(prefix) = sort_prefix {
            item.insert(
                "sortText".to_string(),
                JsonValue::String(format!("{prefix}_{label}")),
            );
        }
        if let Some(d) = doc {
            let trimmed = d.trim();
            if !trimmed.is_empty() {
                let mut doc_obj = HashMap::new();
                doc_obj.insert(
                    "kind".to_string(),
                    JsonValue::String("markdown".to_string()),
                );
                doc_obj.insert("value".to_string(), JsonValue::String(trimmed.to_string()));
                item.insert("documentation".to_string(), JsonValue::Object(doc_obj));
            }
        }
        if let Some(edits) = additional_edits {
            if !edits.is_empty() {
                item.insert("additionalTextEdits".to_string(), JsonValue::Array(edits));
            }
        }
        JsonValue::Object(item)
    }

    fn make_auto_import_edit(module_name: &str) -> Vec<JsonValue> {
        let mut edit = HashMap::new();
        edit.insert("range".to_string(), make_range(0, 0, 0, 0));
        edit.insert(
            "newText".to_string(),
            JsonValue::String(format!("import \"{module_name}\";\n")),
        );
        vec![JsonValue::Object(edit)]
    }

    fn compute_import_completions(&self, uri: Option<&str>, quoted: bool) -> Vec<JsonValue> {
        let mut results = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut push_mod = |name: &str, desc: &str| {
            if seen.insert(name.to_string()) {
                let insert_text = if quoted {
                    name.to_string()
                } else {
                    format!("\"{name}\";")
                };
                let mut item = HashMap::new();
                item.insert("label".to_string(), JsonValue::String(name.to_string()));
                item.insert("detail".to_string(), JsonValue::String(desc.to_string()));
                item.insert("kind".to_string(), JsonValue::Number(9.0));
                item.insert("insertText".to_string(), JsonValue::String(insert_text));
                results.push(JsonValue::Object(item));
            }
        };

        for (m, desc) in [
            ("web", "HTTP web framework, Router, App, Context, WebSocket, OpenAPI & Swagger"),
            ("http", "RFC 9110/9112 HTTP/1.1 server, client, request/response codec"),
            ("sqlite", "Native SQLite3 driver (SqliteDb, SqliteStmt, SqliteParam)"),
            ("postgres", "PostgreSQL v3.0 wire driver with TLS, SCRAM-SHA-256 & pooling"),
            ("json", "RFC 8259 JSON helpers (JsonHelper)"),
            ("crypto", "SHA-256/512, HMAC, PBKDF2, HKDF, AES-256-GCM, ChaCha20-Poly1305, Ed25519, Base64, Hex"),
            ("email", "RFC 5322 email builder, MIME parser, DKIM, SMTP & API transports"),
            ("regex", "Linear-time Thompson-NFA regular expression engine (Regex, RegexMatch)"),
            ("cli", "Typed command-line argument & flag parser (CliArgs, CliParser)"),
            ("datetime", "UTC calendar & ISO-8601 datetime library (DateTime)"),
            ("compress", "CRC-32, Adler-32, and bounded SLZ1 LZ77 compression (LzCodec)"),
            ("string_builder", "Amortized O(n) mutable string builder (StringBuilder)"),
            ("io", "High-level file & directory helpers"),
            ("file", "File namespace utilities"),
            ("net", "TCP/TLS networking helpers & IoEvents constants"),
            ("event_loop", "Non-blocking kqueue/epoll/IOCP EventLoop & min-heap timers"),
            ("concurrency", "Channels, ThreadPool, Mutex, AtomicInt helpers"),
            ("map", "Map entry helpers"),
            ("system", "System namespace utilities"),
        ] {
            push_mod(m, desc);
        }

        // Also offer declared / installed workspace packages and their top-level submodules
        if let Some(doc_path) = uri.and_then(uri_to_path) {
            let (workspace_root, _) = Self::discover_stdlib_dirs(doc_path.parent());
            let pkg_roots =
                Self::discover_workspace_package_roots(&doc_path, workspace_root.as_deref());
            for (pkg_name, pkg_root) in pkg_roots {
                if syntra_frontend::resolve_package_module_file(&pkg_name, &pkg_root, &pkg_name)
                    .is_some()
                {
                    push_mod(&pkg_name, &format!("Package dependency ({pkg_name})"));
                }
                let src_dir = pkg_root.join("src");
                let scan_dir = if src_dir.is_dir() {
                    src_dir
                } else {
                    pkg_root.clone()
                };
                if let Ok(entries) = std::fs::read_dir(&scan_dir) {
                    let mut sub_mods: Vec<String> = Vec::new();
                    for entry in entries.flatten() {
                        let p = entry.path();
                        if p.extension().and_then(|e| e.to_str()) == Some("syn") {
                            if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                                if stem != "main" {
                                    sub_mods.push(format!("{pkg_name}/{stem}"));
                                }
                            }
                        }
                    }
                    sub_mods.sort();
                    for sub in sub_mods {
                        push_mod(&sub, &format!("Package submodule ({sub})"));
                    }
                }
            }
        }

        // Also offer sibling / workspace local `.syn` files
        if let Some(doc_path) = uri.and_then(uri_to_path) {
            if let Some(dir) = doc_path.parent() {
                if let Ok(entries) = std::fs::read_dir(dir) {
                    let mut local_mods: Vec<String> = Vec::new();
                    for entry in entries.flatten() {
                        let p = entry.path();
                        if p == doc_path {
                            continue;
                        }
                        if p.extension().and_then(|e| e.to_str()) == Some("syn") {
                            if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                                local_mods.push(stem.to_string());
                            }
                        }
                    }
                    local_mods.sort();
                    for stem in local_mods {
                        push_mod(&stem, &format!("Local module ({stem}.syn)"));
                    }
                }
            }
        }

        results
    }

    fn compute_selective_import_completions(
        &self,
        uri: Option<&str>,
        pkg_spec: &str,
    ) -> Vec<JsonValue> {
        let mut results = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let Some(u) = uri else {
            return results;
        };
        let Some(doc_path) = uri_to_path(u) else {
            return results;
        };
        let Some(target_canon) = self.resolve_import_target_file(u, pkg_spec) else {
            return results;
        };
        let base_dir = doc_path
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let (workspace_root, stdlib_dirs) = Self::discover_stdlib_dirs(Some(base_dir.as_path()));
        let root_manifest_dir = crate::package::load_readonly_package_manifest(&doc_path)
            .ok()
            .flatten()
            .and_then(|(mp, _)| mp.parent().map(std::path::Path::to_path_buf));
        let package_roots =
            Self::discover_workspace_package_roots(&doc_path, workspace_root.as_deref());
        let target_pkg_root = Self::lsp_package_root_for_file(
            &target_canon,
            root_manifest_dir.as_deref(),
            &package_roots,
            &stdlib_dirs,
        );

        let imp = syntra_syntax::ast::ImportDecl {
            path: pkg_spec.to_string(),
            kind: syntra_syntax::ast::ImportKind::Wildcard,
            span: syntra_diagnostics::Span::default(),
        };
        let (loaded, _) = self.load_imported_programs_from_imports(u, vec![imp]);
        let mut push_sym = |label: &str,
                            detail: &str,
                            kind: i64,
                            doc: Option<&str>,
                            _edits: Option<Vec<JsonValue>>| {
            if label.starts_with("__priv_") {
                return;
            }
            if seen.insert(label.to_string()) {
                results.push(Self::make_completion_item_full(
                    label,
                    detail,
                    kind,
                    doc,
                    None,
                    Some("0"),
                ));
            }
        };
        for (file_uri, _, prog) in loaded.iter() {
            // Only suggest symbols actually defined in the imported package/module itself
            // (never transitive cross-package stdlib dependencies).
            let belongs_to_target = uri_to_path(file_uri)
                .map(|p| p.canonicalize().unwrap_or(p))
                .is_some_and(|canon| match target_pkg_root.as_deref() {
                    Some(pr) => canon.starts_with(pr),
                    None => canon == target_canon,
                });
            if !belongs_to_target {
                continue;
            }
            collect_toplevel_completions_in_items(&prog.items, None, &mut push_sym);
        }
        results
    }

    fn compute_completions(
        &self,
        uri: Option<&str>,
        line: Option<u32>,
        col: Option<u32>,
    ) -> Vec<JsonValue> {
        let mut results = Vec::new();
        let mut seen = std::collections::HashSet::new();

        let mut push_unique_full =
            |label: &str,
             detail: &str,
             kind: i64,
             doc: Option<&str>,
             edits: Option<Vec<JsonValue>>| {
                if seen.insert(label.to_string()) {
                    // For member access: methods (kind 2/3) rank ahead of fields (kind 5).
                    let prefix = match kind {
                        2 | 3 => Some("0"),
                        5 => Some("1"),
                        _ => None,
                    };
                    results.push(Self::make_completion_item_full(
                        label, detail, kind, doc, edits, prefix,
                    ));
                }
            };

        let text_opt = uri.and_then(|u| self.documents.get(u));
        let offset = match (text_opt, line, col) {
            (Some(text), Some(l), Some(c)) => position_to_offset(text, l, c),
            _ => 0,
        };

        // 0. Check for `import "..."`, `import { ... } from "..."`, or `import ` module path completion
        if let Some(text) = text_opt {
            let clamped = offset.min(text.len());
            let line_start = text[..clamped].rfind('\n').map_or(0, |i| i + 1);
            let line_end = text[clamped..]
                .find('\n')
                .map_or(text.len(), |i| clamped + i);
            let line_prefix = text[line_start..clamped].trim_start();
            let full_line = text[line_start..line_end].trim();
            if let Some(after_import) = line_prefix.strip_prefix("import") {
                if after_import.starts_with(char::is_whitespace) {
                    let rest = after_import.trim_start();
                    // Selective import completion: `import { Foo, | } from "pkg";`
                    if rest.starts_with('{') && !rest.contains('}') {
                        if let Some(from_idx) = full_line.find("from") {
                            let after_from = full_line[from_idx + 4..].trim_start();
                            if let Some(after_q) = after_from.strip_prefix('"') {
                                if let Some(end_q) = after_q.find('"') {
                                    let pkg_spec = &after_q[..end_q];
                                    if !pkg_spec.is_empty() {
                                        return self
                                            .compute_selective_import_completions(uri, pkg_spec);
                                    }
                                }
                            }
                        }
                    }
                    // Quoted module path after `import "` or `import { ... } from "`
                    if let Some(last_quote) = rest.rfind('"') {
                        let quote_count = rest.bytes().filter(|&b| b == b'"').count();
                        if quote_count % 2 == 1 {
                            let before_q = rest[..last_quote].trim_end();
                            if before_q.is_empty() || before_q.ends_with("from") {
                                return self.compute_import_completions(uri, true);
                            }
                        }
                    } else if !rest.contains(';') && !rest.contains('{') {
                        return self.compute_import_completions(uri, false);
                    }
                }
            }
        }

        let doc_ctx = match text_opt {
            Some(text) => self.resolve_document_context(uri, text, offset),
            None => DocumentContext {
                current: None,
                imported: std::sync::Arc::new(Vec::new()),
                enclosing_class: None,
                locals: Vec::new(),
                import_set: std::collections::HashSet::new(),
            },
        };
        let all_progs = doc_ctx.all_progs();
        let enclosing_class = doc_ctx.enclosing_class.as_deref();
        let locals = &doc_ctx.locals;
        let import_set = &doc_ctx.import_set;

        // Check for member access (`receiver.` or `receiver.partial` or `hero.name.` or `items[i].`)
        if let Some(text) = text_opt {
            let before = &text[..offset.min(text.len())];
            let trimmed_prefix =
                before.trim_end_matches(|ch: char| ch.is_alphanumeric() || ch == '_');
            if let Some(chain) = extract_dot_chain_before(text, trimmed_prefix.len()) {
                let mut resolved_opt =
                    resolve_chain_type(&chain, enclosing_class, locals, &all_progs);
                let mut auto_import_module: Option<String> = None;
                let mut extra_progs: Vec<syntra_syntax::ast::Program> = Vec::new();

                // If receiver wasn't resolved in imported programs, check unimported stdlib catalog
                // for direct static class/namespace access (e.g. `SqliteDb.`, `Sha256.`, `HttpClient.`).
                let needs_stdlib_fallback = match &resolved_opt {
                    None => true,
                    Some(res) => {
                        !res.is_array
                            && !has_type_or_namespace_in_programs(&all_progs, &res.type_name)
                            && !is_builtin_receiver_type(&res.type_name)
                    }
                };
                if needs_stdlib_fallback {
                    let catalog = self.load_unimported_stdlib_catalog(uri, import_set);
                    for (mod_name, mod_prog) in catalog {
                        let mut probe = all_progs.clone();
                        probe.push(&mod_prog);
                        if let Some(r) = resolve_chain_type(&chain, enclosing_class, locals, &probe)
                        {
                            if has_type_or_namespace_in_programs(&[&mod_prog], &r.type_name) {
                                resolved_opt = Some(r);
                                auto_import_module = Some(mod_name);
                                extra_progs.push(mod_prog);
                                break;
                            }
                        }
                    }
                }

                if let Some(res) = resolved_opt {
                    if res.is_array {
                        let elem =
                            format_binding_type(&res.type_name, &res.generic_args, false, false);
                        let pop_detail = format!("arr.pop(): {elem}");
                        let get_detail = format!("arr.get(index): {elem}");
                        let get_null_detail = format!("arr.getOrNull(index): {elem}?");
                        let first_detail = format!("arr.firstOrNull(): {elem}?");
                        let last_detail = format!("arr.lastOrNull(): {elem}?");
                        let red_detail = format!("arr.reduce(init, fn): {elem}");
                        for (l, d, k) in [
                            ("length", "arr.length(): int", 2),
                            ("len", "arr.len(): int", 2),
                            ("isEmpty", "arr.isEmpty(): bool", 2),
                            ("push", "arr.push(item): int", 2),
                            ("pop", pop_detail.as_str(), 2),
                            ("get", get_detail.as_str(), 2),
                            ("getOrNull", get_null_detail.as_str(), 2),
                            ("firstOrNull", first_detail.as_str(), 2),
                            ("lastOrNull", last_detail.as_str(), 2),
                            ("set", "arr.set(index, value): void", 2),
                            ("join", "arr.join(sep): string", 2),
                            ("contains", "arr.contains(item): bool", 2),
                            ("map", "arr.map(fn): Array", 2),
                            ("filter", "arr.filter(fn): Array", 2),
                            ("reduce", red_detail.as_str(), 2),
                            ("forEach", "arr.forEach(fn): void", 2),
                        ] {
                            push_unique_full(l, d, k, None, None);
                        }
                        return results;
                    }

                    let search_progs: Vec<&syntra_syntax::ast::Program> = all_progs
                        .iter()
                        .copied()
                        .chain(extra_progs.iter())
                        .collect();
                    let auto_edits = auto_import_module
                        .as_deref()
                        .map(Self::make_auto_import_edit);

                    // User / imported ClassDecl (including `extends` chain), InterfaceDecl, or NamespaceDecl
                    let mut found_user_type = false;
                    let mut cur_class = Some(res.type_name.clone());
                    let mut visited_classes = std::collections::HashSet::new();
                    while let Some(cls_name) = cur_class {
                        if visited_classes.contains(&cls_name) {
                            break;
                        }
                        let mut next_parent: Option<String> = None;
                        for p in &search_progs {
                            collect_member_completions_in_items(
                                &p.items,
                                &cls_name,
                                &res,
                                auto_edits.as_ref(),
                                &mut found_user_type,
                                &mut next_parent,
                                &mut push_unique_full,
                            );
                        }
                        visited_classes.insert(cls_name);
                        cur_class = next_parent;
                    }
                    if found_user_type {
                        return results;
                    }

                    match res.type_name.as_str() {
                        "string" => {
                            for (l, d, k) in [
                                ("length", "str.length(): int", 2),
                                ("len", "str.len(): int", 2),
                                ("byteLength", "str.byteLength(): int", 2),
                                ("isEmpty", "str.isEmpty(): bool", 2),
                                ("charAt", "str.charAt(index): string", 2),
                                ("charCodeAt", "str.charCodeAt(index): int", 2),
                                ("slice", "str.slice(start, end): string", 2),
                                ("substring", "str.substring(start, end): string", 2),
                                ("contains", "str.contains(sub): bool", 2),
                                ("startsWith", "str.startsWith(prefix): bool", 2),
                                ("endsWith", "str.endsWith(suffix): bool", 2),
                                ("indexOf", "str.indexOf(sub): int", 2),
                                ("replace", "str.replace(old, new): string", 2),
                                ("split", "str.split(delim): string[]", 2),
                                ("trim", "str.trim(): string", 2),
                                ("toUpper", "str.toUpper(): string", 2),
                                ("toUpperCase", "str.toUpperCase(): string", 2),
                                ("toLower", "str.toLower(): string", 2),
                                ("toLowerCase", "str.toLowerCase(): string", 2),
                                ("toInt", "str.toInt(): int", 2),
                            ] {
                                push_unique_full(l, d, k, None, None);
                            }
                            return results;
                        }
                        "String" => {
                            push_unique_full(
                                "fromCharCode",
                                "String.fromCharCode(cp): string",
                                2,
                                None,
                                None,
                            );
                            return results;
                        }
                        "Map" => {
                            let k_ty = res.generic_args.first().map_or("K", String::as_str);
                            let v_ty = res.generic_args.get(1).map_or("V", String::as_str);
                            let get_d = format!("map.get(key): {v_ty}");
                            let get_n_d = format!("map.getOrNull(key): {v_ty}?");
                            let keys_d = format!("map.keys(): {k_ty}[]");
                            let vals_d = format!("map.values(): {v_ty}[]");
                            for (l, d, k) in [
                                ("set", "map.set(key, value): void", 2),
                                ("get", get_d.as_str(), 2),
                                ("getOrNull", get_n_d.as_str(), 2),
                                ("has", "map.has(key): bool", 2),
                                ("delete", "map.delete(key): bool", 2),
                                ("remove", "map.remove(key): bool", 2),
                                ("len", "map.len(): int", 2),
                                ("size", "map.size(): int", 2),
                                ("keys", keys_d.as_str(), 2),
                                ("values", vals_d.as_str(), 2),
                                ("clear", "map.clear(): void", 2),
                            ] {
                                push_unique_full(l, d, k, None, None);
                            }
                            return results;
                        }
                        "Channel" if !res.is_static_access => {
                            let t_ty = res.generic_args.first().map_or("T", String::as_str);
                            let recv_d = format!("ch.recv(): {t_ty}");
                            let try_recv_d = format!("ch.tryRecv(): {t_ty}");
                            for (l, d, k) in [
                                ("send", "ch.send(val): void", 2),
                                ("recv", recv_d.as_str(), 2),
                                ("trySend", "ch.trySend(val): bool", 2),
                                ("tryRecv", try_recv_d.as_str(), 2),
                                ("close", "ch.close(): void", 2),
                                ("len", "ch.len(): int", 2),
                            ] {
                                push_unique_full(l, d, k, None, None);
                            }
                            return results;
                        }
                        "Task" if !res.is_static_access => {
                            let t_ty = res.generic_args.first().map_or("T", String::as_str);
                            let join_d = format!("task.join(): {t_ty}");
                            for (l, d, k) in [
                                ("join", join_d.as_str(), 2),
                                ("isDone", "task.isDone(): bool", 2),
                            ] {
                                push_unique_full(l, d, k, None, None);
                            }
                            return results;
                        }
                        "ThreadPool" => {
                            for (l, d, k) in [
                                ("submit", "pool.submit(fn, arg): Task", 2),
                                ("trySubmit", "pool.trySubmit(fn, arg): bool", 2),
                                ("shutdown", "pool.shutdown(): void", 2),
                                ("workers", "pool.workers(): int", 2),
                            ] {
                                push_unique_full(l, d, k, None, None);
                            }
                            return results;
                        }
                        "Mutex" => {
                            for (l, d, k) in [
                                ("lock", "mutex.lock(): void", 2),
                                ("unlock", "mutex.unlock(): void", 2),
                                ("tryLock", "mutex.tryLock(): bool", 2),
                            ] {
                                push_unique_full(l, d, k, None, None);
                            }
                            return results;
                        }
                        "AtomicInt" => {
                            for (l, d, k) in [
                                ("load", "atomic.load(): int", 2),
                                ("store", "atomic.store(value): void", 2),
                                ("fetchAdd", "atomic.fetchAdd(delta): int", 2),
                                ("fetchSub", "atomic.fetchSub(delta): int", 2),
                                (
                                    "compareExchange",
                                    "atomic.compareExchange(expected, desired): bool",
                                    2,
                                ),
                            ] {
                                push_unique_full(l, d, k, None, None);
                            }
                            return results;
                        }
                        "Crypto" => {
                            for (l, d, k) in [
                                ("sha256", "Crypto.sha256(text): string", 2),
                                ("sha256Bytes", "Crypto.sha256Bytes(data): int[]", 2),
                                ("sha512", "Crypto.sha512(text): string", 2),
                                ("sha512Bytes", "Crypto.sha512Bytes(data): int[]", 2),
                                ("hmacSha256", "Crypto.hmacSha256(key, msg): string", 2),
                                ("hmacSha256Bytes", "Crypto.hmacSha256Bytes(key, msg): int[]", 2),
                                ("hmacSha512", "Crypto.hmacSha512(key, msg): string", 2),
                                (
                                    "pbkdf2Sha256",
                                    "Crypto.pbkdf2Sha256(password, salt, iterations, dkLen): int[]",
                                    2,
                                ),
                                (
                                    "hkdfSha256",
                                    "Crypto.hkdfSha256(ikm, salt, info, outLen): int[]",
                                    2,
                                ),
                                (
                                    "constantTimeEquals",
                                    "Crypto.constantTimeEquals(a, b): bool",
                                    2,
                                ),
                                (
                                    "aeadEncrypt",
                                    "Crypto.aeadEncrypt(key, nonce, plaintext, aad): int[]",
                                    2,
                                ),
                                (
                                    "aeadDecrypt",
                                    "Crypto.aeadDecrypt(key, nonce, ciphertextAndTag, aad): int[]",
                                    2,
                                ),
                                (
                                    "aesGcmEncrypt",
                                    "Crypto.aesGcmEncrypt(key, nonce, plaintext, aad): int[]",
                                    2,
                                ),
                                (
                                    "aesGcmDecrypt",
                                    "Crypto.aesGcmDecrypt(key, nonce, ciphertextAndTag, aad): int[]",
                                    2,
                                ),
                                ("ed25519Keypair", "Crypto.ed25519Keypair(seed): int[]", 2),
                                ("ed25519Sign", "Crypto.ed25519Sign(seed, msg): int[]", 2),
                                (
                                    "ed25519Verify",
                                    "Crypto.ed25519Verify(pubKey, msg, sig): bool",
                                    2,
                                ),
                                (
                                    "hmacSha512",
                                    "Crypto.hmacSha512(key, msg): int[]",
                                    2,
                                ),
                                (
                                    "rsaSha256Verify",
                                    "Crypto.rsaSha256Verify(modulus, exponent, msg, sig): bool",
                                    2,
                                ),
                                (
                                    "ecdsaP256PublicKey",
                                    "Crypto.ecdsaP256PublicKey(privateKey): int[]",
                                    2,
                                ),
                                (
                                    "ecdsaP256Sign",
                                    "Crypto.ecdsaP256Sign(privateKey, msg): int[]",
                                    2,
                                ),
                                (
                                    "ecdsaP256Verify",
                                    "Crypto.ecdsaP256Verify(pubX, pubY, msg, sig): bool",
                                    2,
                                ),
                                ("randomBytes", "Crypto.randomBytes(len): int[]", 2),
                            ] {
                                push_unique_full(l, d, k, None, None);
                            }
                            return results;
                        }
                        "Dir" => {
                            for (l, d, k) in [
                                ("exists", "Dir.exists(path): bool", 2),
                                ("create", "Dir.create(path): bool", 2),
                                ("list", "Dir.list(path): string[]", 2),
                                ("remove", "Dir.remove(path): bool", 2),
                            ] {
                                push_unique_full(l, d, k, None, None);
                            }
                            return results;
                        }
                        "Signal" => {
                            for (l, d, k) in [
                                ("trapShutdown", "Signal.trapShutdown(): void", 2),
                                ("shouldShutdown", "Signal.shouldShutdown(): bool", 2),
                                ("reset", "Signal.reset(): void", 2),
                            ] {
                                push_unique_full(l, d, k, None, None);
                            }
                            return results;
                        }
                        "TcpListener" => {
                            for (l, d, k) in [
                                ("bind", "TcpListener.bind(host, port): TcpListener", 2),
                                (
                                    "bindTls",
                                    "TcpListener.bindTls(host, port, certPem, keyPem): TcpListener",
                                    2,
                                ),
                                ("listen", "TcpListener.listen(port): TcpListener", 2),
                                (
                                    "listenTls",
                                    "TcpListener.listenTls(port, certPem, keyPem): TcpListener",
                                    2,
                                ),
                                ("accept", "listener.accept(): TcpStream", 2),
                                ("acceptRaw", "listener.acceptRaw(): TcpStream", 2),
                                (
                                    "setNonBlocking",
                                    "listener.setNonBlocking(enabled): void",
                                    2,
                                ),
                                ("tryAccept", "listener.tryAccept(): TcpStream?", 2),
                                ("port", "listener.port(): int", 2),
                                ("close", "listener.close(): void", 2),
                            ] {
                                push_unique_full(l, d, k, None, None);
                            }
                            return results;
                        }
                        "TcpStream" => {
                            for (l, d, k) in [
                                ("connect", "TcpStream.connect(host, port): TcpStream", 2),
                                (
                                    "connectTls",
                                    "TcpStream.connectTls(host, port): TcpStream",
                                    2,
                                ),
                                ("startTls", "stream.startTls(host): void", 2),
                                (
                                    "startTlsWithCa",
                                    "stream.startTlsWithCa(host, caPem): void",
                                    2,
                                ),
                                ("acceptTls", "stream.acceptTls(certPem, keyPem): void", 2),
                                ("setNonBlocking", "stream.setNonBlocking(enabled): void", 2),
                                ("tryReadBytes", "stream.tryReadBytes(maxLen): int[]?", 2),
                                (
                                    "tryWriteBytes",
                                    "stream.tryWriteBytes(data, offset, len): int",
                                    2,
                                ),
                                ("tryWrite", "stream.tryWrite(text, offset): int", 2),
                                (
                                    "startAcceptTls",
                                    "stream.startAcceptTls(certPem, keyPem): int",
                                    2,
                                ),
                                ("stepTlsHandshake", "stream.stepTlsHandshake(): int", 2),
                                ("tlsPendingInterest", "stream.tlsPendingInterest(): int", 2),
                                ("setReadTimeout", "stream.setReadTimeout(ms): void", 2),
                                ("setWriteTimeout", "stream.setWriteTimeout(ms): void", 2),
                                ("peerAddr", "stream.peerAddr(): string", 2),
                                ("localAddr", "stream.localAddr(): string", 2),
                                ("lastReadTimedOut", "stream.lastReadTimedOut(): bool", 2),
                                ("read", "stream.read(maxBytes): string", 2),
                                ("readBytes", "stream.readBytes(maxBytes): int[]", 2),
                                ("write", "stream.write(text): int", 2),
                                ("writeBytes", "stream.writeBytes(data): int", 2),
                                ("readWsFrame", "stream.readWsFrame(): string", 2),
                                ("writeWsFrame", "stream.writeWsFrame(payload): int", 2),
                                ("close", "stream.close(): void", 2),
                            ] {
                                push_unique_full(l, d, k, None, None);
                            }
                            return results;
                        }
                        "IoPoller" => {
                            for (l, d, k) in [
                                ("backend", "poller.backend(): string", 2),
                                (
                                    "registerListener",
                                    "poller.registerListener(listener, token, interest): void",
                                    2,
                                ),
                                (
                                    "registerStream",
                                    "poller.registerStream(stream, token, interest): void",
                                    2,
                                ),
                                (
                                    "modifyStream",
                                    "poller.modifyStream(stream, token, interest): void",
                                    2,
                                ),
                                (
                                    "deregisterListener",
                                    "poller.deregisterListener(listener): void",
                                    2,
                                ),
                                (
                                    "deregisterStream",
                                    "poller.deregisterStream(stream): void",
                                    2,
                                ),
                                ("poll", "poller.poll(maxEvents, timeoutMs): int[]", 2),
                                ("wake", "poller.wake(): void", 2),
                                ("close", "poller.close(): void", 2),
                            ] {
                                push_unique_full(l, d, k, None, None);
                            }
                            return results;
                        }
                        "Sqlite" => {
                            for (l, d, k) in [
                                ("open", "Sqlite.open(path): int", 2),
                                ("close", "Sqlite.close(db): void", 2),
                                ("exec", "Sqlite.exec(db, sql): bool", 2),
                                ("prepare", "Sqlite.prepare(db, sql): int", 2),
                                ("bindInt", "Sqlite.bindInt(stmt, idx, val): bool", 2),
                                ("bindFloat", "Sqlite.bindFloat(stmt, idx, val): bool", 2),
                                ("bindText", "Sqlite.bindText(stmt, idx, val): bool", 2),
                                ("bindBlob", "Sqlite.bindBlob(stmt, idx, bytes): bool", 2),
                                ("bindNull", "Sqlite.bindNull(stmt, idx): bool", 2),
                                ("step", "Sqlite.step(stmt): int", 2),
                                ("columnInt", "Sqlite.columnInt(stmt, col): int", 2),
                                ("columnFloat", "Sqlite.columnFloat(stmt, col): float", 2),
                                ("columnText", "Sqlite.columnText(stmt, col): string", 2),
                                ("columnBlob", "Sqlite.columnBlob(stmt, col): int[]", 2),
                                ("columnIsNull", "Sqlite.columnIsNull(stmt, col): bool", 2),
                                ("columnCount", "Sqlite.columnCount(stmt): int", 2),
                                ("columnName", "Sqlite.columnName(stmt, col): string", 2),
                                ("reset", "Sqlite.reset(stmt): void", 2),
                                ("finalize", "Sqlite.finalize(stmt): void", 2),
                                ("changes", "Sqlite.changes(db): int", 2),
                                ("lastInsertRowId", "Sqlite.lastInsertRowId(db): int", 2),
                            ] {
                                push_unique_full(l, d, k, None, None);
                            }
                            return results;
                        }
                        "System" => {
                            for (l, d, k) in [
                                ("println", "System.println(msg): void", 2),
                                ("print", "System.print(msg): void", 2),
                                ("args", "System.args(): string[]", 2),
                                ("exit", "System.exit(code): void", 2),
                                ("getEnv", "System.getEnv(key): string", 2),
                                ("getEnvOrNull", "System.getEnvOrNull(key): string?", 2),
                                ("timeMs", "System.timeMs(): int", 2),
                                ("monotonicMs", "System.monotonicMs(): int", 2),
                                ("arch", "System.arch(): string", 2),
                                (
                                    "secureRandomBytes",
                                    "System.secureRandomBytes(len): int[]",
                                    2,
                                ),
                            ] {
                                push_unique_full(l, d, k, None, None);
                            }
                            return results;
                        }
                        "Task" => {
                            for (l, d, k) in [
                                ("spawn", "Task.spawn(fn): Task", 2),
                                ("sleep", "Task.sleep(ms): void", 2),
                            ] {
                                push_unique_full(l, d, k, None, None);
                            }
                            return results;
                        }
                        "Channel" => {
                            push_unique_full(
                                "select",
                                "Channel.select(channels): int",
                                2,
                                None,
                                None,
                            );
                            return results;
                        }
                        "Math" => {
                            for (l, d, k) in [
                                ("min", "Math.min(a, b)", 2),
                                ("max", "Math.max(a, b)", 2),
                                ("abs", "Math.abs(x)", 2),
                                ("clamp", "Math.clamp(x, min, max)", 2),
                                ("pow", "Math.pow(base, exp)", 2),
                                ("sqrt", "Math.sqrt(x)", 2),
                            ] {
                                push_unique_full(l, d, k, None, None);
                            }
                            return results;
                        }
                        "File" => {
                            for (l, d, k) in [
                                ("readText", "File.readText(path): string", 2),
                                ("writeText", "File.writeText(path, text): bool", 2),
                                ("appendText", "File.appendText(path, text): bool", 2),
                                ("readBytes", "File.readBytes(path): int[]", 2),
                                ("writeBytes", "File.writeBytes(path, data): bool", 2),
                                ("exists", "File.exists(path): bool", 2),
                                ("isFile", "File.isFile(path): bool", 2),
                                ("isDir", "File.isDir(path): bool", 2),
                                ("delete", "File.delete(path): bool", 2),
                                ("size", "File.size(path): int", 2),
                                ("modifiedMs", "File.modifiedMs(path): int", 2),
                                ("readLines", "File.readLines(path): string[]", 2),
                                ("canonicalPath", "File.canonicalPath(path): string", 2),
                            ] {
                                push_unique_full(l, d, k, None, None);
                            }
                            return results;
                        }
                        "Json" => {
                            for (l, d, k) in [
                                ("parse", "Json.parse(jsonStr): any", 2),
                                (
                                    "parseObject",
                                    "Json.parseObject(jsonStr): Map<string, any>",
                                    2,
                                ),
                                ("parseArray", "Json.parseArray(jsonStr): any[]", 2),
                                ("parseValue", "Json.parseValue(jsonStr): any", 2),
                                ("stringify", "Json.stringify(value): string", 2),
                            ] {
                                push_unique_full(l, d, k, None, None);
                            }
                            return results;
                        }
                        "Error"
                        | "NullReferenceError"
                        | "IndexOutOfBoundsError"
                        | "DivisionByZeroError"
                        | "ValueError"
                        | "IoError"
                        | "NetworkError"
                        | "TimeoutError"
                        | "DatabaseError" => {
                            for (l, d, k) in [
                                ("name", "(field) string — runtime exception class name", 5),
                                (
                                    "message",
                                    "(field) string — human-readable error message",
                                    5,
                                ),
                                ("code", "(field) string — optional machine error code", 5),
                                (
                                    "stack",
                                    "(field) string — formatted multi-line stack trace",
                                    5,
                                ),
                                (
                                    "frames",
                                    "(field) StackFrame[] — structured call stack frames",
                                    5,
                                ),
                                (
                                    "cause",
                                    "(field) Error? — wrapped underlying cause error or null",
                                    5,
                                ),
                                ("withCode", "withCode(code: string): Error", 2),
                                ("withCause", "withCause(cause: Error): Error", 2),
                                ("hasCause", "hasCause(): bool", 2),
                                ("toString", "toString(): string", 2),
                                (
                                    "wrap",
                                    "Error.wrap(message: string, cause: Error): Error",
                                    2,
                                ),
                            ] {
                                push_unique_full(l, d, k, None, None);
                            }
                            return results;
                        }
                        "StackFrame" => {
                            for (l, d, k) in [
                                ("function", "(field) string — function or method name", 5),
                                ("file", "(field) string — source file path", 5),
                                ("line", "(field) int — 1-based line number", 5),
                                ("column", "(field) int — 1-based column number", 5),
                                ("toString", "toString(): string", 2),
                            ] {
                                push_unique_full(l, d, k, None, None);
                            }
                            return results;
                        }
                        _ => {}
                    }
                }
                return results;
            }
        }

        // 1. In-scope local variables, constants, and parameters (including closure params!)
        for local in locals {
            let ty = format_binding_type(
                &local.type_name,
                &local.generic_args,
                local.is_array,
                local.is_nullable,
            );
            let (detail, kind) = if local.is_const {
                (format!("const {ty} {}", local.name), 21)
            } else if local.is_param {
                (format!("(parameter) {ty} {}", local.name), 6)
            } else {
                (format!("{ty} {}", local.name), 6)
            };
            if seen.insert(local.name.clone()) {
                results.push(Self::make_completion_item_full(
                    &local.name,
                    &detail,
                    kind,
                    None,
                    None,
                    Some("0"),
                ));
            }
        }

        // 2. Current-file and imported functions, classes, interfaces, namespaces (recursing into namespaces)
        {
            let mut aliased_prefixes: Vec<String> = Vec::new();
            if let Some((_, _, cur_prog)) = doc_ctx.current.as_ref() {
                for item in &cur_prog.items {
                    if let syntra_syntax::ast::Item::Import(imp) = item {
                        if let syntra_syntax::ast::ImportKind::Aliased(ref alias) = imp.kind {
                            aliased_prefixes.push(format!("{alias}_"));
                            if seen.insert(alias.clone()) {
                                results.push(Self::make_completion_item_full(
                                    alias,
                                    &format!("module alias for \"{}\"", imp.path),
                                    9,
                                    None,
                                    None,
                                    Some("1"),
                                ));
                            }
                        }
                    }
                }
            }
            let mut push_imported =
                |label: &str,
                 detail: &str,
                 kind: i64,
                 doc: Option<&str>,
                 edits: Option<Vec<JsonValue>>| {
                    if label.starts_with("__priv_")
                        || aliased_prefixes.iter().any(|p| label.starts_with(p))
                    {
                        return;
                    }
                    if seen.insert(label.to_string()) {
                        results.push(Self::make_completion_item_full(
                            label,
                            detail,
                            kind,
                            doc,
                            edits,
                            Some("1"),
                        ));
                    }
                };
            for p in &all_progs {
                collect_toplevel_completions_in_items(&p.items, None, &mut push_imported);
            }
        }

        // 3. Global built-in language functions
        for (l, d, k) in [
            (
                "println",
                "println(value): void - Print to stdout with newline",
                3,
            ),
            (
                "print",
                "print(value): void - Print to stdout without newline",
                3,
            ),
            ("readln", "readln(): string - Read line from stdin", 3),
            ("abs", "abs(x): int | float - Absolute value", 3),
        ] {
            if seen.insert(l.to_string()) {
                results.push(Self::make_completion_item_full(
                    l,
                    d,
                    k,
                    None,
                    None,
                    Some("2"),
                ));
            }
        }

        // 4. Language keywords & core types
        for (l, d, k) in [
            ("func", "Function declaration", 14),
            ("fn", "Function declaration", 14),
            ("async", "Async function modifier", 14),
            ("await", "Await async task", 14),
            ("class", "Class declaration", 7),
            ("custom", "Custom DTO schema declaration", 7),
            ("interface", "Interface declaration", 8),
            ("namespace", "Namespace declaration", 9),
            ("import", "Module import", 9),
            ("return", "Return statement", 14),
            ("if", "Conditional statement", 14),
            ("else", "Else branch", 14),
            ("for", "For loop", 14),
            ("in", "For-in iterator", 14),
            ("while", "While loop", 14),
            ("break", "Exit loop", 14),
            ("continue", "Next loop iteration", 14),
            ("new", "Object instantiation", 14),
            ("this", "Current class instance", 14),
            ("super", "Superclass reference", 14),
            ("const", "Constant declaration", 14),
            ("public", "Public visibility", 14),
            ("private", "Private visibility", 14),
            ("static", "Static member modifier", 14),
            ("extends", "Class inheritance", 14),
            ("implements", "Interface implementation", 14),
            ("override", "Method override", 14),
            ("select", "Channel select", 14),
            ("case", "Select case", 14),
            ("default", "Select default", 14),
            ("try", "Try block", 14),
            ("catch", "Catch block", 14),
            ("finally", "Finally block", 14),
            ("throw", "Throw exception", 14),
            ("true", "Boolean true literal", 14),
            ("false", "Boolean false literal", 14),
            ("ThreadPool", "Thread pool task executor", 7),
            ("Mutex", "GC-safe mutual exclusion lock", 7),
            ("AtomicInt", "Lock-free 64-bit atomic integer", 7),
            ("Crypto", "Constant-time native cryptography", 9),
            ("Dir", "Directory filesystem operations", 9),
            ("Signal", "OS shutdown signal trap", 9),
            ("TcpListener", "TCP/TLS server socket listener", 7),
            ("TcpStream", "TCP/TLS/WebSocket network stream", 7),
            (
                "IoPoller",
                "OS non-blocking event poller (kqueue/epoll/iocp)",
                7,
            ),
            ("Sqlite", "Native SQLite3 database bindings", 9),
            ("Task", "Concurrency task runner", 7),
            ("Channel", "Synchronization channel", 7),
            ("Map", "Key-value hash map", 7),
            ("File", "File system operations", 7),
            ("System", "System utility namespace", 9),
            ("Math", "Mathematical functions", 9),
            ("Json", "JSON serialization engine", 9),
            ("Error", "Built-in base structured exception class", 7),
            (
                "StackFrame",
                "Structured call stack frame on Error.frames",
                7,
            ),
            (
                "NullReferenceError",
                "Built-in Error: null reference dereference",
                7,
            ),
            (
                "IndexOutOfBoundsError",
                "Built-in Error: index out of bounds",
                7,
            ),
            (
                "DivisionByZeroError",
                "Built-in Error: division or modulo by zero",
                7,
            ),
            (
                "ValueError",
                "Built-in Error: invalid value or parse failure",
                7,
            ),
            (
                "IoError",
                "Built-in Error: file or directory I/O failure",
                7,
            ),
            (
                "NetworkError",
                "Built-in Error: TCP/TLS/HTTP/WebSocket/SMTP failure",
                7,
            ),
            ("TimeoutError", "Built-in Error: operation timed out", 7),
            (
                "DatabaseError",
                "Built-in Error: SQLite/PostgreSQL/MySQL failure",
                7,
            ),
            ("int", "64-bit integer type", 6),
            ("float", "64-bit float type", 6),
            ("bool", "Boolean type", 6),
            ("string", "UTF-8 string type", 6),
            ("void", "Void type", 6),
            ("any", "Dynamic any type", 6),
        ] {
            if seen.insert(l.to_string()) {
                results.push(Self::make_completion_item_full(
                    l,
                    d,
                    k,
                    None,
                    None,
                    Some("2"),
                ));
            }
        }

        // 5. Auto-import completions for unimported standard library & declared workspace packages
        let stdlib_catalog = self.load_unimported_stdlib_catalog(uri, import_set);
        let ws_pkg_catalog = self.load_unimported_workspace_package_catalog(uri, import_set);
        {
            let mut push_auto = |label: &str,
                                 detail: &str,
                                 kind: i64,
                                 doc: Option<&str>,
                                 edits: Option<Vec<JsonValue>>| {
                if seen.insert(label.to_string()) {
                    results.push(Self::make_completion_item_full(
                        label,
                        detail,
                        kind,
                        doc,
                        edits,
                        Some("3"),
                    ));
                }
            };
            for (pkg_name, pkg_items) in &ws_pkg_catalog {
                collect_toplevel_completions_in_items(
                    pkg_items,
                    Some(pkg_name.as_str()),
                    &mut push_auto,
                );
            }
            for (mod_name, mod_prog) in &stdlib_catalog {
                collect_toplevel_completions_in_items(
                    &mod_prog.items,
                    Some(mod_name.as_str()),
                    &mut push_auto,
                );
            }
        }

        results
    }

    fn resolve_import_target_file(&self, uri: &str, imp_path: &str) -> Option<std::path::PathBuf> {
        let doc_path = uri_to_path(uri)?;
        let base_dir = doc_path
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let (workspace_root, stdlib_dirs) = Self::discover_stdlib_dirs(Some(base_dir.as_path()));
        let package_roots =
            Self::discover_workspace_package_roots(&doc_path, workspace_root.as_deref());
        let resolved = Self::resolve_lsp_import_path(
            imp_path,
            &base_dir,
            &base_dir,
            workspace_root.as_deref(),
            &package_roots,
            &stdlib_dirs,
        )?;
        resolved.canonicalize().ok()
    }

    fn compute_definition(&self, uri: &str, text: &str, line: u32, col: u32) -> Option<JsonValue> {
        let offset = position_to_offset(text, line, col);

        // 0. Clickable `import "..."` strings and selective `import { Sym } from "..."` lines
        {
            let clamped = offset.min(text.len());
            let line_start = text[..clamped].rfind('\n').map_or(0, |i| i + 1);
            let line_end = text[clamped..]
                .find('\n')
                .map_or(text.len(), |i| clamped + i);
            let full_line = &text[line_start..line_end];
            let trimmed_line = full_line.trim_start();
            if trimmed_line.starts_with("import")
                && trimmed_line
                    .as_bytes()
                    .get(6)
                    .is_some_and(|b| b.is_ascii_whitespace())
            {
                // 0a. Cursor inside quoted module path `"..."` -> jump directly to resolved file
                let rel_off = clamped.saturating_sub(line_start);
                if let Some(q_start) = full_line[..rel_off].rfind('"') {
                    let quotes_before = full_line[..q_start].bytes().filter(|&b| b == b'"').count();
                    if quotes_before % 2 == 0 {
                        if let Some(q_end_rel) = full_line[q_start + 1..].find('"') {
                            let q_end = q_start + 1 + q_end_rel;
                            if rel_off >= q_start && rel_off <= q_end {
                                let imp_path = &full_line[q_start + 1..q_end];
                                if let Some(canon) = self.resolve_import_target_file(uri, imp_path)
                                {
                                    let target_uri = path_to_uri(&canon);
                                    let target_src = self
                                        .parse_cached_file(&canon)
                                        .map(|(s, _)| s)
                                        .or_else(|(s, _)| Ok::<_, ()>(s))
                                        .unwrap_or_default();
                                    let preview_end = target_src
                                        .match_indices('\n')
                                        .nth(24)
                                        .map_or(target_src.len(), |(idx, _)| idx);
                                    return Some(self.create_definition_link(
                                        text,
                                        (line_start + q_start + 1, line_start + q_end),
                                        &target_uri,
                                        &target_src,
                                        (0, preview_end),
                                        None,
                                    ));
                                }
                            }
                        }
                    }
                }

                // 0b. Cursor on symbol inside `import { A, B as C } from "pkg";`
                if let (Some(open_b), Some(close_b)) = (full_line.find('{'), full_line.find('}')) {
                    if rel_off > open_b && rel_off < close_b {
                        if let Some((w_start, w_end, word)) = extract_word_span_at(text, offset) {
                            if word != "as" {
                                // Extract `"pkg"` after `from`
                                let after_brace = &full_line[close_b + 1..];
                                if let Some(fq1) = after_brace.find('"') {
                                    if let Some(fq2) = after_brace[fq1 + 1..].find('"') {
                                        let pkg_spec = &after_brace[fq1 + 1..fq1 + 1 + fq2];
                                        // Map alias back to original symbol name if user clicked `C` in `B as C`
                                        let inner = &full_line[open_b + 1..close_b];
                                        let mut target_sym = word;
                                        for part in inner.split(',') {
                                            let toks: Vec<&str> = part.split_whitespace().collect();
                                            if toks.len() == 3 && toks[1] == "as" && toks[2] == word
                                            {
                                                target_sym = toks[0];
                                                break;
                                            }
                                        }
                                        let imp = syntra_syntax::ast::ImportDecl {
                                            path: pkg_spec.to_string(),
                                            kind: syntra_syntax::ast::ImportKind::Wildcard,
                                            span: syntra_diagnostics::Span::default(),
                                        };
                                        let (loaded, _) = self
                                            .load_imported_programs_from_imports(uri, vec![imp]);
                                        for (src_uri, src_text, src_prog) in loaded.iter() {
                                            if let Some(loc) = self
                                                .find_toplevel_definition_in_items(
                                                    text,
                                                    (w_start, w_end),
                                                    src_uri,
                                                    src_text,
                                                    &src_prog.items,
                                                    target_sym,
                                                )
                                            {
                                                return Some(loc);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        let (word_start, word_end, word) = extract_word_span_at(text, offset)?;
        let origin_span = (word_start, word_end);

        let doc_ctx = self.resolve_document_context(Some(uri), text, offset);
        if doc_ctx.current.is_none() && doc_ctx.imported.is_empty() {
            return None;
        }
        let all_progs = doc_ctx.all_progs();
        let enclosing_class = doc_ctx.enclosing_class.as_deref();
        let locals = &doc_ctx.locals;

        // Check whether the word is invoked as a constructor (`new Foo(...)` or `new a.Foo(...)`)
        let is_followed_by_call = {
            let after = text[word_end..].trim_start();
            if after.starts_with('(') {
                true
            } else if after.starts_with('<') {
                // Skip balanced `<...>` generic arguments
                let mut depth = 0i32;
                let mut found_call = false;
                for (i, ch) in after.char_indices() {
                    match ch {
                        '<' => depth += 1,
                        '>' => {
                            depth -= 1;
                            if depth == 0 {
                                found_call = after[i + 1..].trim_start().starts_with('(');
                                break;
                            }
                        }
                        ';' | '\n' => break,
                        _ => {}
                    }
                }
                found_call
            } else {
                false
            }
        };

        if let Some(chain) = extract_dot_chain_before(text, word_start) {
            if let Some(resolved) = resolve_chain_type(&chain, enclosing_class, locals, &all_progs)
            {
                // `new a.Client(...)` -> prefer constructor if present
                if is_followed_by_call && chain.first().is_some_and(|s| s.is_new) {
                    let aliased_cls = format!("{}_{}", resolved.type_name, word);
                    for (src_uri, src_text, src_prog) in doc_ctx.iter_sources() {
                        if let Some(loc) = self.find_constructor_definition_in_items(
                            text,
                            origin_span,
                            src_uri,
                            src_text,
                            &src_prog.items,
                            &aliased_cls,
                        ) {
                            return Some(loc);
                        }
                    }
                }

                let mut cur_name = Some(resolved.type_name.clone());
                let mut visited = std::collections::HashSet::new();
                while let Some(target_cls) = cur_name {
                    if !visited.insert(target_cls.clone()) {
                        break;
                    }
                    let mut next_parent: Option<String> = None;
                    for (src_uri, src_text, src_prog) in doc_ctx.iter_sources() {
                        if let Some(loc) = self.find_member_definition_in_items(
                            text,
                            origin_span,
                            src_uri,
                            src_text,
                            &src_prog.items,
                            &target_cls,
                            word,
                            &mut next_parent,
                        ) {
                            return Some(loc);
                        }
                    }
                    cur_name = next_parent;
                }
            }
        }

        // Constructor call `new ClassName(...)` -> jump to explicit `new(...)` constructor if defined
        if is_followed_by_call {
            let before_word = text[..word_start].trim_end();
            let preceded_by_new = before_word.ends_with("new") && {
                let ns = before_word.len() - 3;
                ns == 0
                    || !(before_word.as_bytes()[ns - 1].is_ascii_alphanumeric()
                        || before_word.as_bytes()[ns - 1] == b'_')
            };
            if preceded_by_new {
                for (src_uri, src_text, src_prog) in doc_ctx.iter_sources() {
                    if let Some(loc) = self.find_constructor_definition_in_items(
                        text,
                        origin_span,
                        src_uri,
                        src_text,
                        &src_prog.items,
                        word,
                    ) {
                        return Some(loc);
                    }
                }
            }
        }

        if let Some(local) = locals.iter().rev().find(|b| b.name == word) {
            return Some(self.create_definition_link(
                text,
                origin_span,
                uri,
                text,
                (local.span.start, local.span.end),
                Some(word),
            ));
        }

        // Pass 1: exact top-level declarations (functions, classes, enums, interfaces, namespaces)
        for (src_uri, src_text, src_prog) in doc_ctx.iter_sources() {
            if let Some(loc) = self.find_toplevel_definition_in_items(
                text,
                origin_span,
                src_uri,
                src_text,
                &src_prog.items,
                word,
            ) {
                return Some(loc);
            }
        }

        // Pass 2: enclosing class's own members & superclass chain (for bare member references)
        if let Some(enc_cls) = enclosing_class {
            let mut cur_name = Some(enc_cls.to_string());
            let mut visited = std::collections::HashSet::new();
            while let Some(target_cls) = cur_name {
                if !visited.insert(target_cls.clone()) {
                    break;
                }
                let mut next_parent: Option<String> = None;
                for (src_uri, src_text, src_prog) in doc_ctx.iter_sources() {
                    if let Some(loc) = self.find_member_definition_in_items(
                        text,
                        origin_span,
                        src_uri,
                        src_text,
                        &src_prog.items,
                        &target_cls,
                        word,
                        &mut next_parent,
                    ) {
                        return Some(loc);
                    }
                }
                cur_name = next_parent;
            }
        }

        // Pass 3: aliased import namespace (`import "pkg" as alias;` -> clicking `alias`)
        if let Some((_, _, cur_prog)) = doc_ctx.current.as_ref() {
            for item in &cur_prog.items {
                if let syntra_syntax::ast::Item::Import(imp) = item {
                    if let syntra_syntax::ast::ImportKind::Aliased(ref alias) = imp.kind {
                        if alias == word {
                            if let Some(canon) = self.resolve_import_target_file(uri, &imp.path) {
                                let target_uri = path_to_uri(&canon);
                                let target_src = self
                                    .parse_cached_file(&canon)
                                    .map(|(s, _)| s)
                                    .or_else(|(s, _)| Ok::<_, ()>(s))
                                    .unwrap_or_default();
                                let preview_end = target_src
                                    .match_indices('\n')
                                    .nth(24)
                                    .map_or(target_src.len(), |(idx, _)| idx);
                                return Some(self.create_definition_link(
                                    text,
                                    origin_span,
                                    &target_uri,
                                    &target_src,
                                    (0, preview_end),
                                    None,
                                ));
                            }
                        }
                    }
                }
            }
        }

        None
    }

    #[allow(clippy::too_many_arguments)]
    fn find_constructor_definition_in_items(
        &self,
        origin_text: &str,
        origin_span: (usize, usize),
        uri: &str,
        text: &str,
        items: &[syntra_syntax::ast::Item],
        class_name: &str,
    ) -> Option<JsonValue> {
        for item in items {
            match item {
                syntra_syntax::ast::Item::Class(cls) if cls.name == class_name => {
                    for m in &cls.members {
                        if let syntra_syntax::ast::ClassMember::Constructor(ctor) = m {
                            return Some(self.create_definition_link(
                                origin_text,
                                origin_span,
                                uri,
                                text,
                                (ctor.span.start, ctor.span.end),
                                Some("new"),
                            ));
                        }
                    }
                    // No explicit `new(...)` -> fall back to class declaration
                    return Some(self.create_definition_link(
                        origin_text,
                        origin_span,
                        uri,
                        text,
                        (cls.span.start, cls.span.end),
                        Some(&cls.name),
                    ));
                }
                syntra_syntax::ast::Item::Namespace(ns) => {
                    if let Some(loc) = self.find_constructor_definition_in_items(
                        origin_text,
                        origin_span,
                        uri,
                        text,
                        &ns.items,
                        class_name,
                    ) {
                        return Some(loc);
                    }
                }
                _ => {}
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn find_member_definition_in_items(
        &self,
        origin_text: &str,
        origin_span: (usize, usize),
        uri: &str,
        text: &str,
        items: &[syntra_syntax::ast::Item],
        target_cls: &str,
        member_name: &str,
        next_parent: &mut Option<String>,
    ) -> Option<JsonValue> {
        for item in items {
            match item {
                syntra_syntax::ast::Item::Class(cls) if cls.name == target_cls => {
                    if let Some(ref ext) = cls.extends {
                        *next_parent = Some(ext.clone());
                    }
                    for m in &cls.members {
                        match m {
                            syntra_syntax::ast::ClassMember::Method(method)
                                if method.func.name == member_name =>
                            {
                                return Some(self.create_definition_link(
                                    origin_text,
                                    origin_span,
                                    uri,
                                    text,
                                    (method.func.span.start, method.func.span.end),
                                    Some(&method.func.name),
                                ));
                            }
                            syntra_syntax::ast::ClassMember::Field(field)
                                if field.name == member_name =>
                            {
                                return Some(self.create_definition_link(
                                    origin_text,
                                    origin_span,
                                    uri,
                                    text,
                                    (field.span.start, field.span.end),
                                    Some(&field.name),
                                ));
                            }
                            _ => {}
                        }
                    }
                }
                syntra_syntax::ast::Item::Interface(iface) if iface.name == target_cls => {
                    for sig in &iface.methods {
                        if sig.name == member_name {
                            return Some(self.create_definition_link(
                                origin_text,
                                origin_span,
                                uri,
                                text,
                                (sig.span.start, sig.span.end),
                                Some(&sig.name),
                            ));
                        }
                    }
                }
                syntra_syntax::ast::Item::Enum(en) if en.name == target_cls => {
                    for v in &en.variants {
                        if v.name == member_name {
                            return Some(self.create_definition_link(
                                origin_text,
                                origin_span,
                                uri,
                                text,
                                (v.span.start, v.span.end),
                                Some(&v.name),
                            ));
                        }
                    }
                    for m in &en.methods {
                        if m.func.name == member_name {
                            return Some(self.create_definition_link(
                                origin_text,
                                origin_span,
                                uri,
                                text,
                                (m.func.span.start, m.func.span.end),
                                Some(&m.func.name),
                            ));
                        }
                    }
                }
                syntra_syntax::ast::Item::Namespace(ns) => {
                    if ns.name == target_cls {
                        if let Some(loc) = self.find_toplevel_definition_in_items(
                            origin_text,
                            origin_span,
                            uri,
                            text,
                            &ns.items,
                            member_name,
                        ) {
                            return Some(loc);
                        }
                    }
                    if let Some(loc) = self.find_member_definition_in_items(
                        origin_text,
                        origin_span,
                        uri,
                        text,
                        &ns.items,
                        target_cls,
                        member_name,
                        next_parent,
                    ) {
                        return Some(loc);
                    }
                }
                _ => {}
            }
        }
        // Also support aliased package members (`import "pkg" as a;` -> `a.Client`, `a.JwtAlg`, `a.connect`)
        let alias_prefix = format!("{target_cls}_{member_name}");
        for item in items {
            match item {
                syntra_syntax::ast::Item::Class(cls) if cls.name == alias_prefix => {
                    return Some(self.create_definition_link(
                        origin_text,
                        origin_span,
                        uri,
                        text,
                        (cls.span.start, cls.span.end),
                        Some(member_name),
                    ));
                }
                syntra_syntax::ast::Item::Enum(en) if en.name == alias_prefix => {
                    return Some(self.create_definition_link(
                        origin_text,
                        origin_span,
                        uri,
                        text,
                        (en.span.start, en.span.end),
                        Some(member_name),
                    ));
                }
                syntra_syntax::ast::Item::Interface(iface) if iface.name == alias_prefix => {
                    return Some(self.create_definition_link(
                        origin_text,
                        origin_span,
                        uri,
                        text,
                        (iface.span.start, iface.span.end),
                        Some(member_name),
                    ));
                }
                syntra_syntax::ast::Item::Function(f) if f.name == alias_prefix => {
                    return Some(self.create_definition_link(
                        origin_text,
                        origin_span,
                        uri,
                        text,
                        (f.span.start, f.span.end),
                        Some(member_name),
                    ));
                }
                syntra_syntax::ast::Item::Namespace(ns) if ns.name == alias_prefix => {
                    return Some(self.create_definition_link(
                        origin_text,
                        origin_span,
                        uri,
                        text,
                        (ns.span.start, ns.span.end),
                        Some(member_name),
                    ));
                }
                _ => {}
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn find_toplevel_definition_in_items(
        &self,
        origin_text: &str,
        origin_span: (usize, usize),
        uri: &str,
        text: &str,
        items: &[syntra_syntax::ast::Item],
        word: &str,
    ) -> Option<JsonValue> {
        for item in items {
            match item {
                syntra_syntax::ast::Item::Function(f) if f.name == word => {
                    return Some(self.create_definition_link(
                        origin_text,
                        origin_span,
                        uri,
                        text,
                        (f.span.start, f.span.end),
                        Some(&f.name),
                    ));
                }
                syntra_syntax::ast::Item::ExternFunc(ext) if ext.name == word => {
                    return Some(self.create_definition_link(
                        origin_text,
                        origin_span,
                        uri,
                        text,
                        (ext.span.start, ext.span.end),
                        Some(&ext.name),
                    ));
                }
                syntra_syntax::ast::Item::Class(cls) if cls.name == word => {
                    return Some(self.create_definition_link(
                        origin_text,
                        origin_span,
                        uri,
                        text,
                        (cls.span.start, cls.span.end),
                        Some(&cls.name),
                    ));
                }
                syntra_syntax::ast::Item::Interface(iface) if iface.name == word => {
                    return Some(self.create_definition_link(
                        origin_text,
                        origin_span,
                        uri,
                        text,
                        (iface.span.start, iface.span.end),
                        Some(&iface.name),
                    ));
                }
                syntra_syntax::ast::Item::Enum(en) if en.name == word => {
                    return Some(self.create_definition_link(
                        origin_text,
                        origin_span,
                        uri,
                        text,
                        (en.span.start, en.span.end),
                        Some(&en.name),
                    ));
                }
                syntra_syntax::ast::Item::Namespace(ns) => {
                    if ns.name == word {
                        return Some(self.create_definition_link(
                            origin_text,
                            origin_span,
                            uri,
                            text,
                            (ns.span.start, ns.span.end),
                            Some(&ns.name),
                        ));
                    }
                    if let Some(loc) = self.find_toplevel_definition_in_items(
                        origin_text,
                        origin_span,
                        uri,
                        text,
                        &ns.items,
                        word,
                    ) {
                        return Some(loc);
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn compute_document_symbols(&self, text: &str) -> Vec<JsonValue> {
        let mut symbols = Vec::new();

        if let Ok(prog) = syntra_syntax::parse(text) {
            for item in &prog.items {
                match item {
                    syntra_syntax::ast::Item::Function(f) => {
                        symbols.push(self.create_symbol_with_children(
                            &f.name,
                            12,
                            text,
                            f.span.start,
                            f.span.end,
                            Vec::new(),
                        ));
                    }
                    syntra_syntax::ast::Item::Class(cls) => {
                        let mut children = Vec::new();
                        for m in &cls.members {
                            match m {
                                syntra_syntax::ast::ClassMember::Field(field) => {
                                    children.push(self.create_symbol_with_children(
                                        &field.name,
                                        8,
                                        text,
                                        field.span.start,
                                        field.span.end,
                                        Vec::new(),
                                    ));
                                }
                                syntra_syntax::ast::ClassMember::Constructor(ctor) => {
                                    children.push(self.create_symbol_with_children(
                                        "new",
                                        9,
                                        text,
                                        ctor.span.start,
                                        ctor.span.end,
                                        Vec::new(),
                                    ));
                                }
                                syntra_syntax::ast::ClassMember::Method(method) => {
                                    children.push(self.create_symbol_with_children(
                                        &method.func.name,
                                        6,
                                        text,
                                        method.func.span.start,
                                        method.func.span.end,
                                        Vec::new(),
                                    ));
                                }
                            }
                        }
                        symbols.push(self.create_symbol_with_children(
                            &cls.name,
                            5,
                            text,
                            cls.span.start,
                            cls.span.end,
                            children,
                        ));
                    }
                    syntra_syntax::ast::Item::Interface(iface) => {
                        symbols.push(self.create_symbol_with_children(
                            &iface.name,
                            11,
                            text,
                            iface.span.start,
                            iface.span.end,
                            Vec::new(),
                        ));
                    }
                    syntra_syntax::ast::Item::Enum(en) => {
                        let mut children = Vec::new();
                        for v in &en.variants {
                            children.push(self.create_symbol_with_children(
                                &v.name,
                                22,
                                text,
                                v.span.start,
                                v.span.end,
                                Vec::new(),
                            ));
                        }
                        for m in &en.methods {
                            children.push(self.create_symbol_with_children(
                                &m.func.name,
                                6,
                                text,
                                m.func.span.start,
                                m.func.span.end,
                                Vec::new(),
                            ));
                        }
                        symbols.push(self.create_symbol_with_children(
                            &en.name,
                            10,
                            text,
                            en.span.start,
                            en.span.end,
                            children,
                        ));
                    }
                    syntra_syntax::ast::Item::Namespace(ns) => {
                        symbols.push(self.create_symbol_with_children(
                            &ns.name,
                            3,
                            text,
                            ns.span.start,
                            ns.span.end,
                            Vec::new(),
                        ));
                    }
                    _ => {}
                }
            }
        }

        symbols
    }

    fn compute_document_highlights(&self, text: &str, line: u32, col: u32) -> Vec<JsonValue> {
        let offset = position_to_offset(text, line, col);
        let Some(word) = extract_word_at(text, offset) else {
            return Vec::new();
        };
        if is_keyword(word) {
            return Vec::new();
        }
        let occs = if let Some(scope_span) = find_local_symbol_scope(text, offset, word) {
            find_identifier_occurrences_in_range(text, word, scope_span.start, scope_span.end, true)
        } else {
            find_identifier_occurrences(text, word)
        };
        occs.into_iter()
            .map(|(s, e)| {
                let (sl, sc) = offset_to_position(text, s);
                let (el, ec) = offset_to_position(text, e);
                let mut h = HashMap::new();
                h.insert("range".to_string(), make_range(sl, sc, el, ec));
                h.insert("kind".to_string(), JsonValue::Number(1.0));
                JsonValue::Object(h)
            })
            .collect()
    }

    fn compute_formatting(&self, text: &str) -> Vec<JsonValue> {
        let formatted = crate::fmt::format_source(text);
        if formatted == text {
            return Vec::new();
        }
        let (end_line, end_col) = offset_to_position(text, text.len());
        let mut edit = HashMap::new();
        edit.insert("range".to_string(), make_range(0, 0, end_line, end_col));
        edit.insert("newText".to_string(), JsonValue::String(formatted));
        vec![JsonValue::Object(edit)]
    }

    fn compute_folding_ranges(&self, text: &str) -> Vec<JsonValue> {
        let mut ranges = Vec::new();
        let mut brace_stack: Vec<u32> = Vec::new();
        let mut in_block_comment = false;
        let mut block_comment_start: Option<u32> = None;

        for (line_idx, raw_line) in text.lines().enumerate() {
            let line_num = line_idx as u32;
            let bytes = raw_line.as_bytes();
            let mut i = 0;
            let mut in_str = false;
            let mut escape = false;
            while i < bytes.len() {
                if in_block_comment {
                    if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                        in_block_comment = false;
                        if let Some(start_l) = block_comment_start.take() {
                            if line_num > start_l {
                                ranges.push(make_folding_range(start_l, line_num, Some("comment")));
                            }
                        }
                        i += 2;
                        continue;
                    }
                    i += 1;
                    continue;
                }
                let b = bytes[i];
                if in_str {
                    if escape {
                        escape = false;
                    } else if b == b'\\' {
                        escape = true;
                    } else if b == b'"' {
                        in_str = false;
                    }
                    i += 1;
                    continue;
                }
                if i + 1 < bytes.len() && b == b'/' && bytes[i + 1] == b'/' {
                    break;
                }
                if i + 1 < bytes.len() && b == b'/' && bytes[i + 1] == b'*' {
                    in_block_comment = true;
                    block_comment_start = Some(line_num);
                    i += 2;
                    continue;
                }
                if b == b'"' {
                    in_str = true;
                } else if b == b'{' {
                    brace_stack.push(line_num);
                } else if b == b'}' {
                    if let Some(start_l) = brace_stack.pop() {
                        if line_num > start_l {
                            ranges.push(make_folding_range(start_l, line_num, None));
                        }
                    }
                }
                i += 1;
            }
        }
        ranges
    }

    fn compute_signature_help(
        &self,
        uri: &str,
        text: &str,
        line: u32,
        col: u32,
    ) -> Option<JsonValue> {
        let offset = position_to_offset(text, line, col);
        let (callee_name, active_param) = find_enclosing_call(text, offset)?;

        let mut sig_label: Option<String> = None;
        let mut param_labels: Vec<String> = Vec::new();

        // 1. Built-in global functions
        match callee_name.as_str() {
            "println" => {
                sig_label = Some("func println(any value): void".to_string());
                param_labels = vec!["any value".to_string()];
            }
            "print" => {
                sig_label = Some("func print(any value): void".to_string());
                param_labels = vec!["any value".to_string()];
            }
            "readln" => {
                sig_label = Some("func readln(): string".to_string());
            }
            "abs" => {
                sig_label = Some("func abs(int | float x): int | float".to_string());
                param_labels = vec!["int | float x".to_string()];
            }
            _ => {}
        }

        // 2. Program & imported functions, methods (via receiver resolution), and constructors
        if sig_label.is_none() {
            let doc_ctx = self.resolve_document_context(Some(uri), text, offset);
            let all_progs = doc_ctx.all_progs();
            let enclosing_class = doc_ctx.enclosing_class.as_deref();
            let locals = &doc_ctx.locals;

            if !all_progs.is_empty() {
                let (resolved_cls, method_lookup_name): (Option<String>, &str) =
                    if let Some((recv_raw, member)) = callee_name.rsplit_once('.') {
                        let fake_chain = format!("{recv_raw}.");
                        let cls = extract_dot_chain_before(&fake_chain, fake_chain.len())
                            .and_then(|chain| {
                                resolve_chain_type(&chain, enclosing_class, locals, &all_progs)
                            })
                            .map(|r| r.type_name);
                        (cls, member)
                    } else {
                        (None, callee_name.as_str())
                    };

                if let Some((label, params)) = find_signature_in_programs(
                    &all_progs,
                    resolved_cls.as_deref(),
                    &callee_name,
                    method_lookup_name,
                ) {
                    sig_label = Some(label);
                    param_labels = params;
                }
            }
        }

        let label = sig_label?;
        let params_json: Vec<JsonValue> = param_labels
            .into_iter()
            .map(|pl| {
                let mut p = HashMap::new();
                p.insert("label".to_string(), JsonValue::String(pl));
                JsonValue::Object(p)
            })
            .collect();

        let mut sig_info = HashMap::new();
        sig_info.insert("label".to_string(), JsonValue::String(label));
        sig_info.insert("parameters".to_string(), JsonValue::Array(params_json));

        let mut res = HashMap::new();
        res.insert(
            "signatures".to_string(),
            JsonValue::Array(vec![JsonValue::Object(sig_info)]),
        );
        res.insert("activeSignature".to_string(), JsonValue::Number(0.0));
        res.insert(
            "activeParameter".to_string(),
            JsonValue::Number(active_param as f64),
        );
        Some(JsonValue::Object(res))
    }

    fn compute_code_actions(&self, uri: &str, text: &str, params: &JsonValue) -> Vec<JsonValue> {
        let mut actions = Vec::new();
        let Some(diags) = params
            .get("context")
            .and_then(|c| c.get("diagnostics"))
            .and_then(|d| d.as_array())
        else {
            return actions;
        };

        let stdlib_map = [
            ("App", "web"),
            ("Context", "web"),
            ("Route", "web"),
            ("Router", "web"),
            ("WebSocket", "web"),
            ("WebSocketHub", "web"),
            ("HttpRequest", "http"),
            ("HttpResponse", "http"),
            ("HttpServer", "http"),
            ("HttpClient", "http"),
            ("SqliteDb", "sqlite"),
            ("SqliteStmt", "sqlite"),
            ("SqliteParam", "sqlite"),
            ("PgClient", "postgres"),
            ("PgPool", "postgres"),
            ("PgParam", "postgres"),
            ("PgResult", "postgres"),
            ("JsonHelper", "json"),
            ("Hex", "crypto"),
            ("Base64", "crypto"),
            ("Sha256", "crypto"),
            ("Sha512", "crypto"),
            ("HmacSha256", "crypto"),
            ("Pbkdf2Sha256", "crypto"),
            ("HkdfSha256", "crypto"),
            ("ChaCha20Poly1305", "crypto"),
            ("Aes256Gcm", "crypto"),
            ("Ed25519", "crypto"),
            ("SecureRandom", "crypto"),
            ("ConstantTime", "crypto"),
            ("EmailAddress", "email"),
            ("EmailAttachment", "email"),
            ("EmailMessage", "email"),
            ("EmailParser", "email"),
            ("SmtpTransport", "email"),
            ("StringBuilder", "string_builder"),
            ("CliArgs", "cli"),
            ("CliParser", "cli"),
            ("DateTime", "datetime"),
            ("Regex", "regex"),
            ("RegexMatch", "regex"),
            ("Crc32", "compress"),
            ("Adler32", "compress"),
            ("LzCodec", "compress"),
        ];

        let mut offered_modules = std::collections::HashSet::new();
        for diag in diags {
            let msg = diag.get("message").and_then(|m| m.as_str()).unwrap_or("");
            for (sym, module_name) in stdlib_map {
                let already_imported = text.contains(&format!("import {module_name};"))
                    || text.contains(&format!("import \"{module_name}\";"))
                    || text.contains(&format!("import \"{module_name}.syn\";"));
                if msg.contains(sym)
                    && !already_imported
                    && offered_modules.insert(module_name.to_string())
                {
                    let mut edit = HashMap::new();
                    edit.insert("range".to_string(), make_range(0, 0, 0, 0));
                    edit.insert(
                        "newText".to_string(),
                        JsonValue::String(format!("import \"{module_name}\";\n")),
                    );
                    let mut changes = HashMap::new();
                    changes.insert(
                        uri.to_string(),
                        JsonValue::Array(vec![JsonValue::Object(edit)]),
                    );
                    let mut ws_edit = HashMap::new();
                    ws_edit.insert("changes".to_string(), JsonValue::Object(changes));

                    let mut action = HashMap::new();
                    action.insert(
                        "title".to_string(),
                        JsonValue::String(format!("Add 'import \"{module_name}\";'")),
                    );
                    action.insert(
                        "kind".to_string(),
                        JsonValue::String("quickfix".to_string()),
                    );
                    action.insert("edit".to_string(), JsonValue::Object(ws_edit));
                    actions.push(JsonValue::Object(action));
                }
            }
        }

        // Also offer auto-import quick fixes for declared workspace packages (e.g. kestrel, redis, jwt, storage, telemetry)
        if let Some(doc_path) = uri_to_path(uri) {
            let mut missing_syms: Vec<String> = Vec::new();
            for diag in diags {
                let msg = diag.get("message").and_then(|m| m.as_str()).unwrap_or("");
                if msg.contains("Undefined")
                    || msg.contains("Unknown type")
                    || msg.contains("not found")
                {
                    if let Some(q1) = msg.find('\'') {
                        if let Some(q2) = msg[q1 + 1..].find('\'') {
                            let sym = &msg[q1 + 1..q1 + 1 + q2];
                            if !sym.is_empty()
                                && sym.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                            {
                                missing_syms.push(sym.to_string());
                            }
                        }
                    }
                }
            }
            if !missing_syms.is_empty() {
                let (workspace_root, _) = Self::discover_stdlib_dirs(doc_path.parent());
                let pkg_roots =
                    Self::discover_workspace_package_roots(&doc_path, workspace_root.as_deref());
                for (pkg_name, _) in pkg_roots {
                    if text.contains(&format!("import \"{pkg_name}\";"))
                        || offered_modules.contains(&pkg_name)
                    {
                        continue;
                    }
                    let imp = syntra_syntax::ast::ImportDecl {
                        path: pkg_name.clone(),
                        kind: syntra_syntax::ast::ImportKind::Wildcard,
                        span: syntra_diagnostics::Span::default(),
                    };
                    let (loaded, _) = self.load_imported_programs_from_imports(uri, vec![imp]);
                    let has_match = loaded.iter().any(|(_, _, prog)| {
                        prog.items.iter().any(|item| {
                            syntra_frontend::item_name_and_visibility(item).is_some_and(
                                |(n, vis)| {
                                    vis == syntra_syntax::ast::Visibility::Public
                                        && missing_syms.iter().any(|s| s == n)
                                },
                            )
                        })
                    });
                    if has_match && offered_modules.insert(pkg_name.clone()) {
                        let mut edit = HashMap::new();
                        edit.insert("range".to_string(), make_range(0, 0, 0, 0));
                        edit.insert(
                            "newText".to_string(),
                            JsonValue::String(format!("import \"{pkg_name}\";\n")),
                        );
                        let mut changes = HashMap::new();
                        changes.insert(
                            uri.to_string(),
                            JsonValue::Array(vec![JsonValue::Object(edit)]),
                        );
                        let mut ws_edit = HashMap::new();
                        ws_edit.insert("changes".to_string(), JsonValue::Object(changes));

                        let mut action = HashMap::new();
                        action.insert(
                            "title".to_string(),
                            JsonValue::String(format!("Add 'import \"{pkg_name}\";'")),
                        );
                        action.insert(
                            "kind".to_string(),
                            JsonValue::String("quickfix".to_string()),
                        );
                        action.insert("edit".to_string(), JsonValue::Object(ws_edit));
                        actions.push(JsonValue::Object(action));
                    }
                }
            }
        }

        self.compute_rich_code_actions(uri, text, params, &mut actions);

        actions
    }

    fn create_location(
        &self,
        uri: &str,
        text: &str,
        start_byte: usize,
        end_byte: usize,
    ) -> JsonValue {
        let (s_line, s_col) = offset_to_position(text, start_byte.min(text.len()));
        let (e_line, e_col) = offset_to_position(text, end_byte.min(text.len()));

        let mut loc = HashMap::new();
        loc.insert("uri".to_string(), JsonValue::String(uri.to_string()));
        loc.insert(
            "range".to_string(),
            make_range(s_line, s_col, e_line, e_col),
        );

        JsonValue::Object(loc)
    }

    #[allow(clippy::too_many_arguments)]
    fn create_definition_link(
        &self,
        origin_text: &str,
        origin_span: (usize, usize),
        target_uri: &str,
        target_text: &str,
        target_full_span: (usize, usize),
        target_name: Option<&str>,
    ) -> JsonValue {
        let full_start = target_full_span.0.min(target_text.len());
        let full_end = target_full_span.1.max(full_start).min(target_text.len());

        if !self.supports_definition_link {
            return self.create_location(target_uri, target_text, full_start, full_end);
        }

        let (os_line, os_col) =
            offset_to_position(origin_text, origin_span.0.min(origin_text.len()));
        let (oe_line, oe_col) =
            offset_to_position(origin_text, origin_span.1.min(origin_text.len()));
        let (fs_line, fs_col) = offset_to_position(target_text, full_start);
        let (fe_line, fe_col) = offset_to_position(target_text, full_end);
        let target_range = make_range(fs_line, fs_col, fe_line, fe_col);

        let span_obj = syntra_diagnostics::Span::new(full_start, full_end);
        let sel_range = match target_name {
            Some(n) => find_name_in_span(target_text, span_obj, n)
                .or_else(|| find_decl_ident_in_span(target_text, span_obj))
                .map(|(l, c, len)| make_range(l, c, l, c + len))
                .unwrap_or_else(|| make_range(fs_line, fs_col, fs_line, fs_col)),
            None => make_range(fs_line, fs_col, fs_line, fs_col),
        };

        let mut link = HashMap::new();
        link.insert(
            "originSelectionRange".to_string(),
            make_range(os_line, os_col, oe_line, oe_col),
        );
        link.insert(
            "targetUri".to_string(),
            JsonValue::String(target_uri.to_string()),
        );
        link.insert("targetRange".to_string(), target_range);
        link.insert("targetSelectionRange".to_string(), sel_range);

        JsonValue::Array(vec![JsonValue::Object(link)])
    }

    fn create_symbol_with_children(
        &self,
        name: &str,
        kind: i64,
        text: &str,
        start_byte: usize,
        end_byte: usize,
        children: Vec<JsonValue>,
    ) -> JsonValue {
        let (s_line, s_col) = offset_to_position(text, start_byte.min(text.len()));
        let (e_line, e_col) = offset_to_position(text, end_byte.min(text.len()));
        let range = make_range(s_line, s_col, e_line, e_col);

        let sel_range = find_name_in_span(
            text,
            syntra_diagnostics::Span::new(start_byte, end_byte),
            name,
        )
        .map(|(l, c, len)| make_range(l, c, l, c + len))
        .unwrap_or_else(|| range.clone());

        let mut sym = HashMap::new();
        sym.insert("name".to_string(), JsonValue::String(name.to_string()));
        sym.insert("kind".to_string(), JsonValue::Number(kind as f64));
        sym.insert("range".to_string(), range);
        sym.insert("selectionRange".to_string(), sel_range);
        if !children.is_empty() {
            sym.insert("children".to_string(), JsonValue::Array(children));
        }

        JsonValue::Object(sym)
    }
}

const SEMANTIC_TOKEN_TYPES: &[&str] = &[
    "class",
    "interface",
    "enum",
    "enumMember",
    "namespace",
    "function",
    "method",
    "property",
    "parameter",
    "variable",
    "type",
    "keyword",
];

const SEMANTIC_TOKEN_MODIFIERS: &[&str] = &["declaration", "static", "readonly", "async"];

fn make_range(s_line: u32, s_col: u32, e_line: u32, e_col: u32) -> JsonValue {
    let mut start_pos = HashMap::new();
    start_pos.insert("line".to_string(), JsonValue::Number(s_line as f64));
    start_pos.insert("character".to_string(), JsonValue::Number(s_col as f64));
    let mut end_pos = HashMap::new();
    end_pos.insert("line".to_string(), JsonValue::Number(e_line as f64));
    end_pos.insert("character".to_string(), JsonValue::Number(e_col as f64));
    let mut range = HashMap::new();
    range.insert("start".to_string(), JsonValue::Object(start_pos));
    range.insert("end".to_string(), JsonValue::Object(end_pos));
    JsonValue::Object(range)
}

fn make_folding_range(start_line: u32, end_line: u32, kind: Option<&str>) -> JsonValue {
    let mut r = HashMap::new();
    r.insert(
        "startLine".to_string(),
        JsonValue::Number(start_line as f64),
    );
    r.insert("endLine".to_string(), JsonValue::Number(end_line as f64));
    if let Some(k) = kind {
        r.insert("kind".to_string(), JsonValue::String(k.to_string()));
    }
    JsonValue::Object(r)
}

pub fn uri_to_path(uri: &str) -> Option<std::path::PathBuf> {
    let raw = uri.strip_prefix("file://")?;
    let mut decoded_bytes = Vec::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                decoded_bytes.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        decoded_bytes.push(bytes[i]);
        i += 1;
    }
    let decoded = String::from_utf8(decoded_bytes).ok()?;
    // Handle Windows file URIs like /C:/path/to/file.syn -> C:/path/to/file.syn
    let normalized = if decoded.len() >= 3
        && decoded.as_bytes()[0] == b'/'
        && decoded.as_bytes()[1].is_ascii_alphabetic()
        && decoded.as_bytes()[2] == b':'
    {
        &decoded[1..]
    } else {
        decoded.as_str()
    };
    Some(std::path::PathBuf::from(normalized))
}

fn path_to_uri(path: &std::path::Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let prefix = if raw.starts_with('/') {
        "file://"
    } else {
        "file:///"
    };
    let mut out = String::from(prefix);
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~' | b':') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn is_keyword(word: &str) -> bool {
    matches!(
        word,
        "func"
            | "fn"
            | "class"
            | "interface"
            | "namespace"
            | "package"
            | "struct"
            | "enum"
            | "import"
            | "return"
            | "if"
            | "else"
            | "for"
            | "in"
            | "while"
            | "break"
            | "continue"
            | "match"
            | "select"
            | "case"
            | "default"
            | "new"
            | "this"
            | "super"
            | "extends"
            | "implements"
            | "override"
            | "public"
            | "private"
            | "static"
            | "const"
            | "let"
            | "mut"
            | "extern"
            | "custom"
            | "async"
            | "await"
            | "try"
            | "catch"
            | "finally"
            | "throw"
            | "true"
            | "false"
            | "null"
            | "int"
            | "float"
            | "bool"
            | "string"
            | "void"
    )
}

fn find_decl_ident_in_span(text: &str, span: syntra_diagnostics::Span) -> Option<(u32, u32, u32)> {
    let start = span.start.min(text.len());
    let end = span.end.min(text.len());
    if start >= end {
        return None;
    }
    let slice = &text[start..end];
    let header = slice.split('\n').next().unwrap_or(slice);
    let bytes = header.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && !(bytes[i].is_ascii_alphabetic() || bytes[i] == b'_') {
            i += 1;
        }
        let tok_start = i;
        while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
            i += 1;
        }
        if tok_start == i {
            break;
        }
        let tok = &header[tok_start..i];
        if matches!(
            tok,
            "public"
                | "private"
                | "static"
                | "override"
                | "async"
                | "extern"
                | "func"
                | "fn"
                | "class"
                | "custom"
                | "struct"
                | "enum"
                | "interface"
                | "namespace"
                | "const"
        ) {
            continue;
        }
        let (line, col) = offset_to_position(text, start + tok_start);
        return Some((line, col, tok.encode_utf16().count() as u32));
    }
    None
}

fn sanitize_internal_mangled_names(msg: &str) -> String {
    if !msg.contains("__priv_") {
        return msg.to_string();
    }
    let bytes = msg.as_bytes();
    let mut out = String::with_capacity(msg.len());
    let mut notes: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if msg[i..].starts_with("__priv_") {
            let prefix_end = i + "__priv_".len();
            if let Some(&kind_b) = bytes.get(prefix_end) {
                if matches!(kind_b, b'f' | b'p' | b's') {
                    let mut j = prefix_end + 1;
                    let digits_start = j;
                    while j < bytes.len() && bytes[j].is_ascii_digit() {
                        j += 1;
                    }
                    if j > digits_start && bytes.get(j) == Some(&b'_') {
                        let name_start = j + 1;
                        let mut k = name_start;
                        while k < bytes.len()
                            && (bytes[k].is_ascii_alphanumeric() || bytes[k] == b'_')
                        {
                            k += 1;
                        }
                        if k > name_start {
                            let orig = &msg[name_start..k];
                            out.push_str(orig);
                            let note = match kind_b {
                                b's' => format!(
                                    "'{orig}' is not in your selective import list — add '{orig}' to import {{ ... }}"
                                ),
                                b'p' => format!(
                                    "'{orig}' is package-private in its defining package"
                                ),
                                _ => format!("'{orig}' is file-private in its defining module"),
                            };
                            if !notes.contains(&note) {
                                notes.push(note);
                            }
                            i = k;
                            continue;
                        }
                    }
                }
            }
        }
        let ch = msg[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    if !notes.is_empty() {
        out.push_str(" (note: ");
        out.push_str(&notes.join("; "));
        out.push(')');
    }
    out
}

fn find_name_in_span(
    text: &str,
    span: syntra_diagnostics::Span,
    name: &str,
) -> Option<(u32, u32, u32)> {
    let start = span.start.min(text.len());
    let end = span.end.min(text.len());
    if start >= end || name.is_empty() {
        return None;
    }
    let bytes = text.as_bytes();
    let nbytes = name.as_bytes();
    let nlen = nbytes.len();
    let mut i = start;
    while i + nlen <= end {
        if &bytes[i..i + nlen] == nbytes {
            let before_ok =
                i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            let after_ok = i + nlen >= bytes.len()
                || !(bytes[i + nlen].is_ascii_alphanumeric() || bytes[i + nlen] == b'_');
            if before_ok && after_ok {
                let (line, col) = offset_to_position(text, i);
                return Some((line, col, name.encode_utf16().count() as u32));
            }
        }
        i += 1;
    }
    None
}

fn find_local_symbol_scope(
    text: &str,
    offset: usize,
    word: &str,
) -> Option<syntra_diagnostics::Span> {
    // Do not treat `obj.word` member access as a local variable occurrence.
    if let Some((word_start, _, _)) = extract_word_span_at(text, offset) {
        if text[..word_start].trim_end().ends_with('.') {
            return None;
        }
    }
    if let Some(prog) = parse_with_recovery(text, offset) {
        let (_, locals) = collect_scope_at_offset(&prog, offset, &[&prog]);
        if locals.iter().any(|l| l.name == word) {
            return find_enclosing_callable_span(&prog.items, offset);
        }
        return None;
    }
    // Recovery fallback when another function in the file has a syntax error:
    // locate the enclosing top-level/class callable block around `offset` and parse just that callable.
    let bytes = text.as_bytes();
    let clamped = offset.min(bytes.len());
    // Scan backward for the opening brace of the enclosing function/method/constructor.
    let mut depth = 0i32;
    let mut open_brace = None;
    let mut i = clamped;
    while i > 0 {
        i -= 1;
        match bytes[i] {
            b'}' => depth += 1,
            b'{' => {
                if depth == 0 {
                    // Check if the line before `{` looks like a callable header (`func`/`fn`/`new`).
                    let line_start = text[..i].rfind('\n').map_or(0, |n| n + 1);
                    let header = text[line_start..i].trim();
                    if header.contains("func ")
                        || header.contains("fn ")
                        || header.starts_with("new(")
                        || header.contains(" new(")
                    {
                        open_brace = Some((line_start, i));
                        break;
                    }
                    // Continue outward past inner `if`/`while`/`for` blocks.
                } else {
                    depth -= 1;
                }
            }
            _ => {}
        }
    }
    let (fn_start, brace_pos) = open_brace?;
    let mut d = 0i32;
    let mut fn_end = bytes.len();
    for (idx, &b) in bytes.iter().enumerate().skip(brace_pos) {
        if b == b'{' {
            d += 1;
        } else if b == b'}' {
            d -= 1;
            if d == 0 {
                fn_end = idx + 1;
                break;
            }
        }
    }
    if clamped < fn_start || clamped > fn_end {
        return None;
    }
    let slice = &text[fn_start..fn_end];
    let sub_prog = syntra_syntax::parse(slice).ok()?;
    let rel_offset = clamped.saturating_sub(fn_start);
    let (_, locals) = collect_scope_at_offset(&sub_prog, rel_offset, &[&sub_prog]);
    if locals.iter().any(|l| l.name == word) {
        Some(syntra_diagnostics::Span::new(fn_start, fn_end))
    } else {
        None
    }
}

fn find_enclosing_callable_span(
    items: &[syntra_syntax::ast::Item],
    offset: usize,
) -> Option<syntra_diagnostics::Span> {
    for item in items {
        match item {
            syntra_syntax::ast::Item::Function(f)
                if f.span.start <= offset && offset <= f.span.end =>
            {
                return Some(f.span);
            }
            syntra_syntax::ast::Item::Class(cls)
                if cls.span.start <= offset && offset <= cls.span.end =>
            {
                for m in &cls.members {
                    match m {
                        syntra_syntax::ast::ClassMember::Constructor(ctor)
                            if ctor.span.start <= offset && offset <= ctor.span.end =>
                        {
                            return Some(ctor.span);
                        }
                        syntra_syntax::ast::ClassMember::Method(method)
                            if method.func.span.start <= offset
                                && offset <= method.func.span.end =>
                        {
                            return Some(method.func.span);
                        }
                        _ => {}
                    }
                }
            }
            syntra_syntax::ast::Item::Namespace(ns)
                if ns.span.start <= offset && offset <= ns.span.end =>
            {
                if let Some(span) = find_enclosing_callable_span(&ns.items, offset) {
                    return Some(span);
                }
            }
            _ => {}
        }
    }
    None
}

fn find_identifier_occurrences(text: &str, word: &str) -> Vec<(usize, usize)> {
    find_identifier_occurrences_in_range(text, word, 0, text.len(), false)
}

fn find_identifier_occurrences_in_range(
    text: &str,
    word: &str,
    range_start: usize,
    range_end: usize,
    skip_dot_members: bool,
) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let wbytes = word.as_bytes();
    let wlen = wbytes.len();
    if wlen == 0 || bytes.len() < wlen {
        return out;
    }

    let mut i = 0;
    let mut in_str = false;
    let mut in_interp_str = false;
    let mut interp_brace_depth = 0usize;
    let mut in_interp_inner_str = false;
    let mut escape = false;
    let mut in_line_comment = false;
    let mut block_comment_depth = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if in_line_comment {
            if b == b'\n' {
                in_line_comment = false;
            }
            i += 1;
            continue;
        }
        if block_comment_depth > 0 {
            if i + 1 < bytes.len() && b == b'/' && bytes[i + 1] == b'*' {
                block_comment_depth += 1;
                i += 2;
                continue;
            }
            if i + 1 < bytes.len() && b == b'*' && bytes[i + 1] == b'/' {
                block_comment_depth -= 1;
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }
        if in_str {
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if in_interp_str {
            if interp_brace_depth == 0 {
                if escape {
                    escape = false;
                    i += 1;
                    continue;
                }
                if b == b'\\' {
                    escape = true;
                    i += 1;
                    continue;
                }
                if i + 1 < bytes.len() && b == b'{' && bytes[i + 1] == b'{' {
                    i += 2;
                    continue;
                }
                if i + 1 < bytes.len() && b == b'}' && bytes[i + 1] == b'}' {
                    i += 2;
                    continue;
                }
                if b == b'{' {
                    interp_brace_depth = 1;
                    i += 1;
                    continue;
                }
                if b == b'"' {
                    in_interp_str = false;
                }
                i += 1;
                continue;
            } else if in_interp_inner_str {
                if escape {
                    escape = false;
                } else if b == b'\\' {
                    escape = true;
                } else if b == b'"' {
                    in_interp_inner_str = false;
                }
                i += 1;
                continue;
            } else if b == b'"' {
                in_interp_inner_str = true;
                i += 1;
                continue;
            } else if b == b'{' {
                interp_brace_depth += 1;
                i += 1;
                continue;
            } else if b == b'}' {
                interp_brace_depth -= 1;
                i += 1;
                continue;
            }
            // Fall through to match identifiers inside `$"...{expr}..."`!
        } else {
            if i + 1 < bytes.len() && b == b'/' && bytes[i + 1] == b'/' {
                in_line_comment = true;
                i += 2;
                continue;
            }
            if i + 1 < bytes.len() && b == b'/' && bytes[i + 1] == b'*' {
                block_comment_depth = 1;
                i += 2;
                continue;
            }
            if i + 1 < bytes.len() && b == b'$' && bytes[i + 1] == b'"' {
                in_interp_str = true;
                interp_brace_depth = 0;
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = true;
                i += 1;
                continue;
            }
        }

        if i >= range_start
            && i + wlen <= range_end
            && i + wlen <= bytes.len()
            && &bytes[i..i + wlen] == wbytes
        {
            let before_ok =
                i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            let after_ok = i + wlen == bytes.len()
                || !(bytes[i + wlen].is_ascii_alphanumeric() || bytes[i + wlen] == b'_');
            let dot_member = skip_dot_members && text[..i].trim_end().ends_with('.');
            if before_ok && after_ok && !dot_member {
                out.push((i, i + wlen));
                i += wlen;
                continue;
            }
        }
        i += 1;
    }

    out
}

fn find_enclosing_call(text: &str, offset: usize) -> Option<(String, u32)> {
    let before = &text[..offset.min(text.len())];
    let bytes = before.as_bytes();
    let mut stack: Vec<(String, u32)> = Vec::new();
    let mut i = 0;
    let mut in_str = false;
    let mut escape = false;
    let mut in_line_comment = false;
    let mut in_block_comment = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_line_comment {
            if b == b'\n' {
                in_line_comment = false;
            }
            i += 1;
            continue;
        }
        if in_block_comment {
            if i + 1 < bytes.len() && b == b'*' && bytes[i + 1] == b'/' {
                in_block_comment = false;
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }
        if in_str {
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if i + 1 < bytes.len() && b == b'/' && bytes[i + 1] == b'/' {
            in_line_comment = true;
            i += 2;
            continue;
        }
        if i + 1 < bytes.len() && b == b'/' && bytes[i + 1] == b'*' {
            in_block_comment = true;
            i += 2;
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'(' => {
                let mut end = i;
                while end > 0 && bytes[end - 1].is_ascii_whitespace() {
                    end -= 1;
                }
                let mut start = end;
                while start > 0
                    && (bytes[start - 1].is_ascii_alphanumeric()
                        || bytes[start - 1] == b'_'
                        || bytes[start - 1] == b'.'
                        || bytes[start - 1] == b'?'
                        || bytes[start - 1] == b'!')
                {
                    start -= 1;
                }
                let callee = before[start..end].trim().to_string();
                stack.push((callee, 0));
            }
            b')' => {
                stack.pop();
            }
            b',' => {
                if let Some((_, commas)) = stack.last_mut() {
                    *commas += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }

    stack.into_iter().rev().find(|(c, _)| !c.is_empty())
}

#[derive(Clone)]
struct LocalBinding {
    name: String,
    type_name: String,
    generic_args: Vec<String>,
    is_array: bool,
    is_nullable: bool,
    is_const: bool,
    is_param: bool,
    span: syntra_diagnostics::Span,
}

struct ResolvedReceiver {
    type_name: String,
    generic_args: Vec<String>,
    is_array: bool,
    is_nullable: bool,
    is_static_access: bool,
    is_this: bool,
}

struct DocumentContext {
    current: Option<(String, String, syntra_syntax::ast::Program)>,
    imported: LoadedProgramList,
    enclosing_class: Option<String>,
    locals: Vec<LocalBinding>,
    import_set: std::collections::HashSet<String>,
}

impl DocumentContext {
    fn iter_sources(&self) -> impl Iterator<Item = (&str, &str, &syntra_syntax::ast::Program)> {
        self.current
            .iter()
            .chain(self.imported.iter())
            .map(|(u, s, p)| (u.as_str(), s.as_str(), p))
    }

    fn all_progs(&self) -> Vec<&syntra_syntax::ast::Program> {
        let mut out = Vec::with_capacity(self.imported.len() + usize::from(self.current.is_some()));
        if let Some((_, _, ref p)) = self.current {
            out.push(p);
        }
        for (_, _, p) in self.imported.iter() {
            out.push(p);
        }
        out
    }
}

struct ChainSegment {
    name: String,
    generic_args: Vec<String>,
    is_call: bool,
    is_indexed: bool,
    is_new: bool,
}

fn format_binding_type(
    type_name: &str,
    generic_args: &[String],
    is_array: bool,
    is_nullable: bool,
) -> String {
    let mut s = if !generic_args.is_empty() && !type_name.contains('<') {
        format!("{type_name}<{}>", generic_args.join(", "))
    } else {
        type_name.to_string()
    };
    if is_array && !s.ends_with("[]") {
        s.push_str("[]");
    }
    if is_nullable && !s.ends_with('?') {
        s.push('?');
    }
    s
}

fn type_ref_to_parts(ty: &syntra_syntax::ast::TypeRef) -> (String, Vec<String>, bool, bool) {
    let is_arr = ty.is_array || ty.array_dims > 0;
    if ty.fn_params.is_some() {
        return (format_type_ref(ty), Vec::new(), is_arr, ty.is_nullable);
    }
    let gen_args: Vec<String> = ty.generic_args.iter().map(format_type_ref).collect();
    (ty.name.clone(), gen_args, is_arr, ty.is_nullable)
}

fn parse_type_str_parts(raw: &str) -> (String, Vec<String>, bool, bool) {
    let mut s = raw.trim();
    let mut is_nullable = false;
    let mut is_array = false;
    loop {
        if let Some(stripped) = s.strip_suffix('?') {
            is_nullable = true;
            s = stripped.trim_end();
        } else if let Some(stripped) = s.strip_suffix("[]") {
            is_array = true;
            s = stripped.trim_end();
        } else {
            break;
        }
    }
    let mut generic_args = Vec::new();
    let base_raw = if let Some(lt) = s.find('<') {
        if s.ends_with('>') && lt + 1 < s.len() {
            let inner = &s[lt + 1..s.len() - 1];
            for part in split_top_level_commas(inner) {
                let pt = part.trim();
                if !pt.is_empty() {
                    generic_args.push(pt.to_string());
                }
            }
            s[..lt].trim()
        } else {
            s
        }
    } else {
        s
    };
    let base = if base_raw.contains('.') && !base_raw.contains("=>") {
        base_raw.replace('.', "_")
    } else {
        base_raw.to_string()
    };
    (base, generic_args, is_array, is_nullable)
}

fn substitute_type_ref_parts(
    ty: &syntra_syntax::ast::TypeRef,
    generic_params: &[String],
    generic_args: &[String],
) -> (String, Vec<String>, bool, bool) {
    let (base, mut args, is_arr, is_null) = type_ref_to_parts(ty);
    if generic_params.is_empty() || generic_args.is_empty() {
        return (base, args, is_arr, is_null);
    }
    if let Some(idx) = generic_params.iter().position(|p| p == &base) {
        if let Some(concrete) = generic_args.get(idx) {
            let (cb, ca, carr, cnull) = parse_type_str_parts(concrete);
            return (cb, ca, is_arr || carr, is_null || cnull);
        }
    }
    for a in &mut args {
        if let Some(idx) = generic_params.iter().position(|p| p == a) {
            if let Some(concrete) = generic_args.get(idx) {
                *a = concrete.clone();
            }
        }
    }
    (base, args, is_arr, is_null)
}

fn format_substituted_type_ref(
    ty: &syntra_syntax::ast::TypeRef,
    generic_params: &[String],
    generic_args: &[String],
) -> String {
    if generic_params.is_empty() || generic_args.is_empty() {
        return format_type_ref(ty);
    }
    let (b, a, is_arr, is_null) = substitute_type_ref_parts(ty, generic_params, generic_args);
    format_binding_type(&b, &a, is_arr, is_null)
}

fn format_type_ref(ty: &syntra_syntax::ast::TypeRef) -> String {
    let base = if let Some(ref fn_params) = ty.fn_params {
        let p = fn_params
            .iter()
            .map(format_type_ref)
            .collect::<Vec<_>>()
            .join(", ");
        let r = ty
            .fn_return
            .as_deref()
            .map_or_else(|| "void".to_string(), format_type_ref);
        format!("({p}) => {r}")
    } else if !ty.generic_args.is_empty() {
        let args = ty
            .generic_args
            .iter()
            .map(format_type_ref)
            .collect::<Vec<_>>()
            .join(", ");
        format!("{}<{args}>", ty.name)
    } else {
        ty.name.clone()
    };
    if !ty.postfix_mods.is_empty() {
        let mut s = if ty.fn_params.is_some() {
            format!("({base})")
        } else {
            base
        };
        for m in &ty.postfix_mods {
            match m {
                syntra_syntax::ast::TypePostfix::Array => s.push_str("[]"),
                syntra_syntax::ast::TypePostfix::Nullable => s.push('?'),
            }
        }
        return s;
    }
    let dims = if ty.array_dims > 0 {
        ty.array_dims
    } else if ty.is_array {
        1
    } else {
        0
    };
    let mut s = base;
    for _ in 0..dims {
        s.push_str("[]");
    }
    if ty.is_nullable {
        s.push('?');
    }
    s
}

fn extract_import_decls_from_text(text: &str) -> Vec<syntra_syntax::ast::ImportDecl> {
    let mut decls = Vec::new();
    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with("//") || trimmed.starts_with("/*") {
            continue;
        }
        if !trimmed.starts_with("import") {
            continue;
        }
        let line_with_semi = if trimmed.ends_with(';') {
            trimmed.to_string()
        } else {
            format!("{trimmed};")
        };
        if let Ok(prog) = syntra_syntax::parse(&line_with_semi) {
            for item in prog.items {
                if let syntra_syntax::ast::Item::Import(imp) = item {
                    decls.push(imp);
                }
            }
            continue;
        }
        let Some(rest) = trimmed.strip_prefix("import") else {
            continue;
        };
        if !rest.starts_with(char::is_whitespace) {
            continue;
        }
        let rest = rest.trim();
        if let Some(after_q) = rest.strip_prefix('"') {
            if let Some(end_q) = after_q.find('"') {
                let path = &after_q[..end_q];
                if !path.is_empty() {
                    decls.push(syntra_syntax::ast::ImportDecl {
                        path: path.to_string(),
                        kind: syntra_syntax::ast::ImportKind::Wildcard,
                        span: syntra_diagnostics::Span::default(),
                    });
                }
            }
        } else {
            let ident = rest
                .trim_end_matches(';')
                .split_whitespace()
                .next()
                .unwrap_or("");
            if !ident.is_empty()
                && ident
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '/' || c == '.')
            {
                decls.push(syntra_syntax::ast::ImportDecl {
                    path: ident.to_string(),
                    kind: syntra_syntax::ast::ImportKind::Wildcard,
                    span: syntra_diagnostics::Span::default(),
                });
            }
        }
    }
    decls
}

fn is_keyword_token(word: &str) -> bool {
    matches!(
        word,
        "if" | "else"
            | "while"
            | "for"
            | "return"
            | "throw"
            | "try"
            | "catch"
            | "finally"
            | "func"
            | "fn"
            | "async"
            | "await"
            | "class"
            | "custom"
            | "struct"
            | "interface"
            | "namespace"
            | "import"
            | "new"
            | "public"
            | "private"
            | "static"
            | "override"
            | "extends"
            | "implements"
            | "const"
            | "break"
            | "continue"
            | "in"
            | "true"
            | "false"
            | "select"
            | "case"
            | "default"
            | "extern"
            | "this"
            | "super"
    )
}

fn is_valid_type_head(tok: &str) -> bool {
    let mut s = tok.trim();
    loop {
        if let Some(stripped) = s.strip_suffix('?') {
            s = stripped.trim_end();
        } else if let Some(stripped) = s.strip_suffix("[]") {
            s = stripped.trim_end();
        } else {
            break;
        }
    }
    let base = s.split('<').next().unwrap_or("").trim();
    if base.is_empty() {
        return false;
    }
    if matches!(
        base,
        "int" | "float" | "bool" | "string" | "any" | "void" | "auto" | "func" | "fn"
    ) {
        return true;
    }
    if is_keyword_token(base) {
        return false;
    }
    // Support both `User` and aliased `r.RedisConfig`
    let last_seg = base.rsplit('.').next().unwrap_or(base);
    if last_seg.is_empty() || is_keyword_token(last_seg) {
        return false;
    }
    last_seg
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_uppercase())
}

#[allow(clippy::type_complexity)]
fn parse_type_and_name_pair(segment: &str) -> Option<(String, Vec<String>, bool, bool, String)> {
    let s = segment.trim().trim_start_matches("const ").trim();
    if s.is_empty() {
        return None;
    }
    // Walk to find the last identifier token (the variable/param name)
    let bytes = s.as_bytes();
    let mut end = bytes.len();
    while end > 0 && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    let name_end = end;
    while end > 0 && (bytes[end - 1].is_ascii_alphanumeric() || bytes[end - 1] == b'_') {
        end -= 1;
    }
    let name = &s[end..name_end];
    if name.is_empty()
        || !name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        || is_keyword_token(name)
    {
        return None;
    }
    let type_part = s[..end].trim();
    if type_part.is_empty() || !is_valid_type_head(type_part) {
        return None;
    }
    let (base, generic_args, is_array, is_nullable) = parse_type_str_parts(type_part);
    if base.is_empty() {
        return None;
    }
    Some((base, generic_args, is_array, is_nullable, name.to_string()))
}

/// Lightweight brace-scoped lexical scanner used as a safety net when AST recovery
/// cannot parse the cursor's enclosing statement or falls back to a cached AST.
fn scan_lexical_locals_before(text: &str, offset: usize) -> (Option<String>, Vec<LocalBinding>) {
    let clamped = offset.min(text.len());
    let prefix = &text[..clamped];

    // Track active brace scopes; each scope holds bindings declared inside it.
    let mut scopes: Vec<(Option<String>, Vec<LocalBinding>)> = vec![(None, Vec::new())];
    let mut pending_params: Vec<LocalBinding> = Vec::new();
    let mut pending_class: Option<String> = None;

    let mut cur_offset = 0usize;
    for raw_line in prefix.split_inclusive('\n') {
        let line_len = raw_line.len();
        let line = raw_line.trim_end_matches(['\r', '\n']);
        let trimmed = line.trim();
        let line_span = syntra_diagnostics::Span::new(cur_offset, cur_offset + line_len);

        // Strip trailing single-line comment outside strings
        let code = strip_line_comment(trimmed);

        if let Some(after_cls) = code
            .strip_prefix("class ")
            .or_else(|| code.strip_prefix("custom "))
        {
            let cls_name = after_cls
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()
                .unwrap_or("");
            if !cls_name.is_empty() {
                pending_class = Some(cls_name.to_string());
            }
        }

        // Extract typed parameters from `func ...(...)`, `new(...)`, or `(Type param) => {`
        if code.contains('(')
            && (code.contains("func ")
                || code.contains("fn ")
                || code.contains("new(")
                || code.contains("=>"))
        {
            let mut search_from = 0usize;
            while let Some(rel_open) = code[search_from..].find('(') {
                let open_idx = search_from + rel_open;
                // Find matching ')'
                let mut depth = 0i32;
                let mut close_idx = None;
                for (i, ch) in code[open_idx..].char_indices() {
                    match ch {
                        '(' => depth += 1,
                        ')' => {
                            depth -= 1;
                            if depth == 0 {
                                close_idx = Some(open_idx + i);
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                let Some(c_idx) = close_idx else {
                    search_from = open_idx + 1;
                    continue;
                };
                let after = code[c_idx + 1..].trim_start();
                let is_param_list =
                    after.starts_with("=>") || after.starts_with(':') || after.starts_with('{');
                if is_param_list {
                    let inner = &code[open_idx + 1..c_idx];
                    for part in split_top_level_commas(inner) {
                        if let Some((ty, gen_args, is_arr, is_null, pname)) =
                            parse_type_and_name_pair(part)
                        {
                            pending_params.push(LocalBinding {
                                name: pname,
                                type_name: ty,
                                generic_args: gen_args,
                                is_array: is_arr,
                                is_nullable: is_null,
                                is_const: false,
                                is_param: true,
                                span: line_span,
                            });
                        }
                    }
                }
                search_from = c_idx + 1;
            }
        }

        // Extract local variable declarations `Type varName = ...` or `const Type varName = ...`
        if let Some(lhs) = code.split('=').next() {
            if code.contains('=')
                && !code.contains("==")
                && !lhs.contains('(')
                && !lhs.contains("=>")
                && !lhs.trim_start().starts_with("return")
                && !lhs.trim_start().starts_with("if")
                && !lhs.trim_start().starts_with("while")
            {
                let is_const = lhs.trim_start().starts_with("const ");
                if let Some((ty, gen_args, is_arr, is_null, vname)) = parse_type_and_name_pair(lhs)
                {
                    if let Some((_, cur_bindings)) = scopes.last_mut() {
                        cur_bindings.push(LocalBinding {
                            name: vname,
                            type_name: ty,
                            generic_args: gen_args,
                            is_array: is_arr,
                            is_nullable: is_null,
                            is_const,
                            is_param: false,
                            span: line_span,
                        });
                    }
                }
            }
        }

        // Update brace stack (outside string literals)
        let mut in_str = false;
        let mut esc = false;
        for ch in code.chars() {
            if in_str {
                if esc {
                    esc = false;
                } else if ch == '\\' {
                    esc = true;
                } else if ch == '"' {
                    in_str = false;
                }
                continue;
            }
            match ch {
                '"' => in_str = true,
                '{' => {
                    let cls = pending_class.take();
                    let params = std::mem::take(&mut pending_params);
                    scopes.push((cls, params));
                }
                '}' => {
                    if scopes.len() > 1 {
                        scopes.pop();
                    }
                }
                _ => {}
            }
        }
        if !code.contains('{') && !code.ends_with(',') {
            pending_class = None;
            if !code.contains("=>") && !code.contains("func ") && !code.contains("fn ") {
                pending_params.clear();
            }
        }

        cur_offset += line_len;
    }

    let mut enclosing_class = None;
    let mut locals = Vec::new();
    for (cls, bindings) in scopes {
        if cls.is_some() {
            enclosing_class = cls;
        }
        locals.extend(bindings);
    }
    (enclosing_class, locals)
}

fn strip_line_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_str = false;
    let mut esc = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_str = true;
        } else if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            return line[..i].trim_end();
        }
        i += 1;
    }
    line
}

fn split_top_level_commas(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut angle = 0i32;
    let mut paren = 0i32;
    let mut bracket = 0i32;
    for (i, ch) in s.char_indices() {
        match ch {
            '<' => angle += 1,
            '>' => angle = (angle - 1).max(0),
            '(' => paren += 1,
            ')' => paren = (paren - 1).max(0),
            '[' => bracket += 1,
            ']' => bracket = (bracket - 1).max(0),
            ',' if angle == 0 && paren == 0 && bracket == 0 => {
                parts.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    if start <= s.len() {
        parts.push(&s[start..]);
    }
    parts
}

fn is_builtin_receiver_type(name: &str) -> bool {
    matches!(
        name,
        "string"
            | "String"
            | "Map"
            | "Channel"
            | "Task"
            | "ThreadPool"
            | "Mutex"
            | "AtomicInt"
            | "Crypto"
            | "Dir"
            | "Signal"
            | "TcpListener"
            | "TcpStream"
            | "IoPoller"
            | "Sqlite"
            | "System"
            | "Math"
            | "File"
            | "Json"
            | "Error"
            | "StackFrame"
            | "NullReferenceError"
            | "IndexOutOfBoundsError"
            | "DivisionByZeroError"
            | "ValueError"
            | "IoError"
            | "NetworkError"
            | "TimeoutError"
            | "DatabaseError"
    )
}

fn has_type_or_namespace_in_items(items: &[syntra_syntax::ast::Item], name: &str) -> bool {
    for item in items {
        match item {
            syntra_syntax::ast::Item::Class(c) if c.name == name => return true,
            syntra_syntax::ast::Item::Interface(i) if i.name == name => return true,
            syntra_syntax::ast::Item::Enum(e) if e.name == name => return true,
            syntra_syntax::ast::Item::Namespace(ns) => {
                if ns.name == name || has_type_or_namespace_in_items(&ns.items, name) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn has_type_or_namespace_in_programs(progs: &[&syntra_syntax::ast::Program], name: &str) -> bool {
    progs
        .iter()
        .any(|p| has_type_or_namespace_in_items(&p.items, name))
}

fn collect_member_completions_in_items<F>(
    items: &[syntra_syntax::ast::Item],
    cls_name: &str,
    res: &ResolvedReceiver,
    auto_edits: Option<&Vec<JsonValue>>,
    found_user_type: &mut bool,
    next_parent: &mut Option<String>,
    push_unique: &mut F,
) where
    F: FnMut(&str, &str, i64, Option<&str>, Option<Vec<JsonValue>>),
{
    for item in items {
        match item {
            syntra_syntax::ast::Item::Class(cls) if cls.name == cls_name => {
                *found_user_type = true;
                if let Some(ref ext) = cls.extends {
                    *next_parent = Some(ext.clone());
                }
                for m in &cls.members {
                    match m {
                        syntra_syntax::ast::ClassMember::Method(method) => {
                            if res.is_static_access && !method.is_static {
                                continue;
                            }
                            if !res.is_static_access && method.is_static {
                                continue;
                            }
                            if !method.is_public && !res.is_this {
                                continue;
                            }
                            let params_str = method
                                .func
                                .params
                                .iter()
                                .map(|param| {
                                    format!(
                                        "{} {}",
                                        format_substituted_type_ref(
                                            &param.ty,
                                            &cls.generic_params,
                                            &res.generic_args
                                        ),
                                        param.name
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join(", ");
                            let ret_str = method.func.return_type.as_ref().map_or_else(
                                || "void".to_string(),
                                |rt| {
                                    format_substituted_type_ref(
                                        rt,
                                        &cls.generic_params,
                                        &res.generic_args,
                                    )
                                },
                            );
                            let vis = if method.is_public {
                                "public"
                            } else {
                                "private"
                            };
                            let st = if method.is_static { " static" } else { "" };
                            push_unique(
                                &method.func.name,
                                &format!(
                                    "{vis}{st} func {}({params_str}): {ret_str}",
                                    method.func.name
                                ),
                                2,
                                method.func.doc.as_deref(),
                                auto_edits.cloned(),
                            );
                        }
                        syntra_syntax::ast::ClassMember::Field(field) => {
                            if res.is_static_access && !field.is_static {
                                continue;
                            }
                            if !res.is_static_access && field.is_static {
                                continue;
                            }
                            if !field.is_public && !res.is_this {
                                continue;
                            }
                            let vis = if field.is_public { "public" } else { "private" };
                            let st = if field.is_static { " static" } else { "" };
                            let ty = format_substituted_type_ref(
                                &field.ty,
                                &cls.generic_params,
                                &res.generic_args,
                            );
                            push_unique(
                                &field.name,
                                &format!("{vis}{st} {ty} {}", field.name),
                                5,
                                field.doc.as_deref(),
                                auto_edits.cloned(),
                            );
                        }
                        _ => {}
                    }
                }
            }
            syntra_syntax::ast::Item::Interface(iface) if iface.name == cls_name => {
                *found_user_type = true;
                for sig in &iface.methods {
                    let params_str = sig
                        .params
                        .iter()
                        .map(|param| format!("{} {}", format_type_ref(&param.ty), param.name))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let ret_str = sig
                        .return_type
                        .as_ref()
                        .map_or_else(|| "void".to_string(), format_type_ref);
                    push_unique(
                        &sig.name,
                        &format!("func {}({params_str}): {ret_str}", sig.name),
                        2,
                        sig.doc.as_deref(),
                        auto_edits.cloned(),
                    );
                }
            }
            syntra_syntax::ast::Item::Enum(en) if en.name == cls_name => {
                *found_user_type = true;
                if res.is_static_access {
                    for v in &en.variants {
                        let detail = if v.fields.is_empty() {
                            format!("{}.{}", en.name, v.name)
                        } else {
                            let fs: Vec<String> = v
                                .fields
                                .iter()
                                .map(|f| format!("{} {}", format_type_ref(&f.ty), f.name))
                                .collect();
                            format!("{}.{}({})", en.name, v.name, fs.join(", "))
                        };
                        push_unique(&v.name, &detail, 20, v.doc.as_deref(), auto_edits.cloned());
                    }
                    for m in &en.methods {
                        if !m.is_static {
                            continue;
                        }
                        let params_str = m
                            .func
                            .params
                            .iter()
                            .map(|p| format!("{} {}", format_type_ref(&p.ty), p.name))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let ret_str = m
                            .func
                            .return_type
                            .as_ref()
                            .map_or_else(|| "void".to_string(), format_type_ref);
                        push_unique(
                            &m.func.name,
                            &format!("static func {}({params_str}): {ret_str}", m.func.name),
                            2,
                            m.func.doc.as_deref(),
                            auto_edits.cloned(),
                        );
                    }
                } else {
                    for m in &en.methods {
                        if m.is_static {
                            continue;
                        }
                        let params_str = m
                            .func
                            .params
                            .iter()
                            .map(|p| format!("{} {}", format_type_ref(&p.ty), p.name))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let ret_str = m
                            .func
                            .return_type
                            .as_ref()
                            .map_or_else(|| "void".to_string(), format_type_ref);
                        push_unique(
                            &m.func.name,
                            &format!("func {}({params_str}): {ret_str}", m.func.name),
                            2,
                            m.func.doc.as_deref(),
                            auto_edits.cloned(),
                        );
                    }
                    push_unique(
                        "toString",
                        "toString(): string",
                        2,
                        Some("Formats enum variant as a string."),
                        auto_edits.cloned(),
                    );
                }
            }
            syntra_syntax::ast::Item::Namespace(ns) => {
                if ns.name == cls_name {
                    *found_user_type = true;
                    for sub in &ns.items {
                        match sub {
                            syntra_syntax::ast::Item::Function(f) => {
                                let params_str = f
                                    .params
                                    .iter()
                                    .map(|p| format!("{} {}", format_type_ref(&p.ty), p.name))
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                let ret_str = f
                                    .return_type
                                    .as_ref()
                                    .map_or_else(|| "void".to_string(), format_type_ref);
                                push_unique(
                                    &f.name,
                                    &format!("func {}({params_str}): {ret_str}", f.name),
                                    3,
                                    f.doc.as_deref(),
                                    auto_edits.cloned(),
                                );
                            }
                            syntra_syntax::ast::Item::Class(c) => {
                                push_unique(
                                    &c.name,
                                    &format!("class {}", c.name),
                                    7,
                                    c.doc.as_deref(),
                                    auto_edits.cloned(),
                                );
                            }
                            syntra_syntax::ast::Item::Interface(i) => {
                                push_unique(
                                    &i.name,
                                    &format!("interface {}", i.name),
                                    8,
                                    i.doc.as_deref(),
                                    auto_edits.cloned(),
                                );
                            }
                            syntra_syntax::ast::Item::Namespace(inner_ns) => {
                                push_unique(
                                    &inner_ns.name,
                                    &format!("namespace {}", inner_ns.name),
                                    9,
                                    inner_ns.doc.as_deref(),
                                    auto_edits.cloned(),
                                );
                            }
                            _ => {}
                        }
                    }
                }
                collect_member_completions_in_items(
                    &ns.items,
                    cls_name,
                    res,
                    auto_edits,
                    found_user_type,
                    next_parent,
                    push_unique,
                );
            }
            _ => {}
        }
    }

    // Aliased module access (`import "pkg" as a;` -> `a.`): surface `<alias>_<Symbol>` members
    if res.is_static_access {
        let alias_prefix = format!("{cls_name}_");
        for item in items {
            match item {
                syntra_syntax::ast::Item::Class(c) => {
                    if let Some(short) = c.name.strip_prefix(&alias_prefix) {
                        if !short.is_empty() && !short.starts_with("__priv_") {
                            *found_user_type = true;
                            push_unique(
                                short,
                                &format!("class {short}"),
                                7,
                                c.doc.as_deref(),
                                auto_edits.cloned(),
                            );
                        }
                    }
                }
                syntra_syntax::ast::Item::Interface(i) => {
                    if let Some(short) = i.name.strip_prefix(&alias_prefix) {
                        if !short.is_empty() && !short.starts_with("__priv_") {
                            *found_user_type = true;
                            push_unique(
                                short,
                                &format!("interface {short}"),
                                8,
                                i.doc.as_deref(),
                                auto_edits.cloned(),
                            );
                        }
                    }
                }
                syntra_syntax::ast::Item::Enum(e) => {
                    if let Some(short) = e.name.strip_prefix(&alias_prefix) {
                        if !short.is_empty() && !short.starts_with("__priv_") {
                            *found_user_type = true;
                            push_unique(
                                short,
                                &format!("enum {short}"),
                                13,
                                e.doc.as_deref(),
                                auto_edits.cloned(),
                            );
                        }
                    }
                }
                syntra_syntax::ast::Item::Function(f) => {
                    if let Some(short) = f.name.strip_prefix(&alias_prefix) {
                        if !short.is_empty() && !short.starts_with("__priv_") {
                            *found_user_type = true;
                            let params_str = f
                                .params
                                .iter()
                                .map(|p| format!("{} {}", format_type_ref(&p.ty), p.name))
                                .collect::<Vec<_>>()
                                .join(", ");
                            let ret_str = f
                                .return_type
                                .as_ref()
                                .map_or_else(|| "void".to_string(), format_type_ref);
                            push_unique(
                                short,
                                &format!("func {short}({params_str}): {ret_str}"),
                                3,
                                f.doc.as_deref(),
                                auto_edits.cloned(),
                            );
                        }
                    }
                }
                syntra_syntax::ast::Item::Namespace(ns) => {
                    if let Some(short) = ns.name.strip_prefix(&alias_prefix) {
                        if !short.is_empty() && !short.starts_with("__priv_") {
                            *found_user_type = true;
                            push_unique(
                                short,
                                &format!("namespace {short}"),
                                9,
                                ns.doc.as_deref(),
                                auto_edits.cloned(),
                            );
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

fn collect_toplevel_completions_in_items<F>(
    items: &[syntra_syntax::ast::Item],
    auto_import_mod: Option<&str>,
    push_unique: &mut F,
) where
    F: FnMut(&str, &str, i64, Option<&str>, Option<Vec<JsonValue>>),
{
    let suffix = auto_import_mod
        .map(|m| format!(" (import \"{m}\")"))
        .unwrap_or_default();
    let edits = auto_import_mod.map(LspServer::make_auto_import_edit);

    for item in items {
        if auto_import_mod.is_some() {
            if let Some((_, vis)) = syntra_frontend::item_name_and_visibility(item) {
                if vis != syntra_syntax::ast::Visibility::Public {
                    continue;
                }
            }
        }
        match item {
            syntra_syntax::ast::Item::Function(f) => {
                if f.name.starts_with("__priv_") {
                    continue;
                }
                let params_str = f
                    .params
                    .iter()
                    .map(|param| format!("{} {}", format_type_ref(&param.ty), param.name))
                    .collect::<Vec<_>>()
                    .join(", ");
                let ret_str = f
                    .return_type
                    .as_ref()
                    .map_or_else(|| "void".to_string(), format_type_ref);
                push_unique(
                    &f.name,
                    &format!("func {}({params_str}): {ret_str}{suffix}", f.name),
                    3,
                    f.doc.as_deref(),
                    edits.clone(),
                );
            }
            syntra_syntax::ast::Item::Class(c) => {
                if c.name.starts_with("__priv_") {
                    continue;
                }
                push_unique(
                    &c.name,
                    &format!("class {}{suffix}", c.name),
                    7,
                    c.doc.as_deref(),
                    edits.clone(),
                );
            }
            syntra_syntax::ast::Item::Interface(i) => {
                if i.name.starts_with("__priv_") {
                    continue;
                }
                push_unique(
                    &i.name,
                    &format!("interface {}{suffix}", i.name),
                    8,
                    i.doc.as_deref(),
                    edits.clone(),
                );
            }
            syntra_syntax::ast::Item::Enum(e) => {
                if e.name.starts_with("__priv_") {
                    continue;
                }
                push_unique(
                    &e.name,
                    &format!("enum {}{suffix}", e.name),
                    13,
                    e.doc.as_deref(),
                    edits.clone(),
                );
            }
            syntra_syntax::ast::Item::Namespace(ns) => {
                if ns.name.starts_with("__priv_") {
                    continue;
                }
                push_unique(
                    &ns.name,
                    &format!("namespace {}{suffix}", ns.name),
                    9,
                    ns.doc.as_deref(),
                    edits.clone(),
                );
                if auto_import_mod.is_none() {
                    collect_toplevel_completions_in_items(&ns.items, None, push_unique);
                }
            }
            syntra_syntax::ast::Item::ExternFunc(ext) => {
                let params_str = ext
                    .params
                    .iter()
                    .map(|param| format!("{} {}", format_type_ref(&param.ty), param.name))
                    .collect::<Vec<_>>()
                    .join(", ");
                let ret_str = ext
                    .return_type
                    .as_ref()
                    .map_or_else(|| "void".to_string(), format_type_ref);
                push_unique(
                    &ext.name,
                    &format!(
                        "extern \"{}\" func {}({params_str}): {ret_str}{suffix}",
                        ext.abi, ext.name
                    ),
                    3,
                    ext.doc.as_deref(),
                    edits.clone(),
                );
            }
            _ => {}
        }
    }
}

fn find_signature_in_programs(
    all_progs: &[&syntra_syntax::ast::Program],
    resolved_cls: Option<&str>,
    callee_name: &str,
    method_lookup_name: &str,
) -> Option<(String, Vec<String>)> {
    if let Some(target_cls) = resolved_cls {
        let mut cur_cls = Some(target_cls.to_string());
        let mut visited = std::collections::HashSet::new();
        while let Some(cls_name) = cur_cls {
            if !visited.insert(cls_name.clone()) {
                break;
            }
            let mut next_parent: Option<String> = None;
            for p in all_progs {
                if let Some(found) = find_member_sig_in_items(
                    &p.items,
                    &cls_name,
                    method_lookup_name,
                    &mut next_parent,
                ) {
                    return Some(found);
                }
            }
            cur_cls = next_parent;
        }
        return None;
    }

    for p in all_progs {
        if let Some(found) = find_callable_sig_in_items(&p.items, callee_name) {
            return Some(found);
        }
    }
    None
}

fn find_member_sig_in_items(
    items: &[syntra_syntax::ast::Item],
    cls_name: &str,
    method_lookup_name: &str,
    next_parent: &mut Option<String>,
) -> Option<(String, Vec<String>)> {
    for item in items {
        match item {
            syntra_syntax::ast::Item::Class(cls) if cls.name == cls_name => {
                if let Some(ref ext) = cls.extends {
                    *next_parent = Some(ext.clone());
                }
                for m in &cls.members {
                    if let syntra_syntax::ast::ClassMember::Method(method) = m {
                        if method.func.name == method_lookup_name {
                            let param_labels: Vec<String> = method
                                .func
                                .params
                                .iter()
                                .map(|param| {
                                    format!("{} {}", format_type_ref(&param.ty), param.name)
                                })
                                .collect();
                            let ret = method
                                .func
                                .return_type
                                .as_ref()
                                .map_or_else(|| "void".to_string(), format_type_ref);
                            let label = format!(
                                "{}.{}({}): {}",
                                cls.name,
                                method.func.name,
                                param_labels.join(", "),
                                ret
                            );
                            return Some((label, param_labels));
                        }
                    }
                }
            }
            syntra_syntax::ast::Item::Interface(iface) if iface.name == cls_name => {
                for sig in &iface.methods {
                    if sig.name == method_lookup_name {
                        let param_labels: Vec<String> = sig
                            .params
                            .iter()
                            .map(|param| format!("{} {}", format_type_ref(&param.ty), param.name))
                            .collect();
                        let ret = sig
                            .return_type
                            .as_ref()
                            .map_or_else(|| "void".to_string(), format_type_ref);
                        let label = format!(
                            "{}.{}({}): {}",
                            iface.name,
                            sig.name,
                            param_labels.join(", "),
                            ret
                        );
                        return Some((label, param_labels));
                    }
                }
            }
            syntra_syntax::ast::Item::Enum(en) if en.name == cls_name => {
                for v in &en.variants {
                    if v.name == method_lookup_name && !v.fields.is_empty() {
                        let param_labels: Vec<String> = v
                            .fields
                            .iter()
                            .map(|f| format!("{} {}", format_type_ref(&f.ty), f.name))
                            .collect();
                        let label = format!("{}.{}({})", en.name, v.name, param_labels.join(", "));
                        return Some((label, param_labels));
                    }
                }
                for method in &en.methods {
                    if method.func.name == method_lookup_name {
                        let param_labels: Vec<String> = method
                            .func
                            .params
                            .iter()
                            .map(|param| format!("{} {}", format_type_ref(&param.ty), param.name))
                            .collect();
                        let ret = method
                            .func
                            .return_type
                            .as_ref()
                            .map_or_else(|| "void".to_string(), format_type_ref);
                        let label = format!(
                            "{}.{}({}): {}",
                            en.name,
                            method.func.name,
                            param_labels.join(", "),
                            ret
                        );
                        return Some((label, param_labels));
                    }
                }
            }
            syntra_syntax::ast::Item::Namespace(ns) => {
                if ns.name == cls_name {
                    if let Some(found) = find_callable_sig_in_items(&ns.items, method_lookup_name) {
                        return Some(found);
                    }
                }
                if let Some(found) =
                    find_member_sig_in_items(&ns.items, cls_name, method_lookup_name, next_parent)
                {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    // Aliased function / constructor signature (`a.connect(`, `new a.Client(`)
    let prefixed = format!("{cls_name}_{method_lookup_name}");
    for item in items {
        match item {
            syntra_syntax::ast::Item::Function(f) if f.name == prefixed => {
                let param_labels: Vec<String> = f
                    .params
                    .iter()
                    .map(|param| format!("{} {}", format_type_ref(&param.ty), param.name))
                    .collect();
                let ret = f
                    .return_type
                    .as_ref()
                    .map_or_else(|| "void".to_string(), format_type_ref);
                let label = format!(
                    "func {cls_name}.{method_lookup_name}({}): {}",
                    param_labels.join(", "),
                    ret
                );
                return Some((label, param_labels));
            }
            syntra_syntax::ast::Item::Class(cls) if cls.name == prefixed => {
                for m in &cls.members {
                    if let syntra_syntax::ast::ClassMember::Constructor(ctor) = m {
                        let param_labels: Vec<String> = ctor
                            .params
                            .iter()
                            .map(|param| format!("{} {}", format_type_ref(&param.ty), param.name))
                            .collect();
                        let label = format!(
                            "{cls_name}.{method_lookup_name}.new({})",
                            param_labels.join(", ")
                        );
                        return Some((label, param_labels));
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn find_callable_sig_in_items(
    items: &[syntra_syntax::ast::Item],
    callee_name: &str,
) -> Option<(String, Vec<String>)> {
    for item in items {
        match item {
            syntra_syntax::ast::Item::Function(f) if f.name == callee_name => {
                let param_labels: Vec<String> = f
                    .params
                    .iter()
                    .map(|param| format!("{} {}", format_type_ref(&param.ty), param.name))
                    .collect();
                let ret = f
                    .return_type
                    .as_ref()
                    .map_or_else(|| "void".to_string(), format_type_ref);
                let label = format!("func {}({}): {}", f.name, param_labels.join(", "), ret);
                return Some((label, param_labels));
            }
            syntra_syntax::ast::Item::Class(cls) => {
                if cls.name == callee_name {
                    for m in &cls.members {
                        if let syntra_syntax::ast::ClassMember::Constructor(ctor) = m {
                            let param_labels: Vec<String> = ctor
                                .params
                                .iter()
                                .map(|param| {
                                    format!("{} {}", format_type_ref(&param.ty), param.name)
                                })
                                .collect();
                            let label = format!("{}.new({})", cls.name, param_labels.join(", "));
                            return Some((label, param_labels));
                        }
                    }
                }
                for m in &cls.members {
                    if let syntra_syntax::ast::ClassMember::Method(method) = m {
                        if method.func.name == callee_name {
                            let param_labels: Vec<String> = method
                                .func
                                .params
                                .iter()
                                .map(|param| {
                                    format!("{} {}", format_type_ref(&param.ty), param.name)
                                })
                                .collect();
                            let ret = method
                                .func
                                .return_type
                                .as_ref()
                                .map_or_else(|| "void".to_string(), format_type_ref);
                            let label = format!(
                                "{}.{}({}): {}",
                                cls.name,
                                method.func.name,
                                param_labels.join(", "),
                                ret
                            );
                            return Some((label, param_labels));
                        }
                    }
                }
            }
            syntra_syntax::ast::Item::Namespace(ns) => {
                if let Some(found) = find_callable_sig_in_items(&ns.items, callee_name) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

fn parse_with_recovery(text: &str, offset: usize) -> Option<syntra_syntax::ast::Program> {
    if let Ok(prog) = syntra_syntax::parse(text) {
        return Some(prog);
    }
    let clamped = offset.min(text.len());
    let line_start = text[..clamped].rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[clamped..]
        .find('\n')
        .map_or(text.len(), |i| clamped + i);

    // Fallback 0 (surgical): strip just a trailing `.` / `.partialIdent` at the cursor
    // so mid-expression completions like `foo(ctx.)` or `string s = ctx.` keep the full AST!
    {
        let before = &text[..clamped];
        let trimmed_ident = before.trim_end_matches(|ch: char| ch.is_alphanumeric() || ch == '_');
        if let Some(without_dot) = trimmed_ident.strip_suffix('.') {
            let clean_prefix = without_dot.trim_end_matches(['?', '!']);
            let dot_pos = clean_prefix.len();
            let mut repaired = String::with_capacity(text.len() + 2);
            repaired.push_str(&text[..dot_pos]);
            repaired.push_str(&" ".repeat(clamped - dot_pos));
            repaired.push_str(&text[clamped..]);
            if let Ok(prog) = syntra_syntax::parse(&repaired) {
                return Some(prog);
            }
            // If the line still lacks a terminating `;`, try appending `;` right after the removed dot.
            let mut repaired_semi = String::with_capacity(text.len() + 2);
            repaired_semi.push_str(&text[..dot_pos]);
            repaired_semi.push(';');
            repaired_semi.push_str(&" ".repeat((clamped - dot_pos).saturating_sub(1)));
            repaired_semi.push_str(&text[clamped..]);
            if let Ok(prog) = syntra_syntax::parse(&repaired_semi) {
                return Some(prog);
            }
        }
    }

    // Fallback 1: blank the cursor line (handles standalone `    ctx.`)
    let mut patched = String::with_capacity(text.len());
    patched.push_str(&text[..line_start]);
    patched.push_str(&" ".repeat(line_end.saturating_sub(line_start)));
    patched.push_str(&text[line_end..]);
    if let Ok(prog) = syntra_syntax::parse(&patched) {
        return Some(prog);
    }

    // Fallback 2: preserve structural braces and parentheses on the cursor line
    let mut brace_preserving = String::with_capacity(text.len());
    brace_preserving.push_str(&text[..line_start]);
    for ch in text[line_start..line_end].chars() {
        if matches!(ch, '{' | '}' | '(' | ')') {
            brace_preserving.push(ch);
        } else {
            brace_preserving.push(' ');
        }
    }
    brace_preserving.push_str(&text[line_end..]);
    if let Ok(prog) = syntra_syntax::parse(&brace_preserving) {
        return Some(prog);
    }

    // Fallback 3: sanitize incomplete lines anywhere in the buffer (e.g. `    hero.`)
    // without destroying multi-line calls, fluent chains (`}).tag(...)`), or `+` continuations,
    // and close any unclosed blocks so AST scopes remain available mid-edit.
    for blank_cursor_line in [false, true] {
        let mut sanitized = String::with_capacity(text.len() + 16);
        let mut open_braces = 0i32;
        let mut cur_offset = 0usize;
        for raw_line in text.split_inclusive('\n') {
            let line_len = raw_line.len();
            let line_body = raw_line.trim_end_matches(['\r', '\n']);
            let line_ending = &raw_line[line_body.len()..];
            let trimmed = line_body.trim();
            let is_cursor_line = cur_offset <= clamped && clamped <= cur_offset + line_len;
            let looks_incomplete = (blank_cursor_line && is_cursor_line)
                || trimmed.ends_with('.')
                || (!trimmed.is_empty()
                    && !trimmed.starts_with("//")
                    && !trimmed.starts_with("/*")
                    && !trimmed.starts_with('*')
                    && !trimmed.ends_with(';')
                    && !trimmed.ends_with('{')
                    && !trimmed.ends_with('}')
                    && !trimmed.ends_with(',')
                    && !trimmed.ends_with(')')
                    && !trimmed.ends_with('(')
                    && !trimmed.ends_with(']')
                    && !trimmed.ends_with('[')
                    && !trimmed.ends_with('+')
                    && !trimmed.ends_with("&&")
                    && !trimmed.ends_with("||"));

            if looks_incomplete {
                for ch in line_body.chars() {
                    if ch == '{' {
                        open_braces += 1;
                        sanitized.push('{');
                    } else if ch == '}' {
                        open_braces -= 1;
                        sanitized.push('}');
                    } else {
                        for _ in 0..ch.len_utf8() {
                            sanitized.push(' ');
                        }
                    }
                }
                sanitized.push_str(line_ending);
            } else {
                for ch in raw_line.chars() {
                    if ch == '{' {
                        open_braces += 1;
                    } else if ch == '}' {
                        open_braces -= 1;
                    }
                }
                sanitized.push_str(raw_line);
            }
            cur_offset += line_len;
        }
        while open_braces > 0 {
            sanitized.push_str("\n}");
            open_braces -= 1;
        }
        if let Ok(prog) = syntra_syntax::parse(&sanitized) {
            return Some(prog);
        }
    }
    None
}

fn infer_type_from_expr(
    expr: &syntra_syntax::ast::Expr,
    enclosing_class: Option<&str>,
    locals: &[LocalBinding],
    all_progs: &[&syntra_syntax::ast::Program],
) -> (String, Vec<String>, bool, bool) {
    match expr {
        syntra_syntax::ast::Expr::New {
            class_name,
            generic_args,
            ..
        } => (
            class_name.clone(),
            generic_args.iter().map(format_type_ref).collect(),
            false,
            false,
        ),
        syntra_syntax::ast::Expr::Integer(_, _) => ("int".to_string(), Vec::new(), false, false),
        syntra_syntax::ast::Expr::Float(_, _) => ("float".to_string(), Vec::new(), false, false),
        syntra_syntax::ast::Expr::BoolLit(_, _) => ("bool".to_string(), Vec::new(), false, false),
        syntra_syntax::ast::Expr::StringLit(_, _) => {
            ("string".to_string(), Vec::new(), false, false)
        }
        syntra_syntax::ast::Expr::Null(_) => ("null".to_string(), Vec::new(), false, true),
        syntra_syntax::ast::Expr::NonNullAssert { expr, .. } => {
            let (ty, gen_args, is_arr, _) =
                infer_type_from_expr(expr, enclosing_class, locals, all_progs);
            (ty, gen_args, is_arr, false)
        }
        syntra_syntax::ast::Expr::NullCoalesce { left, right, .. } => {
            let (lt, lg, la, _) = infer_type_from_expr(left, enclosing_class, locals, all_progs);
            if lt != "null" && lt != "any" {
                (lt, lg, la, false)
            } else {
                infer_type_from_expr(right, enclosing_class, locals, all_progs)
            }
        }
        syntra_syntax::ast::Expr::SafeIndex { array, .. } => {
            let (ty, gen_args, is_arr, _) =
                infer_type_from_expr(array, enclosing_class, locals, all_progs);
            if is_arr {
                (ty, gen_args, false, true)
            } else {
                ("any".to_string(), Vec::new(), false, true)
            }
        }
        syntra_syntax::ast::Expr::SafeMemberAccess { .. }
        | syntra_syntax::ast::Expr::SafeCall { .. } => {
            let mut chain = Vec::new();
            if expr_to_chain(expr, &mut chain, false) {
                if let Some(res) = resolve_chain_type(&chain, enclosing_class, locals, all_progs) {
                    return (res.type_name, res.generic_args, res.is_array, true);
                }
            }
            ("any".to_string(), Vec::new(), false, true)
        }
        syntra_syntax::ast::Expr::This(_) => (
            enclosing_class.unwrap_or("any").to_string(),
            Vec::new(),
            false,
            false,
        ),
        syntra_syntax::ast::Expr::Variable(name, _) => {
            if let Some(b) = locals.iter().rev().find(|l| &l.name == name) {
                (
                    b.type_name.clone(),
                    b.generic_args.clone(),
                    b.is_array,
                    b.is_nullable,
                )
            } else {
                ("any".to_string(), Vec::new(), false, false)
            }
        }
        syntra_syntax::ast::Expr::ArrayLit { elements, .. } => {
            if let Some(first) = elements.first() {
                let (elem_ty, elem_gen, _, _) =
                    infer_type_from_expr(first, enclosing_class, locals, all_progs);
                (elem_ty, elem_gen, true, false)
            } else {
                ("any".to_string(), Vec::new(), true, false)
            }
        }
        syntra_syntax::ast::Expr::Index { array, .. } => {
            let (ty, gen_args, is_arr, _) =
                infer_type_from_expr(array, enclosing_class, locals, all_progs);
            if is_arr {
                (ty, gen_args, false, false)
            } else if ty == "string" {
                ("string".to_string(), Vec::new(), false, false)
            } else {
                ("any".to_string(), Vec::new(), false, false)
            }
        }
        syntra_syntax::ast::Expr::Await { expr, .. } => {
            let (ty, gen_args, is_arr, is_null) =
                infer_type_from_expr(expr, enclosing_class, locals, all_progs);
            if ty == "Task" && !is_arr {
                if let Some(inner) = gen_args.first() {
                    return parse_type_str_parts(inner);
                }
            }
            (ty, gen_args, is_arr, is_null)
        }
        syntra_syntax::ast::Expr::Call { callee, .. } => {
            let mut chain = Vec::new();
            if expr_to_chain(callee, &mut chain, true) {
                if let Some(res) = resolve_chain_type(&chain, enclosing_class, locals, all_progs) {
                    return (
                        res.type_name,
                        res.generic_args,
                        res.is_array,
                        res.is_nullable,
                    );
                }
            }
            ("any".to_string(), Vec::new(), false, false)
        }
        syntra_syntax::ast::Expr::MemberAccess { .. } => {
            let mut chain = Vec::new();
            if expr_to_chain(expr, &mut chain, false) {
                if let Some(res) = resolve_chain_type(&chain, enclosing_class, locals, all_progs) {
                    return (
                        res.type_name,
                        res.generic_args,
                        res.is_array,
                        res.is_nullable,
                    );
                }
            }
            ("any".to_string(), Vec::new(), false, false)
        }
        syntra_syntax::ast::Expr::Binary {
            op, left, right, ..
        } => {
            use syntra_syntax::ast::BinaryOp;
            match op {
                BinaryOp::EqualEqual
                | BinaryOp::NotEqual
                | BinaryOp::Less
                | BinaryOp::LessEqual
                | BinaryOp::Greater
                | BinaryOp::GreaterEqual
                | BinaryOp::And
                | BinaryOp::Or => ("bool".to_string(), Vec::new(), false, false),
                _ => {
                    let (lt, _, _, _) =
                        infer_type_from_expr(left, enclosing_class, locals, all_progs);
                    let (rt, _, _, _) =
                        infer_type_from_expr(right, enclosing_class, locals, all_progs);
                    if lt == "string" || rt == "string" {
                        ("string".to_string(), Vec::new(), false, false)
                    } else if lt == "float" || rt == "float" {
                        ("float".to_string(), Vec::new(), false, false)
                    } else if lt == "int" || rt == "int" {
                        ("int".to_string(), Vec::new(), false, false)
                    } else {
                        ("any".to_string(), Vec::new(), false, false)
                    }
                }
            }
        }
        syntra_syntax::ast::Expr::Lambda {
            params,
            body_expr,
            body_block,
            ..
        } => {
            let mut inner_locals = locals.to_vec();
            for p in params {
                let (pt, pg, pa, pn) = type_ref_to_parts(&p.ty);
                inner_locals.push(LocalBinding {
                    name: p.name.clone(),
                    type_name: pt,
                    generic_args: pg,
                    is_array: pa,
                    is_nullable: pn,
                    is_const: false,
                    is_param: true,
                    span: p.span,
                });
            }
            let p_str = params
                .iter()
                .map(|p| format_type_ref(&p.ty))
                .collect::<Vec<_>>()
                .join(", ");
            let ret_str = if let Some(be) = body_expr {
                let (rt, rg, is_arr, is_null) =
                    infer_type_from_expr(be, enclosing_class, &inner_locals, all_progs);
                format_binding_type(&rt, &rg, is_arr, is_null)
            } else if let Some(block) = body_block {
                infer_block_return_type(block, enclosing_class, &inner_locals, all_progs)
            } else {
                "void".to_string()
            };
            (format!("({p_str}) => {ret_str}"), Vec::new(), false, false)
        }
        _ => ("any".to_string(), Vec::new(), false, false),
    }
}

fn infer_block_return_type(
    block: &syntra_syntax::ast::Block,
    enclosing_class: Option<&str>,
    locals: &[LocalBinding],
    all_progs: &[&syntra_syntax::ast::Program],
) -> String {
    for stmt in &block.statements {
        if let syntra_syntax::ast::Stmt::Return { value: Some(v), .. } = stmt {
            let (rt, rg, is_arr, is_null) =
                infer_type_from_expr(v, enclosing_class, locals, all_progs);
            return format_binding_type(&rt, &rg, is_arr, is_null);
        }
    }
    "void".to_string()
}

fn expr_to_chain(
    expr: &syntra_syntax::ast::Expr,
    out: &mut Vec<ChainSegment>,
    is_call: bool,
) -> bool {
    match expr {
        syntra_syntax::ast::Expr::Variable(name, _) => {
            out.push(ChainSegment {
                name: name.clone(),
                generic_args: Vec::new(),
                is_call,
                is_indexed: false,
                is_new: false,
            });
            true
        }
        syntra_syntax::ast::Expr::This(_) => {
            out.push(ChainSegment {
                name: "this".to_string(),
                generic_args: Vec::new(),
                is_call: false,
                is_indexed: false,
                is_new: false,
            });
            true
        }
        syntra_syntax::ast::Expr::Super(_) => {
            out.push(ChainSegment {
                name: "super".to_string(),
                generic_args: Vec::new(),
                is_call: false,
                is_indexed: false,
                is_new: false,
            });
            true
        }
        syntra_syntax::ast::Expr::New {
            class_name,
            generic_args,
            ..
        } => {
            out.push(ChainSegment {
                name: class_name.clone(),
                generic_args: generic_args.iter().map(format_type_ref).collect(),
                is_call: true,
                is_indexed: false,
                is_new: true,
            });
            true
        }
        syntra_syntax::ast::Expr::MemberAccess { object, member, .. }
        | syntra_syntax::ast::Expr::SafeMemberAccess { object, member, .. } => {
            if !expr_to_chain(object, out, false) {
                return false;
            }
            out.push(ChainSegment {
                name: member.clone(),
                generic_args: Vec::new(),
                is_call,
                is_indexed: false,
                is_new: false,
            });
            true
        }
        syntra_syntax::ast::Expr::SafeCall { object, member, .. } => {
            if !expr_to_chain(object, out, false) {
                return false;
            }
            out.push(ChainSegment {
                name: member.clone(),
                generic_args: Vec::new(),
                is_call: true,
                is_indexed: false,
                is_new: false,
            });
            true
        }
        syntra_syntax::ast::Expr::NonNullAssert { expr, .. } => expr_to_chain(expr, out, is_call),
        syntra_syntax::ast::Expr::Call { callee, .. } => expr_to_chain(callee, out, true),
        syntra_syntax::ast::Expr::Index { array, .. }
        | syntra_syntax::ast::Expr::SafeIndex { array, .. } => {
            if !expr_to_chain(array, out, false) {
                return false;
            }
            if let Some(last) = out.last_mut() {
                last.is_indexed = true;
            }
            true
        }
        _ => false,
    }
}

fn collect_expr_locals(
    expr: &syntra_syntax::ast::Expr,
    offset: usize,
    enclosing_class: Option<&str>,
    all_progs: &[&syntra_syntax::ast::Program],
    out: &mut Vec<LocalBinding>,
) {
    match expr {
        syntra_syntax::ast::Expr::Lambda {
            params,
            body_expr,
            body_block,
            span,
        } => {
            let in_lambda = (span.start <= offset && offset <= span.end)
                || body_block
                    .as_ref()
                    .is_some_and(|b| b.span.start <= offset && offset <= b.span.end)
                || body_expr
                    .as_ref()
                    .is_some_and(|e| e.span().start <= offset && offset <= e.span().end);
            if in_lambda {
                for p in params {
                    let (pt, pg, pa, pn) = type_ref_to_parts(&p.ty);
                    out.push(LocalBinding {
                        name: p.name.clone(),
                        type_name: pt,
                        generic_args: pg,
                        is_array: pa,
                        is_nullable: pn,
                        is_const: false,
                        is_param: true,
                        span: p.span,
                    });
                }
                if let Some(block) = body_block {
                    collect_block_locals(block, offset, enclosing_class, all_progs, out);
                }
                if let Some(e) = body_expr {
                    collect_expr_locals(e, offset, enclosing_class, all_progs, out);
                }
            }
        }
        syntra_syntax::ast::Expr::Call { callee, args, .. } => {
            collect_expr_locals(callee, offset, enclosing_class, all_progs, out);
            for arg in args {
                collect_expr_locals(arg, offset, enclosing_class, all_progs, out);
            }
        }
        syntra_syntax::ast::Expr::MemberAccess { object, .. }
        | syntra_syntax::ast::Expr::SafeMemberAccess { object, .. } => {
            collect_expr_locals(object, offset, enclosing_class, all_progs, out);
        }
        syntra_syntax::ast::Expr::SafeCall { object, args, .. } => {
            collect_expr_locals(object, offset, enclosing_class, all_progs, out);
            for arg in args {
                collect_expr_locals(arg, offset, enclosing_class, all_progs, out);
            }
        }
        syntra_syntax::ast::Expr::Binary { left, right, .. }
        | syntra_syntax::ast::Expr::NullCoalesce { left, right, .. } => {
            collect_expr_locals(left, offset, enclosing_class, all_progs, out);
            collect_expr_locals(right, offset, enclosing_class, all_progs, out);
        }
        syntra_syntax::ast::Expr::Unary { expr, .. }
        | syntra_syntax::ast::Expr::Await { expr, .. }
        | syntra_syntax::ast::Expr::NonNullAssert { expr, .. } => {
            collect_expr_locals(expr, offset, enclosing_class, all_progs, out);
        }
        syntra_syntax::ast::Expr::New { args, .. } => {
            for arg in args {
                collect_expr_locals(arg, offset, enclosing_class, all_progs, out);
            }
        }
        syntra_syntax::ast::Expr::ArrayLit { elements, .. } => {
            for elem in elements {
                collect_expr_locals(elem, offset, enclosing_class, all_progs, out);
            }
        }
        syntra_syntax::ast::Expr::Index { array, index, .. }
        | syntra_syntax::ast::Expr::SafeIndex { array, index, .. } => {
            collect_expr_locals(array, offset, enclosing_class, all_progs, out);
            collect_expr_locals(index, offset, enclosing_class, all_progs, out);
        }
        syntra_syntax::ast::Expr::Match {
            scrutinee, arms, ..
        } => {
            collect_expr_locals(scrutinee, offset, enclosing_class, all_progs, out);
            for arm in arms {
                if arm.span.start <= offset && offset <= arm.span.end {
                    if arm.patterns.len() == 1 {
                        match &arm.patterns[0] {
                            syntra_syntax::ast::Pattern::Binding(name, sp) if name != "_" => {
                                let (ty_name, gen_args, is_arr, is_null) = infer_type_from_expr(
                                    scrutinee,
                                    enclosing_class,
                                    out,
                                    all_progs,
                                );
                                out.push(LocalBinding {
                                    name: name.clone(),
                                    type_name: ty_name,
                                    generic_args: gen_args,
                                    is_array: is_arr,
                                    is_nullable: is_null,
                                    is_const: false,
                                    is_param: false,
                                    span: *sp,
                                });
                            }
                            syntra_syntax::ast::Pattern::EnumVariant { bindings, .. } => {
                                for b in bindings {
                                    if let syntra_syntax::ast::PatternBinding::Ident(name, sp) = b {
                                        if name != "_" {
                                            out.push(LocalBinding {
                                                name: name.clone(),
                                                type_name: "any".to_string(),
                                                generic_args: Vec::new(),
                                                is_array: false,
                                                is_nullable: false,
                                                is_const: false,
                                                is_param: false,
                                                span: *sp,
                                            });
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    if let Some(g) = &arm.guard {
                        collect_expr_locals(g, offset, enclosing_class, all_progs, out);
                    }
                    match &arm.body {
                        syntra_syntax::ast::MatchArmBody::Expr(e) => {
                            collect_expr_locals(e, offset, enclosing_class, all_progs, out);
                        }
                        syntra_syntax::ast::MatchArmBody::Block {
                            stmts,
                            tail_expr,
                            span: bsp,
                        } => {
                            collect_block_locals(
                                &syntra_syntax::ast::Block {
                                    statements: stmts.clone(),
                                    span: *bsp,
                                },
                                offset,
                                enclosing_class,
                                all_progs,
                                out,
                            );
                            if let Some(te) = tail_expr {
                                collect_expr_locals(te, offset, enclosing_class, all_progs, out);
                            }
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

fn collect_block_locals(
    block: &syntra_syntax::ast::Block,
    offset: usize,
    enclosing_class: Option<&str>,
    all_progs: &[&syntra_syntax::ast::Program],
    out: &mut Vec<LocalBinding>,
) {
    for stmt in &block.statements {
        match stmt {
            syntra_syntax::ast::Stmt::VarDecl {
                is_const,
                ty,
                name,
                init,
                span,
            } if span.start <= offset => {
                collect_expr_locals(init, offset, enclosing_class, all_progs, out);
                let (type_name, generic_args, is_array, is_nullable) =
                    if ty.name == "auto" || ty.name == "func" || ty.name.is_empty() {
                        infer_type_from_expr(init, enclosing_class, out, all_progs)
                    } else {
                        type_ref_to_parts(ty)
                    };
                out.push(LocalBinding {
                    name: name.clone(),
                    type_name,
                    generic_args,
                    is_array,
                    is_nullable,
                    is_const: *is_const,
                    is_param: false,
                    span: *span,
                });
            }
            syntra_syntax::ast::Stmt::Assignment { target, value, .. }
            | syntra_syntax::ast::Stmt::CompoundAssign { target, value, .. } => {
                collect_expr_locals(target, offset, enclosing_class, all_progs, out);
                collect_expr_locals(value, offset, enclosing_class, all_progs, out);
            }
            syntra_syntax::ast::Stmt::Return { value: Some(v), .. } => {
                collect_expr_locals(v, offset, enclosing_class, all_progs, out);
            }
            syntra_syntax::ast::Stmt::Throw { expr: Some(e), .. } => {
                collect_expr_locals(e, offset, enclosing_class, all_progs, out);
            }
            syntra_syntax::ast::Stmt::Expr { expr, .. } => {
                collect_expr_locals(expr, offset, enclosing_class, all_progs, out);
            }
            syntra_syntax::ast::Stmt::Match {
                scrutinee,
                arms,
                span,
            } => {
                collect_expr_locals(
                    &syntra_syntax::ast::Expr::Match {
                        scrutinee: Box::new(scrutinee.clone()),
                        arms: arms.clone(),
                        span: *span,
                    },
                    offset,
                    enclosing_class,
                    all_progs,
                    out,
                );
            }
            syntra_syntax::ast::Stmt::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                collect_expr_locals(condition, offset, enclosing_class, all_progs, out);
                if then_branch.span.start <= offset && offset <= then_branch.span.end {
                    collect_block_locals(then_branch, offset, enclosing_class, all_progs, out);
                }
                if let Some(eb) = else_branch {
                    if eb.span.start <= offset && offset <= eb.span.end {
                        collect_block_locals(eb, offset, enclosing_class, all_progs, out);
                    }
                }
            }
            syntra_syntax::ast::Stmt::While {
                condition, body, ..
            } => {
                collect_expr_locals(condition, offset, enclosing_class, all_progs, out);
                if body.span.start <= offset && offset <= body.span.end {
                    collect_block_locals(body, offset, enclosing_class, all_progs, out);
                }
            }
            syntra_syntax::ast::Stmt::For {
                init,
                condition,
                update,
                body,
                span,
            } if span.start <= offset && offset <= span.end => {
                if let Some(syntra_syntax::ast::Stmt::VarDecl {
                    is_const,
                    ty,
                    name,
                    init,
                    span: vspan,
                }) = init.as_deref()
                {
                    collect_expr_locals(init, offset, enclosing_class, all_progs, out);
                    let (type_name, generic_args, is_array, is_nullable) =
                        if ty.name == "auto" || ty.name.is_empty() {
                            infer_type_from_expr(init, enclosing_class, out, all_progs)
                        } else {
                            type_ref_to_parts(ty)
                        };
                    out.push(LocalBinding {
                        name: name.clone(),
                        type_name,
                        generic_args,
                        is_array,
                        is_nullable,
                        is_const: *is_const,
                        is_param: false,
                        span: *vspan,
                    });
                }
                if let Some(cond) = condition {
                    collect_expr_locals(cond, offset, enclosing_class, all_progs, out);
                }
                if let Some(syntra_syntax::ast::Stmt::Expr { expr, .. }) = update.as_deref() {
                    collect_expr_locals(expr, offset, enclosing_class, all_progs, out);
                }
                collect_block_locals(body, offset, enclosing_class, all_progs, out);
            }
            syntra_syntax::ast::Stmt::ForIn {
                item_name,
                iterable,
                body,
                span,
            } if span.start <= offset && offset <= span.end => {
                collect_expr_locals(iterable, offset, enclosing_class, all_progs, out);
                let (iter_ty, iter_gen, iter_is_arr, _) =
                    infer_type_from_expr(iterable, enclosing_class, out, all_progs);
                let (elem_ty, elem_gen) = if iter_is_arr {
                    (iter_ty, iter_gen)
                } else {
                    ("any".to_string(), Vec::new())
                };
                out.push(LocalBinding {
                    name: item_name.clone(),
                    type_name: elem_ty,
                    generic_args: elem_gen,
                    is_array: false,
                    is_nullable: false,
                    is_const: false,
                    is_param: false,
                    span: *span,
                });
                collect_block_locals(body, offset, enclosing_class, all_progs, out);
            }
            syntra_syntax::ast::Stmt::TryCatch {
                try_block,
                catches,
                finally_block,
                ..
            } => {
                if try_block.span.start <= offset && offset <= try_block.span.end {
                    collect_block_locals(try_block, offset, enclosing_class, all_progs, out);
                }
                for clause in catches {
                    if clause.body.span.start <= offset && offset <= clause.body.span.end {
                        if let Some(cp) = &clause.param {
                            let cty = clause
                                .param_type
                                .as_ref()
                                .map_or_else(|| "Error".to_string(), |t| t.name.clone());
                            out.push(LocalBinding {
                                name: cp.clone(),
                                type_name: cty,
                                generic_args: Vec::new(),
                                is_array: false,
                                is_nullable: false,
                                is_const: false,
                                is_param: false,
                                span: clause.body.span,
                            });
                        }
                        collect_block_locals(&clause.body, offset, enclosing_class, all_progs, out);
                    }
                }
                if let Some(fb) = finally_block {
                    if fb.span.start <= offset && offset <= fb.span.end {
                        collect_block_locals(fb, offset, enclosing_class, all_progs, out);
                    }
                }
            }
            _ => {}
        }
    }
}

fn collect_scope_in_items(
    items: &[syntra_syntax::ast::Item],
    offset: usize,
    all_progs: &[&syntra_syntax::ast::Program],
    enclosing_class: &mut Option<String>,
    locals: &mut Vec<LocalBinding>,
) {
    for item in items {
        match item {
            syntra_syntax::ast::Item::Function(f)
                if f.span.start <= offset && offset <= f.span.end =>
            {
                for p in &f.params {
                    let (pt, pg, pa, pn) = type_ref_to_parts(&p.ty);
                    locals.push(LocalBinding {
                        name: p.name.clone(),
                        type_name: pt,
                        generic_args: pg,
                        is_array: pa,
                        is_nullable: pn,
                        is_const: false,
                        is_param: true,
                        span: p.span,
                    });
                }
                collect_block_locals(
                    &f.body,
                    offset,
                    enclosing_class.as_deref(),
                    all_progs,
                    locals,
                );
            }
            syntra_syntax::ast::Item::Class(cls)
                if cls.span.start <= offset && offset <= cls.span.end =>
            {
                *enclosing_class = Some(cls.name.clone());
                for m in &cls.members {
                    match m {
                        syntra_syntax::ast::ClassMember::Constructor(ctor)
                            if ctor.span.start <= offset && offset <= ctor.span.end =>
                        {
                            for p in &ctor.params {
                                let (pt, pg, pa, pn) = type_ref_to_parts(&p.ty);
                                locals.push(LocalBinding {
                                    name: p.name.clone(),
                                    type_name: pt,
                                    generic_args: pg,
                                    is_array: pa,
                                    is_nullable: pn,
                                    is_const: false,
                                    is_param: true,
                                    span: p.span,
                                });
                            }
                            collect_block_locals(
                                &ctor.body,
                                offset,
                                enclosing_class.as_deref(),
                                all_progs,
                                locals,
                            );
                        }
                        syntra_syntax::ast::ClassMember::Method(method)
                            if method.func.span.start <= offset
                                && offset <= method.func.span.end =>
                        {
                            for p in &method.func.params {
                                let (pt, pg, pa, pn) = type_ref_to_parts(&p.ty);
                                locals.push(LocalBinding {
                                    name: p.name.clone(),
                                    type_name: pt,
                                    generic_args: pg,
                                    is_array: pa,
                                    is_nullable: pn,
                                    is_const: false,
                                    is_param: true,
                                    span: p.span,
                                });
                            }
                            collect_block_locals(
                                &method.func.body,
                                offset,
                                enclosing_class.as_deref(),
                                all_progs,
                                locals,
                            );
                        }
                        _ => {}
                    }
                }
            }
            syntra_syntax::ast::Item::Namespace(ns)
                if ns.span.start <= offset && offset <= ns.span.end =>
            {
                collect_scope_in_items(&ns.items, offset, all_progs, enclosing_class, locals);
            }
            _ => {}
        }
    }
}

fn collect_scope_at_offset(
    prog: &syntra_syntax::ast::Program,
    offset: usize,
    all_progs: &[&syntra_syntax::ast::Program],
) -> (Option<String>, Vec<LocalBinding>) {
    let mut enclosing_class: Option<String> = None;
    let mut locals: Vec<LocalBinding> = Vec::new();
    collect_scope_in_items(
        &prog.items,
        offset,
        all_progs,
        &mut enclosing_class,
        &mut locals,
    );
    (enclosing_class, locals)
}

fn mask_comments_preserving_len(slice: &str) -> String {
    let bytes = slice.as_bytes();
    let mut out = bytes.to_vec();
    let mut i = 0usize;
    let mut in_str = false;
    let mut esc = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_str = true;
            i += 1;
        } else if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                out[i] = b' ';
                i += 1;
            }
        } else if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            out[i] = b' ';
            out[i + 1] = b' ';
            i += 2;
            while i < bytes.len() {
                if bytes[i] == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                    out[i] = b' ';
                    out[i + 1] = b' ';
                    i += 2;
                    break;
                }
                if bytes[i] != b'\n' {
                    out[i] = b' ';
                }
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| slice.to_string())
}

fn extract_dot_chain_before(text: &str, before_idx: usize) -> Option<Vec<ChainSegment>> {
    let clamped = before_idx.min(text.len());
    // Scan at most the last 16 KiB before the cursor (aligned to a char boundary).
    let mut window_start = clamped.saturating_sub(16 * 1024);
    while window_start < clamped && !text.is_char_boundary(window_start) {
        window_start += 1;
    }
    let cleaned_window = mask_comments_preserving_len(&text[window_start..clamped]);
    let prefix = cleaned_window.trim_end();
    let without_dot = prefix.strip_suffix('.')?.trim_end();
    let without_dot = without_dot.trim_end_matches(['?', '!']).trim_end();
    if without_dot.is_empty() {
        return None;
    }

    let bytes = without_dot.as_bytes();
    let mut start = bytes.len();
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut angle_depth = 0usize;
    let mut in_str = false;
    let mut just_saw_dot = false;

    while start > 0 {
        let b = bytes[start - 1];
        if in_str {
            start -= 1;
            if b == b'"' {
                let mut bs = 0usize;
                let mut k = start;
                while k > 0 && bytes[k - 1] == b'\\' {
                    bs += 1;
                    k -= 1;
                }
                if bs % 2 == 0 {
                    in_str = false;
                }
            }
            continue;
        }
        if b == b'"' && (paren_depth > 0 || bracket_depth > 0) {
            in_str = true;
            start -= 1;
        } else if b == b')' {
            paren_depth += 1;
            just_saw_dot = false;
            start -= 1;
        } else if b == b'(' {
            if paren_depth == 0 {
                break;
            }
            paren_depth -= 1;
            just_saw_dot = false;
            start -= 1;
        } else if b == b']' {
            bracket_depth += 1;
            just_saw_dot = false;
            start -= 1;
        } else if b == b'[' {
            if bracket_depth == 0 {
                break;
            }
            bracket_depth -= 1;
            just_saw_dot = false;
            start -= 1;
        } else if paren_depth > 0 || bracket_depth > 0 {
            start -= 1;
        } else if b == b'>'
            && start < bytes.len()
            && (bytes[start] == b'(' || bytes[start] == b'>' || bytes[start] == b',')
        {
            angle_depth += 1;
            just_saw_dot = false;
            start -= 1;
        } else if b == b'<' && angle_depth > 0 {
            angle_depth -= 1;
            just_saw_dot = false;
            start -= 1;
        } else if angle_depth > 0 {
            start -= 1;
        } else if b == b'.' {
            just_saw_dot = true;
            start -= 1;
        } else if b == b'?' || b == b'!' {
            if just_saw_dot {
                start -= 1;
            } else {
                break;
            }
        } else if b.is_ascii_alphanumeric() || b == b'_' {
            just_saw_dot = false;
            start -= 1;
        } else if b.is_ascii_whitespace() {
            // Cross whitespace/newlines around '.' in multi-line fluent chains like:
            //   app.get("/health", (Context ctx) => { ... })
            //       .tag("System")
            //       .summary("Health check").
            let mut probe = start;
            while probe > 0 && bytes[probe - 1].is_ascii_whitespace() {
                probe -= 1;
            }
            if just_saw_dot && probe > 0 {
                let prev = bytes[probe - 1];
                if prev == b')'
                    || prev == b']'
                    || prev == b'?'
                    || prev == b'!'
                    || prev.is_ascii_alphanumeric()
                    || prev == b'_'
                {
                    start = probe;
                    just_saw_dot = false;
                    continue;
                }
            } else if probe > 0 && bytes[probe - 1] == b'.' && !bytes[probe..start].contains(&b'\n')
            {
                start = probe;
                continue;
            }
            break;
        } else {
            break;
        }
    }

    // Check for leading `new ` before the chain (e.g. `new App().` or `(new App()).`)
    let mut raw_chain = without_dot[start..].trim();
    let mut has_leading_new = false;
    if raw_chain.starts_with('(') && raw_chain.ends_with(')') && raw_chain.len() >= 2 {
        let inner = raw_chain[1..raw_chain.len() - 1].trim();
        if let Some(after_new) = inner.strip_prefix("new ") {
            raw_chain = after_new.trim();
            has_leading_new = true;
        }
    } else {
        let before_chain = without_dot[..start].trim_end();
        if before_chain.ends_with("new") {
            let new_start = before_chain.len() - 3;
            let boundary_ok = new_start == 0
                || !before_chain.as_bytes()[new_start - 1].is_ascii_alphanumeric()
                    && before_chain.as_bytes()[new_start - 1] != b'_';
            if boundary_ok {
                has_leading_new = true;
            }
        }
    }

    if raw_chain.is_empty() {
        return None;
    }

    // Split on '.' ONLY at depth 0 outside (), [], <>, and "..."
    let mut raw_segments: Vec<&str> = Vec::new();
    let mut seg_start = 0usize;
    let mut p_depth = 0usize;
    let mut b_depth = 0usize;
    let mut a_depth = 0usize;
    let mut s_in = false;
    let mut s_esc = false;
    for (idx, ch) in raw_chain.char_indices() {
        if s_in {
            if s_esc {
                s_esc = false;
            } else if ch == '\\' {
                s_esc = true;
            } else if ch == '"' {
                s_in = false;
            }
            continue;
        }
        match ch {
            '"' => s_in = true,
            '(' => p_depth += 1,
            ')' => p_depth = p_depth.saturating_sub(1),
            '[' => b_depth += 1,
            ']' => b_depth = b_depth.saturating_sub(1),
            '<' if p_depth == 0 && b_depth == 0 => a_depth += 1,
            '>' if p_depth == 0 && b_depth == 0 => a_depth = a_depth.saturating_sub(1),
            '.' if p_depth == 0 && b_depth == 0 && a_depth == 0 => {
                raw_segments.push(&raw_chain[seg_start..idx]);
                seg_start = idx + 1;
            }
            _ => {}
        }
    }
    raw_segments.push(&raw_chain[seg_start..]);

    let mut parts = Vec::new();
    for (idx, raw) in raw_segments.into_iter().enumerate() {
        let seg = raw.trim().trim_end_matches(['?', '!']).trim();
        if seg.is_empty() {
            continue;
        }
        let is_indexed = seg.ends_with(']');
        let head_before_call_or_idx = seg.find(['(', '[']).map_or(seg, |pos| &seg[..pos]).trim();
        if head_before_call_or_idx.is_empty() {
            continue;
        }
        let is_call = seg[head_before_call_or_idx.len()..]
            .trim_start()
            .starts_with('(');
        let (clean_name, generic_args) = if let Some(lt) = head_before_call_or_idx.find('<') {
            if head_before_call_or_idx.ends_with('>') && lt + 1 < head_before_call_or_idx.len() {
                let inner = &head_before_call_or_idx[lt + 1..head_before_call_or_idx.len() - 1];
                let args: Vec<String> = split_top_level_commas(inner)
                    .into_iter()
                    .map(|a| a.trim().to_string())
                    .filter(|a| !a.is_empty())
                    .collect();
                (head_before_call_or_idx[..lt].trim().to_string(), args)
            } else {
                (head_before_call_or_idx.to_string(), Vec::new())
            }
        } else {
            (head_before_call_or_idx.to_string(), Vec::new())
        };
        if clean_name.is_empty() {
            continue;
        }
        parts.push(ChainSegment {
            name: clean_name,
            generic_args,
            is_call,
            is_indexed,
            is_new: idx == 0 && has_leading_new,
        });
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts)
    }
}

fn find_function_return_in_items(
    items: &[syntra_syntax::ast::Item],
    fn_name: &str,
) -> Option<(String, Vec<String>, bool, bool)> {
    for item in items {
        match item {
            syntra_syntax::ast::Item::Function(f) if f.name == fn_name => {
                if let Some(ref rt) = f.return_type {
                    return Some(type_ref_to_parts(rt));
                }
            }
            syntra_syntax::ast::Item::ExternFunc(ext) if ext.name == fn_name => {
                if let Some(ref rt) = ext.return_type {
                    return Some(type_ref_to_parts(rt));
                }
            }
            syntra_syntax::ast::Item::Namespace(ns) => {
                if let Some(res) = find_function_return_in_items(&ns.items, fn_name) {
                    return Some(res);
                }
            }
            _ => {}
        }
    }
    None
}

fn find_class_extends_in_items(
    items: &[syntra_syntax::ast::Item],
    cls_name: &str,
) -> Option<String> {
    for item in items {
        match item {
            syntra_syntax::ast::Item::Class(cls) if cls.name == cls_name => {
                return cls.extends.clone();
            }
            syntra_syntax::ast::Item::Namespace(ns) => {
                if let Some(ext) = find_class_extends_in_items(&ns.items, cls_name) {
                    return Some(ext);
                }
            }
            _ => {}
        }
    }
    None
}

#[allow(clippy::type_complexity)]
fn find_member_type_in_items(
    items: &[syntra_syntax::ast::Item],
    owner_name: &str,
    owner_generic_args: &[String],
    member_name: &str,
    next_parent: &mut Option<String>,
) -> Option<(String, Vec<String>, bool, bool, bool)> {
    // Returns (type_name, generic_args, is_array, is_nullable, is_static_access)
    for item in items {
        match item {
            syntra_syntax::ast::Item::Class(cls) if cls.name == owner_name => {
                if let Some(ref ext) = cls.extends {
                    *next_parent = Some(ext.clone());
                }
                for m in &cls.members {
                    match m {
                        syntra_syntax::ast::ClassMember::Field(f) if f.name == member_name => {
                            let (tn, ga, is_arr, is_null) = substitute_type_ref_parts(
                                &f.ty,
                                &cls.generic_params,
                                owner_generic_args,
                            );
                            return Some((tn, ga, is_arr, is_null, false));
                        }
                        syntra_syntax::ast::ClassMember::Method(method)
                            if method.func.name == member_name =>
                        {
                            if let Some(ref rt) = method.func.return_type {
                                let (tn, ga, is_arr, is_null) = substitute_type_ref_parts(
                                    rt,
                                    &cls.generic_params,
                                    owner_generic_args,
                                );
                                return Some((tn, ga, is_arr, is_null, false));
                            }
                            return None;
                        }
                        _ => {}
                    }
                }
            }
            syntra_syntax::ast::Item::Interface(iface) if iface.name == owner_name => {
                for sig in &iface.methods {
                    if sig.name == member_name {
                        if let Some(ref rt) = sig.return_type {
                            let (tn, ga, is_arr, is_null) = type_ref_to_parts(rt);
                            return Some((tn, ga, is_arr, is_null, false));
                        }
                        return None;
                    }
                }
            }
            syntra_syntax::ast::Item::Enum(en) if en.name == owner_name => {
                if en.variants.iter().any(|v| v.name == member_name) {
                    return Some((
                        en.name.clone(),
                        owner_generic_args.to_vec(),
                        false,
                        false,
                        false,
                    ));
                }
                for m in &en.methods {
                    if m.func.name == member_name {
                        if let Some(ref rt) = m.func.return_type {
                            let (tn, ga, is_arr, is_null) = substitute_type_ref_parts(
                                rt,
                                &en.generic_params,
                                owner_generic_args,
                            );
                            return Some((tn, ga, is_arr, is_null, false));
                        }
                        return None;
                    }
                }
            }
            syntra_syntax::ast::Item::Namespace(ns) => {
                if ns.name == owner_name {
                    for sub in &ns.items {
                        match sub {
                            syntra_syntax::ast::Item::Function(f) if f.name == member_name => {
                                if let Some(ref rt) = f.return_type {
                                    let (tn, ga, is_arr, is_null) = type_ref_to_parts(rt);
                                    return Some((tn, ga, is_arr, is_null, false));
                                }
                                return None;
                            }
                            syntra_syntax::ast::Item::Class(c) if c.name == member_name => {
                                return Some((c.name.clone(), Vec::new(), false, false, true));
                            }
                            syntra_syntax::ast::Item::Enum(e) if e.name == member_name => {
                                return Some((e.name.clone(), Vec::new(), false, false, true));
                            }
                            syntra_syntax::ast::Item::Interface(i) if i.name == member_name => {
                                return Some((i.name.clone(), Vec::new(), false, false, true));
                            }
                            syntra_syntax::ast::Item::Namespace(inner)
                                if inner.name == member_name =>
                            {
                                return Some((inner.name.clone(), Vec::new(), false, false, true));
                            }
                            _ => {}
                        }
                    }
                }
                if let Some(res) = find_member_type_in_items(
                    &ns.items,
                    owner_name,
                    owner_generic_args,
                    member_name,
                    next_parent,
                ) {
                    return Some(res);
                }
            }
            _ => {}
        }
    }
    // Aliased package resolution (`a.Client` -> `a_Client`, `a.JwtAlg` -> `a_JwtAlg`, `a.connect()` -> return type)
    let prefixed = format!("{owner_name}_{member_name}");
    for item in items {
        match item {
            syntra_syntax::ast::Item::Class(c) if c.name == prefixed => {
                return Some((c.name.clone(), Vec::new(), false, false, true));
            }
            syntra_syntax::ast::Item::Enum(e) if e.name == prefixed => {
                return Some((e.name.clone(), Vec::new(), false, false, true));
            }
            syntra_syntax::ast::Item::Interface(i) if i.name == prefixed => {
                return Some((i.name.clone(), Vec::new(), false, false, true));
            }
            syntra_syntax::ast::Item::Namespace(ns) if ns.name == prefixed => {
                return Some((ns.name.clone(), Vec::new(), false, false, true));
            }
            syntra_syntax::ast::Item::Function(f) if f.name == prefixed => {
                if let Some(ref rt) = f.return_type {
                    let (tn, ga, is_arr, is_null) = type_ref_to_parts(rt);
                    return Some((tn, ga, is_arr, is_null, false));
                }
                return None;
            }
            _ => {}
        }
    }
    None
}

fn resolve_builtin_member_return(
    owner: &ResolvedReceiver,
    member: &str,
) -> Option<(String, Vec<String>, bool, bool)> {
    if owner.is_array {
        return match member {
            "length" | "len" | "push" => Some(("int".to_string(), Vec::new(), false, false)),
            "isEmpty" | "contains" => Some(("bool".to_string(), Vec::new(), false, false)),
            "join" => Some(("string".to_string(), Vec::new(), false, false)),
            "get" | "pop" => Some((
                owner.type_name.clone(),
                owner.generic_args.clone(),
                false,
                false,
            )),
            "getOrNull" | "firstOrNull" | "lastOrNull" => Some((
                owner.type_name.clone(),
                owner.generic_args.clone(),
                false,
                true,
            )),
            "filter" => Some((
                owner.type_name.clone(),
                owner.generic_args.clone(),
                true,
                false,
            )),
            "map" => Some(("any".to_string(), Vec::new(), true, false)),
            _ => None,
        };
    }
    match (owner.type_name.as_str(), member) {
        (
            "string",
            "trim" | "toUpper" | "toUpperCase" | "toLower" | "toLowerCase" | "replace" | "slice"
            | "substring" | "charAt",
        ) => Some(("string".to_string(), Vec::new(), false, false)),
        ("string", "split") => Some(("string".to_string(), Vec::new(), true, false)),
        ("string", "length" | "len" | "byteLength" | "indexOf" | "charCodeAt" | "toInt") => {
            Some(("int".to_string(), Vec::new(), false, false))
        }
        ("string", "isEmpty" | "contains" | "startsWith" | "endsWith") => {
            Some(("bool".to_string(), Vec::new(), false, false))
        }
        ("String", "fromCharCode") => Some(("string".to_string(), Vec::new(), false, false)),
        ("Map", "get" | "getOrNull") => {
            let nullable = member == "getOrNull";
            if let Some(val_ty) = owner.generic_args.get(1) {
                let (b, a, arr, n) = parse_type_str_parts(val_ty);
                Some((b, a, arr, n || nullable))
            } else {
                Some(("any".to_string(), Vec::new(), false, nullable))
            }
        }
        ("Map", "keys") => {
            if let Some(key_ty) = owner.generic_args.first() {
                let (b, a, _, _) = parse_type_str_parts(key_ty);
                Some((b, a, true, false))
            } else {
                Some(("string".to_string(), Vec::new(), true, false))
            }
        }
        ("Map", "values") => {
            if let Some(val_ty) = owner.generic_args.get(1) {
                let (b, a, _, _) = parse_type_str_parts(val_ty);
                Some((b, a, true, false))
            } else {
                Some(("any".to_string(), Vec::new(), true, false))
            }
        }
        ("Map", "len" | "size") => Some(("int".to_string(), Vec::new(), false, false)),
        ("Map", "has" | "delete" | "remove") => {
            Some(("bool".to_string(), Vec::new(), false, false))
        }
        ("Task", "join") => {
            if let Some(t) = owner.generic_args.first() {
                Some(parse_type_str_parts(t))
            } else {
                Some(("any".to_string(), Vec::new(), false, false))
            }
        }
        ("Task", "isDone") => Some(("bool".to_string(), Vec::new(), false, false)),
        ("Channel", "recv" | "tryRecv") => {
            let nullable = member == "tryRecv";
            if let Some(t) = owner.generic_args.first() {
                let (b, a, arr, n) = parse_type_str_parts(t);
                Some((b, a, arr, n || nullable))
            } else {
                Some(("any".to_string(), Vec::new(), false, nullable))
            }
        }
        ("Channel", "trySend") => Some(("bool".to_string(), Vec::new(), false, false)),
        ("Channel", "len") => Some(("int".to_string(), Vec::new(), false, false)),
        ("File", "readText" | "canonicalPath") => {
            Some(("string".to_string(), Vec::new(), false, false))
        }
        ("File", "readLines") => Some(("string".to_string(), Vec::new(), true, false)),
        ("File", "readBytes") => Some(("int".to_string(), Vec::new(), true, false)),
        (
            "File",
            "exists" | "isFile" | "isDir" | "delete" | "writeText" | "appendText" | "writeBytes",
        ) => Some(("bool".to_string(), Vec::new(), false, false)),
        ("File", "size" | "modifiedMs") => Some(("int".to_string(), Vec::new(), false, false)),
        ("Dir", "list") => Some(("string".to_string(), Vec::new(), true, false)),
        ("Dir", "exists" | "create" | "remove") => {
            Some(("bool".to_string(), Vec::new(), false, false))
        }
        ("System", "args") => Some(("string".to_string(), Vec::new(), true, false)),
        ("System", "getEnv" | "arch") => Some(("string".to_string(), Vec::new(), false, false)),
        ("System", "getEnvOrNull") => Some(("string".to_string(), Vec::new(), false, true)),
        ("System", "timeMs" | "monotonicMs") => Some(("int".to_string(), Vec::new(), false, false)),
        ("System", "secureRandomBytes") => Some(("int".to_string(), Vec::new(), true, false)),
        ("Json", "stringify") => Some(("string".to_string(), Vec::new(), false, false)),
        ("Json", "parseObject") => Some((
            "Map".to_string(),
            vec!["string".to_string(), "any".to_string()],
            false,
            false,
        )),
        ("Json", "parse") => Some(("Map".to_string(), Vec::new(), false, false)),
        ("Json", "parseArray") => Some(("any".to_string(), Vec::new(), true, false)),
        (
            "Error"
            | "NullReferenceError"
            | "IndexOutOfBoundsError"
            | "DivisionByZeroError"
            | "ValueError"
            | "IoError"
            | "NetworkError"
            | "TimeoutError"
            | "DatabaseError",
            "withCode" | "withCause" | "wrap",
        ) => Some(("Error".to_string(), Vec::new(), false, false)),
        (
            "Error"
            | "NullReferenceError"
            | "IndexOutOfBoundsError"
            | "DivisionByZeroError"
            | "ValueError"
            | "IoError"
            | "NetworkError"
            | "TimeoutError"
            | "DatabaseError",
            "hasCause",
        ) => Some(("bool".to_string(), Vec::new(), false, false)),
        (
            "Error"
            | "NullReferenceError"
            | "IndexOutOfBoundsError"
            | "DivisionByZeroError"
            | "ValueError"
            | "IoError"
            | "NetworkError"
            | "TimeoutError"
            | "DatabaseError"
            | "StackFrame",
            "toString",
        ) => Some(("string".to_string(), Vec::new(), false, false)),
        ("TcpListener", "bind" | "bindTls" | "listen" | "listenTls") => {
            Some(("TcpListener".to_string(), Vec::new(), false, false))
        }
        ("TcpListener", "accept" | "acceptRaw") => {
            Some(("TcpStream".to_string(), Vec::new(), false, false))
        }
        ("TcpListener", "tryAccept") => Some(("TcpStream".to_string(), Vec::new(), false, true)),
        ("TcpStream", "connect" | "connectTls") => {
            Some(("TcpStream".to_string(), Vec::new(), false, false))
        }
        ("TcpStream", "read" | "readWsFrame" | "peerAddr" | "localAddr") => {
            Some(("string".to_string(), Vec::new(), false, false))
        }
        ("TcpStream", "readBytes") => Some(("int".to_string(), Vec::new(), true, false)),
        ("TcpStream", "tryReadBytes") => Some(("int".to_string(), Vec::new(), true, true)),
        ("IoPoller", "backend") => Some(("string".to_string(), Vec::new(), false, false)),
        ("IoPoller", "poll") => Some(("int".to_string(), Vec::new(), true, false)),
        ("Task", "spawn") | ("ThreadPool", "submit") => {
            Some(("Task".to_string(), Vec::new(), false, false))
        }
        ("Crypto", "sha256" | "sha512" | "hmacSha256" | "hmacSha512") => {
            Some(("string".to_string(), Vec::new(), false, false))
        }
        (
            "Crypto",
            "sha256Bytes" | "sha512Bytes" | "hmacSha256Bytes" | "pbkdf2Sha256" | "hkdfSha256"
            | "aeadEncrypt" | "aeadDecrypt" | "aesGcmEncrypt" | "aesGcmDecrypt" | "ed25519Keypair"
            | "ed25519Sign" | "randomBytes",
        ) => Some(("int".to_string(), Vec::new(), true, false)),
        _ => None,
    }
}

fn resolve_chain_type(
    chain: &[ChainSegment],
    enclosing_class: Option<&str>,
    locals: &[LocalBinding],
    all_progs: &[&syntra_syntax::ast::Program],
) -> Option<ResolvedReceiver> {
    let first = chain.first()?;
    let mut pending_new_ctor = false;
    let mut current = if first.is_new {
        if !first.is_call && chain.len() > 1 {
            // `new alias.ClassName(...).`
            pending_new_ctor = true;
            ResolvedReceiver {
                type_name: first.name.clone(),
                generic_args: Vec::new(),
                is_array: false,
                is_nullable: false,
                is_static_access: true,
                is_this: false,
            }
        } else {
            ResolvedReceiver {
                type_name: first.name.clone(),
                generic_args: first.generic_args.clone(),
                is_array: false,
                is_nullable: false,
                is_static_access: false,
                is_this: false,
            }
        }
    } else if first.name == "this" {
        ResolvedReceiver {
            type_name: enclosing_class?.to_string(),
            generic_args: Vec::new(),
            is_array: false,
            is_nullable: false,
            is_static_access: false,
            is_this: true,
        }
    } else if first.name == "super" {
        let cur_cls = enclosing_class?;
        let parent_name = all_progs
            .iter()
            .find_map(|p| find_class_extends_in_items(&p.items, cur_cls))?;
        ResolvedReceiver {
            type_name: parent_name,
            generic_args: Vec::new(),
            is_array: false,
            is_nullable: false,
            is_static_access: false,
            is_this: true,
        }
    } else if let Some(local) = locals.iter().rev().find(|b| b.name == first.name) {
        if first.is_call {
            if let Some((_, ret_raw)) = local.type_name.rsplit_once("=>") {
                let (base, ga, is_arr, is_null) = parse_type_str_parts(ret_raw);
                ResolvedReceiver {
                    type_name: base,
                    generic_args: ga,
                    is_array: is_arr,
                    is_nullable: is_null,
                    is_static_access: false,
                    is_this: false,
                }
            } else {
                ResolvedReceiver {
                    type_name: local.type_name.clone(),
                    generic_args: local.generic_args.clone(),
                    is_array: local.is_array,
                    is_nullable: local.is_nullable,
                    is_static_access: false,
                    is_this: false,
                }
            }
        } else {
            ResolvedReceiver {
                type_name: local.type_name.clone(),
                generic_args: local.generic_args.clone(),
                is_array: local.is_array,
                is_nullable: local.is_nullable,
                is_static_access: false,
                is_this: false,
            }
        }
    } else if first.is_call {
        if let Some((ret_ty, ret_gen, ret_arr, ret_null)) = all_progs
            .iter()
            .find_map(|p| find_function_return_in_items(&p.items, &first.name))
        {
            ResolvedReceiver {
                type_name: ret_ty,
                generic_args: ret_gen,
                is_array: ret_arr,
                is_nullable: ret_null,
                is_static_access: false,
                is_this: false,
            }
        } else if first.name == "readln" {
            ResolvedReceiver {
                type_name: "string".to_string(),
                generic_args: Vec::new(),
                is_array: false,
                is_nullable: false,
                is_static_access: false,
                is_this: false,
            }
        } else {
            return None;
        }
    } else {
        ResolvedReceiver {
            type_name: first.name.clone(),
            generic_args: first.generic_args.clone(),
            is_array: false,
            is_nullable: false,
            is_static_access: true,
            is_this: false,
        }
    };

    if first.is_indexed {
        if current.is_array {
            current.is_array = false;
        } else if current.type_name == "string" {
            current.type_name = "string".to_string();
        }
    }

    for seg in &chain[1..] {
        let mut next: Option<(String, Vec<String>, bool, bool, bool)> = None;
        let mut cur_owner = Some(current.type_name.clone());
        let mut visited = std::collections::HashSet::new();
        while let Some(owner_name) = cur_owner {
            if !visited.insert(owner_name.clone()) {
                break;
            }
            let mut next_parent: Option<String> = None;
            for p in all_progs {
                if let Some(found) = find_member_type_in_items(
                    &p.items,
                    &owner_name,
                    &current.generic_args,
                    &seg.name,
                    &mut next_parent,
                ) {
                    next = Some(found);
                    break;
                }
            }
            if next.is_some() {
                break;
            }
            cur_owner = next_parent;
        }
        if next.is_none() {
            if let Some((ty_name, gen_args, is_arr, is_null)) =
                resolve_builtin_member_return(&current, &seg.name)
            {
                next = Some((ty_name, gen_args, is_arr, is_null, false));
            }
        }
        let (ty_name, mut gen_args, mut is_arr, is_null, mut is_static) = next?;
        if pending_new_ctor && seg.is_call {
            is_static = false;
            pending_new_ctor = false;
            if gen_args.is_empty() && !seg.generic_args.is_empty() {
                gen_args = seg.generic_args.clone();
            }
        }
        if seg.is_indexed && is_arr {
            is_arr = false;
        }
        current = ResolvedReceiver {
            type_name: ty_name,
            generic_args: gen_args,
            is_array: is_arr,
            is_nullable: is_null,
            is_static_access: is_static,
            is_this: false,
        };
    }

    Some(current)
}

fn find_member_hover_in_items(
    items: &[syntra_syntax::ast::Item],
    target_cls: &str,
    member_name: &str,
    next_parent: &mut Option<String>,
) -> Option<String> {
    for item in items {
        match item {
            syntra_syntax::ast::Item::Class(cls) if cls.name == target_cls => {
                if let Some(ref ext) = cls.extends {
                    *next_parent = Some(ext.clone());
                }
                for m in &cls.members {
                    match m {
                        syntra_syntax::ast::ClassMember::Method(method)
                            if method.func.name == member_name =>
                        {
                            let params_str = method
                                .func
                                .params
                                .iter()
                                .map(|p| format!("{} {}", format_type_ref(&p.ty), p.name))
                                .collect::<Vec<_>>()
                                .join(", ");
                            let ret_str = method
                                .func
                                .return_type
                                .as_ref()
                                .map_or_else(|| "void".to_string(), format_type_ref);
                            let vis = if method.is_public {
                                "public"
                            } else {
                                "private"
                            };
                            let st = if method.is_static { " static" } else { "" };
                            let doc_str = method
                                .func
                                .doc
                                .as_deref()
                                .map_or_else(String::new, |d| format!("\n\n{d}"));
                            return Some(format!(
                                "```syntra\n{vis}{st} func {}.{}({params_str}): {ret_str}\n```{doc_str}",
                                cls.name, method.func.name
                            ));
                        }
                        syntra_syntax::ast::ClassMember::Field(field)
                            if field.name == member_name =>
                        {
                            let vis = if field.is_public { "public" } else { "private" };
                            let ty = format_type_ref(&field.ty);
                            let doc_str = field
                                .doc
                                .as_deref()
                                .map_or_else(String::new, |d| format!("\n\n{d}"));
                            return Some(format!(
                                "```syntra\n(field) {vis} {ty} {}.{}\n```{doc_str}",
                                cls.name, field.name
                            ));
                        }
                        _ => {}
                    }
                }
            }
            syntra_syntax::ast::Item::Interface(iface) if iface.name == target_cls => {
                for sig in &iface.methods {
                    if sig.name == member_name {
                        let params_str = sig
                            .params
                            .iter()
                            .map(|p| format!("{} {}", format_type_ref(&p.ty), p.name))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let ret_str = sig
                            .return_type
                            .as_ref()
                            .map_or_else(|| "void".to_string(), format_type_ref);
                        let doc_str = sig
                            .doc
                            .as_deref()
                            .map_or_else(String::new, |d| format!("\n\n{d}"));
                        return Some(format!(
                            "```syntra\ninterface func {}.{}({params_str}): {ret_str}\n```{doc_str}",
                            iface.name, sig.name
                        ));
                    }
                }
            }
            syntra_syntax::ast::Item::Enum(en) if en.name == target_cls => {
                for v in &en.variants {
                    if v.name == member_name {
                        let payload = if v.fields.is_empty() {
                            String::new()
                        } else {
                            let fs: Vec<String> = v
                                .fields
                                .iter()
                                .map(|f| format!("{} {}", format_type_ref(&f.ty), f.name))
                                .collect();
                            format!("({})", fs.join(", "))
                        };
                        let doc_str = v
                            .doc
                            .as_deref()
                            .map_or_else(String::new, |d| format!("\n\n{d}"));
                        return Some(format!(
                            "```syntra\n(enum variant) {}.{row}{payload}\n```{doc_str}",
                            en.name,
                            row = v.name
                        ));
                    }
                }
                for method in &en.methods {
                    if method.func.name == member_name {
                        let params_str = method
                            .func
                            .params
                            .iter()
                            .map(|p| format!("{} {}", format_type_ref(&p.ty), p.name))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let ret_str = method
                            .func
                            .return_type
                            .as_ref()
                            .map_or_else(|| "void".to_string(), format_type_ref);
                        let st = if method.is_static { "static " } else { "" };
                        let doc_str = method
                            .func
                            .doc
                            .as_deref()
                            .map_or_else(String::new, |d| format!("\n\n{d}"));
                        return Some(format!(
                            "```syntra\n{st}func {}.{}({params_str}): {ret_str}\n```{doc_str}",
                            en.name, method.func.name
                        ));
                    }
                }
            }
            syntra_syntax::ast::Item::Namespace(ns) => {
                if ns.name == target_cls {
                    if let Some(doc) = LspServer::find_hover_in_items(&ns.items, member_name) {
                        return Some(doc);
                    }
                }
                if let Some(doc) =
                    find_member_hover_in_items(&ns.items, target_cls, member_name, next_parent)
                {
                    return Some(doc);
                }
            }
            _ => {}
        }
    }
    // Aliased package hover (`import "pkg" as a;` -> `a.Client`, `a.JwtAlg`, `a.connect`)
    let alias_prefix = format!("{target_cls}_{member_name}");
    for item in items {
        match item {
            syntra_syntax::ast::Item::Class(cls) if cls.name == alias_prefix => {
                let doc_str = cls
                    .doc
                    .as_deref()
                    .map_or_else(String::new, |d| format!("\n\n{d}"));
                return Some(format!(
                    "```syntra\nclass {target_cls}.{member_name}\n```{doc_str}"
                ));
            }
            syntra_syntax::ast::Item::Enum(en) if en.name == alias_prefix => {
                let doc_str = en
                    .doc
                    .as_deref()
                    .map_or_else(String::new, |d| format!("\n\n{d}"));
                return Some(format!(
                    "```syntra\nenum {target_cls}.{member_name}\n```{doc_str}"
                ));
            }
            syntra_syntax::ast::Item::Interface(iface) if iface.name == alias_prefix => {
                let doc_str = iface
                    .doc
                    .as_deref()
                    .map_or_else(String::new, |d| format!("\n\n{d}"));
                return Some(format!(
                    "```syntra\ninterface {target_cls}.{member_name}\n```{doc_str}"
                ));
            }
            syntra_syntax::ast::Item::Function(f) if f.name == alias_prefix => {
                let params_str = f
                    .params
                    .iter()
                    .map(|p| format!("{} {}", format_type_ref(&p.ty), p.name))
                    .collect::<Vec<_>>()
                    .join(", ");
                let ret_str = f
                    .return_type
                    .as_ref()
                    .map_or_else(|| "void".to_string(), format_type_ref);
                let doc_str = f
                    .doc
                    .as_deref()
                    .map_or_else(String::new, |d| format!("\n\n{d}"));
                return Some(format!(
                    "```syntra\nfunc {target_cls}.{member_name}({params_str}): {ret_str}\n```{doc_str}"
                ));
            }
            syntra_syntax::ast::Item::Namespace(ns) if ns.name == alias_prefix => {
                let doc_str = ns
                    .doc
                    .as_deref()
                    .map_or_else(String::new, |d| format!("\n\n{d}"));
                return Some(format!(
                    "```syntra\nnamespace {target_cls}.{member_name}\n```{doc_str}"
                ));
            }
            _ => {}
        }
    }
    None
}

fn find_member_hover(
    all_progs: &[&syntra_syntax::ast::Program],
    class_name: &str,
    member_name: &str,
) -> Option<String> {
    let mut cur_name = Some(class_name.to_string());
    let mut visited = std::collections::HashSet::new();
    while let Some(target_cls) = cur_name {
        if !visited.insert(target_cls.clone()) {
            break;
        }
        let mut next_parent: Option<String> = None;
        for p in all_progs {
            if let Some(doc) =
                find_member_hover_in_items(&p.items, &target_cls, member_name, &mut next_parent)
            {
                return Some(doc);
            }
        }
        cur_name = next_parent;
    }
    None
}

fn extract_word_span_at(text: &str, offset: usize) -> Option<(usize, usize, &str)> {
    if text.is_empty() {
        return None;
    }
    let clamped = offset.min(text.len() - 1);

    let bytes = text.as_bytes();
    let mut start = clamped;
    while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
        start -= 1;
    }

    let mut end = clamped;
    while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
        end += 1;
    }

    if start == end {
        None
    } else {
        Some((start, end, &text[start..end]))
    }
}

fn extract_word_at(text: &str, offset: usize) -> Option<&str> {
    extract_word_span_at(text, offset).map(|(_, _, w)| w)
}

pub fn run_server() {
    let mut server = LspServer::new();
    server.run();
}

#[cfg(test)]
mod jsonrpc_frame_tests {
    use super::{
        offset_to_position, position_to_offset, read_jsonrpc_frame, JsonParser, JsonValue,
        LspServer, MAX_JSONRPC_HEADER_BYTES,
    };
    use std::io::{Cursor, ErrorKind};

    fn framed(body: &[u8]) -> Vec<u8> {
        let mut frame = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
        frame.extend_from_slice(body);
        frame
    }

    #[test]
    fn reads_utf8_body_using_byte_length() {
        let body = r#"{"text":"雪"}"#.as_bytes();
        let frame = framed(body);
        let parsed = read_jsonrpc_frame(&mut Cursor::new(frame))
            .expect("valid frame")
            .expect("one message");

        assert_eq!(
            parsed.get("text"),
            Some(&JsonValue::String("雪".to_string()))
        );
    }

    #[test]
    fn accepts_header_at_exact_size_limit() {
        let body = b"{}";
        let prefix = b"Content-Length: 2\r\nX-Pad: ";
        let suffix = b"\r\n\r\n";
        let padding_len = MAX_JSONRPC_HEADER_BYTES - prefix.len() - suffix.len();
        let mut frame = prefix.to_vec();
        frame.resize(frame.len() + padding_len, b' ');
        frame.extend_from_slice(suffix);
        frame.extend_from_slice(body);

        let parsed = read_jsonrpc_frame(&mut Cursor::new(frame))
            .expect("header at limit is accepted")
            .expect("one message");
        assert_eq!(parsed, JsonValue::Object(Default::default()));
    }

    #[test]
    fn rejects_header_over_limit() {
        let mut frame = b"X-Pad: ".to_vec();
        frame.resize(MAX_JSONRPC_HEADER_BYTES + 1, b' ');

        let error = read_jsonrpc_frame(&mut Cursor::new(frame)).expect_err("oversized header");
        assert_eq!(error.kind(), ErrorKind::InvalidData);
    }

    #[test]
    fn rejects_oversized_body_before_reading_payload() {
        let frame = b"Content-Length: 8388609\r\n\r\n";
        let error = read_jsonrpc_frame(&mut Cursor::new(frame)).expect_err("oversized body");
        assert_eq!(error.kind(), ErrorKind::InvalidData);
    }

    #[test]
    fn rejects_duplicate_content_length_headers() {
        let frame = b"Content-Length: 2\r\ncontent-length: 2\r\n\r\n{}";
        let error = read_jsonrpc_frame(&mut Cursor::new(frame)).expect_err("duplicate header");
        assert_eq!(error.kind(), ErrorKind::InvalidData);
    }

    #[test]
    fn positions_use_utf16_code_units_for_supplementary_scalars() {
        let source = "雪𝄞x\n";
        let x_offset = "雪𝄞".len();

        assert_eq!(offset_to_position(source, x_offset), (0, 3));
        assert_eq!(position_to_offset(source, 0, 3), x_offset);
        // LSP positions may identify a UTF-16 surrogate half. Clamp that to
        // the start of the scalar instead of returning an invalid UTF-8 byte.
        assert_eq!(position_to_offset(source, 0, 2), "雪".len());
    }

    #[test]
    fn positions_advance_to_the_next_line_after_newline() {
        let source = "a𝄞\nx";
        let x_offset = "a𝄞\n".len();

        assert_eq!(offset_to_position(source, x_offset), (1, 0));
        assert_eq!(position_to_offset(source, 1, 0), x_offset);
    }

    #[test]
    fn positions_treat_crlf_as_one_line_terminator() {
        let source = "a\r\n𝄞";
        let astral_start = "a\r\n".len();

        assert_eq!(offset_to_position(source, astral_start), (1, 0));
        assert_eq!(position_to_offset(source, 0, 99), 1);
        assert_eq!(position_to_offset(source, 1, 1), astral_start);
        assert_eq!(position_to_offset(source, 1, 2), source.len());
    }

    #[test]
    fn document_changes_apply_every_edit_in_order() {
        let mut server = LspServer::new();
        let initialize =
            JsonParser::parse(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#)
                .expect("valid initialize message");
        let initialize_response = server
            .handle_message(&initialize)
            .expect("initialize response");
        assert_eq!(
            initialize_response
                .get("result")
                .and_then(|result| result.get("capabilities"))
                .and_then(|capabilities| capabilities.get("textDocumentSync"))
                .and_then(|sync| sync.get("change").or(Some(sync)))
                .and_then(JsonValue::as_i64),
            Some(2),
            "the server advertises incremental synchronization"
        );

        let opened = JsonParser::parse(
            r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///multi.syn","text":"abcdef"}}}"#,
        )
        .expect("valid didOpen message");
        server.handle_message(&opened);

        let changed = JsonParser::parse(
            r#"{"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":"file:///multi.syn"},"contentChanges":[{"range":{"start":{"line":0,"character":1},"end":{"line":0,"character":2}},"text":"B"},{"range":{"start":{"line":0,"character":3},"end":{"line":0,"character":4}},"text":"D"}]}}"#,
        )
        .expect("valid didChange message");
        server.handle_message(&changed);

        assert_eq!(server.documents["file:///multi.syn"], "aBcDef");
    }

    #[test]
    fn json_parser_rejects_malformed_and_trailing_input() {
        let malformed = [
            "",
            "true false",
            "nullx",
            "tru",
            "01",
            "-",
            "1.",
            "1e+",
            "1e9999",
            "\"unterminated",
            r#""\q""#,
            r#""\uD800""#,
            r#""\uDC00""#,
            r#""\uD800\u0041""#,
            "[1,]",
            r#"{"key":1,}"#,
            r#"{"key":1,"key":2}"#,
            "\"raw\u{0001}control\"",
        ];
        for input in malformed {
            assert!(
                JsonParser::parse(input).is_err(),
                "expected malformed JSON to be rejected: {input:?}"
            );
        }

        let nested = format!("{}null{}", "[".repeat(129), "]".repeat(129));
        assert!(
            JsonParser::parse(&nested).is_err(),
            "depth limit is enforced"
        );
    }

    #[test]
    fn json_serializer_escapes_all_controls_in_keys_and_values() {
        let controls: String = (0u32..=0x1f)
            .map(|code| char::from_u32(code).expect("valid control scalar"))
            .collect();
        let key = format!("key\"\\{controls}");
        let value = JsonValue::Object([(key, JsonValue::String(controls))].into_iter().collect());

        let encoded = value.to_json_string();
        assert!(
            encoded.chars().all(|ch| ch > '\u{1f}'),
            "serialized JSON must not contain raw control characters"
        );
        assert_eq!(JsonParser::parse(&encoded).expect("valid JSON"), value);
        assert_eq!(JsonValue::Number(f64::NAN).to_json_string(), "null");
    }

    #[test]
    fn uri_to_path_decodes_windows_and_percent_encoding() {
        let unix = super::uri_to_path("file:///tmp/my%20project/app.syn").expect("unix path");
        assert_eq!(unix, std::path::PathBuf::from("/tmp/my project/app.syn"));

        let win = super::uri_to_path("file:///C:/Users/Dev%20One/main.syn").expect("windows path");
        assert_eq!(win, std::path::PathBuf::from("C:/Users/Dev One/main.syn"));
    }

    #[test]
    fn hover_includes_method_name_and_unknown_method_returns_32601() {
        let mut server = LspServer::new();
        let opened = JsonParser::parse(
            r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///m.syn","text":"class Calc {\n    public func add(int a, int b): int { return a + b; }\n}\n"}}}"#,
        )
        .expect("valid didOpen");
        server.handle_message(&opened);

        let hover_req = JsonParser::parse(
            r#"{"jsonrpc":"2.0","id":7,"method":"textDocument/hover","params":{"textDocument":{"uri":"file:///m.syn"},"position":{"line":1,"character":17}}}"#,
        )
        .expect("valid hover");
        let hover_resp = server.handle_message(&hover_req).expect("hover response");
        let md = hover_resp
            .get("result")
            .and_then(|r| r.get("contents"))
            .and_then(|c| c.get("value"))
            .and_then(|v| v.as_str())
            .expect("hover markdown");
        assert!(
            md.contains("Calc.add("),
            "expected method name in hover: {md}"
        );

        let unknown_req =
            JsonParser::parse(r#"{"jsonrpc":"2.0","id":8,"method":"syntra/unknown","params":{}}"#)
                .expect("valid unknown");
        let unknown_resp = server.handle_message(&unknown_req).expect("error response");
        assert_eq!(
            unknown_resp
                .get("error")
                .and_then(|e| e.get("code"))
                .and_then(JsonValue::as_i64),
            Some(-32601)
        );
    }

    #[test]
    fn member_and_local_scope_resolution_on_hello_style_program() {
        let mut server = LspServer::new();
        let src = r#"class Player {
    public string name;
    public int health;
    private int score;

    new(string name, int health) {
        this.name = name;
        this.health = health;
        this.score = 0;
    }

    public func take_damage(int amount): void {
        this.score = this.score - amount;
    }
}

func main(): int {
    const int STARTING_HEALTH = 100;
    Player hero = new Player("Knight", STARTING_HEALTH);
    hero.take_damage(35);
    println(hero.health);
    hero.
    return 0;
}"#;
        let uri = "file:///hello_test.syn";
        server.documents.insert(uri.to_string(), src.to_string());

        // 1. Mid-edit completion on `hero.` (line 21, after '.') shows Player public members only
        let hero_items = server.compute_completions(Some(uri), Some(21), Some(9));
        let labels: Vec<&str> = hero_items
            .iter()
            .filter_map(|item| item.get("label").and_then(|v| v.as_str()))
            .collect();
        assert!(labels.contains(&"name"), "missing field name: {labels:?}");
        assert!(
            labels.contains(&"health"),
            "missing field health: {labels:?}"
        );
        assert!(
            labels.contains(&"take_damage"),
            "missing method take_damage: {labels:?}"
        );
        assert!(
            !labels.contains(&"score"),
            "private field score should not be offered on external hero.: {labels:?}"
        );

        // 2. Non-dot completion inside main() (line 20) includes local `hero`, constant `STARTING_HEALTH`, and builtin `println`
        let scope_items = server.compute_completions(Some(uri), Some(20), Some(4));
        let scope_labels: Vec<&str> = scope_items
            .iter()
            .filter_map(|item| item.get("label").and_then(|v| v.as_str()))
            .collect();
        assert!(scope_labels.contains(&"hero"));
        assert!(scope_labels.contains(&"STARTING_HEALTH"));
        assert!(scope_labels.contains(&"println"));

        // 3. Hover on `hero.take_damage`, `hero.health`, `STARTING_HEALTH`, `this`, `println`
        let hover_method = server
            .compute_hover(uri, src, 19, 10)
            .expect("hover on take_damage");
        assert!(
            hover_method.contains("Player.take_damage(int amount): void"),
            "{hover_method}"
        );

        let hover_const = server
            .compute_hover(uri, src, 18, 42)
            .expect("hover on STARTING_HEALTH");
        assert!(
            hover_const.contains("const int STARTING_HEALTH"),
            "{hover_const}"
        );

        let hover_this = server
            .compute_hover(uri, src, 12, 9)
            .expect("hover on this");
        assert!(hover_this.contains("(this) Player"), "{hover_this}");

        let hover_println = server
            .compute_hover(uri, src, 20, 6)
            .expect("hover on println");
        assert!(hover_println.contains("func println"), "{hover_println}");

        // 4. Go-to-definition on `hero.take_damage` -> line 11 (`public func take_damage`)
        let def_loc = server
            .compute_definition(uri, src, 19, 10)
            .expect("def on hero.take_damage");
        let def_line = def_loc
            .get("range")
            .and_then(|r| r.get("start"))
            .and_then(|s| s.get("line"))
            .and_then(JsonValue::as_i64);
        assert_eq!(def_line, Some(11));

        // 5. SignatureHelp on `hero.take_damage(35)` and `new Player(...)`
        let sig_method = server
            .compute_signature_help(uri, src, 19, 22)
            .expect("sig help on hero.take_damage");
        assert!(sig_method
            .to_json_string()
            .contains("Player.take_damage(int amount): void"));

        let sig_ctor = server
            .compute_signature_help(uri, src, 18, 40)
            .expect("sig help on new Player");
        assert!(sig_ctor
            .to_json_string()
            .contains("Player.new(string name, int health)"));
    }

    #[test]
    fn intellisense_resolves_closure_locals_transitive_stdlib_chains_namespaces_and_auto_imports() {
        let mut server = LspServer::new();
        let workspace_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root")
            .to_path_buf();
        let fake_doc_path = workspace_dir.join("examples").join("lsp_closure_probe.syn");
        let uri = super::path_to_uri(&fake_doc_path);

        let src = r#"import "web";
import "sqlite";
import "json";

namespace HelperNs {
    func formatTag(string s): string {
        return s.trim();
    }
}

class TaskItem {
    public static int MAX_TITLE = 200;
    public int id;
    public string title;
    public func toJson(): string { return "{}"; }
}

func buildApp(SqliteDb db): App {
    App app = new App();
    app.get("/tasks", (Context ctx) => {
        SqliteStmt stmt = db.prepare("SELECT id, title FROM tasks");
        TaskItem[] items = [];
        ctx.
        stmt.
        db.
        items[0].
        ctx.query("done").
        HelperNs.
        TaskItem.
        buildApp(db).
    })
    .tag("Tasks")
    .summary("List tasks");
    return app;
}
"#;
        server.store_document(uri.clone(), src.to_string());

        let labels_at = |srv: &LspServer, line: u32, col: u32| -> Vec<String> {
            srv.compute_completions(Some(&uri), Some(line), Some(col))
                .into_iter()
                .filter_map(|item| {
                    item.get("label")
                        .and_then(|v| v.as_str())
                        .map(str::to_string)
                })
                .collect()
        };

        // 1. Closure parameter `ctx.` -> Context methods from stdlib/web.syn
        let ctx_labels = labels_at(&server, 22, 12);
        assert!(
            ctx_labels.contains(&"json".to_string())
                && ctx_labels.contains(&"status".to_string())
                && ctx_labels.contains(&"query".to_string())
                && ctx_labels.contains(&"param".to_string()),
            "expected Context methods on ctx. inside closure, got: {ctx_labels:?}"
        );

        // 2. Closure local `stmt.` -> SqliteStmt methods from stdlib/sqlite.syn
        let stmt_labels = labels_at(&server, 23, 13);
        assert!(
            stmt_labels.contains(&"bindInt".to_string())
                && stmt_labels.contains(&"step".to_string())
                && stmt_labels.contains(&"getText".to_string())
                && stmt_labels.contains(&"close".to_string()),
            "expected SqliteStmt methods on stmt. inside closure, got: {stmt_labels:?}"
        );

        // 3. Outer captured parameter `db.` -> SqliteDb methods from stdlib/sqlite.syn
        let db_labels = labels_at(&server, 24, 11);
        assert!(
            db_labels.contains(&"prepare".to_string())
                && db_labels.contains(&"exec".to_string())
                && db_labels.contains(&"close".to_string()),
            "expected SqliteDb methods on db. inside closure, got: {db_labels:?}"
        );

        // 4. Indexed array element `items[0].` -> TaskItem fields & methods
        let item_labels = labels_at(&server, 25, 17);
        assert!(
            item_labels.contains(&"title".to_string())
                && item_labels.contains(&"toJson".to_string()),
            "expected TaskItem members on items[0]., got: {item_labels:?}"
        );

        // 5. Chained method call `ctx.query("done").` -> string built-in methods incl. slice & trim
        let chain_str_labels = labels_at(&server, 26, 26);
        assert!(
            chain_str_labels.contains(&"trim".to_string())
                && chain_str_labels.contains(&"slice".to_string())
                && chain_str_labels.contains(&"byteLength".to_string()),
            "expected string methods on ctx.query(\"done\")., got: {chain_str_labels:?}"
        );

        // 6. Namespace member access `HelperNs.`
        let ns_labels = labels_at(&server, 27, 17);
        assert!(
            ns_labels.contains(&"formatTag".to_string()),
            "expected namespace function on HelperNs., got: {ns_labels:?}"
        );

        // 7. Static field on class `TaskItem.`
        let static_labels = labels_at(&server, 28, 17);
        assert!(
            static_labels.contains(&"MAX_TITLE".to_string()),
            "expected static field MAX_TITLE on TaskItem., got: {static_labels:?}"
        );

        // 8. Function call chain `buildApp(db).` -> App methods from stdlib/web.syn
        let fn_chain_labels = labels_at(&server, 29, 21);
        assert!(
            fn_chain_labels.contains(&"get".to_string())
                && fn_chain_labels.contains(&"post".to_string())
                && fn_chain_labels.contains(&"listen".to_string()),
            "expected App methods on buildApp(db)., got: {fn_chain_labels:?}"
        );

        // 9. Non-dot completion inside closure includes ctx, stmt, items, db, App, Context, SqliteDb
        let scope_labels = labels_at(&server, 22, 8);
        for expected in ["ctx", "stmt", "items", "db", "App", "Context", "SqliteDb"] {
            assert!(
                scope_labels.contains(&expected.to_string()),
                "expected {expected} in closure scope completions"
            );
        }

        // 10. `import "` completion suggests stdlib modules
        let imp_uri = super::path_to_uri(&workspace_dir.join("examples").join("lsp_imp_probe.syn"));
        server.store_document(imp_uri.clone(), "import \"".to_string());
        let imp_labels: Vec<String> = server
            .compute_completions(Some(&imp_uri), Some(0), Some(8))
            .into_iter()
            .filter_map(|item| {
                item.get("label")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
            })
            .collect();
        for expected in [
            "web", "sqlite", "postgres", "http", "crypto", "email", "json",
        ] {
            assert!(
                imp_labels.contains(&expected.to_string()),
                "expected {expected} in import completions: {imp_labels:?}"
            );
        }

        // 11. Unimported stdlib auto-import completion (e.g. Sha256. without import "crypto";)
        let auto_uri =
            super::path_to_uri(&workspace_dir.join("examples").join("lsp_auto_probe.syn"));
        server.store_document(
            auto_uri.clone(),
            "func main(): void {\n    Sha256.\n}\n".to_string(),
        );
        let sha_items = server.compute_completions(Some(&auto_uri), Some(1), Some(11));
        let hash_item = sha_items
            .iter()
            .find(|item| item.get("label").and_then(|v| v.as_str()) == Some("hash"))
            .expect("Sha256. should resolve hash from unimported crypto stdlib");
        let edits = hash_item
            .get("additionalTextEdits")
            .and_then(|v| v.as_array())
            .expect("auto-import additionalTextEdits should be attached");
        assert!(
            edits.iter().any(|e| e
                .get("newText")
                .and_then(|t| t.as_str())
                .is_some_and(|s| s.contains("import \"crypto\";"))),
            "expected auto-import edit for crypto: {edits:?}"
        );

        // 12. Even when an unrelated top-level block has broken syntax (so AST recovery returns None),
        // raw import extraction + lexical closure param scanner still resolves `ctx.` and `stmt.`!
        let broken_uri =
            super::path_to_uri(&workspace_dir.join("examples").join("lsp_broken_probe.syn"));
        let broken_src = r#"import "web";
import "sqlite";

func brokenTop( { ??? }

func handler(SqliteDb db): void {
    App app = new App();
    app.post("/tasks", (Context ctx) => {
        SqliteStmt stmt = db.prepare("SELECT 1");
        ctx.
        stmt.
    });
}
"#;
        server.store_document(broken_uri.clone(), broken_src.to_string());
        let broken_ctx: Vec<String> = server
            .compute_completions(Some(&broken_uri), Some(9), Some(12))
            .into_iter()
            .filter_map(|i| i.get("label").and_then(|v| v.as_str()).map(str::to_string))
            .collect();
        assert!(
            broken_ctx.contains(&"json".to_string()) && broken_ctx.contains(&"status".to_string()),
            "expected lexical+import fallback to resolve ctx. even in broken file: {broken_ctx:?}"
        );
        let broken_stmt: Vec<String> = server
            .compute_completions(Some(&broken_uri), Some(10), Some(13))
            .into_iter()
            .filter_map(|i| i.get("label").and_then(|v| v.as_str()).map(str::to_string))
            .collect();
        assert!(
            broken_stmt.contains(&"bindInt".to_string())
                && broken_stmt.contains(&"step".to_string()),
            "expected lexical+import fallback to resolve stmt. even in broken file: {broken_stmt:?}"
        );

        // 13. Multi-line fluent chain `.summary("Health check").;` resolves Route members!
        let fluent_uri =
            super::path_to_uri(&workspace_dir.join("examples").join("lsp_fluent_probe.syn"));
        let fluent_src = r#"import "web";

func makeApp(): App {
    App app = new App();
    app.get("/health", (Context ctx) => {
        // comment with ) and " inside closure
        ctx.text("ok");
    })
    .tag("System")
    .summary("Health check").;
    return app;
}
"#;
        server.store_document(fluent_uri.clone(), fluent_src.to_string());
        let fluent_labels: Vec<String> = server
            .compute_completions(Some(&fluent_uri), Some(9), Some(29))
            .into_iter()
            .filter_map(|i| i.get("label").and_then(|v| v.as_str()).map(str::to_string))
            .collect();
        assert!(
            fluent_labels.contains(&"description".to_string())
                && fluent_labels.contains(&"request".to_string())
                && fluent_labels.contains(&"response".to_string())
                && fluent_labels.contains(&"with".to_string()),
            "expected Route methods on multi-line fluent chain .summary(...).;, got: {fluent_labels:?}"
        );

        // 14. Inferred `func name = lambda` hover & return-type chained member completion!
        let fn_var_uri = super::path_to_uri(
            &workspace_dir
                .join("examples")
                .join("lsp_func_var_probe.syn"),
        );
        let fn_var_src = r#"import "web";

func main(): void {
    func doubleIt = (int x) => x * 2;
    const func makeApp = () => new App();
    int r = doubleIt(21);
    makeApp().
}
"#;
        server.store_document(fn_var_uri.clone(), fn_var_src.to_string());
        let hover_double = server
            .compute_hover(&fn_var_uri, fn_var_src, 5, 14)
            .expect("hover on doubleIt");
        assert!(
            hover_double.contains("(int) => int doubleIt"),
            "expected inferred function signature in hover: {hover_double}"
        );
        let make_app_labels: Vec<String> = server
            .compute_completions(Some(&fn_var_uri), Some(6), Some(14))
            .into_iter()
            .filter_map(|i| i.get("label").and_then(|v| v.as_str()).map(str::to_string))
            .collect();
        assert!(
            make_app_labels.contains(&"get".to_string())
                && make_app_labels.contains(&"listen".to_string()),
            "expected App methods on makeApp()., got: {make_app_labels:?}"
        );
    }

    #[test]
    fn lsp_resolves_git_and_path_packages_with_type_safety_completions_hover_and_definition() {
        let base =
            std::env::temp_dir().join(format!("syntra_lsp_git_pkg_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("src")).unwrap();

        let git_dep = syntra_frontend::PackageDependency {
            name: "remote_kit".to_string(),
            version: None,
            path: None,
            git: Some("https://github.com/example/remote-kit.git".to_string()),
            branch: None,
            tag: None,
            rev: None,
        };
        let git_cache = syntra_frontend::git_dependency_cache_dir(&base, &git_dep).unwrap();
        std::fs::create_dir_all(git_cache.join("src")).unwrap();
        let remote_lib = git_cache.join("src").join("main.syn");
        std::fs::write(
            &remote_lib,
            r#"/// Remote API client from git package.
public class RemoteClient {
    public string endpoint;
    new(string endpoint) {
        this.endpoint = endpoint;
    }
    /// Greets a user through the remote endpoint.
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

        let local_pkg = base.join("packages").join("local_kit");
        std::fs::create_dir_all(local_pkg.join("src")).unwrap();
        std::fs::write(
            local_pkg.join("src").join("main.syn"),
            "public func addNums(int a, int b): int { return a + b; }\n",
        )
        .unwrap();
        std::fs::write(
            local_pkg.join("src").join("math.syn"),
            "public func triple(int x): int { return x * 3; }\n",
        )
        .unwrap();

        std::fs::write(
            base.join("Package.syn"),
            r#"package Config {
    name = "lsp_pkg_demo"
    version = "0.1.0"
    dependencies = [
        Dependency.git("remote_kit", "https://github.com/example/remote-kit.git"),
        Dependency.path("local_kit", "packages/local_kit")
    ]
}
"#,
        )
        .unwrap();

        let mut server = LspServer::new();
        let main_path = base.join("src").join("main.syn");
        let main_uri = super::path_to_uri(&main_path);

        // 1. Valid typed code using both git & path packages (including submodule) -> 0 diagnostics
        let ok_src = r#"import "remote_kit";
import "local_kit";
import "local_kit/math";

func main(): void {
    RemoteClient rc = remote_kit.makeClient("https://api.example.com");
    string msg = rc.greet("Ada");
    int total = local_kit.addNums(math.triple(2), 4);
    println(msg + total);
}
"#;
        server.store_document(main_uri.clone(), ok_src.to_string());
        let ok_diag = server.publish_diagnostics(&main_uri, ok_src).unwrap();
        let ok_list = ok_diag
            .get("params")
            .and_then(|p| p.get("diagnostics"))
            .and_then(|d| d.as_array())
            .unwrap();
        assert!(
            ok_list.is_empty(),
            "expected 0 diagnostics for valid git/path package usage, got: {ok_list:?}"
        );

        // 2. Type mismatch & unknown member on git package class -> real LSP diagnostics
        let bad_src = r#"import "remote_kit";

func main(): void {
    RemoteClient rc = remote_kit.makeClient("https://api.example.com");
    int wrong = rc.greet("Ada");
    rc.missingMethod();
}
"#;
        server.store_document(main_uri.clone(), bad_src.to_string());
        let bad_diag = server.publish_diagnostics(&main_uri, bad_src).unwrap();
        let bad_list = bad_diag
            .get("params")
            .and_then(|p| p.get("diagnostics"))
            .and_then(|d| d.as_array())
            .unwrap();
        assert!(
            bad_list.len() >= 2,
            "expected type mismatch + unknown method diagnostics for git package, got: {bad_list:?}"
        );

        // 3. `import "` completion lists git package, path package, and submodule
        let imp_src = "import \"";
        server.store_document(main_uri.clone(), imp_src.to_string());
        let imp_labels: Vec<String> = server
            .compute_completions(Some(&main_uri), Some(0), Some(8))
            .into_iter()
            .filter_map(|i| i.get("label").and_then(|v| v.as_str()).map(str::to_string))
            .collect();
        assert!(
            imp_labels.contains(&"remote_kit".to_string())
                && imp_labels.contains(&"local_kit".to_string())
                && imp_labels.contains(&"local_kit/math".to_string()),
            "expected git/path package & submodule in import completions, got: {imp_labels:?}"
        );

        // 4. Member completion on `rc.` + namespace completion on `remote_kit.`
        let comp_src = r#"import "remote_kit";

func main(): void {
    RemoteClient rc = remote_kit.makeClient("https://api.example.com");
    rc.
    remote_kit.
}
"#;
        server.store_document(main_uri.clone(), comp_src.to_string());
        let rc_labels: Vec<String> = server
            .compute_completions(Some(&main_uri), Some(4), Some(7))
            .into_iter()
            .filter_map(|i| i.get("label").and_then(|v| v.as_str()).map(str::to_string))
            .collect();
        assert!(
            rc_labels.contains(&"greet".to_string()) && rc_labels.contains(&"endpoint".to_string()),
            "expected RemoteClient members on rc., got: {rc_labels:?}"
        );

        let ns_labels: Vec<String> = server
            .compute_completions(Some(&main_uri), Some(5), Some(15))
            .into_iter()
            .filter_map(|i| i.get("label").and_then(|v| v.as_str()).map(str::to_string))
            .collect();
        assert!(
            ns_labels.contains(&"makeClient".to_string()),
            "expected makeClient on remote_kit., got: {ns_labels:?}"
        );

        // 5. Hover + Go-to-Definition resolve into the git package cache file
        server.store_document(main_uri.clone(), ok_src.to_string());
        let hover = server
            .compute_hover(&main_uri, ok_src, 6, 22)
            .expect("expected hover for rc.greet");
        assert!(
            hover.contains("greet"),
            "expected greet signature in hover, got: {hover}"
        );

        let def = server
            .compute_definition(&main_uri, ok_src, 5, 8)
            .expect("expected go-to-definition for RemoteClient");
        let def_uri = def.get("uri").and_then(|u| u.as_str()).unwrap_or_default();
        assert!(
            def_uri.ends_with("/src/main.syn") && def_uri.contains("remote_kit"),
            "expected definition URI inside cached git package, got: {def_uri}"
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn lsp_enforces_strict_visibility_and_aliased_selective_imports() {
        let base =
            std::env::temp_dir().join(format!("syntra_lsp_phase1_vis_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("src")).unwrap();
        let pkg_a = base.join("packages").join("pkg_a");
        std::fs::create_dir_all(pkg_a.join("src")).unwrap();
        std::fs::write(
            pkg_a.join("Package.syn"),
            "package Config {\n    name = \"pkg_a\"\n    version = \"1.0.0\"\n    dependencies = []\n}\n",
        )
        .unwrap();
        std::fs::write(
            pkg_a.join("src/main.syn"),
            r#"class WireHelper {
    public func secret(): int { return 7; }
}
private func fileOnly(): int { return 9; }
public class Client {
    public func ping(): string { return "pong"; }
}
public func version(): int { return 101; }
func main(): int { return 0; }
"#,
        )
        .unwrap();
        std::fs::write(
            base.join("Package.syn"),
            r#"package Config {
    name = "app"
    version = "0.1.0"
    dependencies = [
        Dependency.path("pkg_a", "packages/pkg_a")
    ]
}
"#,
        )
        .unwrap();

        let mut server = LspServer::new();
        let main_path = base.join("src/main.syn");
        let main_uri = super::path_to_uri(&main_path);

        // 1. Aliased import: valid type check, `a.` suggests Client & version, hides WireHelper & fileOnly
        let alias_src = r#"import "pkg_a" as a;

func main(): void {
    a.Client c = new a.Client();
    string s = c.ping();
    int v = a.version();
    a.
    c.
    println(s + v);
}
"#;
        server.store_document(main_uri.clone(), alias_src.to_string());
        let a_labels: Vec<String> = server
            .compute_completions(Some(&main_uri), Some(6), Some(6))
            .into_iter()
            .filter_map(|i| i.get("label").and_then(|v| v.as_str()).map(str::to_string))
            .collect();
        assert!(
            a_labels.contains(&"Client".to_string()) && a_labels.contains(&"version".to_string()),
            "expected Client and version on `a.`, got: {a_labels:?}"
        );
        assert!(
            !a_labels.contains(&"WireHelper".to_string())
                && !a_labels.contains(&"fileOnly".to_string()),
            "private/package-private symbols must not leak on `a.`, got: {a_labels:?}"
        );
        let c_labels: Vec<String> = server
            .compute_completions(Some(&main_uri), Some(7), Some(6))
            .into_iter()
            .filter_map(|i| i.get("label").and_then(|v| v.as_str()).map(str::to_string))
            .collect();
        assert!(
            c_labels.contains(&"ping".to_string()),
            "expected ping method on aliased class instance `c.`, got: {c_labels:?}"
        );

        // 2. Selective import of package-private WireHelper emits [LANG-022] in LSP diagnostics
        let bad_vis = "import { WireHelper } from \"pkg_a\";\nfunc main(): void {}\n";
        server.store_document(main_uri.clone(), bad_vis.to_string());
        let diag = server.publish_diagnostics(&main_uri, bad_vis).unwrap();
        let diags = diag
            .get("params")
            .and_then(|p| p.get("diagnostics"))
            .and_then(|d| d.as_array())
            .unwrap();
        assert!(
            diags
                .iter()
                .any(|d| d.get("code").and_then(|c| c.as_str()) == Some("LANG-022")),
            "expected LANG-022 in LSP diagnostics for package-private import, got: {diags:?}"
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn lsp_multifile_package_definition_location_links_enums_constructors_and_clickable_imports() {
        let base =
            std::env::temp_dir().join(format!("syntra_lsp_multifile_links_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("src")).unwrap();

        let kit = base.join("packages").join("kit");
        std::fs::create_dir_all(kit.join("src")).unwrap();
        std::fs::write(
            kit.join("Package.syn"),
            "package Config {\n    name = \"kit\"\n    version = \"1.0.0\"\n    dependencies = []\n}\n",
        )
        .unwrap();
        std::fs::write(
            kit.join("src/types.syn"),
            r#"/// Execution mode for KitPool.
public enum KitMode {
    Fast,
    Safe,
    public func label(): string {
        return "mode";
    }
}
"#,
        )
        .unwrap();
        std::fs::write(
            kit.join("src/pool.syn"),
            r#"import "./types";

/// Connection pool for kit.
public class KitPool {
    public string host;
    public KitMode mode;

    new(string host, KitMode mode) {
        this.host = host;
        this.mode = mode;
    }

    /// Checks pool liveness.
    public func ping(): string {
        return this.host;
    }
}
"#,
        )
        .unwrap();
        std::fs::write(
            kit.join("src/main.syn"),
            "import \"./types\";\nimport \"./pool\";\n",
        )
        .unwrap();
        std::fs::write(
            base.join("Package.syn"),
            r#"package Config {
    name = "demo_app"
    version = "0.1.0"
    dependencies = [
        Dependency.path("kit", "packages/kit")
    ]
}
"#,
        )
        .unwrap();

        let mut server = LspServer::new();
        // Advertise definition.linkSupport = true (just like VS Code / Antigravity client.ts)
        let init_msg = JsonParser::parse(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"capabilities":{"textDocument":{"definition":{"linkSupport":true}}}}}"#,
        )
        .unwrap();
        server.handle_message(&init_msg);
        assert!(server.supports_definition_link);

        let main_path = base.join("src/main.syn");
        let main_uri = super::path_to_uri(&main_path);
        let src = r#"import "kit";
import "kit" as k;
import { KitPool, KitMode as Mode } from "kit";

func main(): void {
    KitPool p = new KitPool("localhost", KitMode.Fast);
    string s = p.ping();
    k.KitMode km = k.KitMode.Safe;
    Mode m2 = Mode.Fast;
    println(s + km.toString() + m2.label());
    k.
}
"#;
        server.store_document(main_uri.clone(), src.to_string());

        // 1. Clickable `import "kit";` jumps to kit/src/main.syn
        let imp_def = server
            .compute_definition(&main_uri, src, 0, 9)
            .expect("clickable import path");
        let imp_link = imp_def
            .as_array()
            .and_then(|a| a.first())
            .expect("LocationLink[]");
        assert!(
            imp_link
                .get("targetUri")
                .and_then(|u| u.as_str())
                .is_some_and(|u| u.ends_with("/packages/kit/src/main.syn")),
            "expected kit/src/main.syn, got: {imp_link:?}"
        );

        // 2. Clickable selective import symbols (`KitPool` -> pool.syn, `Mode` -> types.syn)
        let sel_pool = server
            .compute_definition(&main_uri, src, 2, 11)
            .expect("selective KitPool def");
        let sel_pool_link = sel_pool.as_array().unwrap().first().unwrap();
        assert!(
            sel_pool_link
                .get("targetUri")
                .and_then(|u| u.as_str())
                .is_some_and(|u| u.ends_with("/packages/kit/src/pool.syn")),
            "expected pool.syn, got: {sel_pool_link:?}"
        );
        let sel_mode = server
            .compute_definition(&main_uri, src, 2, 30)
            .expect("selective Mode alias def");
        let sel_mode_link = sel_mode.as_array().unwrap().first().unwrap();
        assert!(
            sel_mode_link
                .get("targetUri")
                .and_then(|u| u.as_str())
                .is_some_and(|u| u.ends_with("/packages/kit/src/types.syn")),
            "expected types.syn, got: {sel_mode_link:?}"
        );

        // 3. `KitPool` type ref -> pool.syn with full class body in targetRange (lines 3..16)
        let cls_def = server
            .compute_definition(&main_uri, src, 5, 6)
            .expect("KitPool class def");
        let cls_link = cls_def.as_array().unwrap().first().unwrap();
        assert!(
            cls_link
                .get("targetUri")
                .and_then(|u| u.as_str())
                .is_some_and(|u| u.ends_with("/packages/kit/src/pool.syn")),
            "expected pool.syn (not main.syn barrel!), got: {cls_link:?}"
        );
        let link_line = |link: &JsonValue, bound: &str| -> Option<i64> {
            link.get("targetRange")
                .and_then(|r| r.get(bound))
                .and_then(|p| p.get("line"))
                .and_then(JsonValue::as_i64)
        };
        fn link_uri(link: &JsonValue) -> &str {
            link.get("targetUri").and_then(|u| u.as_str()).unwrap_or("")
        }

        let cls_start = link_line(cls_link, "start").unwrap();
        let cls_end = link_line(cls_link, "end").unwrap();
        assert_eq!(cls_start, 3, "class KitPool starts at line 3");
        assert!(
            cls_end >= 15,
            "targetRange must include full class implementation body: {cls_start}..{cls_end}"
        );

        // 4. `new KitPool(...)` -> jumps directly to `new(...)` constructor in pool.syn (line 7)
        let ctor_def = server
            .compute_definition(&main_uri, src, 5, 22)
            .expect("new KitPool constructor def");
        let ctor_link = ctor_def.as_array().unwrap().first().unwrap();
        assert!(link_uri(ctor_link).ends_with("/packages/kit/src/pool.syn"));
        assert_eq!(link_line(ctor_link, "start"), Some(7));

        // 5. `p.ping()` -> jumps directly to `public func ping()` in pool.syn (line 13..15)
        let ping_def = server
            .compute_definition(&main_uri, src, 6, 19)
            .expect("p.ping def");
        let ping_link = ping_def.as_array().unwrap().first().unwrap();
        assert!(link_uri(ping_link).ends_with("/packages/kit/src/pool.syn"));
        assert_eq!(link_line(ping_link, "start"), Some(13));
        assert_eq!(link_line(ping_link, "end"), Some(15));

        // 6. `KitMode.Fast` -> jumps to `Fast` variant in types.syn (line 2) + hover works
        let var_def = server
            .compute_definition(&main_uri, src, 5, 51)
            .expect("KitMode.Fast def");
        let var_link = var_def.as_array().unwrap().first().unwrap();
        assert!(link_uri(var_link).ends_with("/packages/kit/src/types.syn"));
        assert_eq!(link_line(var_link, "start"), Some(2));

        let var_hover = server
            .compute_hover(&main_uri, src, 5, 51)
            .expect("hover on KitMode.Fast");
        assert!(var_hover.contains("KitMode.Fast"), "{var_hover}");

        // 7. Aliased package `k.` completion includes BOTH `KitPool` AND enum `KitMode` + hover on `k.KitMode`
        let k_labels: Vec<String> = server
            .compute_completions(Some(&main_uri), Some(10), Some(6))
            .into_iter()
            .filter_map(|i| i.get("label").and_then(|v| v.as_str()).map(str::to_string))
            .collect();
        assert!(
            k_labels.contains(&"KitPool".to_string()) && k_labels.contains(&"KitMode".to_string()),
            "expected KitPool and KitMode on aliased `k.`, got: {k_labels:?}"
        );
        let k_enum_hover = server
            .compute_hover(&main_uri, src, 7, 24)
            .expect("hover on k.KitMode");
        assert!(k_enum_hover.contains("enum k.KitMode"), "{k_enum_hover}");

        // 8. Selective import completion: `import {  } from "kit";`
        let sel_src = "import {  } from \"kit\";\n";
        server.store_document(main_uri.clone(), sel_src.to_string());
        let sel_labels: Vec<String> = server
            .compute_completions(Some(&main_uri), Some(0), Some(9))
            .into_iter()
            .filter_map(|i| i.get("label").and_then(|v| v.as_str()).map(str::to_string))
            .collect();
        assert!(
            sel_labels.contains(&"KitPool".to_string())
                && sel_labels.contains(&"KitMode".to_string()),
            "expected exported kit symbols in selective import completion, got: {sel_labels:?}"
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn lsp_non_null_chains_generics_substitution_unresolved_import_and_clean_diagnostics() {
        let base = std::env::temp_dir().join(format!(
            "syntra_lsp_generics_nonnull_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("src")).unwrap();

        let pkg = base.join("packages").join("store");
        std::fs::create_dir_all(pkg.join("src")).unwrap();
        std::fs::write(
            pkg.join("Package.syn"),
            "package Config {\n    name = \"store\"\n    version = \"1.0.0\"\n    dependencies = []\n}\n",
        )
        .unwrap();
        std::fs::write(
            pkg.join("src/main.syn"),
            r#"public class Blob {
    public string key;
    public int sizeBytes;
    new(string key, int sizeBytes) {
        this.key = key;
        this.sizeBytes = sizeBytes;
    }
    public func summary(): string {
        return this.key;
    }
}

public class Maybe<T> {
    public T value;
    public func unwrap(): T {
        return this.value;
    }
}

public func fetchBlob(): Blob? {
    return new Blob("a", 10);
}
"#,
        )
        .unwrap();
        std::fs::write(
            base.join("Package.syn"),
            r#"package Config {
    name = "gen_demo"
    version = "0.1.0"
    dependencies = [
        Dependency.path("store", "packages/store")
    ]
}
"#,
        )
        .unwrap();

        let mut server = LspServer::new();
        let main_path = base.join("src/main.syn");
        let main_uri = super::path_to_uri(&main_path);

        let src = r#"import "store";

func testChains(
    Blob? opt,
    Maybe<Blob> boxed,
    Map<string, Blob> byKey,
    Task<Blob> pending,
    Channel<Blob> ch,
    Blob[] list
): void {
    opt!.
    boxed.unwrap().
    byKey.get("k").
    pending.join().
    ch.recv().
    list.firstOrNull()!.
    string k = opt!.key;
}
"#;
        server.store_document(main_uri.clone(), src.to_string());

        let labels_at = |srv: &LspServer, line: u32, col: u32| -> Vec<String> {
            srv.compute_completions(Some(&main_uri), Some(line), Some(col))
                .into_iter()
                .filter_map(|i| i.get("label").and_then(|v| v.as_str()).map(str::to_string))
                .collect()
        };

        for (label, line, col) in [
            ("opt!.", 10, 9),
            ("boxed.unwrap().", 11, 19),
            ("byKey.get(\"k\").", 12, 19),
            ("pending.join().", 13, 19),
            ("ch.recv().", 14, 14),
            ("list.firstOrNull()!.", 15, 24),
        ] {
            let items = labels_at(&server, line, col);
            assert!(
                items.contains(&"key".to_string())
                    && items.contains(&"sizeBytes".to_string())
                    && items.contains(&"summary".to_string()),
                "{label} must resolve Blob members, got: {items:?}"
            );
            assert!(
                !items.contains(&"println".to_string()),
                "{label} must not leak top-level globals: {items:?}"
            );
        }

        // Nullable & generic types preserved in local hover
        let hover_opt = server
            .compute_hover(&main_uri, src, 16, 16)
            .expect("hover on opt");
        assert!(
            hover_opt.contains("Blob? opt"),
            "expected nullable `?` in hover: {hover_opt}"
        );

        let hover_key = server
            .compute_hover(&main_uri, src, 16, 21)
            .expect("hover on opt!.key");
        assert!(
            hover_key.contains("Blob.key"),
            "expected Blob.key hover: {hover_key}"
        );

        let hover_boxed = server
            .compute_hover(&main_uri, src, 11, 6)
            .expect("hover on boxed");
        assert!(
            hover_boxed.contains("Maybe<Blob> boxed"),
            "expected Maybe<Blob> in hover: {hover_boxed}"
        );

        // File parse cache populated after loading package
        assert!(
            !server.file_parse_cache.borrow().is_empty(),
            "expected file_parse_cache to cache parsed imported files"
        );

        // Unresolved import emits LANG-023 diagnostic
        let bad_imp = "import \"nonexistent_package_xyz\";\nfunc main(): void {}\n";
        server.store_document(main_uri.clone(), bad_imp.to_string());
        let bad_imp_diag = server.publish_diagnostics(&main_uri, bad_imp).unwrap();
        let bad_imp_list = bad_imp_diag
            .get("params")
            .and_then(|p| p.get("diagnostics"))
            .and_then(|d| d.as_array())
            .unwrap();
        assert!(
            bad_imp_list
                .iter()
                .any(|d| d.get("code").and_then(|c| c.as_str()) == Some("LANG-023")),
            "expected LANG-023 for unresolved import, got: {bad_imp_list:?}"
        );

        // Selective import missing return type must NOT leak `__priv_s` internal names
        let partial_sel = r#"import { fetchBlob } from "store";
func main(): void {
    int wrong = fetchBlob();
}
"#;
        server.store_document(main_uri.clone(), partial_sel.to_string());
        let sel_diag = server.publish_diagnostics(&main_uri, partial_sel).unwrap();
        let sel_list = sel_diag
            .get("params")
            .and_then(|p| p.get("diagnostics"))
            .and_then(|d| d.as_array())
            .unwrap();
        assert!(!sel_list.is_empty(), "expected type mismatch diagnostic");
        for d in sel_list {
            let msg = d.get("message").and_then(|m| m.as_str()).unwrap_or("");
            assert!(
                !msg.contains("__priv_"),
                "internal mangled name leaked into diagnostic: {msg}"
            );
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn lsp_workspace_index_semantic_references_safe_cross_file_rename_type_def_and_impl() {
        let base = std::env::temp_dir().join(format!(
            "syntra_lsp_tier1_ws_semantic_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("src")).unwrap();
        std::fs::create_dir_all(base.join("vendor/extpkg/src")).unwrap();
        std::fs::write(
            base.join("vendor/extpkg/Package.syn"),
            "package Config {\n    name = \"extpkg\"\n    version = \"1.0.0\"\n    dependencies = []\n}\n",
        )
        .unwrap();
        std::fs::write(
            base.join("vendor/extpkg/src/main.syn"),
            "public class ExtThing {\n    public string label;\n}\n",
        )
        .unwrap();
        std::fs::write(
            base.join("Package.syn"),
            "package Config {\n    name = \"ws_demo\"\n    version = \"0.1.0\"\n    dependencies = [\n        Dependency.path(\"extpkg\", \"vendor/extpkg\")\n    ]\n}\n",
        )
        .unwrap();

        let models_path = base.join("src/models.syn");
        let models_src = r#"public interface Greeter {
    func hello(): string;
}

public class User implements Greeter {
    public string uid;
    new(string uid) {
        this.uid = uid;
    }
    public func hello(): string {
        return "hi " + this.uid;
    }
}

public class BotUser implements Greeter {
    public func hello(): string {
        return "beep";
    }
}

public class Order {
    public string uid;
    new(string uid) {
        this.uid = uid;
    }
}
"#;
        std::fs::write(&models_path, models_src).unwrap();

        let service_path = base.join("src/service.syn");
        let service_src = r#"import "./models";

public func describePair(User u, Order o): string {
    return u.uid + ":" + o.uid;
}
"#;
        std::fs::write(&service_path, service_src).unwrap();

        let main_path = base.join("src/main.syn");
        let main_src = r#"import "./models";
import "./service";
import "extpkg";

func main(): void {
    User u = new User("u1");
    Order o = new Order("o1");
    ExtThing ex = new ExtThing();
    println(u.uid + o.uid + describePair(u, o) + ex.label);
}
"#;
        std::fs::write(&main_path, main_src).unwrap();

        let mut server = LspServer::new();
        let root_uri = super::path_to_uri(&base);
        let init_msg = JsonParser::parse(&format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"rootUri":"{root_uri}","capabilities":{{"textDocument":{{"definition":{{"linkSupport":true}}}}}}}}}}"#
        ))
        .unwrap();
        server.handle_message(&init_msg);

        // Open ONLY main.syn — models.syn and service.syn remain UNOPENED on disk!
        let main_uri = super::path_to_uri(&main_path);
        let models_uri = super::path_to_uri(&models_path.canonicalize().unwrap());
        let service_uri = super::path_to_uri(&service_path.canonicalize().unwrap());
        server.store_document(main_uri.clone(), main_src.to_string());

        // 1. workspace/symbol finds `Order` & `describePair` in UNOPENED workspace files
        let ws_syms = server.compute_workspace_symbols_indexed("Order");
        assert!(
            ws_syms
                .iter()
                .any(|s| s.get("name").and_then(|n| n.as_str()) == Some("Order")
                    && s.get("location")
                        .and_then(|l| l.get("uri"))
                        .and_then(|u| u.as_str())
                        == Some(models_uri.as_str())),
            "workspace/symbol must index unopened models.syn: {ws_syms:?}"
        );

        // 2. Semantic cross-file references on `u.uid` (line 8, col 14) MUST include:
        //    - models.syn (User.uid decl + this.uid usages)
        //    - service.syn (u.uid, NOT o.uid!)
        //    - main.syn (u.uid, NOT o.uid!)
        let refs = server.compute_references_semantic(&main_uri, main_src, 8, 14, true);
        let ref_uris: Vec<&str> = refs
            .iter()
            .filter_map(|r| r.get("uri").and_then(|u| u.as_str()))
            .collect();
        assert!(
            ref_uris.contains(&main_uri.as_str())
                && ref_uris.contains(&models_uri.as_str())
                && ref_uris.contains(&service_uri.as_str()),
            "references on u.uid must span open & unopened files: {refs:?}"
        );
        // Verify `o.uid` in main.syn (line 8, col 22) is NOT matched!
        assert!(
            !refs.iter().any(
                |r| r.get("uri").and_then(|u| u.as_str()) == Some(main_uri.as_str())
                    && r.get("range")
                        .and_then(|rg| rg.get("start"))
                        .and_then(|p| p.get("character"))
                        .and_then(JsonValue::as_i64)
                        == Some(22)
            ),
            "references on User.uid must NOT match unrelated Order.uid: {refs:?}"
        );

        // 3. Semantic cross-file rename on `u.uid` -> `userId` updates all 3 files and leaves Order.uid untouched!
        let rename_edit = server
            .compute_rename_semantic(&main_uri, main_src, 8, 14, "userId")
            .expect("rename workspace edit");
        let changes = rename_edit
            .get("changes")
            .and_then(|c| c.as_object())
            .expect("changes object");
        assert!(changes.contains_key(&main_uri));
        assert!(changes.contains_key(&models_uri));
        assert!(changes.contains_key(&service_uri));
        let main_edits = changes.get(&main_uri).and_then(|v| v.as_array()).unwrap();
        assert_eq!(
            main_edits.len(),
            1,
            "only u.uid in main.syn should be renamed, NOT o.uid: {main_edits:?}"
        );
        let svc_edits = changes
            .get(&service_uri)
            .and_then(|v| v.as_array())
            .unwrap();
        assert_eq!(
            svc_edits.len(),
            1,
            "only u.uid in unopened service.syn should be renamed, NOT o.uid: {svc_edits:?}"
        );

        // 4. prepareRename refuses read-only vendor symbol `ExtThing` (line 7, col 6)
        assert!(
            server
                .compute_prepare_rename_semantic(&main_uri, main_src, 7, 6)
                .is_none(),
            "prepareRename must refuse read-only vendor package symbols"
        );

        // 5. textDocument/typeDefinition on local variable `u` (line 8, col 12) jumps to `class User` in models.syn
        let tdef = server
            .compute_type_definition(&main_uri, main_src, 8, 12)
            .expect("typeDefinition on u");
        let tlink = tdef.as_array().unwrap().first().unwrap();
        assert_eq!(
            tlink.get("targetUri").and_then(|u| u.as_str()),
            Some(models_uri.as_str())
        );
        assert_eq!(
            tlink
                .get("targetRange")
                .and_then(|r| r.get("start"))
                .and_then(|p| p.get("line"))
                .and_then(JsonValue::as_i64),
            Some(4),
            "typeDefinition on `u` must jump to `class User` at line 4"
        );

        // 6. textDocument/implementation on `Greeter` in models.syn returns BOTH `User` and `BotUser`
        let impls = server.compute_implementation(&models_uri, models_src, 0, 19);
        assert_eq!(
            impls.len(),
            2,
            "expected 2 implementations (User & BotUser) of Greeter, got: {impls:?}"
        );
        let method_impls = server.compute_implementation(&models_uri, models_src, 1, 10);
        assert_eq!(
            method_impls.len(),
            2,
            "expected 2 method implementations of Greeter.hello, got: {method_impls:?}"
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn lsp_semantic_tokens_inlay_hints_code_lens_rich_code_actions_and_pkg_auto_import() {
        let base = std::env::temp_dir().join(format!(
            "syntra_lsp_tier1_ergonomics_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("src")).unwrap();
        let dep_dir = base.join("packages/mykit");
        std::fs::create_dir_all(dep_dir.join("src")).unwrap();
        std::fs::write(
            dep_dir.join("Package.syn"),
            "package Config {\n    name = \"mykit\"\n    version = \"1.0.0\"\n    dependencies = []\n}\n",
        )
        .unwrap();
        std::fs::write(
            dep_dir.join("src/main.syn"),
            "public class KitWidget {\n    public func paint(): void {}\n}\n",
        )
        .unwrap();
        std::fs::write(
            base.join("Package.syn"),
            "package Config {\n    name = \"ergo_app\"\n    version = \"0.1.0\"\n    dependencies = [\n        Dependency.path(\"mykit\", \"packages/mykit\")\n    ]\n}\n",
        )
        .unwrap();

        let mut server = LspServer::new();
        let main_path = base.join("src/main.syn");
        let main_uri = super::path_to_uri(&main_path);

        let src = r#"import "json";
import "crypto";
import "json";

public interface Worker {
    func run(int count): bool;
    func stop(): void;
}

public class PartialWorker implements Worker {
    public func run(int count): bool {
        return count > 0;
    }
}

public enum JobState {
    Queued,
    Running,
    Failed(string reason),
}

func greet(string who, int times): string {
    return who;
}

func test_basic(): int {
    return 0;
}

func main(): int {
    const int LIMIT = 3;
    func mapper = (int x) => x * 2;
    string msg = greet("Ada", LIMIT);
    JobState st = JobState.Queued;
    match (st) {
        JobState.Queued => {
            println(msg);
        },
    }
    return 0;
}
"#;
        server.store_document(main_uri.clone(), src.to_string());

        // 1. Full AST semantic tokens emit enum(2), enumMember(3), parameter(8), variable+readonly(9, mod 5), etc.
        let tok_data = server.compute_semantic_tokens_full(&main_uri, src);
        assert!(
            tok_data.len() >= 50,
            "expected rich AST semantic tokens, got len={}",
            tok_data.len()
        );
        let tok_types: Vec<u32> = tok_data.chunks(5).map(|c| c[3]).collect();
        assert!(tok_types.contains(&2), "missing enum token type");
        assert!(tok_types.contains(&3), "missing enumMember token type");
        assert!(tok_types.contains(&8), "missing parameter token type");
        assert!(tok_types.contains(&9), "missing variable token type");

        // 2. Inlay hints: inferred type on `func mapper = ...` AND param hints `who:`, `times:` on `greet("Ada", LIMIT)`
        let hints = server.compute_inlay_hints(&main_uri, src, 0, 50);
        let hint_labels: Vec<&str> = hints
            .iter()
            .filter_map(|h| h.get("label").and_then(|l| l.as_str()))
            .collect();
        assert!(
            hint_labels.iter().any(|l| l.contains("(int) => int")),
            "expected inferred type inlay hint on mapper: {hint_labels:?}"
        );
        assert!(
            hint_labels.contains(&"who:") && hint_labels.contains(&"times:"),
            "expected parameter name inlay hints on greet(\"Ada\", LIMIT): {hint_labels:?}"
        );

        // 3. CodeLens: Run/Debug on main, Run Test / Run Test (Native) on test_basic, reference counts on types
        let lenses = server.compute_code_lenses(&main_uri, src);
        let lens_cmds: Vec<&str> = lenses
            .iter()
            .filter_map(|l| {
                l.get("command")
                    .and_then(|c| c.get("command"))
                    .and_then(|s| s.as_str())
            })
            .collect();
        assert!(lens_cmds.contains(&"syntra.runFile"));
        assert!(lens_cmds.contains(&"syntra.debugFile"));
        assert!(lens_cmds.contains(&"syntra.runSingleTest"));
        assert!(lens_cmds.contains(&"syntra.runSingleTestNative"));
        assert!(lens_cmds.contains(&"syntra.showReferences"));

        // 4. Code actions:
        //    a) Implement missing interface method `stop` on PartialWorker (line 10)
        let iface_params = JsonParser::parse(
            r#"{"range":{"start":{"line":10,"character":4},"end":{"line":10,"character":4}},"context":{"diagnostics":[]}}"#,
        )
        .unwrap();
        let iface_actions = server.compute_code_actions(&main_uri, src, &iface_params);
        let impl_action = iface_actions
            .iter()
            .find(|a| {
                a.get("title")
                    .and_then(|t| t.as_str())
                    .is_some_and(|t| t.contains("Implement missing methods from 'Worker'"))
            })
            .expect("expected Implement missing methods QuickFix");
        assert!(
            impl_action.to_json_string().contains("func stop(): void"),
            "expected stop() stub: {impl_action:?}"
        );
        assert!(
            !impl_action.to_json_string().contains("func run("),
            "already-implemented run() must not be duplicated"
        );

        //    b) Generate missing match arms for JobState (line 35)
        let match_params = JsonParser::parse(
            r#"{"range":{"start":{"line":35,"character":8},"end":{"line":35,"character":8}},"context":{"diagnostics":[]}}"#,
        )
        .unwrap();
        let match_actions = server.compute_code_actions(&main_uri, src, &match_params);
        let arm_action = match_actions
            .iter()
            .find(|a| {
                a.get("title")
                    .and_then(|t| t.as_str())
                    .is_some_and(|t| t.contains("Generate missing match arms for 'JobState'"))
            })
            .expect("expected Generate missing match arms QuickFix");
        let arm_json = arm_action.to_json_string();
        assert!(
            arm_json.contains("JobState.Running") && arm_json.contains("JobState.Failed(reason)")
        );

        //    c) Organize Imports deduplicates and sorts `json`, `crypto`, `json` -> `crypto`, `json`
        let org_action = iface_actions
            .iter()
            .find(|a| a.get("kind").and_then(|k| k.as_str()) == Some("source.organizeImports"))
            .expect("expected Organize Imports code action");
        assert!(org_action
            .to_json_string()
            .contains("import \\\"crypto\\\";\\nimport \\\"json\\\";"));

        // 5. Workspace-package auto-import completion offers `KitWidget` from unimported `mykit`
        let comp_items = server.compute_completions(Some(&main_uri), Some(38), Some(4));
        let kit_item = comp_items
            .iter()
            .find(|i| i.get("label").and_then(|l| l.as_str()) == Some("KitWidget"))
            .expect("expected auto-import completion for unimported workspace package KitWidget");
        assert!(kit_item.to_json_string().contains("import \\\"mykit\\\";"));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn lsp_selection_range_range_formatting_call_hierarchy_type_hierarchy_and_file_watcher() {
        let base = std::env::temp_dir().join(format!(
            "syntra_lsp_tier1_hier_watch_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("src")).unwrap();

        let lib_path = base.join("src/lib.syn");
        std::fs::write(
            &lib_path,
            "public func computeScore(int x): int {\n    return x * 2;\n}\n",
        )
        .unwrap();

        let main_path = base.join("src/main.syn");
        let main_src = r#"import "./lib";

public interface Animal {
    func speak(): string;
}

public class Mammal implements Animal {
    public func speak(): string {
        return "...";
    }
}

public class Dog extends Mammal {
    public func speak(): string {
        return "woof";
    }
}

func runJob(): int {
  int val = computeScore(21) ;
    return val;
}

func main(): int {
    return runJob();
}
"#;
        std::fs::write(&main_path, main_src).unwrap();

        let mut server = LspServer::new();
        let root_uri = super::path_to_uri(&base);
        let init_msg = JsonParser::parse(&format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"rootUri":"{root_uri}","capabilities":{{}}}}}}"#
        ))
        .unwrap();
        server.handle_message(&init_msg);

        let main_uri = super::path_to_uri(&main_path);
        let lib_uri = super::path_to_uri(&lib_path.canonicalize().unwrap());
        server.store_document(main_uri.clone(), main_src.to_string());

        // 1. selectionRange nests identifier -> expr -> stmt -> block -> func -> file
        let sel_ranges = server.compute_selection_ranges(main_src, &[(19, 16)]);
        assert_eq!(sel_ranges.len(), 1);
        let mut depth = 0usize;
        let mut cur = Some(&sel_ranges[0]);
        while let Some(node) = cur {
            depth += 1;
            cur = node.get("parent");
        }
        assert!(
            depth >= 4,
            "expected nested selectionRange chain >= 4 levels, got {depth}"
        );

        // 2. rangeFormatting formats ONLY line 19 preserving 4-space indentation
        let range_edits = server.compute_range_formatting(main_src, 19, 19);
        assert_eq!(range_edits.len(), 1);
        let new_txt = range_edits[0]
            .get("newText")
            .and_then(|t| t.as_str())
            .unwrap();
        assert_eq!(new_txt, "    int val = computeScore(21);");

        // 3. Call hierarchy on `runJob` (line 18, col 7): incoming = [main], outgoing = [computeScore]
        let prepared = server.compute_prepare_call_hierarchy(&main_uri, main_src, 18, 7);
        assert_eq!(prepared.len(), 1);
        let incoming = server.compute_incoming_calls(&prepared[0]);
        assert!(
            incoming.iter().any(|c| c
                .get("from")
                .and_then(|f| f.get("name"))
                .and_then(|n| n.as_str())
                == Some("main")),
            "expected main in incoming calls: {incoming:?}"
        );
        let outgoing = server.compute_outgoing_calls(&prepared[0]);
        assert!(
            outgoing.iter().any(|c| c
                .get("to")
                .and_then(|t| t.get("name"))
                .and_then(|n| n.as_str())
                == Some("computeScore")),
            "expected computeScore in outgoing calls: {outgoing:?}"
        );

        // 4. Type hierarchy on `Mammal` (line 6, col 15): supertypes = [Animal], subtypes = [Dog]
        let th = server.compute_prepare_type_hierarchy(&main_uri, main_src, 6, 15);
        assert_eq!(th.len(), 1);
        let supers = server.compute_supertypes(&th[0]);
        assert!(
            supers
                .iter()
                .any(|s| s.get("name").and_then(|n| n.as_str()) == Some("Animal")),
            "expected Animal in supertypes: {supers:?}"
        );
        let subs = server.compute_subtypes(&th[0]);
        assert!(
            subs.iter()
                .any(|s| s.get("name").and_then(|n| n.as_str()) == Some("Dog")),
            "expected Dog in subtypes: {subs:?}"
        );

        // 5. File watcher invalidates cache when `src/lib.syn` changes on disk!
        let ok_diags = server.publish_diagnostics(&main_uri, main_src).unwrap();
        assert!(ok_diags
            .get("params")
            .and_then(|p| p.get("diagnostics"))
            .and_then(|d| d.as_array())
            .unwrap()
            .is_empty());

        // Break return type of computeScore on disk (`string` instead of `int`)
        std::fs::write(
            &lib_path,
            "public func computeScore(int x): string {\n    return \"oops\";\n}\n",
        )
        .unwrap();
        let watch_params = JsonParser::parse(&format!(
            r#"{{"changes":[{{"uri":"{lib_uri}","type":2}}]}}"#
        ))
        .unwrap();
        let refreshed = server.handle_watched_files_changed(&watch_params);
        assert!(!refreshed.is_empty());
        let new_diags = refreshed[0]
            .get("params")
            .and_then(|p| p.get("diagnostics"))
            .and_then(|d| d.as_array())
            .unwrap();
        assert!(
            !new_diags.is_empty(),
            "expected refreshed type-mismatch diagnostic after disk edit to imported lib.syn"
        );

        let _ = std::fs::remove_dir_all(&base);
    }
}
