// SPDX-License-Identifier: Apache-2.0

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::ops::RangeInclusive;

use cadmpeg_core::decode::View;
use cadmpeg_ir::scalar::PositiveReal;

use super::shared_frames::marked_record_reference;
use crate::design::decode::joint_motion::JOINT_TYPE_GUID;
use crate::layout::{
    motion_link_rotation_relation as relation, motion_link_rotation_scope as envelope,
};
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_f3d_native::records::feature::motion_link::{
    DesignLinkedMotions, ROTATE_Z, SCOPE_TYPE, SLIDE_Z,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

const SHORT_PREFIX_LEN: usize = 202;
const SHORT_PREFIX_SHIFT: usize = 4;

pub(super) const RELATION_TYPE: &str = "3A218162-55F3-492E-93A4-390F8A56FBEA";

pub(super) fn read(
    source: View<'_>,
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<DesignLinkedMotions> {
    let has_type = |index: u32, guid: &str, versions: RangeInclusive<u32>| {
        types
            .get(u64::from(index))
            .is_some_and(|(saved_guid, saved_version)| {
                saved_guid.eq_ignore_ascii_case(guid) && versions.contains(&saved_version)
            })
    };
    if scope.kind() != DesignFeatureKind::MotionLink
        || !has_type(scope.record_index, SCOPE_TYPE, 3..=3)
    {
        return None;
    }
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let end = usize::try_from(scope.paired_byte_offset()).ok()?;
    let scope_bytes = source.child(start, end)?.window();
    let index = marked_record_reference(scope_bytes, envelope::RELATION)?;
    if Some(index) != scope.record_index.checked_sub(1) || !has_type(index, RELATION_TYPE, 2..=2) {
        return None;
    }
    let mut matched = None;
    for (length, shift) in [
        (relation::LEN, 0_usize),
        (SHORT_PREFIX_LEN, SHORT_PREFIX_SHIFT),
    ] {
        let Some(relation_start) = start.checked_sub(length) else {
            continue;
        };
        if records
            .offsets(index)
            .binary_search(&relation_start)
            .is_ok()
        {
            matched = Some((relation_start, shift));
            break;
        }
    }
    let (relation_start, shift) = matched?;
    let field = |offset: usize| offset.checked_sub(shift);
    let bytes = source.child(relation_start, start)?.window();
    if View::u32_le_at(bytes, relation::PARENT_COUNT)? != 2 {
        return None;
    }
    let first = marked_record_reference(bytes, relation::FIRST_PARENT)?;
    let second = marked_record_reference(bytes, relation::SECOND_PARENT)?;
    if first == second
        || ![first, second]
            .into_iter()
            .all(|index| has_type(index, JOINT_TYPE_GUID, 5..=6))
        || marked_record_reference(bytes, field(relation::FIRST_JOINT)?)? != first
        || marked_record_reference(bytes, field(relation::SECOND_JOINT)?)? != second
        || View::u64_le_at(bytes, field(relation::PHASE)?)? != 0
        || bytes.get(field(relation::ZERO_RUN)?..field(relation::FIRST_VALUE)?)?
            != relation::ZERO_RUN_VALUE
    {
        return None;
    }
    let reversed = match bytes.get(field(relation::REVERSED)?)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let freedoms = [
        View::u32_le_at(bytes, field(relation::FIRST_AXIS)?)?,
        View::u32_le_at(bytes, field(relation::SECOND_AXIS)?)?,
    ];
    if !freedoms
        .iter()
        .all(|freedom| matches!(*freedom, ROTATE_Z | SLIDE_Z))
    {
        return None;
    }
    let first_value = PositiveReal::new(View::f64_le_at(bytes, field(relation::FIRST_VALUE)?)?)?;
    let second_value = PositiveReal::new(View::f64_le_at(bytes, field(relation::SECOND_VALUE)?)?)?;
    let link = DesignLinkedMotions {
        joints: [first, second],
        freedoms,
        values: [first_value, second_value],
        reversed,
    };
    link.is_valid().then_some(link)
}
