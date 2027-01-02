// SPDX-License-Identifier: Apache-2.0
//! Bentley `MicroStation` DGN V7 (ISFF) header, TCB, and element-stream reader.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::container::{ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{u64_from_index, View, WorkBudget};
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::DgnLossCode;

/// Standard byte size of an ISFF Type 9 Terminal Control Block (TCB) element.
pub(crate) const TCB_STANDARD_LEN: usize = 1536;
/// Minimum word-to-follow count covering the TCB global origin at offset 1240..1264.
const TCB_MIN_WTF: u16 = 630;
/// Maximum word-to-follow count accepted for an initial TCB record.
const TCB_MAX_WTF: u16 = 2048;
/// ISFF end-of-file sentinel word.
pub(crate) const EOF_SENTINEL: u16 = 0xFFFF;
/// Element type identifier for the Terminal Control Block (TCB).
pub(crate) const ELEMENT_TYPE_TCB: u8 = 9;
/// Element type identifier for the level symbology / color table.
pub(crate) const ELEMENT_TYPE_COLOR_TABLE: u8 = 5;
/// Maximum recognized ISFF element type number during header validation.
// resource-cap: MAX_KNOWN_ELEMENT_TYPE = 1
const MAX_KNOWN_ELEMENT_TYPE: u8 = 111;
/// Upper bound on element headers scanned during one decode.
// resource-cap: MAX_V7_ELEMENTS = 4
pub(crate) const MAX_V7_ELEMENTS: usize = 500_000;
/// Upper bound on work units spent scanning V7 element framing.
// resource-cap: MAX_V7_SCAN_WORK = 4
pub(crate) const MAX_V7_SCAN_WORK: usize = 1_000_000;

/// TCB offset of the `subunits_per_master` middle-endian 32-bit integer.
const TCB_OFF_SUB_PER_MASTER: usize = 1112;
/// TCB offset of the `uor_per_subunit` middle-endian 32-bit integer.
const TCB_OFF_UOR_PER_SUB: usize = 1116;
/// TCB offset of the two-byte master unit ASCII label.
const TCB_OFF_MASTER_UNIT_LABEL: usize = 1120;
/// TCB offset of the two-byte sub unit ASCII label.
const TCB_OFF_SUB_UNIT_LABEL: usize = 1122;
const TCB_OFF_UNIT_LABELS_END: usize = TCB_OFF_SUB_UNIT_LABEL + 2;
/// TCB offset of the flag byte whose `0x40` bit denotes a 3D design file.
const TCB_OFF_DIMENSION_FLAGS: usize = 1214;
/// TCB offset of the three VAX D-float global origin coordinates (`X`, `Y`, `Z`).
const TCB_OFF_GLOBAL_ORIGIN_X: usize = 1240;
const TCB_OFF_GLOBAL_ORIGIN_Y: usize = 1248;
const TCB_OFF_GLOBAL_ORIGIN_Z: usize = 1256;
const TCB_MIN_GLOBAL_ORIGIN_END: usize = TCB_OFF_GLOBAL_ORIGIN_Z + 8;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct V7Tcb {
    pub(crate) dimension: u8,
    pub(crate) sub_per_master: u32,
    pub(crate) uor_per_sub: u32,
    pub(crate) master_unit_label: Option<String>,
    pub(crate) sub_unit_label: Option<String>,
    pub(crate) global_origin_uor: Option<[f64; 3]>,
    pub(crate) global_origin_master: Option<[f64; 3]>,
    pub(crate) element_len: usize,
    pub(crate) level: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct V7ScanSummary {
    pub(crate) element_count: usize,
    pub(crate) graphic_count: usize,
    pub(crate) deleted_count: usize,
    pub(crate) color_table_present: bool,
    pub(crate) has_eof_sentinel: bool,
    pub(crate) element_types: BTreeSet<u8>,
}

/// Checks whether `prefix` begins with a structurally valid DGN V7 (ISFF)
/// Type 9 TCB element header.
pub(crate) fn is_v7(prefix: &[u8]) -> bool {
    if prefix.len() < TCB_STANDARD_LEN {
        return false;
    }
    let Some(w0) = View::u16_le_at(prefix, 0) else {
        return false;
    };
    let Some(wtf) = View::u16_le_at(prefix, 2) else {
        return false;
    };
    let deleted = (w0 >> 15) & 1 != 0;
    let [_, w0_hi] = w0.to_le_bytes();
    let etype = w0_hi & 0x7F;
    // ISFF Type 9 TCB headers may set high flag bits in word 0 low byte
    // (such as 0xC8 on 3D design files); only reject deleted headers.
    if etype != ELEMENT_TYPE_TCB || deleted {
        return false;
    }
    if !(TCB_MIN_WTF..=TCB_MAX_WTF).contains(&wtf) {
        return false;
    }
    let Some(tcb_len) = element_byte_len(wtf) else {
        return false;
    };
    if tcb_len < TCB_MIN_GLOBAL_ORIGIN_END {
        return false;
    }
    if let Some(next_w0) = View::u16_le_at(prefix, tcb_len) {
        if next_w0 == EOF_SENTINEL {
            return true;
        }
        let [_, next_hi] = next_w0.to_le_bytes();
        let next_type = next_hi & 0x7F;
        let Some(next_wtf) = tcb_len
            .checked_add(2)
            .and_then(|off| View::u16_le_at(prefix, off))
        else {
            return false;
        };
        if next_type == 0 || next_type > MAX_KNOWN_ELEMENT_TYPE || next_wtf < 16 {
            return false;
        }
    }
    // Reject arbitrary buffers whose unit label slots contain non-ASCII control bytes.
    if let Some(labels) = prefix.get(TCB_OFF_MASTER_UNIT_LABEL..TCB_OFF_UNIT_LABELS_END) {
        let valid_label_bytes = labels.iter().all(|&b| b == 0 || (0x20..=0x7E).contains(&b));
        if !valid_label_bytes {
            return false;
        }
    }
    true
}

/// Computes `(words_to_follow + 2) * 2` without overflow.
pub(crate) fn element_byte_len(wtf: u16) -> Option<usize> {
    (usize::from(wtf)).checked_add(2)?.checked_mul(2)
}

/// Reads an ISFF middle-endian (PDP-11 / VAX word-swapped) 32-bit unsigned integer.
pub(crate) fn read_me_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let hi = View::u16_le_at(bytes, offset)?;
    let lo = View::u16_le_at(bytes, offset.checked_add(2)?)?;
    Some((u32::from(hi) << 16) | u32::from(lo))
}

/// Reads an ISFF middle-endian (PDP-11 / VAX word-swapped) 32-bit signed integer.
pub(crate) fn read_me_i32(bytes: &[u8], offset: usize) -> Option<i32> {
    read_me_u32(bytes, offset).map(u32::cast_signed)
}

/// Working-unit conversion parameters derived from the V7 TCB.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct V7WorkingUnits {
    pub(crate) mm_per_master: f64,
    pub(crate) uor_per_master: f64,
    pub(crate) mm_per_uor: f64,
    pub(crate) global_origin_uor: [f64; 3],
    pub(crate) unit_label_recognized: bool,
    pub(crate) scale_valid: bool,
}

impl V7WorkingUnits {
    /// Converts a stored element UOR coordinate point into canonical CADIR millimeters.
    pub(crate) fn point_uor_to_mm(&self, uor: [f64; 3]) -> [f64; 3] {
        let [ux, uy, uz] = uor;
        let [gx, gy, gz] = self.global_origin_uor;
        [
            (ux - gx) * self.mm_per_uor,
            (uy - gy) * self.mm_per_uor,
            (uz - gz) * self.mm_per_uor,
        ]
    }

    /// Converts a stored element UOR distance/radius/length into canonical CADIR millimeters.
    pub(crate) fn length_uor_to_mm(&self, uor: f64) -> f64 {
        uor * self.mm_per_uor
    }
}

/// Resolves TCB master-unit label and UOR scale into canonical millimeter conversion factors.
///
/// Falls back honestly to `1.0` mm/master unit when the label is absent/unrecognized or
/// `sub_per_master * uor_per_sub == 0`.
pub(crate) fn resolve_working_units(tcb: &V7Tcb) -> V7WorkingUnits {
    let master_unit = match tcb
        .master_unit_label
        .as_deref()
        .map(|label| label.trim().to_ascii_uppercase())
        .as_deref()
    {
        Some("MM") => Some(UnitSymbol::Mm),
        Some("CM") => Some(UnitSymbol::Cm),
        Some("M") => Some(UnitSymbol::M),
        Some("KM") => Some(UnitSymbol::Km),
        Some("UM") => Some(UnitSymbol::Um),
        Some("IN") => Some(UnitSymbol::In),
        Some("FT") => Some(UnitSymbol::Ft),
        Some("YD") => Some(UnitSymbol::Yd),
        Some("MI") => Some(UnitSymbol::Mi),
        _ => None,
    };
    let (mm_per_master, unit_label_recognized) =
        master_unit.map_or((1.0, false), |unit| (unit.canonical().0, true));
    let product = f64::from(tcb.sub_per_master) * f64::from(tcb.uor_per_sub);
    let (uor_per_master, scale_valid) = if product > 0.0 && product.is_finite() {
        (product, true)
    } else {
        (1.0, false)
    };
    let mm_per_uor = mm_per_master / uor_per_master;
    let global_origin_uor = tcb.global_origin_uor.unwrap_or([0.0, 0.0, 0.0]);
    V7WorkingUnits {
        mm_per_master,
        uor_per_master,
        mm_per_uor,
        global_origin_uor,
        unit_label_recognized,
        scale_valid,
    }
}

/// Converts a VAX D-float (4 little-endian 16-bit words) into an IEEE-754 `f64`.
///
/// Returns `None` for VAX reserved operands (sign bit set with zero exponent).
pub(crate) fn vax_d_float_to_f64(bytes: &[u8], offset: usize) -> Option<f64> {
    let w0 = View::u16_le_at(bytes, offset)?;
    let w1 = View::u16_le_at(bytes, offset.checked_add(2)?)?;
    let w2 = View::u16_le_at(bytes, offset.checked_add(4)?)?;
    let w3 = View::u16_le_at(bytes, offset.checked_add(6)?)?;

    let raw_exp = (w0 >> 7) & 0xFF;
    let sign = u64::from((w0 >> 15) & 1);
    if raw_exp == 0 {
        return if sign == 0 { Some(0.0) } else { None };
    }
    // VAX D-float represents (-1)^s * 0.1f * 2^(raw_exp - 128) = (-1)^s * 1.f * 2^(raw_exp - 129).
    let ieee_exp = u64::try_from(i32::from(raw_exp).checked_sub(129)?.checked_add(1023)?).ok()?;
    let mant55 = (u64::from(w0 & 0x7F) << 48)
        | (u64::from(w1) << 32)
        | (u64::from(w2) << 16)
        | u64::from(w3);
    let mant52 = mant55 >> 3;
    let bits = (sign << 63) | (ieee_exp << 52) | mant52;
    let value = f64::from_bits(bits);
    value.is_finite().then_some(value)
}

fn read_unit_label(bytes: &[u8], offset: usize) -> Option<String> {
    let slice = bytes.get(offset..offset.checked_add(2)?)?;
    if !slice.iter().all(|&b| b == 0 || (0x20..=0x7E).contains(&b)) {
        return None;
    }
    let text: String = slice
        .iter()
        .take_while(|&&b| b != 0)
        .map(|&b| char::from(b))
        .collect();
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

pub(crate) fn parse_tcb(root: View<'_>) -> Option<V7Tcb> {
    let bytes = root.window();
    if !is_v7(bytes) {
        return None;
    }
    let w0 = View::u16_le_at(bytes, 0)?;
    let wtf = View::u16_le_at(bytes, 2)?;
    let element_len = element_byte_len(wtf)?;
    let tcb = bytes.get(..element_len)?;
    let [w0_lo, _] = w0.to_le_bytes();
    let level = w0_lo & 0x3F;
    let dim_flags = *tcb.get(TCB_OFF_DIMENSION_FLAGS)?;
    let dimension = if dim_flags & 0x40 != 0 { 3 } else { 2 };
    let sub_per_master = read_me_u32(tcb, TCB_OFF_SUB_PER_MASTER).unwrap_or(0);
    let uor_per_sub = read_me_u32(tcb, TCB_OFF_UOR_PER_SUB).unwrap_or(0);
    let master_unit_label = read_unit_label(tcb, TCB_OFF_MASTER_UNIT_LABEL);
    let sub_unit_label = read_unit_label(tcb, TCB_OFF_SUB_UNIT_LABEL);

    let global_origin_uor = match (
        vax_d_float_to_f64(tcb, TCB_OFF_GLOBAL_ORIGIN_X),
        vax_d_float_to_f64(tcb, TCB_OFF_GLOBAL_ORIGIN_Y),
        vax_d_float_to_f64(tcb, TCB_OFF_GLOBAL_ORIGIN_Z),
    ) {
        (Some(x), Some(y), Some(z)) => Some([x, y, z]),
        _ => None,
    };

    let scale_denom = f64::from(sub_per_master) * f64::from(uor_per_sub);
    let global_origin_master = global_origin_uor.and_then(|[x, y, z]| {
        if scale_denom > 0.0 && scale_denom.is_finite() {
            let scaled = [x / scale_denom, y / scale_denom, z / scale_denom];
            scaled.iter().all(|v| v.is_finite()).then_some(scaled)
        } else {
            None
        }
    });

    Some(V7Tcb {
        dimension,
        sub_per_master,
        uor_per_sub,
        master_unit_label,
        sub_unit_label,
        global_origin_uor,
        global_origin_master,
        element_len,
        level,
    })
}

pub(crate) fn is_graphic_element(etype: u8) -> bool {
    matches!(
        etype,
        2 | 3
            | 4
            | 6
            | 7
            | 11
            | 12
            | 14
            | 15
            | 16
            | 17
            | 18
            | 19
            | 21
            | 22
            | 23
            | 24
            | 25
            | 26
            | 27
            | 28
            | 33
            | 34
            | 35
            | 36
            | 37
            | 87
            | 88
            | 94
            | 95
            | 96
            | 97
            | 106
            | 107
    )
}

pub(crate) fn scan_elements(
    root: View<'_>,
    tcb: &V7Tcb,
    losses: &mut Vec<LossNote>,
) -> V7ScanSummary {
    let bytes = root.window();
    let work = WorkBudget::new(MAX_V7_SCAN_WORK);
    let mut offset = 0usize;
    let mut element_count = 0usize;
    let mut graphic_count = 0usize;
    let mut deleted_count = 0usize;
    let mut color_table_present = false;
    let mut has_eof_sentinel = false;
    let mut truncated_tail = false;
    let mut scan_capped = false;
    let mut element_types = BTreeSet::new();

    if tcb.element_len != TCB_STANDARD_LEN {
        losses.push(DgnLossCode::ContainerNoncanonical.note(format!(
            "initial V7 TCB element spans {} bytes instead of the standard {TCB_STANDARD_LEN} bytes",
            tcb.element_len
        )));
    }

    while offset < bytes.len() {
        if element_count >= MAX_V7_ELEMENTS || !work.charge() {
            scan_capped = true;
            losses.push(DgnLossCode::BodyScanCapped.note(format!(
                "V7 element stream scan stopped at offset {offset} after {element_count} elements"
            )));
            break;
        }
        let Some(w0) = View::u16_le_at(bytes, offset) else {
            truncated_tail = true;
            break;
        };
        if w0 == EOF_SENTINEL {
            has_eof_sentinel = true;
            break;
        }
        let Some(wtf) = offset
            .checked_add(2)
            .and_then(|off| View::u16_le_at(bytes, off))
        else {
            truncated_tail = true;
            break;
        };
        let Some(byte_len) = element_byte_len(wtf) else {
            truncated_tail = true;
            break;
        };
        let Some(next) = offset.checked_add(byte_len) else {
            truncated_tail = true;
            break;
        };
        if next > bytes.len() {
            truncated_tail = true;
            break;
        }

        let deleted = (w0 >> 15) & 1 != 0;
        let [_, w0_hi] = w0.to_le_bytes();
        let etype = w0_hi & 0x7F;
        let Some(next_element_count) = element_count.checked_add(1) else {
            scan_capped = true;
            losses.push(DgnLossCode::BodyScanCapped.note(format!(
                "V7 element stream scan stopped at offset {offset} after counter overflow"
            )));
            break;
        };
        element_count = next_element_count;
        element_types.insert(etype);
        if deleted {
            let Some(next_deleted_count) = deleted_count.checked_add(1) else {
                scan_capped = true;
                losses.push(DgnLossCode::BodyScanCapped.note(format!(
                    "V7 element stream scan stopped at offset {offset} after deleted counter overflow"
                )));
                break;
            };
            deleted_count = next_deleted_count;
        } else if etype == ELEMENT_TYPE_COLOR_TABLE {
            color_table_present = true;
        } else if is_graphic_element(etype) {
            let Some(next_graphic_count) = graphic_count.checked_add(1) else {
                scan_capped = true;
                losses.push(DgnLossCode::BodyScanCapped.note(format!(
                    "V7 element stream scan stopped at offset {offset} after graphic counter overflow"
                )));
                break;
            };
            graphic_count = next_graphic_count;
        }
        offset = next;
    }

    if truncated_tail {
        losses.push(DgnLossCode::ContainerNoncanonical.note(format!(
            "V7 element stream ends with a truncated element at byte offset {offset}"
        )));
    } else if !has_eof_sentinel && !scan_capped {
        losses.push(
            DgnLossCode::ContainerNoncanonical
                .note("V7 element stream omits the trailing 0xFFFF EOF sentinel"),
        );
    }

    V7ScanSummary {
        element_count,
        graphic_count,
        deleted_count,
        color_table_present,
        has_eof_sentinel,
        element_types,
    }
}

pub(crate) fn container_entries(root: View<'_>, tcb: &V7Tcb) -> Vec<ContainerEntry> {
    let total = u64_from_index(root.window().len());
    let tcb_len = u64_from_index(tcb.element_len);
    let mut entries = vec![ContainerEntry {
        name: "tcb".to_owned(),
        role: ContainerRole::Metadata,
        storage: EntryStorage::verbatim(VerbatimLabel::Stored, tcb_len),
        attributes: BTreeMap::new(),
    }];
    if let Some(body_len) = total.checked_sub(tcb_len).filter(|&len| len > 0) {
        entries.push(ContainerEntry {
            name: "element-stream".to_owned(),
            role: ContainerRole::ModelData,
            storage: EntryStorage::verbatim(VerbatimLabel::Stored, body_len),
            attributes: BTreeMap::new(),
        });
    }
    entries
}
