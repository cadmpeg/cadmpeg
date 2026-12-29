// SPDX-License-Identifier: Apache-2.0
//! The tree of bases of a document's stored records. Each record with content
//! rests on the first record of its base's id, or on the bottom its chain
//! ends on: nothing, or the extent of a current state. A walk builds each
//! bottom's state once and visits every record below it in place, so each
//! record's state is its base's state with its delta applied.

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;

use super::state::State;
use crate::design::evaluation::{Evaluation, StateBase, StateDelta};
use crate::design::state_chain::ArenaChains;
use crate::process::state::{ProcessBase, ProcessState};
use crate::queries::design::PositionKey;

#[derive(Clone, Copy)]
pub enum Stored<'a> {
    Evaluation(&'a Evaluation),
    Process(&'a ProcessState),
}

impl<'a> Stored<'a> {
    pub fn delta(self) -> Option<&'a StateDelta> {
        match self {
            Self::Evaluation(evaluation) => {
                evaluation.content.as_ref().map(|content| &content.delta)
            }
            Self::Process(state) => state.content.as_ref().map(|content| &content.delta),
        }
    }

    pub(super) fn id(self) -> &'a str {
        match self {
            Self::Evaluation(evaluation) => evaluation.id.as_str(),
            Self::Process(state) => state.id.as_str(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Bottom<'a> {
    Empty,
    Current(&'a str, PositionKey<'a>),
}

#[derive(Clone, Copy)]
enum Parent<'a> {
    Bottom(Bottom<'a>),
    Record(usize),
}

pub struct Forest<'a> {
    records: Vec<Stored<'a>>,
    checked: Vec<bool>,
    parents: Vec<Option<Parent<'a>>>,
}

impl<'a> Forest<'a> {
    pub fn of_evaluations(evaluations: &'a [Evaluation]) -> Self {
        let parents = evaluation_parents(evaluations, &ArenaChains::of_evaluations(evaluations));
        Self {
            records: evaluations.iter().map(Stored::Evaluation).collect(),
            checked: evaluations
                .iter()
                .map(|evaluation| evaluation.content.is_some())
                .collect(),
            parents,
        }
    }

    pub fn of_process_states(
        evaluations: &'a [Evaluation],
        states: &'a [ProcessState],
        scope: impl Fn(&ProcessState) -> Option<&'a str>,
    ) -> Self {
        let evaluation_chains = ArenaChains::of_evaluations(evaluations);
        let chains = ArenaChains::of_process_states(states, &evaluation_chains);
        let mut parents = evaluation_parents(evaluations, &evaluation_chains);
        let offset = evaluations.len();
        for (at, state) in states.iter().enumerate() {
            let parent = state
                .content
                .as_ref()
                .and_then(|content| match &content.base {
                    ProcessBase::State(_) => chains
                        .base(at)
                        .filter(|&base| states[base].content.is_some())
                        .map(|base| Parent::Record(offset + base)),
                    ProcessBase::Design(StateBase::Empty) => Some(Parent::Bottom(Bottom::Empty)),
                    ProcessBase::Design(StateBase::Current(position)) => {
                        scope(state).map(|scope| {
                            Parent::Bottom(Bottom::Current(scope, PositionKey::of(position)))
                        })
                    }
                    ProcessBase::Design(StateBase::Evaluation(base)) => evaluation_chains
                        .place(base.as_str())
                        .filter(|&base| evaluations[base].content.is_some())
                        .map(Parent::Record),
                });
            parents.push(parent);
        }
        let mut checked = vec![false; evaluations.len()];
        checked.extend(states.iter().map(|state| state.content.is_some()));
        Self {
            records: evaluations
                .iter()
                .map(Stored::Evaluation)
                .chain(states.iter().map(Stored::Process))
                .collect(),
            checked,
            parents,
        }
    }

    pub(super) fn bases(&self, at: usize) -> impl Iterator<Item = Stored<'a>> + '_ {
        let parent = |at: usize| match self.parents.get(at).copied().flatten() {
            Some(Parent::Record(base)) => Some(base),
            _ => None,
        };
        std::iter::successors(parent(at), move |&base| parent(base))
            .take(self.records.len())
            .map(|base| self.records[base])
    }

    fn is_checked(&self, at: usize) -> bool {
        matches!(self.checked.as_slice().get(at), Some(true))
    }

    pub fn walk(
        &self,
        mut bottom: impl FnMut(Bottom<'a>) -> Result<Option<State<'a>>, CodecError>,
        mut visit: impl FnMut(usize, Stored<'a>, &mut State<'a>) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        let (bottoms, children) = self.branches();
        for (below, roots) in bottoms {
            let Some(state) = bottom(below)? else {
                continue;
            };
            self.walk_roots(state, &roots, &children, true, &mut visit)?;
        }
        Ok(())
    }

    pub fn branches(&self) -> (BTreeMap<Bottom<'a>, Vec<usize>>, Vec<Vec<usize>>) {
        let mut needed = self.checked.clone();
        for at in 0..self.records.len() {
            if !self.is_checked(at) {
                continue;
            }
            let mut parent = self.parents[at];
            for _ in 0..self.records.len() {
                let Some(Parent::Record(base)) = parent else {
                    break;
                };
                if needed[base] {
                    break;
                }
                needed[base] = true;
                parent = self.parents[base];
            }
        }
        let mut bottoms: BTreeMap<Bottom<'a>, Vec<usize>> = BTreeMap::new();
        let mut children: Vec<Vec<usize>> = vec![Vec::new(); self.records.len()];
        for (at, parent) in self.parents.iter().enumerate() {
            if !needed[at] {
                continue;
            }
            match parent {
                Some(Parent::Bottom(below)) => bottoms.entry(*below).or_default().push(at),
                Some(Parent::Record(base)) => children[*base].push(at),
                None => {}
            }
        }
        (bottoms, children)
    }

    pub fn walk_dfs<S, M, E>(
        &self,
        state: &mut S,
        roots: &[usize],
        children: &[Vec<usize>],
        mut enter: impl FnMut(&mut S, usize, Stored<'a>) -> Result<M, E>,
        mut leave: impl FnMut(&mut S, M, bool),
    ) -> Result<(), E> {
        enum Step<M> {
            Enter(usize),
            Leave(M),
        }
        let mut entering = roots.len();
        let mut steps: Vec<Step<M>> = roots.iter().copied().rev().map(Step::Enter).collect();
        while let Some(step) = steps.pop() {
            match step {
                Step::Enter(at) => {
                    entering -= 1;
                    let mark = enter(state, at, self.records[at])?;
                    steps.push(Step::Leave(mark));
                    entering += children[at].len();
                    steps.extend(children[at].iter().rev().map(|&child| Step::Enter(child)));
                }
                Step::Leave(mark) => leave(state, mark, entering == 0),
            }
        }
        Ok(())
    }

    pub fn walk_roots(
        &self,
        state: State<'a>,
        roots: &[usize],
        children: &[Vec<usize>],
        last_batch: bool,
        mut visit: impl FnMut(usize, Stored<'a>, &mut State<'a>) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        let independent = state.is_empty() && state.poses.is_empty() && state.names.is_empty();
        let mut state = Some(state);
        self.walk_dfs(
            &mut state,
            roots,
            children,
            |state, at, record| {
                let current = state.as_mut().expect("state present during walk");
                let mark = current.mark();
                visit(at, record, current)?;
                Ok(mark)
            },
            |state, mark, done| {
                if done && (last_batch || independent) {
                    return;
                }
                if mark == 0 && independent {
                    if let Some(current) = state.take() {
                        *state = Some(current.emptied());
                    }
                } else if let Some(current) = state.as_mut() {
                    current.undo(mark);
                }
            },
        )
    }
}

fn evaluation_parents<'a>(
    evaluations: &'a [Evaluation],
    chains: &ArenaChains<'_>,
) -> Vec<Option<Parent<'a>>> {
    evaluations
        .iter()
        .enumerate()
        .map(
            |(at, evaluation)| match &evaluation.content.as_ref()?.base {
                StateBase::Empty => Some(Parent::Bottom(Bottom::Empty)),
                StateBase::Current(position) => Some(Parent::Bottom(Bottom::Current(
                    evaluation.scope.as_str(),
                    PositionKey::of(position),
                ))),
                StateBase::Evaluation(_) => chains
                    .base(at)
                    .filter(|&base| evaluations[base].content.is_some())
                    .map(Parent::Record),
            },
        )
        .collect()
}
