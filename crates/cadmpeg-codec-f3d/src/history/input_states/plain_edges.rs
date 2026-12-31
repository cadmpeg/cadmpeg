// SPDX-License-Identifier: Apache-2.0
//! The plain edges of a state: the convex edges of closed shells between two
//! plane faces, each the only face in its plane, whose boundary edges are
//! straight.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_f3d_native::history_records::face_points::VertexPositions;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::keyed_rows::sole_owners;
use std::sync::OnceLock;

use cadmpeg_core::decode::index_from_u32;
use cadmpeg_ir::design::regions::linear_form;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::math::{Point3, Vector3};

use cadmpeg_f3d_native::history_records::{AsmHistoricalTopology, HistoricalFaceSurface};

const EPS_IN_PLANE_MM: f64 = 1.0e-6;

const EPS_PARALLEL_NORMALS: f64 = 1.0e-9;

const PROBE: Point3 = Point3 {
    x: 1.37,
    y: 2.91,
    z: 0.73,
};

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

    fn height(&self, point: Point3) -> f64 {
        self.outward.dot(Vector3::new(
            point.x - self.origin.x,
            point.y - self.origin.y,
            point.z - self.origin.z,
        ))
    }

    fn is_parallel_to(&self, other: &Self) -> bool {
        crate::design::face_resolve::parallel_vectors(
            self.outward,
            other.outward,
            EPS_PARALLEL_NORMALS,
        )
        .is_some()
    }

    fn shares_plane(&self, other: &Self) -> bool {
        self.is_parallel_to(other) && self.height(other.origin).abs() <= EPS_IN_PLANE_MM
    }

    fn holds(&self, points: &[Point3]) -> bool {
        points
            .iter()
            .all(|point| self.height(*point).abs() <= EPS_IN_PLANE_MM)
    }

    fn is_ahead_of(&self, points: &[Point3]) -> bool {
        let heights = points.iter().map(|point| self.height(*point));
        linear_form::Side::of_values(heights, EPS_IN_PLANE_MM) == linear_form::Side::Negative
    }
}

#[derive(Default)]
struct PlaneOrder {
    faces: Vec<(f64, i64)>,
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

fn flat_spans(surface: &NurbsSurface) -> Vec<Vec<Point3>> {
    let grid = surface.control_grid();
    let (Some(rows), Some(columns)) = (
        index_from_u32(surface.u_degree()).checked_add(1),
        index_from_u32(surface.v_degree()).checked_add(1),
    ) else {
        return Vec::new();
    };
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

fn can_be_flat(points: &[Point3]) -> bool {
    let Some(&origin) = points.first() else {
        return false;
    };
    let arm_of =
        |point: &Point3| Vector3::new(point.x - origin.x, point.y - origin.y, point.z - origin.z);
    let longer = |one: Vector3, other: Vector3| {
        if other.norm() > one.norm() {
            other
        } else {
            one
        }
    };
    let none = Vector3::new(0.0, 0.0, 0.0);
    let reach = points.iter().map(arm_of).fold(none, longer);
    let normal = points
        .iter()
        .map(|point| reach.cross(arm_of(point)))
        .fold(none, longer);
    // Two points in the plane differ by at most 2 e in height, so the triple
    // product of three arms is at most 6 e times the square of the longest.
    // The factor 8 leaves room for rounding.
    let bound = 8.0 * EPS_IN_PLANE_MM * reach.dot(reach);
    points
        .iter()
        .all(|point| normal.dot(arm_of(point)).abs() <= bound)
}

#[derive(Clone, Copy)]
enum EdgeFaces {
    One(i64),
    Two(i64, i64),
    Many,
}

impl EdgeFaces {
    #[inline]
    fn push(&mut self, face: i64) {
        *self = match *self {
            Self::One(first) => Self::Two(first, face),
            Self::Two(_, _) | Self::Many => Self::Many,
        };
    }

    #[inline]
    fn as_pair(self) -> Option<[i64; 2]> {
        match self {
            Self::Two(one, other) => Some([one, other]),
            Self::One(_) | Self::Many => None,
        }
    }

    #[inline]
    fn is_two(self) -> bool {
        matches!(self, Self::Two(_, _))
    }
}

pub(super) struct PlainEdges<'a> {
    topology: &'a AsmHistoricalTopology,
    sides: FastMap<i64, Side>,
    faces_of_edge: FastMap<i64, EdgeFaces>,
    edges_of_face: FastMap<i64, Vec<i64>>,
    ends: VertexPositions,
    closed: FastSet<i64>,
    alone: FastSet<i64>,
    plane_check: OnceLock<(PlaneOrder, Vec<Vec<Point3>>)>,
    has_unread_face: bool,
}

impl<'a> PlainEdges<'a> {
    pub(super) fn new(topology: &'a AsmHistoricalTopology) -> Self {
        let mut sampled = FastSet::with_capacity_and_hasher(
            topology.face_samples.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for sample in &topology.face_samples {
            sampled.insert(sample.face);
        }
        let has_unread_face = topology.faces.iter().any(|face| !sampled.contains(face));
        if has_unread_face {
            return Self {
                topology,
                sides: FastMap::default(),
                faces_of_edge: FastMap::default(),
                edges_of_face: FastMap::default(),
                ends: VertexPositions::new(topology),
                closed: FastSet::default(),
                alone: FastSet::default(),
                plane_check: OnceLock::new(),
                has_unread_face: true,
            };
        }
        let face_of_loop = sole_owners(&topology.face_loops);
        let mut sides = FastMap::with_capacity_and_hasher(
            topology.face_samples.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for sample in &topology.face_samples {
            if let HistoricalFaceSurface::Plane(plane) = &sample.surface {
                sides.insert(sample.face, Side::new(plane, sample.reversed));
            }
        }
        let mut faces_of_edge: FastMap<i64, EdgeFaces> = FastMap::with_capacity_and_hasher(
            topology.edges.len(),
            std::hash::BuildHasherDefault::default(),
        );
        let mut edges_of_face: FastMap<i64, Vec<i64>> = FastMap::with_capacity_and_hasher(
            topology.faces.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for coedge in &topology.coedge_topology {
            if let Some(&Some(face)) = face_of_loop.get(&coedge.owner_loop) {
                faces_of_edge
                    .entry(coedge.edge)
                    .and_modify(|existing| existing.push(face))
                    .or_insert(EdgeFaces::One(face));
                edges_of_face.entry(face).or_default().push(coedge.edge);
            }
        }
        let mut closed = FastSet::with_capacity_and_hasher(
            topology.faces.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for shell in &topology.shell_faces {
            let is_closed = shell.member_refs.iter().all(|face| {
                edges_of_face.get(face).is_some_and(|edges| {
                    edges
                        .iter()
                        .all(|edge| faces_of_edge.get(edge).is_some_and(|f| f.is_two()))
                })
            });
            if is_closed {
                closed.extend(shell.member_refs.iter().copied());
            }
        }
        let mut faces_of_surface: FastMap<i64, Option<i64>> = FastMap::with_capacity_and_hasher(
            topology.surfaces.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for binding in &topology.face_surfaces {
            cadmpeg_core::decode::insert_unique(
                &mut faces_of_surface,
                binding.carrier,
                binding.entity,
            );
        }
        let mut alone = FastSet::with_capacity_and_hasher(
            topology.faces.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for face in faces_of_surface.into_values().flatten() {
            alone.insert(face);
        }
        Self {
            topology,
            sides,
            faces_of_edge,
            edges_of_face,
            ends: VertexPositions::new(topology),
            closed,
            alone,
            plane_check: OnceLock::new(),
            has_unread_face: false,
        }
    }

    pub(super) fn contains(&self, edge: i64) -> bool {
        if self.has_unread_face {
            return false;
        }
        let Some([one, other]) = self.faces_of_edge.get(&edge).and_then(|f| f.as_pair()) else {
            return false;
        };
        let (Some(first), Some(second)) = (self.sides.get(&one), self.sides.get(&other)) else {
            return false;
        };
        if one == other
            || !self.closed.contains(&one)
            || !self.closed.contains(&other)
            || !self.alone.contains(&one)
            || !self.alone.contains(&other)
        {
            return false;
        }
        let (Some(first_corners), Some(second_corners)) = (self.corners(one), self.corners(other))
        else {
            return false;
        };
        first.is_ahead_of(&second_corners)
            && second.is_ahead_of(&first_corners)
            && self.is_alone_in_plane(one, first)
            && self.is_alone_in_plane(other, second)
    }

    fn is_alone_in_plane(&self, face: i64, side: &Side) -> bool {
        let (planes, flat) = self.plane_check.get_or_init(|| {
            let mut spans = Vec::new();
            for sample in &self.topology.face_samples {
                if let HistoricalFaceSurface::Nurbs(surface) = &sample.surface {
                    spans.extend(flat_spans(surface));
                }
            }
            (PlaneOrder::new(&self.sides), spans)
        });
        let shares = |other| other != face && side.shares_plane(&self.sides[&other]);
        !planes.near(side).any(shares) && !flat.iter().any(|span| side.holds(span))
    }

    fn corners(&self, face: i64) -> Option<Vec<Point3>> {
        let edges = self.edges_of_face.get(&face)?;
        let mut corners = Vec::with_capacity(edges.len().checked_mul(2)?);
        for &edge in edges {
            let [one, other] = self.faces_of_edge.get(&edge)?.as_pair()?;
            if self
                .sides
                .get(&one)?
                .is_parallel_to(self.sides.get(&other)?)
            {
                return None;
            }
            corners.extend(self.ends.edge_ends(edge)?);
        }
        Some(corners)
    }
}

#[cfg(test)]
mod tests;
