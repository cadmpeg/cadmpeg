// SPDX-License-Identifier: Apache-2.0
//! The bodies that a representation stands for: those of its items, and those
//! of each representation that its mapped items and its shape representation
//! relationships lead to.

use std::collections::BTreeMap;
use std::rc::Rc;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::BodyId;

use super::super::ValueExt;
use super::{mapped_representation, representation_item_values, TopologyData};
use crate::parse::Exchange;

const OPERATION: &str = "STEP bodies of a representation";

#[derive(Clone, Copy)]
pub(in crate::reader) enum RepresentationLink {
    Mapped(u64),
    Related(u64),
}

pub(in crate::reader) fn visit_representation(
    representation: u64,
    exchange: &Exchange,
    topology: &TopologyData,
    ctx: &DecodeContext<'_>,
    mut take: impl FnMut(&BodyId),
    mut follow: impl FnMut(RepresentationLink) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    ctx.charge_entities(1, OPERATION)?;
    let mut take_root = |root: u64| -> Result<bool, CodecError> {
        let Some(bodies) = topology.body_by_root.get(&root) else {
            return Ok(false);
        };
        ctx.charge_entities(u64_from_index(bodies.len()), OPERATION)?;
        bodies.iter().for_each(&mut take);
        Ok(true)
    };
    take_root(representation)?;
    let items = exchange
        .records()
        .get(representation)
        .and_then(representation_item_values)
        .unwrap_or_default();
    for item in items.iter().filter_map(ValueExt::reference) {
        if take_root(item)? {
            continue;
        }
        let mapped = exchange
            .records()
            .get(item)
            .and_then(|record| mapped_representation(record, exchange));
        if let Some(mapped) = mapped {
            follow(RepresentationLink::Mapped(mapped))?;
        }
    }
    let related = topology
        .shape_representation_relationships
        .get(&representation);
    for &related in related.into_iter().flatten() {
        follow(RepresentationLink::Related(related))?;
    }
    Ok(())
}

#[derive(Default)]
pub(in crate::reader) struct SccCondenser<T> {
    finished: BTreeMap<u64, usize>,
    sets: Vec<T>,
}

impl<T> SccCondenser<T> {
    pub(in crate::reader) fn get(&self, id: u64) -> Option<usize> {
        self.finished.get(&id).copied()
    }

    pub(in crate::reader) fn summary(&self, index: usize) -> &T {
        &self.sets[index]
    }

    pub(in crate::reader) fn resolve<E>(
        &mut self,
        root: u64,
        mut open: impl FnMut(u64, &mut Vec<u64>) -> Result<E, CodecError>,
        mut join: impl FnMut(Vec<E>, Vec<usize>, &mut Vec<T>) -> Result<usize, CodecError>,
    ) -> Result<usize, CodecError> {
        if let Some(&set) = self.finished.get(&root) {
            return Ok(set);
        }
        let mut walk = Walk::<E>::new();
        walk.open(root, &mut open)?;
        let mut set = 0;
        while let Some(group) = walk.groups.last().copied() {
            if walk.links.len() > group.links {
                let Some(next) = walk.links.pop() else {
                    continue;
                };
                if let Some(&existing) = self.finished.get(&next) {
                    walk.sets.push(existing);
                } else if let Some(&place) = walk.places.get(&next) {
                    while walk
                        .groups
                        .last()
                        .is_some_and(|last| last.representations > place)
                    {
                        walk.groups.pop();
                    }
                } else {
                    walk.open(next, &mut open)?;
                }
                continue;
            }
            let entries = walk.entries.split_off(group.entries);
            let reached = walk.sets.split_off(group.sets);
            set = join(entries, reached, &mut self.sets)?;
            for representation in walk.representations.drain(group.representations..) {
                self.finished.insert(representation, set);
            }
            walk.groups.pop();
            walk.sets.push(set);
        }
        Ok(set)
    }
}

struct Walk<E> {
    groups: Vec<GroupStart>,
    representations: Vec<u64>,
    places: BTreeMap<u64, usize>,
    entries: Vec<E>,
    sets: Vec<usize>,
    links: Vec<u64>,
}

impl<E> Walk<E> {
    fn new() -> Self {
        Self {
            groups: Vec::new(),
            representations: Vec::new(),
            places: BTreeMap::new(),
            entries: Vec::new(),
            sets: Vec::new(),
            links: Vec::new(),
        }
    }

    fn open(
        &mut self,
        representation: u64,
        open: &mut impl FnMut(u64, &mut Vec<u64>) -> Result<E, CodecError>,
    ) -> Result<(), CodecError> {
        self.groups.push(GroupStart {
            representations: self.representations.len(),
            entries: self.entries.len(),
            sets: self.sets.len(),
            links: self.links.len(),
        });
        self.places
            .insert(representation, self.representations.len());
        self.representations.push(representation);
        let entry = open(representation, &mut self.links)?;
        self.entries.push(entry);
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct GroupStart {
    representations: usize,
    entries: usize,
    sets: usize,
    links: usize,
}

#[derive(Default)]
pub(in crate::reader) struct RepresentationBodies {
    condenser: SccCondenser<Rc<[BodyId]>>,
}

impl RepresentationBodies {
    pub(in crate::reader) fn of(
        &mut self,
        representation: u64,
        exchange: &Exchange,
        topology: &TopologyData,
        ctx: &DecodeContext<'_>,
    ) -> Result<Rc<[BodyId]>, CodecError> {
        let set = self.condenser.resolve(
            representation,
            |rep, links| {
                let mut bodies = Vec::new();
                visit_representation(
                    rep,
                    exchange,
                    topology,
                    ctx,
                    |body| bodies.push(body.clone()),
                    |link| {
                        let (RepresentationLink::Mapped(next) | RepresentationLink::Related(next)) =
                            link;
                        links.push(next);
                        Ok(())
                    },
                )?;
                Ok(bodies)
            },
            |entry_groups, mut reached, sets| {
                let mut bodies: Vec<BodyId> = entry_groups.into_iter().flatten().collect();
                reached.sort_unstable();
                reached.dedup();
                reached.retain(|set| !sets[*set].is_empty());
                if let ([], &[only]) = (bodies.as_slice(), reached.as_slice()) {
                    return Ok(only);
                }
                for set in reached {
                    let set = &sets[set];
                    ctx.charge_entities(u64_from_index(set.len()), OPERATION)?;
                    bodies.extend_from_slice(set);
                }
                bodies.sort_unstable();
                bodies.dedup();
                sets.push(bodies.into());
                Ok(sets.len() - 1)
            },
        )?;
        Ok(Rc::clone(self.condenser.summary(set)))
    }
}

#[cfg(test)]
mod tests;
