//! # Syntra Mail CLI Subsystem
//!
//! Provides developer tools for inspecting RFC 5322 `.eml` files and testing SMTP relays.

use clap::Subcommand;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::exit;
use std::time::Duration;
use syntra_runtime::tls::TlsTcpStream;

#[derive(Subcommand, Debug, Clone)]
pub enum MailCommand {
    /// Parse and inspect an RFC 5322 MIME .eml message file
    Parse {
        /// Path to the .eml file to inspect
        file: PathBuf,
    },
    /// Verify an SMTP relay using verified TLS (SMTPS on port 465 or STARTTLS)
    Verify {
        /// SMTP relay hostname (e.g. smtp.mailgun.org)
        #[arg(long)]
        host: String,
        /// SMTP TCP port (conventionally 587, 465, or 25)
        #[arg(long, default_value = "587")]
        port: u16,
        /// Optional authentication username
        #[arg(long)]
        user: Option<String>,
        /// Optional authentication password (prefer SYNTRA_SMTP_PASSWORD env var to avoid argv exposure)
        #[arg(long)]
        pass: Option<String>,
        /// Optional custom PEM CA bundle for private relay verification
        #[arg(long)]
        ca_cert: Option<PathBuf>,
    },
}

pub fn handle_mail_command(cmd: MailCommand) {
    match cmd {
        MailCommand::Parse { file } => parse_eml_file(&file),
        MailCommand::Verify {
            host,
            port,
            user,
            pass,
            ca_cert,
        } => {
            let resolved_pass = pass.or_else(|| {
                std::env::var("SYNTRA_SMTP_PASSWORD")
                    .ok()
                    .filter(|v| !v.is_empty())
            });
            if let Err(err) = verify_smtp_relay(
                &host,
                port,
                user.as_deref(),
                resolved_pass.as_deref(),
                ca_cert.as_deref(),
            ) {
                eprintln!("❌ SMTP verification failed: {err}");
                exit(1);
            }
        }
    }
}

fn sanitize_terminal_text(input: &str, allow_newlines: bool) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {
                    let _ = chars.next();
                }
            }
            continue;
        }
        if ch == '\r' {
            continue;
        }
        if ch == '\n' {
            if allow_newlines {
                out.push('\n');
            } else {
                out.push(' ');
            }
            continue;
        }
        if ch == '\t' {
            out.push(' ');
            continue;
        }
        if ch.is_control() {
            continue;
        }
        out.push(ch);
    }
    out
}

fn parse_eml_file(path: &PathBuf) {
    let content = match fs::read_to_string(path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("❌ Error reading '{}': {}", path.display(), e);
            exit(1);
        }
    };

    println!("============================================================");
    println!("✉️  Syntra MIME Email Inspector: {}", path.display());
    println!("============================================================");

    let (headers, body) = match content.find("\r\n\r\n") {
        Some(idx) => (&content[..idx], &content[idx + 4..]),
        None => match content.find("\n\n") {
            Some(idx) => (&content[..idx], &content[idx + 2..]),
            None => (content.as_str(), ""),
        },
    };

    let mut from = "N/A";
    let mut to = "N/A";
    let mut subject = "N/A";
    let mut date = "N/A";
    let mut content_type = "text/plain";
    let mut message_id = "N/A";

    for line in headers.lines() {
        let trimmed = line.trim();
        if let Some(idx) = trimmed.find(':') {
            let key = trimmed[..idx].trim().to_lowercase();
            let val = trimmed[idx + 1..].trim();
            match key.as_str() {
                "from" => from = val,
                "to" => to = val,
                "subject" => subject = val,
                "date" => date = val,
                "content-type" => content_type = val,
                "message-id" => message_id = val,
                _ => {}
            }
        }
    }

    println!("  From:         {}", sanitize_terminal_text(from, false));
    println!("  To:           {}", sanitize_terminal_text(to, false));
    println!("  Subject:      {}", sanitize_terminal_text(subject, false));
    println!("  Date:         {}", sanitize_terminal_text(date, false));
    println!(
        "  Message-ID:   {}",
        sanitize_terminal_text(message_id, false)
    );
    println!(
        "  Content-Type: {}",
        sanitize_terminal_text(content_type, false)
    );
    println!("  Payload Size: {} bytes", body.len());

    let has_attachments = content_type.to_lowercase().contains("multipart/mixed");
    if has_attachments {
        println!("  Attachments:  Detected multipart/mixed attachments container");
    }

    println!("\n--- Message Body Preview (first 250 chars) ---");
    let preview: String = sanitize_terminal_text(body, true)
        .chars()
        .take(250)
        .collect();
    println!("{}", preview.trim());
    if body.len() > 250 {
        println!("... [truncated]");
    }
    println!("============================================================");
}

const MAX_SMTP_LINE_BYTES: u64 = 65_536;

fn read_smtp_reply<R: Read>(reader: &mut BufReader<R>) -> Result<(u16, String), String> {
    let mut full = String::new();
    let mut expected_code: Option<u16> = None;
    for _ in 0..128 {
        let mut line = String::new();
        let n = reader
            .by_ref()
            .take(MAX_SMTP_LINE_BYTES + 1)
            .read_line(&mut line)
            .map_err(|e| format!("failed to read SMTP reply: {e}"))?;
        if n == 0 {
            return Err("SMTP server closed connection unexpectedly".to_string());
        }
        if (n as u64) > MAX_SMTP_LINE_BYTES {
            return Err(format!(
                "SMTP response line exceeded maximum length ({MAX_SMTP_LINE_BYTES} bytes)"
            ));
        }
        if !line.ends_with('\n') {
            return Err("SMTP server closed connection mid-line".to_string());
        }
        let line_no_eol = line.trim_end_matches(['\r', '\n']);
        if line_no_eol.len() < 3 || !line_no_eol.as_bytes()[..3].iter().all(u8::is_ascii_digit) {
            return Err(format!("malformed SMTP response line: {}", line.trim()));
        }
        let sep = line_no_eol.as_bytes().get(3).copied();
        if !matches!(sep, None | Some(b' ') | Some(b'-')) {
            return Err(format!(
                "malformed SMTP reply separator in line: {}",
                line.trim()
            ));
        }
        let code: u16 = line_no_eol[..3]
            .parse()
            .map_err(|_| "invalid SMTP status code".to_string())?;
        if let Some(prev) = expected_code {
            if prev != code {
                return Err(format!(
                    "inconsistent SMTP multiline status codes: {prev} vs {code}"
                ));
            }
        } else {
            expected_code = Some(code);
        }
        full.push_str(&line);
        if sep != Some(b'-') {
            return Ok((code, full));
        }
    }
    Err("SMTP multiline response exceeded line limit".to_string())
}

fn ehlo_advertises_auth_plain(ehlo_caps: &str) -> bool {
    ehlo_caps.lines().any(|raw| {
        let line = raw.trim_end_matches('\r');
        let bytes = line.as_bytes();
        if bytes.len() < 4 || &bytes[0..3] != b"250" || !matches!(bytes[3], b'-' | b' ') {
            return false;
        }
        let rest = line[4..].trim();
        let mut parts = rest.split_whitespace();
        let Some(first) = parts.next() else {
            return false;
        };
        if first.eq_ignore_ascii_case("AUTH") {
            return parts.any(|mech| mech.eq_ignore_ascii_case("PLAIN"));
        }
        if let Some(after_eq) = first
            .strip_prefix("AUTH=")
            .or_else(|| first.strip_prefix("auth="))
        {
            return after_eq.eq_ignore_ascii_case("PLAIN")
                || parts.any(|mech| mech.eq_ignore_ascii_case("PLAIN"));
        }
        false
    })
}

fn zeroize_bytes(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        unsafe {
            std::ptr::write_volatile(b, 0);
        }
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

fn ehlo_advertises_starttls(ehlo_caps: &str) -> bool {
    ehlo_caps.lines().any(|raw| {
        let line = raw.trim_end_matches('\r');
        let bytes = line.as_bytes();
        if bytes.len() < 4 || &bytes[0..3] != b"250" || !matches!(bytes[3], b'-' | b' ') {
            return false;
        }
        let capability = line[4..].trim();
        capability.eq_ignore_ascii_case("STARTTLS")
    })
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

pub fn verify_smtp_relay(
    host: &str,
    port: u16,
    user: Option<&str>,
    pass: Option<&str>,
    ca_cert: Option<&Path>,
) -> Result<(), String> {
    if host.trim().is_empty()
        || host.contains('\r')
        || host.contains('\n')
        || user.is_some_and(|u| u.contains('\r') || u.contains('\n') || u.contains('\0'))
        || pass.is_some_and(|p| p.contains('\r') || p.contains('\n') || p.contains('\0'))
    {
        return Err("invalid SMTP hostname or credential characters".to_string());
    }
    if user.is_some() != pass.is_some() {
        return Err("both --user and --pass must be supplied together for SMTP AUTH".to_string());
    }

    let addrs: Vec<_> = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("failed to resolve '{host}:{port}': {e}"))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("no addresses resolved for '{host}:{port}'"));
    }

    let mut plain_conn = None;
    let mut last_err = None;
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, Duration::from_secs(10)) {
            Ok(s) => {
                let _ = s.set_read_timeout(Some(Duration::from_secs(15)));
                let _ = s.set_write_timeout(Some(Duration::from_secs(15)));
                let _ = s.set_nodelay(true);
                plain_conn = Some(s);
                break;
            }
            Err(e) => last_err = Some(e),
        }
    }
    let tcp = plain_conn.ok_or_else(|| {
        format!(
            "failed to connect to SMTP relay '{host}:{port}': {}",
            last_err
                .map(|e| e.to_string())
                .unwrap_or_else(|| "unknown error".to_string())
        )
    })?;

    verify_smtp_relay_with_transport(tcp, host, port, user, pass, |sock| {
        TlsTcpStream::upgrade(sock, host, ca_cert)
    })
}

pub fn verify_smtp_relay_with_transport<S, F>(
    transport: S,
    host: &str,
    port: u16,
    user: Option<&str>,
    pass: Option<&str>,
    upgrade_tls: F,
) -> Result<(), String>
where
    S: Read + Write,
    F: FnOnce(S) -> Result<TlsTcpStream, String>,
{
    if host.trim().is_empty()
        || host.contains('\r')
        || host.contains('\n')
        || user.is_some_and(|u| u.contains('\r') || u.contains('\n') || u.contains('\0'))
        || pass.is_some_and(|p| p.contains('\r') || p.contains('\n') || p.contains('\0'))
    {
        return Err("invalid SMTP hostname or credential characters".to_string());
    }
    if user.is_some() != pass.is_some() {
        return Err("both --user and --pass must be supplied together for SMTP AUTH".to_string());
    }

    let tls_stream = if port == 465 {
        upgrade_tls(transport)?
    } else {
        let mut reader = BufReader::new(transport);
        let (greet_code, greet_msg) = read_smtp_reply(&mut reader)?;
        if greet_code != 220 {
            return Err(format!(
                "expected SMTP 220 greeting, received {greet_code}: {}",
                greet_msg.trim()
            ));
        }
        {
            let sock = reader.get_mut();
            sock.write_all(b"EHLO syntra.local\r\n")
                .map_err(|e| format!("failed to send EHLO: {e}"))?;
            sock.flush()
                .map_err(|e| format!("failed to flush EHLO: {e}"))?;
        }
        let (ehlo_code, ehlo_caps) = read_smtp_reply(&mut reader)?;
        if ehlo_code != 250 {
            return Err(format!(
                "SMTP EHLO rejected with {ehlo_code}: {}",
                ehlo_caps.trim()
            ));
        }
        let supports_starttls = ehlo_advertises_starttls(&ehlo_caps);
        if !supports_starttls {
            return Err(
                "SMTP relay does not advertise STARTTLS; refusing unencrypted credential transmission"
                    .to_string(),
            );
        }
        {
            let sock = reader.get_mut();
            sock.write_all(b"STARTTLS\r\n")
                .map_err(|e| format!("failed to send STARTTLS: {e}"))?;
            sock.flush()
                .map_err(|e| format!("failed to flush STARTTLS: {e}"))?;
        }
        let (stls_code, stls_msg) = read_smtp_reply(&mut reader)?;
        if stls_code != 220 {
            return Err(format!(
                "SMTP STARTTLS rejected with {stls_code}: {}",
                stls_msg.trim()
            ));
        }
        if !reader.buffer().is_empty() {
            return Err(
                "SMTP relay sent unexpected pipelined plaintext bytes after 220 Ready to start TLS; aborting STARTTLS upgrade"
                    .to_string(),
            );
        }
        let upgraded_sock = reader.into_inner();
        upgrade_tls(upgraded_sock)?
    };

    // Perform post-TLS greeting/EHLO and optional AUTH PLAIN using one persistent BufReader
    // so buffered TLS bytes are never discarded between replies.
    let mut tls_reader = BufReader::new(tls_stream);
    if port == 465 {
        let (greet_code, greet_msg) = read_smtp_reply(&mut tls_reader)?;
        if greet_code != 220 {
            return Err(format!(
                "expected SMTPS 220 greeting, received {greet_code}: {}",
                greet_msg.trim()
            ));
        }
    }
    tls_reader
        .get_mut()
        .write_all(b"EHLO syntra.local\r\n")
        .map_err(|e| format!("failed to send post-TLS EHLO: {e}"))?;
    tls_reader
        .get_mut()
        .flush()
        .map_err(|e| format!("failed to flush post-TLS EHLO: {e}"))?;
    let (ehlo_code, ehlo_msg) = read_smtp_reply(&mut tls_reader)?;
    if ehlo_code != 250 {
        return Err(format!(
            "post-TLS EHLO rejected with {ehlo_code}: {}",
            ehlo_msg.trim()
        ));
    }

    if let (Some(u), Some(p)) = (user, pass) {
        if !ehlo_advertises_auth_plain(&ehlo_msg) {
            return Err(
                "SMTP server did not advertise AUTH PLAIN after TLS negotiation; refusing to transmit credentials"
                    .to_string(),
            );
        }
        let mut raw_auth = Vec::with_capacity(u.len() + p.len() + 2);
        raw_auth.push(0);
        raw_auth.extend_from_slice(u.as_bytes());
        raw_auth.push(0);
        raw_auth.extend_from_slice(p.as_bytes());
        let mut encoded = base64_encode(&raw_auth);
        zeroize_bytes(&mut raw_auth);
        let mut auth_cmd = format!("AUTH PLAIN {encoded}\r\n");
        zeroize_bytes(unsafe { encoded.as_bytes_mut() });
        let write_res = tls_reader
            .get_mut()
            .write_all(auth_cmd.as_bytes())
            .and_then(|_| tls_reader.get_mut().flush());
        zeroize_bytes(unsafe { auth_cmd.as_bytes_mut() });
        write_res.map_err(|e| format!("failed to send SMTP AUTH PLAIN: {e}"))?;
        let (auth_code, auth_msg) = read_smtp_reply(&mut tls_reader)?;
        if auth_code != 235 {
            return Err(format!(
                "SMTP authentication rejected ({auth_code}): {}",
                auth_msg.trim()
            ));
        }
    }

    let _ = tls_reader.get_mut().write_all(b"QUIT\r\n");
    let _ = tls_reader.get_mut().flush();
    println!("✅ Verified TLS SMTP connection to {host}:{port}");
    Ok(())
}
