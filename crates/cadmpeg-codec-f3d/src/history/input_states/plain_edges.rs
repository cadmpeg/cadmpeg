// SPDX-License-Identifier: Apache-2.0
//! The edges of a state whose two sides are plain: a convex edge between two
//! plane faces, each the only face in its plane.

use std::collections::{BTreeSet, HashMap};

use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::math::{Point3, Vector3};

use crate::history_records::{AsmHistoricalTopology, HistoricalFaceSurface};

/// Largest distance, in millimetres, of a point that counts as in a plane.
const EPS_IN_PLANE_MM: f64 = 1.0e-6;

/// Largest difference from one of the cosine between parallel normals.
const EPS_PARALLEL_NORMALS: f64 = 1.0e-9;

/// The outward side of a plane face.
struct Side {
    origin: Point3,
    outward: Vector3,
}

impl Side {
    fn new(plane: &PlaneSurface, reversed: bool) -> Self {
        let normal = Vector3::from(*plane.frame().axis());
        Self {
            origin: plane.origin().get(),
            outward: normal.scale(if reversed { -1.0 } else { 1.0 }),
        }
    }

    /// The distance of `point` in front of the face.
    fn height(&self, point: Point3) -> f64 {
        self.outward.dot(Vector3::new(
            point.x - self.origin.x,
            point.y - self.origin.y,
            point.z - self.origin.z,
        ))
    }

    fn shares_plane(&self, other: &Self) -> bool {
        1.0 - self.outward.dot(other.outward).abs() <= EPS_PARALLEL_NORMALS
            && self.height(other.origin).abs() <= EPS_IN_PLANE_MM
    }

    /// Whether `points` lie behind the face or in its plane, and one of them
    /// behind it.
    fn is_ahead_of(&self, points: &[Point3]) -> bool {
        let heights = || points.iter().map(|point| self.height(*point));
        heights().all(|height| height <= EPS_IN_PLANE_MM)
            && heights().any(|height| height < -EPS_IN_PLANE_MM)
    }
}

/// The plain edges of `wanted`.
pub(super) fn plain_edges(
    topology: &AsmHistoricalTopology,
    wanted: &BTreeSet<i64>,
) -> BTreeSet<i64> {
    let face_of_loop = topology
        .face_loops
        .iter()
        .flat_map(|face| {
            face.member_refs
                .iter()
                .map(|owned| (*owned, face.owner_ref))
        })
        .collect::<HashMap<_, _>>();
    let mut faces_of: HashMap<i64, Vec<i64>> = HashMap::new();
    for coedge in &topology.coedge_topology {
        if wanted.contains(&coedge.edge) {
            if let Some(face) = face_of_loop.get(&coedge.owner_loop) {
                faces_of.entry(coedge.edge).or_default().push(*face);
            }
        }
    }
    if faces_of.is_empty() {
        return BTreeSet::new();
    }
    let sides = topology
        .face_samples
        .iter()
        .filter_map(|sample| match &sample.surface {
            HistoricalFaceSurface::Plane(plane) => {
                Some((sample.face, Side::new(plane, sample.reversed)))
            }
            _ => None,
        })
        .collect::<HashMap<_, _>>();
    let alone = |face: i64, side: &Side| {
        !sides
            .iter()
            .any(|(other, held)| *other != face && side.shares_plane(held))
    };
    let is_plain = |faces: &[i64]| {
        let [one, other] = faces else {
            return false;
        };
        let (Some(first), Some(second)) = (sides.get(one), sides.get(other)) else {
            return false;
        };
        let (Some(first_points), Some(second_points)) =
            (boundary(topology, *one), boundary(topology, *other))
        else {
            return false;
        };
        one != other
            && first.is_ahead_of(&second_points)
            && second.is_ahead_of(&first_points)
            && alone(*one, first)
            && alone(*other, second)
    };
    faces_of
        .into_iter()
        .filter(|(_, faces)| is_plain(faces))
        .map(|(edge, _)| edge)
        .collect()
}

/// A point inside each boundary edge of `face`, where the state shows them all.
fn boundary(topology: &AsmHistoricalTopology, face: i64) -> Option<Vec<Point3>> {
    let loops = topology
        .face_loops
        .iter()
        .filter(|owner| owner.owner_ref == face)
        .flat_map(|owner| owner.member_refs.iter().copied())
        .collect::<BTreeSet<_>>();
    let edges = topology
        .coedge_topology
        .iter()
        .filter(|coedge| loops.contains(&coedge.owner_loop))
        .map(|coedge| coedge.edge)
        .collect::<BTreeSet<_>>();
    let points = topology
        .edge_samples
        .iter()
        .filter(|sample| edges.contains(&sample.edge))
        .map(|sample| sample.interior)
        .collect::<Vec<_>>();
    (points.len() == edges.len()).then_some(points)
}

#[cfg(test)]
mod tests;
