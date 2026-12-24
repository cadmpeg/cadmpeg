// SPDX-License-Identifier: Apache-2.0
//! Text, font, alignment, colour-map, and style parsing for HOOPS drawings.

use cadmpeg_core::decode::View;
use cadmpeg_ir::pmi::{HorizontalAnchor, TextAnchor, VerticalAnchor};

use super::super::tree::latin1;
use super::super::walk::{NamedStyle, TextFont, TextRegion};
use super::geometry::{read_xy_f32, Affine2D};

/// Size unit code for object-space metres in observed streams.
const SIZE_UNIT_OBJECT_METRES: u8 = 6;
/// Standard HSF size unit code for object-space units.
const SIZE_UNIT_OBJECT: u8 = 0;
/// Alignment byte observed across drawing writers for left-baseline placement.
const ALIGN_LEFT_BASELINE: u8 = 0xa5;
/// Mask bits skipped as byte-extension flags in HSF colour masks.
const COLOUR_EXTENSION_MASK: u32 = 0x0080_8080;
/// Minimum baseline or direction vector length (mm) for text rotation.
const MIN_DIRECTION_LEN: f64 = 1.0e-12;
/// Face colour slot bit.
const SLOT_FACE: u32 = 0x01;
/// Line colour slot bit.
const SLOT_LINE: u32 = 0x02;
/// Edge colour slot bit.
const SLOT_EDGE: u32 = 0x04;
/// Text colour slot bit.
const SLOT_TEXT: u32 = 0x08;

/// Decoded `TextFont` (`F`) fields relevant to drawing text.
#[derive(Debug, Default, Clone)]
pub(super) struct DecodedFont {
    pub(super) family: Option<String>,
    pub(super) height_mm: Option<f64>,
    pub(super) rotation_rad: Option<f64>,
}

/// Strictly decodes an HSF text payload according to its encoding byte.
/// Never inserts replacement characters for malformed Unicode.
pub(super) fn decode_text_strict(encoding: Option<u8>, bytes: &[u8]) -> Option<String> {
    match encoding {
        None if bytes.is_ascii() => std::str::from_utf8(bytes).ok().map(str::to_owned),
        None => None,
        Some(0) => Some(latin1(bytes)),
        Some(5 | 8) => {
            if !bytes.len().is_multiple_of(2) {
                return None;
            }
            let mut view = View::over_retained(bytes);
            let units = std::iter::from_fn(|| view.u16_le());
            char::decode_utf16(units)
                .collect::<Result<String, _>>()
                .ok()
        }
        Some(6) => {
            if !bytes.len().is_multiple_of(4) {
                return None;
            }
            let mut view = View::over_retained(bytes);
            std::iter::from_fn(|| view.u32_le())
                .map(char::from_u32)
                .collect()
        }
        Some(10) => std::str::from_utf8(bytes).ok().map(str::to_owned),
        Some(_) => None,
    }
}

/// Parses the operands of an HSF `TextFont` (`F`) record, merging into `base`.
pub(super) fn apply_text_font(font: &TextFont<'_>, version: (u16, u16), base: &mut DecodedFont) {
    let mut view = View::over_retained(font.operands);
    let enabled = font.mask & font.value;
    if enabled & 1 != 0 {
        let Some(len) = view.u8() else { return };
        let Some(name_bytes) = view.take(usize::from(len)) else {
            return;
        };
        let family = latin1(name_bytes).trim().to_owned();
        if !family.is_empty() {
            base.family = Some(family);
        }
    }
    if enabled & 2 != 0 {
        let Some(size) = view.f32_le() else { return };
        let Some(units) = view.u8() else { return };
        if matches!(units, SIZE_UNIT_OBJECT | SIZE_UNIT_OBJECT_METRES)
            && size.is_finite()
            && size > 0.0
        {
            base.height_mm = Some(f64::from(size) * super::super::shape::MILLIMETRES_PER_METRE);
        }
    }
    if enabled & 4 != 0 && view.take(5).is_none() {
        return;
    }
    if enabled & 8 != 0 && view.take(1).is_none() {
        return;
    }
    if enabled & 16 != 0 {
        let Some(degrees) = view.f32_le() else { return };
        if degrees.is_finite() {
            base.rotation_rad = Some(f64::from(degrees).to_radians());
        }
    }
    // Skip remaining optional operands that do not affect height/family/rotation.
    for (bit, len) in [
        (32_u32, 4_usize),
        (64, 4),
        (256, 5),
        (512, 4),
        (0x1_0000, 5),
        (0x20_0000, 1),
    ] {
        if enabled & bit != 0 && view.take(len).is_none() {
            return;
        }
    }
    let ext_len = if version >= (13, 25) { 6 } else { 1 };
    for bit in [0x10_0000_u32, 0x40_0000] {
        if font.mask & bit != 0 && view.take(ext_len).is_none() {
            return;
        }
    }
}

/// Maps an HSF `TextAlignment` byte to a CADIR [`TextAnchor`].
pub(super) fn decode_alignment(byte: u8) -> Option<TextAnchor> {
    if byte == ALIGN_LEFT_BASELINE {
        return Some(TextAnchor {
            horizontal: HorizontalAnchor::Left,
            vertical: VerticalAnchor::Baseline,
        });
    }
    let high = byte >> 4;
    if high > 3 {
        return None;
    }
    let (horizontal, vertical) = match byte & 0x0f {
        0 => (HorizontalAnchor::Left, VerticalAnchor::Bottom),
        1 => (HorizontalAnchor::Left, VerticalAnchor::Top),
        2 => (HorizontalAnchor::Left, VerticalAnchor::Middle),
        3 => (HorizontalAnchor::Right, VerticalAnchor::Bottom),
        4 => (HorizontalAnchor::Right, VerticalAnchor::Top),
        5 => (HorizontalAnchor::Right, VerticalAnchor::Middle),
        6 => (HorizontalAnchor::Center, VerticalAnchor::Bottom),
        7 => (HorizontalAnchor::Center, VerticalAnchor::Top),
        8 => (HorizontalAnchor::Center, VerticalAnchor::Middle),
        _ => return None,
    };
    Some(TextAnchor {
        horizontal,
        vertical,
    })
}

/// Derives text rotation (radians) in sheet frame from the text region points
/// when present, falling back to the font's rotation field.
pub(super) fn text_rotation(
    region: Option<&TextRegion<'_>>,
    font_rotation_rad: Option<f64>,
    transform: Affine2D,
) -> Option<f64> {
    if let Some(region) = region {
        if region.point_count >= 2 {
            if let Some(pts) = read_xy_f32(region.points) {
                if let [p0, p1, ..] = pts.as_slice() {
                    if let Some([dx, dy]) = transform.vector_mm(p1[0] - p0[0], p1[1] - p0[1]) {
                        if f64::hypot(dx, dy) > MIN_DIRECTION_LEN {
                            return Some(dy.atan2(dx));
                        }
                    }
                }
            }
        }
    }
    let base = font_rotation_rad?;
    let [dx, dy] = transform.vector_mm(base.cos(), base.sin())?;
    (f64::hypot(dx, dy) > MIN_DIRECTION_LEN).then(|| dy.atan2(dx))
}

/// Parses an RGB colour map (`0x0c`) payload when `format == 0`.
pub(super) fn decode_colour_map(format: u8, count: u32, colours: &[u8]) -> Option<Vec<[u8; 3]>> {
    if format != 0 {
        return None;
    }
    let n = usize::try_from(count).ok()?;
    if colours.len() < n * 3 {
        return None;
    }
    let mut table = Vec::with_capacity(n);
    for triple in colours[..n * 3].chunks_exact(3) {
        table.push([triple[0], triple[1], triple[2]]);
    }
    Some(table)
}

/// Formats a `NamedStyle` (line or edge pattern) for attribute storage.
pub(super) fn format_named_style(style: NamedStyle<'_>) -> String {
    match style {
        NamedStyle::Name(bytes) => latin1(bytes),
        NamedStyle::Index(index) => format!("index:{index}"),
    }
}

/// Applies an RGB colour to inherited line/edge/face/text colour slots.
pub(super) fn apply_colour(
    mask: u32,
    rgb: [u8; 3],
    line_rgb: &mut Option<[u8; 3]>,
    text_rgb: &mut Option<[u8; 3]>,
) {
    let geom = mask & !COLOUR_EXTENSION_MASK;
    if geom == 0 || geom & (SLOT_LINE | SLOT_EDGE | SLOT_FACE) != 0 {
        *line_rgb = Some(rgb);
    }
    if geom == 0 || geom & SLOT_TEXT != 0 {
        *text_rgb = Some(rgb);
    }
}
