// SPDX-License-Identifier: Apache-2.0
//! Version-selected, payload-relative byte layouts for Vectorworks sheet,
//! viewport, annotation, style, bitmap, and worksheet records.
//!
//! All offsets are measured from the start of a record's payload (after the
//! `0x48`-byte header in format versions `195`/`199` or the `0x50`-byte header
//! in format versions `203..=232`).

use cadmpeg_core::decode::View;

/// Common payload-relative offset of the 2D plan bounding box
/// `(top, left, bottom, right)` (`[f64; 4]` LE) on drawn records.
pub(super) const BBOX_OFF: usize = 0x18;

/// Payload-relative offsets for a `type 122` viewport record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ViewportLayout {
    pub(super) sheet_matrix: usize,
    pub(super) offset_yx: usize,
    pub(super) title: usize,
    pub(super) view_matrix: usize,
    pub(super) bg_render: usize,
    pub(super) fg_render: usize,
    pub(super) scale: usize,
    pub(super) vis_counts: usize,
}

/// Payload-relative offsets for a `type 10` text record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TextLayout {
    pub(super) char_count: usize,
    pub(super) transform6: usize,
    pub(super) v_align: usize,
    pub(super) h_align: usize,
    pub(super) line_count: usize,
    pub(super) run_size: usize,
    pub(super) run_font_off: usize,
    pub(super) run_size_is_f64: bool,
}

/// Payload-relative offsets for a `type 63` dimension record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct DimensionLayout {
    pub(super) kind: usize,
    pub(super) points: usize,
}

/// Payload-relative offsets for a `type 14` placed bitmap record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct BitmapLayout {
    pub(super) matrix: usize,
    pub(super) image: usize,
}

/// Payload-relative offsets for a `type 18` worksheet record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct WorksheetLayout {
    pub(super) dims: usize,
    pub(super) slot_table: usize,
}

/// Payload-relative offsets for a `type 66` hatch record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct HatchLayout {
    pub(super) level_count: usize,
    pub(super) levels: usize,
}

/// Return the viewport layout for `format_version`, or `None` if unverified.
pub(super) fn viewport_layout(format_version: u32) -> Option<ViewportLayout> {
    match format_version {
        195 | 199 | 203 => Some(ViewportLayout {
            sheet_matrix: 0x38,
            offset_yx: 0x80,
            title: 0xdc,
            view_matrix: 0x1e4,
            bg_render: 0x244,
            fg_render: 0x246,
            scale: 0x278,
            vis_counts: 0x2e6,
        }),
        210 | 214 | 217 => Some(ViewportLayout {
            sheet_matrix: 0x3c,
            offset_yx: 0x84,
            title: 0xe0,
            view_matrix: 0x1e8,
            bg_render: 0x248,
            fg_render: 0x24a,
            scale: 0x27c,
            vis_counts: 0x2ea,
        }),
        220 => Some(ViewportLayout {
            sheet_matrix: 0x3c,
            offset_yx: 0x84,
            title: 0xe0,
            view_matrix: 0x1e8,
            bg_render: 0x248,
            fg_render: 0x24a,
            scale: 0x27c,
            vis_counts: 0x2ee,
        }),
        223 => Some(ViewportLayout {
            sheet_matrix: 0x3c,
            offset_yx: 0x84,
            title: 0xe0,
            view_matrix: 0x1e8,
            bg_render: 0x248,
            fg_render: 0x24a,
            scale: 0x28e,
            vis_counts: 0x300,
        }),
        228 | 232 => Some(ViewportLayout {
            sheet_matrix: 0x3c,
            offset_yx: 0x84,
            title: 0xe0,
            view_matrix: 0x1ee,
            bg_render: 0x24e,
            fg_render: 0x250,
            scale: 0x294,
            vis_counts: 0x306,
        }),
        _ => None,
    }
}

/// Return the text layout for `format_version`, or `None` if unverified.
pub(super) fn text_layout(format_version: u32) -> Option<TextLayout> {
    match format_version {
        195 | 199 | 203 => Some(TextLayout {
            char_count: 0x52,
            transform6: 0x54,
            v_align: 0x94,
            h_align: 0x95,
            line_count: 0xac,
            run_size: 26,
            run_font_off: 4,
            run_size_is_f64: false,
        }),
        210 => Some(TextLayout {
            char_count: 0x56,
            transform6: 0x58,
            v_align: 0x98,
            h_align: 0x99,
            line_count: 0xb0,
            run_size: 26,
            run_font_off: 4,
            run_size_is_f64: false,
        }),
        214 | 217 | 220 | 223 | 228 | 232 => Some(TextLayout {
            char_count: 0x56,
            transform6: 0x58,
            v_align: 0x98,
            h_align: 0x99,
            line_count: 0xb0,
            run_size: 38,
            run_font_off: 16,
            run_size_is_f64: true,
        }),
        _ => None,
    }
}

/// Return the dimension layout for `format_version`, or `None` if unverified.
pub(super) fn dimension_layout(format_version: u32) -> Option<DimensionLayout> {
    match format_version {
        195 | 199 | 203 => Some(DimensionLayout {
            kind: 0x48,
            points: 0x4a,
        }),
        210 | 214 | 217 | 220 | 223 | 228 | 232 => Some(DimensionLayout {
            kind: 0x4c,
            points: 0x4e,
        }),
        _ => None,
    }
}

/// Return the placed bitmap layout for `format_version`, or `None` if unverified.
pub(super) fn bitmap_layout(format_version: u32) -> Option<BitmapLayout> {
    match format_version {
        195 | 199 | 203 => Some(BitmapLayout {
            matrix: 0x38,
            image: 316,
        }),
        210 | 214 | 217 | 220 | 223 | 228 | 232 => Some(BitmapLayout {
            matrix: 0x3c,
            image: 320,
        }),
        _ => None,
    }
}

/// Return the worksheet layout for `format_version`, or `None` if unverified.
pub(super) fn worksheet_layout(format_version: u32) -> Option<WorksheetLayout> {
    match format_version {
        203 => Some(WorksheetLayout {
            dims: 0x6c,
            slot_table: 0x1d6,
        }),
        210 | 214 | 217 | 220 | 223 | 228 | 232 => Some(WorksheetLayout {
            dims: 0x70,
            slot_table: 0x1da,
        }),
        _ => None,
    }
}

/// Return the hatch layout for `format_version`, or `None` if unverified.
pub(super) fn hatch_layout(format_version: u32) -> Option<HatchLayout> {
    match format_version {
        195 | 199 => Some(HatchLayout {
            level_count: 4,
            levels: 8,
        }),
        203 | 210 | 214 | 217 | 220 | 223 | 228 | 232 => Some(HatchLayout {
            level_count: 6,
            levels: 8,
        }),
        _ => None,
    }
}

/// Read a little-endian `u16` at `off` from `payload`.
pub(super) fn u16_at(payload: &[u8], off: usize) -> Option<u16> {
    View::u16_le_at(payload, off)
}

/// Read a little-endian `i16` at `off` from `payload`.
pub(super) fn i16_at(payload: &[u8], off: usize) -> Option<i16> {
    View::i16_le_at(payload, off)
}

/// Read a little-endian `u32` at `off` from `payload`.
pub(super) fn u32_at(payload: &[u8], off: usize) -> Option<u32> {
    View::u32_le_at(payload, off)
}

/// Read a little-endian `f64` at `off` from `payload`.
pub(super) fn f64_at(payload: &[u8], off: usize) -> Option<f64> {
    View::f64_le_at(payload, off)
}

/// Axis-aligned 2D plan bounding box decoded from `(top, left, bottom, right)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct BBox2 {
    pub(super) top: f64,
    pub(super) left: f64,
    pub(super) bottom: f64,
    pub(super) right: f64,
}

impl BBox2 {
    /// Read a valid, finite, non-sentinel bounding box at [`BBOX_OFF`].
    /// Empty containers store `[-f64::MAX, f64::MAX, f64::MAX, -f64::MAX]`.
    pub(super) fn read(payload: &[u8]) -> Option<Self> {
        let top = f64_at(payload, BBOX_OFF)?;
        let left = f64_at(payload, BBOX_OFF + 8)?;
        let bottom = f64_at(payload, BBOX_OFF + 16)?;
        let right = f64_at(payload, BBOX_OFF + 24)?;
        if !top.is_finite() || !left.is_finite() || !bottom.is_finite() || !right.is_finite() {
            return None;
        }
        if right <= left || top <= bottom {
            return None;
        }
        if top.abs() > 1.0e100
            || left.abs() > 1.0e100
            || bottom.abs() > 1.0e100
            || right.abs() > 1.0e100
        {
            return None;
        }
        Some(Self {
            top,
            left,
            bottom,
            right,
        })
    }

    pub(super) fn center(self) -> [f64; 2] {
        [
            f64::midpoint(self.left, self.right),
            f64::midpoint(self.bottom, self.top),
        ]
    }
}

/// Read a 3x3 row-major matrix of `f64` values at `off`.
pub(super) fn matrix3_at(payload: &[u8], off: usize) -> Option<[f64; 9]> {
    let mut out = [0.0; 9];
    for (i, slot) in out.iter_mut().enumerate() {
        let v = f64_at(payload, off + i * 8)?;
        if !v.is_finite() {
            return None;
        }
        *slot = v;
    }
    Some(out)
}

/// Whether `m` (row-major 3x3) is orthonormal within `1e-4`.
pub(super) fn is_orthonormal(m: [f64; 9]) -> bool {
    let rows = [[m[0], m[1], m[2]], [m[3], m[4], m[5]], [m[6], m[7], m[8]]];
    for i in 0..3 {
        let norm2 = rows[i][0] * rows[i][0] + rows[i][1] * rows[i][1] + rows[i][2] * rows[i][2];
        if (norm2 - 1.0).abs() > 1.0e-4 {
            return false;
        }
        for j in (i + 1)..3 {
            let dot = rows[i][0] * rows[j][0] + rows[i][1] * rows[j][1] + rows[i][2] * rows[j][2];
            if dot.abs() > 1.0e-4 {
                return false;
            }
        }
    }
    true
}

/// Decode a UTF-16LE byte slice (even length) into a `String`, replacing
/// unpaired surrogates only if rejected returns `None`.
pub(super) fn decode_utf16le_strict(bytes: &[u8]) -> Option<String> {
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let units = (0..bytes.len() / 2).filter_map(|i| View::u16_le_at(bytes, i * 2));
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .ok()
}

/// Decode a NUL-terminated UTF-16LE string from a fixed-capacity slot,
/// rejecting control characters below `0x20` (other than empty).
pub(super) fn decode_utf16le_cstr_printable(bytes: &[u8]) -> Option<String> {
    let mut out = String::new();
    let mut units = Vec::new();
    for i in 0..(bytes.len() / 2) {
        let u = View::u16_le_at(bytes, i * 2)?;
        if u == 0 {
            break;
        }
        units.push(u);
    }
    if units.is_empty() {
        return None;
    }
    for ch in char::decode_utf16(units) {
        let ch = ch.ok()?;
        if ch < ' ' {
            return None;
        }
        out.push(ch);
    }
    let trimmed = out.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// Identify PNG or JPEG image bytes by magic prefix.
pub(super) fn image_media_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else {
        None
    }
}

/// Trim trailing pad bytes after a known PNG `IEND` chunk or JPEG `EOI` marker
/// when present at the very tail of an embedded image slice (within 16 bytes).
pub(crate) fn trim_image_tail<'a>(bytes: &'a [u8], media_type: &str) -> &'a [u8] {
    if media_type == "image/png" {
        const IEND: &[u8] = b"IEND\xae\x42\x60\x82";
        if let Some(pos) = memchr::memmem::rfind(bytes, IEND) {
            let end = pos + IEND.len();
            if bytes.len() - end <= 16 {
                return &bytes[..end];
            }
        }
    } else if media_type == "image/jpeg" {
        let back_limit = if bytes.len() > 16 {
            bytes.len() - 16
        } else {
            0
        };
        for end in (back_limit + 2..=bytes.len()).rev() {
            if bytes[end - 2] == 0xff && bytes[end - 1] == 0xd9 {
                return &bytes[..end];
            }
        }
    }
    bytes
}

/// Check if an optional 16-byte `dexa` metadata header sits at `start`,
/// returning the adjusted image byte start offset.
pub(super) fn skip_dexa_prefix(payload: &[u8], start: usize) -> usize {
    if start + 16 <= payload.len()
        && &payload[start..start + 4] == b"\x00\x00\x00\x0c"
        && &payload[start + 4..start + 8] == b"dexa"
    {
        start + 16
    } else {
        start
    }
}
