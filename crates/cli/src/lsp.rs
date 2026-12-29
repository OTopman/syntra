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
    last_good_programs: HashMap<String, syntra_syntax::ast::Program>,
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

    #[allow(clippy::type_complexity)]
    fn load_imported_programs(
        &self,
        uri: &str,
        prog: &syntra_syntax::ast::Program,
    ) -> (
        Vec<(String, String, syntra_syntax::ast::Program)>,
        Vec<syntra_diagnostics::Diagnostic>,
    ) {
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

    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    fn load_lsp_package_unit(
        &self,
        canonical: &std::path::Path,
        unit_pkg_root: Option<&std::path::Path>,
        record_wildcard_loaded: bool,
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
        String,
        Vec<syntra_syntax::ast::Item>,
        std::collections::HashSet<String>,
    ) {
        if *count >= 128 || !unit_visited.insert(canonical.to_path_buf()) {
            return (String::new(), Vec::new(), std::collections::HashSet::new());
        }
        if record_wildcard_loaded
            && !global_visited.insert((canonical.to_path_buf(), String::new()))
        {
            return (String::new(), Vec::new(), std::collections::HashSet::new());
        }
        *count += 1;

        let target_uri = path_to_uri(canonical);
        let source = self
            .documents
            .get(&target_uri)
            .cloned()
            .or_else(|| std::fs::read_to_string(canonical).ok());
        let Some(src) = source else {
            return (String::new(), Vec::new(), std::collections::HashSet::new());
        };
        let Ok(sub_prog) = syntra_syntax::parse(&src) else {
            return (src, Vec::new(), std::collections::HashSet::new());
        };
        let sub_dir = canonical
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(|| base_dir.to_path_buf());

        let mut own_file_items = Vec::new();
        let mut file_private_names = std::collections::HashSet::new();
        let mut file_private_renames = HashMap::new();
        let mut sub_own_items = Vec::new();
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
                                let (_, so, sp) = self.load_lsp_package_unit(
                                    &child_canon,
                                    unit_pkg_root,
                                    record_wildcard_loaded,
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
                                sub_own_items.extend(so);
                                sub_priv_names.extend(sp);
                            } else {
                                self.load_import_recursive(
                                    &child_imp,
                                    canonical,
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

        let mut combined_own = sub_own_items;
        combined_own.extend(own_file_items);
        let mut combined_priv = sub_priv_names;
        combined_priv.extend(file_private_names);
        (src, combined_own, combined_priv)
    }

    #[allow(clippy::too_many_arguments)]
    fn load_import_recursive(
        &self,
        import_decl: &syntra_syntax::ast::ImportDecl,
        importer_file: &std::path::Path,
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
        if *count >= 128 {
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

        let mut unit_visited = std::collections::HashSet::new();
        let (src, mut own_items, file_private_names) = self.load_lsp_package_unit(
            &canonical,
            imported_pkg.as_deref(),
            is_wildcard,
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

        for item in &own_items {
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

        let target_uri = path_to_uri(&canonical);
        let final_items = match &import_decl.kind {
            syntra_syntax::ast::ImportKind::Wildcard => {
                if !renames.is_empty() {
                    syntra_frontend::rewrite_items_with_renames(&mut own_items, &renames);
                }
                syntra_frontend::wrap_imported_module_items(
                    imp_path,
                    own_items,
                    syntra_diagnostics::Span::default(),
                )
            }
            syntra_syntax::ast::ImportKind::Aliased(alias) => {
                for name in &visible_names {
                    renames.insert(name.clone(), format!("{alias}_{name}"));
                }
                syntra_frontend::rewrite_items_with_renames(&mut own_items, &renames);
                own_items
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
                syntra_frontend::rewrite_items_with_renames(&mut own_items, &renames);
                own_items
            }
        };

        loaded.push((
            target_uri,
            src,
            syntra_syntax::ast::Program { items: final_items },
        ));
    }

    #[allow(clippy::type_complexity)]
    fn load_imported_programs_from_imports(
        &self,
        uri: &str,
        imports: Vec<syntra_syntax::ast::ImportDecl>,
    ) -> (
        Vec<(String, String, syntra_syntax::ast::Program)>,
        Vec<syntra_diagnostics::Diagnostic>,
    ) {
        let mut loaded = Vec::new();
        let mut import_errors = Vec::new();
        let mut visited: std::collections::HashSet<(std::path::PathBuf, String)> =
            std::collections::HashSet::new();
        let Some(doc_path) = uri_to_path(uri) else {
            return (loaded, import_errors);
        };
        let canon_doc = doc_path.canonicalize().unwrap_or_else(|_| doc_path.clone());
        visited.insert((canon_doc.clone(), String::new()));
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
        (loaded, import_errors)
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
            let Ok(src) = std::fs::read_to_string(&path) else {
                continue;
            };
            if let Ok(prog) = syntra_syntax::parse(&src) {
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

        let mut all_sources: Vec<(String, String, syntra_syntax::ast::Program)> = Vec::new();
        if let Some(ref p) = prog_opt {
            all_sources.push((
                uri.unwrap_or_default().to_string(),
                text.to_string(),
                p.clone(),
            ));
        }
        if let Some(u) = uri {
            let (imported, _) = self.load_imported_programs_from_imports(u, import_decls);
            for (imp_uri, imp_src, imp_prog) in imported {
                if let Some(path) = uri_to_path(&imp_uri) {
                    if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                        import_set.insert(stem.to_string());
                    }
                }
                all_sources.push((imp_uri, imp_src, imp_prog));
            }
        }

        let all_progs: Vec<syntra_syntax::ast::Program> =
            all_sources.iter().map(|(_, _, p)| p.clone()).collect();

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
            all_sources,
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

        let DocumentContext {
            all_sources,
            enclosing_class,
            locals,
            ..
        } = self.resolve_document_context(Some(uri), text, offset);
        let all_progs: Vec<syntra_syntax::ast::Program> =
            all_sources.iter().map(|(_, _, p)| p.clone()).collect();

        // Check if preceded by '.' (member access hover: hero.health, this.score, ctx.json, items[i].toJson)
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
            ("net", "TCP/TLS networking helpers"),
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

        // 0. Check for `import "..."` or `import ` module path completion
        if let Some(text) = text_opt {
            let clamped = offset.min(text.len());
            let line_start = text[..clamped].rfind('\n').map_or(0, |i| i + 1);
            let line_prefix = text[line_start..clamped].trim_start();
            if let Some(after_import) = line_prefix.strip_prefix("import") {
                if after_import.starts_with(char::is_whitespace) {
                    let rest = after_import.trim_start();
                    if let Some(inside_quote) = rest.strip_prefix('"') {
                        if !inside_quote.contains('"') {
                            return self.compute_import_completions(uri, true);
                        }
                    } else if !rest.contains(';') {
                        return self.compute_import_completions(uri, false);
                    }
                }
            }
        }

        let DocumentContext {
            all_sources,
            enclosing_class,
            locals,
            import_set,
        } = match text_opt {
            Some(text) => self.resolve_document_context(uri, text, offset),
            None => DocumentContext {
                all_sources: Vec::new(),
                enclosing_class: None,
                locals: Vec::new(),
                import_set: std::collections::HashSet::new(),
            },
        };
        let all_progs: Vec<syntra_syntax::ast::Program> =
            all_sources.iter().map(|(_, _, p)| p.clone()).collect();

        // Check for member access (`receiver.` or `receiver.partial` or `hero.name.` or `items[i].`)
        if let Some(text) = text_opt {
            let before = &text[..offset.min(text.len())];
            let trimmed_prefix =
                before.trim_end_matches(|ch: char| ch.is_alphanumeric() || ch == '_');
            if let Some(chain) = extract_dot_chain_before(text, trimmed_prefix.len()) {
                let mut resolved_opt =
                    resolve_chain_type(&chain, enclosing_class.as_deref(), &locals, &all_progs);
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
                    let catalog = self.load_unimported_stdlib_catalog(uri, &import_set);
                    for (mod_name, mod_prog) in catalog {
                        let mut probe = all_progs.clone();
                        probe.push(mod_prog.clone());
                        if let Some(r) =
                            resolve_chain_type(&chain, enclosing_class.as_deref(), &locals, &probe)
                        {
                            if has_type_or_namespace_in_programs(
                                std::slice::from_ref(&mod_prog),
                                &r.type_name,
                            ) {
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
                        for (l, d, k) in [
                            ("length", "arr.length(): int", 2),
                            ("len", "arr.len(): int", 2),
                            ("isEmpty", "arr.isEmpty(): bool", 2),
                            ("push", "arr.push(item): int", 2),
                            ("pop", "arr.pop(): T", 2),
                            ("get", "arr.get(index): T", 2),
                            ("set", "arr.set(index, value): void", 2),
                            ("join", "arr.join(sep): string", 2),
                            ("contains", "arr.contains(item): bool", 2),
                            ("map", "arr.map(fn): Array", 2),
                            ("filter", "arr.filter(fn): Array", 2),
                            ("reduce", "arr.reduce(init, fn): T", 2),
                            ("forEach", "arr.forEach(fn): void", 2),
                        ] {
                            push_unique_full(l, d, k, None, None);
                        }
                        return results;
                    }

                    let search_progs: Vec<&syntra_syntax::ast::Program> =
                        all_progs.iter().chain(extra_progs.iter()).collect();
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
                            for (l, d, k) in [
                                ("set", "map.set(key, value): void", 2),
                                ("get", "map.get(key): V", 2),
                                ("has", "map.has(key): bool", 2),
                                ("delete", "map.delete(key): bool", 2),
                                ("remove", "map.remove(key): bool", 2),
                                ("len", "map.len(): int", 2),
                                ("size", "map.size(): int", 2),
                                ("keys", "map.keys(): K[]", 2),
                                ("values", "map.values(): V[]", 2),
                                ("clear", "map.clear(): void", 2),
                            ] {
                                push_unique_full(l, d, k, None, None);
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
                                push_unique_full(l, d, k, None, None);
                            }
                            return results;
                        }
                        "Task" if !res.is_static_access => {
                            for (l, d, k) in [
                                ("join", "task.join(): T", 2),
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
                        _ => {}
                    }
                }
                return results;
            }
        }

        // 1. In-scope local variables, constants, and parameters (including closure params!)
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
            if let Some((_, _, cur_prog)) = all_sources.first() {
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

        // 5. Auto-import completions for unimported standard library classes/functions
        let stdlib_catalog = self.load_unimported_stdlib_catalog(uri, &import_set);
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

    fn compute_definition(&self, uri: &str, text: &str, line: u32, col: u32) -> Option<JsonValue> {
        let offset = position_to_offset(text, line, col);
        let (word_start, _word_end, word) = extract_word_span_at(text, offset)?;

        let DocumentContext {
            all_sources,
            enclosing_class,
            locals,
            ..
        } = self.resolve_document_context(Some(uri), text, offset);
        if all_sources.is_empty() {
            return None;
        }
        let all_progs: Vec<syntra_syntax::ast::Program> =
            all_sources.iter().map(|(_, _, p)| p.clone()).collect();

        if let Some(chain) = extract_dot_chain_before(text, word_start) {
            if let Some(resolved) =
                resolve_chain_type(&chain, enclosing_class.as_deref(), &locals, &all_progs)
            {
                let mut cur_name = Some(resolved.type_name.clone());
                let mut visited = std::collections::HashSet::new();
                while let Some(target_cls) = cur_name {
                    if !visited.insert(target_cls.clone()) {
                        break;
                    }
                    let mut next_parent: Option<String> = None;
                    for (src_uri, src_text, src_prog) in &all_sources {
                        if let Some(loc) = self.find_member_definition_in_items(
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

        if let Some(local) = locals.iter().rev().find(|b| b.name == word) {
            return Some(self.create_location(uri, text, local.span.start, local.span.end));
        }

        for (src_uri, src_text, src_prog) in &all_sources {
            if let Some(loc) =
                self.find_definition_in_items(src_uri, src_text, &src_prog.items, word)
            {
                return Some(loc);
            }
        }

        None
    }

    fn find_member_definition_in_items(
        &self,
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
                                sig.span.start,
                                sig.span.end,
                            ));
                        }
                    }
                }
                syntra_syntax::ast::Item::Namespace(ns) => {
                    if ns.name == target_cls {
                        if let Some(loc) =
                            self.find_definition_in_items(uri, text, &ns.items, member_name)
                        {
                            return Some(loc);
                        }
                    }
                    if let Some(loc) = self.find_member_definition_in_items(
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
        // Also support aliased package members (`import "pkg" as a;` -> `a.Client`, `a.connect`)
        let alias_prefix = format!("{target_cls}_{member_name}");
        for item in items {
            match item {
                syntra_syntax::ast::Item::Class(cls) if cls.name == alias_prefix => {
                    return Some(self.create_location(uri, text, cls.span.start, cls.span.end));
                }
                syntra_syntax::ast::Item::Interface(iface) if iface.name == alias_prefix => {
                    return Some(self.create_location(uri, text, iface.span.start, iface.span.end));
                }
                syntra_syntax::ast::Item::Function(f) if f.name == alias_prefix => {
                    return Some(self.create_location(uri, text, f.span.start, f.span.end));
                }
                syntra_syntax::ast::Item::Namespace(ns) if ns.name == alias_prefix => {
                    return Some(self.create_location(uri, text, ns.span.start, ns.span.end));
                }
                _ => {}
            }
        }
        None
    }

    fn find_definition_in_items(
        &self,
        uri: &str,
        text: &str,
        items: &[syntra_syntax::ast::Item],
        word: &str,
    ) -> Option<JsonValue> {
        for item in items {
            match item {
                syntra_syntax::ast::Item::Function(f) if f.name == word => {
                    return Some(self.create_location(uri, text, f.span.start, f.span.end));
                }
                syntra_syntax::ast::Item::ExternFunc(ext) if ext.name == word => {
                    return Some(self.create_location(uri, text, ext.span.start, ext.span.end));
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
                syntra_syntax::ast::Item::Namespace(ns) => {
                    if ns.name == word {
                        return Some(self.create_location(uri, text, ns.span.start, ns.span.end));
                    }
                    if let Some(loc) = self.find_definition_in_items(uri, text, &ns.items, word) {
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
            let DocumentContext {
                all_sources,
                enclosing_class,
                locals,
                ..
            } = self.resolve_document_context(Some(uri), text, offset);
            let all_progs: Vec<syntra_syntax::ast::Program> =
                all_sources.iter().map(|(_, _, p)| p.clone()).collect();

            if !all_progs.is_empty() {
                let (resolved_cls, method_lookup_name): (Option<String>, &str) =
                    if let Some((recv_raw, member)) = callee_name.rsplit_once('.') {
                        let fake_chain = format!("{recv_raw}.");
                        let cls = extract_dot_chain_before(&fake_chain, fake_chain.len())
                            .and_then(|chain| {
                                resolve_chain_type(
                                    &chain,
                                    enclosing_class.as_deref(),
                                    &locals,
                                    &all_progs,
                                )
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

        for diag in diags {
            let msg = diag.get("message").and_then(|m| m.as_str()).unwrap_or("");
            for (sym, module_name) in stdlib_map {
                let already_imported = text.contains(&format!("import {module_name};"))
                    || text.contains(&format!("import \"{module_name}\";"))
                    || text.contains(&format!("import \"{module_name}.syn\";"));
                if msg.contains(sym) && !already_imported {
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
        let (_, locals) = collect_scope_at_offset(&prog, offset, std::slice::from_ref(&prog));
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
    let (_, locals) =
        collect_scope_at_offset(&sub_prog, rel_offset, std::slice::from_ref(&sub_prog));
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

#[derive(Clone)]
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

struct DocumentContext {
    all_sources: Vec<(String, String, syntra_syntax::ast::Program)>,
    enclosing_class: Option<String>,
    locals: Vec<LocalBinding>,
    import_set: std::collections::HashSet<String>,
}

struct ChainSegment {
    name: String,
    is_call: bool,
    is_indexed: bool,
    is_new: bool,
}

fn format_type_ref(ty: &syntra_syntax::ast::TypeRef) -> String {
    let mut s = if let Some(ref fn_params) = ty.fn_params {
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
    let dims = if ty.array_dims > 0 {
        ty.array_dims
    } else if ty.is_array {
        1
    } else {
        0
    };
    for _ in 0..dims {
        s.push_str("[]");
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
    let base = tok
        .trim_end_matches("[]")
        .split('<')
        .next()
        .unwrap_or("")
        .trim();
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
    base.chars().next().is_some_and(|c| c.is_ascii_uppercase())
}

fn parse_type_and_name_pair(segment: &str) -> Option<(String, bool, String)> {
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
    let is_array = type_part.ends_with("[]");
    let base = type_part
        .trim_end_matches("[]")
        .split('<')
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if base.is_empty() {
        return None;
    }
    Some((base, is_array, name.to_string()))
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
                        if let Some((ty, is_arr, pname)) = parse_type_and_name_pair(part) {
                            pending_params.push(LocalBinding {
                                name: pname,
                                type_name: ty,
                                is_array: is_arr,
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
                if let Some((ty, is_arr, vname)) = parse_type_and_name_pair(lhs) {
                    if let Some((_, cur_bindings)) = scopes.last_mut() {
                        cur_bindings.push(LocalBinding {
                            name: vname,
                            type_name: ty,
                            is_array: is_arr,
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
            | "Sqlite"
            | "System"
            | "Math"
            | "File"
            | "Json"
    )
}

fn has_type_or_namespace_in_items(items: &[syntra_syntax::ast::Item], name: &str) -> bool {
    for item in items {
        match item {
            syntra_syntax::ast::Item::Class(c) if c.name == name => return true,
            syntra_syntax::ast::Item::Interface(i) if i.name == name => return true,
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

fn has_type_or_namespace_in_programs(progs: &[syntra_syntax::ast::Program], name: &str) -> bool {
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
                                    format!("{} {}", format_type_ref(&param.ty), param.name)
                                })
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
                            let ty = format_type_ref(&field.ty);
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
    all_progs: &[syntra_syntax::ast::Program],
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
            let dot_pos = without_dot.len();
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
    all_progs: &[syntra_syntax::ast::Program],
) -> (String, bool) {
    match expr {
        syntra_syntax::ast::Expr::New { class_name, .. } => (class_name.clone(), false),
        syntra_syntax::ast::Expr::Integer(_, _) => ("int".to_string(), false),
        syntra_syntax::ast::Expr::Float(_, _) => ("float".to_string(), false),
        syntra_syntax::ast::Expr::BoolLit(_, _) => ("bool".to_string(), false),
        syntra_syntax::ast::Expr::StringLit(_, _) => ("string".to_string(), false),
        syntra_syntax::ast::Expr::This(_) => (enclosing_class.unwrap_or("any").to_string(), false),
        syntra_syntax::ast::Expr::Variable(name, _) => {
            if let Some(b) = locals.iter().rev().find(|l| &l.name == name) {
                (b.type_name.clone(), b.is_array)
            } else {
                ("any".to_string(), false)
            }
        }
        syntra_syntax::ast::Expr::ArrayLit { elements, .. } => {
            if let Some(first) = elements.first() {
                let (elem_ty, _) = infer_type_from_expr(first, enclosing_class, locals, all_progs);
                (elem_ty, true)
            } else {
                ("any".to_string(), true)
            }
        }
        syntra_syntax::ast::Expr::Index { array, .. } => {
            let (ty, is_arr) = infer_type_from_expr(array, enclosing_class, locals, all_progs);
            if is_arr {
                (ty, false)
            } else if ty == "string" {
                ("string".to_string(), false)
            } else {
                ("any".to_string(), false)
            }
        }
        syntra_syntax::ast::Expr::Await { expr, .. } => {
            infer_type_from_expr(expr, enclosing_class, locals, all_progs)
        }
        syntra_syntax::ast::Expr::Call { callee, .. } => {
            let mut chain = Vec::new();
            if expr_to_chain(callee, &mut chain, true) {
                if let Some(res) = resolve_chain_type(&chain, enclosing_class, locals, all_progs) {
                    return (res.type_name, res.is_array);
                }
            }
            ("any".to_string(), false)
        }
        syntra_syntax::ast::Expr::MemberAccess { .. } => {
            let mut chain = Vec::new();
            if expr_to_chain(expr, &mut chain, false) {
                if let Some(res) = resolve_chain_type(&chain, enclosing_class, locals, all_progs) {
                    return (res.type_name, res.is_array);
                }
            }
            ("any".to_string(), false)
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
                | BinaryOp::Or => ("bool".to_string(), false),
                _ => {
                    let (lt, _) = infer_type_from_expr(left, enclosing_class, locals, all_progs);
                    let (rt, _) = infer_type_from_expr(right, enclosing_class, locals, all_progs);
                    if lt == "string" || rt == "string" {
                        ("string".to_string(), false)
                    } else if lt == "float" || rt == "float" {
                        ("float".to_string(), false)
                    } else if lt == "int" || rt == "int" {
                        ("int".to_string(), false)
                    } else {
                        ("any".to_string(), false)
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
                inner_locals.push(LocalBinding {
                    name: p.name.clone(),
                    type_name: p.ty.name.clone(),
                    is_array: p.ty.is_array,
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
                let (rt, is_arr) =
                    infer_type_from_expr(be, enclosing_class, &inner_locals, all_progs);
                if is_arr {
                    format!("{rt}[]")
                } else {
                    rt
                }
            } else if let Some(block) = body_block {
                infer_block_return_type(block, enclosing_class, &inner_locals, all_progs)
            } else {
                "void".to_string()
            };
            (format!("({p_str}) => {ret_str}"), false)
        }
        _ => ("any".to_string(), false),
    }
}

fn infer_block_return_type(
    block: &syntra_syntax::ast::Block,
    enclosing_class: Option<&str>,
    locals: &[LocalBinding],
    all_progs: &[syntra_syntax::ast::Program],
) -> String {
    for stmt in &block.statements {
        if let syntra_syntax::ast::Stmt::Return { value: Some(v), .. } = stmt {
            let (rt, is_arr) = infer_type_from_expr(v, enclosing_class, locals, all_progs);
            return if is_arr { format!("{rt}[]") } else { rt };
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
                is_call,
                is_indexed: false,
                is_new: false,
            });
            true
        }
        syntra_syntax::ast::Expr::This(_) => {
            out.push(ChainSegment {
                name: "this".to_string(),
                is_call: false,
                is_indexed: false,
                is_new: false,
            });
            true
        }
        syntra_syntax::ast::Expr::Super(_) => {
            out.push(ChainSegment {
                name: "super".to_string(),
                is_call: false,
                is_indexed: false,
                is_new: false,
            });
            true
        }
        syntra_syntax::ast::Expr::New { class_name, .. } => {
            out.push(ChainSegment {
                name: class_name.clone(),
                is_call: true,
                is_indexed: false,
                is_new: true,
            });
            true
        }
        syntra_syntax::ast::Expr::MemberAccess { object, member, .. } => {
            if !expr_to_chain(object, out, false) {
                return false;
            }
            out.push(ChainSegment {
                name: member.clone(),
                is_call,
                is_indexed: false,
                is_new: false,
            });
            true
        }
        syntra_syntax::ast::Expr::Call { callee, .. } => expr_to_chain(callee, out, true),
        syntra_syntax::ast::Expr::Index { array, .. } => {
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
    all_progs: &[syntra_syntax::ast::Program],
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
                    out.push(LocalBinding {
                        name: p.name.clone(),
                        type_name: p.ty.name.clone(),
                        is_array: p.ty.is_array,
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
        syntra_syntax::ast::Expr::MemberAccess { object, .. } => {
            collect_expr_locals(object, offset, enclosing_class, all_progs, out);
        }
        syntra_syntax::ast::Expr::Binary { left, right, .. } => {
            collect_expr_locals(left, offset, enclosing_class, all_progs, out);
            collect_expr_locals(right, offset, enclosing_class, all_progs, out);
        }
        syntra_syntax::ast::Expr::Unary { expr, .. }
        | syntra_syntax::ast::Expr::Await { expr, .. } => {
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
        syntra_syntax::ast::Expr::Index { array, index, .. } => {
            collect_expr_locals(array, offset, enclosing_class, all_progs, out);
            collect_expr_locals(index, offset, enclosing_class, all_progs, out);
        }
        _ => {}
    }
}

fn collect_block_locals(
    block: &syntra_syntax::ast::Block,
    offset: usize,
    enclosing_class: Option<&str>,
    all_progs: &[syntra_syntax::ast::Program],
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
                let (type_name, is_array) =
                    if ty.name == "auto" || ty.name == "func" || ty.name.is_empty() {
                        infer_type_from_expr(init, enclosing_class, out, all_progs)
                    } else if ty.fn_params.is_some() {
                        (format_type_ref(ty), ty.is_array)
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
            syntra_syntax::ast::Stmt::Assignment { target, value, .. }
            | syntra_syntax::ast::Stmt::CompoundAssign { target, value, .. } => {
                collect_expr_locals(target, offset, enclosing_class, all_progs, out);
                collect_expr_locals(value, offset, enclosing_class, all_progs, out);
            }
            syntra_syntax::ast::Stmt::Return { value: Some(v), .. } => {
                collect_expr_locals(v, offset, enclosing_class, all_progs, out);
            }
            syntra_syntax::ast::Stmt::Throw { expr, .. }
            | syntra_syntax::ast::Stmt::Expr { expr, .. } => {
                collect_expr_locals(expr, offset, enclosing_class, all_progs, out);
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
                    let (type_name, is_array) = if ty.name == "auto" || ty.name.is_empty() {
                        infer_type_from_expr(init, enclosing_class, out, all_progs)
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
                let (iter_ty, iter_is_arr) =
                    infer_type_from_expr(iterable, enclosing_class, out, all_progs);
                let elem_ty = if iter_is_arr {
                    iter_ty
                } else {
                    "any".to_string()
                };
                out.push(LocalBinding {
                    name: item_name.clone(),
                    type_name: elem_ty,
                    is_array: false,
                    is_const: false,
                    is_param: false,
                    span: *span,
                });
                collect_block_locals(body, offset, enclosing_class, all_progs, out);
            }
            syntra_syntax::ast::Stmt::TryCatch {
                try_block,
                catch_param,
                catch_type,
                catch_block,
                finally_block,
                ..
            } => {
                if try_block.span.start <= offset && offset <= try_block.span.end {
                    collect_block_locals(try_block, offset, enclosing_class, all_progs, out);
                }
                if let Some(cb) = catch_block {
                    if cb.span.start <= offset && offset <= cb.span.end {
                        if let Some(cp) = catch_param {
                            let cty = catch_type
                                .as_ref()
                                .map_or_else(|| "string".to_string(), |t| t.name.clone());
                            out.push(LocalBinding {
                                name: cp.clone(),
                                type_name: cty,
                                is_array: false,
                                is_const: false,
                                is_param: false,
                                span: cb.span,
                            });
                        }
                        collect_block_locals(cb, offset, enclosing_class, all_progs, out);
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
    all_progs: &[syntra_syntax::ast::Program],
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
                                locals.push(LocalBinding {
                                    name: p.name.clone(),
                                    type_name: p.ty.name.clone(),
                                    is_array: p.ty.is_array,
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
                                locals.push(LocalBinding {
                                    name: p.name.clone(),
                                    type_name: p.ty.name.clone(),
                                    is_array: p.ty.is_array,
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
    all_progs: &[syntra_syntax::ast::Program],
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
    if without_dot.is_empty() {
        return None;
    }

    let bytes = without_dot.as_bytes();
    let mut start = bytes.len();
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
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
        } else if b == b'.' {
            just_saw_dot = true;
            start -= 1;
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
                if prev == b')' || prev == b']' || prev.is_ascii_alphanumeric() || prev == b'_' {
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

    // Split on '.' ONLY at depth 0 outside (), [], and "..."
    let mut raw_segments: Vec<&str> = Vec::new();
    let mut seg_start = 0usize;
    let mut p_depth = 0usize;
    let mut b_depth = 0usize;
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
            '.' if p_depth == 0 && b_depth == 0 => {
                raw_segments.push(&raw_chain[seg_start..idx]);
                seg_start = idx + 1;
            }
            _ => {}
        }
    }
    raw_segments.push(&raw_chain[seg_start..]);

    let mut parts = Vec::new();
    for (idx, raw) in raw_segments.into_iter().enumerate() {
        let seg = raw.trim();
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
        parts.push(ChainSegment {
            name: head_before_call_or_idx.to_string(),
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
) -> Option<(String, bool)> {
    for item in items {
        match item {
            syntra_syntax::ast::Item::Function(f) if f.name == fn_name => {
                if let Some(ref rt) = f.return_type {
                    return Some((rt.name.clone(), rt.is_array));
                }
            }
            syntra_syntax::ast::Item::ExternFunc(ext) if ext.name == fn_name => {
                if let Some(ref rt) = ext.return_type {
                    return Some((rt.name.clone(), rt.is_array));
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

fn find_member_type_in_items(
    items: &[syntra_syntax::ast::Item],
    owner_name: &str,
    member_name: &str,
    next_parent: &mut Option<String>,
) -> Option<(String, bool, bool)> {
    // Returns (type_name, is_array, is_static_access)
    for item in items {
        match item {
            syntra_syntax::ast::Item::Class(cls) if cls.name == owner_name => {
                if let Some(ref ext) = cls.extends {
                    *next_parent = Some(ext.clone());
                }
                for m in &cls.members {
                    match m {
                        syntra_syntax::ast::ClassMember::Field(f) if f.name == member_name => {
                            return Some((f.ty.name.clone(), f.ty.is_array, false));
                        }
                        syntra_syntax::ast::ClassMember::Method(method)
                            if method.func.name == member_name =>
                        {
                            if let Some(ref rt) = method.func.return_type {
                                return Some((rt.name.clone(), rt.is_array, false));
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
                            return Some((rt.name.clone(), rt.is_array, false));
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
                                    return Some((rt.name.clone(), rt.is_array, false));
                                }
                                return None;
                            }
                            syntra_syntax::ast::Item::Class(c) if c.name == member_name => {
                                return Some((c.name.clone(), false, true));
                            }
                            syntra_syntax::ast::Item::Interface(i) if i.name == member_name => {
                                return Some((i.name.clone(), false, true));
                            }
                            syntra_syntax::ast::Item::Namespace(inner)
                                if inner.name == member_name =>
                            {
                                return Some((inner.name.clone(), false, true));
                            }
                            _ => {}
                        }
                    }
                }
                if let Some(res) =
                    find_member_type_in_items(&ns.items, owner_name, member_name, next_parent)
                {
                    return Some(res);
                }
            }
            _ => {}
        }
    }
    // Aliased package resolution (`a.Client` -> `a_Client`, `a.connect()` -> `a_connect` return type)
    let prefixed = format!("{owner_name}_{member_name}");
    for item in items {
        match item {
            syntra_syntax::ast::Item::Class(c) if c.name == prefixed => {
                return Some((c.name.clone(), false, true));
            }
            syntra_syntax::ast::Item::Interface(i) if i.name == prefixed => {
                return Some((i.name.clone(), false, true));
            }
            syntra_syntax::ast::Item::Namespace(ns) if ns.name == prefixed => {
                return Some((ns.name.clone(), false, true));
            }
            syntra_syntax::ast::Item::Function(f) if f.name == prefixed => {
                if let Some(ref rt) = f.return_type {
                    return Some((rt.name.clone(), rt.is_array, false));
                }
                return None;
            }
            _ => {}
        }
    }
    None
}

fn resolve_builtin_member_return(owner: &ResolvedReceiver, member: &str) -> Option<(String, bool)> {
    if owner.is_array {
        return match member {
            "length" | "len" | "push" => Some(("int".to_string(), false)),
            "isEmpty" | "contains" => Some(("bool".to_string(), false)),
            "join" => Some(("string".to_string(), false)),
            "get" | "pop" => Some((owner.type_name.clone(), false)),
            "filter" => Some((owner.type_name.clone(), true)),
            "map" => Some(("any".to_string(), true)),
            _ => None,
        };
    }
    match (owner.type_name.as_str(), member) {
        (
            "string",
            "trim" | "toUpper" | "toUpperCase" | "toLower" | "toLowerCase" | "replace" | "slice"
            | "substring" | "charAt",
        ) => Some(("string".to_string(), false)),
        ("string", "split") => Some(("string".to_string(), true)),
        ("string", "length" | "len" | "byteLength" | "indexOf" | "charCodeAt" | "toInt") => {
            Some(("int".to_string(), false))
        }
        ("string", "isEmpty" | "contains" | "startsWith" | "endsWith") => {
            Some(("bool".to_string(), false))
        }
        ("String", "fromCharCode") => Some(("string".to_string(), false)),
        ("Map", "keys") => Some(("string".to_string(), true)),
        ("Map", "values") => Some(("any".to_string(), true)),
        ("Map", "len" | "size") => Some(("int".to_string(), false)),
        ("Map", "has" | "delete" | "remove") => Some(("bool".to_string(), false)),
        ("File", "readText" | "canonicalPath") => Some(("string".to_string(), false)),
        ("File", "readLines") => Some(("string".to_string(), true)),
        ("File", "readBytes") => Some(("int".to_string(), true)),
        (
            "File",
            "exists" | "isFile" | "isDir" | "delete" | "writeText" | "appendText" | "writeBytes",
        ) => Some(("bool".to_string(), false)),
        ("File", "size" | "modifiedMs") => Some(("int".to_string(), false)),
        ("Dir", "list") => Some(("string".to_string(), true)),
        ("Dir", "exists" | "create" | "remove") => Some(("bool".to_string(), false)),
        ("System", "args") => Some(("string".to_string(), true)),
        ("System", "getEnv" | "arch") => Some(("string".to_string(), false)),
        ("System", "timeMs" | "monotonicMs") => Some(("int".to_string(), false)),
        ("System", "secureRandomBytes") => Some(("int".to_string(), true)),
        ("Json", "stringify") => Some(("string".to_string(), false)),
        ("Json", "parseObject" | "parse") => Some(("Map".to_string(), false)),
        ("Json", "parseArray") => Some(("any".to_string(), true)),
        ("TcpListener", "bind" | "bindTls" | "listen" | "listenTls") => {
            Some(("TcpListener".to_string(), false))
        }
        ("TcpListener", "accept" | "acceptRaw") => Some(("TcpStream".to_string(), false)),
        ("TcpStream", "connect" | "connectTls") => Some(("TcpStream".to_string(), false)),
        ("TcpStream", "read" | "readWsFrame" | "peerAddr" | "localAddr") => {
            Some(("string".to_string(), false))
        }
        ("TcpStream", "readBytes") => Some(("int".to_string(), true)),
        ("Task", "spawn") | ("ThreadPool", "submit") => Some(("Task".to_string(), false)),
        ("Crypto", "sha256" | "sha512" | "hmacSha256" | "hmacSha512") => {
            Some(("string".to_string(), false))
        }
        (
            "Crypto",
            "sha256Bytes" | "sha512Bytes" | "hmacSha256Bytes" | "pbkdf2Sha256" | "hkdfSha256"
            | "aeadEncrypt" | "aeadDecrypt" | "aesGcmEncrypt" | "aesGcmDecrypt" | "ed25519Keypair"
            | "ed25519Sign" | "randomBytes",
        ) => Some(("int".to_string(), true)),
        _ => None,
    }
}

fn resolve_chain_type(
    chain: &[ChainSegment],
    enclosing_class: Option<&str>,
    locals: &[LocalBinding],
    all_progs: &[syntra_syntax::ast::Program],
) -> Option<ResolvedReceiver> {
    let first = chain.first()?;
    let mut current = if first.is_new {
        ResolvedReceiver {
            type_name: first.name.clone(),
            is_array: false,
            is_static_access: false,
            is_this: false,
        }
    } else if first.name == "this" {
        ResolvedReceiver {
            type_name: enclosing_class?.to_string(),
            is_array: false,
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
            is_array: false,
            is_static_access: false,
            is_this: true,
        }
    } else if let Some(local) = locals.iter().rev().find(|b| b.name == first.name) {
        if first.is_call {
            if let Some((_, ret_raw)) = local.type_name.rsplit_once("=>") {
                let ret_clean = ret_raw.trim();
                let is_arr = ret_clean.ends_with("[]");
                let base = ret_clean.trim_end_matches("[]").trim().to_string();
                ResolvedReceiver {
                    type_name: base,
                    is_array: is_arr,
                    is_static_access: false,
                    is_this: false,
                }
            } else {
                ResolvedReceiver {
                    type_name: local.type_name.clone(),
                    is_array: local.is_array,
                    is_static_access: false,
                    is_this: false,
                }
            }
        } else {
            ResolvedReceiver {
                type_name: local.type_name.clone(),
                is_array: local.is_array,
                is_static_access: false,
                is_this: false,
            }
        }
    } else if first.is_call {
        if let Some((ret_ty, ret_arr)) = all_progs
            .iter()
            .find_map(|p| find_function_return_in_items(&p.items, &first.name))
        {
            ResolvedReceiver {
                type_name: ret_ty,
                is_array: ret_arr,
                is_static_access: false,
                is_this: false,
            }
        } else if first.name == "readln" {
            ResolvedReceiver {
                type_name: "string".to_string(),
                is_array: false,
                is_static_access: false,
                is_this: false,
            }
        } else {
            return None;
        }
    } else {
        ResolvedReceiver {
            type_name: first.name.clone(),
            is_array: false,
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
        let mut next: Option<(String, bool, bool)> = None;
        let mut cur_owner = Some(current.type_name.clone());
        let mut visited = std::collections::HashSet::new();
        while let Some(owner_name) = cur_owner {
            if !visited.insert(owner_name.clone()) {
                break;
            }
            let mut next_parent: Option<String> = None;
            for p in all_progs {
                if let Some(found) =
                    find_member_type_in_items(&p.items, &owner_name, &seg.name, &mut next_parent)
                {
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
            if let Some((ty_name, is_arr)) = resolve_builtin_member_return(&current, &seg.name) {
                next = Some((ty_name, is_arr, false));
            }
        }
        let (ty_name, mut is_arr, is_static) = next?;
        if seg.is_indexed && is_arr {
            is_arr = false;
        }
        current = ResolvedReceiver {
            type_name: ty_name,
            is_array: is_arr,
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
    None
}

fn find_member_hover(
    all_progs: &[syntra_syntax::ast::Program],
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
}
