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

use crate::design::names::{Generator, TopoName};
use crate::design::refs::EntityRef;
use crate::design::selection::{PickTarget, Picked};
use crate::document::Topology;
use crate::geometry::{Curve, Surface};
use crate::index::FastBuildHasher;
use crate::schema::EntitySchema;
use crate::subd::SubdSurface;
use crate::topology::{
    Body, Coedge, Edge, Face, Loop, LoopBoundary, Point, Region, Shell, ShellMember, Vertex,
};

use super::selections::Stored;
use super::states::{Extent, States};

/// One step down a name's tree to a place where an `index` may sit.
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

/// One table entry's name stripped of every `index`, with the index sets
/// stated at each of its places.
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

/// The topology records of one stored state, by identity, and the adjacency
/// the matching rule reads.
pub(super) struct StateTopology<'a> {
    pub(super) bodies: HashMap<&'a str, &'a Body, FastBuildHasher>,
    regions: HashMap<&'a str, &'a Region, FastBuildHasher>,
    shells: HashMap<&'a str, &'a Shell, FastBuildHasher>,
    pub(super) faces: HashMap<&'a str, &'a Face, FastBuildHasher>,
    pub(super) edges: HashMap<&'a str, &'a Edge, FastBuildHasher>,
    pub(super) vertices: HashMap<&'a str, &'a Vertex, FastBuildHasher>,
    pub(super) points: HashMap<&'a str, &'a Point, FastBuildHasher>,
    pub(super) curves: HashMap<&'a str, &'a Curve, FastBuildHasher>,
    pub(super) surfaces: HashMap<&'a str, &'a Surface, FastBuildHasher>,
    pub(super) subds: HashMap<&'a str, &'a SubdSurface, FastBuildHasher>,
    /// The faces that use each edge through a coedge.
    pub(super) edge_faces: HashMap<&'a str, BTreeSet<&'a str>, FastBuildHasher>,
    /// The faces on which each vertex lies.
    pub(super) vertex_faces: HashMap<&'a str, BTreeSet<&'a str>, FastBuildHasher>,
    /// The edges that each vertex ends.
    vertex_edges: HashMap<&'a str, BTreeSet<&'a str>, FastBuildHasher>,
    /// The shells that list each wire edge.
    wire_shells: HashMap<&'a str, Vec<&'a Shell>, FastBuildHasher>,
    /// The shells that list each free vertex.
    free_shells: HashMap<&'a str, Vec<&'a Shell>, FastBuildHasher>,
    /// The face loops that use each edge through a coedge.
    pub(super) edge_loops: HashMap<&'a str, BTreeSet<&'a str>, FastBuildHasher>,
    /// The edges each face loop uses through its coedges.
    pub(super) loop_edges: HashMap<&'a str, BTreeSet<&'a str>, FastBuildHasher>,
}

/// The records of one stored state, collected before adjacency is derived.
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
    /// Adds the records of `topology` that `keep` admits and that no record
    /// added before holds the identity of. Carriers are admitted by `carry`.
    fn add(
        &mut self,
        topology: &'a Topology,
        keep: &dyn Fn(&str) -> bool,
        carry: &dyn Fn(&str) -> bool,
    ) {
        fn put<'a, T: EntitySchema>(
            into: &mut HashMap<&'a str, &'a T, FastBuildHasher>,
            records: &'a [T],
            keep: &dyn Fn(&str) -> bool,
        ) {
            if into.is_empty() && !records.is_empty() {
                into.reserve(records.len());
            }
            for record in records {
                let id = record.identity();
                if keep(id) {
                    into.entry(id).or_insert(record);
                }
            }
        }
        put(&mut self.bodies, &topology.bodies, keep);
        put(&mut self.regions, &topology.regions, keep);
        put(&mut self.shells, &topology.shells, keep);
        put(&mut self.faces, &topology.faces, keep);
        put(&mut self.loops, &topology.loops, keep);
        put(&mut self.coedges, &topology.coedges, keep);
        put(&mut self.edges, &topology.edges, keep);
        put(&mut self.vertices, &topology.vertices, keep);
        put(&mut self.points, &topology.points, carry);
        put(&mut self.curves, &topology.curves, carry);
        put(&mut self.surfaces, &topology.surfaces, carry);
        put(&mut self.subds, &topology.subds, carry);
    }

    fn finish(self) -> StateTopology<'a> {
        let mut edge_faces: HashMap<&'a str, BTreeSet<&'a str>, FastBuildHasher> =
            HashMap::with_capacity_and_hasher(self.edges.len(), FastBuildHasher::default());
        let mut vertex_faces: HashMap<&'a str, BTreeSet<&'a str>, FastBuildHasher> =
            HashMap::with_capacity_and_hasher(self.vertices.len(), FastBuildHasher::default());
        let mut edge_loops: HashMap<&'a str, BTreeSet<&'a str>, FastBuildHasher> =
            HashMap::with_capacity_and_hasher(self.edges.len(), FastBuildHasher::default());
        let mut loop_edges: HashMap<&'a str, BTreeSet<&'a str>, FastBuildHasher> =
            HashMap::with_capacity_and_hasher(self.loops.len(), FastBuildHasher::default());
        for coedge in self.coedges.values() {
            let Some(record) = self.loops.get(coedge.owner_loop.as_str()) else {
                continue;
            };
            let face = record.face.as_str();
            let edge = coedge.edge.as_str();
            if self.faces.contains_key(face) && self.edges.contains_key(edge) {
                edge_faces.entry(edge).or_default().insert(face);
                let id = record.id.as_str();
                edge_loops.entry(edge).or_default().insert(id);
                loop_edges.entry(id).or_default().insert(edge);
            }
        }
        for (edge, faces) in &edge_faces {
            for vertex in self.edges[edge].vertices() {
                vertex_faces
                    .entry(vertex.as_str())
                    .or_default()
                    .extend(faces.iter().copied());
            }
        }
        let mut vertex_edges: HashMap<&'a str, BTreeSet<&'a str>, FastBuildHasher> =
            HashMap::with_capacity_and_hasher(self.vertices.len(), FastBuildHasher::default());
        for (edge, record) in &self.edges {
            for vertex in record.vertices() {
                vertex_edges
                    .entry(vertex.as_str())
                    .or_default()
                    .insert(edge);
            }
        }
        let mut wire_shells: HashMap<&'a str, Vec<&'a Shell>, FastBuildHasher> = HashMap::default();
        let mut free_shells: HashMap<&'a str, Vec<&'a Shell>, FastBuildHasher> = HashMap::default();
        for &shell in self.shells.values() {
            for member in &shell.members {
                match member {
                    ShellMember::WireEdge { id } => {
                        wire_shells.entry(id.as_str()).or_default().push(shell);
                    }
                    ShellMember::FreeVertex { id } => {
                        free_shells.entry(id.as_str()).or_default().push(shell);
                    }
                    ShellMember::Subd { .. } => {}
                }
            }
        }
        for record in self.loops.values() {
            if let LoopBoundary::Vertex { vertex, .. } = &record.boundary {
                if self.faces.contains_key(record.face.as_str()) {
                    vertex_faces
                        .entry(vertex.as_str())
                        .or_default()
                        .insert(record.face.as_str());
                }
            }
        }
        StateTopology {
            bodies: self.bodies,
            regions: self.regions,
            shells: self.shells,
            faces: self.faces,
            edges: self.edges,
            vertices: self.vertices,
            points: self.points,
            curves: self.curves,
            surfaces: self.surfaces,
            subds: self.subds,
            edge_faces,
            vertex_faces,
            vertex_edges,
            wire_shells,
            free_shells,
            edge_loops,
            loop_edges,
        }
    }
}

impl<'a> StateTopology<'a> {
    /// Every record of `geometry`.
    pub(super) fn of_geometry(geometry: &'a Topology) -> Self {
        let mut collected = Collected::default();
        collected.add(geometry, &|_| true, &|_| true);
        collected.finish()
    }

    fn of_extents(geometry: &'a Topology, extents: &[&Extent<'a>]) -> Self {
        let mut collected = Collected::default();
        collected.add(
            geometry,
            &|id| extents.iter().any(|extent| extent.records.contains(id)),
            &|_| true,
        );
        collected.finish()
    }

    fn of_evaluation(states: &States<'a>, evaluation: &str) -> Option<Self> {
        let chain = states.chain(evaluation)?;
        let mut collected = Collected::default();
        let mut hidden: HashSet<&'a str, FastBuildHasher> = HashSet::default();
        for &(records, removed) in &chain.layers {
            collected.add(records, &|id| !hidden.contains(id), &|id| {
                !hidden.contains(id)
            });
            hidden.extend(removed.iter().copied());
        }
        if let Some(extent) = chain.bottom {
            collected.add(
                states.geometry(),
                &|id| !hidden.contains(id) && extent.records.contains(id),
                &|id| !hidden.contains(id),
            );
        }
        Some(collected.finish())
    }

    /// The body that holds `face` through its shell and region, where the
    /// state holds them.
    pub(super) fn face_body(&self, face: &str) -> Option<&'a Body> {
        let face = self.faces.get(face)?;
        let shell = self.shells.get(face.shell.as_str())?;
        self.shell_body(shell)
    }

    fn shell_body(&self, shell: &Shell) -> Option<&'a Body> {
        let region = self.regions.get(shell.region.as_str())?;
        self.bodies.get(region.body.as_str()).copied()
    }

    /// The bodies that hold `edge`: those of the faces that use it and of the
    /// shells that own it as a wire edge.
    pub(super) fn edge_bodies(&self, edge: &str) -> BTreeSet<&'a str> {
        let mut bodies: BTreeSet<&'a str> = self
            .edge_faces
            .get(edge)
            .into_iter()
            .flatten()
            .filter_map(|face| self.face_body(face))
            .map(|body| body.id.as_str())
            .collect();
        for &shell in self.wire_shells.get(edge).into_iter().flatten() {
            bodies.extend(self.shell_body(shell).map(|body| body.id.as_str()));
        }
        bodies
    }

    /// The bodies that hold `vertex`: those of the faces it lies on, of the
    /// edges it ends, and of the shells that own it as a free vertex.
    pub(super) fn vertex_bodies(&self, vertex: &str) -> BTreeSet<&'a str> {
        let mut bodies: BTreeSet<&'a str> = self
            .vertex_faces
            .get(vertex)
            .into_iter()
            .flatten()
            .filter_map(|face| self.face_body(face))
            .map(|body| body.id.as_str())
            .collect();
        for edge in self.vertex_edges.get(vertex).into_iter().flatten() {
            bodies.extend(self.edge_bodies(edge));
        }
        for &shell in self.free_shells.get(vertex).into_iter().flatten() {
            bodies.extend(self.shell_body(shell).map(|body| body.id.as_str()));
        }
        bodies
    }

    /// The faces on which an end vertex of `edge` lies.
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

/// One stored state's name table, with its topology derived on first use.
pub(super) struct Matcher<'a> {
    states: StatesRef<'a>,
    state: StateKey<'a>,
    entries: BTreeMap<&'a str, Entry>,
    names: BTreeMap<TopoName, BTreeSet<&'a str>>,
    face_edges: OnceCell<HashMap<&'a str, Vec<&'a str>>>,
    face_vertices: OnceCell<HashMap<&'a str, Vec<&'a str>>>,
    topology: OnceCell<Option<StateTopology<'a>>>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum StateKey<'a> {
    Extents(Vec<*const Extent<'a>>),
    Evaluation(&'a str),
}

impl<'a> Matcher<'a> {
    /// The matcher of a stored state. `None` where an evaluation's chain of
    /// bases does not resolve, which the evaluation rules report.
    fn new(states: StatesRef<'a>, state: &Stored<'a>) -> Option<Self> {
        let (entries, key): (BTreeMap<_, _>, _) = match state {
            Stored::Extents(extents) => (
                states
                    .extent_table(extents)
                    .into_iter()
                    .filter_map(|(entity, entry)| {
                        Some((entity.id(), Entry::of(entry.name.as_ref()?)))
                    })
                    .collect(),
                StateKey::Extents(extents.iter().map(std::sync::Arc::as_ptr).collect()),
            ),
            Stored::Evaluation(evaluation) => (
                states
                    .table(evaluation)?
                    .into_iter()
                    .filter_map(|(entity, entry)| {
                        Some((entity.id(), Entry::of(entry.name.as_ref()?)))
                    })
                    .collect(),
                StateKey::Evaluation(evaluation),
            ),
        };
        let mut names = BTreeMap::new();
        for (&id, entry) in &entries {
            names
                .entry(entry.stripped.clone())
                .or_insert_with(BTreeSet::new)
                .insert(id);
        }
        Some(Self {
            states,
            state: key,
            names,
            face_edges: OnceCell::new(),
            face_vertices: OnceCell::new(),
            entries,
            topology: OnceCell::new(),
        })
    }

    /// The state's topology records. `None` where the chain does not resolve.
    pub(super) fn topology(&self) -> Option<&StateTopology<'a>> {
        self.topology
            .get_or_init(|| match &self.state {
                StateKey::Extents(extents) => {
                    let extents: HashSet<_> = extents.iter().copied().collect();
                    let extents: Vec<&Extent<'a>> = self
                        .states
                        .extents
                        .iter()
                        .filter(|extent| extents.contains(&std::sync::Arc::as_ptr(extent)))
                        .map(std::sync::Arc::as_ref)
                        .collect();
                    Some(StateTopology::of_extents(self.states.geometry(), &extents))
                }
                StateKey::Evaluation(evaluation) => {
                    StateTopology::of_evaluation(&self.states, evaluation)
                }
            })
            .as_ref()
    }

    /// Whether `name` matches an entity of the state.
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
        let target = stripped(name);
        let mut candidates = self.names.get(&target).cloned().unwrap_or_default();
        match name {
            TopoName::Bounded { faces, .. } => {
                candidates.extend(self.bounded_candidates(faces));
            }
            TopoName::Meeting { faces, .. } => {
                candidates.extend(self.meeting(faces));
            }
            _ => {}
        }
        let mut kept = candidates.clone();
        for (place, wanted) in index_places(name) {
            let stated = |entity: &str| {
                self.entries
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

    /// The edges between faces matching every name of `faces`.
    fn bounded_candidates(&self, faces: &BTreeSet<TopoName>) -> Vec<&'a str> {
        let Some(topology) = self.topology() else {
            return Vec::new();
        };
        if faces.is_empty() {
            return topology.edges.keys().copied().collect();
        }
        self.incident(faces, &topology.edge_faces, &self.face_edges)
    }

    fn incident(
        &self,
        faces: &BTreeSet<TopoName>,
        adjacency: &HashMap<&'a str, BTreeSet<&'a str>, FastBuildHasher>,
        reverse: &OnceCell<HashMap<&'a str, Vec<&'a str>>>,
    ) -> Vec<&'a str> {
        let mut sides: Vec<_> = faces.iter().map(|face| self.matched(face)).collect();
        sides.sort_by_key(BTreeSet::len);
        let Some((first, rest)) = sides.split_first() else {
            return Vec::new();
        };
        let reverse = reverse.get_or_init(|| {
            let mut map = HashMap::new();
            for (&entity, adjacent) in adjacency {
                for &face in adjacent {
                    map.entry(face).or_insert_with(Vec::new).push(entity);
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
                rest.iter()
                    .all(|side| !side.is_disjoint(&adjacency[entity]))
            })
            .collect()
    }

    /// The vertices where faces matching every name of `faces` meet.
    fn meeting(&self, faces: &BTreeSet<TopoName>) -> Vec<&'a str> {
        let Some(topology) = self.topology() else {
            return Vec::new();
        };
        if faces.is_empty() {
            return topology.vertices.keys().copied().collect();
        }
        let mut vertices = self.incident(faces, &topology.vertex_faces, &self.face_vertices);
        vertices.retain(|vertex| topology.vertices.contains_key(vertex));
        vertices
    }
}

/// The index a name states of its own, not one nested in it.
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

/// `name` with every `index` at any depth left out.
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

/// Every place in `name` where one or more indexes are stated, mapped to the
/// set of indexes stated there. Names of one set equal without their indexes
/// share one place.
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
enum StatesRef<'a> {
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

/// The matchers of the stored states one validation reads, each built once.
pub(in crate::validate) struct Matchers<'a> {
    states: StatesRef<'a>,
    built: std::cell::RefCell<BTreeMap<StateKey<'a>, Option<Rc<Matcher<'a>>>>>,
}

impl<'a> Matchers<'a> {
    #[cfg(test)]
    pub(in crate::validate) fn new(states: &'a States<'a>) -> Self {
        Self {
            states: StatesRef::Borrowed(states),
            built: std::cell::RefCell::new(BTreeMap::new()),
        }
    }

    pub(in crate::validate) fn shared(states: std::sync::Arc<States<'a>>) -> Self {
        Self {
            states: StatesRef::Owned(states),
            built: std::cell::RefCell::new(BTreeMap::new()),
        }
    }

    /// The resolved states the matchers read.
    pub(super) fn states(&self) -> &States<'a> {
        &self.states
    }

    /// The matcher of a stored state. `None` where an evaluation's chain of
    /// bases does not resolve.
    pub(super) fn get(&self, state: &Stored<'a>) -> Option<Rc<Matcher<'a>>> {
        let key = match state {
            Stored::Extents(extents) => {
                StateKey::Extents(extents.iter().map(std::sync::Arc::as_ptr).collect())
            }
            Stored::Evaluation(evaluation) => StateKey::Evaluation(evaluation),
        };
        if let Some(found) = self.built.borrow().get(&key) {
            return found.clone();
        }
        let matcher = Matcher::new(self.states.clone(), state).map(Rc::new);
        self.built.borrow_mut().insert(key, matcher.clone());
        matcher
    }
}

#[cfg(test)]
mod tests;
