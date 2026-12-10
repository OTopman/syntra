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
            "textDocument/didSave" => {
                if let Some(doc) = params.get("textDocument") {
                    if let Some(uri) = doc.get("uri").and_then(|u| u.as_str()) {
                        if let Some(saved_text) = params.get("text").and_then(|t| t.as_str()) {
                            self.documents
                                .insert(uri.to_string(), saved_text.to_string());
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

        // Locate nearest stdlib/ directory walking up from base_dir or CWD
        let mut stdlib_dirs = Vec::new();
        let mut cur = Some(base_dir.as_path());
        while let Some(dir) = cur {
            let candidate = dir.join("stdlib");
            if candidate.is_dir() {
                stdlib_dirs.push(candidate);
                break;
            }
            cur = dir.parent();
        }
        if let Ok(cwd) = std::env::current_dir() {
            let candidate = cwd.join("stdlib");
            if candidate.is_dir() && !stdlib_dirs.contains(&candidate) {
                stdlib_dirs.push(candidate);
            }
        }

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

            let with_ext = if imp_path.ends_with(".syn") {
                imp_path.clone()
            } else {
                format!("{imp_path}.syn")
            };

            let mut candidates = vec![base_dir.join(&with_ext)];
            for sd in &stdlib_dirs {
                candidates.push(sd.join(&with_ext));
            }

            let resolved = candidates.into_iter().find(|p| p.is_file());
            let Some(resolved_path) = resolved else {
                continue;
            };
            let canonical = resolved_path.canonicalize().unwrap_or(resolved_path);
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

    fn publish_diagnostics(&self, uri: &str, text: &str) -> Option<JsonValue> {
        let mut diag_items = Vec::new();
        let strict_domains = uri_to_path(uri)
            .and_then(|path| crate::package::load_verified_package_manifest(&path).ok())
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
                        for d in type_diags {
                            // Skip diagnostics originating solely in imported stdlib files when out-of-range
                            if imported_count > 0 && d.span.end > text.len() {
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
        let word = extract_word_at(text, offset)?;

        // 1. Built-in keywords & core types
        match word {
            "Task" => return Some("```syntra\nclass Task\n```\nSyntra Task concurrency primitive (`Task.spawn`, `Task.sleep`, `join()`).".to_string()),
            "Channel" => return Some("```syntra\nclass Channel<T>\n```\nSyntra thread-safe synchronization channel (`send`, `recv`, `trySend`, `tryRecv`, `Channel.select`, `close`, `len`).".to_string()),
            "ThreadPool" => return Some("```syntra\nclass ThreadPool\n```\nSyntra thread pool task executor (`new ThreadPool(workers)`, `submit(fn, arg)`, `shutdown()`, `workers()`).".to_string()),
            "Map" => return Some("```syntra\nclass Map<K, V>\n```\nSyntra high-performance hash map collection (`set`, `get`, `has`, `delete`, `remove`, `len`, `keys`, `values`, `clear`).".to_string()),
            "File" => return Some("```syntra\nclass File\n```\nSyntra File I/O subsystem (`readText`, `writeText`, `appendText`, `exists`, `delete`, `size`, `readLines`).".to_string()),
            "System" => return Some("```syntra\nnamespace System\n```\nSyntra operating system interface (`println`, `print`, `args`, `exit`, `getEnv`, `timeMs`, `monotonicMs`, `arch`).".to_string()),
            "Math" => return Some("```syntra\nnamespace Math\n```\nSyntra standard mathematical utilities (`min`, `max`, `abs`, `clamp`, `pow`, `sqrt`).".to_string()),
            "Json" => return Some("```syntra\nnamespace Json\n```\nSyntra JSON serialization engine (`Json.parse`, `Json.stringify`).".to_string()),
            "CliArgs" => return Some("```syntra\nclass CliArgs (stdlib/cli.syn)\n```\nTyped CLI flag, option, and positional argument parser (`CliArgs.parse(argv)`).".to_string()),
            "DateTime" => return Some("```syntra\nclass DateTime (stdlib/datetime.syn)\n```\nUTC calendar, ISO-8601 parsing/formatting, and duration arithmetic.".to_string()),
            "Regex" => return Some("```syntra\nclass Regex (stdlib/regex.syn)\n```\nLinear-time Thompson-NFA regular expression matcher (ReDoS-immune).".to_string()),
            "Crc32" | "Adler32" | "LzCodec" => return Some(format!("```syntra\nclass {word} (stdlib/compress.syn)\n```\nPure-Syntra checksum and bounded SLZ1 stream compression codec.")),
            "int" | "float" | "bool" | "string" | "void" => {
                return Some(format!("```syntra\nprimitive type {word}\n```"));
            }
            "fn" | "func" => return Some("```syntra\nfunc name(Type arg): ReturnType\n```\nDeclares a top-level or member function.".to_string()),
            "class" => return Some("```syntra\nclass Name { ... }\n```\nDeclares an object-oriented class.".to_string()),
            "interface" => return Some("```syntra\ninterface Name { ... }\n```\nDeclares a structural/nominal interface contract.".to_string()),
            _ => {}
        }

        // 2. Program symbols from AST (current file + imported modules)
        if let Ok(prog) = syntra_syntax::parse(text) {
            if let Some(doc) = Self::find_hover_in_program(&prog, word) {
                return Some(doc);
            }
            for (_, _, sub_prog) in self.load_imported_programs(uri, &prog) {
                if let Some(doc) = Self::find_hover_in_program(&sub_prog, word) {
                    return Some(doc);
                }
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
                            .map(|r| r.name.clone())
                            .unwrap_or_else(|| "void".to_string());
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

        let mut after_dot = false;
        let mut prev_word: Option<String> = None;

        if let (Some(u), Some(l), Some(c)) = (uri, line, col) {
            if let Some(text) = self.documents.get(u) {
                let offset = position_to_offset(text, l, c);
                if offset > 0 {
                    let before = &text[..offset];
                    // Allow both `Receiver.` and `Receiver.partialPrefix`
                    let trimmed =
                        before.trim_end_matches(|ch: char| ch.is_alphanumeric() || ch == '_');
                    if let Some(stripped) = trimmed.trim_end().strip_suffix('.') {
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
            let mut found_class_members = false;
            // Check user/imported class members matching prev_word first
            if let (Some(u), Some(recv)) = (uri, prev_word.as_deref()) {
                if let Some(text) = self.documents.get(u) {
                    if let Ok(prog) = syntra_syntax::parse(text) {
                        let mut all_progs = vec![prog.clone()];
                        for (_, _, sub) in self.load_imported_programs(u, &prog) {
                            all_progs.push(sub);
                        }
                        for p in &all_progs {
                            for item in &p.items {
                                if let syntra_syntax::ast::Item::Class(cls) = item {
                                    if cls.name == recv {
                                        for m in &cls.members {
                                            match m {
                                                syntra_syntax::ast::ClassMember::Method(method) => {
                                                    push_unique(
                                                        &method.func.name,
                                                        &format!(
                                                            "{}.{}(...)",
                                                            cls.name, method.func.name
                                                        ),
                                                        2,
                                                    );
                                                    found_class_members = true;
                                                }
                                                syntra_syntax::ast::ClassMember::Field(field) => {
                                                    push_unique(
                                                        &field.name,
                                                        &format!(
                                                            "{}: {}",
                                                            field.name, field.ty.name
                                                        ),
                                                        5,
                                                    );
                                                    found_class_members = true;
                                                }
                                                _ => {}
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if found_class_members {
                return results;
            }

            match prev_word.as_deref() {
                Some("System") => {
                    for (l, d, k) in [
                        ("println", "System.println(msg) - Print with newline", 2),
                        ("print", "System.print(msg) - Print without newline", 2),
                        ("args", "System.args() - Command line arguments", 2),
                        ("exit", "System.exit(code) - Terminate process", 2),
                        (
                            "getEnv",
                            "System.getEnv(key) - Read environment variable",
                            2,
                        ),
                        ("timeMs", "System.timeMs() - Current UTC timestamp in ms", 2),
                        (
                            "monotonicMs",
                            "System.monotonicMs() - Monotonic clock in ms",
                            2,
                        ),
                        ("arch", "System.arch() - Host CPU architecture", 2),
                    ] {
                        push_unique(l, d, k);
                    }
                    return results;
                }
                Some("Task") => {
                    for (l, d, k) in [
                        ("spawn", "Task.spawn(fn) - Spawn asynchronous task", 2),
                        ("sleep", "Task.sleep(ms) - Sleep current task", 2),
                    ] {
                        push_unique(l, d, k);
                    }
                    return results;
                }
                Some("Channel") => {
                    push_unique(
                        "select",
                        "Channel.select(channels) - Channel multiplexer",
                        2,
                    );
                    return results;
                }
                Some("Math") => {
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
                Some("File") => {
                    for (l, d, k) in [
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
                    ] {
                        push_unique(l, d, k);
                    }
                    return results;
                }
                Some("Json") => {
                    for (l, d, k) in [
                        ("parse", "Json.parse(jsonStr) - Parse JSON string", 2),
                        (
                            "stringify",
                            "Json.stringify(value) - Serialize to JSON string",
                            2,
                        ),
                    ] {
                        push_unique(l, d, k);
                    }
                    return results;
                }
                _ => {
                    for (l, d, k) in [
                        ("length", "collection.length() - Get length", 2),
                        ("push", "array.push(val) - Append element", 2),
                        ("pop", "array.pop() - Remove last element", 2),
                        ("send", "ch.send(val) - Send value into channel", 2),
                        ("recv", "ch.recv() - Receive value from channel", 2),
                        ("trySend", "ch.trySend(val) - Non-blocking send", 2),
                        ("tryRecv", "ch.tryRecv() - Non-blocking receive", 2),
                        ("close", "ch.close() - Close channel", 2),
                        ("len", "collection.len() - Get length / count", 2),
                        ("submit", "pool.submit(fn) - Submit task to ThreadPool", 2),
                        (
                            "shutdown",
                            "pool.shutdown() - Gracefully shutdown ThreadPool",
                            2,
                        ),
                        ("join", "task.join() - Wait for task completion", 2),
                        ("isDone", "task.isDone() - Check task status", 2),
                        ("get", "map.get(key) - Get item from map", 2),
                        ("set", "map.set(key, val) - Set item in map", 2),
                        ("has", "map.has(key) - Check key existence", 2),
                        ("delete", "map.delete(key) - Delete key from map", 2),
                        ("remove", "map.remove(key) - Remove key from map", 2),
                        ("keys", "map.keys() - Get all keys", 2),
                        ("values", "map.values() - Get all values", 2),
                        ("clear", "map.clear() - Clear all entries", 2),
                    ] {
                        push_unique(l, d, k);
                    }
                    return results;
                }
            }
        }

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
        ] {
            push_unique(l, d, k);
        }

        if let Some(u) = uri {
            if let Some(text) = self.documents.get(u) {
                if let Ok(prog) = syntra_syntax::parse(text) {
                    let mut all_progs = vec![prog.clone()];
                    for (_, _, sub) in self.load_imported_programs(u, &prog) {
                        all_progs.push(sub);
                    }
                    for p in &all_progs {
                        for item in &p.items {
                            match item {
                                syntra_syntax::ast::Item::Function(f) => {
                                    push_unique(&f.name, &format!("func {}(...)", f.name), 3);
                                    for param in &f.params {
                                        push_unique(
                                            &param.name,
                                            &format!("parameter: {}", param.ty.name),
                                            6,
                                        );
                                    }
                                }
                                syntra_syntax::ast::Item::Class(c) => {
                                    push_unique(&c.name, &format!("class {}", c.name), 7);
                                }
                                syntra_syntax::ast::Item::Interface(i) => {
                                    push_unique(&i.name, &format!("interface {}", i.name), 8);
                                }
                                _ => {}
                            }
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
            if let Some(loc) = self.find_definition_in_program(uri, text, &prog, word) {
                return Some(loc);
            }
            for (imp_uri, imp_text, imp_prog) in self.load_imported_programs(uri, &prog) {
                if let Some(loc) =
                    self.find_definition_in_program(&imp_uri, &imp_text, &imp_prog, word)
                {
                    return Some(loc);
                }
            }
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
        find_identifier_occurrences(text, word)
            .into_iter()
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
        if new_name.is_empty()
            || is_keyword(new_name)
            || !new_name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            return None;
        }
        let offset = position_to_offset(text, line, col);
        let word = extract_word_at(text, offset)?;
        if is_keyword(word) {
            return None;
        }

        let mut changes = HashMap::new();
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

        if let Ok(prog) = syntra_syntax::parse(text) {
            let mut all_progs = vec![prog.clone()];
            for (_, _, sub) in self.load_imported_programs(uri, &prog) {
                all_progs.push(sub);
            }
            'search: for p in &all_progs {
                for item in &p.items {
                    match item {
                        syntra_syntax::ast::Item::Function(f) if f.name == callee_name => {
                            param_labels = f
                                .params
                                .iter()
                                .map(|param| format!("{} {}", param.ty.name, param.name))
                                .collect();
                            let ret = f
                                .return_type
                                .as_ref()
                                .map(|r| r.name.clone())
                                .unwrap_or_else(|| "void".to_string());
                            sig_label = Some(format!(
                                "func {}({}): {}",
                                f.name,
                                param_labels.join(", "),
                                ret
                            ));
                            break 'search;
                        }
                        syntra_syntax::ast::Item::Class(cls) => {
                            for m in &cls.members {
                                if let syntra_syntax::ast::ClassMember::Method(method) = m {
                                    let qualified = format!("{}.{}", cls.name, method.func.name);
                                    if method.func.name == callee_name || qualified == callee_name {
                                        param_labels = method
                                            .func
                                            .params
                                            .iter()
                                            .map(|param| {
                                                format!("{} {}", param.ty.name, param.name)
                                            })
                                            .collect();
                                        let ret = method
                                            .func
                                            .return_type
                                            .as_ref()
                                            .map(|r| r.name.clone())
                                            .unwrap_or_else(|| "void".to_string());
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
                        _ => {}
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
            | "import"
            | "return"
            | "if"
            | "else"
            | "for"
            | "in"
            | "while"
            | "break"
            | "continue"
            | "new"
            | "this"
            | "public"
            | "private"
            | "static"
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
    let slice = &text[start..end];
    let rel = slice.find(name)?;
    let abs = start + rel;
    let (line, col) = offset_to_position(text, abs);
    Some((line, col, name.encode_utf16().count() as u32))
}

fn find_identifier_occurrences(text: &str, word: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let wbytes = word.as_bytes();
    let wlen = wbytes.len();
    if wlen == 0 || bytes.len() < wlen {
        return out;
    }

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
        if b == b'"' {
            in_str = true;
            i += 1;
            continue;
        }

        if i + wlen <= bytes.len() && &bytes[i..i + wlen] == wbytes {
            let before_ok =
                i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            let after_ok = i + wlen == bytes.len()
                || !(bytes[i + wlen].is_ascii_alphanumeric() || bytes[i + wlen] == b'_');
            if before_ok && after_ok {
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
    let mut depth = 0i32;
    let mut commas = 0u32;
    let mut in_str = false;

    let mut i = bytes.len();
    while i > 0 {
        i -= 1;
        let b = bytes[i];
        if b == b'"' && (i == 0 || bytes[i - 1] != b'\\') {
            in_str = !in_str;
            continue;
        }
        if in_str {
            continue;
        }
        match b {
            b')' => depth += 1,
            b'(' => {
                if depth == 0 {
                    // Extract identifier (or Class.method) immediately before '('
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
                    let callee = before[start..end].trim();
                    if !callee.is_empty() {
                        return Some((callee.to_string(), commas));
                    }
                    return None;
                }
                depth -= 1;
            }
            b',' if depth == 0 => commas += 1,
            _ => {}
        }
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
}
