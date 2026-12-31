// SPDX-License-Identifier: Apache-2.0
//! The geometry of the solved model and of the stored states of one scope, by
//! entity id, and the entities that each body reaches.

use std::sync::Arc;

use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::geometry::{
    Curve, InlineCurve, InlineSurface, ProceduralCurve, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{BodyId, CurveId, EdgeId, FaceId, VertexId};
use cadmpeg_ir::queries::body_reach::{BodyIndex, UsedRecord};
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
use cadmpeg_ir::topology::{
    Coedge, Edge, EdgeEnds, Face, Loop, LoopBoundary, Point, Sense, Vertex,
};
use cadmpeg_ir::transform::Transform;

use super::{EntityPool, LiveState, PagedBits};
use cadmpeg_f3d_native::history_records::fast_map::FastMap;

pub(super) struct BaseGeometry<'a> {
    pub(super) layer: TopoLayer<'a>,
    pub(super) geometry: &'a Topology,
    pub(super) reach: Reach<'a>,
}

impl<'a> BaseGeometry<'a> {
    pub(super) fn new(geometry: &'a Topology) -> Self {
        let mut layer = TopoLayer::default();
        layer.record(geometry);
        let reach = Reach::new(geometry);
        Self {
            layer,
            geometry,
            reach,
        }
    }
}

#[derive(Default)]
pub(super) struct TopoLayer<'a> {
    points: FastMap<&'a str, &'a Point>,
    vertices: FastMap<&'a str, &'a Vertex>,
    curves: FastMap<&'a str, &'a Curve>,
    procedural_curves: FastMap<&'a str, &'a ProceduralCurve>,
    surfaces: FastMap<&'a str, &'a SurfaceGeometry>,
    edges: FastMap<&'a str, &'a Edge>,
    coedges: FastMap<&'a str, &'a Coedge>,
    loops: FastMap<&'a str, &'a Loop>,
    faces: FastMap<&'a str, &'a Face>,
}

impl<'a> TopoLayer<'a> {
    pub(super) fn record(&mut self, topology: &'a Topology) {
        self.points
            .extend(topology.points.iter().map(|row| (row.id.as_str(), row)));
        self.vertices
            .extend(topology.vertices.iter().map(|row| (row.id.as_str(), row)));
        self.curves
            .extend(topology.curves.iter().map(|row| (row.id.as_str(), row)));
        self.procedural_curves.extend(
            topology
                .procedural_curves
                .iter()
                .map(|row| (row.id.as_str(), row)),
        );
        self.surfaces.extend(
            topology
                .surfaces
                .iter()
                .map(|row| (row.id.as_str(), &row.geometry)),
        );
        self.edges
            .extend(topology.edges.iter().map(|row| (row.id.as_str(), row)));
        self.coedges
            .extend(topology.coedges.iter().map(|row| (row.id.as_str(), row)));
        self.loops
            .extend(topology.loops.iter().map(|row| (row.id.as_str(), row)));
        self.faces
            .extend(topology.faces.iter().map(|row| (row.id.as_str(), row)));
    }

    pub(super) fn merge(&mut self, later: Self) {
        self.points.extend(later.points);
        self.vertices.extend(later.vertices);
        self.curves.extend(later.curves);
        self.procedural_curves.extend(later.procedural_curves);
        self.surfaces.extend(later.surfaces);
        self.edges.extend(later.edges);
        self.coedges.extend(later.coedges);
        self.loops.extend(later.loops);
        self.faces.extend(later.faces);
    }
}

pub(super) struct TopoIndex<'a> {
    base: &'a TopoLayer<'a>,
    pub(super) changed: TopoLayer<'a>,
    /// The solved model and the records of each stored state.
    pub(super) stored: Vec<&'a Topology>,
}

impl<'a> TopoIndex<'a> {
    pub(super) fn new(base: &'a TopoLayer<'a>) -> Self {
        Self {
            base,
            changed: TopoLayer::default(),
            stored: Vec::new(),
        }
    }

    fn row<T>(
        &self,
        rows: impl for<'l> Fn(&'l TopoLayer<'a>) -> &'l FastMap<&'a str, T>,
        id: &str,
    ) -> Option<&T> {
        rows(&self.changed)
            .get(id)
            .or_else(|| rows(self.base).get(id))
    }

    fn edge(&self, edge: &EdgeId) -> Option<&'a Edge> {
        self.row(|layer| &layer.edges, edge.as_str()).copied()
    }

    fn face(&self, face: &FaceId) -> Option<&'a Face> {
        self.row(|layer| &layer.faces, face.as_str()).copied()
    }

    pub(super) fn vertex_position(&self, vertex: &VertexId) -> Option<FinitePoint3> {
        let vertex = self.row(|layer| &layer.vertices, vertex.as_str())?;
        let point = self.row(|layer| &layer.points, vertex.point.as_str())?;
        Some(point.position())
    }

    pub(super) fn edge_ends(&self, edge: &EdgeId) -> Option<&'a EdgeEnds> {
        self.edge(edge)?.ends.as_ref()
    }

    fn inline_curve(&self, curve: &CurveId) -> Option<InlineCurve> {
        self.row(|layer| &layer.curves, curve.as_str())?
            .geometry
            .solved()
            .and_then(InlineCurve::from_solved)
    }

    pub(super) fn edge_inline_curve(&self, edge: &EdgeId, forward: bool) -> Option<InlineCurve> {
        let mut curve = self.inline_curve(self.edge(edge)?.carrier.curve()?)?;
        if !forward {
            curve.reverse_parameterization()?;
        }
        Some(curve)
    }

    pub(super) fn edge_endpoints(&self, edge: &EdgeId, forward: bool) -> Option<[FinitePoint3; 2]> {
        let ends = self.edge_ends(edge)?;
        let start = self.vertex_position(&ends.start)?;
        let end = self.vertex_position(&ends.end)?;
        Some(if forward { [start, end] } else { [end, start] })
    }

    pub(super) fn edge_witness(
        &self,
        edge: &EdgeId,
        forward: bool,
    ) -> Option<cadmpeg_ir::design::selection::Witness> {
        let edge_row = self.edge(edge)?;
        let curve = edge_row
            .carrier
            .curve()
            .and_then(|id| self.row(|layer| &layer.curves, id.as_str()))
            .copied();
        let endpoints = self.edge_endpoints(edge, forward);
        let mut witness = cadmpeg_ir::design::selection::Witness::of_edge(
            edge_row,
            curve,
            curve
                .and_then(|curve| curve.geometry.procedural_construction())
                .and_then(|id| self.row(|layer| &layer.procedural_curves, id.as_str()))
                .copied(),
            endpoints,
        )
        .ok()?;
        if !forward {
            witness.direction = witness.direction.map(UnitVector3::reversed);
        }
        Some(witness)
    }

    pub(super) fn single_loop_face_boundary(
        &self,
        face: &FaceId,
    ) -> Option<(Option<InlineSurface>, Vec<InlineCurve>)> {
        let face = self.face(face)?;
        let mut loops = face.loops.stated();
        let (Some(only), None) = (loops.next(), loops.next()) else {
            return None;
        };
        let LoopBoundary::Ring(ring) = &self.row(|layer| &layer.loops, only.as_str())?.boundary
        else {
            return None;
        };
        let mut curves = Vec::with_capacity(ring.coedges().len());
        for coedge in ring.coedges() {
            let coedge = self.row(|layer| &layer.coedges, coedge.as_str())?;
            let forward = coedge.sense == Sense::Forward;
            let curve = coedge
                .use_curve
                .as_ref()
                .and_then(|used| self.inline_curve(&used.curve))
                .and_then(|mut curve| {
                    if !forward {
                        curve.reverse_parameterization()?;
                    }
                    Some(curve)
                })
                .or_else(|| self.edge_inline_curve(&coedge.edge, forward));
            curves.extend(curve);
        }
        Some((self.inline_surface(face), curves))
    }

    fn inline_surface(&self, face: &Face) -> Option<InlineSurface> {
        self.row(|layer| &layer.surfaces, face.surface.as_str())?
            .solved()
            .and_then(InlineSurface::from_solved)
    }

    pub(super) fn face_surface(&self, face: &FaceId) -> Option<(InlineSurface, Sense)> {
        let face = self.face(face)?;
        Some((self.inline_surface(face)?, face.sense))
    }

    pub(super) fn face_oriented_plane(
        &self,
        face: &FaceId,
    ) -> Option<(cadmpeg_ir::math::Point3, UnitVector3)> {
        let face = self.face(face)?;
        let Some(SolvedSurfaceGeometry::Plane(plane)) = self
            .row(|layer| &layer.surfaces, face.surface.as_str())?
            .solved()
        else {
            return None;
        };
        let normal = *plane.frame().axis();
        let outward = if face.sense == Sense::Forward {
            normal
        } else {
            normal.reversed()
        };
        Some((plane.origin().get(), outward))
    }

    /// The normal of `face` in each stored state. An operation can turn a face
    /// that keeps its identity. `None` where the face is not a plane in every
    /// state, or a transform places its body.
    pub(super) fn stored_plane_normals(&self, face: &FaceId) -> Option<Vec<UnitVector3>> {
        let stored = self.stored.as_slice();
        let mut normals = Vec::new();
        for face in stored
            .iter()
            .flat_map(|state| state.faces.iter())
            .filter(|row| row.id == *face)
        {
            let placed = stored
                .iter()
                .flat_map(|state| state.shells.iter())
                .filter(|shell| shell.id == face.shell)
                .flat_map(|shell| {
                    stored
                        .iter()
                        .flat_map(|state| state.regions.iter())
                        .filter(move |region| region.id == shell.region)
                })
                .flat_map(|region| {
                    stored
                        .iter()
                        .flat_map(|state| state.bodies.iter())
                        .filter(move |body| body.id == region.body)
                })
                .filter_map(|body| body.transform)
                .any(|transform| transform != Transform::identity());
            if placed {
                return None;
            }
            for surface in stored
                .iter()
                .flat_map(|state| state.surfaces.iter())
                .filter(|row| row.id == face.surface)
            {
                let InlineSurface::Plane(plane) =
                    InlineSurface::from_solved(surface.geometry.solved()?)?
                else {
                    return None;
                };
                normals.push(*plane.frame().axis());
            }
        }
        Some(normals)
    }

    pub(super) fn face_loop_info(&self, face: &FaceId) -> Option<(bool, usize)> {
        let loops = &self.face(face)?.loops;
        Some((loops.boundary().is_none(), loops.stated().count()))
    }
}

pub(super) struct Reach<'a>(BodyIndex<'a>);

impl<'a> Reach<'a> {
    pub(super) const fn new(geometry: &'a Topology) -> Self {
        Self(BodyIndex::new(geometry))
    }

    pub(super) fn extent<'b>(
        &self,
        bodies: impl IntoIterator<Item = &'b BodyId>,
        pool: &mut EntityPool,
    ) -> LiveState {
        let mut live = LiveBits::default();
        let records = self.0.records();
        for body in bodies {
            let Some(body) = records.bodies(body.as_str()) else {
                continue;
            };
            self.0
                .walk(UsedRecord::Body(&body.id), |record| match record {
                    UsedRecord::Body(id) => live.bodies.insert(pool.intern_body(id)),
                    UsedRecord::Face(id) => live.faces.insert(pool.intern_face(id)),
                    UsedRecord::Edge(id) => {
                        records.edges(id.as_str()).is_some()
                            && live.edges.insert(pool.intern_edge(id))
                    }
                    UsedRecord::Vertex(id) => {
                        live.vertices.insert(pool.intern_vertex(id));
                        false
                    }
                    UsedRecord::Coedge(_)
                    | UsedRecord::Loop(_)
                    | UsedRecord::Shell(_)
                    | UsedRecord::Region(_) => true,
                    _ => false,
                });
        }
        LiveState {
            bodies: Arc::new(live.bodies),
            faces: Arc::new(live.faces),
            edges: Arc::new(live.edges),
            vertices: Arc::new(live.vertices),
        }
    }
}

#[derive(Default)]
struct LiveBits {
    bodies: PagedBits,
    faces: PagedBits,
    edges: PagedBits,
    vertices: PagedBits,
}

#[cfg(test)]
mod tests;
