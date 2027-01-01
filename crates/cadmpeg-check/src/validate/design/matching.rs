// SPDX-License-Identifier: Apache-2.0
//! The matching rule of §5.7 in a stored state. A name matches each entity
//! whose table entry carries it. A `Bounded` name also matches the edges the
//! state's adjacency places between faces matching its `faces`, and a
//! `Meeting` name the vertices where faces matching its `faces` meet. Names
//! match with every `index` left out, at any depth, and the entities so
//! matched are the candidates. Each index the pick states then keeps, at its
//! place in the name, the candidates whose entries state the same index
//! there; each place is judged against all the candidates, and names of one
//! set that are equal with their indexes left out are one place. A `Bounded`
//! name's `ends` narrows the candidates its indexes keep.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::sync::OnceLock;

use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::names::{Generator, TopoName};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{PickTarget, Picked};
use cadmpeg_ir::geometry::{Curve, Surface};
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::schema::EntitySchema;
use cadmpeg_ir::subd::SubdSurface;
use cadmpeg_ir::topology::owners::{BodyOwners, EntityOwners};
use cadmpeg_ir::topology::{
    Body, Coedge, Edge, Face, Loop, LoopBoundary, Point, Region, Shell, Vertex,
};

use super::selections::Stored;
use super::states::{Extent, States};
use cadmpeg_ir::queries::states::Arena;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Step {
    Generator,
    Of,
    From,
    Between(usize),
    Face(TopoName),
    End(TopoName),
    Merged(TopoName),
}

type Place = Vec<Step>;

struct Entry {
    stripped: TopoName,
    places: BTreeMap<Place, BTreeSet<u32>>,
}

impl Entry {
    fn of(name: &TopoName) -> Self {
        Self {
            stripped: stripped(name),
            places: index_places(name),
        }
    }
}

pub(super) struct StateTopology<'a> {
    pub(super) bodies: HashMap<&'a str, &'a Body, FastBuildHasher>,
    regions: HashMap<&'a str, &'a Region, FastBuildHasher>,
    shells: HashMap<&'a str, &'a Shell, FastBuildHasher>,
    loops: HashMap<&'a str, &'a Loop, FastBuildHasher>,
    coedges: HashMap<&'a str, &'a Coedge, FastBuildHasher>,
    shell_owners: BodyOwners<'a>,
    owners: OnceLock<EntityOwners<'a>>,
    pub(super) faces: HashMap<&'a str, &'a Face, FastBuildHasher>,
    pub(super) edges: HashMap<&'a str, &'a Edge, FastBuildHasher>,
    pub(super) vertices: HashMap<&'a str, &'a Vertex, FastBuildHasher>,
    pub(super) points: HashMap<&'a str, &'a Point, FastBuildHasher>,
    pub(super) curves: HashMap<&'a str, &'a Curve, FastBuildHasher>,
    pub(super) surfaces: HashMap<&'a str, &'a Surface, FastBuildHasher>,
    pub(super) subds: HashMap<&'a str, &'a SubdSurface, FastBuildHasher>,
    pub(super) edge_faces: HashMap<&'a str, Vec<&'a str>, FastBuildHasher>,
    pub(super) vertex_faces: HashMap<&'a str, Vec<&'a str>, FastBuildHasher>,
    pub(super) edge_loops: HashMap<&'a str, Vec<&'a str>, FastBuildHasher>,
    pub(super) loop_edges: HashMap<&'a str, Vec<&'a str>, FastBuildHasher>,
    face_edges: OnceCell<HashMap<&'a str, Vec<&'a str>, FastBuildHasher>>,
    face_vertices: OnceCell<HashMap<&'a str, Vec<&'a str>, FastBuildHasher>>,
}

#[derive(Default)]
struct Collected<'a> {
    bodies: HashMap<&'a str, &'a Body, FastBuildHasher>,
    regions: HashMap<&'a str, &'a Region, FastBuildHasher>,
    shells: HashMap<&'a str, &'a Shell, FastBuildHasher>,
    faces: HashMap<&'a str, &'a Face, FastBuildHasher>,
    loops: HashMap<&'a str, &'a Loop, FastBuildHasher>,
    coedges: HashMap<&'a str, &'a Coedge, FastBuildHasher>,
    edges: HashMap<&'a str, &'a Edge, FastBuildHasher>,
    vertices: HashMap<&'a str, &'a Vertex, FastBuildHasher>,
    points: HashMap<&'a str, &'a Point, FastBuildHasher>,
    curves: HashMap<&'a str, &'a Curve, FastBuildHasher>,
    surfaces: HashMap<&'a str, &'a Surface, FastBuildHasher>,
    subds: HashMap<&'a str, &'a SubdSurface, FastBuildHasher>,
}

impl<'a> Collected<'a> {
    fn add(
        &mut self,
        topology: &'a Topology,
        keep: &dyn Fn(Arena, &str) -> bool,
        carry: &dyn Fn(Arena, &str) -> bool,
    ) {
        fn put<'a, T: EntitySchema>(
            into: &mut HashMap<&'a str, &'a T, FastBuildHasher>,
            arena: Arena,
            records: &'a [T],
            keep: &dyn Fn(Arena, &str) -> bool,
        ) {
            if into.is_empty() && !records.is_empty() {
                into.reserve(records.len());
            }
            for record in records {
                let id = record.identity();
                if keep(arena, id) {
                    into.entry(id).or_insert(record);
                }
            }
        }
        put(&mut self.bodies, Arena::Body, &topology.bodies, keep);
        put(&mut self.regions, Arena::Region, &topology.regions, keep);
        put(&mut self.shells, Arena::Shell, &topology.shells, keep);
        put(&mut self.faces, Arena::Face, &topology.faces, keep);
        put(&mut self.loops, Arena::Loop, &topology.loops, keep);
        put(&mut self.coedges, Arena::Coedge, &topology.coedges, keep);
        put(&mut self.edges, Arena::Edge, &topology.edges, keep);
        put(&mut self.vertices, Arena::Vertex, &topology.vertices, keep);
        put(&mut self.points, Arena::Point, &topology.points, carry);
        put(&mut self.curves, Arena::Curve, &topology.curves, carry);
        put(
            &mut self.surfaces,
            Arena::Surface,
            &topology.surfaces,
            carry,
        );
        put(&mut self.subds, Arena::Subd, &topology.subds, carry);
    }

    fn add_located(&mut self, arena: Arena, topology: &'a Topology, offset: usize) {
        macro_rules! put_one {
            ($map:ident, $field:ident) => {
                if let Some(record) = topology.$field.get(offset) {
                    self.$map.entry(record.identity()).or_insert(record);
                }
            };
        }
        match arena {
            Arena::Body => put_one!(bodies, bodies),
            Arena::Region => put_one!(regions, regions),
            Arena::Shell => put_one!(shells, shells),
            Arena::Face => put_one!(faces, faces),
            Arena::Loop => put_one!(loops, loops),
            Arena::Coedge => put_one!(coedges, coedges),
            Arena::Edge => put_one!(edges, edges),
            Arena::Vertex => put_one!(vertices, vertices),
            Arena::Point => put_one!(points, points),
            Arena::Curve => put_one!(curves, curves),
            Arena::Surface => put_one!(surfaces, surfaces),
            Arena::Subd => put_one!(subds, subds),
            Arena::Pcurve | Arena::ProceduralSurface | Arena::ProceduralCurve => {}
        }
    }

    fn finish(self) -> StateTopology<'a> {
        let mut edge_faces: HashMap<&'a str, Vec<&'a str>, FastBuildHasher> =
            HashMap::with_capacity_and_hasher(self.edges.len(), FastBuildHasher::default());
        let mut vertex_faces: HashMap<&'a str, Vec<&'a str>, FastBuildHasher> =
            HashMap::with_capacity_and_hasher(self.vertices.len(), FastBuildHasher::default());
        let mut edge_loops: HashMap<&'a str, Vec<&'a str>, FastBuildHasher> =
            HashMap::with_capacity_and_hasher(self.edges.len(), FastBuildHasher::default());
        let mut loop_edges: HashMap<&'a str, Vec<&'a str>, FastBuildHasher> =
            HashMap::with_capacity_and_hasher(self.loops.len(), FastBuildHasher::default());
        for coedge in self.coedges.values() {
            let Some(record) = self.loops.get(coedge.owner_loop.as_str()) else {
                continue;
            };
            let face = record.face.as_str();
            let edge = coedge.edge.as_str();
            if self.faces.contains_key(face) && self.edges.contains_key(edge) {
                edge_faces.entry(edge).or_default().push(face);
                let id = record.id.as_str();
                edge_loops.entry(edge).or_default().push(id);
                loop_edges.entry(id).or_default().push(edge);
            }
        }
        for faces in edge_faces.values_mut() {
            faces.sort_unstable();
            faces.dedup();
        }
        for loops in edge_loops.values_mut() {
            loops.sort_unstable();
            loops.dedup();
        }
        for edges in loop_edges.values_mut() {
            edges.sort_unstable();
            edges.dedup();
        }
        for (edge, faces) in &edge_faces {
            for vertex in self.edges[edge].vertices() {
                vertex_faces
                    .entry(vertex.as_str())
                    .or_default()
                    .extend(faces.iter().copied());
            }
        }
        for record in self.loops.values() {
            if let LoopBoundary::Vertex { vertex, .. } = &record.boundary {
                if self.faces.contains_key(record.face.as_str()) {
                    vertex_faces
                        .entry(vertex.as_str())
                        .or_default()
                        .push(record.face.as_str());
                }
            }
        }
        for faces in vertex_faces.values_mut() {
            faces.sort_unstable();
            faces.dedup();
        }
        let shell_owners = BodyOwners::from_refs(
            self.regions.values().copied(),
            self.shells.values().copied(),
        );
        StateTopology {
            bodies: self.bodies,
            regions: self.regions,
            shells: self.shells,
            loops: self.loops,
            coedges: self.coedges,
            shell_owners,
            owners: OnceLock::new(),
            faces: self.faces,
            edges: self.edges,
            vertices: self.vertices,
            points: self.points,
            curves: self.curves,
            surfaces: self.surfaces,
            subds: self.subds,
            edge_faces,
            vertex_faces,
            edge_loops,
            loop_edges,
            face_edges: OnceCell::new(),
            face_vertices: OnceCell::new(),
        }
    }
}

impl<'a> StateTopology<'a> {
    pub(super) fn of_geometry(geometry: &'a Topology) -> Self {
        let mut collected = Collected::default();
        collected.add(geometry, &|_, _| true, &|_, _| true);
        collected.finish()
    }

    fn of_extents(geometry: &'a Topology, extents: &[&Extent<'a>]) -> Self {
        let mut collected = Collected::default();
        collected.add(
            geometry,
            &|_, id| extents.iter().any(|extent| extent.records.contains(id)),
            &|_, _| true,
        );
        collected.finish()
    }

    fn of_evaluation(states: &States<'a>, evaluation: &str) -> Option<Self> {
        let chain = states.chain(evaluation)?;
        let mut collected = Collected::default();
        let mut hidden: HashMap<&'a str, u16, FastBuildHasher> = HashMap::default();
        for &(delta, removed) in &chain.layers {
            collected.add(
                &delta.records,
                &|arena, id| hidden.get(id).is_none_or(|m| m & arena.bit() == 0),
                &|arena, id| hidden.get(id).is_none_or(|m| m & arena.bit() == 0),
            );
            for (&id, &mask) in removed {
                *hidden.entry(id).or_insert(0) |= mask;
            }
        }
        if let Some(extent) = chain.bottom {
            collected.add(
                states.geometry(),
                &|arena, id| {
                    hidden.get(id).is_none_or(|m| m & arena.bit() == 0)
                        && extent.records.contains(id)
                },
                &|arena, id| hidden.get(id).is_none_or(|m| m & arena.bit() == 0),
            );
        }
        Some(collected.finish())
    }

    pub(super) fn face_body(&self, face: &str) -> Option<&'a Body> {
        let face = self.faces.get(face)?;
        let body = self.shell_owners.of_face(face)?;
        self.bodies.get(body.as_str()).copied()
    }

    pub(super) fn edge_bodies(&self, edge: &str) -> BTreeSet<&'a str> {
        self.recorded(self.owners().of_edge(edge))
    }

    pub(super) fn vertex_bodies(&self, vertex: &str) -> BTreeSet<&'a str> {
        self.recorded(self.owners().of_vertex(vertex))
    }

    pub(super) fn entity_bodies(&self, id: &str) -> Option<BTreeSet<&'a str>> {
        let bodies = if let Some((&id, _)) = self.bodies.get_key_value(id) {
            BTreeSet::from([id])
        } else if self.faces.contains_key(id) {
            BTreeSet::from([self.face_body(id)?.id.as_str()])
        } else if self.edges.contains_key(id) {
            self.edge_bodies(id)
        } else if self.vertices.contains_key(id) {
            self.vertex_bodies(id)
        } else {
            return None;
        };
        (!bodies.is_empty()).then_some(bodies)
    }

    fn recorded(&self, mut bodies: Vec<&'a str>) -> BTreeSet<&'a str> {
        bodies.retain(|body| self.bodies.contains_key(body));
        bodies.into_iter().collect()
    }

    fn owners(&self) -> &EntityOwners<'a> {
        self.owners.get_or_init(|| {
            EntityOwners::from_refs(
                self.regions.values().copied(),
                self.shells.values().copied(),
                self.faces.values().copied(),
                self.loops.values().copied(),
                self.coedges.values().copied(),
                self.edges.values().copied(),
            )
        })
    }

    fn end_faces(&self, edge: &str) -> BTreeSet<&'a str> {
        self.edges
            .get(edge)
            .into_iter()
            .flat_map(|edge| edge.vertices())
            .filter_map(|vertex| self.vertex_faces.get(vertex.as_str()))
            .flatten()
            .copied()
            .collect()
    }
}

/// Document-wide candidate reverse links across current geometry and all
/// evaluation deltas, filtered to live records when building a targeted
/// `StateTopology`.
pub(super) struct ReverseTopology<'a> {
    shells_by_edge: HashMap<&'a str, Vec<&'a str>, FastBuildHasher>,
    shells_by_vertex: HashMap<&'a str, Vec<&'a str>, FastBuildHasher>,
    loops_by_vertex: HashMap<&'a str, Vec<&'a str>, FastBuildHasher>,
    coedges_by_edge: HashMap<&'a str, Vec<&'a str>, FastBuildHasher>,
    coedges_by_loop: HashMap<&'a str, Vec<&'a str>, FastBuildHasher>,
    edges_by_vertex: HashMap<&'a str, Vec<&'a str>, FastBuildHasher>,
}

impl<'a> ReverseTopology<'a> {
    pub(super) fn build(states: &States<'a>) -> Self {
        let mut this = Self {
            shells_by_edge: HashMap::with_hasher(FastBuildHasher::default()),
            shells_by_vertex: HashMap::with_hasher(FastBuildHasher::default()),
            loops_by_vertex: HashMap::with_hasher(FastBuildHasher::default()),
            coedges_by_edge: HashMap::with_hasher(FastBuildHasher::default()),
            coedges_by_loop: HashMap::with_hasher(FastBuildHasher::default()),
            edges_by_vertex: HashMap::with_hasher(FastBuildHasher::default()),
        };
        this.add_topology(states.geometry());
        for eval in states.evaluations() {
            if let Some(content) = &eval.content {
                this.add_topology(&content.delta.records);
            }
        }
        let dedup_map = |map: &mut HashMap<&'a str, Vec<&'a str>, FastBuildHasher>| {
            for ids in map.values_mut() {
                if ids.len() > 1 {
                    ids.sort_unstable();
                    ids.dedup();
                }
            }
        };
        dedup_map(&mut this.shells_by_edge);
        dedup_map(&mut this.shells_by_vertex);
        dedup_map(&mut this.loops_by_vertex);
        dedup_map(&mut this.coedges_by_edge);
        dedup_map(&mut this.coedges_by_loop);
        dedup_map(&mut this.edges_by_vertex);
        this
    }

    fn add_topology(&mut self, topology: &'a Topology) {
        for shell in &topology.shells {
            let sid = shell.id.as_str();
            for edge in shell.wire_edges() {
                self.shells_by_edge
                    .entry(edge.as_str())
                    .or_default()
                    .push(sid);
            }
            for vertex in shell.free_vertices() {
                self.shells_by_vertex
                    .entry(vertex.as_str())
                    .or_default()
                    .push(sid);
            }
        }
        for ring in &topology.loops {
            let lid = ring.id.as_str();
            for vertex in ring.vertices() {
                self.loops_by_vertex
                    .entry(vertex.as_str())
                    .or_default()
                    .push(lid);
            }
        }
        for coedge in &topology.coedges {
            let cid = coedge.id.as_str();
            self.coedges_by_edge
                .entry(coedge.edge.as_str())
                .or_default()
                .push(cid);
            self.coedges_by_loop
                .entry(coedge.owner_loop.as_str())
                .or_default()
                .push(cid);
        }
        for edge in &topology.edges {
            let eid = edge.id.as_str();
            for vertex in edge.vertices() {
                self.edges_by_vertex
                    .entry(vertex.as_str())
                    .or_default()
                    .push(eid);
            }
        }
    }
}

const MODE_LEAF: u8 = 1 << 0;
const MODE_PARENT: u8 = 1 << 1;
const MODE_LOOP_UP: u8 = 1 << 2;
const MODE_LOOP_MEMBERS: u8 = 1 << 3;
const MODE_COEDGE_OF_EDGE: u8 = 1 << 4;
const MODE_COEDGE_IN_LOOP: u8 = 1 << 5;
const MODE_EDGE_UP: u8 = 1 << 6;
const MODE_VERTEX_OWNER: u8 = 1 << 7;

pub(super) fn targeted_topology<'a>(
    states: &States<'a>,
    reverse: &ReverseTopology<'a>,
    state: &Stored<'a>,
    seeds: &[&'a str],
    include_loops: bool,
) -> Option<StateTopology<'a>> {
    if seeds.is_empty() {
        return Some(Collected::default().finish());
    }
    let mut collected = Collected::default();
    let mut resolved: HashMap<&'a str, Vec<(Arena, &'a Topology, usize)>, FastBuildHasher> =
        HashMap::with_hasher(FastBuildHasher::default());
    let mut done_modes: HashMap<&'a str, u8, FastBuildHasher> =
        HashMap::with_hasher(FastBuildHasher::default());
    let mut seed_set: HashSet<&'a str, FastBuildHasher> =
        HashSet::with_hasher(FastBuildHasher::default());
    let mut queued: Vec<(&'a str, u8)> = Vec::with_capacity(seeds.len());
    for &id in seeds {
        if seed_set.insert(id) {
            queued.push((id, MODE_LEAF));
        }
    }
    // Expand seed entities explicitly after resolving them so every seed's
    // arena determines its needed neighborhood without pulling unrelated records.
    let mut seed_expanded: HashSet<&'a str, FastBuildHasher> =
        HashSet::with_hasher(FastBuildHasher::default());
    let mut wave_ids: Vec<&'a str> = Vec::new();
    let mut wave_modes: HashMap<&'a str, u8, FastBuildHasher> =
        HashMap::with_hasher(FastBuildHasher::default());
    let mut seed_edges_for_loops: HashSet<&'a str, FastBuildHasher> =
        HashSet::with_hasher(FastBuildHasher::default());

    let enqueue = |id: &'a str,
                   mode: u8,
                   done: &HashMap<&'a str, u8, FastBuildHasher>,
                   wave_modes: &mut HashMap<&'a str, u8, FastBuildHasher>| {
        let already = done.get(id).copied().unwrap_or(0);
        let needed = mode & !already;
        if needed != 0 {
            *wave_modes.entry(id).or_insert(0) |= needed;
        }
    };

    while !queued.is_empty() {
        wave_ids.clear();
        for &(id, _) in &queued {
            if !resolved.contains_key(id) {
                wave_ids.push(id);
            }
        }
        wave_ids.sort_unstable();
        wave_ids.dedup();
        if !wave_ids.is_empty() {
            let found = match state {
                Stored::Evaluation(evaluation) => {
                    states.resolve_topology_records(evaluation, &wave_ids)?
                }
                Stored::Extents(extents) => states.resolve_extent_records(extents, &wave_ids),
            };
            for &id in &wave_ids {
                resolved.entry(id).or_default();
            }
            for (arena, topology, offset) in found {
                collected.add_located(arena, topology, offset);
                let id = match arena {
                    Arena::Body => topology.bodies[offset].id.as_str(),
                    Arena::Region => topology.regions[offset].id.as_str(),
                    Arena::Shell => topology.shells[offset].id.as_str(),
                    Arena::Face => topology.faces[offset].id.as_str(),
                    Arena::Loop => topology.loops[offset].id.as_str(),
                    Arena::Coedge => topology.coedges[offset].id.as_str(),
                    Arena::Edge => topology.edges[offset].id.as_str(),
                    Arena::Vertex => topology.vertices[offset].id.as_str(),
                    Arena::Point => topology.points[offset].id.as_str(),
                    Arena::Curve => topology.curves[offset].id.as_str(),
                    Arena::Surface => topology.surfaces[offset].id.as_str(),
                    Arena::Subd => topology.subds[offset].id.as_str(),
                    Arena::Pcurve | Arena::ProceduralSurface | Arena::ProceduralCurve => continue,
                };
                resolved
                    .entry(id)
                    .or_default()
                    .push((arena, topology, offset));
            }
        }

        wave_modes.clear();
        for (id, requested) in queued.drain(..) {
            let prev = done_modes.get(id).copied().unwrap_or(0);
            let run = requested & !prev;
            if run == 0 {
                continue;
            }
            done_modes.insert(id, prev | run);
            let Some(records) = resolved.get(id) else {
                continue;
            };
            if seed_set.contains(id) && seed_expanded.insert(id) {
                for &(arena, topology, offset) in records {
                    match arena {
                        Arena::Face => {
                            let face = &topology.faces[offset];
                            enqueue(
                                face.shell.as_str(),
                                MODE_PARENT,
                                &done_modes,
                                &mut wave_modes,
                            );
                            enqueue(
                                face.surface.as_str(),
                                MODE_LEAF,
                                &done_modes,
                                &mut wave_modes,
                            );
                        }
                        Arena::Edge => {
                            let edge = &topology.edges[offset];
                            seed_edges_for_loops.insert(id);
                            if let Some(curve) = edge.curve() {
                                enqueue(curve.as_str(), MODE_LEAF, &done_modes, &mut wave_modes);
                            }
                            for vertex in edge.vertices() {
                                enqueue(
                                    vertex.as_str(),
                                    MODE_VERTEX_OWNER,
                                    &done_modes,
                                    &mut wave_modes,
                                );
                            }
                            if let Some(coedges) = reverse.coedges_by_edge.get(id) {
                                for &cid in coedges {
                                    enqueue(cid, MODE_COEDGE_OF_EDGE, &done_modes, &mut wave_modes);
                                }
                            }
                            if let Some(shells) = reverse.shells_by_edge.get(id) {
                                for &sid in shells {
                                    enqueue(sid, MODE_PARENT, &done_modes, &mut wave_modes);
                                }
                            }
                        }
                        Arena::Vertex => {
                            let vertex = &topology.vertices[offset];
                            enqueue(
                                vertex.point.as_str(),
                                MODE_LEAF,
                                &done_modes,
                                &mut wave_modes,
                            );
                            if let Some(edges) = reverse.edges_by_vertex.get(id) {
                                for &eid in edges {
                                    enqueue(eid, MODE_EDGE_UP, &done_modes, &mut wave_modes);
                                }
                            }
                            if let Some(loops) = reverse.loops_by_vertex.get(id) {
                                for &lid in loops {
                                    enqueue(lid, MODE_LOOP_UP, &done_modes, &mut wave_modes);
                                }
                            }
                            if let Some(shells) = reverse.shells_by_vertex.get(id) {
                                for &sid in shells {
                                    enqueue(sid, MODE_PARENT, &done_modes, &mut wave_modes);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            if run & MODE_VERTEX_OWNER != 0 {
                for &(arena, topology, offset) in records {
                    if arena == Arena::Vertex {
                        let vertex = &topology.vertices[offset];
                        enqueue(
                            vertex.point.as_str(),
                            MODE_LEAF,
                            &done_modes,
                            &mut wave_modes,
                        );
                        if let Some(edges) = reverse.edges_by_vertex.get(id) {
                            for &eid in edges {
                                enqueue(eid, MODE_EDGE_UP, &done_modes, &mut wave_modes);
                            }
                        }
                        if let Some(loops) = reverse.loops_by_vertex.get(id) {
                            for &lid in loops {
                                enqueue(lid, MODE_LOOP_UP, &done_modes, &mut wave_modes);
                            }
                        }
                        if let Some(shells) = reverse.shells_by_vertex.get(id) {
                            for &sid in shells {
                                enqueue(sid, MODE_PARENT, &done_modes, &mut wave_modes);
                            }
                        }
                    }
                }
            }
            if run & MODE_EDGE_UP != 0 {
                for &(arena, _, _) in records {
                    if arena == Arena::Edge {
                        if let Some(coedges) = reverse.coedges_by_edge.get(id) {
                            for &cid in coedges {
                                enqueue(cid, MODE_COEDGE_OF_EDGE, &done_modes, &mut wave_modes);
                            }
                        }
                        if let Some(shells) = reverse.shells_by_edge.get(id) {
                            for &sid in shells {
                                enqueue(sid, MODE_PARENT, &done_modes, &mut wave_modes);
                            }
                        }
                    }
                }
            }
            if run & MODE_COEDGE_OF_EDGE != 0 {
                for &(arena, topology, offset) in records {
                    if arena == Arena::Coedge {
                        let coedge = &topology.coedges[offset];
                        let edge_id = coedge.edge.as_str();
                        let loop_mode = if include_loops && seed_edges_for_loops.contains(edge_id) {
                            MODE_LOOP_UP | MODE_LOOP_MEMBERS
                        } else {
                            MODE_LOOP_UP
                        };
                        enqueue(
                            coedge.owner_loop.as_str(),
                            loop_mode,
                            &done_modes,
                            &mut wave_modes,
                        );
                    }
                }
            }
            if run & MODE_COEDGE_IN_LOOP != 0 {
                for &(arena, topology, offset) in records {
                    if arena == Arena::Coedge {
                        let coedge = &topology.coedges[offset];
                        enqueue(
                            coedge.edge.as_str(),
                            MODE_LEAF,
                            &done_modes,
                            &mut wave_modes,
                        );
                    }
                }
            }
            if run & MODE_LOOP_MEMBERS != 0 {
                for &(arena, _, _) in records {
                    if arena == Arena::Loop {
                        if let Some(coedges) = reverse.coedges_by_loop.get(id) {
                            for &cid in coedges {
                                enqueue(cid, MODE_COEDGE_IN_LOOP, &done_modes, &mut wave_modes);
                            }
                        }
                    }
                }
            }
            if run & MODE_LOOP_UP != 0 {
                for &(arena, topology, offset) in records {
                    if arena == Arena::Loop {
                        let ring = &topology.loops[offset];
                        enqueue(
                            ring.face.as_str(),
                            MODE_PARENT,
                            &done_modes,
                            &mut wave_modes,
                        );
                    }
                }
            }
            if run & MODE_PARENT != 0 {
                for &(arena, topology, offset) in records {
                    match arena {
                        Arena::Face => enqueue(
                            topology.faces[offset].shell.as_str(),
                            MODE_PARENT,
                            &done_modes,
                            &mut wave_modes,
                        ),
                        Arena::Shell => enqueue(
                            topology.shells[offset].region.as_str(),
                            MODE_PARENT,
                            &done_modes,
                            &mut wave_modes,
                        ),
                        Arena::Region => enqueue(
                            topology.regions[offset].body.as_str(),
                            MODE_LEAF,
                            &done_modes,
                            &mut wave_modes,
                        ),
                        Arena::Loop => enqueue(
                            topology.loops[offset].face.as_str(),
                            MODE_PARENT,
                            &done_modes,
                            &mut wave_modes,
                        ),
                        _ => {}
                    }
                }
            }
        }
        queued.extend(wave_modes.iter().map(|(&id, &mode)| (id, mode)));
    }
    Some(collected.finish())
}

const NAME_INDEX_CACHE_LIMIT: usize = 32;
const TOPOLOGY_CACHE_LIMIT: usize = 2;

struct MatcherCaches<'a> {
    name_indexes: std::cell::RefCell<Vec<(StateKey<'a>, Rc<NameIndex<'a>>)>>,
    topologies: std::cell::RefCell<Vec<(StateKey<'a>, Option<Rc<StateTopology<'a>>>)>>,
}

impl MatcherCaches<'_> {
    fn new() -> Self {
        Self {
            name_indexes: std::cell::RefCell::new(Vec::with_capacity(NAME_INDEX_CACHE_LIMIT)),
            topologies: std::cell::RefCell::new(Vec::with_capacity(TOPOLOGY_CACHE_LIMIT)),
        }
    }
}

struct NameIndex<'a> {
    entries: BTreeMap<&'a str, Entry>,
    names: BTreeMap<TopoName, BTreeSet<&'a str>>,
}

pub(super) struct Matcher<'a> {
    states: StatesRef<'a>,
    state: StateKey<'a>,
    caches: Rc<MatcherCaches<'a>>,
    name_index: OnceCell<Rc<NameIndex<'a>>>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum StateKey<'a> {
    Extents(Vec<*const Extent<'a>>),
    Evaluation(&'a str),
}

impl<'a> StateKey<'a> {
    pub(super) fn of(state: &Stored<'a>) -> Self {
        match state {
            Stored::Extents(extents) => {
                Self::Extents(extents.iter().map(std::sync::Arc::as_ptr).collect())
            }
            Stored::Evaluation(evaluation) => Self::Evaluation(evaluation),
        }
    }
}

impl<'a> Matcher<'a> {
    fn new(
        states: StatesRef<'a>,
        state: &Stored<'a>,
        caches: Rc<MatcherCaches<'a>>,
    ) -> Option<Self> {
        if let Stored::Evaluation(evaluation) = state {
            if !states.has_evaluation(evaluation) {
                return None;
            }
        }
        Some(Self {
            states,
            state: StateKey::of(state),
            caches,
            name_index: OnceCell::new(),
        })
    }

    /// A matcher of `state` that shares no cache, for a worker of its own.
    pub(super) fn alone(states: &StatesRef<'a>, state: &Stored<'a>) -> Option<Self> {
        Self::new(states.clone(), state, Rc::new(MatcherCaches::new()))
    }

    fn name_index(&self) -> &NameIndex<'a> {
        self.name_index
            .get_or_init(|| {
                {
                    let mut cache = self.caches.name_indexes.borrow_mut();
                    if let Some(pos) = cache
                        .iter()
                        .position(|(cached_key, _)| cached_key == &self.state)
                    {
                        let entry = cache.remove(pos);
                        let found = Rc::clone(&entry.1);
                        cache.push(entry);
                        return found;
                    }
                }
                let entries: BTreeMap<&'a str, Entry> = match &self.state {
                    StateKey::Extents(extents) => {
                        let extent_ptrs: HashSet<*const Extent<'a>, FastBuildHasher> =
                            extents.iter().copied().collect();
                        let extents: Vec<std::sync::Arc<Extent<'a>>> = self
                            .states
                            .extents
                            .iter()
                            .filter(|extent| extent_ptrs.contains(&std::sync::Arc::as_ptr(extent)))
                            .cloned()
                            .collect();
                        self.states
                            .extent_table(&extents)
                            .into_iter()
                            .filter_map(|(entity, entry)| {
                                Some((entity.id(), Entry::of(entry.name.as_ref()?)))
                            })
                            .collect()
                    }
                    StateKey::Evaluation(evaluation) => self
                        .states
                        .table(evaluation)
                        .into_iter()
                        .flatten()
                        .filter_map(|(entity, entry)| {
                            Some((entity.id(), Entry::of(entry.name.as_ref()?)))
                        })
                        .collect(),
                };
                let mut names = BTreeMap::new();
                for (&id, entry) in &entries {
                    names
                        .entry(entry.stripped.clone())
                        .or_insert_with(BTreeSet::new)
                        .insert(id);
                }
                let built = Rc::new(NameIndex { entries, names });
                let mut cache = self.caches.name_indexes.borrow_mut();
                if cache.len() >= NAME_INDEX_CACHE_LIMIT {
                    cache.remove(0);
                }
                cache.push((self.state.clone(), Rc::clone(&built)));
                built
            })
            .as_ref()
    }

    pub(super) fn topology(&self) -> Option<Rc<StateTopology<'a>>> {
        {
            let mut cache = self.caches.topologies.borrow_mut();
            if let Some(pos) = cache
                .iter()
                .position(|(cached_key, _)| cached_key == &self.state)
            {
                let entry = cache.remove(pos);
                let found = entry.1.clone();
                cache.push(entry);
                return found;
            }
        }
        let built = match &self.state {
            StateKey::Extents(extents) => {
                let extents: HashSet<_> = extents.iter().copied().collect();
                let extents: Vec<&Extent<'a>> = self
                    .states
                    .extents
                    .iter()
                    .filter(|extent| extents.contains(&std::sync::Arc::as_ptr(extent)))
                    .map(std::sync::Arc::as_ref)
                    .collect();
                Some(Rc::new(StateTopology::of_extents(
                    self.states.geometry(),
                    &extents,
                )))
            }
            StateKey::Evaluation(evaluation) => {
                StateTopology::of_evaluation(&self.states, evaluation).map(Rc::new)
            }
        };
        let mut cache = self.caches.topologies.borrow_mut();
        if cache.len() >= TOPOLOGY_CACHE_LIMIT {
            cache.remove(0);
        }
        cache.push((self.state.clone(), built.clone()));
        built
    }

    pub(super) fn matches_any(&self, name: &TopoName) -> bool {
        !self.matched(name).is_empty()
    }

    /// The ids that `pick` resolves to in this state without a context: its
    /// `resolved` entities, whether the state holds them or not, else the
    /// entities its name matches. `None` where there is no such id.
    pub(super) fn picked<'b>(&self, pick: &'b Picked) -> Option<Vec<&'b str>>
    where
        'a: 'b,
    {
        if pick.context.is_some() {
            return None;
        }
        let ids: Vec<&str> = match (&pick.resolved, &pick.target) {
            (Some(resolved), _) => resolved.iter().map(EntityRef::id).collect(),
            (None, PickTarget::Entity(name)) => self.matched(name).into_iter().collect(),
            (None, _) => return None,
        };
        (!ids.is_empty()).then_some(ids)
    }

    /// The entities `name` matches in the state by the rule of §5.7.
    pub(super) fn matched(&self, name: &TopoName) -> BTreeSet<&'a str> {
        let name_index = self.name_index();
        let target = stripped(name);
        let mut candidates = name_index.names.get(&target).cloned().unwrap_or_default();
        match name {
            TopoName::Bounded { faces, .. } => {
                if let Some(sides) = self.sides(faces) {
                    if let Some(topology) = self.topology() {
                        candidates.extend(incident(
                            &sides,
                            &topology.edge_faces,
                            &topology.face_edges,
                        ));
                    }
                }
            }
            TopoName::Meeting { faces, .. } => {
                if let Some(sides) = self.sides(faces) {
                    if let Some(topology) = self.topology() {
                        candidates.extend(
                            incident(&sides, &topology.vertex_faces, &topology.face_vertices)
                                .into_iter()
                                .filter(|vertex| topology.vertices.contains_key(vertex)),
                        );
                    }
                }
            }
            _ => {}
        }
        let mut kept = candidates.clone();
        for (place, wanted) in index_places(name) {
            let stated = |entity: &str| {
                name_index
                    .entries
                    .get(entity)
                    .and_then(|entry| entry.places.get(&place))
            };
            if candidates.iter().any(|&entity| stated(entity).is_some()) {
                kept.retain(|&entity| stated(entity) == Some(&wanted));
            }
        }
        if let TopoName::Bounded { ends, .. } = name {
            if kept.len() > 1 && !ends.is_empty() {
                if let Some(topology) = self.topology() {
                    let named: Vec<BTreeSet<&'a str>> = ends
                        .iter()
                        .map(|end| self.matched(end))
                        .filter(|end| !end.is_empty())
                        .collect();
                    if !named.is_empty() {
                        let narrowed: BTreeSet<&'a str> = kept
                            .iter()
                            .copied()
                            .filter(|edge| {
                                let at = topology.end_faces(edge);
                                named.iter().all(|end| !end.is_disjoint(&at))
                            })
                            .collect();
                        if !narrowed.is_empty() {
                            kept = narrowed;
                        }
                    }
                }
            }
        }
        kept
    }

    /// The faces that match each of `faces`, fewest first. `None` where one
    /// of them matches no face, so that no entity lies between them all.
    fn sides(&self, faces: &BTreeSet<TopoName>) -> Option<Vec<BTreeSet<&'a str>>> {
        let mut sides = Vec::with_capacity(faces.len());
        for face in faces {
            let side = self.matched(face);
            if side.is_empty() {
                return None;
            }
            sides.push(side);
        }
        sides.sort_by_key(BTreeSet::len);
        (!sides.is_empty()).then_some(sides)
    }
}

/// The entities of `adjacency` that touch a face of each of `sides`.
fn incident<'a>(
    sides: &[BTreeSet<&'a str>],
    adjacency: &HashMap<&'a str, Vec<&'a str>, FastBuildHasher>,
    reverse: &OnceCell<HashMap<&'a str, Vec<&'a str>, FastBuildHasher>>,
) -> Vec<&'a str> {
    let Some((first, rest)) = sides.split_first() else {
        return Vec::new();
    };
    let reverse = reverse.get_or_init(|| {
        let mut map: HashMap<&'a str, Vec<&'a str>, FastBuildHasher> = HashMap::default();
        for (&entity, adjacent) in adjacency {
            for &face in adjacent {
                map.entry(face).or_default().push(entity);
            }
        }
        map
    });
    let candidates: BTreeSet<_> = first
        .iter()
        .filter_map(|face| reverse.get(face))
        .flatten()
        .copied()
        .collect();
    candidates
        .into_iter()
        .filter(|entity| {
            let adjacent = &adjacency[entity];
            rest.iter()
                .all(|side| adjacent.iter().any(|face| side.contains(face)))
        })
        .collect()
}

const fn own_index(name: &TopoName) -> Option<u32> {
    match name {
        TopoName::Generated { index, .. }
        | TopoName::Blend { index, .. }
        | TopoName::Bounded { index, .. }
        | TopoName::Meeting { index, .. } => *index,
        TopoName::Instance { .. }
        | TopoName::Modified { .. }
        | TopoName::Split { .. }
        | TopoName::Merged { .. }
        | TopoName::Root { .. } => None,
    }
}

fn stripped(name: &TopoName) -> TopoName {
    match name {
        TopoName::Generated {
            kind,
            feature,
            role,
            generator,
            index: _,
        } => TopoName::Generated {
            kind: *kind,
            feature: feature.clone(),
            role: role.clone(),
            generator: generator.as_ref().map(|generator| match generator {
                Generator::Entity(inner) => Generator::Entity(Box::new(stripped(inner))),
                other => other.clone(),
            }),
            index: None,
        },
        TopoName::Instance {
            feature,
            instance,
            of,
        } => TopoName::Instance {
            feature: feature.clone(),
            instance: instance.clone(),
            of: Box::new(stripped(of)),
        },
        TopoName::Blend {
            feature,
            between,
            index: _,
        } => TopoName::Blend {
            feature: feature.clone(),
            between: between.iter().map(stripped).collect(),
            index: None,
        },
        TopoName::Bounded {
            faces,
            ends,
            index: _,
        } => TopoName::Bounded {
            faces: faces.iter().map(stripped).collect(),
            ends: ends.iter().map(stripped).collect(),
            index: None,
        },
        TopoName::Meeting { faces, index: _ } => TopoName::Meeting {
            faces: faces.iter().map(stripped).collect(),
            index: None,
        },
        TopoName::Modified { feature, from } => TopoName::Modified {
            feature: feature.clone(),
            from: Box::new(stripped(from)),
        },
        TopoName::Split {
            feature,
            from,
            piece,
            side,
        } => TopoName::Split {
            feature: feature.clone(),
            from: Box::new(stripped(from)),
            piece: *piece,
            side: *side,
        },
        TopoName::Merged { feature, from } => TopoName::Merged {
            feature: feature.clone(),
            from: from.iter().map(stripped).collect(),
        },
        TopoName::Root { container } => TopoName::Root {
            container: container.clone(),
        },
    }
}

fn index_places(name: &TopoName) -> BTreeMap<Place, BTreeSet<u32>> {
    fn collect(name: &TopoName, path: &mut Place, into: &mut BTreeMap<Place, BTreeSet<u32>>) {
        if let Some(index) = own_index(name) {
            into.entry(path.clone()).or_default().insert(index);
        }
        match name {
            TopoName::Generated {
                generator: Some(Generator::Entity(inner)),
                ..
            } => {
                path.push(Step::Generator);
                collect(inner, path, into);
                path.pop();
            }
            TopoName::Instance { of: inner, .. } => {
                path.push(Step::Of);
                collect(inner, path, into);
                path.pop();
            }
            TopoName::Modified { from: inner, .. } | TopoName::Split { from: inner, .. } => {
                path.push(Step::From);
                collect(inner, path, into);
                path.pop();
            }
            TopoName::Blend { between, .. } => {
                for (position, inner) in between.iter().enumerate() {
                    path.push(Step::Between(position));
                    collect(inner, path, into);
                    path.pop();
                }
            }
            TopoName::Bounded { faces, ends, .. } => {
                for face in faces {
                    path.push(Step::Face(stripped(face)));
                    collect(face, path, into);
                    path.pop();
                }
                for end in ends {
                    path.push(Step::End(stripped(end)));
                    collect(end, path, into);
                    path.pop();
                }
            }
            TopoName::Meeting { faces, .. } => {
                for face in faces {
                    path.push(Step::Face(stripped(face)));
                    collect(face, path, into);
                    path.pop();
                }
            }
            TopoName::Merged { from, .. } => {
                for inner in from {
                    path.push(Step::Merged(stripped(inner)));
                    collect(inner, path, into);
                    path.pop();
                }
            }
            TopoName::Generated { .. } | TopoName::Root { .. } => {}
        }
    }
    let mut found = BTreeMap::new();
    collect(name, &mut Vec::new(), &mut found);
    found
}

#[derive(Clone)]
pub(super) enum StatesRef<'a> {
    #[cfg(test)]
    Borrowed(&'a States<'a>),
    Owned(std::sync::Arc<States<'a>>),
}

impl<'a> std::ops::Deref for StatesRef<'a> {
    type Target = States<'a>;

    fn deref(&self) -> &Self::Target {
        match self {
            #[cfg(test)]
            Self::Borrowed(states) => states,
            Self::Owned(states) => states,
        }
    }
}

const MATCHER_CACHE_LIMIT: usize = 32;

pub(in crate::validate) struct Matchers<'a> {
    states: StatesRef<'a>,
    caches: Rc<MatcherCaches<'a>>,
    built: std::cell::RefCell<Vec<(StateKey<'a>, Option<Rc<Matcher<'a>>>)>>,
}

impl<'a> Matchers<'a> {
    #[cfg(test)]
    pub(in crate::validate) fn new(states: &'a States<'a>) -> Self {
        Self {
            states: StatesRef::Borrowed(states),
            caches: Rc::new(MatcherCaches::new()),
            built: std::cell::RefCell::new(Vec::with_capacity(MATCHER_CACHE_LIMIT)),
        }
    }

    pub(in crate::validate) fn shared(states: std::sync::Arc<States<'a>>) -> Self {
        Self {
            states: StatesRef::Owned(states),
            caches: Rc::new(MatcherCaches::new()),
            built: std::cell::RefCell::new(Vec::with_capacity(MATCHER_CACHE_LIMIT)),
        }
    }

    pub(super) fn states(&self) -> &States<'a> {
        &self.states
    }

    pub(super) fn shared_states(&self) -> StatesRef<'a> {
        self.states.clone()
    }

    pub(in crate::validate) fn extent_index(
        &self,
    ) -> Result<Option<&cadmpeg_ir::queries::ExtentIndex<'a>>, cadmpeg_core::CodecError> {
        self.states.extent_index()
    }

    pub(super) fn get(&self, state: &Stored<'a>) -> Option<Rc<Matcher<'a>>> {
        let key = StateKey::of(state);
        {
            let mut cache = self.built.borrow_mut();
            if let Some(pos) = cache.iter().position(|(cached_key, _)| cached_key == &key) {
                let entry = cache.remove(pos);
                let found = entry.1.clone();
                cache.push(entry);
                return found;
            }
        }
        let matcher =
            Matcher::new(self.states.clone(), state, Rc::clone(&self.caches)).map(Rc::new);
        let mut cache = self.built.borrow_mut();
        if cache.len() >= MATCHER_CACHE_LIMIT {
            cache.remove(0);
        }
        cache.push((key, matcher.clone()));
        matcher
    }
}

#[cfg(test)]
mod tests;
