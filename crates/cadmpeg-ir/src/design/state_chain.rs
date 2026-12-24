// SPDX-License-Identifier: Apache-2.0
//! The chains of state bases of the evaluations and the process states, and
//! their depth (§2.5, §5.4, §7.9).

use std::collections::BTreeMap;

use cadmpeg_core::decode::{LimitScope, ResourceDimension, ResourceLimit};

use super::evaluation::{Evaluation, StateBase, StateContent};
use super::read;
use crate::process::state::{ProcessBase, ProcessContent, ProcessState};

/// What a state of one arena rests on.
#[derive(Debug, Clone, Copy)]
pub(crate) enum StateLink {
    /// The state holds no content, and has depth zero.
    Unstored,
    /// The state's base is the state of the arena at this index.
    Within(usize),
    /// The state's base lies outside the arena and has this depth.
    Below(u64),
}

/// The chain of bases of one state.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Chain {
    /// The number of states with content on the chain, this one included and
    /// each counted once.
    pub(crate) depth: u64,
    /// The last state of the arena on the chain. Where the chain returns to
    /// itself, the first state of the cycle that it reaches.
    pub(crate) last: usize,
    /// The state of the arena that this one rests on.
    pub(crate) base: Option<usize>,
    /// Whether the chain returns to itself.
    pub(crate) returns: bool,
}

#[derive(Debug, Clone, Copy)]
enum Mark {
    Unvisited,
    OnPath(usize),
    Walked(Chain),
}

/// The chains of the states of one arena, each state visited once.
#[derive(Debug)]
pub(crate) struct ChainWalk(Vec<Mark>);

impl ChainWalk {
    /// The chains of the arena `states`.
    pub(crate) fn new<T>(states: &[T]) -> Self {
        Self(vec![Mark::Unvisited; states.len()])
    }

    /// The chain of the state at `start`. `link` states what a state rests
    /// on, and is asked once for each state.
    pub(crate) fn chain(
        &mut self,
        start: usize,
        mut link: impl FnMut(usize) -> StateLink,
    ) -> Chain {
        let mut path = Vec::new();
        let mut at = start;
        let mut chain = loop {
            match self.0[at] {
                Mark::Walked(chain) => break chain,
                Mark::OnPath(first) => {
                    let cycle = path.split_off(first);
                    let depth = cadmpeg_core::decode::u64_from_index(cycle.len());
                    let bases = cycle.iter().skip(1).chain(cycle.first()).copied();
                    for (&index, base) in cycle.iter().zip(bases) {
                        self.0[index] = Mark::Walked(Chain {
                            depth,
                            last: index,
                            base: Some(base),
                            returns: true,
                        });
                    }
                }
                Mark::Unvisited => {
                    let depth = match link(at) {
                        StateLink::Within(base) => {
                            self.0[at] = Mark::OnPath(path.len());
                            path.push(at);
                            at = base;
                            continue;
                        }
                        StateLink::Unstored => 0,
                        StateLink::Below(depth) => depth + 1,
                    };
                    self.0[at] = Mark::Walked(Chain {
                        depth,
                        last: at,
                        base: None,
                        returns: false,
                    });
                }
            }
        };
        for index in path.into_iter().rev() {
            chain = Chain {
                depth: chain.depth + 1,
                base: Some(at),
                ..chain
            };
            self.0[index] = Mark::Walked(chain);
            at = index;
        }
        chain
    }
}

/// What a walk of state bases does at a chain that returns to itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cycles {
    /// Refuses the chain.
    Refuse,
    /// Ends the chain there (§2.5, Resource ceilings); part 10 reports it.
    End,
}

/// The chain of each state of one arena, by id. Of two states with one id,
/// the first is the one that a base names.
#[derive(Debug)]
pub(crate) struct ArenaChains<'a> {
    by_id: BTreeMap<&'a str, usize>,
    chains: Vec<(&'a str, Chain)>,
}

impl<'a> ArenaChains<'a> {
    fn new<T>(
        states: &'a [T],
        id: impl Fn(&'a T) -> &'a str,
        link: impl Fn(&'a T, &BTreeMap<&'a str, usize>) -> StateLink,
    ) -> Self {
        let mut by_id = BTreeMap::new();
        for (index, state) in states.iter().enumerate() {
            by_id.entry(id(state)).or_insert(index);
        }
        let mut walk = ChainWalk::new(states);
        let chains = states
            .iter()
            .enumerate()
            .map(|(index, state)| {
                let chain = walk.chain(index, |at| link(&states[at], &by_id));
                (id(state), chain)
            })
            .collect();
        Self { by_id, chains }
    }

    /// The chains of `evaluations`.
    pub(crate) fn of_evaluations(evaluations: &'a [Evaluation]) -> Self {
        Self::new(
            evaluations,
            |evaluation| evaluation.id.as_str(),
            |evaluation, by_id| match &evaluation.content {
                None => StateLink::Unstored,
                Some(StateContent {
                    base: StateBase::Evaluation(base),
                    ..
                }) => within(by_id, base.as_str()),
                Some(_) => StateLink::Below(0),
            },
        )
    }

    /// The chains of `states`, each of which continues through the chain of
    /// the evaluation of `evaluations` that a `ProcessBase::Design` base
    /// names.
    pub(crate) fn of_process_states(
        states: &'a [ProcessState],
        evaluations: &ArenaChains<'_>,
    ) -> Self {
        Self::new(
            states,
            |state| state.id.as_str(),
            |state, by_id| match &state.content {
                None => StateLink::Unstored,
                Some(ProcessContent {
                    base: ProcessBase::State(base),
                    ..
                }) => within(by_id, base.as_str()),
                Some(ProcessContent {
                    base: ProcessBase::Design(StateBase::Evaluation(base)),
                    ..
                }) => StateLink::Below(
                    evaluations
                        .by_id
                        .get(base.as_str())
                        .map_or(0, |&at| evaluations.chains[at].1.depth),
                ),
                Some(ProcessContent {
                    base: ProcessBase::Design(StateBase::Empty | StateBase::Current(_)),
                    ..
                }) => StateLink::Below(0),
            },
        )
    }

    /// Refuses a chain deeper than the ceiling of the read
    /// ([`read::within_state_chain`]), and one that returns to itself where
    /// `cycles` refuses it. `kind` names a state of the arena.
    pub(crate) fn admit(&self, kind: &str, cycles: Cycles) -> Result<(), String> {
        for (_, chain) in &self.chains {
            read::within_state_chain(chain.depth)?;
            if chain.returns && cycles == Cycles::Refuse {
                return Err(format!(
                    "{kind} {} is its own ancestor through its state bases",
                    self.chains[chain.last].0
                ));
            }
        }
        Ok(())
    }

    /// The refusal of the deepest chain past the caller's ceiling `limit`.
    pub(crate) fn refusal(&self, limit: u64) -> Option<ResourceLimit> {
        let deepest = self.chains.iter().map(|(_, chain)| chain.depth).max()?;
        let additional = deepest
            .checked_sub(limit)
            .filter(|additional| *additional > 0)?;
        Some(refusal(limit, additional))
    }

    /// Whether the state `id` is its own ancestor.
    pub(crate) fn is_own_ancestor(&self, id: &str) -> bool {
        self.by_id.get(id).is_some_and(|&at| {
            let (_, chain) = &self.chains[at];
            chain.returns && chain.last == at
        })
    }

    /// The states that are their own ancestors, in order of their ids.
    pub(crate) fn own_ancestors(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.by_id
            .keys()
            .copied()
            .filter(|id| self.is_own_ancestor(id))
    }
}

fn within(by_id: &BTreeMap<&str, usize>, base: &str) -> StateLink {
    by_id
        .get(base)
        .map_or(StateLink::Below(0), |&index| StateLink::Within(index))
}

/// The refusal of a chain of state bases that is `additional` states past the
/// caller's ceiling `limit`: a refusal of the session, and no finding on the
/// document (§2.5).
pub(crate) const fn refusal(limit: u64, additional: u64) -> ResourceLimit {
    ResourceLimit::budget_exceeded(
        ResourceDimension::RecursionDepth,
        limit,
        limit,
        additional,
        "CADIR state base chain depth",
    )
    .with_scope(LimitScope::Session)
}

#[cfg(test)]
mod tests;
