// SPDX-License-Identifier: Apache-2.0
//! Center face of a full-round Fillet by its stored center point.

use super::face_boundaries::face_deletions_across_state_chain;
use super::face_operand_history::FaceOperandTransition;
use cadmpeg_f3d_native::history_records::{AsmHistoricalEnvelopeCache, AsmHistoricalTopology};
use cadmpeg_f3d_native::records::feature::full_round::DesignFullRoundFace;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::HashSet;
use std::hash::BuildHasher;

/// Distance in millimetres within which a face holds a point, beside the
/// rounding of the stored point.
const CENTER_POINT_TOLERANCE: f64 = 1.0e-6;
use crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE as MILLIMETRES_PER_CENTIMETRE;

/// Selects the one deleted face that the center point of a full-round member
/// gives, where the recipe of the member resolves to no face or to several, else
/// the deleted face that the names of the recipe give. The names go before a
/// point that lies on the carrier of the face alone.
pub(super) fn bind_full_round_center(
    operand: &mut DesignFaceOperand,
    transition: &FaceOperandTransition<'_>,
) -> Option<LossNote> {
    if operand.resolved_face_slots.len() == 1 || operand.resolved_active_face.is_some() {
        return None;
    }
    let listed = transition.scope.full_rounds()?;
    let round = listed.round(operand.group_record_index()?)?;
    if round.selection.record_index != operand.record_index() {
        return None;
    }
    let deleted = face_deletions_across_state_chain(
        transition.history,
        transition.state,
        transition.previous.state_id,
    )?;
    let bounds = transition
        .held
        .face_envelopes(transition.history, transition.previous);
    let others = listed
        .rounds
        .iter()
        .filter(|other| other.group_record_index != round.group_record_index)
        .map(|other| center_point(&other.selection.center))
        .collect::<Vec<_>>();
    let point = center_point(&round.selection.center);
    let at_point = bounds
        .and_then(|bounds| deleted_face_at(transition.topology, &bounds, &deleted, point, &others));
    let face = match at_point {
        Some(CenterFace::Within(face)) => Some(face),
        Some(CenterFace::OnCarrier(face)) => {
            let named = super::deleted_named_face::named(operand, transition);
            (!matches!(named, Ok(Some(named)) if named != face)).then_some(face)
        }
        None => None,
    };
    let Some(face) = face else {
        return super::deleted_named_face::select(operand, transition);
    };
    operand.resolved_face_slots = vec![face];
    operand.recipe_face_bindings = None;
    Some(
        crate::loss::F3dLossCode::FeatureFilletFullRoundCenterPointAssumed.note(format!(
            "Face operand {} selects preceding face {face}, the one face that the full round deletes and that its stored center point gives.",
            operand.id
        )).about(&operand.id),
    )
}

fn center_point(face: &DesignFullRoundFace) -> Point3 {
    let [x, y, z] = face
        .point
        .map(|value| value.get() * MILLIMETRES_PER_CENTIMETRE);
    Point3::new(x, y, z)
}

/// The tolerance at `point`, whose stored coordinates have single precision.
fn tolerance_at(point: Point3) -> f64 {
    let largest = point.x.abs().max(point.y.abs()).max(point.z.abs());
    CENTER_POINT_TOLERANCE + largest * f64::from(f32::EPSILON)
}

/// How a center point gives its face.
#[derive(Debug, PartialEq)]
enum CenterFace {
    /// The bounds of the face hold the point.
    Within(i64),
    /// The carrier of the face holds the point, and no bounds show that the
    /// face does.
    OnCarrier(i64),
}

/// The one face of `deleted` whose plane or cylinder and whose `bounds` hold
/// `point`. The point is as old as the pick, and an earlier step can have moved
/// the ends of the face since. Where no face on such a carrier can hold the
/// point, it is the one face of `deleted` whose carrier does, unless one of
/// `others`, the center points of the other full rounds, lies on that carrier
/// too. A face without bounds can hold every point of its carrier.
fn deleted_face_at<S: BuildHasher>(
    topology: &AsmHistoricalTopology,
    bounds: &AsmHistoricalEnvelopeCache,
    deleted: &HashSet<i64, S>,
    point: Point3,
    others: &[Point3],
) -> Option<CenterFace> {
    let faces_at = |point: Point3| {
        let carriers = carriers_at(topology, point);
        topology
            .face_surfaces
            .iter()
            .filter(|binding| carriers.contains(&binding.carrier))
            .map(|binding| binding.entity)
            .collect::<Vec<_>>()
    };
    let (gone, kept): (Vec<_>, Vec<_>) = faces_at(point)
        .into_iter()
        .partition(|face| deleted.contains(face));
    let holds = |face: i64| bounds_hold(bounds, face, point);
    let can_hold = |face: &i64| holds(*face).unwrap_or(true);
    let mut within = gone.iter().copied().filter(can_hold);
    if let Some(face) = within.next() {
        if within.next().is_some() {
            return None;
        }
        if holds(face) == Some(true) {
            return Some(CenterFace::Within(face));
        }
    }
    let [face] = gone[..] else {
        return None;
    };
    let shared = others.iter().any(|other| faces_at(*other).contains(&face));
    (!shared && !kept.iter().any(can_hold)).then_some(CenterFace::OnCarrier(face))
}

/// The planes and cylinders of `topology` that hold `point`.
fn carriers_at(topology: &AsmHistoricalTopology, point: Point3) -> HashSet<i64> {
    let tolerance = tolerance_at(point);
    let planes = topology.surface_planes.iter().filter_map(|plane| {
        let distance = point.vector_from(plane.origin).dot(plane.normal.unit()?);
        (distance.abs() <= tolerance).then_some(plane.surface)
    });
    let cylinders = topology.surface_cylinders.iter().filter_map(|cylinder| {
        let axis = cylinder.axis.unit()?;
        let distance = point.vector_from(cylinder.origin).cross(axis).norm();
        ((distance - cylinder.radius.abs()).abs() <= tolerance).then_some(cylinder.surface)
    });
    planes.chain(cylinders).collect()
}

/// Whether the bounds of `face` hold `point`. `None` where the face has none.
fn bounds_hold(bounds: &AsmHistoricalEnvelopeCache, face: i64, point: Point3) -> Option<bool> {
    let tolerance = tolerance_at(point);
    let bounds = bounds.iter().find(|bounds| bounds.entity == face)?;
    Some(
        [
            (bounds.low.x, point.x, bounds.high.x),
            (bounds.low.y, point.y, bounds.high.y),
            (bounds.low.z, point.z, bounds.high.z),
        ]
        .into_iter()
        .all(|(low, value, high)| low - tolerance <= value && value <= high + tolerance),
    )
}

#[cfg(test)]
mod tests {
    use super::{deleted_face_at, CenterFace};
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

    fn selected(deleted: &[i64], point: [f64; 3]) -> Option<CenterFace> {
        let topology = topology();
        let deleted = deleted.iter().copied().collect::<HashSet<_>>();
        let bounds = &topology.face_envelopes;
        deleted_face_at(&topology, bounds, &deleted, point.into(), &[])
    }

    #[test]
    fn a_center_point_selects_the_deleted_face_that_holds_it() {
        assert_eq!(
            selected(&[1, 3], [1.0, 1.0, 3.0]),
            Some(CenterFace::Within(1))
        );
        assert_eq!(
            selected(&[1, 3], [0.0, 2.0, 0.5]),
            Some(CenterFace::Within(3))
        );
        assert_eq!(
            selected(&[1, 2], [6.0, 1.0, 3.0]),
            Some(CenterFace::Within(2))
        );
    }

    #[test]
    fn a_center_point_on_a_kept_face_or_off_every_carrier_selects_no_face() {
        assert_eq!(selected(&[1, 3], [6.0, 1.0, 3.0]), None);
        assert_eq!(selected(&[1, 3], [1.0, 1.0, 2.9]), None);
    }

    #[test]
    fn a_center_point_past_the_ends_of_the_faces_selects_the_one_on_its_carrier() {
        assert_eq!(
            selected(&[1, 3], [0.0, 2.0, 5.0]),
            Some(CenterFace::OnCarrier(3))
        );
        assert_eq!(
            selected(&[1, 3], [1.0, 9.0, 3.0]),
            Some(CenterFace::OnCarrier(1))
        );
        assert_eq!(selected(&[1, 2], [1.0, 9.0, 3.0]), None);
    }

    #[test]
    fn a_center_point_on_two_deleted_faces_selects_no_face() {
        assert_eq!(selected(&[1, 2], [3.5, 1.0, 3.0]), None);
    }

    #[test]
    fn a_face_without_bounds_can_hold_each_point_of_its_carrier() {
        let topology = topology();
        let at = |unread: i64, deleted: &[i64], point: [f64; 3]| {
            let mut bounds = topology.face_envelopes.clone();
            bounds.retain(|row| row.entity != unread);
            let deleted = deleted.iter().copied().collect::<HashSet<_>>();
            deleted_face_at(&topology, &bounds, &deleted, point.into(), &[])
        };
        let past = [1.0, 9.0, 3.0];
        assert_eq!(at(2, &[1, 3], past), None, "the kept face");
        assert_eq!(at(1, &[1, 3], past), Some(CenterFace::OnCarrier(1)));
        assert_eq!(at(2, &[1, 2], [1.0, 1.0, 3.0]), None);
        assert_eq!(at(2, &[1, 3], [1.0, 1.0, 3.0]), Some(CenterFace::Within(1)));
    }

    #[test]
    fn a_carrier_with_the_center_points_of_two_rounds_selects_only_by_bounds() {
        let topology = topology();
        let deleted = HashSet::from([1, 3]);
        let at = |point: [f64; 3], other: [f64; 3]| {
            let bounds = &topology.face_envelopes;
            deleted_face_at(&topology, bounds, &deleted, point.into(), &[other.into()])
        };
        let (within, past) = ([1.0, 1.0, 3.0], [1.0, 9.0, 3.0]);
        assert_eq!(at(within, past), Some(CenterFace::Within(1)));
        assert_eq!(at(past, within), None);
        assert_eq!(at(past, [1.0, 1.0, 4.0]), Some(CenterFace::OnCarrier(1)));
    }

    #[test]
    fn a_center_point_holds_to_the_precision_of_its_coordinates() {
        let at = |height: f64| {
            let mut topology = topology();
            let mut plane = topology.surface_planes.iter().next().unwrap().clone();
            plane.origin = Point3::new(0.0, 0.0, 700.0);
            topology.surface_planes = vec![plane].into();
            let deleted = HashSet::from([1]);
            let bounds = &topology.face_envelopes;
            let point = Point3::new(1.0, 1.0, height);
            deleted_face_at(&topology, bounds, &deleted, point, &[])
        };
        assert_eq!(at(700.00005), Some(CenterFace::OnCarrier(1)));
        assert_eq!(at(700.0005), None);
    }
}
