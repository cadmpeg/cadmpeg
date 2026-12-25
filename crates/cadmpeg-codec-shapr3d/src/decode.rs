// SPDX-License-Identifier: Apache-2.0
//! `Shapr3D` workspace document decode.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{ArenaClass, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::SourceMeta;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::{CadIr, SourceFidelity};

use crate::container::{self, insert_attribute, WORKSPACE_MEMBER};
use crate::dialect;
use crate::items;
use crate::loss::Shapr3dLossCode;
use crate::sqlite::{BodyStorageKind, SqliteDb, WorkspaceSummary};

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let opened = container::open(ctx, root)?;
    let mut losses = opened.losses;
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    let mut declared: Vec<(NonBlankString, String)> = vec![(
        cadmpeg_core::nonblank_const!("sqlite_page_size"),
        opened.sqlite_header.page_size.to_string(),
    )];

    if let Some(meta) = &opened.metadata {
        if let Some(remote_id) = &meta.remote_id {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("shapr3d.remote_id"),
                remote_id.clone(),
            );
        }
        if let Some(revision_id) = meta.revision_id {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("shapr3d.revision_id"),
                revision_id.to_string(),
            );
            declared.push((
                cadmpeg_core::nonblank_const!("revision_id"),
                revision_id.to_string(),
            ));
        }
        if let Some(seq) = meta.change_seq_no {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("shapr3d.change_seq_no"),
                seq.to_string(),
            );
        }
        if let Some(count) = meta.local_change_count {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("shapr3d.local_change_count"),
                count.to_string(),
            );
        }
    }

    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    let mut ir = CadIr::empty();

    if !ctx.container_only() {
        if let Some((summary, ws_items)) =
            open_and_read_workspace(ctx, &opened.snapshot, &mut losses)?
        {
            record_workspace_metadata(&summary, &mut attributes, &mut declared);
            if summary.scan_capped || ws_items.scan_capped {
                losses.push(Shapr3dLossCode::WorkspaceScanCapped.note(
                    "SQLite catalog or table scan reached its work bound; metadata may be incomplete",
                ));
            }
            if summary.body_storage != BodyStorageKind::None {
                losses.push(Shapr3dLossCode::BodiesPending.note(format!(
                    "Shapr3D Parasolid body decoding ({}) is pending",
                    summary.body_storage.as_str()
                )));
            }
            if summary.has_history_tables {
                if ctx.depth().scope().holds(ArenaClass::Design) {
                    losses.push(
                        Shapr3dLossCode::HistoryPending
                            .note("Shapr3D parametric history decoding is pending"),
                    );
                } else {
                    body.source_holds(ArenaClass::Design);
                }
            }
            if summary.has_sketch_tables {
                if ctx.depth().scope().holds(ArenaClass::Design) {
                    losses.push(
                        Shapr3dLossCode::SketchesPending
                            .note("Shapr3D sketch and constraint decoding is pending"),
                    );
                } else {
                    body.source_holds(ArenaClass::Design);
                }
            }
            items::apply_to_ir(&ws_items, &[], &mut ir, &mut losses)?;
        }
    }

    ir.source = Some(SourceMeta::classified(
        dialect::layers(declared),
        attributes,
    ));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity: SourceFidelity::for_root(root),
    })
}

fn open_and_read_workspace(
    ctx: &DecodeContext<'_>,
    snapshot: &cadmpeg_container::ArchiveSnapshot<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Option<(WorkspaceSummary, items::WorkspaceItems)>, CodecError> {
    let Some(entry) = snapshot.entry(WORKSPACE_MEMBER) else {
        return Ok(None);
    };
    if entry.uncompressed_size > ctx.per_expand_allowance() {
        losses.push(Shapr3dLossCode::WorkspaceUnreadable.note(format!(
            "`workspace` declared uncompressed size ({} bytes) exceeds per-expand allowance",
            entry.uncompressed_size
        )));
        return Ok(None);
    }
    let workspace = match snapshot.open(ctx, WORKSPACE_MEMBER) {
        Ok(view) => view,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            losses.push(
                Shapr3dLossCode::WorkspaceUnreadable
                    .note(format!("`workspace` could not be expanded: {error}")),
            );
            return Ok(None);
        }
    };
    let db = match SqliteDb::open(workspace, ctx) {
        Ok(db) => db,
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => return Err(error),
        Err(error) => {
            losses.push(Shapr3dLossCode::WorkspaceUnreadable.note(format!(
                "`workspace` SQLite catalog could not be read: {error}"
            )));
            return Ok(None);
        }
    };
    let summary = match db.summarize() {
        Ok(summary) => summary,
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => return Err(error),
        Err(error) => {
            losses.push(Shapr3dLossCode::WorkspaceUnreadable.note(format!(
                "`workspace` SQLite catalog could not be read: {error}"
            )));
            return Ok(None);
        }
    };
    let ws_items = match items::read_workspace_items(&db, &summary.settings) {
        Ok(ws_items) => ws_items,
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => return Err(error),
        Err(error) => {
            losses.push(Shapr3dLossCode::WorkspaceUnreadable.note(format!(
                "`workspace` item metadata could not be read: {error}"
            )));
            items::WorkspaceItems::default()
        }
    };
    Ok(Some((summary, ws_items)))
}

fn record_workspace_metadata(
    summary: &WorkspaceSummary,
    attributes: &mut BTreeMap<NonBlankString, String>,
    declared: &mut Vec<(NonBlankString, String)>,
) {
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("shapr3d.body_storage"),
        summary.body_storage.as_str().to_owned(),
    );
    declared.push((
        cadmpeg_core::nonblank_const!("body_storage"),
        summary.body_storage.as_str().to_owned(),
    ));
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("shapr3d.table_count"),
        summary.tables.len().to_string(),
    );

    let setting_mappings: [(&str, NonBlankString, Option<NonBlankString>); 7] = [
        (
            "SchemaVersion",
            cadmpeg_core::nonblank_const!("shapr3d.schema_version"),
            Some(cadmpeg_core::nonblank_const!("schema_version")),
        ),
        (
            "WorkspaceSchemaVersion",
            cadmpeg_core::nonblank_const!("shapr3d.workspace_schema_version"),
            Some(cadmpeg_core::nonblank_const!("workspace_schema_version")),
        ),
        (
            "HistoryVersion",
            cadmpeg_core::nonblank_const!("shapr3d.history_version"),
            None,
        ),
        (
            "Create_ParasolidVersion",
            cadmpeg_core::nonblank_const!("shapr3d.create_parasolid_version"),
            None,
        ),
        (
            "Latest_ParasolidVersion",
            cadmpeg_core::nonblank_const!("shapr3d.latest_parasolid_version"),
            None,
        ),
        (
            "Create_DCMVersion",
            cadmpeg_core::nonblank_const!("shapr3d.create_dcm_version"),
            None,
        ),
        (
            "Latest_DCMVersion",
            cadmpeg_core::nonblank_const!("shapr3d.latest_dcm_version"),
            None,
        ),
    ];

    for (setting_key, attr_key, declared_key) in setting_mappings {
        if let Some(value) = summary.settings.get(setting_key) {
            insert_attribute(attributes, attr_key, value.clone());
            if let Some(declared_key) = declared_key {
                declared.push((declared_key, value.clone()));
            }
        }
    }
}
