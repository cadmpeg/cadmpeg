// SPDX-License-Identifier: Apache-2.0
//! Exact path-feature construction scopes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::fixed_parameters::{revolve_angle_owner, RevolveAngleRule};
use super::parameter_scope::{parameter_scope_label_bytes, parameter_scope_payload_length};
use super::shared_frames::exact_fixed_scalar;
use super::shared_frames::extrude_operation_at;
use super::shared_frames::marked_record_reference;
use super::shared_frames::MARKED_REFERENCE_LEN;
use crate::design::design_feature_family;
use crate::design::DesignFeatureFamily;
use crate::layout::compact_loft_operation_prefix as compact_loft;
use crate::layout::compact_sweep_prologue as compact_sweep;
use crate::layout::direction_pair_revolve_scope_frame as direction_pair_revolve;
use crate::layout::loft_rail_list_trailer as loft_trailer;
use crate::layout::loft_scope_body_head as loft_body;
use crate::layout::loft_scope_body_short_end as loft_short_end;
use crate::layout::marked_symmetric_revolve_prologue as marked_symmetric;
use crate::layout::marked_to_object_revolve_prologue as marked_to_object;
use crate::layout::marker_one_revolve_prologue as revolve;
use crate::layout::one_flag_loft_operation_prefix as one_flag_loft;
use crate::layout::referenced_angle_revolve_prologue as referenced_revolve;
use crate::layout::short_six_lane_sweep_controls as short_sweep;
use crate::layout::six_lane_sweep_controls as six_lane_sweep;
use crate::layout::standard_loft_operation_prefix as standard_loft;
use crate::layout::standard_sweep_prologue as standard_sweep;
use crate::layout::three_flag_compact_loft_operation_prefix as three_flag_compact_loft;
use crate::layout::three_flag_standard_loft_operation_prefix as three_flag_standard_loft;
use crate::layout::two_flag_loft_operation_prefix as two_flag_loft;
use crate::layout::two_lane_sweep_controls as two_lane_sweep;
use crate::layout::two_sided_revolve_prologue as two_sided_revolve;
use crate::layout::typed_unmarked_u32_one_revolve_scope_frame as typed_unmarked_u32_one;
use crate::layout::unmarked_referenced_angle_revolve_prologue as unmarked_revolve;
use crate::layout::unmarked_symmetric_revolve_prologue as unmarked_symmetric;
use crate::layout::unmarked_to_object_revolve_prologue as unmarked_to_object;
use crate::layout::unmarked_u32_one_revolve_scope_frame as unmarked_u32_one;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::bytes::empty_prologue_end;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::path_features;
use cadmpeg_f3d_native::records::feature::path_features::{
    DesignPathFeatureConstruction, DesignSweepBodyForm as SweepForm,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::identity::{located_references_at, Located};
use cadmpeg_f3d_native::records::parameters::DesignParameterOwner;

#[derive(Clone, Copy)]
enum ToObjectPrologue {
    Marked,
    Unmarked,
}

struct TwoAnglePrologue {
    operation: usize,
    extent_kind: usize,
    direction_kind: usize,
    project_axis: Option<usize>,
    solid: usize,
    symmetric: usize,
    two_sides: usize,
    opposite_reference: usize,
    angle_reference: usize,
}

const MARKED_TWO_ANGLES: TwoAnglePrologue = TwoAnglePrologue {
    operation: two_sided_revolve::OPERATION,
    extent_kind: two_sided_revolve::EXTENT_KIND,
    direction_kind: two_sided_revolve::DIRECTION_KIND,
    project_axis: Some(two_sided_revolve::PROJECT_AXIS),
    solid: two_sided_revolve::SOLID,
    symmetric: two_sided_revolve::SYMMETRIC,
    two_sides: two_sided_revolve::TWO_SIDES,
    opposite_reference: two_sided_revolve::OPPOSITE_ANGLE_REFERENCE_MARKER,
    angle_reference: two_sided_revolve::ANGLE_REFERENCE_MARKER,
};

const MARKED_SYMMETRIC: TwoAnglePrologue = TwoAnglePrologue {
    operation: marked_symmetric::OPERATION,
    extent_kind: marked_symmetric::EXTENT_KIND,
    direction_kind: marked_symmetric::DIRECTION_KIND,
    project_axis: None,
    solid: marked_symmetric::SOLID,
    symmetric: marked_symmetric::SYMMETRIC,
    two_sides: marked_symmetric::TWO_SIDES,
    opposite_reference: marked_symmetric::OPPOSITE_ANGLE_REFERENCE_MARKER,
    angle_reference: marked_symmetric::ANGLE_REFERENCE_MARKER,
};

const UNMARKED_SYMMETRIC: TwoAnglePrologue = TwoAnglePrologue {
    operation: unmarked_symmetric::OPERATION,
    extent_kind: unmarked_symmetric::EXTENT_KIND,
    direction_kind: unmarked_symmetric::DIRECTION_KIND,
    project_axis: Some(unmarked_symmetric::PROJECT_AXIS),
    solid: unmarked_symmetric::SOLID,
    symmetric: unmarked_symmetric::SYMMETRIC,
    two_sides: unmarked_symmetric::TWO_SIDES,
    opposite_reference: unmarked_symmetric::OPPOSITE_ANGLE_REFERENCE,
    angle_reference: unmarked_symmetric::ANGLE_REFERENCE,
};

const UNMARKED_SYMMETRIC_LENGTH: u64 = 400;

const UNMARKED_SYMMETRIC_NULL_SLOT_LENGTH: u64 = 390;

fn joins_cuts_or_intersects(bytes: &[u8], at: usize) -> bool {
    extrude_operation_at(bytes, at)
        .is_some_and(|operation| operation != DesignExtrudeOperation::NewBody)
}

fn two_angle_prologue(
    bytes: &[u8],
    scope: &DesignParameterScope,
    start: usize,
) -> Option<TwoAnglePrologue> {
    let at = |delta: usize| start.checked_add(delta);
    match (
        one_body_revolve_length(bytes, scope)?,
        scope.reference_members().len(),
    ) {
        (372, 7)
            if bytes.get(at(two_sided_revolve::MARKER)?) == Some(&1)
                && View::u32_le_at(bytes, at(two_sided_revolve::ZERO_VALUE)?) == Some(0) =>
        {
            Some(MARKED_TWO_ANGLES)
        }
        (388, 9)
            if bytes.get(at(marked_symmetric::MARKER)?) == Some(&1)
                && View::u32_le_at(bytes, at(marked_symmetric::ZERO_VALUE)?) == Some(0)
                && joins_cuts_or_intersects(bytes, at(marked_symmetric::OPERATION)?)
                && bytes.get(at(marked_symmetric::SYMMETRIC)?) == Some(&1) =>
        {
            Some(MARKED_SYMMETRIC)
        }
        (length @ (UNMARKED_SYMMETRIC_LENGTH | UNMARKED_SYMMETRIC_NULL_SLOT_LENGTH), 9)
            if (length == UNMARKED_SYMMETRIC_NULL_SLOT_LENGTH
                || tail_second_reference(bytes, scope).is_some())
                && bytes
                    .get(at(unmarked_symmetric::ZERO_RUN)?..at(unmarked_symmetric::OPERATION)?)
                    == Some(&[0; 10])
                && joins_cuts_or_intersects(bytes, at(unmarked_symmetric::OPERATION)?)
                && bytes.get(at(unmarked_symmetric::SYMMETRIC)?)
                    == Some(&unmarked_symmetric::SYMMETRIC_VALUE) =>
        {
            Some(UNMARKED_SYMMETRIC)
        }
        _ => None,
    }
}

/// A Symmetric or Two Sides fixed-angle `Revolve` scope. The marked form has the
/// frame length and reference count of the 372-byte one-sided form, whose arm
/// refuses it, so this form is tried first.
fn two_sided_revolve_construction(
    bytes: &[u8],
    scope: &DesignParameterScope,
    parameter_owners: &[DesignParameterOwner],
) -> Option<DesignPathFeatureConstruction> {
    if !matches!(
        design_feature_family(&scope.kind()),
        Some(DesignFeatureFamily::Revolve)
    ) {
        return None;
    }
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let at = |delta: usize| start.checked_add(delta);
    let prologue = two_angle_prologue(bytes, scope, start)?;
    let symmetric = match (
        bytes.get(at(prologue.symmetric)?)?,
        bytes.get(at(prologue.two_sides)?)?,
    ) {
        (1, 0) => true,
        (0, 1) => false,
        _ => return None,
    };
    if View::u32_le_at(bytes, at(prologue.extent_kind)?) != Some(2)
        || bytes.get(at(prologue.direction_kind)?) != Some(&0)
        || prologue
            .project_axis
            .is_some_and(|offset| !matches!(at(offset).and_then(|pos| bytes.get(pos)), Some(0 | 1)))
    {
        return None;
    }
    let solid = match bytes.get(at(prologue.solid)?)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let opposite_record_index = marked_record_reference(bytes, at(prologue.opposite_reference)?)?;
    let angle_record_index = marked_record_reference(bytes, at(prologue.angle_reference)?)?;
    let owner = |index, ordinal, rule| {
        revolve_angle_owner(scope, parameter_owners, Some(index), ordinal, rule)
    };
    let angle = owner(angle_record_index, 0, RevolveAngleRule::Positive)?;
    let opposite = owner(opposite_record_index, 1, RevolveAngleRule::Any)?;
    let travel = cadmpeg_ir::scalar::PositiveAngle::new(angle.evaluated_value().get())?;
    // The form without a Project Axis flag stores a full turn as `2π` and zero.
    let full_turn = prologue.project_axis.is_none()
        && opposite.evaluated_value().get() == 0.0
        && cadmpeg_ir::scalar::is_full_turn(
            travel.get(),
            crate::design::geometry::FULL_CIRCLE_SPAN_TOLERANCE,
        );
    if symmetric && !full_turn && angle.evaluated_value() != opposite.evaluated_value() {
        return None;
    }
    if angle.evaluated_value().get() + opposite.evaluated_value().get() <= 0.0 {
        return None;
    }
    let (opposite_angle, second_side) = if full_turn {
        let zero = Located {
            value: opposite_record_index,
            offset: opposite.evaluated_value_offset(),
        };
        (Some(zero), None)
    } else {
        let side = path_features::DesignRevolveSecondSide {
            symmetric,
            angle: cadmpeg_ir::scalar::NonZeroAngle::new(opposite.evaluated_value().get())?,
            angle_record_index: opposite_record_index,
            angle_offset: opposite.evaluated_value_offset(),
        };
        (None, Some(side))
    };
    let operation_offset = at(prologue.operation)?;
    Some(DesignPathFeatureConstruction::Revolve(
        path_features::DesignRevolveConstruction {
            operation: extrude_operation_at(bytes, operation_offset)?,
            operation_offset: u64::try_from(operation_offset).ok()?,
            travel: path_features::DesignRevolveTravel::Angle(travel),
            angle_record_index,
            angle_offset: angle.evaluated_value_offset(),
            opposite_angle,
            second_side,
            solid: Some(solid),
            reversed: false,
        },
    ))
}

const SECOND_REFERENCE_TAIL: u64 = 88;

const SECOND_REFERENCE_PREVIOUS_STATE: u64 = 41;

/// The record that the second marked reference of a scope's 88-byte fixed
/// tail names. The text of a custom label moves the reference.
pub(super) fn tail_second_reference(bytes: &[u8], scope: &DesignParameterScope) -> Option<u64> {
    let label = parameter_scope_label_bytes(scope)?;
    let tail = scope
        .paired_byte_offset()
        .checked_sub(SECOND_REFERENCE_TAIL)?
        .checked_sub(label)?;
    let after_label = tail.checked_add(label)?;
    if scope.feature_ordinal_offset() != tail
        || scope.previous_history_state_id_offset()
            != after_label.checked_add(SECOND_REFERENCE_PREVIOUS_STATE)
    {
        return None;
    }
    let marker = usize::try_from(after_label)
        .ok()?
        .checked_add(super::parameter_scope::FIXED_TAIL_SECOND_REFERENCE)?;
    if bytes.get(marker) != Some(&1)
        || bytes.get(marker.checked_add(9)?..marker.checked_add(11)?) != Some(&[0; 2])
    {
        return None;
    }
    let target = View::u64_le_at(bytes, marker.checked_add(1)?)?;
    (!u32::try_from(target).is_ok_and(|target| scope.names_record(target))).then_some(target)
}

pub(super) fn referenced_revolve_reference_loss(
    bytes: &[u8],
    scope: &DesignParameterScope,
    construction: &path_features::DesignRevolveConstruction,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    if design_feature_family(&scope.kind())? != DesignFeatureFamily::Revolve {
        return None;
    }
    if let path_features::DesignRevolveTravel::ToTargets(targets) = construction.travel {
        let reference_at = usize::try_from(
            targets
                .side_one
                .offset
                .checked_sub(u64::try_from(const { MARKED_REFERENCE_LEN + 1 }).ok()?)?,
        )
        .ok()?;
        let reference = marked_record_reference(bytes, reference_at)?;
        return (Some(reference) != scope.reference_members().values().last().copied())
            .then(|| crate::loss::F3dLossCode::FeatureRevolveLayoutAssumed.note(format!(
                "Revolve scope {} reads the documented to-object fields when the inline scope reference is a non-final member of the ordered reference table.",
                scope.id
            )));
    }
    let length = parameter_scope_payload_length(scope)?;
    let one_body_length = one_body_revolve_length(bytes, scope)?;
    construction.solid?;
    let start = usize::try_from(scope.byte_offset()).ok()?;
    if solid_flag_before_angle(
        bytes,
        start.checked_add(revolve::SOLID)?,
        construction.angle_record_index,
    )
    .is_some()
    {
        return None;
    }
    let operation = construction
        .operation_offset
        .checked_sub(scope.byte_offset())?;
    if matches!(
        (one_body_length, scope.reference_members().len()),
        (350, 6) | (372, 8)
    ) && construction.second_side.is_none()
        && construction.opposite_angle.is_none()
        && matches!(
            &construction.travel,
            path_features::DesignRevolveTravel::Angle(_)
        )
        && usize::try_from(operation).ok() == Some(referenced_revolve::OPERATION)
    {
        return Some(crate::loss::F3dLossCode::FeatureRevolveLayoutAssumed.note(format!(
            "Revolve scope {} reads its {length}-byte frame with the referenced-angle prefix and its exact angle-owner reference; the shorter frame is assumed to use the same operation, angle, and solid fields.",
            scope.id
        )));
    }
    if one_body_length == UNMARKED_SYMMETRIC_NULL_SLOT_LENGTH && construction.second_side.is_some()
    {
        return Some(crate::loss::F3dLossCode::FeatureRevolveLayoutAssumed.note(format!(
            "Revolve scope {} reads its {length}-byte Symmetric frame at the offsets of the {UNMARKED_SYMMETRIC_LENGTH}-byte frame, whose fixed tail stores a second reference (DR-657).",
            scope.id
        )));
    }
    let base_length = match (one_body_length, usize::try_from(operation).ok()?) {
        (361, referenced_revolve::OPERATION) => 351,
        (383, referenced_revolve::OPERATION) => 373,
        (379, unmarked_revolve::OPERATION) => 369,
        _ => return None,
    };
    let target = tail_second_reference(bytes, scope)?;
    Some(crate::loss::F3dLossCode::FeatureRevolveLayoutAssumed.note(format!(
        "Revolve scope {} stores a second tail reference with target {target} in its {length}-byte referenced-angle frame; the decoder reads the other fields at the {base_length}-byte offsets (DR-657).",
        scope.id
    )))
}

const NULL_GUID_UNITS: u32 = 36;

fn revolve_result_body_nodes(bytes: &[u8], scope: &DesignParameterScope) -> Option<u32> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let end = usize::try_from(scope.reference_count_offset()).ok()?;
    if bytes.get(start.checked_add(referenced_revolve::MARKER)?) != Some(&1)
        || extrude_operation_at(bytes, start.checked_add(referenced_revolve::OPERATION)?)
            != Some(DesignExtrudeOperation::NewBody)
    {
        return None;
    }
    let ordered = |at: usize| {
        let target = marked_record_reference(bytes, at)?;
        scope.names_record(target).then_some(())
    };
    let word = |at: usize, value: u32| (View::u32_le_at(bytes, at)? == value).then_some(());
    let slot = |at: usize| {
        if bytes.get(at)? == &0 {
            Some((false, at.checked_add(1)?))
        } else {
            let next = at.checked_add(MARKED_REFERENCE_LEN)?;
            ordered(at).map(|()| (true, next))
        }
    };

    let (opposite_angle, angle_owner) =
        slot(start.checked_add(two_sided_revolve::OPPOSITE_ANGLE_REFERENCE_MARKER)?)?;
    let axis_group = angle_owner.checked_add(MARKED_REFERENCE_LEN)?;
    ordered(axis_group)?;
    let (side_two_target, start_record) = slot(axis_group.checked_add(MARKED_REFERENCE_LEN)?)?;
    ordered(start_record)?;
    let (side_one_target, profile_count) = slot(start_record.checked_add(MARKED_REFERENCE_LEN)?)?;
    if !matches!(
        (
            opposite_angle,
            side_two_target,
            side_one_target,
            scope.reference_members().len()
        ),
        (false, false, false, 6)
            | (true, false, false, 7)
            | (false, false, true, 8)
            | (false, true, true, 10)
    ) {
        return None;
    }
    word(profile_count, 1)?;
    ordered(profile_count.checked_add(4)?)?;
    let zero_word = profile_count.checked_add(const { 4 + MARKED_REFERENCE_LEN })?;
    word(zero_word, 0)?;

    let (nodes, nodes_end) = located_references_at(bytes, zero_word.checked_add(4)?, false)?;
    let guid_text = nodes_end.checked_add(12)?;
    let guid_end = guid_text.checked_add(usize::try_from(NULL_GUID_UNITS).ok()?.checked_mul(2)?)?;
    if guid_end.checked_add(3)? != end {
        return None;
    }
    word(nodes_end, 0)?;
    word(nodes_end.checked_add(4)?, 0)?;
    word(nodes_end.checked_add(8)?, NULL_GUID_UNITS)?;
    u32::try_from(nodes.len()).ok()
}

fn one_body_revolve_length(bytes: &[u8], scope: &DesignParameterScope) -> Option<u64> {
    let length = parameter_scope_payload_length(scope)?;
    let further = revolve_result_body_nodes(bytes, scope)
        .and_then(|count| count.checked_sub(1))
        .map_or(0, u64::from);
    length.checked_sub(further.checked_mul(u64::try_from(MARKED_REFERENCE_LEN).ok()?)?)
}

/// Whether a referenced-angle `Revolve` frame of `length` token-independent
/// bytes and `count` ordered references has the Boolean-operation layout: the
/// 373-byte eight-reference frame, or the 384-byte nine-reference frame that
/// stores one more marked reference in its ordered table.
fn referenced_boolean_revolve_frame(length: u64, count: usize) -> bool {
    matches!((length, count), (373, 8) | (384, 9))
}

struct OneAnglePrologue {
    operation: usize,
    project_axis: usize,
    solid: usize,
    zero_flags: usize,
    angle_reference: usize,
}

const MARKED_ONE_ANGLE: OneAnglePrologue = OneAnglePrologue {
    operation: referenced_revolve::OPERATION,
    project_axis: referenced_revolve::PROJECT_AXIS,
    solid: referenced_revolve::SOLID,
    zero_flags: referenced_revolve::ZERO_FLAGS,
    angle_reference: referenced_revolve::ANGLE_REFERENCE_MARKER,
};

const UNMARKED_ONE_ANGLE: OneAnglePrologue = OneAnglePrologue {
    operation: unmarked_revolve::OPERATION,
    project_axis: unmarked_revolve::PROJECT_AXIS,
    solid: unmarked_revolve::SOLID,
    zero_flags: unmarked_revolve::ZERO_FLAGS,
    angle_reference: unmarked_revolve::ANGLE_REFERENCE,
};

/// The prologue of a referenced-angle frame whose result-body node list
/// directly follows its profile-group reference, without the zero word of the
/// other frames.
fn angle_prologue_before_adjacent_lists(
    bytes: &[u8],
    scope: &DesignParameterScope,
    start: usize,
) -> Option<OneAnglePrologue> {
    let at = |delta: usize| start.checked_add(delta);
    let marked = bytes.get(at(referenced_revolve::MARKER)?) == Some(&1)
        && View::u32_le_at(bytes, at(referenced_revolve::ZERO_VALUE)?) == Some(0)
        && View::u32_le_at(bytes, at(referenced_revolve::EXTENT_KIND)?) == Some(2)
        && matches!(
            bytes.get(at(referenced_revolve::DIRECTION_KIND)?),
            Some(&(0 | 1))
        );
    let unmarked = bytes.get(at(unmarked_revolve::ZERO_RUN)?..at(unmarked_revolve::OPERATION)?)?
        == [0; 10]
        && View::u32_le_at(bytes, at(unmarked_revolve::EXTENT_KIND)?)
            == Some(unmarked_revolve::EXTENT_KIND_VALUE)
        && bytes.get(at(unmarked_revolve::DIRECTION_KIND)?)
            == Some(&unmarked_revolve::DIRECTION_KIND_VALUE);
    let prologue = match (marked, unmarked) {
        (true, false) => MARKED_ONE_ANGLE,
        (false, true) => UNMARKED_ONE_ANGLE,
        _ => return None,
    };
    let ordered = |at: usize| {
        let target = marked_record_reference(bytes, at)?;
        scope
            .names_record(target)
            .then(|| at.checked_add(MARKED_REFERENCE_LEN))?
    };
    let null_slot = |at: usize| (bytes.get(at) == Some(&0)).then(|| at.checked_add(1))?;
    let axis_group = ordered(at(prologue.angle_reference)?)?;
    let start_record = null_slot(ordered(axis_group)?)?;
    let profile_count = null_slot(ordered(start_record)?)?;
    if View::u32_le_at(bytes, profile_count)? != 1 {
        return None;
    }
    let nodes_at = ordered(profile_count.checked_add(4)?)?;
    let (nodes, zero_word) = located_references_at(bytes, nodes_at, false)?;
    if View::u32_le_at(bytes, zero_word)? != 0 {
        return None;
    }
    let (body_groups, guid) = located_references_at(bytes, zero_word.checked_add(4)?, false)?;
    let guid_end = guid
        .checked_add(4)?
        .checked_add(usize::try_from(NULL_GUID_UNITS).ok()?.checked_mul(2)?)?;
    let new_body =
        extrude_operation_at(bytes, at(prologue.operation)?)? == DesignExtrudeOperation::NewBody;
    (View::u32_le_at(bytes, guid)? == NULL_GUID_UNITS
        && guid_end.checked_add(3)? == usize::try_from(scope.reference_count_offset()).ok()?
        && nodes.is_empty() != new_body
        && body_groups.len() == usize::from(!new_body))
    .then_some(prologue)
}

fn referenced_angle_revolve_construction(
    bytes: &[u8],
    scope: &DesignParameterScope,
    parameter_owners: &[DesignParameterOwner],
    start: usize,
) -> Option<path_features::DesignRevolveConstruction> {
    if design_feature_family(&scope.kind())? != DesignFeatureFamily::Revolve {
        return None;
    }
    let at = |delta: usize| start.checked_add(delta);
    let adjacent_lists = angle_prologue_before_adjacent_lists(bytes, scope, start);
    let OneAnglePrologue {
        operation,
        project_axis,
        solid,
        zero_flags,
        angle_reference,
    } = match (
        one_body_revolve_length(bytes, scope)?,
        scope.reference_members().len(),
    ) {
        (length, count)
            if (matches!(
                (
                    length,
                    count,
                    extrude_operation_at(bytes, at(referenced_revolve::OPERATION)?)
                ),
                (350 | 351, 6, Some(DesignExtrudeOperation::NewBody))
            ) || (referenced_boolean_revolve_frame(length, count)
                || (length, count) == (372, 8))
                && joins_cuts_or_intersects(bytes, at(referenced_revolve::OPERATION)?)
                || (length, count) == (361, 6)
                    && extrude_operation_at(bytes, at(referenced_revolve::OPERATION)?)
                        == Some(DesignExtrudeOperation::NewBody)
                    && tail_second_reference(bytes, scope).is_some()
                || (length, count) == (383, 8)
                    && joins_cuts_or_intersects(bytes, at(referenced_revolve::OPERATION)?)
                    && tail_second_reference(bytes, scope).is_some())
                && bytes.get(at(referenced_revolve::MARKER)?) == Some(&1)
                && View::u32_le_at(bytes, at(referenced_revolve::ZERO_VALUE)?) == Some(0)
                && View::u32_le_at(bytes, at(referenced_revolve::EXTENT_KIND)?) == Some(2)
                && matches!(
                    bytes.get(at(referenced_revolve::DIRECTION_KIND)?),
                    Some(&(0 | 1))
                ) =>
        {
            MARKED_ONE_ANGLE
        }
        (length @ (369 | 379), 8)
            if (length == 369 || tail_second_reference(bytes, scope).is_some())
                && bytes
                    .get(at(unmarked_revolve::ZERO_RUN)?..at(unmarked_revolve::OPERATION)?)?
                    == [0; 10]
                && View::u32_le_at(bytes, at(unmarked_revolve::EXTENT_KIND)?)
                    == Some(unmarked_revolve::EXTENT_KIND_VALUE)
                && bytes.get(at(unmarked_revolve::DIRECTION_KIND)?)
                    == Some(&unmarked_revolve::DIRECTION_KIND_VALUE) =>
        {
            UNMARKED_ONE_ANGLE
        }
        _ => adjacent_lists?,
    };
    if !matches!(bytes.get(at(project_axis)?), Some(0 | 1))
        || bytes.get(at(zero_flags)?..at(angle_reference)?)? != [0; 3]
    {
        return None;
    }
    let solid = match bytes.get(at(solid)?)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let angle_record_index = marked_record_reference(bytes, at(angle_reference)?)?;
    let angle = revolve_angle_owner(
        scope,
        parameter_owners,
        Some(angle_record_index),
        0,
        RevolveAngleRule::Any,
    )?;
    // Direction kind 1 is read for a full turn, whose swept solid is the same in each direction (DR-657).
    if bytes.get(at(referenced_revolve::DIRECTION_KIND)?) == Some(&1)
        && !cadmpeg_ir::scalar::is_full_turn(
            angle.evaluated_value().get(),
            crate::design::geometry::FULL_CIRCLE_SPAN_TOLERANCE,
        )
    {
        return None;
    }
    one_sided_revolve(bytes, at(operation)?, angle, Some(solid))
}

/// A one-sided fixed-angle `Revolve`. A negative angle turns the other way.
fn one_sided_revolve(
    bytes: &[u8],
    operation_offset: usize,
    angle: &DesignParameterOwner,
    solid: Option<bool>,
) -> Option<path_features::DesignRevolveConstruction> {
    let (travel, reversed) = signed_travel(angle.evaluated_value().get())?;
    Some(path_features::DesignRevolveConstruction {
        operation: extrude_operation_at(bytes, operation_offset)?,
        operation_offset: u64::try_from(operation_offset).ok()?,
        travel,
        angle_record_index: angle.record_index(),
        angle_offset: angle.evaluated_value_offset(),
        second_side: None,
        opposite_angle: None,
        solid,
        reversed,
    })
}

fn signed_travel(angle: f64) -> Option<(path_features::DesignRevolveTravel, bool)> {
    let travel = cadmpeg_ir::scalar::PositiveAngle::new(angle.abs())?;
    Some((
        path_features::DesignRevolveTravel::Angle(travel),
        angle < 0.0,
    ))
}

/// The solid flag of a one-sided fixed-angle prologue without a Project Axis flag.
/// Zero Symmetric and Two Sides flags, the null opposite-angle slot, and the
/// reference to the angle owner `angle_record_index` follow it.
fn solid_flag_before_angle(bytes: &[u8], at: usize, angle_record_index: u32) -> Option<bool> {
    let solid = match bytes.get(at)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let mut reference = at.checked_add(const { revolve::LEN - revolve::SOLID })?;
    if bytes.get(at.checked_add(1)?..reference)? != [0; 3] {
        return None;
    }
    let (target, _) = cadmpeg_f3d_native::bytes::take_reference(bytes, &mut reference)?.local()?;
    (target == u64::from(angle_record_index)).then_some(solid)
}

/// A typed-reference one-sided fixed-angle `Revolve` scope: the unmarked prologue
/// without a Project Axis flag, with its angle-owner reference in the 51-byte typed spelling. The
/// table of a Boolean operation lists two more references, the body-operand group
/// and its member.
fn typed_unmarked_u32_one_revolve_construction(
    bytes: &[u8],
    scope: &DesignParameterScope,
    parameter_owners: &[DesignParameterOwner],
    start: usize,
) -> Option<path_features::DesignRevolveConstruction> {
    let at = |delta: usize| start.checked_add(delta);
    if design_feature_family(&scope.kind())? != DesignFeatureFamily::Revolve
        || bytes
            .get(at(typed_unmarked_u32_one::ZERO_RUN_10)?..at(typed_unmarked_u32_one::OPERATION)?)
            != Some(&[0; 10])
        || View::u32_le_at(bytes, at(typed_unmarked_u32_one::EXTENT_KIND)?) != Some(2)
        || bytes.get(at(typed_unmarked_u32_one::DIRECTION_KIND)?) != Some(&0)
    {
        return None;
    }
    let operation_offset = at(typed_unmarked_u32_one::OPERATION)?;
    let operation = extrude_operation_at(bytes, operation_offset)?;
    match (
        parameter_scope_payload_length(scope)?,
        scope.reference_members().len(),
    ) {
        (TYPED_UNMARKED_U32_ONE_REVOLVE_LENGTH, 6) => {}
        (TYPED_UNMARKED_U32_ONE_BOOLEAN_REVOLVE_LENGTH, 8)
            if operation != DesignExtrudeOperation::NewBody => {}
        _ => return None,
    }
    let angle_record_index = cadmpeg_f3d_native::bytes::typed_local_reference_target(
        bytes,
        at(typed_unmarked_u32_one::ANGLE_REFERENCE)?,
    )?;
    if !scope.names_record(angle_record_index) {
        return None;
    }
    let angle = revolve_angle_owner(
        scope,
        parameter_owners,
        Some(angle_record_index),
        0,
        RevolveAngleRule::Any,
    )?;
    let solid = solid_flag_before_angle(
        bytes,
        at(typed_unmarked_u32_one::SOLID)?,
        angle_record_index,
    )?;
    one_sided_revolve(bytes, operation_offset, angle, Some(solid))
}

const TYPED_UNMARKED_U32_ONE_REVOLVE_LENGTH: u64 = 900;

const TYPED_UNMARKED_U32_ONE_BOOLEAN_REVOLVE_LENGTH: u64 = 1002;

fn to_object_revolve_construction(
    bytes: &[u8],
    scope: &DesignParameterScope,
    parameter_owners: &[DesignParameterOwner],
    start: usize,
) -> Option<path_features::DesignRevolveConstruction> {
    if design_feature_family(&scope.kind())? != DesignFeatureFamily::Revolve {
        return None;
    }
    let (prologue, two_sided, boolean) = match (
        one_body_revolve_length(bytes, scope)?,
        scope.reference_members().len(),
    ) {
        (383, 8) => (ToObjectPrologue::Marked, false, false),
        (416, 10) => (ToObjectPrologue::Marked, false, true),
        (415, 10) => (ToObjectPrologue::Marked, true, false),
        (433, 12) => (ToObjectPrologue::Unmarked, true, true),
        _ => return None,
    };
    let at = |delta: usize| start.checked_add(delta);
    let (operation, project_axis, solid, zero_flags, owner_reference, axis_reference, side_two_at) =
        match prologue {
            ToObjectPrologue::Marked => {
                if bytes.get(at(marked_to_object::MARKER)?) != Some(&1)
                    || View::u32_le_at(bytes, at(marked_to_object::ZERO_VALUE)?) != Some(0)
                    || View::u32_le_at(bytes, at(marked_to_object::EXTENT_KIND)?)
                        != Some(marked_to_object::EXTENT_KIND_VALUE)
                    || bytes.get(at(marked_to_object::DIRECTION_KIND)?)
                        != Some(&marked_to_object::DIRECTION_KIND_VALUE)
                {
                    return None;
                }
                (
                    marked_to_object::OPERATION,
                    marked_to_object::PROJECT_AXIS,
                    marked_to_object::SOLID,
                    marked_to_object::ZERO_FLAGS,
                    marked_to_object::OWNER_REFERENCE,
                    marked_to_object::AXIS_GROUP_REFERENCE,
                    marked_to_object::SIDE_TWO_TARGET,
                )
            }
            ToObjectPrologue::Unmarked => {
                if bytes
                    .get(at(unmarked_to_object::ZERO_RUN)?..at(unmarked_to_object::OPERATION)?)?
                    != [0; 10]
                    || View::u32_le_at(bytes, at(unmarked_to_object::EXTENT_KIND)?)
                        != Some(unmarked_to_object::EXTENT_KIND_VALUE)
                    || bytes.get(at(unmarked_to_object::DIRECTION_KIND)?)
                        != Some(&unmarked_to_object::DIRECTION_KIND_VALUE)
                {
                    return None;
                }
                (
                    unmarked_to_object::OPERATION,
                    unmarked_to_object::PROJECT_AXIS,
                    unmarked_to_object::SOLID,
                    unmarked_to_object::ZERO_FLAGS,
                    unmarked_to_object::OWNER_REFERENCE,
                    unmarked_to_object::AXIS_GROUP_REFERENCE,
                    unmarked_to_object::SIDE_TWO_TARGET,
                )
            }
        };
    let result_operation = extrude_operation_at(bytes, at(operation)?)?;
    if (result_operation != DesignExtrudeOperation::NewBody) != boolean
        || !matches!(bytes.get(at(project_axis)?), Some(0 | 1))
        || bytes.get(at(zero_flags)?..at(owner_reference)?)? != [0; 3]
    {
        return None;
    }
    let solid = match bytes.get(at(solid)?)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let owner_record_index = marked_record_reference(bytes, at(owner_reference)?)?;
    let owner = revolve_angle_owner(
        scope,
        parameter_owners,
        Some(owner_record_index),
        0,
        RevolveAngleRule::Zero,
    )?;
    let ordinal = |record_index: u32| {
        scope
            .reference_members()
            .values()
            .position(|value| *value == record_index)
    };
    ordinal(marked_record_reference(bytes, at(axis_reference)?)?)?;
    let side_two_at = at(side_two_at)?;
    let (side_two, final_reference_at) = if two_sided {
        let value = marked_record_reference(bytes, side_two_at)?;
        (
            Some(Located {
                value,
                offset: u64::try_from(side_two_at.checked_add(1)?).ok()?,
            }),
            side_two_at.checked_add(MARKED_REFERENCE_LEN)?,
        )
    } else {
        if bytes.get(side_two_at) != Some(&0) {
            return None;
        }
        (None, side_two_at.checked_add(1)?)
    };
    if marked_record_reference(bytes, final_reference_at)
        .is_none_or(|reference| ordinal(reference).is_none())
    {
        return None;
    }
    let side_one_at = final_reference_at.checked_add(MARKED_REFERENCE_LEN)?;
    let side_one = Located {
        value: marked_record_reference(bytes, side_one_at)?,
        offset: u64::try_from(side_one_at.checked_add(1)?).ok()?,
    };
    let side_one_ordinal = ordinal(side_one.value)?;
    if side_two.is_some_and(|side_two| {
        ordinal(side_two.value).is_none_or(|side_two_ordinal| side_two_ordinal >= side_one_ordinal)
    }) {
        return None;
    }
    Some(path_features::DesignRevolveConstruction {
        operation: result_operation,
        operation_offset: u64::try_from(at(operation)?).ok()?,
        travel: path_features::DesignRevolveTravel::ToTargets(
            path_features::DesignRevolveTargets { side_one, side_two },
        ),
        angle_record_index: owner_record_index,
        angle_offset: owner.evaluated_value_offset(),
        second_side: None,
        opposite_angle: None,
        solid: Some(solid),
        reversed: false,
    })
}

fn marker_one_revolve_prologue(bytes: &[u8], scope: &DesignParameterScope, start: usize) -> bool {
    let at = |delta: usize| start.checked_add(delta);
    matches!(scope.reference_members().len(), 6 | 8)
        && at(revolve::MARKER).and_then(|pos| bytes.get(pos)) == Some(&1)
        && at(revolve::ZERO_VALUE).and_then(|pos| View::u32_le_at(bytes, pos)) == Some(0)
        && at(revolve::EXTENT_KIND).and_then(|pos| View::u32_le_at(bytes, pos)) == Some(2)
        && at(revolve::DIRECTION_KIND).and_then(|pos| bytes.get(pos)) == Some(&0)
        && match at(revolve::SOLID).and_then(|pos| View::u32_le_at(bytes, pos)) {
            Some(1) => true,
            Some(0) => at(revolve::SOLID).is_some_and(|solid_at| {
                scope
                    .reference_members()
                    .values()
                    .any(|&member| solid_flag_before_angle(bytes, solid_at, member).is_some())
            }),
            _ => false,
        }
}

pub(super) fn marker_one_revolve_assumed_length(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Option<u64> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let length = parameter_scope_payload_length(scope)?;
    if matches!(
        design_feature_family(&scope.kind()),
        Some(DesignFeatureFamily::Revolve)
    ) && marker_one_revolve_prologue(bytes, scope, start)
        && !matches!(length, 345 | 355 | 367)
        && one_body_revolve_length(bytes, scope) != Some(351)
        && !referenced_boolean_revolve_frame(length, scope.reference_members().len())
        && angle_prologue_before_adjacent_lists(bytes, scope, start).is_none()
    {
        Some(length)
    } else {
        None
    }
}

pub(super) fn loft_settings_loss(
    bytes: &[u8],
    scope: &DesignParameterScope,
    construction: &path_features::DesignLoftConstruction,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let operation_offset = usize::try_from(construction.operation_offset).ok()?;
    let (form, flags) = match operation_offset.checked_sub(start)? {
        three_flag_compact_loft::OPERATION => {
            ("three-flag compact", three_flag_compact_loft::FLAGS)
        }
        three_flag_standard_loft::OPERATION => {
            ("three-flag standard", three_flag_standard_loft::FLAGS)
        }
        two_flag_loft::OPERATION => ("two-flag standard", two_flag_loft::FLAGS),
        one_flag_loft::OPERATION => ("one-flag standard", one_flag_loft::FLAG),
        _ => return None,
    };
    let stored = bytes
        .get(start.checked_add(flags)?..operation_offset)?
        .iter()
        .map(|flag| format!("{flag:02x}"))
        .collect::<Vec<_>>()
        .join(" ");
    Some(crate::loss::F3dLossCode::FeatureLoftSettingsAssumed.note(format!(
        "Loft scope {} stores the {form} prefix with flag bytes {stored} at prefix offset {flags}; the Loft settings these flags select are unresolved (DR-294), and a Loft projected from the scope uses closed false, ruled false, and linearize false.",
        scope.id
    )))
}

pub(super) fn loft_lists_loss(
    scope: &DesignParameterScope,
    construction: &path_features::DesignLoftConstruction,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    construction.section_records.is_empty().then(|| {
        crate::loss::F3dLossCode::FeatureLoftListsUnresolved.note(format!(
            "Loft scope {} has no unique reading of the rail list and the section list in its scope body (DR-331), and the scope stays native.",
            scope.id
        ))
    })
}

const SETTLED_LOFT_VERSION: u32 = 9;

fn unsettled_loft_version(type_version: Option<u32>) -> Option<String> {
    match type_version {
        Some(SETTLED_LOFT_VERSION) => None,
        Some(version) => Some(format!("version {version}")),
        None => Some("no stated version".to_owned()),
    }
}

/// The assumptions on the parts of a Loft whose meaning is settled for one type
/// version only.
pub(super) fn loft_version_losses(
    scope: &DesignParameterScope,
    construction: &path_features::DesignLoftConstruction,
    type_version: Option<u32>,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    use crate::loss::F3dLossCode as Code;
    let Some(version) = unsettled_loft_version(type_version) else {
        return Vec::new();
    };
    let merges = !construction.section_records.is_empty()
        && construction
            .merge_flag
            .is_some_and(|flag| flag.set().is_some());
    let ends = construction
        .first_condition
        .or(construction.last_condition)
        .is_some();
    [
        (
            merges,
            Code::FeatureLoftMergeFlagAssumed,
            "the flag byte before its result operation is read as the tangent-edge merge flag,",
        ),
        (
            ends,
            Code::FeatureLoftEndConditionAssumed,
            "its end conditions are read",
        ),
    ]
    .into_iter()
    .filter(|(stated, ..)| *stated)
    .map(|(_, code, reading)| {
        code.note(format!(
            "Loft scope {} has a scope type of {version}; {reading} as in version {SETTLED_LOFT_VERSION} (DR-331).",
            scope.id
        ))
    })
    .collect()
}

struct LoftBody {
    sections: Vec<u32>,
    rails: Vec<u32>,
    trailer: usize,
    first_condition: Option<path_features::DesignLoftEndCondition>,
    last_condition: Option<path_features::DesignLoftEndCondition>,
}

/// The parts of an end condition that a container generation stores.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LoftEndForm {
    /// A head of three words, two references, and the condition word between them.
    Condition,
    /// A head of three words and two references.
    Head,
    /// One word and two references.
    Word,
}

struct LoftEnd {
    condition: Option<path_features::DesignLoftEndCondition>,
}

fn loft_end_condition(
    bytes: &[u8],
    scope: &DesignParameterScope,
    at: &mut usize,
    form: LoftEndForm,
) -> Option<LoftEnd> {
    let mut listed = true;
    let mut owner = |at: &mut usize| -> Option<Option<u32>> {
        if bytes.get(*at)? == &0 {
            *at = (*at).checked_add(1)?;
            return Some(None);
        }
        let target = cadmpeg_f3d_native::bytes::take_reference(bytes, at)?
            .local()
            .and_then(|(target, _)| u32::try_from(target).ok())
            .filter(|target| scope.names_record(*target));
        listed &= target.is_some();
        Some(target)
    };
    let alignment = match form {
        LoftEndForm::Word => None,
        LoftEndForm::Condition | LoftEndForm::Head => Some(View::u32_le_at(
            bytes,
            at.checked_add(loft_body::THIRD_WORD)?,
        )?),
    };
    *at = at.checked_add(if form == LoftEndForm::Word {
        loft_short_end::LEN
    } else {
        loft_body::LEN
    })?;
    let angle_owner = owner(at)?;
    let word = if form == LoftEndForm::Condition {
        let value = View::u32_le_at(bytes, *at)?;
        let offset = u64::try_from(*at).ok()?;
        *at = (*at).checked_add(4)?;
        Some((value, offset))
    } else {
        None
    };
    let weight_owner = owner(at)?;
    Some(LoftEnd {
        condition: word
            .zip(alignment)
            .filter(|_| listed)
            .map(
                |((value, offset), alignment)| path_features::DesignLoftEndCondition {
                    alignment,
                    value,
                    offset,
                    angle_owner,
                    weight_owner,
                },
            ),
    })
}

fn loft_scope_body(
    bytes: &[u8],
    scope: &DesignParameterScope,
    body: usize,
    short_ends: bool,
) -> Option<LoftBody> {
    let counted = |at: &mut usize| -> Option<Vec<u32>> {
        let count = usize::try_from(View::u32_le_at(bytes, *at)?).ok()?;
        if count > scope.reference_members().len() {
            return None;
        }
        *at = (*at).checked_add(4)?;
        let mut targets = Vec::new();
        for _ in 0..count {
            let (target, _) = cadmpeg_f3d_native::bytes::take_reference(bytes, at)?.local()?;
            targets.push(u32::try_from(target).ok()?);
        }
        Some(targets)
    };
    let reading = |form: LoftEndForm| -> Option<LoftBody> {
        let mut at = body;
        let last_condition = loft_end_condition(bytes, scope, &mut at, form)?.condition;
        let rails = counted(&mut at)?;
        let trailer = at;
        at = at.checked_add(loft_trailer::LEN)?;
        cadmpeg_f3d_native::bytes::take_reference(bytes, &mut at)?;
        let sections = counted(&mut at)?;
        let in_table =
            |record: Option<u32>| record.is_some_and(|record| scope.names_record(record));
        (sections.len() >= 2
            && rails.iter().all(|rail| in_table(Some(*rail)))
            && sections
                .iter()
                .all(|section| in_table(section.checked_add(1))))
        .then(|| LoftBody {
            sections,
            rails,
            trailer,
            first_condition: loft_end_condition(bytes, scope, &mut at, form)
                .and_then(|end| end.condition),
            last_condition,
        })
    };
    if short_ends {
        return reading(LoftEndForm::Word);
    }
    match (reading(LoftEndForm::Condition), reading(LoftEndForm::Head)) {
        (Some(lists), None) | (None, Some(lists)) => Some(lists),
        _ => None,
    }
}

pub(super) fn exact_path_feature_construction(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    parameter_owners: &[DesignParameterOwner],
) -> Option<DesignPathFeatureConstruction> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let at = |delta: usize| start.checked_add(delta);
    let scope_body = usize::try_from(scope.reference_count_offset())
        .ok()
        .and_then(|end| bytes.get(..end))
        .unwrap_or_default();
    let one_sided = |operation: usize, solid: usize, angle_record_index: Option<u32>| {
        let angle = revolve_angle_owner(
            scope,
            parameter_owners,
            angle_record_index,
            0,
            RevolveAngleRule::Any,
        )?;
        let solid = solid_flag_before_angle(bytes, at(solid)?, angle.record_index());
        one_sided_revolve(bytes, at(operation)?, angle, solid)
            .map(DesignPathFeatureConstruction::Revolve)
    };
    if let Some(construction) = two_sided_revolve_construction(bytes, scope, parameter_owners) {
        return Some(construction);
    }
    if let Some(construction) =
        referenced_angle_revolve_construction(bytes, scope, parameter_owners, start)
    {
        return Some(DesignPathFeatureConstruction::Revolve(construction));
    }
    if let Some(construction) =
        to_object_revolve_construction(bytes, scope, parameter_owners, start)
    {
        return Some(DesignPathFeatureConstruction::Revolve(construction));
    }
    match design_feature_family(&scope.kind())? {
        DesignFeatureFamily::Revolve
            if marker_one_revolve_prologue(bytes, scope, start)
                && one_body_revolve_length(bytes, scope) != Some(351)
                && parameter_scope_payload_length(scope).is_none_or(|length| {
                    !referenced_boolean_revolve_frame(length, scope.reference_members().len())
                }) =>
        {
            one_sided(revolve::OPERATION, revolve::SOLID, None)
        }
        DesignFeatureFamily::Revolve
            if parameter_scope_payload_length(scope) == Some(372)
                && scope.reference_members().len() == 7
                && View::u32_le_at(bytes, at(revolve::EXTENT_KIND)?) == Some(2)
                && bytes.get(at(revolve::DIRECTION_KIND)?) == Some(&0) =>
        {
            let mut lanes = scope
                .reference_members()
                .values()
                .filter_map(|record_index| {
                    let scalar = exact_fixed_scalar(bytes, records, *record_index)?;
                    (scalar.owner_record_index == Some(scope.record_index))
                        .then_some((*record_index, scalar))
                });
            let ((angle_record_index, angle), (opposite_angle_record_index, opposite)) =
                (lanes.next()?, lanes.next()?);
            if lanes.next().is_some() {
                return None;
            }
            if angle.ordinal != 0 || opposite.ordinal != 1 || opposite.value.get() != 0.0 {
                return None;
            }
            let (travel, reversed) = signed_travel(angle.value.get())?;
            let operation_offset = at(revolve::OPERATION)?;
            Some(DesignPathFeatureConstruction::Revolve(
                path_features::DesignRevolveConstruction {
                    operation: extrude_operation_at(bytes, operation_offset)?,
                    operation_offset: u64::try_from(operation_offset).ok()?,
                    travel,
                    angle_record_index,
                    angle_offset: angle.value_offset,
                    second_side: None,
                    opposite_angle: Some(cadmpeg_f3d_native::records::identity::Located {
                        value: opposite_angle_record_index,
                        offset: opposite.value_offset,
                    }),
                    solid: None,
                    reversed,
                },
            ))
        }
        DesignFeatureFamily::Revolve
            if parameter_scope_payload_length(scope) == Some(363)
                && scope.reference_members().len() == 8
                && bytes
                    .get(at(unmarked_u32_one::ZERO_RUN_10)?..at(unmarked_u32_one::OPERATION)?)
                    == Some(&[0; 10])
                && View::u32_le_at(bytes, at(unmarked_u32_one::EXTENT_KIND)?) == Some(2)
                && bytes.get(at(unmarked_u32_one::DIRECTION_KIND)?) == Some(&0)
                && matches!(
                    View::u32_le_at(bytes, at(unmarked_u32_one::SOLID)?),
                    Some(0 | 1)
                )
                && bytes.get(at(unmarked_u32_one::ANGLE_REFERENCE_MARKER)?) == Some(&1)
                && bytes.get(at(unmarked_u32_one::TRAILING_ZERO)?..at(unmarked_u32_one::LEN)?)
                    == Some(&[0; 2]) =>
        {
            let angle_record_index = u32::try_from(View::u64_le_at(
                bytes,
                at(unmarked_u32_one::ANGLE_RECORD_INDEX)?,
            )?)
            .ok()?;
            if scope.reference_members().values().nth(6) != Some(&angle_record_index) {
                return None;
            }
            one_sided(
                unmarked_u32_one::OPERATION,
                unmarked_u32_one::SOLID,
                Some(angle_record_index),
            )
        }
        DesignFeatureFamily::Revolve
            if parameter_scope_payload_length(scope) == Some(373)
                && scope.reference_members().len() == 8
                && bytes.get(
                    at(direction_pair_revolve::ZERO_RUN_10)?
                        ..at(direction_pair_revolve::OPERATION)?,
                ) == Some(&[0; 10])
                && View::u32_le_at(bytes, at(direction_pair_revolve::EXTENT_KIND)?) == Some(2)
                && bytes.get(at(direction_pair_revolve::DIRECTION_KIND)?) == Some(&0)
                && matches!(
                    View::u32_le_at(bytes, at(direction_pair_revolve::SOLID)?),
                    Some(0 | 1)
                ) =>
        {
            let angle_record_index = marked_record_reference(
                bytes,
                at(direction_pair_revolve::ANGLE_REFERENCE_MARKER)?,
            )?;
            one_sided(
                direction_pair_revolve::OPERATION,
                direction_pair_revolve::SOLID,
                Some(angle_record_index),
            )
        }
        DesignFeatureFamily::Revolve => {
            typed_unmarked_u32_one_revolve_construction(bytes, scope, parameter_owners, start)
                .map(DesignPathFeatureConstruction::Revolve)
        }
        DesignFeatureFamily::Loft => {
            let prologue_end = empty_prologue_end(bytes, start);
            let compact = prologue_end == Some(at(compact_loft::FLAGS)?)
                && bytes
                    .get(at(compact_loft::FLAGS)?..at(compact_loft::OPERATION)?)
                    .is_some_and(|flags| flags.iter().all(|&flag| flag <= 1))
                && bytes.get(at(compact_loft::ZERO_FLAG)?) == Some(&0)
                && View::u32_le_at(bytes, at(compact_loft::ALL_ONES)?) == Some(u32::MAX);
            let compact_three = prologue_end == Some(at(three_flag_compact_loft::FLAGS)?)
                && matches!(
                    bytes.get(
                        at(three_flag_compact_loft::FLAGS)?
                            ..at(three_flag_compact_loft::OPERATION)?
                    ),
                    Some([1, 1, 0 | 1])
                )
                && bytes.get(at(three_flag_compact_loft::ZERO_FLAG)?) == Some(&0)
                && View::u32_le_at(bytes, at(three_flag_compact_loft::ALL_ONES)?) == Some(u32::MAX);
            let standard_prefix = prologue_end == Some(at(standard_loft::FLAGS)?);
            let reference = at(standard_loft::MARKED_REFERENCE)?;
            let standard = standard_prefix
                .then(|| match bytes.get(reference) {
                    Some(0) => Some(None),
                    Some(1) => View::u64_le_at(bytes, reference.checked_add(1)?)
                        .filter(|&target| {
                            target != 0
                                && reference
                                    .checked_add(9)
                                    .zip(reference.checked_add(11))
                                    .and_then(|(from, to)| bytes.get(from..to))
                                    == Some(&[0, 0])
                        })
                        .map(Some),
                    _ => None,
                })
                .flatten();
            let standard_three = prologue_end == Some(at(three_flag_standard_loft::FLAGS)?)
                && bytes.get(at(three_flag_standard_loft::NULL_REFERENCE)?) == Some(&0);
            let early = |flags: usize, operation: usize, null_reference: usize| {
                let body = null_reference.checked_add(1)?;
                (prologue_end == Some(at(flags)?)
                    && bytes
                        .get(at(flags)?..at(operation)?)?
                        .iter()
                        .all(|&flag| flag <= 1)
                    && bytes.get(at(null_reference)?) == Some(&0)
                    && loft_scope_body(scope_body, scope, at(body)?, true).is_some())
                .then_some((operation, None::<u64>, body, false))
            };
            let standard_candidate = match standard {
                Some(target) => {
                    let reference_len = if target.is_some() {
                        MARKED_REFERENCE_LEN
                    } else {
                        1_usize
                    };
                    Some((
                        standard_loft::OPERATION,
                        target,
                        standard_loft::MARKED_REFERENCE.checked_add(reference_len)?,
                        true,
                    ))
                }
                None => None,
            };
            let candidates = [
                compact.then_some((compact_loft::OPERATION, None, compact_loft::ALL_ONES, true)),
                compact_three.then_some((
                    three_flag_compact_loft::OPERATION,
                    None,
                    three_flag_compact_loft::ALL_ONES,
                    false,
                )),
                standard_candidate,
                standard_three.then_some((
                    three_flag_standard_loft::OPERATION,
                    None,
                    const { three_flag_standard_loft::NULL_REFERENCE + 1 },
                    false,
                )),
                early(
                    two_flag_loft::FLAGS,
                    two_flag_loft::OPERATION,
                    two_flag_loft::NULL_REFERENCE,
                ),
                early(
                    one_flag_loft::FLAG,
                    one_flag_loft::OPERATION,
                    one_flag_loft::NULL_REFERENCE,
                ),
            ];
            let mut found = None;
            for (offset, reference_target, body, states_flags) in candidates.into_iter().flatten() {
                let body_at = at(body)?;
                let op_at = at(offset)?;
                let short_ends =
                    matches!(offset, one_flag_loft::OPERATION | two_flag_loft::OPERATION);
                let read = loft_scope_body(bytes, scope, body_at, short_ends);
                let trailer = read.as_ref().map(|read| read.trailer);
                let (section_records, rail_groups) = read
                    .map(|read| (read.sections, read.rails))
                    .unwrap_or_default();
                let flag = |trailer: usize, field: usize| {
                    let pos = trailer.checked_add(field)?;
                    Some(path_features::DesignStoredFlag {
                        value: *scope_body.get(pos)?,
                        offset: u64::try_from(pos).ok()?,
                    })
                };
                let bounded = loft_scope_body(scope_body, scope, body_at, short_ends)
                    .filter(|bounded| Some(bounded.trailer) == trailer);
                let body_trailer = bounded.as_ref().map(|bounded| bounded.trailer);
                let flags = trailer
                    .filter(|trailer| states_flags && body_trailer == Some(*trailer))
                    .and_then(|trailer| {
                        Some((
                            flag(trailer, loft_trailer::CLOSED_FLAG)?,
                            flag(trailer, loft_trailer::SOLID_FLAG)?,
                        ))
                    });
                let Some(operation) = extrude_operation_at(bytes, op_at) else {
                    continue;
                };
                found = Some(DesignPathFeatureConstruction::Loft(
                    path_features::DesignLoftConstruction {
                        operation,
                        operation_offset: u64::try_from(op_at).ok()?,
                        reference_target,
                        section_records,
                        rail_groups,
                        closed_flag: flags.map(|(closed, _)| closed),
                        solid_flag: flags.map(|(_, solid)| solid),
                        merge_flag: match offset {
                            compact_loft::OPERATION => {
                                flag(start, compact_loft::MERGE_TANGENT_EDGES)
                            }
                            standard_loft::OPERATION => {
                                flag(start, standard_loft::MERGE_TANGENT_EDGES)
                            }
                            _ => None,
                        },
                        first_condition: bounded
                            .as_ref()
                            .and_then(|bounded| bounded.first_condition),
                        last_condition: bounded.as_ref().and_then(|bounded| bounded.last_condition),
                    },
                ));
                break;
            }
            found
        }
        DesignFeatureFamily::Sweep => {
            let candidate_lanes: Vec<_> = scope
                .reference_members()
                .values()
                .filter_map(|record_index| {
                    let scalar = exact_fixed_scalar(bytes, records, *record_index)?;
                    (scalar.owner_record_index == Some(scope.record_index))
                        .then_some((*record_index, scalar))
                })
                .collect();
            if candidate_lanes
                .iter()
                .enumerate()
                .any(|(ordinal, (_, scalar))| usize::from(scalar.ordinal) != ordinal)
            {
                return None;
            }
            let marker = bytes.get(at(compact_sweep::MARKER)?).copied();
            let prologue_end = empty_prologue_end(bytes, start);
            let compact = prologue_end == Some(at(compact_sweep::OPERATION)?)
                && (marker == Some(1)
                    || (marker == Some(0)
                        && extrude_operation_at(bytes, at(compact_sweep::OPERATION)?).is_some()));
            let standard = prologue_end == Some(at(standard_sweep::OPERATION)?);
            let op_offset = at(if compact {
                compact_sweep::OPERATION
            } else {
                standard_sweep::OPERATION
            })?;
            let form = match candidate_lanes.as_slice() {
                [_, _, _, _, _, _] if compact || standard => six_lane_form(bytes, op_offset),
                [first, second]
                    if (scope.class_tag.as_str() == "372"
                        && scope.paired_class_tag.as_str() == "260"
                        && parameter_scope_payload_length(scope) == Some(423)
                        && scope.reference_members().len() == 9
                        && compact
                        && marker == Some(1))
                        || (standard
                            && two_lane_controls_hold(
                                scope_body,
                                at(standard_sweep::OPERATION)?,
                                [first.0, second.0],
                            )) =>
                {
                    SweepForm::Two
                }
                _ => return None,
            };
            let six = !matches!(form, SweepForm::Two);
            Some(DesignPathFeatureConstruction::Sweep(
                path_features::DesignSweepConstruction {
                    operation: extrude_operation_at(bytes, op_offset)?,
                    operation_offset: u64::try_from(op_offset).ok()?,
                    values: candidate_lanes
                        .iter()
                        .map(|(_, scalar)| scalar.value)
                        .collect(),
                    record_indexes: candidate_lanes
                        .iter()
                        .map(|(record_index, _)| *record_index)
                        .collect(),
                    value_offsets: candidate_lanes
                        .iter()
                        .map(|(_, scalar)| scalar.value_offset)
                        .collect(),
                    orientation: sweep_orientation(bytes, op_offset, form),
                    profile_scaling: six
                        .then(|| sweep_profile_scaling(bytes, op_offset, form))
                        .flatten(),
                    guide_faces: sweep_guide_faces(bytes, op_offset, form),
                    chain_selection: sweep_chain_selection(scope_body, op_offset, form),
                    solid_flag: six
                        .then(|| sweep_solid_flag_offset(scope_body, op_offset, form))
                        .flatten()
                        .and_then(|at| {
                            Some(path_features::DesignStoredFlag {
                                value: *scope_body.get(at)?,
                                offset: u64::try_from(at).ok()?,
                            })
                        }),
                },
            ))
        }
        _ => None,
    }
}

fn six_lane_form(bytes: &[u8], operation: usize) -> SweepForm {
    if is_short_sweep(bytes, operation, false).unwrap_or(false) {
        SweepForm::ShortSix
    } else if is_short_sweep(bytes, operation, true).unwrap_or(false) {
        SweepForm::TypedShortSix
    } else {
        SweepForm::Six
    }
}

/// Whether the controls after the result-operation u32 at `operation` are those
/// of the short six-lane form in one reference spelling.
fn is_short_sweep(bytes: &[u8], operation: usize, typed: bool) -> Option<bool> {
    let byte = |field: usize| bytes.get(operation.checked_add(field)?).copied();
    let names = |field: usize| {
        let at = operation.checked_add(field)?;
        Some(cadmpeg_f3d_native::bytes::local_reference_target(bytes, at, typed).is_some())
    };
    let widen = if typed {
        path_features::TYPED_REFERENCE_GROWTH
    } else {
        0_usize
    };
    let step = path_features::GUIDE_REFERENCE_GROWTH.checked_add(widen)?;
    let growth = |present: bool| if present { step } else { 0_usize };
    let [guide_face_at, rail_at, orientation_at] = short_sweep_fields(typed)?;
    let faces = names(guide_face_at)?;
    let rail = names(rail_at.checked_add(growth(faces))?)?;
    let orientation = orientation_at
        .checked_add(growth(faces))?
        .checked_add(growth(rail))?;
    let orientation = operation.checked_add(orientation)?;
    let follow = const { short_sweep::ORIENTATION_FOLLOW - short_sweep::ORIENTATION };
    Some(
        matches!(byte(short_sweep::CHAIN_SELECTION_FLAG)?, 0 | 1)
            && (!typed || names(SHORT_SWEEP_FIRST_REFERENCE)?)
            && byte(short_sweep::GUIDE_FLAG)? == u8::from(faces || rail)
            && byte(short_sweep::ZERO_BYTE)? == 0
            && matches!(View::u32_le_at(bytes, orientation)?, 1..=5)
            && View::u32_le_at(bytes, orientation.checked_add(follow)?)?
                == short_sweep::ORIENTATION_FOLLOW_VALUE
            && bytes.get(orientation.checked_sub(2)?..orientation)? == [0, 0],
    )
}

/// Offset of the first scalar-owner reference of the short six-lane controls,
/// after the three f64 values.
const SHORT_SWEEP_FIRST_REFERENCE: usize = short_sweep::RAIL_SCALING_SECOND + 1 + 3 * 8;

/// Offsets of the guide-face reference, the guide-rail reference and the
/// orientation of the short six-lane controls without a guide.
fn short_sweep_fields(typed: bool) -> Option<[usize; 3]> {
    let widen = if typed {
        path_features::TYPED_REFERENCE_GROWTH
    } else {
        0_usize
    };
    let [faces, rail, orientation] = path_features::SHORT_SWEEP_REFERENCES;
    Some([
        short_sweep::GUIDE_FACE_REFERENCE.checked_add(faces.checked_mul(widen)?)?,
        short_sweep::RAIL_REFERENCE.checked_add(rail.checked_mul(widen)?)?,
        short_sweep::ORIENTATION.checked_add(orientation.checked_mul(widen)?)?,
    ])
}

/// Whether the controls after the result-operation u32 at `operation` are those
/// of a two-lane Sweep: the chain-selection flag, lead word and zero pair of the
/// six-lane form, and the references to the `AgainstDistance` and
/// `AlongDistance` owners between null references.
fn two_lane_controls_hold(bytes: &[u8], operation: usize, lanes: [u32; 2]) -> bool {
    let [along, against] = lanes;
    let field = |field: usize| operation.checked_add(field);
    let reference = |at: usize| field(at).and_then(|at| marked_record_reference(bytes, at));
    sweep_lead_holds(bytes, operation)
        && reference(two_lane_sweep::AGAINST_REFERENCE) == Some(against)
        && field(two_lane_sweep::AGAINST_RAIL_NULL).and_then(|at| bytes.get(at)) == Some(&0)
        && reference(two_lane_sweep::ALONG_REFERENCE) == Some(along)
}

/// Whether the chain-selection flag, the lead word and the zero pair of the long
/// controls follow the result-operation u32 at `operation`.
fn sweep_lead_holds(bytes: &[u8], operation: usize) -> bool {
    let field = |field: usize| operation.checked_add(field);
    matches!(
        field(six_lane_sweep::CHAIN_SELECTION_FLAG).and_then(|at| bytes.get(at)),
        Some(0 | 1)
    ) && field(six_lane_sweep::LEAD_WORD).and_then(|at| View::u32_le_at(bytes, at)) == Some(3)
        && field(six_lane_sweep::ZERO_PAIR).and_then(|at| bytes.get(at..at.checked_add(2)?))
            == Some(&[0; 2])
}

/// The chain-selection flag of a Sweep of `form` whose result-operation u32
/// starts at `operation`.
fn sweep_chain_selection(
    bytes: &[u8],
    operation: usize,
    form: SweepForm,
) -> Option<path_features::DesignStoredFlag> {
    if form == SweepForm::Six && !sweep_lead_holds(bytes, operation) {
        return None;
    }
    let at = operation.checked_add(six_lane_sweep::CHAIN_SELECTION_FLAG)?;
    Some(path_features::DesignStoredFlag {
        value: *bytes.get(at).filter(|value| **value <= 1)?,
        offset: u64::try_from(at).ok()?,
    })
}

/// result-operation u32 starts at `op_offset`. In the six-lane form the
/// chain-selection flag, lead word, and zero pair must stand before it.
fn sweep_solid_flag_offset(bytes: &[u8], op_offset: usize, form: SweepForm) -> Option<usize> {
    let leads = form != SweepForm::Six || sweep_lead_holds(bytes, op_offset);
    leads
        .then(|| op_offset.checked_add(form.solid_flag()?))
        .flatten()
}

fn sweep_names_rail(bytes: &[u8], operation: usize, form: SweepForm) -> bool {
    let typed = form == SweepForm::TypedShortSix;
    let names = |field: usize| {
        operation.checked_add(field).is_some_and(|at| {
            cadmpeg_f3d_native::bytes::local_reference_target(bytes, at, typed).is_some()
        })
    };
    match form {
        SweepForm::Two => false,
        SweepForm::Six => names(six_lane_sweep::RAIL_REFERENCE),
        SweepForm::ShortSix | SweepForm::TypedShortSix => {
            let Some([faces, rail, _]) = short_sweep_fields(typed) else {
                return false;
            };
            !names(faces) && names(rail)
        }
    }
}

/// The record that the guide-face reference of the short six-lane controls names.
fn sweep_guide_faces(bytes: &[u8], operation: usize, form: SweepForm) -> Option<u32> {
    let typed = match form {
        SweepForm::ShortSix => false,
        SweepForm::TypedShortSix => true,
        SweepForm::Two | SweepForm::Six => return None,
    };
    let [faces, ..] = short_sweep_fields(typed)?;
    cadmpeg_f3d_native::bytes::local_reference_target(bytes, operation.checked_add(faces)?, typed)
}

fn sweep_profile_scaling(
    bytes: &[u8],
    operation: usize,
    form: SweepForm,
) -> Option<path_features::DesignSweepProfileScaling> {
    use path_features::DesignSweepProfileScaling as Scaling;
    sweep_solid_flag_offset(bytes, operation, form)?;
    sweep_names_rail(bytes, operation, form).then_some(())?;
    let (first, second) = match form {
        SweepForm::Two => return None,
        SweepForm::Six => (
            six_lane_sweep::RAIL_SCALING_FIRST,
            six_lane_sweep::RAIL_SCALING_SECOND,
        ),
        SweepForm::ShortSix | SweepForm::TypedShortSix => (
            short_sweep::RAIL_SCALING_FIRST,
            short_sweep::RAIL_SCALING_SECOND,
        ),
    };
    let flag = |field: usize| bytes.get(operation.checked_add(field)?).copied();
    match (flag(first)?, flag(second)?) {
        (1, 1) => Some(Scaling::Scale),
        (1, 0) => Some(Scaling::Stretch),
        (0, 0) => Some(Scaling::None),
        _ => None,
    }
}

fn sweep_orientation(
    bytes: &[u8],
    operation: usize,
    form: SweepForm,
) -> Option<path_features::DesignSweepOrientation> {
    use path_features::DesignSweepOrientationKind as Kind;
    let (follow, follow_value) = match form {
        SweepForm::Six => (
            const { six_lane_sweep::ORIENTATION_FOLLOW - six_lane_sweep::ORIENTATION },
            six_lane_sweep::ORIENTATION_FOLLOW_VALUE,
        ),
        SweepForm::ShortSix | SweepForm::TypedShortSix => (
            const { short_sweep::ORIENTATION_FOLLOW - short_sweep::ORIENTATION },
            short_sweep::ORIENTATION_FOLLOW_VALUE,
        ),
        SweepForm::Two => (
            const { two_lane_sweep::ORIENTATION_FOLLOW - two_lane_sweep::ORIENTATION },
            two_lane_sweep::ORIENTATION_FOLLOW_VALUE,
        ),
    };
    let rail = sweep_solid_flag_offset(bytes, operation, form).is_some()
        && sweep_names_rail(bytes, operation, form);
    let read = |kind: Kind| {
        let at = operation.checked_add(form.orientation(kind)?)?;
        let value = View::u32_le_at(bytes, at)?;
        (Kind::from_stored(value) == Some(kind)
            && View::u32_le_at(bytes, at.checked_add(follow)?) == Some(follow_value)
            && bytes.get(at.checked_sub(2)?..at) == Some(&[0, 0]))
        .then_some((value, at))
    };
    let kinds = if rail {
        [Kind::RailToPathEnd, Kind::RailFullExtent]
    } else {
        [Kind::Parallel, Kind::Perpendicular]
    };
    let (value, at) = kinds.into_iter().find_map(read)?;
    Some(path_features::DesignSweepOrientation {
        value,
        offset: u64::try_from(at).ok()?,
    })
}

#[cfg(test)]
mod tests;
