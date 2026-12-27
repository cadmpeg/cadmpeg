// SPDX-License-Identifier: Apache-2.0
//! The chains of state bases of the evaluations and the process states, and
//! their depth (§2.5, §5.4, §7.9).

use std::collections::BTreeMap;

use cadmpeg_core::decode::{LimitScope, ResourceDimension, ResourceLimit};

use super::evaluation::{Evaluation, StateBase, StateContent};
use super::read;
use crate::process::state::{ProcessBase, ProcessContent, ProcessState};

#[derive(Debug, Clone, Copy)]
pub(crate) enum StateLink {
    Unstored,
    Within(usize),
    Below(u64),
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Chain {
    pub(crate) depth: u64,
    pub(crate) last: usize,
    pub(crate) base: Option<usize>,
    pub(crate) returns: bool,
}

#[derive(Debug, Clone, Copy)]
enum Mark {
    Unvisited,
    OnPath(usize),
    Walked(Chain),
}

#[derive(Debug)]
pub(crate) struct ChainWalk(Vec<Mark>);

impl ChainWalk {
    pub(crate) fn new<T>(states: &[T]) -> Self {
        Self(vec![Mark::Unvisited; states.len()])
    }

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cycles {
    Refuse,
    /// Ends the chain there (§2.5, Resource ceilings); part 10 reports it.
    End,
}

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

    /// The place of the first state of id `id`, the one that a base names.
    pub(crate) fn place(&self, id: &str) -> Option<usize> {
        self.by_id.get(id).copied()
    }

    fn down(&self, at: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(Some(at), |&at| self.chains[at].1.base).take(self.chains.len())
    }

    /// The state that the base of the state at `at` names. A repeated state
    /// whose bases lead to the first state of its own id has no base.
    pub(crate) fn base(&self, at: usize) -> Option<usize> {
        let (id, chain) = self.chains[at];
        let first = self.place(id)?;
        let repeats = first != at && self.down(at).skip(1).any(|base| base == first);
        chain.base.filter(|_| !repeats)
    }

    /// The state at `at` and its bases in turn. `None` where they return to
    /// themselves.
    pub(crate) fn path(&self, at: usize) -> Option<Vec<usize>> {
        (!self.chains[at].1.returns).then(|| self.down(at).collect())
    }

    /// Every state, each after its base.
    pub(crate) fn bases_first(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.chains.len()).collect();
        order.sort_by_key(|&at| self.chains[at].1.depth);
        order
    }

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

    pub(crate) fn refusal(&self, limit: u64) -> Option<ResourceLimit> {
        let deepest = self.chains.iter().map(|(_, chain)| chain.depth).max()?;
        let additional = deepest
            .checked_sub(limit)
            .filter(|additional| *additional > 0)?;
        Some(refusal(limit, additional))
    }

    pub(crate) fn is_own_ancestor(&self, id: &str) -> bool {
        self.by_id.get(id).is_some_and(|&at| {
            let (_, chain) = &self.chains[at];
            chain.returns && chain.last == at
        })
    }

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
