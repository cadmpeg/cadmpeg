// SPDX-License-Identifier: Apache-2.0
//! Edge samples and face meshes computed before the calls that ask for
//! them, and taken by those calls where their inputs match.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;
use std::sync::Arc;

use cadmpeg_core::decode::Forked;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::ids::{EdgeId, FaceId};
use cadmpeg_ir::index::ModelIndex;

use crate::boundary::{EdgeSamples, Sampled};
use crate::face::FaceMesh;
use crate::refusal::Refusal;
use crate::Options;

pub(crate) enum Pending<R> {
    Free(R),
    Forked(Forked<R>),
}

impl<R> Pending<R> {
    fn value(&self) -> &R {
        match self {
            Self::Free(value) => value,
            Self::Forked(forked) => &forked.value,
        }
    }

    fn commit(self, admission: EvaluationAdmission<'_, '_>) -> Option<R> {
        match (self, admission) {
            (Self::Free(value), _) => Some(value),
            (Self::Forked(forked), EvaluationAdmission::Write(context)) => {
                context.commit_fork(&forked).then_some(forked.value)
            }
            (Self::Forked(_), _) => None,
        }
    }
}

pub(crate) struct FaceInputs {
    pub(crate) options: Options,
    pub(crate) edges: Vec<Arc<EdgeSamples>>,
}

impl PartialEq for FaceInputs {
    fn eq(&self, other: &Self) -> bool {
        self.options == other.options
            && self.edges.len() == other.edges.len()
            && self
                .edges
                .iter()
                .zip(&other.edges)
                .all(|(a, b)| Arc::ptr_eq(a, b))
    }
}

impl FaceInputs {
    pub(crate) fn read<'s>(
        index: &ModelIndex<'_>,
        options: Options,
        face: &FaceId,
        sampled: impl Fn(&EdgeId) -> Option<&'s Sampled>,
    ) -> Option<Self> {
        let edges = crate::face::boundary_edges(index, face)
            .into_iter()
            .map(|edge| sampled(&edge.id)?.as_ref().ok().cloned())
            .collect::<Option<_>>()?;
        Some(Self { options, edges })
    }
}

#[derive(Default)]
pub(crate) struct Ahead {
    pub(crate) edges: HashMap<String, ([f64; 2], Pending<Sampled>)>,
    pub(crate) faces: HashMap<String, (FaceInputs, Pending<Result<FaceMesh, Refusal>>)>,
}

impl Ahead {
    pub(crate) fn edge(&self, id: &str) -> Option<&Sampled> {
        self.edges.get(id).map(|(_, sampled)| sampled.value())
    }
}

pub(crate) fn run<T: Sync, R: Send>(
    schedule: Schedule,
    admission: EvaluationAdmission<'_, '_>,
    items: &[T],
    run: impl for<'a> Fn(EvaluationAdmission<'a, 'a>, &T) -> R + Sync,
) -> Vec<Pending<R>> {
    match admission {
        EvaluationAdmission::Write(context) => context
            .fork_each(schedule.workers, items, |context, item| {
                Some(run(EvaluationAdmission::Write(context), item))
            })
            .into_iter()
            .map(Pending::Forked)
            .collect(),
        EvaluationAdmission::Standard => Schedule::at_once(schedule.workers)
            .map(items.len(), |at| {
                Pending::Free(run(EvaluationAdmission::Standard, &items[at]))
            }),
        _ => Vec::new(),
    }
}

pub(crate) fn take_or_run<T: Sync, R: Send>(
    schedule: Schedule,
    admission: EvaluationAdmission<'_, '_>,
    items: &[T],
    early: Vec<Option<Pending<R>>>,
    run: impl for<'a> Fn(EvaluationAdmission<'a, 'a>, &T) -> R + Sync,
) -> Vec<R> {
    let mut done = Vec::with_capacity(items.len());
    let mut early = early.into_iter().peekable();
    while done.len() < items.len() {
        let start = done.len();
        let mut missed = 0_usize;
        while early.next_if(Option::is_none).is_some() {
            if let Some(next) = missed.checked_add(1) {
                missed = next;
            }
        }
        if missed > 0 {
            let Some(tail) = items.get(start..) else {
                break;
            };
            let take = missed.min(tail.len());
            let missed = &tail[..take];
            done.extend(crate::ordered::map(schedule, admission, missed, &run));
            continue;
        }
        let taken = early
            .next()
            .flatten()
            .and_then(|early| early.commit(admission));
        match taken {
            Some(result) => done.push(result),
            None => done.extend(crate::ordered::map(
                schedule,
                admission,
                &items[start..=start],
                &run,
            )),
        }
    }
    done
}
