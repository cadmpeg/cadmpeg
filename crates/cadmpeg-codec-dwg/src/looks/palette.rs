// SPDX-License-Identifier: Apache-2.0
//! Standard `AutoCAD` Color Index (ACI) RGB palette, lineweights,
//! transparency decoding, and `ByLayer`/`ByBlock` resolution along an insert
//! chain.

use std::collections::HashMap;

use cadmpeg_ir::topology::Color;

use crate::bits::DwgColor;
use crate::model::{DwgDatabase, LayerEntry};

/// Default ACI foreground color when `ByBlock` resolves at top level (ACI 7).
pub(crate) const DEFAULT_FOREGROUND_RGB: [u8; 3] = [0xFF, 0xFF, 0xFF];

/// Default ACI palette entry count (`0..=255`).
pub(crate) const ACI_COUNT: usize = 256;

/// `AutoCAD` lineweight code representing `ByLayer`.
pub(crate) const LW_BYLAYER: u8 = 29;
/// `AutoCAD` lineweight code representing `ByBlock`.
pub(crate) const LW_BYBLOCK: u8 = 30;
/// `AutoCAD` lineweight code representing `LWDEFAULT`.
pub(crate) const LW_DEFAULT: u8 = 31;
/// Fallback default lineweight in hundredths of a millimetre (`0.25 mm`).
pub(crate) const DEFAULT_LINEWEIGHT_HUNDREDTHS_MM: i16 = 25;

/// Standard `AutoCAD` Color Index (ACI) RGB values for indices `0..=255`.
///
/// Indices `0` (`ByBlock`) and `256` (`ByLayer`) are inheritance markers;
/// entry `0` holds black `[0, 0, 0]`. Entries `1..=9` are the named primary
/// and gray colors, `10..=249` cover 24 hue families across 5 brightness and
/// 2 saturation steps, and `250..=255` are the six neutral grays.
pub(crate) const ACI_PALETTE: [[u8; 3]; ACI_COUNT] = [
    [0x00, 0x00, 0x00],
    [0xFF, 0x00, 0x00],
    [0xFF, 0xFF, 0x00],
    [0x00, 0xFF, 0x00],
    [0x00, 0xFF, 0xFF],
    [0x00, 0x00, 0xFF],
    [0xFF, 0x00, 0xFF],
    [0xFF, 0xFF, 0xFF],
    [0x80, 0x80, 0x80],
    [0xC0, 0xC0, 0xC0],
    [0xFF, 0x00, 0x00],
    [0xFF, 0x7F, 0x7F],
    [0xA5, 0x00, 0x00],
    [0xA5, 0x52, 0x52],
    [0x7F, 0x00, 0x00],
    [0x7F, 0x3F, 0x3F],
    [0x4C, 0x00, 0x00],
    [0x4C, 0x26, 0x26],
    [0x26, 0x00, 0x00],
    [0x26, 0x13, 0x13],
    [0xFF, 0x3F, 0x00],
    [0xFF, 0x9F, 0x7F],
    [0xA5, 0x29, 0x00],
    [0xA5, 0x67, 0x52],
    [0x7F, 0x1F, 0x00],
    [0x7F, 0x4F, 0x3F],
    [0x4C, 0x13, 0x00],
    [0x4C, 0x2F, 0x26],
    [0x26, 0x09, 0x00],
    [0x26, 0x17, 0x13],
    [0xFF, 0x7F, 0x00],
    [0xFF, 0xBF, 0x7F],
    [0xA5, 0x52, 0x00],
    [0xA5, 0x7C, 0x52],
    [0x7F, 0x3F, 0x00],
    [0x7F, 0x5F, 0x3F],
    [0x4C, 0x26, 0x00],
    [0x4C, 0x39, 0x26],
    [0x26, 0x13, 0x00],
    [0x26, 0x1C, 0x13],
    [0xFF, 0xBF, 0x00],
    [0xFF, 0xDF, 0x7F],
    [0xA5, 0x7C, 0x00],
    [0xA5, 0x91, 0x52],
    [0x7F, 0x5F, 0x00],
    [0x7F, 0x6F, 0x3F],
    [0x4C, 0x39, 0x00],
    [0x4C, 0x42, 0x26],
    [0x26, 0x1C, 0x00],
    [0x26, 0x21, 0x13],
    [0xFF, 0xFF, 0x00],
    [0xFF, 0xFF, 0x7F],
    [0xA5, 0xA5, 0x00],
    [0xA5, 0xA5, 0x52],
    [0x7F, 0x7F, 0x00],
    [0x7F, 0x7F, 0x3F],
    [0x4C, 0x4C, 0x00],
    [0x4C, 0x4C, 0x26],
    [0x26, 0x26, 0x00],
    [0x26, 0x26, 0x13],
    [0xBF, 0xFF, 0x00],
    [0xDF, 0xFF, 0x7F],
    [0x7C, 0xA5, 0x00],
    [0x91, 0xA5, 0x52],
    [0x5F, 0x7F, 0x00],
    [0x6F, 0x7F, 0x3F],
    [0x39, 0x4C, 0x00],
    [0x42, 0x4C, 0x26],
    [0x1C, 0x26, 0x00],
    [0x21, 0x26, 0x13],
    [0x7F, 0xFF, 0x00],
    [0xBF, 0xFF, 0x7F],
    [0x52, 0xA5, 0x00],
    [0x7C, 0xA5, 0x52],
    [0x3F, 0x7F, 0x00],
    [0x5F, 0x7F, 0x3F],
    [0x26, 0x4C, 0x00],
    [0x39, 0x4C, 0x26],
    [0x13, 0x26, 0x00],
    [0x1C, 0x26, 0x13],
    [0x3F, 0xFF, 0x00],
    [0x9F, 0xFF, 0x7F],
    [0x29, 0xA5, 0x00],
    [0x67, 0xA5, 0x52],
    [0x1F, 0x7F, 0x00],
    [0x4F, 0x7F, 0x3F],
    [0x13, 0x4C, 0x00],
    [0x2F, 0x4C, 0x26],
    [0x09, 0x26, 0x00],
    [0x17, 0x26, 0x13],
    [0x00, 0xFF, 0x00],
    [0x7F, 0xFF, 0x7F],
    [0x00, 0xA5, 0x00],
    [0x52, 0xA5, 0x52],
    [0x00, 0x7F, 0x00],
    [0x3F, 0x7F, 0x3F],
    [0x00, 0x4C, 0x00],
    [0x26, 0x4C, 0x26],
    [0x00, 0x26, 0x00],
    [0x13, 0x26, 0x13],
    [0x00, 0xFF, 0x3F],
    [0x7F, 0xFF, 0x9F],
    [0x00, 0xA5, 0x29],
    [0x52, 0xA5, 0x67],
    [0x00, 0x7F, 0x1F],
    [0x3F, 0x7F, 0x4F],
    [0x00, 0x4C, 0x13],
    [0x26, 0x4C, 0x2F],
    [0x00, 0x26, 0x09],
    [0x13, 0x58, 0x17],
    [0x00, 0xFF, 0x7F],
    [0x7F, 0xFF, 0xBF],
    [0x00, 0xA5, 0x52],
    [0x52, 0xA5, 0x7C],
    [0x00, 0x7F, 0x3F],
    [0x3F, 0x7F, 0x5F],
    [0x00, 0x4C, 0x26],
    [0x26, 0x4C, 0x39],
    [0x00, 0x26, 0x13],
    [0x13, 0x58, 0x1C],
    [0x00, 0xFF, 0xBF],
    [0x7F, 0xFF, 0xDF],
    [0x00, 0xA5, 0x7C],
    [0x52, 0xA5, 0x91],
    [0x00, 0x7F, 0x5F],
    [0x3F, 0x7F, 0x6F],
    [0x00, 0x4C, 0x39],
    [0x26, 0x4C, 0x42],
    [0x00, 0x26, 0x1C],
    [0x13, 0x58, 0x58],
    [0x00, 0xFF, 0xFF],
    [0x7F, 0xFF, 0xFF],
    [0x00, 0xA5, 0xA5],
    [0x52, 0xA5, 0xA5],
    [0x00, 0x7F, 0x7F],
    [0x3F, 0x7F, 0x7F],
    [0x00, 0x4C, 0x4C],
    [0x26, 0x4C, 0x4C],
    [0x00, 0x26, 0x26],
    [0x13, 0x58, 0x58],
    [0x00, 0xBF, 0xFF],
    [0x7F, 0xDF, 0xFF],
    [0x00, 0x7C, 0xA5],
    [0x52, 0x91, 0xA5],
    [0x00, 0x5F, 0x7F],
    [0x3F, 0x6F, 0x7F],
    [0x00, 0x39, 0x4C],
    [0x26, 0x42, 0x7E],
    [0x00, 0x1C, 0x26],
    [0x13, 0x58, 0x58],
    [0x00, 0x7F, 0xFF],
    [0x7F, 0xBF, 0xFF],
    [0x00, 0x52, 0xA5],
    [0x52, 0x7C, 0xA5],
    [0x00, 0x3F, 0x7F],
    [0x3F, 0x5F, 0x7F],
    [0x00, 0x26, 0x4C],
    [0x26, 0x39, 0x7E],
    [0x00, 0x13, 0x26],
    [0x13, 0x1C, 0x58],
    [0x00, 0x3F, 0xFF],
    [0x7F, 0x9F, 0xFF],
    [0x00, 0x29, 0xA5],
    [0x52, 0x67, 0xA5],
    [0x00, 0x1F, 0x7F],
    [0x3F, 0x4F, 0x7F],
    [0x00, 0x13, 0x4C],
    [0x26, 0x2F, 0x7E],
    [0x00, 0x09, 0x26],
    [0x13, 0x17, 0x58],
    [0x00, 0x00, 0xFF],
    [0x7F, 0x7F, 0xFF],
    [0x00, 0x00, 0xA5],
    [0x52, 0x52, 0xA5],
    [0x00, 0x00, 0x7F],
    [0x3F, 0x3F, 0x7F],
    [0x00, 0x00, 0x4C],
    [0x26, 0x26, 0x7E],
    [0x00, 0x00, 0x26],
    [0x13, 0x13, 0x58],
    [0x3F, 0x00, 0xFF],
    [0x9F, 0x7F, 0xFF],
    [0x29, 0x00, 0xA5],
    [0x67, 0x52, 0xA5],
    [0x1F, 0x00, 0x7F],
    [0x4F, 0x3F, 0x7F],
    [0x13, 0x00, 0x4C],
    [0x2F, 0x26, 0x7E],
    [0x09, 0x00, 0x26],
    [0x17, 0x13, 0x58],
    [0x7F, 0x00, 0xFF],
    [0xBF, 0x7F, 0xFF],
    [0x52, 0x00, 0xA5],
    [0x7C, 0x52, 0xA5],
    [0x3F, 0x00, 0x7F],
    [0x5F, 0x3F, 0x7F],
    [0x26, 0x00, 0x4C],
    [0x39, 0x26, 0x7E],
    [0x13, 0x00, 0x26],
    [0x1C, 0x13, 0x58],
    [0xBF, 0x00, 0xFF],
    [0xDF, 0x7F, 0xFF],
    [0x7C, 0x00, 0xA5],
    [0x91, 0x52, 0xA5],
    [0x5F, 0x00, 0x7F],
    [0x6F, 0x3F, 0x7F],
    [0x39, 0x00, 0x4C],
    [0x42, 0x26, 0x4C],
    [0x1C, 0x00, 0x26],
    [0x58, 0x13, 0x58],
    [0xFF, 0x00, 0xFF],
    [0xFF, 0x7F, 0xFF],
    [0xA5, 0x00, 0xA5],
    [0xA5, 0x52, 0xA5],
    [0x7F, 0x00, 0x7F],
    [0x7F, 0x3F, 0x7F],
    [0x4C, 0x00, 0x4C],
    [0x4C, 0x26, 0x4C],
    [0x26, 0x00, 0x26],
    [0x58, 0x13, 0x58],
    [0xFF, 0x00, 0xBF],
    [0xFF, 0x7F, 0xDF],
    [0xA5, 0x00, 0x7C],
    [0xA5, 0x52, 0x91],
    [0x7F, 0x00, 0x5F],
    [0x7F, 0x3F, 0x6F],
    [0x4C, 0x00, 0x39],
    [0x4C, 0x26, 0x42],
    [0x26, 0x00, 0x1C],
    [0x58, 0x13, 0x58],
    [0xFF, 0x00, 0x7F],
    [0xFF, 0x7F, 0xBF],
    [0xA5, 0x00, 0x52],
    [0xA5, 0x52, 0x7C],
    [0x7F, 0x00, 0x3F],
    [0x7F, 0x3F, 0x5F],
    [0x4C, 0x00, 0x26],
    [0x4C, 0x26, 0x39],
    [0x26, 0x00, 0x13],
    [0x58, 0x13, 0x1C],
    [0xFF, 0x00, 0x3F],
    [0xFF, 0x7F, 0x9F],
    [0xA5, 0x00, 0x29],
    [0xA5, 0x52, 0x67],
    [0x7F, 0x00, 0x1F],
    [0x7F, 0x3F, 0x4F],
    [0x4C, 0x00, 0x13],
    [0x4C, 0x26, 0x2F],
    [0x26, 0x00, 0x09],
    [0x58, 0x13, 0x17],
    [0x33, 0x33, 0x33],
    [0x50, 0x50, 0x50],
    [0x69, 0x69, 0x69],
    [0x82, 0x82, 0x82],
    [0xBE, 0xBE, 0xBE],
    [0xFF, 0xFF, 0xFF],
];

/// Converts an ACI index (`0..=255`) to sRGB `[r, g, b]`.
pub(crate) fn aci_rgb(index: u8) -> [u8; 3] {
    ACI_PALETTE[usize::from(index)]
}

/// Maps a DWG 5-bit lineweight code (`0..=31`) to DXF hundredths of a
/// millimetre, or negative inheritance sentinels (`-1` `ByLayer`, `-2` `ByBlock`,
/// `-3` Default).
pub(crate) const fn lineweight_code_to_dxf(code: u8) -> i16 {
    match code & 0x1F {
        0 => 0,
        1 => 5,
        2 => 9,
        3 => 13,
        4 => 15,
        5 => 18,
        6 => 20,
        7 => 25,
        8 => 30,
        9 => 35,
        10 => 40,
        11 => 50,
        12 => 53,
        13 => 60,
        14 => 70,
        15 => 80,
        16 => 90,
        17 => 100,
        18 => 106,
        19 => 120,
        20 => 140,
        21 => 158,
        22 => 200,
        23 => 211,
        28 | 29 => -1,
        30 => -2,
        31 => -3,
        _ => 0,
    }
}

/// Maps a DWG lineweight code to millimetres when it states a concrete width.
pub(crate) fn lineweight_mm(code: u8) -> Option<f64> {
    let val = lineweight_code_to_dxf(code);
    (val >= 0).then(|| f64::from(val) / 100.0)
}

/// Decoded DWG transparency inheritance or explicit alpha (`0` clear, `255` opaque).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Transparency {
    ByLayer,
    ByBlock,
    ByEntity,
    Alpha(u8),
}

impl Transparency {
    /// Decodes the packed `ENC` transparency word (`method << 24 | alpha`).
    pub(crate) const fn from_raw(raw: u32) -> Self {
        let bytes = raw.to_le_bytes();
        match bytes[3] {
            0 => Self::ByLayer,
            1 => Self::ByBlock,
            2 => Self::Alpha(bytes[0]),
            3 => Self::ByEntity,
            _ => Self::ByLayer,
        }
    }
}

/// Effective resolved visual state of an entity or enclosing `INSERT`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResolvedLook {
    /// Effective sRGB color plus opacity (`a = 1.0` fully opaque).
    pub(crate) color: Color,
    /// Effective lineweight in millimetres, when concrete.
    pub(crate) lineweight_mm: Option<f64>,
    /// Effective opacity byte (`0` transparent .. `255` opaque).
    pub(crate) alpha: u8,
    /// Effective linetype handle (`None` means `Continuous`).
    pub(crate) ltype_handle: Option<u64>,
    /// Effective plot style handle, when explicitly assigned.
    pub(crate) plotstyle_handle: Option<u64>,
    /// Effective material handle, when explicitly assigned.
    pub(crate) material_handle: Option<u64>,
    /// True when the entity itself or its layer is hidden or frozen.
    pub(crate) hidden: bool,
    /// Optional color book metadata preserved from `ENC`/`CMC` or `DBCOLOR`.
    pub(crate) color_book: Option<String>,
    /// Optional named color preserved from `ENC`/`CMC` or `DBCOLOR`.
    pub(crate) color_name: Option<String>,
    /// True when the entity specified a `DBCOLOR` handle missing from the database.
    pub(crate) color_book_unresolved: bool,
}

impl Default for ResolvedLook {
    fn default() -> Self {
        let [r, g, b] = DEFAULT_FOREGROUND_RGB;
        Self {
            color: Color::from_rgba8(r, g, b, 0xFF),
            lineweight_mm: Some(f64::from(DEFAULT_LINEWEIGHT_HUNDREDTHS_MM) / 100.0),
            alpha: 0xFF,
            ltype_handle: None,
            plotstyle_handle: None,
            material_handle: None,
            hidden: false,
            color_book: None,
            color_name: None,
            color_book_unresolved: false,
        }
    }
}

/// Direct color specification extracted from a `DwgColor` word before
/// inheritance lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ColorSource {
    ByLayer,
    ByBlock,
    Rgb([u8; 3]),
    BookHandle,
    Aci(u8),
}

/// Classifies a [`DwgColor`] into an explicit RGB, ACI, color-book reference,
/// or inheritance marker (`ByLayer` / `ByBlock`).
pub(crate) fn classify_color(color: &DwgColor) -> ColorSource {
    if (color.flag & 0x40) != 0 {
        return ColorSource::BookHandle;
    }
    if let Some(rgb) = color.true_rgb() {
        return ColorSource::Rgb(rgb);
    }
    if (color.flag & 0x80) != 0 {
        let r = u8::try_from((color.rgb >> 16) & 0xFF).unwrap_or(0);
        let g = u8::try_from((color.rgb >> 8) & 0xFF).unwrap_or(0);
        let b = u8::try_from(color.rgb & 0xFF).unwrap_or(0);
        return ColorSource::Rgb([r, g, b]);
    }
    if color.is_bylayer() {
        return ColorSource::ByLayer;
    }
    if color.is_byblock() {
        return ColorSource::ByBlock;
    }
    if let Some(aci) = color.resolved_aci() {
        let idx = aci & 0x01FF;
        if idx == 256 {
            return ColorSource::ByLayer;
        }
        if idx == 0 {
            return ColorSource::ByBlock;
        }
        return ColorSource::Aci(u8::try_from(idx.min(255)).unwrap_or(7));
    }
    ColorSource::ByLayer
}

/// Resolves a single [`DwgColor`] to RGB without layer/insert inheritance,
/// using `dbcolors` when a color-book handle is present.
pub(crate) fn direct_rgb(
    color: &DwgColor,
    book_handle: Option<u64>,
    dbcolors: &HashMap<u64, DwgColor>,
) -> Option<[u8; 3]> {
    match classify_color(color) {
        ColorSource::Rgb(rgb) => Some(rgb),
        ColorSource::Aci(idx) => Some(aci_rgb(idx)),
        ColorSource::BookHandle => {
            let h = book_handle?;
            let entry = dbcolors.get(&h)?;
            if let Some(rgb) = entry.true_rgb() {
                Some(rgb)
            } else if (entry.flag & 0x80) != 0
                || entry.method_byte() == 0xC2
                || (entry.rgb & 0x00FF_FFFF) != 0
            {
                let r = u8::try_from((entry.rgb >> 16) & 0xFF).unwrap_or(0);
                let g = u8::try_from((entry.rgb >> 8) & 0xFF).unwrap_or(0);
                let b = u8::try_from(entry.rgb & 0xFF).unwrap_or(0);
                Some([r, g, b])
            } else if entry.index > 0 && entry.index < 256 {
                Some(aci_rgb(u8::try_from(entry.index).unwrap_or(7)))
            } else {
                None
            }
        }
        ColorSource::ByLayer | ColorSource::ByBlock => None,
    }
}

/// Per-entity visual attributes passed to [`resolve_entity_look`].
pub(crate) struct EntityLookInput<'a> {
    pub(crate) color: &'a DwgColor,
    pub(crate) color_book_handle: Option<u64>,
    pub(crate) ltype_flags: u8,
    pub(crate) ltype_handle: Option<u64>,
    pub(crate) linewt_code: Option<u8>,
    pub(crate) plotstyle_flags: u8,
    pub(crate) plotstyle_handle: Option<u64>,
    pub(crate) material_flags: u8,
    pub(crate) material_handle: Option<u64>,
    pub(crate) invisible: u16,
    pub(crate) layer: Option<&'a LayerEntry>,
}

/// Resolves an entity's visual attributes following `AutoCAD`'s inheritance
/// rule along an enclosing insert chain:
/// - Explicit attribute wins immediately.
/// - `ByBlock` inherits from `enclosing` (the innermost `INSERT`'s resolved look).
/// - `ByLayer` inherits from `layer`; inside an `INSERT`, an entity on layer
///   `"0"` inherits from `enclosing` instead of layer `"0"`.
pub(crate) fn resolve_entity_look(
    db: &DwgDatabase,
    input: &EntityLookInput<'_>,
    enclosing: Option<&ResolvedLook>,
    dbcolors: &HashMap<u64, DwgColor>,
) -> ResolvedLook {
    let EntityLookInput {
        color,
        color_book_handle,
        ltype_flags,
        ltype_handle,
        linewt_code,
        plotstyle_flags,
        plotstyle_handle,
        material_flags,
        material_handle,
        invisible,
        layer,
    } = *input;
    let on_layer_zero = layer.is_some_and(|l| l.name == "0");
    let default_look = ResolvedLook::default();
    let parent = enclosing.unwrap_or(&default_look);

    let layer_color_book_missing = layer
        .is_some_and(|l| classify_color(&l.color) == ColorSource::BookHandle)
        && layer
            .and_then(|l| direct_rgb(&l.color, None, dbcolors))
            .is_none();
    let layer_rgb = layer
        .and_then(|l| direct_rgb(&l.color, None, dbcolors))
        .unwrap_or(DEFAULT_FOREGROUND_RGB);

    let mut color_book_unresolved = false;
    let (rgb, color_name, color_book) = match classify_color(color) {
        ColorSource::Rgb(rgb) => (rgb, color.name.clone(), color.book_name.clone()),
        ColorSource::Aci(idx) => (aci_rgb(idx), color.name.clone(), color.book_name.clone()),
        ColorSource::BookHandle => {
            if let Some(entry) = color_book_handle.and_then(|h| dbcolors.get(&h)) {
                let rgb = direct_rgb(color, color_book_handle, dbcolors).unwrap_or(layer_rgb);
                (
                    rgb,
                    entry.name.clone().or_else(|| color.name.clone()),
                    entry.book_name.clone().or_else(|| color.book_name.clone()),
                )
            } else {
                color_book_unresolved = true;
                (layer_rgb, color.name.clone(), color.book_name.clone())
            }
        }
        ColorSource::ByBlock => {
            let [r, g, b, _] = parent.color.to_rgba8();
            (
                [r, g, b],
                parent.color_name.clone(),
                parent.color_book.clone(),
            )
        }
        ColorSource::ByLayer => {
            if enclosing.is_some() && on_layer_zero {
                let [r, g, b, _] = parent.color.to_rgba8();
                (
                    [r, g, b],
                    parent.color_name.clone(),
                    parent.color_book.clone(),
                )
            } else {
                if layer_color_book_missing {
                    color_book_unresolved = true;
                }
                let nm = layer.and_then(|l| l.color.name.clone());
                let bk = layer.and_then(|l| l.color.book_name.clone());
                (layer_rgb, nm, bk)
            }
        }
    };

    let alpha = match color.alpha_raw.map(Transparency::from_raw) {
        Some(Transparency::Alpha(a)) => a,
        Some(Transparency::ByBlock) => parent.alpha,
        Some(Transparency::ByLayer) | None => {
            if enclosing.is_some() && on_layer_zero {
                parent.alpha
            } else {
                layer
                    .and_then(|l| l.color.alpha_raw)
                    .and_then(|raw| match Transparency::from_raw(raw) {
                        Transparency::Alpha(a) => Some(a),
                        _ => None,
                    })
                    .unwrap_or(0xFF)
            }
        }
        Some(Transparency::ByEntity) => 0xFF,
    };

    let lw_mm = match linewt_code.unwrap_or(LW_BYLAYER) & 0x1F {
        LW_BYBLOCK => parent.lineweight_mm,
        LW_BYLAYER => {
            if enclosing.is_some() && on_layer_zero {
                parent.lineweight_mm
            } else {
                layer
                    .and_then(|l| l.linewt)
                    .and_then(lineweight_mm)
                    .or(Some(f64::from(DEFAULT_LINEWEIGHT_HUNDREDTHS_MM) / 100.0))
            }
        }
        LW_DEFAULT => Some(f64::from(DEFAULT_LINEWEIGHT_HUNDREDTHS_MM) / 100.0),
        other => lineweight_mm(other),
    };

    let resolved_lt = match ltype_flags {
        1 => parent.ltype_handle,
        2 => db.header.ltype_continuous,
        3 => ltype_handle,
        _ => {
            if enclosing.is_some() && on_layer_zero {
                parent.ltype_handle
            } else {
                layer.and_then(|l| l.ltype_handle)
            }
        }
    };

    let resolved_ps = match plotstyle_flags {
        1 => parent.plotstyle_handle,
        3 => plotstyle_handle,
        _ => {
            if enclosing.is_some() && on_layer_zero {
                parent.plotstyle_handle
            } else {
                layer.and_then(|l| l.plotstyle_handle)
            }
        }
    };

    let resolved_mat = match material_flags {
        1 => parent.material_handle,
        3 => material_handle,
        _ => {
            if enclosing.is_some() && on_layer_zero {
                parent.material_handle
            } else {
                layer.and_then(|l| l.material_handle)
            }
        }
    };

    let layer_hidden = layer.is_some_and(|l| l.off || l.frozen);
    let hidden = (invisible & 1) != 0 || layer_hidden || parent.hidden;

    ResolvedLook {
        color: Color::from_rgba8(rgb[0], rgb[1], rgb[2], alpha),
        lineweight_mm: lw_mm,
        alpha,
        ltype_handle: resolved_lt,
        plotstyle_handle: resolved_ps,
        material_handle: resolved_mat,
        hidden,
        color_book,
        color_name,
        color_book_unresolved,
    }
}

/// Builds a handle-to-layer reference index across `db.layers`.
pub(crate) fn layer_lookup(db: &DwgDatabase) -> HashMap<u64, &LayerEntry> {
    let mut out = HashMap::with_capacity(db.layers.len());
    for &idx in &db.layers {
        if let Some(rec) = db.objects.get(idx.index()) {
            if let crate::model::ObjectPayload::Layer(layer) = &rec.payload {
                out.insert(rec.handle, layer.as_ref());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialect::DwgVersion;

    #[test]
    fn aci_palette_primary_and_gray_entries() {
        assert_eq!(aci_rgb(1), [0xFF, 0x00, 0x00]);
        assert_eq!(aci_rgb(2), [0xFF, 0xFF, 0x00]);
        assert_eq!(aci_rgb(3), [0x00, 0xFF, 0x00]);
        assert_eq!(aci_rgb(5), [0x00, 0x00, 0xFF]);
        assert_eq!(aci_rgb(7), [0xFF, 0xFF, 0xFF]);
        assert_eq!(aci_rgb(250), [0x33, 0x33, 0x33]);
        assert_eq!(aci_rgb(255), [0xFF, 0xFF, 0xFF]);
    }

    #[test]
    fn lineweight_and_transparency_mappings() {
        assert_eq!(lineweight_code_to_dxf(0), 0);
        assert_eq!(lineweight_code_to_dxf(7), 25);
        assert_eq!(lineweight_code_to_dxf(23), 211);
        assert_eq!(lineweight_code_to_dxf(LW_BYLAYER), -1);
        assert_eq!(lineweight_code_to_dxf(LW_BYBLOCK), -2);
        assert_eq!(lineweight_code_to_dxf(LW_DEFAULT), -3);
        assert_eq!(lineweight_mm(7), Some(0.25));
        assert_eq!(lineweight_mm(LW_BYLAYER), None);
        assert_eq!(
            Transparency::from_raw(0x0200_0080),
            Transparency::Alpha(0x80)
        );
        assert_eq!(Transparency::from_raw(0x0100_0000), Transparency::ByBlock);
        assert_eq!(Transparency::from_raw(0x0000_0000), Transparency::ByLayer);
    }

    #[test]
    fn bylayer_byblock_and_layer_zero_insert_resolution() {
        let db = DwgDatabase::new(DwgVersion::Ac1032, 30);
        let dbcolors = HashMap::new();
        let layer_zero = LayerEntry {
            name: "0".to_owned(),
            color: DwgColor {
                index: 7,
                ..DwgColor::default()
            },
            linewt: Some(7),
            ltype_handle: Some(0x100),
            ..LayerEntry::default()
        };
        let layer_red = LayerEntry {
            name: "Walls".to_owned(),
            color: DwgColor {
                index: 1,
                ..DwgColor::default()
            },
            linewt: Some(11),
            ltype_handle: Some(0x200),
            ..LayerEntry::default()
        };
        let insert_green = ResolvedLook {
            color: Color::from_rgba8(0, 255, 0, 128),
            lineweight_mm: Some(0.50),
            alpha: 128,
            ltype_handle: Some(0x300),
            ..ResolvedLook::default()
        };
        let bylayer = DwgColor {
            index: 256,
            ..DwgColor::default()
        };
        let byblock = DwgColor {
            index: 0,
            alpha_raw: Some(0x0100_0000),
            ..DwgColor::default()
        };

        // ByLayer on layer "0" inside an INSERT inherits from the INSERT.
        let r_zero = resolve_entity_look(
            &db,
            &EntityLookInput {
                color: &bylayer,
                color_book_handle: None,
                ltype_flags: 0,
                ltype_handle: None,
                linewt_code: Some(LW_BYLAYER),
                plotstyle_flags: 0,
                plotstyle_handle: None,
                material_flags: 0,
                material_handle: None,
                invisible: 0,
                layer: Some(&layer_zero),
            },
            Some(&insert_green),
            &dbcolors,
        );
        assert_eq!(r_zero.color.to_rgba8(), [0, 255, 0, 128]);
        assert_eq!(r_zero.lineweight_mm, Some(0.50));
        assert_eq!(r_zero.ltype_handle, Some(0x300));

        // ByLayer on a named layer inside an INSERT keeps the named layer's properties.
        let r_named = resolve_entity_look(
            &db,
            &EntityLookInput {
                color: &bylayer,
                color_book_handle: None,
                ltype_flags: 0,
                ltype_handle: None,
                linewt_code: Some(LW_BYLAYER),
                plotstyle_flags: 0,
                plotstyle_handle: None,
                material_flags: 0,
                material_handle: None,
                invisible: 0,
                layer: Some(&layer_red),
            },
            Some(&insert_green),
            &dbcolors,
        );
        assert_eq!(r_named.color.to_rgba8(), [255, 0, 0, 255]);
        assert_eq!(r_named.lineweight_mm, Some(0.50));
        assert_eq!(r_named.ltype_handle, Some(0x200));

        // ByBlock on a named layer still inherits from the INSERT.
        let r_byblock = resolve_entity_look(
            &db,
            &EntityLookInput {
                color: &byblock,
                color_book_handle: None,
                ltype_flags: 1,
                ltype_handle: None,
                linewt_code: Some(LW_BYBLOCK),
                plotstyle_flags: 0,
                plotstyle_handle: None,
                material_flags: 0,
                material_handle: None,
                invisible: 0,
                layer: Some(&layer_red),
            },
            Some(&insert_green),
            &dbcolors,
        );
        assert_eq!(r_byblock.color.to_rgba8(), [0, 255, 0, 128]);
        assert_eq!(r_byblock.ltype_handle, Some(0x300));

        // Color ByBlock with unset (ByLayer) transparency keeps the named layer's alpha.
        let byblock_default_alpha = DwgColor {
            index: 0,
            ..DwgColor::default()
        };
        let r_byblock_layer_alpha = resolve_entity_look(
            &db,
            &EntityLookInput {
                color: &byblock_default_alpha,
                color_book_handle: None,
                ltype_flags: 1,
                ltype_handle: None,
                linewt_code: Some(LW_BYBLOCK),
                plotstyle_flags: 0,
                plotstyle_handle: None,
                material_flags: 0,
                material_handle: None,
                invisible: 0,
                layer: Some(&layer_red),
            },
            Some(&insert_green),
            &dbcolors,
        );
        assert_eq!(r_byblock_layer_alpha.color.to_rgba8(), [0, 255, 0, 255]);
    }

    #[test]
    fn layer_color_book_missing_reports_unresolved_unless_inheriting_layer_zero() {
        use crate::dialect::DwgVersion;
        use crate::model::DwgDatabase;

        let db = DwgDatabase::new(DwgVersion::Ac1032, 30);
        let dbcolors = HashMap::new();
        let bylayer = DwgColor {
            index: 256,
            ..DwgColor::default()
        };
        let layer_book = LayerEntry {
            handle: 0x20,
            name: "Walls".to_owned(),
            color: DwgColor {
                flag: 0x40,
                ..DwgColor::default()
            },
            ..LayerEntry::default()
        };
        let resolved_named = resolve_entity_look(
            &db,
            &EntityLookInput {
                color: &bylayer,
                color_book_handle: None,
                ltype_flags: 0,
                ltype_handle: None,
                linewt_code: None,
                plotstyle_flags: 0,
                plotstyle_handle: None,
                material_flags: 0,
                material_handle: None,
                invisible: 0,
                layer: Some(&layer_book),
            },
            None,
            &dbcolors,
        );
        assert!(resolved_named.color_book_unresolved);

        let layer_zero_book = LayerEntry {
            handle: 0x21,
            name: "0".to_owned(),
            color: DwgColor {
                flag: 0x40,
                ..DwgColor::default()
            },
            ..LayerEntry::default()
        };
        let enclosing = ResolvedLook::default();
        let resolved_zero_in_insert = resolve_entity_look(
            &db,
            &EntityLookInput {
                color: &bylayer,
                color_book_handle: None,
                ltype_flags: 0,
                ltype_handle: None,
                linewt_code: None,
                plotstyle_flags: 0,
                plotstyle_handle: None,
                material_flags: 0,
                material_handle: None,
                invisible: 0,
                layer: Some(&layer_zero_book),
            },
            Some(&enclosing),
            &dbcolors,
        );
        assert!(!resolved_zero_in_insert.color_book_unresolved);
    }
}
