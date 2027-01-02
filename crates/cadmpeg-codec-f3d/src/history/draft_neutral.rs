// SPDX-License-Identifier: Apache-2.0
//! The neutral face of a `Draft` by the lines about which the `Draft` turns the
//! planes of its faces.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::face_operand_history::FaceOperandTransition;
use super::EPS_HISTORY_PARALLEL_DIRECTIONS_E7;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::history_records::fast_map::FastSet;
use cadmpeg_f3d_native::history_records::surface_rows::{Carrier, StateRows};
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;

/// Distance in millimetres within which a plane holds a fixed line.
const FIXED_LINE_TOLERANCE: f64 = 1.0e-5;

/// A point and the unit normal of a plane.
type Plane = (Point3, Vector3);

/// A point and the direction, of any length, of a line.
type Line = (Point3, Vector3);

/// Selects the neutral face of a `Draft` with one anchor member, where no other
/// rule selects a face for that member.
pub(super) fn bind(
    operand: &mut DesignFaceOperand,
    transition: &FaceOperandTransition<'_>,
    groups: &[DesignConstructionOperandGroup],
) -> Option<LossNote> {
    if transition.scope.kind() != DesignFeatureKind::Draft
        || !operand.resolved_face_slots.is_empty()
        || operand.resolved_active_face.is_some()
        || !is_sole_anchor(operand, transition, groups)
    {
        return None;
    }
    let result = transition.history.topology(transition.state)?;
    let face = face_of_fixed_lines(transition.topology, &result)?;
    operand.resolved_face_slots = vec![face];
    operand.recipe_face_bindings = None;
    Some(
        F3dLossCode::DraftNeutralAnchorAssumed
            .note(format!(
                "Face operand {} selects preceding face {face} as the neutral face of its Draft, the one plane face that holds the line about which the Draft turns each plane: its recipe selects no face.",
                operand.id
            ))
            .about(&operand.id),
    )
}

fn is_sole_anchor(
    operand: &DesignFaceOperand,
    transition: &FaceOperandTransition<'_>,
    groups: &[DesignConstructionOperandGroup],
) -> bool {
    let stream = native_stream(&operand.id);
    let mut anchors = groups.iter().filter(|group| {
        native_stream(&group.id) == stream
            && group.scope_record_index == transition.scope.record_index
            && group.role() == DesignOperandRole::ROLE_0X21
            && !group.members().is_empty()
    });
    let (Some(anchor), None) = (anchors.next(), anchors.next()) else {
        return false;
    };
    operand.group_record_index() == Some(anchor.record_index)
        && matches!(anchor.members(), [member] if member.value == operand.record_index())
}

/// The one plane face of `before` whose plane stays and holds the fixed line of
/// every plane that turns on the way to `after`.
fn face_of_fixed_lines(
    before: &AsmHistoricalTopology,
    after: &AsmHistoricalTopology,
) -> Option<i64> {
    let (old, new) = (StateRows::new(before), StateRows::new(after));
    let mut turned = FastSet::default();
    let mut lines = Vec::new();
    for &face in &before.faces {
        let planes = plane(&old, face).zip(plane(&new, face));
        if let Some(line) = planes.and_then(|(from, to)| common_line(from, to)) {
            turned.insert(face);
            lines.push(line);
        }
    }
    if lines.is_empty() {
        return None;
    }
    let mut faces = before.faces.iter().copied().filter(|face| {
        !turned.contains(face)
            && plane(&old, *face)
                .is_some_and(|plane| lines.iter().all(|line| holds_line(plane, *line)))
    });
    faces.next().filter(|_| faces.next().is_none())
}

fn plane(rows: &StateRows<'_>, face: i64) -> Option<Plane> {
    let Carrier::Plane(row) = rows.carrier(face)? else {
        return None;
    };
    let (origin, normal) = row.point_normal()?;
    Some((origin, Vector3::from(normal)))
}

/// The line in which two planes meet, or `None` where they are parallel.
fn common_line((origin, normal): Plane, (other, turned): Plane) -> Option<Line> {
    let direction = normal.cross(turned);
    let sine = direction.norm();
    if sine <= EPS_HISTORY_PARALLEL_DIRECTIONS_E7 {
        return None;
    }
    let across = direction.cross(normal);
    let reach = other.vector_from(origin).dot(turned) / (sine * sine);
    Some((origin.translated(across, reach), direction))
}

fn holds_line((origin, normal): Plane, (point, direction): Line) -> bool {
    point.vector_from(origin).dot(normal).abs() <= FIXED_LINE_TOLERANCE
        && direction.dot(normal).abs() <= EPS_HISTORY_PARALLEL_DIRECTIONS_E7 * direction.norm()
}

#[cfg(test)]
mod tests {
    use super::face_of_fixed_lines;
    use cadmpeg_f3d_native::history_records::{
        AsmHistoricalCarrierBinding, AsmHistoricalPlane, AsmHistoricalTopology,
    };
    use cadmpeg_ir::math::{Point3, Vector3};

    type Faces<'a> = &'a [(i64, [f64; 3], [f64; 3])];

    fn state(faces: Faces<'_>) -> AsmHistoricalTopology {
        let mut topology = AsmHistoricalTopology::default();
        for &(face, origin, normal) in faces {
            let surface = face + 50;
            topology.faces.push(face);
            topology.face_surfaces.push(AsmHistoricalCarrierBinding {
                entity: face,
                carrier: surface,
            });
            topology.surface_planes.push(AsmHistoricalPlane {
                surface,
                origin: Point3::from(origin),
                normal: Vector3::from(normal),
            });
        }
        topology
    }

    const UP: [f64; 3] = [0.0, 0.0, 1.0];
    const TOP: (i64, [f64; 3], [f64; 3]) = (3, [5.0, 7.0, 4.0], UP);
    const BOTTOM: (i64, [f64; 3], [f64; 3]) = (4, [5.0, 7.0, 0.0], UP);

    /// The sides `x = 0` and `x = 9` turn about their lines in the plane
    /// `z = 4`.
    #[test]
    fn the_neutral_face_holds_the_fixed_line_of_every_turned_plane() {
        let left = (1, [0.0, 2.0, 1.0], [1.0, 0.0, 0.0]);
        let right = (2, [9.0, 2.0, 1.0], [1.0, 0.0, 0.0]);
        let turned_left = (1, [0.0, -3.0, 4.0], [0.8, 0.0, 0.6]);
        let turned_right = (2, [9.0, 1.0, 4.0], [0.8, 0.0, -0.6]);
        let before = state(&[left, right, TOP, BOTTOM]);
        let after = state(&[turned_left, turned_right, TOP, BOTTOM]);
        assert_eq!(face_of_fixed_lines(&before, &after), Some(3));
        assert_eq!(face_of_fixed_lines(&before, &before), None);
        // A second face in the plane `z = 4` leaves the choice open.
        let twin = (5, [1.0, 1.0, 4.0], UP);
        let before = state(&[left, right, TOP, BOTTOM, twin]);
        let after = state(&[turned_left, turned_right, TOP, BOTTOM, twin]);
        assert_eq!(face_of_fixed_lines(&before, &after), None);
        // The line of the other side lies in the plane `z = 0`.
        let lower = (2, [9.0, 1.0, 0.0], [0.8, 0.0, -0.6]);
        let before = state(&[left, right, TOP, BOTTOM]);
        let after = state(&[turned_left, lower, TOP, BOTTOM]);
        assert_eq!(face_of_fixed_lines(&before, &after), None);
    }
}
