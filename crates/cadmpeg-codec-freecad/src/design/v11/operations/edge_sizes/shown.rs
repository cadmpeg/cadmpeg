// SPDX-License-Identifier: Apache-2.0
//! What a stored fillet shows: the radius at each end of an edge of two flat
//! faces.
//!
//! The fillet of an edge of two flat faces that meet at the angle `a` touches
//! each of them at `radius / tan(a / 2)` from the edge. Where the edge ends at
//! a flat face normal to it, the result has a vertex at each of those points.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::{BodyId, EdgeId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::{Coedge, Edge, Face};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use crate::design::edge_sizes::ReadSizedEdges;
use crate::design::operand::ReadEdges;
use crate::design::placed;

/// The distance in millimetres below which two stored positions agree.
const POSITION_TOLERANCE: f64 = 1.0e-5;
/// The sine of the angle below which two stored directions agree.
const DIRECTION_TOLERANCE: f64 = 1.0e-6;
/// The most vertices of a result that the search for a point goes through.
const VERTEX_LIMIT: usize = 4096;

/// The current model and the vertices of the result.
pub(super) struct Shown<'a> {
    geometry: &'a Topology,
    faces: HashMap<&'a str, &'a Face>,
    /// The face of each loop.
    loops: HashMap<&'a str, &'a str>,
    vertices: Vec<Point3>,
}

/// A straight edge of two flat faces, in model space.
struct Ridge {
    ends: [Point3; 2],
    /// A direction across the edge in each face, toward or away from it.
    sides: [Vector3; 2],
}

impl<'a> Shown<'a> {
    /// The result of `bodies`. `None` where the model does not hold it.
    pub(super) fn of(geometry: &'a Topology, bodies: &[BodyId]) -> Option<Self> {
        let bodies = bodies.iter().map(BodyId::as_str).collect::<HashSet<_>>();
        let mut shown = Self {
            geometry,
            faces: geometry
                .faces
                .iter()
                .map(|face| (face.id.as_str(), face))
                .collect(),
            loops: geometry
                .loops
                .iter()
                .map(|ring| (ring.id.as_str(), ring.face.as_str()))
                .collect(),
            vertices: Vec::new(),
        };
        shown.vertices = shown.vertices_of(&bodies)?;
        Some(shown)
    }

    fn vertices_of(&self, bodies: &HashSet<&str>) -> Option<Vec<Point3>> {
        let geometry = self.geometry;
        let placements = geometry
            .bodies
            .iter()
            .filter(|body| bodies.contains(body.id.as_str()))
            .map(|body| {
                let placement = body.transform.unwrap_or_else(Transform::identity);
                (body.id.as_str(), placement)
            })
            .collect::<HashMap<_, _>>();
        let regions = geometry
            .regions
            .iter()
            .filter_map(|region| {
                let placement = placements.get(region.body.as_str())?;
                Some((region.id.as_str(), *placement))
            })
            .collect::<HashMap<_, _>>();
        let shells = geometry
            .shells
            .iter()
            .filter_map(|shell| Some((shell.id.as_str(), *regions.get(shell.region.as_str())?)))
            .collect::<HashMap<_, _>>();
        let used = geometry
            .coedges
            .iter()
            .filter_map(|coedge| {
                let face = self
                    .faces
                    .get(self.loops.get(coedge.owner_loop.as_str())?)?;
                Some((coedge.edge.as_str(), *shells.get(face.shell.as_str())?))
            })
            .collect::<HashMap<_, _>>();
        let mut points = HashMap::new();
        for edge in &geometry.edges {
            let Some(placement) = used.get(edge.id.as_str()) else {
                continue;
            };
            for vertex in edge.vertices() {
                points.insert(vertex.as_str(), *placement);
            }
        }
        if points.is_empty() || points.len() > VERTEX_LIMIT {
            return None;
        }
        let held = geometry
            .vertices
            .iter()
            .filter_map(|vertex| {
                let placement = points.get(vertex.id.as_str())?;
                Some((vertex.point.as_str(), *placement))
            })
            .collect::<HashMap<_, _>>();
        geometry
            .points
            .iter()
            .filter_map(|point| {
                let placement = held.get(point.id.as_str())?;
                Some(
                    placement
                        .apply_point(point.position().get())
                        .map(FinitePoint3::get),
                )
            })
            .collect()
    }

    /// The radii of the one edge of `set`, at its start and at its end. `None`
    /// where the result shows neither order of the two values, or both.
    pub(super) fn radii(&self, set: &ReadSizedEdges) -> Option<[PositiveLength; 2]> {
        let ReadEdges::Named { resolved, .. } = &set.edges else {
            return None;
        };
        let [edge] = resolved.as_slice() else {
            return None;
        };
        let ridge = self.ridge(edge)?;
        let [first, second] = set.sizes;
        let stored = self.holds(&ridge, [first, second]);
        let exchanged = self.holds(&ridge, [second, first]);
        match (stored, exchanged) {
            (true, false) => Some([first, second]),
            (false, true) => Some([second, first]),
            (true, true) | (false, false) => None,
        }
    }

    /// Whether a fillet of `ridge` with `radii` at its ends touches its faces
    /// at vertices of the result.
    fn holds(&self, ridge: &Ridge, radii: [PositiveLength; 2]) -> bool {
        [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)]
            .into_iter()
            .any(|(one, other)| {
                let cosine = one * other * ridge.sides[0].dot(ridge.sides[1]);
                // tan(a / 2) of the angle between the two directions.
                let half = ((1.0 - cosine) / (1.0 + cosine)).sqrt();
                ridge.ends.iter().zip(radii).all(|(end, radius)| {
                    let setback = radius.get() / half;
                    self.has(end.translated(ridge.sides[0], one * setback))
                        && self.has(end.translated(ridge.sides[1], other * setback))
                })
            })
    }

    fn has(&self, point: Point3) -> bool {
        self.vertices
            .iter()
            .any(|vertex| vertex.vector_from(point).norm() <= POSITION_TOLERANCE)
    }

    /// The edge `id`, where it is the intersection of two flat faces.
    fn ridge(&self, id: &EdgeId) -> Option<Ridge> {
        let geometry = self.geometry;
        let edge = geometry.edges.iter().find(|edge| edge.id == *id)?;
        let uses = geometry
            .coedges
            .iter()
            .filter(|coedge| coedge.edge == *id)
            .collect::<Vec<_>>();
        let [one, other] = uses.as_slice() else {
            return None;
        };
        let faces = [self.face(one)?, self.face(other)?];
        let placement = self.placement(faces[0])?;
        let ends = self.ends(edge, placement)?;
        let along = Vector3::from(UnitVector3::normalized(ends[1].vector_from(ends[0]))?);
        let side = |face: &Face| {
            let normal = self.normal(face, placement)?;
            if normal.dot(along).abs() > DIRECTION_TOLERANCE {
                return None;
            }
            UnitVector3::normalized(normal.cross(along)).map(Vector3::from)
        };
        let sides = [side(faces[0])?, side(faces[1])?];
        (sides[0].cross(sides[1]).norm() > DIRECTION_TOLERANCE).then_some(Ridge { ends, sides })
    }

    fn face(&self, coedge: &Coedge) -> Option<&'a Face> {
        let face = self.loops.get(coedge.owner_loop.as_str())?;
        self.faces.get(face).copied()
    }

    /// The placement of the body that holds `face`.
    fn placement(&self, face: &Face) -> Option<Transform> {
        let geometry = self.geometry;
        let shell = geometry.shells.iter().find(|row| row.id == face.shell)?;
        let region = geometry.regions.iter().find(|row| row.id == shell.region)?;
        let body = geometry.bodies.iter().find(|row| row.id == region.body)?;
        Some(body.transform.unwrap_or_else(Transform::identity))
    }

    fn ends(&self, edge: &Edge, placement: Transform) -> Option<[Point3; 2]> {
        let geometry = self.geometry;
        let position = |id: &str| {
            let vertex = geometry
                .vertices
                .iter()
                .find(|vertex| vertex.id.as_str() == id)?;
            let point = geometry
                .points
                .iter()
                .find(|point| point.id.as_str() == vertex.point.as_str())?;
            placement
                .apply_point(point.position().get())
                .map(FinitePoint3::get)
        };
        Some([
            position(edge.start()?.as_str())?,
            position(edge.end()?.as_str())?,
        ])
    }

    /// The unit normal of a flat face, on either side of it.
    fn normal(&self, face: &Face, placement: Transform) -> Option<Vector3> {
        let surface = self
            .geometry
            .surfaces
            .iter()
            .find(|surface| surface.id == face.surface)?;
        let surface = placed::surface(surface)?;
        let SolvedSurfaceGeometry::Plane(plane) = surface.as_ref() else {
            return None;
        };
        let axis = placement.apply_vector(Vector3::from(*plane.frame().axis()))?;
        UnitVector3::normalized(*axis.as_raw()).map(Vector3::from)
    }
}

#[cfg(test)]
mod tests;
