// SPDX-License-Identifier: Apache-2.0
//! `AllFeatur` feature rows and their procedural projections.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::bytes::{contains, find_from, find_in};
use cadmpeg_core::decode::{bounded_len, index_from_u32};
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::FiniteReal;

use crate::psb;
use crate::scalar;

use super::dimensions::{ModelDimension, ANGULAR_DIMENSION_TYPE};
use super::helpers::decode_exact_scalars;
use super::operations::FeatureRecipe;
use super::schema::SchemaClass;

/// One byte-bounded positional `AllFeatur` row for a known model feature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureRow {
    /// Feature identifier decoded from the row prefix.
    pub(crate) feature_id: u32,
    /// Root `FeatDefs` schema class from the fixed row prefix.
    pub(crate) root_schema_class: Option<SchemaClass>,
    /// Absolute offset of the containing `AllFeatur` section. Replay state is
    /// scoped to this stream.
    pub(crate) stream_offset: usize,
    /// Row bytes after the compact feature identifier, ending before the next
    /// known feature row or at the end of the section.
    pub(crate) body: FeatureRowBody,
    /// Byte offset of `body[0]` in the original stream.
    pub(crate) body_offset: usize,
    /// Byte offset of the feature identifier in the original stream.
    pub(crate) offset: usize,
}

impl FeatureRow {
    /// Offset in `body` immediately after the fixed `e3 f6 <class> e1` prefix.
    fn schema_prefix_end(&self) -> Option<usize> {
        (0..self.body.len().min(20)).find_map(|offset| {
            if self.body.get(offset..offset + 2) != Some(&[0xe3, 0xf6]) {
                return None;
            }
            let (schema_class, after) = psb::compact_int(&self.body, offset + 2);
            (Some(SchemaClass::from(schema_class)) == self.root_schema_class
                && self.body.get(after) == Some(&0xe1))
            .then_some(after + 1)
        })
    }

    /// Stored `feat_type_ptr.form`.
    pub(crate) fn feature_form(&self) -> Option<u32> {
        psb::complete_compact_int(&self.body, self.schema_prefix_end()?).map(|(form, _)| form)
    }

    /// Section-sweep recipe that a class-916 or class-917 row states through
    /// its feature form: `1` is a linear sweep and `2` a rotational sweep.
    pub(crate) fn section_sweep_form_recipe(&self) -> Option<FeatureRecipe> {
        let rotational = match self.feature_form()? {
            1 => false,
            2 => true,
            _ => return None,
        };
        match (self.root_schema_class?, rotational) {
            (SchemaClass::Protrusion, false) => Some(FeatureRecipe::ProtrudeExtrude),
            (SchemaClass::Protrusion, true) => Some(FeatureRecipe::ProtrudeRevolve),
            (SchemaClass::Cut, false) => Some(FeatureRecipe::CutExtrude),
            (SchemaClass::Cut, true) => Some(FeatureRecipe::CutRevolve),
            _ => None,
        }
    }
}

/// Row bytes with a complete two-byte header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureRowBody(Vec<u8>);

impl TryFrom<Vec<u8>> for FeatureRowBody {
    type Error = &'static str;

    fn try_from(bytes: Vec<u8>) -> Result<Self, Self::Error> {
        if bytes.len() < 2 {
            return Err("FeatureRow.body requires two header bytes");
        }
        Ok(Self(bytes))
    }
}

impl std::ops::Deref for FeatureRowBody {
    type Target = [u8];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl FeatureRowBody {
    /// Two header bytes at the start of the row body.
    pub(crate) fn header(&self) -> [u8; 2] {
        [self.0[0], self.0[1]]
    }
}

/// One short-form scalar candidate from a class-913 round replay record.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FeatureRoundReplayScalar {
    /// Owning feature identifier.
    pub(crate) feature_id: u32,
    /// Decoded short-form scalar value.
    pub(crate) value: FiniteReal,
    /// Absolute byte offset of the scalar in the source stream.
    pub(super) offset: usize,
    /// Absolute byte offset of the enclosing `cr_flags_xar` record.
    pub(super) record_offset: usize,
}

/// One labeled procedural-choice span inside a known feature row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureChoice {
    /// Owning feature row identifier.
    pub(crate) feature_id: u32,
    /// Procedural choice label without its NUL terminator.
    pub(crate) label: String,
    /// Named-record type byte when the label has an `e0` header.
    pub(crate) type_byte: Option<u8>,
    /// Exact bytes from the label terminator to the next choice span.
    pub(crate) payload: Vec<u8>,
    /// Byte offset of `payload[0]` in the original stream.
    pub(crate) payload_offset: usize,
    /// Byte offset of the choice header or bare label in the original stream.
    pub(crate) offset: usize,
}

/// Byte-declared wrapper around one procedural choice field value.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FeatureFieldValue {
    /// No payload bytes follow the field header.
    Empty,
    /// One compact integer occupying the complete field payload.
    CompactInt(u32),
    /// An `f8` count followed by exactly that many compact integers.
    CompactIntArray(Vec<u32>),
    /// One canonical `f7` entity reference, optionally followed by `fb`.
    EntityReference {
        /// Walker-order entity identifier.
        entity_id: u32,
        /// Whether an `fb` terminator follows the identifier.
        terminated: bool,
    },
    /// An `f9 <dimensions> <count>` scalar-array wrapper and its undecoded body.
    ScalarArray {
        /// Scalar tuple dimensionality from the wrapper.
        dimensions: u32,
        /// Number of scalar tuples from the wrapper.
        count: u32,
        /// Exact scalar-body bytes after the wrapper header.
        body: Vec<u8>,
        /// Values when exactly `dimensions × count` defined scalar tokens
        /// consume the complete body.
        decoded_values: Option<Vec<f64>>,
    },
    /// Bytes whose enclosing field is known but whose wrapper is not.
    Raw(Vec<u8>),
}

/// One named field bounded inside a procedural choice span.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeatureChoiceField {
    /// Owning feature identifier.
    pub(crate) feature_id: u32,
    /// Owning procedural choice label.
    pub(crate) choice_label: String,
    /// Field name from its named-record header.
    pub(crate) name: String,
    /// Named-record type byte.
    pub(crate) type_byte: u8,
    /// Structurally decoded field-value wrapper.
    pub(crate) value: FeatureFieldValue,
    /// Byte offset of the named-record header in the original stream.
    pub(crate) offset: usize,
}

/// Generated-geometry namespace declared inside a feature row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FeatureGeometryTableKind {
    /// `edg_id_tab_ptr` edge identifiers.
    EdgeIds,
    /// `lo_id_tab_ptr` loop identifiers.
    LoopIds,
    /// `bnd_type` boundary records.
    Boundaries,
    /// `used_bodies` body references.
    UsedBodies,
    /// `geom_lists` geometry-list references.
    GeometryLists,
    /// `dtm_id_tab` datum identifiers, absent when the body is incomplete.
    DatumIds(Option<Vec<u32>>),
}

impl FeatureGeometryTableKind {
    pub(crate) fn datum_ids(&self) -> Option<&[u32]> {
        match self {
            Self::DatumIds(ids) => ids.as_deref(),
            _ => None,
        }
    }
}

/// One typed generated-geometry table header owned by a feature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureGeometryTable {
    /// Owning feature identifier.
    pub(crate) feature_id: u32,
    /// Declared namespace kind.
    pub(crate) kind: FeatureGeometryTableKind,
    /// Declared entry count.
    pub(crate) count: u32,
    /// Entity-class identifier following the `f7` marker.
    pub(crate) entity_class: u32,
    /// Byte offset of the field label in the original stream.
    pub(crate) offset: usize,
}

/// Namespace of IDs affected by a procedural feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum AffectedIdKind {
    /// `geoms_affected` geometry identifiers.
    Geometry,
    /// `edgs_affected` edge identifiers.
    Edges,
    /// `strong_parents` parent-feature identifiers.
    StrongParents,
    /// `parent_table` regeneration-parent feature identifiers.
    Parents,
    /// `contours` contour identifiers.
    Contours,
    /// `qlts_affected` quilt-entity identifiers.
    Quilts,
}

/// One complete affected-ID array owned by a feature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureAffectedIds {
    /// Owning feature identifier.
    pub(crate) feature_id: u32,
    /// Affected namespace.
    pub(crate) kind: AffectedIdKind,
    /// Declared compact identifiers in stored order.
    pub(crate) ids: Vec<u32>,
    /// Byte offset of the named field header in the original stream.
    pub(crate) offset: usize,
}

/// Whether an affected-array extent is present or inherited at its schema
/// position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReplayExtentSource {
    /// An `f8 <count>` opener occurs at this position.
    Explicit,
    /// The position omits `f8` and reuses the preceding extent in this schema
    /// stream.
    Inherited,
}

/// Geometry and edge operands recovered from a class-913 positional replay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureReplayAffectedIds {
    /// Owning feature identifier.
    pub(crate) feature_id: u32,
    /// Geometry identifiers at the first affected-array schema position.
    pub(crate) geometry_ids: Vec<u32>,
    /// Edge identifiers at the second affected-array schema position.
    pub(crate) edge_ids: Vec<u32>,
    /// Encoding of the geometry-array extent.
    pub(crate) geometry_extent: ReplayExtentSource,
    /// Encoding of the edge-array extent.
    pub(crate) edge_extent: ReplayExtentSource,
    /// Byte offset of the replay anchor in the original stream.
    pub(crate) offset: usize,
}

/// Geometry, edge, and quilt operands recovered from a class-946 positional replay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureSurfaceMergeAffectedIds {
    /// Owning surface-merge feature identifier.
    pub(crate) feature_id: u32,
    /// Geometry identifiers at the first affected-array schema position.
    pub(crate) geometry_ids: Vec<u32>,
    /// Edge identifiers at the second affected-array schema position.
    pub(crate) edge_ids: Vec<u32>,
    /// Quilt identifiers at the third affected-array schema position.
    pub(crate) quilt_ids: Vec<u32>,
    /// Encoding of the geometry-array extent.
    pub(crate) geometry_extent: ReplayExtentSource,
    /// Encoding of the edge-array extent.
    pub(crate) edge_extent: ReplayExtentSource,
    /// Encoding of the quilt-array extent.
    pub(crate) quilt_extent: ReplayExtentSource,
    /// Byte offset of the replay anchor in the original stream.
    pub(crate) offset: usize,
}

/// Which named direction lane occurs in a loop-restoration record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoopRestoreDirectionLane {
    /// `direction`.
    Primary,
    /// `direction2`.
    Secondary,
}

/// One named compact direction value in a loop-restoration record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureLoopRestoreDirection {
    /// Owning feature identifier.
    pub(crate) feature_id: u32,
    /// Primary or secondary direction lane.
    pub(crate) lane: LoopRestoreDirectionLane,
    /// Complete compact-integer value.
    pub(crate) value: u32,
    /// Byte offset of the named field header in the original stream.
    pub(crate) offset: usize,
}

/// One ordered feature-local loop identity from a complete `lo_hist` roster.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureLoopHistoryEntry {
    /// Owning feature identifier.
    pub(crate) feature_id: u32,
    /// Zero-based position in the feature's loop roster.
    pub(crate) ordinal: u32,
    /// Feature-local loop identifier.
    pub(crate) loop_id: u32,
    /// Physical tokens after the loop identifier, in stored order.
    pub(super) field_bytes: Vec<Vec<u8>>,
    /// Subtype, three operands, and type after logical zero-run expansion.
    pub(crate) logical_fields: [Option<u32>; 5],
    /// Stored row boundary form.
    pub(crate) boundary: FeatureLoopHistoryBoundary,
    /// Byte offset of the loop identifier in the original stream.
    pub(crate) offset: usize,
    /// Byte offset immediately after the row, excluding a following named header.
    pub(crate) end_offset: usize,
}

impl FeatureLoopHistoryEntry {
    pub(crate) fn fields(&self) -> impl Iterator<Item = &[u8]> {
        self.field_bytes.iter().map(Vec::as_slice)
    }
}

#[cfg(test)]
pub(crate) fn dummy_loop_history_entry() -> FeatureLoopHistoryEntry {
    FeatureLoopHistoryEntry {
        feature_id: 7,
        ordinal: 0,
        loop_id: 11,
        field_bytes: vec![vec![1], vec![2], vec![3], vec![4], vec![5]],
        logical_fields: [Some(1), Some(2), Some(3), Some(4), Some(5)],
        boundary: FeatureLoopHistoryBoundary::CompoundClose,
        offset: 23,
        end_offset: 30,
    }
}

/// Boundary form terminating one `lo_hist` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FeatureLoopHistoryBoundary {
    /// Bare `e3` terminator.
    CompoundClose,
    /// `f1 f7 <reference> e3` terminator.
    ReferenceContinue(u32),
    /// `f2 f7 <reference> e3` terminator.
    ReferenceFinal(u32),
    /// `f2 f7 <reference>` table separator directly before the next array
    /// header bounds the final row.
    TableSeparator(u32),
    /// The next named-record header bounds the final row.
    NamedRecord,
}

/// One full-turn rotational extent from an `AllFeatur` feature row and its
/// model angular dimension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureRevolutionExtent {
    /// Owning feature identifier.
    pub(crate) feature_id: u32,
    /// Byte offset of the stored `angle_choice` value.
    pub(crate) offset: usize,
}

const CHOICE_LABELS: &[&[u8]] = &[
    b"blend_choice",
    b"depth_choice",
    b"angle_choice",
    b"pat_choice",
    b"round_choice",
    b"subsec_choice",
    b"sweep_choice",
    b"dome_choice",
    b"draft_choice",
    b"misc_choice",
];

pub(super) fn row_spans(payload: &[u8], feature_ids: &BTreeSet<u32>) -> Vec<(usize, usize, u32)> {
    // The raw section header is present when the caller passes the complete
    // section extent instead of the payload after `#<name>\n`.
    let section_header_end = if payload.first() == Some(&b'#') {
        payload
            .iter()
            .position(|byte| *byte == b'\n')
            .map(|newline| newline + 1)
    } else {
        None
    };
    let mut starts = Vec::new();
    for offset in 0..payload.len() {
        let Ok((id, after)) = psb::reference_id(payload, offset) else {
            continue;
        };
        let Some(prefix_end) = after.checked_add(16) else {
            continue;
        };
        let prefix_end = prefix_end.min(payload.len());
        // Row-like identifiers inside a body are not boundaries. A compound
        // close is the only in-body boundary; the section header is the
        // corresponding boundary before the first row.
        let starts_at_row_boundary = offset == 0
            || section_header_end == Some(offset)
            || (offset > 0 && payload[offset - 1] == psb::token::COMPOUND_CLOSE);
        if starts_at_row_boundary
            && feature_ids.contains(&id)
            && payload.get(after..after + 2).is_some()
        {
            let schema_class = row_root_schema_class(payload, offset, prefix_end).or_else(|| {
                row_root_schema_class(payload, offset, payload.len())
                    .filter(|schema| *schema == SchemaClass::Hole)
            });
            if let Some(schema_class) = schema_class {
                starts.push((offset, id, schema_class == SchemaClass::Hole));
            }
        }
    }
    starts.sort_unstable_by(Ord::cmp);
    // One stream can expose the same feature identifier under conflicting
    // schema classes, but one identifier/class pair is one row.
    let mut seen_ids = BTreeSet::new();
    let mut seen_schema_classes = BTreeSet::new();
    let mut retained_starts = Vec::new();
    for (index, &(start, id, hole)) in starts.iter().enumerate() {
        let candidate_end = starts
            .get(index + 1)
            .map_or(payload.len(), |&(next, _, _)| next);
        let schema_class = row_root_schema_class(payload, start, candidate_end);
        if hole && schema_class != Some(SchemaClass::Hole) {
            continue;
        }
        let first_for_id = seen_ids.insert(id);
        let has_new_schema_class =
            schema_class.is_some_and(|schema_class| seen_schema_classes.insert((id, schema_class)));
        if first_for_id || has_new_schema_class {
            retained_starts.push((start, id));
        }
    }
    let mut spans = Vec::new();
    for (index, &(start, id)) in retained_starts.iter().enumerate() {
        let end = retained_starts
            .get(index + 1)
            .map_or(payload.len(), |&(next, _)| next);
        spans.push((start, end, id));
    }
    spans
}

/// Read the fixed-prefix root schema class from one candidate row span.
fn row_root_schema_class(payload: &[u8], start: usize, end: usize) -> Option<SchemaClass> {
    let (_, body_start) = psb::reference_id(payload, start).ok()?;
    let body = payload.get(body_start..end)?;
    body[..body.len().min(16)]
        .windows(2)
        .enumerate()
        .filter(|(relative, window)| *relative >= 2 && *window == [0xe3, 0xf6])
        .find_map(|(relative, _)| {
            let value_offset = body_start + relative + 2;
            let (value, after) = psb::compact_int(payload, value_offset);
            (after > value_offset && after < end && payload.get(after) == Some(&0xe1))
                .then_some(SchemaClass::from(value))
        })
}

/// Decode positional `AllFeatur` rows whose identifiers exist in a decoded
/// model-feature namespace. Unknown feature-like byte sequences remain unclaimed.
pub(crate) fn rows(
    payload: &[u8],
    feature_ids: &BTreeSet<u32>,
    stream_offset: usize,
) -> Vec<FeatureRow> {
    let mut decoded = Vec::new();
    for (start, end, feature_id) in row_spans(payload, feature_ids) {
        let Ok((_, body_start)) = psb::reference_id(payload, start) else {
            continue;
        };
        let Some(body) = payload.get(body_start..end).filter(|body| body.len() >= 2) else {
            continue;
        };
        decoded.push(FeatureRow {
            feature_id,
            root_schema_class: row_root_schema_class(payload, start, end),
            stream_offset,
            body: FeatureRowBody(body.to_vec()),
            body_offset: stream_offset + body_start,
            offset: stream_offset + start,
        });
    }
    decoded
}

/// Decode the first short-form scalar in each bounded class-913 replay record.
///
/// The `f2 f7 80 a0` record is an unlabeled `cr_flags_xar` replay. Its record
/// boundary is the next `f3 f7 80 97 e2` `misc_choice` replay anchor. Within
/// the bounded record, `01 f6` ends the preceding compact fields and the first
/// `0x29` token is the replayed short-form scalar lane. Other `0x29` images in
/// the record are not assigned a field role.
pub(crate) fn round_replay_scalars(rows: &[FeatureRow]) -> Vec<FeatureRoundReplayScalar> {
    const CR_FLAGS_ANCHOR: &[u8] = &[0xf2, 0xf7, 0x80, 0xa0];
    const MISC_CHOICE_ANCHOR: &[u8] = &[0xf3, 0xf7, 0x80, 0x97, 0xe2];
    let mut result = Vec::new();
    for row in rows
        .iter()
        .filter(|row| row.root_schema_class == Some(SchemaClass::Round))
    {
        for record_start in cadmpeg_core::bytes::find_iter(&row.body, CR_FLAGS_ANCHOR) {
            let Some(record_end) = find_in(
                &row.body,
                MISC_CHOICE_ANCHOR,
                record_start + 1,
                row.body.len(),
            ) else {
                continue;
            };
            let Some(separator) = find_in(
                &row.body,
                &[0x01, 0xf6],
                record_start + CR_FLAGS_ANCHOR.len(),
                record_end,
            )
            .map(|offset| offset + 2) else {
                continue;
            };
            let Some(scalar_offset) = round_replay_short_scalar(&row.body, separator, record_end)
            else {
                continue;
            };
            let Some((value, scalar_end)) = scalar::decode(&row.body, scalar_offset) else {
                continue;
            };
            if scalar_end != scalar_offset + 3 {
                continue;
            }
            let Some(value) = FiniteReal::new(value) else {
                continue;
            };
            result.push(FeatureRoundReplayScalar {
                feature_id: row.feature_id,
                value,
                offset: row.body_offset + scalar_offset,
                record_offset: row.body_offset + record_start,
            });
        }
    }
    result.as_mut_slice().sort_by_key(|left| left.offset);
    result
}

fn round_replay_short_scalar(body: &[u8], start: usize, end: usize) -> Option<usize> {
    let mut offset = start;
    while offset < end {
        if body.get(offset) == Some(&0x29)
            && scalar::decode(body, offset).is_some_and(|(value, scalar_end)| {
                scalar_end == offset + 3 && scalar_end <= end && value.is_finite()
            })
        {
            return Some(offset);
        }
        offset = round_replay_token_end(body, offset, end)?;
    }
    None
}

fn round_replay_token_end(body: &[u8], offset: usize, end: usize) -> Option<usize> {
    let head = *body.get(offset)?;
    let next = match head {
        0x19 | 0x28 | 0x32 | 0x37 | 0x41 => offset.checked_add(8)?,
        0x31 | 0x4f | 0x90 | 0xd5 | 0xd7 => offset.checked_add(7)?,
        // The token is the head byte and one compact integer, so it ends where the
        // compact integer ends.
        0x18 => psb::compact_int(body, offset + 1).1,
        _ => scalar::decode(body, offset)
            .map(|(_, scalar_end)| scalar_end)
            .or_else(|| {
                psb::token_at(body, offset).and_then(|token| offset.checked_add(token.length))
            })?,
    };
    (next > offset && next <= end).then_some(next)
}

/// Bound recognized procedural-choice labels within decoded feature rows.
pub(crate) fn choices(rows: &[FeatureRow]) -> Result<Vec<FeatureChoice>, CodecError> {
    let mut result = Vec::new();
    for row in rows {
        let mut hits = Vec::new();
        for &label in CHOICE_LABELS {
            let mut from = 0;
            while let Some(label_offset) = find_from(&row.body, label, from) {
                let label_end = label_offset + label.len();
                if row.body.get(label_end) != Some(&0) {
                    from = label_offset + 1;
                    continue;
                }
                let (header_offset, type_byte) = if label_offset >= 2
                    && row.body[label_offset - 2] == psb::token::NAMED_RECORD
                {
                    (label_offset - 2, Some(row.body[label_offset - 1]))
                } else {
                    (label_offset, None)
                };
                hits.push((header_offset, label_offset, label, type_byte));
                from = label_end + 1;
            }
        }
        hits.as_mut_slice().sort_by_key(|left| left.0);
        for (index, &(header, label_at, label, type_byte)) in hits.iter().enumerate() {
            let value = label_at + label.len() + 1;
            let end = hits.get(index + 1).map_or_else(
                || {
                    let post_choice = b"assoc_type\0";
                    cadmpeg_core::bytes::find_iter(&row.body[value..], post_choice)
                        .find(|&relative| {
                            relative >= 2
                                && row.body[value + relative - 2] == psb::token::NAMED_RECORD
                        })
                        .map_or(row.body.len(), |relative| value + relative - 2)
                },
                |hit| hit.0,
            );
            let label = std::str::from_utf8(label)
                .map_err(|_| CodecError::malformed("creo static choice label"))?;
            let label = label.to_owned();
            let payload = row.body[value..end].to_vec();
            result.push(FeatureChoice {
                feature_id: row.feature_id,
                label,
                type_byte,
                payload,
                payload_offset: row.body_offset + value,
                offset: row.body_offset + header,
            });
        }
    }
    result.as_mut_slice().sort_by_key(|left| left.offset);
    Ok(result)
}

pub(super) fn field_value(payload: &[u8]) -> FeatureFieldValue {
    if payload.is_empty() {
        return FeatureFieldValue::Empty;
    }
    if payload[0] == psb::token::SCALAR_BODY {
        let (dimensions, dimensions_end) = psb::compact_int(payload, 1);
        let (count, values_start) = psb::compact_int(payload, dimensions_end);
        let slot_count = usize::try_from(dimensions).ok().and_then(|dimensions| {
            usize::try_from(count)
                .ok()
                .and_then(|count| dimensions.checked_mul(count))
        });
        let Some((slot_count, remaining)) = slot_count.and_then(|slot_count| {
            scalar::admitted_scalar_body(payload, dimensions_end, values_start, slot_count)
                .map(|remaining| (slot_count, remaining))
        }) else {
            return FeatureFieldValue::Raw(payload.to_vec());
        };
        let cache = scalar::ScalarCache::from_section_checked(payload);
        let decoded_values = decode_exact_scalars(remaining, slot_count, &cache);
        return FeatureFieldValue::ScalarArray {
            dimensions,
            count,
            body: remaining.to_vec(),
            decoded_values,
        };
    }
    if payload[0] == psb::token::ENTITY_REF {
        if let Ok((entity_id, end)) = psb::reference_id(payload, 1) {
            let terminated = end + 1 == payload.len() && payload[end] == psb::token::ARRAY_CLOSE;
            if end == payload.len() || terminated {
                return FeatureFieldValue::EntityReference {
                    entity_id,
                    terminated,
                };
            }
        }
    }
    if payload[0] == psb::token::ARRAY_OPEN {
        let (count, mut cursor) = psb::compact_int(payload, 1);
        let mut values = Vec::new();
        for _ in 0..count {
            let (value, next) = psb::compact_int(payload, cursor);
            if next == cursor {
                return FeatureFieldValue::Raw(payload.to_vec());
            }
            values.push(value);
            cursor = next;
        }
        if cursor == payload.len()
            || cursor + 1 == payload.len() && payload[cursor] == psb::token::ARRAY_CLOSE
        {
            return FeatureFieldValue::CompactIntArray(values);
        }
    }
    let (value, end) = psb::compact_int(payload, 0);
    if end == payload.len() {
        FeatureFieldValue::CompactInt(value)
    } else {
        FeatureFieldValue::Raw(payload.to_vec())
    }
}

/// Decode named fields and their context-independent value wrappers inside
/// procedural choice spans.
pub(crate) fn choice_fields(
    choices: &[FeatureChoice],
) -> Result<Vec<FeatureChoiceField>, CodecError> {
    let mut fields = Vec::new();
    for choice in choices {
        let mut headers = Vec::new();
        let Some(last) = choice.payload.len().checked_sub(2) else {
            continue;
        };
        for offset in 0..last {
            if choice.payload[offset] != psb::token::NAMED_RECORD {
                continue;
            }
            let Some(nul) = choice.payload[offset + 2..]
                .iter()
                .position(|&byte| byte == 0)
                .map(|relative| offset + 2 + relative)
            else {
                continue;
            };
            if choice.payload[offset + 2..nul]
                .iter()
                .all(u8::is_ascii_graphic)
            {
                headers.push((offset, nul + 1));
            }
        }
        for (index, &(header, value_start)) in headers.iter().enumerate() {
            let end = headers
                .get(index + 1)
                .map_or(choice.payload.len(), |hit| hit.0);
            if value_start > end {
                continue;
            }
            let name = std::str::from_utf8(&choice.payload[header + 2..value_start - 1])
                .map_err(|_| CodecError::malformed("creo ASCII choice field name"))?;
            let label = choice.label.clone();
            let name = name.to_owned();
            let value = field_value(&choice.payload[value_start..end]);
            fields.push(FeatureChoiceField {
                feature_id: choice.feature_id,
                choice_label: label,
                name,
                type_byte: choice.payload[header + 1],
                value,
                offset: choice.payload_offset + header,
            });
        }
    }
    fields.as_mut_slice().sort_by_key(|left| left.offset);
    Ok(fields)
}

/// Decode generated-geometry table headers from known feature rows.
pub(crate) fn geometry_tables(
    rows: &[FeatureRow],
) -> Result<Vec<FeatureGeometryTable>, CodecError> {
    const FIELDS: &[(&[u8], FeatureGeometryTableKind)] = &[
        (b"edg_id_tab_ptr", FeatureGeometryTableKind::EdgeIds),
        (b"lo_id_tab_ptr", FeatureGeometryTableKind::LoopIds),
        (b"bnd_type", FeatureGeometryTableKind::Boundaries),
        (b"used_bodies", FeatureGeometryTableKind::UsedBodies),
        (b"geom_lists", FeatureGeometryTableKind::GeometryLists),
        (b"dtm_id_tab", FeatureGeometryTableKind::DatumIds(None)),
    ];
    let mut tables = Vec::new();
    let mut datum_class_by_stream = BTreeMap::<usize, u32>::new();
    for row in rows {
        for (label, kind) in FIELDS {
            let mut from = 0;
            while let Some(offset) = find_from(&row.body, label, from) {
                let label_end = offset + label.len();
                if row.body.get(label_end) != Some(&0) {
                    from = offset + 1;
                    continue;
                }
                from = label_end + 1;
                let Some(decoded) = geometry_table_at(&row.body, from, kind.clone()) else {
                    continue;
                };
                let (count, entity_class, decoded_kind) = decoded?;
                tables.push(FeatureGeometryTable {
                    feature_id: row.feature_id,
                    kind: decoded_kind,
                    count,
                    entity_class,
                    offset: row.body_offset + offset,
                });
                if matches!(kind, FeatureGeometryTableKind::DatumIds(_)) {
                    datum_class_by_stream.insert(row.stream_offset, entity_class);
                }
            }
        }
        let Some(&entity_class) = datum_class_by_stream.get(&row.stream_offset) else {
            continue;
        };
        for cursor in 0..row.body.len() {
            let Some(decoded) = positional_datum_geometry_table_at(&row.body, cursor, entity_class)
            else {
                continue;
            };
            let (count, entry_ids) = decoded?;
            tables.push(FeatureGeometryTable {
                feature_id: row.feature_id,
                kind: FeatureGeometryTableKind::DatumIds(Some(entry_ids)),
                count,
                entity_class,
                offset: row.body_offset + cursor,
            });
        }
    }
    tables.as_mut_slice().sort_by_key(|left| left.offset);
    Ok(tables)
}

fn positional_datum_geometry_table_at(
    body: &[u8],
    cursor: usize,
    entity_class: u32,
) -> Option<Result<(u32, Vec<u32>), CodecError>> {
    (body.get(cursor) == Some(&psb::token::ARRAY_OPEN)).then_some(())?;
    let (count, after_count) = psb::compact_int(body, cursor + 1);
    (after_count > cursor + 1 && body.get(after_count) == Some(&psb::token::ENTITY_REF))
        .then_some(())?;
    let (stored_class, mut cursor) = psb::reference_id(body, after_count + 1).ok()?;
    (stored_class == entity_class).then_some(())?;
    if body.get(cursor) == Some(&psb::token::ARRAY_CLOSE) {
        cursor += 1;
    }
    if body.get(cursor) == Some(&0xe2) {
        cursor += 1;
    }

    bounded_len(u64::from(count), 1, body.len().checked_sub(cursor)?)?;
    let entry_class = entity_class.checked_add(1)?;
    let mut entry_ids = Vec::new();
    for index in 0..count {
        if index == 0 {
            (body.get(cursor) == Some(&psb::token::ENTITY_REF)).then_some(())?;
            let (stored_entry_class, after_class) = psb::reference_id(body, cursor + 1).ok()?;
            (stored_entry_class == entry_class).then_some(())?;
            cursor = after_class;
        } else {
            (body
                .get(cursor)
                .is_some_and(|byte| matches!(byte, 0xf1 | 0xf2)))
            .then_some(())?;
            (body.get(cursor + 1) == Some(&psb::token::ENTITY_REF)).then_some(())?;
            let (continuation_class, after_class) = psb::reference_id(body, cursor + 2).ok()?;
            (continuation_class == entity_class && body.get(after_class) == Some(&0xe2))
                .then_some(())?;
            cursor = after_class + 1;
        }
        let (entry_id, after_id) = psb::reference_id(body, cursor).ok()?;
        entry_ids.push(entry_id);
        cursor = after_id;
        if body.get(cursor) == Some(&0xf6) {
            cursor += 1;
        } else {
            let (_, after_dimension) = psb::reference_id(body, cursor).ok()?;
            cursor = after_dimension;
        }
    }
    Some(Ok((count, entry_ids)))
}

fn geometry_table_at(
    body: &[u8],
    mut cursor: usize,
    mut kind: FeatureGeometryTableKind,
) -> Option<Result<(u32, u32, FeatureGeometryTableKind), CodecError>> {
    if body
        .get(cursor)
        .is_some_and(|byte| matches!(byte, 0xf1 | 0xf2))
    {
        cursor += 1;
    }
    if body.get(cursor) != Some(&psb::token::ARRAY_OPEN) {
        return None;
    }
    let (count, after_count) = psb::compact_int(body, cursor + 1);
    if after_count == cursor + 1 || body.get(after_count) != Some(&psb::token::ENTITY_REF) {
        return None;
    }
    let (entity_class, mut after_class) = psb::reference_id(body, after_count + 1).ok()?;
    if body.get(after_class) == Some(&0xfb) {
        after_class += 1;
    }
    if body.get(after_class) == Some(&0xe2) {
        after_class += 1;
    }
    if let FeatureGeometryTableKind::DatumIds(ids) = &mut kind {
        let mut entries = Vec::new();
        let mut entry_cursor = after_class;
        for _ in 0..count {
            const ENTRY: &[u8] = b"\xe0\x01dtm_id\0";
            if body.get(entry_cursor..entry_cursor + ENTRY.len()) != Some(ENTRY) {
                entries.clear();
                break;
            }
            let (entry, next) = psb::compact_int(body, entry_cursor + ENTRY.len());
            if next == entry_cursor + ENTRY.len() {
                entries.clear();
                break;
            }
            entries.push(entry);
            entry_cursor = next;
        }
        *ids = (entries.len() == index_from_u32(count)).then_some(entries);
    }
    Some(Ok((count, entity_class, kind)))
}

/// Decode complete named affected-ID arrays from known feature rows.
pub(crate) fn affected_ids(
    rows: &[FeatureRow],
    entity_tables: &[super::entity::FeatureEntityTable],
) -> Vec<FeatureAffectedIds> {
    const FIELDS: &[(&[u8], AffectedIdKind)] = &[
        (b"geoms_affected", AffectedIdKind::Geometry),
        (b"edgs_affected", AffectedIdKind::Edges),
        (b"strong_parents", AffectedIdKind::StrongParents),
        (b"parent_table", AffectedIdKind::Parents),
        (b"contours", AffectedIdKind::Contours),
        (b"qlts_affected", AffectedIdKind::Quilts),
    ];
    let mut result = Vec::new();
    for row in rows {
        for &(label, kind) in FIELDS {
            let mut from = 0;
            while let Some(label_offset) = find_from(&row.body, label, from) {
                let label_end = label_offset + label.len();
                if row.body.get(label_end) != Some(&0) {
                    from = label_offset + 1;
                    continue;
                }
                from = label_end + 1;
                if label_offset < 2
                    || row.body[label_offset - 2] != psb::token::NAMED_RECORD
                    || row.body.get(from) != Some(&psb::token::ARRAY_OPEN)
                {
                    continue;
                }
                let (count, mut cursor) = psb::compact_int(&row.body, from + 1);
                if cursor == from + 1 {
                    continue;
                }
                // Each id is a compact int of at least one byte, so the count
                // cannot exceed the unread bytes of the row body.
                let Some(remaining) = row.body.len().checked_sub(cursor) else {
                    continue;
                };
                let Some(capacity) = bounded_len(u64::from(count), 1, remaining) else {
                    continue;
                };
                let mut ids = Vec::new();
                for _ in 0..count {
                    let (id, next) = psb::compact_int(&row.body, cursor);
                    if next == cursor {
                        ids.clear();
                        break;
                    }
                    ids.push(id);
                    cursor = next;
                }
                if ids.len() == capacity {
                    result.push(FeatureAffectedIds {
                        feature_id: row.feature_id,
                        kind,
                        ids,
                        offset: row.body_offset + label_offset - 2,
                    });
                }
            }
        }
    }
    // A named datum-parent prototype establishes the structural prefix for
    // positional replays in the same stream. The prototype identifies its
    // generated entity; the replay must identify its own non-surface datum.
    let mut datums = BTreeMap::<u32, Option<u32>>::new();
    let mut generated = BTreeMap::<u32, Option<u32>>::new();
    for table in entity_tables {
        if let [entry] = table.entries.as_slice() {
            if table.table_class_id == 64 && entry.class_id() == 0 {
                generated
                    .entry(table.feature_id)
                    .and_modify(|value| *value = None)
                    .or_insert(Some(entry.entity_id));
            }
        }
        if let Some(datum) = table.single_generated_datum() {
            datums
                .entry(table.feature_id)
                .and_modify(|value| *value = None)
                .or_insert(Some(datum));
        }
    }
    let mut parent_offsets = BTreeMap::<u32, Vec<usize>>::new();
    let mut parent_owners = BTreeSet::new();
    for record in result
        .iter()
        .filter(|record| record.kind == AffectedIdKind::Parents)
    {
        parent_owners.insert(record.feature_id);
        if record.ids.len() == 2 && record.ids[0] != record.ids[1] {
            parent_offsets
                .entry(record.feature_id)
                .or_default()
                .push(record.offset);
        }
    }
    let mut prototypes = BTreeMap::<usize, BTreeSet<Vec<u8>>>::new();
    for row in rows {
        if row.root_schema_class != Some(SchemaClass::Section) {
            continue;
        }
        let Some(Some(datum)) = generated.get(&row.feature_id).copied() else {
            continue;
        };
        for &offset in parent_offsets.get(&row.feature_id).into_iter().flatten() {
            let Some(label) = offset.checked_sub(row.body_offset) else {
                continue;
            };
            if label > row.body.len() {
                continue;
            }
            let prefixes = (8..label)
                .filter_map(|offset| {
                    (row.body[offset] == psb::token::COMPOUND_CLOSE).then_some(())?;
                    let (id, end) = psb::reference_id(&row.body, offset + 1).ok()?;
                    (id == datum && end == label).then_some(row.body[offset - 8..offset].to_vec())
                })
                .collect::<Vec<_>>();
            if let [prefix] = prefixes.as_slice() {
                prototypes
                    .entry(row.stream_offset)
                    .or_default()
                    .insert(prefix.clone());
            }
        }
    }
    for row in rows {
        if row.root_schema_class != Some(SchemaClass::DatumPlane)
            || parent_owners.contains(&row.feature_id)
        {
            continue;
        }
        let Some(prefixes) = prototypes.get(&row.stream_offset) else {
            continue;
        };
        let Some(Some(datum)) = datums.get(&row.feature_id).copied() else {
            continue;
        };
        let mut candidates = (8..row.body.len()).filter_map(|offset| {
            (row.body[offset] == psb::token::COMPOUND_CLOSE
                && prefixes.contains(&row.body[offset - 8..offset]))
            .then_some(())?;
            let (id, cursor) = psb::reference_id(&row.body, offset + 1).ok()?;
            (id == datum && row.body.get(cursor) == Some(&psb::token::ARRAY_OPEN)).then_some(())?;
            let (count, cursor) = psb::reference_id(&row.body, cursor + 1).ok()?;
            (count == 2).then_some(())?;
            let (first, cursor) = psb::reference_id(&row.body, cursor).ok()?;
            let (second, cursor) = psb::reference_id(&row.body, cursor).ok()?;
            (first != second
                && first != row.feature_id
                && second != row.feature_id
                && row.body.get(cursor) == Some(&0xe1))
            .then_some(())?;
            Some(FeatureAffectedIds {
                feature_id: row.feature_id,
                kind: AffectedIdKind::Parents,
                ids: vec![first, second],
                offset: row.body_offset + offset,
            })
        });
        if let (Some(record), None) = (candidates.next(), candidates.next()) {
            parent_owners.insert(record.feature_id);
            result.push(record);
        }
    }
    result.as_mut_slice().sort_by_key(|left| left.offset);
    result
}

fn skip_replay_field_label(run: &[u8], cursor: usize, expected: &[u8]) -> Option<usize> {
    if run.get(cursor) != Some(&psb::token::NAMED_RECORD) {
        return Some(cursor);
    }
    let name_end = run
        .get(cursor + 2..)?
        .iter()
        .position(|byte| *byte == 0)
        .map(|relative| cursor + 2 + relative)?;
    (run.get(cursor + 2..name_end) == Some(expected)).then_some(name_end + 1)
}

fn replay_extent(
    run: &[u8],
    cursor: usize,
    field_name: &[u8],
    inherited: Option<u32>,
) -> Option<(u32, ReplayExtentSource, usize)> {
    let cursor = skip_replay_field_label(run, cursor, field_name)?;
    if run.get(cursor) == Some(&psb::token::ARRAY_OPEN) {
        let (count, after) = psb::compact_int(run, cursor + 1);
        (after > cursor + 1).then_some((count, ReplayExtentSource::Explicit, after))
    } else {
        inherited.map(|count| (count, ReplayExtentSource::Inherited, cursor))
    }
}

fn skip_replay_position_reference(run: &[u8], cursor: usize) -> Option<usize> {
    if run.get(cursor) != Some(&psb::token::ENTITY_REF) {
        return Some(cursor);
    }
    let (_, after) = psb::reference_id(run, cursor + 1).ok()?;
    (run.get(after) == Some(&psb::token::ARRAY_OPEN)).then_some(after)
}

fn replay_ids(
    run: &[u8],
    count: u32,
    mut cursor: usize,
) -> Option<Result<(Vec<u32>, usize), CodecError>> {
    // Each id is a compact int of at least one byte, so the count cannot exceed
    // the unread bytes of the run.
    bounded_len(u64::from(count), 1, run.len().checked_sub(cursor)?)?;
    let mut ids = Vec::new();
    for _ in 0..count {
        let (id, after) = psb::compact_int(run, cursor);
        if after == cursor {
            return None;
        }
        ids.push(id);
        cursor = after;
    }
    Some(Ok((ids, cursor)))
}

struct ReplayAffectedPair {
    geometry_ids: Vec<u32>,
    edge_ids: Vec<u32>,
    geometry_extent: ReplayExtentSource,
    edge_extent: ReplayExtentSource,
    consumed: usize,
}

fn replay_affected_pair(
    run: &[u8],
    extents: [Option<u32>; 2],
) -> Option<Result<ReplayAffectedPair, CodecError>> {
    let (geometry_count, geometry_extent, cursor) =
        replay_extent(run, 0, b"geoms_affected", extents[0])?;
    let (geometry_ids, cursor) = match replay_ids(run, geometry_count, cursor)? {
        Ok(decoded) => decoded,
        Err(error) => return Some(Err(error)),
    };
    let cursor = skip_replay_position_reference(run, cursor)?;
    let (edge_count, edge_extent, cursor) =
        replay_extent(run, cursor, b"edgs_affected", extents[1])?;
    let (edge_ids, cursor) = match replay_ids(run, edge_count, cursor)? {
        Ok(decoded) => decoded,
        Err(error) => return Some(Err(error)),
    };
    Some(Ok(ReplayAffectedPair {
        geometry_ids,
        edge_ids,
        geometry_extent,
        edge_extent,
        consumed: cursor,
    }))
}

fn explicit_replay_array(
    run: &[u8],
    opener: usize,
) -> Option<Result<(Vec<u32>, usize), CodecError>> {
    (run.get(opener) == Some(&psb::token::ARRAY_OPEN)).then_some(())?;
    let (count, cursor) = psb::compact_int(run, opener + 1);
    (cursor > opener + 1).then_some(())?;
    replay_ids(run, count, cursor)
}

fn replay_entity_reference_end(bytes: &[u8], cursor: usize) -> Option<usize> {
    (bytes.get(cursor) == Some(&psb::token::ENTITY_REF)).then_some(())?;
    psb::reference_id(bytes, cursor + 1)
        .ok()
        .map(|(_, after)| after)
}

fn replay_array_separator(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return true;
    }
    if replay_entity_reference_end(bytes, 0) == Some(bytes.len()) {
        return true;
    }
    if bytes.first() == Some(&0xf0) {
        return replay_entity_reference_end(bytes, 1) == Some(bytes.len());
    }
    if bytes.first() != Some(&0xf1) {
        return false;
    }
    let Some(after_reference) = replay_entity_reference_end(bytes, 1) else {
        return false;
    };
    let Some(after_close) = bytes
        .get(after_reference..)
        .is_some_and(|tail| tail.starts_with(&[1, psb::token::COMPOUND_CLOSE]))
        .then_some(after_reference + 2)
    else {
        return false;
    };
    after_close == bytes.len()
        || replay_entity_reference_end(bytes, after_close) == Some(bytes.len())
}

fn replay_array_trailer(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes == [0xf5, 0x96, 0x92, 0x00] {
        return true;
    }
    if bytes.first() != Some(&0xf1) {
        return false;
    }
    replay_entity_reference_end(bytes, 1) == Some(bytes.len())
}

fn explicit_replay_pair_before_suffix(
    row: &FeatureRow,
    suffix: usize,
) -> Option<Result<(ReplayAffectedPair, usize), CodecError>> {
    let mut arrays = Vec::new();
    for (opener, &byte) in row.body[..suffix].iter().enumerate() {
        if byte != psb::token::ARRAY_OPEN {
            continue;
        }
        let Some(decoded) = explicit_replay_array(&row.body[..suffix], opener) else {
            continue;
        };
        let (ids, end) = match decoded {
            Ok(decoded) => decoded,
            Err(error) => return Some(Err(error)),
        };
        arrays.push((opener, ids, end));
    }
    let edges = arrays.pop()?;
    let geometry = arrays.pop()?;
    // Array ends can pass the next opener (an id byte may itself be an opener),
    // so opener order does not order the ranges: reject an inverted range.
    let pair_prefix = if let Some(preceding) = arrays.last() {
        replay_array_separator(row.body.get(preceding.2..geometry.0)?)
    } else {
        geometry.0 > 0 && row.body[geometry.0 - 1] == psb::token::COMPOUND_CLOSE
    };
    pair_prefix.then_some(())?;
    replay_array_separator(row.body.get(geometry.2..edges.0)?).then_some(())?;
    replay_array_trailer(row.body.get(edges.2..suffix)?).then_some(())?;
    Some(Ok((
        ReplayAffectedPair {
            geometry_ids: geometry.1,
            edge_ids: edges.1,
            geometry_extent: ReplayExtentSource::Explicit,
            edge_extent: ReplayExtentSource::Explicit,
            consumed: suffix - geometry.0,
        },
        geometry.0,
    )))
}

fn unique_unanchored_replay_pair(
    row: &FeatureRow,
    extents: [Option<u32>; 2],
) -> Option<Result<(ReplayAffectedPair, usize), CodecError>> {
    let mut candidates = Vec::new();
    for suffix in row
        .body
        .windows(2)
        .enumerate()
        .filter_map(|(offset, window)| (window == [0xe1, 0xe1]).then_some(offset))
    {
        let (row_id, after_id) = psb::compact_int(&row.body, suffix + 2);
        if after_id == suffix + 2 || row.body.get(after_id) != Some(&psb::token::COMPOUND_CLOSE) {
            continue;
        }
        let selector_start = if row.body.get(after_id + 1) == Some(&psb::token::COMPOUND_CLOSE) {
            after_id + 2
        } else if row.body.get(after_id + 1) == Some(&psb::token::ENTITY_REF) {
            let Ok((_, after_reference)) = psb::reference_id(&row.body, after_id + 2) else {
                continue;
            };
            if row.body.get(after_reference) != Some(&psb::token::COMPOUND_CLOSE) {
                continue;
            }
            after_reference + 1
        } else {
            continue;
        };
        let (_, after_selector) = psb::compact_int(&row.body, selector_start);
        let (repeated_row_id, after_repeated_id) = psb::compact_int(&row.body, after_selector);
        if after_selector == selector_start
            || after_repeated_id == after_selector
            || repeated_row_id != row_id
            || !matches!(
                row.body.get(after_repeated_id..after_repeated_id + 4),
                Some([0x00, 0xe1, 0x00, 0xe1 | psb::token::COMPOUND_CLOSE])
            )
        {
            continue;
        }
        if let Some(decoded) = explicit_replay_pair_before_suffix(row, suffix) {
            let pair = match decoded {
                Ok(pair) => pair,
                Err(error) => return Some(Err(error)),
            };
            candidates.push(pair);
            continue;
        }
        for start in 1..suffix {
            if row.body[start - 1] != psb::token::COMPOUND_CLOSE {
                continue;
            }
            let Some(decoded) = replay_affected_pair(&row.body[start..suffix], extents) else {
                continue;
            };
            let pair = match decoded {
                Ok(pair) => pair,
                Err(error) => return Some(Err(error)),
            };
            if pair.consumed == suffix - start {
                candidates.push((pair, start));
            }
        }
    }
    (candidates.len() == 1).then_some(())?;
    candidates.pop().map(Ok)
}

/// Decode the two affected-ID array positions in class-913 and class-914 replay rows.
///
/// Array extents are stateful within one `AllFeatur` stream and schema class.
/// An omitted `f8` opener reuses the preceding extent at the same array
/// position.
pub(crate) fn replay_affected_ids(
    rows: &[FeatureRow],
) -> Result<Vec<FeatureReplayAffectedIds>, CodecError> {
    const ANCHOR_PREFIX: &[u8] = &[0xf1, 0xf7, 0x42];
    const ANCHOR_SUFFIX: &[u8] = &[0x80, 0x01, 0xe3];
    const ANCHOR_LEN: usize = ANCHOR_PREFIX.len() + 1 + ANCHOR_SUFFIX.len();
    const TERMINATOR: &[u8] = &[0xf5, 0x96, 0x92];
    let mut result = Vec::new();
    let mut extents = BTreeMap::<(usize, SchemaClass), [Option<u32>; 2]>::new();
    for row in rows {
        let Some(schema_class @ (SchemaClass::Round | SchemaClass::Chamfer)) =
            row.root_schema_class
        else {
            continue;
        };
        let anchor = row.body.windows(ANCHOR_LEN).rposition(|window| {
            window.starts_with(ANCHOR_PREFIX)
                && matches!(window[ANCHOR_PREFIX.len()], 0xc8 | 0xd8)
                && window.ends_with(ANCHOR_SUFFIX)
        });
        let state = match extents.entry((row.stream_offset, schema_class)) {
            std::collections::btree_map::Entry::Vacant(entry) => entry.insert([None; 2]),
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
        };
        let (pair, source_offset) = if let Some(anchor) = anchor {
            let run_start = anchor + ANCHOR_LEN;
            let Some(term) = find_from(&row.body, TERMINATOR, run_start) else {
                continue;
            };
            let run = &row.body[run_start..term];
            let Some(decoded) = replay_affected_pair(run, *state) else {
                continue;
            };
            (decoded?, anchor)
        } else {
            let Some(decoded) = unique_unanchored_replay_pair(row, *state) else {
                continue;
            };
            decoded?
        };
        let ReplayAffectedPair {
            geometry_ids,
            edge_ids,
            geometry_extent,
            edge_extent,
            ..
        } = pair;
        let (Ok(geometry_count), Ok(edge_count)) = (
            u32::try_from(geometry_ids.len()),
            u32::try_from(edge_ids.len()),
        ) else {
            continue;
        };
        state[0] = Some(geometry_count);
        state[1] = Some(edge_count);
        result.push(FeatureReplayAffectedIds {
            feature_id: row.feature_id,
            geometry_ids,
            edge_ids,
            geometry_extent,
            edge_extent,
            offset: row.body_offset + source_offset,
        });
    }
    result.as_mut_slice().sort_by_key(|left| left.offset);
    Ok(result)
}

pub(crate) fn agreed_feature_affected_ids(
    records: &[FeatureAffectedIds],
    feature_id: u32,
    kind: AffectedIdKind,
) -> Option<&[u32]> {
    let mut matches = records
        .iter()
        .filter(|record| record.feature_id == feature_id && record.kind == kind);
    let ids = matches.next()?.ids.as_slice();
    matches
        .all(|record| record.ids.as_slice() == ids)
        .then_some(ids)
}

fn surface_merge_replay_suffix(bytes: &[u8]) -> bool {
    if bytes.get(..2) != Some(&[0xe1, 0xe1]) {
        return false;
    }
    let (row_id, after_row_id) = psb::compact_int(bytes, 2);
    if after_row_id == 2 || bytes.get(after_row_id) != Some(&psb::token::COMPOUND_CLOSE) {
        return false;
    }
    if bytes.get(after_row_id + 1) != Some(&psb::token::COMPOUND_CLOSE) {
        return false;
    }
    let selector = after_row_id + 2;
    let (_, after_selector) = psb::compact_int(bytes, selector);
    let (repeated_row_id, after_repeated_id) = psb::compact_int(bytes, after_selector);
    after_selector != selector
        && repeated_row_id == row_id
        && bytes.get(after_repeated_id..) == Some(&[0x00, 0xe1, 0x00, psb::token::COMPOUND_CLOSE])
}

fn positional_surface_merge_affected_ids(
    row: &FeatureRow,
    extents: [Option<u32>; 3],
) -> Option<Result<FeatureSurfaceMergeAffectedIds, CodecError>> {
    const ANCHOR: &[u8] = &[0xf7, 0x80, 0x96];
    const QUILT_SEPARATOR: &[u8] = &[0xf0, 0xf7, 0x80, 0x99];
    let anchor = cadmpeg_core::bytes::find(&row.body, ANCHOR)
        .filter(|&first| cadmpeg_core::bytes::find_from(&row.body, ANCHOR, first + 1).is_none())?;
    let (_, cursor) = match explicit_replay_array(&row.body, anchor + ANCHOR.len())? {
        Ok(decoded) => decoded,
        Err(error) => return Some(Err(error)),
    };
    if row.body.get(cursor..cursor + 2) != Some(&[0x01, psb::token::COMPOUND_CLOSE]) {
        return None;
    }
    let (geometry_count, geometry_extent, cursor) =
        replay_extent(&row.body, cursor + 2, b"geoms_affected", extents[0])?;
    let (geometry_ids, cursor) = match replay_ids(&row.body, geometry_count, cursor)? {
        Ok(decoded) => decoded,
        Err(error) => return Some(Err(error)),
    };
    let (edge_count, edge_extent, cursor) =
        replay_extent(&row.body, cursor, b"edgs_affected", extents[1])?;
    let (edge_ids, cursor) = match replay_ids(&row.body, edge_count, cursor)? {
        Ok(decoded) => decoded,
        Err(error) => return Some(Err(error)),
    };
    if row.body.get(cursor..cursor + QUILT_SEPARATOR.len()) != Some(QUILT_SEPARATOR) {
        return None;
    }
    let (quilt_count, quilt_extent, cursor) = replay_extent(
        &row.body,
        cursor + QUILT_SEPARATOR.len(),
        b"qlts_affected",
        extents[2],
    )?;
    let (quilt_ids, cursor) = match replay_ids(&row.body, quilt_count, cursor)? {
        Ok(decoded) => decoded,
        Err(error) => return Some(Err(error)),
    };
    surface_merge_replay_suffix(row.body.get(cursor..)?).then_some(Ok(
        FeatureSurfaceMergeAffectedIds {
            feature_id: row.feature_id,
            geometry_ids,
            edge_ids,
            quilt_ids,
            geometry_extent,
            edge_extent,
            quilt_extent,
            offset: row.body_offset + anchor,
        },
    ))
}

/// Decode affected geometry, edge, and quilt arrays from class-946 replay rows.
///
/// Positional rows inherit an omitted array extent from the preceding
/// class-946 row in the same `AllFeatur` stream.
pub(crate) fn surface_merge_replay_affected_ids(
    rows: &[FeatureRow],
    named: &[FeatureAffectedIds],
) -> Result<Vec<FeatureSurfaceMergeAffectedIds>, CodecError> {
    let mut result = Vec::new();
    let mut extents = BTreeMap::<usize, [Option<u32>; 3]>::new();
    let mut arrays = BTreeMap::new();
    for record in named {
        let ids = Some(record.ids.as_slice());
        let agreed = arrays
            .entry((record.feature_id, record.kind))
            .or_insert(ids);
        if *agreed != ids {
            *agreed = None;
        }
    }
    for row in rows {
        if row.root_schema_class != Some(SchemaClass::SurfaceMerge) {
            continue;
        }
        let state = match extents.entry(row.stream_offset) {
            std::collections::btree_map::Entry::Vacant(entry) => entry.insert([None; 3]),
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
        };
        let named_arrays = [
            AffectedIdKind::Geometry,
            AffectedIdKind::Edges,
            AffectedIdKind::Quilts,
        ]
        .map(|kind| arrays.get(&(row.feature_id, kind)).copied().flatten());
        if let [Some(geometry), Some(edges), Some(quilts)] = named_arrays {
            let (Ok(geometry_count), Ok(edge_count), Ok(quilt_count)) = (
                u32::try_from(geometry.len()),
                u32::try_from(edges.len()),
                u32::try_from(quilts.len()),
            ) else {
                continue;
            };
            *state = [Some(geometry_count), Some(edge_count), Some(quilt_count)];
            continue;
        }
        let Some(decoded) = positional_surface_merge_affected_ids(row, *state) else {
            continue;
        };
        let record = decoded?;
        let (Ok(geometry_count), Ok(edge_count), Ok(quilt_count)) = (
            u32::try_from(record.geometry_ids.len()),
            u32::try_from(record.edge_ids.len()),
            u32::try_from(record.quilt_ids.len()),
        ) else {
            continue;
        };
        *state = [Some(geometry_count), Some(edge_count), Some(quilt_count)];
        result.push(record);
    }
    result.as_mut_slice().sort_by_key(|left| left.offset);
    Ok(result)
}

/// Decode named `direction` and `direction2` compact integers inside
/// `lo_restore` records.
pub(crate) fn loop_restore_directions(rows: &[FeatureRow]) -> Vec<FeatureLoopRestoreDirection> {
    const FIELDS: &[(&[u8], LoopRestoreDirectionLane)] = &[
        (b"direction", LoopRestoreDirectionLane::Primary),
        (b"direction2", LoopRestoreDirectionLane::Secondary),
    ];
    let mut result = Vec::new();
    for row in rows {
        for &(label, lane) in FIELDS {
            let mut from = 0;
            while let Some(label_offset) = find_from(&row.body, label, from) {
                let label_end = label_offset + label.len();
                if row.body.get(label_end) != Some(&0) {
                    from = label_offset + 1;
                    continue;
                }
                from = label_end + 1;
                if label_offset < 2
                    || row.body[label_offset - 2] != psb::token::NAMED_RECORD
                    || row.body[label_offset - 1] != 1
                    || !contains(&row.body[..label_offset - 2], b"lo_restore\0")
                {
                    continue;
                }
                let (value, after) = psb::compact_int(&row.body, from);
                if after == from {
                    continue;
                }
                result.push(FeatureLoopRestoreDirection {
                    feature_id: row.feature_id,
                    lane,
                    value,
                    offset: row.body_offset + label_offset - 2,
                });
            }
        }
    }
    result.as_mut_slice().sort_by_key(|left| left.offset);
    result
}

/// Earlier type-700 loop named by the first operand of a subtype-759
/// `lo_hist` record in the same feature's loop history.
pub(crate) fn loop_history_prior_loop(
    entry: &FeatureLoopHistoryEntry,
    entries: &[FeatureLoopHistoryEntry],
) -> Option<u32> {
    const PRIOR_LOOP_SUBTYPE: u32 = 759;
    const PRIOR_LOOP_TYPE: u32 = 700;
    if entry.logical_fields[0] != Some(PRIOR_LOOP_SUBTYPE) {
        return None;
    }
    let operand = entry.logical_fields[1]?;
    let mut prior = entries.iter().filter(|candidate| {
        candidate.feature_id == entry.feature_id
            && candidate.ordinal < entry.ordinal
            && candidate.offset < entry.offset
            && candidate.loop_id == operand
    });
    let found = prior.next()?;
    (prior.next().is_none() && found.logical_fields[4] == Some(PRIOR_LOOP_TYPE))
        .then_some(found.loop_id)
}

/// Decode complete ordered `lo_hist` rosters paired with named loop tables.
pub(crate) fn loop_history_entries(
    rows: &[FeatureRow],
    geometry_tables: &[FeatureGeometryTable],
) -> Result<Vec<FeatureLoopHistoryEntry>, CodecError> {
    const LABEL: &[u8] = b"\xe0\x01lo_hist\0";
    const RECORD_WIDTH: u32 = 6;
    let mut result = Vec::new();
    for table in geometry_tables
        .iter()
        .filter(|table| table.kind == FeatureGeometryTableKind::LoopIds)
    {
        let Some(row) = rows.iter().find(|row| {
            row.feature_id == table.feature_id
                && table.offset >= row.body_offset
                && row
                    .body_offset
                    .checked_add(row.body.len())
                    .is_some_and(|end| table.offset < end)
        }) else {
            continue;
        };
        let table_offset = table.offset - row.body_offset;
        let Some(label_offset) = find_from(&row.body, LABEL, table_offset) else {
            continue;
        };
        let label_stream_offset = row.body_offset + label_offset;
        if geometry_tables.iter().any(|other| {
            other.kind == FeatureGeometryTableKind::LoopIds
                && other.feature_id == table.feature_id
                && other.offset > table.offset
                && other.offset < label_stream_offset
        }) {
            continue;
        }
        let array_offset = label_offset + LABEL.len();
        if row.body.get(array_offset) != Some(&psb::token::ARRAY_OPEN) {
            continue;
        }
        let (width, roster_offset) = psb::compact_int(&row.body, array_offset + 1);
        if width != RECORD_WIDTH || roster_offset == array_offset + 1 {
            continue;
        }
        let Ok(count) = usize::try_from(table.count) else {
            continue;
        };
        let Some(decoded) = loop_history_roster(&row.body, roster_offset, count) else {
            continue;
        };
        let entries = decoded?;
        result.extend((0..table.count).zip(entries).map(|(ordinal, entry)| {
            FeatureLoopHistoryEntry {
                feature_id: row.feature_id,
                ordinal,
                loop_id: entry.loop_id,
                field_bytes: entry.field_bytes,
                logical_fields: entry.logical_fields,
                boundary: entry.boundary,
                offset: row.body_offset + entry.offset,
                end_offset: row.body_offset + entry.end_offset,
            }
        }));
    }
    result.as_mut_slice().sort_by_key(|left| left.offset);
    Ok(result)
}

fn loop_history_roster(
    body: &[u8],
    mut cursor: usize,
    count: usize,
) -> Option<Result<Vec<ParsedLoopHistoryEntry>, CodecError>> {
    (count > 0 && count <= body.len().checked_sub(cursor)? / 2).then_some(())?;
    let mut entries = Vec::new();
    for index in 0..count {
        let offset = cursor;
        let (loop_id, after_id) = psb::reference_id(body, cursor).ok()?;
        cursor = after_id;
        let mut field_bytes = Vec::new();
        let mut logical_fields = [None; 5];
        let mut slot = 0;
        while slot < logical_fields.len() {
            let start = cursor;
            match body.get(cursor).copied()? {
                0xe5 if (1..=2).contains(&slot) => {
                    logical_fields[slot] = Some(0);
                    logical_fields[slot + 1] = Some(0);
                    slot += 2;
                    cursor += 1;
                }
                0xe4 if (1..=3).contains(&slot) => {
                    logical_fields[slot] = Some(1);
                    slot += 1;
                    cursor += 1;
                }
                0xf6 if (1..=3).contains(&slot) => {
                    slot += 1;
                    cursor += 1;
                }
                0x00..=0xbf => {
                    let (value, after) = psb::reference_id(body, cursor).ok()?;
                    logical_fields[slot] = Some(value);
                    slot += 1;
                    cursor = after;
                }
                _ => return None,
            }
            field_bytes.push(body.get(start..cursor)?.to_vec());
        }
        let boundary = if body.get(cursor) == Some(&0xe3) {
            cursor += 1;
            FeatureLoopHistoryBoundary::CompoundClose
        } else if body
            .get(cursor)
            .is_some_and(|byte| matches!(byte, 0xf1 | 0xf2))
        {
            let marker = body[cursor];
            (body.get(cursor + 1) == Some(&psb::token::ENTITY_REF)).then_some(())?;
            let (reference, after_reference) = psb::reference_id(body, cursor + 2).ok()?;
            if body.get(after_reference) == Some(&0xe3) {
                cursor = after_reference + 1;
                if marker == 0xf1 {
                    FeatureLoopHistoryBoundary::ReferenceContinue(reference)
                } else {
                    FeatureLoopHistoryBoundary::ReferenceFinal(reference)
                }
            } else {
                (marker == 0xf2 && index + 1 == count && array_header_at(body, after_reference))
                    .then_some(())?;
                cursor = after_reference;
                FeatureLoopHistoryBoundary::TableSeparator(reference)
            }
        } else {
            (index + 1 == count).then_some(())?;
            matches!(
                psb::token_at(body, cursor).map(|token| token.kind),
                Some(psb::TokenKind::NamedRecord)
            )
            .then_some(())?;
            FeatureLoopHistoryBoundary::NamedRecord
        };
        entries.push(ParsedLoopHistoryEntry {
            loop_id,
            field_bytes,
            logical_fields,
            boundary,
            offset,
            end_offset: cursor,
        });
    }
    Some(Ok(entries))
}

/// Whether a complete `f8 <count> f7 <class> fb` array header starts at `cursor`.
fn array_header_at(body: &[u8], cursor: usize) -> bool {
    if body.get(cursor) != Some(&psb::token::ARRAY_OPEN) {
        return false;
    }
    let Some((_, after_count)) = psb::complete_compact_int(body, cursor + 1) else {
        return false;
    };
    if body.get(after_count) != Some(&psb::token::ENTITY_REF) {
        return false;
    }
    psb::reference_id(body, after_count + 1)
        .is_ok_and(|(_, after_class)| body.get(after_class) == Some(&psb::token::ARRAY_CLOSE))
}

struct ParsedLoopHistoryEntry {
    pub(super) loop_id: u32,
    field_bytes: Vec<Vec<u8>>,
    logical_fields: [Option<u32>; 5],
    pub(super) boundary: FeatureLoopHistoryBoundary,
    pub(super) offset: usize,
    pub(super) end_offset: usize,
}

/// The single angular dimension that a `FROM_NONE | TO_ANGLE` rotational
/// section-sweep row selects, in degrees, with the offset of its mode.
fn to_angle_degrees(row: &FeatureRow, dimensions: &[ModelDimension]) -> Option<(f64, usize)> {
    const PARAMETER_CHOICE_PREFIX: &[u8] = &[0x83, 0xdf, 0xf6, 0xe3];
    const INACTIVE_BLEND_AND_DEPTH: &[u8] = &[0x00, 0x00];
    const TO_ANGLE_MODE: &[u8] = &[0xea, 0x44, 0x00, 0x00];
    if !matches!(
        row.root_schema_class,
        Some(SchemaClass::Cut | SchemaClass::Protrusion)
    ) || row.feature_form() != Some(2)
    {
        return None;
    }
    let schema_end = row.schema_prefix_end()?;
    let choice_start = find_in(
        &row.body,
        PARAMETER_CHOICE_PREFIX,
        schema_end.checked_add(1)?,
        row.body.len().min(64),
    )?
    .checked_add(PARAMETER_CHOICE_PREFIX.len())?;
    let angle_start = choice_start.checked_add(INACTIVE_BLEND_AND_DEPTH.len())?;
    let angle_end = angle_start.checked_add(TO_ANGLE_MODE.len())?;
    if row.body.get(choice_start..angle_start) != Some(INACTIVE_BLEND_AND_DEPTH)
        || row.body.get(angle_start..angle_end) != Some(TO_ANGLE_MODE)
    {
        return None;
    }
    let mut angles = dimensions.iter().filter(|dimension| {
        dimension.feature_id == Some(row.feature_id) && dimension.dim_type == ANGULAR_DIMENSION_TYPE
    });
    let (Some(angle), None) = (angles.next(), angles.next()) else {
        return None;
    };
    Some((angle.value?, row.body_offset.checked_add(angle_start)?))
}

const FULL_TURN_DEGREES: f64 = 360.0;

/// Decode full-turn rotational termination from section-sweep feature rows.
///
/// The positional `param_choice_ptr` body must select `FROM_NONE | TO_ANGLE`,
/// and the model must store exactly one angular dimension for the feature,
/// with value 360 degrees.
pub(crate) fn revolution_extents(
    rows: &[FeatureRow],
    dimensions: &[ModelDimension],
) -> Vec<FeatureRevolutionExtent> {
    let mut result = Vec::new();
    for row in rows {
        let Some((degrees, offset)) = to_angle_degrees(row, dimensions) else {
            continue;
        };
        if degrees != FULL_TURN_DEGREES {
            continue;
        }
        result.push(FeatureRevolutionExtent {
            feature_id: row.feature_id,
            offset,
        });
    }
    result.as_mut_slice().sort_by_key(|left| left.offset);
    result
}

/// The one-sided angle of a feature below a full turn, in degrees. Every row
/// of the feature must select the same angle. The sense is not part of it.
pub(crate) fn partial_revolution_degrees(
    rows: &[FeatureRow],
    dimensions: &[ModelDimension],
    feature_id: u32,
) -> Option<f64> {
    let mut angles = rows
        .iter()
        .filter(|row| row.feature_id == feature_id)
        .map(|row| to_angle_degrees(row, dimensions).map(|(degrees, _)| degrees));
    let first = angles.next()??;
    (first > 0.0 && first < FULL_TURN_DEGREES && angles.all(|angle| angle == Some(first)))
        .then_some(first)
}

#[cfg(test)]
mod tests;
