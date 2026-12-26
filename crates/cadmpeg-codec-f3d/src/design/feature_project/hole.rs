// SPDX-License-Identifier: Apache-2.0
//! Hole projection.

use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;

use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;

pub(crate) const HOLE_TAP_SIMPLE: u32 = 0;

pub(crate) const HOLE_TAP_CLEARANCE: u32 = 1;

pub(crate) fn hole_start_faces_only(
    scope: &DesignParameterScope,
    face_operands: &[DesignFaceOperand],
    skipped: Option<u32>,
) -> Option<bool> {
    let stream = native_stream(&scope.id)?;
    if scope.hole_construction().is_some_and(|construction| {
        construction.face_selection.is_some() && !construction.placed_by_sketch_points()
    }) {
        return Some(false);
    }
    let mut faces: Vec<_> = face_operands
        .iter()
        .filter(|operand| {
            native_stream(&operand.id) == Some(stream)
                && operand.scope_record_index == scope.record_index
                && Some(operand.record_index()) != skipped
        })
        .collect();
    faces.sort_by_key(|operand| operand.scope_reference_ordinal);
    Some(start_face_form(scope, &faces))
}

/// Whether `faces`, face operands of the Hole `scope` in scope-reference order,
/// have a form of its start-face operands.
pub(crate) fn start_face_form(scope: &DesignParameterScope, faces: &[&DesignFaceOperand]) -> bool {
    use cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind;
    let bound = |operand: &DesignFaceOperand| {
        operand.group_record_index().is_none()
            && usize::try_from(operand.scope_reference_ordinal)
                .ok()
                .and_then(|ordinal| scope.reference_members().values().nth(ordinal))
                == Some(&operand.record_index())
    };
    let start_run = |faces: &[&DesignFaceOperand]| {
        faces.split_first().is_some_and(|(first, rest)| {
            matches!(
                first.recipe_kind,
                ConstructionRecipeKind::Face | ConstructionRecipeKind::BoundedFace
            ) && rest
                .iter()
                .all(|operand| operand.recipe_kind == ConstructionRecipeKind::BoundedFace)
        }) && faces.iter().all(|operand| bound(operand))
    };
    match faces {
        [] => true,
        [first, second] => {
            first.scope_reference_ordinal < second.scope_reference_ordinal && start_run(faces)
        }
        [first, .., last] if faces.len() == 4 => {
            scope.hole_construction().is_some_and(
                cadmpeg_f3d_native::records::feature::hole::DesignHoleConstruction::placed_at_face_point,
            ) && last
                .scope_reference_ordinal
                .checked_sub(first.scope_reference_ordinal)
                == Some(3)
                && start_run(faces)
        }
        _ => false,
    }
}
