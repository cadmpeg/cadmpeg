// SPDX-License-Identifier: Apache-2.0
//! Checked, read-only resolution of current states and evaluation states.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{ResourceLimit, ResourceLimits};

use super::EditError;
use crate::brep::Topology;
use crate::design::container::Container;
use crate::design::evaluation::{CurrentState, Evaluation, EvaluationStatus};
use crate::design::ids::{ConfigurationId, ContainerId, EvaluationId};
use crate::design::names::NameEntry;
use crate::design::refs::{EntityRef, Evaluated, Member, Position};
use crate::design::scope::DesignScope;
use crate::design::selection::OccurrencePath;
use crate::design::state_chain;
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::queries::entities::{ExtentLocalToGlobal, State};
pub use crate::queries::entities::{GlobalRowHandle, TopologyArena};
use crate::transform::Transform;
use crate::CadIr;

mod chains;
pub use chains::{StateBodies, StateChain, StateChains};
mod resolver;
pub(super) use resolver::apply_chain;
pub use resolver::{EvaluationResolver, ResolverStats, RetainedTopologyStats};

/// Result of [`CadIr::usable_state_or_error`].
pub enum UsableState<'a> {
    /// A current evaluation at a requested position resolved.
    Found(&'a Evaluation, Box<ResolvedState>),
    /// No evaluation resolved, and the first matching current evaluation failed.
    Failed(&'a Evaluation, StateResolutionError),
    /// No current evaluation matched a requested position.
    Absent,
}

/// A stored state with its base and deltas composed (§5.4, §5.5), whose
/// records may borrow the document's current geometry.
#[derive(Debug, Clone)]
pub struct ResolvedStateView<'a> {
    pub(crate) records: Cow<'a, Topology>,
    pub(super) local_to_global: ExtentLocalToGlobal,
    pub(crate) state: State,
    pub(crate) owners: BTreeMap<BodyId, ProductDefinitionId>,
    pub(crate) members: BTreeMap<OccurrenceId, ProductDefinitionId>,
}

impl PartialEq for ResolvedStateView<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.records == other.records
            && self.state == other.state
            && self.owners == other.owners
            && self.members == other.members
    }
}

/// A resolved state that owns its records.
pub type ResolvedState = ResolvedStateView<'static>;

impl<'a> ResolvedStateView<'a> {
    #[cfg(test)]
    fn new(
        ir: &CadIr,
        scope: &ProductDefinitionId,
        records: Cow<'a, Topology>,
        state: State,
    ) -> Self {
        Self::new_projected(ir, scope, records, ExtentLocalToGlobal::Unavailable, state)
    }

    fn new_projected(
        ir: &CadIr,
        scope: &ProductDefinitionId,
        records: Cow<'a, Topology>,
        local_to_global: ExtentLocalToGlobal,
        state: State,
    ) -> Self {
        let spanned = ir.spanned_definitions(scope);
        let spanned_occurrences: Vec<&OccurrenceId> = ir
            .model
            .product_definitions
            .iter()
            .filter(|definition| spanned.contains(definition.id.as_str()))
            .flat_map(|definition| definition.occurrences.iter())
            .collect();
        let mut view = Self::new_with(
            records,
            state,
            scope,
            &spanned_occurrences,
            |body| ir.body_owner(body),
            |occurrence| {
                crate::products::owner(&ir.model.product_definitions, occurrence)
                    .map(|definition| &definition.id)
            },
        );
        view.local_to_global = local_to_global;
        view
    }

    pub(super) fn new_with<'r>(
        records: Cow<'a, Topology>,
        state: State,
        scope: &'r ProductDefinitionId,
        spanned_occurrences: &[&OccurrenceId],
        body_owner: impl Fn(&BodyId) -> Option<&'r ProductDefinitionId>,
        occurrence_owner: impl Fn(&OccurrenceId) -> Option<&'r ProductDefinitionId>,
    ) -> Self {
        let owners = records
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
            records,
            local_to_global: ExtentLocalToGlobal::Unavailable,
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

    /// Projects a local record index inside `self.records()` back to its
    /// [`GlobalRowHandle`] inside `&CadIr::geometry`.
    ///
    /// Valid for both whole and partial current-state extents; returns `None`
    /// if `local_index` is out of bounds or if this view is a composed
    /// evaluation state rather than a direct current-state extent.
    #[must_use]
    pub fn local_to_global(
        &self,
        arena: TopologyArena,
        local_index: usize,
    ) -> Option<GlobalRowHandle> {
        self.local_to_global
            .project(&self.records, arena, local_index)
    }

    /// Whether this view is a whole current-state extent borrowing every
    /// record of `&CadIr::geometry`.
    #[must_use]
    pub fn is_whole_extent(&self) -> bool {
        self.local_to_global.is_whole()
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

impl From<StateResolutionError> for EditError {
    fn from(error: StateResolutionError) -> Self {
        if let Some(limit) = error.resource_limit() {
            return Self::ResourceLimit(limit);
        }
        match error {
            StateResolutionError::Composition(error) => error,
            error => super::malformed(error),
        }
    }
}

impl StateResolutionError {
    /// The §2.5 refusal a chain past the ceiling is, and no refusal for any
    /// other failure.
    #[must_use]
    pub fn resource_limit(&self) -> Option<cadmpeg_core::decode::ResourceLimit> {
        match self {
            Self::ChainDepthExceeded { limit } => Some(state_chain::refusal(*limit, 1)),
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
        let extent = self.extent_parts_projected(scope, current)?;
        Ok(ResolvedStateView::new_projected(
            self,
            scope,
            extent.records,
            extent.local_to_global,
            extent.state,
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

    /// The stored state that may stand for the result at a position (§3.4,
    /// Features without their state), with its evaluation: the first of
    /// `positions` at which `scope` holds one in `configuration`. The state
    /// and every state its base chain names are `Current` states of that
    /// configuration. `positions` holds the position itself and those that a
    /// caller knows to hold the same state, as after features that change
    /// none.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a chain past
    /// [`ResourceLimits::max_state_chain_depth`] (§2.5). A state that does
    /// not resolve for another reason stands for no result.
    pub fn usable_state_at<'p>(
        &self,
        scope: &ProductDefinitionId,
        configuration: Option<&ConfigurationId>,
        positions: impl IntoIterator<Item = &'p Position>,
        limits: &ResourceLimits,
    ) -> Result<Option<(&Evaluation, ResolvedState)>, ResourceLimit> {
        Ok(
            match self.usable_state_or_error(scope, configuration, positions, limits)? {
                UsableState::Found(evaluation, state) => Some((evaluation, *state)),
                UsableState::Failed(..) | UsableState::Absent => None,
            },
        )
    }

    /// Like [`Self::usable_state_at`], also returning the first non-limit
    /// resolution error encountered so callers can report it without resolving
    /// the evaluation a second time.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a chain past
    /// [`ResourceLimits::max_state_chain_depth`] (§2.5).
    pub fn usable_state_or_error<'p>(
        &self,
        scope: &ProductDefinitionId,
        configuration: Option<&ConfigurationId>,
        positions: impl IntoIterator<Item = &'p Position>,
        limits: &ResourceLimits,
    ) -> Result<UsableState<'_>, ResourceLimit> {
        let evaluations = &self.design.evaluations;
        let holds = |evaluation: &Evaluation| {
            evaluation.scope == *scope
                && evaluation.configuration.as_ref() == configuration
                && evaluation.status == EvaluationStatus::Current
        };
        let mut chains = None;
        let mut first_error = None;
        for position in positions {
            let Some(index) = evaluations.iter().position(|evaluation| {
                matches!(&evaluation.of, Evaluated::State(at) if at == position)
                    && holds(evaluation)
            }) else {
                continue;
            };
            let chains = chains.get_or_insert_with(|| self.state_chains());
            let chain = match chains.chain(index, limits) {
                Ok(chain) => chain,
                Err(error) => {
                    if let Some(limit) = error.resource_limit() {
                        return Err(limit);
                    }
                    if first_error.is_none() {
                        first_error = Some((&evaluations[index], error));
                    }
                    continue;
                }
            };
            let current = chain.root.is_none_or(|current| {
                current.status == EvaluationStatus::Current
                    && self.design.scopes.iter().any(|held| {
                        held.definition == *scope
                            && held.active_configuration.as_ref() == configuration
                    })
            });
            if !current || !chain.evaluations.iter().copied().all(holds) {
                continue;
            }
            let evaluation = &evaluations[index];
            match self.resolved_evaluation_state(&evaluation.id, limits) {
                Ok(state) => return Ok(UsableState::Found(evaluation, Box::new(state))),
                Err(error) => {
                    if let Some(limit) = error.resource_limit() {
                        return Err(limit);
                    }
                    if first_error.is_none() {
                        first_error = Some((evaluation, error));
                    }
                }
            }
        }
        Ok(match first_error {
            Some((evaluation, error)) => UsableState::Failed(evaluation, error),
            None => UsableState::Absent,
        })
    }

    /// The current states of `scope` that show the result at one of
    /// `positions` (§3.4, Features without their state), in stored order.
    /// `positions` holds the position itself and those that a caller knows to
    /// hold the same state. The status, the poses and the bodies of a state
    /// are the caller's to test.
    pub fn current_results_at<'a>(
        &'a self,
        scope: &'a DesignScope,
        positions: &'a [Position],
    ) -> impl Iterator<Item = CurrentResult<'a>> {
        scope.current.iter().filter_map(move |state| {
            if positions.contains(&state.at) {
                return Some(CurrentResult::Stated(state));
            }
            let Position::After(Member::Container(built)) = &state.at else {
                return None;
            };
            let unstated = self.design.containers.iter().any(|container| {
                matches!(container, Container::Ordered { id, rollback: None, .. } if id == built)
            });
            (unstated && self.container_holds(built, positions))
                .then_some(CurrentResult::RollbackUnstated(state))
        })
    }

    fn container_holds(&self, outer: &ContainerId, positions: &[Position]) -> bool {
        let mut seen = BTreeSet::from([outer]);
        let mut open = vec![outer];
        while let Some(id) = open.pop() {
            for container in self.design.containers.iter().filter(|held| held.id() == id) {
                for member in container.members() {
                    if positions
                        .iter()
                        .any(|position| matches!(position, Position::After(at) if at == member))
                    {
                        return true;
                    }
                    if let Member::Container(inner) = member {
                        if seen.insert(inner) {
                            open.push(inner);
                        }
                    }
                }
            }
        }
        false
    }
}

/// A current state that shows the result at a position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CurrentResult<'a> {
    /// The document states that the state stands after the position.
    Stated(&'a CurrentState),
    /// The state of the ordered container that holds the position's member at
    /// any depth, whose rollback the document does not state (§5.2). It is the result
    /// after the last member only where the container is built to its end.
    RollbackUnstated(&'a CurrentState),
}

#[cfg(test)]
mod tests;
