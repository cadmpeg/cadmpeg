// SPDX-License-Identifier: Apache-2.0
//! The one specification that the prefix of a version-0 `Chamfer` scope stores.

use super::chamfer_set::spec_owners;
use crate::bytes::{take_reference, Reference};
use crate::design::{design_feature_family, DesignFeatureFamily};
use crate::ids::native_stream;
use crate::layout::chamfer_scope_prologue as prologue;
use crate::records::feature::chamfer_set::{DesignChamferSetSpec, DesignChamferSpecification};
use crate::records::feature::scope::DesignParameterScope;
use crate::records::parameters::DesignParameterOwner;
use cadmpeg_core::decode::View;

const ENTITY_GUID_CODE_UNITS: u32 = 36;

/// The specification of `scope`: its kind, three nullable owner references,
/// and its group.
pub(super) fn chamfer_specification(
    bytes: &[u8],
    scope: &DesignParameterScope,
    parameter_owners: &[DesignParameterOwner],
) -> Option<DesignChamferSpecification> {
    if design_feature_family(&scope.kind()) != Some(DesignFeatureFamily::Chamfer) {
        return None;
    }
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let end = start.checked_add(usize::try_from(scope.frame_length()).ok()?)?;
    let frame = bytes.get(start..end)?;
    if frame.get(prologue::ZERO_RUN_9..prologue::PROLOGUE_BYTE)? != [0; 9] {
        return None;
    }
    let mut cursor = match *frame.get(prologue::PROLOGUE_BYTE)? {
        0 => prologue::LEN,
        1 if View::u32_le_at(frame, prologue::LEN)? == 0 => prologue::LEN + 4,
        _ => return None,
    };
    let kind = View::u32_le_at(frame, cursor)?;
    if *frame.get(cursor + 4)? != 1 {
        return None;
    }
    cursor += 5;
    let mut owner = || match take_reference(frame, &mut cursor)? {
        Reference::Null => Some(None),
        reference => u32::try_from(reference.into_local()?.0).ok().map(Some),
    };
    let spec = match (kind, [owner()?, owner()?, owner()?]) {
        (1, [Some(distance_owner_record_index), None, None]) => {
            DesignChamferSetSpec::EqualDistance {
                distance_owner_record_index,
            }
        }
        (2, [Some(first_owner_record_index), Some(second_owner_record_index), None]) => {
            DesignChamferSetSpec::TwoDistances {
                first_owner_record_index,
                second_owner_record_index,
            }
        }
        (3, [Some(distance_owner_record_index), None, Some(angle_owner_record_index)]) => {
            DesignChamferSetSpec::DistanceAngle {
                distance_owner_record_index,
                angle_owner_record_index,
            }
        }
        _ => return None,
    };
    if View::u32_le_at(frame, cursor)? != 1 {
        return None;
    }
    cursor += 4;
    let (group, _) = take_reference(frame, &mut cursor)?.into_local()?;
    let specification = DesignChamferSpecification {
        spec,
        group_record_index: u32::try_from(group).ok()?,
    };
    (View::u32_le_at(frame, cursor)? == ENTITY_GUID_CODE_UNITS
        && fits_scope(scope, &specification, parameter_owners))
    .then_some(specification)
}

/// Whether the group of `specification` is a member of the reference table of
/// `scope`, the specification names every parameter owner of the scope, and it
/// names no other record than these owners and, where no owner has the record
/// index, members of that table.
pub(crate) fn fits_scope(
    scope: &DesignParameterScope,
    specification: &DesignChamferSpecification,
    parameter_owners: &[DesignParameterOwner],
) -> bool {
    let stream = native_stream(&scope.id);
    let named = spec_owners(specification.spec);
    let is_member = |record_index: u32| {
        scope
            .reference_members()
            .values()
            .any(|member| *member == record_index)
    };
    let owners = parameter_owners
        .iter()
        .filter(|owner| native_stream(owner.id()) == stream);
    let belongs = |record_index: u32| {
        owners
            .clone()
            .find(|owner| owner.record_index() == record_index)
            .map_or_else(
                || is_member(record_index),
                |owner| owner.scope_record_index() == scope.record_index,
            )
    };
    is_member(specification.group_record_index)
        && named.into_iter().flatten().all(belongs)
        && owners
            .clone()
            .filter(|owner| owner.scope_record_index() == scope.record_index)
            .all(|owner| named.contains(&Some(owner.record_index())))
}

#[cfg(test)]
mod tests;
