// SPDX-License-Identifier: Apache-2.0
//! Exact point-data levels and work-point constructions.

use super::parameter_scope::payload_prologue;
use crate::bytes::finite_reals_at;
use crate::bytes::lp_ascii_filtered_view;
use crate::bytes::take_reference;
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::scope;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::work_geometry::DesignWorkPointConstruction;
use crate::records::feature::work_geometry::DesignWorkPointInput;
use crate::records::feature::work_geometry::DesignWorkPointRule;
use cadmpeg_core::decode::View;
use std::ops::Range;

/// Type GUID of the point-data class a `WorkPoint` scope references. Every
/// record of this class carries the `point3d` member sequence below.
pub(in crate::design) const POINT_DATA_TYPE_GUID: &str = "69EE2FA7-BCC7-449E-9CA9-976CEFDFED44";

/// The members of a point-data record that depend on the version of its type
/// [`POINT_DATA_TYPE_GUID`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PointDataVersion(u32);

impl PointDataVersion {
    /// Every version whose members are known.
    const KNOWN: [Self; 4] = [Self(0), Self(1), Self(2), Self(3)];

    /// `None` for a version whose members are not known.
    pub(super) fn new(version: u32) -> Option<Self> {
        let version = Self(version);
        Self::KNOWN.contains(&version).then_some(version)
    }

    pub(super) fn has_bounding_box_index(self) -> bool {
        self.0 >= 2
    }

    pub(super) fn has_pick_point_parameter(self) -> bool {
        self.0 >= 1
    }

    pub(super) fn has_tangent(self) -> bool {
        self.0 >= 3
    }

    /// Whether the bytes after the input run have a settled frame.
    pub(super) fn has_settled_tail(self) -> bool {
        self.0 == 3
    }
}

/// The base class level of a point-data record, read under one record version.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PointDataLevel {
    /// Byte offset of the first of the two point parameters.
    parameters_at: usize,
    /// Byte offset of `point3d`'s first coordinate.
    position_at: usize,
    /// Construction rule that produced the point.
    reference_type: u32,
    /// Byte offset of the serialized construction rule.
    reference_type_at: usize,
    /// Counted input-reference run that closes the level.
    inputs: Vec<DesignWorkPointInput>,
    /// Byte offset of the end of the input run.
    inputs_end: usize,
}

/// A point-data record and the places of its members that the construction
/// does not hold.
pub(super) struct ExactPointData {
    pub(super) construction: DesignWorkPointConstruction,
    /// Byte offset of the two point parameters.
    pub(super) parameters_at: usize,
    /// The bytes after the input run.
    pub(super) tail: Range<usize>,
}

/// Read the base class level of the point-data class at `start` under one
/// record version.
///
/// The level closes with a counted reference run. The serialized count is the
/// only framing authority for that run: `reference_type` selects the
/// construction rule, but its rule-specific arity is not encoded in the class
/// member order. The count is bounded by the frame before allocation and each
/// marked reference must resolve to a record index.
fn point_data_level(
    bytes: &[u8],
    start: usize,
    end: usize,
    version: PointDataVersion,
) -> Option<PointDataLevel> {
    let body = bytes.get(..end)?;
    let mut cursor = payload_prologue(bytes, start, end)?;
    if version.has_bounding_box_index() {
        cursor = cursor.checked_add(4)?;
    }
    let parameters_at = cursor;
    cursor = cursor.checked_add(16)?;
    if version.has_pick_point_parameter() {
        take_reference(body, &mut cursor)?;
    }
    let position_at = cursor;
    cursor = cursor.checked_add(24)?;
    let reference_type_at = cursor;
    let reference_type = View::u32_le_at(body, cursor)?;
    cursor = cursor.checked_add(4)?;
    if version.has_tangent() {
        cursor = cursor.checked_add(24)?;
    }
    let arity = usize::try_from(View::u32_le_at(body, cursor)?).ok()?;
    cursor = cursor.checked_add(4)?;
    if arity == 0 || arity > end.checked_sub(cursor)? {
        return None;
    }

    let mut inputs = Vec::new();
    for _ in 0..arity {
        let reference_offset = cursor.checked_add(1)?;
        let reference = take_reference(body, &mut cursor)?;
        inputs.push(
            DesignWorkPointInput::try_new(
                u32::try_from(reference.target()?).ok()?,
                u64::try_from(reference_offset).ok()?,
                None,
            )
            .ok()?,
        );
    }
    Some(PointDataLevel {
        parameters_at,
        position_at,
        reference_type,
        reference_type_at,
        inputs,
        inputs_end: cursor,
    })
}

/// The coordinate of a `WorkPoint`'s point-data record.
///
/// The versions differ by members before and after `point3d`, so a version that
/// moves `point3d` names a different coordinate. `stream_types` carries the
/// record's own type GUID and version from its segment's type table: the GUID
/// identifies the point-data class and the version settles the frame outright.
/// Where the record's entity is not registered there, the class cannot be named
/// and every version whose member sequence fits the frame stays a candidate, so
/// the frame is read only when they agree on the offset.
pub(super) fn exact_work_point_construction(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<DesignWorkPointConstruction> {
    if scope.kind() != scope::DesignFeatureKind::WorkPoint {
        return None;
    }
    exact_point_data_construction(
        bytes,
        records,
        scope.reference_members().values(),
        stream_types,
    )
}

pub(in crate::design::decode) fn exact_point_data_construction<'a>(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    point_record_indices: impl IntoIterator<Item = &'a u32>,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<DesignWorkPointConstruction> {
    exact_point_data(bytes, records, point_record_indices, stream_types)
        .map(|point| point.construction)
}

/// The one point-data record among `point_record_indices`.
pub(super) fn exact_point_data<'a>(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    point_record_indices: impl IntoIterator<Item = &'a u32>,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<ExactPointData> {
    let mut candidate = None;
    for record_index in point_record_indices {
        for (start, paired) in records.frames(*record_index) {
            let Some((_, after_tag)) =
                lp_ascii_filtered_view(bytes, start, 0..=2000, u8::is_ascii_graphic)
            else {
                continue;
            };
            if View::u32_le_at(bytes, after_tag) != Some(*record_index) {
                continue;
            }
            // A class tag is `256` plus an index into the segment's own type
            // table, so it names a different class in every segment and cannot
            // select the point-data class. The type GUID can.
            let stored = stream_types.get(&u64::from(*record_index)).copied();
            if stored.is_some_and(|(type_guid, _)| type_guid != POINT_DATA_TYPE_GUID) {
                continue;
            }
            // The payload begins after the record name that closes the header.
            let Some((_, payload_at)) =
                lp_ascii_filtered_view(bytes, after_tag + 8, 0..=256, u8::is_ascii_graphic)
            else {
                continue;
            };
            let registered = stored.map(|(_, version)| PointDataVersion::new(version));
            let versions = match &registered {
                Some(version) => version.as_slice(),
                None => &PointDataVersion::KNOWN,
            };
            let mut unique_level = None;
            let mut ambiguous_level = false;
            for &version in versions {
                if let Some(level) = point_data_level(bytes, payload_at, paired, version) {
                    match &unique_level {
                        Some(previous) if previous != &level => {
                            ambiguous_level = true;
                            break;
                        }
                        Some(_) => {}
                        None => unique_level = Some(level),
                    }
                }
            }
            // Agreement is over the levels the fitting versions name, so the
            // duplicates are removed by value regardless of version order.
            let Some(level) = unique_level.filter(|_| !ambiguous_level) else {
                continue;
            };
            if let Some(position) = finite_reals_at(bytes, level.position_at) {
                let construction = DesignWorkPointConstruction {
                    point_record_index: *record_index,
                    point_record_byte_offset: u64::try_from(start).ok()?,
                    position,
                    position_offset: u64::try_from(level.position_at).ok()?,
                    rule: DesignWorkPointRule::from_serialized(level.reference_type, level.inputs)
                        .ok()?,
                    reference_type_offset: u64::try_from(level.reference_type_at).ok()?,
                };
                let located = ExactPointData {
                    construction,
                    parameters_at: level.parameters_at,
                    tail: level.inputs_end..paired,
                };
                if candidate.replace(located).is_some() {
                    return None;
                }
            }
        }
    }
    candidate
}

#[cfg(test)]
mod tests;
