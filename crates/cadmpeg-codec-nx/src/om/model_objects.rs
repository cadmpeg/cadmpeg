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
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::units::{FinitePoint2, FinitePoint3, Tolerances, UnitVector3};

const OM_SECTION_PREFIX: [u8; 8] = [0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00];
const OM_SECTION_TAIL_MAGIC: [u8; 4] = [0xc0, 0xd1, 0xf1, 0xed];
const OM_OBJECT_BASE_OFFSET: usize = 15;

const SKETCH_NEW_SKETCH_MARKER: [u8; 4] = [0xcc, 0x01, 0x0a, 0x01];
const SKETCH_MATRIX_MARKER: [u8; 5] = [0xe0, 0x40, 0x01, 0x00, 0x61];
const SKETCH_ORIGIN_MARKER: [u8; 8] = [0x2d, 0xfb, 0x7c, 0xdf, 0xd9, 0xd7, 0xbd, 0xbb];
const SKETCH_REF_ENTITIES_MARKER: [u8; 5] = [0xcc, 0x01, 0x15, 0xe1, 0x01];
const SKETCH_GEOM_ENTITIES_MARKER: [u8; 6] = [0xe0, 0x1c, 0x01, 0x16, 0xa1, 0x01];

const DATUM_AXIS_MARKER: [u8; 6] = [0xcc, 0x04, 0x00, 0x20, 0x01, 0x07];
const DATUM_AXIS_SUFFIX: [u8; 2] = [0x80, 0xc4];
const DATUM_PLANE_MARKER: [u8; 6] = [0xcc, 0x04, 0x00, 0x20, 0x01, 0x13];

const EXTRACT_DATUM_PREFIX: [u8; 26] = [
    0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x01, 0x00, 0x01, 0x00, 0x00, 0x01, 0xff, 0x2e, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x02, 0x00, 0x00,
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
    #[cfg(test)]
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
            #[cfg(test)]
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

/// Decodes an axis origin and unit direction from a `model` `DatumAxis` object
/// (`cc 04 00 20 01 07 <start:3> <end:3> 80 c4`).
pub(crate) fn parse_datum_axis(bytes: &[u8], tolerances: &Tolerances) -> Option<AxisValue> {
    let pos = find(bytes, &DATUM_AXIS_MARKER)?;
    let mut at = pos + DATUM_AXIS_MARKER.len();
    let ox = read_om_scalar(bytes, &mut at)?;
    let oy = read_om_scalar(bytes, &mut at)?;
    let oz = read_om_scalar(bytes, &mut at)?;
    let ex = read_om_scalar(bytes, &mut at)?;
    let ey = read_om_scalar(bytes, &mut at)?;
    let ez = read_om_scalar(bytes, &mut at)?;
    if bytes.get(at..at + DATUM_AXIS_SUFFIX.len()) != Some(&DATUM_AXIS_SUFFIX) {
        return None;
    }
    let dir = Vector3::new(ex - ox, ey - oy, ez - oz);
    if dir.dot(dir).sqrt() <= tolerances.linear.get() {
        return None;
    }
    Some(AxisValue {
        origin: FinitePoint3::new(Point3::new(ox, oy, oz))?,
        direction: UnitVector3::normalized(dir)?,
    })
}

/// Decodes a plane origin, unit normal, and stored in-plane `x_axis` from a
/// `model` `DatumPlane` object (`cc 04 00 20 01 (13|07)`) and its referenced
/// `UGS::MATRIX`.
pub(crate) fn parse_datum_plane(
    table: &ModelObjectTable<'_>,
    index: usize,
    tolerances: &Tolerances,
) -> Option<PlaneValue> {
    let (bytes, _) = table.object(index)?;
    let pos = find(bytes, &DATUM_PLANE_MARKER).or_else(|| find(bytes, &DATUM_AXIS_MARKER))?;
    let mut at = pos + DATUM_PLANE_MARKER.len();
    let ox = read_om_scalar(bytes, &mut at)?;
    let oy = read_om_scalar(bytes, &mut at)?;
    let oz = read_om_scalar(bytes, &mut at)?;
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
        origin: FinitePoint3::new(Point3::new(ox, oy, oz))?,
        normal: UnitVector3::normalized(normal_vec)?,
        x_axis: UnitVector3::normalized(u)?,
    };
    plane.is_orthonormal(tolerances).then_some(plane)
}

/// Decodes a 3D point from a `model` `UGS::POINT` object.
pub(crate) fn parse_model_point(bytes: &[u8]) -> Option<FinitePoint3> {
    let mut at = find_entity_body(bytes, 0x03)?;
    if bytes.get(at) != Some(&0x00) || !matches!(bytes.get(at + 1), Some(0x01 | 0x03)) {
        return None;
    }
    at += 2;
    let x = read_om_scalar(bytes, &mut at)?;
    let y = read_om_scalar(bytes, &mut at)?;
    let z = read_om_scalar(bytes, &mut at)?;
    FinitePoint3::new(Point3::new(x, y, z))
}

fn parse_model_line(bytes: &[u8]) -> Option<[Point3; 2]> {
    let mut at = find_entity_body(bytes, 0x04)?;
    if bytes.get(at) != Some(&0x00)
        || !matches!(bytes.get(at + 1), Some(0x01 | 0x03))
        || bytes.get(at + 2) != Some(&0x00)
    {
        return None;
    }
    at += 3;
    let x1 = read_om_scalar(bytes, &mut at)?;
    let y1 = read_om_scalar(bytes, &mut at)?;
    let z1 = read_om_scalar(bytes, &mut at)?;
    let x2 = read_om_scalar(bytes, &mut at)?;
    let y2 = read_om_scalar(bytes, &mut at)?;
    let z2 = read_om_scalar(bytes, &mut at)?;
    Some([Point3::new(x1, y1, z1), Point3::new(x2, y2, z2)])
}

#[derive(Clone, Copy)]
struct ModelArc {
    center_world: Point3,
    radius: f64,
    start_angle: f64,
    end_angle: f64,
    basis: [Vector3; 3],
}

fn parse_model_arc(table: &ModelObjectTable<'_>, index: usize, bytes: &[u8]) -> Option<ModelArc> {
    let mut at = find_entity_body(bytes, 0x06)?;
    if bytes.get(at) != Some(&0x00)
        || !matches!(bytes.get(at + 1), Some(0x01 | 0x03))
        || bytes.get(at + 2) != Some(&0x00)
    {
        return None;
    }
    at += 3;
    let cx = read_om_scalar(bytes, &mut at)?;
    let cy = read_om_scalar(bytes, &mut at)?;
    let cz = read_om_scalar(bytes, &mut at)?;
    let radius = read_om_scalar(bytes, &mut at)?;
    let start_angle = read_om_scalar(bytes, &mut at)?;
    let end_angle = read_om_scalar(bytes, &mut at)?;
    let mat_idx = read_model_ref(bytes, &mut at, index)?.index()?;
    let (mat_bytes, _) = table.object(mat_idx)?;
    let [au, av, aw] = parse_matrix(mat_bytes)?;
    let center_world = Point3::new(
        cx * au.x + cy * av.x + cz * aw.x,
        cx * au.y + cy * av.y + cz * aw.y,
        cx * au.z + cy * av.z + cz * aw.z,
    );
    Some(ModelArc {
        center_world,
        radius,
        start_angle,
        end_angle,
        basis: [au, av, aw],
    })
}

/// Locates the geometry body after `<tag> 01 (03|04|07) 01 c0 ... (80 86 | 7d) <layer>`
/// inside a `model` `POINT`, `Line`, or `ARC` object.
fn find_entity_body(bytes: &[u8], tag: u8) -> Option<usize> {
    let mut at = 0;
    while at + 8 <= bytes.len() {
        if bytes[at] == tag
            && bytes[at + 1] == 0x01
            && matches!(bytes[at + 2], 0x03 | 0x04 | 0x07)
            && bytes[at + 3] == 0x01
            && bytes[at + 4] == 0xc0
        {
            for gap in 2..=4 {
                let marker_pos = at + 5 + gap;
                let after_marker = if bytes.get(marker_pos..marker_pos + 2) == Some(&[0x80, 0x86]) {
                    Some(marker_pos + 2)
                } else if bytes.get(marker_pos) == Some(&0x7d) {
                    Some(marker_pos + 1)
                } else {
                    None
                };
                if let Some(mut body_pos) = after_marker {
                    if read_compact_u15(bytes, &mut body_pos).is_some() {
                        return Some(body_pos);
                    }
                }
            }
        }
        at += 1;
    }
    None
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
}

/// Resolves a `SKETCH` feature's `UGS::SKETCH_tol_csys` object into its sketch
/// plane frame, name, and solved planar entities.
pub(crate) fn parse_sketch_from_tol_csys(
    table: &ModelObjectTable<'_>,
    tol_csys_index: usize,
    tolerances: &Tolerances,
) -> Option<ResolvedSketch> {
    let (tol_bytes, _) = table.object(tol_csys_index)?;
    let name = extract_compact_ascii_name(tol_bytes);
    let marker = find(tol_bytes, &SKETCH_NEW_SKETCH_MARKER)?;
    let mut at = marker + SKETCH_NEW_SKETCH_MARKER.len();
    let new_sketch_index = read_model_ref(tol_bytes, &mut at, tol_csys_index)?.index()?;
    parse_sketch_new_sketch(table, new_sketch_index, name, tolerances)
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
    let ox = read_om_scalar(bytes, &mut orig_at)?;
    let oy = read_om_scalar(bytes, &mut orig_at)?;
    let oz = read_om_scalar(bytes, &mut orig_at)?;
    let origin = Point3::new(ox, oy, oz);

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
    if let Some(gp) = find(bytes, &SKETCH_GEOM_ENTITIES_MARKER) {
        let mut at = gp + SKETCH_GEOM_ENTITIES_MARKER.len();
        if let Some(geom_count) = read_compact_u15(bytes, &mut at)
            .map(usize::from)
            .and_then(|count| count.checked_sub(1))
        {
            for _ in 0..geom_count {
                let target = match read_model_ref(bytes, &mut at, index) {
                    Some(ModelRef::Index(idx)) => idx,
                    Some(ModelRef::Null) => continue,
                    None => break,
                };
                if reference_entities.contains(&target) || !seen.insert(target) {
                    continue;
                }
                let Some((obj_bytes, source_offset)) = table.object(target) else {
                    continue;
                };
                let Some(object_id) = table.object_id(target) else {
                    continue;
                };
                if let Some(curve) = project_entity_to_plane(
                    table,
                    target,
                    obj_bytes,
                    origin,
                    [u, v, w],
                    linear_tol,
                    plane_tol,
                ) {
                    entities.push(ResolvedSketchEntity {
                        object_id,
                        source_offset,
                        curve,
                    });
                }
            }
        }
    }

    Some(ResolvedSketch {
        name,
        plane,
        entities,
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

fn project_entity_to_plane(
    table: &ModelObjectTable<'_>,
    index: usize,
    bytes: &[u8],
    origin: Point3,
    basis: [Vector3; 3],
    linear_tol: f64,
    plane_tol: f64,
) -> Option<PlanarCurve> {
    if let Some([p1, p2]) = parse_model_line(bytes) {
        let start = project_point(p1, origin, basis, plane_tol)?;
        let end = project_point(p2, origin, basis, plane_tol)?;
        let seg_len = (end.u - start.u).portable_hypot(end.v - start.v);
        return (seg_len > linear_tol).then_some(PlanarCurve::Line { start, end });
    }
    if let Some(arc) = parse_model_arc(table, index, bytes) {
        return project_arc(arc, origin, basis, plane_tol);
    }
    if let Some(point) = parse_model_point(bytes) {
        let projected = project_point(point.get(), origin, basis, plane_tol)?;
        return Some(PlanarCurve::Point(projected));
    }
    None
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
    if payload.get(1..27) != Some(&EXTRACT_DATUM_PREFIX) {
        return None;
    }
    let token = super::reference_index::PayloadIndexToken::read(payload.get(27..)?)?;
    let after = 27 + token.raw().len();
    (payload.get(after..after + EXTRACT_DATUM_SUFFIX.len()) == Some(&EXTRACT_DATUM_SUFFIX))
        .then_some(token.value())
}

/// Reads the external-link reference index immediately preceding the common
/// frame output descriptor (`<byte> c0 1f ff (ff|fd) 01 00 00`) in a
/// `DATUM_PLANE` or `DATUM_AXIS` operation payload.
pub(crate) fn common_frame_datum_reference_index(payload: &[u8]) -> Option<u32> {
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
    None
}

#[cfg(test)]
mod tests;
