// SPDX-License-Identifier: Apache-2.0
//! `HistoryNames` chain resolution, deduplication, and cached call records
//! (`ModelerEffects` and `PersistedCalls`).
//!
//! This module contains no item, folder, or material logic so history and item
//! decoding can share the same name graph and call replay.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::CodecError;
use serde_json::Value as JsonValue;

use crate::msgpack::{self, MsgPackValue};
use crate::sqlite::{ScanOutcome, SqliteDb};

// resource-cap: MAX_DEDUP_PASSES = 1
const MAX_DEDUP_PASSES: usize = 64;
// resource-cap: MAX_WRAP_DEPTH = 1
const MAX_WRAP_DEPTH: usize = 32;
// resource-cap: MAX_TREE_DEPTH = 1
const MAX_TREE_DEPTH: usize = 256;

const NAME_REF_KEYS: &[&str] = &[
    "sourceTopologyNames",
    "originalEdgeOrCurve",
    "filling",
    "originals",
    "neighborFaceOriginals0",
    "neighborFaceOriginals1",
    "weakName",
    "edgeNames",
    "faceNames",
    "corners",
    "unsortedEdges",
    "parentBodyName",
    "originalFace",
    "nextFinEdge",
    "prevFinEdge",
    "nameToAnchor",
    "wrappedName",
];

pub(crate) const BODY_QUALIFIER: i64 = 4;
const IDENTITY_TOL: f64 = 1e-12;
const RIGID_ROW_TOL: f64 = 1e-9;
const ORTHO_TOL: f64 = 1e-5;
const DET_TOL: f64 = 1e-5;
pub(crate) const SELF_TAG_LEGACY: i64 = 2_147_483_647;
pub(crate) const SELF_TAG_MODERN: i64 = 0;
const DELETED_MARK: i64 = -1;

pub(crate) const IDENTITY_MAT4: [f64; 16] = [
    1.0, 0.0, 0.0, 0.0, //
    0.0, 1.0, 0.0, 0.0, //
    0.0, 0.0, 1.0, 0.0, //
    0.0, 0.0, 0.0, 1.0,
];

/// One row from `HistoryNames`.
#[derive(Debug, Clone)]
pub(crate) struct HistoryName {
    #[cfg(test)]
    pub(crate) id: i64,
    pub(crate) kind: i64,
    #[cfg(test)]
    pub(crate) version: Option<i64>,
    pub(crate) data: JsonValue,
}

type StepNameEntries = Vec<(Vec<i64>, i64)>;

/// Canonicalized `HistoryNames` table with optional `HistoryNameAnchoringPoints`.
#[derive(Debug, Default)]
pub(crate) struct HistoryNameTable {
    rows: HashMap<i64, HistoryName>,
    canonical_of: HashMap<i64, i64>,
    anchors: BTreeMap<i64, i64>,
    names_by_step: HashMap<(i64, i64), StepNameEntries>,
    import_body_names: HashMap<i64, i64>,
    duplicate_count: usize,
    scan_capped: bool,
}

impl HistoryNameTable {
    pub(crate) fn load(db: &SqliteDb<'_>) -> Result<Self, CodecError> {
        let mut table = Self::default();
        if !db.has_table("HistoryNames") {
            return Ok(table);
        }

        let mut raw_rows: Vec<(i64, i64, Option<i64>, String)> = Vec::new();
        let outcome = db.scan_table("HistoryNames", |row| {
            let Some(id) = row.get_i64("NameID") else {
                return Ok(());
            };
            let Some(kind) = row.get_i64("Type") else {
                return Ok(());
            };
            let version = row.get_i64("Version");
            let text = row.get_text("Data").unwrap_or_default();
            raw_rows.push((id, kind, version, text));
            Ok(())
        })?;
        table.scan_capped |= outcome == ScanOutcome::Capped;

        if db.has_table("HistoryNameAnchoringPoints") {
            let anchor_outcome = db.scan_table("HistoryNameAnchoringPoints", |row| {
                if let (Some(name_id), Some(node_id)) = (
                    row.get_i64("AnchoredNameID"),
                    row.get_i64("HistoryTreeNodeID"),
                ) {
                    table.anchors.insert(name_id, node_id);
                }
                Ok(())
            })?;
            table.scan_capped |= anchor_outcome == ScanOutcome::Capped;
        }

        raw_rows.sort_by_key(|(id, _, _, _)| *id);
        table.deduplicate(&mut raw_rows)?;

        for (id, kind, version, text) in raw_rows {
            #[cfg(not(test))]
            // discarded-value: HistoryName.version is retained only in test builds until history reads it
            let _ = version;
            let data = serde_json::from_str::<JsonValue>(&text).unwrap_or(JsonValue::Null);
            if kind == 0 {
                if let Some(qualifier) = data.get("qualifier").and_then(JsonValue::as_i64) {
                    if matches!(qualifier, 0..=2 | BODY_QUALIFIER) {
                        if let Some(node_id) = data
                            .get("callKey")
                            .and_then(|key| key.get("nodeID"))
                            .and_then(JsonValue::as_i64)
                        {
                            let entropy = json_i64_list(
                                data.get("callKey").and_then(|key| key.get("entropy")),
                            );
                            table
                                .names_by_step
                                .entry((node_id, qualifier))
                                .or_default()
                                .push((entropy, id));
                        }
                    }
                }
            }
            if kind == 11 {
                let is_body = match data.get("identifier") {
                    Some(JsonValue::Null) | None => true,
                    Some(_) => false,
                };
                if is_body {
                    if let Some(body_id) = data.get("bodyID").and_then(JsonValue::as_i64) {
                        table.import_body_names.insert(body_id, id);
                    }
                }
            }
            table.rows.insert(
                id,
                HistoryName {
                    #[cfg(test)]
                    id,
                    kind,
                    #[cfg(test)]
                    version,
                    data,
                },
            );
        }

        Ok(table)
    }

    fn deduplicate(
        &mut self,
        rows: &mut Vec<(i64, i64, Option<i64>, String)>,
    ) -> Result<(), CodecError> {
        for _ in 0..MAX_DEDUP_PASSES {
            let mut merged: HashMap<i64, i64> = HashMap::new();
            {
                let mut first: HashMap<(i64, &str), i64> = HashMap::with_capacity(rows.len());
                for (id, kind, _, text) in rows.iter() {
                    let lowest = *first.entry((*kind, text.as_str())).or_insert(*id);
                    if lowest != *id {
                        merged.insert(*id, lowest);
                    }
                }
            }
            if merged.is_empty() {
                break;
            }
            self.duplicate_count = self
                .duplicate_count
                .checked_add(merged.len())
                .ok_or_else(|| CodecError::malformed("HistoryNames duplicate count overflow"))?;
            rows.retain(|(id, _, _, _)| !merged.contains_key(id));
            for (_, _, _, text) in rows.iter_mut() {
                let Ok(mut value) = serde_json::from_str::<JsonValue>(text) else {
                    continue;
                };
                if rewrite_name_refs(&mut value, &merged, false) {
                    *text = value.to_string();
                }
            }
            for target in self.canonical_of.values_mut() {
                if let Some(&mapped) = merged.get(target) {
                    *target = mapped;
                }
            }
            self.canonical_of.extend(merged);
        }
        Ok(())
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub(crate) fn scan_capped(&self) -> bool {
        self.scan_capped
    }

    #[cfg(test)]
    pub(crate) fn duplicate_count(&self) -> usize {
        self.duplicate_count
    }

    pub(crate) fn canonical(&self, id: i64) -> i64 {
        self.canonical_of.get(&id).copied().unwrap_or(id)
    }

    pub(crate) fn get(&self, id: i64) -> Option<&HistoryName> {
        let canon = self.canonical(id);
        self.rows.get(&canon)
    }

    #[cfg(test)]
    pub(crate) fn anchor_step(&self, name_id: i64) -> Option<i64> {
        let canon = self.canonical(name_id);
        self.anchors.get(&canon).copied()
    }

    #[cfg(test)]
    pub(crate) fn anchoring_points(&self) -> &BTreeMap<i64, i64> {
        &self.anchors
    }

    /// Follow a `Type = 18` anchored name to its `nameToAnchor` target.
    pub(crate) fn anchor_target(&self, name_id: i64) -> Option<i64> {
        let row = self.get(name_id)?;
        if row.kind != 18 {
            return None;
        }
        let target = row.data.get("nameToAnchor")?.as_i64()?;
        Some(self.canonical(target))
    }

    /// Unwrap zero or more `Type = 19` (`wrappedName`) wrappers.
    pub(crate) fn unwrap_wrappers(&self, name_id: i64) -> i64 {
        let mut current = self.canonical(name_id);
        let mut seen = BTreeSet::new();
        for _ in 0..MAX_WRAP_DEPTH {
            if !seen.insert(current) {
                break;
            }
            let Some(row) = self.rows.get(&current) else {
                break;
            };
            if row.kind != 19 {
                break;
            }
            let Some(next) = row.data.get("wrappedName").and_then(JsonValue::as_i64) else {
                break;
            };
            current = self.canonical(next);
        }
        current
    }

    /// Return `(canonical_type11_id, imported_body_id)` when `name_id` identifies an
    /// imported whole body, either via `Type 0 (qualifier=4, sourceTopologyNames=[t11])`
    /// or directly via `Type 11 (identifier: null | absent)`.
    pub(crate) fn unwrap_import_body_name(&self, name_id: i64) -> Option<(i64, i64)> {
        let unwrapped = self.unwrap_wrappers(name_id);
        let row = self.rows.get(&unwrapped)?;
        let candidate = if row.kind == 0
            && row.data.get("qualifier").and_then(JsonValue::as_i64) == Some(BODY_QUALIFIER)
        {
            let [src] = row.data.get("sourceTopologyNames")?.as_array()?.as_slice() else {
                return None;
            };
            self.canonical(src.as_i64()?)
        } else {
            unwrapped
        };
        let target = self.rows.get(&candidate)?;
        if target.kind != 11 {
            return None;
        }
        match target.data.get("identifier") {
            Some(JsonValue::Null) | None => {
                let body_id = target.data.get("bodyID")?.as_i64()?;
                Some((candidate, body_id))
            }
            Some(_) => None,
        }
    }

    /// Return `(imported_body_id, identifier)` for an imported body (`None`) or
    /// imported face, edge, or vertex (`Some(node_id)`).
    #[cfg(test)]
    pub(crate) fn unwrap_import_topology_name(&self, name_id: i64) -> Option<(i64, Option<i64>)> {
        let unwrapped = self.unwrap_wrappers(name_id);
        let row = self.rows.get(&unwrapped)?;
        let candidate = if row.kind == 0 {
            let [src] = row.data.get("sourceTopologyNames")?.as_array()?.as_slice() else {
                return None;
            };
            self.canonical(src.as_i64()?)
        } else {
            unwrapped
        };
        let target = self.rows.get(&candidate)?;
        if target.kind != 11 {
            return None;
        }
        let body_id = target.data.get("bodyID")?.as_i64()?;
        let ident = match target.data.get("identifier") {
            Some(JsonValue::Null) | None => None,
            Some(val) => Some(val.as_i64()?),
        };
        Some((body_id, ident))
    }

    /// Return `(imported_body_id, face_identifier)` when `name_id` identifies an
    /// imported face via `Type 0 (qualifier!=4, sourceTopologyNames=[t11])` or
    /// directly via `Type 11 (identifier: int)`.
    pub(crate) fn unwrap_import_face_name(&self, name_id: i64) -> Option<(i64, i64)> {
        let unwrapped = self.unwrap_wrappers(name_id);
        let row = self.rows.get(&unwrapped)?;
        let candidate = if row.kind == 0
            && row.data.get("qualifier").and_then(JsonValue::as_i64) != Some(BODY_QUALIFIER)
        {
            let [src] = row.data.get("sourceTopologyNames")?.as_array()?.as_slice() else {
                return None;
            };
            self.canonical(src.as_i64()?)
        } else {
            unwrapped
        };
        let target = self.rows.get(&candidate)?;
        if target.kind != 11 {
            return None;
        }
        let face_id = target.data.get("identifier")?.as_i64()?;
        let body_id = target.data.get("bodyID")?.as_i64()?;
        Some((body_id, face_id))
    }

    pub(crate) fn import_body_name_id(&self, imported_body_id: i64) -> Option<i64> {
        self.import_body_names.get(&imported_body_id).copied()
    }

    /// Canonicalize a single body name ID: imported `Type 0 -> Type 11` bodies normalize
    /// to their `Type 11` name ID so both direct and wrapped references compare equal.
    pub(crate) fn normalize_body_name(&self, name_id: i64) -> i64 {
        if let Some((t11_id, _)) = self.unwrap_import_body_name(name_id) {
            return t11_id;
        }
        self.canonical(name_id)
    }

    /// Return all canonical `Type 0` names created by `node_id` with
    /// `qualifier` whose `callKey.entropy` starts with `entropy_prefix`.
    pub(crate) fn names_for_step_and_qualifier(
        &self,
        node_id: i64,
        qualifier: i64,
        entropy_prefix: &[i64],
    ) -> Vec<i64> {
        let Some(entries) = self.names_by_step.get(&(node_id, qualifier)) else {
            return Vec::new();
        };
        entries
            .iter()
            .filter(|(entropy, _)| entropy.starts_with(entropy_prefix))
            .map(|(_, id)| {
                if qualifier == BODY_QUALIFIER {
                    self.normalize_body_name(*id)
                } else {
                    self.canonical(*id)
                }
            })
            .collect()
    }

    /// Return all canonical `Type 0 (qualifier=4)` body names created by `node_id`
    /// whose `callKey.entropy` starts with `entropy_prefix`.
    pub(crate) fn body_names_for_step(&self, node_id: i64, entropy_prefix: &[i64]) -> Vec<i64> {
        self.names_for_step_and_qualifier(node_id, BODY_QUALIFIER, entropy_prefix)
    }

    /// Resolve a target name (after `Type 18`) into the set(s) of canonical body
    /// name IDs it denotes. Returns an empty vector for face or non-body names.
    pub(crate) fn resolve_body_targets(&self, target_name_id: i64) -> Vec<BTreeSet<i64>> {
        let mut current = self.unwrap_wrappers(target_name_id);
        let Some(mut row) = self.rows.get(&current) else {
            return Vec::new();
        };
        if row.kind == 8 {
            let Some(weak) = row.data.get("weakName").and_then(JsonValue::as_i64) else {
                return Vec::new();
            };
            current = self.unwrap_wrappers(weak);
            let Some(next) = self.rows.get(&current) else {
                return Vec::new();
            };
            row = next;
        }
        match row.kind {
            1 => {
                if row.data.get("qualifier").and_then(JsonValue::as_i64) != Some(BODY_QUALIFIER) {
                    return Vec::new();
                }
                let Some(prefix_obj) = row.data.get("callKeyPrefix") else {
                    return Vec::new();
                };
                let Some(step_id) = prefix_obj.get("nodeID").and_then(JsonValue::as_i64) else {
                    return Vec::new();
                };
                let prefix = json_i64_list(prefix_obj.get("entropyPrefix"));
                self.body_names_for_step(step_id, &prefix)
                    .into_iter()
                    .map(|id| BTreeSet::from([id]))
                    .collect()
            }
            5 => {
                let originals = json_i64_list(row.data.get("originals"));
                if originals.is_empty() {
                    return Vec::new();
                }
                let set: BTreeSet<i64> = originals
                    .into_iter()
                    .map(|id| self.normalize_body_name(id))
                    .collect();
                vec![set]
            }
            0 => {
                if row.data.get("qualifier").and_then(JsonValue::as_i64) != Some(BODY_QUALIFIER) {
                    return Vec::new();
                }
                vec![BTreeSet::from([self.normalize_body_name(current)])]
            }
            11 => {
                if self.unwrap_import_body_name(current).is_some() {
                    vec![BTreeSet::from([current])]
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        }
    }
}

fn json_i64_list(value: Option<&JsonValue>) -> Vec<i64> {
    value
        .and_then(JsonValue::as_array)
        .map(|items| items.iter().filter_map(JsonValue::as_i64).collect())
        .unwrap_or_default()
}

fn rewrite_name_refs(value: &mut JsonValue, merged: &HashMap<i64, i64>, in_ref: bool) -> bool {
    match value {
        JsonValue::Object(map) => {
            let mut changed = false;
            for (key, child) in map.iter_mut() {
                let follow = NAME_REF_KEYS.contains(&key.as_str()) && !child.is_object();
                changed |= rewrite_name_refs(child, merged, follow);
            }
            changed
        }
        JsonValue::Array(items) => {
            let mut changed = false;
            for item in items.iter_mut() {
                changed |= rewrite_name_refs(item, merged, in_ref);
            }
            changed
        }
        JsonValue::Number(num) if in_ref => {
            if let Some(&mapped) = num.as_i64().and_then(|id| merged.get(&id)) {
                *value = JsonValue::from(mapped);
                true
            } else {
                false
            }
        }
        _ => false,
    }
}

/// Key identifying one cached modeling call.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct CallKey {
    pub(crate) node_id: i64,
    pub(crate) indices: Vec<i64>,
}

/// Layout family of cached modeling call records.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CallKind {
    #[default]
    None,
    ModelerEffects,
    PersistedCalls3,
    PersistedCalls5,
    PersistedCalls6,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TouchState {
    Changed,
    UsedUp,
    Kept,
}

/// Origin, normal, and in-plane reference direction frame (metres).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PlaneFrame {
    pub(crate) origin: [f64; 3],
    pub(crate) normal: [f64; 3],
    pub(crate) u_dir: [f64; 3],
}

/// One partition record from `ModelerEffects` or 3-slot `PersistedCalls`.
#[derive(Debug, Clone)]
pub(crate) struct LegacyEffectEntry {
    pub(crate) partition_id: i64,
    pub(crate) mark: i64,
    pub(crate) consumed: bool,
    pub(crate) tags: Vec<i64>,
    pub(crate) name_ids: Vec<i64>,
}

#[derive(Debug, Clone)]
pub(crate) struct CallTouched {
    pub(crate) tag: i64,
    pub(crate) partition_id: i64,
    pub(crate) state: TouchState,
    pub(crate) own_body_name: Option<i64>,
    pub(crate) joined_tags: Vec<i64>,
    pub(crate) tags: Vec<i64>,
    pub(crate) name_ids: Vec<i64>,
}

#[derive(Debug, Clone)]
pub(crate) struct CallCreated {
    pub(crate) first_id: i64,
    pub(crate) partition_id: i64,
    #[cfg(test)]
    pub(crate) field2: Option<i64>,
    pub(crate) tag: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct CallForked {
    pub(crate) tag: i64,
    pub(crate) new_partition_id: i64,
}

#[derive(Debug, Clone)]
pub(crate) enum PlacementOp {
    Copy { tag: i64, from_tag: i64 },
    Move { tag: i64, matrix: [f64; 16] },
    Remove { tag: i64 },
}

/// One decoded call record from `ModelerEffects` or `PersistedCalls`.
#[derive(Debug, Clone)]
pub(crate) struct CallRecord {
    pub(crate) key: CallKey,
    pub(crate) op_name: Option<String>,
    pub(crate) kind: CallKind,
    pub(crate) slot1_frame: Option<PlaneFrame>,
    pub(crate) frames: Vec<PlaneFrame>,
    pub(crate) partitions: Vec<(i64, i64)>,
    pub(crate) partition_states: Vec<(i64, TouchState)>,
    pub(crate) record_first_names: Vec<(i64, i64)>,
    pub(crate) record_entries: Vec<LegacyEffectEntry>,
    pub(crate) touched: Vec<CallTouched>,
    pub(crate) created: Vec<CallCreated>,
    pub(crate) forked: Vec<CallForked>,
    pub(crate) placements: Vec<PlacementOp>,
    pub(crate) complete_tags: bool,
}

/// All call records ordered by `HistoryTreeNodes` pre-order DFS.
#[derive(Debug, Default)]
pub(crate) struct CallTable {
    pub(crate) kind: CallKind,
    pub(crate) records: Vec<CallRecord>,
    #[cfg(test)]
    pub(crate) step_ops: BTreeMap<i64, String>,
    #[cfg(test)]
    pub(crate) step_names: BTreeMap<i64, String>,
    pub(crate) import_transforms: BTreeMap<i64, [f64; 16]>,
    pub(crate) scan_capped: bool,
}

impl CallTable {
    /// Final set of partition identifiers removed or consumed according to the
    /// ordered cached call records.
    pub(crate) fn removed_partitions(&self) -> BTreeSet<i64> {
        let mut removed = BTreeSet::new();
        for rec in &self.records {
            match rec.kind {
                CallKind::ModelerEffects => {
                    for &(pid, mark) in &rec.partitions {
                        if mark == DELETED_MARK {
                            removed.insert(pid);
                        } else {
                            removed.remove(&pid);
                        }
                    }
                }
                CallKind::PersistedCalls3 => {
                    for &(pid, mark) in &rec.partitions {
                        if mark == DELETED_MARK {
                            removed.insert(pid);
                        } else {
                            removed.remove(&pid);
                        }
                    }
                    for entry in &rec.record_entries {
                        if entry.consumed {
                            removed.insert(entry.partition_id);
                        }
                    }
                }
                CallKind::PersistedCalls5 | CallKind::PersistedCalls6 => {
                    for &(pid, state) in &rec.partition_states {
                        match state {
                            TouchState::UsedUp => {
                                removed.insert(pid);
                            }
                            TouchState::Changed => {
                                removed.remove(&pid);
                            }
                            TouchState::Kept => {}
                        }
                    }
                }
                CallKind::None | CallKind::Other => {}
            }
        }
        removed
    }

    #[cfg(test)]
    pub(crate) const fn self_tag(&self) -> Option<i64> {
        match self.kind {
            CallKind::ModelerEffects | CallKind::PersistedCalls3 => Some(SELF_TAG_LEGACY),
            CallKind::PersistedCalls5 | CallKind::PersistedCalls6 => Some(SELF_TAG_MODERN),
            CallKind::None | CallKind::Other => None,
        }
    }
}

/// Replayed live body instance produced by [`replay_instances`].
#[derive(Debug, Clone)]
pub(crate) struct BodyInstance {
    #[cfg(test)]
    pub(crate) tag: i64,
    pub(crate) partition_id: i64,
    pub(crate) import_body_id: Option<i64>,
    pub(crate) made_of: BTreeSet<i64>,
    /// Unbaked column-major 4x4 transform in meters (`IDENTITY_MAT4` when baked or unchanged).
    pub(crate) motion: [f64; 16],
    pub(crate) copied_by: Option<i64>,
    pub(crate) placement_baked: bool,
}

#[derive(Debug, Default)]
pub(crate) struct ReplayResult {
    #[cfg(test)]
    pub(crate) kind: CallKind,
    pub(crate) complete: bool,
    pub(crate) instances: BTreeMap<i64, BodyInstance>,
    pub(crate) deleted_partitions: BTreeSet<i64>,
}

type StepOrder = (Vec<i64>, BTreeMap<i64, String>, BTreeMap<i64, String>, bool);

struct TreeNodeRow {
    node_type: i64,
    children: Vec<i64>,
    step_name: Option<String>,
    op_name: Option<String>,
}

/// Read `HistoryTreeNodes` step traversal order, display names, and operation names
/// (supporting both JSON and `MessagePack` encodings).
pub(crate) fn read_step_order(db: &SqliteDb<'_>) -> Result<StepOrder, CodecError> {
    let mut order = Vec::new();
    let mut ops = BTreeMap::new();
    let mut display_names = BTreeMap::new();
    if !db.has_table("HistoryTreeNodes") {
        return Ok((order, ops, display_names, false));
    }
    let mut nodes: BTreeMap<i64, TreeNodeRow> = BTreeMap::new();
    let mut root_id = None;
    let outcome = db.scan_table("HistoryTreeNodes", |row| {
        let Some(node_id) = row.get_i64("HistoryTreeNodeID") else {
            return Ok(());
        };
        let Some(node_type) = row.get_i64("HistoryTreeNodeType") else {
            return Ok(());
        };
        let Some(bytes) = row.get_bytes("Properties") else {
            return Ok(());
        };
        let (children, step_name, op_name) = parse_tree_node(node_type, bytes);
        if node_type == 0 {
            root_id = Some(node_id);
        }
        nodes.insert(
            node_id,
            TreeNodeRow {
                node_type,
                children,
                step_name,
                op_name,
            },
        );
        Ok(())
    })?;

    if let Some(root) = root_id {
        let mut stack = vec![(root, 0_usize)];
        let mut seen = BTreeSet::new();
        while let Some((node_id, depth)) = stack.pop() {
            if depth > MAX_TREE_DEPTH || !seen.insert(node_id) {
                continue;
            }
            let Some(node) = nodes.get(&node_id) else {
                continue;
            };
            match node.node_type {
                0 | 7 => {
                    for &child in node.children.iter().rev() {
                        if let Some(next_depth) = depth.checked_add(1) {
                            stack.push((child, next_depth));
                        }
                    }
                }
                2 => {
                    order.push(node_id);
                    if let Some(op) = &node.op_name {
                        ops.insert(node_id, op.clone());
                    }
                    if let Some(name) = &node.step_name {
                        display_names.insert(node_id, name.clone());
                    }
                }
                _ => {}
            }
        }
    }
    Ok((order, ops, display_names, outcome == ScanOutcome::Capped))
}

fn parse_tree_node(node_type: i64, bytes: &[u8]) -> (Vec<i64>, Option<String>, Option<String>) {
    let trimmed = bytes.iter().copied().find(|b| !b.is_ascii_whitespace());
    if trimmed == Some(b'{') {
        let Ok(text) = std::str::from_utf8(bytes) else {
            return (Vec::new(), None, None);
        };
        let Ok(json) = serde_json::from_str::<JsonValue>(text) else {
            return (Vec::new(), None, None);
        };
        let children = json_i64_list(json.get("children"));
        let step_name = json
            .get("stepName")
            .and_then(JsonValue::as_str)
            .map(str::to_owned);
        let op = json
            .get("functionName")
            .and_then(JsonValue::as_str)
            .map(str::to_owned);
        return (children, step_name, op);
    }
    let Ok(value) = msgpack::decode(bytes) else {
        return (Vec::new(), None, None);
    };
    let Some(items) = value.as_array() else {
        return (Vec::new(), None, None);
    };
    match node_type {
        0 | 7 => {
            for item in items {
                if let Some(child_arr) = item.as_array() {
                    let ids: Vec<i64> = child_arr.iter().filter_map(MsgPackValue::as_i64).collect();
                    if ids.len() == child_arr.len() {
                        return (ids, None, None);
                    }
                }
            }
            (Vec::new(), None, None)
        }
        2 => {
            let mut strings = items.iter().filter_map(MsgPackValue::as_str);
            let display = strings.next().map(str::to_owned);
            let op = strings.next().map(str::to_owned);
            (Vec::new(), display, op)
        }
        _ => (Vec::new(), None, None),
    }
}

/// Read `PersistedCalls` or `ModelerEffects` in history-step DFS order.
pub(crate) fn read_calls(db: &SqliteDb<'_>) -> Result<CallTable, CodecError> {
    let (step_order, step_ops, step_names, mut scan_capped) = read_step_order(db)?;
    #[cfg(not(test))]
    // discarded-value: CallTable.step_names is retained only in test builds until history reads it
    let _ = step_names;
    let rank: HashMap<i64, usize> = step_order
        .iter()
        .enumerate()
        .map(|(idx, &node_id)| (node_id, idx))
        .collect();

    let mut import_transforms = BTreeMap::new();
    if let Some(schema) = db.table("HistoryImportedBodies") {
        if schema.has_column("Transform") {
            let outcome = db.scan_table("HistoryImportedBodies", |row| {
                if let (Some(id), Some(bytes)) =
                    (row.get_i64("ImportedBodyID"), row.get_bytes("Transform"))
                {
                    if let Ok(val) = msgpack::decode(bytes) {
                        if let Some(mat) = rigid_mat4_from_msgpack(&val) {
                            import_transforms.insert(id, mat);
                        }
                    }
                }
                Ok(())
            })?;
            scan_capped |= outcome == ScanOutcome::Capped;
        }
    }

    let mut records = Vec::new();
    let mut table_kind = CallKind::None;

    if db.table_has_rows("PersistedCalls")? {
        let outcome = db.scan_table("PersistedCalls", |row| {
            let (Some(key_bytes), Some(data_bytes)) =
                (row.get_bytes("CallKey"), row.get_bytes("CallData"))
            else {
                return Ok(());
            };
            let (Ok(key_val), Ok(data_val)) =
                (msgpack::decode(key_bytes), msgpack::decode(data_bytes))
            else {
                return Ok(());
            };
            let Some(key) = parse_call_key(&key_val) else {
                return Ok(());
            };
            let op_name = step_ops.get(&key.node_id).cloned();
            let rec = parse_persisted_call(key, op_name, &data_val);
            table_kind = merge_call_kind(table_kind, rec.kind);
            records.push(rec);
            Ok(())
        })?;
        scan_capped |= outcome == ScanOutcome::Capped;
    } else if db.table_has_rows("ModelerEffects")? {
        table_kind = CallKind::ModelerEffects;
        let outcome = db.scan_table("ModelerEffects", |row| {
            let (Some(key_bytes), Some(data_bytes)) =
                (row.get_bytes("CallKey"), row.get_bytes("Effects"))
            else {
                return Ok(());
            };
            let (Ok(key_val), Ok(data_val)) =
                (msgpack::decode(key_bytes), msgpack::decode(data_bytes))
            else {
                return Ok(());
            };
            let Some(key) = parse_call_key(&key_val) else {
                return Ok(());
            };
            let op_name = step_ops.get(&key.node_id).cloned();
            records.push(parse_modeler_effects(key, op_name, &data_val));
            Ok(())
        })?;
        scan_capped |= outcome == ScanOutcome::Capped;
    }

    records.sort_by(|a, b| {
        let ra = rank.get(&a.key.node_id).copied();
        let rb = rank.get(&b.key.node_id).copied();
        (ra.is_none(), ra)
            .cmp(&(rb.is_none(), rb))
            .then_with(|| a.key.node_id.cmp(&b.key.node_id))
            .then_with(|| a.key.indices.cmp(&b.key.indices))
    });

    Ok(CallTable {
        kind: table_kind,
        records,
        #[cfg(test)]
        step_ops,
        #[cfg(test)]
        step_names,
        import_transforms,
        scan_capped,
    })
}

fn merge_call_kind(current: CallKind, next: CallKind) -> CallKind {
    match (current, next) {
        (CallKind::None, other) => other,
        (same, other) if same == other => same,
        _ => CallKind::Other,
    }
}

fn parse_call_key(value: &MsgPackValue) -> Option<CallKey> {
    let arr = value.as_array()?;
    let node_id = arr.first()?.as_i64()?;
    let indices = arr
        .get(1)
        .and_then(MsgPackValue::as_array)
        .map(|items| items.iter().filter_map(MsgPackValue::as_i64).collect())
        .unwrap_or_default();
    Some(CallKey { node_id, indices })
}

fn parse_modeler_effects(
    key: CallKey,
    op_name: Option<String>,
    value: &MsgPackValue,
) -> CallRecord {
    let mut rec = empty_record(key, op_name, CallKind::ModelerEffects);
    let Some(slots) = value.as_array() else {
        rec.complete_tags = false;
        return rec;
    };
    parse_frames(slots.get(1), &mut rec.frames);
    parse_legacy_effect_slots(
        slots.first(),
        slots.get(2),
        &mut rec.partitions,
        &mut rec.record_first_names,
        &mut rec.record_entries,
    );
    rec.complete_tags = !rec.partitions.is_empty() || !rec.record_first_names.is_empty();
    rec
}

fn parse_persisted_call(key: CallKey, op_name: Option<String>, value: &MsgPackValue) -> CallRecord {
    let Some(slots) = value.as_array() else {
        return empty_record(key, op_name, CallKind::Other);
    };
    let kind = match slots.len() {
        3 => CallKind::PersistedCalls3,
        5 => CallKind::PersistedCalls5,
        6 => CallKind::PersistedCalls6,
        _ => CallKind::Other,
    };
    let mut rec = empty_record(key, op_name, kind);
    rec.slot1_frame = parse_tagged_frame(slots.get(1), 5);
    match kind {
        CallKind::PersistedCalls3 => {
            if let Some(inner) = opt_true_payload(slots.get(2)).and_then(MsgPackValue::as_array) {
                parse_frames(inner.get(1), &mut rec.frames);
                parse_legacy_effect_slots(
                    inner.first(),
                    inner.get(2),
                    &mut rec.partitions,
                    &mut rec.record_first_names,
                    &mut rec.record_entries,
                );
            }
            rec.complete_tags = false;
        }
        CallKind::PersistedCalls5 | CallKind::PersistedCalls6 => {
            rec.complete_tags = true;
            if let Some(inner) = opt_true_payload(slots.get(2)).and_then(MsgPackValue::as_array) {
                parse_frames(inner.first(), &mut rec.frames);
                let entries = inner.get(1).and_then(MsgPackValue::as_array).unwrap_or(&[]);
                let tags = inner.get(2).and_then(MsgPackValue::as_array).unwrap_or(&[]);
                for entry in entries.iter().filter_map(MsgPackValue::as_array) {
                    let Some(pid) = entry.first().and_then(MsgPackValue::as_i64) else {
                        continue;
                    };
                    let detail = opt_true_payload(entry.get(1)).and_then(MsgPackValue::as_array);
                    let state = match detail
                        .and_then(|d| d.get(1))
                        .and_then(MsgPackValue::as_array)
                        .and_then(|a| a.first())
                        .and_then(MsgPackValue::as_bool)
                    {
                        Some(true) => TouchState::Changed,
                        Some(false) => TouchState::UsedUp,
                        None => TouchState::Kept,
                    };
                    rec.partition_states.push((pid, state));
                }
                let tag_by_index: BTreeMap<i64, i64> = tags
                    .iter()
                    .filter_map(MsgPackValue::as_array)
                    .filter_map(|t| Some((t.get(1)?.as_i64()?, t.first()?.as_i64()?)))
                    .collect();
                let mut seen_indices = BTreeSet::new();
                for t in tags {
                    let Some(t_arr) = t.as_array() else {
                        continue;
                    };
                    let (Some(tag), Some(idx_i64)) = (
                        t_arr.first().and_then(MsgPackValue::as_i64),
                        t_arr.get(1).and_then(MsgPackValue::as_i64),
                    ) else {
                        continue;
                    };
                    let Ok(idx) = usize::try_from(idx_i64) else {
                        continue;
                    };
                    let Some(entry) = entries.get(idx).and_then(MsgPackValue::as_array) else {
                        continue;
                    };
                    seen_indices.insert(idx);
                    let Some(pid) = entry.first().and_then(MsgPackValue::as_i64) else {
                        continue;
                    };
                    let detail = opt_true_payload(entry.get(1)).and_then(MsgPackValue::as_array);
                    let state = match detail
                        .and_then(|d| d.get(1))
                        .and_then(MsgPackValue::as_array)
                        .and_then(|a| a.first())
                        .and_then(MsgPackValue::as_bool)
                    {
                        Some(true) => TouchState::Changed,
                        Some(false) => TouchState::UsedUp,
                        None => TouchState::Kept,
                    };
                    let d_tags: Vec<i64> = detail
                        .and_then(|d| d.get(2))
                        .and_then(MsgPackValue::as_array)
                        .map(|arr| arr.iter().filter_map(MsgPackValue::as_i64).collect())
                        .unwrap_or_default();
                    let d_names: Vec<i64> = detail
                        .and_then(|d| d.get(3))
                        .and_then(MsgPackValue::as_array)
                        .map(|arr| arr.iter().filter_map(MsgPackValue::as_i64).collect())
                        .unwrap_or_default();
                    let own_body_name = d_tags
                        .iter()
                        .zip(d_names.iter())
                        .find(|(tg, _)| **tg == SELF_TAG_MODERN)
                        .map(|(_, nm)| *nm);
                    let joined_tags = detail
                        .and_then(|d| d.get(6))
                        .and_then(MsgPackValue::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(MsgPackValue::as_array)
                        .find(|l| l.first().and_then(MsgPackValue::as_i64) == Some(SELF_TAG_MODERN))
                        .and_then(|l| l.get(2))
                        .and_then(MsgPackValue::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(MsgPackValue::as_array)
                        .filter_map(|f| f.first().and_then(MsgPackValue::as_i64))
                        .filter_map(|entry_idx| tag_by_index.get(&entry_idx).copied())
                        .collect();
                    rec.touched.push(CallTouched {
                        tag,
                        partition_id: pid,
                        state,
                        own_body_name,
                        joined_tags,
                        tags: d_tags,
                        name_ids: d_names,
                    });
                }
                if seen_indices.len() != entries.len() {
                    rec.complete_tags = false;
                }
            }
            if let Some(inner) = opt_true_payload(slots.get(3)).and_then(MsgPackValue::as_array) {
                let raw_matrices = inner
                    .first()
                    .and_then(MsgPackValue::as_array)
                    .unwrap_or(&[]);
                for ch in inner
                    .get(1)
                    .and_then(MsgPackValue::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(MsgPackValue::as_array)
                {
                    let Some(tag) = ch.first().and_then(MsgPackValue::as_i64) else {
                        continue;
                    };
                    let copy_from = opt_true_payload(ch.get(1)).and_then(MsgPackValue::as_i64);
                    let move_idx = opt_true_payload(ch.get(2)).and_then(MsgPackValue::as_i64);
                    if let Some(from_tag) = copy_from {
                        rec.placements.push(PlacementOp::Copy { tag, from_tag });
                    }
                    if let Some(idx_i64) = move_idx {
                        if let Ok(idx) = usize::try_from(idx_i64) {
                            if let Some(matrix) =
                                raw_matrices.get(idx).and_then(rigid_mat4_from_msgpack)
                            {
                                rec.placements.push(PlacementOp::Move { tag, matrix });
                            }
                        }
                    }
                    if copy_from.is_none() && move_idx.is_none() {
                        rec.placements.push(PlacementOp::Remove { tag });
                    }
                }
            }
            if let Some(groups) = opt_true_payload(slots.get(4)).and_then(MsgPackValue::as_array) {
                for row in groups
                    .iter()
                    .filter_map(MsgPackValue::as_array)
                    .flatten()
                    .filter_map(MsgPackValue::as_array)
                {
                    if let (Some(tag), Some(new_pid)) = (
                        row.first().and_then(MsgPackValue::as_i64),
                        row.get(2).and_then(MsgPackValue::as_i64),
                    ) {
                        rec.forked.push(CallForked {
                            tag,
                            new_partition_id: new_pid,
                        });
                    }
                }
            }
            if let Some(groups) = opt_true_payload(slots.get(5)).and_then(MsgPackValue::as_array) {
                for row in groups
                    .iter()
                    .filter_map(MsgPackValue::as_array)
                    .flatten()
                    .filter_map(MsgPackValue::as_array)
                {
                    if let (Some(first_id), Some(pid), Some(tag)) = (
                        row.first().and_then(MsgPackValue::as_i64),
                        row.get(1).and_then(MsgPackValue::as_i64),
                        row.get(3).and_then(MsgPackValue::as_i64),
                    ) {
                        rec.created.push(CallCreated {
                            first_id,
                            partition_id: pid,
                            #[cfg(test)]
                            field2: row.get(2).and_then(MsgPackValue::as_i64),
                            tag,
                        });
                    }
                }
            }
        }
        CallKind::None | CallKind::ModelerEffects | CallKind::Other => {
            rec.complete_tags = false;
        }
    }
    rec
}

fn parse_frames(slot: Option<&MsgPackValue>, out: &mut Vec<PlaneFrame>) {
    if let Some(list) = slot.and_then(MsgPackValue::as_array) {
        for item in list {
            if let Some(frame) = parse_tagged_frame(Some(item), 1) {
                out.push(frame);
            }
        }
    }
}

fn parse_tagged_frame(value: Option<&MsgPackValue>, expected_tag: i64) -> Option<PlaneFrame> {
    let arr = value?.as_array()?;
    if arr.first()?.as_i64()? != expected_tag {
        return None;
    }
    let parts = arr.get(1)?.as_array()?;
    Some(PlaneFrame {
        origin: vec3_from_msgpack(parts.first()?)?,
        normal: vec3_from_msgpack(parts.get(1)?)?,
        u_dir: vec3_from_msgpack(parts.get(2)?)?,
    })
}

fn vec3_from_msgpack(value: &MsgPackValue) -> Option<[f64; 3]> {
    let arr = value.as_array()?;
    if arr.len() != 3 {
        return None;
    }
    let x = arr.first()?.as_f64()?;
    let y = arr.get(1)?.as_f64()?;
    let z = arr.get(2)?.as_f64()?;
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some([x, y, z])
}

fn parse_legacy_effect_slots(
    partitions_slot: Option<&MsgPackValue>,
    records_slot: Option<&MsgPackValue>,
    partitions: &mut Vec<(i64, i64)>,
    first_names: &mut Vec<(i64, i64)>,
    record_entries: &mut Vec<LegacyEffectEntry>,
) {
    if let Some(plist) = partitions_slot.and_then(MsgPackValue::as_array) {
        for entry in plist.iter().filter_map(MsgPackValue::as_array) {
            if let (Some(pid), Some(mark)) = (
                entry.first().and_then(MsgPackValue::as_i64),
                entry.get(1).and_then(MsgPackValue::as_i64),
            ) {
                partitions.push((pid, mark));
            }
        }
    }
    if let Some(recs) = records_slot.and_then(MsgPackValue::as_array) {
        for entry in recs.iter().filter_map(MsgPackValue::as_array) {
            let Some(idx_i64) = entry.first().and_then(MsgPackValue::as_i64) else {
                continue;
            };
            let Ok(idx) = usize::try_from(idx_i64) else {
                continue;
            };
            let Some(&(pid, mark)) = partitions.get(idx) else {
                continue;
            };
            let tags: Vec<i64> = entry
                .get(3)
                .and_then(MsgPackValue::as_array)
                .map(|arr| arr.iter().filter_map(MsgPackValue::as_i64).collect())
                .unwrap_or_default();
            let name_ids: Vec<i64> = entry
                .get(4)
                .and_then(MsgPackValue::as_array)
                .map(|arr| arr.iter().filter_map(MsgPackValue::as_i64).collect())
                .unwrap_or_default();
            if let Some(&first_name) = name_ids.first() {
                first_names.push((pid, first_name));
            }
            let consumed = entry
                .get(2)
                .and_then(MsgPackValue::as_array)
                .and_then(|a| a.first())
                .and_then(MsgPackValue::as_bool)
                == Some(false);
            record_entries.push(LegacyEffectEntry {
                partition_id: pid,
                mark,
                consumed,
                tags,
                name_ids,
            });
        }
    }
}

fn empty_record(key: CallKey, op_name: Option<String>, kind: CallKind) -> CallRecord {
    CallRecord {
        key,
        op_name,
        kind,
        slot1_frame: None,
        frames: Vec::new(),
        partitions: Vec::new(),
        partition_states: Vec::new(),
        record_first_names: Vec::new(),
        record_entries: Vec::new(),
        touched: Vec::new(),
        created: Vec::new(),
        forked: Vec::new(),
        placements: Vec::new(),
        complete_tags: false,
    }
}

fn opt_true_payload(value: Option<&MsgPackValue>) -> Option<&MsgPackValue> {
    let arr = value?.as_array()?;
    if arr.first()?.as_bool() == Some(true) {
        arr.get(1)
    } else {
        None
    }
}

/// Replay call records into live body instances using exact name chains only.
pub(crate) fn replay_instances(calls: &CallTable, names: &HistoryNameTable) -> ReplayResult {
    match calls.kind {
        CallKind::ModelerEffects => replay_modeler_effects(calls, names),
        CallKind::PersistedCalls5 | CallKind::PersistedCalls6 => {
            replay_persisted_calls(calls, names)
        }
        CallKind::PersistedCalls3 => replay_persisted_calls3(calls, names),
        CallKind::None | CallKind::Other => ReplayResult {
            #[cfg(test)]
            kind: calls.kind,
            complete: false,
            instances: BTreeMap::new(),
            deleted_partitions: BTreeSet::new(),
        },
    }
}

fn replay_modeler_effects(calls: &CallTable, names: &HistoryNameTable) -> ReplayResult {
    let mut deleted = BTreeSet::new();
    let mut instances: BTreeMap<i64, BodyInstance> = BTreeMap::new();
    for rec in &calls.records {
        for &(pid, mark) in &rec.partitions {
            if mark == DELETED_MARK {
                deleted.insert(pid);
                instances.remove(&pid);
            } else {
                instances.entry(pid).or_insert_with(|| BodyInstance {
                    #[cfg(test)]
                    tag: pid,
                    partition_id: pid,
                    import_body_id: None,
                    made_of: BTreeSet::new(),
                    motion: IDENTITY_MAT4,
                    copied_by: None,
                    placement_baked: true,
                });
            }
        }
        for &(pid, name_id) in &rec.record_first_names {
            if deleted.contains(&pid) {
                continue;
            }
            let norm = names.normalize_body_name(name_id);
            let import_body_id = names.unwrap_import_body_name(name_id).map(|(_, id)| id);
            let inst = instances.entry(pid).or_insert_with(|| BodyInstance {
                #[cfg(test)]
                tag: pid,
                partition_id: pid,
                import_body_id: None,
                made_of: BTreeSet::new(),
                motion: IDENTITY_MAT4,
                copied_by: None,
                placement_baked: true,
            });
            inst.made_of = BTreeSet::from([norm]);
            if import_body_id.is_some() {
                inst.import_body_id = import_body_id;
            }
        }
    }
    ReplayResult {
        #[cfg(test)]
        kind: CallKind::ModelerEffects,
        complete: true,
        instances,
        deleted_partitions: deleted,
    }
}

fn replay_persisted_calls3(calls: &CallTable, names: &HistoryNameTable) -> ReplayResult {
    let mut deleted = BTreeSet::new();
    let mut instances: BTreeMap<i64, BodyInstance> = BTreeMap::new();
    for rec in &calls.records {
        for &(pid, mark) in &rec.partitions {
            if mark == DELETED_MARK {
                deleted.insert(pid);
                instances.remove(&pid);
            } else {
                instances.entry(pid).or_insert_with(|| BodyInstance {
                    #[cfg(test)]
                    tag: pid,
                    partition_id: pid,
                    import_body_id: None,
                    made_of: BTreeSet::new(),
                    motion: IDENTITY_MAT4,
                    copied_by: None,
                    placement_baked: true,
                });
            }
        }
        for &(pid, name_id) in &rec.record_first_names {
            if deleted.contains(&pid) {
                continue;
            }
            if let Some(inst) = instances.get_mut(&pid) {
                inst.made_of = BTreeSet::from([names.normalize_body_name(name_id)]);
                if let Some((_, imp_id)) = names.unwrap_import_body_name(name_id) {
                    inst.import_body_id = Some(imp_id);
                }
            }
        }
    }
    ReplayResult {
        #[cfg(test)]
        kind: CallKind::PersistedCalls3,
        complete: false,
        instances,
        deleted_partitions: deleted,
    }
}

fn replay_persisted_calls(calls: &CallTable, names: &HistoryNameTable) -> ReplayResult {
    let all_complete = calls.records.iter().all(|rec| rec.complete_tags);
    let mut instances: BTreeMap<i64, BodyInstance> = BTreeMap::new();
    let mut deleted_partitions = BTreeSet::new();
    let mut live_partitions = BTreeSet::new();

    for rec in &calls.records {
        for created in &rec.created {
            let is_import = rec.op_name.as_deref() == Some("MaterializeImportedBodies");
            let import_body_id = is_import.then_some(created.first_id);
            let motion = import_body_id
                .and_then(|id| calls.import_transforms.get(&id).copied())
                .unwrap_or(IDENTITY_MAT4);
            let made_of = import_body_id
                .and_then(|id| names.import_body_name_id(id))
                .map(|nid| BTreeSet::from([nid]))
                .unwrap_or_default();
            live_partitions.insert(created.partition_id);
            deleted_partitions.remove(&created.partition_id);
            instances.insert(
                created.tag,
                BodyInstance {
                    #[cfg(test)]
                    tag: created.tag,
                    partition_id: created.partition_id,
                    import_body_id,
                    made_of,
                    motion,
                    copied_by: None,
                    placement_baked: false,
                },
            );
        }

        let resolved: Vec<(CallTouched, BTreeSet<i64>)> = rec
            .touched
            .iter()
            .map(|touch| {
                let made_of = if let Some(own) = touch.own_body_name {
                    BTreeSet::from([names.normalize_body_name(own)])
                } else {
                    let mut combined = BTreeSet::new();
                    for source_tag in std::iter::once(&touch.tag).chain(touch.joined_tags.iter()) {
                        if let Some(src) = instances.get(source_tag) {
                            combined.extend(src.made_of.iter().copied());
                        }
                    }
                    combined
                };
                (touch.clone(), made_of)
            })
            .collect();

        for (touch, made_of) in resolved {
            match touch.state {
                TouchState::UsedUp => {
                    instances.remove(&touch.tag);
                    deleted_partitions.insert(touch.partition_id);
                }
                TouchState::Changed => {
                    live_partitions.insert(touch.partition_id);
                    deleted_partitions.remove(&touch.partition_id);
                    let inst = instances.entry(touch.tag).or_insert_with(|| BodyInstance {
                        #[cfg(test)]
                        tag: touch.tag,
                        partition_id: touch.partition_id,
                        import_body_id: None,
                        made_of: BTreeSet::new(),
                        motion: IDENTITY_MAT4,
                        copied_by: None,
                        placement_baked: false,
                    });
                    inst.partition_id = touch.partition_id;
                    inst.made_of = made_of;
                    inst.motion = IDENTITY_MAT4;
                }
                TouchState::Kept => {
                    live_partitions.insert(touch.partition_id);
                    instances.entry(touch.tag).or_insert_with(|| BodyInstance {
                        #[cfg(test)]
                        tag: touch.tag,
                        partition_id: touch.partition_id,
                        import_body_id: None,
                        made_of,
                        motion: IDENTITY_MAT4,
                        copied_by: None,
                        placement_baked: false,
                    });
                }
            }
        }

        for placement in &rec.placements {
            match placement {
                PlacementOp::Copy { tag, from_tag } => {
                    if let Some(source) = instances.get(from_tag).cloned() {
                        instances.insert(
                            *tag,
                            BodyInstance {
                                #[cfg(test)]
                                tag: *tag,
                                copied_by: Some(rec.key.node_id),
                                ..source
                            },
                        );
                    }
                }
                PlacementOp::Move { tag, matrix } => {
                    if let Some(inst) = instances.get_mut(tag) {
                        inst.motion = mul_mat4(*matrix, inst.motion);
                    }
                }
                PlacementOp::Remove { tag } => {
                    if let Some(removed) = instances.remove(tag) {
                        deleted_partitions.insert(removed.partition_id);
                    }
                }
            }
        }

        for fork in &rec.forked {
            live_partitions.insert(fork.new_partition_id);
            deleted_partitions.remove(&fork.new_partition_id);
            if let Some(inst) = instances.get_mut(&fork.tag) {
                inst.partition_id = fork.new_partition_id;
                inst.copied_by = None;
            } else {
                instances.insert(
                    fork.tag,
                    BodyInstance {
                        #[cfg(test)]
                        tag: fork.tag,
                        partition_id: fork.new_partition_id,
                        import_body_id: None,
                        made_of: BTreeSet::new(),
                        motion: IDENTITY_MAT4,
                        copied_by: None,
                        placement_baked: false,
                    },
                );
            }
        }
    }

    for inst in instances.values() {
        deleted_partitions.remove(&inst.partition_id);
    }

    ReplayResult {
        #[cfg(test)]
        kind: calls.kind,
        complete: all_complete,
        instances,
        deleted_partitions,
    }
}

/// Return true if `mat` is within `IDENTITY_TOL` of the 4x4 identity matrix.
pub(crate) fn is_identity_mat4(mat: &[f64; 16]) -> bool {
    mat.iter()
        .zip(IDENTITY_MAT4.iter())
        .all(|(a, b)| (a - b).abs() <= IDENTITY_TOL)
}

/// Multiply two column-major 4x4 matrices (`left * right`).
pub(crate) fn mul_mat4(left: [f64; 16], right: [f64; 16]) -> [f64; 16] {
    let mut out = [0.0_f64; 16];
    for col in 0..4 {
        for row in 0..4 {
            let mut sum = 0.0_f64;
            for k in 0..4 {
                sum += left[k * 4 + row] * right[col * 4 + k];
            }
            out[col * 4 + row] = sum;
        }
    }
    out
}

/// Validate a column-major 4x4 rigid transform matrix encoded as a `MessagePack` array.
pub(crate) fn rigid_mat4_from_msgpack(value: &MsgPackValue) -> Option<[f64; 16]> {
    let arr = value.as_array()?;
    if arr.len() != 16 {
        return None;
    }
    let mut m = [0.0_f64; 16];
    for (slot, item) in m.iter_mut().zip(arr.iter()) {
        let v = item.as_f64()?;
        if !v.is_finite() {
            return None;
        }
        *slot = v;
    }
    if m[3].abs() > RIGID_ROW_TOL
        || m[7].abs() > RIGID_ROW_TOL
        || m[11].abs() > RIGID_ROW_TOL
        || (m[15] - 1.0).abs() > RIGID_ROW_TOL
    {
        return None;
    }
    let c0 = [m[0], m[1], m[2]];
    let c1 = [m[4], m[5], m[6]];
    let c2 = [m[8], m[9], m[10]];
    let cols = [c0, c1, c2];
    for (i, a) in cols.iter().enumerate() {
        for (j, b) in cols.iter().enumerate() {
            let dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
            let expected = if i == j { 1.0 } else { 0.0 };
            if (dot - expected).abs() > ORTHO_TOL {
                return None;
            }
        }
    }
    let det = c0[0] * (c1[1] * c2[2] - c1[2] * c2[1]) - c1[0] * (c0[1] * c2[2] - c0[2] * c2[1])
        + c2[0] * (c0[1] * c1[2] - c0[2] * c1[1]);
    if (det - 1.0).abs() > DET_TOL {
        return None;
    }
    Some(m)
}

#[cfg(test)]
mod tests {
    use super::{
        is_identity_mat4, read_calls, replay_instances, CallKind, HistoryNameTable, IDENTITY_MAT4,
    };
    use crate::sqlite::SqliteDb;
    use crate::test_support::{sqlite_db_with_tables, Field, TableData};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    fn mp_bytes(build: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
        let mut out = Vec::new();
        build(&mut out);
        out
    }

    #[test]
    fn deduplicates_identical_history_names_and_unwraps_type19_and_type11() {
        let db_bytes = sqlite_db_with_tables(&[TableData {
            name: "HistoryNames",
            sql: "CREATE TABLE HistoryNames(NameID INTEGER PRIMARY KEY, Type INTEGER, Data BLOB, Version INTEGER)",
            without_rowid: false,
            rows: vec![
                (
                    1,
                    vec![
                        Field::Int(1),
                        Field::Int(11),
                        Field::Text(r#"{"bodyID":7,"identifier":null}"#),
                        Field::Int(37),
                    ],
                ),
                (
                    2,
                    vec![
                        Field::Int(2),
                        Field::Int(11),
                        Field::Text(r#"{"bodyID":7,"identifier":null}"#),
                        Field::Int(37),
                    ],
                ),
                (
                    3,
                    vec![
                        Field::Int(3),
                        Field::Int(0),
                        Field::Text(
                            r#"{"callKey":{"nodeID":10,"entropy":[0]},"qualifier":4,"sourceTopologyNames":[2]}"#,
                        ),
                        Field::Int(37),
                    ],
                ),
                (
                    4,
                    vec![
                        Field::Int(4),
                        Field::Int(19),
                        Field::Text(r#"{"wrappedName":3,"kind":1}"#),
                        Field::Int(37),
                    ],
                ),
                (
                    5,
                    vec![
                        Field::Int(5),
                        Field::Int(18),
                        Field::Text(r#"{"callKey":{"nodeID":10,"entropy":[0]},"nameToAnchor":4}"#),
                        Field::Int(37),
                    ],
                ),
            ],
        }]);
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&db_bytes, &arena, &DecodePolicy::default()).unwrap();
        let db = SqliteDb::open(root, &ctx).unwrap();
        let names = HistoryNameTable::load(&db).unwrap();
        assert_eq!(names.duplicate_count(), 1);
        assert_eq!(names.canonical(2), 1);
        let row = names.get(1).unwrap();
        assert_eq!(row.id, 1);
        assert_eq!(row.version, Some(37));
        let target = names.anchor_target(5).unwrap();
        assert_eq!(names.unwrap_wrappers(target), 3);
        assert_eq!(names.unwrap_import_body_name(target), Some((1, 7)));
        ctx.finish_session().unwrap();
    }

    #[test]
    fn replays_modeler_effects_and_filters_deleted_partitions() {
        let key_del = mp_bytes(|b| {
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_i64(b, 20);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_i64(b, 0);
        });
        let eff_del = mp_bytes(|b| {
            crate::msgpack::test_encode::write_array_len(b, 4);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_i64(b, 100);
            crate::msgpack::test_encode::write_i64(b, -1);
            crate::msgpack::test_encode::write_array_len(b, 0);
            crate::msgpack::test_encode::write_array_len(b, 0);
            crate::msgpack::test_encode::write_i64(b, 0);
        });
        let key_imp = mp_bytes(|b| {
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_i64(b, 10);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_i64(b, 0);
        });
        let eff_imp = mp_bytes(|b| {
            crate::msgpack::test_encode::write_array_len(b, 4);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_i64(b, 101);
            crate::msgpack::test_encode::write_i64(b, i64::from(i32::MAX));
            crate::msgpack::test_encode::write_array_len(b, 0);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_array_len(b, 5);
            crate::msgpack::test_encode::write_i64(b, 0);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_bool(b, false);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_bool(b, true);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_i64(b, i64::from(i32::MAX));
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_i64(b, 2);
            crate::msgpack::test_encode::write_i64(b, 0);
        });
        let db_bytes = sqlite_db_with_tables(&[
            TableData {
                name: "HistoryTreeNodes",
                sql: "CREATE TABLE HistoryTreeNodes(HistoryTreeNodeID INTEGER PRIMARY KEY, HistoryTreeNodeType INTEGER, Properties BLOB)",
                without_rowid: false,
                rows: vec![
                    (1, vec![Field::Int(1), Field::Int(0), Field::Text(r#"{"children":[10,20]}"#)]),
                    (10, vec![Field::Int(10), Field::Int(2), Field::Text(r#"{"functionName":"MaterializeImportedBodies","stepName":"Import"}"#)]),
                    (20, vec![Field::Int(20), Field::Int(2), Field::Text(r#"{"functionName":"Delete","stepName":"Delete"}"#)]),
                ],
            },
            TableData {
                name: "HistoryNames",
                sql: "CREATE TABLE HistoryNames(NameID INTEGER PRIMARY KEY, Type INTEGER, Data BLOB, Version INTEGER)",
                without_rowid: false,
                rows: vec![
                    (1, vec![Field::Int(1), Field::Int(11), Field::Text(r#"{"bodyID":5,"identifier":null}"#), Field::Int(37)]),
                    (2, vec![Field::Int(2), Field::Int(0), Field::Text(r#"{"callKey":{"nodeID":10,"entropy":[0]},"qualifier":4,"sourceTopologyNames":[1]}"#), Field::Int(37)]),
                ],
            },
            TableData {
                name: "ModelerEffects",
                sql: "CREATE TABLE ModelerEffects(CallKey BLOB, Effects BLOB)",
                without_rowid: false,
                rows: vec![
                    (1, vec![Field::Blob(&key_imp), Field::Blob(&eff_imp)]),
                    (2, vec![Field::Blob(&key_del), Field::Blob(&eff_del)]),
                ],
            },
        ]);
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&db_bytes, &arena, &DecodePolicy::default()).unwrap();
        let db = SqliteDb::open(root, &ctx).unwrap();
        let names = HistoryNameTable::load(&db).unwrap();
        let calls = read_calls(&db).unwrap();
        assert_eq!(calls.kind, CallKind::ModelerEffects);
        assert!(!calls.scan_capped);
        assert_eq!(
            calls.step_ops.get(&10).map(String::as_str),
            Some("MaterializeImportedBodies")
        );
        let entry = &calls.records[0].record_entries[0];
        assert_eq!(entry.partition_id, 101);
        assert_eq!(entry.mark, i64::from(i32::MAX));
        assert_eq!(entry.tags, vec![i64::from(i32::MAX)]);
        assert_eq!(entry.name_ids, vec![2]);
        let replay = replay_instances(&calls, &names);
        assert_eq!(replay.kind, CallKind::ModelerEffects);
        assert!(replay.complete);
        assert!(replay.deleted_partitions.contains(&100));
        let inst = replay.instances.get(&101).unwrap();
        assert_eq!(inst.tag, 101);
        assert_eq!(inst.import_body_id, Some(5));
        assert!(inst.placement_baked);
        assert!(is_identity_mat4(&IDENTITY_MAT4));
        ctx.finish_session().unwrap();
    }

    #[test]
    fn parses_persisted_calls_6_slot_5_slot_and_3_slot_and_name_helpers() {
        let translate_x = [
            1.0, 0.0, 0.0, 0.0, //
            0.0, 1.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            0.25, 0.0, 0.0, 1.0,
        ];
        let mat_mp = mp_bytes(|b| {
            crate::msgpack::test_encode::write_array_len(b, 16);
            for v in translate_x {
                crate::msgpack::test_encode::write_f64(b, v);
            }
        });
        let key_imp = mp_bytes(|b| {
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_i64(b, 10);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_i64(b, 0);
        });
        let key_move = mp_bytes(|b| {
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_i64(b, 20);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_i64(b, 2);
        });
        let write_frame = |b: &mut Vec<u8>, tag: i64| {
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_i64(b, tag);
            crate::msgpack::test_encode::write_array_len(b, 3);
            for vec in [[0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]] {
                crate::msgpack::test_encode::write_array_len(b, 3);
                for c in vec {
                    crate::msgpack::test_encode::write_f64(b, c);
                }
            }
        };
        let call_imp = mp_bytes(|b| {
            crate::msgpack::test_encode::write_array_len(b, 6);
            crate::msgpack::test_encode::write_i64(b, 0);
            write_frame(b, 5);
            // slot 2: empty touched
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, false);
            crate::msgpack::test_encode::write_nil(b);
            // slot 3: empty placements
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, false);
            crate::msgpack::test_encode::write_nil(b);
            // slot 4: empty forked
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, false);
            crate::msgpack::test_encode::write_nil(b);
            // slot 5: created [[ [imp_id=5, pid=200, field2=17, tag=1] ]]
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, true);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_array_len(b, 4);
            crate::msgpack::test_encode::write_i64(b, 5);
            crate::msgpack::test_encode::write_i64(b, 200);
            crate::msgpack::test_encode::write_i64(b, 17);
            crate::msgpack::test_encode::write_i64(b, 1);
        });
        let call_move = mp_bytes(|b| {
            crate::msgpack::test_encode::write_array_len(b, 6);
            crate::msgpack::test_encode::write_i64(b, 0);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_i64(b, 0);
            // slot 2: frame + touched entry 0 (pid=200, changed, self_tag=0 -> name 2)
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, true);
            crate::msgpack::test_encode::write_array_len(b, 3);
            crate::msgpack::test_encode::write_array_len(b, 1);
            write_frame(b, 1);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_i64(b, 200);
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, true);
            crate::msgpack::test_encode::write_array_len(b, 7);
            crate::msgpack::test_encode::write_i64(b, 0);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_bool(b, true);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_i64(b, super::SELF_TAG_MODERN);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_i64(b, 2);
            crate::msgpack::test_encode::write_array_len(b, 0);
            crate::msgpack::test_encode::write_array_len(b, 0);
            crate::msgpack::test_encode::write_array_len(b, 0);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_i64(b, 1);
            crate::msgpack::test_encode::write_i64(b, 0);
            // slot 3: move tag 1 by translate_x, copy tag 2 from tag 1, remove tag 99
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, true);
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_array_len(b, 1);
            b.extend_from_slice(&mat_mp);
            crate::msgpack::test_encode::write_array_len(b, 3);
            crate::msgpack::test_encode::write_array_len(b, 3);
            crate::msgpack::test_encode::write_i64(b, 1);
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, false);
            crate::msgpack::test_encode::write_nil(b);
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, true);
            crate::msgpack::test_encode::write_i64(b, 0);
            crate::msgpack::test_encode::write_array_len(b, 3);
            crate::msgpack::test_encode::write_i64(b, 2);
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, true);
            crate::msgpack::test_encode::write_i64(b, 1);
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, false);
            crate::msgpack::test_encode::write_nil(b);
            crate::msgpack::test_encode::write_array_len(b, 3);
            crate::msgpack::test_encode::write_i64(b, 99);
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, false);
            crate::msgpack::test_encode::write_nil(b);
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, false);
            crate::msgpack::test_encode::write_nil(b);
            // slot 4: forked tag 1 -> pid 201
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, true);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_array_len(b, 3);
            crate::msgpack::test_encode::write_i64(b, 1);
            crate::msgpack::test_encode::write_i64(b, 200);
            crate::msgpack::test_encode::write_i64(b, 201);
            // slot 5: empty created
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, false);
            crate::msgpack::test_encode::write_nil(b);
        });
        let mp_root = mp_bytes(|b| {
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_str(b, "<root>");
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_i64(b, 10);
            crate::msgpack::test_encode::write_i64(b, 20);
        });
        let mp_step = |display: &str, op: &str| {
            mp_bytes(|b| {
                crate::msgpack::test_encode::write_array_len(b, 5);
                crate::msgpack::test_encode::write_i64(b, 1);
                crate::msgpack::test_encode::write_i64(b, 95);
                crate::msgpack::test_encode::write_str(b, display);
                crate::msgpack::test_encode::write_str(b, op);
                crate::msgpack::test_encode::write_array_len(b, 0);
            })
        };
        let step_imp = mp_step("Import", "MaterializeImportedBodies");
        let step_move = mp_step("Move", "Transform");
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
                name: "HistoryImportedBodies",
                sql: "CREATE TABLE HistoryImportedBodies(ImportedBodyID INTEGER PRIMARY KEY, Transform BLOB)",
                without_rowid: false,
                rows: vec![(5, vec![Field::Int(5), Field::Blob(&mat_mp)])],
            },
            TableData {
                name: "HistoryNameAnchoringPoints",
                sql: "CREATE TABLE HistoryNameAnchoringPoints(AnchoredNameID INTEGER PRIMARY KEY, HistoryTreeNodeID INTEGER)",
                without_rowid: false,
                rows: vec![(6, vec![Field::Int(6), Field::Int(10)])],
            },
            TableData {
                name: "HistoryNames",
                sql: "CREATE TABLE HistoryNames(NameID INTEGER PRIMARY KEY, Type INTEGER, Data BLOB, Version INTEGER)",
                without_rowid: false,
                rows: vec![
                    (1, vec![Field::Int(1), Field::Int(11), Field::Text(r#"{"bodyID":5,"identifier":null}"#), Field::Int(95)]),
                    (2, vec![Field::Int(2), Field::Int(0), Field::Text(r#"{"callKey":{"nodeID":10,"entropy":[0]},"qualifier":4,"sourceTopologyNames":[1]}"#), Field::Int(95)]),
                    (3, vec![Field::Int(3), Field::Int(11), Field::Text(r#"{"bodyID":5,"identifier":4242}"#), Field::Int(95)]),
                    (4, vec![Field::Int(4), Field::Int(0), Field::Text(r#"{"callKey":{"nodeID":10,"entropy":[1]},"qualifier":0,"sourceTopologyNames":[3]}"#), Field::Int(95)]),
                    (5, vec![Field::Int(5), Field::Int(5), Field::Text(r#"{"originals":[2]}"#), Field::Int(95)]),
                    (6, vec![Field::Int(6), Field::Int(18), Field::Text(r#"{"callKey":{"nodeID":10,"entropy":[0]},"nameToAnchor":5}"#), Field::Int(95)]),
                    (7, vec![Field::Int(7), Field::Int(1), Field::Text(r#"{"callKeyPrefix":{"nodeID":10,"entropyPrefix":[0]},"qualifier":4}"#), Field::Int(95)]),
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
        ]);
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&db_bytes, &arena, &DecodePolicy::default()).unwrap();
        let db = SqliteDb::open(root, &ctx).unwrap();
        let names = HistoryNameTable::load(&db).unwrap();
        assert!(!names.is_empty());
        assert!(!names.scan_capped());
        assert_eq!(names.anchor_step(6), Some(10));
        assert_eq!(names.anchoring_points().get(&6), Some(&10));
        assert_eq!(names.unwrap_import_topology_name(2), Some((5, None)));
        assert_eq!(names.unwrap_import_topology_name(4), Some((5, Some(4242))));
        assert_eq!(names.unwrap_import_face_name(4), Some((5, 4242)));
        assert_eq!(names.body_names_for_step(10, &[0]), vec![1]);
        assert_eq!(
            names.resolve_body_targets(5),
            vec![std::collections::BTreeSet::from([1])]
        );
        assert_eq!(
            names.resolve_body_targets(7),
            vec![std::collections::BTreeSet::from([1])]
        );
        let calls = read_calls(&db).unwrap();
        assert_eq!(calls.kind, CallKind::PersistedCalls6);
        assert_eq!(calls.self_tag(), Some(super::SELF_TAG_MODERN));
        assert_eq!(
            calls.step_names.get(&10).map(String::as_str),
            Some("Import")
        );
        assert!(calls.records[0].slot1_frame.is_some());
        assert_eq!(calls.records[0].created[0].field2, Some(17));
        assert_eq!(calls.records[1].frames.len(), 1);
        assert_eq!(calls.records[1].forked[0].new_partition_id, 201);
        assert_eq!(
            calls.records[1].touched[0].tags,
            vec![super::SELF_TAG_MODERN]
        );
        assert_eq!(calls.records[1].touched[0].name_ids, vec![2]);
        let replay = replay_instances(&calls, &names);
        assert!(replay.complete);
        let moved = replay.instances.get(&1).unwrap();
        assert_eq!(moved.partition_id, 201);
        assert_eq!(moved.import_body_id, Some(5));
        assert!((moved.motion[12] - 0.25).abs() < 1e-12);
        let copied = replay.instances.get(&2).unwrap();
        assert_eq!(copied.copied_by, Some(20));
        ctx.finish_session().unwrap();
    }
}
