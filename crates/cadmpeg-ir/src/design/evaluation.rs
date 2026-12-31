// SPDX-License-Identifier: Apache-2.0
//! Evaluations and current states: the states of a scope.
//!
//! An evaluation is a state of a scope under one configuration, stored as a
//! base with a delta applied. The current state of every scope is held
//! outside evaluations: its geometry in `CadIr.geometry`, its names in
//! `Design.names`, and its poses in [`CurrentState::poses`].

use std::collections::BTreeMap;

use cadmpeg_core::decode::{ResourceLimit, ResourceLimits};
use cadmpeg_derive::DeserializeName;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::ids::EvaluationId;
use super::names::NameEntry;
use super::refs::{EntityRef, Evaluated, Position, RecordRef};
use super::selection::OccurrencePath;
use super::state_chain;
use crate::brep::Topology;
use crate::design::ids::ConfigurationId;
use crate::ids::{BodyId, Identity, OccurrenceId, ProductDefinitionId};
use crate::transform::Transform;

/// A state of a scope under one configuration: the model at a position, or a
/// feature's tool body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct Evaluation {
    /// The evaluation's identity.
    pub id: EvaluationId,
    /// The product definition whose scope the state is a state of.
    pub scope: ProductDefinitionId,
    /// The configuration of the state. `None` only when the scope has no
    /// configurations.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_configuration"
    )]
    pub configuration: Option<ConfigurationId>,
    /// What the evaluation evaluates.
    pub of: Evaluated,
    /// The status the source records for the state.
    pub status: EvaluationStatus,
    /// The stored state. `None` states only the status the source records for
    /// a state it does not store.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_content"
    )]
    pub content: Option<StateContent>,
    /// The source's record of the state.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native_ref"
    )]
    pub native_ref: Option<Identity>,
}

arena_record!(Evaluation, DesignEvaluation, id);

/// A stored state: its base with a delta applied.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct StateContent {
    /// The state the delta applies to.
    pub base: StateBase,
    /// The state's difference from its base.
    pub delta: StateDelta,
}

/// The status of stored solved values, in order of severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum EvaluationStatus {
    /// The source does not flag the values.
    Current,
    /// The values predate an edit of what they depend on.
    Stale,
    /// The source records a failure to compute the values.
    Failed,
}

impl EvaluationStatus {
    /// The status as the wire names it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Stale => "stale",
            Self::Failed => "failed",
        }
    }
}

/// The state a delta applies to. Bases form a forest: no evaluation is its own
/// ancestor.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::OneZero)]
pub enum StateBase {
    /// Nothing.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Empty,
    /// The extent of the scope's current state at the position.
    Current(Position),
    /// An evaluation with content.
    Evaluation(EvaluationId),
}

impl crate::arena_records::RecordWeight for RecordRef {
    const HEAVY: bool = false;
}

/// A state's difference from its base. The state is the base's records, minus
/// `removed`, with each record of `records` inserted or replacing the base's
/// record of the same id; each map sets (`Some`) or removes (`None`) entries
/// relative to the base's.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct StateDelta {
    /// The records the state inserts or replaces.
    pub records: Topology,
    /// The base's records the state does not hold.
    #[serde(serialize_with = "crate::arena_records::records")]
    pub removed: Vec<RecordRef>,
    /// The state's name table entries.
    #[serde(
        serialize_with = "crate::arena_records::serialize_pairs",
        deserialize_with = "cadmpeg_core::distinct_keys::pairs::deserialize"
    )]
    #[cfg_attr(
        feature = "schema",
        schemars(with = "std::collections::BTreeSet<(EntityRef, Option<NameEntry>)>")
    )]
    pub names: BTreeMap<EntityRef, Option<NameEntry>>,
    /// The definition that owns a body.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub owners: BTreeMap<BodyId, Option<ProductDefinitionId>>,
    /// The definition that owns an occurrence.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub members: BTreeMap<OccurrenceId, Option<ProductDefinitionId>>,
    /// An instance's bodies, keyed by the instance's path.
    #[serde(
        serialize_with = "crate::arena_records::serialize_pairs",
        deserialize_with = "cadmpeg_core::distinct_keys::pairs::deserialize"
    )]
    #[cfg_attr(
        feature = "schema",
        schemars(with = "std::collections::BTreeSet<(OccurrencePath, Option<Vec<BodyId>>)>")
    )]
    pub instance_bodies: BTreeMap<OccurrencePath, Option<Vec<BodyId>>>,
    /// A placed instance's placement in the state, only where it differs from
    /// the placement the state's configuration resolves to.
    #[serde(
        serialize_with = "crate::arena_records::serialize_pairs",
        deserialize_with = "cadmpeg_core::distinct_keys::pairs::deserialize"
    )]
    #[cfg_attr(
        feature = "schema",
        schemars(with = "std::collections::BTreeSet<(OccurrencePath, Option<Transform>)>")
    )]
    pub poses: BTreeMap<OccurrencePath, Option<Transform>>,
}

impl StateDelta {
    /// The bodies of the base that the state does not hold.
    #[doc(hidden)]
    pub fn removed_bodies(&self) -> impl Iterator<Item = &BodyId> {
        removed_bodies(&self.removed)
    }
}

/// The bodies that `removed` names.
#[doc(hidden)]
pub fn removed_bodies(removed: &[RecordRef]) -> impl Iterator<Item = &BodyId> {
    removed.iter().filter_map(|record| match record {
        RecordRef::Body(body) => Some(body),
        _ => None,
    })
}

/// A state held in full: its records and its name table.
#[derive(Debug, Clone, Default, PartialEq, cadmpeg_derive::New)]
pub struct HeldState {
    /// The state's records, each arena sorted by id.
    pub records: Topology,
    /// The state's name table.
    pub names: BTreeMap<EntityRef, NameEntry>,
}

impl StateDelta {
    /// The delta that turns `base` into `state`: each record of `state` that
    /// `base` does not hold with equal content, a reference to each record of
    /// `base` whose id `state` does not hold, each name entry of `state` that
    /// differs from the base's, and `None` for each entity that `base` names
    /// and `state` does not. A record that both hold with equal content is
    /// shared through the base. A changed procedural construction also
    /// needs its carrier. A changed carrier with a solved cache also
    /// needs its construction.
    #[must_use]
    pub fn between(state: &HeldState, base: &HeldState) -> Self {
        Self {
            names: Self::entries_between(&state.names, &base.names),
            ..Self::between_topologies(&state.records, &base.records)
        }
    }

    /// The entries that turn the map `base` into the map `state`: each entry
    /// of `state` that `base` does not hold with an equal value, and `None`
    /// for each key that only `base` holds.
    #[must_use]
    pub fn entries_between<K: Ord + Clone, V: PartialEq + Clone>(
        state: &BTreeMap<K, V>,
        base: &BTreeMap<K, V>,
    ) -> BTreeMap<K, Option<V>> {
        let mut entries = state
            .iter()
            .filter(|(key, value)| base.get(*key) != Some(*value))
            .map(|(key, value)| (key.clone(), Some(value.clone())))
            .collect::<BTreeMap<_, _>>();
        entries.extend(
            base.keys()
                .filter(|key| !state.contains_key(*key))
                .map(|key| (key.clone(), None)),
        );
        entries
    }
}

/// A chain of state bases that grows by one evaluation at a time, each based
/// on the one before it, up to the ceiling
/// [`ResourceLimits::max_state_chain_depth`] (§2.5).
#[derive(Debug, Clone)]
pub struct BaseChain {
    base: StateBase,
    limit: u64,
    room: u64,
}

impl BaseChain {
    /// A chain whose next evaluation is based on `base`, whose own chain
    /// holds `length` evaluations: none where `base` is no evaluation.
    #[must_use]
    pub fn new(base: StateBase, length: u64, limits: &ResourceLimits) -> Self {
        let limit = limits.max_state_chain_depth;
        Self {
            base,
            limit,
            room: limit - length.min(limit),
        }
    }

    /// The number of evaluations that the chain can still take.
    #[must_use]
    pub const fn room(&self) -> u64 {
        self.room
    }

    /// The base of the evaluation `id`, which is the base of the next one.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the session where the chain has no room for
    /// the evaluation.
    pub fn link(&mut self, id: EvaluationId) -> Result<StateBase, ResourceLimit> {
        self.room = self
            .room
            .checked_sub(1)
            .ok_or_else(|| state_chain::refusal(self.limit, 1))?;
        Ok(std::mem::replace(&mut self.base, StateBase::Evaluation(id)))
    }
}

/// Stored states, each read in full and stated over the state stated before
/// it, and the first over the base of the chain (§5.4). A format that chains
/// back states them from the latest to the earliest. The chain holds one
/// state in full: the last it stated.
#[derive(Debug, Clone)]
pub struct HeldChain {
    bases: BaseChain,
    held: HeldState,
}

impl HeldChain {
    /// A chain whose first state takes its base from `bases`, the state that
    /// `held` holds in full: nothing, `Current(p)` with the extent of the
    /// current state at `p`, or an evaluation with its resolved state.
    #[must_use]
    pub const fn new(bases: BaseChain, held: HeldState) -> Self {
        Self { bases, held }
    }

    /// The content of `state`, the next state of the chain, which the
    /// evaluation `id` holds. `state` is the base of the next state.
    ///
    /// # Errors
    ///
    /// Returns the refusal of [`BaseChain::link`].
    pub fn push(
        &mut self,
        id: EvaluationId,
        state: HeldState,
    ) -> Result<StateContent, ResourceLimit> {
        let base = self.bases.link(id)?;
        let delta = StateDelta::between(&state, &self.held);
        self.held = state;
        Ok(StateContent { base, delta })
    }

    /// The last stated state.
    pub fn state(&self) -> &HeldState {
        &self.held
    }

    /// Advance through an unchanged kernel partition. Clear structured names
    /// of the supplied entities while retaining their native name data.
    ///
    /// # Errors
    ///
    /// Returns the refusal of [`BaseChain::link`].
    pub fn push_shared(
        &mut self,
        id: EvaluationId,
        clear: impl IntoIterator<Item = EntityRef>,
    ) -> Result<StateContent, ResourceLimit> {
        let base = self.bases.link(id)?;
        let mut delta = StateDelta::default();
        for entity in clear {
            if let Some(entry) = self.held.names.get_mut(&entity) {
                if entry.name.take().is_some() {
                    delta.names.insert(entity, Some(entry.clone()));
                }
            }
        }
        Ok(StateContent { base, delta })
    }
}

/// A current state of a scope: a position and the bodies of `CadIr.geometry`
/// that belong to the state there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct CurrentState {
    /// The state's position, spelled through its member.
    pub at: Position,
    /// The bodies of `CadIr.geometry` that belong to the state.
    pub bodies: Vec<BodyId>,
    /// A placed instance's placement in the current state where it differs
    /// from the placement its configuration resolves to, keyed by the
    /// instance's path.
    #[serde(with = "cadmpeg_core::distinct_keys::pairs")]
    #[cfg_attr(
        feature = "schema",
        schemars(with = "std::collections::BTreeSet<(OccurrencePath, Transform)>")
    )]
    pub poses: BTreeMap<OccurrencePath, Transform>,
    /// The status the source records for the state.
    pub status: EvaluationStatus,
    /// The source's record of the state.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native_ref"
    )]
    pub native_ref: Option<Identity>,
}

#[cfg(test)]
mod tests;

cadmpeg_core::named_optional_field!(deserialize_configuration<T>, T, "configuration");
cadmpeg_core::named_optional_field!(deserialize_content<T>, T, "content");
cadmpeg_core::named_optional_field!(deserialize_native_ref<T>, T, "native_ref");
