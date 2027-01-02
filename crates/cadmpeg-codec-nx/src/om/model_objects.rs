// SPDX-License-Identifier: Apache-2.0
//! Cross-section NX object-model index and geometry decoders.
//!
//! Resolves `feature_history` external-object link rows into `model`-section
//! indexed objects (`UGS::MATRIX`, `UGS::SKETCH_tol_csys`,
//! `UGS::SKETCH_new_sketch`, planar sketch `Line`/`ARC`/`POINT` entities, and
//! `DatumAxis`/`DatumPlane` records).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::take_at;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::bytes::find;
use cadmpeg_ir::design::construction::{AxisValue, FrameValue, PlaneValue};
use cadmpeg_ir::design::ops::sketch::{EllipseAxes, PlanarCurve};
use cadmpeg_ir::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3, UnitVector2, UnitVector3};
use cadmpeg_ir::units::Tolerances;

use super::field_forms::{read_string, FieldString};
use super::number_token::{read_index, read_number, read_short};
use super::pattern::PatternAtom;
use super::scan;
use super::sketch_constraints::{
    parse_sketch_constraints, GeomEntityEntry, GeomEntityKind, ResolvedSketchConstraint,
    ResolvedSketchVertex, SketchConstraintInput,
};

const OM_SECTION_TAIL_MAGIC: [u8; 4] = [0xc0, 0xd1, 0xf1, 0xed];
/// The byte of a section from which it counts the places of its objects: the
/// `OM` marker.
pub(super) const OBJECT_BASE: usize = 12;

const VIEW_CACHE_CLASS: &[u8] = b"UGS::LAYOUT_view_cache";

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
pub(super) const PLANARITY_FLOOR: f64 = 1.0e-2;

/// One framed `OM` section located inside a part payload stream.
#[derive(Debug, Clone, Copy)]
pub(crate) struct OmSectionSpan<'a> {
    pub(crate) file_offset: u64,
    pub(crate) bytes: &'a [u8],
}

/// Scans a part payload buffer for framed `OM` sections.
pub(crate) fn scan_om_sections(payload: &[u8], payload_file_offset: u64) -> Vec<OmSectionSpan<'_>> {
    super::section_envelopes(payload)
        .into_iter()
        .filter_map(|(start, end)| {
            let file_offset = super::checked_relocate(payload_file_offset, start)?;
            Some(OmSectionSpan {
                file_offset,
                bytes: &payload[start..end],
            })
        })
        .collect()
}

/// One row of the `feature_history` external-object link table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ExtLink {
    pub(crate) section_kind: u8,
    pub(crate) object_id: u32,
}

/// Complete external-object link table of a `feature_history` OM section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExtLinkTable {
    rows: Vec<ExtLink>,
}

impl ExtLinkTable {
    /// Parses the longest valid trailing run of `05 <sec> <oid> <t1> <t2> 4e`
    /// rows ending at the section boundary (or before the 16-byte section
    /// checksum trailer).
    pub(crate) fn parse(section: &[u8]) -> Option<Self> {
        let rows = super::state_counter::read_trailing_row_table::<
            _,
            { super::state_counter::COUNTER_WINDOW },
        >(
            section,
            |slice, at| {
                let (row, width) = super::state_counter::read_counter_row(slice, at, 0)?;
                Some((
                    ExtLink {
                        section_kind: u8::from(row.kind()),
                        object_id: row.object().number(),
                    },
                    width,
                ))
            },
            |end| {
                end == section.len()
                    || (section.len().checked_sub(end) == Some(16)
                        && section.ends_with(&OM_SECTION_TAIL_MAGIC))
            },
        )?;
        Some(Self { rows })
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

/// Reads an object number.
pub(super) fn read_state_object_id(bytes: &[u8], at: &mut usize) -> Option<u32> {
    let token = super::state_index::StateIndexToken::read_at(bytes, *at)?;
    let number = token.object_number()?;
    *at = at.checked_add(token.raw().len())?;
    Some(number)
}

/// Reads the two save numbers at the start of an object: the save that made
/// the object, and the last one that changed it.
pub(super) fn read_saves(object: &[u8], at: &mut usize) -> Option<[u32; 2]> {
    let mut save = || u32::try_from(read_short(object, at)?).ok();
    Some([save()?, save()?])
}

/// Reads the length of a list that is not empty. Each item has a byte or more.
pub(super) fn read_list_len(bytes: &[u8], at: &mut usize) -> Option<usize> {
    let len = read_index(bytes, at)?;
    let rest = bytes.len().checked_sub(*at)?;
    (1..=rest).contains(&len).then_some(len)
}

/// Indexed object table of an NX `model` OM section.
#[derive(Debug)]
pub(crate) struct ModelObjectTable<'a> {
    objects: super::index_table::FixedObjectTable<'a>,
    /// The object IDs go with the objects before this place. The rest of the
    /// objects has an ID that the reader does not know, or none.
    ids_end: usize,
}

impl<'a> ModelObjectTable<'a> {
    /// Locates the largest valid monotone object-offset and object-ID table
    /// inside a framed OM section.
    pub(crate) fn parse(span: OmSectionSpan<'a>) -> Option<Self> {
        // The caches of the layouts have no object ID. A part with a drawing
        // has one cache for each view on the sheet.
        // [`Self::set_first_cache`] tells where they start.
        let (without_id, ids_end) = match find(span.bytes, VIEW_CACHE_CLASS) {
            Some(_) => (1..=span.bytes.len(), 0),
            None => (1..=2, usize::MAX),
        };
        let objects = super::index_table::FixedObjectTable::parse(
            span.bytes,
            span.file_offset,
            OBJECT_BASE,
            16,
            without_id,
        )?;
        Some(Self { objects, ids_end })
    }

    /// Takes the place of the first layout cache, the first object without an
    /// object ID.
    pub(crate) fn set_first_cache(&mut self, place: usize) {
        self.ids_end = place;
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.objects.len()
    }

    pub(crate) fn section_file_offset(&self) -> u64 {
        self.objects.section_file_offset()
    }

    /// Returns the object byte slice and its absolute file offset.
    pub(crate) fn object(&self, index: usize) -> Option<(&'a [u8], u64)> {
        self.objects.object(index)
    }

    pub(crate) fn object_id(&self, index: usize) -> Option<u32> {
        self.objects
            .object_id(index)
            .filter(|_| index < self.ids_end)
    }

    /// Each object ID and the place that [`Self::index_by_oid`] gives for it.
    pub(crate) fn object_ids(&self) -> impl Iterator<Item = (u32, usize)> + '_ {
        let objects = self.objects.objects_by_id();
        objects.filter(|(_, index)| *index < self.ids_end)
    }

    pub(crate) fn index_by_oid(&self, oid: u32) -> Option<usize> {
        self.objects
            .index_by_oid(oid)
            .filter(|index| *index < self.ids_end)
    }
}

/// Indexed object table of an NX `expressions` OM section (`UGS::EXP_expression`).
///
/// Every object of the section has an object ID, so the table holds `count`
/// offsets.
#[derive(Debug)]
pub(crate) struct ExpressionObjectTable<'a>(super::index_table::FixedObjectTable<'a>);

impl<'a> ExpressionObjectTable<'a> {
    /// Parses an `expressions` OM section when it declares `UGS::EXP_expression`.
    pub(crate) fn parse(span: OmSectionSpan<'a>) -> Option<Self> {
        find(span.bytes, b"UGS::EXP_expression")?;
        super::index_table::FixedObjectTable::parse(
            span.bytes,
            span.file_offset,
            OBJECT_BASE,
            12,
            0..=2,
        )
        .map(Self)
    }

    pub(crate) fn index_by_oid(&self, oid: u32) -> Option<usize> {
        self.0.index_by_oid(oid)
    }

    /// The bytes of an object behind its two save numbers.
    fn object_bytes(&self, index: usize) -> Option<&'a [u8]> {
        let (bytes, _) = self.0.object(index)?;
        let mut at = 0;
        read_saves(bytes, &mut at)?;
        bytes.get(at..)
    }

    /// The object ID and the name of each expression that has both.
    pub(crate) fn names(&self) -> impl Iterator<Item = (u32, &'a str)> + '_ {
        let objects = self.0.objects_by_id();
        objects.filter_map(|(oid, index)| Some((oid, self.expression_name(index)?)))
    }

    /// Reads the ASCII name (`04 <len> <name> 00`) of an expression object.
    pub(crate) fn expression_name(&self, index: usize) -> Option<&'a str> {
        let bytes = self.object_bytes(index)?;
        if bytes.first() != Some(&0x04) {
            return None;
        }
        let frame_len = usize::from(*bytes.get(1)?);
        if frame_len < 3 {
            return None;
        }
        let raw = bytes.get(2..frame_len.checked_add(1)?)?;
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
        if bytes.first() != Some(&0x04) {
            return None;
        }
        let name_len = usize::from(*bytes.get(1)?);
        if name_len < 3 {
            return None;
        }
        let after_name = name_len.checked_add(1)?;
        // Direct numeric literal formula immediately following the name: `04 <len> <digits> 00`.
        if bytes.get(after_name) == Some(&0x04) {
            if let Some(formula_len) = after_name
                .checked_add(1)
                .and_then(|i| bytes.get(i))
                .copied()
                .map(usize::from)
            {
                if formula_len >= 3 {
                    if let Some(raw) = after_name
                        .checked_add(2)
                        .zip(
                            after_name
                                .checked_add(1)
                                .and_then(|i| i.checked_add(formula_len)),
                        )
                        .and_then(|(s, e)| bytes.get(s..e))
                    {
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
        }
        // Trailing evaluated OM scalar after `ff 00 (0a|0b) 00*10 11 <number> <b1> <b2> ...`.
        let tail_anchor = [0x00; 10];
        let mut scan = after_name;
        while scan.checked_add(16).is_some_and(|end| end <= bytes.len()) {
            let rel = find(&bytes[scan..], &tail_anchor)?;
            let pos = scan.checked_add(rel)?;
            let prefix_ok = pos
                .checked_sub(3)
                .and_then(|i| bytes.get(i))
                .is_some_and(|b| *b == 0xff)
                && pos
                    .checked_sub(2)
                    .and_then(|i| bytes.get(i))
                    .is_some_and(|b| *b == 0x00)
                && matches!(
                    pos.checked_sub(1).and_then(|i| bytes.get(i)),
                    Some(0x0a | 0x0b)
                )
                && pos.checked_add(10).and_then(|i| bytes.get(i)) == Some(&0x11);
            if prefix_ok {
                let mut at = pos.checked_add(11)?;
                read_number(bytes, &mut at)?;
                // Skip 2 flags (`01 03` / `02 03` / `01 01`) and unit/type tag.
                at = at.checked_add(2)?;
                let tag = read_number(bytes, &mut at)?;
                // Two forms observed:
                // - `01 00 <scalar> ff` (unitless/integer)
                // - `<number> 01 [00] <scalar> [00 00] (ff | f0 00)`
                if tag == 0 && bytes.get(at) == Some(&0x00) {
                    at = at.checked_add(1)?;
                } else if bytes.get(at) == Some(&0x01) {
                    at = at.checked_add(1)?;
                    if bytes.get(at) == Some(&0x00)
                        && at
                            .checked_add(1)
                            .and_then(|start_s| bytes.get(start_s..))
                            .and_then(|rest| {
                                let mut probe = 0_usize;
                                read_om_scalar(rest, &mut probe)?;
                                let probe_end = probe.checked_add(3)?;
                                Some(matches!(
                                    rest.get(probe..probe_end),
                                    Some([0x00, 0x00, 0xff])
                                ))
                            })
                            .unwrap_or(false)
                    {
                        at = at.checked_add(1)?;
                    }
                } else {
                    return None;
                }
                let value = read_om_scalar(bytes, &mut at)?;
                let valid_end = bytes.get(at) == Some(&0xff)
                    || at.checked_add(2).and_then(|end| bytes.get(at..end)) == Some(&[0xf0, 0x00])
                    || at.checked_add(3).and_then(|end| bytes.get(at..end))
                        == Some(&[0x00, 0x00, 0xff]);
                if valid_end {
                    return Some(value);
                }
            }
            scan = pos.checked_add(1)?;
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
            12_usize
        } else if bytes.get(9..11) == Some(&[0x41, 0x01]) {
            11_usize
        } else {
            return None;
        };
        let value = read_om_scalar(bytes, &mut at)?;
        // Unnamed constant scalars may have trailing zero/ff padding before the sentinel.
        (bytes.get(at) == Some(&0xff)
            || at.checked_add(3).and_then(|end| bytes.get(at..end)) == Some(&[0x00, 0x00, 0xff])
            || at.checked_add(4).and_then(|end| bytes.get(at..end))
                == Some(&[0x00, 0x00, 0x00, 0xff]))
        .then_some(value)
    }
}

/// Decodes one self-delimiting NX OM floating-point scalar.
///
/// - 1-byte exact constants: `0x00`/`0x80` (`±0.0`), `0x01`/`0x81` (`±1.0`),
///   `0x02`/`0x82` (`±2.0`), `0x03`/`0x83` (`±0.5`), `0x04`/`0x84` (`±0.25`).
/// - The eight-byte and the four-byte form of [`PatternAtom`].
pub(super) fn read_om_scalar(bytes: &[u8], at: &mut usize) -> Option<f64> {
    let b0 = *bytes.get(*at)?;
    let value = match b0 {
        0x00 => {
            *at = at.checked_add(1)?;
            0.0
        }
        0x80 => {
            *at = at.checked_add(1)?;
            -0.0
        }
        0x01 => {
            *at = at.checked_add(1)?;
            1.0
        }
        0x81 => {
            *at = at.checked_add(1)?;
            -1.0
        }
        0x02 => {
            *at = at.checked_add(1)?;
            2.0
        }
        0x82 => {
            *at = at.checked_add(1)?;
            -2.0
        }
        0x03 => {
            *at = at.checked_add(1)?;
            0.5
        }
        0x83 => {
            *at = at.checked_add(1)?;
            -0.5
        }
        0x04 => {
            *at = at.checked_add(1)?;
            0.25
        }
        0x84 => {
            *at = at.checked_add(1)?;
            -0.25
        }
        _ => {
            let atom = PatternAtom::read(bytes.get(*at..)?)?;
            *at = at.checked_add(atom.raw().len())?;
            atom.value().get()
        }
    };
    Some(value)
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
    pub(super) fn index(self) -> Option<usize> {
        match self {
            Self::Null => None,
            Self::Index(index) => Some(index),
        }
    }
}

/// Decodes one intra-section model object reference relative to `self_idx`.
pub(super) fn read_model_ref(bytes: &[u8], at: &mut usize, self_idx: usize) -> Option<ModelRef> {
    let b0 = *bytes.get(*at)?;
    match b0 {
        0xff => {
            *at = at.checked_add(1)?;
            Some(ModelRef::Null)
        }
        0x00..=0x7f => {
            *at = at.checked_add(1)?;
            let delta = isize::from(b0).checked_sub(0x40)?;
            let target = self_idx.checked_add_signed(delta)?;
            Some(ModelRef::Index(target))
        }
        0x80..=0x8f | 0x90 | 0xa0..=0xaf => {
            let token = super::state_index::StateIndexToken::read_at(bytes, *at)?;
            *at = at.checked_add(token.raw().len())?;
            Some(ModelRef::Index(usize::try_from(token.value()).ok()?))
        }
        0x91..=0x9f => {
            let b1 = *bytes.get(at.checked_add(1)?)?;
            let b2 = *bytes.get(at.checked_add(2)?)?;
            *at = at.checked_add(3)?;
            let value = (usize::from(b0 & 0x0f) << 16) | (usize::from(b1) << 8) | usize::from(b2);
            Some(ModelRef::Index(value))
        }
        _ => None,
    }
}

/// Reads `count` model references relative to `self_idx`, moving `at` past
/// them. `each` takes each reference, and says what a null one does.
pub(super) fn read_refs(
    bytes: &[u8],
    at: &mut usize,
    self_idx: usize,
    count: usize,
    mut each: impl FnMut(ModelRef) -> Option<()>,
) -> Option<()> {
    for _ in 0..count {
        each(read_model_ref(bytes, at, self_idx)?)?;
    }
    Some(())
}

/// [`read_refs`] for a list in which every reference names an object.
pub(super) fn read_named_refs(
    bytes: &[u8],
    at: &mut usize,
    self_idx: usize,
    count: usize,
) -> Option<Vec<usize>> {
    let mut named = Vec::new();
    read_refs(bytes, at, self_idx, count, |reference| {
        named.push(reference.index()?);
        Some(())
    })?;
    Some(named)
}

/// Decodes a right-handed orthonormal 3x3 basis `(u, v, w)` from a
/// `UGS::MATRIX` object.
pub(crate) fn parse_matrix(bytes: &[u8]) -> Option<[Vector3; 3]> {
    let mut scan = 0_usize;
    while scan.checked_add(10).is_some_and(|end| end <= bytes.len()) {
        let rel = find(&bytes[scan..], &[0x00, 0x38, 0x01])?;
        let pos = scan.checked_add(rel)?;
        if matches!(
            pos.checked_add(3).and_then(|i| bytes.get(i)),
            Some(0x03 | 0x07)
        ) {
            if let Some(mut at) = pos.checked_add(4) {
                if let Some(basis) = parse_matrix_at(bytes, &mut at) {
                    return Some(basis);
                }
            }
        }
        scan = pos.checked_add(1)?;
    }
    None
}

fn parse_matrix_at(bytes: &[u8], at: &mut usize) -> Option<[Vector3; 3]> {
    read_short(bytes, at)?;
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
    let mut mat_at = mp.checked_add(SKETCH_MATRIX_MARKER.len())?;
    let mat_idx = read_model_ref(bytes, &mut mat_at, index)?.index()?;
    let (mat_bytes, _) = table.object(mat_idx)?;
    let [u, v, w] = parse_matrix(mat_bytes)?;
    let op = find(bytes, &DATUM_CSYS_ORIGIN_MARKER)?;
    let mut orig_at = op.checked_add(DATUM_CSYS_ORIGIN_MARKER.len())?;
    let frame = FrameValue {
        origin: FinitePoint3::new(read_model_position(bytes, &mut orig_at, length_scale)?)?,
        x_axis: UnitVector3::normalized(u)?,
        y_axis: UnitVector3::normalized(v)?,
        z_axis: UnitVector3::normalized(w)?,
    };
    frame.is_orthonormal(tolerances).then_some(frame)
}

fn read_vector_marker(bytes: &[u8], marker: &[u8], allow_flag_two: bool) -> Option<usize> {
    let pos = find(bytes, marker)?;
    let flag_ok = match bytes.get(pos.checked_add(10)?..pos.checked_add(12)?) {
        Some([0x01, 0x00]) => true,
        Some([0x02, 0x00]) => allow_flag_two,
        _ => false,
    };
    if bytes.get(pos.checked_add(7)?..pos.checked_add(9)?) != Some(&[0x00, 0x00])
        || !flag_ok
        || !matches!(bytes.get(pos.checked_add(12)?), Some(0x01 | 0x03))
    {
        return None;
    }
    pos.checked_add(13)
}

fn read_unit_direction(bytes: &[u8], at: &mut usize) -> Option<UnitVector3> {
    let dx = read_om_scalar(bytes, at)?;
    let dy = read_om_scalar(bytes, at)?;
    let dz = read_om_scalar(bytes, at)?;
    let vec = Vector3::new(dx, dy, dz);
    if !vec.is_unit_within(ORTHONORMAL_TOLERANCE) {
        return None;
    }
    UnitVector3::normalized(vec)
}

/// Decodes a unit direction vector from a `model` `UGS::DIRR` object
/// (`80 d9 01 03 01 c0 <b1> 00 00 <b2> (01|02) 00 (01|03) <dx> <dy> <dz>`).
pub(crate) fn parse_direction_vector(bytes: &[u8]) -> Option<UnitVector3> {
    let mut at = read_vector_marker(bytes, &DIRECTION_VECTOR_MARKER, true)?;
    read_unit_direction(bytes, &mut at)
}

/// Decodes a 3D axis (origin and unit direction) from a `model` `UGS::AXIS`
/// object (`80 f1 01 03 01 c0 <b1> 00 00 <b2> 01 00 (01|03) <ox,oy,oz> <dx,dy,dz>`).
pub(crate) fn parse_axis_object(bytes: &[u8], length_scale: f64) -> Option<AxisValue> {
    let mut at = read_vector_marker(bytes, &AXIS_OBJECT_MARKER, false)?;
    let origin = read_model_position(bytes, &mut at, length_scale)?;
    Some(AxisValue {
        origin: FinitePoint3::new(origin)?,
        direction: read_unit_direction(bytes, &mut at)?,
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
    let mut at = pos.checked_add(DATUM_AXIS_MARKER.len())?;
    let origin = read_model_position(bytes, &mut at, length_scale)?;
    let end = read_model_position(bytes, &mut at, length_scale)?;
    if bytes.get(at..at.checked_add(DATUM_AXIS_SUFFIX.len())?) != Some(&DATUM_AXIS_SUFFIX) {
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
    let mut at = pos.checked_add(DATUM_PLANE_MARKER.len())?;
    let origin = read_model_position(bytes, &mut at, length_scale)?;
    let normal = read_unit_direction(bytes, &mut at)?;
    if bytes.get(at..at.checked_add(DATUM_AXIS_SUFFIX.len())?) == Some(&DATUM_AXIS_SUFFIX) {
        return None;
    }
    let mp = find(bytes, &SKETCH_MATRIX_MARKER)?;
    let mut mat_at = mp.checked_add(SKETCH_MATRIX_MARKER.len())?;
    let mat_idx = read_model_ref(bytes, &mut mat_at, index)?.index()?;
    let (mat_bytes, _) = table.object(mat_idx)?;
    let [u, _, _] = parse_matrix(mat_bytes)?;
    let plane = PlaneValue {
        origin: FinitePoint3::new(origin)?,
        normal,
        x_axis: UnitVector3::normalized(u)?,
    };
    plane.is_orthonormal(tolerances).then_some(plane)
}

/// Decodes a 3D point from a `model` `UGS::POINT` object.
pub(crate) fn parse_model_point(bytes: &[u8], length_scale: f64) -> Option<FinitePoint3> {
    parse_model_point_with_ref(bytes, length_scale).map(|(point, _)| point)
}

fn parse_model_point_with_ref(bytes: &[u8], length_scale: f64) -> Option<(FinitePoint3, bool)> {
    let body = find_entity_body(bytes, 0x03)?;
    let mut at = body.offset;
    if bytes.get(at) != Some(&0x00) || !matches!(bytes.get(at.checked_add(1)?), Some(0x01 | 0x03)) {
        return None;
    }
    at = at.checked_add(2)?;
    Some((
        FinitePoint3::new(read_model_position(bytes, &mut at, length_scale)?)?,
        body.external_ref,
    ))
}

pub(super) fn parse_model_line(bytes: &[u8], length_scale: f64) -> Option<([Point3; 2], bool)> {
    let body = find_entity_body(bytes, 0x04)?;
    let mut at = body.offset;
    if bytes.get(at) != Some(&0x00)
        || !matches!(bytes.get(at.checked_add(1)?), Some(0x01 | 0x03))
        || bytes.get(at.checked_add(2)?) != Some(&0x00)
    {
        return None;
    }
    at = at.checked_add(3)?;
    Some((
        [
            read_model_position(bytes, &mut at, length_scale)?,
            read_model_position(bytes, &mut at, length_scale)?,
        ],
        body.external_ref,
    ))
}

#[derive(Clone, Copy)]
struct ModelArc {
    center_world: Point3,
    radius: f64,
    start_angle: f64,
    end_angle: f64,
    basis: [Vector3; 3],
    external_ref: bool,
}

fn parse_model_arc(
    table: &ModelObjectTable<'_>,
    index: usize,
    bytes: &[u8],
    length_scale: f64,
) -> Option<ModelArc> {
    let body = find_entity_body(bytes, 0x06)?;
    let mut at = body.offset;
    if bytes.get(at) != Some(&0x00)
        || !matches!(bytes.get(at.checked_add(1)?), Some(0x01 | 0x03))
        || bytes.get(at.checked_add(2)?) != Some(&0x00)
    {
        return None;
    }
    at = at.checked_add(3)?;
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
        external_ref: body.external_ref,
    })
}

#[derive(Clone, Copy)]
struct EntityBody {
    offset: usize,
    /// True when the entity header carries `attr = 03` and flag byte `10` at
    /// `01 c0 <class:u8> <flag:u8>`, marking external reference geometry
    /// (such as extracted edges, datum curves, or external curves).
    external_ref: bool,
}

/// Locates the geometry body after `<tag> (01|03|04) <attr:short> 01 c0 <class> <flag> ... <color:short> <layer:short>`
/// inside a `model` `POINT`, `Line`, or `ARC` object.
fn find_entity_body(bytes: &[u8], tag: u8) -> Option<EntityBody> {
    let mut at = 0_usize;
    while at.checked_add(8).is_some_and(|end| end <= bytes.len()) {
        let next_at = at.checked_add(1)?;
        if bytes[at] == tag && matches!(bytes.get(next_at), Some(0x01 | 0x03 | 0x04)) {
            let mut hdr = at.checked_add(2)?;
            let attr = read_short(bytes, &mut hdr);
            let attr_ok = match attr {
                Some(2 | 3 | 6) => true,
                Some(attr) => attr >= 128,
                None => false,
            };
            if attr_ok
                && hdr.checked_add(2).and_then(|end| bytes.get(hdr..end)) == Some(&[0x01, 0xc0])
            {
                let after_c0 = hdr.checked_add(2)?;
                let external_ref = attr == Some(2)
                    && after_c0.checked_add(1).and_then(|i| bytes.get(i)) == Some(&0x10);
                for gap in 2_usize..=4 {
                    let Some(mut cursor) = after_c0.checked_add(gap) else {
                        continue;
                    };
                    if read_short(bytes, &mut cursor).is_none() {
                        continue;
                    }
                    if read_short(bytes, &mut cursor).is_none() {
                        continue;
                    }
                    let body_valid = match tag {
                        0x03 => {
                            bytes.get(cursor) == Some(&0x00)
                                && matches!(
                                    cursor.checked_add(1).and_then(|i| bytes.get(i)),
                                    Some(0x01 | 0x03)
                                )
                        }
                        0x04 | 0x06 => {
                            bytes.get(cursor) == Some(&0x00)
                                && matches!(
                                    cursor.checked_add(1).and_then(|i| bytes.get(i)),
                                    Some(0x01 | 0x03)
                                )
                                && cursor.checked_add(2).and_then(|i| bytes.get(i)) == Some(&0x00)
                        }
                        _ => false,
                    };
                    if body_valid {
                        return Some(EntityBody {
                            offset: cursor,
                            external_ref,
                        });
                    }
                }
            }
        }
        at = next_at;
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
    let mut mat_at = mp.checked_add(SKETCH_MATRIX_MARKER.len())?;
    let mat_idx = read_model_ref(bytes, &mut mat_at, index)?.index()?;
    let (mat_bytes, _) = table.object(mat_idx)?;
    let [eu, ev, ew] = parse_matrix(mat_bytes)?;

    let dp = find(bytes, &ELLIPSE_DATA_MARKER)?;
    let mut at = dp.checked_add(ELLIPSE_DATA_MARKER.len())?;
    let start_angle = read_om_scalar(bytes, &mut at)?;
    let end_angle = read_om_scalar(bytes, &mut at)?;
    let cz = read_om_scalar(bytes, &mut at)? * length_scale;
    let sx = read_om_scalar(bytes, &mut at)? * length_scale;
    let sy = read_om_scalar(bytes, &mut at)? * length_scale;
    let ex = read_om_scalar(bytes, &mut at)? * length_scale;
    let ey = read_om_scalar(bytes, &mut at)? * length_scale;
    let cx = read_om_scalar(bytes, &mut at)? * length_scale;
    let cy = read_om_scalar(bytes, &mut at)? * length_scale;
    let semi_major = read_om_scalar(bytes, &mut at)? * length_scale;
    let semi_minor = read_om_scalar(bytes, &mut at)? * length_scale;
    let sin_rot = read_om_scalar(bytes, &mut at)?;
    let cos_rot = read_om_scalar(bytes, &mut at)?;

    if semi_major <= 0.0 || semi_minor <= 0.0 || end_angle <= start_angle {
        return None;
    }
    if !Vector3::new(sin_rot, cos_rot, 0.0).is_unit_within(ORTHONORMAL_TOLERANCE) {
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
    let stored = EllipseAxes {
        range: Some([start_angle, end_angle]),
        ..EllipseAxes::new(0.0, [semi_major, semi_minor])
    };
    let (rot_cos, rot_sin) = if stored.is_minor_first() {
        (-sin_rot, cos_rot)
    } else {
        (cos_rot, sin_rot)
    };
    let axes = stored.major_first();
    let ([semi_major, semi_minor], [start_angle, end_angle]) = (axes.radii, axes.range?);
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
    if bytes.get(hdr.checked_add(4)?) != Some(&0x04) {
        return None;
    }
    let mut hat = hdr.checked_add(5)?;
    let num_poles = read_list_len(bytes, &mut hat)?;
    let order = read_list_len(bytes, &mut hat)?;
    let form = *bytes.get(hat)?;
    hat = hat.checked_add(1)?;
    // Forms 3 (clamped piecewise-polynomial), 5 (open), 7 (piecewise-linear),
    // and 8 (periodic/closed) encode polynomial B-splines whose homogeneous
    // weights are all 1.0.
    if !matches!(form, 3 | 5 | 7 | 8) || order < 2 || num_poles < order {
        return None;
    }
    let degree = u32::try_from(order.checked_sub(1)?).ok()?;
    let expected_knots = num_poles.checked_add(order)?;

    let kp = find(bytes.get(hat..)?, &SPLINE_KNOTS_MARKER)?.checked_add(hat)?;
    let mut at = kp.checked_add(SPLINE_KNOTS_MARKER.len())?;
    let knot_count = read_list_len(bytes, &mut at)?;
    if knot_count != expected_knots {
        return None;
    }
    let mut knots = Vec::with_capacity(knot_count);
    for _ in 0..knot_count {
        knots.push(read_om_scalar(bytes, &mut at)?);
    }

    let pp = find(bytes.get(at..)?, &SPLINE_POLES_MARKER)?.checked_add(at)?;
    let mut pat = pp.checked_add(SPLINE_POLES_MARKER.len())?;
    let expected_coords = num_poles.checked_mul(4)?;
    let coord_count = read_list_len(bytes, &mut pat)?;
    if coord_count != expected_coords {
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
    pub(crate) vertices: Vec<ResolvedSketchVertex>,
    pub(crate) constraints: Vec<ResolvedSketchConstraint>,
    pub(crate) constraint_list_decoded: bool,
    pub(crate) unread_constraint_count: usize,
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
    let mut at = marker.checked_add(SKETCH_NEW_SKETCH_MARKER.len())?;
    let new_sketch_index = read_model_ref(tol_bytes, &mut at, tol_csys_index)?.index()?;
    parse_sketch_new_sketch(table, new_sketch_index, name, length_scale, tolerances)
}

fn extract_compact_ascii_name(bytes: &[u8]) -> Option<String> {
    scan::prefix_matches(bytes, &[0x03]).find_map(|mut at| {
        let FieldString::Own(text) = read_string(bytes, &mut at)? else {
            return None;
        };
        let text = std::str::from_utf8(text).ok()?;
        let printable = text
            .bytes()
            .all(|byte| byte.is_ascii_graphic() || byte == b' ');
        (printable && !text.trim().is_empty()).then(|| text.to_owned())
    })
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
    let mut mat_at = mp.checked_add(SKETCH_MATRIX_MARKER.len())?;
    let mat_idx = read_model_ref(bytes, &mut mat_at, index)?.index()?;
    let (mat_bytes, _) = table.object(mat_idx)?;
    let [u, v, w] = parse_matrix(mat_bytes)?;

    let op = find(bytes, &SKETCH_ORIGIN_MARKER)?;
    let mut orig_at = op.checked_add(SKETCH_ORIGIN_MARKER.len())?;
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
        let mut at = rp.checked_add(SKETCH_REF_ENTITIES_MARKER.len())?;
        if let Some(ref_count) = read_index(bytes, &mut at) {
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
    let mut geom_entities = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut geom_list_decoded = false;
    let mut unprojected_entity_count = 0_usize;
    if let Some(gp) = find(bytes, &SKETCH_GEOM_ENTITIES_MARKER) {
        let mut at = gp.checked_add(SKETCH_GEOM_ENTITIES_MARKER.len())?;
        if let Some(geom_count) = read_index(bytes, &mut at) {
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
                    unprojected_entity_count = unprojected_entity_count.checked_add(1)?;
                    continue;
                };
                let Some(object_id) = table.object_id(target) else {
                    unprojected_entity_count = unprojected_entity_count.checked_add(1)?;
                    continue;
                };
                match project_entity_to_plane(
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
                    SketchProjection::Projected(curve) => {
                        let kind = match &curve {
                            PlanarCurve::Point(_) => GeomEntityKind::Point,
                            PlanarCurve::Line { .. } => GeomEntityKind::Line,
                            PlanarCurve::Circle { .. } | PlanarCurve::Arc { .. } => {
                                GeomEntityKind::Circular
                            }
                            _ => GeomEntityKind::OtherCurve,
                        };
                        let ent_pos = entities.len();
                        geom_entities.insert(target, (object_id, kind, ent_pos));
                        entities.push(ResolvedSketchEntity {
                            object_id,
                            source_offset,
                            curve,
                        });
                    }
                    SketchProjection::ExcludedExternalRef => {}
                    SketchProjection::Unprojected => {
                        unprojected_entity_count = unprojected_entity_count.checked_add(1)?;
                    }
                }
            }
            geom_list_decoded = list_ok;
        }
    }

    let geom_entries: BTreeMap<usize, GeomEntityEntry<'_>> = geom_entities
        .into_iter()
        .filter_map(|(target, (object_id, kind, ent_pos))| {
            let curve = &entities.get(ent_pos)?.curve;
            Some((
                target,
                GeomEntityEntry {
                    object_id,
                    kind,
                    curve,
                },
            ))
        })
        .collect();
    let parsed_constraints = parse_sketch_constraints(
        table,
        &SketchConstraintInput {
            sketch_index: index,
            sketch_bytes: bytes,
            origin,
            basis: [u, v, w],
            ref_entities: &reference_entities,
            geom_entities: &geom_entries,
            length_scale,
            tolerances,
        },
    );

    Some(ResolvedSketch {
        name,
        plane,
        entities,
        geom_list_decoded,
        unprojected_entity_count,
        vertices: parsed_constraints.vertices,
        constraints: parsed_constraints.constraints,
        constraint_list_decoded: parsed_constraints.list_decoded,
        unread_constraint_count: parsed_constraints.unread_count,
    })
}

pub(super) fn project_point(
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

enum SketchProjection {
    Projected(PlanarCurve),
    /// Off-plane external reference geometry (`attr = 03`, flag byte `10` at
    /// `01 c0 <class:u8> <flag:u8>`), excluded rather than charged as an
    /// unprojected planar sketch curve.
    ExcludedExternalRef,
    Unprojected,
}

fn is_finite_point(point: Point3) -> bool {
    point.x.is_finite() && point.y.is_finite() && point.z.is_finite()
}

fn is_off_plane(point: Point3, origin: Point3, normal: Vector3, plane_tol: f64) -> bool {
    let delta = Vector3::new(point.x - origin.x, point.y - origin.y, point.z - origin.z);
    let dist = delta.dot(normal).abs();
    dist.is_finite() && dist > plane_tol
}

fn project_entity_to_plane(
    table: &ModelObjectTable<'_>,
    index: usize,
    bytes: &[u8],
    space: &SketchFrame,
) -> SketchProjection {
    let SketchFrame {
        origin,
        basis,
        linear_tol,
        plane_tol,
        length_scale,
    } = *space;
    if let Some(([p1, p2], external_ref)) = parse_model_line(bytes, length_scale) {
        if external_ref
            && is_finite_point(p1)
            && is_finite_point(p2)
            && (is_off_plane(p1, origin, basis[2], plane_tol)
                || is_off_plane(p2, origin, basis[2], plane_tol))
        {
            return SketchProjection::ExcludedExternalRef;
        }
        let Some(start) = project_point(p1, origin, basis, plane_tol) else {
            return SketchProjection::Unprojected;
        };
        let Some(end) = project_point(p2, origin, basis, plane_tol) else {
            return SketchProjection::Unprojected;
        };
        let seg_len = (end.u - start.u).portable_hypot(end.v - start.v);
        return if seg_len > linear_tol {
            SketchProjection::Projected(PlanarCurve::Line { start, end })
        } else {
            SketchProjection::Unprojected
        };
    }
    if let Some(arc) = parse_model_arc(table, index, bytes, length_scale) {
        let normal_dot = arc.basis[2].dot(basis[2]);
        let sweep = arc.end_angle - arc.start_angle;
        if arc.external_ref
            && arc.radius.is_finite()
            && arc.radius > 0.0
            && is_finite_point(arc.center_world)
            && sweep.is_finite()
            && sweep > 0.0
            && (normal_dot.abs() - 1.0).abs() <= ARC_NORMAL_TOLERANCE
            && is_off_plane(arc.center_world, origin, basis[2], plane_tol)
        {
            return SketchProjection::ExcludedExternalRef;
        }
        return match project_arc(arc, origin, basis, plane_tol) {
            Some(curve) => SketchProjection::Projected(curve),
            None => SketchProjection::Unprojected,
        };
    }
    if let Some((point, external_ref)) = parse_model_point_with_ref(bytes, length_scale) {
        if external_ref && is_off_plane(point.get(), origin, basis[2], plane_tol) {
            return SketchProjection::ExcludedExternalRef;
        }
        return match project_point(point.get(), origin, basis, plane_tol) {
            Some(projected) => SketchProjection::Projected(PlanarCurve::Point(projected)),
            None => SketchProjection::Unprojected,
        };
    }
    if let Some(ellipse) = parse_model_ellipse(table, index, bytes, length_scale) {
        return match project_ellipse(ellipse, origin, basis, plane_tol) {
            Some(curve) => SketchProjection::Projected(curve),
            None => SketchProjection::Unprojected,
        };
    }
    if let Some(spline) = parse_model_spline(bytes, length_scale) {
        return match project_spline(spline, origin, basis, plane_tol) {
            Some(curve) => SketchProjection::Projected(curve),
            None => SketchProjection::Unprojected,
        };
    }
    SketchProjection::Unprojected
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
    let range = if cadmpeg_ir::scalar::is_full_turn(sweep, FULL_CIRCLE_SWEEP_TOLERANCE) {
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
    if cadmpeg_ir::scalar::is_full_turn(sweep, FULL_CIRCLE_SWEEP_TOLERANCE) {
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
    let after = 7_usize.checked_add(token.raw().len())?;
    (payload.get(after..after.checked_add(POINT_FEATURE_SUFFIX.len())?)
        == Some(&POINT_FEATURE_SUFFIX))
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
        Some(0x01) if payload.get(23..27) == Some(&[0x03, 0x02, 0x00, 0x00]) => 27_usize,
        Some(0x00) if payload.get(23..25) == Some(&[0x00, 0x00]) => 25_usize,
        _ => return None,
    };
    let token = super::reference_index::PayloadIndexToken::read(payload.get(ref_at..)?)?;
    let after = ref_at.checked_add(token.raw().len())?;
    (payload.get(after..after.checked_add(EXTRACT_DATUM_SUFFIX.len())?)
        == Some(&EXTRACT_DATUM_SUFFIX))
    .then_some(token.value())
}

/// Reads the external-link reference index immediately preceding the common
/// frame output descriptor (`<byte> c0 1f ff (ff|fd) 01 00 00`), or framed
/// between `a1 ff fd 00 00` and `<byte> a1 ff fd 01 00 00`, in a `DATUM_PLANE`
/// or `DATUM_AXIS` operation payload.
pub(crate) fn common_frame_datum_reference_index(payload: &[u8]) -> Option<u32> {
    const ALT_HEAD: [u8; 5] = [0xa1, 0xff, 0xfd, 0x00, 0x00];
    const ALT_TAIL: [u8; 6] = [0xa1, 0xff, 0xfd, 0x01, 0x00, 0x00];
    const ALT_MIN_LEN: usize = ALT_HEAD.len() + 3 + ALT_TAIL.len();
    let mut at = 0_usize;
    while at.checked_add(9).is_some_and(|end| end <= payload.len()) {
        let Some(rel) = find(&payload[at..], &COMMON_FRAME_OUTPUT_MARKER) else {
            break;
        };
        let marker = at.checked_add(rel)?;
        let matches_tail = matches!(
            marker.checked_add(3).and_then(|i| payload.get(i)),
            Some(0xff | 0xfd)
        ) && marker
            .checked_add(4)
            .zip(marker.checked_add(7))
            .and_then(|(s, e)| payload.get(s..e))
            == Some(&[0x01, 0x00, 0x00]);
        if matches_tail {
            if let Some(end) = marker.checked_sub(1) {
                // Check 3-byte f1 token ending at marker - 1 first, then 2-byte f0 token.
                if let Some(token) = marker
                    .checked_sub(4)
                    .and_then(|start| payload.get(start..end))
                    .and_then(super::reference_index::PayloadIndexToken::read)
                    .filter(|token| token.raw().len() == 3)
                {
                    return Some(token.value());
                }
                if let Some(token) = marker
                    .checked_sub(3)
                    .and_then(|start| payload.get(start..end))
                    .and_then(super::reference_index::PayloadIndexToken::read)
                    .filter(|token| token.raw().len() == 2)
                {
                    return Some(token.value());
                }
            }
        }
        at = marker.checked_add(1)?;
    }

    let mut alt_at = 0_usize;
    while alt_at
        .checked_add(ALT_MIN_LEN)
        .is_some_and(|end| end <= payload.len())
    {
        let Some(rel) = find(&payload[alt_at..], &ALT_HEAD) else {
            break;
        };
        let start = alt_at.checked_add(rel)?.checked_add(ALT_HEAD.len())?;
        if let Some(token) = super::reference_index::PayloadIndexToken::read(payload.get(start..)?)
        {
            let tail_at = start.checked_add(token.raw().len())?.checked_add(1)?;
            if tail_at
                .checked_add(ALT_TAIL.len())
                .and_then(|end| payload.get(tail_at..end))
                == Some(&ALT_TAIL)
            {
                return Some(token.value());
            }
        }
        alt_at = alt_at.checked_add(rel)?.checked_add(1)?;
    }
    None
}

const SECTION_HEADER_PREFIX: [u8; 8] = [0x00, 0x72, 0x01, 0xc0, 0x20, 0x02, 0x01, 0xc0];
const SECTION_HEADER_SUFFIX: [u8; 5] = [0x04, 0x00, 0x80, 0x86, 0x02];
const SECTION_HEADER_LEN: usize = 14;
/// The width of two save numbers and a link in their longest forms.
const SECTION_HEADER_MAX_OFFSET: usize = 9;
#[cfg(test)]
const SECTION_HEADER_MARKER: [u8; 14] = [
    0x00, 0x72, 0x01, 0xc0, 0x20, 0x02, 0x01, 0xc0, 0x45, 0x04, 0x00, 0x80, 0x86, 0x02,
];
const COLLECTOR_SKETCH_OWNER_MARKER: [u8; 8] = [0x01, 0x00, 0x01, 0xaf, 0xff, 0xdf, 0x01, 0x01];

fn find_section_header(bytes: &[u8]) -> Option<usize> {
    let limit = bytes
        .len()
        .checked_sub(SECTION_HEADER_LEN)?
        .min(SECTION_HEADER_MAX_OFFSET);
    for pos in 0..=limit {
        if bytes.get(pos..pos.checked_add(8)?) == Some(&SECTION_HEADER_PREFIX)
            && bytes.get(pos.checked_add(9)?..pos.checked_add(SECTION_HEADER_LEN)?)
                == Some(&SECTION_HEADER_SUFFIX)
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
        if let Some(mut at) = m.checked_add(COLLECTOR_SKETCH_OWNER_MARKER.len()) {
            if let Some(target_idx) =
                read_model_ref(bytes, &mut at, index).and_then(ModelRef::index)
            {
                if let Some(oid) = table.object_id(target_idx) {
                    out.push(oid);
                }
            }
        }
    }

    // `UGS::SECTION_section` -> chain rule object -> source sketch curves.
    for row in section_chain_rows(table, index) {
        match row.source {
            ChainSource::Curve(curve) => out.extend(curve),
            ChainSource::Between { next, previous } => {
                out.extend([next, previous].into_iter().flatten());
            }
        }
    }
    out
}

/// A row of a section chain, which puts one curve into a profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ChainRow {
    /// The object id of the curve in the profile.
    pub(crate) curve: Option<u32>,
    pub(crate) source: ChainSource,
}

/// The sketch curves that a chain row names, by object id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChainSource {
    /// The sketch curve that the curve in the profile is.
    Curve(Option<u32>),
    /// The next and the previous sketch curve of the loop, which trim the curve
    /// in the profile.
    Between {
        next: Option<u32>,
        previous: Option<u32>,
    },
}

/// The rows of the chains of a `UGS::SECTION_section` object.
pub(crate) fn section_chain_rows(table: &ModelObjectTable<'_>, index: usize) -> Vec<ChainRow> {
    let mut rows = Vec::new();
    for chain in section_chains(table, index).unwrap_or_default() {
        read_chain_rows(table, chain, &mut rows);
    }
    rows
}

/// The indexes of the chain objects of a `UGS::SECTION_section` object.
fn section_chains(table: &ModelObjectTable<'_>, index: usize) -> Option<Vec<usize>> {
    let (bytes, _) = table.object(index)?;
    let mut at = find_section_header(bytes)?.checked_add(SECTION_HEADER_LEN)?;
    for _ in 0..4 {
        read_om_scalar(bytes, &mut at)?;
    }
    if take_at(bytes, &mut at, 2)? != [0x01, 0x01] {
        return None;
    }
    let len = read_list_len(bytes, &mut at).filter(|len| *len < 64)?;
    let mut chains = Vec::new();
    // discarded-value: the list ends before the first reference that names no object.
    let _ = read_refs(bytes, &mut at, index, len, |reference| {
        chains.push(reference.index()?);
        Some(())
    });
    Some(chains)
}

/// The five references of a chain row and the `03 00` after them.
fn read_chain_refs(bytes: &[u8], at: &mut usize, chain: usize) -> Option<[Option<usize>; 5]> {
    let mut refs = [None; 5];
    for slot in &mut refs {
        *slot = read_model_ref(bytes, at, chain)?.index();
    }
    (take_at(bytes, at, 2)? == [0x03, 0x00]).then_some(())?;
    Some(refs)
}

/// The parameter interval `<start:om_scalar> <end:om_scalar> 00` of a chain row.
fn read_chain_interval(bytes: &[u8], at: &mut usize) -> Option<()> {
    read_om_scalar(bytes, at)?;
    read_om_scalar(bytes, at)?;
    (*bytes.get(*at)? == 0x00).then_some(())?;
    *at = at.checked_add(1)?;
    Some(())
}

/// Adds the rows of the object `chain` to `rows`, up to the first that does not
/// read.
fn read_chain_rows(
    table: &ModelObjectTable<'_>,
    chain: usize,
    rows: &mut Vec<ChainRow>,
) -> Option<()> {
    let (bytes, _) = table.object(chain)?;
    let mut at = find_section_header(bytes)?.checked_add(SECTION_HEADER_LEN)?;
    (*bytes.get(at)? == 0x01).then_some(())?;
    at = at.checked_add(1)?;
    let len = read_list_len(bytes, &mut at).filter(|len| *len < 512)?;
    for _ in 0..len {
        let refs = read_chain_refs(bytes, &mut at, chain)?;
        let [_, source, next, previous, curve] =
            refs.map(|index| index.and_then(|index| table.object_id(index)));
        let source = if refs[2].is_none() && refs[3].is_none() {
            // The interval is optional here, and the references of the next row
            // can read as one.
            let mut probe = at;
            if read_chain_refs(bytes, &mut { at }, chain).is_none()
                && read_chain_interval(bytes, &mut probe).is_some()
            {
                at = probe;
            }
            ChainSource::Curve(source)
        } else {
            read_chain_interval(bytes, &mut at)?;
            ChainSource::Between { next, previous }
        };
        rows.push(ChainRow { curve, source });
    }
    Some(())
}

/// Resolves a unique match across candidate object tables for `oid`.
pub(crate) fn resolve_unique_oid<Tab, Out>(
    tables: &[Tab],
    oid: u32,
    index: impl Fn(&Tab, u32) -> Option<usize>,
    mut decode: impl FnMut(&Tab, usize) -> Option<Out>,
) -> Option<Out> {
    super::unique_candidate(tables.iter().filter_map(|table| {
        let idx = index(table, oid)?;
        decode(table, idx)
    }))
}

/// Resolves a unique match across candidate `ModelObjectTable`s for `oid`.
pub(crate) fn resolve_unique_model<T>(
    tables: &[ModelObjectTable<'_>],
    oid: u32,
    decode: impl FnMut(&ModelObjectTable<'_>, usize) -> Option<T>,
) -> Option<T> {
    resolve_unique_oid(tables, oid, ModelObjectTable::index_by_oid, decode)
}

#[cfg(test)]
mod tests;
