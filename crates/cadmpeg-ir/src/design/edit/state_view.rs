// SPDX-License-Identifier: Apache-2.0
//! Checked, read-only resolution of current states and evaluation states.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, ResourceLimits};

use super::states::State;
use super::EditError;
use crate::design::evaluation::StateBase;
use crate::design::ids::EvaluationId;
use crate::design::names::NameEntry;
use crate::design::refs::{EntityRef, Position};
use crate::design::selection::OccurrencePath;
use crate::document::Topology;
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::transform::Transform;
use crate::CadIr;

/// A stored state with its base and deltas composed (§5.4, §5.5), whose
/// records may borrow the document's current geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedStateView<'a> {
    records: Cow<'a, Topology>,
    state: State,
    owners: BTreeMap<BodyId, ProductDefinitionId>,
    members: BTreeMap<OccurrenceId, ProductDefinitionId>,
}

/// A resolved state that owns its records.
pub type ResolvedState = ResolvedStateView<'static>;

impl<'a> ResolvedStateView<'a> {
    /// `state` with `records` in place of its own.
    fn new(
        ir: &CadIr,
        scope: &ProductDefinitionId,
        records: Cow<'a, Topology>,
        state: State,
    ) -> Self {
        let owners = records
            .bodies
            .iter()
            .map(|body| {
                let owner = state
                    .owners
                    .get(&body.id)
                    .or_else(|| ir.body_owner(&body.id))
                    .unwrap_or(scope);
                (body.id.clone(), owner.clone())
            })
            .collect();
        let spanned = ir.spanned_definitions(scope);
        let occurrences = ir
            .model
            .product_definitions
            .iter()
            .filter(|definition| spanned.contains(definition.id.as_str()))
            .flat_map(|definition| &definition.occurrences)
            .chain(state.members.keys());
        let members = occurrences
            .map(|occurrence| {
                let member = state
                    .members
                    .get(occurrence)
                    .or_else(|| {
                        crate::products::owner(&ir.model.product_definitions, occurrence)
                            .map(|definition| &definition.id)
                    })
                    .unwrap_or(scope);
                (occurrence.clone(), member.clone())
            })
            .collect();
        Self {
            records,
            state,
            owners,
            members,
        }
    }

    /// The topology records of the state, owned.
    #[must_use]
    pub fn into_records(self) -> Topology {
        self.records.into_owned()
    }

    /// The topology records of the state.
    #[must_use]
    pub fn records(&self) -> &Topology {
        &self.records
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
        let view = self.resolved_current_state_view(scope, at)?;
        Ok(ResolvedStateView {
            records: Cow::Owned(view.records.into_owned()),
            ..view
        })
    }

    /// [`Self::resolved_current_state`], borrowing the current geometry
    /// where the extent holds every record of it.
    ///
    /// # Errors
    ///
    /// As [`Self::resolved_current_state`].
    pub fn resolved_current_state_view(
        &self,
        scope: &ProductDefinitionId,
        at: &Position,
    ) -> Result<ResolvedStateView<'_>, StateResolutionError> {
        let current = self.current_state(scope, at).ok_or_else(|| {
            StateResolutionError::MissingCurrentState {
                scope: scope.clone(),
                at: at.clone(),
            }
        })?;
        let (records, state) = self.extent_parts(scope, current)?;
        Ok(ResolvedStateView::new(self, scope, records, state))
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
        let limit = limits.max_state_chain_depth;
        let mut seen = BTreeSet::new();
        let scope = &self
            .design
            .evaluations
            .iter()
            .find(|evaluation| &evaluation.id == id)
            .ok_or_else(|| StateResolutionError::MissingEvaluation(id.clone()))?
            .scope;
        let mut next = id;
        loop {
            let evaluation = self
                .design
                .evaluations
                .iter()
                .find(|evaluation| &evaluation.id == next)
                .ok_or_else(|| StateResolutionError::MissingEvaluation(next.clone()))?;
            let content = evaluation
                .content
                .as_ref()
                .ok_or_else(|| StateResolutionError::MissingContent(evaluation.id.clone()))?;
            if !seen.insert(&evaluation.id) {
                return Err(StateResolutionError::Cycle(evaluation.id.clone()));
            }
            if u64_from_index(seen.len()) > limit {
                return Err(StateResolutionError::ChainDepthExceeded { limit });
            }
            match &content.base {
                StateBase::Empty => break,
                StateBase::Current(at) => {
                    if self.current_state(&evaluation.scope, at).is_none() {
                        return Err(StateResolutionError::MissingCurrentState {
                            scope: evaluation.scope.clone(),
                            at: at.clone(),
                        });
                    }
                    break;
                }
                StateBase::Evaluation(base) => next = base,
            }
        }
        let mut state = self.resolved(id)?;
        let records = std::mem::take(&mut state.records);
        Ok(ResolvedState::new(self, scope, Cow::Owned(records), state))
    }
}

#[cfg(test)]
mod tests;
