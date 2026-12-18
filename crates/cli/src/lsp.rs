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
                let mut save_opts = HashMap::new();
                save_opts.insert("includeText".to_string(), JsonValue::Bool(true));
                let mut sync_opts = HashMap::new();
                sync_opts.insert("openClose".to_string(), JsonValue::Bool(true));
                sync_opts.insert("change".to_string(), JsonValue::Number(2.0));
                sync_opts.insert("save".to_string(), JsonValue::Object(save_opts));
                capabilities.insert("textDocumentSync".to_string(), JsonValue::Object(sync_opts));

                capabilities.insert("hoverProvider".to_string(), JsonValue::Bool(true));
                capabilities.insert("definitionProvider".to_string(), JsonValue::Bool(true));
                capabilities.insert("referencesProvider".to_string(), JsonValue::Bool(true));
                capabilities.insert("documentSymbolProvider".to_string(), JsonValue::Bool(true));
                capabilities.insert("workspaceSymbolProvider".to_string(), JsonValue::Bool(true));
                capabilities.insert(
                    "documentHighlightProvider".to_string(),
                    JsonValue::Bool(true),
                );
                capabilities.insert("foldingRangeProvider".to_string(), JsonValue::Bool(true));
                capabilities.insert(
                    "documentFormattingProvider".to_string(),
                    JsonValue::Bool(true),
                );
                capabilities.insert("codeActionProvider".to_string(), JsonValue::Bool(true));

                let mut rename_opts = HashMap::new();
                rename_opts.insert("prepareProvider".to_string(), JsonValue::Bool(true));
                capabilities.insert("renameProvider".to_string(), JsonValue::Object(rename_opts));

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
                                text.clear();
                                text.push_str(replacement);
                            }
                        }
                        self.store_document(uri.to_string(), text.clone());
                        return self.publish_diagnostics(uri, &text);
                    }
                }
                None
            }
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
            "textDocument/references" => {
                let refs = (|| -> Option<Vec<JsonValue>> {
                    let uri = params
                        .get("textDocument")
                        .and_then(|d| d.get("uri"))
                        .and_then(|u| u.as_str())?;
                    let pos = params.get("position")?;
                    let line = pos.get("line").and_then(json_u32)?;
                    let col = pos.get("character").and_then(json_u32)?;
                    let text = self.documents.get(uri)?;
                    Some(self.compute_references(uri, text, line, col))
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
                    self.compute_prepare_rename(text, line, col)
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
                    self.compute_rename(uri, text, line, col, new_name)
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
                let symbols = self.compute_workspace_symbols(query);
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
            "textDocument/semanticTokens/full" => {
                let data = params
                    .get("textDocument")
                    .and_then(|d| d.get("uri"))
                    .and_then(|u| u.as_str())
                    .and_then(|uri| self.documents.get(uri))
                    .map(|text| self.compute_semantic_tokens(text))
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

    fn load_imported_programs(
        &self,
        uri: &str,
        prog: &syntra_syntax::ast::Program,
    ) -> Vec<(String, String, syntra_syntax::ast::Program)> {
        let mut loaded = Vec::new();
        let mut visited = std::collections::HashSet::new();
        let Some(doc_path) = uri_to_path(uri) else {
            return loaded;
        };
        visited.insert(doc_path.clone());
        let base_dir = doc_path
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(|| std::path::PathBuf::from("."));

        // Locate nearest workspace root (Package.syn / syntra.toml) and stdlib/ directories.
        let mut workspace_root: Option<std::path::PathBuf> = None;
        let mut stdlib_dirs = Vec::new();
        let mut cur = Some(base_dir.as_path());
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

        let canonical_base = base_dir.canonicalize().unwrap_or_else(|_| base_dir.clone());
        let canonical_workspace = workspace_root.as_ref().and_then(|r| r.canonicalize().ok());
        let canonical_stdlibs: Vec<std::path::PathBuf> = stdlib_dirs
            .iter()
            .filter_map(|d| d.canonicalize().ok())
            .collect();

        let mut queue: Vec<String> = prog
            .items
            .iter()
            .filter_map(|item| {
                if let syntra_syntax::ast::Item::Import(imp) = item {
                    Some(imp.path.clone())
                } else {
                    None
                }
            })
            .collect();

        let mut depth = 0usize;
        while let Some(imp_path) = queue.pop() {
            if depth >= 32 {
                break;
            }
            depth += 1;

            // Reject absolute paths or NUL bytes in import specifiers.
            if imp_path.starts_with('/') || imp_path.starts_with('\\') || imp_path.contains('\0') {
                continue;
            }

            let stripped = imp_path.strip_prefix("std/").unwrap_or(&imp_path);
            let with_ext = if stripped.ends_with(".syn") {
                stripped.to_string()
            } else {
                format!("{stripped}.syn")
            };

            let mut candidates = vec![base_dir.join(&with_ext)];
            if let Some(ref ws_root) = workspace_root {
                candidates.push(ws_root.join("src").join(&with_ext));
                candidates.push(ws_root.join(&with_ext));
                let pkg_store = ws_root.join(".syntra").join("packages");
                if pkg_store.is_dir() {
                    let pkg_name = stripped.split('/').next().unwrap_or(stripped);
                    candidates.push(pkg_store.join(pkg_name).join("src").join(&with_ext));
                    candidates.push(pkg_store.join(pkg_name).join(&with_ext));
                }
            }
            for sd in &stdlib_dirs {
                candidates.push(sd.join(&with_ext));
            }

            let resolved = candidates.into_iter().find(|p| p.is_file());
            let Some(resolved_path) = resolved else {
                continue;
            };
            let Ok(canonical) = resolved_path.canonicalize() else {
                continue;
            };
            // Enforce strict root containment inside workspace root, document base_dir, or stdlib.
            let within_allowed_root = canonical.starts_with(&canonical_base)
                || canonical_workspace
                    .as_ref()
                    .is_some_and(|w| canonical.starts_with(w))
                || canonical_stdlibs.iter().any(|s| canonical.starts_with(s));
            if !within_allowed_root {
                continue;
            }
            if !visited.insert(canonical.clone()) {
                continue;
            }

            let target_uri = path_to_uri(&canonical);
            let source = self
                .documents
                .get(&target_uri)
                .cloned()
                .or_else(|| std::fs::read_to_string(&canonical).ok());
            let Some(src) = source else {
                continue;
            };
            if let Ok(sub_prog) = syntra_syntax::parse(&src) {
                for item in &sub_prog.items {
                    if let syntra_syntax::ast::Item::Import(sub_imp) = item {
                        queue.push(sub_imp.path.clone());
                    }
                }
                loaded.push((target_uri, src, sub_prog));
            }
        }
        loaded
    }

    fn store_document(&mut self, uri: String, text: String) {
        const MAX_OPEN_DOCS: usize = 256;
        const MAX_TOTAL_DOC_BYTES: usize = 32 * 1024 * 1024;
        if text.len() > MAX_TOTAL_DOC_BYTES {
            return;
        }
        self.documents.insert(uri.clone(), text);
        while self.documents.len() > MAX_OPEN_DOCS
            || self.documents.values().map(String::len).sum::<usize>() > MAX_TOTAL_DOC_BYTES
        {
            if let Some(evict_key) = self.documents.keys().find(|k| *k != &uri).cloned() {
                self.documents.remove(&evict_key);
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
                let imported = self.load_imported_programs(uri, &program);
                let mut merged_items = Vec::new();
                for (_, _, sub_prog) in &imported {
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
                                        diag_items.push(self.create_diagnostic(
                                            text,
                                            &format!("Error in imported module: {}", d.message),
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

        let prog_opt = parse_with_recovery(text, offset);
        let all_progs: Vec<syntra_syntax::ast::Program> = match &prog_opt {
            Some(p) => {
                let mut v = vec![p.clone()];
                for (_, _, sub) in self.load_imported_programs(uri, p) {
                    v.push(sub);
                }
                v
            }
            None => Vec::new(),
        };

        if let Some(ref prog) = prog_opt {
            let (enclosing_class, locals) = collect_scope_at_offset(prog, offset);

            // Check if preceded by '.' (member access hover: hero.health, this.score, hero.take_damage)
            if let Some(chain) = extract_dot_chain_before(text, word_start) {
                if let Some(resolved) =
                    resolve_chain_type(&chain, enclosing_class.as_deref(), &locals, &all_progs)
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
                let ty_display = if local.is_array {
                    format!("{}[]", local.type_name)
                } else {
                    local.type_name.clone()
                };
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
            "TcpListener" => return Some("```syntra\nclass TcpListener\n```\nIPv4/IPv6 TCP & TLS server socket (`bind`, `bindTls`, `listen`, `listenTls`, `accept`, `acceptRaw`, `close`).".to_string()),
            "TcpStream" => return Some("```syntra\nclass TcpStream\n```\nTCP/TLS/WebSocket client & peer socket (`connect`, `connectTls`, `startTls`, `startTlsWithCa`, `acceptTls`, `setReadTimeout`, `setWriteTimeout`, `peerAddr`, `localAddr`, `lastReadTimedOut`, `read`, `readBytes`, `write`, `writeBytes`, `readWsFrame`, `writeWsFrame`, `close`).".to_string()),
            "Map" => return Some("```syntra\nclass Map<K, V>\n```\nSyntra high-performance hash map collection (`set`, `get`, `has`, `delete`, `remove`, `len`, `keys`, `values`, `clear`).".to_string()),
            "File" => return Some("```syntra\nclass File\n```\nSyntra File I/O subsystem (`readText`, `writeText`, `appendText`, `readBytes`, `writeBytes`, `exists`, `isFile`, `isDir`, `delete`, `size`, `modifiedMs`, `readLines`, `canonicalPath`).".to_string()),
            "System" => return Some("```syntra\nnamespace System\n```\nSyntra operating system interface (`println`, `print`, `args`, `exit`, `getEnv`, `timeMs`, `monotonicMs`, `arch`, `secureRandomBytes`).".to_string()),
            "Math" => return Some("```syntra\nnamespace Math\n```\nSyntra standard mathematical utilities (`min`, `max`, `abs`, `clamp`, `pow`, `sqrt`).".to_string()),
            "Json" => return Some("```syntra\nnamespace Json\n```\nSyntra RFC 8259 JSON serialization engine (`Json.parse`, `Json.parseObject`, `Json.parseArray`, `Json.parseValue`, `Json.stringify`).".to_string()),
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
        for item in &prog.items {
            match item {
                syntra_syntax::ast::Item::Function(f) => {
                    if f.name == word {
                        let params_str = f
                            .params
                            .iter()
                            .map(|p| format!("{} {}", p.ty.name, p.name))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let ret_str = f
                            .return_type
                            .as_ref()
                            .map_or_else(|| "void".to_string(), |r| r.name.clone());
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
                                p.ty.name, p.name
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
                                    .map(|p| format!("{} {}", p.ty.name, p.name))
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                let ret_str = method
                                    .func
                                    .return_type
                                    .as_ref()
                                    .map(|r| r.name.clone())
                                    .unwrap_or_else(|| "void".to_string());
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
                                return Some(format!(
                                    "```syntra\n(field) {vis} {} {}.{}\n```",
                                    field.ty.name, cls.name, field.name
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
                _ => {}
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
        let mut seen = std::collections::HashSet::new();

        let mut push_unique = |label: &str, detail: &str, kind: i64| {
            if seen.insert(label.to_string()) {
                results.push(Self::make_completion_item(label, detail, kind));
            }
        };

        let text_opt = uri.and_then(|u| self.documents.get(u));
        let offset = match (text_opt, line, col) {
            (Some(text), Some(l), Some(c)) => position_to_offset(text, l, c),
            _ => 0,
        };
        let prog_opt = text_opt.and_then(|t| parse_with_recovery(t, offset));
        let all_progs: Vec<syntra_syntax::ast::Program> = match (&prog_opt, uri) {
            (Some(p), Some(u)) => {
                let mut v = vec![p.clone()];
                for (_, _, sub) in self.load_imported_programs(u, p) {
                    v.push(sub);
                }
                v
            }
            (Some(p), None) => vec![p.clone()],
            _ => Vec::new(),
        };
        let (enclosing_class, locals) = prog_opt.as_ref().map_or_else(
            || (None, Vec::new()),
            |p| collect_scope_at_offset(p, offset),
        );

        // Check for member access (`receiver.` or `receiver.partial` or `hero.name.`)
        if let Some(text) = text_opt {
            let before = &text[..offset.min(text.len())];
            let trimmed_prefix =
                before.trim_end_matches(|ch: char| ch.is_alphanumeric() || ch == '_');
            if let Some(chain) = extract_dot_chain_before(text, trimmed_prefix.len()) {
                if let Some(res) =
                    resolve_chain_type(&chain, enclosing_class.as_deref(), &locals, &all_progs)
                {
                    if res.is_array {
                        for (l, d, k) in [
                            ("length", "arr.length(): int", 2),
                            ("len", "arr.len(): int", 2),
                            ("isEmpty", "arr.isEmpty(): bool", 2),
                            ("push", "arr.push(item): void", 2),
                            ("pop", "arr.pop(): T", 2),
                            ("get", "arr.get(index): T", 2),
                            ("set", "arr.set(index, value): void", 2),
                            ("join", "arr.join(sep): string", 2),
                            ("contains", "arr.contains(item): bool", 2),
                            ("map", "arr.map(fn): Array", 2),
                            ("filter", "arr.filter(fn): Array", 2),
                            ("reduce", "arr.reduce(init, fn): T", 2),
                        ] {
                            push_unique(l, d, k);
                        }
                        return results;
                    }

                    // User / imported ClassDecl (including `extends` chain) or InterfaceDecl
                    let mut found_user_type = false;
                    let mut cur_class = Some(res.type_name.clone());
                    let mut visited_classes = std::collections::HashSet::new();
                    while let Some(cls_name) = cur_class {
                        if visited_classes.contains(&cls_name) {
                            break;
                        }
                        let mut next_parent: Option<String> = None;
                        for p in &all_progs {
                            for item in &p.items {
                                match item {
                                    syntra_syntax::ast::Item::Class(cls)
                                        if cls.name == cls_name =>
                                    {
                                        found_user_type = true;
                                        if let Some(ref ext) = cls.extends {
                                            next_parent = Some(ext.clone());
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
                                                                param.ty.name, param.name
                                                            )
                                                        })
                                                        .collect::<Vec<_>>()
                                                        .join(", ");
                                                    let ret_str = method
                                                        .func
                                                        .return_type
                                                        .as_ref()
                                                        .map_or_else(
                                                            || "void".to_string(),
                                                            |r| r.name.clone(),
                                                        );
                                                    let vis = if method.is_public {
                                                        "public"
                                                    } else {
                                                        "private"
                                                    };
                                                    push_unique(
                                                        &method.func.name,
                                                        &format!("{vis} func {}({params_str}): {ret_str}", method.func.name),
                                                        2,
                                                    );
                                                }
                                                syntra_syntax::ast::ClassMember::Field(field) => {
                                                    if res.is_static_access {
                                                        continue;
                                                    }
                                                    if !field.is_public && !res.is_this {
                                                        continue;
                                                    }
                                                    let vis = if field.is_public {
                                                        "public"
                                                    } else {
                                                        "private"
                                                    };
                                                    let ty = if field.ty.is_array {
                                                        format!("{}[]", field.ty.name)
                                                    } else {
                                                        field.ty.name.clone()
                                                    };
                                                    push_unique(
                                                        &field.name,
                                                        &format!("{vis} {ty} {}", field.name),
                                                        5,
                                                    );
                                                }
                                                _ => {}
                                            }
                                        }
                                    }
                                    syntra_syntax::ast::Item::Interface(iface)
                                        if iface.name == cls_name =>
                                    {
                                        found_user_type = true;
                                        for sig in &iface.methods {
                                            let params_str = sig
                                                .params
                                                .iter()
                                                .map(|param| {
                                                    format!("{} {}", param.ty.name, param.name)
                                                })
                                                .collect::<Vec<_>>()
                                                .join(", ");
                                            let ret_str = sig.return_type.as_ref().map_or_else(
                                                || "void".to_string(),
                                                |r| r.name.clone(),
                                            );
                                            push_unique(
                                                &sig.name,
                                                &format!(
                                                    "func {}({params_str}): {ret_str}",
                                                    sig.name
                                                ),
                                                2,
                                            );
                                        }
                                    }
                                    _ => {}
                                }
                            }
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
                                ("isEmpty", "str.isEmpty(): bool", 2),
                                ("charAt", "str.charAt(index): string", 2),
                                ("charCodeAt", "str.charCodeAt(index): int", 2),
                                ("substring", "str.substring(start, end): string", 2),
                                ("contains", "str.contains(sub): bool", 2),
                                ("startsWith", "str.startsWith(prefix): bool", 2),
                                ("endsWith", "str.endsWith(suffix): bool", 2),
                                ("indexOf", "str.indexOf(sub): int", 2),
                                ("replace", "str.replace(old, new): string", 2),
                                ("split", "str.split(delim): string[]", 2),
                                ("trim", "str.trim(): string", 2),
                                ("toUpper", "str.toUpper(): string", 2),
                                ("toLower", "str.toLower(): string", 2),
                                ("toInt", "str.toInt(): int", 2),
                            ] {
                                push_unique(l, d, k);
                            }
                            return results;
                        }
                        "String" => {
                            push_unique("fromCharCode", "String.fromCharCode(cp): string", 2);
                            return results;
                        }
                        "Map" => {
                            for (l, d, k) in [
                                ("set", "map.set(key, value): void", 2),
                                ("get", "map.get(key): V", 2),
                                ("has", "map.has(key): bool", 2),
                                ("delete", "map.delete(key): bool", 2),
                                ("remove", "map.remove(key): bool", 2),
                                ("len", "map.len(): int", 2),
                                ("keys", "map.keys(): K[]", 2),
                                ("values", "map.values(): V[]", 2),
                                ("clear", "map.clear(): void", 2),
                            ] {
                                push_unique(l, d, k);
                            }
                            return results;
                        }
                        "Channel" if !res.is_static_access => {
                            for (l, d, k) in [
                                ("send", "ch.send(val): void", 2),
                                ("recv", "ch.recv(): T", 2),
                                ("trySend", "ch.trySend(val): bool", 2),
                                ("tryRecv", "ch.tryRecv(): T", 2),
                                ("close", "ch.close(): void", 2),
                                ("len", "ch.len(): int", 2),
                            ] {
                                push_unique(l, d, k);
                            }
                            return results;
                        }
                        "Task" if !res.is_static_access => {
                            for (l, d, k) in [
                                ("join", "task.join(): T", 2),
                                ("isDone", "task.isDone(): bool", 2),
                            ] {
                                push_unique(l, d, k);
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
                                push_unique(l, d, k);
                            }
                            return results;
                        }
                        "Mutex" => {
                            for (l, d, k) in [
                                ("lock", "mutex.lock(): void", 2),
                                ("unlock", "mutex.unlock(): void", 2),
                                ("tryLock", "mutex.tryLock(): bool", 2),
                            ] {
                                push_unique(l, d, k);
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
                                push_unique(l, d, k);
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
                                ("randomBytes", "Crypto.randomBytes(len): int[]", 2),
                            ] {
                                push_unique(l, d, k);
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
                                push_unique(l, d, k);
                            }
                            return results;
                        }
                        "Signal" => {
                            for (l, d, k) in [
                                ("trapShutdown", "Signal.trapShutdown(): void", 2),
                                ("shouldShutdown", "Signal.shouldShutdown(): bool", 2),
                                ("reset", "Signal.reset(): void", 2),
                            ] {
                                push_unique(l, d, k);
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
                                ("close", "listener.close(): void", 2),
                            ] {
                                push_unique(l, d, k);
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
                                ("startTls", "stream.startTls(host): bool", 2),
                                (
                                    "startTlsWithCa",
                                    "stream.startTlsWithCa(host, caPem): bool",
                                    2,
                                ),
                                ("acceptTls", "stream.acceptTls(certPem, keyPem): bool", 2),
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
                                (
                                    "writeWsFrame",
                                    "stream.writeWsFrame(opcode, payload): bool",
                                    2,
                                ),
                                ("close", "stream.close(): void", 2),
                            ] {
                                push_unique(l, d, k);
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
                                push_unique(l, d, k);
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
                                ("timeMs", "System.timeMs(): int", 2),
                                ("monotonicMs", "System.monotonicMs(): int", 2),
                                ("arch", "System.arch(): string", 2),
                                (
                                    "secureRandomBytes",
                                    "System.secureRandomBytes(len): int[]",
                                    2,
                                ),
                            ] {
                                push_unique(l, d, k);
                            }
                            return results;
                        }
                        "Task" => {
                            for (l, d, k) in [
                                ("spawn", "Task.spawn(fn): Task", 2),
                                ("sleep", "Task.sleep(ms): void", 2),
                            ] {
                                push_unique(l, d, k);
                            }
                            return results;
                        }
                        "Channel" => {
                            push_unique("select", "Channel.select(channels): int", 2);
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
                                push_unique(l, d, k);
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
                                push_unique(l, d, k);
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
                                push_unique(l, d, k);
                            }
                            return results;
                        }
                        _ => {}
                    }
                }
                return results;
            }
        }

        // 1. In-scope local variables, constants, and parameters
        for local in &locals {
            let ty = if local.is_array {
                format!("{}[]", local.type_name)
            } else {
                local.type_name.clone()
            };
            let (detail, kind) = if local.is_const {
                (format!("const {ty} {}", local.name), 21)
            } else if local.is_param {
                (format!("(parameter) {ty} {}", local.name), 6)
            } else {
                (format!("{ty} {}", local.name), 6)
            };
            push_unique(&local.name, &detail, kind);
        }

        // 2. Current-file and imported functions, classes, interfaces, namespaces
        for p in &all_progs {
            for item in &p.items {
                match item {
                    syntra_syntax::ast::Item::Function(f) => {
                        let params_str = f
                            .params
                            .iter()
                            .map(|param| format!("{} {}", param.ty.name, param.name))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let ret_str = f
                            .return_type
                            .as_ref()
                            .map_or_else(|| "void".to_string(), |r| r.name.clone());
                        push_unique(
                            &f.name,
                            &format!("func {}({params_str}): {ret_str}", f.name),
                            3,
                        );
                    }
                    syntra_syntax::ast::Item::Class(c) => {
                        push_unique(&c.name, &format!("class {}", c.name), 7);
                    }
                    syntra_syntax::ast::Item::Interface(i) => {
                        push_unique(&i.name, &format!("interface {}", i.name), 8);
                    }
                    syntra_syntax::ast::Item::Namespace(ns) => {
                        push_unique(&ns.name, &format!("namespace {}", ns.name), 9);
                    }
                    syntra_syntax::ast::Item::ExternFunc(ext) => {
                        let params_str = ext
                            .params
                            .iter()
                            .map(|param| format!("{} {}", param.ty.name, param.name))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let ret_str = ext
                            .return_type
                            .as_ref()
                            .map_or_else(|| "void".to_string(), |r| r.name.clone());
                        push_unique(
                            &ext.name,
                            &format!(
                                "extern \"{}\" func {}({params_str}): {ret_str}",
                                ext.abi, ext.name
                            ),
                            3,
                        );
                    }
                    _ => {}
                }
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
            push_unique(l, d, k);
        }

        // 4. Language keywords & core types
        for (l, d, k) in [
            ("func", "Function declaration", 14),
            ("fn", "Function declaration", 14),
            ("async", "Async function modifier", 14),
            ("await", "Await async task", 14),
            ("class", "Class declaration", 7),
            ("interface", "Interface declaration", 8),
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
            ("const", "Constant declaration", 14),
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
            ("Mutex", "GC-safe mutual exclusion lock", 7),
            ("AtomicInt", "Lock-free 64-bit atomic integer", 7),
            ("Crypto", "Constant-time native cryptography", 9),
            ("Dir", "Directory filesystem operations", 9),
            ("Signal", "OS shutdown signal trap", 9),
            ("TcpListener", "TCP/TLS server socket listener", 7),
            ("TcpStream", "TCP/TLS/WebSocket network stream", 7),
            ("Sqlite", "Native SQLite3 database bindings", 9),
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
        ] {
            push_unique(l, d, k);
        }

        results
    }

    fn compute_definition(&self, uri: &str, text: &str, line: u32, col: u32) -> Option<JsonValue> {
        let offset = position_to_offset(text, line, col);
        let (word_start, _word_end, word) = extract_word_span_at(text, offset)?;

        if let Some(prog) = parse_with_recovery(text, offset) {
            let mut all_sources: Vec<(String, String, syntra_syntax::ast::Program)> =
                vec![(uri.to_string(), text.to_string(), prog.clone())];
            all_sources.extend(self.load_imported_programs(uri, &prog));
            let all_progs: Vec<syntra_syntax::ast::Program> =
                all_sources.iter().map(|(_, _, p)| p.clone()).collect();

            let (enclosing_class, locals) = collect_scope_at_offset(&prog, offset);

            if let Some(chain) = extract_dot_chain_before(text, word_start) {
                if let Some(resolved) =
                    resolve_chain_type(&chain, enclosing_class.as_deref(), &locals, &all_progs)
                {
                    for (src_uri, src_text, src_prog) in &all_sources {
                        if let Some(loc) = self.find_member_definition_in_program(
                            src_uri,
                            src_text,
                            src_prog,
                            &resolved.type_name,
                            word,
                        ) {
                            return Some(loc);
                        }
                    }
                }
            }

            if let Some(local) = locals.iter().rev().find(|b| b.name == word) {
                return Some(self.create_location(uri, text, local.span.start, local.span.end));
            }

            for (src_uri, src_text, src_prog) in &all_sources {
                if let Some(loc) =
                    self.find_definition_in_program(src_uri, src_text, src_prog, word)
                {
                    return Some(loc);
                }
            }
        }

        None
    }

    fn find_member_definition_in_program(
        &self,
        uri: &str,
        text: &str,
        prog: &syntra_syntax::ast::Program,
        class_name: &str,
        member_name: &str,
    ) -> Option<JsonValue> {
        let mut cur_name = Some(class_name.to_string());
        let mut visited = std::collections::HashSet::new();
        while let Some(target_cls) = cur_name {
            if visited.contains(&target_cls) {
                break;
            }
            let mut next_parent: Option<String> = None;
            for item in &prog.items {
                match item {
                    syntra_syntax::ast::Item::Class(cls) if cls.name == target_cls => {
                        if let Some(ref ext) = cls.extends {
                            next_parent = Some(ext.clone());
                        }
                        for m in &cls.members {
                            match m {
                                syntra_syntax::ast::ClassMember::Method(method)
                                    if method.func.name == member_name =>
                                {
                                    return Some(self.create_location(
                                        uri,
                                        text,
                                        method.func.span.start,
                                        method.func.span.end,
                                    ));
                                }
                                syntra_syntax::ast::ClassMember::Field(field)
                                    if field.name == member_name =>
                                {
                                    return Some(self.create_location(
                                        uri,
                                        text,
                                        field.span.start,
                                        field.span.end,
                                    ));
                                }
                                _ => {}
                            }
                        }
                    }
                    syntra_syntax::ast::Item::Interface(iface) if iface.name == target_cls => {
                        for sig in &iface.methods {
                            if sig.name == member_name {
                                return Some(self.create_location(
                                    uri,
                                    text,
                                    iface.span.start,
                                    iface.span.end,
                                ));
                            }
                        }
                    }
                    _ => {}
                }
            }
            visited.insert(target_cls);
            cur_name = next_parent;
        }
        None
    }

    fn find_definition_in_program(
        &self,
        uri: &str,
        text: &str,
        prog: &syntra_syntax::ast::Program,
        word: &str,
    ) -> Option<JsonValue> {
        for item in &prog.items {
            match item {
                syntra_syntax::ast::Item::Function(f) if f.name == word => {
                    return Some(self.create_location(uri, text, f.span.start, f.span.end));
                }
                syntra_syntax::ast::Item::Class(cls) => {
                    if cls.name == word {
                        return Some(self.create_location(uri, text, cls.span.start, cls.span.end));
                    }
                    for m in &cls.members {
                        match m {
                            syntra_syntax::ast::ClassMember::Method(method)
                                if method.func.name == word =>
                            {
                                return Some(self.create_location(
                                    uri,
                                    text,
                                    method.func.span.start,
                                    method.func.span.end,
                                ));
                            }
                            syntra_syntax::ast::ClassMember::Field(field) if field.name == word => {
                                return Some(self.create_location(
                                    uri,
                                    text,
                                    field.span.start,
                                    field.span.end,
                                ));
                            }
                            _ => {}
                        }
                    }
                }
                syntra_syntax::ast::Item::Interface(iface) if iface.name == word => {
                    return Some(self.create_location(uri, text, iface.span.start, iface.span.end));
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

    fn compute_workspace_symbols(&self, query: &str) -> Vec<JsonValue> {
        let q = query.to_lowercase();
        let mut out = Vec::new();
        for (uri, text) in &self.documents {
            if let Ok(prog) = syntra_syntax::parse(text) {
                for item in &prog.items {
                    let (name, kind, span) = match item {
                        syntra_syntax::ast::Item::Function(f) => (&f.name, 12, f.span),
                        syntra_syntax::ast::Item::Class(c) => (&c.name, 5, c.span),
                        syntra_syntax::ast::Item::Interface(i) => (&i.name, 11, i.span),
                        syntra_syntax::ast::Item::Namespace(n) => (&n.name, 3, n.span),
                        _ => continue,
                    };
                    if q.is_empty() || name.to_lowercase().contains(&q) {
                        let mut sym = HashMap::new();
                        sym.insert("name".to_string(), JsonValue::String(name.clone()));
                        sym.insert("kind".to_string(), JsonValue::Number(kind as f64));
                        sym.insert(
                            "location".to_string(),
                            self.create_location(uri, text, span.start, span.end),
                        );
                        out.push(JsonValue::Object(sym));
                    }
                }
            }
        }
        out
    }

    fn compute_references(&self, uri: &str, text: &str, line: u32, col: u32) -> Vec<JsonValue> {
        let offset = position_to_offset(text, line, col);
        let Some(word) = extract_word_at(text, offset) else {
            return Vec::new();
        };
        if is_keyword(word) {
            return Vec::new();
        }
        // Scope-aware check: if `word` resolves to a local variable or parameter inside an
        // enclosing function/method/constructor, restrict references strictly to that scope.
        if let Some(scope_span) = find_local_symbol_scope(text, offset, word) {
            return find_identifier_occurrences_in_range(
                text,
                word,
                scope_span.start,
                scope_span.end,
                true,
            )
            .into_iter()
            .map(|(s, e)| self.create_location(uri, text, s, e))
            .collect();
        }
        let mut locations = Vec::new();
        for (doc_uri, doc_text) in &self.documents {
            for (s, e) in find_identifier_occurrences(doc_text, word) {
                locations.push(self.create_location(doc_uri, doc_text, s, e));
            }
        }
        if !self.documents.contains_key(uri) {
            for (s, e) in find_identifier_occurrences(text, word) {
                locations.push(self.create_location(uri, text, s, e));
            }
        }
        locations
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

    fn compute_prepare_rename(&self, text: &str, line: u32, col: u32) -> Option<JsonValue> {
        let offset = position_to_offset(text, line, col);
        let (start, end, word) = extract_word_span_at(text, offset)?;
        if is_keyword(word) {
            return None;
        }
        let (sl, sc) = offset_to_position(text, start);
        let (el, ec) = offset_to_position(text, end);
        let mut res = HashMap::new();
        res.insert("range".to_string(), make_range(sl, sc, el, ec));
        res.insert(
            "placeholder".to_string(),
            JsonValue::String(word.to_string()),
        );
        Some(JsonValue::Object(res))
    }

    fn compute_rename(
        &self,
        uri: &str,
        text: &str,
        line: u32,
        col: u32,
        new_name: &str,
    ) -> Option<JsonValue> {
        let first_byte = *new_name.as_bytes().first()?;
        if !(first_byte.is_ascii_alphabetic() || first_byte == b'_')
            || is_keyword(new_name)
            || !new_name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return None;
        }
        let offset = position_to_offset(text, line, col);
        let word = extract_word_at(text, offset)?;
        if is_keyword(word) {
            return None;
        }

        let mut changes = HashMap::new();
        // Scope-aware rename: local variables/parameters only rename within their declaring scope!
        if let Some(scope_span) = find_local_symbol_scope(text, offset, word) {
            let edits: Vec<JsonValue> = find_identifier_occurrences_in_range(
                text,
                word,
                scope_span.start,
                scope_span.end,
                true,
            )
            .into_iter()
            .map(|(s, e)| {
                let (sl, sc) = offset_to_position(text, s);
                let (el, ec) = offset_to_position(text, e);
                let mut edit = HashMap::new();
                edit.insert("range".to_string(), make_range(sl, sc, el, ec));
                edit.insert(
                    "newText".to_string(),
                    JsonValue::String(new_name.to_string()),
                );
                JsonValue::Object(edit)
            })
            .collect();
            if !edits.is_empty() {
                changes.insert(uri.to_string(), JsonValue::Array(edits));
            }
            let mut workspace_edit = HashMap::new();
            workspace_edit.insert("changes".to_string(), JsonValue::Object(changes));
            return Some(JsonValue::Object(workspace_edit));
        }

        for (doc_uri, doc_text) in &self.documents {
            let edits: Vec<JsonValue> = find_identifier_occurrences(doc_text, word)
                .into_iter()
                .map(|(s, e)| {
                    let (sl, sc) = offset_to_position(doc_text, s);
                    let (el, ec) = offset_to_position(doc_text, e);
                    let mut edit = HashMap::new();
                    edit.insert("range".to_string(), make_range(sl, sc, el, ec));
                    edit.insert(
                        "newText".to_string(),
                        JsonValue::String(new_name.to_string()),
                    );
                    JsonValue::Object(edit)
                })
                .collect();
            if !edits.is_empty() {
                changes.insert(doc_uri.clone(), JsonValue::Array(edits));
            }
        }
        if changes.is_empty() {
            let edits: Vec<JsonValue> = find_identifier_occurrences(text, word)
                .into_iter()
                .map(|(s, e)| {
                    let (sl, sc) = offset_to_position(text, s);
                    let (el, ec) = offset_to_position(text, e);
                    let mut edit = HashMap::new();
                    edit.insert("range".to_string(), make_range(sl, sc, el, ec));
                    edit.insert(
                        "newText".to_string(),
                        JsonValue::String(new_name.to_string()),
                    );
                    JsonValue::Object(edit)
                })
                .collect();
            if !edits.is_empty() {
                changes.insert(uri.to_string(), JsonValue::Array(edits));
            }
        }

        let mut workspace_edit = HashMap::new();
        workspace_edit.insert("changes".to_string(), JsonValue::Object(changes));
        Some(JsonValue::Object(workspace_edit))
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
            if let Some(prog) = parse_with_recovery(text, offset) {
                let mut all_progs = vec![prog.clone()];
                for (_, _, sub) in self.load_imported_programs(uri, &prog) {
                    all_progs.push(sub);
                }

                let (resolved_cls, method_lookup_name): (Option<String>, &str) =
                    if let Some((recv_raw, member)) = callee_name.rsplit_once('.') {
                        let (enclosing_class, locals) = collect_scope_at_offset(&prog, offset);
                        let chain: Vec<String> = recv_raw
                            .split('.')
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                        let cls = resolve_chain_type(
                            &chain,
                            enclosing_class.as_deref(),
                            &locals,
                            &all_progs,
                        )
                        .map(|r| r.type_name);
                        (cls, member)
                    } else {
                        (None, callee_name.as_str())
                    };

                'search: for p in &all_progs {
                    for item in &p.items {
                        match item {
                            syntra_syntax::ast::Item::Function(f)
                                if resolved_cls.is_none() && f.name == callee_name =>
                            {
                                param_labels = f
                                    .params
                                    .iter()
                                    .map(|param| format!("{} {}", param.ty.name, param.name))
                                    .collect();
                                let ret = f
                                    .return_type
                                    .as_ref()
                                    .map_or_else(|| "void".to_string(), |r| r.name.clone());
                                sig_label = Some(format!(
                                    "func {}({}): {}",
                                    f.name,
                                    param_labels.join(", "),
                                    ret
                                ));
                                break 'search;
                            }
                            syntra_syntax::ast::Item::Class(cls) => {
                                // Match constructor `new ClassName(...)`
                                if resolved_cls.is_none() && cls.name == callee_name {
                                    for m in &cls.members {
                                        if let syntra_syntax::ast::ClassMember::Constructor(ctor) =
                                            m
                                        {
                                            param_labels = ctor
                                                .params
                                                .iter()
                                                .map(|param| {
                                                    format!("{} {}", param.ty.name, param.name)
                                                })
                                                .collect();
                                            sig_label = Some(format!(
                                                "{}.new({})",
                                                cls.name,
                                                param_labels.join(", ")
                                            ));
                                            break 'search;
                                        }
                                    }
                                }
                                let class_matches = resolved_cls
                                    .as_deref()
                                    .is_none_or(|target| target == cls.name);
                                if class_matches {
                                    for m in &cls.members {
                                        if let syntra_syntax::ast::ClassMember::Method(method) = m {
                                            if method.func.name == method_lookup_name {
                                                param_labels = method
                                                    .func
                                                    .params
                                                    .iter()
                                                    .map(|param| {
                                                        format!("{} {}", param.ty.name, param.name)
                                                    })
                                                    .collect();
                                                let ret =
                                                    method.func.return_type.as_ref().map_or_else(
                                                        || "void".to_string(),
                                                        |r| r.name.clone(),
                                                    );
                                                sig_label = Some(format!(
                                                    "{}.{}({}): {}",
                                                    cls.name,
                                                    method.func.name,
                                                    param_labels.join(", "),
                                                    ret
                                                ));
                                                break 'search;
                                            }
                                        }
                                    }
                                }
                            }
                            syntra_syntax::ast::Item::Interface(iface)
                                if resolved_cls.as_deref() == Some(iface.name.as_str()) =>
                            {
                                for sig in &iface.methods {
                                    if sig.name == method_lookup_name {
                                        param_labels = sig
                                            .params
                                            .iter()
                                            .map(|param| {
                                                format!("{} {}", param.ty.name, param.name)
                                            })
                                            .collect();
                                        let ret = sig
                                            .return_type
                                            .as_ref()
                                            .map(|r| r.name.clone())
                                            .unwrap_or_else(|| "void".to_string());
                                        sig_label = Some(format!(
                                            "{}.{}({}): {}",
                                            iface.name,
                                            sig.name,
                                            param_labels.join(", "),
                                            ret
                                        ));
                                        break 'search;
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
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
            ("CliArgs", "cli"),
            ("DateTime", "datetime"),
            ("Regex", "regex"),
            ("RegexMatch", "regex"),
            ("Crc32", "compress"),
            ("Adler32", "compress"),
            ("LzCodec", "compress"),
        ];

        for diag in diags {
            let msg = diag.get("message").and_then(|m| m.as_str()).unwrap_or("");
            for (sym, module_name) in stdlib_map {
                if msg.contains(sym) && !text.contains(&format!("import {module_name};")) {
                    let mut edit = HashMap::new();
                    edit.insert("range".to_string(), make_range(0, 0, 0, 0));
                    edit.insert(
                        "newText".to_string(),
                        JsonValue::String(format!("import {module_name};\n")),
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
                        JsonValue::String(format!("Add 'import {module_name};'")),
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

        actions
    }

    fn compute_semantic_tokens(&self, text: &str) -> Vec<u32> {
        let mut raw_tokens: Vec<(u32, u32, u32, u32, u32)> = Vec::new();
        if let Ok(prog) = syntra_syntax::parse(text) {
            for item in &prog.items {
                match item {
                    syntra_syntax::ast::Item::Class(cls) => {
                        if let Some((l, c, len)) = find_name_in_span(text, cls.span, &cls.name) {
                            raw_tokens.push((l, c, len, 0, 1)); // class + declaration
                        }
                        for m in &cls.members {
                            match m {
                                syntra_syntax::ast::ClassMember::Method(method) => {
                                    let mods = if method.is_static { 3 } else { 1 };
                                    if let Some((l, c, len)) =
                                        find_name_in_span(text, method.func.span, &method.func.name)
                                    {
                                        raw_tokens.push((l, c, len, 3, mods)); // method
                                    }
                                }
                                syntra_syntax::ast::ClassMember::Field(field) => {
                                    if let Some((l, c, len)) =
                                        find_name_in_span(text, field.span, &field.name)
                                    {
                                        raw_tokens.push((l, c, len, 4, 1)); // property
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    syntra_syntax::ast::Item::Interface(iface) => {
                        if let Some((l, c, len)) = find_name_in_span(text, iface.span, &iface.name)
                        {
                            raw_tokens.push((l, c, len, 1, 1)); // interface + declaration
                        }
                    }
                    syntra_syntax::ast::Item::Function(f) => {
                        if let Some((l, c, len)) = find_name_in_span(text, f.span, &f.name) {
                            raw_tokens.push((l, c, len, 2, 1)); // function + declaration
                        }
                    }
                    _ => {}
                }
            }
        }
        raw_tokens.sort_by_key(|t| (t.0, t.1));
        raw_tokens.dedup_by_key(|t| (t.0, t.1));

        let mut encoded = Vec::with_capacity(raw_tokens.len() * 5);
        let mut prev_line = 0u32;
        let mut prev_col = 0u32;
        for (line, col, len, tok_type, tok_mod) in raw_tokens {
            let delta_line = line.saturating_sub(prev_line);
            let delta_start = if delta_line == 0 {
                col.saturating_sub(prev_col)
            } else {
                col
            };
            encoded.push(delta_line);
            encoded.push(delta_start);
            encoded.push(len);
            encoded.push(tok_type);
            encoded.push(tok_mod);
            prev_line = line;
            prev_col = col;
        }
        encoded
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
    "function",
    "method",
    "property",
    "parameter",
    "variable",
    "type",
    "keyword",
];

const SEMANTIC_TOKEN_MODIFIERS: &[&str] = &["declaration", "static"];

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
        let (_, locals) = collect_scope_at_offset(&prog, offset);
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
    let (_, locals) = collect_scope_at_offset(&sub_prog, rel_offset);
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
                        || bytes[start - 1] == b'.')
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

struct LocalBinding {
    name: String,
    type_name: String,
    is_array: bool,
    is_const: bool,
    is_param: bool,
    span: syntra_diagnostics::Span,
}

struct ResolvedReceiver {
    type_name: String,
    is_array: bool,
    is_static_access: bool,
    is_this: bool,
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

    let mut patched = String::with_capacity(text.len());
    patched.push_str(&text[..line_start]);
    patched.push_str(&" ".repeat(line_end.saturating_sub(line_start)));
    patched.push_str(&text[line_end..]);
    if let Ok(prog) = syntra_syntax::parse(&patched) {
        return Some(prog);
    }

    // Fallback 2: preserve structural braces on the cursor line
    let mut brace_preserving = String::with_capacity(text.len());
    brace_preserving.push_str(&text[..line_start]);
    for ch in text[line_start..line_end].chars() {
        if ch == '{' || ch == '}' {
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
    // and close any unclosed blocks so AST scopes remain available mid-edit.
    // First pass preserves the cursor line if it looks syntactically complete (so renaming/
    // hovering a declaration on the cursor line keeps its AST node when another function is
    // mid-edit); second pass also blanks the cursor line if needed.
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
                    && !trimmed.ends_with(','));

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

fn infer_type_from_expr(expr: &syntra_syntax::ast::Expr) -> (String, bool) {
    match expr {
        syntra_syntax::ast::Expr::New { class_name, .. } => (class_name.clone(), false),
        syntra_syntax::ast::Expr::Integer(_, _) => ("int".to_string(), false),
        syntra_syntax::ast::Expr::Float(_, _) => ("float".to_string(), false),
        syntra_syntax::ast::Expr::BoolLit(_, _) => ("bool".to_string(), false),
        syntra_syntax::ast::Expr::StringLit(_, _) => ("string".to_string(), false),
        syntra_syntax::ast::Expr::ArrayLit { .. } => ("any".to_string(), true),
        _ => ("any".to_string(), false),
    }
}

fn collect_block_locals(
    block: &syntra_syntax::ast::Block,
    offset: usize,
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
                let (type_name, is_array) = if ty.name == "auto" || ty.name.is_empty() {
                    infer_type_from_expr(init)
                } else {
                    (ty.name.clone(), ty.is_array)
                };
                out.push(LocalBinding {
                    name: name.clone(),
                    type_name,
                    is_array,
                    is_const: *is_const,
                    is_param: false,
                    span: *span,
                });
            }
            syntra_syntax::ast::Stmt::If {
                then_branch,
                else_branch,
                ..
            } => {
                if then_branch.span.start <= offset && offset <= then_branch.span.end {
                    collect_block_locals(then_branch, offset, out);
                }
                if let Some(eb) = else_branch {
                    if eb.span.start <= offset && offset <= eb.span.end {
                        collect_block_locals(eb, offset, out);
                    }
                }
            }
            syntra_syntax::ast::Stmt::While { body, .. }
                if body.span.start <= offset && offset <= body.span.end =>
            {
                collect_block_locals(body, offset, out);
            }
            syntra_syntax::ast::Stmt::For {
                init, body, span, ..
            } if span.start <= offset && offset <= span.end => {
                if let Some(syntra_syntax::ast::Stmt::VarDecl {
                    is_const,
                    ty,
                    name,
                    init,
                    span: vspan,
                }) = init.as_deref()
                {
                    let (type_name, is_array) = if ty.name == "auto" || ty.name.is_empty() {
                        infer_type_from_expr(init)
                    } else {
                        (ty.name.clone(), ty.is_array)
                    };
                    out.push(LocalBinding {
                        name: name.clone(),
                        type_name,
                        is_array,
                        is_const: *is_const,
                        is_param: false,
                        span: *vspan,
                    });
                }
                collect_block_locals(body, offset, out);
            }
            syntra_syntax::ast::Stmt::ForIn {
                item_name,
                body,
                span,
                ..
            } if span.start <= offset && offset <= span.end => {
                out.push(LocalBinding {
                    name: item_name.clone(),
                    type_name: "any".to_string(),
                    is_array: false,
                    is_const: false,
                    is_param: false,
                    span: *span,
                });
                collect_block_locals(body, offset, out);
            }
            syntra_syntax::ast::Stmt::TryCatch {
                try_block,
                catch_param,
                catch_block,
                finally_block,
                ..
            } => {
                if try_block.span.start <= offset && offset <= try_block.span.end {
                    collect_block_locals(try_block, offset, out);
                }
                if let Some(cb) = catch_block {
                    if cb.span.start <= offset && offset <= cb.span.end {
                        if let Some(cp) = catch_param {
                            out.push(LocalBinding {
                                name: cp.clone(),
                                type_name: "string".to_string(),
                                is_array: false,
                                is_const: false,
                                is_param: false,
                                span: cb.span,
                            });
                        }
                        collect_block_locals(cb, offset, out);
                    }
                }
                if let Some(fb) = finally_block {
                    if fb.span.start <= offset && offset <= fb.span.end {
                        collect_block_locals(fb, offset, out);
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
    enclosing_class: &mut Option<String>,
    locals: &mut Vec<LocalBinding>,
) {
    for item in items {
        match item {
            syntra_syntax::ast::Item::Function(f)
                if f.span.start <= offset && offset <= f.span.end =>
            {
                for p in &f.params {
                    locals.push(LocalBinding {
                        name: p.name.clone(),
                        type_name: p.ty.name.clone(),
                        is_array: p.ty.is_array,
                        is_const: false,
                        is_param: true,
                        span: p.span,
                    });
                }
                collect_block_locals(&f.body, offset, locals);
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
                                locals.push(LocalBinding {
                                    name: p.name.clone(),
                                    type_name: p.ty.name.clone(),
                                    is_array: p.ty.is_array,
                                    is_const: false,
                                    is_param: true,
                                    span: p.span,
                                });
                            }
                            collect_block_locals(&ctor.body, offset, locals);
                        }
                        syntra_syntax::ast::ClassMember::Method(method)
                            if method.func.span.start <= offset
                                && offset <= method.func.span.end =>
                        {
                            for p in &method.func.params {
                                locals.push(LocalBinding {
                                    name: p.name.clone(),
                                    type_name: p.ty.name.clone(),
                                    is_array: p.ty.is_array,
                                    is_const: false,
                                    is_param: true,
                                    span: p.span,
                                });
                            }
                            collect_block_locals(&method.func.body, offset, locals);
                        }
                        _ => {}
                    }
                }
            }
            syntra_syntax::ast::Item::Namespace(ns)
                if ns.span.start <= offset && offset <= ns.span.end =>
            {
                collect_scope_in_items(&ns.items, offset, enclosing_class, locals);
            }
            _ => {}
        }
    }
}

fn collect_scope_at_offset(
    prog: &syntra_syntax::ast::Program,
    offset: usize,
) -> (Option<String>, Vec<LocalBinding>) {
    let mut enclosing_class: Option<String> = None;
    let mut locals: Vec<LocalBinding> = Vec::new();
    collect_scope_in_items(&prog.items, offset, &mut enclosing_class, &mut locals);
    (enclosing_class, locals)
}

fn extract_dot_chain_before(text: &str, before_idx: usize) -> Option<Vec<String>> {
    let prefix = text[..before_idx.min(text.len())].trim_end();
    let without_dot = prefix.strip_suffix('.')?.trim_end();
    if without_dot.is_empty() {
        return None;
    }

    let bytes = without_dot.as_bytes();
    let mut start = bytes.len();
    let mut paren_depth = 0usize;
    while start > 0 {
        let b = bytes[start - 1];
        if b == b')' {
            paren_depth += 1;
            start -= 1;
        } else if b == b'(' {
            if paren_depth == 0 {
                break;
            }
            paren_depth -= 1;
            start -= 1;
        } else if paren_depth > 0 || b.is_ascii_alphanumeric() || b == b'_' || b == b'.' {
            start -= 1;
        } else {
            break;
        }
    }

    let raw_chain = without_dot[start..].trim();
    if raw_chain.is_empty() {
        return None;
    }
    let parts: Vec<String> = raw_chain
        .split('.')
        .map(|seg| {
            seg.split_once('(')
                .map_or(seg, |(head, _)| head)
                .trim()
                .to_string()
        })
        .filter(|seg| !seg.is_empty())
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts)
    }
}

fn resolve_chain_type(
    chain: &[String],
    enclosing_class: Option<&str>,
    locals: &[LocalBinding],
    all_progs: &[syntra_syntax::ast::Program],
) -> Option<ResolvedReceiver> {
    let first = chain.first()?.as_str();
    let mut current = if first == "this" {
        ResolvedReceiver {
            type_name: enclosing_class?.to_string(),
            is_array: false,
            is_static_access: false,
            is_this: true,
        }
    } else if first == "super" {
        let cur_cls = enclosing_class?;
        let parent_name = all_progs.iter().find_map(|p| {
            p.items.iter().find_map(|item| {
                if let syntra_syntax::ast::Item::Class(cls) = item {
                    if cls.name == cur_cls {
                        return cls.extends.clone();
                    }
                }
                None
            })
        })?;
        ResolvedReceiver {
            type_name: parent_name,
            is_array: false,
            is_static_access: false,
            is_this: true,
        }
    } else if let Some(local) = locals.iter().rev().find(|b| b.name == first) {
        ResolvedReceiver {
            type_name: local.type_name.clone(),
            is_array: local.is_array,
            is_static_access: false,
            is_this: false,
        }
    } else {
        ResolvedReceiver {
            type_name: first.to_string(),
            is_array: false,
            is_static_access: true,
            is_this: false,
        }
    };

    for seg in &chain[1..] {
        let mut next: Option<(String, bool)> = None;
        'lookup: for p in all_progs {
            for item in &p.items {
                if let syntra_syntax::ast::Item::Class(cls) = item {
                    if cls.name == current.type_name {
                        for m in &cls.members {
                            match m {
                                syntra_syntax::ast::ClassMember::Field(f) if &f.name == seg => {
                                    next = Some((f.ty.name.clone(), f.ty.is_array));
                                    break 'lookup;
                                }
                                syntra_syntax::ast::ClassMember::Method(method)
                                    if &method.func.name == seg =>
                                {
                                    if let Some(ref rt) = method.func.return_type {
                                        next = Some((rt.name.clone(), rt.is_array));
                                    }
                                    break 'lookup;
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
        }
        let (ty_name, is_arr) = next?;
        current = ResolvedReceiver {
            type_name: ty_name,
            is_array: is_arr,
            is_static_access: false,
            is_this: false,
        };
    }

    Some(current)
}

fn find_member_hover(
    all_progs: &[syntra_syntax::ast::Program],
    class_name: &str,
    member_name: &str,
) -> Option<String> {
    let mut cur_name = Some(class_name.to_string());
    let mut visited = std::collections::HashSet::new();
    while let Some(target_cls) = cur_name {
        if visited.contains(&target_cls) {
            break;
        }
        let mut next_parent: Option<String> = None;
        for p in all_progs {
            for item in &p.items {
                match item {
                    syntra_syntax::ast::Item::Class(cls) if cls.name == target_cls => {
                        if let Some(ref ext) = cls.extends {
                            next_parent = Some(ext.clone());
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
                                        .map(|p| format!("{} {}", p.ty.name, p.name))
                                        .collect::<Vec<_>>()
                                        .join(", ");
                                    let ret_str = method
                                        .func
                                        .return_type
                                        .as_ref()
                                        .map_or_else(|| "void".to_string(), |r| r.name.clone());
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
                                    let ty = if field.ty.is_array {
                                        format!("{}[]", field.ty.name)
                                    } else {
                                        field.ty.name.clone()
                                    };
                                    return Some(format!(
                                        "```syntra\n(field) {vis} {ty} {}.{}\n```",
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
                                    .map(|p| format!("{} {}", p.ty.name, p.name))
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                let ret_str = sig
                                    .return_type
                                    .as_ref()
                                    .map_or_else(|| "void".to_string(), |r| r.name.clone());
                                return Some(format!(
                                    "```syntra\ninterface func {}.{}({params_str}): {ret_str}\n```",
                                    iface.name, sig.name
                                ));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        visited.insert(target_cls);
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
}
