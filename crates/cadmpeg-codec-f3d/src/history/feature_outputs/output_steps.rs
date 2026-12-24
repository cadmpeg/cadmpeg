// SPDX-License-Identifier: Apache-2.0
//! The bodies that each output state of one history changes.

use crate::history::body_closures::{
    bodies_touching, changed_topology_family_refs, EntityBodyCache,
};
use crate::history_records::archive::KEEP_MATERIALIZED_MAX_STATES;
use crate::history_records::chain::checkpoint_spacing;
use crate::history_records::fast_map::FastSet;
use crate::history_records::{
    AsmHistoricalTopology, AsmHistoricalTransition, AsmHistory, AsmTopologyScope,
};
use cadmpeg_core::parallelism::Schedule;
use std::collections::HashMap;
use std::sync::{Condvar, Mutex, PoisonError};

/// A state number and the bodies that its transition changes.
type StateOutput = (i64, Vec<i64>);

/// The states of one history that a walk visits, oldest first.
#[derive(Clone, Copy)]
struct OutputOrder<'a> {
    order: &'a [usize],
    by_node: &'a HashMap<i64, usize>,
    output_states: &'a FastSet<i64>,
}

impl OutputOrder<'_> {
    fn is_output(&self, history: &AsmHistory, position: usize) -> bool {
        self.order.get(position).is_some_and(|&index| {
            self.output_states
                .contains(&history.states()[index].state_id)
        })
    }

    /// The predecessor of a state and the transition from it, when the node
    /// link and the transition name the same predecessor.
    fn link<'h>(
        &self,
        history: &'h AsmHistory,
        index: usize,
    ) -> Option<(Option<usize>, &'h AsmHistoricalTransition)> {
        let state = &history.states()[index];
        let previous = match state.next_ref {
            Some(node) => Some(*self.by_node.get(&node)?),
            None => None,
        };
        let transition = state.transition.as_ref()?;
        (transition.previous_state_id == previous.map(|index| history.states()[index].state_id))
            .then_some((previous, transition))
    }
}

/// The bodies that each step of a walk changes.
struct OutputWalk<'a> {
    states: OutputOrder<'a>,
    /// The body closures at the state that the walk visited last.
    closures: Option<(usize, EntityBodyCache)>,
    /// The bodies that lose an entity in the step after the given state.
    losing: Option<(usize, Option<Vec<i64>>)>,
}

impl<'a> OutputWalk<'a> {
    fn new(states: OutputOrder<'a>) -> Self {
        Self {
            states,
            closures: None,
            losing: None,
        }
    }

    /// The bodies of the predecessor from which the step to the output state
    /// at `position` deletes an entity. `held` is a topology that the caller
    /// holds, with its state.
    fn losing_bodies(
        &mut self,
        history: &AsmHistory,
        position: usize,
        held: Option<&(usize, AsmHistoricalTopology)>,
    ) -> Option<Vec<i64>> {
        let losing = self.losing.take();
        if !self.states.is_output(history, position) {
            return None;
        }
        let (previous, transition) = self.states.link(history, self.states.order[position])?;
        let previous = previous?;
        if let Some((_, bodies)) = losing.filter(|(before, _)| *before == previous) {
            return bodies;
        }
        let deleted = changed_topology_family_refs(&transition.topology, true);
        self.closures
            .as_ref()
            .filter(|(at, _)| *at == previous)
            .and_then(|(_, closures)| closures.bodies_touching(&[&deleted]))
            .or_else(|| {
                held.filter(|(at, _)| *at == previous)
                    .and_then(|(_, topology)| bodies_touching(topology, &[&deleted]))
            })
            .or_else(|| {
                bodies_touching(
                    &*history.topology(&history.states()[previous])?,
                    &[&deleted],
                )
            })
            .and_then(|touched| touched.into_iter().next())
    }

    /// Moves the walk to a state that needs no output, or forgets the
    /// closures when they are not those of its predecessor.
    fn pass(
        &mut self,
        previous: Option<usize>,
        index: usize,
        transition: &AsmHistoricalTransition,
        topology: &AsmHistoricalTopology,
    ) {
        self.losing = None;
        self.closures = self
            .closures
            .take()
            .filter(|(at, _)| Some(*at) == previous)
            .map(|(_, mut closures)| {
                closures.advance(transition, topology);
                (index, closures)
            });
    }

    /// Moves the walk to the state at `position` and gives the bodies that
    /// the step changes when that state is an output state. `losing` is the
    /// result of [`Self::losing_bodies`] for the same position.
    fn step(
        &mut self,
        history: &AsmHistory,
        position: usize,
        losing: Option<Vec<i64>>,
        topology: &AsmHistoricalTopology,
    ) -> Option<StateOutput> {
        let index = self.states.order[position];
        let (previous, transition) = self.states.link(history, index)?;
        self.pass(previous, index, transition, topology);
        let (_, closures) = self
            .closures
            .get_or_insert_with(|| (index, EntityBodyCache::from_topology(topology)));
        if !self.states.is_output(history, position) {
            return None;
        }
        let deleted_next = self
            .states
            .order
            .get(position + 1)
            .map(|&next| &history.states()[next])
            .filter(|next| {
                next.next_ref
                    .and_then(|node| self.states.by_node.get(&node))
                    == Some(&index)
            })
            .and_then(|next| next.transition.as_ref())
            .map(|next| changed_topology_family_refs(&next.topology, true))
            .unwrap_or_default();
        let changed = changed_topology_family_refs(&transition.topology, false);
        let queries: [&[i64]; 2] = [&changed, &deleted_next];
        let touched = closures
            .bodies_touching(&queries)
            .or_else(|| bodies_touching(topology, &queries))
            .and_then(|touched| <[_; 2]>::try_from(touched).ok());
        let Some([mut bodies, losing_next]) = touched else {
            self.losing = Some((index, None));
            return None;
        };
        self.losing = Some((index, Some(losing_next)));
        if previous.is_some() {
            bodies.extend(losing?);
            bodies.sort_unstable();
            bodies.dedup();
        }
        Some((history.states()[index].state_id, bodies))
    }
}

/// The bodies that each state of `output_states` changes, oldest first.
/// `workers` is the number of threads that the history can use.
pub(super) fn output_bodies(
    history: &mut AsmHistory,
    output_states: &FastSet<i64>,
    workers: usize,
) -> Vec<StateOutput> {
    let by_node = history
        .states()
        .iter()
        .enumerate()
        .map(|(index, state)| (state.node_index, index))
        .collect::<HashMap<_, _>>();
    if by_node.len() != history.states().len() {
        return Vec::new();
    }
    let order = history
        .states_oldest_first()
        .unwrap_or_else(|| (0..history.states().len()).collect());
    let states = OutputOrder {
        order: &order,
        by_node: &by_node,
        output_states,
    };
    if order.len() >= 64 && workers > 1 {
        chunked_outputs(history, states, workers)
    } else {
        serial_outputs(history, states)
    }
}

/// Walks the history on this thread with the topologies that it holds.
fn serial_outputs(history: &mut AsmHistory, states: OutputOrder<'_>) -> Vec<StateOutput> {
    let keep_materialized = history.states().len() <= KEEP_MATERIALIZED_MAX_STATES;
    let mut walk = OutputWalk::new(states);
    let mut outputs = Vec::new();
    for (position, &index) in states.order.iter().enumerate() {
        let losing = walk.losing_bodies(history, position, None);
        history.advance_topology(index);
        outputs.extend(
            history
                .topology(&history.states()[index])
                .and_then(|topology| walk.step(history, position, losing, &topology)),
        );
        if !keep_materialized {
            history.retain_topology_and_checkpoints(index, position);
        }
    }
    outputs
}

/// Walks chunks of the history on several threads. Each chunk starts from a
/// checkpoint and moves its own topology.
fn chunked_outputs(
    history: &AsmHistory,
    states: OutputOrder<'_>,
    workers: usize,
) -> Vec<StateOutput> {
    let len = states.order.len();
    let chunk_count = workers.min(8).min(len / 16).max(1);
    let chunk_len = len.div_ceil(chunk_count);
    let spacing = checkpoint_spacing(history.states().len());
    let needs_warm = !history.has_checkpoints_through(len - 1);
    let ready = (
        Mutex::new(if needs_warm { None } else { Some(usize::MAX) }),
        Condvar::new(),
    );
    crate::scoped::scope(|scope| {
        let producer = needs_warm.then(|| {
            scope.spawn(|| {
                history.warm_checkpoints_streaming(len - 1, |bucket| {
                    let (lock, cvar) = &ready;
                    let mut cur = lock.lock().unwrap_or_else(PoisonError::into_inner);
                    *cur = Some(cur.map_or(bucket, |prev| prev.max(bucket)));
                    cvar.notify_all();
                });
            })
        });
        let chunks = Schedule::at_once(cadmpeg_core::parallelism()).map(chunk_count, |chunk| {
            let start = chunk * chunk_len;
            let end = ((chunk + 1) * chunk_len).min(len);
            if start >= end {
                return Vec::new();
            }
            let needed = start / spacing.max(1);
            if needed > 0 {
                let (lock, cvar) = &ready;
                let mut cur = lock.lock().unwrap_or_else(PoisonError::into_inner);
                while cur.is_none_or(|bucket| bucket < needed) {
                    cur = cvar.wait(cur).unwrap_or_else(PoisonError::into_inner);
                }
            }
            chunk_outputs(history, states, start..end)
        });
        if let Some(handle) = producer {
            drop(handle.join());
        }
        chunks.into_iter().flatten().collect()
    })
}

fn chunk_outputs(
    history: &AsmHistory,
    states: OutputOrder<'_>,
    positions: std::ops::Range<usize>,
) -> Vec<StateOutput> {
    let retained_only = history.topology_scope == AsmTopologyScope::Retained;
    let mut walk = OutputWalk::new(states);
    let mut held: Option<(usize, AsmHistoricalTopology)> = None;
    let mut outputs = Vec::new();
    for position in positions {
        let index = states.order[position];
        let losing = walk.losing_bodies(history, position, held.as_ref());
        let link = states.link(history, index);
        let advanced = match (&mut held, link) {
            (Some((at, topology)), Some((previous, transition))) if previous == Some(*at) => {
                let advanced = transition
                    .apply_topology_without_envelopes(topology)
                    .is_ok();
                if advanced {
                    *at = index;
                }
                advanced
            }
            _ => false,
        };
        if !states.is_output(history, position) && !states.is_output(history, position + 1) {
            match (&held, link) {
                (Some((_, topology)), Some((previous, transition))) if advanced => {
                    walk.pass(previous, index, transition, topology);
                }
                _ => {
                    held = None;
                    walk = OutputWalk::new(states);
                }
            }
            continue;
        }
        if link.is_none() {
            continue;
        }
        if !advanced {
            held = history
                .topology(&history.states()[index])
                .map(|topology| (index, (*topology).clone()));
        }
        outputs.extend(
            held.as_ref()
                .filter(|(_, topology)| !retained_only || topology.has_retained_rows())
                .and_then(|(_, topology)| walk.step(history, position, losing, topology)),
        );
    }
    outputs
}
