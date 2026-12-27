// SPDX-License-Identifier: Apache-2.0
//! Design scopes: the design of one product definition.
//!
//! A design scope is the history, parameters, configurations, and current
//! states of one product definition. A document holds at most one scope per
//! definition.

use std::collections::{BTreeMap, BTreeSet};

#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::configuration::{ArrangementRef, ParameterOverride};
use super::container::{Container, UnorderedKind};
use super::evaluation::CurrentState;
use super::feature::Feature;
use super::ids::{ArrangementId, ConfigurationId, ContainerId, ParameterId};
use super::refs::{ConfigurationRef, Member};
use crate::document::{CadIr, Design};
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};

/// The design of one product definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct DesignScope {
    /// The product definition whose design this is.
    pub definition: ProductDefinitionId,
    /// The scope's root containers.
    pub roots: Vec<ContainerId>,
    /// The configuration whose state the current geometry holds for the
    /// scope. `None` when the scope has no configurations.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_active_configuration"
    )]
    pub active_configuration: Option<ConfigurationId>,
    /// The arrangements in force in the scope's base, at most one of each
    /// kind.
    #[serde(with = "cadmpeg_core::distinct_keys::set")]
    #[cfg_attr(feature = "schema", schemars(with = "BTreeSet<ArrangementId>"))]
    pub active_arrangements: BTreeSet<ArrangementId>,
    /// The design state of each occurrence owned by a definition the scope
    /// spans, as base values.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub occurrences: BTreeMap<OccurrenceId, OccurrenceDesign>,
    /// The scope's current states.
    pub current: Vec<CurrentState>,
    /// Bodies owned by definitions the scope spans that no member produces.
    #[serde(with = "cadmpeg_core::distinct_keys::set")]
    #[cfg_attr(feature = "schema", schemars(with = "BTreeSet<BodyId>"))]
    pub unproduced: BTreeSet<BodyId>,
    /// Marks a scope a record or value of which the document does not state
    /// (§5.1).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_unstated"
    )]
    pub unstated: Option<crate::topology::Unstated>,
}

arena_record!(DesignScope, DesignScope, definition);

impl DesignScope {
    /// The scope of `definition` with no design.
    #[must_use]
    pub fn new(definition: ProductDefinitionId) -> Self {
        Self {
            definition,
            roots: Vec::new(),
            active_configuration: None,
            active_arrangements: BTreeSet::new(),
            occurrences: BTreeMap::new(),
            current: Vec::new(),
            unproduced: BTreeSet::new(),
            unstated: None,
        }
    }
}

impl Design {
    /// Adds `features` and the unordered group `id` that lists them: records
    /// of a source that states no order between them.
    pub fn add_feature_group(&mut self, id: ContainerId, features: Vec<Feature>) {
        self.containers.push(Container::Unordered {
            id,
            name: None,
            kind: UnorderedKind::Group,
            members: features
                .iter()
                .map(|feature| Member::Feature(feature.id.clone()))
                .collect(),
        });
        self.features.extend(features);
    }
}

impl CadIr {
    /// The design scope of `definition`. A document without one takes a scope
    /// after its others that states no design, and as unproduced the bodies
    /// that the document holds for it.
    pub fn scope_entry(&mut self, definition: &ProductDefinitionId) -> &mut DesignScope {
        let scopes = &self.design.scopes;
        let held = scopes
            .iter()
            .position(|scope| &scope.definition == definition);
        let at = held.unwrap_or_else(|| {
            let mut scope = DesignScope::new(definition.clone());
            scope.unproduced = self.unproduced_bodies(&scope);
            self.design.scopes.push(scope);
            self.design.scopes.len() - 1
        });
        &mut self.design.scopes[at]
    }

    /// Adds `features` as the unordered group `id` at the root of the design
    /// scope of `definition`: assembly records that belong to no part history.
    pub fn add_scope_group(
        &mut self,
        definition: &ProductDefinitionId,
        id: ContainerId,
        features: Vec<Feature>,
    ) {
        self.design.add_feature_group(id.clone(), features);
        self.scope_entry(definition).roots.push(id);
    }
}

/// The base design state of one occurrence.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct OccurrenceDesign {
    /// The configuration of its prototype that the occurrence uses. With none
    /// the occurrence uses its prototype's active configuration.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_configuration"
    )]
    pub configuration: Option<ConfigurationRef>,
    /// The arrangements of its prototype that the occurrence uses, at most
    /// one of each kind.
    pub arrangements: Vec<ArrangementRef>,
    /// Whether the source fixes the occurrence in place.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_grounded"
    )]
    pub grounded: Option<bool>,
    /// Whether the parent solves the occurrence's nested placements from the
    /// sub-assembly's own joints.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_flexible"
    )]
    pub flexible: Option<bool>,
    /// Values of the prototype's parameters in this occurrence alone, keyed
    /// by parameter of the prototype's scope.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub parameters: BTreeMap<ParameterId, ParameterOverride>,
}

impl OccurrenceDesign {
    /// The state of an occurrence of which the source states only that it
    /// fixes it in place.
    #[must_use]
    pub fn grounded() -> Self {
        Self {
            grounded: Some(true),
            ..Self::default()
        }
    }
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
        let placed = crate::products::placed_definitions(&self.model);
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

cadmpeg_core::named_optional_field!(deserialize_unstated<T>, T, "unstated");
cadmpeg_core::named_optional_field!(
    deserialize_active_configuration<T>,
    T,
    "active_configuration"
);
cadmpeg_core::named_optional_field!(deserialize_configuration<T>, T, "configuration");
cadmpeg_core::named_optional_field!(deserialize_flexible<T>, T, "flexible");
cadmpeg_core::named_optional_field!(deserialize_grounded<T>, T, "grounded");

#[cfg(test)]
mod tests;
