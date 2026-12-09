use std::collections::HashMap;
use std::io::{self, BufRead, Write};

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

pub struct LspServer {
    documents: HashMap<String, String>,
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
        }
    }

    pub fn run(&mut self) {
        let stdin = io::stdin();
        let mut reader = stdin.lock();
        let stdout = io::stdout();
        let mut writer = stdout.lock();

        loop {
            let request = match read_jsonrpc_frame(&mut reader) {
                Ok(Some(request)) => request,
                Ok(None) => return,
                Err(error) => {
                    eprintln!("LSP transport rejected an invalid frame: {error}");
                    return;
                }
            };

            if let Some(resp) = self.handle_message(&request) {
                let resp_str = resp.to_json_string();
                let header = format!("Content-Length: {}\r\n\r\n", resp_str.len());
                if writer.write_all(header.as_bytes()).is_err()
                    || writer.write_all(resp_str.as_bytes()).is_err()
                    || writer.flush().is_err()
                {
                    return;
                }
            }
        }
    }

    pub fn handle_message(&mut self, msg: &JsonValue) -> Option<JsonValue> {
        let method = msg.get("method").and_then(|m| m.as_str())?;
        let id = msg.get("id").cloned();
        let params = msg.get("params").cloned().unwrap_or(JsonValue::Null);

        match method {
            "initialize" => {
                let mut capabilities = HashMap::new();
                capabilities.insert("textDocumentSync".to_string(), JsonValue::Number(2.0));
                capabilities.insert("hoverProvider".to_string(), JsonValue::Bool(true));
                capabilities.insert("definitionProvider".to_string(), JsonValue::Bool(true));
                capabilities.insert("documentSymbolProvider".to_string(), JsonValue::Bool(true));

                let mut completion = HashMap::new();
                completion.insert(
                    "triggerCharacters".to_string(),
                    JsonValue::Array(vec![
                        JsonValue::String(".".to_string()),
                        JsonValue::String(":".to_string()),
                    ]),
                );
                capabilities.insert(
                    "completionProvider".to_string(),
                    JsonValue::Object(completion),
                );

                let mut server_info = HashMap::new();
                server_info.insert(
                    "name".to_string(),
                    JsonValue::String("syntra-lsp".to_string()),
                );
                server_info.insert(
                    "version".to_string(),
                    JsonValue::String("0.1.0".to_string()),
                );

                let mut result = HashMap::new();
                result.insert("capabilities".to_string(), JsonValue::Object(capabilities));
                result.insert("serverInfo".to_string(), JsonValue::Object(server_info));

                let mut resp = HashMap::new();
                resp.insert("jsonrpc".to_string(), JsonValue::String("2.0".to_string()));
                if let Some(req_id) = id {
                    resp.insert("id".to_string(), req_id);
                }
                resp.insert("result".to_string(), JsonValue::Object(result));
                Some(JsonValue::Object(resp))
            }
            "initialized" => None,
            "textDocument/didOpen" => {
                if let Some(doc) = params.get("textDocument") {
                    if let (Some(uri), Some(text)) = (
                        doc.get("uri").and_then(|u| u.as_str()),
                        doc.get("text").and_then(|t| t.as_str()),
                    ) {
                        self.documents.insert(uri.to_string(), text.to_string());
                        return self.publish_diagnostics(uri, text);
                    }
                }
                None
            }
            "textDocument/didChange" => {
                if let (Some(doc), Some(changes)) = (
                    params.get("textDocument"),
                    params.get("contentChanges").and_then(|c| c.as_array()),
                ) {
                    if let Some(uri) = doc.get("uri").and_then(|u| u.as_str()) {
                        let mut text = self.documents.get(uri).cloned().unwrap_or_default();
                        for change in changes {
                            let replacement = change.get("text").and_then(|t| t.as_str())?;
                            if let Some(range) = change.get("range") {
                                let start = range.get("start")?;
                                let end = range.get("end")?;
                                let (
                                    Some(start_line),
                                    Some(start_character),
                                    Some(end_line),
                                    Some(end_character),
                                ) = (
                                    start.get("line").and_then(json_u32),
                                    start.get("character").and_then(json_u32),
                                    end.get("line").and_then(json_u32),
                                    end.get("character").and_then(json_u32),
                                )
                                else {
                                    return None;
                                };
                                let range_start =
                                    position_to_offset(&text, start_line, start_character);
                                let range_end = position_to_offset(&text, end_line, end_character);
                                if range_start > range_end || range_end > text.len() {
                                    return None;
                                }
                                text.replace_range(range_start..range_end, replacement);
                            } else {
                                // A change without a range replaces the whole document.
                                text.clear();
                                text.push_str(replacement);
                            }
                        }
                        self.documents.insert(uri.to_string(), text.clone());
                        return self.publish_diagnostics(uri, &text);
                    }
                }
                None
            }
            "textDocument/didClose" => {
                if let Some(doc) = params.get("textDocument") {
                    if let Some(uri) = doc.get("uri").and_then(|u| u.as_str()) {
                        self.documents.remove(uri);
                        return self.clear_diagnostics(uri);
                    }
                }
                None
            }
            "textDocument/hover" => {
                let uri = params
                    .get("textDocument")
                    .and_then(|d| d.get("uri"))
                    .and_then(|u| u.as_str())?;
                let pos = params.get("position")?;
                let line = pos.get("line").and_then(json_u32)?;
                let col = pos.get("character").and_then(json_u32)?;

                let text = self.documents.get(uri)?;
                let hover_info = self.compute_hover(text, line, col);

                let mut resp = HashMap::new();
                resp.insert("jsonrpc".to_string(), JsonValue::String("2.0".to_string()));
                if let Some(req_id) = id {
                    resp.insert("id".to_string(), req_id);
                }

                if let Some(info) = hover_info {
                    let mut contents = HashMap::new();
                    contents.insert(
                        "kind".to_string(),
                        JsonValue::String("markdown".to_string()),
                    );
                    contents.insert("value".to_string(), JsonValue::String(info));

                    let mut res = HashMap::new();
                    res.insert("contents".to_string(), JsonValue::Object(contents));
                    resp.insert("result".to_string(), JsonValue::Object(res));
                } else {
                    resp.insert("result".to_string(), JsonValue::Null);
                }

                Some(JsonValue::Object(resp))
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

                let mut resp = HashMap::new();
                resp.insert("jsonrpc".to_string(), JsonValue::String("2.0".to_string()));
                if let Some(req_id) = id {
                    resp.insert("id".to_string(), req_id);
                }
                let mut comp_list = HashMap::new();
                comp_list.insert("isIncomplete".to_string(), JsonValue::Bool(false));
                comp_list.insert("items".to_string(), JsonValue::Array(completions.clone()));
                resp.insert("result".to_string(), JsonValue::Object(comp_list));
                Some(JsonValue::Object(resp))
            }
            "textDocument/definition" => {
                let uri = params
                    .get("textDocument")
                    .and_then(|d| d.get("uri"))
                    .and_then(|u| u.as_str())?;
                let pos = params.get("position")?;
                let line = pos.get("line").and_then(json_u32)?;
                let col = pos.get("character").and_then(json_u32)?;

                let text = self.documents.get(uri)?;
                let def_location = self.compute_definition(uri, text, line, col);

                let mut resp = HashMap::new();
                resp.insert("jsonrpc".to_string(), JsonValue::String("2.0".to_string()));
                if let Some(req_id) = id {
                    resp.insert("id".to_string(), req_id);
                }
                resp.insert(
                    "result".to_string(),
                    def_location.unwrap_or(JsonValue::Null),
                );
                Some(JsonValue::Object(resp))
            }
            "textDocument/documentSymbol" => {
                let uri = params
                    .get("textDocument")
                    .and_then(|d| d.get("uri"))
                    .and_then(|u| u.as_str())?;
                let text = self.documents.get(uri)?;
                let symbols = self.compute_document_symbols(text);

                let mut resp = HashMap::new();
                resp.insert("jsonrpc".to_string(), JsonValue::String("2.0".to_string()));
                if let Some(req_id) = id {
                    resp.insert("id".to_string(), req_id);
                }
                resp.insert("result".to_string(), JsonValue::Array(symbols));
                Some(JsonValue::Object(resp))
            }
            "shutdown" => {
                let mut resp = HashMap::new();
                resp.insert("jsonrpc".to_string(), JsonValue::String("2.0".to_string()));
                if let Some(req_id) = id {
                    resp.insert("id".to_string(), req_id);
                }
                resp.insert("result".to_string(), JsonValue::Null);
                Some(JsonValue::Object(resp))
            }
            "exit" => {
                std::process::exit(0);
            }
            _ => {
                if let Some(req_id) = id {
                    let mut resp = HashMap::new();
                    resp.insert("jsonrpc".to_string(), JsonValue::String("2.0".to_string()));
                    resp.insert("id".to_string(), req_id);
                    resp.insert("result".to_string(), JsonValue::Null);
                    Some(JsonValue::Object(resp))
                } else {
                    None
                }
            }
        }
    }

    fn publish_diagnostics(&self, uri: &str, text: &str) -> Option<JsonValue> {
        let mut diag_items = Vec::new();
        let strict_domains = uri
            .strip_prefix("file://")
            .and_then(|raw_path| {
                crate::package::load_verified_package_manifest(std::path::Path::new(raw_path)).ok()
            })
            .flatten()
            .is_some_and(|(_, manifest)| manifest.strict_memory_domains());

        match syntra_syntax::parse(text) {
            Ok(program) => {
                if let Err(type_diags) =
                    syntra_frontend::check_with_domains(&program, strict_domains)
                {
                    for d in type_diags {
                        diag_items.push(self.create_diagnostic(
                            text,
                            &d.message,
                            d.span.start,
                            d.span.end,
                            1,
                        ));
                    }
                }
            }
            Err(parse_diags) => {
                for d in parse_diags {
                    diag_items.push(self.create_diagnostic(
                        text,
                        &d.message,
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
        start_byte: usize,
        end_byte: usize,
        severity: i64,
    ) -> JsonValue {
        let (s_line, s_col) = offset_to_position(text, start_byte);
        let (e_line, e_col) = offset_to_position(text, end_byte.max(start_byte + 1));

        let mut start_pos = HashMap::new();
        start_pos.insert("line".to_string(), JsonValue::Number(s_line as f64));
        start_pos.insert("character".to_string(), JsonValue::Number(s_col as f64));

        let mut end_pos = HashMap::new();
        end_pos.insert("line".to_string(), JsonValue::Number(e_line as f64));
        end_pos.insert("character".to_string(), JsonValue::Number(e_col as f64));

        let mut range = HashMap::new();
        range.insert("start".to_string(), JsonValue::Object(start_pos));
        range.insert("end".to_string(), JsonValue::Object(end_pos));

        let mut diag = HashMap::new();
        diag.insert("range".to_string(), JsonValue::Object(range));
        diag.insert("severity".to_string(), JsonValue::Number(severity as f64));
        diag.insert("message".to_string(), JsonValue::String(msg.to_string()));
        diag.insert(
            "source".to_string(),
            JsonValue::String("syntra".to_string()),
        );

        JsonValue::Object(diag)
    }

    fn compute_hover(&self, text: &str, line: u32, col: u32) -> Option<String> {
        let offset = position_to_offset(text, line, col);
        let word = extract_word_at(text, offset)?;

        // 1. Built-in keywords
        match word {
            "Task" => return Some("```syntra\nclass Task\n```\nSyntra Task concurrency primitive (`Task.spawn`, `Task.sleep`, `join()`).".to_string()),
            "Channel" => return Some("```syntra\nclass Channel<T>\n```\nSyntra thread-safe synchronization channel (`send`, `recv`, `trySend`, `tryRecv`, `Channel.select`, `close`, `len`).".to_string()),
            "ThreadPool" => return Some("```syntra\nclass ThreadPool\n```\nSyntra thread pool task executor (`new ThreadPool(workers)`, `submit(fn, arg)`, `shutdown()`, `workers()`).".to_string()),
            "Map" => return Some("```syntra\nclass Map<K, V>\n```\nSyntra high-performance hash map collection (`set`, `get`, `has`, `remove`, `len`, `keys`, `values`, `clear`).".to_string()),
            "File" => return Some("```syntra\nclass File\n```\nSyntra File I/O subsystem (`readText`, `writeText`, `appendText`, `exists`, `delete`, `size`, `readLines`).".to_string()),
            "System" => return Some("```syntra\nnamespace System\n```\nSyntra operating system interface (`args`, `exit`, `getEnv`, `timeMs`).".to_string()),
            "Math" => return Some("```syntra\nnamespace Math\n```\nSyntra standard mathematical utilities (`min`, `max`, `abs`, `clamp`, `pow`, `sqrt`).".to_string()),
            "Json" => return Some("```syntra\nnamespace Json\n```\nSyntra JSON serialization engine (`Json.parse`, `Json.stringify`).".to_string()),
            "int" | "float" | "bool" | "string" | "void" => {
                return Some(format!("```syntra\nprimitive type {word}\n```"));
            }
            "fn" | "func" => return Some("```syntra\nfn name(Type arg): ReturnType\n```\nDeclares a top-level or member function.".to_string()),
            "class" => return Some("```syntra\nclass Name { ... }\n```\nDeclares an object-oriented class.".to_string()),
            _ => {}
        }

        // 2. Program symbols from AST
        if let Ok(prog) = syntra_syntax::parse(text) {
            for item in &prog.items {
                match item {
                    syntra_syntax::ast::Item::Function(f) if f.name == word => {
                        let params_str = f
                            .params
                            .iter()
                            .map(|p| format!("{} {}", p.ty.name, p.name))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let ret_str = f
                            .return_type
                            .as_ref()
                            .map(|r| r.name.clone())
                            .unwrap_or_else(|| "void".to_string());
                        let doc_str = f
                            .doc
                            .as_ref()
                            .map(|d| format!("\n\n{d}"))
                            .unwrap_or_default();
                        return Some(format!(
                            "```syntra\nfn {}({}): {}{}\n```",
                            f.name, params_str, ret_str, doc_str
                        ));
                    }
                    syntra_syntax::ast::Item::Class(cls) => {
                        if cls.name == word {
                            let doc_str = cls
                                .doc
                                .as_ref()
                                .map(|d| format!("\n\n{d}"))
                                .unwrap_or_default();
                            return Some(format!("```syntra\nclass {}{}\n```", cls.name, doc_str));
                        }
                        for m in &cls.members {
                            if let syntra_syntax::ast::ClassMember::Method(method) = m {
                                if method.func.name == word {
                                    let params_str = method
                                        .func
                                        .params
                                        .iter()
                                        .map(|p| format!("{} {}", p.ty.name, p.name))
                                        .collect::<Vec<_>>()
                                        .join(", ");
                                    let ret_str = method
                                        .func
                                        .return_type
                                        .as_ref()
                                        .map(|r| r.name.clone())
                                        .unwrap_or_else(|| "void".to_string());
                                    let prefix = if method.is_static { "static fn" } else { "fn" };
                                    return Some(format!(
                                        "```syntra\n{}.{}({}): {}\n```",
                                        cls.name, prefix, params_str, ret_str
                                    ));
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        None
    }

    fn make_completion_item(label: &str, detail: &str, kind: i64) -> JsonValue {
        let mut item = HashMap::new();
        item.insert("label".to_string(), JsonValue::String(label.to_string()));
        item.insert("detail".to_string(), JsonValue::String(detail.to_string()));
        item.insert("kind".to_string(), JsonValue::Number(kind as f64));
        JsonValue::Object(item)
    }

    fn compute_completions(
        &self,
        uri: Option<&str>,
        line: Option<u32>,
        col: Option<u32>,
    ) -> Vec<JsonValue> {
        let mut results = Vec::new();

        let mut after_dot = false;
        let mut prev_word: Option<String> = None;

        if let (Some(u), Some(l), Some(c)) = (uri, line, col) {
            if let Some(text) = self.documents.get(u) {
                let offset = position_to_offset(text, l, c);
                if offset > 0 {
                    let before = &text[..offset];
                    let trimmed = before.trim_end();
                    if let Some(stripped) = trimmed.strip_suffix('.') {
                        after_dot = true;
                        let without_dot = stripped.trim_end();
                        let last_word_start = without_dot
                            .rfind(|ch: char| !ch.is_alphanumeric() && ch != '_')
                            .map(|idx| idx + 1)
                            .unwrap_or(0);
                        let w = without_dot[last_word_start..].to_string();
                        if !w.is_empty() {
                            prev_word = Some(w);
                        }
                    }
                }
            }
        }

        if after_dot {
            match prev_word.as_deref() {
                Some("System") => {
                    let items = [
                        ("println", "System.println(msg) - Print with newline", 2),
                        ("print", "System.print(msg) - Print without newline", 2),
                        ("args", "System.args() - Command line arguments", 2),
                        ("exit", "System.exit(code) - Terminate process", 2),
                        (
                            "getEnv",
                            "System.getEnv(key) - Read environment variable",
                            2,
                        ),
                        ("timeMs", "System.timeMs() - Current timestamp in ms", 2),
                    ];
                    for (l, d, k) in items {
                        results.push(Self::make_completion_item(l, d, k));
                    }
                    return results;
                }
                Some("Task") => {
                    let items = [
                        ("spawn", "Task.spawn(fn) - Spawn asynchronous task", 2),
                        ("sleep", "Task.sleep(ms) - Sleep current task", 2),
                    ];
                    for (l, d, k) in items {
                        results.push(Self::make_completion_item(l, d, k));
                    }
                    return results;
                }
                Some("Channel") => {
                    let items = [(
                        "select",
                        "Channel.select(channels) - Channel multiplexer",
                        2,
                    )];
                    for (l, d, k) in items {
                        results.push(Self::make_completion_item(l, d, k));
                    }
                    return results;
                }
                Some("Math") => {
                    let items = [
                        ("min", "Math.min(a, b)", 2),
                        ("max", "Math.max(a, b)", 2),
                        ("abs", "Math.abs(x)", 2),
                        ("clamp", "Math.clamp(x, min, max)", 2),
                        ("pow", "Math.pow(base, exp)", 2),
                        ("sqrt", "Math.sqrt(x)", 2),
                    ];
                    for (l, d, k) in items {
                        results.push(Self::make_completion_item(l, d, k));
                    }
                    return results;
                }
                Some("File") => {
                    let items = [
                        ("readText", "File.readText(path) - Read file as string", 2),
                        (
                            "writeText",
                            "File.writeText(path, text) - Write string to file",
                            2,
                        ),
                        (
                            "appendText",
                            "File.appendText(path, text) - Append string to file",
                            2,
                        ),
                        ("exists", "File.exists(path) - Check file existence", 2),
                        ("delete", "File.delete(path) - Delete file", 2),
                        ("size", "File.size(path) - Get file size in bytes", 2),
                        (
                            "readLines",
                            "File.readLines(path) - Read file as array of lines",
                            2,
                        ),
                    ];
                    for (l, d, k) in items {
                        results.push(Self::make_completion_item(l, d, k));
                    }
                    return results;
                }
                Some("Json") => {
                    let items = [
                        ("parse", "Json.parse(jsonStr) - Parse JSON string", 2),
                        (
                            "stringify",
                            "Json.stringify(value) - Serialize to JSON string",
                            2,
                        ),
                    ];
                    for (l, d, k) in items {
                        results.push(Self::make_completion_item(l, d, k));
                    }
                    return results;
                }
                _ => {
                    let items = [
                        ("send", "ch.send(val) - Send value into channel", 2),
                        ("recv", "ch.recv() - Receive value from channel", 2),
                        (
                            "trySend",
                            "ch.trySend(val) - Non-blocking send into channel",
                            2,
                        ),
                        (
                            "tryRecv",
                            "ch.tryRecv() - Non-blocking receive from channel",
                            2,
                        ),
                        ("close", "ch.close() - Close channel", 2),
                        ("len", "collection.len() - Get length / count", 2),
                        ("submit", "pool.submit(fn) - Submit task to ThreadPool", 2),
                        (
                            "shutdown",
                            "pool.shutdown() - Gracefully shutdown ThreadPool",
                            2,
                        ),
                        ("await", "task.await() - Await task completion", 2),
                        ("isDone", "task.isDone() - Check task status", 2),
                        ("get", "map.get(key) - Get item from map", 2),
                        ("set", "map.set(key, val) - Set item in map", 2),
                        ("has", "map.has(key) - Check key existence", 2),
                        ("remove", "map.remove(key) - Remove key from map", 2),
                        ("keys", "map.keys() - Get all keys", 2),
                        ("values", "map.values() - Get all values", 2),
                        ("clear", "map.clear() - Clear all entries", 2),
                    ];
                    for (l, d, k) in items {
                        results.push(Self::make_completion_item(l, d, k));
                    }
                    return results;
                }
            }
        }

        let keywords = [
            ("fn", "Function declaration", 14),
            ("func", "Function declaration", 14),
            ("class", "Class declaration", 7),
            ("interface", "Interface declaration", 8),
            ("import", "Module import", 9),
            ("return", "Return statement", 14),
            ("if", "Conditional statement", 14),
            ("else", "Else branch", 14),
            ("for", "For loop", 14),
            ("in", "For-in iterator", 14),
            ("while", "While loop", 14),
            ("new", "Object instantiation", 14),
            ("this", "Current class instance", 14),
            ("public", "Public visibility", 14),
            ("private", "Private visibility", 14),
            ("static", "Static member modifier", 14),
            ("select", "Channel select", 14),
            ("case", "Select case", 14),
            ("default", "Select default", 14),
            ("try", "Try block", 14),
            ("catch", "Catch block", 14),
            ("finally", "Finally block", 14),
            ("throw", "Throw exception", 14),
            ("ThreadPool", "Thread pool task executor", 7),
            ("Task", "Concurrency task runner", 7),
            ("Channel", "Synchronization channel", 7),
            ("Map", "Key-value hash map", 7),
            ("File", "File system operations", 7),
            ("System", "System utility namespace", 9),
            ("Math", "Mathematical functions", 9),
            ("Json", "JSON serialization engine", 9),
            ("int", "64-bit integer type", 6),
            ("float", "64-bit float type", 6),
            ("bool", "Boolean type", 6),
            ("string", "UTF-8 string type", 6),
            ("void", "Void type", 6),
        ];

        for (l, d, k) in keywords {
            results.push(Self::make_completion_item(l, d, k));
        }

        if let Some(u) = uri {
            if let Some(text) = self.documents.get(u) {
                if let Ok(prog) = syntra_syntax::parse(text) {
                    for item in &prog.items {
                        match item {
                            syntra_syntax::ast::Item::Function(f) => {
                                results.push(Self::make_completion_item(
                                    &f.name,
                                    &format!("fn {}(...)", f.name),
                                    3,
                                ));
                            }
                            syntra_syntax::ast::Item::Class(c) => {
                                results.push(Self::make_completion_item(
                                    &c.name,
                                    &format!("class {}", c.name),
                                    7,
                                ));
                            }
                            _ => {}
                        }
                    }
                }
            }
        }

        results
    }

    fn compute_definition(&self, uri: &str, text: &str, line: u32, col: u32) -> Option<JsonValue> {
        let offset = position_to_offset(text, line, col);
        let word = extract_word_at(text, offset)?;

        if let Ok(prog) = syntra_syntax::parse(text) {
            for item in &prog.items {
                match item {
                    syntra_syntax::ast::Item::Function(f) if f.name == word => {
                        return Some(self.create_location(uri, text, f.span.start, f.span.end));
                    }
                    syntra_syntax::ast::Item::Class(cls) => {
                        if cls.name == word {
                            return Some(self.create_location(
                                uri,
                                text,
                                cls.span.start,
                                cls.span.end,
                            ));
                        }
                        for m in &cls.members {
                            if let syntra_syntax::ast::ClassMember::Method(method) = m {
                                if method.func.name == word {
                                    return Some(self.create_location(
                                        uri,
                                        text,
                                        method.func.span.start,
                                        method.func.span.end,
                                    ));
                                }
                            }
                        }
                    }
                    _ => {}
                }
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
                        symbols.push(self.create_symbol(
                            &f.name,
                            12,
                            text,
                            f.span.start,
                            f.span.end,
                        ));
                    }
                    syntra_syntax::ast::Item::Class(cls) => {
                        symbols.push(self.create_symbol(
                            &cls.name,
                            5,
                            text,
                            cls.span.start,
                            cls.span.end,
                        ));
                    }
                    syntra_syntax::ast::Item::Namespace(ns) => {
                        symbols.push(self.create_symbol(
                            &ns.name,
                            3,
                            text,
                            ns.span.start,
                            ns.span.end,
                        ));
                    }
                    _ => {}
                }
            }
        }

        symbols
    }

    fn create_location(
        &self,
        uri: &str,
        text: &str,
        start_byte: usize,
        end_byte: usize,
    ) -> JsonValue {
        let (s_line, s_col) = offset_to_position(text, start_byte);
        let (e_line, e_col) = offset_to_position(text, end_byte);

        let mut start_pos = HashMap::new();
        start_pos.insert("line".to_string(), JsonValue::Number(s_line as f64));
        start_pos.insert("character".to_string(), JsonValue::Number(s_col as f64));

        let mut end_pos = HashMap::new();
        end_pos.insert("line".to_string(), JsonValue::Number(e_line as f64));
        end_pos.insert("character".to_string(), JsonValue::Number(e_col as f64));

        let mut range = HashMap::new();
        range.insert("start".to_string(), JsonValue::Object(start_pos));
        range.insert("end".to_string(), JsonValue::Object(end_pos));

        let mut loc = HashMap::new();
        loc.insert("uri".to_string(), JsonValue::String(uri.to_string()));
        loc.insert("range".to_string(), JsonValue::Object(range));

        JsonValue::Object(loc)
    }

    fn create_symbol(
        &self,
        name: &str,
        kind: i64,
        text: &str,
        start_byte: usize,
        end_byte: usize,
    ) -> JsonValue {
        let (s_line, s_col) = offset_to_position(text, start_byte);
        let (e_line, e_col) = offset_to_position(text, end_byte);

        let mut start_pos = HashMap::new();
        start_pos.insert("line".to_string(), JsonValue::Number(s_line as f64));
        start_pos.insert("character".to_string(), JsonValue::Number(s_col as f64));

        let mut end_pos = HashMap::new();
        end_pos.insert("line".to_string(), JsonValue::Number(e_line as f64));
        end_pos.insert("character".to_string(), JsonValue::Number(e_col as f64));

        let mut range = HashMap::new();
        range.insert("start".to_string(), JsonValue::Object(start_pos));
        range.insert("end".to_string(), JsonValue::Object(end_pos));

        let mut sym = HashMap::new();
        sym.insert("name".to_string(), JsonValue::String(name.to_string()));
        sym.insert("kind".to_string(), JsonValue::Number(kind as f64));
        sym.insert("range".to_string(), JsonValue::Object(range.clone()));
        sym.insert("selectionRange".to_string(), JsonValue::Object(range));

        JsonValue::Object(sym)
    }
}

fn extract_word_at(text: &str, offset: usize) -> Option<&str> {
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
        Some(&text[start..end])
    }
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
}
