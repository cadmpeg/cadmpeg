// SPDX-License-Identifier: Apache-2.0
//! Slots of an operand that belong to a body that the input state omits: a body
//! that an earlier item consumed, or a working body of the modeling kernel.
//!
//! The ASM state before a feature still holds such a body, so one operand can
//! select slots of it beside slots of a body that the input state holds.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::topology::owners::EntityOwners;

use super::{entity_matches_slot, entity_slot, EntityKind, LiveState, ScopeStates};

/// The omitted body that a slot belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OmittedBody {
    Consumed,
    AssumedConsumed,
    AssumedWorking,
}

pub(super) struct ConsumedSlots<'a> {
    bodies: Vec<usize>,
    working: &'a BTreeSet<BodyId>,
    topologies: Vec<&'a Topology>,
    owners: OnceLock<EntityOwners<'a>>,
}

impl<'a> ConsumedSlots<'a> {
    pub(super) fn new(
        states: &ScopeStates<'_>,
        (head_consumed, working): (&BTreeMap<(String, u64), BodyId>, &'a BTreeSet<BodyId>),
        topologies: Vec<&'a Topology>,
    ) -> Self {
        Self {
            bodies: head_consumed
                .values()
                .filter_map(|body| states.pool.body_index.get(body).copied())
                .collect(),
            working,
            topologies,
            owners: OnceLock::new(),
        }
    }

    pub(super) fn holds(
        &self,
        states: &ScopeStates<'_>,
        stored: &[&LiveState],
        (prefix, brep_source): (&str, Option<&str>),
        (kind, slot): (EntityKind, i64),
    ) -> Option<OmittedBody> {
        if stored.is_empty()
            || (self.bodies.is_empty() && self.working.is_empty())
            || states.slot_entities(stored, prefix, brep_source, kind, slot) != 0
        {
            return None;
        }
        let pool = &states.pool;
        if states
            .slot_matching_indices(prefix, brep_source, kind, slot)
            .next()
            .is_none()
        {
            return self
                .holds_working_body(prefix, brep_source?)
                .then_some(OmittedBody::AssumedWorking);
        }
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
        let omitted = self
            .bodies
            .iter()
            .copied()
            .filter(|&body| stored.iter().all(|state| !state.bodies.contains(body)))
            .collect::<Vec<_>>();
        let is_omitted = |owner: &&str| {
            omitted
                .iter()
                .any(|&body| pool.bodies[body].as_str() == *owner)
        };
        let owners = self
            .owners
            .get_or_init(|| EntityOwners::from_topologies(&self.topologies));
        match owning_bodies(owners, kind, id).as_slice() {
            [] => {}
            [owner] => return is_omitted(owner).then_some(OmittedBody::Consumed),
            several => {
                if several.iter().any(is_omitted) {
                    return Some(OmittedBody::AssumedConsumed);
                }
            }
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
            .into_iter()
            .any(|body| {
                namespace(pool.bodies[body].as_str()) == namespace(id)
                    && holding.iter().all(|state| state.bodies.contains(body))
            })
            .then_some(OmittedBody::AssumedConsumed)
    }

    /// Whether the states omit a working body of the BREP `source`.
    fn holds_working_body(&self, prefix: &str, source: &str) -> bool {
        self.working.iter().any(|body| {
            entity_slot(body.as_str())
                .is_some_and(|slot| entity_matches_slot(body.as_str(), prefix, Some(source), slot))
        })
    }
}

fn namespace(id: &str) -> Option<&str> {
    id.rsplit_once('#').map(|(space, _)| space)
}

fn owning_bodies<'a>(owners: &EntityOwners<'a>, kind: EntityKind, id: &'a str) -> Vec<&'a str> {
    match kind {
        EntityKind::Body => vec![id],
        EntityKind::Face => owners.of_face(id),
        EntityKind::Edge => owners.of_edge(id),
        EntityKind::Vertex => owners.of_vertex(id),
    }
}

#[cfg(test)]
mod tests;
