// SPDX-License-Identifier: Apache-2.0
//! Synthetic `Vectorworks` `.vwx` document builders for unit and integration tests.

use crate::container::OUTER_HEADER_LEN;

/// Options for synthesizing a `.vwx` document fixture.
pub(crate) struct VwxFixtureSpec<'a> {
    pub(crate) version_banner: &'a str,
    pub(crate) format_version: u32,
    pub(crate) build: Option<&'a str>,
    pub(crate) compression: u16,
    pub(crate) doc_header_len: u32,
    pub(crate) serial_bytes: &'a [u8],
    pub(crate) body_bytes: &'a [u8],
    pub(crate) declared_file_len_override: Option<u32>,
    pub(crate) doc_len_le_override: Option<u32>,
}

impl Default for VwxFixtureSpec<'_> {
    fn default() -> Self {
        Self {
            version_banner: "VectorWorks 210",
            format_version: 210,
            build: Some("BUILD: 602791"),
            compression: 0,
            doc_header_len: 0x40,
            serial_bytes: b"TEST-SERIAL-00",
            body_bytes: &[],
            declared_file_len_override: None,
            doc_len_le_override: None,
        }
    }
}

/// Builds a synthetic `.vwx` document from `spec`.
pub(crate) fn build_vwx(spec: &VwxFixtureSpec<'_>) -> Vec<u8> {
    let doc_len = usize::try_from(spec.doc_header_len).unwrap();
    let total_len = OUTER_HEADER_LEN + doc_len + spec.body_bytes.len();
    let declared_len = spec
        .declared_file_len_override
        .unwrap_or_else(|| u32::try_from(total_len).unwrap());

    let mut out = vec![0_u8; OUTER_HEADER_LEN + doc_len];
    out[0x00..0x04].copy_from_slice(&spec.doc_header_len.to_be_bytes());
    out[0x04..0x08].copy_from_slice(&0_u32.to_be_bytes());
    out[0x08..0x0c].copy_from_slice(&u32::try_from(OUTER_HEADER_LEN).unwrap().to_be_bytes());
    out[0x0c..0x0e].copy_from_slice(&[0x00, 0x20]);

    let banner = spec.version_banner.as_bytes();
    assert!(banner.len() < 0x12);
    out[0x0e..0x0e + banner.len()].copy_from_slice(banner);

    assert!(spec.serial_bytes.len() <= 0x0e);
    out[0x20..0x20 + spec.serial_bytes.len()].copy_from_slice(spec.serial_bytes);

    out[0x34..0x38].copy_from_slice(&spec.format_version.to_be_bytes());
    out[0x38..0x3a].copy_from_slice(&0x0100_u16.to_be_bytes());
    out[0x3a..0x46].copy_from_slice(b"VectorWorks\0");
    out[0x54..0x58].copy_from_slice(&declared_len.to_be_bytes());

    if let Some(build) = spec.build {
        let bytes = build.as_bytes();
        assert!(bytes.len() < 0x12);
        out[0x62..0x62 + bytes.len()].copy_from_slice(bytes);
    }

    out[0x90..0x92].copy_from_slice(&spec.compression.to_be_bytes());

    if doc_len >= 4 {
        let doc_len_le = spec.doc_len_le_override.unwrap_or(spec.doc_header_len);
        out[OUTER_HEADER_LEN..OUTER_HEADER_LEN + 4].copy_from_slice(&doc_len_le.to_le_bytes());
    }

    out.extend_from_slice(spec.body_bytes);
    out
}

/// Wraps payloads into `u64` LE length-prefixed body records.
pub(crate) fn build_record_stream(payloads: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for payload in payloads {
        let rec_len = u64::try_from(8 + payload.len()).unwrap();
        out.extend_from_slice(&rec_len.to_le_bytes());
        out.extend_from_slice(payload);
    }
    out
}

/// Encodes an uncompressed byte slice as a single literal-only raw `Snappy` block.
pub(crate) fn snappy_block_from_literal(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    push_varint(&mut out, u32::try_from(data.len()).unwrap());
    if !data.is_empty() {
        push_literal(&mut out, data);
    }
    out
}

/// Encodes `pattern` repeated to `total_len` bytes using a `Snappy` literal
/// followed by overlapping copy-1 / copy-2 backreferences.
pub(crate) fn snappy_rle_block(pattern: &[u8], total_len: usize) -> Vec<u8> {
    assert!(!pattern.is_empty());
    assert!(total_len >= pattern.len());
    let mut out = Vec::new();
    push_varint(&mut out, u32::try_from(total_len).unwrap());
    push_literal(&mut out, pattern);
    let mut remaining = total_len - pattern.len();
    let offset = u16::try_from(pattern.len()).unwrap();
    while remaining > 0 {
        let chunk = remaining.min(64);
        let tag = u8::try_from((chunk - 1) << 2).unwrap() | 0x02;
        out.push(tag);
        out.extend_from_slice(&offset.to_le_bytes());
        remaining -= chunk;
    }
    out
}

/// Wraps one or more raw `Snappy` blocks with `u32` LE compressed lengths.
pub(crate) fn frame_snappy_blocks(blocks: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    for block in blocks {
        out.extend_from_slice(&u32::try_from(block.len()).unwrap().to_le_bytes());
        out.extend_from_slice(block);
    }
    out
}

fn push_varint(out: &mut Vec<u8>, mut value: u32) {
    loop {
        let byte = u8::try_from(value & 0x7f).unwrap();
        value >>= 7;
        if value == 0 {
            out.push(byte);
            break;
        }
        out.push(byte | 0x80);
    }
}

fn push_literal(out: &mut Vec<u8>, data: &[u8]) {
    let len_minus_one = data.len() - 1;
    if len_minus_one < 60 {
        out.push(u8::try_from(len_minus_one << 2).unwrap());
    } else if let Ok(byte) = u8::try_from(len_minus_one) {
        out.push(60 << 2);
        out.push(byte);
    } else if let Ok(word) = u16::try_from(len_minus_one) {
        out.push(61 << 2);
        out.extend_from_slice(&word.to_le_bytes());
    } else {
        out.push(63 << 2);
        out.extend_from_slice(&u32::try_from(len_minus_one).unwrap().to_le_bytes());
    }
    out.extend_from_slice(data);
}
