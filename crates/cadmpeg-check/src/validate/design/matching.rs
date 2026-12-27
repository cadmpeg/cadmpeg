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

use cadmpeg_ir::design::names::{Generator, TopoName};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{PickTarget, Picked};
use cadmpeg_ir::document::Topology;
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
        }
    }
}

impl<'a> StateTopology<'a> {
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

struct NameIndex<'a> {
    entries: BTreeMap<&'a str, Entry>,
    names: BTreeMap<TopoName, BTreeSet<&'a str>>,
}

pub(super) struct Matcher<'a> {
    states: StatesRef<'a>,
    state: StateKey<'a>,
    name_index: OnceCell<NameIndex<'a>>,
    face_edges: OnceCell<HashMap<&'a str, Vec<&'a str>, FastBuildHasher>>,
    face_vertices: OnceCell<HashMap<&'a str, Vec<&'a str>, FastBuildHasher>>,
    topology: OnceCell<Option<StateTopology<'a>>>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum StateKey<'a> {
    Extents(Vec<*const Extent<'a>>),
    Evaluation(&'a str),
}

impl<'a> Matcher<'a> {
    fn new(states: StatesRef<'a>, state: &Stored<'a>) -> Option<Self> {
        let key = match state {
            Stored::Extents(extents) => {
                StateKey::Extents(extents.iter().map(std::sync::Arc::as_ptr).collect())
            }
            Stored::Evaluation(evaluation) => {
                if !states.has_evaluation(evaluation) {
                    return None;
                }
                StateKey::Evaluation(evaluation)
            }
        };
        Some(Self {
            states,
            state: key,
            name_index: OnceCell::new(),
            face_edges: OnceCell::new(),
            face_vertices: OnceCell::new(),
            topology: OnceCell::new(),
        })
    }

    fn name_index(&self) -> &NameIndex<'a> {
        self.name_index.get_or_init(|| {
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
            NameIndex { entries, names }
        })
    }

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
        adjacency: &HashMap<&'a str, Vec<&'a str>, FastBuildHasher>,
        reverse: &OnceCell<HashMap<&'a str, Vec<&'a str>, FastBuildHasher>>,
    ) -> Vec<&'a str> {
        let mut sides: Vec<_> = faces.iter().map(|face| self.matched(face)).collect();
        sides.sort_by_key(BTreeSet::len);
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

const MATCHER_CACHE_LIMIT: usize = 8;

pub(in crate::validate) struct Matchers<'a> {
    states: StatesRef<'a>,
    built: std::cell::RefCell<Vec<(StateKey<'a>, Option<Rc<Matcher<'a>>>)>>,
}

impl<'a> Matchers<'a> {
    #[cfg(test)]
    pub(in crate::validate) fn new(states: &'a States<'a>) -> Self {
        Self {
            states: StatesRef::Borrowed(states),
            built: std::cell::RefCell::new(Vec::with_capacity(MATCHER_CACHE_LIMIT)),
        }
    }

    pub(in crate::validate) fn shared(states: std::sync::Arc<States<'a>>) -> Self {
        Self {
            states: StatesRef::Owned(states),
            built: std::cell::RefCell::new(Vec::with_capacity(MATCHER_CACHE_LIMIT)),
        }
    }

    pub(super) fn states(&self) -> &States<'a> {
        &self.states
    }

    pub(super) fn get(&self, state: &Stored<'a>) -> Option<Rc<Matcher<'a>>> {
        let key = match state {
            Stored::Extents(extents) => {
                StateKey::Extents(extents.iter().map(std::sync::Arc::as_ptr).collect())
            }
            Stored::Evaluation(evaluation) => StateKey::Evaluation(evaluation),
        };
        {
            let mut cache = self.built.borrow_mut();
            if let Some(pos) = cache.iter().position(|(cached_key, _)| cached_key == &key) {
                let entry = cache.remove(pos);
                let found = entry.1.clone();
                cache.push(entry);
                return found;
            }
        }
        let matcher = Matcher::new(self.states.clone(), state).map(Rc::new);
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
