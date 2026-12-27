// SPDX-License-Identifier: Apache-2.0
//! Cross-section NX object-model index and geometry decoders.
//!
//! Resolves `feature_history` external-object link rows into `model`-section
//! indexed objects (`UGS::MATRIX`, `UGS::SKETCH_tol_csys`,
//! `UGS::SKETCH_new_sketch`, planar sketch `Line`/`ARC`/`POINT` entities, and
//! `DatumAxis`/`DatumPlane` records).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::bytes::find;
use cadmpeg_core::decode::View;
use cadmpeg_ir::design::construction::{AxisValue, FrameValue, PlaneValue};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::units::{FinitePoint2, FinitePoint3, Tolerances, UnitVector2, UnitVector3};

const OM_SECTION_PREFIX: [u8; 8] = [0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00];
const OM_SECTION_TAIL_MAGIC: [u8; 4] = [0xc0, 0xd1, 0xf1, 0xed];
const OM_OBJECT_BASE_OFFSET: usize = 15;
const EXPRESSION_OBJECT_BASE_OFFSET: usize = 14;

const SKETCH_NEW_SKETCH_MARKER: [u8; 4] = [0xcc, 0x01, 0x0a, 0x01];
const SKETCH_MATRIX_MARKER: [u8; 5] = [0xe0, 0x40, 0x01, 0x00, 0x61];
const SKETCH_ORIGIN_MARKER: [u8; 8] = [0x2d, 0xfb, 0x7c, 0xdf, 0xd9, 0xd7, 0xbd, 0xbb];
const SKETCH_REF_ENTITIES_MARKER: [u8; 5] = [0xcc, 0x01, 0x15, 0xe1, 0x01];
const SKETCH_GEOM_ENTITIES_MARKER: [u8; 6] = [0xe0, 0x1c, 0x01, 0x16, 0xa1, 0x01];

const DATUM_CSYS_ORIGIN_MARKER: [u8; 6] = [0xcc, 0x04, 0x00, 0x20, 0x01, 0x04];
const DATUM_AXIS_MARKER: [u8; 6] = [0xcc, 0x04, 0x00, 0x20, 0x01, 0x07];
const DATUM_AXIS_SUFFIX: [u8; 2] = [0x80, 0xc4];
const DATUM_PLANE_MARKER: [u8; 6] = [0xcc, 0x04, 0x00, 0x20, 0x01, 0x13];

const DIRECTION_VECTOR_MARKER: [u8; 6] = [0x80, 0xd9, 0x01, 0x03, 0x01, 0xc0];
const AXIS_OBJECT_MARKER: [u8; 6] = [0x80, 0xf1, 0x01, 0x03, 0x01, 0xc0];
const SPLINE_HEADER_MARKER: [u8; 4] = [0xa3, 0x35, 0x60, 0x01];
const SPLINE_KNOTS_MARKER: [u8; 5] = [0xcc, 0x04, 0x35, 0x80, 0x01];
const SPLINE_POLES_MARKER: [u8; 5] = [0xcc, 0x10, 0x35, 0xc0, 0x01];
const ELLIPSE_DATA_MARKER: [u8; 6] = [0xcc, 0x04, 0x00, 0x20, 0x01, 0x0e];
const CONST_SCALAR_EXPR_PREFIX: [u8; 9] = [0x00, 0x00, 0xff, 0x00, 0x00, 0x21, 0x01, 0x01, 0x01];

const EXTRACT_DATUM_HEAD: [u8; 11] = [
    0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x01, 0x00, 0x01, 0x00, 0x00,
];
const EXTRACT_DATUM_SUFFIX: [u8; 8] = [0x01, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff];
const POINT_FEATURE_PREFIX: [u8; 6] = [0x00, 0x00, 0x01, 0x00, 0x00, 0x00];
const POINT_FEATURE_SUFFIX: [u8; 10] = [0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff];
const COMMON_FRAME_OUTPUT_MARKER: [u8; 3] = [0xc0, 0x1f, 0xff];

const ORTHONORMAL_TOLERANCE: f64 = 1.0e-4;
const ARC_NORMAL_TOLERANCE: f64 = 1.0e-3;
const FULL_CIRCLE_SWEEP_TOLERANCE: f64 = 1.0e-4;
const PLANARITY_FLOOR: f64 = 1.0e-2;

/// One framed `OM` section located inside a part payload stream.
#[derive(Debug, Clone, Copy)]
pub(crate) struct OmSectionSpan<'a> {
    pub(crate) file_offset: u64,
    pub(crate) bytes: &'a [u8],
}

/// Scans a part payload buffer for framed `OM` sections.
pub(crate) fn scan_om_sections(payload: &[u8], payload_file_offset: u64) -> Vec<OmSectionSpan<'_>> {
    let mut sections = Vec::new();
    let mut at = 0;
    while at + 16 <= payload.len() {
        let Some(rel) = find(&payload[at..], &OM_SECTION_PREFIX) else {
            break;
        };
        let start = at + rel;
        let Some(payload_len) =
            View::u32_be_at(payload, start + 8).map(cadmpeg_core::decode::index_from_u32)
        else {
            break;
        };
        let is_om = payload.get(start + 12..start + 14) == Some(b"OM");
        let Some(end) = start
            .checked_add(16)
            .and_then(|s| s.checked_add(payload_len))
        else {
            at = start + 4;
            continue;
        };
        if is_om && end <= payload.len() {
            if let Some(file_offset) =
                payload_file_offset.checked_add(cadmpeg_core::decode::u64_from_index(start))
            {
                sections.push(OmSectionSpan {
                    file_offset,
                    bytes: &payload[start..end],
                });
            }
            at = end;
        } else {
            at = start + 4;
        }
    }
    sections
}

/// One row of the `feature_history` external-object link table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ExtLink {
    pub(crate) section_kind: u8,
    pub(crate) object_id: u32,
}

/// Complete external-object link table of a `feature_history` OM section.
///
/// Unlike `om::state_counter::StateCounterMap`, this table accepts 4-byte
/// object IDs (`0xc0..=0xdf`) and 2-byte compact state timestamps
/// (`0x80..=0xfe`) used in large part files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExtLinkTable {
    rows: Vec<ExtLink>,
}

impl ExtLinkTable {
    /// Parses the longest valid trailing run of `05 <sec> <oid> <t1> <t2> 4e`
    /// rows ending at the section boundary (or before the 16-byte section
    /// checksum trailer).
    pub(crate) fn parse(section: &[u8]) -> Option<Self> {
        const WIDEST_ROW: usize = 11;

        #[derive(Clone, Copy)]
        struct Run {
            rows: usize,
            end: usize,
        }

        let valid_end = |end: usize| {
            end == section.len()
                || (section.len().checked_sub(end) == Some(16)
                    && section.ends_with(&OM_SECTION_TAIL_MAGIC))
        };

        let mut runs = [None::<Run>; WIDEST_ROW + 1];
        let mut best: Option<(usize, Run)> = None;
        for at in (0..section.len()).rev() {
            let run = read_ext_link_row(section, at).and_then(|(_, width)| {
                let end = at + width;
                if let Some(next) = runs[end % runs.len()] {
                    Some(Run {
                        rows: next.rows + 1,
                        end: next.end,
                    })
                } else if valid_end(end) {
                    Some(Run { rows: 1, end })
                } else {
                    None
                }
            });
            runs[at % runs.len()] = run;
            if let Some(run) = run {
                if run.rows >= 2 && best.is_none_or(|(_, prev)| run.rows >= prev.rows) {
                    best = Some((at, run));
                }
            }
        }
        let (start, Run { end, rows: count }) = best?;
        let mut rows = Vec::with_capacity(count);
        let mut at = start;
        while at < end {
            let (row, width) = read_ext_link_row(section, at)?;
            rows.push(row);
            at = at.checked_add(width)?;
        }
        (at == end).then_some(Self { rows })
    }

    /// Resolves a zero-based `f0`/`f1` reference index into an external link.
    pub(crate) fn get(&self, ref_index: u32) -> Option<ExtLink> {
        let index = usize::try_from(ref_index).ok()?;
        self.rows.get(index).copied()
    }

    /// Number of rows in the link table.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.rows.len()
    }
}

fn read_ext_link_row(bytes: &[u8], at: usize) -> Option<(ExtLink, usize)> {
    if bytes.get(at) != Some(&0x05) {
        return None;
    }
    let section_kind = *bytes.get(at + 1)?;
    if section_kind == 0 || section_kind > 15 {
        return None;
    }
    let mut cursor = at + 2;
    let object_id = read_state_object_id(bytes, &mut cursor)?;
    read_compact_u15(bytes, &mut cursor)?;
    read_compact_u15(bytes, &mut cursor)?;
    if bytes.get(cursor) != Some(&0x4e) {
        return None;
    }
    cursor += 1;
    Some((
        ExtLink {
            section_kind,
            object_id,
        },
        cursor - at,
    ))
}

fn read_state_object_id(bytes: &[u8], at: &mut usize) -> Option<u32> {
    let b0 = *bytes.get(*at)?;
    match b0 {
        0x00..=0x7f => {
            *at += 1;
            Some(u32::from(b0))
        }
        0x80..=0x9f => {
            let b1 = *bytes.get(*at + 1)?;
            *at += 2;
            Some((u32::from(b0 - 0x80) << 8) | u32::from(b1))
        }
        0xa0..=0xbf => {
            let b1 = *bytes.get(*at + 1)?;
            let b2 = *bytes.get(*at + 2)?;
            *at += 3;
            Some((u32::from(b0 - 0xa0) << 16) | (u32::from(b1) << 8) | u32::from(b2))
        }
        0xc0..=0xdf => {
            let b1 = *bytes.get(*at + 1)?;
            let b2 = *bytes.get(*at + 2)?;
            let b3 = *bytes.get(*at + 3)?;
            *at += 4;
            Some(
                (u32::from(b0 - 0xc0) << 24)
                    | (u32::from(b1) << 16)
                    | (u32::from(b2) << 8)
                    | u32::from(b3),
            )
        }
        _ => None,
    }
}

fn read_compact_u15(bytes: &[u8], at: &mut usize) -> Option<u16> {
    let b0 = *bytes.get(*at)?;
    if b0 < 0x80 {
        *at += 1;
        Some(u16::from(b0))
    } else if b0 < 0xff {
        let b1 = *bytes.get(*at + 1)?;
        *at += 2;
        Some((u16::from(b0 - 0x80) << 8) | u16::from(b1))
    } else {
        None
    }
}

/// Indexed object table of an NX `model` OM section.
///
/// Object offsets are relative to `section_start + 15` (immediately following
/// the 15-byte `OM` prefix).
#[derive(Debug)]
pub(crate) struct ModelObjectTable<'a> {
    section: &'a [u8],
    section_file_offset: u64,
    offsets: Vec<u32>,
    object_ids: Vec<u32>,
    by_oid: BTreeMap<u32, usize>,
}

impl<'a> ModelObjectTable<'a> {
    /// Locates the largest valid monotone object-offset and object-ID table
    /// inside a framed OM section.
    pub(crate) fn parse(span: OmSectionSpan<'a>) -> Option<Self> {
        let section = span.bytes;
        let max_off = section.len().checked_sub(OM_OBJECT_BASE_OFFSET)?;
        let max_off_u32 = u32::try_from(max_off).ok()?;

        let mut best: Option<(usize, usize, usize, usize)> = None;
        let mut at = 16;
        while at + 16 <= section.len() {
            let Some(rel) = find(&section[at..], &[0, 0, 0, 0]) else {
                break;
            };
            let zero_pos = at + rel;
            let offs_start = zero_pos + 4;
            let Some(first) = View::u32_le_at(section, offs_start) else {
                break;
            };
            let Some(second) = View::u32_le_at(section, offs_start + 4) else {
                break;
            };
            if first > 0 && first <= second && second <= max_off_u32 {
                let mut cursor = offs_start;
                let mut prev = first;
                let mut run = 0usize;
                while let Some(value) = View::u32_le_at(section, cursor) {
                    if value >= prev && value <= max_off_u32 {
                        prev = value;
                        run += 1;
                        cursor += 4;
                    } else {
                        break;
                    }
                }
                if run >= 2 {
                    if let Some(count_u32) = View::u32_le_at(section, cursor) {
                        let count = cadmpeg_core::decode::index_from_u32(count_u32);
                        let ids_start = cursor + 4;
                        let ids_end = count
                            .checked_mul(4)
                            .and_then(|bytes| ids_start.checked_add(bytes));
                        if count >= 1
                            && (run == count + 1 || run == count + 2)
                            && ids_end.is_some_and(|end| end <= section.len())
                        {
                            if best.is_none_or(|(best_count, ..)| count > best_count) {
                                best = Some((count, offs_start, run, ids_start));
                            }
                            at = ids_end.unwrap_or(section.len());
                            continue;
                        }
                    }
                }
                at = offs_start;
            } else {
                at = zero_pos + 1;
            }
        }

        let (count, offs_start, run, ids_start) = best?;
        let mut offsets = Vec::with_capacity(run);
        for index in 0..run {
            offsets.push(View::u32_le_at(section, offs_start + index * 4)?);
        }
        let mut object_ids = Vec::with_capacity(count);
        let mut by_oid = BTreeMap::new();
        for index in 0..count {
            let oid = View::u32_le_at(section, ids_start + index * 4)?;
            object_ids.push(oid);
            by_oid.entry(oid).or_insert(index);
        }
        Some(Self {
            section,
            section_file_offset: span.file_offset,
            offsets,
            object_ids,
            by_oid,
        })
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.object_ids.len()
    }

    /// Returns the object byte slice and its absolute file offset.
    pub(crate) fn object(&self, index: usize) -> Option<(&'a [u8], u64)> {
        if index >= self.object_ids.len() {
            return None;
        }
        let start = OM_OBJECT_BASE_OFFSET.checked_add(cadmpeg_core::decode::index_from_u32(
            *self.offsets.get(index)?,
        ))?;
        let end = OM_OBJECT_BASE_OFFSET.checked_add(cadmpeg_core::decode::index_from_u32(
            *self.offsets.get(index + 1)?,
        ))?;
        let bytes = self.section.get(start..end)?;
        let file_offset = self
            .section_file_offset
            .checked_add(cadmpeg_core::decode::u64_from_index(start))?;
        Some((bytes, file_offset))
    }

    pub(crate) fn object_id(&self, index: usize) -> Option<u32> {
        self.object_ids.get(index).copied()
    }

    pub(crate) fn index_by_oid(&self, oid: u32) -> Option<usize> {
        self.by_oid.get(&oid).copied()
    }
}

/// Indexed object table of an NX `expressions` OM section (`UGS::EXP_expression`).
///
/// Expression sections store `count` offsets (without a trailing sentinel
/// offset) and shift object starts by one byte relative to `model` sections
/// (`section_start + 14`).
#[derive(Debug)]
pub(crate) struct ExpressionObjectTable<'a> {
    section: &'a [u8],
    offsets: Vec<u32>,
    by_oid: BTreeMap<u32, usize>,
}

impl<'a> ExpressionObjectTable<'a> {
    /// Parses an `expressions` OM section when it declares `UGS::EXP_expression`.
    pub(crate) fn parse(span: OmSectionSpan<'a>) -> Option<Self> {
        let section = span.bytes;
        find(section, b"UGS::EXP_expression")?;
        let max_off = section.len().checked_sub(OM_OBJECT_BASE_OFFSET)?;
        let max_off_u32 = u32::try_from(max_off).ok()?;

        let mut best: Option<(usize, usize, usize, usize)> = None;
        let mut at = 16;
        while at + 12 <= section.len() {
            let Some(rel) = find(&section[at..], &[0, 0, 0, 0]) else {
                break;
            };
            let zero_pos = at + rel;
            let offs_start = zero_pos + 4;
            let Some(first) = View::u32_le_at(section, offs_start) else {
                break;
            };
            let Some(second) = View::u32_le_at(section, offs_start + 4) else {
                break;
            };
            if first > 0 && first <= second && second <= max_off_u32 {
                let mut cursor = offs_start;
                let mut prev = first;
                let mut run = 0usize;
                while let Some(value) = View::u32_le_at(section, cursor) {
                    if value >= prev && value <= max_off_u32 {
                        prev = value;
                        run += 1;
                        cursor += 4;
                    } else {
                        break;
                    }
                }
                if run >= 2 {
                    if let Some(count_u32) = View::u32_le_at(section, cursor) {
                        let count = cadmpeg_core::decode::index_from_u32(count_u32);
                        let ids_start = cursor + 4;
                        let ids_end = count
                            .checked_mul(4)
                            .and_then(|bytes| ids_start.checked_add(bytes));
                        if count >= 1
                            && (run == count || run == count + 1 || run == count + 2)
                            && ids_end.is_some_and(|end| end <= section.len())
                        {
                            if best.is_none_or(|(best_count, ..)| count > best_count) {
                                best = Some((count, offs_start, run, ids_start));
                            }
                            at = ids_end.unwrap_or(section.len());
                            continue;
                        }
                    }
                }
                at = offs_start;
            } else {
                at = zero_pos + 1;
            }
        }

        let (count, offs_start, run, ids_start) = best?;
        let mut offsets = Vec::with_capacity(run.max(count + 1));
        for index in 0..run {
            offsets.push(View::u32_le_at(section, offs_start + index * 4)?);
        }
        if run == count {
            offsets.push(max_off_u32);
        }
        let mut by_oid = BTreeMap::new();
        for index in 0..count {
            let oid = View::u32_le_at(section, ids_start + index * 4)?;
            by_oid.entry(oid).or_insert(index);
        }
        Some(Self {
            section,
            offsets,
            by_oid,
        })
    }

    pub(crate) fn index_by_oid(&self, oid: u32) -> Option<usize> {
        self.by_oid.get(&oid).copied()
    }

    fn object_bytes(&self, index: usize) -> Option<&'a [u8]> {
        let start = EXPRESSION_OBJECT_BASE_OFFSET.checked_add(
            cadmpeg_core::decode::index_from_u32(*self.offsets.get(index)?),
        )?;
        let end = OM_OBJECT_BASE_OFFSET.checked_add(cadmpeg_core::decode::index_from_u32(
            *self.offsets.get(index + 1)?,
        ))?;
        self.section.get(start..end)
    }

    /// Reads the ASCII expression name (`04 <len> <name> 00`) from an expression
    /// object, allowing a 2-byte leading compact prefix (`0x80..=0xfe`).
    pub(crate) fn expression_name(&self, index: usize) -> Option<&'a str> {
        let bytes = self.object_bytes(index)?;
        let start = if bytes.first() == Some(&0x04) {
            0
        } else if bytes.get(2) == Some(&0x04) {
            2
        } else {
            return None;
        };
        let frame_len = usize::from(*bytes.get(start + 1)?);
        if frame_len < 3 {
            return None;
        }
        let raw = bytes.get(start + 2..start + 1 + frame_len)?;
        let text = raw.strip_suffix(&[0])?;
        if text.is_empty() || !text.iter().all(u8::is_ascii_graphic) {
            return None;
        }
        std::str::from_utf8(text).ok()
    }

    /// Reads the evaluated scalar of a named expression object (e.g. a
    /// unitless/integer count expression whose literal formula or trailing
    /// evaluated OM scalar is stored directly in `UGS::EXP_expression`).
    pub(crate) fn named_expression_scalar(&self, index: usize) -> Option<f64> {
        let bytes = self.object_bytes(index)?;
        let start = if bytes.first() == Some(&0x04) {
            0
        } else if bytes.get(2) == Some(&0x04) {
            2
        } else {
            return None;
        };
        let name_len = usize::from(*bytes.get(start + 1)?);
        if name_len < 3 {
            return None;
        }
        let after_name = start + 1 + name_len;
        // Direct numeric literal formula immediately following the name: `04 <len> <digits> 00`.
        if bytes.get(after_name) == Some(&0x04) {
            let formula_len = usize::from(*bytes.get(after_name + 1)?);
            if formula_len >= 3 {
                if let Some(raw) = bytes.get(after_name + 2..after_name + 1 + formula_len) {
                    if let Some(text) = raw
                        .strip_suffix(&[0])
                        .and_then(|t| std::str::from_utf8(t).ok())
                    {
                        if let Ok(value) = text.trim().parse::<f64>() {
                            if value.is_finite() {
                                return Some(value);
                            }
                        }
                    }
                }
            }
        }
        // Trailing evaluated OM scalar after `ff 00 (0a|0b) 00*10 11 <u15> <b1> <b2> ...`.
        let tail_anchor = [0x00; 10];
        let mut scan = after_name;
        while scan + 16 <= bytes.len() {
            let rel = find(&bytes[scan..], &tail_anchor)?;
            let pos = scan + rel;
            if pos >= 3
                && bytes.get(pos - 3) == Some(&0xff)
                && bytes.get(pos - 2) == Some(&0x00)
                && matches!(bytes.get(pos - 1), Some(0x0a | 0x0b))
                && bytes.get(pos + 10) == Some(&0x11)
            {
                let mut at = pos + 11;
                read_compact_u15(bytes, &mut at)?;
                // Skip 2 flags (`01 03` / `02 03` / `01 01`) and unit/type tag.
                at = at.checked_add(2)?;
                let tag = read_compact_u15(bytes, &mut at)?;
                // Two forms observed:
                // - `01 00 <scalar> ff` (unitless/integer)
                // - `<u15> 01 [00] <scalar> [00 00] (ff | f0 00)`
                if tag == 0x01 && bytes.get(at) == Some(&0x00) {
                    at += 1;
                } else if bytes.get(at) == Some(&0x01) {
                    at += 1;
                    if bytes.get(at) == Some(&0x00)
                        && bytes
                            .get(at + 1..)
                            .and_then(|rest| {
                                let mut probe = 0;
                                read_om_scalar(rest, &mut probe)?;
                                Some(matches!(
                                    rest.get(probe..probe + 3),
                                    Some([0x00, 0x00, 0xff])
                                ))
                            })
                            .unwrap_or(false)
                    {
                        at += 1;
                    }
                } else {
                    return None;
                }
                let value = read_om_scalar(bytes, &mut at)?;
                let valid_end = bytes.get(at) == Some(&0xff)
                    || bytes.get(at..at + 2) == Some(&[0xf0, 0x00])
                    || bytes.get(at..at + 3) == Some(&[0x00, 0x00, 0xff]);
                if valid_end {
                    return Some(value);
                }
            }
            scan = pos + 1;
        }
        None
    }

    /// Reads an unnamed constant scalar expression
    /// (`00 00 ff 00 00 21 01 01 01 (01 01 00 | 41 01) <om_scalar> ff`).
    pub(crate) fn constant_scalar(&self, index: usize) -> Option<f64> {
        let bytes = self.object_bytes(index)?;
        if !bytes.starts_with(&CONST_SCALAR_EXPR_PREFIX) {
            return None;
        }
        let mut at = if bytes.get(9..12) == Some(&[0x01, 0x01, 0x00]) {
            12
        } else if bytes.get(9..11) == Some(&[0x41, 0x01]) {
            11
        } else {
            return None;
        };
        let value = read_om_scalar(bytes, &mut at)?;
        // Unnamed constant scalars may have trailing zero/ff padding before the sentinel.
        (bytes.get(at) == Some(&0xff)
            || bytes.get(at..at + 3) == Some(&[0x00, 0x00, 0xff])
            || bytes.get(at..at + 4) == Some(&[0x00, 0x00, 0x00, 0xff]))
        .then_some(value)
    }
}

/// Decodes one self-delimiting NX OM floating-point scalar.
///
/// - 1-byte exact constants: `0x00`/`0x80` (`±0.0`), `0x01`/`0x81` (`±1.0`),
///   `0x02`/`0x82` (`±2.0`), `0x03`/`0x83` (`±0.5`), `0x04`/`0x84` (`±0.25`).
/// - 8-byte shifted binary64 (`0x20..=0x3f`, `0xa0..=0xbf`):
///   `raw[0] = b0.wrapping_add(0x10)`, value = `f64::from_be_bytes(raw) * 0.25`.
/// - 4-byte top-of-binary64 (`0x40..=0x5f`, `0xc0..=0xdf`):
///   `raw[0] = b0.wrapping_sub(0x10)`, low 4 bytes zero, value * `0.25`.
pub(crate) fn read_om_scalar(bytes: &[u8], at: &mut usize) -> Option<f64> {
    let b0 = *bytes.get(*at)?;
    let value = match b0 {
        0x00 => {
            *at += 1;
            0.0
        }
        0x80 => {
            *at += 1;
            -0.0
        }
        0x01 => {
            *at += 1;
            1.0
        }
        0x81 => {
            *at += 1;
            -1.0
        }
        0x02 => {
            *at += 1;
            2.0
        }
        0x82 => {
            *at += 1;
            -2.0
        }
        0x03 => {
            *at += 1;
            0.5
        }
        0x83 => {
            *at += 1;
            -0.5
        }
        0x04 => {
            *at += 1;
            0.25
        }
        0x84 => {
            *at += 1;
            -0.25
        }
        0x20..=0x3f | 0xa0..=0xbf => {
            let tail = bytes.get(*at + 1..*at + 8)?;
            let mut raw = [0u8; 8];
            raw[0] = b0.checked_add(0x10)?;
            raw[1..8].copy_from_slice(tail);
            *at += 8;
            View::f64_be_at(&raw, 0)? * 0.25
        }
        0x40..=0x5f | 0xc0..=0xdf => {
            let tail = bytes.get(*at + 1..*at + 4)?;
            let mut raw = [0u8; 8];
            raw[0] = b0.checked_sub(0x10)?;
            raw[1..4].copy_from_slice(tail);
            *at += 4;
            View::f64_be_at(&raw, 0)? * 0.25
        }
        _ => return None,
    };
    value.is_finite().then_some(value)
}

/// Reads a position, which an object states in the length unit of its part.
fn read_model_position(bytes: &[u8], at: &mut usize, length_scale: f64) -> Option<Point3> {
    Some(Point3::new(
        read_om_scalar(bytes, at)? * length_scale,
        read_om_scalar(bytes, at)? * length_scale,
        read_om_scalar(bytes, at)? * length_scale,
    ))
}

/// Decoded intra-section model object reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ModelRef {
    Null,
    Index(usize),
}

impl ModelRef {
    fn index(self) -> Option<usize> {
        match self {
            Self::Null => None,
            Self::Index(index) => Some(index),
        }
    }
}

/// Decodes one intra-section model object reference relative to `self_idx`.
pub(crate) fn read_model_ref(bytes: &[u8], at: &mut usize, self_idx: usize) -> Option<ModelRef> {
    let b0 = *bytes.get(*at)?;
    match b0 {
        0xff => {
            *at += 1;
            Some(ModelRef::Null)
        }
        0x01..=0x7f => {
            *at += 1;
            let delta = isize::from(b0) - 0x40;
            let target = self_idx.checked_add_signed(delta)?;
            Some(ModelRef::Index(target))
        }
        0x80..=0x8f => {
            let b1 = *bytes.get(*at + 1)?;
            *at += 2;
            Some(ModelRef::Index(
                (usize::from(b0 - 0x80) << 8) | usize::from(b1),
            ))
        }
        0x90 => {
            let b1 = *bytes.get(*at + 1)?;
            let b2 = *bytes.get(*at + 2)?;
            *at += 3;
            Some(ModelRef::Index((usize::from(b1) << 8) | usize::from(b2)))
        }
        0xa0..=0xaf => {
            let b1 = *bytes.get(*at + 1)?;
            let b2 = *bytes.get(*at + 2)?;
            *at += 3;
            Some(ModelRef::Index(
                (usize::from(b0 - 0xa0) << 16) | (usize::from(b1) << 8) | usize::from(b2),
            ))
        }
        _ => None,
    }
}

/// Decodes a right-handed orthonormal 3x3 basis `(u, v, w)` from a
/// `UGS::MATRIX` object.
pub(crate) fn parse_matrix(bytes: &[u8]) -> Option<[Vector3; 3]> {
    let mut scan = 0;
    while scan + 10 <= bytes.len() {
        let rel = find(&bytes[scan..], &[0x00, 0x38, 0x01])?;
        let pos = scan + rel;
        if matches!(bytes.get(pos + 3), Some(0x03 | 0x07)) {
            let mut at = pos + 4;
            if let Some(basis) = parse_matrix_at(bytes, &mut at) {
                return Some(basis);
            }
        }
        scan = pos + 1;
    }
    None
}

fn parse_matrix_at(bytes: &[u8], at: &mut usize) -> Option<[Vector3; 3]> {
    read_compact_u15(bytes, at)?;
    let ux = read_om_scalar(bytes, at)?;
    let uy = read_om_scalar(bytes, at)?;
    let uz = read_om_scalar(bytes, at)?;
    let vx = read_om_scalar(bytes, at)?;
    let vy = read_om_scalar(bytes, at)?;
    let vz = read_om_scalar(bytes, at)?;
    let u = Vector3::new(ux, uy, uz);
    let v = Vector3::new(vx, vy, vz);
    let w = u.cross(v);
    let nu = u.dot(u).sqrt();
    let nv = v.dot(v).sqrt();
    if (nu - 1.0).abs() > ORTHONORMAL_TOLERANCE
        || (nv - 1.0).abs() > ORTHONORMAL_TOLERANCE
        || u.dot(v).abs() > ORTHONORMAL_TOLERANCE
    {
        return None;
    }
    Some([u, v, w])
}

/// Decodes an orthonormal 3D coordinate frame from a `model` `UGS::CSYS` object
/// (`e0 40 01 00 61 <mat_ref>` and `cc 04 00 20 01 04 <ox, oy, oz>`).
pub(crate) fn parse_datum_csys_object(
    table: &ModelObjectTable<'_>,
    index: usize,
    length_scale: f64,
    tolerances: &Tolerances,
) -> Option<FrameValue> {
    let (bytes, _) = table.object(index)?;
    let mp = find(bytes, &SKETCH_MATRIX_MARKER)?;
    let mut mat_at = mp + SKETCH_MATRIX_MARKER.len();
    let mat_idx = read_model_ref(bytes, &mut mat_at, index)?.index()?;
    let (mat_bytes, _) = table.object(mat_idx)?;
    let [u, v, w] = parse_matrix(mat_bytes)?;
    let op = find(bytes, &DATUM_CSYS_ORIGIN_MARKER)?;
    let mut orig_at = op + DATUM_CSYS_ORIGIN_MARKER.len();
    let frame = FrameValue {
        origin: FinitePoint3::new(read_model_position(bytes, &mut orig_at, length_scale)?)?,
        x_axis: UnitVector3::normalized(u)?,
        y_axis: UnitVector3::normalized(v)?,
        z_axis: UnitVector3::normalized(w)?,
    };
    frame.is_orthonormal(tolerances).then_some(frame)
}

/// Decodes a unit direction vector from a `model` `UGS::DIRR` object
/// (`80 d9 01 03 01 c0 <b1> 00 00 <b2> (01|02) 00 (01|03) <dx> <dy> <dz>`).
pub(crate) fn parse_direction_vector(bytes: &[u8]) -> Option<UnitVector3> {
    let pos = find(bytes, &DIRECTION_VECTOR_MARKER)?;
    if bytes.get(pos + 7..pos + 9) != Some(&[0x00, 0x00])
        || !matches!(bytes.get(pos + 10..pos + 12), Some([0x01 | 0x02, 0x00]))
        || !matches!(bytes.get(pos + 12), Some(0x01 | 0x03))
    {
        return None;
    }
    let mut at = pos + 13;
    let dx = read_om_scalar(bytes, &mut at)?;
    let dy = read_om_scalar(bytes, &mut at)?;
    let dz = read_om_scalar(bytes, &mut at)?;
    let vec = Vector3::new(dx, dy, dz);
    if (vec.dot(vec).sqrt() - 1.0).abs() > ORTHONORMAL_TOLERANCE {
        return None;
    }
    UnitVector3::normalized(vec)
}

/// Decodes a 3D axis (origin and unit direction) from a `model` `UGS::AXIS`
/// object (`80 f1 01 03 01 c0 <b1> 00 00 <b2> 01 00 (01|03) <ox,oy,oz> <dx,dy,dz>`).
pub(crate) fn parse_axis_object(bytes: &[u8], length_scale: f64) -> Option<AxisValue> {
    let pos = find(bytes, &AXIS_OBJECT_MARKER)?;
    if bytes.get(pos + 7..pos + 9) != Some(&[0x00, 0x00])
        || bytes.get(pos + 10..pos + 12) != Some(&[0x01, 0x00])
        || !matches!(bytes.get(pos + 12), Some(0x01 | 0x03))
    {
        return None;
    }
    let mut at = pos + 13;
    let origin = read_model_position(bytes, &mut at, length_scale)?;
    let dx = read_om_scalar(bytes, &mut at)?;
    let dy = read_om_scalar(bytes, &mut at)?;
    let dz = read_om_scalar(bytes, &mut at)?;
    let vec = Vector3::new(dx, dy, dz);
    if (vec.dot(vec).sqrt() - 1.0).abs() > ORTHONORMAL_TOLERANCE {
        return None;
    }
    Some(AxisValue {
        origin: FinitePoint3::new(origin)?,
        direction: UnitVector3::normalized(vec)?,
    })
}

/// Decodes an axis origin and unit direction from a `model` `DatumAxis` object
/// (`cc 04 00 20 01 07 <start:3> <end:3> 80 c4`).
pub(crate) fn parse_datum_axis(
    bytes: &[u8],
    length_scale: f64,
    tolerances: &Tolerances,
) -> Option<AxisValue> {
    let pos = find(bytes, &DATUM_AXIS_MARKER)?;
    let mut at = pos + DATUM_AXIS_MARKER.len();
    let origin = read_model_position(bytes, &mut at, length_scale)?;
    let end = read_model_position(bytes, &mut at, length_scale)?;
    if bytes.get(at..at + DATUM_AXIS_SUFFIX.len()) != Some(&DATUM_AXIS_SUFFIX) {
        return None;
    }
    let dir = Vector3::new(end.x - origin.x, end.y - origin.y, end.z - origin.z);
    if dir.dot(dir).sqrt() <= tolerances.linear.get() {
        return None;
    }
    Some(AxisValue {
        origin: FinitePoint3::new(origin)?,
        direction: UnitVector3::normalized(dir)?,
    })
}

/// Decodes a plane origin, unit normal, and stored in-plane `x_axis` from a
/// `model` `DatumPlane` object (`cc 04 00 20 01 (13|07)`) and its referenced
/// `UGS::MATRIX`.
pub(crate) fn parse_datum_plane(
    table: &ModelObjectTable<'_>,
    index: usize,
    length_scale: f64,
    tolerances: &Tolerances,
) -> Option<PlaneValue> {
    let (bytes, _) = table.object(index)?;
    let pos = find(bytes, &DATUM_PLANE_MARKER).or_else(|| find(bytes, &DATUM_AXIS_MARKER))?;
    let mut at = pos + DATUM_PLANE_MARKER.len();
    let origin = read_model_position(bytes, &mut at, length_scale)?;
    let nx = read_om_scalar(bytes, &mut at)?;
    let ny = read_om_scalar(bytes, &mut at)?;
    let nz = read_om_scalar(bytes, &mut at)?;
    if bytes.get(at..at + DATUM_AXIS_SUFFIX.len()) == Some(&DATUM_AXIS_SUFFIX) {
        return None;
    }
    let normal_vec = Vector3::new(nx, ny, nz);
    if (normal_vec.dot(normal_vec).sqrt() - 1.0).abs() > ORTHONORMAL_TOLERANCE {
        return None;
    }
    let mp = find(bytes, &SKETCH_MATRIX_MARKER)?;
    let mut mat_at = mp + SKETCH_MATRIX_MARKER.len();
    let mat_idx = read_model_ref(bytes, &mut mat_at, index)?.index()?;
    let (mat_bytes, _) = table.object(mat_idx)?;
    let [u, _, _] = parse_matrix(mat_bytes)?;
    let plane = PlaneValue {
        origin: FinitePoint3::new(origin)?,
        normal: UnitVector3::normalized(normal_vec)?,
        x_axis: UnitVector3::normalized(u)?,
    };
    plane.is_orthonormal(tolerances).then_some(plane)
}

/// Decodes a 3D point from a `model` `UGS::POINT` object.
pub(crate) fn parse_model_point(bytes: &[u8], length_scale: f64) -> Option<FinitePoint3> {
    let mut at = find_entity_body(bytes, 0x03)?;
    if bytes.get(at) != Some(&0x00) || !matches!(bytes.get(at + 1), Some(0x01 | 0x03)) {
        return None;
    }
    at += 2;
    FinitePoint3::new(read_model_position(bytes, &mut at, length_scale)?)
}

fn parse_model_line(bytes: &[u8], length_scale: f64) -> Option<[Point3; 2]> {
    let mut at = find_entity_body(bytes, 0x04)?;
    if bytes.get(at) != Some(&0x00)
        || !matches!(bytes.get(at + 1), Some(0x01 | 0x03))
        || bytes.get(at + 2) != Some(&0x00)
    {
        return None;
    }
    at += 3;
    Some([
        read_model_position(bytes, &mut at, length_scale)?,
        read_model_position(bytes, &mut at, length_scale)?,
    ])
}

#[derive(Clone, Copy)]
struct ModelArc {
    center_world: Point3,
    radius: f64,
    start_angle: f64,
    end_angle: f64,
    basis: [Vector3; 3],
}

fn parse_model_arc(
    table: &ModelObjectTable<'_>,
    index: usize,
    bytes: &[u8],
    length_scale: f64,
) -> Option<ModelArc> {
    let mut at = find_entity_body(bytes, 0x06)?;
    if bytes.get(at) != Some(&0x00)
        || !matches!(bytes.get(at + 1), Some(0x01 | 0x03))
        || bytes.get(at + 2) != Some(&0x00)
    {
        return None;
    }
    at += 3;
    let center = read_model_position(bytes, &mut at, length_scale)?;
    let radius = read_om_scalar(bytes, &mut at)? * length_scale;
    let start_angle = read_om_scalar(bytes, &mut at)?;
    let end_angle = read_om_scalar(bytes, &mut at)?;
    let mat_idx = read_model_ref(bytes, &mut at, index)?.index()?;
    let (mat_bytes, _) = table.object(mat_idx)?;
    let [au, av, aw] = parse_matrix(mat_bytes)?;
    let center_world = Point3::new(
        center.x * au.x + center.y * av.x + center.z * aw.x,
        center.x * au.y + center.y * av.y + center.z * aw.y,
        center.x * au.z + center.y * av.z + center.z * aw.z,
    );
    Some(ModelArc {
        center_world,
        radius,
        start_angle,
        end_angle,
        basis: [au, av, aw],
    })
}

/// Locates the geometry body after `<tag> (01|03|04) <attr:u15> 01 c0 ... <color:u15> <layer:u15>`
/// inside a `model` `POINT`, `Line`, or `ARC` object.
fn find_entity_body(bytes: &[u8], tag: u8) -> Option<usize> {
    let mut at = 0;
    while at + 8 <= bytes.len() {
        if bytes[at] == tag && matches!(bytes[at + 1], 0x01 | 0x03 | 0x04) {
            let mut hdr = at + 2;
            let attr = read_compact_u15(bytes, &mut hdr);
            let attr_ok = match attr {
                Some(0x03 | 0x04 | 0x07) => true,
                Some(v) if v >= 0x80 => true,
                _ => false,
            };
            if attr_ok && bytes.get(hdr..hdr + 2) == Some(&[0x01, 0xc0]) {
                let after_c0 = hdr + 2;
                for gap in 2..=4 {
                    let mut cursor = after_c0 + gap;
                    if read_compact_u15(bytes, &mut cursor).is_none() {
                        continue;
                    }
                    if read_compact_u15(bytes, &mut cursor).is_none() {
                        continue;
                    }
                    let body_valid = match tag {
                        0x03 => {
                            bytes.get(cursor) == Some(&0x00)
                                && matches!(bytes.get(cursor + 1), Some(0x01 | 0x03))
                        }
                        0x04 | 0x06 => {
                            bytes.get(cursor) == Some(&0x00)
                                && matches!(bytes.get(cursor + 1), Some(0x01 | 0x03))
                                && bytes.get(cursor + 2) == Some(&0x00)
                        }
                        _ => false,
                    };
                    if body_valid {
                        return Some(cursor);
                    }
                }
            }
        }
        at += 1;
    }
    None
}

#[derive(Clone, Copy)]
struct ModelEllipse {
    center_world: Point3,
    major_dir_world: Vector3,
    normal_world: Vector3,
    semi_major: f64,
    semi_minor: f64,
    start_angle: f64,
    end_angle: f64,
}

fn parse_model_ellipse(
    table: &ModelObjectTable<'_>,
    index: usize,
    bytes: &[u8],
    length_scale: f64,
) -> Option<ModelEllipse> {
    let mp = find(bytes, &SKETCH_MATRIX_MARKER)?;
    let mut mat_at = mp + SKETCH_MATRIX_MARKER.len();
    let mat_idx = read_model_ref(bytes, &mut mat_at, index)?.index()?;
    let (mat_bytes, _) = table.object(mat_idx)?;
    let [eu, ev, ew] = parse_matrix(mat_bytes)?;

    let dp = find(bytes, &ELLIPSE_DATA_MARKER)?;
    let mut at = dp + ELLIPSE_DATA_MARKER.len();
    let start_angle = read_om_scalar(bytes, &mut at)?;
    let end_angle = read_om_scalar(bytes, &mut at)?;
    let cz = read_om_scalar(bytes, &mut at)? * length_scale;
    let sx = read_om_scalar(bytes, &mut at)? * length_scale;
    let sy = read_om_scalar(bytes, &mut at)? * length_scale;
    let ex = read_om_scalar(bytes, &mut at)? * length_scale;
    let ey = read_om_scalar(bytes, &mut at)? * length_scale;
    let cx = read_om_scalar(bytes, &mut at)? * length_scale;
    let cy = read_om_scalar(bytes, &mut at)? * length_scale;
    let mut semi_major = read_om_scalar(bytes, &mut at)? * length_scale;
    let mut semi_minor = read_om_scalar(bytes, &mut at)? * length_scale;
    let sin_rot = read_om_scalar(bytes, &mut at)?;
    let cos_rot = read_om_scalar(bytes, &mut at)?;

    if semi_major <= 0.0 || semi_minor <= 0.0 || end_angle <= start_angle {
        return None;
    }
    if (sin_rot.portable_hypot(cos_rot) - 1.0).abs() > ORTHONORMAL_TOLERANCE {
        return None;
    }
    // Verify start and end points against the parametric ellipse equation.
    let eval = |theta: f64| {
        let (s, c) = theta.portable_sin_cos();
        let lx = semi_major * c;
        let ly = semi_minor * s;
        (
            cx + lx * cos_rot - ly * sin_rot,
            cy + lx * sin_rot + ly * cos_rot,
        )
    };
    let (psx, psy) = eval(start_angle);
    let (pex, pey) = eval(end_angle);
    let check_tol = (semi_major.max(semi_minor) * 1.0e-3).max(PLANARITY_FLOOR);
    if (psx - sx).portable_hypot(psy - sy) > check_tol
        || (pex - ex).portable_hypot(pey - ey) > check_tol
    {
        return None;
    }

    let center_world = Point3::new(
        cx * eu.x + cy * ev.x + cz * ew.x,
        cx * eu.y + cy * ev.y + cz * ew.y,
        cx * eu.z + cy * ev.z + cz * ew.z,
    );
    let (mut start_angle, mut end_angle) = (start_angle, end_angle);
    let (rot_cos, rot_sin) = if semi_minor > semi_major {
        std::mem::swap(&mut semi_major, &mut semi_minor);
        start_angle -= std::f64::consts::FRAC_PI_2;
        end_angle -= std::f64::consts::FRAC_PI_2;
        (-sin_rot, cos_rot)
    } else {
        (cos_rot, sin_rot)
    };
    let major_dir_world = Vector3::new(
        rot_cos * eu.x + rot_sin * ev.x,
        rot_cos * eu.y + rot_sin * ev.y,
        rot_cos * eu.z + rot_sin * ev.z,
    );
    Some(ModelEllipse {
        center_world,
        major_dir_world,
        normal_world: ew,
        semi_major,
        semi_minor,
        start_angle,
        end_angle,
    })
}

struct ModelSpline {
    degree: u32,
    knots: Vec<f64>,
    poles: Vec<Point3>,
}

fn parse_model_spline(bytes: &[u8], length_scale: f64) -> Option<ModelSpline> {
    let hdr = find(bytes, &SPLINE_HEADER_MARKER)?;
    if bytes.get(hdr + 4) != Some(&0x04) {
        return None;
    }
    let num_poles = usize::from(*bytes.get(hdr + 5)?).checked_sub(1)?;
    let order = usize::from(*bytes.get(hdr + 6)?).checked_sub(1)?;
    let form = *bytes.get(hdr + 7)?;
    // Forms 5 (open) and 8 (periodic/closed) encode polynomial B-splines whose
    // homogeneous weights are all 1.0.
    if !matches!(form, 5 | 8) || order < 2 || num_poles < order {
        return None;
    }
    let degree = u32::try_from(order - 1).ok()?;
    let expected_knots = num_poles.checked_add(order)?;

    let kp = find(bytes.get(hdr + 8..)?, &SPLINE_KNOTS_MARKER)? + hdr + 8;
    let mut at = kp + SPLINE_KNOTS_MARKER.len();
    let raw_knot_count = usize::from(read_compact_u15(bytes, &mut at)?);
    if raw_knot_count.checked_sub(1) != Some(expected_knots)
        && !(raw_knot_count >= 0x100 && raw_knot_count == expected_knots)
    {
        return None;
    }
    let knot_count = expected_knots;
    let mut knots = Vec::with_capacity(knot_count);
    for _ in 0..knot_count {
        knots.push(read_om_scalar(bytes, &mut at)?);
    }

    let pp = find(bytes.get(at..)?, &SPLINE_POLES_MARKER)? + at;
    let mut pat = pp + SPLINE_POLES_MARKER.len();
    let expected_coords = num_poles.checked_mul(4)?;
    let raw_coord_count = usize::from(read_compact_u15(bytes, &mut pat)?);
    if raw_coord_count.checked_sub(1) != Some(expected_coords)
        && !(raw_coord_count >= 0x100 && raw_coord_count == expected_coords)
    {
        return None;
    }
    let mut poles = Vec::with_capacity(num_poles);
    for _ in 0..num_poles {
        let pole = read_model_position(bytes, &mut pat, length_scale)?;
        let w = read_om_scalar(bytes, &mut pat)?;
        if (w - 1.0).abs() > ORTHONORMAL_TOLERANCE {
            return None;
        }
        poles.push(pole);
    }
    Some(ModelSpline {
        degree,
        knots,
        poles,
    })
}

/// One solved planar entity decoded from a `model` sketch object.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResolvedSketchEntity {
    pub(crate) object_id: u32,
    pub(crate) source_offset: u64,
    pub(crate) curve: PlanarCurve,
}

/// Solved sketch plane, optional name, and planar curves decoded from a
/// `UGS::SKETCH_tol_csys` -> `UGS::SKETCH_new_sketch` pair.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResolvedSketch {
    pub(crate) name: Option<String>,
    pub(crate) plane: FrameValue,
    pub(crate) entities: Vec<ResolvedSketchEntity>,
    pub(crate) geom_list_decoded: bool,
    pub(crate) unprojected_entity_count: usize,
}

/// Resolves a `SKETCH` feature's `UGS::SKETCH_tol_csys` object into its sketch
/// plane frame, name, and solved planar entities.
pub(crate) fn parse_sketch_from_tol_csys(
    table: &ModelObjectTable<'_>,
    tol_csys_index: usize,
    length_scale: f64,
    tolerances: &Tolerances,
) -> Option<ResolvedSketch> {
    let (tol_bytes, _) = table.object(tol_csys_index)?;
    let name = extract_compact_ascii_name(tol_bytes);
    let marker = find(tol_bytes, &SKETCH_NEW_SKETCH_MARKER)?;
    let mut at = marker + SKETCH_NEW_SKETCH_MARKER.len();
    let new_sketch_index = read_model_ref(tol_bytes, &mut at, tol_csys_index)?.index()?;
    parse_sketch_new_sketch(table, new_sketch_index, name, length_scale, tolerances)
}

fn extract_compact_ascii_name(bytes: &[u8]) -> Option<String> {
    let mut at = 0;
    while at + 4 <= bytes.len() {
        if bytes[at] == 0x03 {
            let frame_len = usize::from(bytes[at + 1]);
            if frame_len >= 3 && at + 1 + frame_len <= bytes.len() {
                let raw = &bytes[at + 2..at + 1 + frame_len];
                if let Some(text) = raw.strip_suffix(&[0]) {
                    if !text.is_empty()
                        && text
                            .iter()
                            .all(|byte| byte.is_ascii_graphic() || *byte == b' ')
                    {
                        if let Ok(name) = std::str::from_utf8(text) {
                            if !name.trim().is_empty() {
                                return Some(name.to_owned());
                            }
                        }
                    }
                }
            }
        }
        at += 1;
    }
    None
}

fn parse_sketch_new_sketch(
    table: &ModelObjectTable<'_>,
    index: usize,
    name: Option<String>,
    length_scale: f64,
    tolerances: &Tolerances,
) -> Option<ResolvedSketch> {
    let (bytes, _) = table.object(index)?;
    let mp = find(bytes, &SKETCH_MATRIX_MARKER)?;
    let mut mat_at = mp + SKETCH_MATRIX_MARKER.len();
    let mat_idx = read_model_ref(bytes, &mut mat_at, index)?.index()?;
    let (mat_bytes, _) = table.object(mat_idx)?;
    let [u, v, w] = parse_matrix(mat_bytes)?;

    let op = find(bytes, &SKETCH_ORIGIN_MARKER)?;
    let mut orig_at = op + SKETCH_ORIGIN_MARKER.len();
    let origin = read_model_position(bytes, &mut orig_at, length_scale)?;

    let plane = FrameValue {
        origin: FinitePoint3::new(origin)?,
        x_axis: UnitVector3::normalized(u)?,
        y_axis: UnitVector3::normalized(v)?,
        z_axis: UnitVector3::normalized(w)?,
    };
    if !plane.is_orthonormal(tolerances) {
        return None;
    }

    let mut reference_entities = BTreeSet::new();
    if let Some(rp) = find(bytes, &SKETCH_REF_ENTITIES_MARKER) {
        let mut at = rp + SKETCH_REF_ENTITIES_MARKER.len();
        if let Some(ref_count) = read_compact_u15(bytes, &mut at)
            .map(usize::from)
            .and_then(|count| count.checked_sub(1))
        {
            for _ in 0..ref_count {
                match read_model_ref(bytes, &mut at, index) {
                    Some(ModelRef::Index(ref_idx)) => {
                        reference_entities.insert(ref_idx);
                    }
                    Some(ModelRef::Null) => {}
                    None => break,
                }
            }
        }
    }

    let linear_tol = tolerances.linear.get();
    let plane_tol = linear_tol.max(PLANARITY_FLOOR);
    let mut entities = Vec::new();
    let mut seen = BTreeSet::new();
    let mut geom_list_decoded = false;
    let mut unprojected_entity_count = 0usize;
    if let Some(gp) = find(bytes, &SKETCH_GEOM_ENTITIES_MARKER) {
        let mut at = gp + SKETCH_GEOM_ENTITIES_MARKER.len();
        if let Some(geom_count) = read_compact_u15(bytes, &mut at)
            .map(usize::from)
            .and_then(|count| count.checked_sub(1))
        {
            let mut list_ok = true;
            for _ in 0..geom_count {
                let target = match read_model_ref(bytes, &mut at, index) {
                    Some(ModelRef::Index(idx)) => idx,
                    Some(ModelRef::Null) => continue,
                    None => {
                        list_ok = false;
                        break;
                    }
                };
                if reference_entities.contains(&target) || !seen.insert(target) {
                    continue;
                }
                let Some((obj_bytes, source_offset)) = table.object(target) else {
                    unprojected_entity_count += 1;
                    continue;
                };
                let Some(object_id) = table.object_id(target) else {
                    unprojected_entity_count += 1;
                    continue;
                };
                if let Some(curve) = project_entity_to_plane(
                    table,
                    target,
                    obj_bytes,
                    &SketchFrame {
                        origin,
                        basis: [u, v, w],
                        linear_tol,
                        plane_tol,
                        length_scale,
                    },
                ) {
                    entities.push(ResolvedSketchEntity {
                        object_id,
                        source_offset,
                        curve,
                    });
                } else {
                    unprojected_entity_count += 1;
                }
            }
            geom_list_decoded = list_ok;
        }
    }

    Some(ResolvedSketch {
        name,
        plane,
        entities,
        geom_list_decoded,
        unprojected_entity_count,
    })
}

fn project_point(
    point: Point3,
    origin: Point3,
    [u, v, w]: [Vector3; 3],
    plane_tol: f64,
) -> Option<FinitePoint2> {
    let delta = Vector3::new(point.x - origin.x, point.y - origin.y, point.z - origin.z);
    if delta.dot(w).abs() > plane_tol {
        return None;
    }
    FinitePoint2::new(Point2 {
        u: delta.dot(u),
        v: delta.dot(v),
    })
}

/// The plane of a sketch, its tolerances, and the length unit of the part.
struct SketchFrame {
    origin: Point3,
    basis: [Vector3; 3],
    linear_tol: f64,
    plane_tol: f64,
    length_scale: f64,
}

fn project_entity_to_plane(
    table: &ModelObjectTable<'_>,
    index: usize,
    bytes: &[u8],
    space: &SketchFrame,
) -> Option<PlanarCurve> {
    let SketchFrame {
        origin,
        basis,
        linear_tol,
        plane_tol,
        length_scale,
    } = *space;
    if let Some([p1, p2]) = parse_model_line(bytes, length_scale) {
        let start = project_point(p1, origin, basis, plane_tol)?;
        let end = project_point(p2, origin, basis, plane_tol)?;
        let seg_len = (end.u - start.u).portable_hypot(end.v - start.v);
        return (seg_len > linear_tol).then_some(PlanarCurve::Line { start, end });
    }
    if let Some(arc) = parse_model_arc(table, index, bytes, length_scale) {
        return project_arc(arc, origin, basis, plane_tol);
    }
    if let Some(ellipse) = parse_model_ellipse(table, index, bytes, length_scale) {
        return project_ellipse(ellipse, origin, basis, plane_tol);
    }
    if let Some(point) = parse_model_point(bytes, length_scale) {
        let projected = project_point(point.get(), origin, basis, plane_tol)?;
        return Some(PlanarCurve::Point(projected));
    }
    if let Some(spline) = parse_model_spline(bytes, length_scale) {
        return project_spline(spline, origin, basis, plane_tol);
    }
    None
}

const ELLIPSE_AXIS_NORM_TOLERANCE: f64 = 1.0e-12;

fn project_ellipse(
    ellipse: ModelEllipse,
    origin: Point3,
    [u, v, w]: [Vector3; 3],
    plane_tol: f64,
) -> Option<PlanarCurve> {
    let major_radius = PositiveLength::new(ellipse.semi_major)?;
    let minor_radius = PositiveLength::new(ellipse.semi_minor)?;
    let sweep = ellipse.end_angle - ellipse.start_angle;
    if !sweep.is_finite() || sweep <= 0.0 {
        return None;
    }
    let normal_dot = ellipse.normal_world.dot(w);
    if (normal_dot.abs() - 1.0).abs() > ARC_NORMAL_TOLERANCE {
        return None;
    }
    let center = project_point(ellipse.center_world, origin, [u, v, w], plane_tol)?;
    let mu = ellipse.major_dir_world.dot(u);
    let mv = ellipse.major_dir_world.dot(v);
    let mnorm = mu.portable_hypot(mv);
    if !mnorm.is_finite() || mnorm <= ELLIPSE_AXIS_NORM_TOLERANCE {
        return None;
    }
    let major = UnitVector2::new([mu / mnorm, mv / mnorm])?;
    let range = if (sweep - std::f64::consts::TAU).abs() <= FULL_CIRCLE_SWEEP_TOLERANCE {
        None
    } else if normal_dot > 0.0 {
        Some([
            Angle::new(ellipse.start_angle)?,
            Angle::new(ellipse.end_angle)?,
        ])
    } else {
        Some([
            Angle::new(-ellipse.end_angle)?,
            Angle::new(-ellipse.start_angle)?,
        ])
    };
    Some(PlanarCurve::Ellipse {
        center,
        major,
        radii: [major_radius, minor_radius],
        range,
    })
}

fn project_spline(
    spline: ModelSpline,
    origin: Point3,
    basis: [Vector3; 3],
    plane_tol: f64,
) -> Option<PlanarCurve> {
    let mut points = Vec::with_capacity(spline.poles.len());
    for pole in spline.poles {
        points.push(project_point(pole, origin, basis, plane_tol)?);
    }
    let nurbs = PcurveNurbs::new(
        spline.degree,
        spline.knots,
        PcurveNurbsPoles::Polynomial { points },
        false,
    )
    .ok()?;
    Some(PlanarCurve::Nurbs(nurbs))
}

fn project_arc(
    arc: ModelArc,
    origin: Point3,
    [u, v, w]: [Vector3; 3],
    plane_tol: f64,
) -> Option<PlanarCurve> {
    let radius = PositiveLength::new(arc.radius)?;
    let sweep = arc.end_angle - arc.start_angle;
    if !sweep.is_finite() || sweep <= 0.0 {
        return None;
    }
    let [au, av, aw] = arc.basis;
    let normal_dot = aw.dot(w);
    if (normal_dot.abs() - 1.0).abs() > ARC_NORMAL_TOLERANCE {
        return None;
    }
    let center = project_point(arc.center_world, origin, [u, v, w], plane_tol)?;
    if (sweep - std::f64::consts::TAU).abs() <= FULL_CIRCLE_SWEEP_TOLERANCE {
        return Some(PlanarCurve::Circle { center, radius });
    }
    let project_angle = |theta: f64| {
        let (sin, cos) = theta.portable_sin_cos();
        let dir = Vector3::new(
            cos * au.x + sin * av.x,
            cos * au.y + sin * av.y,
            cos * au.z + sin * av.z,
        );
        dir.dot(v).portable_atan2(dir.dot(u))
    };
    let start_in_plane = project_angle(arc.start_angle);
    let end_in_plane = project_angle(arc.end_angle);
    let (start_rad, end_rad) = if normal_dot > 0.0 {
        (start_in_plane, end_in_plane)
    } else {
        (end_in_plane, start_in_plane)
    };
    Some(PlanarCurve::Arc {
        center,
        radius,
        start: Angle::new(start_rad)?,
        end: Angle::new(end_rad)?,
    })
}

/// Reads the external-link reference index of a `POINT` feature payload
/// (`<control:u8> 00 00 01 00 00 00 <ref:f0/f1> 00 ff*9`).
pub(crate) fn point_feature_reference_index(payload: &[u8]) -> Option<u32> {
    if payload.get(1..7) != Some(&POINT_FEATURE_PREFIX) {
        return None;
    }
    let token = super::reference_index::PayloadIndexToken::read(payload.get(7..)?)?;
    let after = 7 + token.raw().len();
    (payload.get(after..after + POINT_FEATURE_SUFFIX.len()) == Some(&POINT_FEATURE_SUFFIX))
        .then_some(token.value())
}

/// Reads the external-link reference index of an `EXTRACT_DATUM_PLANE` or
/// `EXTRACT_DATUM_AXIS` operation payload.
pub(crate) fn extract_datum_reference_index(payload: &[u8]) -> Option<u32> {
    if payload.get(1..12) != Some(&EXTRACT_DATUM_HEAD)
        || payload.get(13) != Some(&0xff)
        || payload.get(15..23) != Some(&[0x00; 8])
    {
        return None;
    }
    let ref_at = match payload.get(12) {
        Some(0x01) if payload.get(23..27) == Some(&[0x03, 0x02, 0x00, 0x00]) => 27,
        Some(0x00) if payload.get(23..25) == Some(&[0x00, 0x00]) => 25,
        _ => return None,
    };
    let token = super::reference_index::PayloadIndexToken::read(payload.get(ref_at..)?)?;
    let after = ref_at + token.raw().len();
    (payload.get(after..after + EXTRACT_DATUM_SUFFIX.len()) == Some(&EXTRACT_DATUM_SUFFIX))
        .then_some(token.value())
}

/// Reads the external-link reference index immediately preceding the common
/// frame output descriptor (`<byte> c0 1f ff (ff|fd) 01 00 00`), or framed
/// between `a1 ff fd 00 00` and `<byte> a1 ff fd 01 00 00`, in a `DATUM_PLANE`
/// or `DATUM_AXIS` operation payload.
pub(crate) fn common_frame_datum_reference_index(payload: &[u8]) -> Option<u32> {
    const ALT_HEAD: [u8; 5] = [0xa1, 0xff, 0xfd, 0x00, 0x00];
    const ALT_TAIL: [u8; 6] = [0xa1, 0xff, 0xfd, 0x01, 0x00, 0x00];
    let mut at = 0;
    while at + 9 <= payload.len() {
        let Some(rel) = find(&payload[at..], &COMMON_FRAME_OUTPUT_MARKER) else {
            break;
        };
        let marker = at + rel;
        let matches_tail = matches!(payload.get(marker + 3), Some(0xff | 0xfd))
            && payload.get(marker + 4..marker + 7) == Some(&[0x01, 0x00, 0x00]);
        if matches_tail && marker >= 3 {
            // Check 3-byte f1 token ending at marker - 1 first, then 2-byte f0 token.
            if marker >= 4 {
                if let Some(token) = super::reference_index::PayloadIndexToken::read(
                    payload.get(marker - 4..marker - 1)?,
                ) {
                    if token.raw().len() == 3 {
                        return Some(token.value());
                    }
                }
            }
            if let Some(token) = super::reference_index::PayloadIndexToken::read(
                payload.get(marker - 3..marker - 1)?,
            ) {
                if token.raw().len() == 2 {
                    return Some(token.value());
                }
            }
        }
        at = marker + 1;
    }

    let mut alt_at = 0;
    while alt_at + ALT_HEAD.len() + 3 + ALT_TAIL.len() <= payload.len() {
        let Some(rel) = find(&payload[alt_at..], &ALT_HEAD) else {
            break;
        };
        let start = alt_at + rel + ALT_HEAD.len();
        if let Some(token) = super::reference_index::PayloadIndexToken::read(payload.get(start..)?)
        {
            let tail_at = start + token.raw().len() + 1;
            if payload.get(tail_at..tail_at + ALT_TAIL.len()) == Some(&ALT_TAIL) {
                return Some(token.value());
            }
        }
        alt_at = alt_at + rel + 1;
    }
    None
}

const SECTION_HEADER_PREFIX: [u8; 8] = [0x00, 0x72, 0x01, 0xc0, 0x20, 0x02, 0x01, 0xc0];
const SECTION_HEADER_SUFFIX: [u8; 5] = [0x04, 0x00, 0x80, 0x86, 0x02];
const SECTION_HEADER_LEN: usize = 14;
#[cfg(test)]
const SECTION_HEADER_MARKER: [u8; 14] = [
    0x00, 0x72, 0x01, 0xc0, 0x20, 0x02, 0x01, 0xc0, 0x45, 0x04, 0x00, 0x80, 0x86, 0x02,
];
const COLLECTOR_SKETCH_OWNER_MARKER: [u8; 8] = [0x01, 0x00, 0x01, 0xaf, 0xff, 0xdf, 0x01, 0x01];

fn find_section_header(bytes: &[u8]) -> Option<usize> {
    let limit = bytes.len().checked_sub(SECTION_HEADER_LEN)?.min(6);
    for pos in 0..=limit {
        if bytes.get(pos..pos + 8) == Some(&SECTION_HEADER_PREFIX)
            && bytes.get(pos + 9..pos + SECTION_HEADER_LEN) == Some(&SECTION_HEADER_SUFFIX)
        {
            return Some(pos);
        }
    }
    None
}

/// Extracts candidate sketch-entity or `UGS::SKETCH_tol_csys` object IDs
/// referenced by a `model` section (`UGS::SECTION_section`) or collector object.
pub(crate) fn parse_section_sketch_refs(table: &ModelObjectTable<'_>, index: usize) -> Vec<u32> {
    let Some((bytes, _)) = table.object(index) else {
        return Vec::new();
    };
    let mut out = Vec::new();

    // Direct owner reference in smart collector (`01 00 01 af ff df 01 01 <ref>`).
    if let Some(m) = find(bytes, &COLLECTOR_SKETCH_OWNER_MARKER) {
        let mut at = m + COLLECTOR_SKETCH_OWNER_MARKER.len();
        if let Some(target_idx) = read_model_ref(bytes, &mut at, index).and_then(ModelRef::index) {
            if let Some(oid) = table.object_id(target_idx) {
                out.push(oid);
            }
        }
    }

    // `UGS::SECTION_section` -> chain rule object -> source sketch curves.
    if let Some(pos) = find_section_header(bytes) {
        let mut at = pos + SECTION_HEADER_LEN;
        let mut ok = true;
        for _ in 0..4 {
            if read_om_scalar(bytes, &mut at).is_none() {
                ok = false;
                break;
            }
        }
        if ok && bytes.get(at..at + 2) == Some(&[0x01, 0x01]) {
            at += 2;
            if let Some(count) = read_compact_u15(bytes, &mut at)
                .map(usize::from)
                .filter(|&c| (2..=64).contains(&c))
            {
                for _ in 0..(count - 1) {
                    let Some(chain_idx) =
                        read_model_ref(bytes, &mut at, index).and_then(ModelRef::index)
                    else {
                        break;
                    };
                    parse_section_chain_curves(table, chain_idx, &mut out);
                }
            }
        }
    }
    out
}

fn parse_section_chain_curves(table: &ModelObjectTable<'_>, chain_idx: usize, out: &mut Vec<u32>) {
    let Some((bytes, _)) = table.object(chain_idx) else {
        return;
    };
    let Some(pos) = find_section_header(bytes) else {
        return;
    };
    let mut at = pos + SECTION_HEADER_LEN;
    if bytes.get(at) != Some(&0x01) {
        return;
    }
    at += 1;
    let Some(count) = read_compact_u15(bytes, &mut at)
        .map(usize::from)
        .filter(|&c| (2..=512).contains(&c))
    else {
        return;
    };
    for _ in 0..(count - 1) {
        let mut refs = [None; 5];
        for slot in &mut refs {
            let Some(mref) = read_model_ref(bytes, &mut at, chain_idx) else {
                return;
            };
            *slot = mref.index();
        }
        if bytes.get(at..at + 2) != Some(&[0x03, 0x00]) {
            return;
        }
        at += 2;
        if refs[2].is_none() && refs[3].is_none() {
            // Optional parameter-interval pair (`<start:om_scalar> <end:om_scalar> 00`)
            // when a closed/trimmed curve (e.g. an arc) carries bounds.
            let mut probe = at;
            if read_om_scalar(bytes, &mut probe).is_some()
                && read_om_scalar(bytes, &mut probe).is_some()
                && bytes.get(probe) == Some(&0x00)
            {
                at = probe + 1;
            }
            if let Some(oid) = refs[1].and_then(|i| table.object_id(i)) {
                out.push(oid);
            }
        } else {
            if read_om_scalar(bytes, &mut at).is_none()
                || read_om_scalar(bytes, &mut at).is_none()
                || bytes.get(at) != Some(&0x00)
            {
                return;
            }
            at += 1;
            for idx in [refs[2], refs[3]].into_iter().flatten() {
                if let Some(oid) = table.object_id(idx) {
                    out.push(oid);
                }
            }
        }
    }
}

/// Resolves a unique match across candidate `ModelObjectTable`s for `oid`.
pub(crate) fn resolve_unique_model<T>(
    tables: &[ModelObjectTable<'_>],
    oid: u32,
    mut decode: impl FnMut(&ModelObjectTable<'_>, usize) -> Option<T>,
) -> Option<T> {
    let mut found = None;
    for table in tables {
        let Some(index) = table.index_by_oid(oid) else {
            continue;
        };
        if let Some(value) = decode(table, index) {
            if found.is_some() {
                return None;
            }
            found = Some(value);
        }
    }
    found
}

#[cfg(test)]
mod tests;
