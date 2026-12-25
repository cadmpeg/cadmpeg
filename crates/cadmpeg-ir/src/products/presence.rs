// SPDX-License-Identifier: Apache-2.0
//! Which instances stand in the current product (CADIR v11 §8.1, Activation).

use std::collections::{BTreeMap, BTreeSet};

use super::{InstanceState, Occurrence};
use crate::document::CadIr;
use crate::ids::{OccurrenceId, ProductDefinitionId};

/// Why an instance is out of the current product.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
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

    /// The definitions that the document places only through occurrences that
    /// are out of the product by their own state, or below such an occurrence.
    #[must_use]
    pub fn absent_definitions(&self) -> BTreeSet<&'ir ProductDefinitionId> {
        let model = &self.ir.model;
        let definitions: BTreeMap<_, _> = model
            .product_definitions
            .iter()
            .map(|definition| (&definition.id, definition))
            .collect();
        let occurrences: BTreeMap<_, _> = model
            .occurrences
            .iter()
            .map(|occurrence| (&occurrence.id, occurrence))
            .collect();
        let placed: BTreeSet<_> = model
            .occurrences
            .iter()
            .map(|occurrence| &occurrence.prototype)
            .collect();
        let reached = |follows: &dyn Fn(&Occurrence) -> bool| {
            let roots = model
                .product_definitions
                .iter()
                .filter(|definition| definition.is_root() || !placed.contains(&definition.id))
                .map(|definition| &definition.id);
            cadmpeg_core::graph::reached(roots, |id| {
                definitions
                    .get(id)
                    .into_iter()
                    .flat_map(|definition| &definition.occurrences)
                    .filter_map(|id| occurrences.get(id).copied())
                    .filter(|occurrence| follows(occurrence))
                    .map(|occurrence| &occurrence.prototype)
            })
        };
        let present = reached(&|occurrence| self.absence(&[occurrence]).is_none());
        reached(&|_| true)
            .into_iter()
            .filter(|id| !present.contains(id))
            .collect()
    }
}
