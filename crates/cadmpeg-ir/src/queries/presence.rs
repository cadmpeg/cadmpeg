// SPDX-License-Identifier: Apache-2.0
//! Which instances stand in the current product (CADIR v11 §8.1, Activation).

use std::collections::BTreeSet;

use crate::design::selection::{PathStep, StepRef};
use crate::document::CadIr;
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::products::{decisive_path, InstanceState, Occurrence};

/// Why an instance is out of the current product.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Absence {
    /// The rollback excludes the feature that creates the occurrence.
    RolledBack,
    /// The source holds the instance out of the product.
    Suppressed,
    /// The source deactivates the definition that the occurrence places.
    Inactive,
}

impl Absence {
    /// The reason, in a loss message that names the occurrence.
    #[must_use]
    pub const fn stated(self) -> &'static str {
        match self {
            Self::RolledBack => "it is placed after the rollback",
            Self::Suppressed => "it is suppressed",
            Self::Inactive => "its definition is inactive",
        }
    }
}

/// What a document holds and its current product does not show.
#[derive(Debug, cadmpeg_derive::New)]
pub struct AbsentParts<'ir> {
    /// The definitions with no instance in the product.
    pub definitions: BTreeSet<&'ir ProductDefinitionId>,
    /// The occurrences with no instance in the product. Each occurrence that
    /// places an absent definition, or that one holds, is one of them.
    pub occurrences: BTreeSet<&'ir OccurrenceId>,
    /// The bodies that only these definitions and occurrences show. A body
    /// that no definition names is not one of them.
    pub bodies: BTreeSet<&'ir BodyId>,
}

/// The rolled back occurrences and the inactive definitions of a document,
/// read once for a walk over its instances.
#[derive(Debug)]
pub struct Presence<'ir> {
    ir: &'ir CadIr,
    rolled_back: BTreeSet<&'ir OccurrenceId>,
    inactive: BTreeSet<&'ir ProductDefinitionId>,
}

impl<'ir> Presence<'ir> {
    /// Reads the document state. The root definition is the product itself,
    /// so an occurrence of it is not inactive.
    #[must_use]
    pub fn new(ir: &'ir CadIr) -> Self {
        Self {
            ir,
            rolled_back: ir.rolled_back_occurrences(),
            inactive: ir
                .model
                .product_definitions
                .iter()
                .filter(|definition| definition.active == Some(false) && !definition.is_root())
                .map(|definition| &definition.id)
                .collect(),
        }
    }

    /// Why the last instance of `path`, which lists its occurrences outermost
    /// first, is out of the product; `None` where it stands in it. An instance
    /// below an absent one is out of the product too, and is not tested here.
    #[must_use]
    pub fn absence(&self, path: &[&Occurrence]) -> Option<Absence> {
        let occurrence = path.last()?;
        self.absence_of(
            &occurrence.id,
            &occurrence.prototype,
            InstanceState::of(path).suppressed,
        )
    }

    /// Why an instance of the occurrence `id` that places `prototype` and
    /// whose resolved suppression is `suppressed` is out of the product.
    #[must_use]
    pub fn absence_of(
        &self,
        id: &OccurrenceId,
        prototype: &ProductDefinitionId,
        suppressed: Option<bool>,
    ) -> Option<Absence> {
        if self.rolled_back.contains(id) {
            Some(Absence::RolledBack)
        } else if suppressed == Some(true) {
            Some(Absence::Suppressed)
        } else if self.inactive.contains(prototype) {
            Some(Absence::Inactive)
        } else {
            None
        }
    }

    /// The definitions, occurrences and bodies that no instance of the current
    /// product shows. A definition that no occurrence places, or that only a
    /// cycle of definitions places, stands for itself.
    #[must_use]
    pub fn absent_parts(&self) -> AbsentParts<'ir> {
        let model = &self.ir.model;
        let definitions = crate::queries::design::first_by(
            &model.product_definitions,
            |definition| &definition.id,
            |_, definition| definition,
        );
        let occurrences = crate::queries::design::first_by(
            &model.occurrences,
            |occurrence| &occurrence.id,
            |_, occurrence| occurrence,
        );
        let children = |id: &ProductDefinitionId| {
            definitions
                .get(id)
                .into_iter()
                .flat_map(|definition| &definition.occurrences)
                .filter_map(|id| occurrences.get(id).copied())
        };
        let placed: BTreeSet<_> = model
            .occurrences
            .iter()
            .map(|occurrence| &occurrence.prototype)
            .collect();
        let tops = model
            .product_definitions
            .iter()
            .filter(|definition| definition.is_root() || !placed.contains(&definition.id))
            .map(|definition| &definition.id);
        let below_tops = cadmpeg_core::graph::reached(tops.clone(), |id| {
            children(id).map(|occurrence| &occurrence.prototype)
        });
        let in_cycles = definitions
            .keys()
            .copied()
            .filter(|id| !below_tops.contains(id));
        let mut present: BTreeSet<_> = tops.chain(in_cycles).collect();
        let mut present_occurrences = BTreeSet::new();
        let mut walked = BTreeSet::new();
        let mut pending: Vec<Vec<&Occurrence>> = present
            .iter()
            .flat_map(|id| children(id))
            .map(|occurrence| vec![occurrence])
            .collect();
        while let Some(path) = pending.pop() {
            let path = decisive_path(&path);
            let Some(last) = path.last() else {
                continue;
            };
            if self.absence(path).is_some()
                || !walked.insert(path.iter().map(|step| &step.id).collect::<Vec<_>>())
            {
                continue;
            }
            present_occurrences.insert(&last.id);
            present.insert(&last.prototype);
            pending.extend(children(&last.prototype).map(|child| {
                let mut below = path.to_vec();
                below.push(child);
                below
            }));
        }
        let absent_occurrences: BTreeSet<_> = occurrences
            .into_keys()
            .filter(|id| !present_occurrences.contains(id))
            .collect();
        let shows = |step: &PathStep| match &step.occurrence {
            StepRef::Occurrence(id) => !absent_occurrences.contains(id),
            StepRef::Native(_) => true,
        };
        let mut shown = BTreeSet::new();
        let mut held_out = BTreeSet::new();
        for definition in &model.product_definitions {
            let stands = present.contains(&definition.id);
            let bodies = if stands { &mut shown } else { &mut held_out };
            bodies.extend(&definition.bodies);
            for instance in &definition.instance_bodies {
                let stands = stands && instance.occurrence.0.iter().all(shows);
                let bodies = if stands { &mut shown } else { &mut held_out };
                bodies.extend(&instance.bodies);
            }
        }
        AbsentParts {
            definitions: definitions
                .into_keys()
                .filter(|id| !present.contains(id))
                .collect(),
            occurrences: absent_occurrences,
            bodies: held_out.difference(&shown).copied().collect(),
            ..AbsentParts::new()
        }
    }
}

#[cfg(test)]
mod tests;
