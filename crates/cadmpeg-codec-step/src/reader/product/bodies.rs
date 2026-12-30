// SPDX-License-Identifier: Apache-2.0
//! Direct product ownership across representation and assembly boundaries.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::topology::representation_bodies::{
    visit_representation, GroupCache, RepresentationLink,
};
use super::super::topology::TopologyData;
use super::Usage;
use crate::parse::Exchange;
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::BodyId;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

const UNOWNED_OPERATION: &str = "STEP unowned representation summary";

#[derive(Default)]
struct UnownedSummary {
    bodies: Rc<[BodyId]>,
    mapped_owned: Rc<[u64]>,
    related_owned: Rc<[u64]>,
    children: Rc<[usize]>,
}

impl UnownedSummary {
    fn is_empty(&self) -> bool {
        self.bodies.is_empty()
            && self.mapped_owned.is_empty()
            && self.related_owned.is_empty()
            && self.children.is_empty()
    }
}

#[derive(Default)]
struct UnownedEntry {
    bodies: Vec<BodyId>,
    mapped_owned: Vec<u64>,
    related_owned: Vec<u64>,
}

pub(super) struct RepresentationOwnership<'a> {
    exchange: &'a Exchange,
    topology: &'a TopologyData,
    owners: BTreeMap<u64, Rc<BTreeSet<u64>>>,
    children: BTreeMap<u64, BTreeSet<u64>>,
    descendants: BTreeMap<u64, Rc<BTreeSet<u64>>>,
    unowned: GroupCache<UnownedSummary>,
}

impl<'a> RepresentationOwnership<'a> {
    pub(super) fn build(
        exchange: &'a Exchange,
        topology: &'a TopologyData,
        definition_representations: &BTreeMap<u64, BTreeSet<u64>>,
        definitions: &BTreeMap<u64, u64>,
        usages: &BTreeMap<u64, Usage>,
    ) -> RepresentationOwnership<'a> {
        let mut owners = BTreeMap::<u64, BTreeSet<u64>>::new();
        for (&definition, representations) in definition_representations {
            if !definitions.contains_key(&definition) {
                continue;
            }
            for &representation in representations {
                owners.entry(representation).or_default().insert(definition);
            }
        }
        let owners = owners
            .into_iter()
            .map(|(rep, defs)| (rep, Rc::new(defs)))
            .collect();
        let mut children = BTreeMap::<u64, BTreeSet<u64>>::new();
        for usage in usages.values() {
            children
                .entry(usage.parent_definition)
                .or_default()
                .insert(usage.child_definition);
        }
        Self {
            exchange,
            topology,
            owners,
            children,
            descendants: BTreeMap::new(),
            unowned: GroupCache::default(),
        }
    }

    pub(super) fn bodies(
        &mut self,
        definition: u64,
        representations: &BTreeSet<u64>,
        ctx: &DecodeContext<'_>,
    ) -> Result<BTreeSet<BodyId>, CodecError> {
        let mut bodies = BTreeSet::new();
        let mut visited = BTreeSet::new();
        let mut visited_unowned = BTreeSet::new();
        let mut pending_unowned = Vec::new();
        let mut pending: Vec<u64> = representations.iter().copied().collect();
        while let Some(current) = pending.pop() {
            if !visited.insert(current) {
                continue;
            }
            if !self.owners.contains_key(&current) {
                let id = self.unowned_summary(current, ctx)?;
                pending_unowned.push(id);
                while let Some(summary_id) = pending_unowned.pop() {
                    if !visited_unowned.insert(summary_id) {
                        continue;
                    }
                    let summary = self.unowned.summary(summary_id);
                    let summary_bodies = Rc::clone(&summary.bodies);
                    let mapped_owned = Rc::clone(&summary.mapped_owned);
                    let related_owned = Rc::clone(&summary.related_owned);
                    let children = Rc::clone(&summary.children);
                    bodies.extend(summary_bodies.iter().cloned());
                    for &child in children.iter() {
                        if !visited_unowned.contains(&child) {
                            pending_unowned.push(child);
                        }
                    }
                    for &next in mapped_owned.iter() {
                        if self.follows_mapped(definition, next, ctx)? {
                            pending.push(next);
                        }
                    }
                    for &next in related_owned.iter() {
                        if self.follows_related(definition, next) {
                            pending.push(next);
                        }
                    }
                }
                continue;
            }
            let (mut mapped_next, mut related_next) = (Vec::new(), Vec::new());
            visit_representation(
                current,
                self.exchange,
                self.topology,
                ctx,
                |body| {
                    if !bodies.contains(body) {
                        bodies.insert(body.clone());
                    }
                },
                |link| {
                    match link {
                        RepresentationLink::Mapped(next) => mapped_next.push(next),
                        RepresentationLink::Related(next) => related_next.push(next),
                    }
                    Ok(())
                },
            )?;
            for next in mapped_next {
                if self.follows_mapped(definition, next, ctx)? {
                    pending.push(next);
                }
            }
            for next in related_next {
                if self.follows_related(definition, next) {
                    pending.push(next);
                }
            }
        }
        Ok(bodies)
    }

    fn follows_mapped(
        &mut self,
        definition: u64,
        next: u64,
        ctx: &DecodeContext<'_>,
    ) -> Result<bool, CodecError> {
        let Some(owners) = self.owners.get(&next).map(Rc::clone) else {
            return Ok(true);
        };
        let below = self.descendants(definition, ctx)?;
        Ok(owners.is_disjoint(&below))
    }

    fn follows_related(&self, definition: u64, next: u64) -> bool {
        self.owners
            .get(&next)
            .is_none_or(|owners| owners.contains(&definition))
    }

    fn unowned_summary(&mut self, root: u64, ctx: &DecodeContext<'_>) -> Result<usize, CodecError> {
        if let Some(id) = self.unowned.get(root) {
            return Ok(id);
        }
        let (exchange, topology, owners) = (self.exchange, self.topology, &self.owners);
        self.unowned.resolve(
            root,
            |rep, links| {
                let mut entry = UnownedEntry::default();
                visit_representation(
                    rep,
                    exchange,
                    topology,
                    ctx,
                    |body| entry.bodies.push(body.clone()),
                    |link| {
                        let (is_mapped, target) = match link {
                            RepresentationLink::Mapped(target) => (true, target),
                            RepresentationLink::Related(target) => (false, target),
                        };
                        if owners.contains_key(&target) {
                            if is_mapped {
                                entry.mapped_owned.push(target);
                            } else {
                                entry.related_owned.push(target);
                            }
                        } else {
                            links.push(target);
                        }
                        Ok(())
                    },
                )?;
                Ok(entry)
            },
            |entries, mut reached, sets| {
                let mut bodies = Vec::new();
                let mut mapped_owned = Vec::new();
                let mut related_owned = Vec::new();
                for entry in entries {
                    bodies.extend(entry.bodies);
                    mapped_owned.extend(entry.mapped_owned);
                    related_owned.extend(entry.related_owned);
                }
                bodies.sort_unstable();
                bodies.dedup();
                mapped_owned.sort_unstable();
                mapped_owned.dedup();
                related_owned.sort_unstable();
                related_owned.dedup();
                reached.sort_unstable();
                reached.dedup();
                reached.retain(|&id| !sets[id].is_empty());
                if bodies.is_empty() && mapped_owned.is_empty() && related_owned.is_empty() {
                    if let &[only] = reached.as_slice() {
                        return Ok(only);
                    }
                }
                if !reached.is_empty() {
                    ctx.charge_entities(u64_from_index(reached.len()), UNOWNED_OPERATION)?;
                }
                let index = sets.len();
                sets.push(UnownedSummary {
                    bodies: bodies.into(),
                    mapped_owned: mapped_owned.into(),
                    related_owned: related_owned.into(),
                    children: reached.into(),
                });
                Ok(index)
            },
        )
    }

    fn descendants(
        &mut self,
        definition: u64,
        ctx: &DecodeContext<'_>,
    ) -> Result<Rc<BTreeSet<u64>>, CodecError> {
        if let Some(cached) = self.descendants.get(&definition) {
            return Ok(Rc::clone(cached));
        }
        let mut reachable = BTreeSet::new();
        let mut pending = vec![definition];
        while let Some(parent) = pending.pop() {
            if reachable.insert(parent) {
                let children = self.children.get(&parent);
                let charge = children
                    .map_or(0_usize, BTreeSet::len)
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("definition child count overflow"))?;
                ctx.charge_entities(
                    u64_from_index(charge),
                    "STEP definitions below a definition",
                )?;
                pending.extend(children.into_iter().flatten());
            }
        }
        reachable.remove(&definition);
        let reachable = Rc::new(reachable);
        self.descendants.insert(definition, Rc::clone(&reachable));
        Ok(reachable)
    }
}
