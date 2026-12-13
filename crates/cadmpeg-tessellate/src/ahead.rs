// SPDX-License-Identifier: Apache-2.0
//! Edge samples and face meshes computed before the calls that ask for
//! them, and taken by those calls where their inputs match.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use cadmpeg_core::decode::Forked;
use cadmpeg_core::parallelism::{Ordered, Schedule};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::ids::{EdgeId, FaceId};
use cadmpeg_ir::index::ModelIndex;

use crate::boundary::{EdgeSamples, Sampled};
use crate::face::{FaceMesh, Refusal};
use crate::Options;

/// A result computed ahead, before the session admits its evaluations.
pub(crate) enum Pending<R> {
    /// Computed with no write session.
    Free(R),
    /// Computed on a fork of the write session.
    Forked(Forked<R>),
}

impl<R> Pending<R> {
    fn value(&self) -> &R {
        match self {
            Self::Free(value) => value,
            Self::Forked(forked) => &forked.value,
        }
    }

    /// The result, where `admission` admits its evaluations now.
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

/// What the mesh of one face reads besides the model: its options and the
/// samples of its boundary edges, in [`crate::face::boundary_edges`] order.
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
    /// The inputs of `face` under `options`, with each boundary edge's
    /// samples from `sampled`. `None` where an edge has no samples.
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

/// The edge samples and face meshes of one
/// [`crate::Tessellator::mesh_ahead`] call that no later call has taken.
#[derive(Default)]
pub(crate) struct Ahead {
    /// Samples by edge identity, with the chord and angle limits they meet.
    pub(crate) edges: HashMap<String, ([f64; 2], Pending<Sampled>)>,
    /// Meshes by face identity, with the inputs they read.
    pub(crate) faces: HashMap<String, (FaceInputs, Pending<Result<FaceMesh, Refusal>>)>,
}

impl Ahead {
    /// The samples of edge `id`, whatever their limits.
    pub(crate) fn edge(&self, id: &str) -> Option<&Sampled> {
        self.edges.get(id).map(|(_, sampled)| sampled.value())
    }
}

/// `run` of each of `items` before the calls that ask for them, on the
/// worker threads of `schedule`: on forks of a write session, or under
/// standard admission. The results of the longest prefix of `items` that
/// ran; none under any other admission.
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
        EvaluationAdmission::Standard => {
            let standard = |at: usize| run(EvaluationAdmission::Standard, &items[at]);
            let Ordered {
                mut serial,
                parallel,
            } = Schedule {
                serial_span: Duration::ZERO,
                ..schedule
            }
            .ordered(items.len(), standard, || Some(()), |(), at| standard(at));
            serial.extend(parallel);
            serial.into_iter().map(Pending::Free).collect()
        }
        _ => Vec::new(),
    }
}

/// `run` of each of `items`, in order, as [`crate::ordered::map`] gives
/// them, taking the result of an item from `early` where it holds one that
/// `admission` admits at that item's turn.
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
        let mut missed = 0;
        while early.next_if(Option::is_none).is_some() {
            missed += 1;
        }
        if missed > 0 {
            let missed = &items[start..(start + missed).min(items.len())];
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
