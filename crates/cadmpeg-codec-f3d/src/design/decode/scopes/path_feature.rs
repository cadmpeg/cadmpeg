// SPDX-License-Identifier: Apache-2.0
//! Exact path-feature construction scopes.

use super::fixed_parameters::{
    referenced_revolve_angle_owner, to_object_revolve_owner, two_sides_revolve_angle_owner,
    unique_revolve_angle_owner,
};
use super::parameter_scope::{parameter_scope_label_bytes, parameter_scope_payload_length};
use super::shared_frames::exact_fixed_scalar;
use super::shared_frames::extrude_operation_at;
use super::shared_frames::marked_record_reference;
use crate::design::design_feature_family;
use crate::design::DesignFeatureFamily;
use crate::layout::compact_loft_operation_prefix as compact_loft;
use crate::layout::compact_sweep_prologue as compact_sweep;
use crate::layout::direction_pair_revolve_scope_frame as direction_pair_revolve;
use crate::layout::loft_rail_list_trailer as loft_trailer;
use crate::layout::loft_scope_body_head as loft_body;
use crate::layout::marked_symmetric_revolve_prologue as marked_symmetric;
use crate::layout::marked_to_object_revolve_prologue as marked_to_object;
use crate::layout::marker_one_revolve_prologue as revolve;
use crate::layout::referenced_angle_revolve_prologue as referenced_revolve;
use crate::layout::short_six_lane_sweep_controls as short_sweep;
use crate::layout::six_lane_sweep_controls as six_lane_sweep;
use crate::layout::standard_loft_operation_prefix as standard_loft;
use crate::layout::standard_sweep_prologue as standard_sweep;
use crate::layout::three_flag_compact_loft_operation_prefix as three_flag_compact_loft;
use crate::layout::three_flag_standard_loft_operation_prefix as three_flag_standard_loft;
use crate::layout::two_lane_sweep_controls as two_lane_sweep;
use crate::layout::two_sided_revolve_prologue as two_sided_revolve;
use crate::layout::typed_unmarked_u32_one_revolve_scope_frame as typed_unmarked_u32_one;
use crate::layout::unmarked_referenced_angle_revolve_prologue as unmarked_revolve;
use crate::layout::unmarked_symmetric_revolve_prologue as unmarked_symmetric;
use crate::layout::unmarked_to_object_revolve_prologue as unmarked_to_object;
use crate::layout::unmarked_u32_one_revolve_scope_frame as unmarked_u32_one;
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::path_features;
use crate::records::feature::path_features::{
    DesignPathFeatureConstruction, DesignSweepBodyForm as SweepForm,
};
use crate::records::feature::scope::DesignParameterScope;
use crate::records::identity::Located;
use crate::records::parameters::DesignParameterOwner;
use cadmpeg_core::decode::View;

/// Byte length of a marked record reference: marker `1`, the u32 record
/// index, and six zero bytes.
const MARKED_REFERENCE_LEN: usize = 11;

/// Prologue spelling of a to-object `Revolve` scope.
#[derive(Clone, Copy)]
enum ToObjectPrologue {
    Marked,
    Unmarked,
}

/// Field offsets of the prologue of a `Revolve` scope that stores one angle for
/// each side.
struct TwoAnglePrologue {
    operation: usize,
    extent_kind: usize,
    direction_kind: usize,
    /// `None` where the prologue has no Project Axis flag.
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

/// Token-independent frame length of an unmarked Symmetric `Revolve` scope
/// whose fixed tail stores a second reference.
const UNMARKED_SYMMETRIC_LENGTH: u64 = 400;

/// Token-independent frame length of an unmarked Symmetric `Revolve` scope
/// whose fixed tail stores a null byte in place of the second reference.
const UNMARKED_SYMMETRIC_NULL_SLOT_LENGTH: u64 = 390;

/// The prologue form of a `Revolve` scope whose frame has the length and the
/// reference count of a form that stores two angles.
fn two_angle_prologue(
    bytes: &[u8],
    scope: &DesignParameterScope,
    start: usize,
) -> Option<TwoAnglePrologue> {
    match (
        one_body_revolve_length(bytes, scope)?,
        scope.reference_members().len(),
    ) {
        (372, 7)
            if bytes.get(start + two_sided_revolve::MARKER) == Some(&1)
                && View::u32_le_at(bytes, start + two_sided_revolve::ZERO_VALUE) == Some(0) =>
        {
            Some(MARKED_TWO_ANGLES)
        }
        (388, 9)
            if bytes.get(start + marked_symmetric::MARKER) == Some(&1)
                && View::u32_le_at(bytes, start + marked_symmetric::ZERO_VALUE) == Some(0)
                && matches!(
                    View::u32_le_at(bytes, start + marked_symmetric::OPERATION),
                    Some(1..=3)
                )
                && bytes.get(start + marked_symmetric::SYMMETRIC) == Some(&1) =>
        {
            Some(MARKED_SYMMETRIC)
        }
        (length @ (UNMARKED_SYMMETRIC_LENGTH | UNMARKED_SYMMETRIC_NULL_SLOT_LENGTH), 9)
            if (length == UNMARKED_SYMMETRIC_NULL_SLOT_LENGTH
                || tail_second_reference(bytes, scope).is_some())
                && bytes.get(
                    start + unmarked_symmetric::ZERO_RUN..start + unmarked_symmetric::OPERATION,
                ) == Some(&[0; 10])
                && matches!(
                    View::u32_le_at(bytes, start + unmarked_symmetric::OPERATION),
                    Some(1..=3)
                )
                && bytes.get(start + unmarked_symmetric::SYMMETRIC)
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
    let prologue = two_angle_prologue(bytes, scope, start)?;
    let symmetric = match (
        bytes.get(start + prologue.symmetric)?,
        bytes.get(start + prologue.two_sides)?,
    ) {
        (1, 0) => true,
        (0, 1) => false,
        _ => return None,
    };
    if View::u32_le_at(bytes, start + prologue.extent_kind) != Some(2)
        || bytes.get(start + prologue.direction_kind) != Some(&0)
        || prologue
            .project_axis
            .is_some_and(|at| !matches!(bytes.get(start + at), Some(0 | 1)))
    {
        return None;
    }
    let solid = match bytes.get(start + prologue.solid)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let opposite_record_index =
        marked_record_reference(bytes, start + prologue.opposite_reference)?;
    let angle_record_index = marked_record_reference(bytes, start + prologue.angle_reference)?;
    let angle = unique_revolve_angle_owner(scope, parameter_owners, Some(angle_record_index), 0)?;
    let opposite = two_sides_revolve_angle_owner(scope, parameter_owners, opposite_record_index)?;
    let travel = cadmpeg_ir::scalar::PositiveAngle::new(angle.evaluated_value().get())?;
    // The form without a Project Axis flag stores a full turn as `2π` and zero.
    let full_turn = prologue.project_axis.is_none()
        && opposite.evaluated_value().get() == 0.0
        && (travel.get() - std::f64::consts::TAU).abs() <= FULL_TURN_TOLERANCE;
    // Symmetric mirrors one angle; both owners then hold the same value.
    if symmetric && !full_turn && angle.evaluated_value() != opposite.evaluated_value() {
        return None;
    }
    // A negative side-two angle ends side two within the travel of side one.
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
    let operation_offset = start + prologue.operation;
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

/// Largest difference from `2π` at which a referenced angle is a full turn.
const FULL_TURN_TOLERANCE: f64 = 1e-9;

/// Length of the fixed scope tail that carries a second marked reference. A
/// custom label before the reference makes the tail longer by its text.
const SECOND_REFERENCE_TAIL: u64 = 88;

/// Tail offset of the preceding history-state identity after a second marked
/// tail reference.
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
    (!scope
        .reference_members()
        .values()
        .any(|&member| u64::from(member) == target))
    .then_some(target)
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
                .checked_sub(u64::try_from(MARKED_REFERENCE_LEN + 1).ok()?)?,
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

/// The number of UTF-16 code units of the null GUID in a scope frame.
const NULL_GUID_UNITS: u32 = 36;

/// The result-body node count of a marked new-body `Revolve` scope: a
/// one-sided, Symmetric, Two Sides or to-object scope.
fn revolve_result_body_nodes(bytes: &[u8], scope: &DesignParameterScope) -> Option<u32> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let end = usize::try_from(scope.reference_count_offset()).ok()?;
    if bytes.get(start.checked_add(referenced_revolve::MARKER)?) != Some(&1)
        || View::u32_le_at(bytes, start.checked_add(referenced_revolve::OPERATION)?) != Some(4)
    {
        return None;
    }
    let ordered = |at: usize| {
        let target = marked_record_reference(bytes, at)?;
        scope
            .reference_members()
            .values()
            .any(|&member| member == target)
            .then_some(())
    };
    let word = |at: usize, value: u32| (View::u32_le_at(bytes, at)? == value).then_some(());
    // An optional slot is one null byte or an ordered reference. The result
    // tells whether the slot is filled, and where the next field starts.
    let slot = |at: usize| {
        if bytes.get(at)? == &0 {
            Some((false, at + 1))
        } else {
            ordered(at).map(|()| (true, at + MARKED_REFERENCE_LEN))
        }
    };

    let (opposite_angle, angle_owner) =
        slot(start.checked_add(two_sided_revolve::OPPOSITE_ANGLE_REFERENCE_MARKER)?)?;
    let axis_group = angle_owner + MARKED_REFERENCE_LEN;
    ordered(axis_group)?;
    let (side_two_target, start_record) = slot(axis_group + MARKED_REFERENCE_LEN)?;
    ordered(start_record)?;
    let (side_one_target, profile_count) = slot(start_record + MARKED_REFERENCE_LEN)?;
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
    ordered(profile_count + 4)?;
    let zero_word = profile_count + 4 + MARKED_REFERENCE_LEN;
    word(zero_word, 0)?;

    let count = View::u32_le_at(bytes, zero_word + 4)?;
    let nodes = zero_word + 8;
    let nodes_end = usize::try_from(count)
        .ok()?
        .checked_mul(MARKED_REFERENCE_LEN)?
        .checked_add(nodes)?;
    // A zero u32, the body-operand group count, the null GUID, and three zero
    // bytes stand between the node list and the ordered-reference count.
    let guid_text = nodes_end.checked_add(12)?;
    let guid_end = guid_text.checked_add(usize::try_from(NULL_GUID_UNITS).ok()? * 2)?;
    if guid_end.checked_add(3)? != end {
        return None;
    }
    word(nodes_end, 0)?;
    word(nodes_end + 4, 0)?;
    word(nodes_end + 8, NULL_GUID_UNITS)?;
    (nodes..nodes_end)
        .step_by(MARKED_REFERENCE_LEN)
        .all(|at| marked_record_reference(bytes, at).is_some())
        .then_some(count)
}

/// The token-independent frame length that a `Revolve` scope has when its
/// result-body node list names one body. Each further node adds one marked
/// reference to the frame.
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

/// A referenced-angle `Revolve` scope whose angle owner can store a negative angle.
fn referenced_angle_revolve_construction(
    bytes: &[u8],
    scope: &DesignParameterScope,
    parameter_owners: &[DesignParameterOwner],
    start: usize,
) -> Option<path_features::DesignRevolveConstruction> {
    if design_feature_family(&scope.kind())? != DesignFeatureFamily::Revolve {
        return None;
    }
    let (operation, project_axis, solid, zero_flags, angle_reference) = match (
        one_body_revolve_length(bytes, scope)?,
        scope.reference_members().len(),
    ) {
        (length, count)
            if (matches!(
                (
                    length,
                    count,
                    View::u32_le_at(bytes, start + referenced_revolve::OPERATION)
                ),
                (350 | 351, 6, Some(4))
            ) || (referenced_boolean_revolve_frame(length, count)
                || (length, count) == (372, 8))
                && matches!(
                    View::u32_le_at(bytes, start + referenced_revolve::OPERATION),
                    Some(1..=3)
                )
                || (length, count) == (361, 6)
                    && View::u32_le_at(bytes, start + referenced_revolve::OPERATION)
                        == Some(4)
                    && tail_second_reference(bytes, scope).is_some()
                || (length, count) == (383, 8)
                    && matches!(
                        View::u32_le_at(bytes, start + referenced_revolve::OPERATION),
                        Some(1..=3)
                    )
                    && tail_second_reference(bytes, scope).is_some())
                && bytes.get(start + referenced_revolve::MARKER) == Some(&1)
                && View::u32_le_at(bytes, start + referenced_revolve::ZERO_VALUE) == Some(0)
                && View::u32_le_at(bytes, start + referenced_revolve::EXTENT_KIND) == Some(2)
                && matches!(
                    bytes.get(start + referenced_revolve::DIRECTION_KIND),
                    Some(&(0 | 1))
                ) =>
        {
            (
                referenced_revolve::OPERATION,
                referenced_revolve::PROJECT_AXIS,
                referenced_revolve::SOLID,
                referenced_revolve::ZERO_FLAGS,
                referenced_revolve::ANGLE_REFERENCE_MARKER,
            )
        }
        (length @ (369 | 379), 8)
            if (length == 369 || tail_second_reference(bytes, scope).is_some())
                && bytes.get(
                    start + unmarked_revolve::ZERO_RUN..start + unmarked_revolve::OPERATION,
                )? == [0; 10]
                && View::u32_le_at(bytes, start + unmarked_revolve::EXTENT_KIND)
                    == Some(unmarked_revolve::EXTENT_KIND_VALUE)
                && bytes.get(start + unmarked_revolve::DIRECTION_KIND)
                    == Some(&unmarked_revolve::DIRECTION_KIND_VALUE) =>
        {
            (
                unmarked_revolve::OPERATION,
                unmarked_revolve::PROJECT_AXIS,
                unmarked_revolve::SOLID,
                unmarked_revolve::ZERO_FLAGS,
                unmarked_revolve::ANGLE_REFERENCE,
            )
        }
        _ => return None,
    };
    if !matches!(bytes.get(start + project_axis), Some(0 | 1))
        || bytes.get(start + zero_flags..start + angle_reference)? != [0; 3]
    {
        return None;
    }
    let solid = match bytes.get(start + solid)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let angle_record_index = marked_record_reference(bytes, start + angle_reference)?;
    let angle = referenced_revolve_angle_owner(scope, parameter_owners, angle_record_index)?;
    let value = angle.evaluated_value().get();
    // Direction kind 1 is read for a full turn, whose swept solid is the same in each direction (DR-657).
    if bytes.get(start + referenced_revolve::DIRECTION_KIND) == Some(&1)
        && (value.abs() - std::f64::consts::TAU).abs() > FULL_TURN_TOLERANCE
    {
        return None;
    }
    Some(path_features::DesignRevolveConstruction {
        operation: extrude_operation_at(bytes, start + operation)?,
        operation_offset: u64::try_from(start + operation).ok()?,
        travel: path_features::DesignRevolveTravel::Angle(cadmpeg_ir::scalar::PositiveAngle::new(
            value.abs(),
        )?),
        angle_record_index,
        angle_offset: angle.evaluated_value_offset(),
        second_side: None,
        opposite_angle: None,
        solid: Some(solid),
        reversed: value < 0.0,
    })
}

/// A typed-reference one-sided fixed-angle `Revolve` scope for a new body: the
/// unmarked u32-one prologue with its angle-owner reference in the 51-byte typed
/// spelling, a 900-byte token-independent frame, and six typed ordered
/// references.
fn typed_unmarked_u32_one_revolve_construction(
    bytes: &[u8],
    scope: &DesignParameterScope,
    parameter_owners: &[DesignParameterOwner],
    start: usize,
) -> Option<path_features::DesignRevolveConstruction> {
    if design_feature_family(&scope.kind())? != DesignFeatureFamily::Revolve
        || parameter_scope_payload_length(scope) != Some(TYPED_UNMARKED_U32_ONE_REVOLVE_LENGTH)
        || scope.reference_members().len() != 6
        || bytes.get(
            start + typed_unmarked_u32_one::ZERO_RUN_10..start + typed_unmarked_u32_one::OPERATION,
        ) != Some(&[0; 10])
        || View::u32_le_at(bytes, start + typed_unmarked_u32_one::EXTENT_KIND) != Some(2)
        || bytes.get(start + typed_unmarked_u32_one::DIRECTION_KIND) != Some(&0)
        || View::u32_le_at(bytes, start + typed_unmarked_u32_one::U32_ONE) != Some(1)
    {
        return None;
    }
    let angle_record_index = crate::bytes::typed_local_reference_target(
        bytes,
        start + typed_unmarked_u32_one::ANGLE_REFERENCE,
    )?;
    if !scope
        .reference_members()
        .values()
        .any(|&member| member == angle_record_index)
    {
        return None;
    }
    let angle = unique_revolve_angle_owner(scope, parameter_owners, Some(angle_record_index), 0)?;
    let operation_offset = start + typed_unmarked_u32_one::OPERATION;
    Some(path_features::DesignRevolveConstruction {
        operation: extrude_operation_at(bytes, operation_offset)?,
        operation_offset: u64::try_from(operation_offset).ok()?,
        travel: path_features::DesignRevolveTravel::Angle(cadmpeg_ir::scalar::PositiveAngle::new(
            angle.evaluated_value().get(),
        )?),
        angle_record_index,
        angle_offset: angle.evaluated_value_offset(),
        second_side: None,
        opposite_angle: None,
        solid: None,
        reversed: false,
    })
}

/// Token-independent frame length of the typed-reference one-sided
/// fixed-angle `Revolve` scope.
const TYPED_UNMARKED_U32_ONE_REVOLVE_LENGTH: u64 = 900;

/// A to-object `Revolve` scope: a marked or unmarked prologue with extent
/// kind `1`, a zero-valued owner, and one target group for each side.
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
    let (operation, project_axis, solid, zero_flags, owner_reference, axis_reference, side_two_at) =
        match prologue {
            ToObjectPrologue::Marked => {
                if bytes.get(start + marked_to_object::MARKER) != Some(&1)
                    || View::u32_le_at(bytes, start + marked_to_object::ZERO_VALUE) != Some(0)
                    || View::u32_le_at(bytes, start + marked_to_object::EXTENT_KIND)
                        != Some(marked_to_object::EXTENT_KIND_VALUE)
                    || bytes.get(start + marked_to_object::DIRECTION_KIND)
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
                if bytes.get(
                    start + unmarked_to_object::ZERO_RUN..start + unmarked_to_object::OPERATION,
                )? != [0; 10]
                    || View::u32_le_at(bytes, start + unmarked_to_object::EXTENT_KIND)
                        != Some(unmarked_to_object::EXTENT_KIND_VALUE)
                    || bytes.get(start + unmarked_to_object::DIRECTION_KIND)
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
    let result_operation = extrude_operation_at(bytes, start + operation)?;
    if (result_operation != DesignExtrudeOperation::NewBody) != boolean
        || !matches!(bytes.get(start + project_axis), Some(0 | 1))
        || bytes.get(start + zero_flags..start + owner_reference)? != [0; 3]
    {
        return None;
    }
    let solid = match bytes.get(start + solid)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let owner_record_index = marked_record_reference(bytes, start + owner_reference)?;
    let owner = to_object_revolve_owner(scope, parameter_owners, owner_record_index)?;
    let ordinal = |record_index: u32| {
        scope
            .reference_members()
            .values()
            .position(|value| *value == record_index)
    };
    ordinal(marked_record_reference(bytes, start + axis_reference)?)?;
    let side_two_at = start + side_two_at;
    let (side_two, final_reference_at) = if two_sided {
        let value = marked_record_reference(bytes, side_two_at)?;
        (
            Some(Located {
                value,
                offset: u64::try_from(side_two_at + 1).ok()?,
            }),
            side_two_at + MARKED_REFERENCE_LEN,
        )
    } else {
        if bytes.get(side_two_at) != Some(&0) {
            return None;
        }
        (None, side_two_at + 1)
    };
    if marked_record_reference(bytes, final_reference_at)
        .is_none_or(|reference| ordinal(reference).is_none())
    {
        return None;
    }
    let side_one_at = final_reference_at + MARKED_REFERENCE_LEN;
    let side_one = Located {
        value: marked_record_reference(bytes, side_one_at)?,
        offset: u64::try_from(side_one_at + 1).ok()?,
    };
    let side_one_ordinal = ordinal(side_one.value)?;
    if side_two.is_some_and(|side_two| {
        ordinal(side_two.value).is_none_or(|side_two_ordinal| side_two_ordinal >= side_one_ordinal)
    }) {
        return None;
    }
    Some(path_features::DesignRevolveConstruction {
        operation: result_operation,
        operation_offset: u64::try_from(start + operation).ok()?,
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
    matches!(scope.reference_members().len(), 6 | 8)
        && bytes.get(start + revolve::MARKER) == Some(&1)
        && View::u32_le_at(bytes, start + revolve::ZERO_VALUE) == Some(0)
        && View::u32_le_at(bytes, start + revolve::EXTENT_KIND) == Some(2)
        && bytes.get(start + revolve::DIRECTION_KIND) == Some(&0)
        && View::u32_le_at(bytes, start + revolve::STRUCTURAL_CONSTANT) == Some(1)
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
    {
        Some(length)
    } else {
        None
    }
}

pub(super) fn three_flag_loft_settings_loss(
    bytes: &[u8],
    scope: &DesignParameterScope,
    construction: &path_features::DesignLoftConstruction,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let operation_offset = usize::try_from(construction.operation_offset).ok()?;
    let (form, flags) = match operation_offset.checked_sub(start)? {
        three_flag_compact_loft::OPERATION => ("compact", three_flag_compact_loft::FLAGS),
        three_flag_standard_loft::OPERATION => ("standard", three_flag_standard_loft::FLAGS),
        _ => return None,
    };
    let [first, second, third] = bytes.get(start + flags..start + flags + 3)? else {
        return None;
    };
    Some(crate::loss::F3dLossCode::FeatureLoftSettingsAssumed.note(format!(
        "Loft scope {} stores the three-flag {form} prefix with flag bytes {first:02x} {second:02x} {third:02x} at prefix offset {flags}; the Loft settings these flags select are unresolved (DR-294), and a Loft projected from the scope uses closed false, ruled false, and linearize false.",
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

/// The `Loft` scope type version that settles the place of the tangent-edge
/// merge flag in the four-flag prefix forms and of the end conditions.
const SETTLED_LOFT_VERSION: u32 = 9;

/// The name of `type_version`, the version that the scope class row states,
/// where it is not `SETTLED_LOFT_VERSION`.
fn unsettled_loft_version(type_version: Option<u32>) -> Option<String> {
    match type_version {
        Some(SETTLED_LOFT_VERSION) => None,
        Some(version) => Some(format!("version {version}")),
        None => Some("no stated version".to_owned()),
    }
}

/// The loss of a Loft that states the merge flag of an unsettled scope type
/// version.
pub(super) fn loft_merge_flag_loss(
    scope: &DesignParameterScope,
    construction: &path_features::DesignLoftConstruction,
    type_version: Option<u32>,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    if construction.section_records.is_empty() {
        return None;
    }
    let version = unsettled_loft_version(type_version)?;
    construction.merge_flag?.set()?;
    Some(crate::loss::F3dLossCode::FeatureLoftMergeFlagAssumed.note(format!(
        "Loft scope {} has a scope type of {version}; the flag byte before its result operation is read as the tangent-edge merge flag, as in version {SETTLED_LOFT_VERSION} (DR-331).",
        scope.id
    )))
}

/// The loss of a Loft that states an end condition of an unsettled scope type
/// version.
pub(super) fn loft_end_condition_loss(
    scope: &DesignParameterScope,
    construction: &path_features::DesignLoftConstruction,
    type_version: Option<u32>,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    construction
        .first_condition
        .or(construction.last_condition)?;
    let version = unsettled_loft_version(type_version)?;
    Some(crate::loss::F3dLossCode::FeatureLoftEndConditionAssumed.note(format!(
        "Loft scope {} has a scope type of {version}; its end conditions are read as in version {SETTLED_LOFT_VERSION} (DR-331).",
        scope.id
    )))
}

/// The lists and the end conditions of a Loft scope body.
struct LoftBody {
    sections: Vec<u32>,
    rails: Vec<u32>,
    /// Offset of the six bytes after the rail list.
    trailer: usize,
    first_condition: Option<path_features::DesignLoftEndCondition>,
    last_condition: Option<path_features::DesignLoftEndCondition>,
}

/// The end-condition block of a Loft scope body.
struct LoftEnd {
    /// The condition, in a body form that has the condition word.
    condition: Option<path_features::DesignLoftEndCondition>,
}

/// The end-condition block at `at`: the head, the angle reference, the
/// condition word of a body form that has one, and the weight reference. A
/// block with a reference that `members` does not list has no condition.
fn loft_end_condition(
    bytes: &[u8],
    members: &[&u32],
    at: &mut usize,
    stated: bool,
) -> Option<LoftEnd> {
    let mut listed = true;
    let mut owner = |at: &mut usize| -> Option<Option<u32>> {
        if bytes.get(*at)? == &0 {
            *at += 1;
            return Some(None);
        }
        let target = crate::bytes::take_reference(bytes, at)?
            .local()
            .and_then(|(target, _)| u32::try_from(target).ok())
            .filter(|target| members.contains(&target));
        listed &= target.is_some();
        Some(target)
    };
    let alignment = View::u32_le_at(bytes, at.checked_add(loft_body::THIRD_WORD)?)?;
    *at = at.checked_add(loft_body::LEN)?;
    let angle_owner = owner(at)?;
    let word = if stated {
        let value = View::u32_le_at(bytes, *at)?;
        let offset = u64::try_from(*at).ok()?;
        *at += 4;
        Some((value, offset))
    } else {
        None
    };
    let weight_owner = owner(at)?;
    Some(LoftEnd {
        condition: word.filter(|_| listed).map(|(value, offset)| {
            path_features::DesignLoftEndCondition {
                alignment,
                value,
                offset,
                angle_owner,
                weight_owner,
            }
        }),
    })
}

/// The reading of the Loft scope body that starts at `body`.
fn loft_scope_body(bytes: &[u8], scope: &DesignParameterScope, body: usize) -> Option<LoftBody> {
    let members = scope.reference_members().values().collect::<Vec<_>>();
    let counted = |at: &mut usize| -> Option<Vec<u32>> {
        let count = usize::try_from(View::u32_le_at(bytes, *at)?).ok()?;
        if count > members.len() {
            return None;
        }
        *at += 4;
        let mut targets = Vec::new();
        for _ in 0..count {
            let (target, _) = crate::bytes::take_reference(bytes, at)?.local()?;
            targets.push(u32::try_from(target).ok()?);
        }
        Some(targets)
    };
    let reading = |stated: bool| -> Option<LoftBody> {
        let mut at = body;
        let last_condition = loft_end_condition(bytes, &members, &mut at, stated)?.condition;
        let rails = counted(&mut at)?;
        let trailer = at;
        at = at.checked_add(loft_trailer::LEN)?;
        crate::bytes::take_reference(bytes, &mut at)?;
        let sections = counted(&mut at)?;
        let in_table =
            |record: Option<u32>| record.is_some_and(|record| members.contains(&&record));
        (sections.len() >= 2
            && rails.iter().all(|rail| in_table(Some(*rail)))
            && sections
                .iter()
                .all(|section| in_table(section.checked_add(1))))
        .then(|| LoftBody {
            sections,
            rails,
            trailer,
            first_condition: loft_end_condition(bytes, &members, &mut at, stated)
                .and_then(|end| end.condition),
            last_condition,
        })
    };
    match (reading(true), reading(false)) {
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
    let scope_body = usize::try_from(scope.reference_count_offset())
        .ok()
        .and_then(|end| bytes.get(..end))
        .unwrap_or_default();
    let operation = |offset| {
        Some(match View::u32_le_at(bytes, offset)? {
            1 => DesignExtrudeOperation::Join,
            2 => DesignExtrudeOperation::Cut,
            3 => DesignExtrudeOperation::Intersect,
            4 => DesignExtrudeOperation::NewBody,
            _ => return None,
        })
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
                && !parameter_scope_payload_length(scope).is_some_and(|length| {
                    referenced_boolean_revolve_frame(length, scope.reference_members().len())
                }) =>
        {
            let angle = unique_revolve_angle_owner(scope, parameter_owners, None, 0)?;
            Some(DesignPathFeatureConstruction::Revolve(
                path_features::DesignRevolveConstruction {
                    operation: operation(start + revolve::OPERATION)?,
                    operation_offset: u64::try_from(start + revolve::OPERATION).ok()?,
                    travel: path_features::DesignRevolveTravel::Angle(
                        cadmpeg_ir::scalar::PositiveAngle::new(angle.evaluated_value().get())?,
                    ),
                    angle_record_index: angle.record_index(),
                    angle_offset: angle.evaluated_value_offset(),
                    second_side: None,
                    opposite_angle: None,
                    solid: None,
                    reversed: false,
                },
            ))
        }
        DesignFeatureFamily::Revolve
            if parameter_scope_payload_length(scope) == Some(372)
                && scope.reference_members().len() == 7
                && View::u32_le_at(bytes, start + revolve::EXTENT_KIND) == Some(2)
                && bytes.get(start + revolve::DIRECTION_KIND) == Some(&0) =>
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
            if angle.ordinal != 0
                || opposite.ordinal != 1
                || angle.value.get() <= 0.0
                || opposite.value.get() != 0.0
            {
                return None;
            }
            Some(DesignPathFeatureConstruction::Revolve(
                path_features::DesignRevolveConstruction {
                    operation: operation(start + revolve::OPERATION)?,
                    operation_offset: u64::try_from(start + revolve::OPERATION).ok()?,
                    travel: path_features::DesignRevolveTravel::Angle(
                        cadmpeg_ir::scalar::PositiveAngle::new(angle.value.get())?,
                    ),
                    angle_record_index,
                    angle_offset: angle.value_offset,
                    second_side: None,
                    opposite_angle: Some(crate::records::identity::Located {
                        value: opposite_angle_record_index,
                        offset: opposite.value_offset,
                    }),
                    solid: None,
                    reversed: false,
                },
            ))
        }
        DesignFeatureFamily::Revolve
            if parameter_scope_payload_length(scope) == Some(363)
                && scope.reference_members().len() == 8
                && bytes.get(
                    start + unmarked_u32_one::ZERO_RUN_10..start + unmarked_u32_one::OPERATION,
                ) == Some(&[0; 10])
                && View::u32_le_at(bytes, start + unmarked_u32_one::EXTENT_KIND) == Some(2)
                && bytes.get(start + unmarked_u32_one::DIRECTION_KIND) == Some(&0)
                && View::u32_le_at(bytes, start + unmarked_u32_one::U32_ONE) == Some(1)
                && bytes.get(start + unmarked_u32_one::ANGLE_REFERENCE_MARKER) == Some(&1)
                && bytes.get(
                    start + unmarked_u32_one::TRAILING_ZERO..start + unmarked_u32_one::LEN,
                ) == Some(&[0; 2]) =>
        {
            let angle_record_index = u32::try_from(View::u64_le_at(
                bytes,
                start + unmarked_u32_one::ANGLE_RECORD_INDEX,
            )?)
            .ok()?;
            if scope.reference_members().values().nth(6) != Some(&angle_record_index) {
                return None;
            }
            let angle =
                unique_revolve_angle_owner(scope, parameter_owners, Some(angle_record_index), 0)?;
            Some(DesignPathFeatureConstruction::Revolve(
                path_features::DesignRevolveConstruction {
                    operation: operation(start + unmarked_u32_one::OPERATION)?,
                    operation_offset: u64::try_from(start + unmarked_u32_one::OPERATION).ok()?,
                    travel: path_features::DesignRevolveTravel::Angle(
                        cadmpeg_ir::scalar::PositiveAngle::new(angle.evaluated_value().get())?,
                    ),
                    angle_record_index,
                    angle_offset: angle.evaluated_value_offset(),
                    second_side: None,
                    opposite_angle: None,
                    solid: None,
                    reversed: false,
                },
            ))
        }
        DesignFeatureFamily::Revolve
            if parameter_scope_payload_length(scope) == Some(373)
                && scope.reference_members().len() == 8
                && bytes.get(
                    start + direction_pair_revolve::ZERO_RUN_10
                        ..start + direction_pair_revolve::OPERATION,
                ) == Some(&[0; 10])
                && View::u32_le_at(bytes, start + direction_pair_revolve::EXTENT_KIND)
                    == Some(2)
                && bytes.get(
                    start + direction_pair_revolve::DIRECTION_KIND
                        ..start + direction_pair_revolve::ZERO_RUN_3,
                ) == Some(&[0, 1])
                && bytes.get(
                    start + direction_pair_revolve::ZERO_RUN_3
                        ..start + direction_pair_revolve::ANGLE_REFERENCE_MARKER,
                ) == Some(&[0; 3]) =>
        {
            let angle_record_index = marked_record_reference(
                bytes,
                start + direction_pair_revolve::ANGLE_REFERENCE_MARKER,
            )?;
            let angle =
                unique_revolve_angle_owner(scope, parameter_owners, Some(angle_record_index), 0)?;
            Some(DesignPathFeatureConstruction::Revolve(
                path_features::DesignRevolveConstruction {
                    operation: operation(start + direction_pair_revolve::OPERATION)?,
                    operation_offset: u64::try_from(start + direction_pair_revolve::OPERATION)
                        .ok()?,
                    travel: path_features::DesignRevolveTravel::Angle(
                        cadmpeg_ir::scalar::PositiveAngle::new(angle.evaluated_value().get())?,
                    ),
                    angle_record_index,
                    angle_offset: angle.evaluated_value_offset(),
                    second_side: None,
                    opposite_angle: None,
                    solid: None,
                    reversed: false,
                },
            ))
        }
        DesignFeatureFamily::Revolve => {
            typed_unmarked_u32_one_revolve_construction(bytes, scope, parameter_owners, start)
                .map(DesignPathFeatureConstruction::Revolve)
        }
        DesignFeatureFamily::Loft => {
            let compact = bytes.get(start + compact_loft::ZERO_RUN_10..start + compact_loft::FLAGS)
                == Some(&[0; 10])
                && bytes
                    .get(start + compact_loft::FLAGS..start + compact_loft::OPERATION)
                    .is_some_and(|flags| flags.iter().all(|&flag| flag <= 1))
                && bytes.get(start + compact_loft::ZERO_FLAG) == Some(&0)
                && View::u32_le_at(bytes, start + compact_loft::ALL_ONES) == Some(u32::MAX);
            let compact_three = bytes.get(
                start + three_flag_compact_loft::ZERO_RUN_10
                    ..start + three_flag_compact_loft::FLAGS,
            ) == Some(&[0; 10])
                && matches!(
                    bytes.get(
                        start + three_flag_compact_loft::FLAGS
                            ..start + three_flag_compact_loft::OPERATION
                    ),
                    Some([1, 1, 0 | 1])
                )
                && bytes.get(start + three_flag_compact_loft::ZERO_FLAG) == Some(&0)
                && View::u32_le_at(bytes, start + three_flag_compact_loft::ALL_ONES)
                    == Some(u32::MAX);
            let standard_prefix = bytes
                .get(start + standard_loft::ZERO_RUN_9..start + standard_loft::PRESENCE)
                == Some(&[0; 9])
                && bytes.get(start + standard_loft::PRESENCE) == Some(&1)
                && bytes.get(start + standard_loft::ZERO_RUN_4..start + standard_loft::FLAGS)
                    == Some(&[0; 4]);
            let reference = start + standard_loft::MARKED_REFERENCE;
            let standard = standard_prefix
                .then(|| match bytes.get(reference) {
                    Some(0) => Some(None),
                    Some(1) => View::u64_le_at(bytes, reference + 1)
                        .filter(|&target| {
                            target != 0 && bytes.get(reference + 9..reference + 11) == Some(&[0, 0])
                        })
                        .map(Some),
                    _ => None,
                })
                .flatten();
            let standard_three = bytes.get(
                start + three_flag_standard_loft::ZERO_RUN_9
                    ..start + three_flag_standard_loft::PRESENCE,
            ) == Some(&[0; 9])
                && bytes.get(start + three_flag_standard_loft::PRESENCE) == Some(&1)
                && bytes.get(
                    start + three_flag_standard_loft::ZERO_RUN_4
                        ..start + three_flag_standard_loft::FLAGS,
                ) == Some(&[0; 4])
                && bytes.get(start + three_flag_standard_loft::NULL_REFERENCE) == Some(&0);
            [
                compact.then_some((compact_loft::OPERATION, None, compact_loft::ALL_ONES, true)),
                compact_three.then_some((
                    three_flag_compact_loft::OPERATION,
                    None,
                    three_flag_compact_loft::ALL_ONES,
                    false,
                )),
                standard.map(|target| {
                    let reference_len = if target.is_some() {
                        MARKED_REFERENCE_LEN
                    } else {
                        1
                    };
                    (
                        standard_loft::OPERATION,
                        target,
                        standard_loft::MARKED_REFERENCE + reference_len,
                        true,
                    )
                }),
                standard_three.then_some((
                    three_flag_standard_loft::OPERATION,
                    None,
                    three_flag_standard_loft::NULL_REFERENCE + 1,
                    false,
                )),
            ]
            .into_iter()
            .flatten()
            .find_map(|(offset, reference_target, body, states_flags)| {
                let read = loft_scope_body(bytes, scope, start + body);
                let trailer = read.as_ref().map(|read| read.trailer);
                let (section_records, rail_groups) = read
                    .map(|read| (read.sections, read.rails))
                    .unwrap_or_default();
                let flag = |trailer: usize, field: usize| {
                    let at = trailer.checked_add(field)?;
                    Some(path_features::DesignStoredFlag {
                        value: *scope_body.get(at)?,
                        offset: u64::try_from(at).ok()?,
                    })
                };
                let bounded = loft_scope_body(scope_body, scope, start + body)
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
                Some(DesignPathFeatureConstruction::Loft(
                    path_features::DesignLoftConstruction {
                        operation: operation(start + offset)?,
                        operation_offset: u64::try_from(start + offset).ok()?,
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
                ))
            })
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
            // The marker is the lead flag of the controls after the operation.
            let marker = bytes.get(start + compact_sweep::MARKER).copied();
            let compact = bytes
                .get(start + compact_sweep::ZERO_RUN..start + compact_sweep::OPERATION)
                == Some(&[0; 10])
                && (marker == Some(1)
                    || (marker == Some(0)
                        && operation(start + compact_sweep::OPERATION).is_some()));
            let standard = bytes
                .get(start + standard_sweep::ZERO_RUN..start + standard_sweep::PRESENCE)
                == Some(&[0; 9])
                && bytes.get(start + standard_sweep::PRESENCE) == Some(&1)
                && View::u32_le_at(bytes, start + standard_sweep::ZERO_WORD) == Some(0);
            match candidate_lanes.as_slice() {
                [l0, l1, l2, l3, l4, l5] => {
                    let lanes = [*l0, *l1, *l2, *l3, *l4, *l5];
                    let op_offset = start
                        + if compact {
                            compact_sweep::OPERATION
                        } else {
                            standard_sweep::OPERATION
                        };
                    let form = six_lane_form(bytes, op_offset);
                    Some(DesignPathFeatureConstruction::Sweep(
                        path_features::DesignSweepConstruction {
                            operation: operation(op_offset)?,
                            operation_offset: u64::try_from(op_offset).ok()?,
                            values: lanes.iter().map(|(_, scalar)| scalar.value).collect(),
                            record_indexes: lanes
                                .iter()
                                .map(|(record_index, _)| *record_index)
                                .collect(),
                            value_offsets: lanes
                                .iter()
                                .map(|(_, scalar)| scalar.value_offset)
                                .collect(),
                            orientation: sweep_orientation(bytes, op_offset, form),
                            profile_scaling: sweep_profile_scaling(bytes, op_offset, form),
                            solid_flag: (compact || standard)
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
                [l0, l1]
                    if (scope.class_tag.as_str() == "372"
                        && scope.paired_class_tag.as_str() == "260"
                        && parameter_scope_payload_length(scope) == Some(423)
                        && scope.reference_members().len() == 9
                        && compact
                        && marker == Some(1))
                        || (standard
                            && two_lane_controls_hold(
                                scope_body,
                                start + standard_sweep::OPERATION,
                                [l0.0, l1.0],
                            )) =>
                {
                    let op_offset = start
                        + if compact {
                            compact_sweep::OPERATION
                        } else {
                            standard_sweep::OPERATION
                        };
                    let lanes = [*l0, *l1];
                    Some(DesignPathFeatureConstruction::Sweep(
                        path_features::DesignSweepConstruction {
                            operation: operation(op_offset)?,
                            operation_offset: u64::try_from(op_offset).ok()?,
                            values: lanes.iter().map(|(_, scalar)| scalar.value).collect(),
                            record_indexes: lanes
                                .iter()
                                .map(|(record_index, _)| *record_index)
                                .collect(),
                            value_offsets: lanes
                                .iter()
                                .map(|(_, scalar)| scalar.value_offset)
                                .collect(),
                            orientation: sweep_orientation(bytes, op_offset, SweepForm::Two),
                            profile_scaling: None,
                            solid_flag: None,
                        },
                    ))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// The form of the six-lane Sweep scope body whose result-operation u32 starts
/// at `operation`. The orientation u32 of the short form stands where the other
/// form stores a scalar-owner reference.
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
/// of the short six-lane form in one reference spelling. A lead flag of zero
/// leaves the other controls in place.
fn is_short_sweep(bytes: &[u8], operation: usize, typed: bool) -> Option<bool> {
    let byte = |field: usize| bytes.get(operation.checked_add(field)?).copied();
    let names = |field: usize| {
        let at = operation.checked_add(field)?;
        Some(crate::bytes::local_reference_target(bytes, at, typed).is_some())
    };
    let widen = if typed {
        path_features::TYPED_REFERENCE_GROWTH
    } else {
        0
    };
    let growth =
        |present: bool| usize::from(present) * (path_features::GUIDE_REFERENCE_GROWTH + widen);
    let [guide_face_at, rail_at, orientation_at] = short_sweep_fields(typed);
    let faces = names(guide_face_at)?;
    let rail = names(rail_at + growth(faces))?;
    let orientation = operation.checked_add(orientation_at + growth(faces) + growth(rail))?;
    let follow = short_sweep::ORIENTATION_FOLLOW - short_sweep::ORIENTATION;
    Some(
        matches!(byte(short_sweep::LEAD_FLAG)?, 0 | 1)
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
fn short_sweep_fields(typed: bool) -> [usize; 3] {
    let widen = if typed {
        path_features::TYPED_REFERENCE_GROWTH
    } else {
        0
    };
    let [faces, rail, orientation] = path_features::SHORT_SWEEP_REFERENCES;
    [
        short_sweep::GUIDE_FACE_REFERENCE + faces * widen,
        short_sweep::RAIL_REFERENCE + rail * widen,
        short_sweep::ORIENTATION + orientation * widen,
    ]
}

/// Whether the controls after the result-operation u32 at `operation` are those
/// of a two-lane Sweep: the lead bytes of the six-lane form, and the references
/// to the `AgainstDistance` and `AlongDistance` owners between null references.
fn two_lane_controls_hold(bytes: &[u8], operation: usize, lanes: [u32; 2]) -> bool {
    let [along, against] = lanes;
    let field = |field: usize| operation.checked_add(field);
    let reference = |at: usize| field(at).and_then(|at| marked_record_reference(bytes, at));
    sweep_lead_holds(bytes, operation)
        && reference(two_lane_sweep::AGAINST_REFERENCE) == Some(against)
        && field(two_lane_sweep::AGAINST_RAIL_NULL).and_then(|at| bytes.get(at)) == Some(&0)
        && reference(two_lane_sweep::ALONG_REFERENCE) == Some(along)
}

/// Whether the lead flag, the lead word and the zero pair of the long controls
/// follow the result-operation u32 at `operation`.
fn sweep_lead_holds(bytes: &[u8], operation: usize) -> bool {
    let field = |field: usize| operation.checked_add(field);
    field(six_lane_sweep::LEAD_FLAG).and_then(|at| bytes.get(at)) == Some(&1)
        && field(six_lane_sweep::LEAD_WORD).and_then(|at| View::u32_le_at(bytes, at)) == Some(3)
        && field(six_lane_sweep::ZERO_PAIR).and_then(|at| bytes.get(at..at.checked_add(2)?))
            == Some(&[0; 2])
}

/// The loss of a Sweep whose lead flag is zero.
pub(super) fn sweep_lead_flag_loss(
    bytes: &[u8],
    scope: &DesignParameterScope,
    construction: &path_features::DesignSweepConstruction,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    let at = usize::try_from(construction.operation_offset)
        .ok()?
        .checked_add(six_lane_sweep::LEAD_FLAG)?;
    (bytes.get(at) == Some(&0)).then(|| {
        crate::loss::F3dLossCode::FeatureSweepLeadFlagAssumed.note(format!(
            "Sweep scope {} stores zero in the flag after its result operation; the controls that are read keep the places and meanings that they have with the value one (DR-621).",
            scope.id
        ))
    })
}

/// Offset of the solid flag in `bytes` of a Sweep scope body of `form` whose
/// result-operation u32 starts at `op_offset`. In the six-lane form the lead
/// flag, lead word, and zero pair must stand before it.
fn sweep_solid_flag_offset(bytes: &[u8], op_offset: usize, form: SweepForm) -> Option<usize> {
    let leads = form != SweepForm::Six || sweep_lead_holds(bytes, op_offset);
    leads
        .then(|| op_offset.checked_add(form.solid_flag()?))
        .flatten()
}

/// Whether the Sweep scope body of `form` whose result-operation u32 starts at
/// `operation` names a guide-rail group.
fn sweep_names_rail(bytes: &[u8], operation: usize, form: SweepForm) -> bool {
    let typed = form == SweepForm::TypedShortSix;
    let names = |field: usize| {
        operation
            .checked_add(field)
            .is_some_and(|at| crate::bytes::local_reference_target(bytes, at, typed).is_some())
    };
    match form {
        SweepForm::Two => false,
        SweepForm::Six => names(six_lane_sweep::RAIL_REFERENCE),
        SweepForm::ShortSix | SweepForm::TypedShortSix => {
            let [faces, rail, _] = short_sweep_fields(typed);
            !names(faces) && names(rail)
        }
    }
}

/// The profile scaling of a six-lane Sweep scope that names a guide rail.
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

/// The section-orientation word in the Sweep scope body of `form` whose
/// result-operation u32 starts at `operation`. The word is a known
/// orientation, follows a marked reference and precedes a u32 one.
fn sweep_orientation(
    bytes: &[u8],
    operation: usize,
    form: SweepForm,
) -> Option<path_features::DesignSweepOrientation> {
    use path_features::DesignSweepOrientationKind as Kind;
    let (follow, follow_value) = match form {
        SweepForm::Six => (
            six_lane_sweep::ORIENTATION_FOLLOW - six_lane_sweep::ORIENTATION,
            six_lane_sweep::ORIENTATION_FOLLOW_VALUE,
        ),
        SweepForm::ShortSix | SweepForm::TypedShortSix => (
            short_sweep::ORIENTATION_FOLLOW - short_sweep::ORIENTATION,
            short_sweep::ORIENTATION_FOLLOW_VALUE,
        ),
        SweepForm::Two => (
            two_lane_sweep::ORIENTATION_FOLLOW - two_lane_sweep::ORIENTATION,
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
