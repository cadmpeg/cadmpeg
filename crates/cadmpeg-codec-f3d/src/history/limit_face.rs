// SPDX-License-Identifier: Apache-2.0
//! Compare the two faces that the recipe of an Extrude start or termination
//! member gives with the state change of the Extrude.

use super::face_boundaries::{face_changes_across_state_chain, face_turnover_across_state_chain};
use super::face_operand_history::FaceOperandTransition;
use super::selection::unique_face_plane;
use crate::history_records::{AsmHistoricalPlane, AsmHistoricalTopology};
use cadmpeg_ir::geometry::parallel;
use std::collections::BTreeSet;

/// Millimetres between the plane of a limit face and the plane of a stored cap.
const LIMIT_CAP_POSITION_TOLERANCE: f64 = 1.0e-6;
/// Sine of the angle between the normals of a limit face and a stored cap.
const LIMIT_CAP_DIRECTION_TOLERANCE: f64 = 1.0e-9;

/// Whether the state change shows `bound`, the face whose complete boundary
/// the recipe binds, as the limit in place of `own`, the face that its names
/// give: the Extrude leaves `own` as it is, and it changes `bound`, or one of
/// its stored caps lies in the plane of `bound` and none in the plane of `own`.
pub(super) fn state_change_shows_bound_face(
    transition: &FaceOperandTransition<'_>,
    bound: i64,
    own: i64,
) -> bool {
    let &FaceOperandTransition {
        history,
        state,
        previous,
        topology,
        held,
        ..
    } = transition;
    let Some(changed) = face_changes_across_state_chain(history, state, previous.state_id) else {
        return false;
    };
    if changed.contains(&own) {
        return false;
    }
    if changed.contains(&bound) {
        return true;
    }
    let Some((result, turnover)) =
        held.topology(history, state)
            .zip(face_turnover_across_state_chain(
                history,
                state,
                previous.state_id,
            ))
    else {
        return false;
    };
    let caps = changed
        .into_iter()
        .chain(turnover.inserted)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|face| unique_face_plane(result, face))
        .collect::<Vec<_>>();
    has_cap(topology, bound, &caps) && !has_cap(topology, own, &caps)
}

/// Whether one of `caps` lies in the plane of `face`.
fn has_cap(topology: &AsmHistoricalTopology, face: i64, caps: &[&AsmHistoricalPlane]) -> bool {
    let Some(plane) = unique_face_plane(topology, face).and_then(AsmHistoricalPlane::point_normal)
    else {
        return false;
    };
    caps.iter()
        .filter_map(|cap| cap.point_normal())
        .filter_map(|cap| parallel::planes(plane, cap, LIMIT_CAP_DIRECTION_TOLERANCE))
        .any(|(_, distance)| distance.abs() <= LIMIT_CAP_POSITION_TOLERANCE)
}
