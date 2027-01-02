// SPDX-License-Identifier: Apache-2.0
//! Bounded BRL-CAD v4 (`.g`) 128-byte granule detection, `ID_IDENT` header
//! parsing, and granule inventory scanning.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::BrlcadLossCode;

/// Fixed byte length of every BRL-CAD v4 database granule.
pub(crate) const GRANULE_LEN: usize = 128;

/// Record identifier byte for a v4 `ID_IDENT` database header granule.
pub(crate) const ID_IDENT: u8 = b'I';

/// Maximum work steps when scanning BRL-CAD v4 granules.
// resource-cap: MAX_V4_SCAN_WORK = 4
pub(crate) const MAX_V4_SCAN_WORK: usize = 1 << 20;

/// Maximum granules recorded before capping a v4 database scan.
// resource-cap: MAX_V4_GRANULES = 2
const MAX_V4_GRANULES: usize = 1_000_000;

/// BRL-CAD v4 `i_units` code from the `ID_IDENT` granule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum V4Unit {
    None,
    Mm,
    Cm,
    M,
    In,
    Ft,
    Um,
    Km,
    Yd,
    Mi,
    Unknown(u8),
}

impl V4Unit {
    pub(crate) const fn from_code(code: u8) -> Self {
        match code {
            0 => Self::None,
            1 => Self::Mm,
            2 => Self::Cm,
            3 => Self::M,
            4 => Self::In,
            5 => Self::Ft,
            6 => Self::Um,
            7 => Self::Km,
            8 => Self::Yd,
            9 => Self::Mi,
            other => Self::Unknown(other),
        }
    }

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Mm => "mm",
            Self::Cm => "cm",
            Self::M => "m",
            Self::In => "in",
            Self::Ft => "ft",
            Self::Um => "um",
            Self::Km => "km",
            Self::Yd => "yd",
            Self::Mi => "mi",
            Self::Unknown(_) => "unknown",
        }
    }

    pub(crate) const fn unit_symbol(self) -> Option<UnitSymbol> {
        match self {
            Self::Mm => Some(UnitSymbol::Mm),
            Self::Cm => Some(UnitSymbol::Cm),
            Self::M => Some(UnitSymbol::M),
            Self::In => Some(UnitSymbol::In),
            Self::Ft => Some(UnitSymbol::Ft),
            Self::Um => Some(UnitSymbol::Um),
            Self::Km => Some(UnitSymbol::Km),
            Self::Yd => Some(UnitSymbol::Yd),
            Self::Mi => Some(UnitSymbol::Mi),
            Self::None | Self::Unknown(_) => None,
        }
    }
}

/// Classification of BRL-CAD v4 granule record identifier bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum V4GranuleKind {
    Ident,
    Solid,
    Combination,
    Member,
    ArsHeader,
    ArsData,
    PolyHeader,
    PolyData,
    BsplineSolid,
    BsplineSurface,
    Arbn,
    Pipe,
    Sketch,
    Extrude,
    Free,
    Empty,
    Unknown(u8),
}

impl V4GranuleKind {
    pub(crate) const fn from_id(id: u8) -> Self {
        match id {
            b'I' => Self::Ident,
            b'S' => Self::Solid,
            b'C' => Self::Combination,
            b'M' => Self::Member,
            b'A' => Self::ArsHeader,
            b'B' => Self::ArsData,
            b'P' => Self::PolyHeader,
            b'Q' => Self::PolyData,
            b'b' => Self::BsplineSolid,
            b'D' | b'd' => Self::BsplineSurface,
            b'a' => Self::Arbn,
            b'p' => Self::Pipe,
            b'K' => Self::Sketch,
            b'X' => Self::Extrude,
            b'F' => Self::Free,
            0 => Self::Empty,
            other => Self::Unknown(other),
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Ident => "ID_IDENT",
            Self::Solid => "ID_SOLID",
            Self::Combination => "ID_COMB",
            Self::Member => "ID_MEMB",
            Self::ArsHeader => "ID_ARS_A",
            Self::ArsData => "ID_ARS_B",
            Self::PolyHeader => "ID_P_HEAD",
            Self::PolyData => "ID_P_DATA",
            Self::BsplineSolid => "ID_BSOLID",
            Self::BsplineSurface => "ID_BSURF",
            Self::Arbn => "ID_ARBN",
            Self::Pipe => "ID_PIPE",
            Self::Sketch => "ID_SKETCH",
            Self::Extrude => "ID_EXTR",
            Self::Free => "ID_FREE",
            Self::Empty => "EMPTY",
            Self::Unknown(_) => "UNKNOWN",
        }
    }

    pub(crate) const fn is_body_granule(self) -> bool {
        !matches!(self, Self::Ident | Self::Free | Self::Empty)
    }
}

/// Parsed BRL-CAD v4 header metadata and granule inventory.
#[derive(Debug, Clone)]
pub(crate) struct ParsedV4 {
    pub(crate) version: String,
    pub(crate) title: String,
    pub(crate) unit_code: u8,
    pub(crate) unit: V4Unit,
    pub(crate) total_granules: usize,
    pub(crate) body_granules: usize,
    pub(crate) free_granules: usize,
    pub(crate) trailing_bytes: usize,
    pub(crate) granule_counts: BTreeMap<&'static str, usize>,
}

/// Returns `true` when `bytes` begins with a valid 128-byte BRL-CAD v4
/// `ID_IDENT` granule (`'I'`, unit code `0..=9`, version `"v4\0\0\0\0"`, and
/// printable ASCII/UTF-8 title).
pub(crate) fn looks_like_v4_header(bytes: &[u8]) -> bool {
    let Some(granule) = bytes.get(..GRANULE_LEN) else {
        return false;
    };
    if granule.first() != Some(&ID_IDENT) {
        return false;
    }
    if granule.get(1).is_none_or(|&u| u > 9) {
        return false;
    }
    if granule.get(2..8) != Some(b"v4\0\0\0\0".as_slice()) {
        return false;
    }
    let Some(title_raw) = granule.get(8..80) else {
        return false;
    };
    is_valid_c_text(title_raw)
}

fn is_valid_c_text(slice: &[u8]) -> bool {
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    let Some(prefix) = slice.get(..end) else {
        return false;
    };
    let Ok(text) = std::str::from_utf8(prefix) else {
        return false;
    };
    text.chars()
        .all(|ch| !ch.is_control() || matches!(ch, '\t' | '\n' | '\r'))
}

fn decode_c_string(slice: &[u8]) -> String {
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    let prefix = slice.get(..end).unwrap_or_default();
    String::from_utf8_lossy(prefix).trim().to_owned()
}

/// Parses a BRL-CAD v4 database header granule and scans remaining 128-byte
/// granules under `budget`.
pub(crate) fn parse_v4(
    mut root: View<'_>,
    budget: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> Result<ParsedV4, CodecError> {
    let Some(ident) = root.take(GRANULE_LEN) else {
        return Err(CodecError::WrongFormat(
            "input is shorter than one 128-byte BRL-CAD v4 granule".into(),
        ));
    };
    if !looks_like_v4_header(ident) {
        return Err(CodecError::WrongFormat(
            "input does not open with a valid BRL-CAD v4 ID_IDENT granule".into(),
        ));
    }

    let Some(&unit_code) = ident.get(1) else {
        return Err(CodecError::WrongFormat(
            "input is missing BRL-CAD v4 unit code".into(),
        ));
    };
    let unit = V4Unit::from_code(unit_code);
    let version = decode_c_string(ident.get(2..8).unwrap_or_default());
    let title = decode_c_string(ident.get(8..80).unwrap_or_default());

    let mut granule_counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    granule_counts.insert(V4GranuleKind::Ident.label(), 1);

    let mut total_granules = 1_usize;
    let mut body_granules = 0_usize;
    let mut free_granules = 0_usize;
    let mut scan_capped = false;

    while root.remaining() >= GRANULE_LEN {
        if total_granules >= MAX_V4_GRANULES || !budget.charge() {
            scan_capped = true;
            losses.push(BrlcadLossCode::ScanCapped.note(format!(
                "BRL-CAD v4 granule scan stopped at {total_granules} granules due to scan bound"
            )));
            break;
        }
        let Some(granule) = root.take(GRANULE_LEN) else {
            break;
        };
        total_granules = total_granules
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("BRL-CAD v4 granule count overflow".into()))?;
        let Some(&kind_byte) = granule.first() else {
            break;
        };
        let kind = V4GranuleKind::from_id(kind_byte);
        let count = granule_counts.entry(kind.label()).or_insert(0);
        *count = count
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("BRL-CAD v4 kind count overflow".into()))?;
        if kind.is_body_granule() {
            body_granules = body_granules
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("BRL-CAD v4 body count overflow".into()))?;
        } else if matches!(kind, V4GranuleKind::Free | V4GranuleKind::Empty) {
            free_granules = free_granules
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("BRL-CAD v4 free count overflow".into()))?;
        }
    }

    let trailing_bytes = if scan_capped { 0 } else { root.remaining() };
    if trailing_bytes > 0 {
        losses.push(BrlcadLossCode::ContainerTruncated.note(format!(
            "BRL-CAD v4 database has {trailing_bytes} trailing bytes shorter than a 128-byte granule"
        )));
    }

    Ok(ParsedV4 {
        version,
        title,
        unit_code,
        unit,
        total_granules,
        body_granules,
        free_granules,
        trailing_bytes,
        granule_counts,
    })
}
