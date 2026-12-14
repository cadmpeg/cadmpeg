// SPDX-License-Identifier: Apache-2.0
//! Checked, read-only resolution of current states and evaluation states.

use std::collections::BTreeMap;

use cadmpeg_core::decode::ResourceLimits;

use super::states::State;
use super::EditError;
use crate::design::ids::EvaluationId;
use crate::design::names::NameEntry;
use crate::design::refs::{EntityRef, Position};
use crate::design::selection::OccurrencePath;
use crate::document::Topology;
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::transform::Transform;
use crate::CadIr;

mod resolver;
pub use resolver::{EvaluationResolver, ResolverStats, RetainedTopologyStats};

/// A stored state with its base and deltas composed (§5.4, §5.5).
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedState {
    state: State,
    owners: BTreeMap<BodyId, ProductDefinitionId>,
    members: BTreeMap<OccurrenceId, ProductDefinitionId>,
}

impl ResolvedState {
    fn new(ir: &CadIr, scope: &ProductDefinitionId, state: State) -> Self {
        let spanned = ir.spanned_definitions(scope);
        let spanned_occurrences: Vec<&OccurrenceId> = ir
            .model
            .product_definitions
            .iter()
            .filter(|definition| spanned.contains(definition.id.as_str()))
            .flat_map(|definition| definition.occurrences.iter())
            .collect();
        Self::new_with(
            state,
            scope,
            &spanned_occurrences,
            |body| ir.body_owner(body),
            |occurrence| {
                crate::products::owner(&ir.model.product_definitions, occurrence)
                    .map(|definition| &definition.id)
            },
        )
    }

    fn new_with<'r>(
        state: State,
        scope: &'r ProductDefinitionId,
        spanned_occurrences: &[&OccurrenceId],
        body_owner: impl Fn(&BodyId) -> Option<&'r ProductDefinitionId>,
        occurrence_owner: impl Fn(&OccurrenceId) -> Option<&'r ProductDefinitionId>,
    ) -> Self {
        let owners = state
            .records
            .bodies
            .iter()
            .map(|body| {
                let owner = state
                    .owners
                    .get(&body.id)
                    .or_else(|| body_owner(&body.id))
                    .unwrap_or(scope);
                (body.id.clone(), owner.clone())
            })
            .collect();
        let members = spanned_occurrences
            .iter()
            .copied()
            .chain(state.members.keys())
            .map(|occurrence| {
                let member = state
                    .members
                    .get(occurrence)
                    .or_else(|| occurrence_owner(occurrence))
                    .unwrap_or(scope);
                (occurrence.clone(), member.clone())
            })
            .collect();
        Self {
            state,
            owners,
            members,
        }
    }

    /// The topology records of the state.
    #[must_use]
    pub const fn records(&self) -> &Topology {
        &self.state.records
    }

    /// The name entries of the state.
    #[must_use]
    pub const fn names(&self) -> &BTreeMap<EntityRef, NameEntry> {
        &self.state.names
    }

    /// One owner for each body in `records().bodies` (§5.4): the state's
    /// owner entry, else the definition that lists the body, else the scope.
    #[must_use]
    pub const fn owners(&self) -> &BTreeMap<BodyId, ProductDefinitionId> {
        &self.owners
    }

    /// One member entry for each occurrence listed by the definitions the
    /// scope spans, plus each occurrence named by a state member entry (§5.4).
    /// The value is the state's member entry, else the definition that lists
    /// the occurrence, else the scope.
    #[must_use]
    pub const fn members(&self) -> &BTreeMap<OccurrenceId, ProductDefinitionId> {
        &self.members
    }

    /// The instance-body entries of the state.
    #[must_use]
    pub const fn instance_bodies(&self) -> &BTreeMap<OccurrencePath, Vec<BodyId>> {
        &self.state.instance_bodies
    }

    /// Placements that differ from the resolved configuration placements (§5.4).
    #[must_use]
    pub const fn poses(&self) -> &BTreeMap<OccurrencePath, Transform> {
        &self.state.poses
    }
}

/// Why a stored design state cannot be resolved.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum StateResolutionError {
    /// The evaluation id is absent, including an id named by a base.
    #[error("evaluation {0} is absent")]
    MissingEvaluation(EvaluationId),
    /// The evaluation records a status without stored content.
    #[error("evaluation {0} has no stored content")]
    MissingContent(EvaluationId),
    /// The scope has no current state at the position.
    #[error("scope {scope} has no current state at {at:?}")]
    MissingCurrentState {
        /// The scope's definition.
        scope: ProductDefinitionId,
        /// The requested position.
        at: Position,
    },
    /// An evaluation is its own ancestor through its bases.
    #[error("evaluation {0} is its own ancestor")]
    Cycle(EvaluationId),
    /// The chain exceeds the supplied state-chain ceiling.
    #[error("evaluation state chain exceeds the ceiling of {limit}")]
    ChainDepthExceeded {
        /// The supplied ceiling.
        limit: u64,
    },
    /// The state compositor could not read a record.
    #[error(transparent)]
    Composition(#[from] EditError),
}

impl StateResolutionError {
    /// The §2.5 refusal a chain past the ceiling is, and no refusal for any
    /// other failure.
    #[must_use]
    pub fn resource_limit(&self) -> Option<cadmpeg_core::decode::ResourceLimit> {
        match self {
            Self::ChainDepthExceeded { limit } => {
                crate::validate::state_chain_refusal(*limit, limit.checked_add(1)?)
            }
            _ => None,
        }
    }
}

impl CadIr {
    /// Resolves the extent of the scope's current state at `at` (§5.5).
    ///
    /// # Errors
    ///
    /// Returns [`StateResolutionError`] when the current state is absent or
    /// the compositor cannot read a record. This checks state resolution;
    /// document validation checks the records' semantic invariants.
    pub fn resolved_current_state(
        &self,
        scope: &ProductDefinitionId,
        at: &Position,
    ) -> Result<ResolvedState, StateResolutionError> {
        let current = self.current_state(scope, at).ok_or_else(|| {
            StateResolutionError::MissingCurrentState {
                scope: scope.clone(),
                at: at.clone(),
            }
        })?;
        Ok(ResolvedState::new(
            self,
            scope,
            self.extent(scope, current)?,
        ))
    }

    /// Returns a session that resolves stored evaluation states over this
    /// document while sharing evaluation lookup indexes, checked chain
    /// traversal, current-state extents, and ancestor states across requests
    /// (§5.4, §5.5).
    #[must_use]
    pub fn evaluation_resolver(&self) -> EvaluationResolver<'_> {
        EvaluationResolver::new(self)
    }

    /// Resolves an evaluation's stored state under
    /// [`ResourceLimits::max_state_chain_depth`] (§5.4).
    ///
    /// # Errors
    ///
    /// Returns [`StateResolutionError`] for an absent evaluation or current
    /// base, content absent from any link, a cycle, a chain past the ceiling,
    /// or a record the compositor cannot read. Document validation checks
    /// the records' semantic invariants.
    pub fn resolved_evaluation_state(
        &self,
        id: &EvaluationId,
        limits: &ResourceLimits,
    ) -> Result<ResolvedState, StateResolutionError> {
        self.evaluation_resolver()
            .with_max_cached_states(0)
            .resolve(id, limits)
    }
}

#[cfg(test)]
mod tests;
