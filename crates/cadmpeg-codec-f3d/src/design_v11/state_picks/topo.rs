// SPDX-License-Identifier: Apache-2.0
//! The geometry of the solved model and of the stored states of one scope, by
//! entity id, and the entities that each body reaches.

use std::sync::{Arc, OnceLock};

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::{CurveGeometry, InlineCurve, InlineSurface, SurfaceGeometry};
use cadmpeg_ir::ids::{BodyId, CurveId, EdgeId, FaceId, VertexId};
use cadmpeg_ir::topology::{
    Coedge, Edge, EdgeEnds, Face, Loop, LoopBoundary, Point, Sense, Vertex,
};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use super::{EntityPool, LiveState, PagedBits};
use crate::history_records::fast_map::{FastMap, FastSet};

/// The faces and edges from which two threads index a topology.
const PARALLEL_INDEX_ENTITIES: usize = 1024;

/// The solved model that the scopes of one document share.
pub(super) struct BaseGeometry<'a> {
    pub(super) layer: TopoLayer<'a>,
    pub(super) reach: Reach<'a>,
}

impl<'a> BaseGeometry<'a> {
    pub(super) fn new(geometry: &'a Topology) -> Self {
        let parallel = cadmpeg_core::parallelism() > 1
            && geometry.faces.len() + geometry.edges.len() >= PARALLEL_INDEX_ENTITIES;
        let (layer, reach) = crate::scoped::join(
            parallel,
            || {
                let mut layer = TopoLayer::default();
                layer.record(geometry);
                layer
            },
            || Reach::new(geometry),
        );
        Self { layer, reach }
    }
}

/// A carrier with its inline form, which the first question for it makes.
struct CarrierRow<'a, G, I> {
    geometry: &'a G,
    inline: OnceLock<Option<I>>,
}

impl<'a, G, I: Clone> CarrierRow<'a, G, I> {
    const fn new(geometry: &'a G) -> Self {
        Self {
            geometry,
            inline: OnceLock::new(),
        }
    }

    fn inline(&self, form: impl FnOnce(&'a G) -> Option<I>) -> Option<I> {
        self.inline.get_or_init(|| form(self.geometry)).clone()
    }
}

/// The records of one or more topologies by id. The last record of an id
/// counts.
#[derive(Default)]
pub(super) struct TopoLayer<'a> {
    points: FastMap<&'a str, &'a Point>,
    vertices: FastMap<&'a str, &'a Vertex>,
    curves: FastMap<&'a str, CarrierRow<'a, CurveGeometry, InlineCurve>>,
    surfaces: FastMap<&'a str, CarrierRow<'a, SurfaceGeometry, InlineSurface>>,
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
        self.curves.extend(
            topology
                .curves
                .iter()
                .map(|row| (row.id.as_str(), CarrierRow::new(&row.geometry))),
        );
        self.surfaces.extend(
            topology
                .surfaces
                .iter()
                .map(|row| (row.id.as_str(), CarrierRow::new(&row.geometry))),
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

    /// Put the records of `later` in place of those with the same id.
    pub(super) fn merge(&mut self, later: Self) {
        self.points.extend(later.points);
        self.vertices.extend(later.vertices);
        self.curves.extend(later.curves);
        self.surfaces.extend(later.surfaces);
        self.edges.extend(later.edges);
        self.coedges.extend(later.coedges);
        self.loops.extend(later.loops);
        self.faces.extend(later.faces);
    }
}

/// The records of the stored states of a scope before those of the solved
/// model: a record that a state changed hides the one of the model.
pub(super) struct TopoIndex<'a> {
    base: &'a TopoLayer<'a>,
    pub(super) changed: TopoLayer<'a>,
}

impl<'a> TopoIndex<'a> {
    pub(super) fn new(base: &'a TopoLayer<'a>) -> Self {
        Self {
            base,
            changed: TopoLayer::default(),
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
            .inline(|geometry| geometry.solved().and_then(InlineCurve::from_solved))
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

    /// The direction of an edge that lies on a line.
    pub(super) fn edge_direction(&self, edge: &EdgeId, forward: bool) -> Option<UnitVector3> {
        let [start, end] = self.edge_endpoints(edge, forward)?;
        let (start, end) = (start.get(), end.get());
        let direction = UnitVector3::normalized(cadmpeg_ir::math::Vector3::new(
            end.x - start.x,
            end.y - start.y,
            end.z - start.z,
        ))?;
        matches!(
            self.edge_inline_curve(edge, forward),
            Some(InlineCurve::Line(_))
        )
        .then_some(direction)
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
            .inline(|geometry| geometry.solved().and_then(InlineSurface::from_solved))
    }

    /// The surface of a face and the `sense` of the face on it.
    pub(super) fn face_surface(&self, face: &FaceId) -> Option<(InlineSurface, Sense)> {
        let face = self.face(face)?;
        Some((self.inline_surface(face)?, face.sense))
    }

    /// The origin and outward unit normal of a planar face, oriented by the
    /// face's `sense`.
    pub(super) fn face_oriented_plane(
        &self,
        face: &FaceId,
    ) -> Option<(cadmpeg_ir::math::Point3, UnitVector3)> {
        let (InlineSurface::Plane(plane), sense) = self.face_surface(face)? else {
            return None;
        };
        let normal = *plane.frame().axis();
        let outward = if sense == Sense::Forward {
            normal
        } else {
            normal.reversed()
        };
        Some((plane.origin().get(), outward))
    }

    /// Whether a face states its loops in part, and the number of loops it
    /// states.
    pub(super) fn face_loop_info(&self, face: &FaceId) -> Option<(bool, usize)> {
        let loops = &self.face(face)?.loops;
        Some((loops.boundary().is_none(), loops.stated().count()))
    }
}

type Members<'a, T> = FastMap<&'a str, Vec<&'a T>>;

/// The entities that each body of a topology reaches.
pub(super) struct Reach<'a> {
    bodies: FastSet<&'a str>,
    body_regions: Members<'a, str>,
    region_shells: Members<'a, str>,
    shell_faces: Members<'a, FaceId>,
    shell_edges: Members<'a, EdgeId>,
    shell_vertices: Members<'a, VertexId>,
    face_loops: Members<'a, str>,
    loop_edges: Members<'a, EdgeId>,
    loop_vertices: Members<'a, VertexId>,
    edge_vertices: Members<'a, VertexId>,
}

impl<'a> Reach<'a> {
    pub(super) fn new(geometry: &'a Topology) -> Self {
        let mut body_regions = Members::default();
        for region in &geometry.regions {
            body_regions
                .entry(region.body.as_str())
                .or_default()
                .push(region.id.as_str());
        }
        let edges: FastSet<&str> = geometry.edges.iter().map(|edge| edge.id.as_str()).collect();
        let mut edge_vertices = Members::default();
        for edge in &geometry.edges {
            let vertices = edge.vertices().collect::<Vec<_>>();
            if !vertices.is_empty() {
                edge_vertices.insert(edge.id.as_str(), vertices);
            }
        }
        let mut region_shells = Members::default();
        let mut shell_edges = Members::default();
        let mut shell_vertices = Members::default();
        for shell in &geometry.shells {
            region_shells
                .entry(shell.region.as_str())
                .or_default()
                .push(shell.id.as_str());
            for edge in shell.wire_edges() {
                if edges.contains(edge.as_str()) {
                    shell_edges.entry(shell.id.as_str()).or_default().push(edge);
                }
            }
            let free = shell.free_vertices().collect::<Vec<_>>();
            if !free.is_empty() {
                shell_vertices.insert(shell.id.as_str(), free);
            }
        }
        let mut shell_faces = Members::default();
        for face in &geometry.faces {
            shell_faces
                .entry(face.shell.as_str())
                .or_default()
                .push(&face.id);
        }
        let mut face_loops = Members::default();
        let mut loop_vertices = Members::default();
        for loop_rec in &geometry.loops {
            face_loops
                .entry(loop_rec.face.as_str())
                .or_default()
                .push(loop_rec.id.as_str());
            let vertices = loop_rec.vertices().collect::<Vec<_>>();
            if !vertices.is_empty() {
                loop_vertices.insert(loop_rec.id.as_str(), vertices);
            }
        }
        let mut loop_edges = Members::default();
        for coedge in &geometry.coedges {
            if edges.contains(coedge.edge.as_str()) {
                loop_edges
                    .entry(coedge.owner_loop.as_str())
                    .or_default()
                    .push(&coedge.edge);
            }
        }
        Self {
            bodies: geometry
                .bodies
                .iter()
                .map(|body| body.id.as_str())
                .collect(),
            body_regions,
            region_shells,
            shell_faces,
            shell_edges,
            shell_vertices,
            face_loops,
            loop_edges,
            loop_vertices,
            edge_vertices,
        }
    }

    pub(super) fn extent<'b>(
        &self,
        bodies: impl IntoIterator<Item = &'b BodyId>,
        pool: &mut EntityPool,
    ) -> LiveState {
        let mut live = LiveBits::default();
        for body in bodies {
            if !self.bodies.contains(body.as_str()) {
                continue;
            }
            live.bodies.insert(pool.intern_body(body));
            for region in listed(&self.body_regions, body.as_str()) {
                for shell in listed(&self.region_shells, region) {
                    self.shell_extent(shell, &mut live, pool);
                }
            }
        }
        LiveState {
            bodies: Arc::new(live.bodies),
            faces: Arc::new(live.faces),
            edges: Arc::new(live.edges),
            vertices: Arc::new(live.vertices),
        }
    }

    fn shell_extent(&self, shell: &str, live: &mut LiveBits, pool: &mut EntityPool) {
        for vertex in listed(&self.shell_vertices, shell) {
            live.vertices.insert(pool.intern_vertex(vertex));
        }
        for edge in listed(&self.shell_edges, shell) {
            self.edge_extent(edge, live, pool);
        }
        for face in listed(&self.shell_faces, shell) {
            live.faces.insert(pool.intern_face(face));
            for loop_id in listed(&self.face_loops, face.as_str()) {
                for vertex in listed(&self.loop_vertices, loop_id) {
                    live.vertices.insert(pool.intern_vertex(vertex));
                }
                for edge in listed(&self.loop_edges, loop_id) {
                    self.edge_extent(edge, live, pool);
                }
            }
        }
    }

    fn edge_extent(&self, edge: &EdgeId, live: &mut LiveBits, pool: &mut EntityPool) {
        live.edges.insert(pool.intern_edge(edge));
        for vertex in listed(&self.edge_vertices, edge.as_str()) {
            live.vertices.insert(pool.intern_vertex(vertex));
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

fn listed<'m, 'a, T: ?Sized>(members: &'m Members<'a, T>, key: &str) -> &'m [&'a T] {
    members.get(key).map_or(&[], Vec::as_slice)
}

#[cfg(test)]
mod tests;
