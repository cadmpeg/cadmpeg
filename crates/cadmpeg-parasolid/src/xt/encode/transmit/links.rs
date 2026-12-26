// SPDX-License-Identifier: Apache-2.0
//! The links between the nodes of one body.
//!
//! `parasolid.md` §5.1 "The chains of a body" and §5.3 "The first REGION of a
//! BODY is the infinite void" state them.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{
    BodyId, CurveId, EdgeId, FaceId, LoopId, PointId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::topology::{BodyKind, Coedge, LoopBoundary, Region, Sense};

use super::{
    edge_ends, end_fins, need, node, node_with_count, CurvePlan, Sink, Sources, SurfacePlan,
};
use crate::records::node_type as kind;

/// The owner and the chain neighbours of one geometry node.
#[derive(Clone, Copy)]
pub(super) struct Attachment {
    pub(super) owner: u32,
    pub(super) next: u32,
    pub(super) previous: u32,
    pub(super) geometric_owner: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Neighbours {
    pub(super) previous: u32,
    pub(super) next: u32,
}

const NO_NEIGHBOURS: Neighbours = Neighbours {
    previous: 1,
    next: 1,
};

/// The first node of each chain that a BODY heads.
#[derive(Clone, Copy)]
pub(super) struct BodyHeads {
    pub(super) surface: u32,
    pub(super) curve: u32,
    pub(super) point: u32,
    pub(super) region: u32,
    pub(super) edge: u32,
    pub(super) vertex: u32,
}

const NO_HEADS: BodyHeads = BodyHeads {
    surface: 1,
    curve: 1,
    point: 1,
    region: 1,
    edge: 1,
    vertex: 1,
};

/// One void REGION that the model does not state.
pub(super) struct VoidRegion {
    pub(super) xmt: u32,
    pub(super) body: u32,
    pub(super) shell: u32,
}

/// The SHELL of a void REGION: the front side of the faces that `front` heads.
pub(super) struct VoidShell {
    pub(super) xmt: u32,
    pub(super) region: u32,
    pub(super) front: u32,
}

/// A `GEOMETRIC_OWNER`: the dependence of the curve `owner` on the curve or the
/// surface `shared`.
struct GeometricOwner {
    xmt: u32,
    owner: u32,
    shared: u32,
}

/// The attribute chains of a BODY: one chain, of the colour attributes.
struct AttributeList {
    xmt: u32,
    block: u32,
    body: u32,
    first: u32,
}

/// The links of a stream, by node XMT.
#[derive(Default)]
pub(super) struct Links {
    neighbours: BTreeMap<u32, Neighbours>,
    owners: BTreeMap<u32, u32>,
    heads: BTreeMap<u32, BodyHeads>,
    /// The SHELL at the front of the faces of a SHELL.
    fronts: BTreeMap<ShellId, u32>,
    first_fins: BTreeMap<u32, u32>,
    next_fins: BTreeMap<u32, u32>,
    /// The rings of the FACEs on one surface and of the EDGEs on one curve.
    carrier_rings: BTreeMap<u32, Neighbours>,
    geometric_owners: Vec<GeometricOwner>,
    /// The first `GEOMETRIC_OWNER` of a curve or a surface.
    first_geometric_owners: BTreeMap<u32, u32>,
    attribute_lists: Vec<AttributeList>,
    pub(super) void_regions: Vec<VoidRegion>,
    pub(super) void_shells: Vec<VoidShell>,
}

fn head(chain: &[u32]) -> u32 {
    chain.first().copied().unwrap_or(1)
}

impl Links {
    fn chain(&mut self, members: &[u32]) {
        for (at, member) in members.iter().enumerate() {
            let previous = at.checked_sub(1).and_then(|at| members.get(at));
            self.neighbours.insert(
                *member,
                Neighbours {
                    previous: previous.copied().unwrap_or(1),
                    next: members.get(at + 1).copied().unwrap_or(1),
                },
            );
        }
    }

    fn ring(&mut self, members: &[u32]) {
        let (Some(first), Some(last)) = (members.first(), members.last()) else {
            return;
        };
        for (at, member) in members.iter().enumerate() {
            let previous = at.checked_sub(1).and_then(|at| members.get(at));
            self.carrier_rings.insert(
                *member,
                Neighbours {
                    previous: *previous.unwrap_or(last),
                    next: *members.get(at + 1).unwrap_or(first),
                },
            );
        }
    }

    /// The neighbours of a FACE on its surface, or of an EDGE or a
    /// `GEOMETRIC_OWNER` on its carrier.
    pub(super) fn on_carrier(&self, xmt: u32) -> Neighbours {
        self.carrier_rings
            .get(&xmt)
            .copied()
            .unwrap_or(NO_NEIGHBOURS)
    }

    pub(super) fn attribute_chains(&self, body: u32) -> u32 {
        self.attribute_lists
            .iter()
            .find(|list| list.body == body)
            .map_or(1, |list| list.xmt)
    }

    pub(super) fn neighbours(&self, xmt: u32) -> Neighbours {
        self.neighbours.get(&xmt).copied().unwrap_or(NO_NEIGHBOURS)
    }

    pub(super) fn owner(&self, xmt: u32) -> u32 {
        self.owners.get(&xmt).copied().unwrap_or(1)
    }

    /// The place of a geometry node that `owner` names directly.
    pub(super) fn attachment(&self, xmt: u32, owner: u32) -> Attachment {
        let Neighbours { previous, next } = self.neighbours(xmt);
        Attachment {
            owner: self.owners.get(&xmt).copied().unwrap_or(owner),
            next,
            previous,
            geometric_owner: self.first_geometric_owners.get(&xmt).copied().unwrap_or(1),
        }
    }

    pub(super) fn heads(&self, body: u32) -> BodyHeads {
        self.heads.get(&body).copied().unwrap_or(NO_HEADS)
    }

    pub(super) fn front(&self, shell: &ShellId) -> Option<u32> {
        self.fronts.get(shell).copied()
    }

    pub(super) fn first_fin(&self, vertex: u32) -> u32 {
        self.first_fins.get(&vertex).copied().unwrap_or(1)
    }

    pub(super) fn next_fin(&self, fin: u32) -> u32 {
        self.next_fins.get(&fin).copied().unwrap_or(1)
    }
}

#[derive(Default)]
struct Members {
    edges: Vec<u32>,
    vertices: Vec<u32>,
    surfaces: Vec<u32>,
    curves: Vec<u32>,
    points: Vec<u32>,
}

/// The body on whose faces a loop lies.
fn loop_bodies<'a>(sources: &Sources<'a>) -> BTreeMap<&'a LoopId, &'a BodyId> {
    let geometry = &sources.ir.geometry;
    let regions: BTreeMap<_, _> = geometry
        .regions
        .iter()
        .map(|region| (&region.id, &region.body))
        .collect();
    let shells: BTreeMap<_, _> = geometry
        .shells
        .iter()
        .filter_map(|shell| Some((&shell.id, *regions.get(&shell.region)?)))
        .collect();
    let faces: BTreeMap<_, _> = geometry
        .faces
        .iter()
        .filter_map(|face| Some((&face.id, *shells.get(&face.shell)?)))
        .collect();
    geometry
        .loops
        .iter()
        .filter_map(|loop_| Some((&loop_.id, *faces.get(&loop_.face)?)))
        .collect()
}

/// The first face of each shell that bounds a volume: a shell of faces alone.
fn bounding_shells<'a>(sources: &Sources<'a>) -> Result<BTreeMap<&'a ShellId, u32>, CodecError> {
    let geometry = &sources.ir.geometry;
    let child_lists = geometry.child_lists();
    geometry
        .shells
        .iter()
        .filter(|shell| {
            shell.wire_edges().next().is_none() && shell.free_vertices().next().is_none()
        })
        .filter_map(|shell| Some((shell, child_lists.stated_shell_faces(&shell.id).first()?)))
        .map(|(shell, face)| Ok((&shell.id, need(&sources.indices.faces, &face.id, "face")?)))
        .collect()
}

/// Whether the shells of these regions state on which side the outside lies.
/// A lump inside a cavity of another lump is not told from one beside it.
fn sides_are_stated(bounding: &BTreeMap<&ShellId, u32>, regions: &[&Region]) -> bool {
    regions.iter().all(|region| {
        region.unstated.is_none()
            && region
                .stated_shells()
                .all(|shell| bounding.contains_key(shell))
    }) && (regions.len() == 1
        || regions
            .iter()
            .all(|region| region.stated_shells().count() == 1))
}

pub(super) fn allocate(sources: &mut Sources<'_>) -> Result<(), CodecError> {
    let mut links = Links::default();
    link_regions(sources, &mut links)?;
    link_shell_faces(sources, &mut links)?;
    link_body_members(sources, &mut links)?;
    link_vertex_fins(sources, &mut links)?;
    link_carriers(sources, &mut links)?;
    link_geometric_owners(sources, &mut links)?;
    link_attributes(sources, &mut links)?;
    sources.links = links;
    Ok(())
}

fn link_regions(sources: &mut Sources<'_>, links: &mut Links) -> Result<(), CodecError> {
    let ir = sources.ir;
    let bounding = bounding_shells(sources)?;
    for body in &ir.geometry.bodies {
        let body_xmt = need(&sources.indices.bodies, &body.id, "body")?;
        let regions: Vec<&Region> = ir.geometry.stated_body_regions(&body.id).collect();
        let mut chain = Vec::new();
        for region in &regions {
            chain.push(need(&sources.indices.regions, &region.id, "region")?);
            let shells = region
                .stated_shells()
                .map(|shell| need(&sources.indices.shells, shell, "shell"))
                .collect::<Result<Vec<_>, _>>()?;
            links.chain(&shells);
        }
        match body.kind {
            BodyKind::Solid if sides_are_stated(&bounding, &regions) => {
                let outside = sources.take()?;
                chain.insert(0, outside);
                let mut outside_shells = Vec::new();
                for region in &regions {
                    for (at, shell) in region.stated_shells().enumerate() {
                        let xmt = sources.take()?;
                        let void = if at == 0 {
                            outside_shells.push(xmt);
                            outside
                        } else {
                            let cavity = sources.take()?;
                            chain.push(cavity);
                            links.void_regions.push(VoidRegion {
                                xmt: cavity,
                                body: body_xmt,
                                shell: xmt,
                            });
                            cavity
                        };
                        links.void_shells.push(VoidShell {
                            xmt,
                            region: void,
                            front: need(&bounding, &shell, "shell face")?,
                        });
                        links.fronts.insert(shell.clone(), xmt);
                    }
                }
                links.chain(&outside_shells);
                links.void_regions.push(VoidRegion {
                    xmt: outside,
                    body: body_xmt,
                    shell: head(&outside_shells),
                });
            }
            BodyKind::Sheet => {
                for shell in regions.iter().flat_map(|region| region.stated_shells()) {
                    let xmt = need(&sources.indices.shells, shell, "shell")?;
                    links.fronts.insert(shell.clone(), xmt);
                }
            }
            BodyKind::Solid | BodyKind::Wire | BodyKind::General => {}
        }
        links.chain(&chain);
        links.heads.insert(
            body_xmt,
            BodyHeads {
                region: head(&chain),
                ..NO_HEADS
            },
        );
    }
    Ok(())
}

fn link_shell_faces(sources: &Sources<'_>, links: &mut Links) -> Result<(), CodecError> {
    let child_lists = sources.ir.geometry.child_lists();
    for shell in &sources.ir.geometry.shells {
        let faces = child_lists
            .stated_shell_faces(&shell.id)
            .iter()
            .map(|face| need(&sources.indices.faces, &face.id, "face"))
            .collect::<Result<Vec<_>, _>>()?;
        links.chain(&faces);
    }
    Ok(())
}

fn link_body_members(sources: &Sources<'_>, links: &mut Links) -> Result<(), CodecError> {
    let geometry = &sources.ir.geometry;
    let bodies = loop_bodies(sources);
    let points = sources
        .owners
        .points
        .iter()
        .map(|(point, vertex)| (*vertex, *point))
        .collect();
    let bases = sources
        .trimmed_curves
        .iter()
        .map(|trimmed| (trimmed.xmt, trimmed.basis))
        .collect();
    let mut collector = Collector {
        sources,
        links,
        points,
        bases,
        seen: BTreeSet::new(),
        members: BTreeMap::new(),
    };
    for coedge in &geometry.coedges {
        let (Some(body), Some(edge)) = (
            bodies.get(&coedge.owner_loop),
            sources.owners.edges.get(&coedge.edge),
        ) else {
            continue;
        };
        let body = need(&sources.indices.bodies, *body, "body")?;
        collector.add_edge(body, &edge.id, edge.curve())?;
        let ends = edge_ends(edge)?;
        for vertex in [&ends.start, &ends.end] {
            collector.add_vertex(body, vertex)?;
        }
    }
    // After every edge: a curve on an EDGE belongs to the EDGE, also when a
    // curve on a FIN depends on it.
    for coedge in &geometry.coedges {
        if let Some(body) = bodies.get(&coedge.owner_loop) {
            let body = need(&sources.indices.bodies, *body, "body")?;
            collector.add_fin_curve(body, coedge)?;
        }
    }
    for loop_ in &geometry.loops {
        if let (LoopBoundary::Vertex { vertex, .. }, Some(body)) =
            (&loop_.boundary, bodies.get(&loop_.id))
        {
            let body = need(&sources.indices.bodies, *body, "body")?;
            collector.add_vertex(body, vertex)?;
        }
    }
    let shells: BTreeMap<_, _> = geometry
        .regions
        .iter()
        .flat_map(|region| {
            region
                .stated_shells()
                .map(move |shell| (shell, &region.body))
        })
        .collect();
    for face in &geometry.faces {
        if let Some(body) = shells.get(&face.shell) {
            let body = need(&sources.indices.bodies, *body, "body")?;
            collector.add_surface(body, &face.id, &face.surface)?;
        }
    }
    let members = collector.members;
    for (body, members) in members {
        for chain in [
            &members.edges,
            &members.vertices,
            &members.surfaces,
            &members.curves,
            &members.points,
        ] {
            links.chain(chain);
        }
        let heads = links.heads.entry(body).or_insert(NO_HEADS);
        heads.edge = head(&members.edges);
        heads.vertex = head(&members.vertices);
        heads.surface = head(&members.surfaces);
        heads.curve = head(&members.curves);
        heads.point = head(&members.points);
    }
    Ok(())
}

/// The members of the chains of each BODY. A node that several bodies use is a
/// member of the first of them.
struct Collector<'s, 'a> {
    sources: &'s Sources<'a>,
    links: &'s mut Links,
    points: BTreeMap<&'a VertexId, &'a PointId>,
    /// The basis of each `TRIMMED_CURVE` on a FIN.
    bases: BTreeMap<u32, u32>,
    seen: BTreeSet<u32>,
    members: BTreeMap<u32, Members>,
}

impl Collector<'_, '_> {
    /// Adds a node to one chain of `body`, unless a chain holds it.
    fn push(&mut self, body: u32, xmt: u32, chain: fn(&mut Members) -> &mut Vec<u32>) -> bool {
        let new = self.seen.insert(xmt);
        if new {
            chain(self.members.entry(body).or_default()).push(xmt);
        }
        new
    }

    fn add_edge(
        &mut self,
        body: u32,
        edge: &EdgeId,
        curve: Option<&CurveId>,
    ) -> Result<(), CodecError> {
        let xmt = need(&self.sources.indices.edges, edge, "edge")?;
        if !self.push(body, xmt, |members| &mut members.edges) {
            return Ok(());
        }
        self.links.owners.insert(xmt, body);
        let trimmed = self.sources.edge_trims.get(edge);
        if let Some(trimmed) = trimmed {
            self.push(body, trimmed.xmt, |members| &mut members.curves);
            self.links.owners.insert(trimmed.xmt, xmt);
        }
        if let Some(curve) = curve {
            self.add_curve(body, curve, trimmed.is_some())?;
        }
        Ok(())
    }

    /// Adds a curve of the model. The BODY owns the basis of a `TRIMMED_CURVE`.
    fn add_curve(&mut self, body: u32, curve: &CurveId, basis: bool) -> Result<(), CodecError> {
        let plan = self.sources.curve_plans.get(curve);
        // The base BODY field list has no head for a POLYLINE chain.
        if matches!(plan, Some(CurvePlan::Polyline(_)) | None) {
            return Ok(());
        }
        let xmt = need(&self.sources.indices.curves, curve, "curve")?;
        if !self.push(body, xmt, |members| &mut members.curves) {
            return Ok(());
        }
        if basis {
            self.links.owners.insert(xmt, body);
        }
        if let Some(CurvePlan::SurfaceCurve {
            trim: Some((surface_curve, _)),
            ..
        }) = plan
        {
            self.push(body, *surface_curve, |members| &mut members.curves);
            self.links.owners.insert(*surface_curve, body);
        }
        Ok(())
    }

    /// Adds the curve that a FIN names, and the basis of that curve.
    fn add_fin_curve(&mut self, body: u32, coedge: &Coedge) -> Result<(), CodecError> {
        let Some(curve) = self.sources.fin_curves.get(&coedge.id).copied() else {
            return Ok(());
        };
        let fin = need(&self.sources.fins.coedges, &coedge.id, "coedge fin")?;
        self.push(body, curve, |members| &mut members.curves);
        self.links.owners.insert(curve, fin);
        if let Some(use_curve) = &coedge.use_curve {
            return self.add_curve(body, &use_curve.curve, true);
        }
        if let Some(surface_curve) = self.bases.get(&curve).copied() {
            self.push(body, surface_curve, |members| &mut members.curves);
            self.links.owners.insert(surface_curve, body);
        }
        Ok(())
    }

    fn add_vertex(&mut self, body: u32, vertex: &VertexId) -> Result<(), CodecError> {
        let xmt = need(&self.sources.indices.vertices, vertex, "vertex")?;
        if !self.push(body, xmt, |members| &mut members.vertices) {
            return Ok(());
        }
        self.links.owners.insert(xmt, body);
        if let Some(point) = self.points.get(vertex) {
            let point = need(&self.sources.indices.points, *point, "point")?;
            self.push(body, point, |members| &mut members.points);
        }
        Ok(())
    }

    fn add_surface(
        &mut self,
        body: u32,
        face: &FaceId,
        surface: &SurfaceId,
    ) -> Result<(), CodecError> {
        // The base BODY field list has no head for a MESH chain.
        if matches!(
            self.sources.surface_plans.get(surface),
            Some(SurfacePlan::Mesh(_)) | None
        ) || self.sources.owners.surfaces.get(surface) != Some(&face)
        {
            return Ok(());
        }
        let xmt = need(&self.sources.indices.surfaces, surface, "surface")?;
        self.push(body, xmt, |members| &mut members.surfaces);
        Ok(())
    }
}

fn link_vertex_fins(sources: &Sources<'_>, links: &mut Links) -> Result<(), CodecError> {
    let geometry = &sources.ir.geometry;
    let mut at_vertex: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for coedge in &geometry.coedges {
        let edge = *sources
            .owners
            .edges
            .get(&coedge.edge)
            .ok_or_else(|| CodecError::malformed("XT transmit coedge has no edge"))?;
        let ends = edge_ends(edge)?;
        let vertex = match coedge.sense {
            Sense::Forward => &ends.end,
            Sense::Reversed => &ends.start,
        };
        at_vertex
            .entry(need(&sources.indices.vertices, vertex, "vertex")?)
            .or_default()
            .push(need(&sources.fins.coedges, &coedge.id, "coedge fin")?);
    }
    for loop_ in &geometry.loops {
        if let LoopBoundary::Vertex { vertex, .. } = &loop_.boundary {
            at_vertex
                .entry(need(&sources.indices.vertices, vertex, "vertex")?)
                .or_default()
                .push(need(
                    &sources.fins.vertex_loops,
                    &loop_.id,
                    "vertex-loop fin",
                )?);
        }
    }
    for fin in end_fins(sources)? {
        at_vertex
            .entry(need(&sources.indices.vertices, fin.vertex, "vertex")?)
            .or_default()
            .push(fin.xmt);
    }
    for (vertex, fins) in at_vertex {
        links.first_fins.insert(vertex, head(&fins));
        for pair in fins.windows(2) {
            if let [first, second] = pair {
                links.next_fins.insert(*first, *second);
            }
        }
    }
    Ok(())
}

/// The FACEs on one surface, and the EDGEs on one curve, are a ring. An EDGE
/// or a FACE alone on its carrier has no neighbour.
fn link_carriers(sources: &Sources<'_>, links: &mut Links) -> Result<(), CodecError> {
    let geometry = &sources.ir.geometry;
    let mut on_carrier: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for face in &geometry.faces {
        on_carrier
            .entry(need(&sources.indices.surfaces, &face.surface, "surface")?)
            .or_default()
            .push(need(&sources.indices.faces, &face.id, "face")?);
    }
    for edge in &geometry.edges {
        let curve = edge
            .curve()
            .filter(|_| !sources.edge_trims.contains_key(&edge.id));
        if let Some(curve) = curve {
            on_carrier
                .entry(need(&sources.indices.curves, curve, "curve")?)
                .or_default()
                .push(need(&sources.indices.edges, &edge.id, "edge")?);
        }
    }
    for members in on_carrier.values().filter(|members| members.len() > 1) {
        links.ring(members);
    }
    Ok(())
}

/// A `TRIMMED_CURVE` depends on its basis curve and an `SP_CURVE` on its surface,
/// each through a `GEOMETRIC_OWNER`. The `GEOMETRIC_OWNER`s of one curve or one
/// surface are a ring.
fn link_geometric_owners(sources: &mut Sources<'_>, links: &mut Links) -> Result<(), CodecError> {
    let mut dependents: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    let mut depend = |owner: u32, shared: u32| dependents.entry(shared).or_default().push(owner);
    for trimmed in sources.edge_trims.values().chain(&sources.trimmed_curves) {
        depend(trimmed.xmt, trimmed.basis);
    }
    for curve in &sources.surface_curves {
        let surface = need(&sources.indices.surfaces, &curve.surface, "surface")?;
        depend(curve.xmt, surface);
    }
    for (curve, plan) in &sources.curve_plans {
        if let CurvePlan::SurfaceCurve { surface, trim, .. } = plan {
            let curve = need(&sources.indices.curves, curve, "curve")?;
            let surface = need(&sources.indices.surfaces, surface, "surface")?;
            if let Some((surface_curve, _)) = trim {
                depend(curve, *surface_curve);
                depend(*surface_curve, surface);
            } else {
                depend(curve, surface);
            }
        }
    }
    for (shared, owners) in dependents {
        let mut ring = Vec::new();
        for owner in owners {
            let xmt = sources.take()?;
            ring.push(xmt);
            links
                .geometric_owners
                .push(GeometricOwner { xmt, owner, shared });
        }
        links.first_geometric_owners.insert(shared, head(&ring));
        links.ring(&ring);
    }
    Ok(())
}

fn link_attributes(sources: &mut Sources<'_>, links: &mut Links) -> Result<(), CodecError> {
    let geometry = &sources.ir.geometry;
    let shells: BTreeMap<&ShellId, &BodyId> = geometry
        .regions
        .iter()
        .flat_map(|region| {
            region
                .stated_shells()
                .map(move |shell| (shell, &region.body))
        })
        .collect();
    let mut of_body: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for face in &geometry.faces {
        if let (Some(attribute), Some(body)) = (
            sources.indices.face_attributes.get(&face.id),
            shells.get(&face.shell),
        ) {
            of_body
                .entry(need(&sources.indices.bodies, *body, "body")?)
                .or_default()
                .push(*attribute);
        }
    }
    for (body, attributes) in of_body {
        links.chain(&attributes);
        links.attribute_lists.push(AttributeList {
            xmt: sources.take()?,
            block: sources.take()?,
            body,
            first: head(&attributes),
        });
    }
    Ok(())
}

pub(super) fn write_geometric_owners(
    out: &mut Sink,
    sources: &Sources<'_>,
) -> Result<(), CodecError> {
    for dependence in &sources.links.geometric_owners {
        let Neighbours { previous, next } = sources.links.on_carrier(dependence.xmt);
        node(out, kind::GEOMETRIC_OWNER, dependence.xmt, |f| {
            f.ptr(dependence.owner)?;
            f.ptr(next)?;
            f.ptr(previous)?;
            f.ptr(dependence.shared)
        })?;
    }
    Ok(())
}

/// The `list_type` of a LIST of pointers.
const POINTER_LIST: u32 = 4;

/// The entries of one block of a LIST of attribute chains.
const ATTRIBUTE_LIST_BLOCK: u32 = 20;

pub(super) fn write_attribute_lists(
    out: &mut Sink,
    sources: &Sources<'_>,
) -> Result<(), CodecError> {
    for list in &sources.links.attribute_lists {
        node(out, kind::LIST, list.xmt, |f| {
            f.u32(list.xmt);
            f.ptr(list.body)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.u32(POINTER_LIST);
            f.u32(1);
            f.u32(ATTRIBUTE_LIST_BLOCK);
            f.u32(1);
            f.ptr(list.block)?;
            f.ptr(list.block)?;
            f.u32(1);
            f.byte(1);
            Ok(())
        })?;
        write_pointer_block(out, list.block, &[list.first], ATTRIBUTE_LIST_BLOCK)?;
    }
    Ok(())
}

/// The first node of a stream of several bodies names each of them.
pub(super) fn write_body_list(out: &mut Sink, sources: &Sources<'_>) -> Result<(), CodecError> {
    let Some(xmt) = sources.indices.body_list else {
        return Ok(());
    };
    let bodies = sources
        .ir
        .geometry
        .bodies
        .iter()
        .map(|body| need(&sources.indices.bodies, &body.id, "body"))
        .collect::<Result<Vec<_>, _>>()?;
    let count = u32::try_from(bodies.len())
        .map_err(|_| CodecError::malformed("XT transmit body count exceeds u32"))?;
    write_pointer_block(out, xmt, &bodies, count)
}

fn write_pointer_block(
    out: &mut Sink,
    xmt: u32,
    entries: &[u32],
    extent: u32,
) -> Result<(), CodecError> {
    let used = u32::try_from(entries.len())
        .map_err(|_| CodecError::malformed("XT transmit list length exceeds u32"))?;
    node_with_count(out, kind::POINTER_LIS_BLOCK, Some(extent), xmt, |f| {
        f.u32(used);
        f.ptr(1)?;
        for entry in entries {
            f.ptr(*entry)?;
        }
        for _ in used..extent {
            f.ptr(1)?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests;
