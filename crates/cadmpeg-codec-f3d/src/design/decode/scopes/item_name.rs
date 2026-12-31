// SPDX-License-Identifier: Apache-2.0
//! The name in the relation record of an assembly item: a joint record, a
//! motion-link relation, or a constraint set.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{u64_from_index, View};

use super::as_built_joint_code::{after_properties, members, word};
use super::shared_frames::marked_record_reference;
use crate::design::assembly::separate_joint;
use crate::design::decode::joint_motion::entries::skip_reference;
use crate::design::decode::meta::StreamTypes;
use crate::layout::{
    geometric_relationship_scope_prologue as constraint_scope,
    motion_link_rotation_scope as motion_link,
};
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_f3d_native::bytes::{
    local_reference_target, lp_utf16_bounded, TYPED_LOCAL_REFERENCE_LEN,
};
use cadmpeg_f3d_native::records::feature::geometric_relationship::CONSTRAINT_COUNT_LIMIT;
use cadmpeg_f3d_native::records::feature::item_name::{DesignItemName, DesignRelationKind};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::identity::Located;

const CONSTRAINT_SET_TYPE: &str = "B28DF3D0-D15C-42DE-A8BF-5D41200CDC00";
const MARKED_REFERENCE_LEN: usize = 11;
const NAME_UNITS: usize = 256;

pub(super) fn read(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
) -> Option<DesignItemName> {
    match scope.kind() {
        DesignFeatureKind::Assemble | DesignFeatureKind::AsBuilt => {
            let joint = separate_joint::joint_record(scope)?;
            let members = members(bytes, records, joint, types)?;
            if let Some(name) = last_name(record(bytes, records, joint)?) {
                return Some(DesignItemName::Stored(name));
            }
            numbered(
                DesignRelationKind::of_joint_code(members.code.value)?,
                members.ordinal?,
            )
        }
        DesignFeatureKind::MotionLink => {
            let relation =
                marked_record_reference(scope_bytes(bytes, scope)?, motion_link::RELATION)?;
            has_type(types, relation, super::motion_link::RELATION_TYPE, 2)?;
            let (_, mut view) = after_properties(bytes, records, relation)?;
            numbered(DesignRelationKind::MotionLink, word(&mut view)?)
        }
        DesignFeatureKind::GeometricRelationship => {
            let set = constraint_set(scope_bytes(bytes, scope)?)?;
            has_type(types, set, CONSTRAINT_SET_TYPE, 1)?;
            if let Some(name) = last_name(record(bytes, records, set)?) {
                return Some(DesignItemName::Stored(name));
            }
            let (record, mut view) = after_properties(bytes, records, set)?;
            for _ in 0..view.u32_le()? {
                skip_reference(record, &mut view)?;
            }
            skip_reference(record, &mut view)?;
            numbered(DesignRelationKind::ConstraintSet, word(&mut view)?)
        }
        _ => None,
    }
}

fn numbered(relation: DesignRelationKind, ordinal: Located<u32>) -> Option<DesignItemName> {
    (!matches!(ordinal.value, 0 | u32::MAX))
        .then_some(DesignItemName::Numbered { relation, ordinal })
}

fn has_type(types: &StreamTypes<'_>, index: u32, guid: &str, version: u32) -> Option<()> {
    let (stored, stored_version) = types.get(u64::from(index))?;
    (stored.eq_ignore_ascii_case(guid) && stored_version == version).then_some(())
}

fn scope_bytes<'a>(bytes: &'a [u8], scope: &DesignParameterScope) -> Option<&'a [u8]> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let end = usize::try_from(scope.paired_byte_offset()).ok()?;
    bytes.get(start..end)
}

/// The record `index` and its byte offset in the stream.
fn record<'a>(
    bytes: &'a [u8],
    records: &IndexedRecordOffsets,
    index: u32,
) -> Option<(usize, &'a [u8])> {
    let start = *records.offsets(index).first()?;
    let end = records
        .next_offset(start.checked_add(1)?)
        .unwrap_or(bytes.len());
    Some((start, bytes.get(start..end)?))
}

fn constraint_set(scope: &[u8]) -> Option<u32> {
    let relations =
        usize::try_from(View::u32_le_at(scope, constraint_scope::RELATION_COUNT)?).ok()?;
    if !(1..=CONSTRAINT_COUNT_LIMIT).contains(&relations) {
        return None;
    }
    let operands = relations
        .checked_mul(MARKED_REFERENCE_LEN)?
        .checked_add(constraint_scope::LEN)?;
    if View::u32_le_at(scope, operands)? != 2 {
        return None;
    }
    marked_record_reference(
        scope,
        operands.checked_add(const { size_of::<u32>() + 2 * MARKED_REFERENCE_LEN })?,
    )
}

/// The nonempty name that ends `record`: LP-UTF16 text, a zero byte, and the
/// reference to the joint list of the component, or a null reference.
fn last_name((start, record): (usize, &[u8])) -> Option<Located<String>> {
    let at = |len: usize| record.len().checked_sub(len);
    let list = at(TYPED_LOCAL_REFERENCE_LEN)
        .filter(|at| local_reference_target(record, *at, true).is_some())
        .or_else(|| {
            at(MARKED_REFERENCE_LEN)
                .filter(|at| local_reference_target(record, *at, false).is_some())
        })
        .or_else(|| at(1).filter(|at| record.get(*at) == Some(&0)))?;
    let end = list.checked_sub(1)?;
    if record.get(end) != Some(&0) {
        return None;
    }
    let mut found = None;
    for units in 0_usize..=NAME_UNITS {
        let len = units.checked_mul(2)?.checked_add(size_of::<u32>())?;
        let Some(at) = end.checked_sub(len) else {
            break;
        };
        if View::u32_le_at(record, at).and_then(|value| usize::try_from(value).ok()) == Some(units)
        {
            found = Some((units, at));
            break;
        }
    }
    let (units, count_at) = found?;
    if units == 0 {
        return None;
    }
    let (name, _) = lp_utf16_bounded(record, count_at, units..=units)?;
    (!name.trim().is_empty() && !name.chars().any(char::is_control)).then_some(Located {
        value: name,
        offset: u64_from_index(start.checked_add(count_at)?.checked_add(size_of::<u32>())?),
    })
}
