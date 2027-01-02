// SPDX-License-Identifier: Apache-2.0
//! Binding histories and oldest-first state visits.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::scope_histories::{HistoryDraft, ScopeHistories};
use std::collections::hash_map::Entry;

use cadmpeg_core::decode::{BudgetExhausted, DecodeContext};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_f3d_native::history_records::archive::KEEP_MATERIALIZED_MAX_STATES;
use cadmpeg_f3d_native::history_records::chain::checkpoint_spacing;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::history_records::{AsmDeltaState, AsmHistoricalTopology, AsmHistory};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::report::loss::LossNote;

pub(super) struct ScopeStates {
    pub(super) history: usize,
    pub(super) state: usize,
    pub(super) previous: usize,
}

pub(super) fn previous_state(
    scope: &DesignParameterScope,
    lookup: &cadmpeg_f3d_native::history_records::states::StateLookup<'_>,
    history: Option<usize>,
) -> Option<i64> {
    scope
        .previous_history_state_id()
        .or_else(|| lookup.previous(history, scope.history_state_id()?))
}

pub(super) fn scope_states(
    scope: &DesignParameterScope,
    bound: Option<&str>,
    lookup: &cadmpeg_f3d_native::history_records::states::StateLookup<'_>,
) -> Option<ScopeStates> {
    let bound = match bound {
        Some(name) => Some(lookup.named(name)?),
        None => None,
    };
    let state_id = scope.history_state_id()?;
    let previous = previous_state(scope, lookup, bound)?;
    let (history, state, previous) = lookup.pair(bound, state_id, previous)?;
    Some(ScopeStates {
        history,
        state,
        previous,
    })
}

fn div_ceil_checked(value: usize, divisor: usize) -> Option<usize> {
    if value == 0 {
        return (divisor != 0).then_some(0);
    }
    value.checked_sub(1)?.checked_div(divisor)?.checked_add(1)
}

pub(super) fn checkpoint_chunk_len(
    history_len: usize,
    item_count: usize,
    (workers, min_per_chunk): (usize, usize),
) -> Option<usize> {
    let min_per_chunk = if history_len >= 64 {
        1
    } else {
        min_per_chunk.max(1)
    };
    let chunk_count = workers
        .min(12)
        .min(item_count.checked_div(min_per_chunk)?)
        .max(1);
    if chunk_count > 1 {
        div_ceil_checked(item_count, chunk_count)
    } else {
        None
    }
}

pub(super) fn map_behind_checkpoints<R: Send>(
    history: &AsmHistory,
    (item_count, max_rank): (usize, usize),
    (workers, min_per_chunk): (usize, usize),
    wait_rank: impl Fn(std::ops::Range<usize>) -> Option<usize> + Sync,
    run: impl Fn(std::ops::Range<usize>) -> R + Sync,
) -> Vec<R> {
    let Some(chunk_len) =
        checkpoint_chunk_len(history.states().len(), item_count, (workers, min_per_chunk))
    else {
        return vec![run(0..item_count)];
    };
    let ranges: Vec<std::ops::Range<usize>> = (0..item_count)
        .step_by(chunk_len)
        .map(|start| {
            let end = start
                .checked_add(chunk_len)
                .map_or(item_count, |end| end.min(item_count));
            start..end
        })
        .collect();
    let spacing = checkpoint_spacing(history.states().len()).max(1);
    history.with_checkpoints(max_rank, |checkpoints| {
        Schedule::at_once(cadmpeg_core::parallelism()).map(ranges.len(), |chunk| {
            let range = ranges[chunk].clone();
            if let Some(rank) = wait_rank(range.clone()) {
                if let Some(bucket) = rank.checked_div(spacing) {
                    checkpoints.wait(bucket);
                }
            }
            run(range)
        })
    })
}

fn ensure_stepped<'a>(
    map: &'a mut FastMap<usize, Option<Box<AsmHistoricalTopology>>>,
    history: &AsmHistory,
    previous_state_id: Option<i64>,
    topology: &AsmHistoricalTopology,
    state_index: usize,
) -> Option<&'a AsmHistoricalTopology> {
    let prev_id = previous_state_id?;
    if let Entry::Vacant(entry) = map.entry(state_index) {
        let transition = history
            .states()
            .get(state_index)
            .and_then(|s| s.transition.as_ref())
            .filter(|t| t.previous_state_id == Some(prev_id))?;
        let mut next = topology.clone();
        let stepped = transition
            .apply_topology_without_envelopes(&mut next)
            .is_ok()
            && (history.topology_scope
                != cadmpeg_f3d_native::history_records::AsmTopologyScope::Retained
                || next.has_retained_rows());
        entry.insert(stepped.then(|| Box::new(next)));
    }
    map.get(&state_index)?.as_deref()
}

pub(super) fn scope_index(
    scopes: &[DesignParameterScope],
) -> FastMap<(Option<&str>, u32), Option<&DesignParameterScope>> {
    let mut index = FastMap::default();
    for scope in scopes {
        cadmpeg_core::decode::insert_unique(
            &mut index,
            (
                cadmpeg_f3d_native::ids::native_stream(&scope.id),
                scope.record_index,
            ),
            scope,
        );
    }
    index
}

struct TopologyChunk<J> {
    history: usize,
    checkpoint: usize,
    jobs: Vec<(usize, J)>,
}

struct ChunkPlan {
    workers: usize,
    missing: Vec<(usize, usize)>,
    streamed: bool,
}

fn plan_topology_chunks<J>(
    all: &[AsmHistory],
    jobs: Vec<(usize, usize, J)>,
    workers: usize,
) -> (Vec<TopologyChunk<J>>, ChunkPlan) {
    let mut orders = FastMap::default();
    let mut ranked = jobs
        .into_iter()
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
    let mut newest_ranks: FastMap<usize, usize> = FastMap::default();
    let mut max_history_len = 0usize;
    for (history, pos, state_index, job) in ranked {
        let history_len = all.get(history).map_or(0, |hist| hist.states().len());
        max_history_len = max_history_len.max(history_len);
        let spacing = checkpoint_spacing(history_len);
        let bucket = pos.and_then(|rank| rank.checked_div(spacing));
        let checkpoint = match (pos, bucket) {
            (Some(rank), Some(bucket)) if history_len > spacing => {
                if rank > 0 {
                    newest_ranks
                        .entry(history)
                        .and_modify(|newest| *newest = (*newest).max(rank))
                        .or_insert(rank);
                }
                bucket
            }
            (Some(_), _) => 0,
            (None, _) => usize::MAX,
        };
        match chunks.last_mut() {
            Some(chunk) if (chunk.history, chunk.checkpoint) == (history, checkpoint) => {
                chunk.jobs.push((state_index, job));
            }
            _ => chunks.push(TopologyChunk {
                history,
                checkpoint,
                jobs: vec![(state_index, job)],
            }),
        }
    }
    let missing = newest_ranks
        .into_iter()
        .filter(|&(history, newest)| {
            all.get(history).is_some_and(|history| {
                history.states().len() > KEEP_MATERIALIZED_MAX_STATES
                    && !history.has_checkpoints_through(newest)
            })
        })
        .collect::<Vec<_>>();
    let workers = if max_history_len > 128 {
        workers.min(12)
    } else {
        workers
    }
    .min(chunks.len());
    let streamed =
        workers >= 2 && chunks.len() >= 3 && matches!(missing[..], [(_, newest)] if newest >= 64);
    let plan = ChunkPlan {
        workers,
        missing,
        streamed,
    };
    (chunks, plan)
}

impl ChunkPlan {
    fn visitors(&self) -> usize {
        if self.streamed {
            if let Some(remaining) = self.workers.checked_sub(1) {
                return remaining;
            }
        }
        self.workers
    }

    fn run<T>(
        &self,
        all: &[AsmHistory],
        visit_chunks: impl FnOnce(&(dyn Fn(usize, usize) + Sync)) -> T,
    ) -> T {
        match self.missing[..] {
            [(streamed, newest)] if self.streamed => {
                all[streamed].with_checkpoints(newest, |checkpoints| {
                    visit_chunks(&|history, checkpoint| {
                        if history == streamed {
                            checkpoints.wait(checkpoint);
                        }
                    })
                })
            }
            _ => {
                Schedule::at_once(cadmpeg_core::parallelism()).map(self.missing.len(), |at| {
                    let (history, newest) = self.missing[at];
                    all[history].warm_checkpoints_streaming(newest, |_| {});
                });
                visit_chunks(&|_, _| {})
            }
        }
    }
}

fn visit_chunk<J>(
    history: Option<&AsmHistory>,
    jobs: impl IntoIterator<Item = (usize, J)>,
    mut visit: impl FnMut(usize, &AsmHistoricalTopology, Vec<J>),
) {
    let Some(history) = history else {
        return;
    };
    let mut groups: Vec<(usize, Vec<J>)> = Vec::new();
    for (state_index, job) in jobs {
        match groups.last_mut() {
            Some((held, group)) if *held == state_index => group.push(job),
            _ => groups.push((state_index, vec![job])),
        }
    }
    let state_indices: Vec<usize> = groups.iter().map(|(state_index, _)| *state_index).collect();
    let mut groups = groups.into_iter();
    history.visit_chunk_topologies(&state_indices, |state_index, topology| {
        if let Some((_, group)) = groups.find(|(held, _)| *held == state_index) {
            visit(state_index, topology, group);
        }
    });
}

pub(super) fn visit_histories_with_topology<J: Send, R: Send + Default>(
    histories: &[AsmHistory],
    jobs: Vec<(usize, usize, J)>,
    independent: bool,
    visit: impl Fn(&[AsmHistory], usize, usize, &AsmHistoricalTopology, Vec<J>, &mut R) + Sync,
) -> Vec<R> {
    visit_histories_with_topology_workers(
        cadmpeg_core::parallelism(),
        histories,
        jobs,
        independent,
        visit,
    )
}

fn visit_histories_with_topology_workers<J: Send, R: Send + Default>(
    workers: usize,
    histories: &[AsmHistory],
    mut jobs: Vec<(usize, usize, J)>,
    independent: bool,
    visit: impl Fn(&[AsmHistory], usize, usize, &AsmHistoricalTopology, Vec<J>, &mut R) + Sync,
) -> Vec<R> {
    if independent && workers > 1 && jobs.len() > 1 {
        let (chunks, plan) = plan_topology_chunks(histories, jobs, workers);
        if chunks.len() > 1 {
            return plan.run(histories, |wait| {
                Schedule::at_once(plan.visitors()).map_owned(chunks, |chunk| {
                    let history = chunk.history;
                    wait(history, chunk.checkpoint);
                    let mut result = R::default();
                    visit_chunk(
                        histories.get(history),
                        chunk.jobs,
                        |state, topology, group| {
                            visit(histories, history, state, topology, group, &mut result);
                        },
                    );
                    result
                })
            });
        }
        jobs = unplanned(chunks);
    }
    let mut result = R::default();
    visit_state_topologies(histories, jobs, |all, history, state, topology, group| {
        visit(all, history, state, topology, group, &mut result);
    });
    vec![result]
}

fn unplanned<J>(chunks: Vec<TopologyChunk<J>>) -> Vec<(usize, usize, J)> {
    chunks
        .into_iter()
        .flat_map(|chunk| {
            let jobs = chunk.jobs.into_iter();
            jobs.map(move |(state_index, job)| (chunk.history, state_index, job))
        })
        .collect()
}

pub(super) fn visit_histories_with_topology_ctx<J: Sync, R: Send + Default>(
    ctx: &DecodeContext<'_>,
    histories: &[AsmHistory],
    jobs: Vec<(usize, usize, J)>,
    independent: bool,
    visit: impl Fn(&DecodeContext<'_>, &[AsmHistory], usize, usize, &AsmHistoricalTopology, &[&J], &mut R)
        + Sync,
) -> Vec<R> {
    visit_histories_with_topology_ctx_workers(
        cadmpeg_core::parallelism(),
        ctx,
        histories,
        jobs,
        independent,
        visit,
    )
}

fn visit_histories_with_topology_ctx_workers<J: Sync, R: Send + Default>(
    workers: usize,
    ctx: &DecodeContext<'_>,
    histories: &[AsmHistory],
    mut jobs: Vec<(usize, usize, J)>,
    independent: bool,
    visit: impl Fn(&DecodeContext<'_>, &[AsmHistory], usize, usize, &AsmHistoricalTopology, &[&J], &mut R)
        + Sync,
) -> Vec<R> {
    if independent && workers > 1 && jobs.len() > 1 {
        let (chunks, plan) = plan_topology_chunks(histories, jobs, workers);
        if chunks.len() > 1 {
            let run_chunk = |local_ctx: &DecodeContext<'_>, chunk: &TopologyChunk<J>| {
                let history = chunk.history;
                let mut result = R::default();
                let jobs = chunk.jobs.iter().map(|(state, job)| (*state, job));
                visit_chunk(histories.get(history), jobs, |state, topology, group| {
                    visit(
                        local_ctx,
                        histories,
                        history,
                        state,
                        topology,
                        &group,
                        &mut result,
                    );
                });
                result
            };
            let forks = plan.run(histories, |wait| {
                ctx.fork_each(plan.workers, &chunks, |local_ctx, chunk| {
                    wait(chunk.history, chunk.checkpoint);
                    let result = run_chunk(local_ctx, chunk);
                    local_ctx.resource_refusal().is_none().then_some(result)
                })
            });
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
                out.push(run_chunk(ctx, chunk));
            }
            return out;
        }
        jobs = unplanned(chunks);
    }
    let mut result = R::default();
    visit_state_topologies(histories, jobs, |all, history, state, topology, group| {
        let group: Vec<&J> = group.iter().collect();
        visit(ctx, all, history, state, topology, &group, &mut result);
    });
    vec![result]
}

fn visit_state_topologies<J>(
    histories: &[AsmHistory],
    jobs: Vec<(usize, usize, J)>,
    mut visit: impl FnMut(&[AsmHistory], usize, usize, &AsmHistoricalTopology, Vec<J>),
) {
    visit_state_groups_oldest_first(histories, jobs, |all, history_index, state_index, group| {
        let topology = all.get(history_index).and_then(|history| {
            let state = history.states().get(state_index)?;
            history.topology(state)
        });
        if let Some(topology) = topology {
            visit(all, history_index, state_index, &topology, group);
        }
    });
}

pub(super) fn visit_state_groups_oldest_first<J>(
    histories: &[AsmHistory],
    mut jobs: Vec<(usize, usize, J)>,
    mut visit: impl FnMut(&[AsmHistory], usize, usize, Vec<J>),
) {
    let mut orders = FastMap::default();
    jobs.sort_by_cached_key(|&(history_index, state_index, _)| {
        let order = orders.entry(history_index).or_insert_with(|| {
            histories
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
        visit(histories, history_index, state_index, group);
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
        &'a mut [cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeIdentityOperand],
    pub(crate) edge_operands:
        &'a mut [cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand],
    pub(crate) vertex_operands:
        &'a mut [cadmpeg_f3d_native::records::feature::work_geometry::DesignEdgeTreatmentVertexOperand],
    pub(crate) face_operands: &'a mut [cadmpeg_f3d_native::records::topology::face::DesignFaceOperand],
    pub(crate) scopes: &'a [cadmpeg_f3d_native::records::feature::scope::DesignParameterScope],
    pub(crate) operand_groups:
        &'a [cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup],
    pub(crate) recipes: &'a [cadmpeg_f3d_native::records::recipes::ConstructionRecipe],
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) scope_histories: &'a HistoryDraft,
    pub(crate) lineage_scopes: &'a std::collections::HashSet<String>,
    pub(crate) state_indexes: Option<&'a super::state_index::StateIndexStore>,
}

pub(crate) struct RelatedHistoryOutputs {
    pub(crate) edge_operands: Result<
        (
            Vec<cadmpeg_f3d_native::records::topology::historical_context::AsmFaceBoundary>,
            Vec<cadmpeg_ir::report::loss::LossNote>,
        ),
        cadmpeg_core::CodecError,
    >,
    pub(crate) vertex_operands: Result<(), cadmpeg_core::CodecError>,
    pub(crate) face_losses:
        Result<super::face_operand_history::FaceOperandLosses, cadmpeg_core::CodecError>,
}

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
        state_indexes,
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

    let mut fused_jobs = Vec::new();
    if let Some(cap) = edge_id_jobs
        .len()
        .checked_add(edge_op_jobs.len())
        .and_then(|n| n.checked_add(vertex_jobs.len()))
        .and_then(|n| n.checked_add(face_op_jobs.len()))
    {
        fused_jobs.reserve(cap);
    }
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
        histories,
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
            let held = cadmpeg_f3d_native::history_records::HeldTopologies::new(all);
            let mut stepped_by_state = FastMap::default();
            if let Some(history) = all.get(history_index) {
                if let Some(previous_state) = history.states().get(previous_index) {
                    let previous_state_id = Some(previous_state.state_id);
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
                                        ensure_stepped(
                                            &mut stepped_by_state,
                                            history,
                                            previous_state_id,
                                            topology,
                                            idx,
                                        );
                                    }
                                }
                            }
                        }
                    }
                    if edge_op_plan.is_some() {
                        for job in &edge_op_group {
                            ensure_stepped(
                                &mut stepped_by_state,
                                history,
                                previous_state_id,
                                topology,
                                job.state_index,
                            );
                        }
                    }
                }
            }
            let mut treatment_cache = super::treatment_index::TreatmentCache::default();
            let shared_state = state_indexes.and_then(|store| {
                all.get(history_index)
                    .map(|history| store.get_by_index(history, previous_index))
            });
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
                        (
                            &stepped_by_state,
                            &held,
                            &mut treatment_cache,
                            shared_state.as_ref().map(std::sync::Arc::clone),
                        ),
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
                    plan.visit_with_state(
                        all,
                        (history_index, previous_index),
                        topology,
                        face_op_group,
                        shared_state,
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

pub(crate) struct PostRelatedHistoryInputs<'a> {
    pub(crate) scan: &'a crate::container::ContainerScan<'a>,
    pub(crate) scopes: &'a mut [cadmpeg_f3d_native::records::feature::scope::DesignParameterScope],
    pub(crate) groups:
        &'a mut [cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup],
    pub(crate) entity_operands:
        &'a [cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperand],
    pub(crate) face_operands: &'a [cadmpeg_f3d_native::records::topology::face::DesignFaceOperand],
    pub(crate) identities:
        &'a [cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandIdentity],
    pub(crate) datum_picks: Vec<crate::design::decode::operands::datum_inputs::DatumInputPick>,
    pub(crate) sketch_derivations: &'a mut [cadmpeg_f3d_native::records::sketch_geometry::SketchDerivation],
    pub(crate) sketch_points: &'a [cadmpeg_f3d_native::records::sketch_geometry::SketchPoint],
    pub(crate) sketch_curves: &'a [cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity],
    pub(crate) sketch_placements: &'a [cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement],
    pub(crate) foot_origins: &'a std::collections::BTreeSet<String>,
    pub(crate) linear_tolerance: f64,
    pub(crate) naming_spaces: &'a [cadmpeg_f3d_native::records::recipes::DesignComponentNamingSpace],
    pub(crate) order: cadmpeg_f3d_native::records::feature::derived_base::OrderRecords<'a>,
    pub(crate) headers: &'a crate::design::decode::operands::face_sources::OperandHeaderIndex<'a>,
    pub(crate) recipes: &'a [cadmpeg_f3d_native::records::recipes::ConstructionRecipe],
    pub(crate) design_types: &'a [cadmpeg_f3d_native::records::entity_header::SegmentType],
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) scope_histories: &'a HistoryDraft,
    pub(crate) model_blobs: &'a [String],
    pub(crate) state_indexes: Option<&'a super::state_index::StateIndexStore>,
}

pub(crate) struct PostRelatedHistoryOutputs {
    pub(crate) shell_wall_selections: Vec<super::shell_walls::ShellWallSelection>,
    pub(crate) vertex_losses:
        Result<Vec<cadmpeg_ir::report::loss::LossNote>, cadmpeg_core::CodecError>,
    pub(crate) mirror_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) datum_inputs: Result<(), cadmpeg_core::CodecError>,
    pub(crate) sketch_derivations: Result<(), cadmpeg_core::CodecError>,
}

pub(crate) fn bind_post_related_history_sweep(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    inputs: PostRelatedHistoryInputs<'_>,
) -> Result<PostRelatedHistoryOutputs, cadmpeg_core::CodecError> {
    bind_post_related_history_sweep_workers(cadmpeg_core::parallelism(), ctx, inputs)
}

fn bind_post_related_history_sweep_workers(
    workers: usize,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    inputs: PostRelatedHistoryInputs<'_>,
) -> Result<PostRelatedHistoryOutputs, cadmpeg_core::CodecError> {
    enum PostJob<'a> {
        ShellWall(super::shell_walls::ShellWallJob),
        Vertex(Box<super::vertex_recipes::VertexRecipeJob>),
        Datum(super::datum_inputs::DatumInputJob<'a>),
        MirrorFace(super::selection::MirrorFacePlaneJob),
        Derivation(super::sketch_derivations::SketchDerivationPrimaryJob),
    }

    #[derive(Default)]
    struct PostBatch {
        shell_walls: Vec<(usize, super::shell_walls::ShellWallSelection)>,
        vertices: Vec<Result<super::vertex_recipes::VertexRecipeOutcome, cadmpeg_core::CodecError>>,
        datums: Vec<Result<super::datum_inputs::Found, cadmpeg_core::CodecError>>,
        mirrors: Vec<super::selection::MirrorFacePlaneOutcome>,
        derivations: Vec<super::sketch_derivations::SketchDerivationPrimaryOutcome>,
    }

    let PostRelatedHistoryInputs {
        scan,
        scopes,
        groups,
        entity_operands,
        face_operands,
        identities,
        datum_picks,
        sketch_derivations,
        sketch_points,
        sketch_curves,
        sketch_placements,
        foot_origins,
        linear_tolerance,
        naming_spaces,
        order,
        headers,
        recipes,
        design_types,
        histories,
        scope_histories,
        model_blobs,
        state_indexes,
    } = inputs;

    let (shell_plan, shell_jobs) = super::shell_walls::prepare_shell_wall_selections(
        scopes,
        groups,
        scope_histories,
        histories,
    );
    let (vertex_plan, vertex_jobs) = super::vertex_recipes::prepare_vertex_recipe_history(
        scopes,
        order,
        histories,
        scope_histories,
    );
    let datum_jobs = super::datum_inputs::prepare_datum_inputs(
        scopes,
        &datum_picks,
        order,
        histories,
        scope_histories,
    );
    let (mirror_plan, mirror_jobs) = super::selection::prepare_mirror_selection_planes(
        scopes,
        &super::selection::MirrorSelectionInputs {
            groups,
            operands: entity_operands,
            face_operands,
            identities,
            histories,
            scope_histories,
            design_types,
        },
    );
    let derivation_inputs = super::sketch_derivations::SourceResolutionInputs {
        scopes,
        order,
        headers,
        recipes,
        histories,
        scope_histories,
        sketch_points,
        sketch_curves,
        sketch_placements,
        foot_origins,
        linear_tolerance,
        naming_spaces,
    };
    let derivation_prep = super::sketch_derivations::prepare_sketch_derivation_sources(
        scan,
        sketch_derivations,
        &derivation_inputs,
    )?;
    let (derivation_plan, derivation_jobs) = match derivation_prep {
        Some(super::sketch_derivations::PreparedSketchDerivations { plan, requests }) => {
            (Some(plan), requests)
        }
        None => (None, Vec::new()),
    };

    let mut fused_jobs = Vec::new();
    if let Some(cap) = shell_jobs
        .len()
        .checked_add(vertex_jobs.len())
        .and_then(|n| n.checked_add(datum_jobs.len()))
        .and_then(|n| n.checked_add(mirror_jobs.len()))
        .and_then(|n| n.checked_add(derivation_jobs.len()))
    {
        fused_jobs.reserve(cap);
    }
    for (h, s, job) in shell_jobs {
        fused_jobs.push((h, s, PostJob::ShellWall(job)));
    }
    for (h, s, job) in vertex_jobs {
        fused_jobs.push((h, s, PostJob::Vertex(Box::new(job))));
    }
    for (h, s, job) in datum_jobs {
        fused_jobs.push((h, s, PostJob::Datum(job)));
    }
    for (h, s, job) in mirror_jobs {
        fused_jobs.push((h, s, PostJob::MirrorFace(job)));
    }
    for (h, s, job) in derivation_jobs {
        fused_jobs.push((h, s, PostJob::Derivation(job)));
    }

    let batches = visit_histories_with_topology_ctx_workers(
        workers,
        ctx,
        histories,
        fused_jobs,
        true,
        |local_ctx, all, history_index, previous_index, topology, group, out: &mut PostBatch| {
            let mut shell_group = Vec::new();
            let mut vertex_group = Vec::new();
            let mut datum_group = Vec::new();
            let mut mirror_group = Vec::new();
            let mut derivation_group = Vec::new();
            for &item in group {
                match item {
                    PostJob::ShellWall(job) => shell_group.push(job),
                    PostJob::Vertex(job) => vertex_group.push(job.as_ref()),
                    PostJob::Datum(job) => datum_group.push(job),
                    PostJob::MirrorFace(job) => mirror_group.push(job),
                    PostJob::Derivation(job) => derivation_group.push(job),
                }
            }
            if !shell_group.is_empty() {
                if let Some(history) = all.get(history_index) {
                    let previous_state_id =
                        history.states().get(previous_index).map(|s| s.state_id);
                    let mut stepped_by_state = FastMap::default();
                    for job in shell_group {
                        let output_opt = ensure_stepped(
                            &mut stepped_by_state,
                            history,
                            previous_state_id,
                            topology,
                            job.state_index,
                        );
                        if let Some(found) = super::shell_walls::visit_shell_wall_job(
                            history, topology, output_opt, job,
                        ) {
                            out.shell_walls.push(found);
                        }
                    }
                }
            }
            let shared_state = state_indexes.and_then(|store| {
                all.get(history_index)
                    .map(|history| store.get_by_index(history, previous_index))
            });
            let mut recipe_topologies = match &shared_state {
                Some(state) => super::recipe_index::RecipeTopologyCache::with_state(
                    std::sync::Arc::clone(state),
                ),
                None => super::recipe_index::RecipeTopologyCache::default(),
            };
            if !vertex_group.is_empty() {
                super::vertex_recipes::visit_vertex_recipe_refs(
                    topology,
                    &vertex_group,
                    &mut recipe_topologies,
                    &mut out.vertices,
                );
            }
            if !datum_group.is_empty() {
                super::datum_inputs::visit_datum_input_group(
                    all,
                    (history_index, previous_index),
                    topology,
                    &datum_group,
                    &mut recipe_topologies,
                    shared_state.as_ref().map(std::sync::Arc::clone),
                    &mut out.datums,
                );
            }
            if !mirror_group.is_empty() {
                if let Some(history) = all.get(history_index) {
                    for job in mirror_group {
                        out.mirrors
                            .push(super::selection::visit_mirror_face_plane_job(
                                history, topology, job,
                            ));
                    }
                }
            }
            if !derivation_group.is_empty() {
                if let Some(plan) = derivation_plan.as_ref() {
                    super::sketch_derivations::visit_sketch_derivation_primary_group(
                        (local_ctx, all),
                        (history_index, previous_index),
                        topology,
                        plan,
                        &derivation_group,
                        shared_state,
                        &mut out.derivations,
                    );
                }
            }
        },
    );

    let mut shell_outcomes = Vec::new();
    let mut vertex_outcomes = Vec::new();
    let mut datum_outcomes = Vec::new();
    let mut mirror_outcomes = Vec::new();
    let mut derivation_outcomes = Vec::new();
    for batch in batches {
        shell_outcomes.extend(batch.shell_walls);
        vertex_outcomes.extend(batch.vertices);
        datum_outcomes.extend(batch.datums);
        mirror_outcomes.extend(batch.mirrors);
        derivation_outcomes.extend(batch.derivations);
    }

    let shell_wall_selections = super::shell_walls::finish_shell_wall_selections(
        &shell_plan,
        shell_outcomes,
        groups,
        face_operands,
    );
    let sketch_derivations_out = match derivation_plan {
        Some(plan) => super::sketch_derivations::finish_sketch_derivation_sources(
            ctx,
            plan,
            derivation_outcomes,
            sketch_derivations,
        ),
        None => Ok(()),
    };
    let vertex_losses =
        super::vertex_recipes::finish_vertex_recipe_history(vertex_plan, vertex_outcomes, scopes);
    let datum_inputs = super::datum_inputs::finish_datum_inputs(
        datum_picks,
        datum_outcomes,
        scopes,
        (histories, model_blobs),
    );
    let mirror_losses = super::selection::finish_mirror_selection_planes(
        mirror_plan,
        mirror_outcomes,
        scopes,
        entity_operands,
        identities,
        (histories, scope_histories),
    );

    Ok(PostRelatedHistoryOutputs {
        shell_wall_selections,
        vertex_losses,
        mirror_losses,
        datum_inputs,
        sketch_derivations: sketch_derivations_out,
    })
}

pub(crate) struct TailHistoryInputs<'a> {
    pub(crate) trim_operations:
        &'a mut [cadmpeg_f3d_native::records::feature::surface_ops::DesignSurfaceTrimOperation],
    pub(crate) scopes: &'a mut [cadmpeg_f3d_native::records::feature::scope::DesignParameterScope],
    pub(crate) face_operands: &'a mut [cadmpeg_f3d_native::records::topology::face::DesignFaceOperand],
    pub(crate) groups:
        &'a [cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup],
    pub(crate) edge_operands: &'a [cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand],
    pub(crate) edge_identities:
        &'a [cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeIdentityOperand],
    pub(crate) entity_operands:
        &'a [cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperand],
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) scope_histories: &'a ScopeHistories,
}

pub(crate) fn bind_tail_history_sweep(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    inputs: TailHistoryInputs<'_>,
) -> Result<Vec<LossNote>, cadmpeg_core::CodecError> {
    bind_tail_history_sweep_workers(cadmpeg_core::parallelism(), ctx, inputs)
}

fn bind_tail_history_sweep_workers(
    workers: usize,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    inputs: TailHistoryInputs<'_>,
) -> Result<Vec<LossNote>, cadmpeg_core::CodecError> {
    enum TailJob {
        Trim(super::trim_pieces::TrimPieceJob),
        Silhouette(super::silhouette_cut::SilhouetteCutJob),
        DirectHole(super::input_states::PlacementPlaneJob),
        NamedStart(super::input_states::named_start::NamedStartJob),
        PlacementFace(super::input_states::PlacementPlaneJob),
        InputState(super::input_states::InputStateJob),
    }

    #[derive(Default)]
    struct TailBatch {
        trims: Vec<super::trim_pieces::TrimPieceOutcome>,
        silhouettes: Vec<(usize, bool)>,
        direct_holes: Vec<(
            usize,
            cadmpeg_f3d_native::records::feature::hole::DesignPlacementFace,
        )>,
        named_starts: Vec<(
            usize,
            cadmpeg_f3d_native::records::feature::hole::DesignPlacementFace,
        )>,
        exhausted_starts: Vec<usize>,
        placement_faces: Vec<(
            usize,
            cadmpeg_f3d_native::records::feature::hole::DesignPlacementFace,
        )>,
        input_states: Vec<super::input_states::StagedInputState>,
    }

    let TailHistoryInputs {
        trim_operations,
        scopes,
        face_operands,
        groups,
        edge_operands,
        edge_identities,
        entity_operands,
        histories,
        scope_histories,
    } = inputs;

    for operand in face_operands.iter_mut() {
        operand.placement_face = None;
    }
    let trim_jobs = super::trim_pieces::prepare_trim_pieces(
        trim_operations,
        scopes,
        histories,
        scope_histories,
    );
    let direct_hole_jobs = super::input_states::prepare_direct_hole_start_faces(
        scopes,
        face_operands,
        histories,
        scope_histories,
    );
    let named_start_jobs = super::input_states::named_start::prepare(
        scopes,
        face_operands,
        histories,
        scope_histories,
    );
    let silhouette_jobs =
        super::silhouette_cut::prepare_silhouette_cuts(scopes, histories, scope_histories);
    let placement_jobs =
        super::input_states::prepare_placement_faces(scopes, histories, scope_histories);
    let input_sources = super::input_states::Sources {
        groups,
        faces: face_operands,
        edges: edge_operands,
        identities: edge_identities,
        entities: entity_operands,
    };
    let input_jobs = super::input_states::prepare_input_state_jobs(
        scopes,
        &input_sources,
        histories,
        scope_histories,
    );
    for scope in scopes.iter_mut() {
        scope.input_states.clear();
    }

    let mut fused_jobs = Vec::new();
    if let Some(cap) = trim_jobs
        .len()
        .checked_add(direct_hole_jobs.len())
        .and_then(|n| n.checked_add(named_start_jobs.len()))
        .and_then(|n| n.checked_add(silhouette_jobs.len()))
        .and_then(|n| n.checked_add(placement_jobs.len()))
        .and_then(|n| n.checked_add(input_jobs.len()))
    {
        fused_jobs.reserve(cap);
    }
    for (h, s, job) in trim_jobs {
        fused_jobs.push((h, s, TailJob::Trim(job)));
    }
    for (h, s, job) in silhouette_jobs {
        fused_jobs.push((h, s, TailJob::Silhouette(job)));
    }
    for (h, s, job) in direct_hole_jobs {
        fused_jobs.push((h, s, TailJob::DirectHole(job)));
    }
    for (h, s, job) in named_start_jobs {
        fused_jobs.push((h, s, TailJob::NamedStart(job)));
    }
    for (h, s, job) in placement_jobs {
        fused_jobs.push((h, s, TailJob::PlacementFace(job)));
    }
    for (h, s, job) in input_jobs {
        fused_jobs.push((h, s, TailJob::InputState(job)));
    }

    let operands: &[DesignFaceOperand] = face_operands;
    let batches = visit_histories_with_topology_workers(
        workers,
        histories,
        fused_jobs,
        true,
        |all, history_index, previous_index, topology, group, out: &mut TailBatch| {
            let mut trim_group = Vec::new();
            let mut silhouette_group = Vec::new();
            let mut direct_hole_group = Vec::new();
            let mut placement_group = Vec::new();
            let mut input_group = Vec::new();
            for item in group {
                match item {
                    TailJob::Trim(job) => trim_group.push(job),
                    TailJob::Silhouette(job) => silhouette_group.push(job),
                    TailJob::DirectHole(job) => direct_hole_group.push(job),
                    TailJob::NamedStart(job) => {
                        let start =
                            super::input_states::named_start::visit(all, topology, operands, &job);
                        match start {
                            Ok(face) => out
                                .named_starts
                                .extend(face.map(|face| (job.target_index, face))),
                            Err(BudgetExhausted) => out.exhausted_starts.push(job.target_index),
                        }
                    }
                    TailJob::PlacementFace(job) => placement_group.push(job),
                    TailJob::InputState(job) => input_group.push(job),
                }
            }
            if let Some(history) = all.get(history_index) {
                let previous_state_id = history.states().get(previous_index).map(|s| s.state_id);
                let mut stepped_by_state = FastMap::default();
                for job in &trim_group {
                    let after_opt = ensure_stepped(
                        &mut stepped_by_state,
                        history,
                        previous_state_id,
                        topology,
                        job.state_index,
                    );
                    if let Some(outcome) =
                        super::trim_pieces::visit_trim_piece_job(history, topology, after_opt, job)
                    {
                        out.trims.push(outcome);
                    }
                }
                for job in &silhouette_group {
                    let after_opt = ensure_stepped(
                        &mut stepped_by_state,
                        history,
                        previous_state_id,
                        topology,
                        job.state_index,
                    );
                    if let Some(outcome) = super::silhouette_cut::visit_silhouette_cut_job(
                        history, topology, after_opt, job,
                    ) {
                        out.silhouettes.push(outcome);
                    }
                }
                for job in &direct_hole_group {
                    let after_opt = (job.result_history_index == history_index)
                        .then(|| {
                            ensure_stepped(
                                &mut stepped_by_state,
                                history,
                                previous_state_id,
                                topology,
                                job.result_state_index,
                            )
                        })
                        .flatten();
                    if let Some(face) = super::input_states::visit_placement_plane_job(
                        all,
                        history_index,
                        topology,
                        after_opt,
                        job,
                    ) {
                        out.direct_holes.push((job.target_index, face));
                    }
                }
                for job in &placement_group {
                    let after_opt = (job.result_history_index == history_index)
                        .then(|| {
                            ensure_stepped(
                                &mut stepped_by_state,
                                history,
                                previous_state_id,
                                topology,
                                job.result_state_index,
                            )
                        })
                        .flatten();
                    if let Some(face) = super::input_states::visit_placement_plane_job(
                        all,
                        history_index,
                        topology,
                        after_opt,
                        job,
                    ) {
                        out.placement_faces.push((job.target_index, face));
                    }
                }
            }
            if !input_group.is_empty() {
                let refs: Vec<&super::input_states::InputStateJob> = input_group.iter().collect();
                super::input_states::visit_input_state_group(
                    topology,
                    &refs,
                    &mut out.input_states,
                );
            }
        },
    );

    let mut trim_outcomes = Vec::new();
    let mut silhouette_outcomes = Vec::new();
    let mut direct_hole_outcomes = Vec::new();
    let mut named_start_outcomes = Vec::new();
    let mut exhausted_starts = Vec::new();
    let mut placement_outcomes = Vec::new();
    let mut input_outcomes = Vec::new();
    for batch in batches {
        trim_outcomes.extend(batch.trims);
        silhouette_outcomes.extend(batch.silhouettes);
        direct_hole_outcomes.extend(batch.direct_holes);
        named_start_outcomes.extend(batch.named_starts);
        exhausted_starts.extend(batch.exhausted_starts);
        placement_outcomes.extend(batch.placement_faces);
        input_outcomes.extend(batch.input_states);
    }

    super::trim_pieces::finish_trim_pieces(trim_outcomes, trim_operations);
    super::input_states::apply_placement_faces(
        named_start_outcomes.into_iter().chain(direct_hole_outcomes),
        face_operands,
        |operand| Some(&mut operand.placement_face),
    );
    let operands: &[DesignFaceOperand] = face_operands;
    let losses = exhausted_starts
        .into_iter()
        .filter_map(|position| operands.get(position))
        .filter(|operand| operand.placement_face.is_none())
        .map(super::deleted_named_face::work_exceeded)
        .collect();
    super::silhouette_cut::finish_silhouette_cuts(silhouette_outcomes, scopes);
    super::input_states::apply_placement_faces(placement_outcomes, scopes, |scope| {
        scope
            .hole_construction_mut()
            .and_then(|construction| construction.face_selection.as_mut())
            .map(|selection| &mut selection.placement_face)
    });
    super::input_states::finish_input_states(input_outcomes, scopes, ctx)?;

    let hole_sources = super::input_states::Sources {
        groups,
        faces: face_operands,
        edges: edge_operands,
        identities: edge_identities,
        entities: entity_operands,
    };
    let followup_jobs = super::input_states::collect_hole_followup_jobs(
        scopes,
        &hole_sources,
        histories,
        scope_histories,
    );
    if !followup_jobs.is_empty() {
        let followup_batches = visit_histories_with_topology(
            histories,
            followup_jobs,
            true,
            |_all,
             _h,
             _s,
             topology,
             group,
             out: &mut Vec<super::input_states::StagedInputState>| {
                let refs: Vec<&super::input_states::InputStateJob> = group.iter().collect();
                super::input_states::visit_input_state_group(topology, &refs, out);
            },
        );
        super::input_states::merge_hole_followup_states(
            followup_batches.into_iter().flatten(),
            scopes,
            ctx,
        )?;
    }
    Ok(losses)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        visit_state_groups_oldest_first(&histories, jobs.clone(), |_, _, state_index, group| {
            expected.push((state_index, group));
        });

        let parallel_chunks: Vec<Vec<(usize, Vec<usize>)>> = visit_histories_with_topology_workers(
            4,
            &histories,
            jobs,
            true,
            |_, _, state_index, topology, group, out: &mut Vec<(usize, Vec<usize>)>| {
                assert_eq!(
                    topology.faces,
                    vec![histories[0].states()[state_index].state_id]
                );
                out.push((state_index, group));
            },
        );
        assert!(
            parallel_chunks.len() > 1,
            "expected multi-chunk fanout across 70 states"
        );
        let merged: Vec<(usize, Vec<usize>)> = parallel_chunks.into_iter().flatten().collect();
        assert_eq!(merged, expected);
    }

    #[test]
    fn post_related_and_tail_sweeps_match_serial_across_worker_counts() {
        use crate::test_support::with_decode_context;
        use cadmpeg_f3d_native::records::feature::scope::{
            DesignFeatureKind, DesignParameterScope,
        };
        use std::collections::BTreeSet;

        let state_count = 72usize;
        let mut states = Vec::with_capacity(state_count);
        for step in (1..=state_count).rev() {
            let state_id = i64::try_from(step).unwrap();
            let prev = (step > 1).then_some(state_id - 1);
            let mut s = crate::test_support::history::linked_state(state_id, prev);
            s.1 = Some(AsmHistoricalTopology {
                faces: (1..=state_id).collect::<Vec<_>>().into(),
                ..Default::default()
            });
            states.push(s);
        }
        let history =
            crate::test_support::history::history("f3d:history".into(), 0, None, false, states);
        let histories = [history];
        let scope_histories = ScopeHistories::default();
        let archive = crate::test_support::zip_fixture::synthetic_f3d(false);
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            let empty_roots = BTreeSet::new();
            let header_index =
                crate::design::decode::operands::face_sources::indexed_operand_headers(&[]);
            let run_post = |workers| {
                with_decode_context(|ctx| {
                    let mut scopes = vec![DesignParameterScope::try_empty(
                        "f3d:scope#1",
                        DesignFeatureKind::WorkPlane,
                        1,
                    )
                    .unwrap()];
                    let mut groups = Vec::new();
                    let mut derivations = Vec::new();
                    let out = bind_post_related_history_sweep_workers(
                        workers,
                        ctx,
                        PostRelatedHistoryInputs {
                            scan,
                            scopes: &mut scopes,
                            groups: &mut groups,
                            entity_operands: &[],
                            face_operands: &[],
                            identities: &[],
                            datum_picks: Vec::new(),
                            sketch_derivations: &mut derivations,
                            sketch_points: &[],
                            sketch_curves: &[],
                            sketch_placements: &[],
                            foot_origins: &empty_roots,
                            linear_tolerance: 1.0e-6,
                            naming_spaces: &[],
                            order: crate::design::test_support::order_of(&[]),
                            headers: &header_index,
                            recipes: &[],
                            design_types: &[],
                            histories: &histories,
                            scope_histories: &HistoryDraft::default(),
                            model_blobs: &[],
                            state_indexes: None,
                        },
                    )
                    .unwrap();
                    let losses = out.vertex_losses.unwrap();
                    out.datum_inputs.unwrap();
                    out.sketch_derivations.unwrap();
                    (scopes, groups, out.shell_wall_selections.len(), losses)
                })
            };
            let baseline_post = run_post(1);
            for workers in [2, 4, 8, 16] {
                let actual = run_post(workers);
                assert_eq!(actual.0, baseline_post.0);
                assert_eq!(actual.1, baseline_post.1);
                assert_eq!(actual.2, baseline_post.2);
                assert_eq!(actual.3, baseline_post.3);
            }

            let run_tail = |workers| {
                with_decode_context(|ctx| {
                    let mut trim_ops = Vec::new();
                    let mut scopes = Vec::new();
                    for step in 2..=state_count {
                        let mut scope = DesignParameterScope::try_empty(
                            &format!("f3d:scope#{step}"),
                            DesignFeatureKind::Extrude,
                            u32::try_from(step).unwrap(),
                        )
                        .unwrap();
                        scope
                            .try_edit(|draft| {
                                draft.history_state_id = Some(i64::try_from(step).unwrap());
                            })
                            .unwrap();
                        scopes.push(scope);
                    }
                    let mut face_operands = Vec::new();
                    bind_tail_history_sweep_workers(
                        workers,
                        ctx,
                        TailHistoryInputs {
                            trim_operations: &mut trim_ops,
                            scopes: &mut scopes,
                            face_operands: &mut face_operands,
                            groups: &[],
                            edge_operands: &[],
                            edge_identities: &[],
                            entity_operands: &[],
                            histories: &histories,
                            scope_histories: &scope_histories,
                        },
                    )
                    .unwrap();
                    (trim_ops, scopes, face_operands)
                })
            };
            let baseline_tail = run_tail(1);
            for workers in [2, 4, 8, 16] {
                let actual = run_tail(workers);
                assert_eq!(actual.0, baseline_tail.0);
                assert_eq!(actual.1, baseline_tail.1);
                assert_eq!(actual.2, baseline_tail.2);
            }
        });
    }
}
