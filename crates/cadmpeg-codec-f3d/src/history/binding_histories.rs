// SPDX-License-Identifier: Apache-2.0
//! Binding histories and oldest-first state visits.

use crate::history_records::{AsmDeltaState, AsmHistory};

/// History access for a pass that visits states oldest first.
pub(crate) enum BindingHistories<'a> {
    /// Keep only the visited state materialized between visits, advancing the
    /// previous visit's materialization to it. A visit reads the visited
    /// state or newer ones.
    Release(&'a mut [AsmHistory]),
    /// Leave materializations in place for a caller that holds the histories
    /// shared.
    Shared(&'a [AsmHistory]),
}

impl BindingHistories<'_> {
    pub(super) fn get(&self) -> &[AsmHistory] {
        match self {
            Self::Release(histories) => histories,
            Self::Shared(histories) => histories,
        }
    }

    pub(super) fn reborrow(&mut self) -> BindingHistories<'_> {
        match self {
            Self::Release(histories) => BindingHistories::Release(histories),
            Self::Shared(histories) => BindingHistories::Shared(histories),
        }
    }

    pub(super) fn advance(&mut self, history_index: usize, state_index: usize) {
        if let Self::Release(histories) = self {
            if let Some(history) = histories.get_mut(history_index) {
                history.advance_topology(state_index);
            }
        }
    }

    pub(super) fn retain(&mut self, history_index: usize, state_index: usize) {
        if let Self::Release(histories) = self {
            if let Some(history) = histories.get_mut(history_index) {
                history.retain_topology(state_index);
            }
        }
    }
}

use crate::history_records::fast_map::FastMap;
use crate::records::feature::scope::DesignParameterScope;

pub(super) fn scope_index(
    scopes: &[DesignParameterScope],
) -> FastMap<(Option<&str>, u32), Option<&DesignParameterScope>> {
    let mut index = FastMap::default();
    for scope in scopes {
        index
            .entry((crate::ids::native_stream(&scope.id), scope.record_index))
            .and_modify(|value| *value = None)
            .or_insert(Some(scope));
    }
    index
}

#[cfg(test)]
pub(super) fn visit_histories_parallel<J: Send, R: Send + Default>(
    histories: BindingHistories<'_>,
    mut jobs: Vec<(usize, usize, J)>,
    independent: bool,
    visit: impl Fn(&[AsmHistory], usize, usize, Vec<J>, &mut R) + Sync,
) -> Vec<R> {
    let run = |histories, jobs| {
        let mut result = R::default();
        visit_state_groups_oldest_first(histories, jobs, |all, h, s, group| {
            visit(all, h, s, group, &mut result);
        });
        result
    };
    let workers = cadmpeg_core::parallelism();
    if let BindingHistories::Shared(all) = histories {
        if independent && workers > 1 && jobs.len() > 1 {
            const CHUNK_SPACING: usize = 32;
            let mut orders = FastMap::default();
            let mut ranked = jobs
                .drain(..)
                .map(|(history_index, state_index, job)| {
                    let order = orders.entry(history_index).or_insert_with(|| {
                        all.get(history_index)
                            .and_then(AsmHistory::states_oldest_first)
                            .unwrap_or_default()
                            .into_iter()
                            .enumerate()
                            .map(|(rank, index)| (index, rank))
                            .collect::<FastMap<_, _>>()
                    });
                    let pos = order.get(&state_index).copied();
                    (history_index, pos, state_index, job)
                })
                .collect::<Vec<_>>();
            ranked.sort_by_key(|&(h, pos, state_index, _)| (h, pos.is_none(), pos, state_index));

            let mut chunks: Vec<Vec<(usize, usize, J)>> = Vec::new();
            let mut checkpoint_warm: FastMap<usize, usize> = FastMap::default();
            let mut current_key: Option<(usize, usize)> = None;
            for (h, pos, state_index, job) in ranked {
                let bucket = match pos {
                    Some(rank) => {
                        let history_len = all.get(h).map_or(0, |hist| hist.states().len());
                        if history_len > CHUNK_SPACING {
                            if rank > 0 {
                                checkpoint_warm
                                    .entry(h)
                                    .and_modify(|max_rank| *max_rank = (*max_rank).max(rank))
                                    .or_insert(rank);
                            }
                            rank / CHUNK_SPACING
                        } else {
                            0
                        }
                    }
                    None => usize::MAX,
                };
                if current_key != Some((h, bucket)) {
                    chunks.push(Vec::new());
                    current_key = Some((h, bucket));
                }
                if let Some(chunk) = chunks.last_mut() {
                    chunk.push((h, state_index, job));
                }
            }
            if chunks.len() > 1 {
                for (h, max_rank) in checkpoint_warm {
                    if let Some(history) = all.get(h) {
                        if history.states().len()
                            > crate::history_records::archive::KEEP_MATERIALIZED_MAX_STATES
                        {
                            let ckpt_rank = (max_rank / CHUNK_SPACING) * CHUNK_SPACING;
                            if let Some(order) = history.states_oldest_first() {
                                if let Some(&idx) = order.get(ckpt_rank) {
                                    drop(history.topology(&history.states()[idx]));
                                }
                            }
                        }
                    }
                }
                let chunks = chunks
                    .into_iter()
                    .map(std::sync::Mutex::new)
                    .collect::<Vec<_>>();
                return crate::scoped::ordered(chunks.len(), |i| {
                    let chunk = std::mem::take(
                        &mut *chunks[i]
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner),
                    );
                    let mut result = R::default();
                    visit_state_groups_oldest_first(
                        BindingHistories::Shared(all),
                        chunk,
                        |all, h, s, group| {
                            visit(all, h, s, group, &mut result);
                        },
                    );
                    result
                });
            }
            jobs = chunks.into_iter().flatten().collect();
        }
    }
    vec![run(histories, jobs)]
}

type TopologyChunk<J> = Vec<(usize, usize, J)>;

struct PlannedTopologyChunks<J> {
    chunks: Vec<TopologyChunk<J>>,
    chunk_buckets: Vec<usize>,
    checkpoint_warm: FastMap<usize, usize>,
    max_history_len: usize,
}

fn plan_topology_chunks<J>(
    all: &[AsmHistory],
    mut jobs: Vec<(usize, usize, J)>,
) -> PlannedTopologyChunks<J> {
    let mut orders = FastMap::default();
    let mut ranked = jobs
        .drain(..)
        .map(|(history_index, state_index, job)| {
            let order = orders.entry(history_index).or_insert_with(|| {
                all.get(history_index)
                    .and_then(AsmHistory::states_oldest_first)
                    .unwrap_or_default()
                    .into_iter()
                    .enumerate()
                    .map(|(rank, index)| (index, rank))
                    .collect::<FastMap<_, _>>()
            });
            let pos = order.get(&state_index).copied();
            (history_index, pos, state_index, job)
        })
        .collect::<Vec<_>>();
    ranked.sort_by_key(|&(h, pos, state_index, _)| (h, pos.is_none(), pos, state_index));

    let mut chunks: Vec<TopologyChunk<J>> = Vec::new();
    let mut chunk_buckets: Vec<usize> = Vec::new();
    let mut checkpoint_warm: FastMap<usize, usize> = FastMap::default();
    let mut current_key: Option<(usize, usize)> = None;
    let mut max_history_len = 0usize;
    for (h, pos, state_index, job) in ranked {
        let history_len = all.get(h).map_or(0, |hist| hist.states().len());
        max_history_len = max_history_len.max(history_len);
        let spacing = crate::history_records::chain::checkpoint_spacing(history_len);
        let bucket = match pos {
            Some(rank) => {
                if history_len > spacing {
                    if rank > 0 {
                        checkpoint_warm
                            .entry(h)
                            .and_modify(|max_rank| *max_rank = (*max_rank).max(rank))
                            .or_insert(rank);
                    }
                    rank / spacing
                } else {
                    0
                }
            }
            None => usize::MAX,
        };
        if current_key != Some((h, bucket)) {
            chunks.push(Vec::new());
            chunk_buckets.push(bucket);
            current_key = Some((h, bucket));
        }
        if let Some(chunk) = chunks.last_mut() {
            chunk.push((h, state_index, job));
        }
    }
    PlannedTopologyChunks {
        chunks,
        chunk_buckets,
        checkpoint_warm,
        max_history_len,
    }
}

fn histories_needing_warm(
    all: &[AsmHistory],
    checkpoint_warm: &FastMap<usize, usize>,
) -> Vec<(usize, usize)> {
    checkpoint_warm
        .iter()
        .filter_map(|(&h, &max_rank)| {
            let history = all.get(h)?;
            if history.states().len()
                <= crate::history_records::archive::KEEP_MATERIALIZED_MAX_STATES
            {
                return None;
            }
            if history.has_checkpoints_through(max_rank) {
                return None;
            }
            Some((h, max_rank))
        })
        .collect()
}

fn warm_history_checkpoints(all: &[AsmHistory], checkpoint_warm: &FastMap<usize, usize>) {
    let to_warm = histories_needing_warm(all, checkpoint_warm);
    if to_warm.len() > 1 {
        crate::scoped::ordered(to_warm.len(), |i| {
            let (h, max_rank) = to_warm[i];
            if let Some(history) = all.get(h) {
                history.warm_checkpoints_streaming(max_rank, |_| {});
            }
        });
    } else if let Some(&(h, max_rank)) = to_warm.first() {
        if let Some(history) = all.get(h) {
            history.warm_checkpoints_streaming(max_rank, |_| {});
        }
    }
}

/// Visit `(history_index, state_index, job)` groups oldest-first within each
/// chunk, advancing one cloned topology in place per shared chunk.
pub(super) fn visit_histories_with_topology<J: Send, R: Send + Default>(
    histories: BindingHistories<'_>,
    mut jobs: Vec<(usize, usize, J)>,
    independent: bool,
    visit: impl Fn(
            &[AsmHistory],
            usize,
            usize,
            &crate::history_records::AsmHistoricalTopology,
            Vec<J>,
            &mut R,
        ) + Sync,
) -> Vec<R> {
    let workers = cadmpeg_core::parallelism();
    if let BindingHistories::Shared(all) = histories {
        if independent && workers > 1 && jobs.len() > 1 {
            let PlannedTopologyChunks {
                chunks,
                chunk_buckets,
                checkpoint_warm,
                max_history_len,
            } = plan_topology_chunks(all, jobs);
            if chunks.len() > 1 {
                let to_warm = histories_needing_warm(all, &checkpoint_warm);
                let chunk_count = chunks.len();
                let chunk_workers = if max_history_len > 128 {
                    workers.min(12)
                } else {
                    workers
                }
                .min(chunk_count);
                let pipeline_single = to_warm.len() == 1
                    && chunk_workers >= 2
                    && chunk_count >= 3
                    && to_warm[0].1 >= 64;
                let warm_single = if pipeline_single {
                    Some(to_warm[0])
                } else {
                    if !to_warm.is_empty() {
                        warm_history_checkpoints(all, &checkpoint_warm);
                    }
                    None
                };
                let run_chunk = |chunk: TopologyChunk<J>| -> R {
                    let mut result = R::default();
                    let Some(&(h, _, _)) = chunk.first() else {
                        return result;
                    };
                    let Some(history) = all.get(h) else {
                        return result;
                    };
                    let mut groups: Vec<(usize, Vec<J>)> = Vec::new();
                    for (_, state_index, job) in chunk {
                        if let Some((last_state, group)) = groups.last_mut() {
                            if *last_state == state_index {
                                group.push(job);
                                continue;
                            }
                        }
                        groups.push((state_index, vec![job]));
                    }
                    let state_indices: Vec<usize> = groups.iter().map(|(s, _)| *s).collect();
                    let mut group_iter = groups.into_iter();
                    let mut next_group = group_iter.next();
                    history.visit_chunk_topologies(&state_indices, |state_index, topology| {
                        while let Some((gs, _)) = &next_group {
                            if *gs == state_index {
                                break;
                            }
                            next_group = group_iter.next();
                        }
                        if let Some((gs, group)) = next_group.take() {
                            if gs == state_index {
                                visit(all, h, state_index, topology, group, &mut result);
                            }
                            next_group = group_iter.next();
                        }
                    });
                    result
                };
                let mut ordered: Vec<(usize, R)> = if let Some((warm_h, max_rank)) = warm_single {
                    let state = std::sync::Mutex::new((
                        0usize,
                        chunks
                            .into_iter()
                            .zip(chunk_buckets)
                            .enumerate()
                            .map(|(i, (chunk, bucket))| (i, bucket, Some(chunk)))
                            .collect::<Vec<_>>(),
                    ));
                    let cvar = std::sync::Condvar::new();
                    let consumer_count = chunk_workers.checked_sub(1).map_or(1, |n| n.max(1));
                    crate::scoped::scope(|scope| {
                        let producer = scope.spawn(|| {
                            if let Some(history) = all.get(warm_h) {
                                history.warm_checkpoints_streaming(max_rank, |bucket| {
                                    let mut guard = state
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                                    if bucket > guard.0 {
                                        guard.0 = bucket;
                                        cvar.notify_all();
                                    }
                                });
                            } else {
                                let mut guard = state
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                                guard.0 = usize::MAX;
                                cvar.notify_all();
                            }
                        });
                        let results = crate::scoped::ordered(consumer_count, |_| {
                            let mut out = Vec::new();
                            loop {
                                let next = {
                                    let mut guard = state
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                                    loop {
                                        let ready = guard.0;
                                        if let Some(slot) =
                                            guard.1.iter_mut().find(|(_, bucket, chunk)| {
                                                chunk.is_some()
                                                    && (ready == usize::MAX || *bucket <= ready)
                                            })
                                        {
                                            let i = slot.0;
                                            let chunk = slot.2.take();
                                            break chunk.map(|c| (i, c));
                                        }
                                        if ready == usize::MAX
                                            || guard.1.iter().all(|(_, _, c)| c.is_none())
                                        {
                                            break None;
                                        }
                                        guard = cvar
                                            .wait(guard)
                                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                                    }
                                };
                                let Some((i, chunk)) = next else {
                                    break;
                                };
                                out.push((i, run_chunk(chunk)));
                            }
                            out
                        });
                        drop(producer.join());
                        results.into_iter().flatten().collect()
                    })
                } else {
                    let chunks = chunks
                        .into_iter()
                        .map(std::sync::Mutex::new)
                        .collect::<Vec<_>>();
                    let next_chunk = std::sync::atomic::AtomicUsize::new(0);
                    let results = crate::scoped::ordered(chunk_workers, |_| {
                        let mut out = Vec::new();
                        loop {
                            let i = next_chunk.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if i >= chunk_count {
                                break;
                            }
                            let chunk = std::mem::take(
                                &mut *chunks[i]
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner),
                            );
                            out.push((i, run_chunk(chunk)));
                        }
                        out
                    });
                    results.into_iter().flatten().collect()
                };
                ordered.sort_unstable_by_key(|(i, _)| *i);
                return ordered.into_iter().map(|(_, r)| r).collect();
            }
            jobs = chunks.into_iter().flatten().collect();
        }
    }
    let mut result = R::default();
    visit_state_groups_oldest_first(histories, jobs, |all, h, s, group| {
        let Some(history) = all.get(h) else {
            return;
        };
        let Some(state) = history.states().get(s) else {
            return;
        };
        let Some(topology) = history.topology(state) else {
            return;
        };
        visit(all, h, s, &topology, group, &mut result);
    });
    vec![result]
}

/// Visit `(history_index, state_index, job)` groups oldest-first within each
/// chunk with a forked [`cadmpeg_core::decode::DecodeContext`] per chunk.
/// Forks commit in deterministic chunk order, falling back serially for any
/// chunk whose fork is refused.
pub(super) fn visit_histories_with_topology_ctx<J: Sync, R: Send + Default>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    histories: &[AsmHistory],
    mut jobs: Vec<(usize, usize, J)>,
    independent: bool,
    visit: impl Fn(
            &cadmpeg_core::decode::DecodeContext<'_>,
            &[AsmHistory],
            usize,
            usize,
            &crate::history_records::AsmHistoricalTopology,
            &[&J],
            &mut R,
        ) + Sync,
) -> Vec<R> {
    let run_chunk = |local_ctx: &cadmpeg_core::decode::DecodeContext<'_>,
                     chunk: &[(usize, usize, J)],
                     result: &mut R| {
        let Some(&(h, _, _)) = chunk.first() else {
            return;
        };
        let Some(history) = histories.get(h) else {
            return;
        };
        let mut groups: Vec<(usize, Vec<&J>)> = Vec::new();
        for (_, state_index, job) in chunk {
            if let Some((last_state, group)) = groups.last_mut() {
                if *last_state == *state_index {
                    group.push(job);
                    continue;
                }
            }
            groups.push((*state_index, vec![job]));
        }
        let state_indices: Vec<usize> = groups.iter().map(|(s, _)| *s).collect();
        let mut group_iter = groups.into_iter();
        let mut next_group = group_iter.next();
        history.visit_chunk_topologies(&state_indices, |state_index, topology| {
            while let Some((gs, _)) = &next_group {
                if *gs == state_index {
                    break;
                }
                next_group = group_iter.next();
            }
            if let Some((gs, group)) = next_group.take() {
                if gs == state_index {
                    visit(
                        local_ctx,
                        histories,
                        h,
                        state_index,
                        topology,
                        &group,
                        result,
                    );
                }
                next_group = group_iter.next();
            }
        });
    };

    let workers = cadmpeg_core::parallelism();
    if independent && workers > 1 && jobs.len() > 1 {
        let PlannedTopologyChunks {
            chunks,
            chunk_buckets,
            checkpoint_warm,
            max_history_len,
        } = plan_topology_chunks(histories, jobs);
        if chunks.len() > 1 {
            let to_warm = histories_needing_warm(histories, &checkpoint_warm);
            let chunk_count = chunks.len();
            let chunk_workers = if max_history_len > 128 {
                workers.min(12)
            } else {
                workers
            }
            .min(chunk_count);
            let pipeline_single =
                to_warm.len() == 1 && chunk_workers >= 2 && chunk_count >= 3 && to_warm[0].1 >= 64;
            let warm_single = if pipeline_single {
                Some(to_warm[0])
            } else {
                if !to_warm.is_empty() {
                    warm_history_checkpoints(histories, &checkpoint_warm);
                }
                None
            };
            let forks = if let Some((warm_h, max_rank)) = warm_single {
                let ready = (
                    std::sync::Mutex::new(None::<usize>),
                    std::sync::Condvar::new(),
                );
                crate::scoped::scope(|scope| {
                    let producer = scope.spawn(|| {
                        if let Some(history) = histories.get(warm_h) {
                            history.warm_checkpoints_streaming(max_rank, |bucket| {
                                let (lock, cvar) = &ready;
                                let mut cur = lock
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                                *cur = Some(cur.map_or(bucket, |prev| prev.max(bucket)));
                                cvar.notify_all();
                            });
                        } else {
                            let (lock, cvar) = &ready;
                            let mut cur = lock
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            *cur = Some(usize::MAX);
                            cvar.notify_all();
                        }
                    });
                    let indexed: Vec<(usize, &TopologyChunk<J>)> =
                        chunks.iter().enumerate().collect();
                    let forks = ctx.fork_each(chunk_workers, &indexed, |local_ctx, (ci, chunk)| {
                        if let Some(&(h, _, _)) = chunk.first() {
                            if h == warm_h {
                                let needed = chunk_buckets[*ci];
                                if needed > 0 && needed != usize::MAX {
                                    let (lock, cvar) = &ready;
                                    let mut cur = lock
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                                    while cur.is_none_or(|b| b < needed) {
                                        cur = cvar
                                            .wait(cur)
                                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                                    }
                                }
                            }
                        }
                        let mut result = R::default();
                        run_chunk(local_ctx, chunk, &mut result);
                        if local_ctx.resource_refusal().is_some() {
                            return None;
                        }
                        Some(result)
                    });
                    drop(producer.join());
                    forks
                })
            } else {
                ctx.fork_each(chunk_workers, &chunks, |local_ctx, chunk| {
                    let mut result = R::default();
                    run_chunk(local_ctx, chunk, &mut result);
                    if local_ctx.resource_refusal().is_some() {
                        return None;
                    }
                    Some(result)
                })
            };
            let mut forks = forks.into_iter();
            let mut out = Vec::with_capacity(chunks.len());
            let mut fell_back = false;
            for chunk in &chunks {
                if !fell_back {
                    if let Some(forked) = forks.next() {
                        if ctx.commit_fork(&forked) {
                            out.push(forked.value);
                            continue;
                        }
                    }
                    fell_back = true;
                }
                let mut result = R::default();
                run_chunk(ctx, chunk, &mut result);
                out.push(result);
            }
            return out;
        }
        jobs = chunks.into_iter().flatten().collect();
    }
    let mut result = R::default();
    visit_state_groups_oldest_first(
        BindingHistories::Shared(histories),
        jobs,
        |all, h, s, group| {
            let Some(history) = all.get(h) else {
                return;
            };
            let Some(state) = history.states().get(s) else {
                return;
            };
            let Some(topology) = history.topology(state) else {
                return;
            };
            let refs: Vec<&J> = group.iter().collect();
            visit(ctx, all, h, s, &topology, &refs, &mut result);
        },
    );
    vec![result]
}

/// Visit the jobs of each `(history index, state index)` group, oldest state
/// first within each history. Jobs keep their relative order within a group.
pub(super) fn visit_state_groups_oldest_first<J>(
    mut histories: BindingHistories<'_>,
    mut jobs: Vec<(usize, usize, J)>,
    mut visit: impl FnMut(&[AsmHistory], usize, usize, Vec<J>),
) {
    let mut orders = FastMap::default();
    jobs.sort_by_cached_key(|&(history_index, state_index, _)| {
        let order = orders.entry(history_index).or_insert_with(|| {
            histories
                .get()
                .get(history_index)
                .and_then(AsmHistory::states_oldest_first)
                .into_iter()
                .flatten()
                .enumerate()
                .map(|(rank, index)| (index, rank))
                .collect::<FastMap<_, _>>()
        });
        let position = order.get(&state_index).copied();
        (history_index, position.is_none(), position)
    });
    let mut jobs = jobs.into_iter().peekable();
    while let Some((history_index, state_index, job)) = jobs.next() {
        let mut group = vec![job];
        while let Some((_, _, job)) =
            jobs.next_if(|&(history, state, _)| (history, state) == (history_index, state_index))
        {
            group.push(job);
        }
        histories.advance(history_index, state_index);
        visit(histories.get(), history_index, state_index, group);
        histories.retain(history_index, state_index);
    }
}

pub(super) fn history_state_indexes(
    histories: &[AsmHistory],
    history: &AsmHistory,
    state: &AsmDeltaState,
) -> Option<(usize, usize)> {
    let history_index = histories
        .iter()
        .position(|item| std::ptr::eq(item, history))?;
    let state_index = history
        .states()
        .iter()
        .position(|item| std::ptr::eq(item, state))?;
    Some((history_index, state_index))
}

pub(crate) struct RelatedHistoryInputs<'a> {
    pub(crate) edge_identities:
        &'a mut [crate::records::topology::edge_identity::DesignEdgeIdentityOperand],
    pub(crate) edge_operands:
        &'a mut [crate::records::topology::edge_identity::DesignEdgeOperand],
    pub(crate) vertex_operands:
        &'a mut [crate::records::feature::work_geometry::DesignEdgeTreatmentVertexOperand],
    pub(crate) face_operands: &'a mut [crate::records::topology::face::DesignFaceOperand],
    pub(crate) scopes: &'a [crate::records::feature::scope::DesignParameterScope],
    pub(crate) operand_groups:
        &'a [crate::records::topology::construction::DesignConstructionOperandGroup],
    pub(crate) recipes: &'a [crate::records::recipes::ConstructionRecipe],
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) scope_histories: &'a std::collections::HashMap<String, String>,
    pub(crate) lineage_scopes: &'a std::collections::HashSet<String>,
}

pub(crate) struct RelatedHistoryOutputs {
    pub(crate) edge_operands: Result<
        (
            Vec<crate::records::topology::historical_context::AsmFaceBoundary>,
            Vec<cadmpeg_ir::report::loss::LossNote>,
        ),
        cadmpeg_core::CodecError,
    >,
    pub(crate) vertex_operands: Result<(), cadmpeg_core::CodecError>,
    pub(crate) face_losses:
        Result<super::face_operand_history::FaceOperandLosses, cadmpeg_core::CodecError>,
}

/// Run edge-identity, edge-operand, treatment-vertex, and face-operand
/// history binding over a single shared [`visit_histories_with_topology`]
/// sweep, sharing materialized previous topologies and stepped direct
/// transitions across all four job kinds.
pub(crate) fn bind_related_history_sweep(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    inputs: RelatedHistoryInputs<'_>,
) -> RelatedHistoryOutputs {
    enum FusedJob<'a> {
        EdgeId(super::selection::EdgeIdentityJob<'a>),
        EdgeOp(super::edge_operand_history::EdgeOperandJob<'a>),
        Vertex(super::vertex_recipes::VertexHistoryJob<'a>),
        FaceOp(super::face_operand_history::FaceOperandJob<'a>),
    }

    #[derive(Default)]
    struct FusedBatch {
        edge_id: Vec<super::selection::EdgeIdentityUpdate>,
        edge_op: super::edge_operand_history::EdgeOperandBatch,
        vertex_error: Option<(usize, cadmpeg_core::CodecError)>,
        face_op: super::face_operand_history::FaceOperandBatch,
    }

    let RelatedHistoryInputs {
        edge_identities,
        edge_operands,
        vertex_operands,
        face_operands,
        scopes,
        operand_groups,
        recipes,
        histories,
        scope_histories,
        lineage_scopes,
    } = inputs;

    let edge_id_prep = super::selection::prepare_edge_identity_history(
        edge_identities,
        scopes,
        histories,
        scope_histories,
        lineage_scopes,
    );
    let edge_op_prep = super::edge_operand_history::prepare_edge_operand_history(
        edge_operands,
        scopes,
        recipes,
        histories,
        scope_histories,
    );
    let vertex_jobs = super::vertex_recipes::prepare_edge_treatment_vertex_history(
        vertex_operands,
        scopes,
        histories,
        scope_histories,
    );
    let face_op_prep = super::face_operand_history::prepare_face_operand_history(
        face_operands,
        scopes,
        operand_groups,
        recipes,
        histories,
        scope_histories,
    );

    let (edge_id_plan, edge_id_jobs) = match edge_id_prep {
        Some((plan, jobs)) => (Some(plan), jobs),
        None => (None, Vec::new()),
    };
    let (edge_op_plan, edge_op_jobs, edge_op_setup_error) = match edge_op_prep {
        Ok(Some((plan, jobs))) => (Some(plan), jobs, None),
        Ok(None) => (None, Vec::new(), None),
        Err(error) => (None, Vec::new(), Some(error)),
    };
    let (face_op_plan, face_op_jobs) = match face_op_prep {
        Some((plan, jobs)) => (Some(plan), jobs),
        None => (None, Vec::new()),
    };

    let independent = edge_op_plan.as_ref().is_none_or(|plan| plan.independent)
        && face_op_plan.as_ref().is_none_or(|plan| plan.independent);

    let mut fused_jobs = Vec::with_capacity(
        edge_id_jobs.len() + edge_op_jobs.len() + vertex_jobs.len() + face_op_jobs.len(),
    );
    for (h, s, job) in edge_id_jobs {
        fused_jobs.push((h, s, FusedJob::EdgeId(job)));
    }
    for (h, s, job) in edge_op_jobs {
        fused_jobs.push((h, s, FusedJob::EdgeOp(job)));
    }
    for (h, s, job) in vertex_jobs {
        fused_jobs.push((h, s, FusedJob::Vertex(job)));
    }
    for (h, s, job) in face_op_jobs {
        fused_jobs.push((h, s, FusedJob::FaceOp(job)));
    }

    let batches = visit_histories_with_topology(
        BindingHistories::Shared(histories),
        fused_jobs,
        independent,
        |all, history_index, previous_index, topology, group, out: &mut FusedBatch| {
            let mut edge_id_group = Vec::new();
            let mut edge_op_group = Vec::new();
            let mut vertex_group = Vec::new();
            let mut face_op_group = Vec::new();
            for item in group {
                match item {
                    FusedJob::EdgeId(job) => edge_id_group.push(job),
                    FusedJob::EdgeOp(job) => edge_op_group.push(job),
                    FusedJob::Vertex(job) => vertex_group.push(job),
                    FusedJob::FaceOp(job) => face_op_group.push(job),
                }
            }
            let held = crate::history_records::HeldTopologies::new(all);
            let mut stepped_by_state = FastMap::default();
            if let Some(history) = all.get(history_index) {
                if let Some(previous_state) = history.states().get(previous_index) {
                    let previous_state_id = previous_state.state_id;
                    let mut ensure_stepped = |state_index: usize| {
                        if stepped_by_state.contains_key(&state_index) {
                            return;
                        }
                        let Some(state) = history.states().get(state_index) else {
                            return;
                        };
                        let Some(transition) = state
                            .transition
                            .as_ref()
                            .filter(|t| t.previous_state_id == Some(previous_state_id))
                        else {
                            return;
                        };
                        let mut next = topology.clone();
                        let ok = transition
                            .apply_topology_without_envelopes(&mut next)
                            .is_ok()
                            && (history.topology_scope
                                != crate::history_records::AsmTopologyScope::Retained
                                || next.has_retained_rows());
                        stepped_by_state.insert(state_index, ok.then(|| Box::new(next)));
                    };
                    if edge_id_plan.is_some() {
                        for job in &edge_id_group {
                            if let Some(current_state_id) = job.current_state_id {
                                let mut matches = history
                                    .states()
                                    .iter()
                                    .enumerate()
                                    .filter(|(_, s)| s.state_id == current_state_id);
                                if let Some((idx, _)) = matches.next() {
                                    if matches.next().is_none() {
                                        ensure_stepped(idx);
                                    }
                                }
                            }
                        }
                    }
                    if edge_op_plan.is_some() {
                        for job in &edge_op_group {
                            ensure_stepped(job.state_index);
                        }
                    }
                }
            }
            let mut treatment_cache = super::treatment_index::TreatmentCache::default();
            if !edge_id_group.is_empty() {
                if let Some(plan) = edge_id_plan.as_ref() {
                    plan.visit(
                        all,
                        (history_index, previous_index),
                        topology,
                        edge_id_group,
                        (&stepped_by_state, &held, &mut treatment_cache),
                        &mut out.edge_id,
                    );
                }
            }
            if !edge_op_group.is_empty() {
                if let Some(plan) = edge_op_plan.as_ref() {
                    plan.visit(
                        all,
                        (history_index, previous_index),
                        topology,
                        edge_op_group,
                        (&stepped_by_state, &held, &mut treatment_cache),
                        &mut out.edge_op,
                    );
                }
            }
            drop(treatment_cache);
            drop(stepped_by_state);
            drop(held);
            if !vertex_group.is_empty() {
                super::vertex_recipes::visit_edge_treatment_vertex_group(
                    topology,
                    vertex_group,
                    &mut out.vertex_error,
                );
            }
            if !face_op_group.is_empty() {
                if let Some(plan) = face_op_plan.as_ref() {
                    plan.visit(
                        all,
                        history_index,
                        previous_index,
                        topology,
                        face_op_group,
                        &mut out.face_op,
                    );
                }
            }
        },
    );
    drop(edge_id_plan);

    let mut edge_id_batches = Vec::with_capacity(batches.len());
    let mut edge_op_batches = Vec::with_capacity(batches.len());
    let mut vertex_error = None;
    let mut face_op_batches = Vec::with_capacity(batches.len());
    for batch in batches {
        if !batch.edge_id.is_empty() {
            edge_id_batches.push(batch.edge_id);
        }
        edge_op_batches.push(batch.edge_op);
        if let Some((pos, err)) = batch.vertex_error {
            super::edge_operand_history::keep_first_error(&mut vertex_error, pos, err);
        }
        face_op_batches.push(batch.face_op);
    }

    super::selection::apply_edge_identity_updates(edge_identities, edge_id_batches);

    let edge_operands_out = match (edge_op_setup_error, edge_op_plan) {
        (Some(error), _) => Err(error),
        (None, Some(plan)) => plan.finish(
            edge_op_batches,
            edge_operands,
            scopes,
            histories,
            scope_histories,
        ),
        (None, None) => Ok((Vec::new(), Vec::new())),
    };
    let vertex_operands_out = vertex_error.map_or(Ok(()), |(_, err)| Err(err));
    let face_losses_out = match face_op_plan {
        Some(plan) => plan.finish(
            ctx,
            face_op_batches,
            face_operands,
            scopes,
            histories,
            scope_histories,
        ),
        None => Ok(super::face_operand_history::FaceOperandLosses::default()),
    };

    RelatedHistoryOutputs {
        edge_operands: edge_operands_out,
        vertex_operands: vertex_operands_out,
        face_losses: face_losses_out,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history_records::AsmHistoricalTopology;

    #[test]
    fn checkpoint_chunked_parallel_visit_matches_serial_oldest_first() {
        let state_count = 70usize;
        let mut states = Vec::with_capacity(state_count);
        for step in (1..=state_count).rev() {
            let state_id = i64::try_from(step).unwrap();
            let prev = (step > 1).then_some(state_id - 1);
            let mut s = crate::test_support::history::linked_state(state_id, prev);
            s.1 = Some(AsmHistoricalTopology {
                faces: vec![state_id].into(),
                ..Default::default()
            });
            states.push(s);
        }
        let history =
            crate::test_support::history::history("f3d:history".into(), 0, None, false, states);
        let histories = [history];
        let jobs: Vec<(usize, usize, usize)> = (0..state_count).map(|i| (0, i, i)).collect();

        let mut expected = Vec::new();
        visit_state_groups_oldest_first(
            BindingHistories::Shared(&histories),
            jobs.clone(),
            |_, _, state_index, group| {
                expected.push((state_index, group));
            },
        );

        let parallel_chunks: Vec<Vec<(usize, Vec<usize>)>> = visit_histories_parallel(
            BindingHistories::Shared(&histories),
            jobs,
            true,
            |_, _, state_index, group, out: &mut Vec<(usize, Vec<usize>)>| {
                out.push((state_index, group));
            },
        );
        assert!(
            parallel_chunks.len() > 1 || cadmpeg_core::parallelism() == 1,
            "expected multi-chunk fanout across 70 states"
        );
        let merged: Vec<(usize, Vec<usize>)> = parallel_chunks.into_iter().flatten().collect();
        assert_eq!(merged, expected);
    }
}
