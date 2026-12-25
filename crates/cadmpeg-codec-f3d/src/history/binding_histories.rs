// SPDX-License-Identifier: Apache-2.0
//! Binding histories and oldest-first state visits.

use crate::history_records::archive::KEEP_MATERIALIZED_MAX_STATES;
use crate::history_records::chain::checkpoint_spacing;
use crate::history_records::{AsmDeltaState, AsmHistoricalTopology, AsmHistory};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::parallelism::Schedule;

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

/// The jobs of near states of one history, oldest state first.
struct TopologyChunk<J> {
    history: usize,
    /// The checkpoint of the history that the states of the chunk follow.
    checkpoint: usize,
    /// State index and job.
    jobs: Vec<(usize, J)>,
}

/// The threads that visit chunks, and the checkpoints they need first.
struct ChunkPlan {
    workers: usize,
    /// History index and newest state rank of each history that has not all
    /// the checkpoints that its chunks start from.
    missing: Vec<(usize, usize)>,
    /// The first chunks of the one history in `missing` run while a thread
    /// stores the checkpoints of the others.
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
        let checkpoint = match pos {
            Some(rank) if history_len > spacing => {
                if rank > 0 {
                    newest_ranks
                        .entry(history)
                        .and_modify(|newest| *newest = (*newest).max(rank))
                        .or_insert(rank);
                }
                rank / spacing
            }
            Some(_) => 0,
            None => usize::MAX,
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
    /// The threads that visit chunks beside the one that stores checkpoints.
    fn visitors(&self) -> usize {
        self.workers - usize::from(self.streamed)
    }

    /// Run `visit_chunks` with a function that blocks until a chunk of a
    /// history can start from a checkpoint.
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

/// Visit the states of a chunk, each with its topology and its jobs.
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

/// Visit `(history_index, state_index, job)` groups oldest-first within each
/// chunk, advancing one cloned topology in place per shared chunk.
pub(super) fn visit_histories_with_topology<J: Send, R: Send + Default>(
    histories: BindingHistories<'_>,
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
    histories: BindingHistories<'_>,
    mut jobs: Vec<(usize, usize, J)>,
    independent: bool,
    visit: impl Fn(&[AsmHistory], usize, usize, &AsmHistoricalTopology, Vec<J>, &mut R) + Sync,
) -> Vec<R> {
    if let BindingHistories::Shared(all) = histories {
        if independent && workers > 1 && jobs.len() > 1 {
            let (chunks, plan) = plan_topology_chunks(all, jobs, workers);
            if chunks.len() > 1 {
                return plan.run(all, |wait| {
                    Schedule::at_once(plan.visitors()).map_owned(chunks, |chunk| {
                        let history = chunk.history;
                        wait(history, chunk.checkpoint);
                        let mut result = R::default();
                        visit_chunk(all.get(history), chunk.jobs, |state, topology, group| {
                            visit(all, history, state, topology, group, &mut result);
                        });
                        result
                    })
                });
            }
            jobs = unplanned(chunks);
        }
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

/// Visit `(history_index, state_index, job)` groups oldest-first within each
/// chunk with a forked [`DecodeContext`] per chunk. Forks commit in
/// deterministic chunk order, falling back serially for any chunk whose fork is
/// refused.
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
                // Fewer than two threads make no fork.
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
    visit_state_topologies(
        BindingHistories::Shared(histories),
        jobs,
        |all, history, state, topology, group| {
            let group: Vec<&J> = group.iter().collect();
            visit(ctx, all, history, state, topology, &group, &mut result);
        },
    );
    vec![result]
}

/// [`visit_state_groups_oldest_first`] with the topology of each state that has
/// one.
fn visit_state_topologies<J>(
    histories: BindingHistories<'_>,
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

pub(crate) struct PostRelatedHistoryInputs<'a> {
    pub(crate) scan: &'a crate::container::ContainerScan<'a>,
    pub(crate) scopes: &'a mut [crate::records::feature::scope::DesignParameterScope],
    pub(crate) groups:
        &'a mut [crate::records::topology::construction::DesignConstructionOperandGroup],
    pub(crate) entity_operands:
        &'a [crate::records::topology::entity_selection::DesignEntitySelectionOperand],
    pub(crate) face_operands: &'a [crate::records::topology::face::DesignFaceOperand],
    pub(crate) identities:
        &'a [crate::records::topology::construction::DesignConstructionOperandIdentity],
    pub(crate) datum_picks: Vec<crate::design::decode::operands::datum_inputs::DatumInputPick>,
    pub(crate) sketch_derivations: &'a mut [crate::records::sketch_geometry::SketchDerivation],
    pub(crate) sketch_points: &'a [crate::records::sketch_geometry::SketchPoint],
    pub(crate) sketch_curves: &'a [crate::records::sketch_geometry::SketchCurveIdentity],
    pub(crate) sketch_placements: &'a [crate::records::sketch_placement::DesignSketchPlacement],
    pub(crate) foot_origins: &'a std::collections::BTreeSet<String>,
    pub(crate) linear_tolerance: f64,
    pub(crate) timelines: &'a [crate::records::entity_header::DesignFeatureTimeline],
    pub(crate) headers: &'a [crate::records::decal::DesignRecordHeader],
    pub(crate) recipes: &'a [crate::records::recipes::ConstructionRecipe],
    pub(crate) design_types: &'a [crate::records::entity_header::SegmentType],
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) scope_histories: &'a std::collections::HashMap<String, String>,
}

pub(crate) struct PostRelatedHistoryOutputs {
    pub(crate) shell_wall_selections: Vec<super::shell_walls::ShellWallSelection>,
    pub(crate) vertex_losses:
        Result<Vec<cadmpeg_ir::report::loss::LossNote>, cadmpeg_core::CodecError>,
    pub(crate) mirror_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) datum_inputs: Result<(), cadmpeg_core::CodecError>,
    pub(crate) sketch_derivations: Result<(), cadmpeg_core::CodecError>,
}

/// Run shell-wall selections, vertex-recipe history (`WorkPoint` + `WorkPlane`),
/// datum-input selection, mirror face-operand planes, and sketch derivation
/// primary resolution in one shared [`visit_histories_with_topology_ctx`] sweep,
/// reusing materialized topologies and stepped transitions across consumers.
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
        timelines,
        headers,
        recipes,
        design_types,
        histories,
        scope_histories,
    } = inputs;

    let (shell_plan, shell_jobs) = super::shell_walls::prepare_shell_wall_selections(
        scopes,
        groups,
        scope_histories,
        histories,
    );
    let (vertex_plan, vertex_jobs) = super::vertex_recipes::prepare_vertex_recipe_history(
        scopes,
        timelines,
        histories,
        scope_histories,
    );
    let datum_jobs = super::datum_inputs::prepare_datum_inputs(
        scopes,
        &datum_picks,
        timelines,
        histories,
        scope_histories,
    );
    let (mirror_plan, mirror_jobs) = super::selection::prepare_mirror_selection_planes(
        scopes,
        groups,
        entity_operands,
        face_operands,
        identities,
        (histories, scope_histories),
        design_types,
    );
    let derivation_inputs = super::sketch_derivations::SourceResolutionInputs {
        scopes,
        timelines,
        headers,
        recipes,
        histories,
        scope_histories,
        sketch_points,
        sketch_curves,
        sketch_placements,
        foot_origins,
        linear_tolerance,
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

    let mut fused_jobs = Vec::with_capacity(
        shell_jobs.len()
            + vertex_jobs.len()
            + datum_jobs.len()
            + mirror_jobs.len()
            + derivation_jobs.len(),
    );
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
                        let output_opt = if let Some(prev_id) = previous_state_id {
                            stepped_by_state
                                .entry(job.state_index)
                                .or_insert_with(|| {
                                    history
                                        .states()
                                        .get(job.state_index)
                                        .and_then(|s| s.transition.as_ref())
                                        .filter(|t| t.previous_state_id == Some(prev_id))
                                        .and_then(|transition| {
                                            let mut next = topology.clone();
                                            transition
                                                .apply_topology_without_envelopes(&mut next)
                                                .ok()?;
                                            (history.topology_scope
                                                != crate::history_records::AsmTopologyScope::Retained
                                                || next.has_retained_rows())
                                            .then(|| Box::new(next))
                                        })
                                })
                                .as_deref()
                        } else {
                            None
                        };
                        if let Some(found) = super::shell_walls::visit_shell_wall_job(
                            history, topology, output_opt, job,
                        ) {
                            out.shell_walls.push(found);
                        }
                    }
                }
            }
            let mut recipe_topologies = super::recipe_index::RecipeTopologyCache::default();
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
    let datum_inputs =
        super::datum_inputs::finish_datum_inputs(datum_picks, datum_outcomes, scopes);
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
        &'a mut [crate::records::feature::surface_ops::DesignSurfaceTrimOperation],
    pub(crate) scopes: &'a mut [crate::records::feature::scope::DesignParameterScope],
    pub(crate) face_operands: &'a mut [crate::records::topology::face::DesignFaceOperand],
    pub(crate) groups:
        &'a [crate::records::topology::construction::DesignConstructionOperandGroup],
    pub(crate) edge_operands: &'a [crate::records::topology::edge_identity::DesignEdgeOperand],
    pub(crate) edge_identities:
        &'a [crate::records::topology::edge_identity::DesignEdgeIdentityOperand],
    pub(crate) entity_operands:
        &'a [crate::records::topology::entity_selection::DesignEntitySelectionOperand],
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) scope_histories: &'a std::collections::HashMap<String, String>,
}

/// Run surface-trim partitions, direct hole start faces, silhouette cuts,
/// hole placement faces, and input-state entity sampling in one shared
/// [`visit_histories_with_topology`] sweep.
pub(crate) fn bind_tail_history_sweep(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    inputs: TailHistoryInputs<'_>,
) -> Result<(), cadmpeg_core::CodecError> {
    bind_tail_history_sweep_workers(cadmpeg_core::parallelism(), ctx, inputs)
}

fn bind_tail_history_sweep_workers(
    workers: usize,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    inputs: TailHistoryInputs<'_>,
) -> Result<(), cadmpeg_core::CodecError> {
    enum TailJob {
        Trim(super::trim_pieces::TrimPieceJob),
        Silhouette(super::silhouette_cut::SilhouetteCutJob),
        DirectHole(super::input_states::PlacementPlaneJob),
        PlacementFace(super::input_states::PlacementPlaneJob),
        InputState(super::input_states::InputStateJob),
    }

    #[derive(Default)]
    struct TailBatch {
        trims: Vec<super::trim_pieces::TrimPieceOutcome>,
        silhouettes: Vec<(usize, bool)>,
        direct_holes: Vec<(usize, crate::records::feature::hole::DesignPlacementFace)>,
        placement_faces: Vec<(usize, crate::records::feature::hole::DesignPlacementFace)>,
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

    let mut fused_jobs = Vec::with_capacity(
        trim_jobs.len()
            + direct_hole_jobs.len()
            + silhouette_jobs.len()
            + placement_jobs.len()
            + input_jobs.len(),
    );
    for (h, s, job) in trim_jobs {
        fused_jobs.push((h, s, TailJob::Trim(job)));
    }
    for (h, s, job) in silhouette_jobs {
        fused_jobs.push((h, s, TailJob::Silhouette(job)));
    }
    for (h, s, job) in direct_hole_jobs {
        fused_jobs.push((h, s, TailJob::DirectHole(job)));
    }
    for (h, s, job) in placement_jobs {
        fused_jobs.push((h, s, TailJob::PlacementFace(job)));
    }
    for (h, s, job) in input_jobs {
        fused_jobs.push((h, s, TailJob::InputState(job)));
    }

    let batches = visit_histories_with_topology_workers(
        workers,
        BindingHistories::Shared(histories),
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
                    TailJob::PlacementFace(job) => placement_group.push(job),
                    TailJob::InputState(job) => input_group.push(job),
                }
            }
            if let Some(history) = all.get(history_index) {
                fn ensure_stepped<'a>(
                    map: &'a mut FastMap<
                        usize,
                        Option<Box<crate::history_records::AsmHistoricalTopology>>,
                    >,
                    history: &AsmHistory,
                    previous_state_id: Option<i64>,
                    topology: &crate::history_records::AsmHistoricalTopology,
                    state_index: usize,
                ) -> Option<&'a crate::history_records::AsmHistoricalTopology> {
                    let prev_id = previous_state_id?;
                    map.entry(state_index)
                        .or_insert_with(|| {
                            history
                                .states()
                                .get(state_index)
                                .and_then(|s| s.transition.as_ref())
                                .filter(|t| t.previous_state_id == Some(prev_id))
                                .and_then(|transition| {
                                    let mut next = topology.clone();
                                    transition
                                        .apply_topology_without_envelopes(&mut next)
                                        .ok()?;
                                    (history.topology_scope
                                        != crate::history_records::AsmTopologyScope::Retained
                                        || next.has_retained_rows())
                                    .then(|| Box::new(next))
                                })
                        })
                        .as_deref()
                }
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
    let mut placement_outcomes = Vec::new();
    let mut input_outcomes = Vec::new();
    for batch in batches {
        trim_outcomes.extend(batch.trims);
        silhouette_outcomes.extend(batch.silhouettes);
        direct_hole_outcomes.extend(batch.direct_holes);
        placement_outcomes.extend(batch.placement_faces);
        input_outcomes.extend(batch.input_states);
    }

    super::trim_pieces::finish_trim_pieces(trim_outcomes, trim_operations);
    super::input_states::finish_direct_hole_start_faces(direct_hole_outcomes, face_operands);
    super::silhouette_cut::finish_silhouette_cuts(silhouette_outcomes, scopes);
    super::input_states::finish_placement_faces(placement_outcomes, scopes);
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
            BindingHistories::Shared(histories),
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
    Ok(())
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
        visit_state_groups_oldest_first(
            BindingHistories::Shared(&histories),
            jobs.clone(),
            |_, _, state_index, group| {
                expected.push((state_index, group));
            },
        );

        let parallel_chunks: Vec<Vec<(usize, Vec<usize>)>> = visit_histories_with_topology_workers(
            4,
            BindingHistories::Shared(&histories),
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
        use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
        use crate::test_support::with_decode_context;
        use std::collections::{BTreeSet, HashMap};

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
        let scope_histories = HashMap::new();
        let archive = crate::test_support::zip_fixture::synthetic_f3d(false);
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            let empty_roots = BTreeSet::new();
            let run_post = |workers| {
                with_decode_context(|ctx| {
                    let mut scopes = vec![DesignParameterScope::empty(
                        "f3d:scope#1",
                        DesignFeatureKind::WorkPlane,
                        1,
                    )];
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
                            timelines: &[],
                            headers: &[],
                            recipes: &[],
                            design_types: &[],
                            histories: &histories,
                            scope_histories: &scope_histories,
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
                        let mut scope = DesignParameterScope::empty(
                            &format!("f3d:scope#{step}"),
                            DesignFeatureKind::Extrude,
                            u32::try_from(step).unwrap(),
                        );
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
