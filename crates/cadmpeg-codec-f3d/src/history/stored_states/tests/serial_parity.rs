// SPDX-License-Identifier: Apache-2.0
//! A walk on several workers hands its sink what the walk on one worker
//! hands it: the walk asks the sink whether it is done once before each
//! physical state, never between the wants of one state, and no worker steps
//! across a state that two physical states store.

use std::collections::BTreeSet;

use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_core::decode::test_support::ResourceUsage;
use cadmpeg_core::decode::{DecodePolicy, ResourceLimit, WorkBudget};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::units::Tolerances;

use super::super::{
    full_outcomes_fit, parallel_wave_plan, segment_size, HeadBodies, Sink, StateReader,
    StateRecords, Want, MAX_STATE_WORK,
};
use super::{blob, head_bodies_and_states, read_targets};
use crate::test_support::history_stream::DesignScale;

/// A consumed body key that no head holds: its want reads as the plain one.
const UNHELD_KEY: u64 = 999;

static NO_KEYS: BTreeSet<u64> = BTreeSet::new();

fn held(current: &BTreeSet<BodyId>) -> HeadBodies<'_> {
    HeadBodies {
        prefix: "",
        current,
        keys: &NO_KEYS,
        ordinal_keys: false,
        null_keys: false,
        unnamed: false,
        unconsumed: &NO_KEYS,
    }
}

fn active_count(bytes: &[u8]) -> i64 {
    crate::test_support::with_decode_context(|ctx| {
        crate::history::decode_unbound(ctx, bytes, "history", RefWidth::Eight, 0, 1)
            .expect("the history frames")
            .expect("the history decodes")
            .1
            .active_count
    })
}

/// The plain want of each state, and a second want of each state after the
/// first one below the head. In walk order the wants after the head are the
/// first state's, then two of each later state: a cut after an even number
/// of them falls between the two wants of one physical state.
fn paired_wants(bytes: &[u8]) -> (BTreeSet<BodyId>, BTreeSet<Want>) {
    let (current, plain) = head_bodies_and_states(bytes);
    let mut wanted = plain.clone();
    for want in plain.iter().rev().skip(2) {
        wanted.insert(Want {
            state: want.state,
            consumed: BTreeSet::from([UNHELD_KEY]),
        });
    }
    (current, wanted)
}

type Taken = Vec<(Want, Result<(), String>, usize)>;

/// Takes `left` states, then uses no more.
struct Taking<'w> {
    left: usize,
    work: &'w WorkBudget,
    taken: Taken,
}

impl Sink for Taking<'_> {
    fn head(&mut self, _: cadmpeg_ir::document::Topology, _: u64) {}

    fn state(&mut self, want: &Want, records: Result<StateRecords, String>) {
        self.taken
            .push((want.clone(), records.map(drop), self.work.consumed()));
        self.left = self.left.saturating_sub(1);
    }

    fn done(&self) -> bool {
        self.left == 0
    }
}

type Walk = (
    Result<(), String>,
    Taken,
    usize,
    ResourceUsage,
    Option<ResourceLimit>,
);

fn walk(
    bytes: &[u8],
    (current, wanted): (&BTreeSet<BodyId>, &BTreeSet<Want>),
    workers: usize,
    left: usize,
    work: usize,
) -> Walk {
    crate::test_support::with_decode_policy(&DecodePolicy::default(), |ctx| {
        let reader = StateReader::new(Tolerances::default(), work);
        let mut sink = Taking {
            left,
            work: &reader.work,
            taken: Vec::new(),
        };
        let read = reader
            .read_with_workers(
                ctx,
                &blob(bytes),
                &held(current),
                wanted,
                &mut sink,
                workers,
            )
            .expect("no ceiling")
            .map(drop);
        (
            read,
            sink.taken,
            reader.work.consumed(),
            ctx.usage(),
            ctx.resource_refusal(),
        )
    })
}

/// Walks with a sink that is done after the first want of a physical state
/// whose second want the parallel walk reads after a cut of `cut` items, and
/// checks that each worker count hands over what one worker hands over.
fn assert_cut_parity(
    bytes: &[u8],
    wants: (&BTreeSet<BodyId>, &BTreeSet<Want>),
    cut: usize,
    workers: usize,
) {
    assert!(
        cut.is_multiple_of(2),
        "a cut between the two wants of a state"
    );
    let left = 1 + cut;
    let serial = walk(bytes, wants, 1, left, MAX_STATE_WORK);
    let taken = &serial.1;
    assert_eq!(taken.len(), left + 1, "the walk takes the second want too");
    assert_eq!(taken[left - 1].0.state, taken[left].0.state);
    assert_eq!(
        walk(bytes, wants, workers, left, MAX_STATE_WORK),
        serial,
        "{workers} workers, cut after {cut} items"
    );
}

#[test]
fn a_parallel_walk_hands_over_each_want_of_the_state_at_which_its_sink_is_done() {
    let bytes = DesignScale {
        states: 60,
        bodies: 60,
        faces_per_body: 1,
        updates_per_state: 2,
    }
    .history_smbh();
    let (current, wanted) = paired_wants(&bytes);
    let active = active_count(&bytes);
    let items = wanted.len() - 1;
    let mut wave_cuts = 0;
    for workers in [2, 4, 16] {
        let (wave_width, min_wants) = parallel_wave_plan(active, workers, false);
        assert!(wave_width > 1 && min_wants.is_some_and(|min| wanted.len() >= min));
        let wave_width = wave_width.max(2);
        let segment = segment_size(wanted.len(), wave_width);
        assert_cut_parity(&bytes, (&current, &wanted), segment, workers);
        let wave = segment * wave_width;
        if wave < items {
            wave_cuts += 1;
            assert_cut_parity(&bytes, (&current, &wanted), wave, workers);
        }
    }
    assert!(wave_cuts > 0, "a cut between two waves");
}

#[test]
fn a_walk_on_sixteen_workers_hands_over_each_want_of_a_state_that_two_waves_read() {
    let bytes = DesignScale {
        states: 200,
        bodies: 200,
        faces_per_body: 1,
        updates_per_state: 2,
    }
    .history_smbh();
    let (current, wanted) = paired_wants(&bytes);
    let workers = 16;
    let (wave_width, min_wants) = parallel_wave_plan(active_count(&bytes), workers, false);
    assert_eq!(wave_width, workers);
    assert!(min_wants.is_some_and(|min| wanted.len() >= min));
    let wave = segment_size(wanted.len(), wave_width) * wave_width;
    assert!(wave < wanted.len() - 1, "the wants take two waves");
    assert_cut_parity(&bytes, (&current, &wanted), wave, workers);
}

#[test]
fn a_parallel_walk_that_replays_its_wave_serially_hands_over_each_want_of_the_last_state() {
    let scale = DesignScale {
        states: 55,
        bodies: 55,
        faces_per_body: 12,
        updates_per_state: 2,
    };
    let bytes = scale.history_smbh();
    let (current, wanted) = paired_wants(&bytes);
    let active = active_count(&bytes);
    assert!(active > 10_000);
    let workers = 16;
    let (wave_width, min_wants) = parallel_wave_plan(active, workers, false);
    assert!(wave_width > 1 && min_wants.is_some_and(|min| wanted.len() >= min));
    let segment = segment_size(wanted.len(), wave_width);
    let wave_items = (segment * wave_width).min(wanted.len() - 1);
    assert!(
        !full_outcomes_fit(active, wave_items),
        "the outcomes of the first wave do not fit: it replays serially"
    );
    for cut in [2, segment] {
        assert_cut_parity(&bytes, (&current, &wanted), cut, workers);
    }
}

#[test]
fn a_parallel_walk_refuses_the_want_past_the_work_bound_at_the_state_at_which_its_sink_is_done() {
    let bytes = DesignScale {
        states: 60,
        bodies: 60,
        faces_per_body: 1,
        updates_per_state: 2,
    }
    .history_smbh();
    let (current, wanted) = paired_wants(&bytes);
    let wants = (&current, &wanted);
    // The head's want, the first state's, then the two wants of one state.
    let (first, second) = (2, 3);
    let probe = walk(&bytes, wants, 1, usize::MAX, MAX_STATE_WORK);
    let taken = &probe.1;
    assert_eq!(taken[first].0.state, taken[second].0.state);
    assert!(taken[first].2 < taken[second].2, "each want takes work");
    let work = taken[second].2 - 1;
    let serial = walk(&bytes, wants, 1, first + 1, work);
    assert_eq!(serial.1.len(), second + 1);
    assert_eq!(serial.1[second].1, Err(super::super::WORK_BOUND.to_owned()));
    for workers in [2, 4, 16] {
        assert_eq!(
            walk(&bytes, wants, workers, first + 1, work),
            serial,
            "{workers} workers"
        );
    }
}

/// Stores the state id `to` in the `delta_state` record that stores `from`.
fn restate(bytes: &mut [u8], from: i64, to: i64) {
    const MARKER: &[u8] = b"\x0d\x0bdelta_state";
    const LONG: usize = 1 + size_of::<i64>();
    let at = bytes
        .windows(MARKER.len())
        .enumerate()
        .filter(|(_, window)| *window == MARKER)
        .map(|(at, _)| at + MARKER.len() + 1)
        .find(|&at| bytes[at..at + LONG - 1] == from.to_le_bytes())
        .expect("the state record");
    bytes[at..at + LONG - 1].copy_from_slice(&to.to_le_bytes());
}

#[test]
fn no_worker_steps_from_a_state_that_two_physical_states_store() {
    use crate::design_v11::states::steps::Change;

    let scale = DesignScale {
        states: 68,
        bodies: 68,
        faces_per_body: 1,
        updates_per_state: 2,
    };
    let mut bytes = scale.history_smbh();
    // The walk reads the head, 68, 68 again, then 66: the state that the
    // first 68 steps into changes rows that 66 keeps from the second 68.
    let head = i64::try_from(scale.states).expect("state count") + 1;
    let repeated = head - 1;
    restate(&mut bytes, repeated - 1, repeated);
    let (current, wanted) = head_bodies_and_states(&bytes);
    assert!(wanted.iter().all(|want| want.state != repeated - 1));
    let targets: Vec<Option<Want>> = wanted.iter().rev().cloned().map(Some).collect();
    assert_eq!(
        targets[..3]
            .iter()
            .map(|want| want.as_ref().map(|want| want.state))
            .collect::<Vec<_>>(),
        [Some(head), Some(repeated), Some(repeated - 2)]
    );
    let run = |workers| read_targets(&bytes, &current, &wanted, &targets, workers, MAX_STATE_WORK);
    let serial = run(1);
    let steps = serial.0.as_ref().expect("history read");
    assert_eq!(steps.changes.len(), targets.len() - 1);
    let Change::Stepped(delta, _) = &steps.changes[1] else {
        panic!("the step past the repeated state fails");
    };
    assert!(!delta.records.edges.is_empty());
    for workers in [2, 4, 16] {
        assert!(run(workers) == serial, "{workers} workers");
    }
}
