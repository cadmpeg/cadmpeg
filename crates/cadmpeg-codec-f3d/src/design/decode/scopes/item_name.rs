// SPDX-License-Identifier: Apache-2.0
//! The name in the relation record of an assembly item: a joint record, a
//! motion-link relation, or a constraint set.

use cadmpeg_core::decode::{u64_from_index, View};

use super::as_built_joint_code::{after_properties, members, word};
use super::assembly_operand_paths::StreamTypes;
use super::shared_frames::marked_record_reference;
use crate::bytes::{local_reference_target, lp_utf16_bounded, TYPED_LOCAL_REFERENCE_LEN};
use crate::design::assembly::separate_joint;
use crate::design::decode::joint_motion::entries::skip_reference;
use crate::layout::{
    geometric_relationship_scope_prologue as constraint_scope,
    motion_link_rotation_scope as motion_link,
};
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::geometric_relationship::CONSTRAINT_COUNT_LIMIT;
use crate::records::feature::item_name::{DesignItemName, DesignRelationKind};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::Located;

const CONSTRAINT_SET_TYPE: &str = "B28DF3D0-D15C-42DE-A8BF-5D41200CDC00";
const MARKED_REFERENCE_LEN: usize = 11;
const NAME_UNITS: usize = 256;

/// The name that the relation record of `scope` stores, or its kind and
/// ordinal.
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
            // The constraints, then the scope.
            for _ in 0..view.u32_le()? {
                skip_reference(record, &mut view)?;
            }
            skip_reference(record, &mut view)?;
            numbered(DesignRelationKind::ConstraintSet, word(&mut view)?)
        }
        _ => None,
    }
}

/// `None` for the ordinals that number no relation.
fn numbered(relation: DesignRelationKind, ordinal: Located<u32>) -> Option<DesignItemName> {
    (!matches!(ordinal.value, 0 | u32::MAX))
        .then_some(DesignItemName::Numbered { relation, ordinal })
}

fn has_type(types: &StreamTypes<'_>, index: u32, guid: &str, version: u32) -> Option<()> {
    let (stored, stored_version) = types.get(&u64::from(index))?;
    (stored.eq_ignore_ascii_case(guid) && *stored_version == version).then_some(())
}

fn scope_bytes<'a>(bytes: &'a [u8], scope: &DesignParameterScope) -> Option<&'a [u8]> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let end = usize::try_from(scope.paired_byte_offset()).ok()?;
    bytes.get(start..end)
}

/// The bytes up to the end of the record `index`.
fn record<'a>(bytes: &'a [u8], records: &IndexedRecordOffsets, index: u32) -> Option<&'a [u8]> {
    let start = *records.offsets(index).first()?;
    bytes.get(..records.next_offset(start + 1).unwrap_or(bytes.len()))
}

/// The constraint-set record that the prologue of a constraint scope names
/// after its counted relations and its two counted operand locators.
fn constraint_set(scope: &[u8]) -> Option<u32> {
    let relations =
        usize::try_from(View::u32_le_at(scope, constraint_scope::RELATION_COUNT)?).ok()?;
    if !(1..=CONSTRAINT_COUNT_LIMIT).contains(&relations) {
        return None;
    }
    let operands = constraint_scope::LEN + relations * MARKED_REFERENCE_LEN;
    if View::u32_le_at(scope, operands)? != 2 {
        return None;
    }
    marked_record_reference(
        scope,
        operands + size_of::<u32>() + 2 * MARKED_REFERENCE_LEN,
    )
}

/// The nonempty name that ends `record`: LP-UTF16 text, a zero byte, and the
/// reference to the joint list of the component, or a null reference.
fn last_name(record: &[u8]) -> Option<Located<String>> {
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
    // The high half of the count is zero, and no unit of a name is.
    let (units, count_at) = (0..=NAME_UNITS).find_map(|units| {
        let at = end.checked_sub(size_of::<u32>() + 2 * units)?;
        (usize::try_from(View::u32_le_at(record, at)?).ok() == Some(units)).then_some((units, at))
    })?;
    if units == 0 {
        return None;
    }
    let (name, _) = lp_utf16_bounded(record, count_at, units..=units)?;
    (!name.trim().is_empty() && !name.chars().any(char::is_control)).then_some(Located {
        value: name,
        offset: u64_from_index(count_at + size_of::<u32>()),
    })
}

#[cfg(test)]
mod tests;
