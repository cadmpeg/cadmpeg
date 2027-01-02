// SPDX-License-Identifier: Apache-2.0
//! The component-mirror items of a design (f3d.md §3.1, "Component mirror.").
//! An item and the `DerivedInstance` steps that it owns are one operation at
//! the timeline position of the item, also where a derived base scope of the
//! item has that position. Where another scope takes it, the operation is that
//! of the first step that mirrors a component.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition};

use super::joint::Places;
use super::records::Records;
use super::timeline::item_feature_id;
use super::{owning_definition, root_definition, scope_definition};
use crate::design::features::Feature as Stored;
use crate::tree::operand_keys::OperandKeys;
use cadmpeg_f3d_native::ids::{document_prefix, native_stream};
use cadmpeg_f3d_native::records::configuration::table::ConfiguredValue;
use cadmpeg_f3d_native::records::feature::assembly_features::{
    DesignComponentMirrorStep, DesignDerivedInstanceConstruction, DesignPlacedOccurrences,
};
use cadmpeg_f3d_native::records::feature::derived_base::{is_derived_base, named_owner};
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopeTailFlags};
use cadmpeg_f3d_native::records::recipes::DesignComponentNamingSpace;

/// A component-mirror item that is one operation with its steps.
#[derive(Clone)]
pub(super) struct Item<'a> {
    stream: &'a str,
    record: u64,
    /// The steps in timeline order.
    steps: Vec<&'a DesignParameterScope>,
    /// The steps that place the mirror image of a seed. There is one or more.
    mirrors: Vec<&'a DesignParameterScope>,
    /// The record of the derived base scope whose timeline position the item
    /// takes.
    displaced: Option<u64>,
}

impl<'a> Item<'a> {
    /// The item `record` with the steps `steps`, where the steps and the item
    /// have one state and each step is read.
    fn of(
        (stream, record): (&'a str, u64),
        tail: Option<&DesignScopeTailFlags>,
        steps: Vec<&'a DesignParameterScope>,
    ) -> Option<Self> {
        let first = steps.first()?;
        let one_state = steps.iter().all(|step| {
            step.stored_suppression() == first.stored_suppression()
                && rolled_back(step) == rolled_back(first)
                && step.history_state_id().is_none()
                && step.linked_scopes.is_empty()
        });
        let agrees = tail.is_none_or(|tail| {
            first
                .stored_suppression()
                .is_none_or(|stored| stored == tail.suppressed())
                && rolled_back(first).is_none_or(|stored| stored == tail.rolled_back)
        });
        let mirrors = steps
            .iter()
            .copied()
            .filter(|step| is_mirror(step))
            .collect::<Vec<_>>();
        let read = steps
            .iter()
            .all(|step| is_mirror(step) || is_unplaced(step) || is_nested(step, &mirrors));
        (one_state && agrees && read && !mirrors.is_empty()).then_some(Self {
            stream,
            record,
            steps,
            mirrors,
            displaced: None,
        })
    }

    pub(super) fn record(&self) -> u64 {
        self.record
    }

    pub(super) fn feature(&self) -> FeatureId {
        item_feature_id(self.stream, self.record)
    }

    /// The record whose scope tail stores the state after the item. The item
    /// has no scope tail of its own.
    pub(super) fn state_record(&self) -> u64 {
        self.displaced.unwrap_or(self.record)
    }

    /// The first step that places a mirror image.
    pub(super) fn scope(&self) -> Option<&'a DesignParameterScope> {
        self.mirrors.first().copied()
    }

    pub(super) fn mirrors(&self) -> &[&'a DesignParameterScope] {
        &self.mirrors
    }

    /// The one component that owns the steps that place a mirror image.
    pub(super) fn owner(
        &self,
        definitions: &[ProductDefinition],
        naming_spaces: &[DesignComponentNamingSpace],
    ) -> Option<ProductDefinitionId> {
        let mut found = self
            .mirrors
            .iter()
            .map(|step| owning_definition(definitions, naming_spaces, step));
        let owner = found.next()??;
        found
            .all(|other| other.as_ref() == Some(&owner))
            .then_some(owner)
    }

    /// Whether each seed has a path from the component of the item and from its
    /// document.
    fn reaches_seeds(
        &self,
        records: &Records,
        definitions: &[ProductDefinition],
        places: &Places<'_>,
    ) -> bool {
        let document = scope_definition(definitions, document_prefix(self.stream))
            .unwrap_or_else(|| root_definition(definitions));
        let owner = self
            .owner(definitions, &records.design_component_naming_spaces)
            .unwrap_or_else(|| document.clone());
        self.mirrors
            .iter()
            .filter_map(|step| step.placed_occurrences.as_ref()?.mirror_seed.as_ref())
            .all(|seed| {
                [&owner, &document]
                    .into_iter()
                    .all(|from| places.path(seed, from).is_some())
            })
    }

    /// The occurrences that the steps place, in timeline order.
    pub(super) fn placed(&self) -> DesignPlacedOccurrences {
        let mut all = DesignPlacedOccurrences::default();
        for placed in self
            .steps
            .iter()
            .filter_map(|step| step.placed_occurrences.as_ref())
        {
            all.occurrences.extend(placed.occurrences.iter().cloned());
            all.unjoined.extend(&placed.unjoined);
        }
        all
    }
}

/// The occurrences of a design, by the definitions that hold and place them.
struct Tree<'m> {
    prototypes: HashMap<&'m OccurrenceId, &'m ProductDefinitionId>,
    held: HashMap<&'m ProductDefinitionId, &'m [OccurrenceId]>,
}

impl<'m> Tree<'m> {
    fn new(definitions: &'m [ProductDefinition], occurrences: &'m [Occurrence]) -> Self {
        Self {
            prototypes: occurrences
                .iter()
                .map(|occurrence| (&occurrence.id, &occurrence.prototype))
                .collect(),
            held: definitions
                .iter()
                .map(|definition| (&definition.id, definition.occurrences.as_slice()))
                .collect(),
        }
    }

    /// Whether the definitions of the results of `item` hold each other
    /// occurrence that its steps place, directly or through others.
    fn holds(&self, item: &Item<'_>) -> bool {
        let results = item
            .mirrors
            .iter()
            .filter_map(|step| step.placed_occurrences.as_ref())
            .flat_map(|placed| &placed.occurrences)
            .collect::<Vec<_>>();
        let mut inside = HashSet::new();
        let mut pending = results.clone();
        while let Some(occurrence) = pending.pop() {
            let held = self
                .prototypes
                .get(occurrence)
                .and_then(|prototype| self.held.get(prototype))
                .copied()
                .unwrap_or_default();
            pending.extend(held.iter().filter(|held| inside.insert(*held)));
        }
        item.steps
            .iter()
            .filter_map(|step| step.placed_occurrences.as_ref())
            .flat_map(|placed| &placed.occurrences)
            .all(|placed| results.contains(&placed) || inside.contains(placed))
    }
}

fn rolled_back(scope: &DesignParameterScope) -> Option<bool> {
    scope.tail_flags.map(|flags| flags.rolled_back)
}

fn mirror_step(scope: &DesignParameterScope) -> Option<&DesignComponentMirrorStep> {
    scope
        .derived_instance_construction()?
        .component_mirror
        .as_ref()
}

fn is_mirror(step: &DesignParameterScope) -> bool {
    step.placed_occurrences.as_ref().is_some_and(|placed| {
        placed.mirror_seed.is_some() && placed.complete() && placed.occurrences.len() == 1
    })
}

fn is_unplaced(step: &DesignParameterScope) -> bool {
    step.derived_instance_construction()
        .is_some_and(DesignDerivedInstanceConstruction::places_no_source)
}

/// Whether `step` copies a component that the seed of one of `mirrors`
/// contains.
fn is_nested(step: &DesignParameterScope, mirrors: &[&DesignParameterScope]) -> bool {
    let Some(step) = mirror_step(step) else {
        return false;
    };
    mirrors
        .iter()
        .filter_map(|mirror| mirror_step(mirror))
        .any(|mirror| {
            !mirror.seed_path.is_empty()
                && mirror.seed_path.len() < step.seed_path.len()
                && step.seed_path.starts_with(&mirror.seed_path)
        })
}

/// The component-mirror items of a design that are one operation each. An item
/// is none of them where a step is not read, does not follow the item in the
/// timeline, or has a state of its own, where a configuration cell names a
/// step, where a seed has no path, or where the results do not hold each nested
/// copy.
#[derive(Clone, Default)]
pub(super) struct Items<'a> {
    mirrored: Vec<Item<'a>>,
    by_record: HashMap<(&'a str, u64), usize>,
    /// The item of each step.
    by_step: HashMap<(&'a str, u64), usize>,
}

impl<'a> Items<'a> {
    pub(super) fn new(
        records: &'a Records,
        definitions: &[ProductDefinition],
        occurrences: &[Occurrence],
    ) -> Self {
        let mut held = HashMap::<(&str, u64), Vec<&DesignParameterScope>>::new();
        for scope in &records.design_parameter_scopes {
            if mirror_step(scope).is_none() {
                continue;
            }
            if let (Some(stream), Some(stored)) = (
                native_stream(&scope.id),
                scope.derived_instance_construction(),
            ) {
                held.entry((stream, stored.reference.target))
                    .or_default()
                    .push(scope);
            }
        }
        let mut out = Self::default();
        if held.is_empty() {
            return out;
        }
        let configured = configured(records);
        let tree = Tree::new(definitions, occurrences);
        let places = Places::new(definitions, occurrences, &OperandKeys::new(&[], &[], &[]));
        for timeline in &records.design_feature_timelines {
            let Some(stream) = native_stream(timeline.id()) else {
                continue;
            };
            let items = timeline.frame().items();
            for (at, item) in items.iter().enumerate() {
                let key = (stream, item.value);
                let Some(held) = held.get(&key) else {
                    continue;
                };
                let steps = items
                    .iter()
                    .skip(at)
                    .skip(1)
                    .map_while(|next| {
                        held.iter()
                            .copied()
                            .find(|step| u64::from(step.record_index) == next.value)
                    })
                    .collect::<Vec<_>>();
                if steps.len() != held.len()
                    || steps.iter().any(|step| {
                        configured
                            .contains(&(document_prefix(stream).to_owned(), step.record_index))
                    })
                {
                    continue;
                }
                let Some(item) =
                    Item::of(key, timeline.item_tail(item.value), steps).filter(|item| {
                        tree.holds(item) && item.reaches_seeds(records, definitions, &places)
                    })
                else {
                    continue;
                };
                let index = out.mirrored.len();
                out.by_record.insert(key, index);
                out.by_step.extend(
                    item.steps
                        .iter()
                        .map(|step| ((stream, u64::from(step.record_index)), index)),
                );
                out.mirrored.push(item);
            }
        }
        out
    }

    /// Removes from `stored` each derived base feature that has the timeline
    /// position of an item, so that the item has it. `listed` holds the records
    /// of the timeline items.
    pub(super) fn take_positions(
        &mut self,
        stored: &mut Vec<Stored<'_>>,
        listed: &HashSet<(&str, u64)>,
    ) {
        stored.retain(|feature| {
            let scope = feature.scope;
            let record = u64::from(scope.record_index);
            let item = native_stream(&scope.id)
                .filter(|stream| is_derived_base(scope) && !listed.contains(&(*stream, record)))
                .zip(named_owner(scope))
                .and_then(|(stream, owner)| {
                    let at = self
                        .by_record
                        .get(&(stream, u64::from(owner.record_index())))?;
                    self.mirrored.get_mut(*at)
                });
            let Some(item) = item else {
                return true;
            };
            item.displaced = Some(record);
            false
        });
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = &Item<'a>> {
        self.mirrored.iter()
    }

    /// The item at the record `record` of `stream`.
    pub(super) fn item(&self, stream: &str, record: u64) -> Option<&Item<'a>> {
        self.mirrored.get(*self.by_record.get(&(stream, record))?)
    }

    /// The item that owns the step at the record `record` of `stream`.
    pub(super) fn of_record(&self, stream: &str, record: u64) -> Option<&Item<'a>> {
        self.mirrored.get(*self.by_step.get(&(stream, record))?)
    }

    /// The item that owns the step `scope`.
    pub(super) fn of_step(&self, scope: &DesignParameterScope) -> Option<&Item<'a>> {
        self.of_record(native_stream(&scope.id)?, u64::from(scope.record_index))
    }
}

/// The scope records that the configuration cells of each document name.
fn configured(records: &Records) -> BTreeSet<(String, u32)> {
    records
        .design_configurations
        .iter()
        .flat_map(|document| {
            let prefix = document_prefix(&document.id()).to_owned();
            document
                .tables()
                .iter()
                .flat_map(|table| &table.rows)
                .flat_map(|row| &row.cells)
                .filter_map(|cell| match cell.value {
                    ConfiguredValue::Feature { record_index, .. } => Some(record_index),
                    _ => None,
                })
                .map(|record| (prefix.clone(), record))
                .collect::<Vec<_>>()
        })
        .collect()
}

#[cfg(test)]
mod tests;
