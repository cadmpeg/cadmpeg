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
use std::io::Cursor;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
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
use cadmpeg_parasolid::deltas::pmark_state::PmarkState;
use cadmpeg_parasolid::deltas::replay::MainLine;
use cadmpeg_parasolid::records::deltas::{DeltasEnd, EventContent, Metadata};
use cadmpeg_parasolid::records::node_type::{ATTRIB_DEF, ATT_DEF_ID};
use cadmpeg_parasolid::records::{DeltasRecords, PrimaryRecords};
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
use cadmpeg_parasolid::xt::{XtKind, XtOrigin, XtStream};
use cadmpeg_parasolid::Carrier;
use rmp::decode;
use rmp::Marker;

use crate::dialect;
use crate::items::BodySourceRef;
use crate::loss::Shapr3dLossCode;
use crate::sqlite::{ScanOutcome, SqliteDb};

const METRES_TO_MM: f64 = 1000.0;
const STABLE_PHASE: i64 = 2;
const TRANSFORM_TOL: f64 = 1e-9;

#[derive(Debug, Default)]
pub(crate) struct BodyDecodeOutcome {
    pub(crate) transferred: bool,
    pub(crate) scan_capped: bool,
    pub(crate) body_sources: Vec<BodySourceRef>,
}

struct BodySource {
    label: String,
    scope: String,
    bytes: Vec<u8>,
    visible: Option<bool>,
    transform: Option<Transform>,
    partition_id: Option<i64>,
    shape_id: Option<String>,
    import_body_id: Option<i64>,
}

struct DecodeSink {
    unknowns: Vec<UnknownRecord>,
    given_up: Vec<GivenUpPart>,
    body_sources: Vec<BodySourceRef>,
    losses: Vec<LossNote>,
}

pub(crate) fn decode_bodies(
    ctx: &DecodeContext<'_>,
    db: &SqliteDb<'_>,
    ir: &mut CadIr,
    source_fidelity: &mut SourceFidelity,
    losses: &mut Vec<LossNote>,
) -> Result<BodyDecodeOutcome, CodecError> {
    let mut scan_capped = false;
    let sources = collect_body_sources(ctx, db, losses, &mut scan_capped)?;

    let mut sink = DecodeSink {
        unknowns: Vec::new(),
        given_up: Vec::new(),
        body_sources: Vec::new(),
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
    })
}

fn collect_body_sources(
    ctx: &DecodeContext<'_>,
    db: &SqliteDb<'_>,
    losses: &mut Vec<LossNote>,
    scan_capped: &mut bool,
) -> Result<Vec<BodySource>, CodecError> {
    if db.table_has_rows("BodyRevisionBlocks")? {
        return collect_chunked_revisions(ctx, db, losses, scan_capped);
    }
    if db.table_has_rows("BodyRevisionPartitions")? {
        return collect_single_partitions(ctx, db, losses, scan_capped);
    }
    if db.table_has_rows("Shapes")? {
        return collect_shapes(db, losses, scan_capped);
    }
    if db.table_has_rows("HistoryImportedBodies")? {
        return collect_imported_bodies(db, losses, scan_capped);
    }
    Ok(Vec::new())
}

fn collect_chunked_revisions(
    ctx: &DecodeContext<'_>,
    db: &SqliteDb<'_>,
    losses: &mut Vec<LossNote>,
    scan_capped: &mut bool,
) -> Result<Vec<BodySource>, CodecError> {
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

    if has_phase_col && stable_chunks.is_empty() && !uncommitted_pids.is_empty() {
        losses.push(Shapr3dLossCode::BodyRevisionUncommitted.note(format!(
            "{} partition(s) exist only in uncommitted revision phases (< {STABLE_PHASE})",
            uncommitted_pids.len()
        )));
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
        sources.push(BodySource {
            label: format!("partition {pid}"),
            scope: signed_scope('p', pid),
            bytes,
            visible: None,
            transform: None,
            partition_id: Some(pid),
            shape_id: None,
            import_body_id: None,
        });
    }
    Ok(sources)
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

fn collect_single_partitions(
    _ctx: &DecodeContext<'_>,
    db: &SqliteDb<'_>,
    losses: &mut Vec<LossNote>,
    scan_capped: &mut bool,
) -> Result<Vec<BodySource>, CodecError> {
    struct PartitionRow {
        phase: Option<i64>,
        block: Vec<u8>,
        deltas: Option<Vec<u8>>,
    }

    let mut rows: BTreeMap<i64, PartitionRow> = BTreeMap::new();
    let mut has_is_deleted = false;
    let outcome = db.scan_table("BodyRevisionPartitions", |row| {
        if row.has_column("IsDeleted") {
            has_is_deleted = true;
            if row.get_bool("IsDeleted").unwrap_or(false) {
                return Ok(());
            }
        }
        let Some(pid) = row.get_i64("PartitionID") else {
            return Ok(());
        };
        let phase = row
            .has_column("Phase")
            .then(|| row.get_i64("Phase").unwrap_or(0));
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
        let replace = match (rows.get(&pid), phase) {
            (None, _) => true,
            (Some(existing), Some(new_phase)) => existing.phase.is_none_or(|old| new_phase > old),
            (Some(_), None) => false,
        };
        if replace {
            rows.insert(
                pid,
                PartitionRow {
                    phase,
                    block: block.to_vec(),
                    deltas,
                },
            );
        }
        Ok(())
    })?;
    *scan_capped |= outcome == ScanOutcome::Capped;

    let removed = if has_is_deleted {
        BTreeSet::new()
    } else {
        removed_partitions_from_calls(db)?
    };
    let mut sources = Vec::new();
    for (pid, entry) in rows {
        if removed.contains(&pid) {
            continue;
        }
        if let Some(delta_bytes) = entry.deltas {
            if let Some(reason) = delta_state_assumption(&delta_bytes)? {
                losses.push(
                    Shapr3dLossCode::BodyDeltaUnverified.note(format!("partition {pid}: {reason}")),
                );
            }
        }
        sources.push(BodySource {
            label: format!("partition {pid}"),
            scope: signed_scope('p', pid),
            bytes: entry.block,
            visible: None,
            transform: None,
            partition_id: Some(pid),
            shape_id: None,
            import_body_id: None,
        });
    }
    Ok(sources)
}

fn collect_shapes(
    db: &SqliteDb<'_>,
    losses: &mut Vec<LossNote>,
    scan_capped: &mut bool,
) -> Result<Vec<BodySource>, CodecError> {
    let mut sources = Vec::new();
    let mut index = 0usize;
    let outcome = db.scan_table("Shapes", |row| {
        let key = shape_key(&row, index);
        index += 1;
        let Some(bytes) = row.get_bytes("ShapeData") else {
            losses.push(
                Shapr3dLossCode::BodyUnreadable
                    .note(format!("shape {key} has a null ShapeData payload")),
            );
            return Ok(());
        };
        if bytes.is_empty() {
            return Ok(());
        }
        let visible = row
            .has_column("Hidden")
            .then(|| row.get_bool("Hidden"))
            .flatten()
            .map(|hidden| !hidden);
        sources.push(BodySource {
            label: format!("shape {key}"),
            scope: format!("s{key}"),
            bytes: bytes.to_vec(),
            visible,
            transform: None,
            partition_id: None,
            shape_id: Some(key),
            import_body_id: None,
        });
        Ok(())
    })?;
    *scan_capped |= outcome == ScanOutcome::Capped;
    Ok(sources)
}

fn collect_imported_bodies(
    db: &SqliteDb<'_>,
    losses: &mut Vec<LossNote>,
    scan_capped: &mut bool,
) -> Result<Vec<BodySource>, CodecError> {
    let mut prototypes: BTreeMap<i64, Vec<u8>> = BTreeMap::new();
    if db.table_has_rows("HistoryImportedPrototypes")? {
        let outcome = db.scan_table("HistoryImportedPrototypes", |row| {
            let Some(proto_id) = row.get_i64("ImportedPrototypeID") else {
                return Ok(());
            };
            if let Some(bytes) = row.get_bytes("BodyData") {
                if !bytes.is_empty() {
                    prototypes.insert(proto_id, bytes.to_vec());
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
        let bytes = if row.has_column("ImportedPrototypeID") {
            let Some(proto_id) = row.get_i64("ImportedPrototypeID") else {
                losses.push(
                    Shapr3dLossCode::BodyUnreadable
                        .note(format!("import {import_id} is missing ImportedPrototypeID")),
                );
                return Ok(());
            };
            let Some(data) = prototypes.get(&proto_id) else {
                losses.push(Shapr3dLossCode::BodyUnreadable.note(format!(
                    "import {import_id} references missing prototype {proto_id}"
                )));
                return Ok(());
            };
            data.clone()
        } else if let Some(data) = row.get_bytes("BodyData") {
            if data.is_empty() {
                return Ok(());
            }
            data.to_vec()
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
    let mut cursor = Cursor::new(bytes);
    let len = decode::read_array_len(&mut cursor)
        .map_err(|err| format!("transform is not a MessagePack array: {err}"))?;
    if len != 16 {
        return Err(format!("transform array has {len} elements; expected 16"));
    }
    let mut m = [0.0_f64; 16];
    for slot in &mut m {
        *slot = read_msgpack_f64(&mut cursor)?;
        if !slot.is_finite() {
            return Err("transform contains a non-finite entry".to_owned());
        }
    }
    if usize::try_from(cursor.position()).ok() != Some(bytes.len()) {
        return Err("transform contains trailing MessagePack bytes".to_owned());
    }
    // Shapr3D stores column-major 4x4 matrices in metres.
    if m[3].abs() > TRANSFORM_TOL
        || m[7].abs() > TRANSFORM_TOL
        || m[11].abs() > TRANSFORM_TOL
        || (m[15] - 1.0).abs() > TRANSFORM_TOL
    {
        return Err("transform bottom row is not affine [0, 0, 0, 1]".to_owned());
    }
    let rows = [
        [m[0], m[4], m[8], m[12] * METRES_TO_MM],
        [m[1], m[5], m[9], m[13] * METRES_TO_MM],
        [m[2], m[6], m[10], m[14] * METRES_TO_MM],
    ];
    let transform = Transform::affine(rows)
        .ok_or_else(|| "transform produced non-finite mm entries".to_owned())?;
    if transform.agrees_with(Transform::identity(), TRANSFORM_TOL, TRANSFORM_TOL) {
        Ok(None)
    } else {
        Ok(Some(transform))
    }
}

fn read_msgpack_f64(cursor: &mut Cursor<&[u8]>) -> Result<f64, String> {
    let marker = decode::read_marker(cursor)
        .map_err(|err| format!("transform element marker failed: {err:?}"))?;
    let pos = usize::try_from(cursor.position()).map_err(|_| "cursor overflow".to_owned())?;
    let buf = *cursor.get_ref();
    let tail = buf
        .get(pos..)
        .ok_or_else(|| "cursor past end of transform buffer".to_owned())?;
    let mut view = View::over_retained(tail);
    let value = match marker {
        Marker::F64 => view.f64_be().ok_or_else(|| "truncated f64".to_owned())?,
        Marker::F32 => f64::from(view.f32_be().ok_or_else(|| "truncated f32".to_owned())?),
        Marker::FixPos(v) => f64::from(v),
        Marker::FixNeg(v) => f64::from(v),
        Marker::U8 => f64::from(view.u8().ok_or_else(|| "truncated u8".to_owned())?),
        Marker::U16 => f64::from(view.u16_be().ok_or_else(|| "truncated u16".to_owned())?),
        Marker::U32 => f64::from(view.u32_be().ok_or_else(|| "truncated u32".to_owned())?),
        Marker::I8 => {
            let b = view.u8().ok_or_else(|| "truncated i8".to_owned())?;
            let signed = if b < 128 {
                i16::from(b)
            } else {
                i16::from(b) - 256
            };
            f64::from(signed)
        }
        Marker::I16 => f64::from(view.i16_be().ok_or_else(|| "truncated i16".to_owned())?),
        Marker::I32 => {
            let raw = view.u32_be().ok_or_else(|| "truncated i32".to_owned())?;
            if let Ok(pos) = i32::try_from(raw) {
                f64::from(pos)
            } else {
                f64::from(raw) - 4_294_967_296.0
            }
        }
        other => return Err(format!("unsupported transform element marker {other:?}")),
    };
    let consumed = view.position();
    cursor.set_position(u64_from_index(
        pos.checked_add(consumed)
            .ok_or_else(|| "transform offset overflow".to_owned())?,
    ));
    Ok(value)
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
    let Some(&current) = line.marks().first() else {
        return Err("delta stream has no current mark".to_owned());
    };
    let xmt = current.xmt();
    if current.delta_is_forward() {
        return Err(format!("current mark {xmt} carries a forward delta"));
    }
    if let Some(following) = current.first_following() {
        return Err(format!(
            "current mark {xmt} has a following mark ({following})"
        ));
    }
    if let Some(sibling) = current.next_sibling().or(current.prev_sibling()) {
        return Err(format!("current mark {xmt} has a sibling mark ({sibling})"));
    }
    let stored = records
        .events()
        .iter()
        .filter_map(|event| match event.content() {
            EventContent::Metadata(Metadata::Pmark(mark)) => Some(*mark),
            _ => None,
        });
    check_pmark_tree(
        &std::iter::once(current)
            .chain(stored)
            .map(|mark| (mark.xmt(), mark))
            .collect(),
    )
}

fn check_pmark_tree(marks: &BTreeMap<u32, PmarkState>) -> Result<(), String> {
    let mut root: Option<u32> = None;
    for (&xmt, &mark) in marks {
        if mark.preceding().is_none() {
            if root.replace(xmt).is_some() {
                return Err("delta stream has more than one initial mark".to_owned());
            }
            if mark.prev_sibling().is_some() || mark.next_sibling().is_some() {
                return Err(format!("initial mark {xmt} carries a sibling link"));
            }
        }
    }
    let Some(root) = root else {
        return Err("delta stream has 0 initial marks".to_owned());
    };
    let mut visited = BTreeSet::new();
    let mut stack = vec![(root, None, None)];
    while let Some((xmt, expected_parent, expected_prev)) = stack.pop() {
        if !visited.insert(xmt) {
            return Err(format!("delta stream has a cyclic link at mark {xmt}"));
        }
        let Some(mark) = marks.get(&xmt) else {
            return Err(format!("delta stream names absent mark {xmt}"));
        };
        if mark.preceding() != expected_parent {
            return Err(format!("mark {xmt} has an inconsistent preceding link"));
        }
        if mark.prev_sibling() != expected_prev {
            return Err(format!(
                "mark {xmt} has an inconsistent previous sibling link"
            ));
        }
        if let Some(next) = mark.next_sibling() {
            stack.push((next, expected_parent, Some(xmt)));
        }
        if let Some(child) = mark.first_following() {
            stack.push((child, Some(xmt), None));
        }
    }
    if visited.len() != marks.len() {
        return Err("delta stream contains unreachable or inconsistently linked marks".to_owned());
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
        if let Ok(scope) = XtIdScope::new("shapr3d", &self.scope) {
            for node in parsed.stream(0).graph.nodes() {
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
        Ok(())
    }

    fn apply_body_selection(&mut self, _ir: &mut CadIr) -> Result<(), CodecError> {
        Ok(())
    }

    fn attach_native(
        &mut self,
        _ctx: &DecodeContext<'_>,
        _ir: &mut CadIr,
        _annotations: &mut AnnotationBuilder,
        _unknowns: &mut Vec<UnknownRecord>,
    ) -> Result<(), CodecError> {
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
    let losses = &mut sink.losses;
    let label = &source.label;
    let payload = if source.bytes.starts_with(b"PS") {
        source.bytes.as_slice()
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
    let mut host = BodyHost {
        name: name.clone(),
        scope: source.scope.clone(),
        admitted_entities: 0,
        retained: false,
        face_node_ids: BTreeMap::new(),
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
            shape_id: source.shape_id.clone(),
            import_body_id: source.import_body_id,
            faces,
        });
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

type CallEntry = (i64, Vec<(i64, i64)>);

fn removed_partitions_from_calls(db: &SqliteDb<'_>) -> Result<BTreeSet<i64>, CodecError> {
    let (call_table, data_col, is_effects) = if db.table_has_rows("PersistedCalls")? {
        ("PersistedCalls", "CallData", false)
    } else if db.table_has_rows("ModelerEffects")? {
        ("ModelerEffects", "Effects", true)
    } else {
        return Ok(BTreeSet::new());
    };

    let order = read_history_root_children(db)?;
    if order.is_empty() {
        return Ok(BTreeSet::new());
    }

    let mut calls: BTreeMap<i64, Vec<CallEntry>> = BTreeMap::new();
    db.scan_table(call_table, |row| {
        let Some(key_bytes) = row.get_bytes("CallKey") else {
            return Ok(());
        };
        let Some(data_bytes) = row.get_bytes(data_col) else {
            return Ok(());
        };
        let Some((node_id, sub_index)) = decode_call_key(key_bytes) else {
            return Ok(());
        };
        let outputs = decode_call_outputs(data_bytes, is_effects);
        if !outputs.is_empty() {
            calls.entry(node_id).or_default().push((sub_index, outputs));
        }
        Ok(())
    })?;

    let mut removed = BTreeSet::new();
    for node_id in order {
        let Some(entries) = calls.get_mut(&node_id) else {
            continue;
        };
        entries.sort_by_key(|(sub, _)| *sub);
        for (_, outputs) in entries {
            for &(pid, mark) in outputs.iter() {
                if mark == -1 {
                    removed.insert(pid);
                } else {
                    removed.remove(&pid);
                }
            }
        }
    }
    Ok(removed)
}

fn read_history_root_children(db: &SqliteDb<'_>) -> Result<Vec<i64>, CodecError> {
    let mut order = Vec::new();
    if !db.table_has_rows("HistoryTreeNodes")? {
        return Ok(order);
    }
    db.scan_table("HistoryTreeNodes", |row| {
        if !order.is_empty() {
            return Ok(());
        }
        if row.get_i64("HistoryTreeNodeType") != Some(0) {
            return Ok(());
        }
        let Some(bytes) = row.get_bytes("Properties") else {
            return Ok(());
        };
        if let Ok(text) = std::str::from_utf8(bytes) {
            if text.trim_start().starts_with('{') {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(text) {
                    if let Some(arr) = val.get("children").and_then(serde_json::Value::as_array) {
                        order.extend(arr.iter().filter_map(serde_json::Value::as_i64));
                        return Ok(());
                    }
                }
            }
        }
        if let Some(MpValue::Array(items)) = decode_msgpack_value(bytes) {
            if let Some(MpValue::Array(children)) = items.first() {
                order.extend(children.iter().filter_map(MpValue::as_i64));
            } else if let Some(MpValue::Array(children)) = items.get(1) {
                order.extend(children.iter().filter_map(MpValue::as_i64));
            } else {
                order.extend(items.iter().filter_map(MpValue::as_i64));
            }
        }
        Ok(())
    })?;
    Ok(order)
}

fn decode_call_key(bytes: &[u8]) -> Option<(i64, i64)> {
    let MpValue::Array(items) = decode_msgpack_value(bytes)? else {
        return None;
    };
    let node_id = items.first()?.as_i64()?;
    let sub = match items.get(1) {
        Some(MpValue::Array(sub_arr)) => sub_arr.first().and_then(MpValue::as_i64).unwrap_or(0),
        Some(v) => v.as_i64().unwrap_or(0),
        None => 0,
    };
    Some((node_id, sub))
}

fn decode_call_outputs(bytes: &[u8], is_effects: bool) -> Vec<(i64, i64)> {
    let Some(MpValue::Array(items)) = decode_msgpack_value(bytes) else {
        return Vec::new();
    };
    let outs = if is_effects {
        match items.first() {
            Some(MpValue::Array(list)) => list.as_slice(),
            _ => return Vec::new(),
        }
    } else if items.len() == 3 {
        let Some(MpValue::Array(slot)) = items.get(2) else {
            return Vec::new();
        };
        if !matches!(slot.first(), Some(MpValue::Bool(true))) {
            return Vec::new();
        }
        let Some(MpValue::Array(inner)) = slot.get(1) else {
            return Vec::new();
        };
        match inner.first() {
            Some(MpValue::Array(list)) => list.as_slice(),
            _ => return Vec::new(),
        }
    } else {
        return Vec::new();
    };

    let mut pairs = Vec::new();
    for entry in outs {
        if let MpValue::Array(pair) = entry {
            if let (Some(pid), Some(mark)) = (
                pair.first().and_then(MpValue::as_i64),
                pair.get(1).and_then(MpValue::as_i64),
            ) {
                pairs.push((pid, mark));
            }
        }
    }
    pairs
}

enum MpValue {
    Bool(bool),
    Int(i64),
    Array(Vec<MpValue>),
    Other,
}

impl MpValue {
    fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(v) => Some(*v),
            _ => None,
        }
    }
}

// resource-cap: MAX_MSGPACK_DEPTH = 1
const MAX_MSGPACK_DEPTH: usize = 64;

fn decode_msgpack_value(bytes: &[u8]) -> Option<MpValue> {
    let mut cursor = Cursor::new(bytes);
    read_mp_item(&mut cursor, 0)
}

fn advance_mp<'a>(cur: &mut Cursor<&'a [u8]>, n: usize) -> Option<&'a [u8]> {
    let pos = usize::try_from(cur.position()).ok()?;
    let end = pos.checked_add(n)?;
    let slice = cur.get_ref().get(pos..end)?;
    cur.set_position(u64_from_index(end));
    Some(slice)
}

fn read_mp_item(cursor: &mut Cursor<&[u8]>, depth: usize) -> Option<MpValue> {
    if depth >= MAX_MSGPACK_DEPTH {
        return None;
    }
    let marker = decode::read_marker(cursor).ok()?;
    match marker {
        Marker::Null => Some(MpValue::Other),
        Marker::True => Some(MpValue::Bool(true)),
        Marker::False => Some(MpValue::Bool(false)),
        Marker::FixPos(v) => Some(MpValue::Int(i64::from(v))),
        Marker::FixNeg(v) => Some(MpValue::Int(i64::from(v))),
        Marker::U8 => {
            let b = advance_mp(cursor, 1)?[0];
            Some(MpValue::Int(i64::from(b)))
        }
        Marker::U16 => {
            let mut v = View::over_retained(advance_mp(cursor, 2)?);
            Some(MpValue::Int(i64::from(v.u16_be()?)))
        }
        Marker::U32 => {
            let mut v = View::over_retained(advance_mp(cursor, 4)?);
            Some(MpValue::Int(i64::from(v.u32_be()?)))
        }
        Marker::U64 => {
            let mut v = View::over_retained(advance_mp(cursor, 8)?);
            let hi = u64::from(v.u32_be()?);
            let lo = u64::from(v.u32_be()?);
            i64::try_from((hi << 32) | lo).ok().map(MpValue::Int)
        }
        Marker::I8 => {
            let b = advance_mp(cursor, 1)?[0];
            let s = if b < 128 {
                i64::from(b)
            } else {
                i64::from(b) - 256
            };
            Some(MpValue::Int(s))
        }
        Marker::I16 => {
            let mut v = View::over_retained(advance_mp(cursor, 2)?);
            Some(MpValue::Int(i64::from(v.i16_be()?)))
        }
        Marker::I32 => {
            let mut v = View::over_retained(advance_mp(cursor, 4)?);
            let raw = v.u32_be()?;
            let s = if let Ok(p) = i32::try_from(raw) {
                i64::from(p)
            } else {
                i64::from(raw) - 4_294_967_296
            };
            Some(MpValue::Int(s))
        }
        Marker::I64 => {
            let mut v = View::over_retained(advance_mp(cursor, 8)?);
            let hi = i64::from(v.i16_be()?);
            let b0 = u64::from(v.u16_be()?);
            let b1 = u64::from(v.u32_be()?);
            let lo = i64::try_from((b0 << 32) | b1).ok()?;
            Some(MpValue::Int((hi << 48) | lo))
        }
        Marker::F32 => {
            advance_mp(cursor, 4)?;
            Some(MpValue::Other)
        }
        Marker::F64 => {
            advance_mp(cursor, 8)?;
            Some(MpValue::Other)
        }
        Marker::FixStr(n) => {
            advance_mp(cursor, usize::from(n))?;
            Some(MpValue::Other)
        }
        Marker::Str8 => {
            let n = usize::from(advance_mp(cursor, 1)?[0]);
            advance_mp(cursor, n)?;
            Some(MpValue::Other)
        }
        Marker::Str16 => {
            let mut v = View::over_retained(advance_mp(cursor, 2)?);
            let n = usize::from(v.u16_be()?);
            advance_mp(cursor, n)?;
            Some(MpValue::Other)
        }
        Marker::Str32 => {
            let mut v = View::over_retained(advance_mp(cursor, 4)?);
            let n = usize::try_from(v.u32_be()?).ok()?;
            advance_mp(cursor, n)?;
            Some(MpValue::Other)
        }
        Marker::Bin8 => {
            let n = usize::from(advance_mp(cursor, 1)?[0]);
            advance_mp(cursor, n)?;
            Some(MpValue::Other)
        }
        Marker::Bin16 => {
            let mut v = View::over_retained(advance_mp(cursor, 2)?);
            let n = usize::from(v.u16_be()?);
            advance_mp(cursor, n)?;
            Some(MpValue::Other)
        }
        Marker::Bin32 => {
            let mut v = View::over_retained(advance_mp(cursor, 4)?);
            let n = usize::try_from(v.u32_be()?).ok()?;
            advance_mp(cursor, n)?;
            Some(MpValue::Other)
        }
        Marker::FixArray(n) => read_mp_array(cursor, usize::from(n), depth + 1),
        Marker::Array16 => {
            let mut v = View::over_retained(advance_mp(cursor, 2)?);
            let n = usize::from(v.u16_be()?);
            read_mp_array(cursor, n, depth + 1)
        }
        Marker::Array32 => {
            let mut v = View::over_retained(advance_mp(cursor, 4)?);
            let n = usize::try_from(v.u32_be()?).ok()?;
            read_mp_array(cursor, n, depth + 1)
        }
        Marker::FixMap(n) => skip_mp_map(cursor, usize::from(n), depth + 1),
        Marker::Map16 => {
            let mut v = View::over_retained(advance_mp(cursor, 2)?);
            let n = usize::from(v.u16_be()?);
            skip_mp_map(cursor, n, depth + 1)
        }
        Marker::Map32 => {
            let mut v = View::over_retained(advance_mp(cursor, 4)?);
            let n = usize::try_from(v.u32_be()?).ok()?;
            skip_mp_map(cursor, n, depth + 1)
        }
        Marker::FixExt1 => {
            advance_mp(cursor, 2)?;
            Some(MpValue::Other)
        }
        Marker::FixExt2 => {
            advance_mp(cursor, 3)?;
            Some(MpValue::Other)
        }
        Marker::FixExt4 => {
            advance_mp(cursor, 5)?;
            Some(MpValue::Other)
        }
        Marker::FixExt8 => {
            advance_mp(cursor, 9)?;
            Some(MpValue::Other)
        }
        Marker::FixExt16 => {
            advance_mp(cursor, 17)?;
            Some(MpValue::Other)
        }
        Marker::Ext8 => {
            let n = usize::from(advance_mp(cursor, 1)?[0]);
            advance_mp(cursor, n.checked_add(1)?)?;
            Some(MpValue::Other)
        }
        Marker::Ext16 => {
            let mut v = View::over_retained(advance_mp(cursor, 2)?);
            let n = usize::from(v.u16_be()?);
            advance_mp(cursor, n.checked_add(1)?)?;
            Some(MpValue::Other)
        }
        Marker::Ext32 => {
            let mut v = View::over_retained(advance_mp(cursor, 4)?);
            let n = usize::try_from(v.u32_be()?).ok()?;
            advance_mp(cursor, n.checked_add(1)?)?;
            Some(MpValue::Other)
        }
        Marker::Reserved => None,
    }
}

fn read_mp_array(cursor: &mut Cursor<&[u8]>, count: usize, depth: usize) -> Option<MpValue> {
    if count > cursor.get_ref().len() {
        return None;
    }
    let mut items = Vec::new();
    for _ in 0..count {
        items.push(read_mp_item(cursor, depth)?);
    }
    Some(MpValue::Array(items))
}

fn skip_mp_map(cursor: &mut Cursor<&[u8]>, count: usize, depth: usize) -> Option<MpValue> {
    if count > cursor.get_ref().len() {
        return None;
    }
    for _ in 0..count {
        read_mp_item(cursor, depth)?;
        read_mp_item(cursor, depth)?;
    }
    Some(MpValue::Other)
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
