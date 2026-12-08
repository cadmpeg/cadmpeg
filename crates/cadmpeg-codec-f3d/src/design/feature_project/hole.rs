// SPDX-License-Identifier: Apache-2.0
//! Hole projection.

use crate::ids::native_stream;
use crate::records::feature::scope::DesignParameterScope;

use crate::records::topology::face::DesignFaceOperand;

/// Tap type of a simple Hole.
pub(crate) const HOLE_TAP_SIMPLE: u32 = 0;

/// Tap type of a clearance Hole.
pub(crate) const HOLE_TAP_CLEARANCE: u32 = 1;

/// Whether the face operands of a Hole scope name at most its start face: no
/// operand (a sketch-point Hole); a direct `face` or `bounded_face` recipe
/// followed by a `bounded_face` recipe; or, on a face-point carrier, a `face`
/// or `bounded_face` recipe followed by three `bounded_face` recipes at
/// consecutive ordinals. Each operand is bound to its scope reference entry.
/// A further face operand, or a direct persistent face selection on a carrier
/// that sketch points do not place, can name an extent face, so it refuses the
/// form. When that test fails, it is repeated without the operand at
/// `body_follower`, a face operand that names no face.
pub(crate) fn hole_start_faces_only(
    scope: &DesignParameterScope,
    face_operands: &[DesignFaceOperand],
    body_follower: Option<u32>,
) -> Option<bool> {
    let all = start_faces_only(scope, face_operands, None);
    if all == Some(true) || body_follower.is_none() {
        return all;
    }
    start_faces_only(scope, face_operands, body_follower)
}

fn start_faces_only(
    scope: &DesignParameterScope,
    face_operands: &[DesignFaceOperand],
    skipped: Option<u32>,
) -> Option<bool> {
    use crate::records::recipes::ConstructionRecipeKind;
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
    Some(match faces.as_slice() {
        [] => true,
        [first, second] => {
            first.scope_reference_ordinal < second.scope_reference_ordinal && start_run(&faces)
        }
        [first, .., last] if faces.len() == 4 => {
            scope.hole_construction().is_some_and(
                crate::records::feature::hole::DesignHoleConstruction::placed_at_face_point,
            ) && last
                .scope_reference_ordinal
                .checked_sub(first.scope_reference_ordinal)
                == Some(3)
                && start_run(&faces)
        }
        _ => false,
    })
}
