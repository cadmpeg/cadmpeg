// SPDX-License-Identifier: Apache-2.0
//! Exact point-data levels and work-point constructions.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::parameter_scope::payload_prologue;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::bytes::finite_reals_at;
use cadmpeg_f3d_native::bytes::lp_ascii_filtered_view;
use cadmpeg_f3d_native::bytes::take_reference;
use cadmpeg_f3d_native::records::feature::scope;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::work_geometry::DesignWorkPointConstruction;
use cadmpeg_f3d_native::records::feature::work_geometry::DesignWorkPointInput;
use cadmpeg_f3d_native::records::feature::work_geometry::DesignWorkPointRule;
use cadmpeg_f3d_native::records::feature::work_geometry::POINT_DATA_TYPE_GUID;
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PointDataVersion(u32);

impl PointDataVersion {
    const KNOWN: [Self; 4] = [Self(0), Self(1), Self(2), Self(3)];

    pub(super) fn new(version: u32) -> Option<Self> {
        let version = Self(version);
        Self::KNOWN.contains(&version).then_some(version)
    }

    /// The members after the prologue in stored order. The counted inputs follow
    /// them.
    pub(super) fn members(self) -> impl Iterator<Item = PointDataMember> {
        use PointDataMember as Member;
        [
            Member::BoundingBoxIndex,
            Member::Parameters,
            Member::PickPointParameter,
            Member::Position,
            Member::ReferenceType,
            Member::Tangent,
        ]
        .into_iter()
        .filter(move |member| match member {
            Member::PickPointParameter => self.0 >= 1,
            Member::BoundingBoxIndex => self.0 >= 2,
            Member::Tangent => self.0 >= 3,
            Member::Parameters | Member::Position | Member::ReferenceType => true,
        })
    }

    /// Whether the bytes after the input run have a settled frame.
    pub(super) fn has_settled_tail(self) -> bool {
        self.0 == 3
    }
}

#[derive(Clone, Copy)]
pub(super) enum PointDataMember {
    /// u32.
    BoundingBoxIndex,
    /// Two f64.
    Parameters,
    /// A reference.
    PickPointParameter,
    /// Three f64.
    Position,
    /// u32.
    ReferenceType,
    /// Three f64.
    Tangent,
}

/// The places of the members of a point-data record.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct PointDataPlaces {
    pub(super) parameters: usize,
    pub(super) position: usize,
    pub(super) reference_type: usize,
    /// Absent before version 3.
    pub(super) tangent: Option<usize>,
    /// The input count. The inputs follow it.
    pub(super) input_count: usize,
}

/// The places in the point-data record at `start`, whose paired header is at `end`.
pub(super) fn point_data_places(
    bytes: &[u8],
    start: usize,
    end: usize,
    version: PointDataVersion,
) -> Option<PointDataPlaces> {
    let (_, after_tag) = lp_ascii_filtered_view(bytes, start, 0..=2000, u8::is_ascii_graphic)?;
    let (_, payload_at) = lp_ascii_filtered_view(
        bytes,
        after_tag.checked_add(8)?,
        0..=256,
        u8::is_ascii_graphic,
    )?;
    let mut places = PointDataPlaces::default();
    let mut cursor = payload_prologue(bytes, payload_at, end)?;
    for member in version.members() {
        let at = cursor;
        let width = match member {
            PointDataMember::BoundingBoxIndex => 4,
            PointDataMember::Parameters => {
                places.parameters = at;
                16
            }
            PointDataMember::PickPointParameter => {
                take_reference(bytes.get(..end)?, &mut cursor)?;
                continue;
            }
            PointDataMember::Position => {
                places.position = at;
                24
            }
            PointDataMember::ReferenceType => {
                places.reference_type = at;
                4
            }
            PointDataMember::Tangent => {
                places.tangent = Some(at);
                24
            }
        };
        cursor = at.checked_add(width)?;
    }
    places.input_count = cursor;
    Some(places)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PointDataLevel {
    parameters_at: usize,
    position_at: usize,
    reference_type: u32,
    reference_type_at: usize,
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

fn point_data_level(
    bytes: &[u8],
    start: usize,
    end: usize,
    version: PointDataVersion,
) -> Option<PointDataLevel> {
    let body = bytes.get(..end)?;
    let places = point_data_places(bytes, start, end, version)?;
    let mut cursor = places.input_count;
    let reference_type = View::u32_le_at(body, places.reference_type)?;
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
        parameters_at: places.parameters,
        position_at: places.position,
        reference_type,
        reference_type_at: places.reference_type,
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
            if !stream_types.admits_inline(u64::from(*record_index), Some(POINT_DATA_TYPE_GUID)) {
                continue;
            }
            let stored = stream_types.get(u64::from(*record_index));
            let registered = stored.map(|(_, version)| PointDataVersion::new(version));
            let versions = match &registered {
                Some(version) => version.as_slice(),
                None => &PointDataVersion::KNOWN,
            };
            let mut unique_level = None;
            let mut ambiguous_level = false;
            for &version in versions {
                if let Some(level) = point_data_level(bytes, start, paired, version) {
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
