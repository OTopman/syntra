//! RFC 6455 WebSocket Implementation
//! Includes pure-Rust SHA-1, Base64 encoding, RFC 6455 Handshake computation,
//! client-to-server XOR unmasking, and server-to-client frame formatting.
#![allow(clippy::needless_range_loop, clippy::type_complexity)]

use std::io::{Read, Write};

const MAX_WEBSOCKET_MESSAGE_SIZE: usize = 16 * 1024 * 1024;

/// RFC 6455 Magic GUID for WebSocket Handshake (Section 4.2.2)
pub const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// Compute pure-Rust RFC 3174 SHA-1 hash of `data`.
pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x67452301;
    let mut h1: u32 = 0xEFCDAB89;
    let mut h2: u32 = 0x98BADCFE;
    let mut h3: u32 = 0x10325476;
    let mut h4: u32 = 0xC3D2E1F0;

    let bit_len = (data.len() as u64) * 8;

    // Pre-processing (padding)
    let mut msg = Vec::with_capacity(data.len() + 72);
    msg.extend_from_slice(data);
    msg.push(0x80);

    while (msg.len() % 64) != 56 {
        msg.push(0x00);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    // Process each 512-bit (64-byte) chunk
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            let offset = i * 4;
            w[i] = u32::from_be_bytes([
                chunk[offset],
                chunk[offset + 1],
                chunk[offset + 2],
                chunk[offset + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let mut a = h0;
        let mut b = h1;
        let mut c = h2;
        let mut d = h3;
        let mut e = h4;

        for i in 0..80 {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDCu32),
                _ => (b ^ c ^ d, 0xCA62C1D6u32),
            };

            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(w[i]);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut result = [0u8; 20];
    result[0..4].copy_from_slice(&h0.to_be_bytes());
    result[4..8].copy_from_slice(&h1.to_be_bytes());
    result[8..12].copy_from_slice(&h2.to_be_bytes());
    result[12..16].copy_from_slice(&h3.to_be_bytes());
    result[16..20].copy_from_slice(&h4.to_be_bytes());
    result
}

/// Standard Base64 encoder (RFC 4648).
pub fn base64_encode(data: &[u8]) -> String {
    const CHARSET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(data.len().div_ceil(3) * 4);

    let mut i = 0;
    while i < data.len() {
        let b0 = data[i] as usize;
        let b1 = if i + 1 < data.len() {
            data[i + 1] as usize
        } else {
            0
        };
        let b2 = if i + 2 < data.len() {
            data[i + 2] as usize
        } else {
            0
        };

        output.push(CHARSET[(b0 >> 2) & 0x3F] as char);
        output.push(CHARSET[((b0 & 0x03) << 4) | ((b1 >> 4) & 0x0F)] as char);

        if i + 1 < data.len() {
            output.push(CHARSET[((b1 & 0x0F) << 2) | ((b2 >> 6) & 0x03)] as char);
        } else {
            output.push('=');
        }

        if i + 2 < data.len() {
            output.push(CHARSET[b2 & 0x3F] as char);
        } else {
            output.push('=');
        }

        i += 3;
    }

    output
}

/// Compute standard RFC 6455 `Sec-WebSocket-Accept` header from client's `Sec-WebSocket-Key`.
pub fn compute_websocket_accept(client_key: &str) -> String {
    let mut combined = String::with_capacity(client_key.trim().len() + WS_GUID.len());
    combined.push_str(client_key.trim());
    combined.push_str(WS_GUID);
    let hash = sha1(combined.as_bytes());
    base64_encode(&hash)
}

/// Opcode definitions for RFC 6455
pub mod opcodes {
    pub const CONTINUATION: u8 = 0x0;
    pub const TEXT: u8 = 0x1;
    pub const BINARY: u8 = 0x2;
    pub const CLOSE: u8 = 0x8;
    pub const PING: u8 = 0x9;
    pub const PONG: u8 = 0xA;
}

/// Read a single RFC 6455 WebSocket frame from a stream, decoding client XOR masking,
/// handling Ping/Pong heartbeats transparently, and returning the unmasked text payload.
pub fn read_websocket_frame<R: Read + Write>(stream: &mut R) -> std::io::Result<Option<String>> {
    let mut fragmented_text: Option<Vec<u8>> = None;
    loop {
        let mut header = [0u8; 2];
        match stream.read(&mut header[..1]) {
            Ok(0) => return Ok(None),
            Ok(_) => stream.read_exact(&mut header[1..])?,
            Err(e) => return Err(e),
        }

        let fin = (header[0] & 0x80) != 0;
        if header[0] & 0x70 != 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "WebSocket RSV bits require an unnegotiated extension",
            ));
        }
        let opcode = header[0] & 0x0F;
        let masked = (header[1] & 0x80) != 0;
        if !masked {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "incoming client WebSocket frames must be masked",
            ));
        }
        let mut payload_len = (header[1] & 0x7F) as u64;

        if payload_len == 126 {
            let mut ext = [0u8; 2];
            stream.read_exact(&mut ext)?;
            payload_len = u16::from_be_bytes(ext) as u64;
            if payload_len < 126 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "non-canonical WebSocket payload length",
                ));
            }
        } else if payload_len == 127 {
            let mut ext = [0u8; 8];
            stream.read_exact(&mut ext)?;
            payload_len = u64::from_be_bytes(ext);
            if payload_len & (1 << 63) != 0 || payload_len < 65_536 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "invalid or non-canonical 64-bit WebSocket payload length",
                ));
            }
        }

        let is_control = opcode & 0x08 != 0;
        if is_control && (!fin || payload_len > 125) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "WebSocket control frames must be final and at most 125 bytes",
            ));
        }
        if !matches!(
            opcode,
            opcodes::CONTINUATION
                | opcodes::TEXT
                | opcodes::BINARY
                | opcodes::CLOSE
                | opcodes::PING
                | opcodes::PONG
        ) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "unknown WebSocket opcode",
            ));
        }
        if payload_len > MAX_WEBSOCKET_MESSAGE_SIZE as u64 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "WebSocket frame exceeds the configured size limit",
            ));
        }
        let payload_len = usize::try_from(payload_len).map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "WebSocket frame length does not fit this platform",
            )
        })?;

        let mut mask = [0u8; 4];
        stream.read_exact(&mut mask)?;

        let mut payload = Vec::new();
        payload.try_reserve_exact(payload_len).map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::OutOfMemory,
                "unable to allocate WebSocket frame",
            )
        })?;
        payload.resize(payload_len, 0);
        stream.read_exact(&mut payload)?;

        // Client-to-server frames are always masked (RFC 6455 §5.1).
        for (i, byte) in payload.iter_mut().enumerate() {
            *byte ^= mask[i % 4];
        }

        match opcode {
            opcodes::PING => {
                // Control-frame size was validated above, so the short length form is valid.
                let pong_header = [0x8A, payload.len() as u8];
                stream.write_all(&pong_header)?;
                if !payload.is_empty() {
                    stream.write_all(&payload)?;
                }
                stream.flush()?;
                // Loop to read next data frame
                continue;
            }
            opcodes::PONG => {
                // Ignore Pong response and read next frame
                continue;
            }
            opcodes::CLOSE => {
                if payload.len() == 1 {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "WebSocket close payload cannot contain a single byte",
                    ));
                }
                if payload.len() >= 2 {
                    let status = u16::from_be_bytes([payload[0], payload[1]]);
                    if !valid_websocket_close_status(status) {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            "WebSocket close frame has an invalid status code",
                        ));
                    }
                    if std::str::from_utf8(&payload[2..]).is_err() {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            "WebSocket close reason is not valid UTF-8",
                        ));
                    }
                }
                let mut close_reply = Vec::with_capacity(payload.len() + 2);
                close_reply.extend_from_slice(&[0x88, payload.len() as u8]);
                close_reply.extend_from_slice(&payload);
                stream.write_all(&close_reply)?;
                stream.flush()?;
                return Ok(None);
            }
            opcodes::TEXT => {
                if fragmented_text.is_some() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "new WebSocket data frame arrived before fragmented message completed",
                    ));
                }
                if fin {
                    return String::from_utf8(payload).map(Some).map_err(|_| {
                        std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            "WebSocket text message is not valid UTF-8",
                        )
                    });
                }
                fragmented_text = Some(payload);
            }
            opcodes::CONTINUATION => {
                let Some(message) = fragmented_text.as_mut() else {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "WebSocket continuation frame has no initial data frame",
                    ));
                };
                let combined_len = message.len().checked_add(payload.len()).ok_or_else(|| {
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "fragmented WebSocket message length overflow",
                    )
                })?;
                if combined_len > MAX_WEBSOCKET_MESSAGE_SIZE {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "fragmented WebSocket message exceeds the configured size limit",
                    ));
                }
                message.try_reserve(payload.len()).map_err(|_| {
                    std::io::Error::new(
                        std::io::ErrorKind::OutOfMemory,
                        "unable to grow fragmented WebSocket message",
                    )
                })?;
                message.extend_from_slice(&payload);
                if fin {
                    return String::from_utf8(fragmented_text.take().unwrap())
                        .map(Some)
                        .map_err(|_| {
                            std::io::Error::new(
                                std::io::ErrorKind::InvalidData,
                                "WebSocket text message is not valid UTF-8",
                            )
                        });
                }
            }
            opcodes::BINARY => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "binary WebSocket messages are not supported by the text API",
                ));
            }
            _ => {
                unreachable!("opcodes were validated before payload read");
            }
        }
    }
}

fn valid_websocket_close_status(status: u16) -> bool {
    (1000..=1014).contains(&status) && !matches!(status, 1004..=1006)
        || (3000..=4999).contains(&status)
}

/// Write an RFC 6455 WebSocket Text frame to a stream (unmasked as required for server-to-client).
pub fn write_websocket_frame<W: Write>(stream: &mut W, text: &str) -> std::io::Result<usize> {
    let payload = text.as_bytes();
    let len = payload.len();
    if len > MAX_WEBSOCKET_MESSAGE_SIZE {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "WebSocket message exceeds the configured size limit",
        ));
    }

    let mut header = Vec::with_capacity(10);
    // FIN = 1, Opcode = 0x1 (Text)
    header.push(0x81);

    if len < 126 {
        // Mask bit is 0, payload len
        header.push(len as u8);
    } else if len <= 0xFFFF {
        header.push(126);
        header.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        header.push(127);
        header.extend_from_slice(&(len as u64).to_be_bytes());
    }

    stream.write_all(&header)?;
    stream.write_all(payload)?;
    stream.flush()?;
    Ok(header.len() + len)
}

/// Write an RFC 6455 WebSocket Text frame with client XOR masking (required for client-to-server per RFC 6455 §5.1).
pub fn write_websocket_client_frame<W: Write>(
    stream: &mut W,
    text: &str,
) -> std::io::Result<usize> {
    let payload = text.as_bytes();
    let len = payload.len();
    if len > MAX_WEBSOCKET_MESSAGE_SIZE {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "WebSocket message exceeds the configured size limit",
        ));
    }

    let mut header = Vec::with_capacity(14);
    // FIN = 1, Opcode = 0x1 (Text)
    header.push(0x81);

    // Client MUST set MASK bit (0x80)
    if len < 126 {
        header.push(0x80 | (len as u8));
    } else if len <= 0xFFFF {
        header.push(0x80 | 126);
        header.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        header.push(0x80 | 127);
        header.extend_from_slice(&(len as u64).to_be_bytes());
    }

    // RFC 6455 requires an unpredictable, fresh masking key for every client frame.
    let mut mask = [0u8; 4];
    fill_websocket_mask(&mut mask)?;
    header.extend_from_slice(&mask);

    stream.write_all(&header)?;
    let mut offset = 0usize;
    let mut masked_chunk = [0u8; 8192];
    while offset < len {
        let chunk_len = (len - offset).min(masked_chunk.len());
        for i in 0..chunk_len {
            masked_chunk[i] = payload[offset + i] ^ mask[(offset + i) % 4];
        }
        stream.write_all(&masked_chunk[..chunk_len])?;
        offset += chunk_len;
    }
    stream.flush()?;
    Ok(header.len() + len)
}

#[cfg(unix)]
fn fill_websocket_mask(mask: &mut [u8; 4]) -> std::io::Result<()> {
    let mut random = std::fs::File::open("/dev/urandom")?;
    random.read_exact(mask)
}

#[cfg(windows)]
fn fill_websocket_mask(mask: &mut [u8; 4]) -> std::io::Result<()> {
    use std::ffi::c_void;

    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptGenRandom(algorithm: *mut c_void, buffer: *mut u8, length: u32, flags: u32)
            -> i32;
    }

    // BCRYPT_USE_SYSTEM_PREFERRED_RNG
    let status = unsafe { BCryptGenRandom(std::ptr::null_mut(), mask.as_mut_ptr(), 4, 0x00000002) };
    if status >= 0 {
        Ok(())
    } else {
        Err(std::io::Error::new(
            std::io::ErrorKind::Other,
            format!("system random generator failed with NTSTATUS {status:#x}"),
        ))
    }
}

#[cfg(not(any(unix, windows)))]
fn fill_websocket_mask(_mask: &mut [u8; 4]) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "secure WebSocket masking is unsupported on this platform",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Read};

    struct DuplexFrameStream {
        input: Cursor<Vec<u8>>,
        output: Vec<u8>,
    }

    impl Read for DuplexFrameStream {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            self.input.read(buffer)
        }
    }

    impl Write for DuplexFrameStream {
        fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
            self.output.extend_from_slice(buffer);
            Ok(buffer.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn masked_frame(fin: bool, opcode: u8, payload: &[u8]) -> Vec<u8> {
        assert!(payload.len() < 126);
        let mask = [0x11, 0x22, 0x33, 0x44];
        let mut frame = vec![
            if fin { 0x80 | opcode } else { opcode },
            0x80 | payload.len() as u8,
        ];
        frame.extend_from_slice(&mask);
        frame.extend(
            payload
                .iter()
                .enumerate()
                .map(|(index, byte)| byte ^ mask[index % mask.len()]),
        );
        frame
    }

    #[test]
    fn test_rfc6455_handshake_vector() {
        // Standard RFC 6455 Section 1.3 / 4.2.2 test vector
        let client_key = "dGhlIHNhbXBsZSBub25jZQ==";
        let accept = compute_websocket_accept(client_key);
        assert_eq!(accept, "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    #[test]
    fn test_sha1_known_hashes() {
        let hash = sha1(b"abc");
        let hex = hash.iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(hex, "a9993e364706816aba3e25717850c26c9cd0d89d");
    }

    #[test]
    fn test_base64_encode() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foob"), "Zm9vYg==");
        assert_eq!(base64_encode(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn test_client_xor_unmasking() {
        // Standard RFC 6455 masked text frame example:
        // Text: "Hello"
        // Mask: 0x37 0xfa 0x21 0x3d
        // Masked: 0x7f 0x9f 0x4d 0x51 0x58
        let mut frame_data = vec![
            0x81, // FIN=1, Opcode=0x1
            0x85, // Mask=1, Len=5
            0x37, 0xfa, 0x21, 0x3d, // Masking key
            0x7f, 0x9f, 0x4d, 0x51, 0x58, // Masked "Hello"
        ];
        let mut cursor = Cursor::new(&mut frame_data);
        let decoded = read_websocket_frame(&mut cursor).unwrap();
        assert_eq!(decoded, Some("Hello".to_string()));
    }

    #[test]
    fn test_fragmented_text_with_interleaved_ping_is_reassembled_and_ponged() {
        let mut input = masked_frame(false, opcodes::TEXT, b"Hel");
        input.extend(masked_frame(true, opcodes::PING, b"p"));
        input.extend(masked_frame(true, opcodes::CONTINUATION, b"lo"));
        let mut stream = DuplexFrameStream {
            input: Cursor::new(input),
            output: Vec::new(),
        };

        assert_eq!(
            read_websocket_frame(&mut stream).unwrap(),
            Some("Hello".to_string())
        );
        assert_eq!(stream.output, vec![0x8A, 1, b'p']);
    }

    #[test]
    fn test_rejects_invalid_text_binary_and_unmasked_frames() {
        let mut invalid_utf8 = Cursor::new(masked_frame(true, opcodes::TEXT, &[0xFF]));
        assert_eq!(
            read_websocket_frame(&mut invalid_utf8).unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );

        let mut binary = Cursor::new(masked_frame(true, opcodes::BINARY, b"data"));
        assert!(read_websocket_frame(&mut binary)
            .unwrap_err()
            .to_string()
            .contains("binary WebSocket messages are not supported"));

        let mut unmasked = Cursor::new(vec![0x81, 0x01, b'x']);
        assert!(read_websocket_frame(&mut unmasked)
            .unwrap_err()
            .to_string()
            .contains("must be masked"));
    }

    #[test]
    fn test_rejects_invalid_fragment_and_control_frame_sequences() {
        let mut continuation = Cursor::new(masked_frame(true, opcodes::CONTINUATION, b"x"));
        assert!(read_websocket_frame(&mut continuation)
            .unwrap_err()
            .to_string()
            .contains("no initial data frame"));

        let mut nonfinal_ping = Cursor::new(masked_frame(false, opcodes::PING, b"x"));
        assert!(read_websocket_frame(&mut nonfinal_ping)
            .unwrap_err()
            .to_string()
            .contains("control frames"));

        let mut interrupted = masked_frame(false, opcodes::TEXT, b"part");
        interrupted.extend(masked_frame(true, opcodes::TEXT, b"new"));
        let mut interrupted = Cursor::new(interrupted);
        assert!(read_websocket_frame(&mut interrupted)
            .unwrap_err()
            .to_string()
            .contains("before fragmented message completed"));
    }

    #[test]
    fn test_rejects_oversized_websocket_length_before_payload_read() {
        let mut frame = vec![0x81, 0xFF]; // final text frame, masked, 64-bit length
        frame.extend_from_slice(&((MAX_WEBSOCKET_MESSAGE_SIZE as u64) + 1).to_be_bytes());

        // Deliberately omit the mask and payload. The size cap must reject from
        // the header before attempting either a large allocation or another read.
        let mut cursor = Cursor::new(frame);
        let error = read_websocket_frame(&mut cursor).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert!(error.to_string().contains("size limit"));
        assert_eq!(cursor.position(), 10);
    }

    #[test]
    fn test_rejects_invalid_websocket_lengths_before_mask_or_payload() {
        for length in [1u64 << 63, u64::MAX] {
            let mut frame = vec![0x81, 0xFF];
            frame.extend_from_slice(&length.to_be_bytes());
            let mut cursor = Cursor::new(frame);
            let error = read_websocket_frame(&mut cursor).unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
            assert_eq!(cursor.position(), 10);
        }

        // A control frame cannot use an extended payload length above 125 bytes.
        // The mask and payload are intentionally absent to verify early rejection.
        let mut frame = vec![0x89, 0xFE, 0x00, 0x7E];
        let mut cursor = Cursor::new(&mut frame);
        let error = read_websocket_frame(&mut cursor).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert!(error.to_string().contains("control frames"));
        assert_eq!(cursor.position(), 4);
    }

    #[test]
    fn test_accepts_configured_websocket_limit_before_reading_mask() {
        let mut frame = vec![0x81, 0xFF];
        frame.extend_from_slice(&(MAX_WEBSOCKET_MESSAGE_SIZE as u64).to_be_bytes());

        // The declared size is within the configured cap. With no mask available,
        // the reader must stop at the mask read without attempting the payload allocation.
        let mut cursor = Cursor::new(frame);
        let error = read_websocket_frame(&mut cursor).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::UnexpectedEof);
        assert_eq!(cursor.position(), 10);
    }

    #[test]
    fn test_server_unmasked_frame_write() {
        let mut buffer = Vec::new();
        write_websocket_frame(&mut buffer, "Hello").unwrap();

        // Server frame MUST be unmasked:
        // Byte 0: 0x81 (FIN=1, Text)
        // Byte 1: 0x05 (Mask=0, Len=5)
        // Payload: "Hello"
        assert_eq!(buffer, vec![0x81, 0x05, b'H', b'e', b'l', b'l', b'o']);
    }

    #[test]
    fn test_client_masked_frame_write_and_read() {
        let mut buffer = Vec::new();
        write_websocket_client_frame(&mut buffer, "Hello, Syntra!").unwrap();

        // Byte 0: 0x81
        assert_eq!(buffer[0], 0x81);
        // Byte 1: Mask bit (0x80) set
        assert_eq!(buffer[1] & 0x80, 0x80);

        // Read and unmask using read_websocket_frame
        let mut cursor = Cursor::new(&mut buffer);
        let decoded = read_websocket_frame(&mut cursor).unwrap();
        assert_eq!(decoded, Some("Hello, Syntra!".to_string()));
    }
}
