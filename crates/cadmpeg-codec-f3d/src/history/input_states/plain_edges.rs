// SPDX-License-Identifier: Apache-2.0
//! The plain edges of a state: the convex edges of closed shells between two
//! plane faces, each the only face in its plane, whose boundary edges are
//! straight.

use crate::history_records::fast_map::{FastMap, FastSet};

use cadmpeg_core::decode::index_from_u32;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::math::{Point3, Vector3};

use crate::history_records::{AsmHistoricalTopology, HistoricalFaceSurface};

/// Largest distance, in millimetres, of a point that counts as in a plane.
const EPS_IN_PLANE_MM: f64 = 1.0e-6;

/// Largest difference from one of the cosine between parallel normals.
const EPS_PARALLEL_NORMALS: f64 = 1.0e-9;

/// The point that orders the planes of a state by their distance from it. It
/// lies off the axes and the symmetry planes of a design, so that few planes
/// have the same distance.
const PROBE: Point3 = Point3 {
    x: 1.37,
    y: 2.91,
    z: 0.73,
};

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

    /// Whether all of `points` lie in the plane of the face.
    fn holds(&self, points: &[Point3]) -> bool {
        points
            .iter()
            .all(|point| self.height(*point).abs() <= EPS_IN_PLANE_MM)
    }

    /// Whether the corners `points` of a face lie behind this face or in its
    /// plane, and one of them behind it.
    fn is_ahead_of(&self, points: &[Point3]) -> bool {
        let heights = || points.iter().map(|point| self.height(*point));
        heights().all(|height| height <= EPS_IN_PLANE_MM)
            && heights().any(|height| height < -EPS_IN_PLANE_MM)
    }
}

/// The plane faces of a state in the order of the distance of their planes from
/// [`PROBE`].
#[derive(Default)]
struct PlaneOrder {
    faces: Vec<(f64, i64)>,
    /// The largest difference between the distances of two faces for which
    /// [`Side::shares_plane`] holds.
    spread: f64,
}

impl PlaneOrder {
    fn new(sides: &FastMap<i64, Side>) -> Self {
        let mut faces = sides
            .iter()
            .map(|(face, side)| (side.height(PROBE).abs(), *face))
            .collect::<Vec<_>>();
        faces.sort_unstable_by(|one, other| one.0.total_cmp(&other.0));
        let reach = sides
            .values()
            .map(|side| side.origin.distance(PROBE))
            .fold(0.0, f64::max);
        // Unit normals whose cosine differs from one by e are sqrt(2 e) apart.
        // The factor 2 leaves room for rounding.
        let turn = 2.0 * EPS_PARALLEL_NORMALS.sqrt();
        Self {
            faces,
            spread: EPS_IN_PLANE_MM + turn * reach,
        }
    }

    /// The faces that can lie in the plane of `side`.
    fn near(&self, side: &Side) -> impl Iterator<Item = i64> + '_ {
        let distance = side.height(PROBE).abs();
        let (low, high) = (distance - self.spread, distance + self.spread);
        let first = self.faces.partition_point(|(held, _)| *held < low);
        self.faces[first..]
            .iter()
            .take_while(move |(held, _)| *held <= high)
            .map(|(_, face)| *face)
    }
}

/// The poles of each span of `surface` that can be flat. A span lies in a plane
/// where all of its poles do.
fn flat_spans(surface: &NurbsSurface) -> Vec<Vec<Point3>> {
    let grid = surface.control_grid();
    let [rows, columns] =
        [surface.u_degree(), surface.v_degree()].map(|degree| index_from_u32(degree) + 1);
    let Some(last) = surface.v_count().checked_sub(columns) else {
        return Vec::new();
    };
    let mut spans = Vec::new();
    for band in grid.windows(rows) {
        for first in 0..=last {
            let span = band
                .iter()
                .flat_map(|row| row.iter().skip(first).take(columns))
                .map(|pole| pole.get())
                .collect::<Vec<_>>();
            if can_be_flat(&span) {
                spans.push(span);
            }
        }
    }
    spans
}

/// Whether a plane can hold all of `points` within [`EPS_IN_PLANE_MM`]. The
/// test admits every flat set and a few that are not flat.
fn can_be_flat(points: &[Point3]) -> bool {
    let Some(origin) = points.first() else {
        return false;
    };
    let arms = points
        .iter()
        .map(|point| Vector3::new(point.x - origin.x, point.y - origin.y, point.z - origin.z))
        .collect::<Vec<_>>();
    let longer = |one: Vector3, other: Vector3| {
        if other.norm() > one.norm() {
            other
        } else {
            one
        }
    };
    let none = Vector3::new(0.0, 0.0, 0.0);
    let reach = arms.iter().copied().fold(none, longer);
    let normal = arms.iter().map(|arm| reach.cross(*arm)).fold(none, longer);
    // Two points in the plane differ by at most 2 e in height, so the triple
    // product of three arms is at most 6 e times the square of the longest.
    // The factor 8 leaves room for rounding.
    let bound = 8.0 * EPS_IN_PLANE_MM * reach.dot(reach);
    arms.iter().all(|arm| normal.dot(*arm).abs() <= bound)
}

/// The parts of one state that show which of its edges are plain.
#[derive(Default)]
pub(super) struct PlainEdges {
    /// The outward sides of the plane faces.
    sides: FastMap<i64, Side>,
    /// The face of each coedge of an edge.
    faces_of_edge: FastMap<i64, Vec<i64>>,
    edges_of_face: FastMap<i64, Vec<i64>>,
    ends: FastMap<i64, [Point3; 2]>,
    /// The faces of the shells whose every edge has two coedges.
    closed: FastSet<i64>,
    /// The faces that share their surface with no other face.
    alone: FastSet<i64>,
    planes: PlaneOrder,
    /// The poles of the spans of the spline faces that can be flat.
    flat_spans: Vec<Vec<Point3>>,
    /// Whether the surface of a face of the state is not known. Such a face can
    /// lie in any plane.
    has_unread_face: bool,
}

impl PlainEdges {
    /// The index of `topology`, built in one pass over its rows and one sort of
    /// its plane faces.
    pub(super) fn new(topology: &AsmHistoricalTopology) -> Self {
        let mut face_of_loop = FastMap::with_capacity_and_hasher(
            topology.loop_coedges.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for face in &topology.face_loops {
            for &owned in &face.member_refs {
                face_of_loop.insert(owned, face.owner_ref);
            }
        }
        let mut index = Self {
            sides: FastMap::with_capacity_and_hasher(
                topology.face_samples.len(),
                std::hash::BuildHasherDefault::default(),
            ),
            faces_of_edge: FastMap::with_capacity_and_hasher(
                topology.edges.len(),
                std::hash::BuildHasherDefault::default(),
            ),
            edges_of_face: FastMap::with_capacity_and_hasher(
                topology.faces.len(),
                std::hash::BuildHasherDefault::default(),
            ),
            ends: FastMap::with_capacity_and_hasher(
                topology.edge_vertices.len(),
                std::hash::BuildHasherDefault::default(),
            ),
            closed: FastSet::with_capacity_and_hasher(
                topology.faces.len(),
                std::hash::BuildHasherDefault::default(),
            ),
            alone: FastSet::with_capacity_and_hasher(
                topology.faces.len(),
                std::hash::BuildHasherDefault::default(),
            ),
            ..Self::default()
        };
        for coedge in &topology.coedge_topology {
            if let Some(face) = face_of_loop.get(&coedge.owner_loop) {
                let faces = index.faces_of_edge.entry(coedge.edge).or_default();
                faces.push(*face);
                let edges = index.edges_of_face.entry(*face).or_default();
                edges.push(coedge.edge);
            }
        }
        let mut sampled = FastSet::with_capacity_and_hasher(
            topology.face_samples.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for sample in &topology.face_samples {
            sampled.insert(sample.face);
        }
        index.has_unread_face = topology.faces.iter().any(|face| !sampled.contains(face));
        for sample in &topology.face_samples {
            match &sample.surface {
                HistoricalFaceSurface::Plane(plane) => {
                    let side = Side::new(plane, sample.reversed);
                    index.sides.insert(sample.face, side);
                }
                HistoricalFaceSurface::Nurbs(surface) => {
                    index.flat_spans.extend(flat_spans(surface));
                }
                HistoricalFaceSurface::Cylinder(_)
                | HistoricalFaceSurface::Cone(_)
                | HistoricalFaceSurface::Sphere(_)
                | HistoricalFaceSurface::Torus(_) => {}
            }
        }
        index.planes = PlaneOrder::new(&index.sides);
        let mut points = FastMap::with_capacity_and_hasher(
            topology.point_positions.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for held in &topology.point_positions {
            points.insert(held.point, held.position);
        }
        let mut vertices = FastMap::with_capacity_and_hasher(
            topology.vertex_points.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for binding in &topology.vertex_points {
            if let Some(&pos) = points.get(&binding.carrier) {
                vertices.insert(binding.entity, pos);
            }
        }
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
        let mut faces_of_surface: FastMap<i64, Vec<i64>> = FastMap::with_capacity_and_hasher(
            topology.surfaces.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for binding in &topology.face_surfaces {
            let faces = faces_of_surface.entry(binding.carrier).or_default();
            faces.push(binding.entity);
        }
        index.alone = faces_of_surface
            .into_values()
            .filter(|faces| faces.len() == 1)
            .flatten()
            .collect();
        index
    }

    /// Whether `edge` is plain. The check walks the boundary edges of the two
    /// faces of `edge` once and looks up the planes of these faces.
    pub(super) fn contains(&self, edge: i64) -> bool {
        let Some([one, other]) = self.faces_of_edge.get(&edge).map(Vec::as_slice) else {
            return false;
        };
        let (Some(first), Some(second)) = (self.sides.get(one), self.sides.get(other)) else {
            return false;
        };
        if self.has_unread_face
            || one == other
            || !self.closed.contains(one)
            || !self.closed.contains(other)
            || !self.alone.contains(one)
            || !self.alone.contains(other)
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
            && self.is_alone_in_plane(*one, first)
            && self.is_alone_in_plane(*other, second)
    }

    /// Whether no other plane face and no flat span of a spline face of the state
    /// lies in the plane of `side`, the side of `face`.
    fn is_alone_in_plane(&self, face: i64, side: &Side) -> bool {
        let shares = |other| other != face && side.shares_plane(&self.sides[&other]);
        !self.planes.near(side).any(shares) && !self.flat_spans.iter().any(|span| side.holds(span))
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
