// SPDX-License-Identifier: Apache-2.0
//! Direct product ownership across representation and assembly boundaries.

use super::super::topology::representation_bodies::{visit_representation, RepresentationLink};
use super::super::topology::TopologyData;
use super::Usage;
use crate::parse::Exchange;
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::BodyId;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

#[derive(Default)]
struct UnownedSummary {
    bodies: Rc<[BodyId]>,
    mapped_owned: Rc<[u64]>,
    related_owned: Rc<[u64]>,
}

pub(super) struct RepresentationOwnership<'a> {
    exchange: &'a Exchange,
    topology: &'a TopologyData,
    owners: BTreeMap<u64, BTreeSet<u64>>,
    children: BTreeMap<u64, BTreeSet<u64>>,
    descendants: BTreeMap<u64, Rc<BTreeSet<u64>>>,
    unowned_index: BTreeMap<u64, usize>,
    unowned_sets: Vec<UnownedSummary>,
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
            unowned_index: BTreeMap::new(),
            unowned_sets: Vec::new(),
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
        let mut pending: Vec<u64> = representations.iter().copied().collect();
        while let Some(current) = pending.pop() {
            if !visited.insert(current) {
                continue;
            }
            if !self.owners.contains_key(&current) {
                let id = self.unowned_summary(current, ctx)?;
                if !visited_unowned.insert(id) {
                    continue;
                }
                let summary_bodies = Rc::clone(&self.unowned_sets[id].bodies);
                let mapped_owned = Rc::clone(&self.unowned_sets[id].mapped_owned);
                let related_owned = Rc::clone(&self.unowned_sets[id].related_owned);
                bodies.extend(summary_bodies.iter().cloned());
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
        let Some(owners) = self.owners.get(&next).cloned() else {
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
        if let Some(&id) = self.unowned_index.get(&root) {
            return Ok(id);
        }
        let mut frames: Vec<(usize, usize, usize, usize, usize, usize)> = Vec::new();
        let (mut reps, mut places) = (Vec::new(), BTreeMap::new());
        let (mut bodies, mut mapped, mut related) = (Vec::new(), Vec::new(), Vec::new());
        let mut merged: Vec<usize> = Vec::new();
        let mut links: Vec<u64> = vec![root];
        let mut last_id = 0;
        loop {
            if let Some(frame) = frames.last().copied() {
                if links.len() == frame.4 {
                    let (mut own_bodies, mut own_mapped, mut own_related, mut own_merged) = (
                        bodies.split_off(frame.1),
                        mapped.split_off(frame.2),
                        related.split_off(frame.3),
                        merged.split_off(frame.5),
                    );
                    own_merged.sort_unstable();
                    own_merged.dedup();
                    for child in own_merged {
                        let summary: &UnownedSummary = &self.unowned_sets[child];
                        own_bodies.extend(summary.bodies.iter().cloned());
                        own_mapped.extend_from_slice(&summary.mapped_owned);
                        own_related.extend_from_slice(&summary.related_owned);
                    }
                    own_bodies.sort_unstable();
                    own_bodies.dedup();
                    own_mapped.sort_unstable();
                    own_mapped.dedup();
                    own_related.sort_unstable();
                    own_related.dedup();
                    last_id = self.unowned_sets.len();
                    self.unowned_sets.push(UnownedSummary {
                        bodies: own_bodies.into(),
                        mapped_owned: own_mapped.into(),
                        related_owned: own_related.into(),
                    });
                    for rep in reps.drain(frame.0..) {
                        self.unowned_index.insert(rep, last_id);
                    }
                    frames.pop();
                    merged.push(last_id);
                    if frames.is_empty() {
                        return Ok(last_id);
                    }
                    continue;
                }
            }
            let Some(next) = links.pop() else {
                return Ok(last_id);
            };
            if let Some(&id) = self.unowned_index.get(&next) {
                merged.push(id);
            } else if let Some(&place) = places.get(&next) {
                while frames.last().is_some_and(|last| last.0 > place) {
                    frames.pop();
                }
            } else {
                frames.push((
                    reps.len(),
                    bodies.len(),
                    mapped.len(),
                    related.len(),
                    links.len(),
                    merged.len(),
                ));
                places.insert(next, reps.len());
                reps.push(next);
                visit_representation(
                    next,
                    self.exchange,
                    self.topology,
                    ctx,
                    |body| bodies.push(body.clone()),
                    |link| {
                        let (is_mapped, target) = match link {
                            RepresentationLink::Mapped(target) => (true, target),
                            RepresentationLink::Related(target) => (false, target),
                        };
                        if self.owners.contains_key(&target) {
                            if is_mapped {
                                mapped.push(target);
                            } else {
                                related.push(target);
                            }
                        } else {
                            links.push(target);
                        }
                        Ok(())
                    },
                )?;
            }
            if frames.is_empty() && links.is_empty() {
                return Ok(last_id);
            }
        }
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
                ctx.charge_entities(
                    u64_from_index(1 + children.map_or(0, BTreeSet::len)),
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
