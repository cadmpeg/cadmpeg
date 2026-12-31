// SPDX-License-Identifier: Apache-2.0
//! Extrude face roles and body target groups.

use super::construction_groups::{extrude_operand_role, PendingExtrudeRole};
use crate::design::extrude_travel::{start_group_unclosed, LimitGroups};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudePrologue, DesignExtrudeStart,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandRole,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::{
    DesignExtrudeFaceEncoding, DesignExtrudeFaceRole, DesignOperandRole,
};
use std::collections::HashSet;

fn terminations(extent: DesignExtrudeExtent) -> usize {
    match extent {
        DesignExtrudeExtent::OneSidedToFace
        | DesignExtrudeExtent::TwoSidedDistanceToFace
        | DesignExtrudeExtent::TwoSidedDistanceToFaceControlOne
        | DesignExtrudeExtent::TwoSidedTargetToDistanceOptionZero
        | DesignExtrudeExtent::TwoSidedThroughAllToFace => 1,
        DesignExtrudeExtent::TwoSidedToFaces
        | DesignExtrudeExtent::TwoSidedToTargetsOptionZero
        | DesignExtrudeExtent::TwoSidedToTargetsOptionTwo => 2,
        DesignExtrudeExtent::OneSidedDistance
        | DesignExtrudeExtent::TwoSidedDistance
        | DesignExtrudeExtent::TwoSidedThroughAll
        | DesignExtrudeExtent::TwoSidedDistanceThroughAll
        | DesignExtrudeExtent::TwoSidedThroughAllDistance
        | DesignExtrudeExtent::SymmetricDistance
        | DesignExtrudeExtent::SymmetricThroughAll
        | DesignExtrudeExtent::OneSidedThroughNext
        | DesignExtrudeExtent::OneSidedThroughAll => 0,
    }
}

pub(in crate::design) fn assign_extrude_face_roles(
    scope: &DesignParameterScope,
    groups: &mut [DesignConstructionOperandGroup],
    seventh_slot_record_index: Option<u32>,
) {
    let face_group_count = groups
        .iter()
        .filter(|group| {
            matches!(
                extrude_operand_role(scope, group.role()),
                Some(PendingExtrudeRole::Faces(_))
            )
        })
        .count();
    let extent = scope
        .extrude_prologue()
        .and_then(DesignExtrudePrologue::extent);
    let start_group_absent = face_group_count == 1
        && groups.iter().any(|group| {
            matches!(
                extrude_operand_role(scope, group.role()),
                Some(PendingExtrudeRole::Faces(_))
            ) && Some(group.record_index) == seventh_slot_record_index
                && match extent {
                    Some(DesignExtrudeExtent::OneSidedToFace) => true,
                    Some(DesignExtrudeExtent::OneSidedThroughAll) => {
                        group.role() == DesignOperandRole::ROLE_0X5
                    }
                    _ => false,
                }
        });
    let start_unclosed = groups
        .iter()
        .find(|group| {
            matches!(
                extrude_operand_role(scope, group.role()),
                Some(PendingExtrudeRole::Faces(_))
            )
        })
        .is_some_and(|group| start_group_unclosed(scope, group, groups.iter()))
        && scope
            .extrude_prologue()
            .and_then(DesignExtrudePrologue::extent)
            .is_some_and(|extent| face_group_count <= terminations(extent));
    let mut face_groups =
        groups
            .iter_mut()
            .filter_map(|group| match extrude_operand_role(scope, group.role()) {
                Some(PendingExtrudeRole::Faces(encoding)) => Some((group, encoding)),
                _ => None,
            });
    if !start_group_absent
        && !start_unclosed
        && scope.extrude_prologue().map(DesignExtrudePrologue::start)
            == Some(DesignExtrudeStart::FromFace)
    {
        if let Some((group, encoding)) = face_groups.next() {
            group.operand_role = DesignConstructionOperandRole::ExtrudeFaces {
                encoding,
                usage: DesignExtrudeFaceRole::Start,
            };
        }
    }
    for (group, encoding) in face_groups {
        group.operand_role = DesignConstructionOperandRole::ExtrudeFaces {
            encoding,
            usage: DesignExtrudeFaceRole::Termination,
        };
    }
}

pub(crate) fn restore_extrude_start_groups<'a>(
    scopes: &[DesignParameterScope],
    groups: &mut [DesignConstructionOperandGroup],
    selections: impl Iterator<Item = (&'a str, u32, u32)>,
) {
    let started = groups
        .iter()
        .filter(|group| group.extrude_face_role() == Some(DesignExtrudeFaceRole::Start))
        .map(|group| (native_stream(&group.id), group.scope_record_index))
        .collect::<HashSet<_>>();
    let without_start = scopes
        .iter()
        .filter(|scope| {
            scope.extrude_prologue().is_some_and(|prologue| {
                prologue.start() == DesignExtrudeStart::FromFace
                    && prologue.extent() == Some(DesignExtrudeExtent::OneSidedThroughAll)
            })
        })
        .map(|scope| (native_stream(&scope.id), scope.record_index))
        .filter(|scope| !started.contains(scope))
        .collect::<HashSet<_>>();
    if without_start.is_empty() {
        return;
    }
    let selecting = selections
        .map(|(id, scope, group)| (native_stream(id), scope, group))
        .collect::<HashSet<_>>();
    for group in groups {
        let stream = native_stream(&group.id);
        if let DesignConstructionOperandRole::ExtrudeFaces {
            encoding: DesignExtrudeFaceEncoding::SelectedStart,
            usage: usage @ DesignExtrudeFaceRole::Termination,
        } = &mut group.operand_role
        {
            if without_start.contains(&(stream, group.scope_record_index))
                && selecting.contains(&(stream, group.scope_record_index, group.record_index))
            {
                *usage = DesignExtrudeFaceRole::Start;
            }
        }
    }
}

pub(crate) fn allows_slotted_extrude_face_targets(scope: &DesignParameterScope) -> bool {
    matches!(
        scope.extrude_prologue(),
        Some(DesignExtrudePrologue::ReferenceAware {
            common: cadmpeg_f3d_native::records::feature::extrude::ExtrudeShiftedCommon {
                start: DesignExtrudeStart::ProfilePlane,
                solid_operation: true,
                ..
            },
            extent: DesignExtrudeExtent::TwoSidedToTargetsOptionZero,
            first_side_target_ordinal: None,
            ..
        })
    )
}

pub(in crate::design) fn assign_slotted_extrude_face_targets(
    scope: &DesignParameterScope,
    groups: &mut [DesignConstructionOperandGroup],
    slots: Option<[Option<u32>; 7]>,
) {
    let Some([None, None, None, Some(_), Some(second), Some(_), Some(first)]) = slots else {
        return;
    };
    if first == second || !allows_slotted_extrude_face_targets(scope) {
        return;
    }
    let mut targets = groups
        .iter_mut()
        .filter(|group| group.role() == DesignOperandRole::ROLE_0X5);
    let (Some(first_group), Some(second_group), None) =
        (targets.next(), targets.next(), targets.next())
    else {
        return;
    };
    if first_group.record_index == first
        && second_group.record_index == second
        && first_group.scope_reference_ordinal < second_group.scope_reference_ordinal
        && first_group.members().len() == 1
        && second_group.members().len() == 1
    {
        for group in [first_group, second_group] {
            group.operand_role = DesignConstructionOperandRole::ExtrudeFaces {
                encoding: DesignExtrudeFaceEncoding::SelectedStart,
                usage: DesignExtrudeFaceRole::Termination,
            };
        }
    }
}

/// Whether the first of two sides that end at targets names no target group: the
/// seventh slot is absent, no group holds a shape target, and the fifth slot names
/// the one termination group.
pub(in crate::design) fn first_target_is_absent(
    scope: &DesignParameterScope,
    groups: &[DesignConstructionOperandGroup],
    slots: Option<[Option<u32>; 7]>,
) -> bool {
    let Some([_, _, _, _, Some(second), _, None]) = slots else {
        return false;
    };
    let mut ends = groups
        .iter()
        .filter(|group| group.extrude_face_role() == Some(DesignExtrudeFaceRole::Termination));
    scope
        .extrude_prologue()
        .and_then(DesignExtrudePrologue::extent)
        .is_some_and(|extent| {
            matches!(
                extent,
                DesignExtrudeExtent::TwoSidedToFaces
                    | DesignExtrudeExtent::TwoSidedToTargetsOptionZero
                    | DesignExtrudeExtent::TwoSidedToTargetsOptionTwo
            )
        })
        && !groups.iter().any(LimitGroups::shape)
        && ends.next().map(|group| group.record_index) == Some(second)
        && ends.next().is_none()
}

/// Return the Extrude groups that select bodies to their source role.
///
/// A start-from-face Extrude reads every `0x5` group after the first as a
/// termination face run. A `0x5` group whose members are all body recipe
/// operands selects bodies, not faces, so it is not a face run.
pub(crate) fn release_extrude_body_target_groups(
    groups: &mut [DesignConstructionOperandGroup],
    operands: &[DesignBodyRecipeOperand],
) {
    let members = operands
        .iter()
        .filter_map(|operand| {
            Some((
                native_stream(&operand.id),
                operand.scope_record_index,
                operand.owner.group()?,
                operand.record_index(),
            ))
        })
        .collect::<HashSet<_>>();
    for group in groups.iter_mut() {
        let DesignConstructionOperandRole::ExtrudeFaces {
            encoding: DesignExtrudeFaceEncoding::SelectedStart,
            usage: DesignExtrudeFaceRole::Termination,
        } = group.operand_role
        else {
            continue;
        };
        let stream = native_stream(&group.id);
        let selects_bodies = !group.members().is_empty()
            && (0..).zip(group.members()).all(|(ordinal, member)| {
                members.contains(&(
                    stream,
                    group.scope_record_index,
                    (group.record_index, ordinal),
                    member.value,
                ))
            });
        if selects_bodies {
            group.operand_role = DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X5);
        }
    }
}
