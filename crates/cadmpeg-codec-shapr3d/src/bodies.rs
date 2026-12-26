// SPDX-License-Identifier: Apache-2.0
//! Parasolid body extraction from `Shapr3D` workspace tables.
//!
//! Storage priority follows `docs/formats/shapr3d.md`:
//! 1. Chunked `BodyRevisionBlocks` (paired with optional `BodyRevisionDeltas`).
//! 2. Single-row `BodyRevisionPartitions`.
//! 3. Legacy `Shapes`.
//! 4. Fallback `HistoryImportedBodies` (with optional `HistoryImportedPrototypes`).
//!
//! Each body stream is decoded independently through the shared
//! `cadmpeg_parasolid::xt::driver::decode` path so one unreadable body charges
//! a loss for that body without aborting the workspace.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::StreamHandle;
use cadmpeg_ir::document::{CadIr, SourceMeta};
use cadmpeg_ir::ids::{BodyId, FaceId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Body;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_ir::{AnnotationBuilder, SourceFidelity, StreamName};
use cadmpeg_parasolid::deltas::replay::MainLine;
use cadmpeg_parasolid::records::deltas::DeltasEnd;
use cadmpeg_parasolid::records::node_type::{ATTRIB_DEF, ATT_DEF_ID};
use cadmpeg_parasolid::records::{DeltasRecords, PrimaryRecords};
use cadmpeg_parasolid::xt::attribute::{attribute_facts_with_primary, AttributeUnresolved};
use cadmpeg_parasolid::xt::driver::{XtHost, XtHostHooks};
use cadmpeg_parasolid::xt::emitted::project::site::BoundaryCompletion;
use cadmpeg_parasolid::xt::emitted::project::EdgeAdmission;
use cadmpeg_parasolid::xt::graph::ParsedStreams;
use cadmpeg_parasolid::xt::identity::{
    ParasolidAnnotationProfile, XtIdScope, XtIdentityKind, XtIdentityProfile, XtProfiles,
    XtScopeRole,
};
use cadmpeg_parasolid::xt::issue::{completion_losses, XtCompletionLoss};
use cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;
use cadmpeg_parasolid::xt::node_kind::NodeKind;
use cadmpeg_parasolid::xt::policy::{
    EmittedProjectionHost, IdentityCandidate, ParasolidProjectionPolicy, XtExactness, XtKeySources,
    XtProjectionSite,
};
use cadmpeg_parasolid::xt::stream::{
    self, description_kind, holds_no_node, DescriptionKind, TransmitForm,
};
use cadmpeg_parasolid::xt::transfer::attribute::{
    attach_attributes, stream_attributes, StreamAttributes,
};
use cadmpeg_parasolid::xt::{XtKind, XtOrigin, XtStream};
use cadmpeg_parasolid::Carrier;

use crate::dialect;
use crate::history::refs::PartitionTopology;
use crate::items::BodySourceRef;
use crate::loss::Shapr3dLossCode;
use crate::msgpack;
use crate::names::{self, ReplayResult};
use crate::sqlite::{ScanOutcome, SqliteDb};

const STABLE_PHASE: i64 = 2;

#[derive(Debug, Default)]
pub(crate) struct BodyDecodeOutcome {
    pub(crate) transferred: bool,
    pub(crate) scan_capped: bool,
    pub(crate) body_sources: Vec<BodySourceRef>,
    pub(crate) partition_topologies: BTreeMap<i64, PartitionTopology>,
    pub(crate) imported_topologies: BTreeMap<i64, (BodyId, PartitionTopology)>,
}

struct BodySource {
    label: String,
    scope: String,
    bytes: Arc<[u8]>,
    visible: Option<bool>,
    transform: Option<Transform>,
    partition_id: Option<i64>,
    instance_tag: Option<i64>,
    shape_id: Option<String>,
    import_body_id: Option<i64>,
}

struct DecodeSink {
    unknowns: Vec<UnknownRecord>,
    given_up: Vec<GivenUpPart>,
    body_sources: Vec<BodySourceRef>,
    partition_topologies: BTreeMap<i64, PartitionTopology>,
    imported_topologies: BTreeMap<i64, (BodyId, PartitionTopology)>,
    collect_history_topology: bool,
    losses: Vec<LossNote>,
}

pub(crate) fn decode_bodies(
    ctx: &DecodeContext<'_>,
    db: &SqliteDb<'_>,
    replay: Option<&ReplayResult>,
    collect_history_topology: bool,
    ir: &mut CadIr,
    source_fidelity: &mut SourceFidelity,
    losses: &mut Vec<LossNote>,
) -> Result<BodyDecodeOutcome, CodecError> {
    let mut scan_capped = false;
    let sources = collect_body_sources(ctx, db, replay, losses, &mut scan_capped)?;

    let mut sink = DecodeSink {
        unknowns: Vec::new(),
        given_up: Vec::new(),
        body_sources: Vec::new(),
        partition_topologies: BTreeMap::new(),
        imported_topologies: BTreeMap::new(),
        collect_history_topology,
        losses: std::mem::take(losses),
    };
    for source in sources {
        decode_one_body(ctx, &source, ir, source_fidelity, &mut sink)?;
    }
    *losses = sink.losses;

    if !sink.unknowns.is_empty() {
        source_fidelity.attach_native_unknown_records(ir, "shapr3d", sink.unknowns, ctx)?;
    }
    if !sink.given_up.is_empty() {
        losses.extend(GivenUpPart::commit_all(
            sink.given_up,
            ctx,
            ir,
            source_fidelity,
        )?);
    }

    let transferred = !ir.geometry.bodies.is_empty()
        || !ir.geometry.faces.is_empty()
        || !ir.geometry.surfaces.is_empty()
        || !ir.geometry.points.is_empty();
    Ok(BodyDecodeOutcome {
        transferred,
        scan_capped,
        body_sources: sink.body_sources,
        partition_topologies: sink.partition_topologies,
        imported_topologies: sink.imported_topologies,
    })
}

fn collect_body_sources(
    ctx: &DecodeContext<'_>,
    db: &SqliteDb<'_>,
    replay: Option<&ReplayResult>,
    losses: &mut Vec<LossNote>,
    scan_capped: &mut bool,
) -> Result<Vec<BodySource>, CodecError> {
    if db.table_has_rows("BodyRevisionBlocks")? {
        let (sources, has_live_rows) =
            collect_chunked_revisions(ctx, db, replay, losses, scan_capped)?;
        if has_live_rows {
            return Ok(sources);
        }
    }
    if db.table_has_rows("BodyRevisionPartitions")? {
        let (sources, has_live_rows) =
            collect_single_partitions(ctx, db, replay, losses, scan_capped)?;
        if has_live_rows {
            return Ok(sources);
        }
    }
    if db.table_has_rows("Shapes")? {
        let (sources, has_live_rows) = collect_shapes(db, losses, scan_capped)?;
        if has_live_rows {
            return Ok(sources);
        }
    }
    if db.table_has_rows("HistoryImportedBodies")? {
        return collect_imported_bodies(db, losses, scan_capped);
    }
    Ok(Vec::new())
}

fn collect_chunked_revisions(
    ctx: &DecodeContext<'_>,
    db: &SqliteDb<'_>,
    replay: Option<&ReplayResult>,
    losses: &mut Vec<LossNote>,
    scan_capped: &mut bool,
) -> Result<(Vec<BodySource>, bool), CodecError> {
    let allowance = usize::try_from(ctx.per_expand_allowance()).ok();
    let mut stable_chunks: BTreeMap<i64, Vec<(i64, Vec<u8>)>> = BTreeMap::new();
    let mut uncommitted_pids: BTreeSet<i64> = BTreeSet::new();
    let mut has_phase_col = false;

    let outcome = db.scan_table("BodyRevisionBlocks", |row| {
        if row.has_column("IsDeleted") && row.get_bool("IsDeleted").unwrap_or(false) {
            return Ok(());
        }
        let Some(pid) = row.get_i64("PartitionID") else {
            return Ok(());
        };
        let chunk_idx = row.get_i64("ChunkIndex").unwrap_or(0);
        if row.has_column("Phase") {
            has_phase_col = true;
            let phase = row.get_i64("Phase").unwrap_or(0);
            if phase != STABLE_PHASE {
                if row.get_bytes("Block").is_some_and(|b| !b.is_empty()) {
                    uncommitted_pids.insert(pid);
                }
                return Ok(());
            }
        }
        let Some(bytes) = row.get_bytes("Block") else {
            losses.push(Shapr3dLossCode::BodyUnreadable.note(format!(
                "partition {pid} chunk {chunk_idx} has a null Block payload"
            )));
            return Ok(());
        };
        if bytes.is_empty() {
            return Ok(());
        }
        stable_chunks
            .entry(pid)
            .or_default()
            .push((chunk_idx, bytes.to_vec()));
        Ok(())
    })?;
    *scan_capped |= outcome == ScanOutcome::Capped;

    if has_phase_col {
        let uncommitted_only = uncommitted_pids
            .iter()
            .filter(|pid| !stable_chunks.contains_key(pid))
            .count();
        if uncommitted_only > 0 {
            losses.push(Shapr3dLossCode::BodyRevisionUncommitted.note(format!(
                "{uncommitted_only} partition(s) exist only in uncommitted revision phases (< {STABLE_PHASE})"
            )));
        }
    }
    if stable_chunks.is_empty() {
        return Ok((Vec::new(), false));
    }

    let mut delta_chunks: BTreeMap<i64, Vec<(i64, Vec<u8>)>> = BTreeMap::new();
    if db.table_has_rows("BodyRevisionDeltas")? {
        let outcome = db.scan_table("BodyRevisionDeltas", |row| {
            if row.has_column("IsDeleted") && row.get_bool("IsDeleted").unwrap_or(false) {
                return Ok(());
            }
            if row.has_column("Phase") && row.get_i64("Phase").unwrap_or(0) != STABLE_PHASE {
                return Ok(());
            }
            let Some(pid) = row.get_i64("PartitionID") else {
                return Ok(());
            };
            let chunk_idx = row.get_i64("ChunkIndex").unwrap_or(0);
            if let Some(bytes) = row.get_bytes("Delta") {
                if !bytes.is_empty() {
                    delta_chunks
                        .entry(pid)
                        .or_default()
                        .push((chunk_idx, bytes.to_vec()));
                }
            }
            Ok(())
        })?;
        *scan_capped |= outcome == ScanOutcome::Capped;
    }

    let mut sources = Vec::new();
    for (pid, chunks) in stable_chunks {
        if replay.is_some_and(|r| r.deleted_partitions.contains(&pid)) {
            continue;
        }
        let Some(bytes) = assemble_chunks(pid, "Block", chunks, allowance, losses) else {
            continue;
        };
        if let Some(d_chunks) = delta_chunks.remove(&pid) {
            match assemble_chunks(pid, "Delta", d_chunks, allowance, losses) {
                Some(delta_bytes) => {
                    if let Some(reason) = delta_state_assumption(&delta_bytes)? {
                        losses.push(
                            Shapr3dLossCode::BodyDeltaUnverified
                                .note(format!("partition {pid}: {reason}")),
                        );
                    }
                }
                None => {
                    losses.push(Shapr3dLossCode::BodyDeltaUnverified.note(format!(
                        "partition {pid}: paired delta chunks are incomplete or duplicated"
                    )));
                }
            }
        }
        push_partition_sources(&mut sources, pid, Arc::from(bytes), replay);
    }
    Ok((sources, true))
}

fn assemble_chunks(
    pid: i64,
    kind: &str,
    mut chunks: Vec<(i64, Vec<u8>)>,
    allowance: Option<usize>,
    losses: &mut Vec<LossNote>,
) -> Option<Vec<u8>> {
    chunks.sort_by_key(|(idx, _)| *idx);
    let mut total = 0usize;
    for (expected, (idx, data)) in chunks.iter().enumerate() {
        let Ok(expected_idx) = i64::try_from(expected) else {
            losses.push(
                Shapr3dLossCode::BodyChunkIncomplete
                    .note(format!("partition {pid} {kind} chunk count overflows i64")),
            );
            return None;
        };
        if *idx != expected_idx {
            losses.push(Shapr3dLossCode::BodyChunkIncomplete.note(format!(
                "partition {pid} {kind} chunks are non-contiguous or duplicated (expected {expected_idx}, found {idx})"
            )));
            return None;
        }
        let Some(next) = total.checked_add(data.len()) else {
            losses.push(Shapr3dLossCode::BodyUnreadable.note(format!(
                "partition {pid} {kind} assembled length overflows usize"
            )));
            return None;
        };
        if allowance.is_some_and(|limit| next > limit) {
            losses.push(Shapr3dLossCode::BodyUnreadable.note(format!(
                "partition {pid} {kind} assembled length ({next} bytes) exceeds per-expand allowance"
            )));
            return None;
        }
        total = next;
    }
    let mut out = Vec::with_capacity(total);
    for (_, data) in chunks {
        out.extend_from_slice(&data);
    }
    Some(out)
}

fn push_partition_sources(
    sources: &mut Vec<BodySource>,
    pid: i64,
    bytes: Arc<[u8]>,
    replay: Option<&ReplayResult>,
) {
    let instances = replay
        .map(|r| r.live_instances_for_partition(pid))
        .unwrap_or_default();
    match instances.as_slice() {
        [] => sources.push(BodySource {
            label: format!("partition {pid}"),
            scope: signed_scope('p', pid),
            bytes,
            visible: None,
            transform: None,
            partition_id: Some(pid),
            instance_tag: None,
            shape_id: None,
            import_body_id: None,
        }),
        [only] => sources.push(BodySource {
            label: format!("partition {pid}"),
            scope: signed_scope('p', pid),
            bytes,
            visible: None,
            transform: None,
            partition_id: Some(pid),
            instance_tag: Some(only.tag),
            shape_id: None,
            import_body_id: None,
        }),
        many => {
            let pid_scope = signed_scope('p', pid);
            for inst in many {
                let tag_scope = signed_scope('t', inst.tag);
                sources.push(BodySource {
                    label: format!("partition {pid} instance {}", inst.tag),
                    scope: format!("{pid_scope}{tag_scope}"),
                    bytes: Arc::clone(&bytes),
                    visible: None,
                    transform: None,
                    partition_id: Some(pid),
                    instance_tag: Some(inst.tag),
                    shape_id: None,
                    import_body_id: None,
                });
            }
        }
    }
}

fn collect_single_partitions(
    _ctx: &DecodeContext<'_>,
    db: &SqliteDb<'_>,
    replay: Option<&ReplayResult>,
    losses: &mut Vec<LossNote>,
    scan_capped: &mut bool,
) -> Result<(Vec<BodySource>, bool), CodecError> {
    struct PartitionPayload {
        block: Vec<u8>,
        deltas: Option<Vec<u8>>,
    }

    struct PartitionRow {
        phase: Option<i64>,
        payload: Option<PartitionPayload>,
    }

    let mut rows: BTreeMap<i64, PartitionRow> = BTreeMap::new();
    let outcome = db.scan_table("BodyRevisionPartitions", |row| {
        let Some(pid) = row.get_i64("PartitionID") else {
            return Ok(());
        };
        let is_deleted = row.has_column("IsDeleted") && row.get_bool("IsDeleted").unwrap_or(false);
        let phase = row
            .has_column("Phase")
            .then(|| row.get_i64("Phase").unwrap_or(0));
        let replace = match (rows.get(&pid), phase) {
            (None, _) => true,
            (Some(existing), Some(new_phase)) => existing
                .phase
                .is_none_or(|old| new_phase > old || (new_phase == old && is_deleted)),
            (Some(_), None) => is_deleted,
        };
        if !replace {
            return Ok(());
        }
        if is_deleted {
            rows.insert(
                pid,
                PartitionRow {
                    phase,
                    payload: None,
                },
            );
            return Ok(());
        }
        let Some(block) = row.get_bytes("Block") else {
            losses.push(
                Shapr3dLossCode::BodyUnreadable
                    .note(format!("partition {pid} has a null Block payload")),
            );
            return Ok(());
        };
        if block.is_empty() {
            return Ok(());
        }
        let deltas = row
            .get_bytes("Deltas")
            .filter(|b| !b.is_empty())
            .map(<[u8]>::to_vec);
        rows.insert(
            pid,
            PartitionRow {
                phase,
                payload: Some(PartitionPayload {
                    block: block.to_vec(),
                    deltas,
                }),
            },
        );
        Ok(())
    })?;
    *scan_capped |= outcome == ScanOutcome::Capped;

    let live_rows: Vec<(i64, PartitionPayload)> = rows
        .into_iter()
        .filter_map(|(pid, entry)| Some((pid, entry.payload?)))
        .collect();
    if live_rows.is_empty() {
        return Ok((Vec::new(), false));
    }
    let mut sources = Vec::new();
    for (pid, entry) in live_rows {
        if replay.is_some_and(|r| r.deleted_partitions.contains(&pid)) {
            continue;
        }
        if let Some(delta_bytes) = entry.deltas {
            if let Some(reason) = delta_state_assumption(&delta_bytes)? {
                losses.push(
                    Shapr3dLossCode::BodyDeltaUnverified.note(format!("partition {pid}: {reason}")),
                );
            }
        }
        push_partition_sources(&mut sources, pid, Arc::from(entry.block), replay);
    }
    Ok((sources, true))
}

fn collect_shapes(
    db: &SqliteDb<'_>,
    losses: &mut Vec<LossNote>,
    scan_capped: &mut bool,
) -> Result<(Vec<BodySource>, bool), CodecError> {
    let mut sources = Vec::new();
    let mut index = 0usize;
    let mut saw_payload = false;
    let outcome = db.scan_table("Shapes", |row| {
        let key = shape_key(&row, index);
        index += 1;
        let Some(bytes) = row.get_bytes("ShapeData") else {
            saw_payload = true;
            losses.push(
                Shapr3dLossCode::BodyUnreadable
                    .note(format!("shape {key} has a null ShapeData payload")),
            );
            return Ok(());
        };
        if bytes.is_empty() {
            return Ok(());
        }
        saw_payload = true;
        let visible = row
            .has_column("Hidden")
            .then(|| row.get_bool("Hidden"))
            .flatten()
            .map(|hidden| !hidden);
        sources.push(BodySource {
            label: format!("shape {key}"),
            scope: format!("s{key}"),
            bytes: Arc::from(bytes.to_vec()),
            visible,
            transform: None,
            partition_id: None,
            instance_tag: None,
            shape_id: Some(key),
            import_body_id: None,
        });
        Ok(())
    })?;
    *scan_capped |= outcome == ScanOutcome::Capped;
    Ok((sources, saw_payload))
}

fn collect_imported_bodies(
    db: &SqliteDb<'_>,
    losses: &mut Vec<LossNote>,
    scan_capped: &mut bool,
) -> Result<Vec<BodySource>, CodecError> {
    let mut prototypes: BTreeMap<i64, Arc<[u8]>> = BTreeMap::new();
    if db.table_has_rows("HistoryImportedPrototypes")? {
        let outcome = db.scan_table("HistoryImportedPrototypes", |row| {
            let Some(proto_id) = row.get_i64("ImportedPrototypeID") else {
                return Ok(());
            };
            if let Some(bytes) = row.get_bytes("BodyData") {
                if !bytes.is_empty() {
                    prototypes.insert(proto_id, Arc::from(bytes.to_vec()));
                }
            }
            Ok(())
        })?;
        *scan_capped |= outcome == ScanOutcome::Capped;
    }

    let mut sources = Vec::new();
    let outcome = db.scan_table("HistoryImportedBodies", |row| {
        let Some(import_id) = row.get_i64("ImportedBodyID") else {
            return Ok(());
        };
        let bytes = if let Some(proto_id) = row.get_i64("ImportedPrototypeID") {
            let Some(data) = prototypes.get(&proto_id) else {
                losses.push(Shapr3dLossCode::BodyUnreadable.note(format!(
                    "import {import_id} references missing prototype {proto_id}"
                )));
                return Ok(());
            };
            Arc::clone(data)
        } else if let Some(data) = row.get_bytes("BodyData") {
            if data.is_empty() {
                return Ok(());
            }
            Arc::from(data.to_vec())
        } else if row.has_column("ImportedPrototypeID") {
            losses.push(
                Shapr3dLossCode::BodyUnreadable
                    .note(format!("import {import_id} is missing ImportedPrototypeID")),
            );
            return Ok(());
        } else {
            losses.push(Shapr3dLossCode::BodyUnreadable.note(format!(
                "import {import_id} has neither ImportedPrototypeID nor BodyData"
            )));
            return Ok(());
        };

        let transform = if row.has_column("Transform") {
            match row.get_bytes("Transform") {
                Some(raw) if !raw.is_empty() => match decode_transform_matrix(raw) {
                    Ok(t) => t,
                    Err(reason) => {
                        losses.push(
                            Shapr3dLossCode::BodyTransformUnreadable
                                .note(format!("import {import_id}: {reason}")),
                        );
                        None
                    }
                },
                _ => None,
            }
        } else {
            None
        };

        sources.push(BodySource {
            label: format!("import {import_id}"),
            scope: signed_scope('i', import_id),
            bytes,
            visible: None,
            transform,
            partition_id: None,
            instance_tag: None,
            shape_id: None,
            import_body_id: Some(import_id),
        });
        Ok(())
    })?;
    *scan_capped |= outcome == ScanOutcome::Capped;
    Ok(sources)
}

pub(crate) fn shape_key(row: &crate::sqlite::Row<'_, '_>, fallback: usize) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    if let Some(id) = row.get_i64("ShapeID") {
        return signed_scope('r', id);
    }
    if let Some(bytes) = row.get_bytes("ShapeID") {
        if !bytes.is_empty() {
            if let Ok(text) = std::str::from_utf8(bytes) {
                if !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric()) {
                    return text.to_ascii_lowercase();
                }
            }
            let mut hex = String::with_capacity(bytes.len() * 2);
            for &b in bytes {
                hex.push(char::from(HEX[usize::from(b >> 4)]));
                hex.push(char::from(HEX[usize::from(b & 0x0f)]));
            }
            return hex;
        }
    }
    fallback.to_string()
}

fn signed_scope(prefix: char, id: i64) -> String {
    if id >= 0 {
        format!("{prefix}{id}")
    } else {
        let mag = id.unsigned_abs();
        format!("{prefix}n{mag}")
    }
}

fn decode_transform_matrix(bytes: &[u8]) -> Result<Option<Transform>, String> {
    let value = msgpack::decode(bytes).map_err(|err| format!("transform decode failed: {err}"))?;
    let mat = names::rigid_mat4_from_msgpack(&value)
        .ok_or_else(|| "transform is not a rigid 4x4 MessagePack matrix".to_owned())?;
    if names::is_identity_mat4(&mat) {
        return Ok(None);
    }
    let transform = names::mat4_meters_to_transform(&mat)
        .ok_or_else(|| "transform produced non-finite mm entries".to_owned())?;
    Ok(Some(transform))
}

fn delta_state_assumption(delta_bytes: &[u8]) -> Result<Option<String>, CodecError> {
    let payload = if delta_bytes.starts_with(b"PS") {
        delta_bytes
    } else if let Some((start, _)) = cadmpeg_parasolid::xt::file::after_header(delta_bytes) {
        let rest = &delta_bytes[start..];
        if rest.starts_with(b"PS") {
            rest
        } else {
            return Ok(Some(
                "paired delta stream lacks a Parasolid binary signature".to_owned(),
            ));
        }
    } else {
        return Ok(Some(
            "paired delta stream header is incomplete or malformed".to_owned(),
        ));
    };

    let records = match DeltasRecords::read(payload) {
        Ok(records) => records,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            return Ok(Some(format!(
                "paired delta stream could not be read: {error}"
            )));
        }
    };
    if *records.end() != DeltasEnd::Complete {
        return Ok(Some(
            "paired delta stream did not frame completely".to_owned(),
        ));
    }
    if let Err(reason) = verify_delta_marks(&records) {
        return Ok(Some(reason));
    }
    Ok(None)
}

fn verify_delta_marks(records: &DeltasRecords<'_>) -> Result<(), String> {
    let line =
        MainLine::read(records).map_err(|error| format!("delta main line is invalid: {error}"))?;
    if line.marks().is_empty() {
        return Err("delta stream has no current mark".to_owned());
    }
    Ok(())
}

struct Shapr3dIdentity {
    scope: String,
}

impl XtIdentityProfile for Shapr3dIdentity {
    fn format(&self) -> &'static str {
        "shapr3d"
    }

    fn kind(&self, kind: XtIdentityKind) -> &'static str {
        match kind {
            XtIdentityKind::NurbsPcurve => "nurbs-pcurve",
            other => other.parasolid_name(),
        }
    }

    fn scope(&self, _role: XtScopeRole) -> Result<XtIdScope, CodecError> {
        XtIdScope::new("shapr3d", &self.scope)
    }

    fn stream_name(&self, _ordinal: usize, kind_label: &str) -> Result<StreamName, CodecError> {
        StreamName::try_from(format!("shapr3d:{}:{kind_label}", self.scope))
            .map_err(CodecError::malformed)
    }
}

struct CompletionPolicy<'p>(ParasolidProjectionPolicy<'p>);

impl EmittedProjectionHost for CompletionPolicy<'_> {
    fn profiles(&self) -> XtProfiles<'_> {
        self.0.profiles()
    }

    fn identity_key(
        &self,
        site: XtProjectionSite,
        candidate: &IdentityCandidate<'_>,
    ) -> XtKeySources {
        if candidate.composite.is_some() {
            return XtKeySources::Composite;
        }
        self.0.identity_key(site, candidate)
    }

    fn annotation_label(&self, site: XtProjectionSite) -> Option<&'static str> {
        self.0.annotation_label(site)
    }

    fn annotation_exactness(&self, site: XtProjectionSite) -> Option<XtExactness> {
        self.0.annotation_exactness(site)
    }

    fn annotation_fields(&self, site: XtProjectionSite) -> &'static [(&'static str, XtExactness)] {
        self.0.annotation_fields(site)
    }
}

struct Admission<'a, 'ctx>(&'a DecodeContext<'ctx>);

impl EdgeAdmission for Admission<'_, '_> {
    fn admit_entity(&mut self) -> Result<(), CodecError> {
        self.0.charge_entities(1, "admit Shapr3D B-rep entity")?;
        Ok(())
    }
}

struct BodyHost {
    name: StreamName,
    scope: String,
    admitted_entities: u64,
    retained: bool,
    face_node_ids: BTreeMap<String, i64>,
    attributes: Vec<StreamAttributes>,
    unresolved_attributes: Vec<AttributeUnresolved>,
    collect_topology: bool,
    topology: Option<PartitionTopology>,
}

impl XtHostHooks for BodyHost {
    fn completes_boundaries(&self) -> bool {
        true
    }

    fn ring_partners(&self) -> cadmpeg_parasolid::xt::project::RingPartners {
        cadmpeg_parasolid::xt::project::RingPartners::Required
    }

    fn source_meta(&mut self, _parsed: &ParsedStreams<'_>) -> Result<SourceMeta, CodecError> {
        Ok(SourceMeta::classified(
            dialect::layers(Vec::new()),
            BTreeMap::new(),
        ))
    }

    fn admitted_entities(&mut self) -> (&mut u64, &'static str) {
        (
            &mut self.admitted_entities,
            "admit Shapr3D Parasolid entities",
        )
    }

    fn extract_native(
        &mut self,
        _ctx: &DecodeContext<'_>,
        parsed: &mut ParsedStreams<'_>,
    ) -> Result<(), CodecError> {
        let stream = parsed.stream(0);
        let graph = &stream.graph;
        if let Ok(scope) = XtIdScope::new("shapr3d", &self.scope) {
            for node in graph.nodes() {
                if node.kind() == NodeKind::Face {
                    if let (Some(node_id), Ok(face_id)) = (
                        node.node_id(),
                        scope.id_from_display_kind::<FaceId>("face", node.xmt()),
                    ) {
                        self.face_node_ids
                            .insert(face_id.as_str().to_owned(), i64::from(node_id));
                    }
                }
            }
        }
        if self.collect_topology {
            let topo_scope = format!("shapr3d:{}", self.scope);
            self.topology = Some(PartitionTopology::from_graph(graph, &topo_scope, None));
        }
        let facts = attribute_facts_with_primary(stream.source, parsed.primary(0))?;
        self.attributes.push(stream_attributes(graph, 0, facts));
        Ok(())
    }

    fn apply_body_selection(&mut self, _ir: &mut CadIr) -> Result<(), CodecError> {
        Ok(())
    }

    fn attach_native(
        &mut self,
        _ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        annotations: &mut AnnotationBuilder,
        _unknowns: &mut Vec<UnknownRecord>,
    ) -> Result<(), CodecError> {
        let identity = Shapr3dIdentity {
            scope: self.scope.clone(),
        };
        let profiles = XtProfiles::new(&identity, &ParasolidAnnotationProfile);
        let labels = BTreeMap::from([(0, self.scope.clone())]);
        let unresolved = attach_attributes(
            ir,
            annotations,
            profiles,
            &labels,
            std::mem::take(&mut self.attributes),
            &BTreeMap::new(),
        )?;
        for face in &mut ir.geometry.faces {
            if face.name.as_deref() == Some("NONE") {
                face.name = None;
            }
        }
        self.unresolved_attributes
            .extend(unresolved.into_iter().map(|(_, fact)| fact));
        Ok(())
    }

    fn retain_stream_data(
        &mut self,
        ctx: &DecodeContext<'_>,
        _stream_index: usize,
        stream: &XtStream<'_>,
        unknown: &mut UnknownRecord,
    ) -> Result<(), CodecError> {
        if unknown.data().is_some() || self.retained {
            return Ok(());
        }
        ctx.retain_bytes(
            u64_from_index(stream.bytes.len()),
            "retain Shapr3D Parasolid transmit bytes",
        )?;
        unknown.retain_data(stream.bytes.to_vec());
        self.retained = true;
        Ok(())
    }

    fn stream_name(&self, _stream_index: usize, _stream: &XtStream<'_>) -> Option<StreamName> {
        Some(self.name.clone())
    }
}

fn decode_one_body(
    ctx: &DecodeContext<'_>,
    source: &BodySource,
    ir: &mut CadIr,
    source_fidelity: &mut SourceFidelity,
    sink: &mut DecodeSink,
) -> Result<(), CodecError> {
    let unknowns = &mut sink.unknowns;
    let given_up = &mut sink.given_up;
    let body_sources = &mut sink.body_sources;
    let collect_history_topology = sink.collect_history_topology;
    let losses = &mut sink.losses;
    let label = &source.label;
    let payload = if source.bytes.starts_with(b"PS") {
        &source.bytes[..]
    } else if let Some((start, _)) = cadmpeg_parasolid::xt::file::after_header(&source.bytes) {
        &source.bytes[start..]
    } else {
        losses.push(Shapr3dLossCode::BodyUnreadable.note(format!(
            "{label}: payload lacks a Parasolid transmit header"
        )));
        return Ok(());
    };
    let Some(header) = stream::read(payload, TransmitForm::Transmit) else {
        losses.push(Shapr3dLossCode::BodyUnreadable.note(format!(
            "{label}: Parasolid transmit header is incomplete or malformed"
        )));
        return Ok(());
    };
    let kind = match description_kind(header.description) {
        DescriptionKind::Partition => XtKind::Partition,
        DescriptionKind::Plain => XtKind::Plain,
        DescriptionKind::Mesh => {
            losses.push(Shapr3dLossCode::BodySourceUnsupported.note(format!(
                "{label}: standalone Parasolid mesh stream is not yet transferable"
            )));
            return Ok(());
        }
        DescriptionKind::Deltas | DescriptionKind::Unresolved => {
            losses.push(Shapr3dLossCode::BodySourceUnsupported.note(format!(
                "{label}: Parasolid stream description is neither a partition nor a transmit body"
            )));
            return Ok(());
        }
    };
    let stripped = match cadmpeg_parasolid::records::primary::strip_user_fields(payload) {
        Ok(Some(stripped)) => {
            if stripped.any_nonzero {
                losses.push(Shapr3dLossCode::BodyPartial.note(format!(
                    "{label}: Parasolid user-field trailer ({} word(s) per node) contains nonzero bytes not yet transferred",
                    stripped.user_field_words
                )));
            }
            Some(stripped.bytes)
        }
        Ok(None) => None,
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => {
            return Err(error);
        }
        Err(error) => {
            losses.push(Shapr3dLossCode::BodyUnreadable.note(format!(
                "{label}: Parasolid user-field framing failed: {error}"
            )));
            return Ok(());
        }
    };
    let payload = stripped.as_deref().unwrap_or(payload);
    let records = match PrimaryRecords::read(payload) {
        Ok(Some(records)) if records.is_terminated() => records,
        Ok(Some(_) | None) => {
            losses.push(Shapr3dLossCode::BodyUnreadable.note(format!(
                "{label}: Parasolid node sequence does not frame to its terminator"
            )));
            return Ok(());
        }
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => {
            return Err(error);
        }
        Err(error) => {
            losses.push(Shapr3dLossCode::BodyUnreadable.note(format!(
                "{label}: Parasolid node sequence failed to frame: {error}"
            )));
            return Ok(());
        }
    };
    if holds_no_node(payload) || has_only_metadata_nodes(&records) {
        return Ok(());
    }

    let name = StreamName::try_from(format!("shapr3d:{}:parasolid", source.scope))
        .map_err(CodecError::malformed)?;
    let identity = Shapr3dIdentity {
        scope: source.scope.clone(),
    };
    let profiles = XtProfiles::new(&identity, &ParasolidAnnotationProfile);
    let streams = [XtStream {
        bytes: payload,
        origin: XtOrigin {
            carrier: Carrier::new(name.as_str().to_owned()),
            offset: 0,
            compressed: false,
        },
        kind,
        schema: None,
        mesh_file: None,
    }];
    let collect_topology = collect_history_topology
        && (source
            .partition_id
            .is_some_and(|pid| source.scope == signed_scope('p', pid))
            || source.import_body_id.is_some());
    let mut host = BodyHost {
        name: name.clone(),
        scope: source.scope.clone(),
        admitted_entities: 0,
        retained: false,
        face_node_ids: BTreeMap::new(),
        attributes: Vec::new(),
        unresolved_attributes: Vec::new(),
        collect_topology,
        topology: None,
    };
    let mut xt_host = XtHost {
        profiles,
        stream_base: 0,
        container_stream: StreamHandle::new(name.clone()),
        codec_format: cadmpeg_ir::codec_id!("shapr3d"),
        part_codec: "shapr3d",
        profile: &ParasolidFixedLayout,
        hooks: &mut host,
    };

    let mut decoded = match cadmpeg_parasolid::xt::driver::decode(ctx, &streams, &mut xt_host) {
        Ok(Ok(decoded)) => decoded,
        Ok(Err(refused)) => {
            losses.push(
                Shapr3dLossCode::BodyUnreadable
                    .note(format!("{label}: Parasolid decode refused the stream")),
            );
            given_up.extend(refused.given_up);
            return Ok(());
        }
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => {
            return Err(error);
        }
        Err(error) => {
            losses.push(
                Shapr3dLossCode::BodyUnreadable
                    .note(format!("{label}: Parasolid decode failed: {error}")),
            );
            return Ok(());
        }
    };

    let completion = cadmpeg_parasolid::xt::emitted::project::site::complete_boundaries(
        ctx,
        None,
        &mut decoded,
        &CompletionPolicy(ParasolidProjectionPolicy::new(profiles)),
        &name,
        &mut Admission(ctx),
    )?;
    cadmpeg_parasolid::xt::carrier::blend::state_blend_supports_in_rail_order(
        ctx,
        &mut decoded.ir,
        &decoded.completed_rail_orders,
    )?;
    cadmpeg_parasolid::xt::project::retain_live_annotations(
        &decoded.ir,
        &decoded.unknowns,
        &mut decoded.annotations,
    );

    let mut local_given_up = std::mem::take(&mut decoded.given_up);
    losses.extend(decoded.give_up_parts(
        ctx,
        |index| streams.get(index).map(|s| s.bytes),
        |fact| Shapr3dLossCode::BodyPartial.note(format!("{label}: {fact}")),
        &mut local_given_up,
    )?);
    given_up.extend(local_given_up);

    let facts = &decoded.losses;
    for fact in facts
        .primary
        .iter()
        .chain(&facts.native)
        .chain(&facts.transfer)
        .filter(|fact| fact.states_loss())
    {
        losses.push(Shapr3dLossCode::BodyPartial.note(format!("{label}: {fact}")));
    }
    for issue in &decoded.projection_issues {
        losses.push(Shapr3dLossCode::BodyPartial.note(format!("{label}: {issue}")));
    }
    for loss in completion_losses(&decoded.ir, &decoded.stats) {
        let text = match loss {
            XtCompletionLoss::PhasesBounded(t)
            | XtCompletionLoss::LanesUnresolved(t)
            | XtCompletionLoss::IntersectionsRejected(t) => t,
        };
        losses.push(Shapr3dLossCode::BodyPartial.note(format!("{label}: {text}")));
    }
    for text in completion_messages(completion) {
        losses.push(Shapr3dLossCode::BodyPartial.note(format!("{label}: {text}")));
    }
    for fact in &host.unresolved_attributes {
        losses.push(Shapr3dLossCode::BodyPartial.note(format!("{label}: {}", fact.message())));
    }

    let geometry = &mut decoded.ir.geometry;
    for body in &mut geometry.bodies {
        apply_source_overrides(body, source);
    }
    let body_by_region: BTreeMap<String, BodyId> = geometry
        .regions
        .iter()
        .map(|region| (region.id.as_str().to_owned(), region.body.clone()))
        .collect();
    let body_by_shell: BTreeMap<String, BodyId> = geometry
        .shells
        .iter()
        .filter_map(|shell| {
            let body = body_by_region.get(shell.region.as_str())?.clone();
            Some((shell.id.as_str().to_owned(), body))
        })
        .collect();
    let mut faces_by_body: BTreeMap<String, Vec<(FaceId, Option<i64>)>> = BTreeMap::new();
    for face in &geometry.faces {
        let node_id = host.face_node_ids.get(face.id.as_str()).copied();
        if let Some(body_id) = body_by_shell.get(face.shell.as_str()) {
            faces_by_body
                .entry(body_id.as_str().to_owned())
                .or_default()
                .push((face.id.clone(), node_id));
        }
    }
    for body in &geometry.bodies {
        let faces = faces_by_body.remove(body.id.as_str()).unwrap_or_default();
        body_sources.push(BodySourceRef {
            body_id: body.id.clone(),
            partition_id: source.partition_id,
            instance_tag: source.instance_tag,
            shape_id: source.shape_id.clone(),
            import_body_id: source.import_body_id,
            faces,
        });
    }
    if let Some(mut topo) = host.topology.take() {
        if !geometry.bodies.is_empty() {
            let unique_body = (geometry.bodies.len() == 1).then(|| geometry.bodies[0].id.clone());
            if unique_body.is_some() {
                topo.body_id.clone_from(&unique_body);
            }
            if let Some(pid) = source.partition_id {
                sink.partition_topologies.insert(pid, topo);
            } else if let Some(imp_id) = source.import_body_id {
                if let Some(body_id) = unique_body.or_else(|| topo.body_id.clone()) {
                    sink.imported_topologies.insert(imp_id, (body_id, topo));
                }
            }
        }
    }
    if geometry.bodies.is_empty()
        && geometry.surfaces.is_empty()
        && geometry.points.is_empty()
        && geometry.faces.is_empty()
        && !holds_no_node(payload)
    {
        losses.push(Shapr3dLossCode::BodyUnreadable.note(format!(
            "{label}: transmit stream framed but produced no bodies or geometry"
        )));
    }

    ir.geometry.bodies.append(&mut geometry.bodies);
    ir.geometry.regions.append(&mut geometry.regions);
    ir.geometry.shells.append(&mut geometry.shells);
    ir.geometry.faces.append(&mut geometry.faces);
    ir.geometry.loops.append(&mut geometry.loops);
    ir.geometry.coedges.append(&mut geometry.coedges);
    ir.geometry.edges.append(&mut geometry.edges);
    ir.geometry.vertices.append(&mut geometry.vertices);
    ir.geometry.points.append(&mut geometry.points);
    ir.geometry.surfaces.append(&mut geometry.surfaces);
    ir.geometry
        .procedural_surfaces
        .append(&mut geometry.procedural_surfaces);
    ir.geometry.curves.append(&mut geometry.curves);
    ir.geometry
        .procedural_curves
        .append(&mut geometry.procedural_curves);
    ir.geometry.pcurves.append(&mut geometry.pcurves);
    ir.geometry.subds.append(&mut geometry.subds);
    ir.model.attributes.append(&mut decoded.ir.model.attributes);
    unknowns.extend(decoded.unknowns);
    source_fidelity.annotations.append(decoded.annotations)?;
    Ok(())
}

fn has_only_metadata_nodes(records: &PrimaryRecords<'_>) -> bool {
    const NODE_LIST: u16 = 70;
    const NODE_POINTER_LIS_BLOCK: u16 = 74;
    const NODE_FIELD_NAMES: u16 = 99;
    const NODE_WORLD: u16 = 101;
    const NODE_KEY: u16 = 102;
    records.nodes().all(|node| {
        matches!(
            node.kind(),
            NODE_LIST
                | NODE_POINTER_LIS_BLOCK
                | ATT_DEF_ID
                | ATTRIB_DEF
                | NODE_FIELD_NAMES
                | NODE_WORLD
                | NODE_KEY
        )
    })
}

fn apply_source_overrides(body: &mut Body, source: &BodySource) {
    if let Some(visible) = source.visible {
        body.visible = Some(visible);
    }
    if let Some(transform) = source.transform {
        body.transform = Some(transform);
    }
}

fn completion_messages(completion: BoundaryCompletion) -> Vec<String> {
    let mut messages = Vec::new();
    if completion.refined > 0 {
        messages.push(format!(
            "{} surface-intersection chart(s) carry a cubic cache refined onto the intersection of their supports",
            completion.refined
        ));
    }
    messages.extend(completion.blends.issues.iter().map(ToString::to_string));
    if completion.blends.dropped.support > 0 {
        messages.push(format!(
            "{} intersection support pcurve(s) on a newly cached blend do not move to the cache parameters and are removed",
            completion.blends.dropped.support
        ));
    }
    if completion.blends.dropped.coedges > 0 {
        messages.push(format!(
            "{} coedge(s) of a face on a newly cached blend give up a pcurve that does not move to the cache parameters by inversion of the edge curve",
            completion.blends.dropped.coedges
        ));
    }
    if completion.fitted > 0 {
        messages.push(format!(
            "{} surface-parameter curve(s) carry a fitted cubic cache within {} mm",
            completion.fitted,
            cadmpeg_parasolid::xt::emitted::fit::FIT_TOLERANCE_MM
        ));
    }
    messages.extend(completion.derived.refusals);
    messages
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::topology::Color;
    use cadmpeg_ir::SourceFidelity;
    use cadmpeg_parasolid::records::node_type::{BODY, FACE};
    use cadmpeg_parasolid::records::PrimaryRecords;
    use cadmpeg_parasolid::test_support::encoded_xmt;
    use cadmpeg_parasolid::test_support::transmit::counted_node;

    use super::{decode_one_body, BodySource, DecodeSink};
    use crate::items::{apply_to_ir, BodyItem, WorkspaceItems};
    use crate::material::MaterialColor;

    fn attributed_cube_stream() -> Vec<u8> {
        let mut bytes = crate::test_support::cube_stream();
        let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
        let body_xmt = records.nodes().find(|n| n.kind() == BODY).unwrap().index();
        let face_xmt = records.nodes().find(|n| n.kind() == FACE).unwrap().index();
        let max_xmt = records.nodes().map(|n| n.index()).max().unwrap();
        let end = [0_u8, 1, 0, 1];
        assert!(bytes.ends_with(&end));
        bytes.truncate(bytes.len() - end.len());

        let id_col = max_xmt + 1;
        let def_col = max_xmt + 2;
        let id_name = max_xmt + 3;
        let def_name = max_xmt + 4;
        let attr_col = max_xmt + 5;
        let val_col = max_xmt + 6;
        let attr_name = max_xmt + 7;
        let val_name = max_xmt + 8;
        let attr_face_name = max_xmt + 9;
        let val_face_name = max_xmt + 10;

        let col_name = b"SDL/TYSA_COLOUR";
        bytes.extend(counted_node(
            79,
            u32::try_from(col_name.len()).unwrap(),
            id_col,
            col_name,
        ));
        let mut col_def = encoded_xmt(1);
        col_def.extend(encoded_xmt(id_col));
        col_def.extend(8001_u32.to_be_bytes());
        col_def.extend([0; 8]);
        col_def.extend(encoded_xmt(1));
        col_def.extend([1; 14]);
        col_def.push(2); // real field
        bytes.extend(counted_node(80, 1, def_col, &col_def));

        let nm_key = b"SDL/TYSA_NAME";
        bytes.extend(counted_node(
            79,
            u32::try_from(nm_key.len()).unwrap(),
            id_name,
            nm_key,
        ));
        let mut nm_def = encoded_xmt(1);
        nm_def.extend(encoded_xmt(id_name));
        nm_def.extend(8002_u32.to_be_bytes());
        nm_def.extend([0; 8]);
        nm_def.extend(encoded_xmt(1));
        nm_def.extend([1; 14]);
        nm_def.push(3); // char field
        bytes.extend(counted_node(80, 1, def_name, &nm_def));

        let mut col_attr = 1_u32.to_be_bytes().to_vec();
        for ptr in [def_col, face_xmt, 1, 1, 1, 1, val_col] {
            col_attr.extend(encoded_xmt(ptr));
        }
        bytes.extend(counted_node(81, 1, attr_col, &col_attr));
        let mut rgb = Vec::new();
        for c in [0.25_f64, 0.5, 0.75] {
            rgb.extend(c.to_be_bytes());
        }
        bytes.extend(counted_node(83, 3, val_col, &rgb));

        let mut nm_attr = 2_u32.to_be_bytes().to_vec();
        for ptr in [def_name, body_xmt, 1, 1, 1, 1, val_name] {
            nm_attr.extend(encoded_xmt(ptr));
        }
        bytes.extend(counted_node(81, 1, attr_name, &nm_attr));
        let body_label = b"KernelBlock";
        bytes.extend(counted_node(
            84,
            u32::try_from(body_label.len()).unwrap(),
            val_name,
            body_label,
        ));

        let mut face_nm_attr = 3_u32.to_be_bytes().to_vec();
        for ptr in [def_name, face_xmt, 1, 1, 1, 1, val_face_name] {
            face_nm_attr.extend(encoded_xmt(ptr));
        }
        bytes.extend(counted_node(81, 1, attr_face_name, &face_nm_attr));
        let face_placeholder = b"NONE";
        bytes.extend(counted_node(
            84,
            u32::try_from(face_placeholder.len()).unwrap(),
            val_face_name,
            face_placeholder,
        ));

        bytes.extend(end);
        bytes
    }

    #[test]
    fn attaches_parasolid_face_color_and_body_name_with_shapr3d_precedence() {
        let stream = attributed_cube_stream();
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&stream, &arena, &DecodePolicy::default()).unwrap();
        let source = BodySource {
            label: "shape[0]".to_owned(),
            scope: "s0".to_owned(),
            bytes: stream.clone().into(),
            visible: None,
            transform: None,
            partition_id: None,
            instance_tag: None,
            shape_id: Some("0".to_owned()),
            import_body_id: None,
        };
        let mut ir = CadIr::empty();
        let mut fidelity = SourceFidelity::for_root(root);
        let mut sink = DecodeSink {
            unknowns: Vec::new(),
            given_up: Vec::new(),
            body_sources: Vec::new(),
            partition_topologies: std::collections::BTreeMap::new(),
            imported_topologies: std::collections::BTreeMap::new(),
            collect_history_topology: false,
            losses: Vec::new(),
        };
        decode_one_body(&ctx, &source, &mut ir, &mut fidelity, &mut sink).unwrap();
        assert_eq!(ir.geometry.bodies.len(), 1);
        assert_eq!(ir.geometry.bodies[0].name.as_deref(), Some("KernelBlock"));
        assert!(ir
            .geometry
            .faces
            .iter()
            .any(|f| f.color == Color::new(0.25, 0.5, 0.75, 1.0)));
        assert!(ir
            .model
            .attributes
            .iter()
            .any(|a| a.name.starts_with("SDL/TYSA_COLOUR")));
        assert!(ir
            .model
            .attributes
            .iter()
            .any(|a| a.name.starts_with("SDL/TYSA_NAME")));
        assert!(ir.geometry.faces.iter().all(|f| f.name.is_none()));
        assert!(ir.model.attributes.iter().any(|a| {
            a.name.starts_with("SDL/TYSA_NAME")
                && a.values.first().and_then(Option::as_ref).is_some_and(|v| {
                    matches!(v, cadmpeg_ir::attributes::AttributeValue::String(s) if s == "NONE")
                })
        }));

        // Explicit Shapr3D name overrides Parasolid SDL/TYSA_NAME; DefaultGrey leaves colors intact.
        let mut ws = WorkspaceItems::default();
        ws.body_items_by_shape.insert(
            "0".to_owned(),
            BodyItem {
                name: Some("ShaprBlock".to_owned()),
                color: Some(MaterialColor::DefaultGrey),
                ..BodyItem::default()
            },
        );
        let mut losses = Vec::new();
        apply_to_ir(&ws, &sink.body_sources, &mut ir, &mut losses).unwrap();
        assert_eq!(ir.geometry.bodies[0].name.as_deref(), Some("ShaprBlock"));
        assert!(ir
            .geometry
            .faces
            .iter()
            .any(|f| f.color == Color::new(0.25, 0.5, 0.75, 1.0)));
        ctx.finish_session().unwrap();
    }
}
