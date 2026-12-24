// SPDX-License-Identifier: Apache-2.0
//! Strict sequential parser for `Display/Styles/Library<n>` and
//! `Display/Styles/DefaultStyles` (`docs/formats/solidedge.md` §16.2).

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;

use crate::layout::{default_styles as ds_layout, display_style_record_header as hdr};

/// Closing byte of every style record.
const RECORD_END: u8 = 0xED;
/// View style record kind (skipped when emitting surface appearances).
const KIND_VIEW: u32 = 3;
/// Face/body material style record kinds.
const KIND_FACE_5: u32 = 5;
const KIND_FACE_6: u32 = 6;
const KIND_FACE_10: u32 = 10;
/// Fixed signature inside the common tail header: `(f32 1.0, f32 1.0, u16 1, u16 0xf0f0)`.
const COMMON_SIG: [u8; 12] = [
    0x00, 0x00, 0x80, 0x3f, 0x00, 0x00, 0x80, 0x3f, 0x01, 0x00, 0xf0, 0xf0,
];

/// One decoded style record from a `Display/Styles/Library<n>` stream.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StyleRecord {
    pub(crate) version: u8,
    pub(crate) kind: u32,
    pub(crate) key: u32,
    pub(crate) name: String,
    /// Five RGBA colour vectors: ambient, diffuse, specular, secondary, emission.
    pub(crate) colors: [[f32; 4]; 5],
    /// Four scalar values: shininess, transparency (0 opaque), reflectivity, refraction.
    pub(crate) scalars: [f32; 4],
}

impl StyleRecord {
    /// Whether this record is a face/body style rather than a view style.
    pub(crate) const fn is_face_style(&self) -> bool {
        matches!(self.kind, KIND_FACE_5 | KIND_FACE_6 | KIND_FACE_10)
    }

    /// Diffuse RGB paired with opacity derived from `1.0 - transparency`, when finite
    /// and inside `[0.0, 1.0]`.
    pub(crate) fn diffuse_rgba(&self) -> Option<[f64; 4]> {
        let diffuse = self.colors[1];
        let transparency = f64::from(self.scalars[1]);
        if !transparency.is_finite() || !(0.0..=1.0).contains(&transparency) {
            return None;
        }
        let rgb = [
            f64::from(diffuse[0]),
            f64::from(diffuse[1]),
            f64::from(diffuse[2]),
        ];
        if rgb
            .iter()
            .any(|c| !c.is_finite() || !(0.0..=1.0).contains(c))
        {
            return None;
        }
        Some([rgb[0], rgb[1], rgb[2], 1.0 - transparency])
    }
}

/// Model and construction style keys from `Display/Styles/DefaultStyles`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DefaultStyles {
    pub(crate) model_key: u32,
    pub(crate) construction_key: u32,
}

/// Parse `Display/Styles/DefaultStyles` (exact 12 bytes).
pub(crate) fn parse_default_styles(bytes: &[u8]) -> Option<DefaultStyles> {
    if bytes.len() != ds_layout::LEN {
        return None;
    }
    let version = View::u32_le_at(bytes, ds_layout::VERSION)?;
    if version != ds_layout::VERSION_VALUE {
        return None;
    }
    Some(DefaultStyles {
        model_key: View::u32_le_at(bytes, ds_layout::MODEL_KEY)?,
        construction_key: View::u32_le_at(bytes, ds_layout::CONSTRUCTION_KEY)?,
    })
}

/// Parse an unpacked `Display/Styles/Library<n>` stream strictly to exact EOF.
pub(crate) fn parse_library(bytes: &[u8]) -> Result<Vec<StyleRecord>, String> {
    let mut pos = 0usize;
    let mut records = Vec::new();
    while pos < bytes.len() {
        let (record, next) = parse_record(bytes, pos)?;
        records.push(record);
        pos = next;
    }
    Ok(records)
}

/// Index all face/body style records by style key.
pub(crate) fn index_face_styles(records: Vec<StyleRecord>) -> BTreeMap<u32, StyleRecord> {
    let mut out = BTreeMap::new();
    for record in records {
        if record.is_face_style() {
            out.entry(record.key).or_insert(record);
        }
    }
    out
}

fn parse_record(bytes: &[u8], start: usize) -> Result<(StyleRecord, usize), String> {
    let end = start
        .checked_add(hdr::LEN)
        .ok_or_else(|| format!("style header overflow at {start}"))?;
    let head = bytes
        .get(start..end)
        .ok_or_else(|| format!("short style header at {start}/{}", bytes.len()))?;
    if head[hdr::MAGIC..hdr::MAGIC + 2] != hdr::MAGIC_VALUE || !matches!(head[hdr::FORM], 1 | 2) {
        return Err(format!("invalid style record header at {start}"));
    }
    let version = head[hdr::VERSION];
    let form = head[hdr::FORM];
    let five = read_u32(bytes, start + hdr::TAG)?;
    if five != hdr::TAG_VALUE {
        return Err(format!("unexpected style record tag {five} at {start}"));
    }
    let kind = read_u32(bytes, start + hdr::KIND)?;
    let key = read_u32(bytes, start + hdr::KEY)?;
    let name_units = usize::try_from(read_u32(bytes, start + hdr::NAME_UNITS)?)
        .map_err(|_| format!("style name length overflow at {start}"))?;
    let name_bytes = name_units
        .checked_mul(2)
        .ok_or_else(|| format!("style name byte length overflow at {start}"))?;
    let mut p = end;
    let name_end = p
        .checked_add(name_bytes)
        .ok_or_else(|| format!("style name end overflow at {start}"))?;
    let name_slice = bytes
        .get(p..name_end)
        .ok_or_else(|| format!("truncated style name at {p}"))?;
    let name = decode_utf16le_trimmed(name_slice);
    p = name_end;

    // 16 opaque bytes, five RGBA colour vectors (80 bytes), four scalars (16 bytes), one u32.
    let fixed_end = p
        .checked_add(116)
        .ok_or_else(|| format!("style fixed payload overflow at {p}"))?;
    if fixed_end > bytes.len() {
        return Err(format!("truncated style fixed payload at {p}"));
    }
    p += 16;
    let mut colors = [[0.0f32; 4]; 5];
    for color in &mut colors {
        for component in color.iter_mut() {
            *component = read_f32(bytes, p)?;
            p += 4;
        }
    }
    let mut scalars = [0.0f32; 4];
    for scalar in &mut scalars {
        *scalar = read_f32(bytes, p)?;
        p += 4;
    }
    p += 4; // trailing u32 before texture slots

    if form == 2 {
        for slot in 0..4 {
            if version == 0 && slot == 3 && matches!(read_u32(bytes, p), Ok(16 | 20)) {
                break;
            }
            p = skip_texture_slot(bytes, p, version, false)?;
        }
        while !is_common_start(bytes, p) && !is_common_short(bytes, p) {
            if p.checked_add(16).is_none_or(|limit| limit > bytes.len()) {
                return Err(format!("missing style common header at {p}"));
            }
            p = skip_counted_block(bytes, p)?;
        }
    } else if !is_common_start(bytes, p) && !is_common_short(bytes, p) {
        p = skip_texture_slot(bytes, p, version, true)?;
    }

    if !is_common_start(bytes, p) && is_common_short(bytes, p) {
        p = p
            .checked_sub(4)
            .ok_or_else(|| format!("short style common header at {p}"))?;
    }
    if !is_common_start(bytes, p) {
        return Err(format!("missing style common header at {p}"));
    }

    match kind {
        KIND_FACE_5 | KIND_FACE_6 | KIND_FACE_10 => {
            p = p
                .checked_add(96)
                .filter(|&limit| limit <= bytes.len())
                .ok_or_else(|| format!("truncated face style tail at {p}"))?;
        }
        KIND_VIEW => {
            p = p
                .checked_add(80)
                .filter(|&limit| limit <= bytes.len())
                .ok_or_else(|| format!("truncated view style tail at {p}"))?;
            let tag = read_u32(bytes, p)?;
            let next_word = p.checked_add(4).and_then(|at| View::u32_le_at(bytes, at));
            if tag == 1 && next_word == Some(0x3f80_0000) {
                p = p
                    .checked_add(36)
                    .filter(|&limit| limit <= bytes.len())
                    .ok_or_else(|| format!("truncated view style colour block at {p}"))?;
            } else {
                p = skip_texture_slot(bytes, p, version, true)?;
                if View::u32_le_at(bytes, p) == Some(0) {
                    p = p
                        .checked_add(4)
                        .ok_or_else(|| format!("view style offset overflow at {p}"))?;
                }
                // Version >= 2 can carry an optional environment-map flag (0 or 1);
                // any other word begins the trailing counted blocks.
                if version >= 2 {
                    match read_u32(bytes, p)? {
                        1 => {
                            p = p
                                .checked_add(12)
                                .filter(|&limit| limit <= bytes.len())
                                .ok_or_else(|| {
                                    format!("truncated view environment header at {p}")
                                })?;
                            let path_len_at = p
                                .checked_add(72)
                                .ok_or_else(|| format!("environment slot overflow at {p}"))?;
                            let path_units = usize::try_from(read_u32(bytes, path_len_at)?)
                                .map_err(|_| format!("environment path length overflow at {p}"))?;
                            let path_bytes = path_units
                                .checked_mul(2)
                                .ok_or_else(|| format!("environment path byte overflow at {p}"))?;
                            p = p
                                .checked_add(76)
                                .and_then(|v| v.checked_add(path_bytes))
                                .and_then(|v| v.checked_add(56))
                                .filter(|&limit| limit <= bytes.len())
                                .ok_or_else(|| format!("truncated view environment slot at {p}"))?;
                        }
                        0 => {
                            p = p
                                .checked_add(4)
                                .ok_or_else(|| format!("view style offset overflow at {p}"))?;
                        }
                        _ => {}
                    }
                }
            }
        }
        other => return Err(format!("unknown style record kind {other} at {start}")),
    }

    while p < bytes.len() && bytes[p] != RECORD_END {
        p = skip_counted_block(bytes, p)?;
    }
    if bytes.get(p) != Some(&RECORD_END) {
        return Err(format!("missing style closing byte at {p}"));
    }
    Ok((
        StyleRecord {
            version,
            kind,
            key,
            name,
            colors,
            scalars,
        },
        p + 1,
    ))
}

fn is_common_start(bytes: &[u8], at: usize) -> bool {
    let (Some(start), Some(end)) = (at.checked_add(8), at.checked_add(20)) else {
        return false;
    };
    bytes
        .get(start..end)
        .is_some_and(|slice| slice == COMMON_SIG)
}

fn is_common_short(bytes: &[u8], at: usize) -> bool {
    let (Some(start), Some(end)) = (at.checked_add(4), at.checked_add(16)) else {
        return false;
    };
    bytes
        .get(start..end)
        .is_some_and(|slice| slice == COMMON_SIG)
}

fn skip_texture_slot(
    bytes: &[u8],
    at: usize,
    version: u8,
    allow_zero: bool,
) -> Result<usize, String> {
    let tag = read_u32(bytes, at)?;
    let p = at + 4;
    match tag {
        24 => p
            .checked_add(24)
            .filter(|&limit| limit <= bytes.len())
            .ok_or_else(|| format!("truncated empty texture slot at {at}")),
        0 if version == 0 || allow_zero => Ok(p),
        1 | 2 => {
            let path_len_at = p
                .checked_add(72)
                .ok_or_else(|| format!("texture slot overflow at {at}"))?;
            let path_units = usize::try_from(read_u32(bytes, path_len_at)?)
                .map_err(|_| format!("texture path length overflow at {at}"))?;
            let path_bytes = path_units
                .checked_mul(2)
                .ok_or_else(|| format!("texture path byte overflow at {at}"))?;
            p.checked_add(76)
                .and_then(|v| v.checked_add(path_bytes))
                .and_then(|v| v.checked_add(4))
                .filter(|&limit| limit <= bytes.len())
                .ok_or_else(|| format!("truncated texture slot at {at}"))
        }
        other => Err(format!("unknown texture slot tag {other} at {at}")),
    }
}

fn skip_counted_block(bytes: &[u8], at: usize) -> Result<usize, String> {
    let len = usize::try_from(read_u32(bytes, at)?)
        .map_err(|_| format!("counted block length overflow at {at}"))?;
    at.checked_add(4)
        .and_then(|v| v.checked_add(len))
        .filter(|&limit| limit <= bytes.len())
        .ok_or_else(|| format!("truncated counted block of {len} bytes at {at}"))
}

fn read_u32(bytes: &[u8], at: usize) -> Result<u32, String> {
    View::u32_le_at(bytes, at).ok_or_else(|| format!("truncated u32 at {at}"))
}

fn read_f32(bytes: &[u8], at: usize) -> Result<f32, String> {
    let bits = read_u32(bytes, at)?;
    Ok(f32::from_bits(bits))
}

fn decode_utf16le_trimmed(bytes: &[u8]) -> String {
    let mut units = Vec::with_capacity(bytes.len() / 2);
    let mut at = 0usize;
    while let Some(unit) = View::u16_le_at(bytes, at) {
        units.push(unit);
        at += 2;
    }
    String::from_utf16_lossy(&units)
        .trim_end_matches('\0')
        .trim()
        .to_owned()
}

#[cfg(test)]
pub(crate) fn synthetic_face_style(
    key: u32,
    name: &str,
    diffuse: [f32; 4],
    transp: f32,
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&[0x07, 0x00, 1, 2]);
    out.extend_from_slice(&5u32.to_le_bytes());
    out.extend_from_slice(&5u32.to_le_bytes());
    out.extend_from_slice(&key.to_le_bytes());
    let mut utf16: Vec<u16> = name.encode_utf16().collect();
    utf16.push(0);
    out.extend_from_slice(&u32::try_from(utf16.len()).unwrap().to_le_bytes());
    for unit in utf16 {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out.extend_from_slice(&[0u8; 16]);
    let colors = [
        [0.1f32, 0.2, 0.3, 1.0],
        diffuse,
        [0.9f32, 0.9, 0.9, 1.0],
        [0.4f32, 0.5, 0.6, 1.0],
        [0.0f32, 0.0, 0.0, 1.0],
    ];
    for c in colors {
        for x in c {
            out.extend_from_slice(&x.to_le_bytes());
        }
    }
    for s in [0.8f32, transp, 0.2, 1.3] {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out.extend_from_slice(&0u32.to_le_bytes());
    for _ in 0..4 {
        out.extend_from_slice(&24u32.to_le_bytes());
        out.extend_from_slice(&[0u8; 24]);
    }
    // common 96 bytes
    out.extend_from_slice(&4u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&COMMON_SIG);
    out.extend_from_slice(&[0u8; 76]);
    // one counted trailing block then 0xED
    out.extend_from_slice(&4u32.to_le_bytes());
    out.extend_from_slice(&[1, 2, 3, 4]);
    out.push(RECORD_END);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_view_style(key: u32, with_env: bool) -> Vec<u8> {
        let mut out = Vec::new();
        let ver = if with_env { 2u8 } else { 1u8 };
        out.extend_from_slice(&[0x07, 0x00, ver, 2]);
        out.extend_from_slice(&5u32.to_le_bytes());
        out.extend_from_slice(&3u32.to_le_bytes());
        out.extend_from_slice(&key.to_le_bytes());
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&u16::from(b'V').to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&[0u8; 16]);
        for _ in 0..20 {
            out.extend_from_slice(&0.5f32.to_le_bytes());
        }
        for s in [0.5f32, 0.0, 0.0, 1.0] {
            out.extend_from_slice(&s.to_le_bytes());
        }
        out.extend_from_slice(&0u32.to_le_bytes());
        for _ in 0..4 {
            out.extend_from_slice(&24u32.to_le_bytes());
            out.extend_from_slice(&[0u8; 24]);
        }
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&COMMON_SIG);
        out.extend_from_slice(&[0u8; 60]); // total 80 bytes
        out.extend_from_slice(&0u32.to_le_bytes()); // bg tex = 0
        out.extend_from_slice(&0u32.to_le_bytes()); // optional zero
        if with_env {
            out.extend_from_slice(&1u32.to_le_bytes()); // env_flag
            out.extend_from_slice(&[0u8; 8]);
            out.extend_from_slice(&[0u8; 72]);
            out.extend_from_slice(&2u32.to_le_bytes());
            out.extend_from_slice(&[b'a', 0, 0, 0]);
            out.extend_from_slice(&[0u8; 56]);
        }
        out.push(RECORD_END);
        out
    }

    #[test]
    fn parses_face_and_view_styles_to_eof() {
        let mut stream = synthetic_face_style(0x8000_0001, "Alpha", [0.2, 0.4, 0.8, 1.0], 0.25);
        stream.extend_from_slice(&synthetic_view_style(0x2, false));
        stream.extend_from_slice(&synthetic_view_style(0x8000_0008, true));
        let recs = parse_library(&stream).unwrap();
        assert_eq!(recs.len(), 3);
        let face = index_face_styles(recs);
        assert_eq!(face.len(), 1);
        let style = &face[&0x8000_0001];
        assert_eq!(style.name, "Alpha");
        let rgba = style.diffuse_rgba().unwrap();
        assert!((rgba[0] - 0.2).abs() < 1e-6);
        assert!((rgba[1] - 0.4).abs() < 1e-6);
        assert!((rgba[2] - 0.8).abs() < 1e-6);
        assert!((rgba[3] - 0.75).abs() < 1e-6);
    }

    #[test]
    fn parses_view_style_v2_with_counted_block_and_no_env_slot() {
        let mut out = synthetic_view_style(0x8000_000d, false);
        // Upgrade version byte to 2 and append a 388-byte counted block before 0xED.
        out[2] = 2;
        out.pop();
        out.extend_from_slice(&388u32.to_le_bytes());
        out.extend_from_slice(&3u32.to_le_bytes());
        out.resize(out.len() + 384, 0);
        out.push(RECORD_END);
        let recs = parse_library(&out).unwrap();
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].kind, KIND_VIEW);
    }

    #[test]
    fn parses_default_styles_exact_12_bytes() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&0x8000_0027u32.to_le_bytes());
        buf.extend_from_slice(&0x8000_0020u32.to_le_bytes());
        let ds = parse_default_styles(&buf).unwrap();
        assert_eq!(ds.model_key, 0x8000_0027);
        assert_eq!(ds.construction_key, 0x8000_0020);
        buf.push(0);
        assert!(parse_default_styles(&buf).is_none());
    }
}
