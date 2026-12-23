// SPDX-License-Identifier: Apache-2.0
//! Slots of an operand that belong to a body that an earlier item consumed.
//!
//! The ASM state before a feature still holds such a body, so one operand can
//! select slots of it beside slots of a body that the input state holds.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::Exactness;

use super::{entity_matches_slot, EntityKind, FastMap, FastSet, LiveState, ScopeStates};

/// The consumed bodies of the history heads, and the topology that gives the
/// owner of a slot.
pub(super) struct ConsumedSlots<'a> {
    /// Indexes into the body pool of the states.
    bodies: Vec<usize>,
    topologies: Vec<&'a Topology>,
    owners: OnceLock<Owners<'a>>,
}

impl<'a> ConsumedSlots<'a> {
    pub(super) fn new(
        states: &ScopeStates<'_>,
        head_consumed: &BTreeMap<(String, u64), BodyId>,
        topologies: Vec<&'a Topology>,
    ) -> Self {
        Self {
            bodies: head_consumed
                .values()
                .filter_map(|body| states.pool.body_index.get(body).copied())
                .collect(),
            topologies,
            owners: OnceLock::new(),
        }
    }

    /// Whether `(kind, slot)`, which no state in `stored` holds, belongs to a
    /// consumed body that they omit too. `Derived` when the stored topology
    /// names one such body as its owner. `Inferred` when the topology gives no
    /// single owner, and one such body of the same BREP is in every state that
    /// holds the slot.
    pub(super) fn holds(
        &self,
        states: &ScopeStates<'_>,
        stored: &[&LiveState],
        (prefix, brep_source): (&str, Option<&str>),
        (kind, slot): (EntityKind, i64),
    ) -> Option<Exactness> {
        if stored.is_empty()
            || self.bodies.is_empty()
            || states.slot_entities(stored, prefix, brep_source, kind, slot) != 0
        {
            return None;
        }
        let pool = &states.pool;
        let mut matching = pool
            .slot_candidates(kind, slot)?
            .iter()
            .copied()
            .filter(|&idx| {
                entity_matches_slot(pool.entity_str(kind, idx), prefix, brep_source, slot)
            });
        let (Some(entity), None) = (matching.next(), matching.next()) else {
            return None;
        };
        let id = pool.entity_str(kind, entity);
        let mut omitted = self
            .bodies
            .iter()
            .copied()
            .filter(|&body| stored.iter().all(|state| !state.bodies.contains(body)));
        let owners = self.owners.get_or_init(|| Owners::new(&self.topologies));
        if let Some(owner) = owners.body(kind, id) {
            return omitted
                .any(|body| pool.bodies[body].as_str() == owner)
                .then_some(Exactness::Derived);
        }
        let holding: Vec<&LiveState> = states
            .current_union
            .iter()
            .chain(states.extents.values())
            .chain(states.evaluations.values().flatten())
            .filter(|state| state.set(kind).contains(entity))
            .collect();
        if holding.is_empty() {
            return None;
        }
        omitted
            .any(|body| {
                namespace(pool.bodies[body].as_str()) == namespace(id)
                    && holding.iter().all(|state| state.bodies.contains(body))
            })
            .then_some(Exactness::Inferred)
    }
}

/// The part of an entity id before its slot.
fn namespace(id: &str) -> Option<&str> {
    id.rsplit_once('#').map(|(space, _)| space)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Level {
    Body,
    Region,
    Shell,
    Face,
    Loop,
    Edge,
    Vertex,
}

type Record<'a> = (Level, &'a str);

/// The records that own each topology record in one or more topologies.
struct Owners<'a>(FastMap<Record<'a>, Vec<Record<'a>>>);

impl<'a> Owners<'a> {
    fn new(topologies: &[&'a Topology]) -> Self {
        let mut owners = Self(FastMap::default());
        for topology in topologies {
            owners.record(topology);
        }
        owners
    }

    fn state(&mut self, record: Record<'a>, owner: Record<'a>) {
        let owners = self.0.entry(record).or_default();
        if !owners.contains(&owner) {
            owners.push(owner);
        }
    }

    fn record(&mut self, topology: &'a Topology) {
        for region in &topology.regions {
            self.state(
                (Level::Region, region.id.as_str()),
                (Level::Body, region.body.as_str()),
            );
        }
        for shell in &topology.shells {
            let owner = (Level::Shell, shell.id.as_str());
            self.state(owner, (Level::Region, shell.region.as_str()));
            for edge in shell.wire_edges() {
                self.state((Level::Edge, edge.as_str()), owner);
            }
            for vertex in shell.free_vertices() {
                self.state((Level::Vertex, vertex.as_str()), owner);
            }
        }
        for face in &topology.faces {
            self.state(
                (Level::Face, face.id.as_str()),
                (Level::Shell, face.shell.as_str()),
            );
        }
        for ring in &topology.loops {
            let owner = (Level::Loop, ring.id.as_str());
            self.state(owner, (Level::Face, ring.face.as_str()));
            for vertex in ring.vertices() {
                self.state((Level::Vertex, vertex.as_str()), owner);
            }
        }
        for coedge in &topology.coedges {
            self.state(
                (Level::Edge, coedge.edge.as_str()),
                (Level::Loop, coedge.owner_loop.as_str()),
            );
        }
        for edge in &topology.edges {
            for vertex in edge.vertices() {
                self.state(
                    (Level::Vertex, vertex.as_str()),
                    (Level::Edge, edge.id.as_str()),
                );
            }
        }
    }

    /// The one body that every ownership chain of the entity ends at.
    fn body(&self, kind: EntityKind, id: &'a str) -> Option<&'a str> {
        let level = match kind {
            EntityKind::Body => Level::Body,
            EntityKind::Face => Level::Face,
            EntityKind::Edge => Level::Edge,
            EntityKind::Vertex => Level::Vertex,
        };
        let mut seen = FastSet::default();
        let mut open = vec![(level, id)];
        let mut body = None;
        while let Some(record) = open.pop() {
            if !seen.insert(record) {
                continue;
            }
            if record.0 == Level::Body {
                if body.replace(record.1).is_some() {
                    return None;
                }
                continue;
            }
            open.extend(self.0.get(&record)?);
        }
        body
    }
}

#[cfg(test)]
mod tests;
