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

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::{key, Applied, State};
use crate::document::Topology;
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
    /// The id and record of `id` where the state holds it.
    fn held(&self, id: &str) -> Option<(&'a str, Located<'a>)> {
        self.records
            .get_key_value(id)
            .map(|(&id, &located)| (id, located))
    }

    /// The records of the state that `located` references.
    fn targets(
        &self,
        ctx: &DecodeContext<'_>,
        located: Located<'a>,
    ) -> Result<Vec<(&'a str, Located<'a>)>, CodecError> {
        let mut targets = Vec::new();
        located.visit_references(ctx, &mut |target| {
            targets.extend(self.held(target));
            Ok(())
        })?;
        Ok(targets)
    }

    /// The records of the state that reference `id`.
    fn referrers_of(&self, id: &str) -> impl Iterator<Item = (&'a str, Located<'a>)> + '_ {
        self.referrers
            .get(&key(id))
            .into_iter()
            .flatten()
            .filter_map(|referrer| self.held(referrer))
    }

    /// The edges of the state that reference the vertex `vertex`.
    fn edges_at(&self, vertex: &str) -> impl Iterator<Item = (&'a str, Located<'a>)> + '_ {
        self.referrers_of(vertex)
            .filter(|(_, located)| located.arena == Arena::Edge)
    }

    /// The vertices of the state that `edge` references.
    fn ends(
        &self,
        ctx: &DecodeContext<'_>,
        edge: Located<'a>,
    ) -> Result<impl Iterator<Item = &'a str>, CodecError> {
        Ok(self
            .targets(ctx, edge)?
            .into_iter()
            .filter(|(_, located)| located.arena == Arena::Vertex)
            .map(|(id, _)| id))
    }

    /// The vertices of the state whose comparisons can differ from those of
    /// the base: the vertices of each edge whose comparisons read a record
    /// that `applied` replaces, removes or adds, in the base or in the state.
    pub(in crate::validate::design::resolved) fn changed_vertices(
        &self,
        ctx: &DecodeContext<'_>,
        applied: &Applied<'a>,
    ) -> Result<BTreeSet<&'a str>, CodecError> {
        let mut geometry: Vec<&'a str> = Vec::new();
        let mut topology: Vec<(&'a str, Located<'a>)> = Vec::new();
        for (&id, &base) in &applied.base {
            for located in [base, self.records.get(id).copied()].into_iter().flatten() {
                if !is_geometry(located.arena) {
                    topology.push((id, located));
                    continue;
                }
                geometry.push(id);
                if matches!(located.arena, Arena::Curve | Arena::Surface) {
                    geometry.extend(
                        self.targets(ctx, located)?
                            .into_iter()
                            .filter(|(_, target)| is_construction(target.arena))
                            .map(|(target, _)| target),
                    );
                }
            }
        }
        let mut reached: HashSet<&'a str, super::FastBuildHasher> = HashSet::default();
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
        let mut expanded = HashSet::with_hasher(super::FastBuildHasher::default());
        while let Some((id, located)) = topology.pop() {
            match located.arena {
                Arena::Vertex => edges.extend(self.edges_at(id).map(|(_, edge)| edge)),
                Arena::Edge => edges.push(located),
                Arena::Coedge => edges.extend(
                    self.targets(ctx, located)?
                        .into_iter()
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
        let mut ended = HashSet::with_hasher(super::FastBuildHasher::default());
        for edge in edges {
            if ended.insert((std::ptr::from_ref(edge.topology), edge.index)) {
                vertices.extend(self.ends(ctx, edge)?);
            }
        }
        Ok(vertices)
    }

    /// The vertices of the edges of the state at `vertex`.
    pub(in crate::validate::design::resolved) fn adjacent_vertices(
        &self,
        ctx: &DecodeContext<'_>,
        vertex: &str,
    ) -> Result<Vec<&'a str>, CodecError> {
        let mut adjacent = Vec::new();
        for (_, edge) in self.edges_at(vertex) {
            adjacent.extend(self.ends(ctx, edge)?);
        }
        Ok(adjacent)
    }

    /// The records of the state that the comparisons ending at `vertices`
    /// read, as a `Topology` with its records in id order.
    pub(in crate::validate::design::resolved) fn compared_topology(
        &self,
        ctx: &DecodeContext<'_>,
        vertices: &BTreeSet<&str>,
    ) -> Result<Topology, CodecError> {
        let mut ids: BTreeSet<&'a str> = BTreeSet::new();
        let mut geometry: Vec<&'a str> = Vec::new();
        // Keeps the geometry `located` references for the closure below, and
        // adds its references of the arena `follow`, returning those not
        // added before.
        let read = |ids: &mut BTreeSet<&'a str>,
                    geometry: &mut Vec<&'a str>,
                    located: Located<'a>,
                    follow: Option<Arena>|
         -> Result<Vec<Located<'a>>, CodecError> {
            let mut followed = Vec::new();
            for (target, record) in self.targets(ctx, located)? {
                if is_geometry(record.arena) {
                    geometry.push(target);
                } else if Some(record.arena) == follow && ids.insert(target) {
                    followed.push(record);
                }
            }
            Ok(followed)
        };
        for &vertex in vertices {
            for (edge, located) in self.edges_at(vertex) {
                if !ids.insert(edge) {
                    continue;
                }
                for end in read(&mut ids, &mut geometry, located, Some(Arena::Vertex))? {
                    read(&mut ids, &mut geometry, end, None)?;
                }
                for (coedge, located) in self.referrers_of(edge) {
                    if located.arena != Arena::Coedge || !ids.insert(coedge) {
                        continue;
                    }
                    for owner in read(&mut ids, &mut geometry, located, Some(Arena::Loop))? {
                        for face in read(&mut ids, &mut geometry, owner, Some(Arena::Face))? {
                            read(&mut ids, &mut geometry, face, None)?;
                        }
                    }
                }
            }
        }
        let mut reached: HashSet<&'a str, super::FastBuildHasher> = HashSet::default();
        while let Some(id) = geometry.pop() {
            if !reached.insert(id) {
                continue;
            }
            let Some((_, located)) = self.held(id) else {
                continue;
            };
            ids.insert(id);
            for (target, record) in self.targets(ctx, located)? {
                if is_geometry(record.arena) {
                    geometry.push(target);
                }
            }
            if is_construction(located.arena) {
                ids.extend(
                    self.referrers_of(id)
                        .filter(|(_, referrer)| {
                            matches!(referrer.arena, Arena::Curve | Arena::Surface)
                        })
                        .map(|(referrer, _)| referrer),
                );
            }
        }
        Ok(super::topology(
            ids.iter().filter_map(|id| self.records.get(id).copied()),
        ))
    }

    /// The number of vertices the state holds.
    pub(in crate::validate::design::resolved) fn vertex_count(&self) -> usize {
        self.vertices
    }
}
