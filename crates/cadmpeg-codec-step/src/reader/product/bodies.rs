// SPDX-License-Identifier: Apache-2.0
//! Direct product ownership across representation and assembly boundaries.

use super::super::topology::{representation_bodies, RepresentationLink, TopologyData};
use super::super::{named_parameter, ValueExt};
use crate::parse::Exchange;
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

    /// The bodies that `representation` gives to `definition`.
    pub(super) fn bodies(&self, definition: u64, representation: u64) -> BTreeSet<BodyId> {
        let mut descendants = None;
        let follows = |link| match link {
            // A mapped child with an assembly usage is placed by that occurrence.
            RepresentationLink::Mapped(mapped) => {
                let descendants = descendants.get_or_insert_with(|| self.descendants(definition));
                !self
                    .owners
                    .get(&mapped)
                    .is_some_and(|owners| !owners.is_disjoint(descendants))
            }
            // Links within one definition may lead from a placement-only shape
            // to a geometric representation. A different definition owns its own bodies.
            RepresentationLink::Related(related) => self
                .owners
                .get(&related)
                .is_none_or(|owners| owners.contains(&definition)),
        };
        representation_bodies(representation, self.exchange, self.topology, follows).bodies
    }

    /// The definitions that assembly usages place under `definition`.
    fn descendants(&self, definition: u64) -> BTreeSet<u64> {
        let mut reachable = BTreeSet::new();
        let mut pending = vec![definition];
        while let Some(parent) = pending.pop() {
            if reachable.insert(parent) {
                pending.extend(self.children.get(&parent).into_iter().flatten());
            }
        }
        reachable.remove(&definition);
        reachable
    }
}
