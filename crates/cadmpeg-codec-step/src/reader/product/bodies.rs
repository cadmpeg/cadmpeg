// SPDX-License-Identifier: Apache-2.0
//! Direct product ownership across representation and assembly boundaries.

use super::super::topology::representation_bodies::{visit_representation, RepresentationLink};
use super::super::topology::TopologyData;
use super::super::{named_parameter, ValueExt};
use crate::parse::Exchange;
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::BodyId;
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct RepresentationOwnership<'a> {
    exchange: &'a Exchange,
    topology: &'a TopologyData,
    owners: BTreeMap<u64, BTreeSet<u64>>,
    children: BTreeMap<u64, BTreeSet<u64>>,
}

impl<'a> RepresentationOwnership<'a> {
    pub(super) fn build(
        exchange: &'a Exchange,
        topology: &'a TopologyData,
        shapes: &BTreeMap<u64, u64>,
        definitions: &BTreeMap<u64, u64>,
    ) -> RepresentationOwnership<'a> {
        let mut owners = BTreeMap::<u64, BTreeSet<u64>>::new();
        for (definition, representations) in super::definition_representations(exchange, shapes) {
            if !definitions.contains_key(&definition) {
                continue;
            }
            for representation in representations {
                owners.entry(representation).or_default().insert(definition);
            }
        }
        let mut children = BTreeMap::<u64, BTreeSet<u64>>::new();
        for (_, record) in exchange.entities("NEXT_ASSEMBLY_USAGE_OCCURRENCE") {
            let parent = named_parameter(record, "NEXT_ASSEMBLY_USAGE_OCCURRENCE", 3)
                .and_then(ValueExt::reference);
            let child = named_parameter(record, "NEXT_ASSEMBLY_USAGE_OCCURRENCE", 4)
                .and_then(ValueExt::reference);
            if let (Some(parent), Some(child)) = (parent, child) {
                children.entry(parent).or_default().insert(child);
            }
        }
        Self {
            exchange,
            topology,
            owners,
            children,
        }
    }

    /// The bodies that `representation` gives to `definition`. The links that
    /// lead there depend on `definition`, so each call walks them again and is
    /// charged for the walk.
    pub(super) fn bodies(
        &self,
        definition: u64,
        representation: u64,
        ctx: &DecodeContext<'_>,
    ) -> Result<BTreeSet<BodyId>, CodecError> {
        let mut descendants = None;
        let mut bodies = BTreeSet::new();
        let mut visited = BTreeSet::new();
        let mut pending = vec![representation];
        while let Some(current) = pending.pop() {
            if !visited.insert(current) {
                continue;
            }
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
                    let (next, follows) = match link {
                        // A mapped child with an assembly usage is placed by that occurrence.
                        RepresentationLink::Mapped(next) => {
                            let follows = match self.owners.get(&next) {
                                None => true,
                                Some(owners) => {
                                    let below = match descendants.take() {
                                        Some(below) => below,
                                        None => self.descendants(definition, ctx)?,
                                    };
                                    owners.is_disjoint(descendants.insert(below))
                                }
                            };
                            (next, follows)
                        }
                        // Links within one definition may lead from a placement-only shape
                        // to a geometric representation. A different definition owns its own bodies.
                        RepresentationLink::Related(next) => (
                            next,
                            self.owners
                                .get(&next)
                                .is_none_or(|owners| owners.contains(&definition)),
                        ),
                    };
                    if follows {
                        pending.push(next);
                    }
                    Ok(())
                },
            )?;
        }
        Ok(bodies)
    }

    /// The definitions that assembly usages place under `definition`.
    fn descendants(
        &self,
        definition: u64,
        ctx: &DecodeContext<'_>,
    ) -> Result<BTreeSet<u64>, CodecError> {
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
        Ok(reachable)
    }
}
