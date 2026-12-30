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

use super::configuration::{ArrangementRef, Overrides, ParameterOverride};
use super::evaluation::CurrentState;
use super::ids::{ArrangementId, ConfigurationId, ContainerId, ParameterId};
use super::refs::{ConfigurationRef, Position};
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

/// Two current states of a scope stand at one position.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SharedPosition;

/// The one item of `items`, or `None` where there is none.
pub(crate) fn at_most_one<T>(
    mut items: impl Iterator<Item = T>,
) -> Result<Option<T>, SharedPosition> {
    let first = items.next();
    if items.next().is_some() {
        return Err(SharedPosition);
    }
    Ok(first)
}

impl DesignScope {
    /// The place in `current` of the one state at `at`, or `None` where no
    /// state stands there.
    ///
    /// # Errors
    ///
    /// Returns [`SharedPosition`] where two stand there, which name none.
    pub(crate) fn current_place(&self, at: &Position) -> Result<Option<usize>, SharedPosition> {
        let states = self.current.iter().enumerate();
        at_most_one(states.filter_map(|(place, state)| (&state.at == at).then_some(place)))
    }

    /// The configuration of its prototype that `occurrence` uses under
    /// `levels`, nearest first: what the nearest of them states, else its
    /// `OccurrenceDesign.configuration` (§5.11).
    pub(crate) fn occurrence_configuration_under<'a>(
        &'a self,
        levels: impl IntoIterator<Item = &'a Overrides>,
        occurrence: &OccurrenceId,
    ) -> Option<&'a ConfigurationRef> {
        levels
            .into_iter()
            .find_map(|level| level.occurrences.get(occurrence)?.configuration.as_ref())
            .or_else(|| self.occurrences.get(occurrence)?.configuration.as_ref())
    }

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
