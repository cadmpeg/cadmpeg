// SPDX-License-Identifier: Apache-2.0
//! `Vectorworks` document header settings, name/reference tables, classes,
//! layers, colour palette, and `TDMD` user-data record parsers.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;

use cadmpeg_core::decode::{index_from_u32, u64_from_index, DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::VwxLossCode;
use crate::records::{kind, Record, RecordHeaderLayout, RecordTree};

const INCH_IN_METRES: f64 = UnitSymbol::In.canonical().0 / UnitSymbol::M.canonical().0;
const UNIT_MATCH_REL_TOL: f64 = 1.0e-6;
const SECONDARY_UNIT_STRIDE: usize = 0x5c6;
const DOC_HEADER_LEN_V146: usize = 0x858;
const DOC_HEADER_LEN_V162: usize = 0x874;
const DOC_HEADER_LEN_V176: usize = 0x880;
const DOC_HEADER_LEN_V182: usize = 0x8a8;
const DOC_HEADER_LEN_V195: usize = 0x9c0;
const DOC_HEADER_LEN_V199: usize = 0x9d4;
const DOC_HEADER_LEN_V203: usize = 0x9dc;
const DOC_HEADER_LEN_V210: usize = 0x9e0;
const CLASS_PAYLOAD_LEN: usize = 108;
const CLASS_PAYLOAD_LEN_V146: usize = 68;
const CLASS_PAYLOAD_LEN_V176: usize = 72;
const CLASS_PAYLOAD_LEN_V182: usize = 76;
const REF_ENTRY_LEN: usize = 12;
const REF_ENTRY_LEN_V146: usize = 4;
const REF_ENTRY_LEN_V153: usize = 8;
const NAME_STR63_SLOT_LEN: usize = 68;
const NAME_STR63_LEN: usize = 64;
const TDMD_HEADER_LEN: usize = 16;
const TDMD_DIR_ENTRY_LEN: usize = 6;

/// Display formatting mode for a document unit system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnitFormat {
    Decimal,
    Fractional,
    DecimalFeetInches,
    FractionalFeetInches,
    Unknown(Option<u16>),
}

/// Angle display unit recorded in the document header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AngleUnit {
    Degrees,
    Radians,
    Gradians,
    Unknown(Option<u16>),
}

impl AngleUnit {
    pub(crate) const fn to_unit_symbol(self) -> Option<UnitSymbol> {
        match self {
            Self::Degrees => Some(UnitSymbol::Deg),
            Self::Radians => Some(UnitSymbol::Rad),
            Self::Gradians => Some(UnitSymbol::Grad),
            Self::Unknown(_) => None,
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Degrees => "deg",
            Self::Radians => "rad",
            Self::Gradians => "grad",
            Self::Unknown(_) => "unknown",
        }
    }
}

/// Primary or secondary unit system settings decoded from the document header.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UnitSystemInfo {
    pub(crate) name: String,
    pub(crate) mark: String,
    pub(crate) format: UnitFormat,
    pub(crate) units_per_inch: f64,
    pub(crate) metres_per_unit: f64,
    pub(crate) display_precision: u32,
    pub(crate) flags: u16,
    pub(crate) dimension_precision: u16,
    pub(crate) area_name: String,
    pub(crate) area_mark: String,
    pub(crate) area_units_per_sq_in: f64,
    pub(crate) area_precision: u16,
    pub(crate) volume_name: String,
    pub(crate) volume_mark: String,
    pub(crate) volume_units_per_cu_in: f64,
    pub(crate) volume_precision: u16,
}

impl UnitSystemInfo {
    /// Maps the unit system to a canonical CADIR length symbol when the scale
    /// matches a standard unit factor.
    pub(crate) fn to_length_symbol(&self) -> Option<UnitSymbol> {
        const CANDIDATES: &[UnitSymbol] = &[
            UnitSymbol::Nm,
            UnitSymbol::Um,
            UnitSymbol::Mm,
            UnitSymbol::Cm,
            UnitSymbol::M,
            UnitSymbol::Km,
            UnitSymbol::In,
            UnitSymbol::Ft,
            UnitSymbol::Yd,
            UnitSymbol::Mi,
        ];
        if !self.units_per_inch.is_finite() || self.units_per_inch <= 0.0 {
            return None;
        }
        let inch_mm = UnitSymbol::In.canonical().0;
        for &sym in CANDIDATES {
            let upi = inch_mm / sym.canonical().0;
            if (self.units_per_inch - upi).abs() <= upi * UNIT_MATCH_REL_TOL {
                return Some(sym);
            }
        }
        None
    }
}

/// Printable page grid and single-page size (inches) from the document header.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PageInfo {
    pub(crate) columns: u16,
    pub(crate) rows: u16,
    pub(crate) width_inches: f64,
    pub(crate) height_inches: f64,
}

/// Parsed document header settings verified across format versions 195..=214.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DocHeader {
    pub(crate) primary_units: UnitSystemInfo,
    pub(crate) secondary_units: UnitSystemInfo,
    pub(crate) angle_unit: AngleUnit,
    pub(crate) page: PageInfo,
    /// User origin `(x, y)` in millimetres.
    pub(crate) user_origin_mm: [f64; 2],
    /// Whether any legacy Pascal string carried non-ASCII bytes that could not
    /// be unambiguously decoded as Shift-JIS.
    pub(crate) legacy_text_unverified: bool,
}

/// Returns whether `(format_version, doc_len)` matches a verified document header layout.
pub(crate) const fn doc_header_layout_verified(format_version: u32, doc_len: usize) -> bool {
    matches!(
        (format_version, doc_len),
        (146 | 153, DOC_HEADER_LEN_V146)
            | (162, DOC_HEADER_LEN_V162)
            | (176, DOC_HEADER_LEN_V176)
            | (182 | 186, DOC_HEADER_LEN_V182)
            | (195, DOC_HEADER_LEN_V195)
            | (199, DOC_HEADER_LEN_V199)
            | (203, DOC_HEADER_LEN_V203)
            | (210..=232, DOC_HEADER_LEN_V210)
    )
}

/// Shift relative to the `0x9e0` document header layout.
fn doc_header_shift(doc_len: usize) -> Option<isize> {
    match doc_len {
        DOC_HEADER_LEN_V210 => Some(0),
        DOC_HEADER_LEN_V203 => Some(-4),
        DOC_HEADER_LEN_V195 | DOC_HEADER_LEN_V199 => Some(-12),
        _ => None,
    }
}

fn shifted(base: usize, shift: isize) -> Option<usize> {
    base.checked_add_signed(shift)
}

/// Parses document header units, page settings, and user origin.
pub(crate) fn parse_doc_header(
    ctx: &DecodeContext<'_>,
    doc_view: View<'_>,
) -> Result<Result<DocHeader, LossNote>, CodecError> {
    let bytes = doc_view.window();
    if let Some((pri_name_off, sec_name_off)) = legacy_doc_header_offsets(bytes.len()) {
        return Ok(parse_legacy_doc_header(bytes, pri_name_off, sec_name_off).map_err(|note| *note));
    }
    let Some(shift) = doc_header_shift(bytes.len()) else {
        return Ok(Err(VwxLossCode::LayoutUnsupported.note(format!(
            "document header length 0x{:x} does not match a verified layout",
            bytes.len()
        ))));
    };

    let Some(angle_off) = shifted(0x116, shift) else {
        return Ok(Err(
            VwxLossCode::LayoutUnsupported.note("document header angle offset underflow")
        ));
    };
    let angle_unit = match View::u16_le_at(bytes, angle_off) {
        Some(0) => AngleUnit::Degrees,
        Some(1) => AngleUnit::Radians,
        Some(2) => AngleUnit::Gradians,
        other => AngleUnit::Unknown(other),
    };

    let Some(primary_units) = parse_unit_system(ctx, bytes, shift)? else {
        return Ok(Err(VwxLossCode::ContainerNoncanonical.note(
            "document header primary unit system is missing or invalid",
        )));
    };
    let Some(secondary_stride) = isize::try_from(SECONDARY_UNIT_STRIDE).ok() else {
        return Ok(Err(
            VwxLossCode::LayoutUnsupported.note("document header secondary unit stride overflow")
        ));
    };
    let Some(secondary_shift) = shift.checked_add(secondary_stride) else {
        return Ok(Err(
            VwxLossCode::LayoutUnsupported.note("document header secondary unit offset overflow")
        ));
    };
    let Some(secondary_units) = parse_unit_system(ctx, bytes, secondary_shift)? else {
        return Ok(Err(VwxLossCode::ContainerNoncanonical.note(
            "document header secondary unit system is missing or invalid",
        )));
    };

    let page = PageInfo {
        columns: shifted(0xf6, shift)
            .and_then(|o| View::u16_le_at(bytes, o))
            .unwrap_or(0),
        rows: shifted(0xf8, shift)
            .and_then(|o| View::u16_le_at(bytes, o))
            .unwrap_or(0),
        width_inches: shifted(0xfc, shift)
            .and_then(|o| View::f64_le_at(bytes, o))
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(0.0),
        height_inches: shifted(0x104, shift)
            .and_then(|o| View::f64_le_at(bytes, o))
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(0.0),
    };

    let origin_y = shifted(0x882, shift)
        .and_then(|o| View::f64_le_at(bytes, o))
        .filter(|v| v.is_finite())
        .unwrap_or(0.0);
    let origin_x = shifted(0x88a, shift)
        .and_then(|o| View::f64_le_at(bytes, o))
        .filter(|v| v.is_finite())
        .unwrap_or(0.0);

    Ok(Ok(DocHeader {
        primary_units,
        secondary_units,
        angle_unit,
        page,
        user_origin_mm: [origin_x, origin_y],
        legacy_text_unverified: false,
    }))
}

fn parse_unit_system(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    shift: isize,
) -> Result<Option<UnitSystemInfo>, CodecError> {
    let Some(upi_off) = shifted(0x118, shift) else {
        return Ok(None);
    };
    let Some(units_per_inch) =
        View::f64_le_at(bytes, upi_off).filter(|v| v.is_finite() && *v > 0.0)
    else {
        return Ok(None);
    };
    let format = match shifted(0x130, shift).and_then(|o| View::u16_le_at(bytes, o)) {
        Some(0) => UnitFormat::Decimal,
        Some(1) => UnitFormat::Fractional,
        Some(2) => UnitFormat::DecimalFeetInches,
        Some(3) => UnitFormat::FractionalFeetInches,
        other => UnitFormat::Unknown(other),
    };
    let name = read_fixed_utf16(ctx, bytes, shifted(0x132, shift), 0x2a)?;
    let mark = read_fixed_utf16(ctx, bytes, shifted(0x15c, shift), 0x12)?;
    let area_name = read_fixed_utf16(ctx, bytes, shifted(0x1e4, shift), 0x2a)?;
    let area_mark = read_fixed_utf16(ctx, bytes, shifted(0x20e, shift), 0x1a)?;
    let volume_name = read_fixed_utf16(ctx, bytes, shifted(0x22c, shift), 0x2a)?;
    let volume_mark = read_fixed_utf16(ctx, bytes, shifted(0x256, shift), 0x1a)?;

    Ok(Some(UnitSystemInfo {
        name,
        mark,
        format,
        units_per_inch,
        metres_per_unit: INCH_IN_METRES / units_per_inch,
        display_precision: shifted(0x1d0, shift)
            .and_then(|o| View::u32_le_at(bytes, o))
            .unwrap_or(0),
        flags: shifted(0x1d4, shift)
            .and_then(|o| View::u16_le_at(bytes, o))
            .unwrap_or(0),
        dimension_precision: shifted(0x1d6, shift)
            .and_then(|o| View::u16_le_at(bytes, o))
            .unwrap_or(0),
        area_name,
        area_mark,
        area_units_per_sq_in: shifted(0x120, shift)
            .and_then(|o| View::f64_le_at(bytes, o))
            .filter(|v| v.is_finite())
            .unwrap_or(0.0),
        area_precision: shifted(0x228, shift)
            .and_then(|o| View::u16_le_at(bytes, o))
            .unwrap_or(0),
        volume_name,
        volume_mark,
        volume_units_per_cu_in: shifted(0x128, shift)
            .and_then(|o| View::f64_le_at(bytes, o))
            .filter(|v| v.is_finite())
            .unwrap_or(0.0),
        volume_precision: shifted(0x270, shift)
            .and_then(|o| View::u16_le_at(bytes, o))
            .unwrap_or(0),
    }))
}

fn legacy_doc_header_offsets(doc_len: usize) -> Option<(usize, usize)> {
    match doc_len {
        DOC_HEADER_LEN_V146 | DOC_HEADER_LEN_V162 => Some((0xf2, 0x624)),
        DOC_HEADER_LEN_V176 => Some((0xfe, 0x630)),
        DOC_HEADER_LEN_V182 => Some((0x116, 0x658)),
        _ => None,
    }
}

fn is_japanese_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{3000}'..='\u{30ff}'
            | '\u{3400}'..='\u{4dbf}'
            | '\u{4e00}'..='\u{9fff}'
            | '\u{ff01}'..='\u{ff9f}'
    )
}

/// Decodes a legacy Pascal string. Valid Shift-JIS sequences whose non-ASCII
/// characters are all Japanese Kana, CJK, or fullwidth forms are decoded as
/// Shift-JIS; other non-ASCII sequences stay Latin-1 and report `true` for
/// `unverified_encoding`.
fn decode_pascal_str(bytes: &[u8], offset: usize, room: usize) -> (String, bool) {
    let Some(end) = offset.checked_add(room) else {
        return (String::new(), false);
    };
    let Some(slice) = bytes.get(offset..end) else {
        return (String::new(), false);
    };
    let Some(&raw_len) = slice.first() else {
        return (String::new(), false);
    };
    let Some(max_len) = slice.len().checked_sub(1) else {
        return (String::new(), false);
    };
    let text_len = usize::from(raw_len).min(max_len);
    let Some(text_end) = text_len.checked_add(1) else {
        return (String::new(), false);
    };
    let Some(text_slice) = slice.get(1..text_end) else {
        return (String::new(), false);
    };
    if text_slice.is_ascii() {
        return (
            text_slice.iter().map(|&byte| char::from(byte)).collect(),
            false,
        );
    }
    if let Some(decoded) =
        encoding_rs::SHIFT_JIS.decode_without_bom_handling_and_without_replacement(text_slice)
    {
        if decoded.chars().all(|c| c.is_ascii() || is_japanese_char(c)) {
            return (decoded.into_owned(), false);
        }
    }
    (
        text_slice.iter().map(|&byte| char::from(byte)).collect(),
        true,
    )
}

fn parse_legacy_doc_header(
    bytes: &[u8],
    pri_name_off: usize,
    sec_name_off: usize,
) -> Result<DocHeader, Box<LossNote>> {
    let Some(pri_upi_off) = pri_name_off.checked_sub(0x1a) else {
        return Err(Box::new(
            VwxLossCode::LayoutUnsupported.note("legacy document header unit offset underflow"),
        ));
    };
    let Some(sec_upi_off) = sec_name_off.checked_sub(0x1a) else {
        return Err(Box::new(
            VwxLossCode::LayoutUnsupported
                .note("legacy document header secondary offset underflow"),
        ));
    };
    let angle_unit = match pri_name_off
        .checked_sub(0x1c)
        .and_then(|off| View::u16_le_at(bytes, off))
    {
        Some(0) => AngleUnit::Degrees,
        Some(1) => AngleUnit::Radians,
        Some(2) => AngleUnit::Gradians,
        other => AngleUnit::Unknown(other),
    };
    let mut legacy_text_unverified = false;
    let mut parse_legacy_unit = |name_off: usize, upi_off: usize| -> Option<UnitSystemInfo> {
        let units_per_inch =
            View::f64_le_at(bytes, upi_off).filter(|val| val.is_finite() && *val > 0.0)?;
        let (name, unverified) = decode_pascal_str(bytes, name_off, NAME_STR63_LEN);
        legacy_text_unverified |= unverified;
        Some(UnitSystemInfo {
            name,
            mark: String::new(),
            format: UnitFormat::Unknown(None),
            units_per_inch,
            metres_per_unit: INCH_IN_METRES / units_per_inch,
            display_precision: 0,
            flags: 0,
            dimension_precision: 0,
            area_name: String::new(),
            area_mark: String::new(),
            area_units_per_sq_in: 0.0,
            area_precision: 0,
            volume_name: String::new(),
            volume_mark: String::new(),
            volume_units_per_cu_in: 0.0,
            volume_precision: 0,
        })
    };
    let Some(primary_units) = parse_legacy_unit(pri_name_off, pri_upi_off) else {
        return Err(Box::new(VwxLossCode::ContainerNoncanonical.note(
            "legacy document header primary unit system is missing or invalid",
        )));
    };
    let Some(secondary_units) = parse_legacy_unit(sec_name_off, sec_upi_off) else {
        return Err(Box::new(VwxLossCode::ContainerNoncanonical.note(
            "legacy document header secondary unit system is missing or invalid",
        )));
    };
    let page = PageInfo {
        columns: pri_upi_off
            .checked_sub(0x22)
            .and_then(|off| View::u16_le_at(bytes, off))
            .unwrap_or(0),
        rows: pri_upi_off
            .checked_sub(0x20)
            .and_then(|off| View::u16_le_at(bytes, off))
            .unwrap_or(0),
        width_inches: pri_upi_off
            .checked_sub(0x1c)
            .and_then(|off| View::f64_le_at(bytes, off))
            .filter(|val| val.is_finite() && *val > 0.0)
            .unwrap_or(0.0),
        height_inches: pri_upi_off
            .checked_sub(0x14)
            .and_then(|off| View::f64_le_at(bytes, off))
            .filter(|val| val.is_finite() && *val > 0.0)
            .unwrap_or(0.0),
    };
    Ok(DocHeader {
        primary_units,
        secondary_units,
        angle_unit,
        page,
        user_origin_mm: [0.0, 0.0],
        legacy_text_unverified,
    })
}

fn read_fixed_utf16(
    _ctx: &DecodeContext<'_>,
    bytes: &[u8],
    offset: Option<usize>,
    room: usize,
) -> Result<String, CodecError> {
    let Some(start) = offset else {
        return Ok(String::new());
    };
    let Some(end) = start.checked_add(room) else {
        return Ok(String::new());
    };
    let Some(slice) = bytes.get(start..end) else {
        return Ok(String::new());
    };
    cadmpeg_core::decode::utf16le_lossy_text(slice, room / 2, true)
}

/// Name table decoded from type 55 records.
#[derive(Debug, Default)]
pub(crate) struct NameTable {
    names: HashMap<u32, String>,
}

impl NameTable {
    pub(crate) fn get(&self, ref_num: u32) -> Option<&str> {
        self.names.get(&ref_num).map(String::as_str)
    }

    pub(crate) fn len(&self) -> usize {
        self.names.len()
    }
}

/// Entry from the document reference table (type 33).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RefTableEntry {
    pub(crate) addr: u64,
    pub(crate) extra: u32,
}

/// Reference table decoded from type 33 records.
#[derive(Debug, Default)]
pub(crate) struct RefTable {
    declared_count: u32,
    entries: Vec<RefTableEntry>,
}

impl RefTable {
    pub(crate) const fn declared_count(&self) -> u32 {
        self.declared_count
    }

    pub(crate) fn slot_count(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn get(&self, ref_num: u32) -> Option<RefTableEntry> {
        self.entries.get(index_from_u32(ref_num)).copied()
    }
}

/// Visibility state of a class or layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Visibility {
    Visible,
    Invisible,
    Greyed,
    Unknown(i16),
}

/// Class definition decoded from type 94 records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClassEntry {
    pub(crate) record_index: u32,
    pub(crate) ref_num: u32,
    pub(crate) name: Option<String>,
    pub(crate) flags_50: u8,
    pub(crate) use_class_attrs: bool,
    pub(crate) fill_palette_idx: u16,
    pub(crate) pen_palette_idx: u16,
    pub(crate) pen: i32,
    pub(crate) line_weight: u16,
    pub(crate) fill: i32,
    pub(crate) visibility: Visibility,
}

/// Layer kind recorded inside type 31 records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LayerKind {
    Design,
    Sheet,
    Unknown(u8),
}

/// Layer definition decoded from type 31 records.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LayerEntry {
    pub(crate) record_index: u32,
    pub(crate) ref_num: u32,
    pub(crate) order: usize,
    pub(crate) kind: LayerKind,
    pub(crate) visibility: Visibility,
    pub(crate) elevation_mm: f64,
    pub(crate) scale: f64,
    pub(crate) name: String,
    pub(crate) title: String,
    pub(crate) level: String,
    pub(crate) is_private: bool,
}

/// Verified payload-relative offsets for type 31 layer records.
#[derive(Debug, Clone, Copy)]
struct LayerLayout {
    pascal_name: Option<usize>,
    visibility: usize,
    scale: usize,
    elevation: Option<usize>,
    layer_type: usize,
    texts: Option<usize>,
}

impl LayerLayout {
    const fn for_format_version(format_version: u32) -> Option<Self> {
        match format_version {
            146 => Some(Self {
                pascal_name: Some(0x6c),
                visibility: 0xac,
                scale: 0xcc,
                elevation: Some(0x1d0),
                layer_type: 0x206,
                texts: None,
            }),
            153 | 162 => Some(Self {
                pascal_name: Some(0x6c),
                visibility: 0xac,
                scale: 0xcc,
                elevation: None,
                layer_type: 0x206,
                texts: None,
            }),
            176 => Some(Self {
                pascal_name: Some(0x74),
                visibility: 0xb4,
                scale: 0xd4,
                elevation: None,
                layer_type: 0x20e,
                texts: None,
            }),
            182 | 186 => Some(Self {
                pascal_name: Some(0x7c),
                visibility: 0xbc,
                scale: 0xdc,
                elevation: None,
                layer_type: 0x216,
                texts: None,
            }),
            195 | 199 | 203 => Some(Self {
                pascal_name: None,
                visibility: 0x84,
                scale: 0xa4,
                elevation: Some(0x1a8),
                layer_type: 0x1e8,
                texts: Some(0x23e),
            }),
            210..=220 => Some(Self {
                pascal_name: None,
                visibility: 0x88,
                scale: 0xa8,
                elevation: Some(0x1ac),
                layer_type: 0x1ec,
                texts: Some(0x242),
            }),
            223 => Some(Self {
                pascal_name: None,
                visibility: 0x88,
                scale: 0xa8,
                elevation: Some(0x1be),
                layer_type: 0x1fe,
                texts: Some(0x254),
            }),
            228..=232 => Some(Self {
                pascal_name: None,
                visibility: 0x88,
                scale: 0xa8,
                elevation: Some(0x1be),
                layer_type: 0x1fc,
                texts: Some(0x252),
            }),
            _ => None,
        }
    }
}

/// Borrowed typed view over a single field inside a `TDMD` user-data record.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TdmdField<'a> {
    pub(crate) number: u16,
    pub(crate) kind: u16,
    pub(crate) count: u32,
    pub(crate) bytes: &'a [u8],
}

impl TdmdField<'_> {
    pub(crate) fn u32_at(self, index: usize) -> Option<u32> {
        let off = index.checked_mul(4)?;
        if index >= index_from_u32(self.count) {
            return None;
        }
        View::u32_le_at(self.bytes, off)
    }

    pub(crate) fn f32_at(self, index: usize) -> Option<f32> {
        let off = index.checked_mul(4)?;
        if index >= index_from_u32(self.count) {
            return None;
        }
        View::f32_le_at(self.bytes, off)
    }
}

/// Borrowed, zero-allocation view over a `TDMD` user-data payload.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Tdmd<'a> {
    pub(crate) version: u16,
    /// Four-letter key in logical order (reversed from stored byte order).
    pub(crate) key: [u8; 4],
    field_count: usize,
    body: &'a [u8],
}

impl<'a> Tdmd<'a> {
    pub(crate) fn parse(payload: &'a [u8]) -> Option<Self> {
        if !payload.starts_with(b"TDMD") || payload.len() < TDMD_HEADER_LEN {
            return None;
        }
        let version = View::u16_le_at(payload, 4)?;
        let key = [payload[9], payload[8], payload[7], payload[6]];
        let field_count = usize::from(View::u16_le_at(payload, 10)?);
        let size = index_from_u32(View::u32_le_at(payload, 12)?);
        let body_end = TDMD_HEADER_LEN
            .checked_add(size)
            .map_or(payload.len(), |end| end.min(payload.len()));
        let body = payload.get(TDMD_HEADER_LEN..body_end)?;
        let dir_bytes = field_count.checked_mul(TDMD_DIR_ENTRY_LEN)?;
        if body.len() < dir_bytes {
            return None;
        }
        Some(Self {
            version,
            key,
            field_count,
            body,
        })
    }

    pub(crate) fn field_at(self, dir_index: usize) -> Option<TdmdField<'a>> {
        if dir_index >= self.field_count {
            return None;
        }
        let entry_off = dir_index.checked_mul(TDMD_DIR_ENTRY_LEN)?;
        let number = View::u16_le_at(self.body, entry_off)?;
        let dir_bytes = self.field_count.checked_mul(TDMD_DIR_ENTRY_LEN)?;
        let start = index_from_u32(View::u32_le_at(self.body, entry_off.checked_add(2)?)?);
        if start < dir_bytes {
            return None;
        }
        let next_dir = dir_index.checked_add(1)?;
        let end = if next_dir < self.field_count {
            let next_off = next_dir.checked_mul(TDMD_DIR_ENTRY_LEN)?;
            index_from_u32(View::u32_le_at(self.body, next_off.checked_add(2)?)?)
        } else {
            self.body.len()
        };
        let raw = self.body.get(start..end)?;
        let kind = View::u16_le_at(raw, 0)?;
        let count = View::u32_le_at(raw, 2)?;
        let bytes = raw.get(6..)?;
        Some(TdmdField {
            number,
            kind,
            count,
            bytes,
        })
    }

    pub(crate) fn field(self, number: u16) -> Option<TdmdField<'a>> {
        for idx in 0..self.field_count {
            let field = self.field_at(idx)?;
            if field.number == number {
                return Some(field);
            }
        }
        None
    }
}

/// Borrowed classification of a type 76 user-data record payload.
#[derive(Debug, Clone, Copy)]
pub(crate) enum UserData<'a> {
    Tdmd(Tdmd<'a>),
    Raw { tag: [u8; 4] },
}

impl<'a> UserData<'a> {
    pub(crate) fn parse(payload: &'a [u8]) -> Option<Self> {
        if let Some(tdmd) = Tdmd::parse(payload) {
            return Some(Self::Tdmd(tdmd));
        }
        let tag: [u8; 4] = payload.get(..4)?.try_into().ok()?;
        Some(Self::Raw { tag })
    }

    pub(crate) fn logical_tag(self) -> [u8; 4] {
        match self {
            Self::Tdmd(tdmd) => tdmd.key,
            Self::Raw { tag } => [tag[3], tag[2], tag[1], tag[0]],
        }
    }
}

/// Document colour palette decoded from a document-level `TDMD:DCDN` record.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct ColorPalette {
    in_use: u32,
    colors: Vec<[u8; 3]>,
}

impl ColorPalette {
    pub(crate) const fn in_use(&self) -> u32 {
        self.in_use
    }

    pub(crate) fn len(&self) -> usize {
        self.colors.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.colors.is_empty()
    }

    pub(crate) fn color(&self, index: u16) -> Option<[u8; 3]> {
        self.colors.get(usize::from(index)).copied()
    }
}

/// All document-level tables extracted from a [`RecordTree`].
#[derive(Debug, Default)]
pub(crate) struct DocumentTables {
    pub(crate) names: NameTable,
    pub(crate) ref_table: RefTable,
    pub(crate) classes: Vec<ClassEntry>,
    pub(crate) layers: Vec<LayerEntry>,
    pub(crate) palette: ColorPalette,
    pub(crate) user_data_count: u64,
    pub(crate) losses: Vec<LossNote>,
}

impl DocumentTables {
    /// Extracts document-level tables from `tree` under `ctx` and `work` bounds.
    pub(crate) fn parse(
        ctx: &DecodeContext<'_>,
        tree: &RecordTree<'_>,
        format_version: u32,
        work: &WorkBudget,
    ) -> Result<Self, CodecError> {
        let mut tables = Self::default();
        let layer_layout = LayerLayout::for_format_version(format_version);
        let mut layer_layout_warned = false;
        let mut dcdn_warned = false;

        for rec in tree.iter() {
            if !work.charge() {
                tables.losses.push(VwxLossCode::BodyScanCapped.note(
                    "document table extraction reached its work bound; tables may be incomplete",
                ));
                break;
            }
            match rec.rec_type() {
                kind::NAME_LIST => {
                    parse_name_list(ctx, rec, tree.layout(), format_version, work, &mut tables)?;
                }
                kind::REF_TABLE => {
                    parse_ref_table(ctx, rec, format_version, work, &mut tables)?;
                }
                kind::USER_DATA => {
                    tables.user_data_count =
                        tables.user_data_count.checked_add(1).ok_or_else(|| {
                            CodecError::Malformed("user data counter overflow".into())
                        })?;
                    if tree.parent(rec.index()).is_none() && tables.palette.is_empty() {
                        if let Some(UserData::Tdmd(tdmd)) = UserData::parse(rec.payload()) {
                            if &tdmd.key == b"DCDN" {
                                match parse_dcdn_palette(ctx, tdmd, work)? {
                                    Ok(Some(palette)) => tables.palette = palette,
                                    Ok(None) => {}
                                    Err(loss) => {
                                        if !dcdn_warned {
                                            tables.losses.push(loss);
                                            dcdn_warned = true;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                kind::CLASS => {
                    if let Some(entry) = parse_class(rec, format_version) {
                        tables.classes.push(entry);
                    } else {
                        tables.losses.push(VwxLossCode::LayoutUnsupported.note(format!(
                            "class record {} has unexpected payload length {} for format version {format_version}",
                            rec.index(),
                            rec.payload().len()
                        )));
                    }
                }
                kind::LAYER => {
                    let Some(layout) = layer_layout else {
                        if !layer_layout_warned {
                            tables.losses.push(VwxLossCode::LayoutUnsupported.note(format!(
                                "layer record layout for format version {format_version} is not verified"
                            )));
                            layer_layout_warned = true;
                        }
                        continue;
                    };
                    let Some((entry, unverified)) =
                        parse_layer(ctx, rec, layout, tables.layers.len())?
                    else {
                        tables
                            .losses
                            .push(VwxLossCode::ContainerNoncanonical.note(format!(
                                "layer record {} is shorter than required header fields",
                                rec.index()
                            )));
                        continue;
                    };
                    if unverified {
                        tables.losses.push(VwxLossCode::RecordFieldsIncomplete.note(format!(
                            "layer record {} contains non-ASCII legacy text with no declared codepage; decoded as Latin-1",
                            rec.index()
                        )));
                    }
                    tables.layers.push(entry);
                }
                _ => {}
            }
        }

        for class in &mut tables.classes {
            if let Some(name) = tables.names.get(class.ref_num) {
                ctx.retain_bytes(u64_from_index(name.len()), "vwx.class-name")?;
                class.name = Some(name.to_owned());
            }
        }

        Ok(tables)
    }
}

fn retain_name_entry(ctx: &DecodeContext<'_>, byte_len: usize) -> Result<(), CodecError> {
    let charge = u64_from_index(byte_len)
        .checked_add(16)
        .ok_or_else(|| CodecError::Malformed("name entry retention charge overflow".into()))?;
    ctx.retain_bytes(charge, "vwx.name-entry")
}

fn parse_name_list(
    ctx: &DecodeContext<'_>,
    rec: Record<'_>,
    layout: RecordHeaderLayout,
    format_version: u32,
    work: &WorkBudget,
    tables: &mut DocumentTables,
) -> Result<(), CodecError> {
    let payload = rec.payload();
    if matches!(layout, RecordHeaderLayout::V146 | RecordHeaderLayout::V182) {
        let (count_off, table_off) = if format_version == 146 {
            (0_usize, 0x48_usize)
        } else {
            (8_usize, 0x50_usize)
        };
        let Some(raw_count) = View::u32_le_at(payload, count_off) else {
            tables.losses.push(
                VwxLossCode::ContainerNoncanonical
                    .note("legacy name list record is shorter than its header"),
            );
            return Ok(());
        };
        let mut cursor = rec.payload_view();
        if cursor.skip(table_off).is_none() {
            tables.losses.push(
                VwxLossCode::ContainerNoncanonical
                    .note("legacy name list record is shorter than its slot table offset"),
            );
            return Ok(());
        }
        let count = index_from_u32(raw_count);
        for _ in 0..count {
            if !work.charge() {
                tables.losses.push(
                    VwxLossCode::BodyScanCapped.note("name list decoding reached its work bound"),
                );
                return Ok(());
            }
            let Some(slot) = cursor.take(NAME_STR63_SLOT_LEN) else {
                tables.losses.push(
                    VwxLossCode::ContainerNoncanonical
                        .note("legacy name list slot truncated before declared count"),
                );
                return Ok(());
            };
            let Some(ref_num) = View::u32_le_at(slot, 0) else {
                return Ok(());
            };
            let (text, unverified) = decode_pascal_str(slot, 4, NAME_STR63_LEN);
            if unverified {
                tables.losses.push(VwxLossCode::RecordFieldsIncomplete.note(format!(
                    "legacy name entry {ref_num} contains non-ASCII bytes with no declared codepage; decoded as Latin-1"
                )));
            }
            retain_name_entry(ctx, text.len())?;
            tables.names.names.insert(ref_num, text);
        }
        return Ok(());
    }
    let Some(raw_count) = View::u32_le_at(payload, 8) else {
        tables.losses.push(
            VwxLossCode::ContainerNoncanonical
                .note("name list record is shorter than its 12-byte header"),
        );
        return Ok(());
    };
    let count = index_from_u32(raw_count);
    let mut cursor = rec.payload_view();
    if cursor.skip(12).is_none() {
        return Ok(());
    }

    if layout == RecordHeaderLayout::V200 {
        for _ in 0..count {
            if !work.charge() {
                tables.losses.push(
                    VwxLossCode::BodyScanCapped.note("name list decoding reached its work bound"),
                );
                return Ok(());
            }
            let (Some(ref_num), Some(byte_len)) = (cursor.u32_le(), cursor.u32_le()) else {
                tables.losses.push(
                    VwxLossCode::ContainerNoncanonical
                        .note("name list entry header truncated before declared count"),
                );
                return Ok(());
            };
            let len = index_from_u32(byte_len);
            let Some(text_bytes) = cursor.take(len) else {
                tables.losses.push(
                    VwxLossCode::ContainerNoncanonical
                        .note("name list UTF-16 text truncated before declared byte length"),
                );
                return Ok(());
            };
            if !len.is_multiple_of(2) {
                tables.losses.push(
                    VwxLossCode::ContainerNoncanonical
                        .note("name list entry has odd UTF-16 byte length"),
                );
                return Ok(());
            }
            retain_name_entry(ctx, len)?;
            let text = cadmpeg_core::decode::utf16le_lossy_text(text_bytes, len / 2, false)?;
            if text.len() > len {
                ctx.retain_bytes(u64_from_index(text.len().abs_diff(len)), "vwx.name-entry")?;
            }
            tables.names.names.insert(ref_num, text);
        }
    } else {
        // Format version 195 stores `raw_count + 1` entries in split arrays.
        let Some(entry_count) = count.checked_add(1) else {
            tables.losses.push(
                VwxLossCode::ContainerNoncanonical.note("version 195 name list count overflow"),
            );
            return Ok(());
        };
        let Some(refs_bytes) = entry_count.checked_mul(12) else {
            tables.losses.push(
                VwxLossCode::ContainerNoncanonical
                    .note("version 195 name list reference array overflow"),
            );
            return Ok(());
        };
        let Some(refs_slice) = cursor.take(refs_bytes) else {
            tables.losses.push(
                VwxLossCode::ContainerNoncanonical
                    .note("version 195 name list reference array is truncated"),
            );
            return Ok(());
        };
        let mut refs_cursor = View::over_retained(refs_slice);
        for _ in 0..entry_count {
            if !work.charge() {
                tables.losses.push(
                    VwxLossCode::BodyScanCapped.note("name list decoding reached its work bound"),
                );
                return Ok(());
            }
            let Some(ref_num) = refs_cursor.u32_le() else {
                break;
            };
            if refs_cursor.skip(8).is_none() {
                break;
            }
            let Some(byte_len) = cursor.u32_le() else {
                tables.losses.push(
                    VwxLossCode::ContainerNoncanonical
                        .note("version 195 name list string length truncated"),
                );
                return Ok(());
            };
            let len = index_from_u32(byte_len);
            let Some(text_bytes) = cursor.take(len) else {
                tables.losses.push(
                    VwxLossCode::ContainerNoncanonical
                        .note("version 195 name list string payload truncated"),
                );
                return Ok(());
            };
            if !len.is_multiple_of(2) {
                tables.losses.push(
                    VwxLossCode::ContainerNoncanonical
                        .note("version 195 name list entry has odd UTF-16 byte length"),
                );
                return Ok(());
            }
            retain_name_entry(ctx, len)?;
            let text = cadmpeg_core::decode::utf16le_lossy_text(text_bytes, len / 2, false)?;
            if text.len() > len {
                ctx.retain_bytes(u64_from_index(text.len().abs_diff(len)), "vwx.name-entry")?;
            }
            tables.names.names.insert(ref_num, text);
        }
    }

    Ok(())
}

fn parse_ref_table(
    ctx: &DecodeContext<'_>,
    rec: Record<'_>,
    format_version: u32,
    work: &WorkBudget,
    tables: &mut DocumentTables,
) -> Result<(), CodecError> {
    let mut cursor = rec.payload_view();
    let Some(declared_count) = cursor.u32_le() else {
        tables.losses.push(
            VwxLossCode::ContainerNoncanonical
                .note("reference table record is shorter than its 4-byte count header"),
        );
        return Ok(());
    };
    let entry_len = match format_version {
        146 => REF_ENTRY_LEN_V146,
        153 | 162 | 176 => REF_ENTRY_LEN_V153,
        _ => REF_ENTRY_LEN,
    };
    let available_slots = cursor
        .remaining()
        .checked_div(entry_len)
        .ok_or_else(|| CodecError::Malformed("reference entry length is zero".into()))?;
    let expected_slots = if format_version < 200 {
        index_from_u32(declared_count).checked_add(1)
    } else {
        Some(index_from_u32(declared_count))
    };
    if expected_slots != Some(available_slots) || !cursor.remaining().is_multiple_of(entry_len) {
        tables
            .losses
            .push(VwxLossCode::ContainerNoncanonical.note(format!(
                "reference table declares {declared_count} entries in {} payload byte(s)",
                cursor.remaining()
            )));
    }
    let slots = expected_slots.map_or(available_slots, |exp| exp.min(available_slots));
    let retain = u64_from_index(slots)
        .checked_mul(u64_from_index(size_of::<RefTableEntry>()))
        .ok_or_else(|| CodecError::Malformed("ref table retention charge overflow".into()))?;
    ctx.retain_bytes(retain, "vwx.ref-table")?;
    let mut entries = Vec::new();
    entries.try_reserve_exact(slots).map_err(|_| {
        CodecError::Malformed("out of memory while reserving reference table".into())
    })?;
    for _ in 0..slots {
        if !work.charge() {
            tables.losses.push(
                VwxLossCode::BodyScanCapped.note("reference table decoding reached its work bound"),
            );
            break;
        }
        let entry = match entry_len {
            REF_ENTRY_LEN_V146 => cursor.u32_le().map(|addr| RefTableEntry {
                addr: u64::from(addr),
                extra: 0,
            }),
            REF_ENTRY_LEN_V153 => match (cursor.u32_le(), cursor.u32_le()) {
                (Some(addr), Some(extra)) => Some(RefTableEntry {
                    addr: u64::from(addr),
                    extra,
                }),
                _ => None,
            },
            _ => match (cursor.u64_le(), cursor.u32_le()) {
                (Some(addr), Some(extra)) => Some(RefTableEntry { addr, extra }),
                _ => None,
            },
        };
        let Some(entry) = entry else {
            break;
        };
        entries.push(entry);
    }
    tables.ref_table = RefTable {
        declared_count,
        entries,
    };
    Ok(())
}

fn parse_class(rec: Record<'_>, format_version: u32) -> Option<ClassEntry> {
    let p = rec.payload();
    match (format_version, p.len()) {
        (195..=232, CLASS_PAYLOAD_LEN) => {
            let flags_50 = p[0];
            let fill_palette_idx = View::u16_le_at(p, 0x04)?;
            let pen_palette_idx = View::u16_le_at(p, 0x06)?;
            let pen = View::i32_le_at(p, 0x0a)?;
            let line_weight = u16::from(p[0x0e]);
            let fill = View::i32_le_at(p, 0x10)?;
            let visibility = match p[0x66] {
                0 => Visibility::Visible,
                0xff => Visibility::Invisible,
                2 => Visibility::Greyed,
                other => Visibility::Unknown(i16::from(other)),
            };
            Some(ClassEntry {
                record_index: rec.index(),
                ref_num: rec.ref_num(),
                name: None,
                flags_50,
                use_class_attrs: (flags_50 & 0x80) != 0,
                fill_palette_idx,
                pen_palette_idx,
                pen,
                line_weight,
                fill,
                visibility,
            })
        }
        (146 | 153 | 162, CLASS_PAYLOAD_LEN_V146) => {
            let flags_50 = p[0];
            let fill_palette_idx = View::u16_le_at(p, 0x04)?;
            let pen_palette_idx = View::u16_le_at(p, 0x06)?;
            let pen = i32::from(p[0x0a].cast_signed());
            let line_weight = u16::from(p[0x0b]);
            let fill = i32::from(p[0x0c]);
            let visibility = if format_version == 146 {
                match View::i16_le_at(p, 0x42)? {
                    0 => Visibility::Visible,
                    -1 => Visibility::Invisible,
                    2 => Visibility::Greyed,
                    other => Visibility::Unknown(other),
                }
            } else {
                Visibility::Unknown(0)
            };
            Some(ClassEntry {
                record_index: rec.index(),
                ref_num: rec.ref_num(),
                name: None,
                flags_50,
                use_class_attrs: (flags_50 & 0x80) != 0,
                fill_palette_idx,
                pen_palette_idx,
                pen,
                line_weight,
                fill,
                visibility,
            })
        }
        (176, CLASS_PAYLOAD_LEN_V176) | (182 | 186, CLASS_PAYLOAD_LEN_V182) => {
            let flags_50 = p[0];
            let fill_palette_idx = View::u16_le_at(p, 0x04)?;
            let pen_palette_idx = View::u16_le_at(p, 0x06)?;
            let pen = View::i32_le_at(p, 0x0a)?;
            let line_weight = u16::from(p[0x0e]);
            let fill = View::i32_le_at(p, 0x10)?;
            Some(ClassEntry {
                record_index: rec.index(),
                ref_num: rec.ref_num(),
                name: None,
                flags_50,
                use_class_attrs: (flags_50 & 0x80) != 0,
                fill_palette_idx,
                pen_palette_idx,
                pen,
                line_weight,
                fill,
                visibility: Visibility::Unknown(0),
            })
        }
        _ => None,
    }
}

fn parse_layer(
    ctx: &DecodeContext<'_>,
    rec: Record<'_>,
    layout: LayerLayout,
    order: usize,
) -> Result<Option<(LayerEntry, bool)>, CodecError> {
    let p = rec.payload();
    let min_len = match layout.texts {
        Some(texts_off) => texts_off,
        None => layout
            .layer_type
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("layer record type offset overflow".into()))?,
    };
    if p.len() < min_len {
        return Ok(None);
    }
    let vis_raw = View::i16_le_at(p, layout.visibility).unwrap_or(0);
    let visibility = match vis_raw {
        0 => Visibility::Visible,
        -1 => Visibility::Invisible,
        2 => Visibility::Greyed,
        other => Visibility::Unknown(other),
    };
    let scale = View::f64_le_at(p, layout.scale)
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(1.0);
    let elevation_mm = layout
        .elevation
        .and_then(|off| View::f64_le_at(p, off))
        .filter(|v| v.is_finite())
        .unwrap_or(0.0);
    let ltype_raw = p.get(layout.layer_type).copied().unwrap_or(0);
    let kind = match ltype_raw {
        1 => LayerKind::Design,
        2 => LayerKind::Sheet,
        other => LayerKind::Unknown(other),
    };

    let (name, title, level, legacy_unverified) = if let Some(pascal_off) = layout.pascal_name {
        let (decoded, unverified) = decode_pascal_str(p, pascal_off, NAME_STR63_LEN);
        (decoded, String::new(), String::new(), unverified)
    } else if let Some(texts_off) = layout.texts {
        let mut texts = [String::new(), String::new(), String::new()];
        let mut cursor = View::over_retained(p.get(texts_off..).unwrap_or(&[]));
        for slot in &mut texts {
            let Some(byte_len) = cursor.u32_le() else {
                break;
            };
            let len = index_from_u32(byte_len);
            if !len.is_multiple_of(2) || cursor.remaining() < len {
                break;
            }
            let Some(text_bytes) = cursor.take(len) else {
                break;
            };
            *slot = cadmpeg_core::decode::utf16le_lossy_text(text_bytes, len / 2, false)?;
        }
        let [first, second, third] = texts;
        (first, second, third, false)
    } else {
        (String::new(), String::new(), String::new(), false)
    };
    let is_private = name.starts_with("__NNA_");
    let retain = u64_from_index(name.len())
        .checked_add(u64_from_index(title.len()))
        .and_then(|n| n.checked_add(u64_from_index(level.len())))
        .and_then(|n| n.checked_add(u64_from_index(size_of::<LayerEntry>())))
        .ok_or_else(|| CodecError::Malformed("layer retention charge overflow".into()))?;
    ctx.retain_bytes(retain, "vwx.layer")?;

    Ok(Some((
        LayerEntry {
            record_index: rec.index(),
            ref_num: rec.ref_num(),
            order,
            kind,
            visibility,
            elevation_mm,
            scale,
            name,
            title,
            level,
            is_private,
        },
        legacy_unverified,
    )))
}

fn parse_dcdn_palette(
    ctx: &DecodeContext<'_>,
    tdmd: Tdmd<'_>,
    work: &WorkBudget,
) -> Result<Result<Option<ColorPalette>, LossNote>, CodecError> {
    if tdmd.version > 5 {
        return Ok(Err(VwxLossCode::LayoutUnsupported.note(format!(
            "DCDN palette version {} is not verified",
            tdmd.version
        ))));
    }
    let (Some(cyan_field), Some(magenta_field), Some(yellow_field), Some(black_field)) =
        (tdmd.field(2), tdmd.field(3), tdmd.field(4), tdmd.field(5))
    else {
        return Ok(Ok(None));
    };
    if cyan_field.kind != 8
        || magenta_field.kind != 8
        || yellow_field.kind != 8
        || black_field.kind != 8
    {
        return Ok(Err(
            VwxLossCode::LayoutUnsupported.note("DCDN palette channel field kind is not f32")
        ));
    }
    let in_use = tdmd.field(1).and_then(|f| f.u32_at(0)).unwrap_or(0);
    let count = index_from_u32(cyan_field.count)
        .min(index_from_u32(magenta_field.count))
        .min(index_from_u32(yellow_field.count))
        .min(index_from_u32(black_field.count));
    let avail = (cyan_field.bytes.len() / 4)
        .min(magenta_field.bytes.len() / 4)
        .min(yellow_field.bytes.len() / 4)
        .min(black_field.bytes.len() / 4);
    let entry_count = count.min(avail);
    let retain = u64_from_index(entry_count)
        .checked_mul(3)
        .ok_or_else(|| CodecError::Malformed("palette retention charge overflow".into()))?;
    ctx.retain_bytes(retain, "vwx.palette")?;
    let mut colors = Vec::new();
    colors.try_reserve_exact(entry_count).map_err(|_| {
        CodecError::Malformed("out of memory while reserving colour palette".into())
    })?;
    for idx in 0..entry_count {
        if !work.charge() {
            break;
        }
        let (Some(cyan), Some(magenta), Some(yellow), Some(black)) = (
            cyan_field.f32_at(idx),
            magenta_field.f32_at(idx),
            yellow_field.f32_at(idx),
            black_field.f32_at(idx),
        ) else {
            break;
        };
        let to_channel = |ink: f32| -> u8 {
            let frac = (1.0_f64 - f64::from(ink)) * (1.0_f64 - f64::from(black));
            if frac.is_finite() {
                cadmpeg_core::convert::unit_f64_to_u8(frac.clamp(0.0, 1.0))
            } else {
                0
            }
        };
        colors.push([to_channel(cyan), to_channel(magenta), to_channel(yellow)]);
    }
    Ok(Ok(Some(ColorPalette { in_use, colors })))
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, WorkBudget};
    use cadmpeg_ir::design::units::UnitSymbol;

    use super::{
        parse_doc_header, AngleUnit, DocumentTables, LayerKind, Tdmd, UnitFormat, Visibility,
    };
    use crate::records::{kind, RecordHeaderLayout, RecordTree};
    use crate::test_support::{
        build_class_record, build_class_record_for_version, build_dcdn_palette, build_doc_header,
        build_layer_record, build_legacy_doc_header, build_name_list_legacy, build_name_list_v195,
        build_name_list_v200, build_record, build_ref_table,
    };

    #[test]
    fn parses_doc_header_units_origin_and_page_across_versions() {
        for (doc_len, shift) in [(0x9c0, -12), (0x9d4, -12), (0x9dc, -4), (0x9e0, 0)] {
            let doc =
                build_doc_header(doc_len, shift, 25.4, "Millimeters", "mm", 1, [125.0, -50.0]);
            let arena = DecodeArena::new();
            let (ctx, view) =
                DecodeContext::from_root_bytes(&doc, &arena, &DecodePolicy::default()).unwrap();
            let parsed = parse_doc_header(&ctx, view).unwrap().unwrap();
            assert_eq!(parsed.primary_units.name, "Millimeters");
            assert_eq!(parsed.primary_units.mark, "mm");
            assert_eq!(parsed.primary_units.format, UnitFormat::Decimal);
            assert_eq!(
                parsed.primary_units.to_length_symbol(),
                Some(UnitSymbol::Mm)
            );
            assert_eq!(parsed.angle_unit, AngleUnit::Radians);
            assert_eq!(parsed.angle_unit.to_unit_symbol(), Some(UnitSymbol::Rad));
            assert_eq!(parsed.user_origin_mm, [125.0, -50.0]);
            ctx.finish_session().unwrap();
        }
    }

    #[test]
    fn parses_tables_for_v200_and_v195() {
        for (ver, layout) in [
            (195, RecordHeaderLayout::V195),
            (199, RecordHeaderLayout::V195),
            (210, RecordHeaderLayout::V200),
            (217, RecordHeaderLayout::V200),
            (223, RecordHeaderLayout::V200),
            (232, RecordHeaderLayout::V200),
        ] {
            let mut body = Vec::new();
            body.extend_from_slice(&build_ref_table(
                layout,
                ver,
                &[(0, 0), (0x2000, 0), (0x3000, 1)],
            ));
            let names_rec = if ver < 200 {
                build_name_list_v195(&[(0, ""), (2, "None"), (3, "Dimension")])
            } else {
                build_name_list_v200(&[(0, ""), (2, "None"), (3, "Dimension")])
            };
            body.extend_from_slice(&names_rec);
            body.extend_from_slice(&build_dcdn_palette(layout, 0x1000));
            body.extend_from_slice(&build_class_record(layout, 2, 0x1000, 0x80, 0));
            body.extend_from_slice(&build_class_record(layout, 3, 0x1000, 0x00, 0xff));
            body.extend_from_slice(&build_layer_record(
                layout, ver, 1, 0x1000, 1, 0, 1500.0, 48.0, "Design-1", "", "Level 1",
            ));
            body.extend_from_slice(&build_layer_record(
                layout, ver, 4, 0x1000, 2, 0, 0.0, 1.0, "Sheet-1", "", "",
            ));
            body.extend_from_slice(&build_record(layout, kind::END, 0, 0, 0x1000, [0; 16], &[]));

            let arena = DecodeArena::new();
            let (ctx, view) =
                DecodeContext::from_root_bytes(&body, &arena, &DecodePolicy::default()).unwrap();
            let work = WorkBudget::new(1024);
            let tree = RecordTree::parse(&ctx, view, layout, &work).unwrap();
            let tables = DocumentTables::parse(&ctx, &tree, ver, &work).unwrap();
            assert!(tables.losses.is_empty(), "{:?}", tables.losses);
            assert_eq!(tables.names.get(2), Some("None"));
            assert_eq!(tables.names.get(3), Some("Dimension"));
            assert_eq!(tables.ref_table.slot_count(), 3);
            assert_eq!(tables.ref_table.get(1).unwrap().addr, 0x2000);
            assert_eq!(tables.classes.len(), 2);
            assert_eq!(tables.classes[0].name.as_deref(), Some("None"));
            assert!(tables.classes[0].use_class_attrs);
            assert_eq!(tables.classes[1].visibility, Visibility::Invisible);
            assert_eq!(tables.layers.len(), 2);
            assert_eq!(tables.layers[0].kind, LayerKind::Design);
            assert_eq!(tables.layers[0].name, "Design-1");
            assert_eq!(tables.layers[0].level, "Level 1");
            assert!((tables.layers[0].elevation_mm - 1500.0).abs() < 1e-6);
            assert!((tables.layers[0].scale - 48.0).abs() < 1e-6);
            assert_eq!(tables.layers[1].kind, LayerKind::Sheet);
            assert!((tables.layers[1].elevation_mm - 0.0).abs() < 1e-6);
            assert_eq!(tables.palette.color(0), Some([255, 255, 255]));
            assert_eq!(tables.palette.color(1), Some([0, 0, 0]));
            assert_eq!(tables.palette.color(2), Some([255, 0, 0]));
            ctx.finish_session().unwrap();
        }
    }

    #[test]
    fn parses_legacy_doc_headers_and_tables_146_to_186() {
        for (doc_len, pri_off, sec_off) in [
            (0x858, 0xf2, 0x624),
            (0x874, 0xf2, 0x624),
            (0x880, 0xfe, 0x630),
            (0x8a8, 0x116, 0x658),
        ] {
            let doc = build_legacy_doc_header(doc_len, pri_off, sec_off, 25.4, "Millimeters", 1);
            let arena = DecodeArena::new();
            let (ctx, view) =
                DecodeContext::from_root_bytes(&doc, &arena, &DecodePolicy::default()).unwrap();
            let parsed = parse_doc_header(&ctx, view).unwrap().unwrap();
            assert_eq!(parsed.primary_units.name, "Millimeters");
            assert_eq!(
                parsed.primary_units.to_length_symbol(),
                Some(UnitSymbol::Mm)
            );
            assert_eq!(parsed.angle_unit, AngleUnit::Radians);
            assert_eq!(parsed.user_origin_mm, [0.0, 0.0]);
            ctx.finish_session().unwrap();
        }

        for (ver, layout) in [
            (146, RecordHeaderLayout::V146),
            (153, RecordHeaderLayout::V146),
            (162, RecordHeaderLayout::V146),
            (176, RecordHeaderLayout::V146),
            (182, RecordHeaderLayout::V182),
            (186, RecordHeaderLayout::V182),
        ] {
            let mut body = Vec::new();
            body.extend_from_slice(&build_ref_table(
                layout,
                ver,
                &[(0, 0), (0x2000, 0), (0x3000, 1)],
            ));
            body.extend_from_slice(&build_name_list_legacy(
                layout,
                ver,
                &[(0, ""), (2, "None"), (3, "LegacyClass")],
            ));
            body.extend_from_slice(&build_class_record_for_version(
                layout, ver, 2, 0x1000, 0x80, 0,
            ));
            body.extend_from_slice(&build_class_record_for_version(
                layout, ver, 3, 0x1000, 0x00, -1,
            ));
            let elev = if ver == 146 { 500.0 } else { 0.0 };
            body.extend_from_slice(&build_layer_record(
                layout,
                ver,
                1,
                0x1000,
                1,
                0,
                elev,
                50.0,
                "Layer-Old",
                "",
                "",
            ));
            body.extend_from_slice(&build_record(layout, kind::END, 0, 0, 0x1000, [0; 16], &[]));

            let arena = DecodeArena::new();
            let (ctx, view) =
                DecodeContext::from_root_bytes(&body, &arena, &DecodePolicy::default()).unwrap();
            let work = WorkBudget::new(1024);
            let tree = RecordTree::parse(&ctx, view, layout, &work).unwrap();
            let tables = DocumentTables::parse(&ctx, &tree, ver, &work).unwrap();
            assert!(tables.losses.is_empty(), "ver={ver}: {:?}", tables.losses);
            assert_eq!(tables.names.get(2), Some("None"));
            assert_eq!(tables.names.get(3), Some("LegacyClass"));
            assert_eq!(tables.ref_table.slot_count(), 3);
            assert_eq!(tables.ref_table.get(1).unwrap().addr, 0x2000);
            assert_eq!(tables.classes.len(), 2);
            assert_eq!(tables.classes[0].name.as_deref(), Some("None"));
            assert!(tables.classes[0].use_class_attrs);
            if ver == 146 {
                assert_eq!(tables.classes[1].visibility, Visibility::Invisible);
                assert!((tables.layers[0].elevation_mm - 500.0).abs() < 1e-6);
            } else {
                assert_eq!(tables.classes[1].visibility, Visibility::Unknown(0));
            }
            assert_eq!(tables.layers.len(), 1);
            assert_eq!(tables.layers[0].kind, LayerKind::Design);
            assert_eq!(tables.layers[0].name, "Layer-Old");
            assert!((tables.layers[0].scale - 50.0).abs() < 1e-6);
            ctx.finish_session().unwrap();
        }
    }

    #[test]
    fn tdmd_reads_borrowed_fields_without_allocation() {
        let mut payload = b"TDMD".to_vec();
        payload.extend_from_slice(&5_u16.to_le_bytes());
        payload.extend_from_slice(b"NDCD");
        payload.extend_from_slice(&1_u16.to_le_bytes());
        payload.extend_from_slice(&16_u32.to_le_bytes());
        payload.extend_from_slice(&7_u16.to_le_bytes());
        payload.extend_from_slice(&6_u32.to_le_bytes());
        payload.extend_from_slice(&8_u16.to_le_bytes());
        payload.extend_from_slice(&1_u32.to_le_bytes());
        payload.extend_from_slice(&42_u32.to_le_bytes());

        let tdmd = Tdmd::parse(&payload).unwrap();
        assert_eq!(tdmd.version, 5);
        assert_eq!(&tdmd.key, b"DCDN");
        assert_eq!(tdmd.field(7).unwrap().u32_at(0), Some(42));
        assert!(tdmd.field(99).is_none());
    }

    #[test]
    fn parses_class_signed_pen_and_single_byte_line_weight() {
        let mut legacy_payload = vec![0_u8; 68];
        legacy_payload[0x0a] = 0xfc;
        legacy_payload[0x0b] = 7;
        let legacy_rec = build_record(
            RecordHeaderLayout::V146,
            kind::CLASS,
            2,
            0,
            0x1000,
            [0; 16],
            &legacy_payload,
        );
        let arena = DecodeArena::new();
        let (ctx, view) =
            DecodeContext::from_root_bytes(&legacy_rec, &arena, &DecodePolicy::default()).unwrap();
        let work = WorkBudget::new(64);
        let tree = RecordTree::parse(&ctx, view, RecordHeaderLayout::V146, &work).unwrap();
        let tables = DocumentTables::parse(&ctx, &tree, 162, &work).unwrap();
        assert_eq!(tables.classes[0].pen, -4);
        assert_eq!(tables.classes[0].line_weight, 7);
        ctx.finish_session().unwrap();

        let mut modern_payload = vec![0_u8; 108];
        modern_payload[0x0a..0x0e].copy_from_slice(&2_i32.to_le_bytes());
        modern_payload[0x0e] = 2;
        modern_payload[0x0f] = 0xcf;
        let modern_rec = build_record(
            RecordHeaderLayout::V200,
            kind::CLASS,
            2,
            0,
            0x1000,
            [0; 16],
            &modern_payload,
        );
        let (ctx, view) =
            DecodeContext::from_root_bytes(&modern_rec, &arena, &DecodePolicy::default()).unwrap();
        let tree = RecordTree::parse(&ctx, view, RecordHeaderLayout::V200, &work).unwrap();
        let tables = DocumentTables::parse(&ctx, &tree, 210, &work).unwrap();
        assert_eq!(tables.classes[0].pen, 2);
        assert_eq!(tables.classes[0].line_weight, 2);
        ctx.finish_session().unwrap();
    }

    #[test]
    fn validates_doc_header_version_tdmd_offsets_and_dcdn_version() {
        assert!(super::doc_header_layout_verified(210, 0x9e0));
        assert!(super::doc_header_layout_verified(232, 0x9e0));
        assert!(!super::doc_header_layout_verified(233, 0x9e0));
        assert!(!super::doc_header_layout_verified(146, 0x9e0));

        // Directory offset 0 overlaps the 6-byte directory table and must be rejected.
        let mut aliased_tdmd = b"TDMD".to_vec();
        aliased_tdmd.extend_from_slice(&5_u16.to_le_bytes());
        aliased_tdmd.extend_from_slice(b"NDCD");
        aliased_tdmd.extend_from_slice(&1_u16.to_le_bytes());
        aliased_tdmd.extend_from_slice(&12_u32.to_le_bytes());
        aliased_tdmd.extend_from_slice(&1_u16.to_le_bytes());
        aliased_tdmd.extend_from_slice(&0_u32.to_le_bytes());
        aliased_tdmd.extend_from_slice(&[0_u8; 6]);
        assert!(Tdmd::parse(&aliased_tdmd).unwrap().field_at(0).is_none());

        let mut future_dcdn = b"TDMD".to_vec();
        future_dcdn.extend_from_slice(&9_u16.to_le_bytes());
        future_dcdn.extend_from_slice(b"NDCD");
        future_dcdn.extend_from_slice(&0_u16.to_le_bytes());
        future_dcdn.extend_from_slice(&0_u32.to_le_bytes());
        let rec = build_record(
            RecordHeaderLayout::V200,
            kind::USER_DATA,
            0,
            0,
            0x1000,
            [0; 16],
            &future_dcdn,
        );
        let arena = DecodeArena::new();
        let (ctx, view) =
            DecodeContext::from_root_bytes(&rec, &arena, &DecodePolicy::default()).unwrap();
        let work = WorkBudget::new(64);
        let tree = RecordTree::parse(&ctx, view, RecordHeaderLayout::V200, &work).unwrap();
        let tables = DocumentTables::parse(&ctx, &tree, 232, &work).unwrap();
        assert!(tables
            .losses
            .iter()
            .any(|loss| crate::loss::VwxLossCode::LayoutUnsupported.matches(loss)));
        ctx.finish_session().unwrap();
    }

    #[test]
    fn decodes_shift_jis_pascal_strings_and_flags_ambiguous_non_ascii() {
        let mut sjis = vec![12_u8];
        sjis.extend_from_slice(b"\x83~\x83\x8a\x83\x81\x81[\x83g\x83\x8b");
        sjis.resize(64, 0);
        let (text, unverified) = super::decode_pascal_str(&sjis, 0, 64);
        assert_eq!(text, "ミリメートル");
        assert!(!unverified);

        let mut latin = vec![4_u8];
        latin.extend_from_slice(b"Caf\xe9");
        latin.resize(64, 0);
        let (text, unverified) = super::decode_pascal_str(&latin, 0, 64);
        assert_eq!(text, "Café");
        assert!(unverified);
    }
}
