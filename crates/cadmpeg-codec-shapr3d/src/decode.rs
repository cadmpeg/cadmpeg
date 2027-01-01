// SPDX-License-Identifier: Apache-2.0
//! `Shapr3D` workspace document decode.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{ArenaClass, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::changes::projection::project_layer;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::ExternalDocument;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{CadIr, SourceFidelity};

use crate::bodies;
use crate::container::{self, insert_attribute, OpenedSource, WORKSPACE_MEMBER};
use crate::dialect;
use crate::history;
use crate::ids::root_definition_id;
use crate::items;
use crate::loss::Shapr3dLossCode;
use crate::names::{self, CallTable, HistoryNameTable, ReplayResult};
use crate::sketch;
use crate::sqlite::{SqliteDb, WorkspaceSummary};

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
            let read = SqliteDb::open(workspace, ctx)
                .and_then(|db| db.summarize().map(|summary| (db, summary)));
            if let Some((db, summary)) = workspace_part("SQLite catalog", read, &mut losses)? {
                record_workspace_metadata(&summary, &mut attributes, &mut declared);
                let mut scan_capped = summary.scan_capped;
                let model = ctx.depth().scope().holds(ArenaClass::Model);
                let design = ctx.depth().scope().holds(ArenaClass::Design);
                let has_timeline = db.has_table("HistoryTreeNodes");
                let shared = if model || (design && summary.has_history_tables && has_timeline) {
                    SharedHistory::load(&db, &mut losses)?
                } else {
                    SharedHistory::default()
                };
                scan_capped |= shared.scan_capped;
                let mut body_sources = Vec::new();
                let mut partition_topologies = BTreeMap::new();
                let mut imported_topologies = BTreeMap::new();
                if model {
                    let collect_history_topology = summary.has_history_tables && design;
                    let outcome = bodies::decode_bodies(
                        ctx,
                        &db,
                        shared.replay.as_ref(),
                        collect_history_topology,
                        &mut ir,
                        &mut source_fidelity,
                        &mut losses,
                    )?;
                    model_transferred = outcome.transferred;
                    scan_capped |= outcome.scan_capped;
                    body_sources = outcome.body_sources;
                    partition_topologies = outcome.partition_topologies;
                    imported_topologies = outcome.imported_topologies;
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
                if model {
                    if let (Some(names), Some(calls), Some(replay)) = (
                        shared.names.as_ref(),
                        shared.calls.as_ref(),
                        shared.replay.as_ref(),
                    ) {
                        let read = items::read_workspace_items_with_history(
                            &db,
                            &summary.settings,
                            names,
                            calls,
                            replay,
                        );
                        if let Some(ws_items) = workspace_part("item metadata", read, &mut losses)?
                        {
                            scan_capped |= ws_items.scan_capped;
                            items::apply_to_ir(&ws_items, &body_sources, &mut ir, &mut losses)?;
                        }
                    }
                }
                let has_construction_tables = db.has_table("ConstructionGeometryPlanes")
                    || db.has_table("ConstructionGeometryLines");
                if summary.has_sketch_tables || has_construction_tables {
                    if design {
                        project_layer(
                            ctx,
                            &cadmpeg_ir::codec_id!("shapr3d"),
                            &mut ir,
                            &mut losses,
                            |ir, losses| sketch::decode_into(ctx, &db, ir, losses),
                        )?;
                    } else {
                        holds_design = true;
                    }
                }
                if summary.has_history_tables {
                    if design {
                        if has_timeline {
                            if let Some(names) = shared.names.as_ref() {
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
                                let inputs = history::HistoryInputs {
                                    names,
                                    calls: shared.calls.as_ref(),
                                    replay: shared.replay.as_ref(),
                                    bodies_by_instance: &bodies_by_instance,
                                    partition_topologies: &partition_topologies,
                                    imported_topologies: &imported_topologies,
                                };
                                let loaded = project_layer(
                                    ctx,
                                    &cadmpeg_ir::codec_id!("shapr3d"),
                                    &mut ir,
                                    &mut losses,
                                    |ir, losses| {
                                        history::decode_into(
                                            &db,
                                            &summary.settings,
                                            &inputs,
                                            ir,
                                            losses,
                                        )
                                    },
                                )?;
                                if loaded == Some(false) {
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
    losses: &mut Vec<LossNote>,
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
    let opened = ctx.run_part(|| snapshot.open(ctx, WORKSPACE_MEMBER))?;
    Ok(opened
        .map_err(|error| {
            losses.push(
                Shapr3dLossCode::WorkspaceUnreadable
                    .note(format!("`workspace` could not be expanded: {error}")),
            );
        })
        .ok())
}

/// What `read` gives of the workspace, or a loss that names `what`.
fn workspace_part<T>(
    what: &str,
    read: Result<T, CodecError>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<T>, CodecError> {
    Shapr3dLossCode::WorkspaceUnreadable.optional(
        read,
        format_args!("`workspace` {what} could not be read"),
        losses,
    )
}

/// The history tables that the bodies, the items and the timeline share.
#[derive(Default)]
struct SharedHistory {
    names: Option<HistoryNameTable>,
    calls: Option<CallTable>,
    replay: Option<ReplayResult>,
    scan_capped: bool,
}

impl SharedHistory {
    fn load(db: &SqliteDb<'_>, losses: &mut Vec<LossNote>) -> Result<Self, CodecError> {
        let names = workspace_part("HistoryNames table", HistoryNameTable::load(db), losses)?;
        let calls = workspace_part("call records", history::read_calls(db), losses)?;
        let scan_capped = names
            .as_ref()
            .is_some_and(|table| table.scan_capped() || table.dedup_capped())
            || calls.as_ref().is_some_and(|table| table.scan_capped);
        let unnamed = HistoryNameTable::default();
        let replay = calls
            .as_ref()
            .map(|calls| names::replay_instances(calls, names.as_ref().unwrap_or(&unnamed)))
            .transpose()?;
        Ok(Self {
            names,
            calls,
            replay,
            scan_capped,
        })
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
        if let Some(value) = summary
            .settings
            .get(setting_key)
            .filter(|value| !value.is_empty() && *value != crate::sqlite::UNREADABLE_SETTING)
        {
            insert_attribute(attributes, attr_key, value.clone());
            if let Some(declared_key) = declared_key {
                declared.push((declared_key, value.clone()));
            }
        }
    }
}
