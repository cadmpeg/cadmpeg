// SPDX-License-Identifier: Apache-2.0
//! The product structure read upward: from an occurrence to the definition
//! that owns it, and to the occurrences that place that definition.

use std::collections::HashMap;

use super::{Occurrence, ProductDefinition};
use crate::ids::{OccurrenceId, ProductDefinitionId};

/// The owner of each occurrence and the placements of each definition.
#[derive(Debug)]
pub struct Placements<'ir> {
    owners: HashMap<&'ir OccurrenceId, &'ir ProductDefinition>,
    placed: HashMap<&'ir ProductDefinitionId, Vec<&'ir Occurrence>>,
}

impl<'ir> Placements<'ir> {
    /// Indexes the structure of `definitions` with `occurrences` as the
    /// placements. The first definition that lists an occurrence owns it.
    pub fn new(
        definitions: &'ir [ProductDefinition],
        occurrences: impl IntoIterator<Item = &'ir Occurrence>,
    ) -> Self {
        let mut owners = HashMap::new();
        for definition in definitions {
            for occurrence in &definition.occurrences {
                owners.entry(occurrence).or_insert(definition);
            }
        }
        let mut placed = HashMap::<_, Vec<_>>::new();
        for occurrence in occurrences {
            placed
                .entry(&occurrence.prototype)
                .or_default()
                .push(occurrence);
        }
        Self { owners, placed }
    }

    /// The definition that lists `occurrence`.
    #[must_use]
    pub fn owner(&self, occurrence: &OccurrenceId) -> Option<&'ir ProductDefinition> {
        self.owners.get(occurrence).copied()
    }

    /// The occurrences that place `definition`, in the order they were given.
    #[must_use]
    pub fn of(&self, definition: &ProductDefinitionId) -> &[&'ir Occurrence] {
        self.placed.get(definition).map_or(&[], Vec::as_slice)
    }

    /// The path from the nearest definition above `occurrence` that `top`
    /// accepts, outermost first and `occurrence` last. `choose` names the
    /// placement through which the path enters a definition; [`sole`] refuses
    /// a definition with several, whose path is ambiguous. `None` where no
    /// definition owns an occurrence of the path, `choose` names none, or the
    /// definitions place one another.
    pub fn path_to(
        &self,
        occurrence: &'ir Occurrence,
        top: impl Fn(&ProductDefinition) -> bool,
        mut choose: impl FnMut(&[&'ir Occurrence]) -> Option<&'ir Occurrence>,
    ) -> Option<Vec<&'ir Occurrence>> {
        let mut path = vec![occurrence];
        let mut owner = self.owner(&occurrence.id)?;
        while !top(owner) {
            if path.len() > self.owners.len() {
                return None;
            }
            let placement = choose(self.of(&owner.id))?;
            owner = self.owner(&placement.id)?;
            path.push(placement);
        }
        path.reverse();
        Some(path)
    }
}

/// The one placement of a definition, or `None` where it has none or several.
#[must_use]
pub fn sole<'ir>(placements: &[&'ir Occurrence]) -> Option<&'ir Occurrence> {
    match placements {
        [placement] => Some(placement),
        _ => None,
    }
}
