// SPDX-License-Identifier: Apache-2.0
//! Parser for the `0x05221962` archive header shared by `Contents` and
//! `RevitPreview4.0`, plus typed metadata extraction from both streams.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{utf16le_checked, DecodeContext, View};
use cadmpeg_core::CodecError;

use crate::pages::{inflate_member, MAX_MEMBER_INFLATED_BYTES};

/// Magic word opening and closing the Revit archive header.
pub(crate) const ARCHIVE_MAGIC: u32 = 0x0522_1962;

/// Archive header version where the legacy primitive-size table is omitted.
const COMPACT_HEADER_VERSION: u32 = 0x1c;

// resource-cap: MAX_ARCHIVE_PREFIX_BYTES = 2
const MAX_ARCHIVE_PREFIX_BYTES: usize = 4_096;

// resource-cap: MAX_CONTENTS_BYTES = 2
pub(crate) const MAX_CONTENTS_BYTES: u64 = 16 * 1024 * 1024;

// resource-cap: MAX_CONTENTS_STRING_UNITS = 2
const MAX_CONTENTS_STRING_UNITS: u32 = 16_384;

/// Parsed `0x05221962` archive header preceding payload bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ArchiveHeader {
    pub(crate) version: u32,
    pub(crate) flag: u32,
    pub(crate) prefix_bytes: Vec<u8>,
    pub(crate) has_size_table: bool,
    pub(crate) primitive_sizes: [u16; 16],
    pub(crate) secondary_word: u32,
    /// Byte offset where payload bytes begin (immediately after the second
    /// `0x05221962` marker and its `u32` word).
    pub(crate) payload_offset: usize,
}

/// Typed metadata extracted from the `Contents` stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContentsMetadata {
    pub(crate) archive_version: u32,
    pub(crate) root_class_tag: Option<u16>,
    pub(crate) owner_name: Option<String>,
    pub(crate) software_version: Option<String>,
    pub(crate) central_guid_hex: Option<String>,
    pub(crate) inflated_len: usize,
    pub(crate) crc_ok: bool,
    pub(crate) isize_ok: bool,
    pub(crate) bad_utf16: bool,
}

/// Trailing `ARasterImage` numeric fields stored after PNG `IEND` in
/// `RevitPreview4.0`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PreviewImageMetadata {
    pub(crate) archive_version: u32,
    pub(crate) dpi_x: Option<f64>,
    pub(crate) dpi_y: Option<f64>,
    pub(crate) width_in_feet: Option<f64>,
    pub(crate) height_in_feet: Option<f64>,
    pub(crate) width: Option<u32>,
    pub(crate) height: Option<u32>,
}

/// Parses the `0x05221962` archive header at the start of `bytes`.
pub(crate) fn parse_archive_header(bytes: &[u8]) -> Result<ArchiveHeader, &'static str> {
    let mut cursor = View::over_retained(bytes);
    let magic = cursor.u32_le().ok_or("truncated archive magic")?;
    if magic != ARCHIVE_MAGIC {
        return Err("missing 0x05221962 archive magic");
    }
    let version = cursor.u32_le().ok_or("truncated archive version")?;
    let flag = cursor.u32_le().ok_or("truncated archive flag")?;
    let prefix_len_u32 = cursor.u32_le().ok_or("truncated archive prefix length")?;
    let prefix_len =
        usize::try_from(prefix_len_u32).map_err(|_| "archive prefix length overflow")?;
    if prefix_len > MAX_ARCHIVE_PREFIX_BYTES {
        return Err("archive prefix length exceeds cap");
    }
    let prefix_slice = cursor
        .take(prefix_len)
        .ok_or("truncated archive prefix bytes")?;
    let prefix_bytes = prefix_slice.to_vec();

    let mut has_size_table = false;
    let mut primitive_sizes = [0_u16; 16];
    if version < COMPACT_HEADER_VERSION
        && !cursor.unread().starts_with(&ARCHIVE_MAGIC.to_le_bytes())
    {
        // Legacy layout: u32(2), u32(8), 16 * u16 type sizes, u32, u32, u32,
        // u16, u32, u32, u32 (66 bytes total before the second magic word).
        if cursor.skip(8).is_none() {
            return Err("truncated archive size-table header");
        }
        for slot in &mut primitive_sizes {
            *slot = cursor.u16_le().ok_or("truncated archive primitive size")?;
        }
        if cursor.skip(26).is_none() {
            return Err("truncated archive size-table trailer");
        }
        has_size_table = true;
    }

    let magic2 = cursor.u32_le().ok_or("truncated second archive magic")?;
    if magic2 != ARCHIVE_MAGIC {
        return Err("missing closing 0x05221962 archive magic");
    }
    let secondary_word = cursor.u32_le().ok_or("truncated archive secondary word")?;

    Ok(ArchiveHeader {
        version,
        flag,
        prefix_bytes,
        has_size_table,
        primitive_sizes,
        secondary_word,
        payload_offset: cursor.read_len(),
    })
}

/// Parses `Contents` (`0x05221962` wrapper + gzip `DocumentStorageIndexImpl`).
pub(crate) fn parse_contents(
    ctx: Option<&DecodeContext<'_>>,
    raw: &[u8],
) -> Result<Result<ContentsMetadata, String>, CodecError> {
    let header = match parse_archive_header(raw) {
        Ok(h) => h,
        Err(err) => return Ok(Err(format!("`Contents` header invalid: {err}"))),
    };
    let member = match inflate_member(
        ctx,
        raw,
        header.payload_offset,
        MAX_MEMBER_INFLATED_BYTES.min(16 * 1024 * 1024),
        false,
    )? {
        Ok(m) => m,
        Err(err) => return Ok(Err(format!("`Contents` gzip inflate failed: {err:?}"))),
    };
    let dec = &member.data;
    let root_class_tag = View::u16_le_at(dec, 0);
    let (owner_name, software_version, central_guid_hex, bad_utf16) =
        scan_storage_index_fields(dec);

    Ok(Ok(ContentsMetadata {
        archive_version: header.version,
        root_class_tag,
        owner_name,
        software_version,
        central_guid_hex,
        inflated_len: dec.len(),
        crc_ok: member.crc_ok,
        isize_ok: member.isize_ok,
        bad_utf16,
    }))
}

fn scan_storage_index_fields(dec: &[u8]) -> (Option<String>, Option<String>, Option<String>, bool) {
    // DocumentStorageIndexImpl begins with u16 tag, u32 flag/count, then
    // length-prefixed UTF-16LE owner name (when non-zero).
    let mut owner_name = None;
    let mut bad_utf16 = false;
    if let Some(flag) = View::u32_le_at(dec, 2) {
        if flag != 0 {
            if let Some((s, replaced, _)) = read_u16str_at(dec, 6) {
                bad_utf16 |= replaced;
                if !s.is_empty() && s.is_ascii() {
                    owner_name = Some(s);
                }
            }
        }
    }

    // Locate the first version-like UTF-16LE string (`YYYYMMDD_HHMM` or `N.N.N.N`)
    // without allocating on non-matching offsets.
    let mut software_version = None;
    let mut central_guid_hex = None;
    let mut off = 2_usize;
    while let Some(header_end) = off.checked_add(4) {
        if header_end > dec.len() {
            break;
        }
        let len_u32 = View::u32_le_at(dec, off).unwrap_or(0);
        if (7..=40).contains(&len_u32) && looks_like_software_version_at(dec, off, len_u32) {
            if let Some((s, replaced, _)) = read_u16str_at(dec, off) {
                bad_utf16 |= replaced;
                software_version = Some(s);
                break;
            }
        }
        // Check for a 16-byte GUID preceded by `01 00 00 00`.
        if central_guid_hex.is_none() {
            if let (Some(guid_end), Some(trailer_end)) = (off.checked_add(20), off.checked_add(24))
            {
                if guid_end <= dec.len()
                    && dec.get(off..header_end) == Some(&[1, 0, 0, 0])
                    && dec
                        .get(header_end..guid_end)
                        .is_some_and(|g| g.iter().any(|&b| b != 0))
                    && matches!(
                        dec.get(guid_end..trailer_end),
                        Some([0xfe, 0xff, 0, 0] | [0, 0, 0, 0])
                    )
                {
                    if let Some(g) = dec.get(header_end..guid_end) {
                        central_guid_hex = Some(cadmpeg_core::text::lower_hex(g));
                    }
                }
            }
        }
        let Some(next_off) = off.checked_add(1) else {
            break;
        };
        off = next_off;
    }
    (owner_name, software_version, central_guid_hex, bad_utf16)
}

/// Checks whether a length-prefixed UTF-16LE slice at `offset` holds a
/// `YYYYMMDD_HHMM...` or `N.N.N.N` version string without heap allocation.
fn looks_like_software_version_at(dec: &[u8], offset: usize, units: u32) -> bool {
    let Ok(unit_count) = usize::try_from(units) else {
        return false;
    };
    let Some(byte_len) = unit_count.checked_mul(2) else {
        return false;
    };
    let Some(start) = offset.checked_add(4) else {
        return false;
    };
    let Some(end) = start.checked_add(byte_len) else {
        return false;
    };
    let Some(raw) = dec.get(start..end) else {
        return false;
    };
    let ascii_at = |idx: usize| -> Option<u8> {
        let start = idx.checked_mul(2)?;
        let end = start.checked_add(2)?;
        let b = raw.get(start..end)?;
        (b[1] == 0 && b[0].is_ascii()).then_some(b[0])
    };
    if unit_count >= 13 {
        let build_ok = (0..8).all(|i| ascii_at(i).is_some_and(|c| c.is_ascii_digit()))
            && ascii_at(8) == Some(b'_')
            && (9..13).all(|i| ascii_at(i).is_some_and(|c| c.is_ascii_digit()))
            && (13..unit_count).all(|i| ascii_at(i).is_some());
        if build_ok {
            return true;
        }
    }
    let mut parts = 0_usize;
    let mut part_len = 0_usize;
    for i in 0..unit_count {
        let Some(ch) = ascii_at(i) else {
            return false;
        };
        if ch == b'.' {
            if part_len == 0 || part_len > 4 {
                return false;
            }
            let Some(next_parts) = parts.checked_add(1) else {
                return false;
            };
            parts = next_parts;
            part_len = 0;
        } else if ch.is_ascii_digit() {
            let Some(next_part_len) = part_len.checked_add(1) else {
                return false;
            };
            part_len = next_part_len;
            if part_len > 4 {
                return false;
            }
        } else {
            return false;
        }
    }
    parts == 3 && (1..=4).contains(&part_len)
}

fn read_u16str_at(bytes: &[u8], offset: usize) -> Option<(String, bool, usize)> {
    let units = View::u32_le_at(bytes, offset)?;
    if units > MAX_CONTENTS_STRING_UNITS {
        return None;
    }
    let byte_len = usize::try_from(units).ok()?.checked_mul(2)?;
    let start = offset.checked_add(4)?;
    let end = start.checked_add(byte_len)?;
    let slice = bytes.get(start..end)?;
    let (text, bad_utf16) = utf16le_checked(slice);
    Some((text, bad_utf16, end))
}

/// Parses the `0x05221962` archive header and trailing `ARasterImage` scalar
/// fields (`m_dpiX`, `m_dpiY`, optional `m_widthInFeet`/`m_heightInFeet`,
/// `m_width`, `m_height`) from a `RevitPreview4.0` stream.
pub(crate) fn parse_preview_metadata(raw: &[u8], png_end: usize) -> Option<PreviewImageMetadata> {
    let header = parse_archive_header(raw).ok()?;
    let tail = raw.get(png_end..)?;
    let mut meta = PreviewImageMetadata {
        archive_version: header.version,
        dpi_x: None,
        dpi_y: None,
        width_in_feet: None,
        height_in_feet: None,
        width: None,
        height: None,
    };
    if tail.len() >= 40 {
        let mut c = View::over_retained(tail);
        let dx = c.f64_le()?;
        let dy = c.f64_le()?;
        let wf = c.f64_le()?;
        let hf = c.f64_le()?;
        let w = c.u32_le()?;
        let h = c.u32_le()?;
        if dx.is_finite() && dy.is_finite() {
            meta.dpi_x = Some(dx);
            meta.dpi_y = Some(dy);
        }
        if wf.is_finite() && hf.is_finite() {
            meta.width_in_feet = Some(wf);
            meta.height_in_feet = Some(hf);
        }
        meta.width = Some(w);
        meta.height = Some(h);
    } else if tail.len() >= 24 {
        let mut c = View::over_retained(tail);
        let dx = c.f64_le()?;
        let dy = c.f64_le()?;
        let w = c.u32_le()?;
        let h = c.u32_le()?;
        if dx.is_finite() && dy.is_finite() {
            meta.dpi_x = Some(dx);
            meta.dpi_y = Some(dy);
        }
        meta.width = Some(w);
        meta.height = Some(h);
    } else if tail.len() >= 8 {
        let mut c = View::over_retained(tail);
        meta.width = c.u32_le();
        meta.height = c.u32_le();
    }
    Some(meta)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    fn build_header(version: u32, prefix: &[u8], with_table: bool) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&ARCHIVE_MAGIC.to_le_bytes());
        out.extend_from_slice(&version.to_le_bytes());
        out.extend_from_slice(&1_u32.to_le_bytes());
        out.extend_from_slice(&u32::try_from(prefix.len()).unwrap_or(0).to_le_bytes());
        out.extend_from_slice(prefix);
        if with_table {
            out.extend_from_slice(&2_u32.to_le_bytes());
            out.extend_from_slice(&8_u32.to_le_bytes());
            let sizes: [u16; 16] = [1, 1, 1, 1, 2, 2, 4, 4, 4, 4, 4, 4, 8, 8, 8, 8];
            for s in sizes {
                out.extend_from_slice(&s.to_le_bytes());
            }
            out.extend_from_slice(&6_u32.to_le_bytes());
            out.extend_from_slice(&2_u32.to_le_bytes());
            out.extend_from_slice(&2_u32.to_le_bytes());
            out.extend_from_slice(&9_u16.to_le_bytes());
            out.extend_from_slice(&0x21d8_u32.to_le_bytes());
            out.extend_from_slice(&0x1000_u32.to_le_bytes());
            out.extend_from_slice(&0_u32.to_le_bytes());
        }
        out.extend_from_slice(&ARCHIVE_MAGIC.to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes());
        out
    }

    #[test]
    fn parses_legacy_and_compact_archive_headers() {
        let legacy = build_header(0x1a, b"ids", true);
        let parsed = parse_archive_header(&legacy).expect("legacy parses");
        assert_eq!(parsed.version, 0x1a);
        assert_eq!(parsed.prefix_bytes, b"ids");
        assert!(parsed.has_size_table);
        assert_eq!(parsed.primitive_sizes[0], 1);
        assert_eq!(parsed.primitive_sizes[15], 8);
        assert_eq!(parsed.payload_offset, legacy.len());

        let compact = build_header(0x1c, b"", false);
        let parsed_c = parse_archive_header(&compact).expect("compact parses");
        assert_eq!(parsed_c.version, 0x1c);
        assert!(!parsed_c.has_size_table);
        assert_eq!(parsed_c.payload_offset, compact.len());
    }

    #[test]
    fn parses_contents_stream_metadata() {
        let mut payload = Vec::new();
        payload.extend_from_slice(&1285_u16.to_le_bytes());
        payload.extend_from_slice(&1_u32.to_le_bytes());
        let owner: Vec<u16> = "tester".encode_utf16().collect();
        payload.extend_from_slice(&u32::try_from(owner.len()).unwrap_or(0).to_le_bytes());
        for u in owner {
            payload.extend_from_slice(&u.to_le_bytes());
        }
        let ver: Vec<u16> = "20240501_1200(x64)".encode_utf16().collect();
        payload.extend_from_slice(&u32::try_from(ver.len()).unwrap_or(0).to_le_bytes());
        for u in ver {
            payload.extend_from_slice(&u.to_le_bytes());
        }
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(&payload).unwrap();
        let compressed = gz.finish().unwrap();

        let mut stream = build_header(0x1c, b"", false);
        stream.extend_from_slice(&compressed);
        let meta = parse_contents(None, &stream)
            .expect("no fatal error")
            .expect("contents parses");
        assert_eq!(meta.archive_version, 0x1c);
        assert_eq!(meta.root_class_tag, Some(1285));
        assert_eq!(meta.owner_name.as_deref(), Some("tester"));
        assert_eq!(meta.software_version.as_deref(), Some("20240501_1200(x64)"));
        assert!(meta.crc_ok && meta.isize_ok);
        assert!(!meta.bad_utf16);
    }

    #[test]
    fn malformed_utf16_in_contents_sets_bad_utf16() {
        let mut payload = Vec::new();
        payload.extend_from_slice(&1285_u16.to_le_bytes());
        payload.extend_from_slice(&1_u32.to_le_bytes());
        let units: [u16; 2] = [u16::from(b'a'), 0xd800];
        payload.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
        for u in units {
            payload.extend_from_slice(&u.to_le_bytes());
        }
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(&payload).unwrap();
        let compressed = gz.finish().unwrap();
        let mut stream = build_header(0x1c, b"", false);
        stream.extend_from_slice(&compressed);
        let meta = parse_contents(None, &stream)
            .expect("no fatal error")
            .expect("contents parses");
        assert!(meta.bad_utf16);
    }

    #[test]
    fn absent_owner_and_empty_utf16_in_contents_stay_silent() {
        let mut payload = Vec::new();
        payload.extend_from_slice(&1285_u16.to_le_bytes());
        payload.extend_from_slice(&0_u32.to_le_bytes());
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(&payload).unwrap();
        let compressed = gz.finish().unwrap();
        let mut stream = build_header(0x1c, b"", false);
        stream.extend_from_slice(&compressed);
        let meta = parse_contents(None, &stream)
            .expect("no fatal error")
            .expect("contents parses");
        assert!(!meta.bad_utf16);
        assert_eq!(
            read_u16str_at(&0_u32.to_le_bytes(), 0),
            Some((String::new(), false, 4))
        );
    }

    #[test]
    fn parses_preview_tail_variants() {
        let mut raw = build_header(0x1a, b"C", true);
        let png_end = raw.len();
        raw.extend_from_slice(&72.0_f64.to_le_bytes());
        raw.extend_from_slice(&72.0_f64.to_le_bytes());
        raw.extend_from_slice(&0.0_f64.to_le_bytes());
        raw.extend_from_slice(&0.0_f64.to_le_bytes());
        raw.extend_from_slice(&128_u32.to_le_bytes());
        raw.extend_from_slice(&96_u32.to_le_bytes());
        let meta = parse_preview_metadata(&raw, png_end).expect("preview tail parses");
        assert_eq!(meta.dpi_x, Some(72.0));
        assert_eq!(meta.width, Some(128));
        assert_eq!(meta.height, Some(96));
    }

    #[test]
    fn matches_software_version_without_heap_alloc() {
        let encode = |s: &str| {
            let units: Vec<u16> = s.encode_utf16().collect();
            let mut b = Vec::new();
            b.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
            for u in &units {
                b.extend_from_slice(&u.to_le_bytes());
            }
            (b, u32::try_from(units.len()).unwrap())
        };
        let (v1, n1) = encode("20240501_1200(x64)");
        assert!(looks_like_software_version_at(&v1, 0, n1));
        let (v2, n2) = encode("14.0.2.1");
        assert!(looks_like_software_version_at(&v2, 0, n2));
        let (bad, nb) = encode("not_a_version!");
        assert!(!looks_like_software_version_at(&bad, 0, nb));
    }
}
