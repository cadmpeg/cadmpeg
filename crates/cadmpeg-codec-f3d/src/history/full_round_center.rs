// SPDX-License-Identifier: Apache-2.0
//! Center face of a full-round Fillet by its stored center point.

use super::face_boundaries::face_deletions_across_state_chain;
use super::face_operand_history::FaceOperandTransition;
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_f3d_native::records::feature::full_round::DesignFullRoundFace;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::HashSet;
use std::hash::BuildHasher;

/// Distance in millimetres within which a face holds the stored center point.
const CENTER_POINT_TOLERANCE: f64 = 1.0e-6;
const MILLIMETRES_PER_CENTIMETRE: f64 = 10.0;

/// Selects the one deleted face that holds the center point of a full-round
/// member whose recipe resolves to no face or to several.
pub(super) fn bind_full_round_center(
    operand: &mut DesignFaceOperand,
    transition: &FaceOperandTransition<'_>,
) -> Option<LossNote> {
    if operand.resolved_face_slots.len() == 1 || operand.resolved_active_face.is_some() {
        return None;
    }
    let round = transition
        .scope
        .full_rounds()?
        .round(operand.group_record_index()?)?;
    if round.selection.record_index != operand.record_index() {
        return None;
    }
    let deleted = face_deletions_across_state_chain(
        transition.history,
        transition.state,
        transition.previous.state_id,
    )?;
    let face = deleted_face_at(
        transition.topology,
        &deleted,
        center_point(&round.selection.center),
    )?;
    operand.resolved_face_slots = vec![face];
    operand.recipe_face_bindings = None;
    Some(
        crate::loss::F3dLossCode::FeatureFilletFullRoundCenterPointAssumed.note(format!(
            "Face operand {} selects preceding face {face}, the one face that the full round deletes and that holds its stored center point.",
            operand.id
        )),
    )
}

fn center_point(face: &DesignFullRoundFace) -> Point3 {
    let [x, y, z] = face
        .point
        .map(|value| value.get() * MILLIMETRES_PER_CENTIMETRE);
    Point3::new(x, y, z)
}

/// The one face of `deleted` whose plane or cylinder and whose bounds hold
/// `point`.
fn deleted_face_at<S: BuildHasher>(
    topology: &AsmHistoricalTopology,
    deleted: &HashSet<i64, S>,
    point: Point3,
) -> Option<i64> {
    let mut faces = topology
        .face_surfaces
        .iter()
        .filter(|binding| {
            deleted.contains(&binding.entity)
                && carrier_holds(topology, binding.carrier, point)
                && bounds_hold(topology, binding.entity, point)
        })
        .map(|binding| binding.entity);
    let face = faces.next()?;
    faces.next().is_none().then_some(face)
}

fn carrier_holds(topology: &AsmHistoricalTopology, surface: i64, point: Point3) -> bool {
    let on_plane = topology
        .surface_planes
        .iter()
        .filter(|plane| plane.surface == surface)
        .any(|plane| {
            plane.normal.unit().is_some_and(|normal| {
                point.vector_from(plane.origin).dot(normal).abs() <= CENTER_POINT_TOLERANCE
            })
        });
    let on_cylinder = topology
        .surface_cylinders
        .iter()
        .filter(|cylinder| cylinder.surface == surface)
        .any(|cylinder| {
            cylinder.axis.unit().is_some_and(|axis| {
                let distance = point.vector_from(cylinder.origin).cross(axis).norm();
                (distance - cylinder.radius.abs()).abs() <= CENTER_POINT_TOLERANCE
            })
        });
    on_plane || on_cylinder
}

fn bounds_hold(topology: &AsmHistoricalTopology, face: i64, point: Point3) -> bool {
    topology
        .face_envelopes
        .iter()
        .filter(|bounds| bounds.entity == face)
        .any(|bounds| {
            [
                (bounds.low.x, point.x, bounds.high.x),
                (bounds.low.y, point.y, bounds.high.y),
                (bounds.low.z, point.z, bounds.high.z),
            ]
            .into_iter()
            .all(|(low, value, high)| {
                low - CENTER_POINT_TOLERANCE <= value && value <= high + CENTER_POINT_TOLERANCE
            })
        })
}

#[cfg(test)]
mod tests {
    use super::deleted_face_at;
    use cadmpeg_f3d_native::history_records::{
        AsmHistoricalCarrierBinding, AsmHistoricalCylinder, AsmHistoricalEnvelope,
        AsmHistoricalPlane, AsmHistoricalTopology,
    };
    use cadmpeg_ir::math::{Point3, Vector3};
    use std::collections::HashSet;

    fn bounds(entity: i64, low: [f64; 3], high: [f64; 3]) -> AsmHistoricalEnvelope {
        AsmHistoricalEnvelope {
            entity,
            boundary: Vec::new(),
            low: low.into(),
            high: high.into(),
        }
    }

    /// Faces 1 and 2 share the plane `z = 3`, and face 3 lies on a cylinder of
    /// radius 2 about the z axis.
    fn topology() -> AsmHistoricalTopology {
        let mut topology = AsmHistoricalTopology {
            faces: vec![1, 2, 3].into(),
            surfaces: vec![10, 30].into(),
            face_surfaces: [(1, 10), (2, 10), (3, 30)]
                .map(|(entity, carrier)| AsmHistoricalCarrierBinding { entity, carrier })
                .to_vec()
                .into(),
            surface_planes: vec![AsmHistoricalPlane {
                surface: 10,
                origin: Point3::new(0.0, 0.0, 3.0),
                normal: Vector3::new(0.0, 0.0, 1.0),
            }]
            .into(),
            surface_cylinders: vec![AsmHistoricalCylinder {
                surface: 30,
                origin: Point3::new(0.0, 0.0, 0.0),
                axis: Vector3::new(0.0, 0.0, 1.0),
                radius: 2.0,
            }]
            .into(),
            ..AsmHistoricalTopology::default()
        };
        topology
            .face_envelopes
            .push(bounds(1, [0.0, 0.0, 3.0], [4.0, 4.0, 3.0]));
        topology
            .face_envelopes
            .push(bounds(2, [3.0, 0.0, 3.0], [8.0, 4.0, 3.0]));
        topology
            .face_envelopes
            .push(bounds(3, [-2.0, -2.0, 0.0], [2.0, 2.0, 1.0]));
        topology
    }

    #[test]
    fn a_center_point_selects_the_deleted_face_that_holds_it() {
        let topology = topology();
        let deleted = HashSet::from([1, 3]);
        assert_eq!(
            deleted_face_at(&topology, &deleted, Point3::new(1.0, 1.0, 3.0)),
            Some(1)
        );
        assert_eq!(
            deleted_face_at(&topology, &deleted, Point3::new(0.0, 2.0, 0.5)),
            Some(3)
        );
    }

    #[test]
    fn a_center_point_on_a_kept_face_or_off_every_carrier_selects_no_face() {
        let topology = topology();
        let deleted = HashSet::from([1, 3]);
        for point in [
            Point3::new(6.0, 1.0, 3.0),
            Point3::new(1.0, 1.0, 2.9),
            Point3::new(0.0, 2.0, 5.0),
        ] {
            assert_eq!(deleted_face_at(&topology, &deleted, point), None);
        }
    }

    #[test]
    fn a_center_point_on_two_deleted_faces_selects_no_face() {
        assert_eq!(
            deleted_face_at(
                &topology(),
                &HashSet::from([1, 2]),
                Point3::new(3.5, 1.0, 3.0)
            ),
            None
        );
    }
}
