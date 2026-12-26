// SPDX-License-Identifier: Apache-2.0
//! `Shapr3D` workspace document decode.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{ArenaClass, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::SourceMeta;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::ExternalDocument;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::{CadIr, SourceFidelity};

use crate::bodies;
use crate::container::{self, insert_attribute, OpenedSource, WORKSPACE_MEMBER};
use crate::dialect;
use crate::history;
use crate::items;
use crate::loss::Shapr3dLossCode;
use crate::names::{self, CallTable, HistoryNameTable, ReplayResult};
use crate::sketch;
use crate::sqlite::{SqliteDb, WorkspaceSummary};

pub(crate) fn root_definition_id() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("shapr3d", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    )
}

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

    let mut ir = CadIr::empty();
    let mut source_fidelity = SourceFidelity::for_root(root);
    let mut model_transferred = false;
    let mut holds_design = false;

    if !ctx.container_only() {
        let workspace = match &opened.source {
            OpenedSource::Zip(snapshot) => open_workspace(ctx, snapshot, &mut losses)?,
            OpenedSource::RawSqlite(view) => Some(*view),
        };
        if let Some(workspace) = workspace {
            match SqliteDb::open(workspace, ctx)
                .and_then(|db| db.summarize().map(|summary| (db, summary)))
            {
                Ok((db, summary)) => {
                    record_workspace_metadata(&summary, &mut attributes, &mut declared);
                    let mut scan_capped = summary.scan_capped;
                    let mut shared_names: Option<HistoryNameTable> = None;
                    let mut names_loaded = false;
                    let mut shared_calls: Option<CallTable> = None;
                    let mut calls_loaded = false;
                    let mut shared_replay: Option<ReplayResult> = None;
                    let empty_names = HistoryNameTable::default();
                    let mut body_sources = Vec::new();
                    let mut active_partitions: Option<history::refs::ActivePartitions> = None;
                    if ctx.depth().scope().holds(ArenaClass::Model) {
                        names_loaded = true;
                        shared_names = match HistoryNameTable::load(&db) {
                            Ok(table) => {
                                scan_capped |= table.scan_capped() || table.dedup_capped();
                                Some(table)
                            }
                            Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => {
                                return Err(error);
                            }
                            Err(error) => {
                                losses.push(Shapr3dLossCode::WorkspaceUnreadable.note(format!(
                                    "`workspace` HistoryNames table could not be read: {error}"
                                )));
                                None
                            }
                        };
                        calls_loaded = true;
                        shared_calls = match names::read_calls(&db) {
                            Ok(table) => {
                                scan_capped |= table.scan_capped;
                                Some(table)
                            }
                            Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => {
                                return Err(error);
                            }
                            Err(error) => {
                                losses.push(Shapr3dLossCode::WorkspaceUnreadable.note(format!(
                                    "`workspace` call records could not be read: {error}; deleted partitions could not be filtered"
                                )));
                                None
                            }
                        };
                        shared_replay = shared_calls
                            .as_ref()
                            .map(|calls| {
                                names::replay_instances(
                                    calls,
                                    shared_names.as_ref().unwrap_or(&empty_names),
                                )
                            })
                            .transpose()?;
                        let collect_history_topology = summary.has_history_tables
                            && ctx.depth().scope().holds(ArenaClass::Design);
                        let outcome = bodies::decode_bodies(
                            ctx,
                            &db,
                            shared_replay.as_ref(),
                            collect_history_topology,
                            &mut ir,
                            &mut source_fidelity,
                            &mut losses,
                        )?;
                        model_transferred = outcome.transferred;
                        scan_capped |= outcome.scan_capped;
                        body_sources = outcome.body_sources;
                        if collect_history_topology {
                            active_partitions = Some(history::refs::ActivePartitions {
                                partitions: outcome.partition_topologies,
                                imported_bodies: outcome.imported_bodies,
                                scan_capped: false,
                            });
                        }
                    }
                    if model_transferred {
                        if let Some(root) = ir.state_root_definition(
                            ctx,
                            root_definition_id(),
                            ExternalDocument::default(),
                        )? {
                            let root = root.id.clone();
                            ir.display_unresolved_meshes(&root);
                        }
                    }
                    if ctx.depth().scope().holds(ArenaClass::Model) {
                        if let (Some(names), Some(calls), Some(replay)) = (
                            shared_names.as_ref(),
                            shared_calls.as_ref(),
                            shared_replay.as_ref(),
                        ) {
                            match items::read_workspace_items_with_history(
                                &db,
                                &summary.settings,
                                names,
                                calls,
                                replay,
                            ) {
                                Ok(ws_items) => {
                                    scan_capped |= ws_items.scan_capped;
                                    items::apply_to_ir(
                                        &ws_items,
                                        &body_sources,
                                        &mut ir,
                                        &mut losses,
                                    )?;
                                }
                                Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => {
                                    return Err(error);
                                }
                                Err(error) => {
                                    losses.push(Shapr3dLossCode::WorkspaceUnreadable.note(
                                        format!(
                                            "`workspace` item metadata could not be read: {error}"
                                        ),
                                    ));
                                }
                            }
                        }
                    }
                    let has_construction_tables = db.has_table("ConstructionGeometryPlanes")
                        || db.has_table("ConstructionGeometryLines");
                    if summary.has_sketch_tables || has_construction_tables {
                        if ctx.depth().scope().holds(ArenaClass::Design) {
                            sketch::decode_into(ctx, &db, &mut ir, &mut losses)?;
                        } else {
                            holds_design = true;
                        }
                    }
                    if summary.has_history_tables {
                        if ctx.depth().scope().holds(ArenaClass::Design) {
                            if db.has_table("HistoryTreeNodes") {
                                if !names_loaded {
                                    shared_names = match HistoryNameTable::load(&db) {
                                        Ok(table) => {
                                            scan_capped |=
                                                table.scan_capped() || table.dedup_capped();
                                            Some(table)
                                        }
                                        Err(
                                            error @ (CodecError::ResourceLimit(_)
                                            | CodecError::Io(_)),
                                        ) => return Err(error),
                                        Err(error) => {
                                            losses.push(Shapr3dLossCode::WorkspaceUnreadable.note(
                                                format!(
                                                    "`workspace` HistoryNames table could not be read: {error}"
                                                ),
                                            ));
                                            None
                                        }
                                    };
                                }
                                if !calls_loaded {
                                    shared_calls = match names::read_calls(&db) {
                                        Ok(table) => {
                                            scan_capped |= table.scan_capped;
                                            Some(table)
                                        }
                                        Err(
                                            error @ (CodecError::ResourceLimit(_)
                                            | CodecError::Io(_)),
                                        ) => return Err(error),
                                        Err(error) => {
                                            losses.push(Shapr3dLossCode::WorkspaceUnreadable.note(
                                                format!(
                                                    "`workspace` call records could not be read: {error}"
                                                ),
                                            ));
                                            None
                                        }
                                    };
                                    shared_replay = shared_calls
                                        .as_ref()
                                        .map(|calls| {
                                            names::replay_instances(
                                                calls,
                                                shared_names.as_ref().unwrap_or(&empty_names),
                                            )
                                        })
                                        .transpose()?;
                                }
                                if let Some(names) = shared_names.as_ref() {
                                    let bodies_by_instance: BTreeMap<
                                        (i64, i64),
                                        cadmpeg_ir::ids::BodyId,
                                    > = body_sources
                                        .iter()
                                        .filter_map(|src| {
                                            Some((
                                                (src.partition_id?, src.instance_tag?),
                                                src.body_id.clone(),
                                            ))
                                        })
                                        .collect();
                                    let loaded = history::decode_into(
                                        &db,
                                        &summary.settings,
                                        history::HistoryInputs {
                                            names,
                                            calls: shared_calls.as_ref(),
                                            replay: shared_replay.as_ref(),
                                            bodies_by_instance: &bodies_by_instance,
                                            active_partitions,
                                        },
                                        &mut ir,
                                        &mut losses,
                                    )?;
                                    if !loaded {
                                        losses.push(Shapr3dLossCode::HistoryTreeIncomplete.note(
                                            "HistoryTreeNodes table could not be decoded into a timeline",
                                        ));
                                    }
                                } else {
                                    losses.push(Shapr3dLossCode::HistoryTreeIncomplete.note(
                                        "history decoding skipped because HistoryNames could not be read",
                                    ));
                                }
                            } else {
                                losses.push(Shapr3dLossCode::HistoryTreeIncomplete.note(
                                    "workspace carries history tables without a HistoryTreeNodes table",
                                ));
                            }
                        } else {
                            holds_design = true;
                        }
                    }
                    if scan_capped || db.scan_capped() {
                        losses.push(Shapr3dLossCode::WorkspaceScanCapped.note(
                            "SQLite catalog or table scan reached its work bound; output may be incomplete",
                        ));
                    }
                }
                Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => {
                    return Err(error);
                }
                Err(error) => {
                    losses.push(Shapr3dLossCode::WorkspaceUnreadable.note(format!(
                        "`workspace` SQLite catalog could not be read: {error}"
                    )));
                }
            }
        }
    }

    ir.source = Some(SourceMeta::classified(
        dialect::layers(declared),
        attributes,
    ));
    let mut final_body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), model_transferred));
    final_body.losses = losses;
    if holds_design {
        final_body.source_holds(ArenaClass::Design);
    }
    Ok(Decoded {
        ir,
        body: final_body,
        source_fidelity,
    })
}

fn open_workspace<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &cadmpeg_container::ArchiveSnapshot<'a>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Option<View<'a>>, CodecError> {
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
    match snapshot.open(ctx, WORKSPACE_MEMBER) {
        Ok(view) => Ok(Some(view)),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(error) => {
            losses.push(
                Shapr3dLossCode::WorkspaceUnreadable
                    .note(format!("`workspace` could not be expanded: {error}")),
            );
            Ok(None)
        }
    }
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
