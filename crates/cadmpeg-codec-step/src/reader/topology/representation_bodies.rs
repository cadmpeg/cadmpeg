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

/// How a representation leads to another one.
#[derive(Clone, Copy)]
pub(in crate::reader) enum RepresentationLink {
    /// A mapped item places the representation.
    Mapped(u64),
    /// A shape representation relationship names it.
    Related(u64),
}

/// Gives `take` each body stored under `representation` or one of its items,
/// and `follow` each link to another representation. The visit and the bodies
/// are charged to `ctx`.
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

/// The bodies of each representation asked for, over every link.
///
/// Representations that reach each other stand for the same bodies. The walk
/// finds such a group as a whole and keeps its bodies for the groups that lead
/// to it, so it visits each representation once.
#[derive(Default)]
pub(in crate::reader) struct RepresentationBodies {
    /// Each representation of a finished group, with the place in `sets`.
    finished: BTreeMap<u64, usize>,
    sets: Vec<Rc<[BodyId]>>,
}

impl RepresentationBodies {
    pub(in crate::reader) fn of(
        &mut self,
        representation: u64,
        exchange: &Exchange,
        topology: &TopologyData,
        ctx: &DecodeContext<'_>,
    ) -> Result<Rc<[BodyId]>, CodecError> {
        let set = match self.finished.get(&representation) {
            Some(set) => *set,
            None => self.finish(representation, exchange, topology, ctx)?,
        };
        Ok(Rc::clone(&self.sets[set]))
    }

    /// Finishes the group of `root` and every group that it leads to. Returns
    /// the place of its bodies.
    fn finish(
        &mut self,
        root: u64,
        exchange: &Exchange,
        topology: &TopologyData,
        ctx: &DecodeContext<'_>,
    ) -> Result<usize, CodecError> {
        let mut walk = Walk::default();
        walk.open(root, exchange, topology, ctx)?;
        let mut set = 0;
        while let Some(group) = walk.groups.last().copied() {
            if walk.links.len() > group.links {
                let Some(next) = walk.links.pop() else {
                    continue;
                };
                if let Some(&set) = self.finished.get(&next) {
                    walk.sets.push(set);
                } else if let Some(&place) = walk.places.get(&next) {
                    // Each group leads to the one after it, and the last one
                    // leads back to `next`.
                    while walk
                        .groups
                        .last()
                        .is_some_and(|last| last.representations > place)
                    {
                        walk.groups.pop();
                    }
                } else {
                    walk.open(next, exchange, topology, ctx)?;
                }
                continue;
            }
            let bodies = walk.bodies.split_off(group.bodies);
            let reached = walk.sets.split_off(group.sets);
            set = self.join(bodies, reached, ctx)?;
            for representation in walk.representations.drain(group.representations..) {
                self.finished.insert(representation, set);
            }
            walk.groups.pop();
            walk.sets.push(set);
        }
        Ok(set)
    }

    /// The place of the set of `bodies` and the bodies of the sets `reached`.
    fn join(
        &mut self,
        mut bodies: Vec<BodyId>,
        mut reached: Vec<usize>,
        ctx: &DecodeContext<'_>,
    ) -> Result<usize, CodecError> {
        reached.sort_unstable();
        reached.dedup();
        reached.retain(|set| !self.sets[*set].is_empty());
        if let ([], &[only]) = (bodies.as_slice(), reached.as_slice()) {
            return Ok(only);
        }
        for set in reached {
            let set = &self.sets[set];
            ctx.charge_entities(u64_from_index(set.len()), OPERATION)?;
            bodies.extend_from_slice(set);
        }
        bodies.sort_unstable();
        bodies.dedup();
        self.sets.push(bodies.into());
        Ok(self.sets.len() - 1)
    }
}

/// The groups that a walk has not finished, in the order it came to them. Each
/// list holds the entries of one group after those of the group before it, so
/// the last two groups become one when the start of the last one is dropped.
#[derive(Default)]
struct Walk {
    groups: Vec<GroupStart>,
    representations: Vec<u64>,
    /// The place of each representation in `representations`.
    places: BTreeMap<u64, usize>,
    bodies: Vec<BodyId>,
    /// The finished sets that the groups lead to.
    sets: Vec<usize>,
    /// The representations that the groups lead to and the walk has not
    /// followed.
    links: Vec<u64>,
}

/// Where the entries of a group start in each list of a [`Walk`].
#[derive(Clone, Copy)]
struct GroupStart {
    representations: usize,
    bodies: usize,
    sets: usize,
    links: usize,
}

impl Walk {
    /// Starts a group with `representation`.
    fn open(
        &mut self,
        representation: u64,
        exchange: &Exchange,
        topology: &TopologyData,
        ctx: &DecodeContext<'_>,
    ) -> Result<(), CodecError> {
        self.groups.push(GroupStart {
            representations: self.representations.len(),
            bodies: self.bodies.len(),
            sets: self.sets.len(),
            links: self.links.len(),
        });
        self.places
            .insert(representation, self.representations.len());
        self.representations.push(representation);
        let (bodies, links) = (&mut self.bodies, &mut self.links);
        visit_representation(
            representation,
            exchange,
            topology,
            ctx,
            |body| bodies.push(body.clone()),
            |link| {
                let (RepresentationLink::Mapped(next) | RepresentationLink::Related(next)) = link;
                links.push(next);
                Ok(())
            },
        )
    }
}

#[cfg(test)]
mod tests;
