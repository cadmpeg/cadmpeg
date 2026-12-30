// SPDX-License-Identifier: Apache-2.0
//! The base chains of stored states (§5.4).

use std::collections::{HashMap, HashSet, VecDeque};

use cadmpeg_core::decode::ResourceLimits;

use super::StateResolutionError;
use crate::design::evaluation::{
    CurrentState, Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use crate::design::ids::ConfigurationId;
use crate::design::refs::{Position, RecordRef};
use crate::design::state_chain::{Chain, ChainWalk, StateLink};
use crate::document::Design;
use crate::identity_hash::FastBuildHasher;
use crate::ids::{BodyId, ProductDefinitionId};
use crate::CadIr;

// resource-cap: MAX_HELD_STATES = N
const MAX_HELD_STATES: usize = 64;

type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;

/// The evaluations between the start of a base chain and one stored state.
#[derive(Debug, Clone, cadmpeg_derive::New)]
pub struct StateChain<'a, C> {
    /// The current state that the chain starts from. `None` is the empty state.
    pub root: Option<C>,
    /// The evaluations in the order in which their deltas apply to the root.
    /// Each has content.
    pub evaluations: Vec<&'a Evaluation>,
}

impl<'a, C> StateChain<'a, C> {
    /// The deltas in the order in which they apply to the root.
    pub fn deltas(&self) -> impl DoubleEndedIterator<Item = &'a StateDelta> + '_ {
        self.evaluations
            .iter()
            .filter_map(|evaluation| Some(&evaluation.content.as_ref()?.delta))
    }
}

/// Whether `current`, as the root of a state chain for `scope` and
/// `configuration`, is current and belongs to the active configuration of
/// `scope`.
#[must_use]
pub fn is_usable_root(
    design: &Design,
    scope: &ProductDefinitionId,
    configuration: Option<&ConfigurationId>,
    current: &CurrentState,
) -> bool {
    current.status == EvaluationStatus::Current
        && design.scopes.iter().any(|held| {
            held.definition == *scope && held.active_configuration.as_ref() == configuration
        })
}

/// Whether `evaluation` belongs to `scope` and `configuration` and is current.
#[must_use]
pub fn evaluation_holds(
    scope: &ProductDefinitionId,
    configuration: Option<&ConfigurationId>,
    evaluation: &Evaluation,
) -> bool {
    evaluation.scope == *scope
        && evaluation.configuration.as_ref() == configuration
        && evaluation.status == EvaluationStatus::Current
}

/// Whether `chain` is usable for `scope` and `configuration`: its root (when
/// stated) satisfies `root_ok` and every evaluation in the chain satisfies
/// [`evaluation_holds`].
#[must_use]
pub fn is_usable_chain<C: Copy>(
    scope: &ProductDefinitionId,
    configuration: Option<&ConfigurationId>,
    chain: &StateChain<'_, C>,
    root_ok: impl FnOnce(C) -> bool,
) -> bool {
    chain.root.is_none_or(root_ok)
        && chain
            .evaluations
            .iter()
            .copied()
            .all(|evaluation| evaluation_holds(scope, configuration, evaluation))
}

/// The base chains of a set of evaluations, each walked once.
///
/// `C` names a current state. An evaluation is named by its place in the
/// sequence that the chains were made from; the first of two evaluations with
/// one id is the one that a base names.
#[derive(Debug)]
pub struct StateChains<'a, C> {
    evaluations: Vec<&'a Evaluation>,
    by_id: FastMap<&'a str, usize>,
    current: FastMap<&'a str, Vec<(&'a Position, C)>>,
    walked: ChainWalk,
    up_to_date: Vec<Option<bool>>,
    followed: usize,
}

impl<'a, C: Copy> StateChains<'a, C> {
    /// The chains of `evaluations` over the current states `current`, each
    /// given with its scope and its position.
    pub fn new(
        evaluations: impl IntoIterator<Item = &'a Evaluation>,
        current: impl IntoIterator<Item = (&'a ProductDefinitionId, &'a Position, C)>,
    ) -> Self {
        let evaluations = evaluations.into_iter().collect::<Vec<_>>();
        let mut by_id =
            HashMap::with_capacity_and_hasher(evaluations.len(), FastBuildHasher::default());
        for (index, evaluation) in evaluations.iter().enumerate() {
            by_id.entry(evaluation.id.as_str()).or_insert(index);
        }
        let mut by_scope = FastMap::<_, Vec<_>>::default();
        for (scope, at, state) in current {
            by_scope
                .entry(scope.as_str())
                .or_default()
                .push((at, state));
        }
        Self {
            walked: ChainWalk::new(&evaluations),
            up_to_date: vec![None; evaluations.len()],
            evaluations,
            by_id,
            current: by_scope,
            followed: 0,
        }
    }

    /// The place of the evaluation `id`.
    #[must_use]
    pub fn index(&self, id: &str) -> Option<usize> {
        self.by_id.get(id).copied()
    }

    /// Every evaluation reachable from `starts` whose base chain resolves under
    /// [`ResourceLimits::max_state_chain_depth`], ordered so each base
    /// evaluation precedes every evaluation built on it.
    ///
    /// Each entry is `(evaluation_index, base_evaluation_index, root)`.
    pub fn bottom_up(
        &mut self,
        starts: impl IntoIterator<Item = usize>,
        limits: &ResourceLimits,
    ) -> Vec<(usize, Option<usize>, Option<C>)> {
        let mut emitted = vec![false; self.evaluations.len()];
        let mut order = Vec::new();
        for start in starts {
            if emitted.get(start).copied().unwrap_or(true) {
                continue;
            }
            let Ok((_, root)) = self.root(start, limits) else {
                continue;
            };
            let mut chain = Vec::new();
            let mut next = Some(start);
            while let Some(at) = next {
                if emitted[at] {
                    break;
                }
                let base = self.walk(at).base;
                chain.push((at, base));
                next = base;
            }
            for (at, base) in chain.into_iter().rev() {
                emitted[at] = true;
                order.push((at, base, root));
            }
        }
        order
    }

    /// The evaluation at `index` and those that its base chain names, down to
    /// the start of the chain. A chain that returns to itself repeats until it
    /// has more steps than there are evaluations.
    pub fn down(&self, index: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(Some(index), |&at| {
            match &self.evaluations[at].content.as_ref()?.base {
                StateBase::Evaluation(base) => self.index(base.as_str()),
                StateBase::Empty | StateBase::Current(_) => None,
            }
        })
        .take(self.evaluations.len() + 1)
    }

    /// The chain of the evaluation at `index` under
    /// [`ResourceLimits::max_state_chain_depth`].
    ///
    /// # Errors
    ///
    /// Returns [`StateResolutionError`] for a base that the chains do not
    /// hold, an evaluation without content, a cycle, or a chain past the
    /// ceiling.
    pub fn chain(
        &mut self,
        index: usize,
        limits: &ResourceLimits,
    ) -> Result<StateChain<'a, C>, StateResolutionError> {
        let (_, root) = self.root(index, limits)?;
        let mut evaluations = Vec::new();
        let mut next = Some(index);
        while let Some(at) = next {
            evaluations.push(self.evaluations[at]);
            next = self.walk(at).base;
        }
        evaluations.reverse();
        Ok(StateChain {
            root,
            evaluations,
            ..StateChain::new()
        })
    }

    /// The number of evaluations with content in the chain of the evaluation at
    /// `index`. `None` where the chain returns to itself, and where it ends at
    /// an evaluation that the chains do not hold.
    pub fn depth(&mut self, index: usize) -> Option<u64> {
        let chain = self.walk(index);
        match self.root_of(chain) {
            Err(StateResolutionError::Cycle(_) | StateResolutionError::MissingEvaluation(_)) => {
                None
            }
            _ => Some(chain.depth),
        }
    }

    /// Whether the evaluation at `index` and every evaluation that its base
    /// chain names are [`EvaluationStatus::Current`]. False where the chain
    /// returns to itself. The status of a current state at its start is not
    /// read.
    pub fn is_current(&mut self, index: usize) -> bool {
        if self.walk(index).returns {
            return false;
        }
        let mut path = Vec::new();
        let mut next = Some(index);
        let current = loop {
            let Some(at) = next else { break true };
            if let Some(known) = self.up_to_date[at] {
                break known;
            }
            path.push(at);
            if self.evaluations[at].status != EvaluationStatus::Current {
                break false;
            }
            next = self.walk(at).base;
        };
        for at in path {
            self.up_to_date[at] = Some(current);
        }
        current
    }

    pub(crate) fn root(
        &mut self,
        index: usize,
        limits: &ResourceLimits,
    ) -> Result<(u64, Option<C>), StateResolutionError> {
        let limit = limits.max_state_chain_depth;
        let chain = self.walk(index);
        if chain.depth > limit {
            return Err(StateResolutionError::ChainDepthExceeded { limit });
        }
        Ok((chain.depth, self.root_of(chain)?))
    }

    pub(crate) fn walk(&mut self, index: usize) -> Chain {
        let (by_id, evaluations, followed) = (&self.by_id, &self.evaluations, &mut self.followed);
        self.walked
            .chain(index, |at| match &evaluations[at].content {
                None => StateLink::Unstored,
                Some(StateContent {
                    base: StateBase::Evaluation(base),
                    ..
                }) => {
                    *followed += 1;
                    by_id
                        .get(base.as_str())
                        .map_or(StateLink::Below(0), |&index| StateLink::Within(index))
                }
                Some(_) => StateLink::Below(0),
            })
    }

    fn root_of(&self, chain: Chain) -> Result<Option<C>, StateResolutionError> {
        if chain.returns {
            let last = self.evaluations[chain.last].id.clone();
            return Err(StateResolutionError::Cycle(last));
        }
        self.start(chain.last)
    }

    /// The current state that the evaluation at `last`, the end of a chain,
    /// starts from. `None` is the empty state.
    pub fn start(&self, last: usize) -> Result<Option<C>, StateResolutionError> {
        let last = self.evaluations[last];
        let Some(content) = &last.content else {
            return Err(StateResolutionError::MissingContent(last.id.clone()));
        };
        match &content.base {
            StateBase::Empty => Ok(None),
            StateBase::Current(position) => self
                .current_at(&last.scope, position)
                .map(Some)
                .ok_or_else(|| StateResolutionError::MissingCurrentState {
                    scope: last.scope.clone(),
                    at: position.clone(),
                }),
            StateBase::Evaluation(base) => {
                Err(StateResolutionError::MissingEvaluation(base.clone()))
            }
        }
    }

    pub(super) fn delta(&self, index: usize) -> Option<&'a StateDelta> {
        Some(&self.evaluations[index].content.as_ref()?.delta)
    }

    pub(super) fn take_followed(&mut self) -> usize {
        std::mem::take(&mut self.followed)
    }

    fn current_at(&self, scope: &ProductDefinitionId, at: &Position) -> Option<C> {
        self.current
            .get(scope.as_str())?
            .iter()
            .find(|(position, _)| *position == at)
            .map(|(_, state)| *state)
    }
}

/// The bodies that each stored state holds, without its other records.
///
/// The sets of the last 64 states asked for stay in memory, so states asked
/// for in the order of a chain cost one delta each.
#[derive(Debug)]
pub struct StateBodies<'a> {
    chains: StateChains<'a, usize>,
    current: Vec<Vec<&'a str>>,
    held: FastMap<usize, HashSet<&'a str, FastBuildHasher>>,
    order: VecDeque<usize>,
}

impl<'a> StateBodies<'a> {
    /// The bodies of the states of `evaluations` over the current states
    /// `current`, each given with its scope, its position and its bodies.
    pub fn new<B>(
        evaluations: impl IntoIterator<Item = &'a Evaluation>,
        current: impl IntoIterator<Item = (&'a ProductDefinitionId, &'a Position, B)>,
    ) -> Self
    where
        B: IntoIterator<Item = &'a BodyId>,
    {
        let mut bodies = Vec::new();
        let chains = StateChains::new(
            evaluations,
            current.into_iter().map(|(scope, at, held)| {
                bodies.push(held.into_iter().map(BodyId::as_str).collect());
                (scope, at, bodies.len() - 1)
            }),
        );
        Self {
            chains,
            current: bodies,
            held: FastMap::default(),
            order: VecDeque::new(),
        }
    }

    /// The ids of the bodies that the state of the evaluation at `index`
    /// holds, under [`ResourceLimits::max_state_chain_depth`].
    ///
    /// # Errors
    ///
    /// As [`StateChains::chain`].
    pub fn at(
        &mut self,
        index: usize,
        limits: &ResourceLimits,
    ) -> Result<&HashSet<&'a str, FastBuildHasher>, StateResolutionError> {
        let (_, root) = self.chains.root(index, limits)?;
        if !self.held.contains_key(&index) {
            let bodies = self.applied(index, root);
            if self.held.len() >= MAX_HELD_STATES {
                if let Some(oldest) = self.order.pop_front() {
                    self.held.remove(&oldest);
                }
            }
            self.order.push_back(index);
            self.held.insert(index, bodies);
        }
        Ok(&self.held[&index])
    }

    fn applied(&mut self, index: usize, root: Option<usize>) -> HashSet<&'a str, FastBuildHasher> {
        let mut deltas = Vec::new();
        let mut next = Some(index);
        let mut bodies = loop {
            let Some(at) = next else {
                break root
                    .map(|root| self.current[root].iter().copied().collect())
                    .unwrap_or_default();
            };
            if let Some(held) = self.held.get(&at) {
                break held.clone();
            }
            deltas.extend(self.chains.delta(at));
            next = self.chains.walk(at).base;
        };
        for delta in deltas.into_iter().rev() {
            for removed in &delta.removed {
                if let RecordRef::Body(body) = removed {
                    bodies.remove(body.as_str());
                }
            }
            bodies.extend(delta.records.bodies.iter().map(|body| body.id.as_str()));
        }
        bodies
    }
}

impl CadIr {
    /// The base chains of the document's stored states (§5.4). An evaluation
    /// is named by its place in `design.evaluations`.
    #[must_use]
    pub fn state_chains(&self) -> StateChains<'_, &CurrentState> {
        StateChains::new(
            &self.design.evaluations,
            self.design.scopes.iter().flat_map(|scope| {
                scope
                    .current
                    .iter()
                    .map(|current| (&scope.definition, &current.at, current))
            }),
        )
    }

    /// The bodies of the document's stored states (§5.4). An evaluation is
    /// named by its place in `design.evaluations`. A current state holds
    /// those of its bodies that the geometry holds.
    #[must_use]
    pub fn state_bodies(&self) -> StateBodies<'_> {
        let present = self
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.as_str())
            .collect::<HashSet<_, FastBuildHasher>>();
        StateBodies::new(
            &self.design.evaluations,
            self.design.scopes.iter().flat_map(|scope| {
                scope.current.iter().map(|current| {
                    (
                        &scope.definition,
                        &current.at,
                        current
                            .bodies
                            .iter()
                            .filter(|body| present.contains(body.as_str()))
                            .collect::<Vec<_>>(),
                    )
                })
            }),
        )
    }
}

#[cfg(test)]
mod tests;
