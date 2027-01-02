// SPDX-License-Identifier: Apache-2.0
//! The construction of a `TorusPrimitive` scope.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::shared_frames::{extrude_operation_at, marked_record_reference, rigid_transform_at};
use super::solid_primitive::{exact_primitive_diameter, TYPE_GUID_OWNER, TYPE_GUID_PLACEMENT};
use crate::layout::{
    marked_sphere_local_frame as local_frame, torus_compact_prefix as compact,
    torus_shifted_prefix as shifted, torus_typed_prefix as typed,
};
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_f3d_native::bytes::typed_local_reference;
use cadmpeg_f3d_native::records::feature::primitives::{DesignTorusPosition, DesignTorusPrimitive};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

pub(super) const TYPE_GUID: &str = "13BE0EF0-467B-4F5A-BFFB-E0976171B678";
const TYPE_GUID_RESULT: &str = "36D375CD-1C90-477B-963B-02D1CF4D0BD3";
const REFERENCE_TYPES: [&str; 4] = [
    TYPE_GUID_OWNER,
    TYPE_GUID_PLACEMENT,
    TYPE_GUID_OWNER,
    TYPE_GUID_RESULT,
];

pub(super) fn decode(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
) -> Option<DesignTorusPrimitive> {
    if scope.kind() != DesignFeatureKind::TorusPrimitive {
        return None;
    }
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let end = usize::try_from(scope.paired_byte_offset()).ok()?;
    let frame = View::over_retained(bytes).child(start, end)?;
    let data = frame.window();
    let forms = [
        (
            compact::OPERATION,
            compact::MARKER,
            [
                compact::MAJOR_DIAMETER_OWNER,
                compact::PLACEMENT,
                compact::MINOR_DIAMETER_OWNER,
                compact::RESULT,
            ],
            compact::LEN,
            false,
        ),
        (
            shifted::OPERATION,
            shifted::MARKER,
            [
                shifted::MAJOR_DIAMETER_OWNER,
                shifted::PLACEMENT,
                shifted::MINOR_DIAMETER_OWNER,
                shifted::RESULT,
            ],
            shifted::LEN,
            false,
        ),
        (
            typed::OPERATION,
            typed::MARKER,
            [
                typed::MAJOR_DIAMETER_OWNER,
                typed::PLACEMENT,
                typed::MINOR_DIAMETER_OWNER,
                typed::RESULT,
            ],
            typed::LEN,
            true,
        ),
    ];
    let (operation, operation_at, [major, placement, minor, _], frame_at) =
        forms.into_iter().find_map(
            |(operation_at, marker_at, references_at, frame_at, typed)| {
                let operation = extrude_operation_at(data, operation_at)?;
                let reference = |ordinal: usize| {
                    let at = references_at[ordinal];
                    let target = if typed {
                        let (target, guid) = typed_local_reference(data, at)?;
                        guid.eq_ignore_ascii_case(REFERENCE_TYPES[ordinal])
                            .then_some(target)
                    } else {
                        marked_record_reference(data, at)
                    };
                    target.filter(|target| scope.names_record(*target))
                };
                let targets = [reference(0)?, reference(1)?, reference(2)?, reference(3)?];
                (data.get(marker_at) == Some(&1)).then_some((
                    operation,
                    operation_at,
                    targets,
                    frame_at,
                ))
            },
        )?;
    if major == minor {
        return None;
    }
    let marker = *data.get(frame_at.checked_add(local_frame::IDENTITY)?)?;
    let matrix_at = frame_at.checked_add(local_frame::MATRIX)?;
    let (transform, transform_at, position_at) = if marker == 1 {
        (SketchPlacementMatrix::IDENTITY, None, matrix_at)
    } else {
        (
            rigid_transform_at(data, matrix_at)?,
            Some(matrix_at),
            frame_at.checked_add(local_frame::LEN)?,
        )
    };
    let (major_diameter, major_diameter_offset) = exact_primitive_diameter(bytes, records, major)?;
    let (minor_diameter, minor_diameter_offset) = exact_primitive_diameter(bytes, records, minor)?;
    Some(DesignTorusPrimitive {
        placement_record_index: placement,
        local_frame_assumed: marker > 1,
        position: DesignTorusPosition::from_code(View::u32_le_at(data, position_at)?),
        transform,
        transform_offset: transform_at
            .and_then(|at| start.checked_add(at))
            .map(u64_from_index),
        major_diameter,
        major_diameter_record_index: major,
        major_diameter_offset,
        minor_diameter,
        minor_diameter_record_index: minor,
        minor_diameter_offset,
        operation,
        operation_offset: u64_from_index(start.checked_add(operation_at)?),
    })
}

#[cfg(test)]
mod tests;
