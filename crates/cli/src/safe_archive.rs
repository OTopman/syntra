//! Verified, dependency-free RFC 1952 Gzip + RFC 1951 Deflate + POSIX/USTAR/PAX/GNU Tar extractor.
//!
//! Security properties:
//! - Operates strictly on an in-memory byte slice that has already passed SHA-256 and Ed25519 verification
//!   (zero TOCTOU between verification and extraction).
//! - Unconditionally rejects symlinks (`'2'`), hardlinks (`'1'`), device nodes (`'3'`, `'4'`), FIFOs (`'6'`),
//!   GNU longlink (`'K'`), PAX `linkpath` overrides, and any unrecognized tar entry type BEFORE touching disk.
//! - Rejects absolute paths, Windows drive prefixes, backslashes, `..` traversal, NUL/control bytes,
//!   leading `-`, and conflicting file/directory collisions.
//! - Enforces strict uncompressed size (128 MiB) and entry count (20,000) budgets to neutralize zip/tar bombs.
//! - Strips setuid/setgid/sticky/world-writable bits on extraction (`0o644` or `0o755` for files, `0o755` for dirs).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

pub const MAX_ARCHIVE_UNCOMPRESSED_BYTES: usize = 128 * 1024 * 1024;
pub const MAX_ARCHIVE_ENTRIES: usize = 20_000;
const MAX_META_HEADER_BYTES: usize = 1024 * 1024;

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    buf: u64,
    bits: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            buf: 0,
            bits: 0,
        }
    }

    fn ensure_bits(&mut self, n: u32) -> Result<(), String> {
        while self.bits < n {
            if self.pos >= self.data.len() {
                return Err("Unexpected EOF in DEFLATE stream".to_string());
            }
            self.buf |= u64::from(self.data[self.pos]) << self.bits;
            self.pos += 1;
            self.bits += 8;
        }
        Ok(())
    }

    fn read_bits(&mut self, n: u32) -> Result<u32, String> {
        if n == 0 {
            return Ok(0);
        }
        self.ensure_bits(n)?;
        let val = (self.buf & ((1u64 << n) - 1)) as u32;
        self.buf >>= n;
        self.bits -= n;
        Ok(val)
    }

    fn align_to_byte(&mut self) {
        let discard = self.bits & 7;
        self.buf >>= discard;
        self.bits -= discard;
    }

    fn read_aligned_u16(&mut self) -> Result<u16, String> {
        self.align_to_byte();
        let lo = self.read_bits(8)? as u16;
        let hi = self.read_bits(8)? as u16;
        Ok(lo | (hi << 8))
    }

    fn read_aligned_bytes(&mut self, len: usize, out: &mut Vec<u8>) -> Result<(), String> {
        self.align_to_byte();
        // Drain any whole bytes already sitting in the bit buffer first.
        let mut remaining = len;
        while remaining > 0 && self.bits >= 8 {
            out.push((self.buf & 0xFF) as u8);
            self.buf >>= 8;
            self.bits -= 8;
            remaining -= 1;
        }
        if self.pos + remaining > self.data.len() {
            return Err("Unexpected EOF in uncompressed DEFLATE block".to_string());
        }
        out.extend_from_slice(&self.data[self.pos..self.pos + remaining]);
        self.pos += remaining;
        Ok(())
    }

    fn byte_position_after_align(&mut self) -> usize {
        self.align_to_byte();
        let buffered_bytes = (self.bits / 8) as usize;
        self.pos.saturating_sub(buffered_bytes)
    }
}

struct HuffmanTree {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl HuffmanTree {
    fn from_lengths(lengths: &[u8], allow_single_or_empty: bool) -> Result<Self, String> {
        let mut counts = [0u16; 16];
        for &len in lengths {
            if len > 15 {
                return Err(format!("Invalid Huffman code length {len}"));
            }
            if len > 0 {
                counts[len as usize] += 1;
            }
        }

        let mut left: i32 = 1;
        let mut total_symbols: usize = 0;
        for &c in &counts[1..=15] {
            total_symbols += c as usize;
            left = (left << 1) - i32::from(c);
            if left < 0 {
                return Err("Over-subscribed Huffman tree in DEFLATE stream".to_string());
            }
        }
        if total_symbols == 0 {
            if allow_single_or_empty {
                return Ok(Self {
                    counts,
                    symbols: Vec::new(),
                });
            }
            return Err("Empty Huffman tree in DEFLATE stream".to_string());
        }
        if left > 0 && !(allow_single_or_empty && total_symbols == 1) {
            return Err("Incomplete Huffman tree in DEFLATE stream".to_string());
        }

        let mut offsets = [0usize; 16];
        let mut acc = 0usize;
        for bits in 1..=15 {
            offsets[bits] = acc;
            acc += counts[bits] as usize;
        }

        let mut symbols = vec![0u16; total_symbols];
        for (sym, &len) in lengths.iter().enumerate() {
            if len > 0 {
                let idx = offsets[len as usize];
                symbols[idx] = sym as u16;
                offsets[len as usize] += 1;
            }
        }

        Ok(Self { counts, symbols })
    }

    fn decode(&self, reader: &mut BitReader<'_>) -> Result<u16, String> {
        if self.symbols.is_empty() {
            return Err("Attempted to decode from empty Huffman tree".to_string());
        }
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: usize = 0;
        for len in 1..=15 {
            code |= reader.read_bits(1)? as i32;
            let count = i32::from(self.counts[len]);
            if code - count < first {
                return Ok(self.symbols[index + (code - first) as usize]);
            }
            index += count as usize;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err("Invalid Huffman code in DEFLATE stream".to_string())
    }
}

fn fixed_huffman_trees() -> Result<(HuffmanTree, HuffmanTree), String> {
    let mut lit_lengths = [0u8; 288];
    lit_lengths[..=143].fill(8);
    lit_lengths[144..=255].fill(9);
    lit_lengths[256..=279].fill(7);
    lit_lengths[280..=287].fill(8);
    let dist_lengths = [5u8; 32];
    Ok((
        HuffmanTree::from_lengths(&lit_lengths, false)?,
        HuffmanTree::from_lengths(&dist_lengths, false)?,
    ))
}

fn dynamic_huffman_trees(reader: &mut BitReader<'_>) -> Result<(HuffmanTree, HuffmanTree), String> {
    const CL_ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    let hlit = reader.read_bits(5)? as usize + 257;
    let hdist = reader.read_bits(5)? as usize + 1;
    let hclen = reader.read_bits(4)? as usize + 4;
    if hlit > 286 || hdist > 30 {
        return Err(format!(
            "Invalid dynamic Huffman header counts (hlit={hlit}, hdist={hdist})"
        ));
    }

    let mut cl_lengths = [0u8; 19];
    for i in 0..hclen {
        cl_lengths[CL_ORDER[i]] = reader.read_bits(3)? as u8;
    }
    let cl_tree = HuffmanTree::from_lengths(&cl_lengths, true)?;

    let total = hlit + hdist;
    let mut lengths = Vec::with_capacity(total);
    while lengths.len() < total {
        let sym = cl_tree.decode(reader)?;
        match sym {
            0..=15 => lengths.push(sym as u8),
            16 => {
                let prev = *lengths.last().ok_or_else(|| {
                    "DEFLATE repeat-previous code (16) with no preceding length".to_string()
                })?;
                let repeat = reader.read_bits(2)? as usize + 3;
                if lengths.len() + repeat > total {
                    return Err("DEFLATE code length repeat overflow".to_string());
                }
                lengths.resize(lengths.len() + repeat, prev);
            }
            17 => {
                let repeat = reader.read_bits(3)? as usize + 3;
                if lengths.len() + repeat > total {
                    return Err("DEFLATE zero-length repeat (17) overflow".to_string());
                }
                lengths.resize(lengths.len() + repeat, 0);
            }
            18 => {
                let repeat = reader.read_bits(7)? as usize + 11;
                if lengths.len() + repeat > total {
                    return Err("DEFLATE zero-length repeat (18) overflow".to_string());
                }
                lengths.resize(lengths.len() + repeat, 0);
            }
            _ => return Err(format!("Invalid code-length symbol {sym}")),
        }
    }

    if lengths[256] == 0 {
        return Err("DEFLATE literal tree missing end-of-block symbol (256)".to_string());
    }

    let lit_tree = HuffmanTree::from_lengths(&lengths[..hlit], false)?;
    let dist_tree = HuffmanTree::from_lengths(&lengths[hlit..], true)?;
    Ok((lit_tree, dist_tree))
}

fn inflate_deflate(
    input: &[u8],
    out: &mut Vec<u8>,
    max_output_bytes: usize,
) -> Result<usize, String> {
    const LEN_BASE: [usize; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    const LEN_EXTRA: [u32; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    const DIST_BASE: [usize; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    const DIST_EXTRA: [u32; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        13, 13,
    ];

    let member_start = out.len();
    let mut reader = BitReader::new(input);
    loop {
        let bfinal = reader.read_bits(1)?;
        let btype = reader.read_bits(2)?;
        match btype {
            0 => {
                let len = reader.read_aligned_u16()?;
                let nlen = reader.read_aligned_u16()?;
                if len != !nlen {
                    return Err("Corrupted uncompressed DEFLATE block length check".to_string());
                }
                let len_usize = usize::from(len);
                if out.len().saturating_add(len_usize) > max_output_bytes {
                    return Err(format!(
                        "Package archive exceeds maximum uncompressed budget ({max_output_bytes} bytes)"
                    ));
                }
                reader.read_aligned_bytes(len_usize, out)?;
            }
            1 | 2 => {
                let (lit_tree, dist_tree) = if btype == 1 {
                    fixed_huffman_trees()?
                } else {
                    dynamic_huffman_trees(&mut reader)?
                };
                loop {
                    let sym = lit_tree.decode(&mut reader)?;
                    if sym < 256 {
                        if out.len() >= max_output_bytes {
                            return Err(format!(
                                "Package archive exceeds maximum uncompressed budget ({max_output_bytes} bytes)"
                            ));
                        }
                        out.push(sym as u8);
                    } else if sym == 256 {
                        break;
                    } else if sym <= 285 {
                        let len_idx = (sym - 257) as usize;
                        let length =
                            LEN_BASE[len_idx] + reader.read_bits(LEN_EXTRA[len_idx])? as usize;
                        let dist_sym = dist_tree.decode(&mut reader)? as usize;
                        if dist_sym >= 30 {
                            return Err(format!("Invalid DEFLATE distance symbol {dist_sym}"));
                        }
                        let dist =
                            DIST_BASE[dist_sym] + reader.read_bits(DIST_EXTRA[dist_sym])? as usize;
                        if dist == 0 || dist > out.len().saturating_sub(member_start) {
                            return Err(
                                "DEFLATE back-reference distance exceeds output buffer".to_string()
                            );
                        }
                        if out.len().saturating_add(length) > max_output_bytes {
                            return Err(format!(
                                "Package archive exceeds maximum uncompressed budget ({max_output_bytes} bytes)"
                            ));
                        }
                        let start = out.len() - dist;
                        for i in 0..length {
                            let b = out[start + i];
                            out.push(b);
                        }
                    } else {
                        return Err(format!("Invalid DEFLATE literal/length symbol {sym}"));
                    }
                }
            }
            _ => return Err(format!("Invalid DEFLATE block type {btype}")),
        }
        if bfinal == 1 {
            break;
        }
    }
    Ok(reader.byte_position_after_align())
}

/// Decompresses an RFC 1952 gzip byte buffer (supporting multi-member streams) with strict
/// CRC-32, ISIZE, and uncompressed size budget enforcement.
pub fn gunzip_verified(gzip_bytes: &[u8], max_output_bytes: usize) -> Result<Vec<u8>, String> {
    if gzip_bytes.len() < 18 {
        return Err(
            "Invalid gzip archive: input shorter than minimum 18-byte gzip stream".to_string(),
        );
    }
    let mut out = Vec::new();
    let mut pos = 0usize;
    let mut member_count = 0usize;

    while pos < gzip_bytes.len() {
        if pos + 10 > gzip_bytes.len() {
            return Err("Truncated gzip member header".to_string());
        }
        if gzip_bytes[pos] != 0x1F || gzip_bytes[pos + 1] != 0x8B {
            return Err("Invalid gzip magic header".to_string());
        }
        if gzip_bytes[pos + 2] != 8 {
            return Err(format!(
                "Unsupported gzip compression method {}",
                gzip_bytes[pos + 2]
            ));
        }
        let flg = gzip_bytes[pos + 3];
        if (flg & 0xE0) != 0 {
            return Err("Invalid gzip reserved flag bits set".to_string());
        }
        pos += 10;

        // FEXTRA
        if (flg & 0x04) != 0 {
            if pos + 2 > gzip_bytes.len() {
                return Err("Truncated gzip FEXTRA length".to_string());
            }
            let xlen = u16::from_le_bytes([gzip_bytes[pos], gzip_bytes[pos + 1]]) as usize;
            pos += 2;
            if pos + xlen > gzip_bytes.len() {
                return Err("Truncated gzip FEXTRA payload".to_string());
            }
            pos += xlen;
        }
        // FNAME
        if (flg & 0x08) != 0 {
            while pos < gzip_bytes.len() && gzip_bytes[pos] != 0 {
                pos += 1;
            }
            if pos >= gzip_bytes.len() {
                return Err("Unterminated gzip FNAME field".to_string());
            }
            pos += 1;
        }
        // FCOMMENT
        if (flg & 0x10) != 0 {
            while pos < gzip_bytes.len() && gzip_bytes[pos] != 0 {
                pos += 1;
            }
            if pos >= gzip_bytes.len() {
                return Err("Unterminated gzip FCOMMENT field".to_string());
            }
            pos += 1;
        }
        // FHCRC
        if (flg & 0x02) != 0 {
            if pos + 2 > gzip_bytes.len() {
                return Err("Truncated gzip FHCRC field".to_string());
            }
            pos += 2;
        }

        let member_start = out.len();
        let consumed = inflate_deflate(&gzip_bytes[pos..], &mut out, max_output_bytes)?;
        pos += consumed;
        if pos + 8 > gzip_bytes.len() {
            return Err("Truncated gzip trailer".to_string());
        }
        let expected_crc = u32::from_le_bytes([
            gzip_bytes[pos],
            gzip_bytes[pos + 1],
            gzip_bytes[pos + 2],
            gzip_bytes[pos + 3],
        ]);
        let expected_isize = u32::from_le_bytes([
            gzip_bytes[pos + 4],
            gzip_bytes[pos + 5],
            gzip_bytes[pos + 6],
            gzip_bytes[pos + 7],
        ]);
        pos += 8;

        let member_slice = &out[member_start..];
        let actual_crc = crc32_ieee(member_slice);
        if actual_crc != expected_crc {
            return Err(format!(
                "Gzip CRC-32 mismatch: expected {expected_crc:#010x}, got {actual_crc:#010x}"
            ));
        }
        let actual_isize = (member_slice.len() & 0xFFFF_FFFF) as u32;
        if actual_isize != expected_isize {
            return Err(format!(
                "Gzip ISIZE mismatch: expected {expected_isize}, got {actual_isize}"
            ));
        }
        member_count += 1;
    }

    if member_count == 0 {
        return Err("Empty gzip archive".to_string());
    }
    Ok(out)
}

fn parse_tar_number(field: &[u8]) -> Result<u64, String> {
    if field.is_empty() {
        return Ok(0);
    }
    // GNU base-256 extension (positive integers have MSB 0x80 set).
    if (field[0] & 0x80) != 0 {
        if field[0] == 0xFF {
            return Err("Negative tar numeric field rejected".to_string());
        }
        let mut val: u64 = u64::from(field[0] & 0x7F);
        for &b in &field[1..] {
            val = val
                .checked_mul(256)
                .ok_or_else(|| "Tar numeric field overflow".to_string())?
                | u64::from(b);
        }
        return Ok(val);
    }
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    let s = std::str::from_utf8(&field[..end])
        .map_err(|_| "Non-UTF8 tar octal field".to_string())?
        .trim();
    if s.is_empty() {
        return Ok(0);
    }
    u64::from_str_radix(s, 8).map_err(|_| format!("Invalid octal tar numeric field '{s}'"))
}

fn verify_tar_header_checksum(header: &[u8; 512]) -> Result<(), String> {
    let expected = parse_tar_number(&header[148..156])?;
    let mut unsigned_sum: u64 = 0;
    let mut signed_sum: i64 = 0;
    for (i, &b) in header.iter().enumerate() {
        let v = if (148..156).contains(&i) { b' ' } else { b };
        unsigned_sum += u64::from(v);
        signed_sum += i64::from(v as i8);
    }
    if expected == unsigned_sum || (signed_sum >= 0 && expected == signed_sum as u64) {
        Ok(())
    } else {
        Err(format!(
            "Invalid tar header checksum (expected {expected}, computed {unsigned_sum})"
        ))
    }
}

fn read_cstr(field: &[u8]) -> Result<&str, String> {
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    std::str::from_utf8(&field[..end])
        .map_err(|_| "Package archive contains non-UTF8 path metadata".to_string())
}

fn parse_pax_records(data: &[u8], out: &mut HashMap<String, String>) -> Result<(), String> {
    let mut pos = 0usize;
    while pos < data.len() {
        let space = data[pos..]
            .iter()
            .position(|&b| b == b' ')
            .ok_or_else(|| "Malformed PAX header record (missing length delimiter)".to_string())?;
        let len_str = std::str::from_utf8(&data[pos..pos + space])
            .map_err(|_| "Malformed PAX header length".to_string())?;
        let rec_len: usize = len_str
            .parse()
            .map_err(|_| format!("Invalid PAX record length '{len_str}'"))?;
        if rec_len < space + 2 || pos + rec_len > data.len() {
            return Err("PAX record length out of bounds".to_string());
        }
        let body = &data[pos + space + 1..pos + rec_len];
        let body = body.strip_suffix(b"\n").unwrap_or(body);
        if let Some(eq) = body.iter().position(|&b| b == b'=') {
            let key = std::str::from_utf8(&body[..eq])
                .map_err(|_| "Non-UTF8 PAX header key".to_string())?;
            if key == "linkpath" {
                return Err("PAX 'linkpath' entry rejected inside package archive".to_string());
            }
            if matches!(key, "path" | "size") {
                let val = std::str::from_utf8(&body[eq + 1..])
                    .map_err(|_| format!("Non-UTF8 PAX header value for '{key}'"))?;
                out.insert(key.to_string(), val.to_string());
            }
        }
        pos += rec_len;
    }
    Ok(())
}

fn validate_and_normalize_entry_path(raw: &str, is_dir: bool) -> Result<Option<PathBuf>, String> {
    let trimmed = raw.trim_end_matches('/');
    if trimmed.is_empty() || trimmed == "." {
        if is_dir {
            return Ok(None);
        }
        return Err(format!(
            "Empty file path entry '{raw}' rejected in package archive"
        ));
    }
    if raw.starts_with('/')
        || raw.starts_with('\\')
        || raw.contains('\\')
        || raw.contains('\0')
        || raw.bytes().any(|b| b < 0x20 || b == 0x7F)
    {
        return Err(format!(
            "Unsafe path entry '{raw}' rejected inside package archive"
        ));
    }
    if trimmed.contains(':') {
        return Err(format!(
            "Colon/drive/ADS path entry '{raw}' rejected inside package archive"
        ));
    }

    fn is_windows_reserved_stem(seg: &str) -> bool {
        let stem = seg.split('.').next().unwrap_or(seg);
        matches!(
            stem.to_ascii_uppercase().as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        )
    }

    let mut normalized = PathBuf::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(seg) => {
                let seg_str = seg
                    .to_str()
                    .ok_or_else(|| "Non-UTF8 path segment in package archive".to_string())?;
                if seg_str.is_empty()
                    || (seg_str.starts_with('-') && normalized.as_os_str().is_empty())
                    || seg_str.ends_with('.')
                    || seg_str.ends_with(' ')
                    || is_windows_reserved_stem(seg_str)
                {
                    return Err(format!(
                        "Unsafe path segment '{seg_str}' rejected inside package archive"
                    ));
                }
                normalized.push(seg_str);
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!(
                    "Path traversal component rejected inside package archive: '{raw}'"
                ));
            }
        }
    }
    if normalized.as_os_str().is_empty() {
        if is_dir {
            return Ok(None);
        }
        return Err(format!(
            "Unsafe empty path entry '{raw}' rejected in package archive"
        ));
    }
    Ok(Some(normalized))
}

#[derive(Debug)]
enum VerifiedTarEntry<'a> {
    Dir(PathBuf),
    File {
        rel_path: PathBuf,
        data: &'a [u8],
        executable: bool,
    },
}

fn parse_and_validate_tar<'a>(
    tar_bytes: &'a [u8],
    max_uncompressed_bytes: usize,
) -> Result<Vec<VerifiedTarEntry<'a>>, String> {
    let mut entries = Vec::new();
    let mut seen_files: HashSet<String> = HashSet::new();
    let mut seen_dirs: HashSet<String> = HashSet::new();
    let mut global_pax: HashMap<String, String> = HashMap::new();
    let mut next_pax: HashMap<String, String> = HashMap::new();
    let mut next_gnu_longname: Option<String> = None;

    let path_ci_key =
        |p: &Path| -> String { p.to_string_lossy().replace('\\', "/").to_ascii_lowercase() };

    let mut offset = 0usize;
    let mut total_file_bytes = 0usize;

    while offset + 512 <= tar_bytes.len() {
        let header: &[u8; 512] = tar_bytes[offset..offset + 512]
            .try_into()
            .map_err(|_| "Internal tar header slice error".to_string())?;
        if header.iter().all(|&b| b == 0) {
            break;
        }
        verify_tar_header_checksum(header)?;

        let typeflag = header[156];
        let mut size = parse_tar_number(&header[124..136])?;
        let is_meta_header = matches!(typeflag, b'x' | b'g' | b'L' | b'K');
        if !is_meta_header {
            if let Some(pax_size) = next_pax.get("size").or_else(|| global_pax.get("size")) {
                size = pax_size
                    .parse::<u64>()
                    .map_err(|_| format!("Invalid PAX size '{pax_size}'"))?;
            }
        }
        let size_usize = usize::try_from(size)
            .map_err(|_| "Tar entry size exceeds platform address space".to_string())?;
        let data_start = offset + 512;
        let data_end = data_start
            .checked_add(size_usize)
            .ok_or_else(|| "Tar entry size overflow".to_string())?;
        if data_end > tar_bytes.len() {
            return Err("Truncated tar entry payload".to_string());
        }
        let payload = &tar_bytes[data_start..data_end];
        let padded_blocks = size_usize.div_ceil(512);
        offset = data_start
            .checked_add(padded_blocks.saturating_mul(512))
            .ok_or_else(|| "Tar block offset overflow".to_string())?;

        match typeflag {
            b'x' => {
                if size_usize > MAX_META_HEADER_BYTES {
                    return Err("PAX extended header exceeds safety limit".to_string());
                }
                parse_pax_records(payload, &mut next_pax)?;
                continue;
            }
            b'g' => {
                if size_usize > MAX_META_HEADER_BYTES {
                    return Err("Global PAX header exceeds safety limit".to_string());
                }
                parse_pax_records(payload, &mut global_pax)?;
                continue;
            }
            b'L' => {
                if size_usize > MAX_META_HEADER_BYTES {
                    return Err("GNU LongName header exceeds safety limit".to_string());
                }
                let s = read_cstr(payload)?;
                next_gnu_longname = Some(s.to_string());
                continue;
            }
            b'1' => {
                return Err("Hardlink entry rejected inside package archive".to_string());
            }
            b'2' => {
                return Err("Symlink entry rejected inside package archive".to_string());
            }
            b'3' | b'4' | b'6' => {
                return Err(format!(
                    "Special device/FIFO entry (type '{}') rejected inside package archive",
                    typeflag as char
                ));
            }
            b'K' => {
                return Err("GNU LongLink entry rejected inside package archive".to_string());
            }
            0 | b'0' | b'5' => {}
            other => {
                return Err(format!(
                    "Unsupported tar entry type '{other:#04x}' rejected inside package archive"
                ));
            }
        }

        // Resolve full path with precedence: PAX path > GNU LongName > USTAR prefix/name.
        let raw_path = if let Some(p) = next_pax.remove("path") {
            p
        } else if let Some(p) = next_gnu_longname.take() {
            p
        } else {
            let name = read_cstr(&header[0..100])?;
            let prefix = read_cstr(&header[345..500])?;
            if prefix.is_empty() {
                name.to_string()
            } else {
                format!("{prefix}/{name}")
            }
        };
        next_pax.clear();

        let is_dir = typeflag == b'5' || raw_path.ends_with('/');
        let Some(rel_path) = validate_and_normalize_entry_path(&raw_path, is_dir)? else {
            continue;
        };

        if entries.len() >= MAX_ARCHIVE_ENTRIES {
            return Err(format!(
                "Package archive exceeds maximum entry count ({MAX_ARCHIVE_ENTRIES})"
            ));
        }

        // Check every ancestor prefix is not already a regular file, and record all implicit
        // ancestor directories so a later regular file cannot collide with an implicit parent dir.
        for ancestor in rel_path.ancestors().skip(1) {
            if !ancestor.as_os_str().is_empty() {
                let anc_key = path_ci_key(ancestor);
                if seen_files.contains(&anc_key) {
                    return Err(format!(
                        "Conflicting path in package archive: '{}' collides with file '{}'",
                        rel_path.display(),
                        ancestor.display()
                    ));
                }
                seen_dirs.insert(anc_key);
            }
        }

        let rel_key = path_ci_key(&rel_path);
        if is_dir {
            if seen_files.contains(&rel_key) {
                return Err(format!(
                    "Conflicting directory/file path in package archive: '{}'",
                    rel_path.display()
                ));
            }
            if seen_dirs.insert(rel_key) {
                entries.push(VerifiedTarEntry::Dir(rel_path));
            }
        } else {
            if seen_dirs.contains(&rel_key) || !seen_files.insert(rel_key) {
                return Err(format!(
                    "Duplicate or conflicting file path in package archive: '{}'",
                    rel_path.display()
                ));
            }
            total_file_bytes = total_file_bytes.saturating_add(payload.len());
            if total_file_bytes > max_uncompressed_bytes {
                return Err(format!(
                    "Package archive exceeds maximum extracted size ({max_uncompressed_bytes} bytes)"
                ));
            }
            let mode = parse_tar_number(&header[100..108])?;
            let executable = (mode & 0o111) != 0;
            entries.push(VerifiedTarEntry::File {
                rel_path,
                data: payload,
                executable,
            });
        }
    }

    Ok(entries)
}

fn ensure_safe_directory_chain(root: &Path, rel_dir: &Path) -> Result<(), String> {
    let mut cur = root.to_path_buf();
    for comp in rel_dir.components() {
        let Component::Normal(seg) = comp else {
            return Err(format!(
                "Invalid directory component in '{}'",
                rel_dir.display()
            ));
        };
        cur.push(seg);
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(format!(
                        "Refusing to traverse non-directory or symlink '{}'",
                        cur.display()
                    ));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&cur)
                    .map_err(|e| format!("Failed to create directory '{}': {e}", cur.display()))?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&cur, fs::Permissions::from_mode(0o755)).map_err(|e| {
                        format!(
                            "Failed to set permissions on directory '{}': {e}",
                            cur.display()
                        )
                    })?;
                }
            }
            Err(err) => {
                return Err(format!(
                    "Failed to inspect directory '{}': {err}",
                    cur.display()
                ));
            }
        }
    }
    Ok(())
}

/// Validates and extracts a verified `.tar.gz` / `.synpkg` byte slice directly into `dest_dir`
/// without invoking external `tar` or re-reading the archive path from disk, enforcing `MAX_ARCHIVE_UNCOMPRESSED_BYTES`.
pub fn extract_verified_targz_bytes(
    archive_bytes: &[u8],
    dest_dir: &Path,
) -> Result<usize, String> {
    extract_verified_targz_bytes_with_limit(archive_bytes, dest_dir, MAX_ARCHIVE_UNCOMPRESSED_BYTES)
}

/// Validates and extracts a verified `.tar.gz` byte slice directly into `dest_dir`
/// up to an explicit `max_uncompressed_bytes` budget.
pub fn extract_verified_targz_bytes_with_limit(
    archive_bytes: &[u8],
    dest_dir: &Path,
    max_uncompressed_bytes: usize,
) -> Result<usize, String> {
    let tar_bytes = gunzip_verified(archive_bytes, max_uncompressed_bytes)?;
    let entries = parse_and_validate_tar(&tar_bytes, max_uncompressed_bytes)?;

    let root_meta = fs::symlink_metadata(dest_dir).map_err(|e| {
        format!(
            "Extraction target '{}' is unavailable: {e}",
            dest_dir.display()
        )
    })?;
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return Err(format!(
            "Refusing to extract into symlink or non-directory '{}'",
            dest_dir.display()
        ));
    }

    let mut extracted_files = 0usize;
    for entry in entries {
        match entry {
            VerifiedTarEntry::Dir(rel_path) => {
                ensure_safe_directory_chain(dest_dir, &rel_path)?;
            }
            VerifiedTarEntry::File {
                rel_path,
                data,
                executable,
            } => {
                if let Some(parent) = rel_path.parent() {
                    if !parent.as_os_str().is_empty() {
                        ensure_safe_directory_chain(dest_dir, parent)?;
                    }
                }
                let target_path = dest_dir.join(&rel_path);
                let mut opts = fs::OpenOptions::new();
                opts.write(true).create_new(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    opts.mode(if executable { 0o755 } else { 0o644 });
                }
                let mut file = opts.open(&target_path).map_err(|e| {
                    format!(
                        "Failed to create extracted file '{}': {e}",
                        target_path.display()
                    )
                })?;
                file.write_all(data).map_err(|e| {
                    format!(
                        "Failed to write extracted file '{}': {e}",
                        target_path.display()
                    )
                })?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let mode = if executable { 0o755 } else { 0o644 };
                    file.set_permissions(fs::Permissions::from_mode(mode))
                        .map_err(|e| {
                            format!(
                                "Failed to set permissions on extracted file '{}': {e}",
                                target_path.display()
                            )
                        })?;
                }
                #[cfg(not(unix))]
                {
                    let _ = executable;
                }
                drop(file);
                extracted_files += 1;
            }
        }
    }

    Ok(extracted_files)
}

/// Validates a `.tar.gz` / `.synpkg` byte slice without writing anything to disk.
pub fn validate_targz_bytes(archive_bytes: &[u8]) -> Result<usize, String> {
    let tar_bytes = gunzip_verified(archive_bytes, MAX_ARCHIVE_UNCOMPRESSED_BYTES)?;
    let entries = parse_and_validate_tar(&tar_bytes, MAX_ARCHIVE_UNCOMPRESSED_BYTES)?;
    Ok(entries.len())
}
