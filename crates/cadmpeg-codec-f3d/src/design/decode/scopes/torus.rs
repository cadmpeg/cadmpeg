// SPDX-License-Identifier: Apache-2.0
//! The construction of a `TorusPrimitive` scope.

use super::shared_frames::{extrude_operation_at, marked_record_reference, rigid_transform_at};
use super::solid_primitive::exact_primitive_diameter;
use crate::layout::{
    marked_sphere_local_frame as local_frame, torus_compact_prefix as compact,
    torus_shifted_prefix as shifted,
};
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_f3d_native::records::feature::primitives::{DesignTorusPosition, DesignTorusPrimitive};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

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
        ),
    ];
    let (operation, operation_at, [major, placement, minor, _], frame_at) = forms
        .into_iter()
        .find_map(|(operation_at, marker_at, references_at, frame_at)| {
            let operation = extrude_operation_at(data, operation_at)?;
            let reference = |at: usize| {
                marked_record_reference(data, at).filter(|target| {
                    scope
                        .reference_members()
                        .values()
                        .any(|member| member == target)
                })
            };
            let [major, placement, minor, result] = references_at;
            let targets = [
                reference(major)?,
                reference(placement)?,
                reference(minor)?,
                reference(result)?,
            ];
            (data.get(marker_at) == Some(&1)).then_some((
                operation,
                operation_at,
                targets,
                frame_at,
            ))
        })?;
    if major == minor {
        return None;
    }
    let marker = *data.get(frame_at + local_frame::IDENTITY)?;
    let matrix_at = frame_at + local_frame::MATRIX;
    let (transform, transform_at, position_at) = if marker == 1 {
        (SketchPlacementMatrix::IDENTITY, None, matrix_at)
    } else {
        (
            rigid_transform_at(data, matrix_at)?,
            Some(matrix_at),
            frame_at + local_frame::LEN,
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
