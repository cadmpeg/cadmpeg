// SPDX-License-Identifier: Apache-2.0
//! Strict sequential parser for `Display/Styles/Library<n>` and
//! `Display/Styles/DefaultStyles` (`docs/formats/solidedge.md` §16.2).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::{utf16le_checked, View};
use cadmpeg_ir::topology::Color;

use super::{read_f32, read_u32};
use crate::layout::{default_styles as ds_layout, display_style_record_header as hdr};

const RECORD_END: u8 = 0xED;
const KIND_VIEW: u32 = 3;
const KIND_FACE_5: u32 = 5;
const KIND_FACE_6: u32 = 6;
const KIND_FACE_10: u32 = 10;
/// Fixed signature inside the common tail header: `(f32 1.0, f32 1.0, u16 1, u16 0xf0f0)`.
const COMMON_SIG: [u8; 12] = [
    0x00, 0x00, 0x80, 0x3f, 0x00, 0x00, 0x80, 0x3f, 0x01, 0x00, 0xf0, 0xf0,
];
const COMMON_OFFSET: usize = 8;
const COMMON_SHORT_OFFSET: usize = 4;
const HDR_MAGIC_END: usize = hdr::MAGIC + 2;

fn field_at(base: usize, offset: usize) -> Result<usize, String> {
    base.checked_add(offset)
        .ok_or_else(|| format!("style offset overflow at {base}"))
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StyleRecord {
    pub(crate) version: u8,
    pub(crate) kind: u32,
    pub(crate) key: u32,
    pub(crate) name: String,
    pub(crate) colors: [[f32; 4]; 5],
    pub(crate) scalars: [f32; 4],
    /// The image paths of the texture slots.
    pub(crate) images: Vec<String>,
}

impl StyleRecord {
    pub(crate) const fn is_face_style(&self) -> bool {
        matches!(self.kind, KIND_FACE_5 | KIND_FACE_6 | KIND_FACE_10)
    }

    /// The diffuse colour, opaque when the transparency is not from 0 to 1.
    pub(crate) fn diffuse(&self) -> Option<Color> {
        let [r, g, b, _] = self.colors[1].map(f64::from);
        Color::new(r, g, b, self.transparency().unwrap_or(0.0)).map(Color::invert_alpha)
    }

    /// The transparency, when it is from 0 to 1.
    pub(crate) fn transparency(&self) -> Option<f64> {
        (0.0..=1.0)
            .contains(&self.scalars[1])
            .then(|| f64::from(self.scalars[1]))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DefaultStyles {
    pub(crate) model_key: u32,
    pub(crate) construction_key: u32,
}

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

/// The style records of a library, up to the first one that does not read,
/// the reason why the reading stops there, and how many UTF-16LE strings
/// contained malformed code units replaced with U+FFFD.
pub(crate) fn parse_library(bytes: &[u8]) -> (Vec<StyleRecord>, Option<String>, usize) {
    let mut pos = 0usize;
    let mut records = Vec::new();
    let mut bad_utf16 = 0usize;
    while pos < bytes.len() {
        match parse_record(bytes, pos, &mut bad_utf16) {
            Ok((record, next)) => {
                records.push(record);
                pos = next;
            }
            Err(error) => return (records, Some(error), bad_utf16),
        }
    }
    (records, None, bad_utf16)
}

fn parse_record(
    bytes: &[u8],
    start: usize,
    bad_utf16: &mut usize,
) -> Result<(StyleRecord, usize), String> {
    let end = start
        .checked_add(hdr::LEN)
        .ok_or_else(|| format!("style header overflow at {start}"))?;
    let head = bytes
        .get(start..end)
        .ok_or_else(|| format!("short style header at {start}/{}", bytes.len()))?;
    let (Some(&version), Some(&form @ (1 | 2))) = (head.get(hdr::VERSION), head.get(hdr::FORM))
    else {
        return Err(format!("invalid style record header at {start}"));
    };
    if head.get(hdr::MAGIC..HDR_MAGIC_END) != Some(&hdr::MAGIC_VALUE) {
        return Err(format!("invalid style record header at {start}"));
    }
    let five = read_u32(bytes, field_at(start, hdr::TAG)?)?;
    if five != hdr::TAG_VALUE {
        return Err(format!("unexpected style record tag {five} at {start}"));
    }
    let kind = read_u32(bytes, field_at(start, hdr::KIND)?)?;
    let key = read_u32(bytes, field_at(start, hdr::KEY)?)?;
    let (name, mut p) = crate::counted_span(bytes, field_at(start, hdr::NAME_UNITS)?, 2)
        .ok_or_else(|| format!("truncated style name at {end}"))?;
    let name = decode_utf16le_trimmed(name, bad_utf16)?;

    // 16 opaque bytes, five RGBA colour vectors (80 bytes), four scalars (16 bytes), one u32.
    let fixed_end = p
        .checked_add(116)
        .ok_or_else(|| format!("style fixed payload overflow at {p}"))?;
    if fixed_end > bytes.len() {
        return Err(format!("truncated style fixed payload at {p}"));
    }
    p = field_at(p, 16)?;
    let mut colors = [[0.0f32; 4]; 5];
    for color in &mut colors {
        for component in color.iter_mut() {
            *component = read_f32(bytes, p)?;
            p = field_at(p, 4)?;
        }
    }
    let mut scalars = [0.0f32; 4];
    for scalar in &mut scalars {
        *scalar = read_f32(bytes, p)?;
        p = field_at(p, 4)?;
    }
    p = field_at(p, 4)?;

    let mut images = Vec::new();
    if form == 2 {
        for slot in 0..4 {
            if version == 0 && slot == 3 && matches!(read_u32(bytes, p), Ok(16 | 20)) {
                break;
            }
            p = texture_slot(bytes, p, version, false, &mut images, bad_utf16)?;
        }
        while !has_common_sig(bytes, p, COMMON_OFFSET)
            && !has_common_sig(bytes, p, COMMON_SHORT_OFFSET)
        {
            if p.checked_add(16).is_none_or(|limit| limit > bytes.len()) {
                return Err(format!("missing style common header at {p}"));
            }
            p = skip_counted_block(bytes, p)?;
        }
    } else if !has_common_sig(bytes, p, COMMON_OFFSET)
        && !has_common_sig(bytes, p, COMMON_SHORT_OFFSET)
    {
        p = texture_slot(bytes, p, version, true, &mut images, bad_utf16)?;
    }

    if !has_common_sig(bytes, p, COMMON_OFFSET) && has_common_sig(bytes, p, COMMON_SHORT_OFFSET) {
        p = p
            .checked_sub(4)
            .ok_or_else(|| format!("short style common header at {p}"))?;
    }
    if !has_common_sig(bytes, p, COMMON_OFFSET) {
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
                p = texture_slot(bytes, p, version, true, &mut images, bad_utf16)?;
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
                            p = image_path(bytes, p, 56, &mut images, bad_utf16)?;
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

    while bytes.get(p).is_some_and(|&byte| byte != RECORD_END) {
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
            images,
        },
        field_at(p, 1)?,
    ))
}

fn has_common_sig(bytes: &[u8], at: usize, offset: usize) -> bool {
    let Some(start) = at.checked_add(offset) else {
        return false;
    };
    let Some(end) = start.checked_add(COMMON_SIG.len()) else {
        return false;
    };
    bytes
        .get(start..end)
        .is_some_and(|slice| slice == COMMON_SIG)
}

fn texture_slot(
    bytes: &[u8],
    at: usize,
    version: u8,
    allow_zero: bool,
    images: &mut Vec<String>,
    bad_utf16: &mut usize,
) -> Result<usize, String> {
    let tag = read_u32(bytes, at)?;
    let p = field_at(at, 4)?;
    match tag {
        24 => p
            .checked_add(24)
            .filter(|&limit| limit <= bytes.len())
            .ok_or_else(|| format!("truncated empty texture slot at {at}")),
        0 if version == 0 || allow_zero => Ok(p),
        1 | 2 => image_path(bytes, p, 4, images, bad_utf16),
        other => Err(format!("unknown texture slot tag {other} at {at}")),
    }
}

/// Adds the image path of the slot at `at` to `images`. Returns the offset
/// after the path and the `tail` bytes that follow it.
fn image_path(
    bytes: &[u8],
    at: usize,
    tail: usize,
    images: &mut Vec<String>,
    bad_utf16: &mut usize,
) -> Result<usize, String> {
    let (path, end) = at
        .checked_add(72)
        .and_then(|count_at| crate::counted_span(bytes, count_at, 2))
        .and_then(|(path, end)| Some((path, end.checked_add(tail)?)))
        .filter(|&(_, end)| end <= bytes.len())
        .ok_or_else(|| format!("truncated image slot at {at}"))?;
    images.push(decode_utf16le_trimmed(path, bad_utf16)?);
    Ok(end)
}

fn skip_counted_block(bytes: &[u8], at: usize) -> Result<usize, String> {
    crate::counted_span(bytes, at, 1)
        .map(|(_, end)| end)
        .ok_or_else(|| format!("truncated counted block at {at}"))
}

fn decode_utf16le_trimmed(bytes: &[u8], bad_utf16: &mut usize) -> Result<String, String> {
    let (text, replaced) = utf16le_checked(bytes);
    if replaced {
        *bad_utf16 = bad_utf16
            .checked_add(1)
            .ok_or("malformed text count overflow")?;
    }
    Ok(text.trim_end_matches('\0').trim().to_owned())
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
    out.extend_from_slice(&4u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&COMMON_SIG);
    out.extend_from_slice(&[0u8; 76]);
    out.extend_from_slice(&4u32.to_le_bytes());
    out.extend_from_slice(&[1, 2, 3, 4]);
    out.push(RECORD_END);
    out
}

#[cfg(test)]
mod tests {
    use super::{parse_library, synthetic_face_style};

    #[test]
    fn malformed_utf16_style_name_counts_bad_utf16() {
        let mut bytes = synthetic_face_style(7, "A", [1.0, 0.0, 0.0, 1.0], 0.0);
        // Overwrite the first UTF-16LE code unit of the style name (after 16-byte header + 4-byte count) with 0xD800.
        bytes[20..22].copy_from_slice(&0xD800_u16.to_le_bytes());
        let (records, error, bad_utf16) = parse_library(&bytes);
        assert!(error.is_none(), "unexpected parse error: {error:?}");
        assert_eq!(records.len(), 1);
        assert_eq!(bad_utf16, 1);
    }

    #[test]
    fn truncated_and_bogus_name_lengths_stop_without_panicking() {
        let mut bytes = synthetic_face_style(7, "A", [1.0, 0.0, 0.0, 1.0], 0.0);
        for end in 0..bytes.len() {
            let (_, _, _) = parse_library(&bytes[..end]);
        }
        bytes[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
        let (records, error, _) = parse_library(&bytes);
        assert!(records.is_empty());
        assert!(error.is_some());
    }
}
