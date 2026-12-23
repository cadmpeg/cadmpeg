// SPDX-License-Identifier: Apache-2.0
//! The instances of an object graph and the way from a definition to each
//! (`docs/formats/catia.md` §3.7.6).

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;

use super::graph::{Graph, COMPONENTS};
use super::structure::{DocumentLink, Structure};
use crate::native::named_records::NamedRecord;
use crate::object_graph::persistent_identity;

/// One instance on the way from a definition to a component.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Step {
    /// An instance that the structure lists.
    Stored(u32),
    /// The entity identity of an instance in the document of the component
    /// before it.
    Linked(u32),
    /// The name of an instance in the document of the component before it.
    Named(NonBlankString),
}

/// Where the owners of an instance place it.
pub(super) enum Way {
    /// The definition of the structure that the instance is below, and the
    /// instances from the definition to it.
    From(u32, Vec<Step>),
    /// No definition of the structure is above the instance.
    Outside,
    /// An instance on the way has several owners or names no instance.
    Unread,
}

/// The record that lists each member. `None` marks a member that several
/// records list.
pub(super) struct Owners(HashMap<u32, Option<u32>>);

impl Owners {
    /// The record whose field `field` selects each member.
    pub(super) fn of(
        ctx: &DecodeContext<'_>,
        product: Graph<'_, '_>,
        field: &str,
    ) -> Result<Self, CodecError> {
        let mut owners = HashMap::new();
        for record in product.records() {
            let members = record.fields().members(field);
            ctx.charge_entities(
                u64_from_index(members.len()),
                "index CATIA product list members",
            )?;
            for member in members.into_iter().flatten() {
                owners
                    .entry(member)
                    .and_modify(|owner| *owner = None)
                    .or_insert(Some(record.entity.entity_id));
            }
        }
        Ok(Self(owners))
    }

    pub(super) fn of_member(&self, member: u32) -> Option<u32> {
        self.0.get(&member).copied().flatten()
    }
}

/// The instances of a product graph: those that the structure lists, and the
/// contextual instances that an instance lists for the instances inside its
/// component.
pub(super) struct Instances<'c, 'r, 'a> {
    pub(super) ctx: &'c DecodeContext<'c>,
    pub(super) product: Graph<'r, 'a>,
    /// The definition of each instance that the structure lists.
    placed: HashMap<u32, u32>,
    owners: Owners,
}

impl<'c, 'r, 'a> Instances<'c, 'r, 'a> {
    pub(super) fn new(
        ctx: &'c DecodeContext<'c>,
        product: Graph<'r, 'a>,
        structure: &Structure,
    ) -> Result<Self, CodecError> {
        let placed = structure
            .definitions
            .iter()
            .flat_map(|definition| {
                let instances = definition.instances.iter();
                instances.map(|instance| (instance.entity_id, definition.entity_id))
            })
            .collect();
        Ok(Self {
            ctx,
            product,
            placed,
            owners: Owners::of(ctx, product, COMPONENTS)?,
        })
    }

    /// The listed records that the structure does not place, in record order.
    pub(super) fn nested(&self) -> impl Iterator<Item = &'r NamedRecord<'a>> + '_ {
        self.product.records().iter().filter(|record| {
            let instance = record.entity.entity_id;
            !self.placed.contains_key(&instance) && self.owners.0.contains_key(&instance)
        })
    }

    /// The way from a definition to `instance`.
    pub(super) fn path(&self, instance: u32) -> Result<Way, CodecError> {
        let mut steps = Steps::new(self.ctx);
        steps.take(instance)?;
        let mut chain = Vec::new();
        let mut last = instance;
        let definition = loop {
            let owner = match self.owners.0.get(&last) {
                Some(Some(owner)) => *owner,
                Some(None) => return Ok(Way::Unread),
                None => return Ok(Way::Outside),
            };
            if self.placed.get(&last) == Some(&owner) {
                break owner;
            }
            if !steps.take(owner)? {
                return Ok(Way::Unread);
            }
            chain.push(last);
            last = owner;
        };
        let mut path = vec![Step::Stored(last)];
        while let Some(instance) = chain.pop() {
            let Some(step) = self.nested_step(instance)? else {
                return Ok(Way::Unread);
            };
            let own = |step: Option<&Step>| matches!(step, Some(Step::Stored(_)));
            if own(Some(&step)) && !own(path.last()) {
                return Ok(Way::Unread);
            }
            path.push(step);
        }
        Ok(Way::From(definition, path))
    }

    /// The instance that the contextual instance `entity_id` stands for.
    fn nested_step(&self, mut entity_id: u32) -> Result<Option<Step>, CodecError> {
        let mut steps = Steps::new(self.ctx);
        while steps.take(entity_id)? {
            let Some(record) = self.product.record(entity_id) else {
                return Ok(None);
            };
            match persistent_identity(&record.object.head) {
                None => return Ok(None),
                Some((Some(identity), _)) => {
                    return Ok(DocumentLink::from_identity(identity)
                        .map(|link| Step::Linked(link.entity_id)));
                }
                Some((None, stored)) if self.placed.contains_key(&stored) => {
                    return Ok(Some(Step::Stored(stored)));
                }
                Some((None, other)) => entity_id = other,
            }
        }
        Ok(None)
    }
}

/// The entities that one walk visits.
struct Steps<'c> {
    ctx: &'c DecodeContext<'c>,
    reached: HashSet<u32>,
}

impl<'c> Steps<'c> {
    fn new(ctx: &'c DecodeContext<'c>) -> Self {
        Self {
            ctx,
            reached: HashSet::new(),
        }
    }

    /// Whether the walk visits `entity_id` for the first time.
    fn take(&mut self, entity_id: u32) -> Result<bool, CodecError> {
        self.ctx.charge_entities(1, "walk CATIA component path")?;
        Ok(self.reached.insert(entity_id))
    }
}
