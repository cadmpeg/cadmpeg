// SPDX-License-Identifier: Apache-2.0
//! `Shapr3D` item metadata, folder hierarchy, material binding, placement, and
//! document display units.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::design::units::{UnitSymbol, UnitSystem};
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId, BodyId, FaceId, Identity, LayerId};
use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::CadIr;
use cadmpeg_ir::ExternalDocument;
use serde_json::Value as JsonValue;

use crate::loss::Shapr3dLossCode;
use crate::material::{MaterialColor, MaterialRow, MaterialTable};
use crate::names::{
    is_identity_mat4, mat4_meters_to_transform, CallTable, HistoryNameTable, ReplayResult,
    IDENTITY_MAT4,
};
use crate::sqlite::{ScanOutcome, SqliteDb};

// resource-cap: MAX_FOLDER_DEPTH = 1
const MAX_FOLDER_DEPTH: usize = 128;

const META_NAME: i64 = 0;
const META_HIDDEN: i64 = 1;
const META_MATERIAL: i64 = 2;
const META_FOLDER_HANDLE: i64 = 3;

const FOLDER_CHILD_SUBFOLDER: i64 = 0;
const FOLDER_CHILD_SOLID: i64 = 1;
const FOLDER_CHILD_ITEM: i64 = 6;

/// Source identity of one decoded body and its faces, used to attach items.
#[derive(Debug, Clone)]
pub(crate) struct BodySourceRef {
    pub(crate) body_id: BodyId,
    pub(crate) partition_id: Option<i64>,
    pub(crate) instance_tag: Option<i64>,
    pub(crate) shape_id: Option<String>,
    pub(crate) import_body_id: Option<i64>,
    /// `(face_id, import_face_identifier)` for faces whose source identifier is known.
    pub(crate) faces: Vec<(FaceId, Option<i64>)>,
}

/// Item attributes resolved for one body via exact source chains.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct BodyItem {
    pub(crate) name: Option<String>,
    pub(crate) visible: Option<bool>,
    pub(crate) color: Option<MaterialColor>,
    pub(crate) material_instance_id: Option<i64>,
    pub(crate) import_body_id: Option<i64>,
    pub(crate) folder_id: Option<String>,
    /// Unbaked column-major 4x4 transform in meters (`IDENTITY_MAT4` when baked or unchanged).
    pub(crate) unbaked_transform: [f64; 16],
}

/// One non-root folder in the browser tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FolderRecord {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) parent_id: Option<String>,
    pub(crate) hidden: bool,
    pub(crate) order: usize,
}

/// Document display length unit parsed from `Settings.UISerialization.WorkspaceKey.UnitKey`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DocumentUnit {
    pub(crate) unit_key: i64,
    pub(crate) symbol: UnitSymbol,
}

/// Complete item, material, folder, placement, and unit facts extracted from a workspace.
#[derive(Debug, Default)]
pub(crate) struct WorkspaceItems {
    pub(crate) body_items_by_instance: BTreeMap<(i64, i64), BodyItem>,
    pub(crate) body_items_by_partition: BTreeMap<i64, BodyItem>,
    pub(crate) body_items_by_shape: BTreeMap<String, BodyItem>,
    pub(crate) imported_face_colors: BTreeMap<(i64, i64), MaterialColor>,
    pub(crate) folders: Vec<FolderRecord>,
    pub(crate) units: Option<DocumentUnit>,
    /// A stored unit setting is there and does not read.
    pub(crate) units_unread: bool,
    pub(crate) has_unrecognized_calls: bool,
    pub(crate) shared_partitions: usize,
    pub(crate) shared_instances: usize,
    pub(crate) unresolved_placements: usize,
    pub(crate) split_ambiguous: usize,
    pub(crate) unnamed_bodies: usize,
    pub(crate) unresolved_material_definitions: usize,
    pub(crate) missing_body_materials: usize,
    pub(crate) missing_face_materials: usize,
    pub(crate) unresolved_native_face_materials: usize,
    pub(crate) unparsed_material_instances: usize,
    pub(crate) folder_issues: usize,
    pub(crate) scan_capped: bool,
}

#[derive(Default)]
struct MetadataRows {
    name: Option<(i64, String)>,
    hidden: Option<(i64, bool)>,
    material: Option<(i64, i64)>,
    folder_handle: Option<i64>,
}

/// Read item metadata using already-loaded `HistoryNames`, call table, and
/// unified call replay so callers avoid rescanning those tables against the
/// shared `SQLite` work budget.
pub(crate) fn read_workspace_items_with_history(
    db: &SqliteDb<'_>,
    settings: &BTreeMap<String, String>,
    names: &HistoryNameTable,
    calls: &CallTable,
    replay: &ReplayResult,
) -> Result<WorkspaceItems, CodecError> {
    let (units, units_unread) = parse_document_units(settings);
    let mut items = WorkspaceItems {
        units,
        units_unread,
        ..WorkspaceItems::default()
    };

    let materials = MaterialTable::load(db)?;
    items.scan_capped |=
        names.scan_capped() || names.dedup_capped() || calls.scan_capped || materials.scan_capped();
    items.unparsed_material_instances = materials.unparsed_instances();
    items.has_unrecognized_calls = replay.has_unrecognized_records;
    items.unresolved_placements = replay.unresolved_placements;

    let (raw_folders, folder_by_meta, folder_by_solid, folder_issues, folder_capped) =
        read_folders(db)?;
    items.folders = raw_folders;
    items.folder_issues = folder_issues;
    items.scan_capped |= folder_capped;

    // History-based metadata (ModelerEffects and PersistedCalls workspaces).
    if db.has_table("Metadata") && db.has_table("MetadataAssignments") && !names.is_empty() {
        read_history_metadata(db, names, &materials, replay, &folder_by_meta, &mut items)?;
    }

    // Legacy Shapes table (and hybrid Shapes + Folders/ShapeGroups workspaces).
    if db.has_table("Shapes") {
        let shape_capped = read_legacy_shapes(db, &folder_by_solid, &mut items)?;
        items.scan_capped |= shape_capped;
    }

    Ok(items)
}

fn checked_inc(slot: &mut usize) -> Result<(), CodecError> {
    *slot = slot
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("Shapr3D item counter overflow"))?;
    Ok(())
}

fn read_history_metadata(
    db: &SqliteDb<'_>,
    names: &HistoryNameTable,
    materials: &MaterialTable,
    replay: &ReplayResult,
    folder_by_meta: &HashMap<i64, String>,
    items: &mut WorkspaceItems,
) -> Result<(), CodecError> {
    let mut meta_by_id: HashMap<i64, (i64, String)> = HashMap::new();
    let meta_outcome = db.scan_table("Metadata", |row| {
        if let (Some(mid), Some(mty)) = (row.get_i64("MetadataID"), row.get_i64("MetadataTypeID")) {
            let text = row.get_text("Data").unwrap_or_default();
            meta_by_id.insert(mid, (mty, text));
        }
        Ok(())
    })?;
    items.scan_capped |= meta_outcome == ScanOutcome::Capped;

    let mut assignments: Vec<(i64, i64)> = Vec::new();
    let assign_outcome = db.scan_table("MetadataAssignments", |row| {
        if let (Some(name_id), Some(meta_id)) = (row.get_i64("NameID"), row.get_i64("MetadataID")) {
            assignments.push((name_id, meta_id));
        }
        Ok(())
    })?;
    items.scan_capped |= assign_outcome == ScanOutcome::Capped;
    assignments.sort_by_key(|(_, meta_id)| *meta_id);

    let mut rows_by_body: HashMap<BTreeSet<i64>, MetadataRows> = HashMap::new();
    for (name_id, meta_id) in assignments {
        let Some((meta_type, text)) = meta_by_id.get(&meta_id) else {
            continue;
        };
        let Some(anchor_target) = names.anchor_target(name_id) else {
            continue;
        };
        let body_sets = names.resolve_body_targets(anchor_target);
        if !body_sets.is_empty() {
            for set in body_sets {
                let entry = rows_by_body.entry(set).or_default();
                match *meta_type {
                    META_NAME => {
                        if entry.name.as_ref().is_none_or(|(prev, _)| meta_id >= *prev) {
                            entry.name = Some((meta_id, text.clone()));
                        }
                    }
                    META_HIDDEN => {
                        let hidden = match text.trim() {
                            "1" => Some(true),
                            "0" => Some(false),
                            _ => None,
                        };
                        if let Some(hidden) = hidden {
                            if entry
                                .hidden
                                .as_ref()
                                .is_none_or(|(prev, _)| meta_id >= *prev)
                            {
                                entry.hidden = Some((meta_id, hidden));
                            }
                        }
                    }
                    META_MATERIAL => {
                        if let Ok(mat_id) = text.trim().parse::<i64>() {
                            if entry
                                .material
                                .as_ref()
                                .is_none_or(|(prev, _)| meta_id >= *prev)
                            {
                                entry.material = Some((meta_id, mat_id));
                            }
                        }
                    }
                    META_FOLDER_HANDLE
                        if entry.folder_handle.is_none_or(|prev| meta_id >= prev) =>
                    {
                        entry.folder_handle = Some(meta_id);
                    }
                    _ => {}
                }
            }
            continue;
        }

        if *meta_type == META_MATERIAL {
            let Ok(mat_id) = text.trim().parse::<i64>() else {
                continue;
            };
            if let Some((body_id, face_id)) = names.unwrap_import_face_name(anchor_target) {
                match materials.get(mat_id) {
                    Some(MaterialRow::Read(mat)) => {
                        if mat.color == MaterialColor::DefinitionRequired {
                            checked_inc(&mut items.unresolved_material_definitions)?;
                        }
                        items
                            .imported_face_colors
                            .insert((body_id, face_id), mat.color);
                    }
                    Some(MaterialRow::Undecoded) => {}
                    None => checked_inc(&mut items.missing_face_materials)?,
                }
            } else {
                checked_inc(&mut items.unresolved_native_face_materials)?;
            }
        }
    }

    // Detect non-unique made_of sets among live instances (split pieces sharing a name set).
    let shared_names =
        cadmpeg_core::decode::repeated_keys(replay.instances.values().map(|inst| &inst.made_of));

    for (&pid, tags) in &replay.instances_by_partition {
        if replay.deleted_partitions.contains(&pid) {
            continue;
        }
        let group: Vec<_> = tags
            .iter()
            .filter_map(|tag| replay.instances.get(tag))
            .collect();
        if group.is_empty() {
            continue;
        }
        if group.len() > 1 {
            checked_inc(&mut items.shared_partitions)?;
            items.shared_instances = items
                .shared_instances
                .checked_add(group.len())
                .ok_or_else(|| CodecError::malformed("Shapr3D item counter overflow"))?;
        }
        for inst in &group {
            let mut item = BodyItem {
                import_body_id: inst.import_body_id,
                unbaked_transform: if inst.placement_baked {
                    IDENTITY_MAT4
                } else {
                    inst.motion
                },
                ..BodyItem::default()
            };
            if inst.made_of.is_empty() {
                checked_inc(&mut items.unnamed_bodies)?;
            } else if shared_names.contains(&inst.made_of) {
                checked_inc(&mut items.split_ambiguous)?;
                checked_inc(&mut items.unnamed_bodies)?;
            } else if let Some(meta_rows) = rows_by_body.get(&inst.made_of) {
                item.name = meta_rows
                    .name
                    .as_ref()
                    .map(|(_, s)| s.clone())
                    .filter(|s| !s.is_empty());
                item.visible = meta_rows.hidden.map(|(_, h)| !h);
                item.folder_id = meta_rows
                    .folder_handle
                    .and_then(|mid| folder_by_meta.get(&mid).cloned());
                if let Some((_, mat_id)) = meta_rows.material {
                    item.material_instance_id = Some(mat_id);
                    match materials.get(mat_id) {
                        Some(MaterialRow::Read(mat)) => {
                            if mat.color == MaterialColor::DefinitionRequired {
                                checked_inc(&mut items.unresolved_material_definitions)?;
                            }
                            item.color = Some(mat.color);
                        }
                        Some(MaterialRow::Undecoded) => {}
                        None => checked_inc(&mut items.missing_body_materials)?,
                    }
                }
                if item.name.is_none() {
                    checked_inc(&mut items.unnamed_bodies)?;
                }
            } else {
                checked_inc(&mut items.unnamed_bodies)?;
            }
            if group.len() == 1 {
                items.body_items_by_partition.insert(pid, item.clone());
            }
            items.body_items_by_instance.insert((pid, inst.tag), item);
        }
    }

    Ok(())
}

fn read_legacy_shapes(
    db: &SqliteDb<'_>,
    folder_by_solid: &HashMap<String, String>,
    items: &mut WorkspaceItems,
) -> Result<bool, CodecError> {
    let Some(schema) = db.table("Shapes") else {
        return Ok(false);
    };
    let has_name = schema.has_column("ShapeName");
    let has_hidden = schema.has_column("Hidden");
    let has_group = schema.has_column("ShapeGroupID");

    let mut index = 0_usize;
    let outcome = db.scan_table("Shapes", |row| {
        let shape_id = crate::ids::shape_key(&row, index);
        checked_inc(&mut index)?;
        let raw_shape_id = row.get_text("ShapeID");
        let name = if has_name {
            row.get_text("ShapeName").filter(|s| !s.is_empty())
        } else {
            None
        };
        let visible = if has_hidden {
            row.get_bool("Hidden").map(|hidden| !hidden)
        } else {
            None
        };
        let folder_id = folder_by_solid
            .get(&shape_id)
            .cloned()
            .or_else(|| {
                raw_shape_id
                    .as_deref()
                    .and_then(|raw| folder_by_solid.get(raw).cloned())
            })
            .or_else(|| {
                if has_group {
                    row.get_text("ShapeGroupID").filter(|s| !s.is_empty())
                } else {
                    None
                }
            });
        if name.is_none() {
            checked_inc(&mut items.unnamed_bodies)?;
        }
        items.body_items_by_shape.insert(
            shape_id,
            BodyItem {
                name,
                visible,
                color: None,
                material_instance_id: None,
                import_body_id: None,
                folder_id,
                unbaked_transform: IDENTITY_MAT4,
            },
        );
        Ok(())
    })?;
    Ok(outcome == ScanOutcome::Capped)
}

type FolderRead = (
    Vec<FolderRecord>,
    HashMap<i64, String>,
    HashMap<String, String>,
    usize,
    bool,
);

fn read_folders(db: &SqliteDb<'_>) -> Result<FolderRead, CodecError> {
    let mut scan_capped = false;
    let mut folder_by_meta = HashMap::new();
    let mut folder_by_solid = HashMap::new();

    if db.table_has_rows("HistoryFolders")? {
        let (records, issues, capped) = read_json_folder_table(
            db,
            "HistoryFolders",
            "NamedChildren",
            &mut |el_id, ty, folder_id| {
                if ty == FOLDER_CHILD_ITEM {
                    if let Ok(meta_id) = el_id.parse::<i64>() {
                        folder_by_meta.insert(meta_id, folder_id.to_owned());
                    }
                }
            },
        )?;
        scan_capped |= capped;
        if db.table_has_rows("Folders")? {
            let (_, _, f_capped) = read_json_folder_table(
                db,
                "Folders",
                "FolderElements",
                &mut |el_id, ty, folder_id| {
                    if ty == FOLDER_CHILD_SOLID {
                        folder_by_solid.insert(el_id.to_owned(), folder_id.to_owned());
                    }
                },
            )?;
            scan_capped |= f_capped;
        }
        return Ok((
            records,
            folder_by_meta,
            folder_by_solid,
            issues,
            scan_capped,
        ));
    }

    if db.table_has_rows("Folders")? {
        let (records, issues, capped) = read_json_folder_table(
            db,
            "Folders",
            "FolderElements",
            &mut |el_id, ty, folder_id| {
                if ty == FOLDER_CHILD_SOLID {
                    folder_by_solid.insert(el_id.to_owned(), folder_id.to_owned());
                }
            },
        )?;
        scan_capped |= capped;
        return Ok((
            records,
            folder_by_meta,
            folder_by_solid,
            issues,
            scan_capped,
        ));
    }

    if db.table_has_rows("ShapeGroups")? {
        let mut raw: Vec<(i64, String, String, bool)> = Vec::new();
        let mut group_issues = 0_usize;
        let outcome = db.scan_table("ShapeGroups", |row| {
            let Some(group_id) = row.get_text("ShapeGroupID") else {
                return Ok(());
            };
            let name = row.get_text("ShapeGroupName").unwrap_or_default();
            let hidden = match row.get_optional_bool("Hidden") {
                Ok(val) => val.unwrap_or(false),
                Err(()) => {
                    checked_inc(&mut group_issues)?;
                    false
                }
            };
            let order = row.get_i64("OrderInList").unwrap_or(0);
            raw.push((order, group_id, name, hidden));
            Ok(())
        })?;
        scan_capped |= outcome == ScanOutcome::Capped;
        raw.sort_by_key(|(order, id, _, _)| (*order, id.clone()));
        let records = raw
            .into_iter()
            .enumerate()
            .map(|(order, (_, id, name, hidden))| FolderRecord {
                id,
                name,
                parent_id: None,
                hidden,
                order,
            })
            .collect();
        return Ok((
            records,
            folder_by_meta,
            folder_by_solid,
            group_issues,
            scan_capped,
        ));
    }

    Ok((Vec::new(), folder_by_meta, folder_by_solid, 0, scan_capped))
}

fn read_json_folder_table(
    db: &SqliteDb<'_>,
    table_name: &str,
    children_col: &str,
    on_item: &mut impl FnMut(&str, i64, &str),
) -> Result<(Vec<FolderRecord>, usize, bool), CodecError> {
    struct JsonFolderRow {
        name: String,
        hidden: bool,
        children: Vec<(String, i64)>,
    }

    let mut rows: HashMap<String, JsonFolderRow> = HashMap::new();
    let mut root_ids: Vec<String> = Vec::new();
    let mut row_issues = 0_usize;

    let outcome = db.scan_table(table_name, |row| {
        let Some(folder_id) = row.get_text("FolderID") else {
            return Ok(());
        };
        let folder_name = row.get_text("FolderName").unwrap_or_default();
        let hidden = match row.get_optional_bool("Hidden") {
            Ok(val) => val.unwrap_or(false),
            Err(()) => {
                checked_inc(&mut row_issues)?;
                false
            }
        };
        let mut children = Vec::new();
        if let Some(bytes) = row.get_bytes(children_col).filter(|b| !b.is_empty()) {
            let parsed = std::str::from_utf8(bytes)
                .ok()
                .and_then(|text| serde_json::from_str::<JsonValue>(text).ok())
                .and_then(|json| json.get("elements").and_then(JsonValue::as_array).cloned());
            if let Some(elements) = parsed {
                for el in elements {
                    let Some(ty) = el.get("type").and_then(JsonValue::as_i64) else {
                        continue;
                    };
                    let Some(id) = el
                        .as_object()
                        .and_then(|obj| crate::sketch::field_id_key(obj, "id"))
                    else {
                        continue;
                    };
                    children.push((id, ty));
                }
            } else {
                checked_inc(&mut row_issues)?;
            }
        }
        if folder_name == "root" {
            root_ids.push(folder_id.clone());
        }
        rows.insert(
            folder_id,
            JsonFolderRow {
                name: folder_name,
                hidden,
                children,
            },
        );
        Ok(())
    })?;

    let mut issues = row_issues;
    let [root_id] = root_ids.as_slice() else {
        checked_inc(&mut issues)?;
        return Ok((Vec::new(), issues, outcome == ScanOutcome::Capped));
    };

    let mut records = Vec::new();
    let mut visited = BTreeSet::new();
    let mut stack: Vec<(String, Option<String>, usize)> = vec![(root_id.clone(), None, 0)];
    let mut order = 0_usize;

    while let Some((fid, parent_id, depth)) = stack.pop() {
        if depth > MAX_FOLDER_DEPTH || !visited.insert(fid.clone()) {
            checked_inc(&mut issues)?;
            continue;
        }
        let Some(folder) = rows.get(&fid) else {
            checked_inc(&mut issues)?;
            continue;
        };
        let is_root = fid == *root_id;
        if !is_root {
            records.push(FolderRecord {
                id: fid.clone(),
                name: folder.name.clone(),
                parent_id,
                hidden: folder.hidden,
                order,
            });
            checked_inc(&mut order)?;
        }
        let mut subfolders = Vec::new();
        for (child_id, ty) in &folder.children {
            if *ty == FOLDER_CHILD_SUBFOLDER {
                subfolders.push(child_id.clone());
            } else if !is_root {
                on_item(child_id, *ty, &fid);
            }
        }
        let next_parent = if is_root { None } else { Some(fid.clone()) };
        for sub_id in subfolders.into_iter().rev() {
            if let Some(next_depth) = depth.checked_add(1) {
                stack.push((sub_id, next_parent.clone(), next_depth));
            }
        }
    }

    Ok((records, issues, outcome == ScanOutcome::Capped))
}

fn parse_document_units(settings: &BTreeMap<String, String>) -> (Option<DocumentUnit>, bool) {
    let Some(raw) = settings
        .get("UISerialization")
        .filter(|raw| !raw.is_empty())
    else {
        return (None, false);
    };
    let Ok(json) = serde_json::from_str::<JsonValue>(raw) else {
        return (None, true);
    };
    let Some(obj) = json.as_object() else {
        return (None, true);
    };
    let Some(workspace_value) = obj.get("WorkspaceKey") else {
        return (None, false);
    };
    let Some(workspace) = workspace_value.as_object() else {
        return (None, true);
    };
    let Some(unit_value) = workspace.get("UnitKey") else {
        return (None, false);
    };
    let Some(unit_key) = unit_value.as_i64() else {
        return (None, true);
    };
    let symbol = match unit_key {
        0 => UnitSymbol::Mm,
        1 => UnitSymbol::Cm,
        2 => UnitSymbol::M,
        3 => UnitSymbol::In,
        4 => UnitSymbol::Ft,
        _ => return (None, true),
    };
    (Some(DocumentUnit { unit_key, symbol }), false)
}

/// Apply resolved item metadata, appearances, folders, unbaked placements, and
/// document units onto `ir`, charging precise losses for unresolved entries.
pub(crate) fn apply_to_ir(
    items: &WorkspaceItems,
    sources: &[BodySourceRef],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let body_pos: HashMap<String, usize> = ir
        .geometry
        .bodies
        .iter()
        .enumerate()
        .map(|(idx, body)| (body.id.as_str().to_owned(), idx))
        .collect();
    let face_pos: HashMap<String, usize> = ir
        .geometry
        .faces
        .iter()
        .enumerate()
        .map(|(idx, face)| (face.id.as_str().to_owned(), idx))
        .collect();

    let mut folder_members: HashMap<
        String,
        BTreeSet<cadmpeg_ir::references::InstanceTarget<PresentationItem>>,
    > = HashMap::new();
    let mut color_space_used = false;
    let mut applied_unbaked_moves = 0_usize;
    let mut unresolved_placements = items.unresolved_placements;
    let mut unrecognized_unresolved = 0_usize;

    let unique_import_items: HashMap<i64, &BodyItem> = cadmpeg_core::decode::unique_entries(
        items
            .body_items_by_partition
            .values()
            .filter_map(|item| Some((item.import_body_id?, item))),
    );

    for source in sources {
        let Some(&b_idx) = body_pos.get(source.body_id.as_str()) else {
            continue;
        };
        let resolved = match (source.partition_id, source.instance_tag) {
            (Some(pid), Some(tag)) => items
                .body_items_by_instance
                .get(&(pid, tag))
                .or_else(|| items.body_items_by_partition.get(&pid)),
            (Some(pid), None) => items.body_items_by_partition.get(&pid),
            (None, _) => source
                .shape_id
                .as_deref()
                .and_then(|sid| items.body_items_by_shape.get(sid))
                .or_else(|| {
                    source
                        .import_body_id
                        .and_then(|imp_id| unique_import_items.get(&imp_id).copied())
                }),
        };
        if resolved.is_none() && items.has_unrecognized_calls && source.partition_id.is_some() {
            checked_inc(&mut unrecognized_unresolved)?;
        }

        if let Some(item) = resolved {
            if let Some(body) = ir.geometry.bodies.get_mut(b_idx) {
                if item.name.is_some() {
                    body.name.clone_from(&item.name);
                }
                if item.visible.is_some() {
                    body.visible = item.visible;
                }
                if source.partition_id.is_some() && !is_identity_mat4(&item.unbaked_transform) {
                    if let Some(xf) = mat4_meters_to_transform(&item.unbaked_transform) {
                        body.transform = Some(xf);
                        checked_inc(&mut applied_unbaked_moves)?;
                    } else {
                        checked_inc(&mut unresolved_placements)?;
                    }
                }
            }
            if let Some(color) = item.color.and_then(MaterialColor::to_ir_color) {
                if let Some(body) = ir.geometry.bodies.get_mut(b_idx) {
                    body.color = Some(color);
                }
                push_appearance(
                    ir,
                    &format!("shapr3d:body:{}", source.body_id.as_str()),
                    color,
                    AppearanceTarget::Body(source.body_id.clone()),
                    item.material_instance_id,
                );
                color_space_used = true;
            }
            if let Some(folder_id) = &item.folder_id {
                folder_members.entry(folder_id.clone()).or_default().insert(
                    PresentationItem::Body {
                        body: source.body_id.clone(),
                    }
                    .into(),
                );
            }
        }

        if let Some(import_body_id) = source
            .import_body_id
            .or_else(|| resolved.and_then(|item| item.import_body_id))
        {
            for (face_id, maybe_face_ident) in &source.faces {
                let Some(face_ident) = maybe_face_ident else {
                    continue;
                };
                let Some(color) = items
                    .imported_face_colors
                    .get(&(import_body_id, *face_ident))
                    .and_then(|c| c.to_ir_color())
                else {
                    continue;
                };
                if let Some(&f_idx) = face_pos.get(face_id.as_str()) {
                    if let Some(face) = ir.geometry.faces.get_mut(f_idx) {
                        face.color = Some(color);
                    }
                }
                push_appearance(
                    ir,
                    &format!("shapr3d:face:{}", face_id.as_str()),
                    color,
                    AppearanceTarget::Face(face_id.clone()),
                    None,
                );
                color_space_used = true;
            }
        }
    }

    // Build presentation layers for non-root folders.
    let layer_id_by_folder: HashMap<String, LayerId> = items
        .folders
        .iter()
        .map(|folder| {
            let id = LayerId::from(Identity::compose(
                &cadmpeg_ir::identity_namespace!("shapr3d", "items", "folder"),
                folder.order,
            ));
            (folder.id.clone(), id)
        })
        .collect();

    for folder in &items.folders {
        let Some(id) = layer_id_by_folder.get(&folder.id).cloned() else {
            continue;
        };
        let parent = folder
            .parent_id
            .as_ref()
            .and_then(|pid| layer_id_by_folder.get(pid).cloned());
        let members = folder_members.remove(&folder.id).unwrap_or_default();
        ir.model.presentation_layers.push(PresentationLayer {
            parent,
            visible: Some(!folder.hidden),
            items: members,
            ..PresentationLayer::new(id, folder.name.clone())
        });
    }

    if items.units_unread {
        losses.push(
            Shapr3dLossCode::DocumentUnitsUnreadable.note(
                "Settings.UISerialization does not read; the document states no display unit",
            ),
        );
    }

    // Attach display units onto the existing root product definition when present.
    if let Some(existing_root) = ir.model.product_definitions.first_mut() {
        if let Some(unit) = items.units {
            existing_root.units = Some(UnitSystem::new(unit.symbol));
            losses.push(Shapr3dLossCode::DocumentUnitsAssumed.note(format!(
                "WorkspaceKey.UnitKey {} was mapped to `{}` from grid-density correlation without paired-save verification",
                unit.unit_key,
                unit.symbol.name()
            )));
        }
    } else if !ir.geometry.bodies.is_empty() || !ir.model.presentation_layers.is_empty() {
        let root_id = crate::ids::root_definition_id();
        let mut root = ProductDefinition::root(root_id, ExternalDocument::default());
        root.bodies = ir.geometry.bodies.iter().map(|b| b.id.clone()).collect();
        if let Some(unit) = items.units {
            root.units = Some(UnitSystem::new(unit.symbol));
            losses.push(Shapr3dLossCode::DocumentUnitsAssumed.note(format!(
                "WorkspaceKey.UnitKey {} was mapped to `{}` from grid-density correlation without paired-save verification",
                unit.unit_key,
                unit.symbol.name()
            )));
        }
        ir.model.product_definitions.push(root);
    }

    if color_space_used {
        losses.push(Shapr3dLossCode::MaterialColorSpaceAssumed.note(
            "Shapr3D material baseColor RGBA bytes were decoded as sRGB with linear alpha without a rendered reference",
        ));
    }
    if items.unnamed_bodies > 0 || unrecognized_unresolved > 0 {
        let total = items
            .unnamed_bodies
            .checked_add(unrecognized_unresolved)
            .ok_or_else(|| CodecError::malformed("Shapr3D item counter overflow"))?;
        losses.push(Shapr3dLossCode::ItemNameUnresolved.note(format!(
            "{total} body item(s) could not be linked to an exact name row"
        )));
    }
    if items.split_ambiguous > 0 {
        losses.push(Shapr3dLossCode::ItemNameUnresolved.note(format!(
            "{} body instance(s) share an identical name lineage after a split",
            items.split_ambiguous
        )));
    }
    if applied_unbaked_moves > 0 {
        losses.push(Shapr3dLossCode::ItemPlacementAssumed.note(format!(
            "{applied_unbaked_moves} PersistedCalls slot-3 rigid transform(s) were applied as unbaked placements"
        )));
    }
    if items.shared_instances > 0 {
        losses.push(Shapr3dLossCode::ItemPlacementAssumed.note(format!(
            "{} body instance(s) across {} shared partition(s) were duplicated with replayed placements",
            items.shared_instances, items.shared_partitions
        )));
    }
    if unresolved_placements > 0 || (items.has_unrecognized_calls && unrecognized_unresolved > 0) {
        losses.push(Shapr3dLossCode::ItemPlacementUnresolved.note(format!(
            "{unresolved_placements} non-rigid or unresolved placement(s) and {unrecognized_unresolved} unrecognized-call body item(s) were not placed"
        )));
    }
    if items.unresolved_material_definitions > 0 || items.missing_body_materials > 0 {
        losses.push(Shapr3dLossCode::MaterialDefinitionUnresolved.note(format!(
            "{} material assignment(s) use the definition placeholder without an attribute color in MaterialDefinitions and {} reference a missing MaterialInstances row",
            items.unresolved_material_definitions, items.missing_body_materials
        )));
    }
    if items.unresolved_native_face_materials > 0 {
        losses.push(Shapr3dLossCode::MaterialFaceUnresolved.note(format!(
            "{} native per-face material assignment(s) could not be bound without face-lineage replay",
            items.unresolved_native_face_materials
        )));
    }
    if items.missing_face_materials > 0 {
        losses.push(Shapr3dLossCode::MaterialFaceUnresolved.note(format!(
            "{} imported per-face material assignment(s) reference a missing MaterialInstances row",
            items.missing_face_materials
        )));
    }
    if items.unparsed_material_instances > 0 {
        losses.push(Shapr3dLossCode::MaterialUnreadable.note(format!(
            "{} MaterialInstances row(s) could not be decoded",
            items.unparsed_material_instances
        )));
    }
    if items.folder_issues > 0 {
        losses.push(Shapr3dLossCode::FolderStructureNoncanonical.note(format!(
            "{} folder structure anomaly/anomalies prevented full layer tree emission",
            items.folder_issues
        )));
    }
    Ok(())
}

fn push_appearance(
    ir: &mut CadIr,
    key_hint: &str,
    color: Color,
    target: AppearanceTarget,
    material_instance_id: Option<i64>,
) {
    let idx = ir.model.appearances.len();
    let app_id = AppearanceId::from(Identity::compose(
        &cadmpeg_ir::identity_namespace!("shapr3d", "items", "appearance"),
        idx,
    ));
    ir.model.appearances.push(Appearance::of_color(
        app_id.clone(),
        "Shapr3D material",
        color,
    ));
    let bind_id = AppearanceBindingId::from(Identity::compose(
        &cadmpeg_ir::identity_namespace!("shapr3d", "items", "binding"),
        ir.model.appearance_bindings.len(),
    ));
    let mut binding = AppearanceBinding::new(bind_id, target, app_id);
    binding.source_entity_id = Some(key_hint.to_owned());
    if let Some(inst_id) = material_instance_id {
        if let Ok(native) = Identity::new(format!("shapr3d:material_instance#{inst_id}")) {
            binding.native_ref = Some(native);
        }
    }
    ir.model.appearance_bindings.push(binding);
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::appearance::AppearanceTarget;
    use cadmpeg_ir::design::units::UnitSymbol;
    use cadmpeg_ir::topology::Color;

    use super::{apply_to_ir, read_workspace_items_with_history, BodySourceRef, WorkspaceItems};
    use crate::loss::Shapr3dLossCode;
    use crate::msgpack::test_encode;
    use crate::names::{self, HistoryNameTable};
    use crate::sqlite::SqliteDb;
    use crate::test_support::{sqlite_db_with_tables, Field, TableData};

    fn read_items(db: &SqliteDb<'_>, settings: &BTreeMap<String, String>) -> WorkspaceItems {
        let names = HistoryNameTable::load(db).unwrap();
        let calls = crate::history::read_calls(db).unwrap();
        let replay = names::replay_instances(&calls, &names).unwrap();
        read_workspace_items_with_history(db, settings, &names, &calls, &replay).unwrap()
    }

    fn mp_bytes(build: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
        let mut out = Vec::new();
        build(&mut out);
        out
    }

    fn write_call_key(b: &mut Vec<u8>, node_id: i64, sub: i64) {
        test_encode::write_array_len(b, 2);
        test_encode::write_i64(b, node_id);
        test_encode::write_array_len(b, 1);
        test_encode::write_i64(b, sub);
    }

    #[test]
    fn resolves_rename_visibility_nested_folders_body_and_face_colors_and_unbaked_move() {
        let translate_x = [
            1.0, 0.0, 0.0, 0.0, //
            0.0, 1.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            0.05, 0.0, 0.0, 1.0,
        ];
        let mat_mp = mp_bytes(|b| {
            test_encode::write_array_len(b, 16);
            for v in translate_x {
                test_encode::write_f64(b, v);
            }
        });
        let mp_root = mp_bytes(|b| {
            test_encode::write_array_len(b, 2);
            test_encode::write_str(b, "<root>");
            test_encode::write_array_len(b, 2);
            test_encode::write_i64(b, 10);
            test_encode::write_i64(b, 20);
        });
        let mp_step = |display: &str, op: &str| {
            mp_bytes(|b| {
                test_encode::write_array_len(b, 5);
                test_encode::write_i64(b, 1);
                test_encode::write_i64(b, 95);
                test_encode::write_str(b, display);
                test_encode::write_str(b, op);
                test_encode::write_array_len(b, 0);
            })
        };
        let step_imp = mp_step("Import", "MaterializeImportedBodies");
        let step_move = mp_step("Move", "Transform");
        let key_imp = mp_bytes(|b| write_call_key(b, 10, 0));
        let key_move = mp_bytes(|b| write_call_key(b, 20, 2));
        let call_imp = mp_bytes(|b| {
            test_encode::write_array_len(b, 6);
            test_encode::write_i64(b, 0);
            test_encode::write_array_len(b, 1);
            test_encode::write_i64(b, 0);
            test_encode::write_array_len(b, 2);
            test_encode::write_bool(b, false);
            test_encode::write_nil(b);
            test_encode::write_array_len(b, 2);
            test_encode::write_bool(b, false);
            test_encode::write_nil(b);
            test_encode::write_array_len(b, 2);
            test_encode::write_bool(b, false);
            test_encode::write_nil(b);
            // slot 5: import_id=5 -> pid=200, tag=1; import_id=6 -> pid=201, tag=2
            test_encode::write_array_len(b, 2);
            test_encode::write_bool(b, true);
            test_encode::write_array_len(b, 1);
            test_encode::write_array_len(b, 2);
            for (imp_id, pid, tag) in [(5, 200, 1), (6, 201, 2)] {
                test_encode::write_array_len(b, 4);
                test_encode::write_i64(b, imp_id);
                test_encode::write_i64(b, pid);
                test_encode::write_i64(b, 3);
                test_encode::write_i64(b, tag);
            }
        });
        let call_move = mp_bytes(|b| {
            test_encode::write_array_len(b, 6);
            test_encode::write_i64(b, 0);
            test_encode::write_array_len(b, 1);
            test_encode::write_i64(b, 0);
            test_encode::write_array_len(b, 2);
            test_encode::write_bool(b, false);
            test_encode::write_nil(b);
            // slot 3: move tag=1 by +50 mm X, copy tag=3 from tag=1
            test_encode::write_array_len(b, 2);
            test_encode::write_bool(b, true);
            test_encode::write_array_len(b, 2);
            test_encode::write_array_len(b, 1);
            b.extend_from_slice(&mat_mp);
            test_encode::write_array_len(b, 2);
            test_encode::write_array_len(b, 3);
            test_encode::write_i64(b, 1);
            test_encode::write_array_len(b, 2);
            test_encode::write_bool(b, false);
            test_encode::write_nil(b);
            test_encode::write_array_len(b, 2);
            test_encode::write_bool(b, true);
            test_encode::write_i64(b, 0);
            test_encode::write_array_len(b, 3);
            test_encode::write_i64(b, 3);
            test_encode::write_array_len(b, 2);
            test_encode::write_bool(b, true);
            test_encode::write_i64(b, 1);
            test_encode::write_array_len(b, 2);
            test_encode::write_bool(b, false);
            test_encode::write_nil(b);
            test_encode::write_array_len(b, 2);
            test_encode::write_bool(b, false);
            test_encode::write_nil(b);
            test_encode::write_array_len(b, 2);
            test_encode::write_bool(b, false);
            test_encode::write_nil(b);
        });
        let mat_face_mp = mp_bytes(|b| {
            test_encode::write_array_len(b, 7);
            test_encode::write_u32(b, 0x1122_3380);
            test_encode::write_f64(b, 1337.0);
            test_encode::write_f64(b, 1337.0);
            test_encode::write_f64(b, 0.2);
            test_encode::write_f64(b, 1337.0);
            test_encode::write_bool(b, false);
            test_encode::write_array_len(b, 3);
            test_encode::write_f64(b, 0.0);
            test_encode::write_f64(b, 0.0);
            test_encode::write_f64(b, 0.0);
        });
        let mat_body_json = br#"{"baseColor":4278255615,"scale":1.5}"#;
        let mat_def_placeholder = br#"{"baseColor":3405691582,"scale":1.0}"#;

        let db_bytes = sqlite_db_with_tables(&[
            TableData {
                name: "HistoryTreeNodes",
                sql: "CREATE TABLE HistoryTreeNodes(HistoryTreeNodeID INTEGER PRIMARY KEY, HistoryTreeNodeType INTEGER, Properties BLOB)",
                without_rowid: false,
                rows: vec![
                    (1, vec![Field::Int(1), Field::Int(0), Field::Blob(&mp_root)]),
                    (10, vec![Field::Int(10), Field::Int(2), Field::Blob(&step_imp)]),
                    (20, vec![Field::Int(20), Field::Int(2), Field::Blob(&step_move)]),
                ],
            },
            TableData {
                name: "HistoryNames",
                sql: "CREATE TABLE HistoryNames(NameID INTEGER PRIMARY KEY, Type INTEGER, Data BLOB, Version INTEGER)",
                without_rowid: false,
                rows: vec![
                    (1, vec![Field::Int(1), Field::Int(11), Field::Text(r#"{"bodyID":5,"identifier":null}"#), Field::Int(95)]),
                    (2, vec![Field::Int(2), Field::Int(0), Field::Text(r#"{"callKey":{"nodeID":10,"entropy":[0]},"qualifier":4,"sourceTopologyNames":[1]}"#), Field::Int(95)]),
                    (3, vec![Field::Int(3), Field::Int(18), Field::Text(r#"{"callKey":{"nodeID":10,"entropy":[0]},"nameToAnchor":2}"#), Field::Int(95)]),
                    (4, vec![Field::Int(4), Field::Int(11), Field::Text(r#"{"bodyID":5,"identifier":9001}"#), Field::Int(95)]),
                    (5, vec![Field::Int(5), Field::Int(0), Field::Text(r#"{"callKey":{"nodeID":10,"entropy":[1]},"qualifier":0,"sourceTopologyNames":[4]}"#), Field::Int(95)]),
                    (6, vec![Field::Int(6), Field::Int(18), Field::Text(r#"{"callKey":{"nodeID":10,"entropy":[1]},"nameToAnchor":5}"#), Field::Int(95)]),
                    (7, vec![Field::Int(7), Field::Int(11), Field::Text(r#"{"bodyID":5,"identifier":9002}"#), Field::Int(95)]),
                    (8, vec![Field::Int(8), Field::Int(18), Field::Text(r#"{"callKey":{"nodeID":99,"entropy":[0]},"nameToAnchor":7}"#), Field::Int(95)]),
                    (9, vec![Field::Int(9), Field::Int(1), Field::Text(r#"{"callKeyPrefix":{"nodeID":99,"entropyPrefix":[0]},"qualifier":0}"#), Field::Int(95)]),
                    (10, vec![Field::Int(10), Field::Int(18), Field::Text(r#"{"callKey":{"nodeID":99,"entropy":[0]},"nameToAnchor":9}"#), Field::Int(95)]),
                ],
            },
            TableData {
                name: "PersistedCalls",
                sql: "CREATE TABLE PersistedCalls(CallKey BLOB, CallData BLOB)",
                without_rowid: false,
                rows: vec![
                    (1, vec![Field::Blob(&key_imp), Field::Blob(&call_imp)]),
                    (2, vec![Field::Blob(&key_move), Field::Blob(&call_move)]),
                ],
            },
            TableData {
                name: "MaterialInstances",
                sql: "CREATE TABLE MaterialInstances(InstanceID INTEGER PRIMARY KEY, DefinitionID INTEGER, Properties BLOB)",
                without_rowid: false,
                rows: vec![
                    (10, vec![Field::Int(10), Field::Int(0), Field::Blob(mat_body_json)]),
                    (11, vec![Field::Int(11), Field::Int(0), Field::Blob(&mat_face_mp)]),
                    (12, vec![Field::Int(12), Field::Int(118), Field::Blob(mat_def_placeholder)]),
                    (13, vec![Field::Int(13), Field::Int(0), Field::Blob(b"{not json")]),
                ],
            },
            TableData {
                name: "Metadata",
                sql: "CREATE TABLE Metadata(MetadataID INTEGER PRIMARY KEY, MetadataTypeID INTEGER, Data TEXT)",
                without_rowid: false,
                rows: vec![
                    (100, vec![Field::Int(100), Field::Int(0), Field::Text("Old Name")]),
                    (101, vec![Field::Int(101), Field::Int(0), Field::Text("New Name")]),
                    (102, vec![Field::Int(102), Field::Int(1), Field::Text("1")]),
                    (103, vec![Field::Int(103), Field::Int(2), Field::Text("10")]),
                    (104, vec![Field::Int(104), Field::Int(3), Field::Text("")]),
                    (105, vec![Field::Int(105), Field::Int(2), Field::Text("11")]),
                    (106, vec![Field::Int(106), Field::Int(2), Field::Text("12")]),
                ],
            },
            TableData {
                name: "MetadataAssignments",
                sql: "CREATE TABLE MetadataAssignments(NameID INTEGER, MetadataID INTEGER)",
                without_rowid: false,
                rows: vec![
                    (1, vec![Field::Int(3), Field::Int(100)]),
                    (2, vec![Field::Int(3), Field::Int(101)]),
                    (3, vec![Field::Int(3), Field::Int(102)]),
                    (4, vec![Field::Int(3), Field::Int(103)]),
                    (5, vec![Field::Int(3), Field::Int(104)]),
                    (6, vec![Field::Int(6), Field::Int(105)]),
                    (7, vec![Field::Int(8), Field::Int(106)]),
                    (8, vec![Field::Int(10), Field::Int(105)]),
                ],
            },
            TableData {
                name: "HistoryFolders",
                sql: "CREATE TABLE HistoryFolders(FolderID TEXT, FolderName TEXT, Hidden INTEGER, NamedChildren BLOB)",
                without_rowid: false,
                rows: vec![
                    (1, vec![Field::Text("root"), Field::Text("root"), Field::Int(0), Field::Text(r#"{"elements":[{"id":"outer","type":0}]}"#)]),
                    (2, vec![Field::Text("outer"), Field::Text("Outer"), Field::Int(1), Field::Text(r#"{"elements":[{"id":"inner","type":0}]}"#)]),
                    (3, vec![Field::Text("inner"), Field::Text("Inner"), Field::Int(0), Field::Text(r#"{"elements":[{"id":104,"type":6}]}"#)]),
                ],
            },
        ]);

        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&db_bytes, &arena, &DecodePolicy::default()).unwrap();
        let db = SqliteDb::open(root, &ctx).unwrap();
        let mut settings = BTreeMap::new();
        settings.insert(
            "UISerialization".to_owned(),
            r#"{"WorkspaceKey":{"UnitKey":3}}"#.to_owned(),
        );
        let ws = read_items(&db, &settings);
        assert_eq!(ws.units.map(|u| u.symbol), Some(UnitSymbol::In));

        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let first_body_id = ir.geometry.bodies[0].id.clone();
        let mut unnamed_body = ir.geometry.bodies[0].clone();
        unnamed_body.id = cadmpeg_ir::ids::BodyId::from(cadmpeg_ir::ids::Identity::compose(
            &cadmpeg_ir::identity_namespace!("shapr3d", "test", "body"),
            1,
        ));
        unnamed_body.name = None;
        let mut copied_body = ir.geometry.bodies[0].clone();
        copied_body.id = cadmpeg_ir::ids::BodyId::from(cadmpeg_ir::ids::Identity::compose(
            &cadmpeg_ir::identity_namespace!("shapr3d", "test", "body"),
            2,
        ));
        copied_body.name = None;
        ir.geometry.bodies.push(unnamed_body.clone());
        ir.geometry.bodies.push(copied_body.clone());
        ir.geometry.bodies[0].name = None;
        let first_face_id = ir.geometry.faces[0].id.clone();

        let sources = vec![
            BodySourceRef {
                body_id: first_body_id.clone(),
                partition_id: Some(200),
                instance_tag: Some(1),
                shape_id: None,
                import_body_id: Some(5),
                faces: vec![(first_face_id.clone(), Some(9001))],
            },
            BodySourceRef {
                body_id: copied_body.id.clone(),
                partition_id: Some(200),
                instance_tag: Some(3),
                shape_id: None,
                import_body_id: Some(5),
                faces: Vec::new(),
            },
            BodySourceRef {
                body_id: unnamed_body.id.clone(),
                partition_id: Some(201),
                instance_tag: Some(2),
                shape_id: None,
                import_body_id: Some(6),
                faces: Vec::new(),
            },
        ];
        let mut losses = Vec::new();
        apply_to_ir(&ws, &sources, &mut ir, &mut losses).unwrap();

        assert_eq!(ir.geometry.bodies[0].name.as_deref(), Some("New Name"));
        assert_eq!(ir.geometry.bodies[0].visible, Some(false));
        assert_eq!(
            ir.geometry.bodies[0].color,
            Some(Color::from_rgba8(0xff, 0x00, 0xff, 0xff))
        );
        assert_eq!(
            ir.geometry.faces[0].color,
            Some(Color::from_rgba8(0x11, 0x22, 0x33, 0x80))
        );
        let xf = ir.geometry.bodies[0].transform.unwrap();
        assert!((xf.rows()[0][3] - 50.0).abs() < 1e-9);
        assert_eq!(ir.geometry.bodies[1].name, None);
        assert_eq!(ir.geometry.bodies[2].name, None);

        assert_eq!(ir.model.presentation_layers.len(), 2);
        let outer = &ir.model.presentation_layers[0];
        let inner = &ir.model.presentation_layers[1];
        assert_eq!(outer.name, "Outer");
        assert_eq!(outer.visible, Some(false));
        assert_eq!(inner.name, "Inner");
        assert_eq!(inner.parent.as_ref(), Some(&outer.id));
        assert_eq!(inner.items.len(), 1);
        assert!(ir
            .model
            .appearance_bindings
            .iter()
            .any(|b| b.target == AppearanceTarget::Face(first_face_id.clone()).into()));

        for code in [
            Shapr3dLossCode::ItemNameUnresolved,
            Shapr3dLossCode::ItemPlacementAssumed,
            Shapr3dLossCode::MaterialDefinitionUnresolved,
            Shapr3dLossCode::MaterialFaceUnresolved,
            Shapr3dLossCode::MaterialUnreadable,
            Shapr3dLossCode::MaterialColorSpaceAssumed,
            Shapr3dLossCode::DocumentUnitsAssumed,
        ] {
            assert!(
                losses.iter().any(|note| code.matches(note)),
                "missing expected loss {code:?}"
            );
        }
        ctx.finish_session().unwrap();
    }

    #[test]
    fn a_unit_setting_that_does_not_read_is_reported() {
        let database = sqlite_db_with_tables(&[]);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, root) = DecodeContext::from_root_bytes(&database, &arena, &policy).unwrap();
        let db = SqliteDb::open(root, &ctx).unwrap();
        let settings = BTreeMap::from([("UISerialization".to_owned(), "not JSON".to_owned())]);
        let items = read_items(&db, &settings);
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let mut losses = Vec::new();
        apply_to_ir(&items, &[], &mut ir, &mut losses).unwrap();
        assert!(losses
            .iter()
            .any(|note| Shapr3dLossCode::DocumentUnitsUnreadable.matches(note)));
        for raw in [
            r#"{"WorkspaceKey":{"UnitKey":9}}"#,
            r#"{"WorkspaceKey":{"UnitKey":"0"}}"#,
        ] {
            let settings = BTreeMap::from([("UISerialization".to_owned(), raw.to_owned())]);
            let items = read_items(&db, &settings);
            assert!(items.units.is_none());
            assert!(items.units_unread, "{raw}");
            let mut losses = Vec::new();
            apply_to_ir(&items, &[], &mut ir, &mut losses).unwrap();
            assert!(
                losses
                    .iter()
                    .any(|note| Shapr3dLossCode::DocumentUnitsUnreadable.matches(note)),
                "{raw}"
            );
        }
        ctx.finish_session().unwrap();
    }

    #[test]
    fn an_undecodable_material_row_is_not_a_missing_row() {
        use crate::material::MaterialTable;

        let database = sqlite_db_with_tables(&[TableData {
            name: "MaterialInstances",
            sql: "CREATE TABLE MaterialInstances(InstanceID INTEGER, DefinitionID INTEGER, Properties BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Int(7), Field::Int(1), Field::Blob(b"{}")])],
        }]);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, root) = DecodeContext::from_root_bytes(&database, &arena, &policy).unwrap();
        let db = SqliteDb::open(root, &ctx).unwrap();
        let materials = MaterialTable::load(&db).unwrap();

        assert!(matches!(
            materials.get(7),
            Some(crate::material::MaterialRow::Undecoded)
        ));
        assert!(materials.get(8).is_none());
        assert_eq!(materials.unparsed_instances(), 1);
        ctx.finish_session().unwrap();
    }

    #[test]
    fn binds_body_items_to_fallback_imported_body_without_overwriting_transform() {
        use super::{mat4_meters_to_transform, BodyItem, FolderRecord, WorkspaceItems};
        use crate::material::MaterialColor;

        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let body_id = ir.geometry.bodies[0].id.clone();
        ir.geometry.bodies[0].name = None;
        ir.geometry.bodies[0].transform = mat4_meters_to_transform(&[
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.05, 0.0, 0.0, 1.0,
        ]);
        let mut ws = WorkspaceItems::default();
        ws.folders.push(FolderRecord {
            id: "f1".to_owned(),
            name: "Imported".to_owned(),
            parent_id: None,
            hidden: false,
            order: 0,
        });
        ws.body_items_by_partition.insert(
            200,
            BodyItem {
                name: Some("Imported Block".to_owned()),
                visible: Some(false),
                folder_id: Some("f1".to_owned()),
                color: Some(MaterialColor::Rgba {
                    r: 0xff,
                    g: 0x00,
                    b: 0xff,
                    a: 0xff,
                }),
                material_instance_id: Some(10),
                unbaked_transform: [
                    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.99, 0.0, 0.0, 1.0,
                ],
                import_body_id: Some(5),
            },
        );
        let sources = vec![BodySourceRef {
            body_id,
            partition_id: None,
            instance_tag: None,
            shape_id: None,
            import_body_id: Some(5),
            faces: Vec::new(),
        }];
        let mut losses = Vec::new();
        apply_to_ir(&ws, &sources, &mut ir, &mut losses).unwrap();
        assert_eq!(
            ir.geometry.bodies[0].name.as_deref(),
            Some("Imported Block")
        );
        assert_eq!(ir.geometry.bodies[0].visible, Some(false));
        assert_eq!(
            ir.geometry.bodies[0].color,
            Some(Color::from_rgba8(0xff, 0x00, 0xff, 0xff))
        );
        assert_eq!(ir.model.presentation_layers[0].items.len(), 1);
        let xf = ir.geometry.bodies[0].transform.unwrap();
        assert!((xf.rows()[0][3] - 50.0).abs() < 1e-9);
        assert!(losses
            .iter()
            .all(|note| !Shapr3dLossCode::ItemPlacementAssumed.matches(note)));
    }

    #[test]
    fn reports_baked_modeler_effects_placeholder_material_and_folder_anomalies() {
        let key_imp = mp_bytes(|b| write_call_key(b, 10, 0));
        let eff_imp = mp_bytes(|b| {
            test_encode::write_array_len(b, 4);
            test_encode::write_array_len(b, 1);
            test_encode::write_array_len(b, 2);
            test_encode::write_i64(b, 101);
            test_encode::write_i64(b, i64::from(i32::MAX));
            test_encode::write_array_len(b, 0);
            test_encode::write_array_len(b, 1);
            test_encode::write_array_len(b, 5);
            test_encode::write_i64(b, 0);
            test_encode::write_array_len(b, 1);
            test_encode::write_bool(b, false);
            test_encode::write_array_len(b, 1);
            test_encode::write_bool(b, true);
            test_encode::write_array_len(b, 1);
            test_encode::write_i64(b, i64::from(i32::MAX));
            test_encode::write_array_len(b, 1);
            test_encode::write_i64(b, 2);
            test_encode::write_i64(b, 0);
        });
        let db_bytes = sqlite_db_with_tables(&[
            TableData {
                name: "HistoryTreeNodes",
                sql: "CREATE TABLE HistoryTreeNodes(HistoryTreeNodeID INTEGER PRIMARY KEY, HistoryTreeNodeType INTEGER, Properties BLOB)",
                without_rowid: false,
                rows: vec![
                    (1, vec![Field::Int(1), Field::Int(0), Field::Text(r#"{"children":[10]}"#)]),
                    (10, vec![Field::Int(10), Field::Int(2), Field::Text(r#"{"functionName":"MaterializeImportedBodies","stepName":"Import"}"#)]),
                ],
            },
            TableData {
                name: "HistoryNames",
                sql: "CREATE TABLE HistoryNames(NameID INTEGER PRIMARY KEY, Type INTEGER, Data BLOB, Version INTEGER)",
                without_rowid: false,
                rows: vec![
                    (1, vec![Field::Int(1), Field::Int(11), Field::Text(r#"{"bodyID":5,"identifier":null}"#), Field::Int(37)]),
                    (2, vec![Field::Int(2), Field::Int(0), Field::Text(r#"{"callKey":{"nodeID":10,"entropy":[0]},"qualifier":4,"sourceTopologyNames":[1]}"#), Field::Int(37)]),
                    (3, vec![Field::Int(3), Field::Int(18), Field::Text(r#"{"callKey":{"nodeID":10,"entropy":[0]},"nameToAnchor":2}"#), Field::Int(37)]),
                ],
            },
            TableData {
                name: "ModelerEffects",
                sql: "CREATE TABLE ModelerEffects(CallKey BLOB, Effects BLOB)",
                without_rowid: false,
                rows: vec![(1, vec![Field::Blob(&key_imp), Field::Blob(&eff_imp)])],
            },
            TableData {
                name: "MaterialInstances",
                sql: "CREATE TABLE MaterialInstances(InstanceID INTEGER PRIMARY KEY, DefinitionID INTEGER, Properties BLOB)",
                without_rowid: false,
                rows: vec![(12, vec![Field::Int(12), Field::Int(118), Field::Text(r#"{"baseColor":3405691582}"#)])],
            },
            TableData {
                name: "Metadata",
                sql: "CREATE TABLE Metadata(MetadataID INTEGER PRIMARY KEY, MetadataTypeID INTEGER, Data TEXT)",
                without_rowid: false,
                rows: vec![(106, vec![Field::Int(106), Field::Int(2), Field::Text("12")])],
            },
            TableData {
                name: "MetadataAssignments",
                sql: "CREATE TABLE MetadataAssignments(NameID INTEGER, MetadataID INTEGER)",
                without_rowid: false,
                rows: vec![(1, vec![Field::Int(3), Field::Int(106)])],
            },
            TableData {
                name: "Folders",
                sql: "CREATE TABLE Folders(FolderID TEXT, FolderName TEXT, Hidden INTEGER, FolderElements BLOB)",
                without_rowid: false,
                rows: vec![(1, vec![Field::Text("a"), Field::Text("NotRoot"), Field::Int(0), Field::Text(r#"{"elements":[]}"#)])],
            },
        ]);

        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&db_bytes, &arena, &DecodePolicy::default()).unwrap();
        let db = SqliteDb::open(root, &ctx).unwrap();
        let ws = read_items(&db, &BTreeMap::new());
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let body_id = ir.geometry.bodies[0].id.clone();
        ir.geometry.bodies[0].name = None;
        let existing = Color::from_rgba8(0x20, 0x40, 0x60, 0xff);
        ir.geometry.bodies[0].color = Some(existing);
        let mut losses = Vec::new();
        apply_to_ir(
            &ws,
            &[BodySourceRef {
                body_id,
                partition_id: Some(101),
                instance_tag: Some(101),
                shape_id: None,
                import_body_id: Some(5),
                faces: Vec::new(),
            }],
            &mut ir,
            &mut losses,
        )
        .unwrap();
        assert_eq!(ir.geometry.bodies[0].transform, None);
        assert_eq!(ir.geometry.bodies[0].color, Some(existing));
        assert!(losses
            .iter()
            .any(|note| Shapr3dLossCode::MaterialDefinitionUnresolved.matches(note)));
        assert!(losses
            .iter()
            .any(|note| Shapr3dLossCode::FolderStructureNoncanonical.matches(note)));
        assert!(!losses
            .iter()
            .any(|note| Shapr3dLossCode::ItemPlacementAssumed.matches(note)));
        ctx.finish_session().unwrap();
    }

    #[test]
    fn filters_empty_names_and_reports_missing_face_material_and_invalid_folder_json() {
        let db_bytes = sqlite_db_with_tables(&[
            TableData {
                name: "HistoryTreeNodes",
                sql: "CREATE TABLE HistoryTreeNodes(HistoryTreeNodeID INTEGER PRIMARY KEY, HistoryTreeNodeType INTEGER, Properties BLOB)",
                without_rowid: false,
                rows: vec![
                    (1, vec![Field::Int(1), Field::Int(0), Field::Text(r#"{"children":[10]}"#)]),
                    (10, vec![Field::Int(10), Field::Int(2), Field::Text(r#"{"functionName":"MaterializeImportedBodies","stepName":"Import"}"#)]),
                ],
            },
            TableData {
                name: "HistoryNames",
                sql: "CREATE TABLE HistoryNames(NameID INTEGER PRIMARY KEY, Type INTEGER, Data BLOB, Version INTEGER)",
                without_rowid: false,
                rows: vec![
                    (1, vec![Field::Int(1), Field::Int(11), Field::Text(r#"{"bodyID":5,"identifier":null}"#), Field::Int(37)]),
                    (2, vec![Field::Int(2), Field::Int(18), Field::Text(r#"{"callKey":{"nodeID":10,"entropy":[0]},"nameToAnchor":1}"#), Field::Int(37)]),
                    (3, vec![Field::Int(3), Field::Int(11), Field::Text(r#"{"bodyID":5,"identifier":99}"#), Field::Int(37)]),
                    (4, vec![Field::Int(4), Field::Int(18), Field::Text(r#"{"callKey":{"nodeID":10,"entropy":[0]},"nameToAnchor":3}"#), Field::Int(37)]),
                ],
            },
            TableData {
                name: "ModelerEffects",
                sql: "CREATE TABLE ModelerEffects(CallKey BLOB, Effects BLOB)",
                without_rowid: false,
                rows: vec![(
                    1,
                    vec![
                        Field::Blob(&[0x92, 10, 0x91, 0]),
                        Field::Blob(&[
                            0x94, 0x91, 0x92, 0x65, 1, 0x90, 0x91, 0x95, 0, 0x91, 0xc2, 0x91,
                            0xc3, 0x91, 1, 0x91, 1, 0,
                        ]),
                    ],
                )],
            },
            TableData {
                name: "Metadata",
                sql: "CREATE TABLE Metadata(MetadataID INTEGER PRIMARY KEY, MetadataTypeID INTEGER, Data TEXT)",
                without_rowid: false,
                rows: vec![
                    (100, vec![Field::Int(100), Field::Int(0), Field::Text("")]),
                    (101, vec![Field::Int(101), Field::Int(2), Field::Text("777")]),
                ],
            },
            TableData {
                name: "MetadataAssignments",
                sql: "CREATE TABLE MetadataAssignments(NameID INTEGER, MetadataID INTEGER)",
                without_rowid: false,
                rows: vec![
                    (1, vec![Field::Int(2), Field::Int(100)]),
                    (2, vec![Field::Int(4), Field::Int(101)]),
                ],
            },
            TableData {
                name: "HistoryFolders",
                sql: "CREATE TABLE HistoryFolders(FolderID TEXT, FolderName TEXT, Hidden INTEGER, NamedChildren BLOB)",
                without_rowid: false,
                rows: vec![(
                    1,
                    vec![
                        Field::Text("root"),
                        Field::Text("root"),
                        Field::Int(0),
                        Field::Text("{invalid-json"),
                    ],
                )],
            },
        ]);
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&db_bytes, &arena, &DecodePolicy::default()).unwrap();
        let db = SqliteDb::open(root, &ctx).unwrap();
        let ws = read_items(&db, &BTreeMap::new());
        assert_eq!(ws.unnamed_bodies, 1);
        assert_eq!(ws.missing_face_materials, 1);
        assert_eq!(ws.folder_issues, 1);
        assert_eq!(
            ws.body_items_by_partition
                .get(&101)
                .and_then(|b| b.name.as_deref()),
            None
        );
        let mut ir = cadmpeg_ir::CadIr::empty();
        let mut losses = Vec::new();
        apply_to_ir(&ws, &[], &mut ir, &mut losses).unwrap();
        assert!(losses
            .iter()
            .any(|n| Shapr3dLossCode::ItemNameUnresolved.matches(n)));
        assert!(losses
            .iter()
            .any(|n| Shapr3dLossCode::MaterialFaceUnresolved.matches(n)));
        assert!(losses
            .iter()
            .any(|n| Shapr3dLossCode::FolderStructureNoncanonical.matches(n)));
        ctx.finish_session().unwrap();
    }

    #[test]
    fn non_object_document_unit_json_reports_unreadable() {
        for raw in [
            r#"{"WorkspaceKey":"not-an-object"}"#,
            r#"{"WorkspaceKey":null}"#,
            r#"{"WorkspaceKey":42}"#,
            "[]",
            r#""text""#,
        ] {
            let mut settings = BTreeMap::new();
            settings.insert("UISerialization".to_owned(), raw.to_owned());
            let (unit, unread) = super::parse_document_units(&settings);
            assert!(unit.is_none(), "{raw}");
            assert!(unread, "{raw} must report unreadable");
        }
        let mut absent = BTreeMap::new();
        absent.insert("UISerialization".to_owned(), r#"{}"#.to_owned());
        assert_eq!(super::parse_document_units(&absent), (None, false));
        absent.insert(
            "UISerialization".to_owned(),
            r#"{"WorkspaceKey":{}}"#.to_owned(),
        );
        assert_eq!(super::parse_document_units(&absent), (None, false));
        absent.insert("UISerialization".to_owned(), String::new());
        assert_eq!(super::parse_document_units(&absent), (None, false));
    }
}
