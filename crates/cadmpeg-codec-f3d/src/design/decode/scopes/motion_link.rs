// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

use cadmpeg_core::decode::View;
use cadmpeg_ir::scalar::PositiveReal;

use super::shared_frames::marked_record_reference;
use crate::design::decode::joint_motion::JOINT_TYPE_GUID;
use crate::layout::{
    motion_link_rotation_relation as relation, motion_link_rotation_scope as envelope,
};
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::motion_link::{DesignLinkedRotations, ROTATE_Z, SCOPE_TYPE};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

/// Bytes of the relation form that omits the four bytes before its repeated
/// joint references and stores a longer tail.
const SHORT_PREFIX_LEN: usize = 202;
/// How much earlier each field from the repeated joint references on stands in
/// that form.
const SHORT_PREFIX_SHIFT: usize = 4;

const RELATION_TYPE: &str = "3A218162-55F3-492E-93A4-390F8A56FBEA";

pub(super) fn read(
    source: View<'_>,
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    types: &HashMap<u64, (&str, u32)>,
) -> Option<DesignLinkedRotations> {
    let has_type = |index: u32, guid: &str, version: u32| {
        types
            .get(&u64::from(index))
            .is_some_and(|(saved_guid, saved_version)| {
                saved_guid.eq_ignore_ascii_case(guid) && *saved_version == version
            })
    };
    if scope.kind() != DesignFeatureKind::MotionLink || !has_type(scope.record_index, SCOPE_TYPE, 3)
    {
        return None;
    }
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let end = usize::try_from(scope.paired_byte_offset()).ok()?;
    let scope_bytes = source.child(start, end)?.window();
    let index = marked_record_reference(scope_bytes, envelope::RELATION)?;
    if Some(index) != scope.record_index.checked_sub(1) || !has_type(index, RELATION_TYPE, 2) {
        return None;
    }
    let (relation_start, shift) = [(relation::LEN, 0), (SHORT_PREFIX_LEN, SHORT_PREFIX_SHIFT)]
        .into_iter()
        .find_map(|(length, shift)| {
            let relation_start = start.checked_sub(length)?;
            records
                .offsets(index)
                .binary_search(&relation_start)
                .is_ok()
                .then_some((relation_start, shift))
        })?;
    let bytes = source.child(relation_start, start)?.window();
    if View::u32_le_at(bytes, relation::PARENT_COUNT)? != 2 {
        return None;
    }
    let first = marked_record_reference(bytes, relation::FIRST_PARENT)?;
    let second = marked_record_reference(bytes, relation::SECOND_PARENT)?;
    if first == second
        || ![first, second]
            .into_iter()
            .all(|index| has_type(index, JOINT_TYPE_GUID, 5))
        || marked_record_reference(bytes, relation::FIRST_JOINT - shift)? != first
        || marked_record_reference(bytes, relation::SECOND_JOINT - shift)? != second
        || View::u32_le_at(bytes, relation::FIRST_AXIS - shift)? != ROTATE_Z
        || View::u32_le_at(bytes, relation::SECOND_AXIS - shift)? != ROTATE_Z
        || View::u64_le_at(bytes, relation::PHASE - shift)? != 0
        || bytes.get(relation::ZERO_RUN - shift..relation::FIRST_ANGLE - shift)?
            != relation::ZERO_RUN_VALUE
    {
        return None;
    }
    let reversed = match bytes.get(relation::REVERSED - shift)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let first_angle = PositiveReal::new(View::f64_le_at(bytes, relation::FIRST_ANGLE - shift)?)?;
    let second_angle = PositiveReal::new(View::f64_le_at(bytes, relation::SECOND_ANGLE - shift)?)?;
    let link = DesignLinkedRotations {
        joints: [first, second],
        angles: [first_angle, second_angle],
        reversed,
    };
    link.is_valid().then_some(link)
}

#[cfg(test)]
mod tests;
