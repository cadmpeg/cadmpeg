// SPDX-License-Identifier: Apache-2.0
//! The records of a resolved state that the vertex comparisons of part 10
//! read, and the vertices whose comparisons a delta changes.
//!
//! A comparison is made for an edge or for one of its coedges, between the
//! edge's vertices and the positions a carrier gives them. It reads the edge,
//! its vertices and their points, the coedge, the coedge's loop and that
//! loop's face, and the geometry the edge, the coedge and the face reference,
//! with each record that geometry references in turn. It also reads each
//! curve and surface that references a construction it reads: they decide
//! whether the construction has one owner.

use std::collections::{BTreeSet, HashSet};

use super::graph::Marks;
use super::{Applied, State};
use crate::document::Topology;
use crate::index::FastBuildHasher;
use crate::validate::design::resolved::{Arena, Located};

const fn is_geometry(arena: Arena) -> bool {
    matches!(
        arena,
        Arena::Point
            | Arena::Surface
            | Arena::Curve
            | Arena::Subd
            | Arena::Pcurve
            | Arena::ProceduralSurface
            | Arena::ProceduralCurve
    )
}

const fn is_construction(arena: Arena) -> bool {
    matches!(arena, Arena::ProceduralSurface | Arena::ProceduralCurve)
}

impl<'a> State<'a> {
    /// The record of the id `id` where the state holds it.
    fn held(&self, id: u32) -> Option<Located<'a>> {
        self.slot(id).map(|slot| self.graph.located(slot))
    }

    /// The records of the state that `located` references, with their ids.
    fn targets(&self, located: Located<'a>) -> impl Iterator<Item = (u32, Located<'a>)> + '_ {
        self.graph
            .targets(located.slot)
            .iter()
            .filter_map(|&target| Some((target, self.held(target)?)))
    }

    /// The records of the state that reference `id`, with their ids.
    fn referrers_of(&self, id: u32) -> impl Iterator<Item = (u32, Located<'a>)> + '_ {
        self.referrers(id)
            .filter_map(|referrer| Some((referrer, self.held(referrer)?)))
    }

    /// The edges of the state that reference the vertex `vertex`.
    fn edges_at(&self, vertex: u32) -> impl Iterator<Item = Located<'a>> + '_ {
        self.referrers_of(vertex)
            .map(|(_, located)| located)
            .filter(|located| located.arena == Arena::Edge)
    }

    /// The vertices of the state that `edge` references.
    fn ends(&self, edge: Located<'a>) -> impl Iterator<Item = u32> + '_ {
        self.targets(edge)
            .filter(|(_, located)| located.arena == Arena::Vertex)
            .map(|(id, _)| id)
    }

    /// The record id of index `id`.
    fn record_name(&self, id: u32) -> Option<&'a str> {
        self.graph.record_name(id)
    }

    /// The vertices of the state whose comparisons can differ from those of
    /// the base: the vertices of each edge whose comparisons read a record
    /// that `applied` replaces, removes or adds, in the base or in the state.
    pub(in crate::validate::design::resolved) fn changed_vertices(
        &self,
        applied: &Applied,
    ) -> BTreeSet<&'a str> {
        let graph = self.graph;
        let mut geometry: Vec<u32> = Vec::new();
        let mut topology: Vec<(u32, Located<'a>)> = Vec::new();
        for &(id, base) in &applied.base {
            for slot in [base, self.slot(id)].into_iter().flatten() {
                let located = graph.located(slot);
                if !is_geometry(located.arena) {
                    topology.push((id, located));
                    continue;
                }
                geometry.push(id);
                if matches!(located.arena, Arena::Curve | Arena::Surface) {
                    geometry.extend(
                        self.targets(located)
                            .filter(|(_, target)| is_construction(target.arena))
                            .map(|(target, _)| target),
                    );
                }
            }
        }
        let mut reached = Marks::new(graph.len());
        while let Some(id) = geometry.pop() {
            if !reached.insert(id) {
                continue;
            }
            for (referrer, located) in self.referrers_of(id) {
                if is_geometry(located.arena) {
                    geometry.push(referrer);
                } else {
                    topology.push((referrer, located));
                }
            }
        }
        let mut edges: Vec<Located<'a>> = Vec::new();
        let mut expanded = Marks::new(graph.len());
        while let Some((id, located)) = topology.pop() {
            match located.arena {
                Arena::Vertex => edges.extend(self.edges_at(id)),
                Arena::Edge => edges.push(located),
                Arena::Coedge => edges.extend(
                    self.targets(located)
                        .filter(|(_, target)| target.arena == Arena::Edge)
                        .map(|(_, edge)| edge),
                ),
                Arena::Loop | Arena::Face if expanded.insert(id) => {
                    let below = if located.arena == Arena::Loop {
                        Arena::Coedge
                    } else {
                        Arena::Loop
                    };
                    topology.extend(
                        self.referrers_of(id)
                            .filter(|(_, referrer)| referrer.arena == below),
                    );
                }
                _ => {}
            }
        }
        let mut vertices = BTreeSet::new();
        let mut ended: HashSet<u32, FastBuildHasher> = HashSet::default();
        for edge in edges {
            if ended.insert(edge.slot) {
                vertices.extend(self.ends(edge).filter_map(|id| self.record_name(id)));
            }
        }
        vertices
    }

    /// The vertices of the edges of the state at `vertex`.
    pub(in crate::validate::design::resolved) fn adjacent_vertices(
        &self,
        vertex: &str,
    ) -> Vec<&'a str> {
        let Some(vertex) = self.graph.id(vertex) else {
            return Vec::new();
        };
        self.edges_at(vertex)
            .flat_map(|edge| self.ends(edge))
            .filter_map(|id| self.record_name(id))
            .collect()
    }

    /// The records of the state that the comparisons ending at `vertices`
    /// read, as a `Topology` with its records in id order.
    pub(in crate::validate::design::resolved) fn compared_topology(
        &self,
        vertices: &BTreeSet<&str>,
    ) -> Topology {
        let graph = self.graph;
        let mut ids = Marks::new(graph.len());
        let mut geometry: Vec<u32> = Vec::new();
        // Keeps the geometry `located` references for the closure below, and
        // adds its references of the arena `follow`, returning those not
        // added before.
        let read = |ids: &mut Marks,
                    geometry: &mut Vec<u32>,
                    located: Located<'a>,
                    follow: Option<Arena>|
         -> Vec<Located<'a>> {
            let mut followed = Vec::new();
            for (target, record) in self.targets(located) {
                if is_geometry(record.arena) {
                    geometry.push(target);
                } else if Some(record.arena) == follow && ids.insert(target) {
                    followed.push(record);
                }
            }
            followed
        };
        for vertex in vertices.iter().filter_map(|vertex| graph.id(vertex)) {
            for located in self.edges_at(vertex) {
                let edge = graph.own(located.slot);
                if !ids.insert(edge) {
                    continue;
                }
                for end in read(&mut ids, &mut geometry, located, Some(Arena::Vertex)) {
                    read(&mut ids, &mut geometry, end, None);
                }
                for (coedge, located) in self.referrers_of(edge) {
                    if located.arena != Arena::Coedge || !ids.insert(coedge) {
                        continue;
                    }
                    for owner in read(&mut ids, &mut geometry, located, Some(Arena::Loop)) {
                        for face in read(&mut ids, &mut geometry, owner, Some(Arena::Face)) {
                            read(&mut ids, &mut geometry, face, None);
                        }
                    }
                }
            }
        }
        let mut reached = Marks::new(graph.len());
        while let Some(id) = geometry.pop() {
            if !reached.insert(id) {
                continue;
            }
            let Some(located) = self.held(id) else {
                continue;
            };
            ids.insert(id);
            for (target, record) in self.targets(located) {
                if is_geometry(record.arena) {
                    geometry.push(target);
                }
            }
            if is_construction(located.arena) {
                for (referrer, _) in self
                    .referrers_of(id)
                    .filter(|(_, referrer)| matches!(referrer.arena, Arena::Curve | Arena::Surface))
                {
                    ids.insert(referrer);
                }
            }
        }
        super::topology(ids.iter().filter_map(|id| self.held(id)))
    }

    /// The number of vertices the state holds.
    pub(in crate::validate::design::resolved) fn vertex_count(&self) -> usize {
        self.vertices
    }
}
