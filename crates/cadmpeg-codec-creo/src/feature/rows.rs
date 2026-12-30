// SPDX-License-Identifier: Apache-2.0
//! `AllFeatur` feature rows and their procedural projections.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::bytes::{contains, find_from, find_in};
use cadmpeg_core::decode::bounded_len;
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::FiniteReal;

use crate::psb;
use crate::scalar;

use super::dimensions::{ModelDimension, ANGULAR_DIMENSION_TYPE};
use super::helpers::decode_exact_scalars;
use super::operations::FeatureRecipe;
use super::schema::SchemaClass;

pub(crate) mod linear;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureRow {
    pub(crate) feature_id: u32,
    pub(crate) root_schema_class: Option<SchemaClass>,
    pub(crate) stream_offset: usize,
    pub(crate) body: FeatureRowBody,
    pub(crate) body_offset: usize,
    pub(crate) offset: usize,
}

impl FeatureRow {
    fn schema_prefix_end(&self) -> Option<usize> {
        (0..self.body.len().min(20)).find_map(|offset| {
            let after_marker = offset.checked_add(2)?;
            if self.body.get(offset..after_marker) != Some(&[0xe3, 0xf6]) {
                return None;
            }
            let (schema_class, after) = psb::compact_int(&self.body, after_marker)?;
            (Some(SchemaClass::from(schema_class)) == self.root_schema_class
                && self.body.get(after) == Some(&0xe1))
            .then_some(())?;
            after.checked_add(1)
        })
    }

    pub(crate) fn feature_form(&self) -> Option<u32> {
        psb::compact_int(&self.body, self.schema_prefix_end()?).map(|(form, _)| form)
    }

    pub(crate) fn hole_through_all(&self) -> bool {
        if self.root_schema_class != Some(SchemaClass::Hole) || self.feature_form() != Some(1) {
            return false;
        }
        let Some(start) = self.schema_prefix_end().and_then(|end| end.checked_add(1)) else {
            return false;
        };
        let prefix = [0x83, 0xdf, 0xf6, 0xe3];
        let end = self.body.len().min(64);
        let Some(at) = find_in(&self.body, &prefix, start, end) else {
            return false;
        };
        let Some(after) = at.checked_add(prefix.len()) else {
            return false;
        };
        find_in(&self.body, &prefix, after, end).is_none()
            && self
                .body
                .get(after..)
                .is_some_and(|choices| choices.starts_with(&[0x00, 0xd0, 0x10, 0x00, 0x00]))
    }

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
    pub(crate) fn header(&self) -> [u8; 2] {
        [self.0[0], self.0[1]]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FeatureRoundReplayScalar {
    pub(crate) feature_id: u32,
    pub(crate) value: FiniteReal,
    pub(super) offset: usize,
    pub(super) record_offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureChoice {
    pub(crate) feature_id: u32,
    pub(crate) label: String,
    pub(crate) type_byte: Option<u8>,
    pub(crate) payload: Vec<u8>,
    pub(crate) payload_offset: usize,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FeatureFieldValue {
    Empty,
    CompactInt(u32),
    /// An `f8` count followed by exactly that many compact integers.
    CompactIntArray(Vec<u32>),
    /// One canonical `f7` entity reference, optionally followed by `fb`.
    EntityReference {
        entity_id: u32,
        /// Whether an `fb` terminator follows the identifier.
        terminated: bool,
    },
    ScalarArray {
        dimensions: u32,
        count: u32,
        body: Vec<u8>,
        decoded_values: Option<Vec<f64>>,
    },
    Raw(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeatureChoiceField {
    pub(crate) feature_id: u32,
    pub(crate) choice_label: String,
    pub(crate) name: String,
    pub(crate) type_byte: u8,
    pub(crate) value: FeatureFieldValue,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FeatureGeometryTableKind {
    EdgeIds,
    LoopIds,
    Boundaries,
    UsedBodies,
    GeometryLists,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureGeometryTable {
    pub(crate) feature_id: u32,
    pub(crate) kind: FeatureGeometryTableKind,
    pub(crate) count: u32,
    pub(crate) entity_class: u32,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum AffectedIdKind {
    Geometry,
    Edges,
    StrongParents,
    Parents,
    Contours,
    Quilts,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureAffectedIds {
    pub(crate) feature_id: u32,
    pub(crate) kind: AffectedIdKind,
    pub(crate) ids: Vec<u32>,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReplayExtentSource {
    Explicit,
    /// The position omits `f8` and reuses the preceding extent in this schema
    /// stream.
    Inherited,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureReplayAffectedIds {
    pub(crate) feature_id: u32,
    pub(crate) geometry_ids: Vec<u32>,
    pub(crate) edge_ids: Vec<u32>,
    pub(crate) geometry_extent: ReplayExtentSource,
    pub(crate) edge_extent: ReplayExtentSource,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureSurfaceMergeAffectedIds {
    pub(crate) feature_id: u32,
    pub(crate) geometry_ids: Vec<u32>,
    pub(crate) edge_ids: Vec<u32>,
    pub(crate) quilt_ids: Vec<u32>,
    pub(crate) geometry_extent: ReplayExtentSource,
    pub(crate) edge_extent: ReplayExtentSource,
    pub(crate) quilt_extent: ReplayExtentSource,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoopRestoreDirectionLane {
    Primary,
    Secondary,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureLoopRestoreDirection {
    pub(crate) feature_id: u32,
    pub(crate) lane: LoopRestoreDirectionLane,
    pub(crate) value: u32,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureLoopHistoryEntry {
    pub(crate) feature_id: u32,
    pub(crate) ordinal: u32,
    pub(crate) loop_id: u32,
    pub(super) field_bytes: Vec<Vec<u8>>,
    pub(crate) logical_fields: [Option<u32>; 5],
    pub(crate) boundary: FeatureLoopHistoryBoundary,
    pub(crate) offset: usize,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FeatureLoopHistoryBoundary {
    /// Bare `e3` terminator.
    CompoundClose,
    ReferenceContinue(u32),
    ReferenceFinal(u32),
    TableSeparator(u32),
    NamedRecord,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureRevolutionExtent {
    pub(crate) feature_id: u32,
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

/// The feature identifier and schema class of a row head at `offset` that no
/// list of features needs to confirm: nothing but the attribute bytes stands
/// between a nonzero identifier and its schema marker, and the schema class is
/// one that rows use.
fn row_head(payload: &[u8], offset: usize) -> Option<(u32, SchemaClass)> {
    const LOWEST_ROW_CLASS: u32 = 911;
    let (id, body_start) = psb::wide_reference_id(payload, offset)?;
    let body = payload.get(body_start..)?;
    let marker = body
        .iter()
        .take(16)
        .position(|&byte| byte == psb::token::COMPOUND_CLOSE)
        .filter(|&length| length >= 2)?;
    (id != 0 && body.get(marker.checked_add(1)?) == Some(&0xf6)).then_some(())?;
    let (class, after) = psb::compact_int(body, marker.checked_add(2)?)?;
    (class >= LOWEST_ROW_CLASS && body.get(after) == Some(&0xe1))
        .then_some((id, SchemaClass::from(class)))
}

/// The offsets where a row can start: the stream start, the end of the section
/// header line, and every byte after a compound close.
fn row_boundaries(payload: &[u8]) -> impl Iterator<Item = usize> + '_ {
    let header_end = payload
        .first()
        .filter(|&&byte| byte == b'#')
        .and_then(|_| payload.iter().position(|&byte| byte == b'\n'))
        .and_then(|newline| newline.checked_add(1));
    (0..payload.len()).filter(move |&offset| {
        offset == 0
            || header_end == Some(offset)
            || offset.checked_sub(1).and_then(|prev| payload.get(prev))
                == Some(&psb::token::COMPOUND_CLOSE)
    })
}

/// The offset and feature identifier of every row head.
fn row_heads(payload: &[u8]) -> impl Iterator<Item = (usize, u32)> + '_ {
    row_boundaries(payload)
        .filter_map(|offset| row_head(payload, offset).map(|(id, _)| (offset, id)))
}

/// Decode every row that has a row head, whether or not a list names its
/// feature. Each row ends at the next row head.
pub(crate) fn section_owner_rows(payload: &[u8], stream_offset: usize) -> Vec<FeatureRow> {
    let heads: Vec<_> = row_heads(payload).collect();
    let ends = heads
        .iter()
        .skip(1)
        .map(|&(next, _)| next)
        .chain([payload.len()]);
    let spans = heads
        .iter()
        .zip(ends)
        .map(|(&(start, id), end)| (start, end, id))
        .collect();
    rows_in_spans(payload, spans, stream_offset)
}

/// The rows of the features in `feature_ids`. A row ends at the next row head,
/// also when that head belongs to a feature outside `feature_ids`.
pub(super) fn row_spans(payload: &[u8], feature_ids: &BTreeSet<u32>) -> Vec<(usize, usize, u32)> {
    split_row_spans(payload, feature_ids).0
}

type RowSpans = Vec<(usize, usize, u32)>;

/// The rows of the features in `feature_ids`, and the rows of all others.
fn split_row_spans(payload: &[u8], feature_ids: &BTreeSet<u32>) -> (RowSpans, RowSpans) {
    let other_starts: BTreeMap<_, _> = row_heads(payload)
        .filter(|(_, id)| !feature_ids.contains(id))
        .collect();
    let mut starts = Vec::new();
    for offset in row_boundaries(payload) {
        let Some((id, after)) = psb::wide_reference_id(payload, offset) else {
            continue;
        };
        let Some(prefix_end) = after.checked_add(16) else {
            continue;
        };
        let prefix_end = prefix_end.min(payload.len());
        if feature_ids.contains(&id)
            && after
                .checked_add(2)
                .and_then(|end| payload.get(after..end))
                .is_some()
        {
            let schema_class = row_root_schema_class(payload, offset, prefix_end)
                .or_else(|| {
                    row_root_schema_class(payload, offset, payload.len())
                        .filter(|schema| *schema == SchemaClass::Hole)
                })
                .or_else(|| row_head(payload, offset).map(|(_, class)| class));
            if let Some(schema_class) = schema_class {
                starts.push((offset, id, schema_class == SchemaClass::Hole));
            }
        }
    }
    starts.sort_unstable_by(Ord::cmp);
    let next_other = |start: usize| {
        start
            .checked_add(1)
            .and_then(|from| other_starts.range(from..).next())
            .map_or(payload.len(), |(&next, _)| next)
    };
    let mut seen_ids = BTreeSet::new();
    let mut seen_schema_classes = BTreeSet::new();
    let mut retained_spans = Vec::new();
    for (index, &(start, id, hole)) in starts.iter().enumerate() {
        let candidate_end = index
            .checked_add(1)
            .and_then(|next| starts.get(next))
            .map_or(payload.len(), |&(next, _, _)| next)
            .min(next_other(start));
        let schema_class = row_root_schema_class(payload, start, candidate_end);
        if hole && schema_class != Some(SchemaClass::Hole) {
            continue;
        }
        let first_for_id = seen_ids.insert(id);
        let has_new_schema_class =
            schema_class.is_some_and(|schema_class| seen_schema_classes.insert((id, schema_class)));
        if first_for_id || has_new_schema_class {
            retained_spans.push((start, candidate_end, id));
        }
    }
    let other_spans = other_starts
        .iter()
        .map(|(&start, &id)| {
            let next_listed = starts.partition_point(|&(next, _, _)| next <= start);
            let end = starts
                .get(next_listed)
                .map_or(payload.len(), |&(next, _, _)| next)
                .min(next_other(start));
            (start, end, id)
        })
        .collect();
    (retained_spans, other_spans)
}

fn row_root_schema_class(payload: &[u8], start: usize, end: usize) -> Option<SchemaClass> {
    let (_, body_start) = psb::wide_reference_id(payload, start)?;
    let body = payload.get(body_start..end)?;
    body[..body.len().min(16)]
        .windows(2)
        .enumerate()
        .filter(|(relative, window)| *relative >= 2 && *window == [0xe3, 0xf6])
        .find_map(|(relative, _)| {
            let value_offset = body_start.checked_add(relative)?.checked_add(2)?;
            let (value, after) = psb::compact_int(payload, value_offset)?;
            (after < end && payload.get(after) == Some(&0xe1)).then_some(SchemaClass::from(value))
        })
}

pub(crate) fn rows(
    payload: &[u8],
    feature_ids: &BTreeSet<u32>,
    stream_offset: usize,
) -> Vec<FeatureRow> {
    rows_in_spans(payload, row_spans(payload, feature_ids), stream_offset)
}

/// Decode the rows of the features outside `feature_ids`. They state no model
/// feature. Their bytes can hold saved sections.
pub(crate) fn unlisted_rows(
    payload: &[u8],
    feature_ids: &BTreeSet<u32>,
    stream_offset: usize,
) -> Vec<FeatureRow> {
    let (_, spans) = split_row_spans(payload, feature_ids);
    rows_in_spans(payload, spans, stream_offset)
}

fn rows_in_spans(payload: &[u8], spans: RowSpans, stream_offset: usize) -> Vec<FeatureRow> {
    let mut decoded = Vec::new();
    for (start, end, feature_id) in spans {
        let Some((_, body_start)) = psb::wide_reference_id(payload, start) else {
            continue;
        };
        let Some(body) = payload.get(body_start..end).filter(|body| body.len() >= 2) else {
            continue;
        };
        let Some(body_offset) = stream_offset.checked_add(body_start) else {
            continue;
        };
        let Some(offset) = stream_offset.checked_add(start) else {
            continue;
        };
        decoded.push(FeatureRow {
            feature_id,
            root_schema_class: row_root_schema_class(payload, start, end)
                .or_else(|| row_head(payload, start).map(|(_, class)| class)),
            stream_offset,
            body: FeatureRowBody(body.to_vec()),
            body_offset,
            offset,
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
            let Some(record_search_start) = record_start.checked_add(1) else {
                continue;
            };
            let Some(record_end) = find_in(
                &row.body,
                MISC_CHOICE_ANCHOR,
                record_search_start,
                row.body.len(),
            ) else {
                continue;
            };
            let Some(separator_search_start) = record_start.checked_add(CR_FLAGS_ANCHOR.len())
            else {
                continue;
            };
            let Some(separator) =
                find_in(&row.body, &[0x01, 0xf6], separator_search_start, record_end)
                    .and_then(|offset| offset.checked_add(2))
            else {
                continue;
            };
            let Some(scalar_offset) = round_replay_short_scalar(&row.body, separator, record_end)
            else {
                continue;
            };
            let Some((value, scalar_end)) = scalar::decode(&row.body, scalar_offset) else {
                continue;
            };
            if scalar_offset.checked_add(3) != Some(scalar_end) {
                continue;
            }
            let Some(value) = FiniteReal::new(value) else {
                continue;
            };
            let Some(offset) = row.body_offset.checked_add(scalar_offset) else {
                continue;
            };
            let Some(record_offset) = row.body_offset.checked_add(record_start) else {
                continue;
            };
            result.push(FeatureRoundReplayScalar {
                feature_id: row.feature_id,
                value,
                offset,
                record_offset,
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
                offset.checked_add(3) == Some(scalar_end) && scalar_end <= end && value.is_finite()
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
        0x19..=0x4a if scalar::grouped_ieee_width(head).is_some() => {
            offset.checked_add(scalar::grouped_ieee_width(head)?)?
        }
        0x4f | 0x90 | 0xd5 | 0xd7 => offset.checked_add(7)?,
        0x18 => scalar::cache_index(body, offset.checked_add(1)?)?.1,
        _ => scalar::decode(body, offset)
            .map(|(_, scalar_end)| scalar_end)
            .or_else(|| {
                psb::token_at(body, offset).and_then(|token| offset.checked_add(token.length))
            })?,
    };
    (next > offset && next <= end).then_some(next)
}

pub(crate) fn choices(rows: &[FeatureRow]) -> Result<Vec<FeatureChoice>, CodecError> {
    let mut result = Vec::new();
    for row in rows {
        let mut hits = Vec::new();
        for &label in CHOICE_LABELS {
            let mut from = 0_usize;
            while let Some(label_offset) = find_from(&row.body, label, from) {
                let Some(label_end) = label_offset.checked_add(label.len()) else {
                    break;
                };
                if row.body.get(label_end) != Some(&0) {
                    let Some(next) = label_offset.checked_add(1) else {
                        break;
                    };
                    from = next;
                    continue;
                }
                let (header_offset, type_byte) =
                    match (label_offset.checked_sub(2), label_offset.checked_sub(1)) {
                        (Some(header_offset), Some(type_offset))
                            if row.body.get(header_offset) == Some(&psb::token::NAMED_RECORD) =>
                        {
                            (header_offset, row.body.get(type_offset).copied())
                        }
                        _ => (label_offset, None),
                    };
                hits.push((header_offset, label_offset, label, type_byte));
                let Some(next) = label_end.checked_add(1) else {
                    break;
                };
                from = next;
            }
        }
        hits.as_mut_slice().sort_by_key(|left| left.0);
        for (index, &(header, label_at, label, type_byte)) in hits.iter().enumerate() {
            let value = label_at
                .checked_add(label.len())
                .and_then(|end| end.checked_add(1))
                .ok_or_else(|| CodecError::malformed("creo choice value offset overflow"))?;
            let end = index
                .checked_add(1)
                .and_then(|next| hits.get(next))
                .map_or_else(
                    || {
                        let post_choice = b"assoc_type\0";
                        let tail = row.body.get(value..).unwrap_or_default();
                        cadmpeg_core::bytes::find_iter(tail, post_choice)
                            .find_map(|relative| {
                                let at = value.checked_add(relative)?.checked_sub(2)?;
                                (row.body.get(at) == Some(&psb::token::NAMED_RECORD)).then_some(at)
                            })
                            .unwrap_or(row.body.len())
                    },
                    |hit| hit.0,
                );
            let label = std::str::from_utf8(label)
                .map_err(|_| CodecError::malformed("creo static choice label"))?;
            let label = label.to_owned();
            let payload = row
                .body
                .get(value..end)
                .ok_or_else(|| CodecError::malformed("creo choice payload out of bounds"))?
                .to_vec();
            let payload_offset = row
                .body_offset
                .checked_add(value)
                .ok_or_else(|| CodecError::malformed("creo choice payload offset overflow"))?;
            let offset = row
                .body_offset
                .checked_add(header)
                .ok_or_else(|| CodecError::malformed("creo choice offset overflow"))?;
            result.push(FeatureChoice {
                feature_id: row.feature_id,
                label,
                type_byte,
                payload,
                payload_offset,
                offset,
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
        let Some((header, remaining)) =
            scalar::dimensioned_scalar_header(payload).and_then(|header| {
                scalar::admitted_scalar_body(payload, header.values_start, header.slot_count)
                    .map(|remaining| (header, remaining))
            })
        else {
            return FeatureFieldValue::Raw(payload.to_vec());
        };
        let cache = scalar::ScalarCache::from_section(payload);
        let decoded_values = decode_exact_scalars(remaining, header.slot_count, &cache);
        return FeatureFieldValue::ScalarArray {
            dimensions: header.dimensions,
            count: header.count,
            body: remaining.to_vec(),
            decoded_values,
        };
    }
    if payload[0] == psb::token::ENTITY_REF {
        if let Ok((entity_id, end)) = psb::reference_id(payload, 1) {
            let terminated = end.checked_add(1) == Some(payload.len())
                && payload.get(end) == Some(&psb::token::ARRAY_CLOSE);
            if end == payload.len() || terminated {
                return FeatureFieldValue::EntityReference {
                    entity_id,
                    terminated,
                };
            }
        }
    }
    if let Some((values, end)) = counted_ids(payload, 0) {
        if matches!(payload[end..], [] | [psb::token::ARRAY_CLOSE]) {
            return FeatureFieldValue::CompactIntArray(values);
        }
    }
    match psb::compact_int(payload, 0) {
        Some((value, end)) if end == payload.len() => FeatureFieldValue::CompactInt(value),
        _ => FeatureFieldValue::Raw(payload.to_vec()),
    }
}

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
            let Some(name_start) = offset.checked_add(2) else {
                continue;
            };
            let Some(nul) = choice
                .payload
                .get(name_start..)
                .and_then(|tail| tail.iter().position(|&byte| byte == 0))
                .and_then(|relative| name_start.checked_add(relative))
            else {
                continue;
            };
            if choice
                .payload
                .get(name_start..nul)
                .is_some_and(|name| name.iter().all(u8::is_ascii_graphic))
            {
                let Some(value_start) = nul.checked_add(1) else {
                    continue;
                };
                headers.push((offset, value_start));
            }
        }
        for (index, &(header, value_start)) in headers.iter().enumerate() {
            let end = index
                .checked_add(1)
                .and_then(|next| headers.get(next))
                .map_or(choice.payload.len(), |hit| hit.0);
            if value_start > end {
                continue;
            }
            let type_offset = header
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("creo choice field type offset overflow"))?;
            let name_start = header
                .checked_add(2)
                .ok_or_else(|| CodecError::malformed("creo choice field name offset overflow"))?;
            let name_end = value_start
                .checked_sub(1)
                .ok_or_else(|| CodecError::malformed("creo choice field name end overflow"))?;
            let name_bytes = choice
                .payload
                .get(name_start..name_end)
                .ok_or_else(|| CodecError::malformed("creo choice field name out of bounds"))?;
            let name = std::str::from_utf8(name_bytes)
                .map_err(|_| CodecError::malformed("creo ASCII choice field name"))?;
            let label = choice.label.clone();
            let name = name.to_owned();
            let value = field_value(&choice.payload[value_start..end]);
            let type_byte = choice
                .payload
                .get(type_offset)
                .copied()
                .ok_or_else(|| CodecError::malformed("creo choice field type out of bounds"))?;
            let offset = choice
                .payload_offset
                .checked_add(header)
                .ok_or_else(|| CodecError::malformed("creo choice field offset overflow"))?;
            fields.push(FeatureChoiceField {
                feature_id: choice.feature_id,
                choice_label: label,
                name,
                type_byte,
                value,
                offset,
            });
        }
    }
    fields.as_mut_slice().sort_by_key(|left| left.offset);
    Ok(fields)
}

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
            let mut from = 0_usize;
            while let Some(offset) = find_from(&row.body, label, from) {
                let Some(label_end) = offset.checked_add(label.len()) else {
                    break;
                };
                if row.body.get(label_end) != Some(&0) {
                    let Some(next) = offset.checked_add(1) else {
                        break;
                    };
                    from = next;
                    continue;
                }
                let Some(next) = label_end.checked_add(1) else {
                    break;
                };
                from = next;
                let Some(decoded) = geometry_table_at(&row.body, from, kind.clone()) else {
                    continue;
                };
                let (count, entity_class, decoded_kind) = decoded?;
                let table_offset = row
                    .body_offset
                    .checked_add(offset)
                    .ok_or_else(|| CodecError::malformed("creo geometry table offset overflow"))?;
                tables.push(FeatureGeometryTable {
                    feature_id: row.feature_id,
                    kind: decoded_kind,
                    count,
                    entity_class,
                    offset: table_offset,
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
            let table_offset = row
                .body_offset
                .checked_add(cursor)
                .ok_or_else(|| CodecError::malformed("creo geometry table offset overflow"))?;
            tables.push(FeatureGeometryTable {
                feature_id: row.feature_id,
                kind: FeatureGeometryTableKind::DatumIds(Some(entry_ids)),
                count,
                entity_class,
                offset: table_offset,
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
    let (count, Some((stored_class, _)), mut cursor) =
        psb::array_count_and_entity_ref(body, cursor)?
    else {
        return None;
    };
    (stored_class == entity_class).then_some(())?;
    if body.get(cursor) == Some(&psb::token::ARRAY_CLOSE) {
        cursor = cursor.checked_add(1)?;
    }
    if body.get(cursor) == Some(&0xe2) {
        cursor = cursor.checked_add(1)?;
    }

    bounded_len(u64::from(count), 1, body.len().checked_sub(cursor)?)?;
    let entry_class = entity_class.checked_add(1)?;
    let mut entry_ids = Vec::new();
    for index in 0..count {
        if index == 0 {
            let (stored_entry_class, after_class) = psb::entity_ref(body, cursor)?;
            (stored_entry_class == entry_class).then_some(())?;
            cursor = after_class;
        } else {
            (body
                .get(cursor)
                .is_some_and(|byte| matches!(byte, 0xf1 | 0xf2)))
            .then_some(())?;
            let (continuation_class, after_class) = psb::entity_ref(body, cursor.checked_add(1)?)?;
            (continuation_class == entity_class && body.get(after_class) == Some(&0xe2))
                .then_some(())?;
            cursor = after_class.checked_add(1)?;
        }
        let (entry_id, after_id) = psb::wide_reference_id(body, cursor)?;
        entry_ids.push(entry_id);
        cursor = after_datum_dimension(body, after_id)?;
    }
    Some(Ok((count, entry_ids)))
}

/// The offset after the dimension identifier of a datum entry; `f6` is null.
fn after_datum_dimension(body: &[u8], cursor: usize) -> Option<usize> {
    if body.get(cursor) == Some(&0xf6) {
        cursor.checked_add(1)
    } else {
        psb::reference_id(body, cursor).ok().map(|(_, next)| next)
    }
}

/// The datum identifiers of a named `dtm_id_tab`. The first entry has names.
/// Each later entry has names or the form of a positional table.
fn named_datum_entries(
    body: &[u8],
    mut cursor: usize,
    count: u32,
    entity_class: u32,
) -> Option<Vec<u32>> {
    const DATUM: &[u8] = b"\xe0\x01dtm_id\0";
    const DIMENSION: &[u8] = b"\xe0\x01dim_id\0";
    let mut entries = Vec::new();
    for index in 0..count {
        let rest = body.get(cursor..)?;
        if rest.starts_with(DATUM) {
            let (entry, next) = psb::wide_reference_id(body, cursor.checked_add(DATUM.len())?)?;
            entries.push(entry);
            cursor = next;
            if body.get(cursor..)?.starts_with(DIMENSION) {
                cursor = after_datum_dimension(body, cursor.checked_add(DIMENSION.len())?)?;
            }
        } else {
            (index > 0
                && matches!(rest.first(), Some(0xf1 | 0xf2))
                && rest.get(1) == Some(&psb::token::ENTITY_REF))
            .then_some(())?;
            let (class, after_class) = psb::reference_id(body, cursor.checked_add(2)?).ok()?;
            (class == entity_class && body.get(after_class) == Some(&0xe2)).then_some(())?;
            let (entry, next) = psb::wide_reference_id(body, after_class.checked_add(1)?)?;
            entries.push(entry);
            cursor = after_datum_dimension(body, next)?;
        }
    }
    Some(entries)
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
        cursor = cursor.checked_add(1)?;
    }
    if body.get(cursor) != Some(&psb::token::ARRAY_OPEN) {
        return None;
    }
    let (count, after_count) = psb::compact_int(body, cursor.checked_add(1)?)?;
    let (entity_class, mut after_class) = psb::entity_ref(body, after_count)?;
    if body.get(after_class) == Some(&0xfb) {
        after_class = after_class.checked_add(1)?;
    }
    if body.get(after_class) == Some(&0xe2) {
        after_class = after_class.checked_add(1)?;
    }
    if let FeatureGeometryTableKind::DatumIds(ids) = &mut kind {
        *ids = named_datum_entries(body, after_class, count, entity_class);
    }
    Some(Ok((count, entity_class, kind)))
}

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
            let mut from = 0_usize;
            while let Some(label_offset) = find_from(&row.body, label, from) {
                let Some(label_end) = label_offset.checked_add(label.len()) else {
                    break;
                };
                if row.body.get(label_end) != Some(&0) {
                    let Some(next) = label_offset.checked_add(1) else {
                        break;
                    };
                    from = next;
                    continue;
                }
                let Some(next) = label_end.checked_add(1) else {
                    break;
                };
                from = next;
                let Some(header_offset) = label_offset.checked_sub(2) else {
                    continue;
                };
                if row.body.get(header_offset) != Some(&psb::token::NAMED_RECORD)
                    || row.body.get(from) != Some(&psb::token::ARRAY_OPEN)
                {
                    continue;
                }
                if let Some((ids, _)) = counted_ids(&row.body, from) {
                    let Some(offset) = row.body_offset.checked_add(header_offset) else {
                        continue;
                    };
                    result.push(FeatureAffectedIds {
                        feature_id: row.feature_id,
                        kind,
                        ids,
                        offset,
                    });
                }
            }
        }
    }
    let mut datums = BTreeMap::<u32, Option<u32>>::new();
    let mut generated = BTreeMap::<u32, Option<u32>>::new();
    for table in entity_tables {
        if let [entry] = table.entries.as_slice() {
            if table.table_class_id == 64 && entry.class_id() == 0 {
                cadmpeg_core::decode::insert_unique(
                    &mut generated,
                    table.feature_id,
                    entry.entity_id,
                );
            }
        }
        if let Some(datum) = table.single_generated_datum() {
            cadmpeg_core::decode::insert_unique(&mut datums, table.feature_id, datum);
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
                    (row.body.get(offset) == Some(&psb::token::COMPOUND_CLOSE)).then_some(())?;
                    let (id, end) = psb::reference_id(&row.body, offset.checked_add(1)?).ok()?;
                    let prefix_start = offset.checked_sub(8)?;
                    (id == datum && end == label)
                        .then_some(row.body.get(prefix_start..offset)?.to_vec())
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
        let candidates = (8..row.body.len()).filter_map(|offset| {
            let prefix_start = offset.checked_sub(8)?;
            (row.body.get(offset) == Some(&psb::token::COMPOUND_CLOSE)
                && row
                    .body
                    .get(prefix_start..offset)
                    .is_some_and(|prefix| prefixes.contains(prefix)))
            .then_some(())?;
            let (id, cursor) = psb::reference_id(&row.body, offset.checked_add(1)?).ok()?;
            (id == datum && row.body.get(cursor) == Some(&psb::token::ARRAY_OPEN)).then_some(())?;
            let (count, cursor) = psb::reference_id(&row.body, cursor.checked_add(1)?).ok()?;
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
                offset: row.body_offset.checked_add(offset)?,
            })
        });
        if let Some(record) = cadmpeg_core::decode::exactly_one(candidates) {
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
    let name_start = cursor.checked_add(2)?;
    let name_end = run
        .get(name_start..)?
        .iter()
        .position(|byte| *byte == 0)
        .and_then(|relative| name_start.checked_add(relative))?;
    (run.get(name_start..name_end) == Some(expected)).then_some(())?;
    name_end.checked_add(1)
}

fn replay_extent(
    run: &[u8],
    cursor: usize,
    field_name: &[u8],
    inherited: Option<u32>,
) -> Option<(u32, ReplayExtentSource, usize)> {
    let cursor = skip_replay_field_label(run, cursor, field_name)?;
    if run.get(cursor) == Some(&psb::token::ARRAY_OPEN) {
        let (count, after) = psb::compact_int(run, cursor.checked_add(1)?)?;
        Some((count, ReplayExtentSource::Explicit, after))
    } else {
        inherited.map(|count| (count, ReplayExtentSource::Inherited, cursor))
    }
}

/// `count` integers at `cursor`, and the offset after them.
fn replay_ids(run: &[u8], count: u32, mut cursor: usize) -> Option<(Vec<u32>, usize)> {
    bounded_len(u64::from(count), 1, run.len().checked_sub(cursor)?)?;
    let mut ids = Vec::new();
    for _ in 0..count {
        let (id, after) = psb::compact_int(run, cursor)?;
        ids.push(id);
        cursor = after;
    }
    Some((ids, cursor))
}

struct ReplayAffectedPair {
    geometry_ids: Vec<u32>,
    edge_ids: Vec<u32>,
    geometry_extent: ReplayExtentSource,
    edge_extent: ReplayExtentSource,
    consumed: usize,
}

fn replay_affected_pair(run: &[u8], extents: [Option<u32>; 2]) -> Option<ReplayAffectedPair> {
    let (geometry_count, geometry_extent, cursor) =
        replay_extent(run, 0, b"geoms_affected", extents[0])?;
    let (geometry_ids, cursor) = replay_ids(run, geometry_count, cursor)?;
    let cursor = psb::skip_entity_ref(run, cursor)?;
    let (edge_count, edge_extent, cursor) =
        replay_extent(run, cursor, b"edgs_affected", extents[1])?;
    let (edge_ids, cursor) = replay_ids(run, edge_count, cursor)?;
    Some(ReplayAffectedPair {
        geometry_ids,
        edge_ids,
        geometry_extent,
        edge_extent,
        consumed: cursor,
    })
}

/// The integers of the counted array `f8 <count>` at `opener`, and the offset
/// after them.
fn counted_ids(run: &[u8], opener: usize) -> Option<(Vec<u32>, usize)> {
    (run.get(opener) == Some(&psb::token::ARRAY_OPEN)).then_some(())?;
    let (count, cursor) = psb::compact_int(run, opener.checked_add(1)?)?;
    replay_ids(run, count, cursor)
}

fn replay_array_separator(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return true;
    }
    if psb::is_entity_reference(bytes) {
        return true;
    }
    if bytes.first() == Some(&0xf0) {
        return psb::is_entity_reference(&bytes[1..]);
    }
    if bytes.first() != Some(&0xf1) {
        return false;
    }
    let Some((_, after_reference)) = psb::entity_ref(bytes, 1) else {
        return false;
    };
    let Some(after_close) = bytes
        .get(after_reference..)
        .is_some_and(|tail| tail.starts_with(&[1, psb::token::COMPOUND_CLOSE]))
        .then_some(())
        .and_then(|()| after_reference.checked_add(2))
    else {
        return false;
    };
    after_close == bytes.len() || psb::is_entity_reference(&bytes[after_close..])
}

fn replay_array_trailer(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes == [0xf5, 0x96, 0x92, 0x00] {
        return true;
    }
    if bytes.first() != Some(&0xf1) {
        return false;
    }
    psb::is_entity_reference(&bytes[1..])
}

fn explicit_replay_pair_before_suffix(
    row: &FeatureRow,
    suffix: usize,
) -> Option<(ReplayAffectedPair, usize)> {
    let mut arrays = Vec::new();
    for opener in 0..suffix {
        if let Some((ids, end)) = counted_ids(&row.body[..suffix], opener) {
            arrays.push((opener, ids, end));
        }
    }
    let edges = arrays.pop()?;
    let geometry = arrays.pop()?;
    let pair_prefix = if let Some(preceding) = arrays.last() {
        replay_array_separator(row.body.get(preceding.2..geometry.0)?)
    } else {
        geometry
            .0
            .checked_sub(1)
            .and_then(|prev| row.body.get(prev))
            == Some(&psb::token::COMPOUND_CLOSE)
    };
    pair_prefix.then_some(())?;
    replay_array_separator(row.body.get(geometry.2..edges.0)?).then_some(())?;
    replay_array_trailer(row.body.get(edges.2..suffix)?).then_some(())?;
    Some((
        ReplayAffectedPair {
            geometry_ids: geometry.1,
            edge_ids: edges.1,
            geometry_extent: ReplayExtentSource::Explicit,
            edge_extent: ReplayExtentSource::Explicit,
            consumed: suffix.checked_sub(geometry.0)?,
        },
        geometry.0,
    ))
}

fn unique_unanchored_replay_pair(
    row: &FeatureRow,
    extents: [Option<u32>; 2],
) -> Option<(ReplayAffectedPair, usize)> {
    let mut candidates = Vec::new();
    for suffix in row
        .body
        .windows(2)
        .enumerate()
        .filter_map(|(offset, window)| (window == [0xe1, 0xe1]).then_some(offset))
    {
        let Some(after_suffix) = suffix.checked_add(2) else {
            continue;
        };
        let tail = after_repeated_row_id(&row.body, after_suffix, |after_id| {
            psb::skip_entity_ref_before(&row.body, after_id, psb::token::COMPOUND_CLOSE)
        });
        if !matches!(
            tail,
            Some([0x00, 0xe1, 0x00, 0xe1 | psb::token::COMPOUND_CLOSE, ..])
        ) {
            continue;
        }
        if let Some(pair) = explicit_replay_pair_before_suffix(row, suffix) {
            candidates.push(pair);
            continue;
        }
        for start in 1..suffix {
            let Some(prev) = start.checked_sub(1) else {
                continue;
            };
            if row.body.get(prev) != Some(&psb::token::COMPOUND_CLOSE) {
                continue;
            }
            let Some(pair) = replay_affected_pair(&row.body[start..suffix], extents) else {
                continue;
            };
            if suffix.checked_sub(start) == Some(pair.consumed) {
                candidates.push((pair, start));
            }
        }
    }
    (candidates.len() == 1).then_some(())?;
    candidates.pop()
}

pub(crate) fn replay_affected_ids(rows: &[FeatureRow]) -> Vec<FeatureReplayAffectedIds> {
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
            let Some(run_start) = anchor.checked_add(ANCHOR_LEN) else {
                continue;
            };
            let Some(term) = find_from(&row.body, TERMINATOR, run_start) else {
                continue;
            };
            let run = &row.body[run_start..term];
            let Some(pair) = replay_affected_pair(run, *state) else {
                continue;
            };
            (pair, anchor)
        } else {
            let Some(found) = unique_unanchored_replay_pair(row, *state) else {
                continue;
            };
            found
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
        let Some(offset) = row.body_offset.checked_add(source_offset) else {
            continue;
        };
        result.push(FeatureReplayAffectedIds {
            feature_id: row.feature_id,
            geometry_ids,
            edge_ids,
            geometry_extent,
            edge_extent,
            offset,
        });
    }
    result.as_mut_slice().sort_by_key(|left| left.offset);
    result
}

pub(crate) fn agreed_feature_affected_ids(
    records: &[FeatureAffectedIds],
    feature_id: u32,
    kind: AffectedIdKind,
) -> Option<&[u32]> {
    crate::uniqueness::all_equal(
        records
            .iter()
            .filter(|record| record.feature_id == feature_id && record.kind == kind)
            .map(|record| record.ids.as_slice()),
    )
}

/// The bytes after the second statement of the row id in the suffix
/// `<row id> e3 <close> <selector> <row id>`. `close` gives the offset of the
/// token before the selector.
fn after_repeated_row_id(
    bytes: &[u8],
    start: usize,
    close: impl FnOnce(usize) -> Option<usize>,
) -> Option<&[u8]> {
    let (row_id, after_id) = psb::compact_int(bytes, start)?;
    (bytes.get(after_id) == Some(&psb::token::COMPOUND_CLOSE)).then_some(())?;
    let (_, after_selector) =
        psb::compact_int(bytes, close(after_id.checked_add(1)?)?.checked_add(1)?)?;
    let (repeated, end) = psb::compact_int(bytes, after_selector)?;
    bytes.get(end..).filter(|_| repeated == row_id)
}

fn surface_merge_replay_suffix(bytes: &[u8]) -> bool {
    if bytes.get(..2) != Some(&[0xe1, 0xe1]) {
        return false;
    }
    after_repeated_row_id(bytes, 2, |after_id| {
        (bytes.get(after_id) == Some(&psb::token::COMPOUND_CLOSE)).then_some(after_id)
    })
    .is_some_and(|tail| tail == [0x00, 0xe1, 0x00, psb::token::COMPOUND_CLOSE])
}

fn positional_surface_merge_affected_ids(
    row: &FeatureRow,
    extents: [Option<u32>; 3],
) -> Option<FeatureSurfaceMergeAffectedIds> {
    const ANCHOR: &[u8] = &[0xf7, 0x80, 0x96];
    const QUILT_SEPARATOR: &[u8] = &[0xf0, 0xf7, 0x80, 0x99];
    let anchor = cadmpeg_core::bytes::find(&row.body, ANCHOR).filter(|&first| {
        first
            .checked_add(1)
            .is_none_or(|from| cadmpeg_core::bytes::find_from(&row.body, ANCHOR, from).is_none())
    })?;
    let (_, cursor) = counted_ids(&row.body, anchor.checked_add(ANCHOR.len())?)?;
    let after_close = cursor.checked_add(2)?;
    if row.body.get(cursor..after_close) != Some(&[0x01, psb::token::COMPOUND_CLOSE]) {
        return None;
    }
    let (geometry_count, geometry_extent, cursor) =
        replay_extent(&row.body, after_close, b"geoms_affected", extents[0])?;
    let (geometry_ids, cursor) = replay_ids(&row.body, geometry_count, cursor)?;
    let (edge_count, edge_extent, cursor) =
        replay_extent(&row.body, cursor, b"edgs_affected", extents[1])?;
    let (edge_ids, cursor) = replay_ids(&row.body, edge_count, cursor)?;
    let quilt_start = cursor.checked_add(QUILT_SEPARATOR.len())?;
    if row.body.get(cursor..quilt_start) != Some(QUILT_SEPARATOR) {
        return None;
    }
    let (quilt_count, quilt_extent, cursor) =
        replay_extent(&row.body, quilt_start, b"qlts_affected", extents[2])?;
    let (quilt_ids, cursor) = replay_ids(&row.body, quilt_count, cursor)?;
    surface_merge_replay_suffix(row.body.get(cursor..)?).then_some(FeatureSurfaceMergeAffectedIds {
        feature_id: row.feature_id,
        geometry_ids,
        edge_ids,
        quilt_ids,
        geometry_extent,
        edge_extent,
        quilt_extent,
        offset: row.body_offset.checked_add(anchor)?,
    })
}

pub(crate) fn surface_merge_replay_affected_ids(
    rows: &[FeatureRow],
    named: &[FeatureAffectedIds],
) -> Vec<FeatureSurfaceMergeAffectedIds> {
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
                *state = [None; 3];
                continue;
            };
            *state = [Some(geometry_count), Some(edge_count), Some(quilt_count)];
            continue;
        }
        let Some(record) = positional_surface_merge_affected_ids(row, *state) else {
            *state = [None; 3];
            continue;
        };
        let (Ok(geometry_count), Ok(edge_count), Ok(quilt_count)) = (
            u32::try_from(record.geometry_ids.len()),
            u32::try_from(record.edge_ids.len()),
            u32::try_from(record.quilt_ids.len()),
        ) else {
            *state = [None; 3];
            continue;
        };
        *state = [Some(geometry_count), Some(edge_count), Some(quilt_count)];
        result.push(record);
    }
    result.as_mut_slice().sort_by_key(|left| left.offset);
    result
}

pub(crate) fn loop_restore_directions(rows: &[FeatureRow]) -> Vec<FeatureLoopRestoreDirection> {
    const FIELDS: &[(&[u8], LoopRestoreDirectionLane)] = &[
        (b"direction", LoopRestoreDirectionLane::Primary),
        (b"direction2", LoopRestoreDirectionLane::Secondary),
    ];
    let mut result = Vec::new();
    for row in rows {
        for &(label, lane) in FIELDS {
            let mut from = 0_usize;
            while let Some(label_offset) = find_from(&row.body, label, from) {
                let Some(label_end) = label_offset.checked_add(label.len()) else {
                    break;
                };
                if row.body.get(label_end) != Some(&0) {
                    let Some(next) = label_offset.checked_add(1) else {
                        break;
                    };
                    from = next;
                    continue;
                }
                let Some(next) = label_end.checked_add(1) else {
                    break;
                };
                from = next;
                let (Some(header_offset), Some(type_offset)) =
                    (label_offset.checked_sub(2), label_offset.checked_sub(1))
                else {
                    continue;
                };
                if row.body.get(header_offset) != Some(&psb::token::NAMED_RECORD)
                    || row.body.get(type_offset) != Some(&1)
                    || !contains(&row.body[..header_offset], b"lo_restore\0")
                {
                    continue;
                }
                let Some((value, _)) = psb::compact_int(&row.body, from) else {
                    continue;
                };
                let Some(offset) = row.body_offset.checked_add(header_offset) else {
                    continue;
                };
                result.push(FeatureLoopRestoreDirection {
                    feature_id: row.feature_id,
                    lane,
                    value,
                    offset,
                });
            }
        }
    }
    result.as_mut_slice().sort_by_key(|left| left.offset);
    result
}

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
        let Some(table_offset) = table.offset.checked_sub(row.body_offset) else {
            continue;
        };
        let Some(label_offset) = find_from(&row.body, LABEL, table_offset) else {
            continue;
        };
        let Some(label_stream_offset) = row.body_offset.checked_add(label_offset) else {
            continue;
        };
        if geometry_tables.iter().any(|other| {
            other.kind == FeatureGeometryTableKind::LoopIds
                && other.feature_id == table.feature_id
                && other.offset > table.offset
                && other.offset < label_stream_offset
        }) {
            continue;
        }
        let Some(array_offset) = label_offset.checked_add(LABEL.len()) else {
            continue;
        };
        if row.body.get(array_offset) != Some(&psb::token::ARRAY_OPEN) {
            continue;
        }
        let Some(count_offset) = array_offset.checked_add(1) else {
            continue;
        };
        let Some((RECORD_WIDTH, roster_offset)) = psb::compact_int(&row.body, count_offset) else {
            continue;
        };
        let Ok(count) = usize::try_from(table.count) else {
            continue;
        };
        let Some(decoded) = loop_history_roster(&row.body, roster_offset, count) else {
            continue;
        };
        let entries = decoded?;
        for (ordinal, entry) in (0..table.count).zip(entries) {
            let offset = row
                .body_offset
                .checked_add(entry.offset)
                .ok_or_else(|| CodecError::malformed("creo loop history offset overflow"))?;
            let end_offset = row
                .body_offset
                .checked_add(entry.end_offset)
                .ok_or_else(|| CodecError::malformed("creo loop history end offset overflow"))?;
            result.push(FeatureLoopHistoryEntry {
                feature_id: row.feature_id,
                ordinal,
                loop_id: entry.loop_id,
                field_bytes: entry.field_bytes,
                logical_fields: entry.logical_fields,
                boundary: entry.boundary,
                offset,
                end_offset,
            });
        }
    }
    result.as_mut_slice().sort_by_key(|left| left.offset);
    Ok(result)
}

fn loop_history_roster(
    body: &[u8],
    mut cursor: usize,
    count: usize,
) -> Option<Result<Vec<ParsedLoopHistoryEntry>, CodecError>> {
    (count > 0 && count <= body.len().checked_sub(cursor)?.checked_div(2)?).then_some(())?;
    let mut entries = Vec::new();
    for index in 0..count {
        let offset = cursor;
        let (loop_id, after_id) = psb::reference_id(body, cursor).ok()?;
        cursor = after_id;
        let mut field_bytes = Vec::new();
        let mut logical_fields = [None; 5];
        let mut slot = 0_usize;
        while slot < logical_fields.len() {
            let start = cursor;
            match body.get(cursor).copied()? {
                byte @ (0xe4 | 0xe5 | 0xf6) => {
                    let expanded = psb::expand_compact_slot_code(byte)?;
                    let end_slot = slot.checked_add(expanded.len())?;
                    (slot >= 1 && end_slot <= 4).then_some(())?;
                    logical_fields
                        .get_mut(slot..end_slot)?
                        .copy_from_slice(expanded);
                    slot = end_slot;
                    cursor = cursor.checked_add(1)?;
                }
                0x00..=0xbf => {
                    let (value, after) = psb::reference_id(body, cursor).ok()?;
                    logical_fields[slot] = Some(value);
                    slot = slot.checked_add(1)?;
                    cursor = after;
                }
                _ => return None,
            }
            field_bytes.push(body.get(start..cursor)?.to_vec());
        }
        let boundary = if body.get(cursor) == Some(&0xe3) {
            cursor = cursor.checked_add(1)?;
            FeatureLoopHistoryBoundary::CompoundClose
        } else if body
            .get(cursor)
            .is_some_and(|byte| matches!(byte, 0xf1 | 0xf2))
        {
            let marker = body[cursor];
            let (reference, after_reference) = psb::entity_ref(body, cursor.checked_add(1)?)?;
            if body.get(after_reference) == Some(&0xe3) {
                cursor = after_reference.checked_add(1)?;
                if marker == 0xf1 {
                    FeatureLoopHistoryBoundary::ReferenceContinue(reference)
                } else {
                    FeatureLoopHistoryBoundary::ReferenceFinal(reference)
                }
            } else {
                (marker == 0xf2
                    && index.checked_add(1)? == count
                    && array_header_at(body, after_reference))
                .then_some(())?;
                cursor = after_reference;
                FeatureLoopHistoryBoundary::TableSeparator(reference)
            }
        } else {
            (index.checked_add(1)? == count).then_some(())?;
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

fn array_header_at(body: &[u8], cursor: usize) -> bool {
    matches!(
        psb::array_count_and_entity_ref(body, cursor),
        Some((_, Some(_), after_class)) if body.get(after_class) == Some(&psb::token::ARRAY_CLOSE)
    )
}

struct ParsedLoopHistoryEntry {
    pub(super) loop_id: u32,
    field_bytes: Vec<Vec<u8>>,
    logical_fields: [Option<u32>; 5],
    pub(super) boundary: FeatureLoopHistoryBoundary,
    pub(super) offset: usize,
    pub(super) end_offset: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum RevolutionAngle {
    OneSided(f64),
    Symmetric(f64),
}

impl RevolutionAngle {
    pub(crate) fn degrees(self) -> f64 {
        match self {
            Self::OneSided(degrees) | Self::Symmetric(degrees) => degrees,
        }
    }
}

fn to_angle_degrees(
    row: &FeatureRow,
    dimensions: &[ModelDimension],
) -> Option<(RevolutionAngle, usize)> {
    const PARAMETER_CHOICE_PREFIX: &[u8] = &[0x83, 0xdf, 0xf6, 0xe3];
    const INACTIVE_BLEND_AND_DEPTH: &[u8] = &[0x00, 0x00];
    const TO_ANGLE_MODE: &[u8] = &[0xea, 0x44, 0x00, 0x00];
    const SYMMETRIC_MODE: &[u8] = &[0xeb, 0x20, 0x04, 0x00, 0x00];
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
    if row.body.get(choice_start..angle_start) != Some(INACTIVE_BLEND_AND_DEPTH) {
        return None;
    }
    let symmetric = if row
        .body
        .get(angle_start..angle_start.checked_add(TO_ANGLE_MODE.len())?)
        == Some(TO_ANGLE_MODE)
    {
        false
    } else if row
        .body
        .get(angle_start..angle_start.checked_add(SYMMETRIC_MODE.len())?)
        == Some(SYMMETRIC_MODE)
    {
        true
    } else {
        return None;
    };
    let angles = dimensions.iter().filter(|dimension| {
        dimension.feature_id == Some(row.feature_id) && dimension.dim_type == ANGULAR_DIMENSION_TYPE
    });
    let angle = cadmpeg_core::decode::exactly_one(angles)?;
    let value = angle.value?;
    let angle = if symmetric {
        RevolutionAngle::Symmetric(value)
    } else {
        RevolutionAngle::OneSided(value)
    };
    Some((angle, row.body_offset.checked_add(angle_start)?))
}

const FULL_TURN_DEGREES: f64 = 360.0;

pub(crate) fn revolution_extents(
    rows: &[FeatureRow],
    dimensions: &[ModelDimension],
) -> Vec<FeatureRevolutionExtent> {
    let mut result = Vec::new();
    for row in rows {
        let Some((RevolutionAngle::OneSided(degrees), offset)) = to_angle_degrees(row, dimensions)
        else {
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

pub(crate) fn partial_revolution_angle(
    rows: &[FeatureRow],
    dimensions: &[ModelDimension],
    feature_id: u32,
) -> Option<RevolutionAngle> {
    let angles = rows
        .iter()
        .filter(|row| row.feature_id == feature_id)
        .map(|row| to_angle_degrees(row, dimensions).map(|(angle, _)| angle));
    crate::uniqueness::all_equal(angles)
        .flatten()
        .filter(|angle| angle.degrees() > 0.0 && angle.degrees() < FULL_TURN_DEGREES)
}

#[cfg(test)]
mod tests;
