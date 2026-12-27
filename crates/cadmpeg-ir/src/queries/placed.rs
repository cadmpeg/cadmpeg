// SPDX-License-Identifier: Apache-2.0
//! The definitions that the occurrences of a model place.

use crate::design::scope::DesignScope;
use crate::document::CadIr;
use crate::document::Model;
use crate::ids::ProductDefinitionId;
use crate::products::{ProductDefinition, Storage};
use std::collections::BTreeSet;

pub(crate) fn placed_definitions(
    model: &Model,
) -> std::collections::BTreeSet<&ProductDefinitionId> {
    model
        .occurrences
        .iter()
        .map(|occurrence| &occurrence.prototype)
        .collect()
}

/// The definitions other than the root that no occurrence of `model`
/// places and that the document stores: each is a top-level definition of
/// its output (§3.4, Encode sets).
pub(crate) fn unplaced_definitions(model: &Model) -> impl Iterator<Item = &ProductDefinition> {
    let placed = placed_definitions(model);
    model.product_definitions.iter().filter(move |definition| {
        !definition.is_root()
            && !matches!(definition.storage, Storage::External(_))
            && !placed.contains(&definition.id)
    })
}

impl CadIr {
    /// The design scope a writer writes as the design of the document: the
    /// one scope, or of several that of a definition that no occurrence
    /// places, a root definition ([`ProductDefinition::is_root`]) before
    /// another, else that of a placed root definition. `None` where every
    /// scope of several is that of a placed component.
    ///
    /// [`ProductDefinition::is_root`]: crate::products::ProductDefinition::is_root
    #[must_use]
    pub fn root_scope(&self) -> Option<&DesignScope> {
        let scopes = match self.design.scopes.as_slice() {
            [] => return None,
            [only] => return Some(only),
            scopes => scopes,
        };
        let placed = crate::queries::placed::placed_definitions(&self.model);
        let roots: BTreeSet<&ProductDefinitionId> = self
            .model
            .product_definitions
            .iter()
            .filter(|definition| definition.is_root())
            .map(|definition| &definition.id)
            .collect();
        scopes
            .iter()
            .map(|scope| {
                let definition = &scope.definition;
                (
                    (placed.contains(definition), !roots.contains(definition)),
                    scope,
                )
            })
            .filter(|(order, _)| *order != (true, true))
            .min_by_key(|(order, _)| *order)
            .map(|(_, scope)| scope)
    }
}
