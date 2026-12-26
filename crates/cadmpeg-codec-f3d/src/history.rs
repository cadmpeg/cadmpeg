// SPDX-License-Identifier: Apache-2.0
//! Decode the ASM construction-history partition after the active model slice.
//!
//! [`decode_with_budget`] reads `delta_state` headers, bulletin-board entity changes, and
//! history records while retaining source bytes for records without typed
//! semantics.

#![cfg_attr(
    test,
    allow(clippy::cloned_ref_to_slice_refs, clippy::default_trait_access)
)]

use cadmpeg_asm::history::{
    frame_state_records, read_delta_state, snapshot_revision_ids, symbolic_binding_census,
    ArchiveKey, BulletinBoardItem, DeltaStateFault, DeltaStateHeader, DeltaStateView, EntityChange,
    ExecutionAuthority, StateChain, StateRecords,
};
use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
#[cfg(test)]
use cadmpeg_f3d_native::history_records::archive::HistoricalRecordArchive;
use cadmpeg_f3d_native::history_records::framing::{
    delta_state_from_header, delta_state_record_id, HistoryFraming,
};
use cadmpeg_f3d_native::history_records::{
    AsmBulletinBoard, AsmDeltaState, AsmEntityChange, AsmEntityChangeKind, AsmHistory,
    AsmHistoryRecord,
};
use std::collections::{BTreeMap, BTreeSet};

mod added_cylinders;
pub(crate) mod binding_histories;
pub(crate) mod body_closures;
pub(crate) mod datum_inputs;
pub(crate) mod edge_operand_history;
pub(crate) mod face_boundaries;
pub(crate) mod face_motion;
pub(crate) mod face_operand_history;
pub(crate) mod face_resolution;
pub(crate) mod face_selections;
pub(crate) mod feature_outputs;
pub(crate) mod fragment_fallback;
pub(crate) mod hem_gap_forms;
mod historical_index;
pub(crate) mod input_states;
pub(crate) mod limit_face;
pub(crate) mod owners;
mod profile_face_groups;
pub(crate) mod profile_own_faces;
mod rows;
pub(crate) mod scope_graph;
pub(crate) mod scope_histories;
pub(crate) mod scope_identities;
pub(crate) mod sketch_derivations;
pub(crate) mod start_face;
pub(crate) mod stored_states;
pub(crate) mod swept_selections;
pub(crate) mod topology_rows;
mod treatment_candidates;
pub(crate) mod vertex_recipes;

pub(crate) mod binding;
mod blend_spine;

pub(crate) mod body_history_tail;
mod body_index;
pub(crate) mod body_producers;
pub(crate) mod body_recipe_operands;
pub(crate) mod brep_source;
mod cache;
pub(crate) mod chamfer_blends;
pub(crate) mod combine_tools;
mod compact;
pub(crate) mod compact_lineage;
pub(crate) mod datum_faces;
mod delete_face;
mod edge_bounded_face;
mod edge_continuity;
mod edge_flange;
pub(crate) mod edge_recipe_scope;
mod edge_samples;
pub(crate) mod extrude_face_offset;
pub(crate) mod extrude_faces;
pub(crate) mod extrude_target;
mod face_envelopes;
mod face_recipe;
mod face_samples;
mod face_support;
mod fallback_face;
mod feature_states;
pub(crate) mod fillet_blends;
pub(crate) mod fragment_edge;
mod full_round_center;
pub(crate) mod history_bodies;
pub(crate) mod linked_states;
mod loop_index;
mod output_chain;
mod own_edge;
mod recipe_index;
pub(crate) mod reference_edge;
mod reference_face;
pub(crate) mod revolve_profile;
pub(crate) mod selection;
pub(crate) mod sheet_metal;
pub(crate) mod shell_walls;
pub(crate) mod silhouette_cut;
pub(crate) mod stored_bodies;
pub(crate) mod tied_members;
mod topology_cache;
mod treatment_index;
pub(crate) mod trim_pieces;

const EPS_HISTORY_HEM_GAP_LENGTH_FORM_E7: f64 = 1.0e-7;
const EPS_HISTORY_PARALLEL_DIRECTIONS_E7: f64 = 1.0e-7;
const EPS_HISTORY_RESOLVE_THREAD_FACE_BY_TRANSITION_E9: f64 = 1.0e-9;
const EPS_HISTORY_CYCLIC_POINT_SUBSEQUENCE_E12: f64 = 1.0e-12;
const EPS_HISTORY_BIND_MIRROR_SELECTION_PLANES_E9: f64 = 1.0e-9;
const MIRROR_PLANE_NORMAL_SINE: f64 = 4.472_135_953_881_546e-5;
const MIRROR_PLANE_DISTANCE: f64 = 1.0e-8;
const EPS_HISTORY_HISTORICAL_LOOP_PLANE_E9: f64 = 1.0e-9;

const WORK_POINT_POSITION_TOLERANCE: f64 = 1.0e-9;

pub(crate) fn graph_is_coherent(history: &AsmHistory) -> bool {
    let states = history.states();
    let chain = StateChain::new(states, AsmDeltaState::links);
    if !chain.complete {
        return false;
    }
    // The preamble's first field need not name the head state (asm-open-items HS-01).
    if history
        .preamble
        .is_some_and(|preamble| preamble.history_entry_count < 0)
    {
        return false;
    }
    let mut previous = None;
    chain.ordinals.iter().all(|&ordinal| {
        let state = &states[ordinal];
        state.node_index >= 0
            && state.parent == history.id
            && state.previous_ref == previous.replace(state.node_index)
            && state.version_flag == 1
            && state.state_flag == 0
            && state.bulletin_boards.iter().all(|board| {
                board.parent == state.id
                    && board.changes.iter().all(|change| change.parent == board.id)
            })
            && state
                .records
                .iter()
                .all(|record| record.parent == state.id && !record.raw_bytes.is_empty())
    })
}

#[cfg(test)]
pub(crate) fn decode(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
    stream: &str,
    width: RefWidth,
    remaining_retained_bytes: &mut u64,
    binding_work: &cadmpeg_core::decode::WorkBudget,
) -> Result<Option<AsmHistory>, HistoryFailure> {
    let mut history = decode_with_budget(
        ctx,
        bytes,
        stream,
        width,
        &mut BindingBudget {
            retained: remaining_retained_bytes,
            work: binding_work,
            pool: None,
            workers: cadmpeg_core::parallelism(),
        },
    )?;
    if let Some(history) = history
        .as_mut()
        .filter(|history| !history.binding_budget_exceeded)
    {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let local = ctx.checkpoint().resume(&arena);
        let framing = HistoryFraming::scan(bytes, 0);
        let children =
            read_states(&local, bytes, stream, width, &framing, None).map_err(|error| {
                HistoryFailure {
                    start: framing.history_offset(),
                    error,
                }
            })?;
        history.restore_children(children);
    }
    Ok(history)
}

pub(crate) struct BindingBudget<'a> {
    pub(crate) retained: &'a mut u64,
    pub(crate) work: &'a cadmpeg_core::decode::WorkBudget,
    pub(crate) pool: Option<&'a std::sync::atomic::AtomicU64>,
    pub(crate) workers: usize,
}

/// Decode the construction-history tail of an ASM stream: every `delta_state`
/// record ([spec §3.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/asm.md#32-delta_state-records)) from `bytes`, each with its `BulletinBoard` chain of
/// per-entity insert/delete/update changes and the raw history-entity records
/// framed between it and the next `delta_state`. `stream` is the source ZIP
/// entry name, recorded in each decoded item's provenance. Returns `None` when
/// `bytes` carries no `delta_state` record that states a state (the stream is
/// a construction snapshot with no history tail). `width` is the
/// stream's integer/ref width (4 for `BinaryFile4`, 8 for `BinaryFile8`).
/// `budget.retained` is the session's remaining retained-byte allowance,
/// less the estimates reserved for earlier history streams. A history whose
/// estimate does not fit keeps only its state headers. `budget.work` bounds
/// the topology binding of the history; a history that exhausts it has no
/// historical topology.
///
/// # Errors
///
/// A [`HistoryFailure`] when a `delta_state` record does not read, so no
/// state of the history is kept: it names where the history partition
/// starts.
#[cfg(test)]
pub(crate) fn decode_with_budget(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
    stream: &str,
    width: RefWidth,
    budget: &mut BindingBudget<'_>,
) -> Result<Option<AsmHistory>, HistoryFailure> {
    decode_with_budget_from(ctx, bytes, stream, width, 0, budget)
}

#[cfg(test)]
pub(crate) fn decode_with_budget_from(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
    stream: &str,
    width: RefWidth,
    history_boundary: usize,
    budget: &mut BindingBudget<'_>,
) -> Result<Option<AsmHistory>, HistoryFailure> {
    let pool = crate::container::archive_pool::active_pool();
    let (pool, scope) = match pool {
        Some((pool, scope)) => (pool, scope),
        None => (
            std::sync::Arc::new(crate::container::archive_pool::HistoryArchivePool::new()),
            String::new(),
        ),
    };
    decode_with_budget_from_pool(
        ctx,
        bytes,
        &scope,
        stream,
        width,
        history_boundary,
        &pool,
        budget,
    )
    .map(|opt| opt.map(|(history, _)| history))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn decode_with_budget_from_pool(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
    scope: &str,
    stream: &str,
    width: RefWidth,
    history_boundary: usize,
    pool: &std::sync::Arc<crate::container::archive_pool::HistoryArchivePool>,
    budget: &mut BindingBudget<'_>,
) -> Result<Option<(AsmHistory, Option<ArchiveKey>)>, HistoryFailure> {
    decode_framed_in_pool(
        ctx,
        bytes,
        scope,
        stream,
        width,
        history_boundary,
        pool,
        budget,
    )
    .map_err(|error| HistoryFailure {
        start: HistoryFraming::scan(bytes, history_boundary)
            .partition_start()
            .unwrap_or(0),
        error,
    })
}

pub(crate) fn partition_start(bytes: &[u8]) -> Option<usize> {
    HistoryFraming::scan(bytes, 0).partition_start()
}

#[derive(Debug)]
pub(crate) struct HistoryFailure {
    pub(crate) start: usize,
    pub(crate) error: cadmpeg_core::CodecError,
}

#[cfg(test)]
fn decode_framed(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
    stream: &str,
    width: RefWidth,
    history_boundary: usize,
    budget: &mut BindingBudget<'_>,
) -> Result<Option<AsmHistory>, cadmpeg_core::CodecError> {
    let pool = std::sync::Arc::new(crate::container::archive_pool::HistoryArchivePool::new());
    decode_framed_in_pool(
        ctx,
        bytes,
        "",
        stream,
        width,
        history_boundary,
        &pool,
        budget,
    )
    .map(|opt| opt.map(|(history, _)| history))
}

#[allow(clippy::too_many_arguments)]
fn decode_framed_in_pool(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
    scope: &str,
    stream: &str,
    width: RefWidth,
    history_boundary: usize,
    pool: &std::sync::Arc<crate::container::archive_pool::HistoryArchivePool>,
    budget: &mut BindingBudget<'_>,
) -> Result<Option<(AsmHistory, Option<ArchiveKey>)>, cadmpeg_core::CodecError> {
    let identity = crate::container::archive_pool::ArchiveIdentity {
        raw: crate::container::archive_pool::RawBufferKey::new(scope, stream),
        width,
        history_boundary,
    };
    if let crate::container::archive_pool::PooledArchiveOutcome::Built(pooled) =
        pool.get_or_build(ctx, &identity, bytes, ExecutionAuthority::GlobalCoordinator)?
    {
        let archive = pooled.archive();
        if archive.state_count() > 0 && !archive.unbound_parse_trace().is_refused() {
            let views: Vec<DeltaStateView<'static>> = (0..archive.state_count())
                .filter_map(|ordinal| {
                    let header = archive.state_header(ordinal)?;
                    Some(DeltaStateView {
                        state_id: header.state_id,
                        node_index: header.node_index,
                        previous_ref: header.previous_ref(),
                        next_ref: header.next_ref(),
                        changes: archive.state_changes(ordinal).to_vec(),
                        records: Vec::new(),
                    })
                })
                .collect();
            let archived_ids: Vec<i64> = archive.archived_ids().collect();
            // Check retained allowance read-only BEFORE accepting the pooled
            // framing trace so `Skipped` streams jump cleanly to
            // `compact::read_states_compact` with exact baseline charges and a
            // single `Event::AllowanceUse`.
            if !binding_would_skip(
                &views,
                Some(archive.active_count()),
                &archived_ids,
                *budget.retained,
                budget.pool,
            ) && ctx.accept_trace(archive.unbound_parse_trace())
            {
                let framing = HistoryFraming::scan(bytes, history_boundary);
                let history_id = framing.history_id(stream);
                let mut headers: Vec<AsmDeltaState> = (0..archive.state_count())
                    .filter_map(|ordinal| {
                        let header = *archive.state_header(ordinal)?;
                        Some(delta_state_from_header(
                            header,
                            delta_state_record_id(header.offset, stream),
                            &history_id,
                            Vec::new(),
                            Vec::new(),
                        ))
                    })
                    .collect();
                let skipped = reserve_history_binding(
                    ctx,
                    &views,
                    Some(archive.active_count()),
                    &archived_ids,
                    budget.retained,
                    budget.pool,
                ) == HistoryBindingAdmission::Skipped;
                if skipped {
                    let history = AsmHistory::new(
                        history_id,
                        u64_from_index(framing.history_offset()),
                        framing.preamble(bytes, width),
                        true,
                        headers,
                    );
                    return Ok(Some((history, None)));
                }
                let lease = pooled.lease()?;
                let state_views = lease.state_views();
                let mut edges = Vec::new();
                for state in &state_views {
                    for (row_index, row) in state.records.iter().enumerate() {
                        let rev = row
                            .revision_id
                            .filter(|_| row.name == "edge")
                            .and_then(|id| u64::try_from(id).ok())
                            .unwrap_or(0);
                        edges.push((u64_from_index(row_index), rev));
                    }
                }
                binding::bind_with_archive(
                    ctx,
                    &mut headers,
                    &views,
                    &lease,
                    pooled.ledger(),
                    ExecutionAuthority::GlobalCoordinator,
                    budget.work,
                    budget.workers,
                )?;
                let tail = cadmpeg_f3d_native::history_records::tail::compact_lease(&lease);
                let mut history = AsmHistory::new(
                    history_id,
                    u64_from_index(framing.history_offset()),
                    framing.preamble(bytes, width),
                    false,
                    headers,
                );
                history.changes = views;
                history.snapshot_edges = edges;
                history.set_tail_records(tail);
                return Ok(Some((history, Some(pooled.key()))));
            }
        }
    }

    let framing = HistoryFraming::scan(bytes, history_boundary);
    let mut read =
        compact::read_states_compact(ctx, bytes, stream, width, &framing, budget.workers, true)?;
    if read.headers.is_empty() {
        return Ok(None);
    }
    let skipped = reserve_history_binding(
        ctx,
        &read.views,
        read.active_count,
        &read.revisions,
        budget.retained,
        budget.pool,
    ) == HistoryBindingAdmission::Skipped;
    let cached = if skipped {
        for view in &mut read.views {
            view.changes = Vec::new();
        }
        read.edges.clear();
        read.errors.clear();
        None
    } else {
        read.archive(ctx, bytes, width)?
    };
    if let Some(archive) = &cached {
        binding::bind_with_views(
            ctx,
            &mut read.headers,
            &read.views,
            bytes,
            archive,
            budget.work,
            budget.workers,
        )?;
    }
    let mut history = AsmHistory::new(
        framing.history_id(stream),
        u64_from_index(framing.history_offset()),
        framing.preamble(bytes, width),
        skipped,
        read.headers,
    );
    history.changes = read.views;
    history.snapshot_edges = read.edges;
    history.framing_errors = read.errors;
    if let Some(archive) = cached {
        history.cache_record_archive(archive);
    }
    Ok(Some((history, None)))
}

fn read_states(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
    stream: &str,
    width: RefWidth,
    framing: &HistoryFraming,
    row_stream: Option<&str>,
) -> Result<Vec<AsmDeltaState>, cadmpeg_core::CodecError> {
    let history_id = framing.history_id(stream);
    let mut states = Vec::new();
    for (ordinal, &offset) in framing.delta_offsets.iter().enumerate() {
        let state_record_id = delta_state_record_id(offset, stream);
        let parent =
            cadmpeg_f3d_native::history_records::SharedText::from(state_record_id.as_str());
        let mut bulletin_boards = Vec::new();
        let Some((header, body_end)) = state_at(bytes, offset, stream, width, |item| {
            push_board_item(&mut bulletin_boards, item, row_stream, offset, &parent);
        })?
        else {
            continue;
        };
        if let Some(board) = bulletin_boards.last_mut() {
            board.changes.shrink_to_fit();
        }
        bulletin_boards.shrink_to_fit();
        let records = decode_history_records(
            ctx,
            bytes,
            body_end,
            framing.delta_offsets.get(ordinal + 1).copied(),
            (row_stream, &parent),
            width,
        )?;
        states.push(delta_state_from_header(
            header,
            state_record_id,
            &history_id,
            bulletin_boards,
            records,
        ));
    }
    bind_snapshot_revision_ids(&mut states);
    Ok(states)
}

fn decode_unbound(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    stream: &str,
    width: RefWidth,
    history_boundary: usize,
    workers: usize,
) -> Result<
    Option<(
        Vec<DeltaStateView<'static>>,
        cadmpeg_f3d_native::history_records::CachedRecordArchive,
    )>,
    CodecError,
> {
    let framing = HistoryFraming::scan(bytes, history_boundary);
    let mut read =
        compact::read_states_compact(ctx, bytes, stream, width, &framing, workers.max(1), false)?;
    if read.views.is_empty() {
        return Ok(None);
    }
    Ok(read
        .archive(ctx, bytes, width)?
        .map(|archive| (read.views, archive)))
}

fn decode_state_children(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
    stream: &str,
) -> Result<Option<Vec<AsmDeltaState>>, cadmpeg_core::CodecError> {
    let width =
        cadmpeg_asm::asm_header::parse(bytes).map_or(RefWidth::Eight, |header| header.width);
    let framing = HistoryFraming::scan(bytes, 0);
    read_states(ctx, bytes, stream, width, &framing, Some(stream)).map(Some)
}

pub(crate) fn history_stream(history_id: &str) -> Option<String> {
    let (stream, _) = history_id
        .strip_prefix(cadmpeg_f3d_native::ids::SCHEME_PREFIX)?
        .rsplit_once(":asm-history#")?;
    cadmpeg_f3d_native::ids::decode_identity_key_component(stream)
}

pub(crate) fn restore_state_children(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &crate::container::ContainerScan<'_>,
    histories: &mut [AsmHistory],
) -> Result<(), cadmpeg_core::CodecError> {
    for history in histories {
        if !history.holds_state_headers_only() {
            continue;
        }
        let Some(stream) = history_stream(&history.id) else {
            continue;
        };
        let Some(children) =
            scan.try_with_entry_bytes(&stream, |bytes| {
                match decode_state_children(ctx, bytes, &stream) {
                    Ok(children) => Ok(children),
                    Err(error @ cadmpeg_core::CodecError::ResourceLimit(_)) => Err(error),
                    Err(_) => Ok(None),
                }
            })?
        else {
            continue;
        };
        let Some(children) = children else {
            continue;
        };
        if children.len() != history.states().len()
            || children
                .iter()
                .zip(history.states())
                .any(|(child, state)| child.id != state.id)
        {
            continue;
        }
        for (state, child) in history.states_mut().iter_mut().zip(children) {
            state.bulletin_boards = child.bulletin_boards;
            state.records = child.records;
        }
    }
    Ok(())
}

fn state_at(
    bytes: &[u8],
    offset: usize,
    stream: &str,
    width: RefWidth,
    visit: impl FnMut(BulletinBoardItem),
) -> Result<Option<(DeltaStateHeader, usize)>, CodecError> {
    read_delta_state(bytes, offset, width, visit).map_err(|fault| match fault {
        DeltaStateFault::Header => CodecError::malformed(format_args!(
            "the ASM delta_state record at byte {offset} of {stream} has a missing or mistagged header integer"
        )),
        DeltaStateFault::Boards => CodecError::malformed(format_args!(
            "the bulletin boards of the ASM delta_state record at byte {offset} of {stream} do not frame"
        )),
    })
}

fn bind_snapshot_revision_ids(states: &mut [AsmDeltaState]) {
    let snapshot_record_count = states
        .iter()
        .flat_map(|state| &state.records)
        .filter(|record| record.name() != "End-of-ASM-data")
        .count();
    let changes = states
        .iter()
        .flat_map(|state| &state.bulletin_boards)
        .flat_map(|board| &board.changes)
        .map(|change| entity_change(change.kind));
    let Some(ids) = snapshot_revision_ids(changes, snapshot_record_count) else {
        return;
    };
    for (record, revision_id) in states
        .iter_mut()
        .flat_map(|state| &mut state.records)
        .filter(|record| record.name() != "End-of-ASM-data")
        .zip(ids)
    {
        record.revision_id = Some(revision_id);
    }
}

pub(crate) fn entity_change(kind: AsmEntityChangeKind) -> EntityChange {
    match kind {
        AsmEntityChangeKind::Insert { new } => EntityChange::Insert { new },
        AsmEntityChangeKind::Delete { old } => EntityChange::Delete { old },
        AsmEntityChangeKind::Update { old, new } => EntityChange::Update { old, new },
    }
}

#[cfg(test)]
fn delta_state_views(states: &[AsmDeltaState]) -> Vec<cadmpeg_asm::history::DeltaStateView<'_>> {
    states
        .iter()
        .map(|state| cadmpeg_asm::history::DeltaStateView {
            state_id: state.state_id,
            node_index: state.node_index,
            previous_ref: state.previous_ref,
            next_ref: state.next_ref,
            changes: state
                .bulletin_boards
                .iter()
                .flat_map(|board| &board.changes)
                .map(|change| entity_change(change.kind))
                .collect(),
            records: state
                .records
                .iter()
                .map(|record| cadmpeg_asm::history::StateRecordView {
                    revision_id: record.revision_id,
                    byte_offset: record.byte_offset,
                    raw_bytes: record.raw_bytes.as_slice(),
                    name: record.name(),
                })
                .collect(),
        })
        .collect()
}

#[cfg(test)]
pub(crate) fn archived_active_record_count(
    states: &[AsmDeltaState],
) -> Result<Option<usize>, cadmpeg_core::CodecError> {
    cadmpeg_asm::history::archived_active_record_count(&delta_state_views(states))
}

#[cfg(test)]
pub(crate) fn insert_only_active_record_count(states: &[AsmDeltaState]) -> Option<usize> {
    cadmpeg_asm::history::insert_only_active_record_count(&delta_state_views(states))
}

pub(crate) const HISTORY_RETAINED_BYTES_PER_CHANGED_SLOT: u64 = 170;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HistoryBindingAdmission {
    Admitted,
    Skipped,
}

#[cfg(test)]
pub(crate) fn admit_history_binding(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    states: &[AsmDeltaState],
    remaining_retained_bytes: &mut u64,
) -> Result<HistoryBindingAdmission, cadmpeg_core::CodecError> {
    let views = delta_state_views(states);
    let mut ids = views
        .iter()
        .flat_map(|v| &v.records)
        .filter_map(|r| r.revision_id)
        .collect::<Vec<_>>();
    ids.sort_unstable();
    let active =
        archived_active_record_count(states)?.or_else(|| insert_only_active_record_count(states));
    Ok(reserve_history_binding(
        ctx,
        &views,
        active,
        &ids,
        remaining_retained_bytes,
        None,
    ))
}

/// Read-only pre-check matching [`reserve_history_binding`] without mutating
/// `ctx`, `remaining_retained_bytes`, or `pool`.
fn binding_would_skip(
    states: &[DeltaStateView<'_>],
    active_count: Option<usize>,
    archived_ids: &[i64],
    remaining_retained_bytes: u64,
    pool: Option<&std::sync::atomic::AtomicU64>,
) -> bool {
    let Some(active_count) = active_count.and_then(|c| i64::try_from(c).ok()) else {
        return false;
    };
    let census = symbolic_binding_census(states, active_count, archived_ids);
    if !census.complete {
        return false;
    }
    let Some(estimate) = census
        .changed_slots
        .and_then(|count| count.checked_mul(HISTORY_RETAINED_BYTES_PER_CHANGED_SLOT))
    else {
        return true;
    };
    if remaining_retained_bytes < estimate {
        return true;
    }
    if let Some(pool) = pool {
        if pool.load(std::sync::atomic::Ordering::Relaxed) < estimate {
            return true;
        }
    }
    false
}

fn reserve_history_binding(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    states: &[DeltaStateView<'_>],
    active_count: Option<usize>,
    archived_ids: &[i64],
    remaining_retained_bytes: &mut u64,
    pool: Option<&std::sync::atomic::AtomicU64>,
) -> HistoryBindingAdmission {
    let Some(active_count) = active_count else {
        return HistoryBindingAdmission::Admitted;
    };
    let Ok(active_count) = i64::try_from(active_count) else {
        return HistoryBindingAdmission::Admitted;
    };
    let census = symbolic_binding_census(states, active_count, archived_ids);
    if !census.complete {
        return HistoryBindingAdmission::Admitted;
    }
    let Some(remaining) = census
        .changed_slots
        .and_then(|count| count.checked_mul(HISTORY_RETAINED_BYTES_PER_CHANGED_SLOT))
        .and_then(|estimate| {
            ctx.observe_retained_allowance(*remaining_retained_bytes, estimate);
            let left = remaining_retained_bytes.checked_sub(estimate)?;
            if let Some(pool) = pool {
                use std::sync::atomic::Ordering::Relaxed;
                let mut available = pool.load(Relaxed);
                loop {
                    let next = available.checked_sub(estimate)?;
                    match pool.compare_exchange_weak(available, next, Relaxed, Relaxed) {
                        Ok(_) => break,
                        Err(actual) => available = actual,
                    }
                }
            }
            Some(left)
        })
    else {
        return HistoryBindingAdmission::Skipped;
    };
    *remaining_retained_bytes = remaining;
    HistoryBindingAdmission::Admitted
}

#[cfg(test)]
pub(crate) fn walk_entity_versions(
    states: &[AsmDeltaState],
    active_count: i64,
    archived_ids: &[i64],
    visit: impl FnMut(usize, &BTreeMap<i64, i64>),
) -> bool {
    cadmpeg_asm::history::walk_entity_versions(
        &delta_state_views(states),
        active_count,
        archived_ids,
        visit,
    )
}

#[cfg(test)]
fn historical_record_archive(
    states: &[AsmDeltaState],
    active_records: &[cadmpeg_asm::sab::Record],
    archived_frames: std::collections::HashMap<i64, cadmpeg_asm::sab::Record>,
) -> Option<HistoricalRecordArchive> {
    cadmpeg_asm::history::historical_record_archive(
        &delta_state_views(states),
        cadmpeg_asm::history::RecordArchiveFrames {
            active: active_records.to_vec(),
            archived: archived_frames,
        },
    )
    .map(|rows| rows.into_iter().collect())
}

pub(crate) fn discard_projection_caches(histories: &mut [AsmHistory]) {
    for history in histories {
        history.topology_scope = cadmpeg_f3d_native::history_records::AsmTopologyScope::Retained;
        for state in history.states_mut() {
            if let Some(transition) = &mut state.transition {
                transition.rows.retain_projection_rows();
            }
        }
        history.release_selection_inputs();
    }
}

pub(crate) fn projection_was_finalized(histories: &[AsmHistory]) -> bool {
    !histories.is_empty() && histories.iter().all(released_projection_rows)
}

fn released_projection_rows(history: &AsmHistory) -> bool {
    history.topology_scope == cadmpeg_f3d_native::history_records::AsmTopologyScope::Retained
        && !history.states().is_empty()
}

fn finalized_documents(histories: &[AsmHistory]) -> BTreeSet<String> {
    let mut documents = BTreeMap::new();
    for history in histories {
        *documents
            .entry(cadmpeg_f3d_native::ids::document_prefix(&history.id))
            .or_insert(true) &= released_projection_rows(history);
    }
    documents
        .into_iter()
        .filter(|(_, finalized)| *finalized)
        .map(|(document, _)| document.to_owned())
        .collect()
}

#[cfg(test)]
pub(crate) fn materialize_record_table(
    versions: &BTreeMap<i64, i64>,
    archive: &HistoricalRecordArchive,
) -> Option<Vec<cadmpeg_asm::sab::Record>> {
    cadmpeg_asm::history::materialize_record_table(versions, |revision| archive.get(revision))
}

fn entity_change_kind(kind: EntityChange) -> AsmEntityChangeKind {
    match kind {
        EntityChange::Insert { new } => AsmEntityChangeKind::Insert { new },
        EntityChange::Delete { old } => AsmEntityChangeKind::Delete { old },
        EntityChange::Update { old, new } => AsmEntityChangeKind::Update { old, new },
    }
}

fn push_board_item(
    boards: &mut Vec<AsmBulletinBoard>,
    item: BulletinBoardItem,
    stream: Option<&str>,
    state_offset: usize,
    state_id: &cadmpeg_f3d_native::history_records::SharedText,
) {
    match item {
        BulletinBoardItem::Board {
            offset,
            owner_ref,
            number,
        } => {
            let id = row_id(stream, |stream| {
                cadmpeg_f3d_native::ids::native_scoped_id(
                    stream,
                    "asm-bulletin-board",
                    format_args!("{state_offset:010}:{:06}", boards.len()),
                )
            });
            if let Some(board) = boards.last_mut() {
                board.changes.shrink_to_fit();
            }
            boards.push(AsmBulletinBoard {
                id,
                parent: state_id.clone(),
                byte_offset: u64_from_index(offset),
                owner_ref,
                number,
                changes: Vec::new(),
            });
        }
        BulletinBoardItem::Change { offset, kind } => {
            let (Some(ordinal), Some(board)) = (boards.len().checked_sub(1), boards.last_mut())
            else {
                return;
            };
            let id = row_id(stream, |stream| {
                cadmpeg_f3d_native::ids::native_scoped_id(
                    stream,
                    "asm-entity-change",
                    format_args!("{state_offset:010}:{ordinal:06}:{:06}", board.changes.len()),
                )
            });
            let parent = board.id.clone();
            board.changes.push(AsmEntityChange {
                id,
                parent,
                byte_offset: u64_from_index(offset),
                kind: entity_change_kind(kind),
            });
        }
    }
}

fn decode_history_records(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
    state_end: usize,
    next_delta: Option<usize>,
    (stream, state_id): (
        Option<&str>,
        &cadmpeg_f3d_native::history_records::SharedText,
    ),
    width: RefWidth,
) -> Result<Vec<AsmHistoryRecord>, cadmpeg_core::CodecError> {
    match frame_state_records(ctx, bytes, state_end, next_delta, width)? {
        StateRecords::Empty => Ok(Vec::new()),
        StateRecords::Framed(records) => {
            let mut decoded = Vec::with_capacity(records.len());
            for record in records {
                let mut entity_references = Vec::new();

                for token in record.tokens.iter() {
                    if let cadmpeg_asm::sab::Token::Ref(value) = token {
                        entity_references.push(*value);
                    }
                }
                let end = record.offset.checked_add(record.len).ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed("F3D history record byte range overflows")
                })?;
                let source = bytes.get(record.offset..end).ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed(
                        "F3D history record byte range exceeds stream",
                    )
                })?;
                let raw_bytes = source.to_vec();

                let id = row_id(stream, |stream| {
                    cadmpeg_f3d_native::ids::native_scoped_id(
                        stream,
                        "asm-history-record",
                        format_args!("{:010}", record.offset),
                    )
                });
                let parent = state_id.clone();
                let record_offset = record.offset;
                let record_index = record.index;
                let name = record.name;
                decoded.push(AsmHistoryRecord {
                    id,
                    parent,
                    revision_id: None,
                    byte_offset: u64_from_index(record_offset),
                    framing: cadmpeg_f3d_native::history_records::AsmHistoryRecordFraming::Framed {
                        index: u64_from_index(record_index),
                        name,
                        entity_references,
                    },
                    raw_bytes: raw_bytes.into(),
                });
            }
            Ok(decoded)
        }
        StateRecords::Unframed {
            start,
            limit,
            error,
        } => {
            let raw_bytes = bytes[start..limit].to_vec();
            let mut decoded = Vec::new();
            let id = row_id(stream, |stream| {
                cadmpeg_f3d_native::ids::native_scoped_id(
                    stream,
                    "asm-history-record",
                    format_args!("{start:010}"),
                )
            });
            let parent = state_id.clone();
            decoded.push(AsmHistoryRecord {
                id,
                parent,
                revision_id: None,
                byte_offset: u64_from_index(start),
                framing: cadmpeg_f3d_native::history_records::AsmHistoryRecordFraming::Opaque {
                    error,
                },
                raw_bytes: raw_bytes.into(),
            });
            Ok(decoded)
        }
    }
}

fn row_id(
    stream: Option<&str>,
    mint: impl FnOnce(&str) -> String,
) -> cadmpeg_f3d_native::history_records::SharedText {
    static EMPTY: std::sync::LazyLock<cadmpeg_f3d_native::history_records::SharedText> =
        std::sync::LazyLock::new(Default::default);
    stream.map_or_else(|| EMPTY.clone(), |stream| mint(stream).into())
}

#[cfg(test)]
mod tests;
