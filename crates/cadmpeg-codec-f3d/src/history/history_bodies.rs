// SPDX-License-Identifier: Apache-2.0
//! The kinds of the bodies that features result in, read at the history
//! states of those features.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use cadmpeg_asm::history::{
    ArchiveKey, ArchiveLease, ArchivedRecord, ChunkSummary, ExecutionAuthority, MemoryLedger,
    MemoryReservation, RevisionMeta,
};
use cadmpeg_asm::kernel_header::KernelHeader;
use cadmpeg_core::decode::{u64_from_index, work_units, DecodeContext, ResourceLimit, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::topology::body_reach::{is_self_contained, BodyIndex, UsedRecord};
use cadmpeg_ir::topology::BodyKind;

use super::archive_pool::{subtype_table_from_lease, HistoryArchivePool};
use super::brep_source::is_history_of_blob;
use crate::container::{self, ContainerScan};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::AsmHistory;
use cadmpeg_f3d_native::records::bodies::by_entity::BodyRows;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::scope_layout::sole;

// resource-cap: MAX_HISTORY_BODIES = 4
const MAX_HISTORY_BODIES: usize = 64;
// resource-cap: MAX_HISTORY_BODY_WORK = 4
const MAX_HISTORY_BODY_WORK: usize = 1 << 21;

/// Whether a history stream's archive is pooled for on-demand leasing in
/// [`HistoryArchivePool`], held via a fallback [`CachedRecordArchive`], or
/// unavailable (e.g. skipped or unframed).
#[derive(Clone, Copy)]
pub(crate) enum ArchiveAvailability<'a> {
    Unavailable,
    Pooled(ArchiveKey),
    Legacy(&'a cadmpeg_f3d_native::history_records::CachedRecordArchive),
}

struct Want {
    scope: usize,
    feature: FeatureId,
    source: usize,
    state: i64,
    slot: i64,
}

pub(crate) fn derived_base_snapshots(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    scopes: &mut [DesignParameterScope],
    histories: &[AsmHistory],
    archive_keys: &FastMap<String, ArchiveKey>,
    bindings: &[cadmpeg_f3d_native::records::bodies::DesignBodyBinding],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    use cadmpeg_f3d_native::records::feature::derived_base::DesignDerivedBaseSnapshot;

    if !scopes
        .iter()
        .any(|scope| scope.derived_base_source.is_some())
    {
        return Ok(());
    }
    let rows = BodyRows::new(bindings);
    let mut sources = Vec::new();
    let mut availability = Vec::new();
    let mut entries = Vec::new();
    let mut source_of_blob = HashMap::new();
    let mut wants = Vec::new();
    for (position, scope) in scopes.iter().enumerate() {
        let Some(source) = scope.derived_base_source.as_ref() else {
            continue;
        };
        let Some(stream) = cadmpeg_f3d_native::ids::native_stream(&scope.id) else {
            continue;
        };
        let (Some(_), Some(result)) = (
            rows.row(stream, source.source_body.value),
            rows.row(stream, source.result_body.value),
        ) else {
            continue;
        };
        if !result.history_only || result.pair_count() != 1 {
            continue;
        }
        let blob = result.blob_name();
        let Some(history) = sole(
            histories
                .iter()
                .filter(|history| is_history_of_blob(&history.id, blob)),
        ) else {
            continue;
        };
        let (Some(current), Some(previous)) =
            (scope.history_state_id(), scope.previous_history_state_id())
        else {
            continue;
        };
        let Some((_, state, _)) =
            cadmpeg_f3d_native::history_records::states::unique_history_state_pair(
                std::slice::from_ref(history),
                current,
                previous,
            )
        else {
            continue;
        };
        let Some(topology) = history.topology(state) else {
            continue;
        };
        let Some(&slot) = topology
            .bodies
            .first()
            .filter(|_| topology.bodies.len() == 1)
        else {
            continue;
        };
        let source = *source_of_blob.entry(blob).or_insert_with(|| {
            let facts = container::history_breps(scan).find(|facts| {
                history
                    .id
                    .starts_with(&cadmpeg_f3d_native::ids::native_scoped_id(
                        &facts.name,
                        "asm-history",
                        "",
                    ))
            })?;
            sources.push(history);
            availability.push(match archive_keys.get(&history.id).copied() {
                Some(key) => ArchiveAvailability::Pooled(key),
                None => match history.cached_record_archive() {
                    Some(cached) => ArchiveAvailability::Legacy(cached),
                    None => ArchiveAvailability::Unavailable,
                },
            });
            entries.push(facts.name.as_str());
            Some(sources.len() - 1)
        });
        if let Some(source) = source {
            wants.push(Want {
                scope: position,
                feature: crate::record_ids::neutral_feature_id(scope),
                source,
                state: current,
                slot,
            });
        }
    }
    let decoded = read_kinds(
        ctx,
        scan.history_pool(),
        (&sources, &availability),
        (
            |source| {
                scan.with_entry_bytes(entries[source], |bytes| {
                    Ok(cadmpeg_asm::asm_header::parse(bytes)
                        .map(|header| (header.metadata, bytes.len())))
                })
            },
            |source| scan.load_entry_arc(entries[source]),
        ),
        &wants,
        &WorkBudget::new(MAX_HISTORY_BODY_WORK),
        losses,
    )?;
    for (want, _) in decoded {
        let want = &wants[want];
        if let Some(source) = &mut scopes[want.scope].derived_base_source {
            source.snapshot = Some(DesignDerivedBaseSnapshot {
                body_slot: want.slot,
            });
        }
    }
    Ok(())
}

struct HeldStateTable {
    versions: FastMap<i64, i64>,
    _reservation: MemoryReservation,
}

fn state_table_bytes(len: usize) -> Option<u64> {
    let per_entry = u64_from_index(std::mem::size_of::<(i64, i64)>() * 2);
    u64_from_index(len).checked_mul(per_entry)
}

struct StateTables {
    last_use: HashMap<(usize, i64), usize>,
    held: HashMap<(usize, i64), HeldStateTable>,
    rows: usize,
    ledger: MemoryLedger,
}

impl StateTables {
    fn new(wants: &[Want], ledger: MemoryLedger) -> Self {
        Self {
            last_use: wants
                .iter()
                .enumerate()
                .map(|(position, want)| ((want.source, want.state), position))
                .collect(),
            held: HashMap::new(),
            rows: 0,
            ledger,
        }
    }

    fn at_archive(
        &mut self,
        position: usize,
        want: &Want,
        history: &AsmHistory,
        active_count: i64,
        archived_ids: &[i64],
    ) -> Option<&FastMap<i64, i64>> {
        let key = (want.source, want.state);
        if !self.held.contains_key(&key) {
            self.walk(position, key, history, active_count, archived_ids);
        }
        self.held.get(&key).map(|entry| &entry.versions)
    }

    fn evict_non_target(&mut self, keep: (usize, i64)) -> bool {
        let victim = self
            .held
            .keys()
            .copied()
            .filter(|&k| k != keep)
            .max_by_key(|k| self.last_use.get(k).copied().unwrap_or(0));
        let Some(victim) = victim else {
            return false;
        };
        if let Some(removed) = self.held.remove(&victim) {
            let removed_work = work_units(removed.versions.len());
            self.rows -= removed_work.min(self.rows);
            return true;
        }
        false
    }

    fn walk(
        &mut self,
        position: usize,
        key: (usize, i64),
        history: &AsmHistory,
        active_count: i64,
        archived_ids: &[i64],
    ) {
        let states = history.states();
        let mut walker = cadmpeg_asm::history::EntityVersionWalker::new(
            &history.changes,
            active_count,
            archived_ids,
        );
        while let Some(state_index) = walker.next_step() {
            let versions = walker.versions();
            let visited = (key.0, states[state_index].state_id);
            let read_later = self
                .last_use
                .get(&visited)
                .is_some_and(|last| *last >= position);
            if !read_later || self.held.contains_key(&visited) {
                continue;
            }
            let added = work_units(versions.len());
            if visited != key && self.rows + added > MAX_HISTORY_BODY_WORK {
                continue;
            }
            let Some(bytes) = state_table_bytes(versions.len()) else {
                continue;
            };
            let reservation = if visited == key {
                let mut res = self.ledger.try_reserve(bytes);
                while res.is_none() && self.evict_non_target(key) {
                    res = self.ledger.try_reserve(bytes);
                }
                res.unwrap_or_else(|| self.ledger.reserve_mandatory(bytes))
            } else {
                match self.ledger.try_reserve(bytes) {
                    Some(res) => res,
                    None => continue,
                }
            };
            self.rows += added;
            self.held.insert(
                visited,
                HeldStateTable {
                    versions: versions.iter().collect(),
                    _reservation: reservation,
                },
            );
        }
    }

    fn release(&mut self, position: usize, want: &Want) {
        let key = (want.source, want.state);
        if self.last_use.get(&key) == Some(&position) {
            if let Some(table) = self.held.remove(&key) {
                self.rows -= work_units(table.versions.len());
            }
        }
    }
}

fn read_kinds(
    ctx: &DecodeContext<'_>,
    pool: &Arc<HistoryArchivePool>,
    (sources, availability): (&[&AsmHistory], &[ArchiveAvailability<'_>]),
    (mut open_header, mut load_bytes): (
        impl FnMut(usize) -> Result<Option<(KernelHeader, usize)>, CodecError>,
        impl FnMut(usize) -> Result<Arc<[u8]>, CodecError>,
    ),
    wants: &[Want],
    work: &WorkBudget,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<(usize, BodyKind)>, CodecError> {
    let mut kinds = Vec::new();
    let mut headers = HashMap::new();
    let mut archives = HashSet::new();
    let mut tables = StateTables::new(wants, pool.ledger().clone());
    for (position, want) in wants.iter().enumerate() {
        let header = match headers.entry(want.source) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(open_header(want.source)?),
        };
        let Some((header, input_bytes)) = header.as_ref() else {
            continue;
        };
        let history = sources[want.source];
        match availability[want.source] {
            ArchiveAvailability::Unavailable => continue,
            ArchiveAvailability::Pooled(archive_key) => {
                let Some(pooled) = pool.lease_by_key(
                    ctx,
                    archive_key,
                    ExecutionAuthority::GlobalCoordinator,
                    || load_bytes(want.source),
                )?
                else {
                    continue;
                };
                let archive = pooled.archive();
                let Ok(active_count) = i64::try_from(archive.active_count()) else {
                    continue;
                };
                let archived_ids: Vec<i64> = archive.archived_ids().collect();
                let Some(versions) =
                    tables.at_archive(position, want, history, active_count, &archived_ids)
                else {
                    continue;
                };
                let record_count = archive.revision_count();
                if kinds.len() >= MAX_HISTORY_BODIES
                    || !work.charge_by(work_units(versions.len()))
                    || (archives.insert(want.source) && !work.charge_by(work_units(record_count)))
                {
                    losses.push(F3dLossCode::FeatureHistoryBodyBounded.note(format!(
                        "{} body slot {} state {} exceeds the history body cap",
                        want.feature, want.slot, want.state
                    )));
                } else {
                    let lease = pooled.lease()?;
                    match read_kind_from_lease(
                        ctx,
                        (&lease, versions),
                        (header, *input_bytes),
                        (pool.ledger(), ExecutionAuthority::GlobalCoordinator),
                        want.slot,
                    )? {
                        Ok(kind) => kinds.push((position, kind)),
                        Err(Unbuilt::Undecoded) => {
                            losses.push(F3dLossCode::FeatureHistoryBodyUndecoded.note(format!(
                                "{} body slot {} state {} has an incomplete or invalid geometry closure",
                                want.feature, want.slot, want.state
                            )));
                        }
                        Err(Unbuilt::Bounded(limit)) => {
                            losses.push(F3dLossCode::FeatureHistoryBodyBounded.note(format!(
                                "{} body slot {} state {}: {}",
                                want.feature,
                                want.slot,
                                want.state,
                                CodecError::ResourceLimit(limit)
                            )));
                        }
                    }
                }
                drop(pooled);
            }
            ArchiveAvailability::Legacy(cached) => {
                let Some(versions) = tables.at_archive(
                    position,
                    want,
                    history,
                    cached.active_count,
                    &cached.archived_ids,
                ) else {
                    continue;
                };
                let record_count = cached.archive.0.len();
                if kinds.len() >= MAX_HISTORY_BODIES
                    || !work.charge_by(work_units(versions.len()))
                    || (archives.insert(want.source) && !work.charge_by(work_units(record_count)))
                {
                    losses.push(F3dLossCode::FeatureHistoryBodyBounded.note(format!(
                        "{} body slot {} state {} exceeds the history body cap",
                        want.feature, want.slot, want.state
                    )));
                } else {
                    match read_kind_from_legacy(
                        ctx,
                        (cached, versions),
                        (header, *input_bytes),
                        want.slot,
                    )? {
                        Ok(kind) => kinds.push((position, kind)),
                        Err(Unbuilt::Undecoded) => {
                            losses.push(F3dLossCode::FeatureHistoryBodyUndecoded.note(format!(
                                "{} body slot {} state {} has an incomplete or invalid geometry closure",
                                want.feature, want.slot, want.state
                            )));
                        }
                        Err(Unbuilt::Bounded(limit)) => {
                            losses.push(F3dLossCode::FeatureHistoryBodyBounded.note(format!(
                                "{} body slot {} state {}: {}",
                                want.feature,
                                want.slot,
                                want.state,
                                CodecError::ResourceLimit(limit)
                            )));
                        }
                    }
                }
            }
        }
        tables.release(position, want);
    }
    Ok(kinds)
}

#[cfg(test)]
pub(super) fn archive_subtypes(
    archive: &cadmpeg_f3d_native::history_records::archive::HistoricalRecordArchive,
    version: Option<u32>,
) -> cadmpeg_asm::nurbs::toks::SubtypeTable {
    let mut records = archive.values().collect::<Vec<_>>();
    records.sort_by_key(|record| record.offset);
    cadmpeg_asm::nurbs::toks::SubtypeTable::from_record_refs(&records)
        .with_save_format_version(version)
}

pub(super) fn materialize_hashed_table<'a>(
    versions: &FastMap<i64, i64>,
    archive: &'a cadmpeg_f3d_native::history_records::archive::HistoricalRecordArchive,
) -> Option<Vec<&'a cadmpeg_asm::sab::Record>> {
    if versions.is_empty() {
        return None;
    }
    let mut pairs: Vec<(i64, i64)> = versions.iter().map(|(&slot, &rev)| (slot, rev)).collect();
    pairs.sort_unstable_by_key(|&(slot, _)| slot);
    let mut records = Vec::with_capacity(pairs.len());
    for (slot, rev) in pairs {
        let record = archive.get(rev)?;
        if i64::try_from(record.index).ok() != Some(slot) {
            return None;
        }
        for token in record.tokens.iter() {
            let cadmpeg_asm::sab::Token::Ref(reference) = token else {
                continue;
            };
            if *reference >= 0 && !versions.contains_key(reference) {
                return None;
            }
        }
        records.push(record);
    }
    Some(records)
}

fn materialize_hashed_table_from_lease(
    versions: &FastMap<i64, i64>,
    lease: &ArchiveLease<'_>,
    ledger: &MemoryLedger,
    authority: ExecutionAuthority,
) -> Option<Vec<ArchivedRecord>> {
    if versions.is_empty() {
        return None;
    }
    let archive = lease.archive();
    let mut pairs: Vec<(i64, i64)> = versions.iter().map(|(&slot, &rev)| (slot, rev)).collect();
    pairs.sort_unstable_by_key(|&(slot, _)| slot);
    let mut records = Vec::with_capacity(pairs.len());
    for (slot, rev) in pairs {
        let key = archive.record_key(rev)?;
        if archive.slot_of(key)?.get() != slot {
            return None;
        }
        for &target in archive.nonneg_refs(key) {
            if !versions.contains_key(&target.get()) {
                return None;
            }
        }
        records.push(lease.materialize_as(key, ledger, authority).ok()?);
    }
    Some(records)
}

fn body_record_closure_from_lease(
    versions: &FastMap<i64, i64>,
    lease: &ArchiveLease<'_>,
    ledger: &MemoryLedger,
    authority: ExecutionAuthority,
    body_slot: i64,
) -> Option<Vec<ArchivedRecord>> {
    if versions.is_empty() {
        return None;
    }
    let archive = lease.archive();
    let head_of = |key| {
        archive
            .record_name(key)
            .and_then(|name| name.split('-').next())
            .unwrap_or("")
    };
    let ref_at = |key, idx| {
        lease
            .chunk(key, idx)
            .ok()
            .flatten()
            .and_then(ChunkSummary::as_slot)
            .map(cadmpeg_asm::history::SlotId::get)
    };
    let body_rev = versions.get(&body_slot)?;
    let body_key = archive.record_key(*body_rev)?;
    if head_of(body_key) != "body" {
        return None;
    }

    let mut incoming_containers: FastMap<i64, Vec<i64>> = FastMap::default();
    let mut incoming_attribs: FastMap<i64, Vec<i64>> = FastMap::default();
    for (&slot, &rev) in versions {
        let key = archive.record_key(rev)?;
        let meta = archive.meta(key)?;
        if meta.resolved_slot().get() != slot {
            return None;
        }
        for &target in archive.nonneg_refs(key) {
            if !versions.contains_key(&target.get()) {
                return None;
            }
        }
        match head_of(key) {
            "lump" | "region" => {
                if let Some(owner) = ref_at(key, 5) {
                    incoming_containers.entry(owner).or_default().push(slot);
                }
            }
            "shell" => {
                if let Some(owner) = ref_at(key, 7) {
                    incoming_containers.entry(owner).or_default().push(slot);
                }
            }
            "subshell" => {
                if let Some(owner) = ref_at(key, 3) {
                    incoming_containers.entry(owner).or_default().push(slot);
                }
            }
            _ => {}
        }
        if meta.has(RevisionMeta::IS_ATTRIBUTE) {
            if let Some(owner) = archive
                .attr_owner(key)
                .ok()
                .flatten()
                .map(cadmpeg_asm::history::SlotId::get)
            {
                incoming_attribs.entry(owner).or_default().push(slot);
            }
        }
    }

    let mut visited: FastSet<i64> = FastSet::default();
    let mut queue: Vec<i64> = vec![body_slot];
    if let Some(&rev0) = versions.get(&0) {
        if archive
            .record_key(rev0)
            .is_some_and(|key| head_of(key) == "asmheader")
        {
            visited.insert(0);
        }
    }
    while let Some(slot) = queue.pop() {
        if !visited.insert(slot) {
            continue;
        }
        let Some(key) = versions.get(&slot).and_then(|&rev| archive.record_key(rev)) else {
            continue;
        };
        if slot != body_slot && head_of(key) == "body" {
            visited.remove(&slot);
            continue;
        }
        for &target in archive.nonneg_refs(key) {
            let target = target.get();
            if !visited.contains(&target) {
                queue.push(target);
            }
        }
        if let Some(children) = incoming_containers.get(&slot) {
            for &child in children {
                if !visited.contains(&child) {
                    queue.push(child);
                }
            }
        }
        if let Some(attribs) = incoming_attribs.get(&slot) {
            for &attrib in attribs {
                if !visited.contains(&attrib) {
                    queue.push(attrib);
                }
            }
        }
    }

    let mut slots: Vec<i64> = visited.into_iter().collect();
    slots.sort_unstable();
    let mut records = Vec::with_capacity(slots.len());
    for slot in slots {
        let rev = versions.get(&slot)?;
        let key = archive.record_key(*rev)?;
        if archive.slot_of(key)?.get() != slot {
            return None;
        }
        records.push(lease.materialize_as(key, ledger, authority).ok()?);
    }
    Some(records)
}

fn decode_kind_table(
    ctx: &DecodeContext<'_>,
    table: &[&cadmpeg_asm::sab::Record],
    (header, subtypes, input_bytes): (
        &KernelHeader,
        &cadmpeg_asm::nurbs::toks::SubtypeTable,
        usize,
    ),
    slot: i64,
) -> Result<Result<Option<Box<Topology>>, Unbuilt>, CodecError> {
    ctx.scratch(input_bytes, |scratch| {
        let brep = match cadmpeg_asm::brep::inspect_with_table(
            scratch,
            table,
            (Some(header), subtypes),
            "f3d:history",
            cadmpeg_f3d_native::ids::ID_FORMAT,
        ) {
            Ok(brep) => brep,
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(_) => return Ok(None),
        };
        let Some(body) = brep
            .bodies
            .iter()
            .find(|body| super::body_closures::stable_ref(body.id.as_str()) == Some(slot))
            .map(|body| body.id.clone())
        else {
            return Ok(None);
        };
        let graph = cadmpeg_asm::brep::transfer::transfer_inspection(scratch, brep)?;
        match extract(scratch, &graph.geometry, body.as_str())? {
            Extract::Nest(topology) => Ok(Some(topology)),
            Extract::Absent | Extract::NotClosed => Ok(None),
        }
    })
    .map(|decoded| decoded.map_err(Unbuilt::Bounded))
}

fn read_kind_from_legacy(
    ctx: &DecodeContext<'_>,
    (cached, versions): (
        &cadmpeg_f3d_native::history_records::CachedRecordArchive,
        &FastMap<i64, i64>,
    ),
    (header, input_bytes): (&KernelHeader, usize),
    slot: i64,
) -> Result<Result<BodyKind, Unbuilt>, CodecError> {
    let decoded = match materialize_hashed_table(versions, &cached.archive) {
        Some(table) => {
            decode_kind_table(ctx, &table, (header, &cached.subtypes, input_bytes), slot)?
        }
        None => Ok(None),
    };
    let topology = match decoded {
        Ok(Some(topology)) => topology,
        Ok(None) => return Ok(Err(Unbuilt::Undecoded)),
        Err(unbuilt) => return Ok(Err(unbuilt)),
    };
    Ok(ctx
        .scratch(input_bytes, |scratch| {
            let kind = topology.bodies.first().map(|body| body.kind);
            let valid = cadmpeg_ir::admit_closed_topology(scratch, *topology)?;
            Ok(kind.filter(|_| valid).ok_or(Unbuilt::Undecoded))
        })?
        .unwrap_or_else(|limit| Err(Unbuilt::Bounded(limit))))
}

fn read_kind_from_lease(
    ctx: &DecodeContext<'_>,
    (lease, versions): (&ArchiveLease<'_>, &FastMap<i64, i64>),
    (header, input_bytes): (&KernelHeader, usize),
    (ledger, authority): (&MemoryLedger, ExecutionAuthority),
    slot: i64,
) -> Result<Result<BodyKind, Unbuilt>, CodecError> {
    let Ok(subtypes) = subtype_table_from_lease(lease, ledger, authority) else {
        return Ok(Err(Unbuilt::Undecoded));
    };
    let decoded = match body_record_closure_from_lease(versions, lease, ledger, authority, slot) {
        Some(subset) => {
            let refs: Vec<&_> = subset.iter().map(ArchivedRecord::as_record).collect();
            decode_kind_table(ctx, &refs, (header, &subtypes, input_bytes), slot)?
        }
        None => Ok(None),
    };
    let decoded = match decoded {
        Ok(None) => match materialize_hashed_table_from_lease(versions, lease, ledger, authority) {
            Some(table) => {
                let refs: Vec<&_> = table.iter().map(ArchivedRecord::as_record).collect();
                decode_kind_table(ctx, &refs, (header, &subtypes, input_bytes), slot)?
            }
            None => Ok(None),
        },
        decoded => decoded,
    };
    let topology = match decoded {
        Ok(Some(topology)) => topology,
        Ok(None) => return Ok(Err(Unbuilt::Undecoded)),
        Err(unbuilt) => return Ok(Err(unbuilt)),
    };
    Ok(ctx
        .scratch(input_bytes, |scratch| {
            let kind = topology.bodies.first().map(|body| body.kind);
            let valid = cadmpeg_ir::admit_closed_topology(scratch, *topology)?;
            Ok(kind.filter(|_| valid).ok_or(Unbuilt::Undecoded))
        })?
        .unwrap_or_else(|limit| Err(Unbuilt::Bounded(limit))))
}

enum Unbuilt {
    Undecoded,
    Bounded(ResourceLimit),
}

enum Extract {
    Nest(Box<Topology>),
    Absent,
    NotClosed,
}

fn solve(topology: &mut Topology) -> bool {
    for surface in &mut topology.surfaces {
        surface.source_object = None;
        if let SurfaceGeometry::Procedural { cache, .. } = &mut surface.geometry {
            let Some(cache) = cache.take() else {
                return false;
            };
            surface.geometry = SurfaceGeometry::Solved(cache);
        }
        if matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
        ) {
            return false;
        }
    }
    for curve in &mut topology.curves {
        curve.source_object = None;
        if let CurveGeometry::Procedural { cache, .. } = &mut curve.geometry {
            let Some(cache) = cache.take() else {
                return false;
            };
            curve.geometry = CurveGeometry::Solved(cache);
        }
        if matches!(
            curve.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
        ) {
            return false;
        }
    }
    true
}

fn extract(
    ctx: &DecodeContext<'_>,
    geometry: &Topology,
    body: &str,
) -> Result<Extract, CodecError> {
    let Some(root) = geometry
        .bodies
        .iter()
        .find(|candidate| candidate.id.as_str() == body)
    else {
        return Ok(Extract::Absent);
    };
    let reached = BodyIndex::new(geometry).reach(UsedRecord::Body(&root.id));
    let mut topology = geometry.subset(|id| reached.contains(id));
    if !solve(&mut topology) {
        return Ok(Extract::Absent);
    }
    if !is_self_contained(ctx, geometry, &reached)? {
        return Ok(Extract::NotClosed);
    }
    Ok(Extract::Nest(Box::new(topology)))
}

#[cfg(test)]
mod tests;
