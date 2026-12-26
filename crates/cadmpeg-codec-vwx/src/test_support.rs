// SPDX-License-Identifier: Apache-2.0
//! Synthetic `Vectorworks` `.vwx` document builders for unit and integration tests.

use crate::container::{LEGACY_OUTER_HEADER_LEN, OUTER_HEADER_LEN};
use crate::records::{kind, RecordHeaderLayout};

/// Options for synthesizing a `.vwx` document fixture.
pub(crate) struct VwxFixtureSpec<'a> {
    pub(crate) version_banner: &'a str,
    pub(crate) format_version: u32,
    pub(crate) body_flags: u16,
    pub(crate) build: Option<&'a str>,
    pub(crate) compression: u16,
    pub(crate) doc_header_len: u32,
    pub(crate) doc_header_override: Option<&'a [u8]>,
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
            body_flags: 0x0100,
            build: Some("BUILD: 602791"),
            compression: 0,
            doc_header_len: 0x40,
            doc_header_override: None,
            serial_bytes: b"TEST-SERIAL-00",
            body_bytes: &[],
            declared_file_len_override: None,
            doc_len_le_override: None,
        }
    }
}

/// Builds a synthetic 148-byte-header `.vwx` document from `spec`.
pub(crate) fn build_vwx(spec: &VwxFixtureSpec<'_>) -> Vec<u8> {
    let doc_len = spec.doc_header_override.map_or_else(
        || usize::try_from(spec.doc_header_len).unwrap(),
        <[u8]>::len,
    );
    let doc_len_u32 = u32::try_from(doc_len).unwrap();
    let total_len = OUTER_HEADER_LEN + doc_len + spec.body_bytes.len();
    let declared_len = spec
        .declared_file_len_override
        .unwrap_or_else(|| u32::try_from(total_len).unwrap());

    let mut out = vec![0_u8; OUTER_HEADER_LEN];
    out[0x00..0x04].copy_from_slice(&doc_len_u32.to_be_bytes());
    out[0x04..0x08].copy_from_slice(&0_u32.to_be_bytes());
    out[0x08..0x0c].copy_from_slice(&u32::try_from(OUTER_HEADER_LEN).unwrap().to_be_bytes());
    out[0x0c..0x0e].copy_from_slice(&[0x00, 0x20]);

    let banner = spec.version_banner.as_bytes();
    assert!(banner.len() < 0x12);
    out[0x0e..0x0e + banner.len()].copy_from_slice(banner);

    assert!(spec.serial_bytes.len() <= 0x0e);
    out[0x20..0x20 + spec.serial_bytes.len()].copy_from_slice(spec.serial_bytes);

    out[0x34..0x38].copy_from_slice(&spec.format_version.to_be_bytes());
    out[0x38..0x3a].copy_from_slice(&spec.body_flags.to_be_bytes());
    out[0x3a..0x46].copy_from_slice(b"VectorWorks\0");
    out[0x54..0x58].copy_from_slice(&declared_len.to_be_bytes());

    if let Some(build) = spec.build {
        let bytes = build.as_bytes();
        assert!(bytes.len() < 0x12);
        out[0x62..0x62 + bytes.len()].copy_from_slice(bytes);
    }

    out[0x90..0x92].copy_from_slice(&spec.compression.to_be_bytes());

    if let Some(doc_override) = spec.doc_header_override {
        out.extend_from_slice(doc_override);
        if doc_len >= 4 {
            let doc_len_le = spec.doc_len_le_override.unwrap_or(doc_len_u32);
            out[OUTER_HEADER_LEN..OUTER_HEADER_LEN + 4].copy_from_slice(&doc_len_le.to_le_bytes());
        }
    } else {
        out.resize(OUTER_HEADER_LEN + doc_len, 0);
        if doc_len >= 4 {
            let doc_len_le = spec.doc_len_le_override.unwrap_or(doc_len_u32);
            out[OUTER_HEADER_LEN..OUTER_HEADER_LEN + 4].copy_from_slice(&doc_len_le.to_le_bytes());
        }
    }

    out.extend_from_slice(spec.body_bytes);
    out
}

/// Builds a synthetic legacy 84-byte-header `.vwx` document.
pub(crate) fn build_vwx_legacy84(
    banner: &str,
    format_version: u32,
    doc_header_len: u32,
    body_bytes: &[u8],
) -> Vec<u8> {
    let doc_len = usize::try_from(doc_header_len).unwrap();
    let mut out = vec![0_u8; LEGACY_OUTER_HEADER_LEN + doc_len];
    out[0x00..0x04].copy_from_slice(&doc_header_len.to_be_bytes());
    out[0x04..0x08].copy_from_slice(&0_u32.to_be_bytes());
    out[0x08..0x0c].copy_from_slice(
        &u32::try_from(LEGACY_OUTER_HEADER_LEN)
            .unwrap()
            .to_be_bytes(),
    );
    out[0x0c..0x0e].copy_from_slice(&[0x00, 0x20]);
    let banner_bytes = banner.as_bytes();
    assert!(banner_bytes.len() < 0x12);
    out[0x0e..0x0e + banner_bytes.len()].copy_from_slice(banner_bytes);
    out[0x34..0x38].copy_from_slice(&format_version.to_be_bytes());
    out[0x38..0x3a].copy_from_slice(&0x0100_u16.to_be_bytes());
    out[0x3a..0x46].copy_from_slice(b"VectorWorks\0");
    out.extend_from_slice(body_bytes);
    out
}

/// Builds a single body record framed with a `u32` (V146) or `u64` LE total length prefix.
pub(crate) fn build_record(
    layout: RecordHeaderLayout,
    rec_type: u8,
    ref_num: u32,
    class_num: u32,
    parent_addr: u64,
    uuid: [u8; 16],
    payload: &[u8],
) -> Vec<u8> {
    let hdr_len = layout.header_len();
    let total_len = hdr_len + payload.len();
    let mut out = vec![0_u8; hdr_len];
    if layout.is_u32_framed() {
        out[0x00..0x04].copy_from_slice(&u32::try_from(total_len).unwrap().to_le_bytes());
        out[0x04..0x08].copy_from_slice(&0x0579_2ca4_u32.to_le_bytes());
        out[0x0d] = rec_type;
        out[0x0e..0x12].copy_from_slice(&ref_num.to_le_bytes());
        out[0x13] = 0x40;
        out[0x14..0x18].copy_from_slice(&class_num.to_le_bytes());
        out[0x1a..0x1e].copy_from_slice(&u32::try_from(parent_addr).unwrap().to_le_bytes());
        out[0x1e..0x20].copy_from_slice(&0x0011_u16.to_le_bytes());
    } else {
        out[0x00..0x08].copy_from_slice(&u64::try_from(total_len).unwrap().to_le_bytes());
        out[0x08..0x10].copy_from_slice(&0x0579_2ca4_u64.to_le_bytes());
        out[0x19] = rec_type;
        out[0x1a..0x1e].copy_from_slice(&ref_num.to_le_bytes());
        out[0x1f] = 0x40;
        out[0x20..0x24].copy_from_slice(&class_num.to_le_bytes());
        out[0x26..0x2e].copy_from_slice(&parent_addr.to_le_bytes());
        out[0x2e..0x30].copy_from_slice(&0x0011_u16.to_le_bytes());
        if layout.has_uuid() {
            out[0x38..0x48].copy_from_slice(&uuid);
        }
    }
    out.extend_from_slice(payload);
    out
}

/// Builds a synthetic document header of length `0x9c0`, `0x9dc`, or `0x9e0`.
pub(crate) fn build_doc_header(
    doc_len: usize,
    shift: isize,
    units_per_inch: f64,
    name: &str,
    mark: &str,
    angle_raw: u16,
    origin_mm: [f64; 2],
) -> Vec<u8> {
    let mut out = vec![0_u8; doc_len];
    out[0..4].copy_from_slice(&u32::try_from(doc_len).unwrap().to_le_bytes());
    let off = |base: usize| base.checked_add_signed(shift).unwrap();
    out[off(0x116)..off(0x118)].copy_from_slice(&angle_raw.to_le_bytes());
    out[off(0x118)..off(0x120)].copy_from_slice(&units_per_inch.to_le_bytes());
    write_utf16_fixed(&mut out, off(0x132), name);
    write_utf16_fixed(&mut out, off(0x15c), mark);
    let sec = 0x5c6_usize;
    out[off(0x118 + sec)..off(0x120 + sec)].copy_from_slice(&25.4_f64.to_le_bytes());
    write_utf16_fixed(&mut out, off(0x132 + sec), "Millimeters");
    write_utf16_fixed(&mut out, off(0x15c + sec), "mm");
    out[off(0x882)..off(0x88a)].copy_from_slice(&origin_mm[1].to_le_bytes());
    out[off(0x88a)..off(0x892)].copy_from_slice(&origin_mm[0].to_le_bytes());
    out
}

fn write_utf16_fixed(buf: &mut [u8], start: usize, text: &str) {
    let mut at = start;
    for unit in text.encode_utf16() {
        buf[at..at + 2].copy_from_slice(&unit.to_le_bytes());
        at += 2;
    }
}

fn encode_utf16_bytes(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

/// Builds a reference table record (type 33) matching `format_version`.
pub(crate) fn build_ref_table(
    layout: RecordHeaderLayout,
    format_version: u32,
    slots: &[(u64, u32)],
) -> Vec<u8> {
    let declared = if format_version < 200 {
        u32::try_from(slots.len().saturating_sub(1)).unwrap()
    } else {
        u32::try_from(slots.len()).unwrap()
    };
    let mut payload = declared.to_le_bytes().to_vec();
    for &(addr, extra) in slots {
        match format_version {
            146 => payload.extend_from_slice(&u32::try_from(addr).unwrap().to_le_bytes()),
            153 | 162 | 176 => {
                payload.extend_from_slice(&u32::try_from(addr).unwrap().to_le_bytes());
                payload.extend_from_slice(&extra.to_le_bytes());
            }
            _ => {
                payload.extend_from_slice(&addr.to_le_bytes());
                payload.extend_from_slice(&extra.to_le_bytes());
            }
        }
    }
    build_record(layout, kind::REF_TABLE, 0, 0, 0x1000, [0; 16], &payload)
}

/// Builds a legacy fixed-68-byte Pascal-string name list record (type 55, versions 146..=186).
pub(crate) fn build_name_list_legacy(
    layout: RecordHeaderLayout,
    format_version: u32,
    entries: &[(u32, &str)],
) -> Vec<u8> {
    let (count_off, table_off) = if format_version == 146 {
        (0_usize, 0x48_usize)
    } else {
        (8_usize, 0x50_usize)
    };
    let mut payload = vec![0_u8; table_off];
    if format_version != 146 {
        payload[0..4].copy_from_slice(&1_u32.to_le_bytes());
    }
    payload[count_off..count_off + 4]
        .copy_from_slice(&u32::try_from(entries.len()).unwrap().to_le_bytes());
    for &(ref_num, name) in entries {
        let mut slot = [0_u8; 68];
        slot[0..4].copy_from_slice(&ref_num.to_le_bytes());
        let bytes = name.as_bytes();
        assert!(bytes.len() <= 63);
        slot[4] = u8::try_from(bytes.len()).unwrap();
        slot[5..5 + bytes.len()].copy_from_slice(bytes);
        payload.extend_from_slice(&slot);
    }
    build_record(layout, kind::NAME_LIST, 0, 0, 0x1000, [0; 16], &payload)
}

/// Builds a legacy Pascal-string document header (`0x858`, `0x874`, `0x880`, or `0x8a8`).
pub(crate) fn build_legacy_doc_header(
    doc_len: usize,
    pri_name_off: usize,
    sec_name_off: usize,
    units_per_inch: f64,
    name: &str,
    angle_raw: u16,
) -> Vec<u8> {
    let mut out = vec![0_u8; doc_len];
    out[0..4].copy_from_slice(&u32::try_from(doc_len).unwrap().to_le_bytes());
    out[pri_name_off - 0x1c..pri_name_off - 0x1a].copy_from_slice(&angle_raw.to_le_bytes());
    out[pri_name_off - 0x1a..pri_name_off - 0x12].copy_from_slice(&units_per_inch.to_le_bytes());
    let name_bytes = name.as_bytes();
    out[pri_name_off] = u8::try_from(name_bytes.len()).unwrap();
    out[pri_name_off + 1..pri_name_off + 1 + name_bytes.len()].copy_from_slice(name_bytes);
    out[sec_name_off - 0x1a..sec_name_off - 0x12].copy_from_slice(&25.4_f64.to_le_bytes());
    let sec = b"Millimeters";
    out[sec_name_off] = u8::try_from(sec.len()).unwrap();
    out[sec_name_off + 1..sec_name_off + 1 + sec.len()].copy_from_slice(sec);
    out
}

/// Builds an interleaved name list record (type 55, format versions 203..=214).
pub(crate) fn build_name_list_v200(entries: &[(u32, &str)]) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(&1_u32.to_le_bytes());
    payload.extend_from_slice(&0_u32.to_le_bytes());
    payload.extend_from_slice(&u32::try_from(entries.len()).unwrap().to_le_bytes());
    for &(ref_num, name) in entries {
        let utf16 = encode_utf16_bytes(name);
        payload.extend_from_slice(&ref_num.to_le_bytes());
        payload.extend_from_slice(&u32::try_from(utf16.len()).unwrap().to_le_bytes());
        payload.extend_from_slice(&utf16);
    }
    build_record(
        RecordHeaderLayout::V200,
        kind::NAME_LIST,
        0,
        0,
        0x1000,
        [0; 16],
        &payload,
    )
}

/// Builds a split-array name list record (type 55, format version 195).
pub(crate) fn build_name_list_v195(entries: &[(u32, &str)]) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(&1_u32.to_le_bytes());
    payload.extend_from_slice(&0_u32.to_le_bytes());
    let declared = u32::try_from(entries.len().saturating_sub(1)).unwrap();
    payload.extend_from_slice(&declared.to_le_bytes());
    for &(ref_num, _) in entries {
        payload.extend_from_slice(&ref_num.to_le_bytes());
        payload.extend_from_slice(&0_u32.to_le_bytes());
        payload.extend_from_slice(&0_u32.to_le_bytes());
    }
    for &(_, name) in entries {
        let utf16 = encode_utf16_bytes(name);
        payload.extend_from_slice(&u32::try_from(utf16.len()).unwrap().to_le_bytes());
        payload.extend_from_slice(&utf16);
    }
    build_record(
        RecordHeaderLayout::V195,
        kind::NAME_LIST,
        0,
        0,
        0x1000,
        [0; 16],
        &payload,
    )
}

/// Builds a class record (type 94) with a 108-byte payload.
pub(crate) fn build_class_record(
    layout: RecordHeaderLayout,
    ref_num: u32,
    parent_addr: u64,
    flags_50: u8,
    vis_byte: u8,
) -> Vec<u8> {
    build_class_record_for_version(
        layout,
        210,
        ref_num,
        parent_addr,
        flags_50,
        i16::from(vis_byte),
    )
}

/// Builds a class record (type 94) matching `format_version`.
pub(crate) fn build_class_record_for_version(
    layout: RecordHeaderLayout,
    format_version: u32,
    ref_num: u32,
    parent_addr: u64,
    flags_50: u8,
    vis: i16,
) -> Vec<u8> {
    let payload = match format_version {
        146 | 153 | 162 => {
            let mut buf = vec![0_u8; 68];
            buf[0] = flags_50;
            buf[0x04..0x06].copy_from_slice(&256_u16.to_le_bytes());
            buf[0x06..0x08].copy_from_slice(&257_u16.to_le_bytes());
            buf[0x0a] = 2;
            buf[0x0b] = 4;
            buf[0x0c] = 1;
            if format_version == 146 {
                buf[0x42..0x44].copy_from_slice(&vis.to_le_bytes());
            }
            buf
        }
        176 | 182 | 186 => {
            let plen = if format_version == 176 { 72 } else { 76 };
            let mut buf = vec![0_u8; plen];
            buf[0] = flags_50;
            buf[0x04..0x06].copy_from_slice(&256_u16.to_le_bytes());
            buf[0x06..0x08].copy_from_slice(&257_u16.to_le_bytes());
            buf[0x0a..0x0e].copy_from_slice(&2_i32.to_le_bytes());
            buf[0x0e..0x10].copy_from_slice(&4_u16.to_le_bytes());
            buf[0x10..0x14].copy_from_slice(&1_i32.to_le_bytes());
            buf
        }
        _ => {
            let mut buf = vec![0_u8; 108];
            buf[0] = flags_50;
            buf[0x04..0x06].copy_from_slice(&256_u16.to_le_bytes());
            buf[0x06..0x08].copy_from_slice(&257_u16.to_le_bytes());
            buf[0x0a..0x0e].copy_from_slice(&2_i32.to_le_bytes());
            buf[0x0e..0x10].copy_from_slice(&4_u16.to_le_bytes());
            buf[0x10..0x14].copy_from_slice(&1_i32.to_le_bytes());
            buf[0x66] = u8::try_from(vis & 0xff).unwrap();
            buf
        }
    };
    build_record(
        layout,
        kind::CLASS,
        ref_num,
        0,
        parent_addr,
        [0; 16],
        &payload,
    )
}

/// Builds a layer record (type 31) matching `format_version`.
#[expect(clippy::too_many_arguments)]
pub(crate) fn build_layer_record(
    layout: RecordHeaderLayout,
    format_version: u32,
    ref_num: u32,
    parent_addr: u64,
    layer_type: u8,
    visibility: i16,
    elevation_mm: f64,
    scale: f64,
    name: &str,
    title: &str,
    level: &str,
) -> Vec<u8> {
    if format_version <= 186 {
        let (name_off, vis_off, scale_off, elev_off, type_off, plen) = match format_version {
            146 => (0x6c, 0xac, 0xcc, Some(0x1d0), 0x206, 588),
            153 | 162 => (0x6c, 0xac, 0xcc, None, 0x206, 652),
            176 => (0x74, 0xb4, 0xd4, None, 0x20e, 724),
            _ => (0x7c, 0xbc, 0xdc, None, 0x216, 732),
        };
        let mut payload = vec![0_u8; plen];
        let name_bytes = name.as_bytes();
        assert!(name_bytes.len() <= 63);
        payload[name_off] = u8::try_from(name_bytes.len()).unwrap();
        payload[name_off + 1..name_off + 1 + name_bytes.len()].copy_from_slice(name_bytes);
        payload[vis_off..vis_off + 2].copy_from_slice(&visibility.to_le_bytes());
        payload[scale_off..scale_off + 8].copy_from_slice(&scale.to_le_bytes());
        if let Some(off) = elev_off {
            payload[off..off + 8].copy_from_slice(&elevation_mm.to_le_bytes());
        }
        payload[type_off] = layer_type;
        return build_record(
            layout,
            kind::LAYER,
            ref_num,
            0,
            parent_addr,
            [0; 16],
            &payload,
        );
    }
    let (vis_off, scale_off, elev_off, decoy_off, type_off, text_off) = match format_version {
        195 | 199 | 203 => (0x84, 0xa4, 0x1a8, Some(0x1ba), 0x1e8, 0x23e),
        210..=220 => (0x88, 0xa8, 0x1ac, Some(0x1be), 0x1ec, 0x242),
        223 => (0x88, 0xa8, 0x1be, None, 0x1fe, 0x254),
        _ => (0x88, 0xa8, 0x1be, None, 0x1fc, 0x252),
    };
    let mut payload = vec![0_u8; text_off];
    payload[vis_off..vis_off + 2].copy_from_slice(&visibility.to_le_bytes());
    payload[scale_off..scale_off + 8].copy_from_slice(&scale.to_le_bytes());
    payload[elev_off..elev_off + 8].copy_from_slice(&elevation_mm.to_le_bytes());
    if let Some(off) = decoy_off {
        payload[off..off + 8].copy_from_slice(&1000.0_f64.to_le_bytes());
    }
    payload[type_off] = layer_type;
    for text in [name, title, level] {
        let utf16 = encode_utf16_bytes(text);
        payload.extend_from_slice(&u32::try_from(utf16.len()).unwrap().to_le_bytes());
        payload.extend_from_slice(&utf16);
    }
    build_record(
        layout,
        kind::LAYER,
        ref_num,
        0,
        parent_addr,
        [0; 16],
        &payload,
    )
}

/// Builds a document-level `TDMD:DCDN` palette with white (0), black (1), and red (2).
pub(crate) fn build_dcdn_palette(layout: RecordHeaderLayout, parent_addr: u64) -> Vec<u8> {
    let c = [0.0_f32, 0.0, 0.0];
    let m = [0.0_f32, 0.0, 1.0];
    let y = [0.0_f32, 0.0, 1.0];
    let k = [0.0_f32, 1.0, 0.0];
    let mut dir = Vec::new();
    let mut data = Vec::new();
    let field_specs: &[(u16, u16, u32, Vec<u8>)] = &[
        (1, 8, 1, 3_u32.to_le_bytes().to_vec()),
        (2, 8, 3, c.iter().flat_map(|v| v.to_le_bytes()).collect()),
        (3, 8, 3, m.iter().flat_map(|v| v.to_le_bytes()).collect()),
        (4, 8, 3, y.iter().flat_map(|v| v.to_le_bytes()).collect()),
        (5, 8, 3, k.iter().flat_map(|v| v.to_le_bytes()).collect()),
    ];
    let dir_len = field_specs.len() * 6;
    for &(num, kind_id, count, ref bytes) in field_specs {
        dir.extend_from_slice(&num.to_le_bytes());
        dir.extend_from_slice(&u32::try_from(dir_len + data.len()).unwrap().to_le_bytes());
        data.extend_from_slice(&kind_id.to_le_bytes());
        data.extend_from_slice(&count.to_le_bytes());
        data.extend_from_slice(bytes);
    }
    let mut payload = b"TDMD".to_vec();
    payload.extend_from_slice(&5_u16.to_le_bytes());
    payload.extend_from_slice(b"NDCD");
    payload.extend_from_slice(&u16::try_from(field_specs.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(&u32::try_from(dir.len() + data.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(&dir);
    payload.extend_from_slice(&data);
    build_record(
        layout,
        kind::USER_DATA,
        0,
        0,
        parent_addr,
        [0; 16],
        &payload,
    )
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
