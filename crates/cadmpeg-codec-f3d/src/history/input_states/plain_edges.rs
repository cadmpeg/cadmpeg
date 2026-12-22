// SPDX-License-Identifier: Apache-2.0
//! The plain edges of a state: the convex edges of closed shells between two
//! plane faces, each the only face in its plane, whose boundary edges are
//! straight.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::WorkBudget;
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

    fn is_parallel_to(&self, other: &Self) -> bool {
        1.0 - self.outward.dot(other.outward).abs() <= EPS_PARALLEL_NORMALS
    }

    fn shares_plane(&self, other: &Self) -> bool {
        self.is_parallel_to(other) && self.height(other.origin).abs() <= EPS_IN_PLANE_MM
    }

    /// Whether the corners `points` of a face lie behind this face or in its
    /// plane, and one of them behind it.
    fn is_ahead_of(&self, points: &[Point3]) -> bool {
        let heights = || points.iter().map(|point| self.height(*point));
        heights().all(|height| height <= EPS_IN_PLANE_MM)
            && heights().any(|height| height < -EPS_IN_PLANE_MM)
    }
}

/// The parts of one state that show which of its edges are plain.
#[derive(Default)]
pub(super) struct PlainEdges {
    /// The outward sides of the plane faces.
    sides: HashMap<i64, Side>,
    /// The face of each coedge of an edge.
    faces_of_edge: HashMap<i64, Vec<i64>>,
    edges_of_face: HashMap<i64, Vec<i64>>,
    ends: HashMap<i64, [Point3; 2]>,
    /// The faces of the shells whose every edge has two coedges.
    closed: HashSet<i64>,
}

impl PlainEdges {
    /// The index of `topology`, empty where `work` cannot pay for it. An
    /// empty index shows no plain edge.
    pub(super) fn new(topology: &AsmHistoricalTopology, work: &WorkBudget) -> Self {
        let rows = topology.coedge_topology.len()
            + topology.face_loops.len()
            + topology.loops.len()
            + topology.face_samples.len()
            + topology.edge_vertices.len()
            + topology.vertex_points.len()
            + topology.point_positions.len()
            + topology.shell_faces.len()
            + topology.faces.len();
        if !work.charge_by(rows) {
            return Self::default();
        }
        let face_of_loop = topology
            .face_loops
            .iter()
            .flat_map(|face| {
                face.member_refs
                    .iter()
                    .map(|owned| (*owned, face.owner_ref))
            })
            .collect::<HashMap<_, _>>();
        let mut index = Self::default();
        for coedge in &topology.coedge_topology {
            if let Some(face) = face_of_loop.get(&coedge.owner_loop) {
                let faces = index.faces_of_edge.entry(coedge.edge).or_default();
                faces.push(*face);
                let edges = index.edges_of_face.entry(*face).or_default();
                edges.push(coedge.edge);
            }
        }
        for sample in &topology.face_samples {
            if let HistoricalFaceSurface::Plane(plane) = &sample.surface {
                let side = Side::new(plane, sample.reversed);
                index.sides.insert(sample.face, side);
            }
        }
        let points = topology
            .point_positions
            .iter()
            .map(|held| (held.point, held.position))
            .collect::<HashMap<_, _>>();
        let vertices = topology
            .vertex_points
            .iter()
            .filter_map(|binding| Some((binding.entity, *points.get(&binding.carrier)?)))
            .collect::<HashMap<_, _>>();
        for edge in &topology.edge_vertices {
            let ends = [edge.start_vertex, edge.end_vertex].map(|vertex| vertices.get(&vertex));
            if let [Some(start), Some(end)] = ends {
                index.ends.insert(edge.edge, [*start, *end]);
            }
        }
        for shell in &topology.shell_faces {
            let is_closed = shell.member_refs.iter().all(|face| {
                index.edges_of_face.get(face).is_some_and(|edges| {
                    edges
                        .iter()
                        .all(|edge| index.faces_of_edge[edge].len() == 2)
                })
            });
            if is_closed {
                index.closed.extend(shell.member_refs.iter().copied());
            }
        }
        index
    }

    /// Whether `edge` is plain. An edge whose check `work` cannot pay for is
    /// not.
    pub(super) fn contains(&self, edge: i64, work: &WorkBudget) -> bool {
        let Some([one, other]) = self.faces_of_edge.get(&edge).map(Vec::as_slice) else {
            return false;
        };
        let (Some(first), Some(second)) = (self.sides.get(one), self.sides.get(other)) else {
            return false;
        };
        let bounds = [one, other].map(|face| self.edges_of_face.get(face).map_or(0, Vec::len));
        if one == other
            || !self.closed.contains(one)
            || !self.closed.contains(other)
            || !work.charge_by(bounds[0] + bounds[1] + 2 * self.sides.len())
        {
            return false;
        }
        let (Some(first_corners), Some(second_corners)) =
            (self.corners(*one), self.corners(*other))
        else {
            return false;
        };
        first.is_ahead_of(&second_corners)
            && second.is_ahead_of(&first_corners)
            && self.is_alone(*one, first)
            && self.is_alone(*other, second)
    }

    /// Whether no other face lies in the plane of `side`, the side of `face`.
    fn is_alone(&self, face: i64, side: &Side) -> bool {
        !self
            .sides
            .iter()
            .any(|(other, held)| *other != face && side.shares_plane(held))
    }

    /// The ends of the boundary edges of `face`, where all of these edges are
    /// straight: each joins two planes that cross. The face then lies in the
    /// convex hull of the ends.
    fn corners(&self, face: i64) -> Option<Vec<Point3>> {
        let mut corners = Vec::new();
        for edge in self.edges_of_face.get(&face)? {
            let [one, other] = self.faces_of_edge.get(edge)?.as_slice() else {
                return None;
            };
            if self.sides.get(one)?.is_parallel_to(self.sides.get(other)?) {
                return None;
            }
            corners.extend(self.ends.get(edge)?);
        }
        Some(corners)
    }
}

#[cfg(test)]
mod tests;
