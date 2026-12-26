// SPDX-License-Identifier: Apache-2.0
//! `HistoryNames` chain resolution, deduplication, and cached call records
//! (`ModelerEffects` and `PersistedCalls`).
//!
//! This module contains no item, folder, or material logic so history and item
//! decoding can share the same name graph and call replay.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::CodecError;
use cadmpeg_ir::transform::Transform;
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
const MM_PER_METER: f64 = 1000.0;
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
    pub(crate) kind: i64,
    pub(crate) data: JsonValue,
}

type StepNameEntries = Vec<(Vec<i64>, i64)>;

/// Canonicalized `HistoryNames` table.
#[derive(Debug, Default)]
pub(crate) struct HistoryNameTable {
    rows: HashMap<i64, HistoryName>,
    canonical_of: HashMap<i64, i64>,
    names_by_step: HashMap<(i64, i64), StepNameEntries>,
    import_body_names: HashMap<i64, i64>,
    dedup_capped: bool,
    scan_capped: bool,
}

impl HistoryNameTable {
    pub(crate) fn load(db: &SqliteDb<'_>) -> Result<Self, CodecError> {
        let mut table = Self::default();
        if !db.has_table("HistoryNames") {
            return Ok(table);
        }

        let mut raw_rows: Vec<(i64, i64, JsonValue)> = Vec::new();
        let outcome = db.scan_table("HistoryNames", |row| {
            let Some(id) = row.get_i64("NameID") else {
                return Ok(());
            };
            let Some(kind) = row.get_i64("Type") else {
                return Ok(());
            };
            let text = row.get_text("Data").unwrap_or_default();
            let data = serde_json::from_str::<JsonValue>(&text).unwrap_or(JsonValue::Null);
            raw_rows.push((id, kind, data));
            Ok(())
        })?;
        table.scan_capped |= outcome == ScanOutcome::Capped;

        raw_rows.sort_by_key(|(id, _, _)| *id);
        table.deduplicate(&mut raw_rows);

        for (id, kind, data) in raw_rows {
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
            table.rows.insert(id, HistoryName { kind, data });
        }

        Ok(table)
    }

    fn deduplicate(&mut self, rows: &mut Vec<(i64, i64, JsonValue)>) {
        let mut keys: Vec<String> = rows.iter().map(|(_, _, data)| data.to_string()).collect();
        let mut converged = false;
        for _ in 0..MAX_DEDUP_PASSES {
            let mut first: HashMap<(i64, &str), i64> = HashMap::with_capacity(rows.len());
            let mut merged: HashMap<i64, i64> = HashMap::new();
            for ((id, kind, _), key) in rows.iter().zip(keys.iter()) {
                let lowest = *first.entry((*kind, key.as_str())).or_insert(*id);
                if lowest != *id {
                    merged.insert(*id, lowest);
                }
            }
            if merged.is_empty() {
                converged = true;
                break;
            }
            let mut next_rows = Vec::with_capacity(rows.len());
            let mut next_keys = Vec::with_capacity(rows.len());
            for (mut row, mut key) in rows.drain(..).zip(keys.drain(..)) {
                if !merged.contains_key(&row.0) {
                    if rewrite_name_refs(&mut row.2, &merged, false) {
                        key = row.2.to_string();
                    }
                    next_rows.push(row);
                    next_keys.push(key);
                }
            }
            *rows = next_rows;
            keys = next_keys;
            for target in self.canonical_of.values_mut() {
                if let Some(&mapped) = merged.get(target) {
                    *target = mapped;
                }
            }
            self.canonical_of.extend(merged);
        }
        if !converged {
            self.dedup_capped = true;
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub(crate) fn scan_capped(&self) -> bool {
        self.scan_capped
    }

    pub(crate) fn dedup_capped(&self) -> bool {
        self.dedup_capped
    }

    pub(crate) fn canonical(&self, id: i64) -> i64 {
        self.canonical_of.get(&id).copied().unwrap_or(id)
    }

    pub(crate) fn get(&self, id: i64) -> Option<&HistoryName> {
        let canon = self.canonical(id);
        self.rows.get(&canon)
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

    /// Find the unique canonical `Type 0 (qualifier=4)` body name created by
    /// `(node_id, entropy)` whose single `sourceTopologyNames` entry resolves
    /// to `source_made_of`.
    pub(crate) fn resolve_copy_body_name(
        &self,
        node_id: i64,
        entropy: &[i64],
        source_made_of: &BTreeSet<i64>,
    ) -> Option<i64> {
        if source_made_of.is_empty() {
            return None;
        }
        let entries = self.names_by_step.get(&(node_id, BODY_QUALIFIER))?;
        let mut matched = None;
        for (entry_entropy, id) in entries {
            if entry_entropy.as_slice() != entropy {
                continue;
            }
            let Some(row) = self.get(*id) else {
                continue;
            };
            let Some([src]) = row
                .data
                .get("sourceTopologyNames")
                .and_then(JsonValue::as_array)
                .map(Vec::as_slice)
            else {
                continue;
            };
            let Some(src_id) = src.as_i64() else {
                continue;
            };
            let targets = self.resolve_body_targets(src_id);
            if targets.len() == 1 && targets[0] == *source_made_of {
                let norm = self.normalize_body_name(*id);
                if matched.is_some_and(|prev| prev != norm) {
                    return None;
                }
                matched = Some(norm);
            }
        }
        matched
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
                self.names_for_step_and_qualifier(step_id, BODY_QUALIFIER, &prefix)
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CallKind {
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

/// One partition record from `ModelerEffects` or 3-slot `PersistedCalls`.
#[derive(Debug, Clone)]
pub(crate) struct LegacyEffectEntry {
    pub(crate) partition_index: usize,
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
    Unresolved,
}

/// One decoded call record from `ModelerEffects` or `PersistedCalls`.
#[derive(Debug, Clone)]
pub(crate) struct CallRecord {
    pub(crate) key: CallKey,
    pub(crate) op_name: Option<String>,
    pub(crate) kind: CallKind,
    pub(crate) partitions: Vec<(i64, i64)>,
    pub(crate) partition_states: Vec<(i64, TouchState)>,
    pub(crate) record_entries: Vec<LegacyEffectEntry>,
    pub(crate) touched: Vec<CallTouched>,
    pub(crate) created: Vec<CallCreated>,
    pub(crate) forked: Vec<CallForked>,
    pub(crate) placements: Vec<PlacementOp>,
}

/// All call records ordered by `HistoryTreeNodes` pre-order DFS.
#[derive(Debug, Default)]
pub(crate) struct CallTable {
    pub(crate) records: Vec<CallRecord>,
    pub(crate) import_transforms: BTreeMap<i64, [f64; 16]>,
    pub(crate) unreadable_import_transforms: BTreeSet<i64>,
    pub(crate) scan_capped: bool,
}

/// Replayed live body instance produced by [`replay_instances`].
#[derive(Debug, Clone)]
pub(crate) struct BodyInstance {
    pub(crate) tag: i64,
    pub(crate) partition_id: i64,
    pub(crate) import_body_id: Option<i64>,
    pub(crate) made_of: BTreeSet<i64>,
    /// Unbaked column-major 4x4 transform in meters (`IDENTITY_MAT4` when baked or unchanged).
    pub(crate) motion: [f64; 16],
    pub(crate) copied_by: Option<i64>,
    pub(crate) placement_baked: bool,
    pub(crate) created_by_step: Option<i64>,
    pub(crate) last_changed_by_step: Option<i64>,
}

#[derive(Debug, Default)]
pub(crate) struct ReplayResult {
    pub(crate) has_unrecognized_records: bool,
    pub(crate) unresolved_placements: usize,
    pub(crate) instances: BTreeMap<i64, BodyInstance>,
    pub(crate) instances_by_partition: BTreeMap<i64, Vec<i64>>,
    pub(crate) deleted_partitions: BTreeSet<i64>,
    pub(crate) removed_imports: BTreeSet<i64>,
    /// `(partition_id, tag)` instances created by each step that were later consumed or removed.
    pub(crate) consumed_by_step: BTreeMap<i64, Vec<(i64, i64)>>,
}

impl ReplayResult {
    pub(crate) fn live_instances_for_partition(&self, pid: i64) -> Vec<&BodyInstance> {
        self.instances_by_partition
            .get(&pid)
            .map(|tags| {
                tags.iter()
                    .filter_map(|tag| self.instances.get(tag))
                    .collect()
            })
            .unwrap_or_default()
    }
}

type StepOrder = (Vec<i64>, BTreeMap<i64, String>, bool);

struct TreeNodeRow {
    node_type: i64,
    children: Vec<i64>,
    op_name: Option<String>,
}

/// Read `HistoryTreeNodes` step traversal order and operation names
/// (supporting both JSON and `MessagePack` encodings).
pub(crate) fn read_step_order(db: &SqliteDb<'_>) -> Result<StepOrder, CodecError> {
    let mut order = Vec::new();
    let mut ops = BTreeMap::new();
    if !db.has_table("HistoryTreeNodes") {
        return Ok((order, ops, false));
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
        let (children, op_name) = parse_tree_node(node_type, bytes);
        if node_type == 0 {
            root_id = Some(node_id);
        }
        nodes.insert(
            node_id,
            TreeNodeRow {
                node_type,
                children,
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
                }
                _ => {}
            }
        }
    }
    Ok((order, ops, outcome == ScanOutcome::Capped))
}

fn parse_tree_node(node_type: i64, bytes: &[u8]) -> (Vec<i64>, Option<String>) {
    let trimmed = bytes.iter().copied().find(|b| !b.is_ascii_whitespace());
    if trimmed == Some(b'{') {
        let Ok(text) = std::str::from_utf8(bytes) else {
            return (Vec::new(), None);
        };
        let Ok(json) = serde_json::from_str::<JsonValue>(text) else {
            return (Vec::new(), None);
        };
        let children = json_i64_list(json.get("children"));
        let op = json
            .get("functionName")
            .and_then(JsonValue::as_str)
            .map(str::to_owned);
        return (children, op);
    }
    let Ok(value) = msgpack::decode(bytes) else {
        return (Vec::new(), None);
    };
    let Some(items) = value.as_array() else {
        return (Vec::new(), None);
    };
    match node_type {
        0 | 7 => {
            if let Some(slot) = match items {
                [only] => Some(only),
                [first, second] if first.as_str().is_some() => Some(second),
                _ => None,
            } {
                if let Some(child_arr) = slot.as_array() {
                    let ids: Vec<i64> = child_arr.iter().filter_map(MsgPackValue::as_i64).collect();
                    if ids.len() == child_arr.len() {
                        return (ids, None);
                    }
                }
            }
            let mut fallback = None;
            for item in items {
                if let Some(child_arr) = item.as_array() {
                    let ids: Vec<i64> = child_arr.iter().filter_map(MsgPackValue::as_i64).collect();
                    if ids.len() == child_arr.len() {
                        if !ids.is_empty() {
                            return (ids, None);
                        }
                        if fallback.is_none() {
                            fallback = Some(ids);
                        }
                    }
                }
            }
            (fallback.unwrap_or_default(), None)
        }
        2 => {
            let op = items.iter().filter_map(MsgPackValue::as_str).nth(1);
            (Vec::new(), op.map(str::to_owned))
        }
        _ => (Vec::new(), None),
    }
}

/// Read `PersistedCalls` or `ModelerEffects` in history-step DFS order.
pub(crate) fn read_calls(db: &SqliteDb<'_>) -> Result<CallTable, CodecError> {
    let (step_order, step_ops, mut scan_capped) = read_step_order(db)?;
    let rank: HashMap<i64, usize> = step_order
        .iter()
        .enumerate()
        .map(|(idx, &node_id)| (node_id, idx))
        .collect();

    let mut import_transforms = BTreeMap::new();
    let mut unreadable_import_transforms = BTreeSet::new();
    if let Some(schema) = db.table("HistoryImportedBodies") {
        if schema.has_column("Transform") {
            let outcome = db.scan_table("HistoryImportedBodies", |row| {
                if let (Some(id), Some(bytes)) =
                    (row.get_i64("ImportedBodyID"), row.get_bytes("Transform"))
                {
                    if !bytes.is_empty() {
                        if let Ok(val) = msgpack::decode(bytes) {
                            if let Some(mat) = rigid_mat4_from_msgpack(&val) {
                                import_transforms.insert(id, mat);
                            } else {
                                unreadable_import_transforms.insert(id);
                            }
                        } else {
                            unreadable_import_transforms.insert(id);
                        }
                    }
                }
                Ok(())
            })?;
            scan_capped |= outcome == ScanOutcome::Capped;
        }
    }

    let mut records = Vec::new();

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
            records.push(rec);
            Ok(())
        })?;
        scan_capped |= outcome == ScanOutcome::Capped;
    } else if db.table_has_rows("ModelerEffects")? {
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

    if !rank.is_empty() {
        records.retain(|rec| rank.contains_key(&rec.key.node_id));
    }
    records.sort_by(|a, b| {
        let ra = rank.get(&a.key.node_id).copied();
        let rb = rank.get(&b.key.node_id).copied();
        ra.cmp(&rb)
            .then_with(|| a.key.node_id.cmp(&b.key.node_id))
            .then_with(|| a.key.indices.cmp(&b.key.indices))
    });

    Ok(CallTable {
        records,
        import_transforms,
        unreadable_import_transforms,
        scan_capped,
    })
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
        return rec;
    };
    parse_legacy_effect_slots(
        slots.first(),
        slots.get(2),
        &mut rec.partitions,
        &mut rec.record_entries,
    );
    rec
}

type ParsedEntry<'a> = (i64, TouchState, Option<&'a [MsgPackValue]>);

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
    match kind {
        CallKind::PersistedCalls3 => {
            if let Some(inner) = opt_true_payload(slots.get(2)).and_then(MsgPackValue::as_array) {
                parse_legacy_effect_slots(
                    inner.first(),
                    inner.get(2),
                    &mut rec.partitions,
                    &mut rec.record_entries,
                );
            }
        }
        CallKind::PersistedCalls5 | CallKind::PersistedCalls6 => {
            if let Some(inner) = opt_true_payload(slots.get(2)).and_then(MsgPackValue::as_array) {
                let entries = inner.get(1).and_then(MsgPackValue::as_array).unwrap_or(&[]);
                let tags = inner.get(2).and_then(MsgPackValue::as_array).unwrap_or(&[]);
                let mut parsed_entries: Vec<Option<ParsedEntry<'_>>> =
                    Vec::with_capacity(entries.len());
                for entry in entries {
                    let Some(entry_arr) = entry.as_array() else {
                        parsed_entries.push(None);
                        continue;
                    };
                    let Some(pid) = entry_arr.first().and_then(MsgPackValue::as_i64) else {
                        parsed_entries.push(None);
                        continue;
                    };
                    let detail =
                        opt_true_payload(entry_arr.get(1)).and_then(MsgPackValue::as_array);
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
                    parsed_entries.push(Some((pid, state, detail)));
                }
                let tag_by_index: BTreeMap<i64, i64> = tags
                    .iter()
                    .filter_map(MsgPackValue::as_array)
                    .filter_map(|t| Some((t.get(1)?.as_i64()?, t.first()?.as_i64()?)))
                    .collect();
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
                    let Some(&(pid, state, detail)) =
                        parsed_entries.get(idx).and_then(Option::as_ref)
                    else {
                        continue;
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
                    let copy_payload = opt_true_payload(ch.get(1));
                    let move_payload = opt_true_payload(ch.get(2));
                    let copy_from = copy_payload.and_then(MsgPackValue::as_i64);
                    let move_idx = move_payload.and_then(MsgPackValue::as_i64);
                    if copy_payload.is_some() {
                        if let Some(from_tag) = copy_from {
                            rec.placements.push(PlacementOp::Copy { tag, from_tag });
                        } else {
                            rec.placements.push(PlacementOp::Unresolved);
                        }
                    }
                    if move_payload.is_some() {
                        let matrix = move_idx
                            .and_then(|idx_i64| usize::try_from(idx_i64).ok())
                            .and_then(|idx| raw_matrices.get(idx))
                            .and_then(rigid_mat4_from_msgpack);
                        if let Some(matrix) = matrix {
                            rec.placements.push(PlacementOp::Move { tag, matrix });
                        } else {
                            rec.placements.push(PlacementOp::Unresolved);
                        }
                    }
                    if copy_payload.is_none() && move_payload.is_none() {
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
                            tag,
                        });
                    }
                }
            }
        }
        CallKind::ModelerEffects | CallKind::Other => {}
    }
    rec
}

fn parse_legacy_effect_slots(
    partitions_slot: Option<&MsgPackValue>,
    records_slot: Option<&MsgPackValue>,
    partitions: &mut Vec<(i64, i64)>,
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
            let consumed = entry
                .get(2)
                .and_then(MsgPackValue::as_array)
                .and_then(|a| a.first())
                .and_then(MsgPackValue::as_bool)
                == Some(false);
            record_entries.push(LegacyEffectEntry {
                partition_index: idx,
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
        partitions: Vec::new(),
        partition_states: Vec::new(),
        record_entries: Vec::new(),
        touched: Vec::new(),
        created: Vec::new(),
        forked: Vec::new(),
        placements: Vec::new(),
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

/// Replay call records per record into live body instances and deleted partitions.
pub(crate) fn replay_instances(
    calls: &CallTable,
    names: &HistoryNameTable,
) -> Result<ReplayResult, CodecError> {
    let mut has_unrecognized_records = false;
    let mut unresolved_placements = 0_usize;
    let mut instances: BTreeMap<i64, BodyInstance> = BTreeMap::new();
    let mut deleted_partitions: BTreeSet<i64> = BTreeSet::new();
    let mut removed_imports: BTreeSet<i64> = BTreeSet::new();
    let mut first_creator: BTreeMap<i64, i64> = BTreeMap::new();
    let mut removed_instances: BTreeMap<i64, (i64, i64)> = BTreeMap::new();
    let record_removed =
        |tag: i64,
         removed: BodyInstance,
         first_creator: &BTreeMap<i64, i64>,
         removed_imports: &mut BTreeSet<i64>,
         removed_instances: &mut BTreeMap<i64, (i64, i64)>| {
            if let Some(imp_id) = removed.import_body_id {
                removed_imports.insert(imp_id);
            }
            if let Some(creator) = first_creator.get(&tag).copied().or(removed.created_by_step) {
                removed_instances.insert(tag, (creator, removed.partition_id));
            }
        };

    for rec in &calls.records {
        let step_id = rec.key.node_id;
        match rec.kind {
            CallKind::ModelerEffects | CallKind::PersistedCalls3 => {
                let mut entries_by_idx: BTreeMap<usize, Vec<&LegacyEffectEntry>> = BTreeMap::new();
                for entry in &rec.record_entries {
                    entries_by_idx
                        .entry(entry.partition_index)
                        .or_default()
                        .push(entry);
                }
                for (idx, &(pid, mark)) in rec.partitions.iter().enumerate() {
                    if mark == DELETED_MARK {
                        deleted_partitions.insert(pid);
                        if let Some(removed) = instances.remove(&pid) {
                            record_removed(
                                pid,
                                removed,
                                &first_creator,
                                &mut removed_imports,
                                &mut removed_instances,
                            );
                        }
                    } else {
                        deleted_partitions.remove(&pid);
                        first_creator.entry(pid).or_insert(step_id);
                        let inst = instances.entry(pid).or_insert_with(|| BodyInstance {
                            tag: pid,
                            partition_id: pid,
                            import_body_id: None,
                            made_of: BTreeSet::new(),
                            motion: IDENTITY_MAT4,
                            copied_by: None,
                            placement_baked: true,
                            created_by_step: Some(step_id),
                            last_changed_by_step: Some(step_id),
                        });
                        inst.last_changed_by_step = Some(step_id);
                    }
                    if let Some(entries) = entries_by_idx.get(&idx) {
                        for entry in entries {
                            if entry.consumed {
                                deleted_partitions.insert(pid);
                                if let Some(removed) = instances.remove(&pid) {
                                    record_removed(
                                        pid,
                                        removed,
                                        &first_creator,
                                        &mut removed_imports,
                                        &mut removed_instances,
                                    );
                                }
                                continue;
                            }
                            if let Some(&name_id) = entry.name_ids.first() {
                                if let Some(inst) = instances.get_mut(&pid) {
                                    inst.made_of =
                                        BTreeSet::from([names.normalize_body_name(name_id)]);
                                    if let Some((_, imp_id)) =
                                        names.unwrap_import_body_name(name_id)
                                    {
                                        inst.import_body_id = Some(imp_id);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            CallKind::PersistedCalls5 | CallKind::PersistedCalls6 => {
                for created in &rec.created {
                    let is_import = rec.op_name.as_deref() == Some("MaterializeImportedBodies");
                    let import_body_id = is_import.then_some(created.first_id);
                    if let Some(id) = import_body_id {
                        if calls.unreadable_import_transforms.contains(&id) {
                            unresolved_placements =
                                unresolved_placements.checked_add(1).ok_or_else(|| {
                                    CodecError::malformed(
                                        "Shapr3D replay placement counter overflow",
                                    )
                                })?;
                        }
                    }
                    let motion = import_body_id
                        .and_then(|id| calls.import_transforms.get(&id).copied())
                        .unwrap_or(IDENTITY_MAT4);
                    let made_of = import_body_id
                        .and_then(|id| names.import_body_name_id(id))
                        .map(|nid| BTreeSet::from([nid]))
                        .unwrap_or_default();
                    deleted_partitions.remove(&created.partition_id);
                    first_creator.entry(created.tag).or_insert(step_id);
                    instances.insert(
                        created.tag,
                        BodyInstance {
                            tag: created.tag,
                            partition_id: created.partition_id,
                            import_body_id,
                            made_of,
                            motion,
                            copied_by: None,
                            placement_baked: false,
                            created_by_step: Some(step_id),
                            last_changed_by_step: Some(step_id),
                        },
                    );
                }

                for &(pid, state) in &rec.partition_states {
                    match state {
                        TouchState::UsedUp => {
                            deleted_partitions.insert(pid);
                        }
                        TouchState::Changed | TouchState::Kept => {
                            deleted_partitions.remove(&pid);
                        }
                    }
                }

                let resolved: Vec<(&CallTouched, BTreeSet<i64>)> = rec
                    .touched
                    .iter()
                    .map(|touch| {
                        let made_of = if let Some(own) = touch.own_body_name {
                            BTreeSet::from([names.normalize_body_name(own)])
                        } else {
                            let mut combined = BTreeSet::new();
                            for source_tag in
                                std::iter::once(&touch.tag).chain(touch.joined_tags.iter())
                            {
                                if let Some(src) = instances.get(source_tag) {
                                    combined.extend(src.made_of.iter().copied());
                                }
                            }
                            combined
                        };
                        (touch, made_of)
                    })
                    .collect();

                for (touch, made_of) in resolved {
                    match touch.state {
                        TouchState::UsedUp => {
                            if let Some(removed) = instances.remove(&touch.tag) {
                                record_removed(
                                    touch.tag,
                                    removed,
                                    &first_creator,
                                    &mut removed_imports,
                                    &mut removed_instances,
                                );
                            }
                            deleted_partitions.insert(touch.partition_id);
                        }
                        TouchState::Changed => {
                            deleted_partitions.remove(&touch.partition_id);
                            first_creator.entry(touch.tag).or_insert(step_id);
                            let inst = instances.entry(touch.tag).or_insert_with(|| BodyInstance {
                                tag: touch.tag,
                                partition_id: touch.partition_id,
                                import_body_id: None,
                                made_of: BTreeSet::new(),
                                motion: IDENTITY_MAT4,
                                copied_by: None,
                                placement_baked: false,
                                created_by_step: Some(step_id),
                                last_changed_by_step: Some(step_id),
                            });
                            inst.partition_id = touch.partition_id;
                            inst.made_of = made_of;
                            inst.motion = IDENTITY_MAT4;
                            inst.last_changed_by_step = Some(step_id);
                        }
                        TouchState::Kept => {
                            deleted_partitions.remove(&touch.partition_id);
                            first_creator.entry(touch.tag).or_insert(step_id);
                            instances.entry(touch.tag).or_insert_with(|| BodyInstance {
                                tag: touch.tag,
                                partition_id: touch.partition_id,
                                import_body_id: None,
                                made_of,
                                motion: IDENTITY_MAT4,
                                copied_by: None,
                                placement_baked: false,
                                created_by_step: Some(step_id),
                                last_changed_by_step: Some(step_id),
                            });
                        }
                    }
                }

                for placement in &rec.placements {
                    match placement {
                        PlacementOp::Copy { tag, from_tag } => {
                            if let Some(source) = instances.get(from_tag).cloned() {
                                let made_of = names
                                    .resolve_copy_body_name(
                                        rec.key.node_id,
                                        &rec.key.indices,
                                        &source.made_of,
                                    )
                                    .map(|nid| BTreeSet::from([nid]))
                                    .unwrap_or_default();
                                first_creator.entry(*tag).or_insert(step_id);
                                instances.insert(
                                    *tag,
                                    BodyInstance {
                                        tag: *tag,
                                        partition_id: source.partition_id,
                                        import_body_id: source.import_body_id,
                                        made_of,
                                        motion: source.motion,
                                        copied_by: Some(step_id),
                                        placement_baked: false,
                                        created_by_step: Some(step_id),
                                        last_changed_by_step: Some(step_id),
                                    },
                                );
                            } else {
                                unresolved_placements =
                                    unresolved_placements.checked_add(1).ok_or_else(|| {
                                        CodecError::malformed(
                                            "Shapr3D replay placement counter overflow",
                                        )
                                    })?;
                            }
                        }
                        PlacementOp::Move { tag, matrix } => {
                            if let Some(inst) = instances.get_mut(tag) {
                                if let Some(composed) = mul_mat4(*matrix, inst.motion) {
                                    inst.motion = composed;
                                    inst.last_changed_by_step = Some(step_id);
                                } else {
                                    unresolved_placements =
                                        unresolved_placements.checked_add(1).ok_or_else(|| {
                                            CodecError::malformed(
                                                "Shapr3D replay placement counter overflow",
                                            )
                                        })?;
                                }
                            }
                        }
                        PlacementOp::Remove { tag } => {
                            if let Some(removed) = instances.remove(tag) {
                                deleted_partitions.insert(removed.partition_id);
                                record_removed(
                                    *tag,
                                    removed,
                                    &first_creator,
                                    &mut removed_imports,
                                    &mut removed_instances,
                                );
                            }
                        }
                        PlacementOp::Unresolved => {
                            unresolved_placements =
                                unresolved_placements.checked_add(1).ok_or_else(|| {
                                    CodecError::malformed(
                                        "Shapr3D replay placement counter overflow",
                                    )
                                })?;
                        }
                    }
                }

                for fork in &rec.forked {
                    deleted_partitions.remove(&fork.new_partition_id);
                    first_creator.entry(fork.tag).or_insert(step_id);
                    if let Some(inst) = instances.get_mut(&fork.tag) {
                        inst.partition_id = fork.new_partition_id;
                        inst.copied_by = None;
                        inst.last_changed_by_step = Some(step_id);
                    } else {
                        instances.insert(
                            fork.tag,
                            BodyInstance {
                                tag: fork.tag,
                                partition_id: fork.new_partition_id,
                                import_body_id: None,
                                made_of: BTreeSet::new(),
                                motion: IDENTITY_MAT4,
                                copied_by: None,
                                placement_baked: false,
                                created_by_step: Some(step_id),
                                last_changed_by_step: Some(step_id),
                            },
                        );
                    }
                }
            }
            CallKind::Other => {
                has_unrecognized_records = true;
            }
        }
    }

    let mut consumed_by_step: BTreeMap<i64, Vec<(i64, i64)>> = BTreeMap::new();
    for (tag, (creator, pid)) in removed_instances {
        if !instances.contains_key(&tag) {
            consumed_by_step
                .entry(creator)
                .or_default()
                .push((pid, tag));
        }
    }

    let mut instances_by_partition: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    for (&tag, inst) in &instances {
        deleted_partitions.remove(&inst.partition_id);
        if inst.copied_by.is_none() {
            if let Some(imp_id) = inst.import_body_id {
                removed_imports.remove(&imp_id);
            }
        }
        instances_by_partition
            .entry(inst.partition_id)
            .or_default()
            .push(tag);
    }

    Ok(ReplayResult {
        has_unrecognized_records,
        unresolved_placements,
        instances,
        instances_by_partition,
        deleted_partitions,
        removed_imports,
        consumed_by_step,
    })
}

/// Convert a column-major 4x4 transform matrix in metres to a CADIR affine transform in mm.
pub(crate) fn mat4_meters_to_transform(m: &[f64; 16]) -> Option<Transform> {
    Transform::affine([
        [m[0], m[4], m[8], m[12] * MM_PER_METER],
        [m[1], m[5], m[9], m[13] * MM_PER_METER],
        [m[2], m[6], m[10], m[14] * MM_PER_METER],
    ])
}

/// Return true if `mat` is within `IDENTITY_TOL` of the 4x4 identity matrix.
pub(crate) fn is_identity_mat4(mat: &[f64; 16]) -> bool {
    mat.iter()
        .zip(IDENTITY_MAT4.iter())
        .all(|(a, b)| (a - b).abs() <= IDENTITY_TOL)
}

fn mat4_to_transform(m: &[f64; 16]) -> Option<Transform> {
    Transform::affine([
        [m[0], m[4], m[8], m[12]],
        [m[1], m[5], m[9], m[13]],
        [m[2], m[6], m[10], m[14]],
    ])
}

/// Multiply two column-major 4x4 affine matrices (`left * right`).
pub(crate) fn mul_mat4(left: [f64; 16], right: [f64; 16]) -> Option<[f64; 16]> {
    let composed = mat4_to_transform(&left)?
        .compose(mat4_to_transform(&right)?)
        .ok()?;
    let [r0, r1, r2] = composed.affine_rows();
    Some([
        r0[0], r1[0], r2[0], 0.0, r0[1], r1[1], r2[1], 0.0, r0[2], r1[2], r2[2], 0.0, r0[3], r1[3],
        r2[3], 1.0,
    ])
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
    use super::{read_calls, replay_instances, CallKind, HistoryNameTable};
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
        assert!(!names.dedup_capped());
        assert_eq!(names.canonical(2), 1);
        let row = names.get(1).unwrap();
        assert_eq!(row.kind, 11);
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
        assert_eq!(calls.records[0].kind, CallKind::ModelerEffects);
        assert!(!calls.scan_capped);
        let entry = &calls.records[0].record_entries[0];
        assert_eq!(entry.partition_id, 101);
        assert_eq!(entry.mark, i64::from(i32::MAX));
        assert_eq!(entry.tags, vec![i64::from(i32::MAX)]);
        assert_eq!(entry.name_ids, vec![2]);
        let replay = replay_instances(&calls, &names).unwrap();
        assert!(replay.deleted_partitions.contains(&100));
        let inst = replay.instances.get(&101).unwrap();
        assert_eq!(inst.tag, 101);
        assert_eq!(inst.import_body_id, Some(5));
        assert!(inst.placement_baked);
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
        assert_eq!(names.unwrap_import_face_name(4), Some((5, 4242)));
        assert_eq!(
            names.names_for_step_and_qualifier(10, super::BODY_QUALIFIER, &[0]),
            vec![1]
        );
        assert_eq!(
            names.resolve_body_targets(5),
            vec![std::collections::BTreeSet::from([1])]
        );
        assert_eq!(
            names.resolve_body_targets(7),
            vec![std::collections::BTreeSet::from([1])]
        );
        let calls = read_calls(&db).unwrap();
        assert_eq!(calls.records[0].kind, CallKind::PersistedCalls6);
        assert_eq!(calls.records[1].forked[0].new_partition_id, 201);
        let replay = replay_instances(&calls, &names).unwrap();
        let moved = replay.instances.get(&1).unwrap();
        assert_eq!(moved.partition_id, 201);
        assert_eq!(moved.import_body_id, Some(5));
        assert!((moved.motion[12] - 0.25).abs() < 1e-12);
        let copied = replay.instances.get(&2).unwrap();
        assert_eq!(copied.copied_by, Some(20));
        ctx.finish_session().unwrap();
    }

    #[test]
    fn replays_mixed_slot_counts_non_rigid_moves_revivals_pc3_order_and_skips_unranked() {
        use super::{
            read_step_order, CallCreated, CallForked, CallKey, CallRecord, CallTable, CallTouched,
            LegacyEffectEntry, PlacementOp, TouchState,
        };

        // Mixed 5-slot and 6-slot records plus unrecognized record and revival via created/forked.
        let calls = CallTable {
            records: vec![
                CallRecord {
                    key: CallKey {
                        node_id: 10,
                        indices: vec![0],
                    },
                    op_name: Some("MaterializeImportedBodies".to_owned()),
                    kind: CallKind::PersistedCalls6,
                    partitions: Vec::new(),
                    partition_states: Vec::new(),
                    record_entries: Vec::new(),
                    touched: Vec::new(),
                    created: vec![
                        CallCreated {
                            first_id: 1,
                            partition_id: 100,
                            tag: 1,
                        },
                        CallCreated {
                            first_id: 2,
                            partition_id: 200,
                            tag: 2,
                        },
                    ],
                    forked: Vec::new(),
                    placements: Vec::new(),
                },
                CallRecord {
                    key: CallKey {
                        node_id: 20,
                        indices: vec![0],
                    },
                    op_name: Some("Delete".to_owned()),
                    kind: CallKind::PersistedCalls5,
                    partitions: Vec::new(),
                    partition_states: vec![(100, TouchState::UsedUp), (200, TouchState::UsedUp)],
                    record_entries: Vec::new(),
                    touched: vec![
                        CallTouched {
                            tag: 1,
                            partition_id: 100,
                            state: TouchState::UsedUp,
                            own_body_name: None,
                            joined_tags: Vec::new(),
                            tags: Vec::new(),
                            name_ids: Vec::new(),
                        },
                        CallTouched {
                            tag: 2,
                            partition_id: 200,
                            state: TouchState::UsedUp,
                            own_body_name: None,
                            joined_tags: Vec::new(),
                            tags: Vec::new(),
                            name_ids: Vec::new(),
                        },
                    ],
                    created: Vec::new(),
                    forked: Vec::new(),
                    placements: vec![PlacementOp::Unresolved],
                },
                CallRecord {
                    key: CallKey {
                        node_id: 30,
                        indices: vec![0],
                    },
                    op_name: Some("Revive".to_owned()),
                    kind: CallKind::PersistedCalls6,
                    partitions: Vec::new(),
                    partition_states: Vec::new(),
                    record_entries: Vec::new(),
                    touched: Vec::new(),
                    created: vec![CallCreated {
                        first_id: 3,
                        partition_id: 100,
                        tag: 3,
                    }],
                    forked: vec![CallForked {
                        tag: 4,
                        new_partition_id: 200,
                    }],
                    placements: Vec::new(),
                },
                CallRecord {
                    key: CallKey {
                        node_id: 40,
                        indices: vec![0],
                    },
                    op_name: None,
                    kind: CallKind::Other,
                    partitions: Vec::new(),
                    partition_states: Vec::new(),
                    record_entries: Vec::new(),
                    touched: Vec::new(),
                    created: Vec::new(),
                    forked: Vec::new(),
                    placements: Vec::new(),
                },
            ],
            import_transforms: std::collections::BTreeMap::new(),
            unreadable_import_transforms: std::collections::BTreeSet::new(),
            scan_capped: false,
        };
        let replay = replay_instances(&calls, &HistoryNameTable::default()).unwrap();
        assert!(replay.has_unrecognized_records);
        assert_eq!(replay.unresolved_placements, 1);
        assert!(!replay.deleted_partitions.contains(&100));
        assert!(!replay.deleted_partitions.contains(&200));
        assert_eq!(replay.live_instances_for_partition(100).len(), 1);
        assert_eq!(replay.live_instances_for_partition(200).len(), 1);

        // PersistedCalls3: consumed at index 0 is superseded by live mark at index 1 in the same call.
        // Partition 600 consumed stays deleted and absent from instances.
        let pc3_calls = CallTable {
            records: vec![CallRecord {
                key: CallKey {
                    node_id: 50,
                    indices: vec![0],
                },
                op_name: None,
                kind: CallKind::PersistedCalls3,
                partitions: vec![(500, 1), (500, 2), (600, i64::from(i32::MAX))],
                partition_states: Vec::new(),
                record_entries: vec![
                    LegacyEffectEntry {
                        partition_index: 0,
                        partition_id: 500,
                        mark: 1,
                        consumed: true,
                        tags: Vec::new(),
                        name_ids: Vec::new(),
                    },
                    LegacyEffectEntry {
                        partition_index: 2,
                        partition_id: 600,
                        mark: i64::from(i32::MAX),
                        consumed: true,
                        tags: Vec::new(),
                        name_ids: Vec::new(),
                    },
                ],
                touched: Vec::new(),
                created: Vec::new(),
                forked: Vec::new(),
                placements: Vec::new(),
            }],
            import_transforms: std::collections::BTreeMap::new(),
            unreadable_import_transforms: std::collections::BTreeSet::new(),
            scan_capped: false,
        };
        let pc3_replay = replay_instances(&pc3_calls, &HistoryNameTable::default()).unwrap();
        assert!(!pc3_replay.deleted_partitions.contains(&500));
        assert!(pc3_replay.instances.contains_key(&500));
        assert!(pc3_replay.deleted_partitions.contains(&600));
        assert!(!pc3_replay.instances.contains_key(&600));

        // MessagePack type-0 root with leading empty integer array still picks later non-empty children;
        // unranked call rows are skipped when step order is non-empty.
        let root_mp = mp_bytes(|b| {
            crate::msgpack::test_encode::write_array_len(b, 3);
            crate::msgpack::test_encode::write_str(b, "<root>");
            crate::msgpack::test_encode::write_array_len(b, 0);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_i64(b, 10);
        });
        let step_mp = mp_bytes(|b| {
            crate::msgpack::test_encode::write_array_len(b, 5);
            crate::msgpack::test_encode::write_i64(b, 1);
            crate::msgpack::test_encode::write_i64(b, 95);
            crate::msgpack::test_encode::write_str(b, "Move");
            crate::msgpack::test_encode::write_str(b, "Transform");
            crate::msgpack::test_encode::write_array_len(b, 0);
        });
        let key_live = mp_bytes(|b| {
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_i64(b, 10);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_i64(b, 0);
        });
        let key_orphan = mp_bytes(|b| {
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_i64(b, 99);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_i64(b, 0);
        });
        let scaled = [
            2.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ];
        let call_scaled = mp_bytes(|b| {
            crate::msgpack::test_encode::write_array_len(b, 6);
            crate::msgpack::test_encode::write_i64(b, 0);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_i64(b, 0);
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, false);
            crate::msgpack::test_encode::write_nil(b);
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, true);
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_array_len(b, 16);
            for v in scaled {
                crate::msgpack::test_encode::write_f64(b, v);
            }
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_array_len(b, 3);
            crate::msgpack::test_encode::write_i64(b, 1);
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, false);
            crate::msgpack::test_encode::write_nil(b);
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, true);
            crate::msgpack::test_encode::write_i64(b, 0);
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, false);
            crate::msgpack::test_encode::write_nil(b);
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, false);
            crate::msgpack::test_encode::write_nil(b);
        });
        let db_bytes = sqlite_db_with_tables(&[
            TableData {
                name: "HistoryTreeNodes",
                sql: "CREATE TABLE HistoryTreeNodes(HistoryTreeNodeID INTEGER PRIMARY KEY, HistoryTreeNodeType INTEGER, Properties BLOB)",
                without_rowid: false,
                rows: vec![
                    (1, vec![Field::Int(1), Field::Int(0), Field::Blob(&root_mp)]),
                    (10, vec![Field::Int(10), Field::Int(2), Field::Blob(&step_mp)]),
                ],
            },
            TableData {
                name: "PersistedCalls",
                sql: "CREATE TABLE PersistedCalls(CallKey BLOB, CallData BLOB)",
                without_rowid: false,
                rows: vec![
                    (1, vec![Field::Blob(&key_live), Field::Blob(&call_scaled)]),
                    (2, vec![Field::Blob(&key_orphan), Field::Blob(&call_scaled)]),
                ],
            },
        ]);
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&db_bytes, &arena, &DecodePolicy::default()).unwrap();
        let db = SqliteDb::open(root, &ctx).unwrap();
        let (order, _, _) = read_step_order(&db).unwrap();
        assert_eq!(order, vec![10]);
        let loaded = read_calls(&db).unwrap();
        assert_eq!(loaded.records.len(), 1);
        assert_eq!(loaded.records[0].key.node_id, 10);
        assert!(matches!(
            loaded.records[0].placements.as_slice(),
            [PlacementOp::Unresolved]
        ));
        ctx.finish_session().unwrap();
    }

    #[test]
    fn canonicalizes_json_before_dedup_and_flags_pass_cap() {
        let mut owned_json: Vec<String> = Vec::new();
        // Build a 66-level wrapper chain with duplicate pairs so each pass merges one level.
        owned_json.push(r#"{"bodyID":1,"identifier":null}"#.to_owned());
        owned_json.push(r#"{ "identifier" : null , "bodyID" : 1 }"#.to_owned());
        for level in 1..=66_i64 {
            let prev = (level - 1) * 2 + 1;
            let prev_dup = prev + 1;
            owned_json.push(format!(r#"{{"wrappedName":{prev},"kind":0}}"#));
            owned_json.push(format!(r#"{{"wrappedName":{prev_dup},"kind":0}}"#));
        }
        let rows: Vec<_> = owned_json
            .iter()
            .enumerate()
            .map(|(i, text)| {
                let id = i64::try_from(i + 1).unwrap();
                (
                    u64::try_from(i + 1).unwrap(),
                    vec![
                        Field::Int(id),
                        Field::Int(if i < 2 { 11 } else { 19 }),
                        Field::Text(text.as_str()),
                        Field::Int(95),
                    ],
                )
            })
            .collect();
        let db_bytes = sqlite_db_with_tables(&[TableData {
            name: "HistoryNames",
            sql: "CREATE TABLE HistoryNames(NameID INTEGER PRIMARY KEY, Type INTEGER, Data BLOB, Version INTEGER)",
            without_rowid: false,
            rows,
        }]);
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&db_bytes, &arena, &DecodePolicy::default()).unwrap();
        let db = SqliteDb::open(root, &ctx).unwrap();
        let names = HistoryNameTable::load(&db).unwrap();
        assert_eq!(names.canonical(2), 1);
        assert!(names.dedup_capped());
        ctx.finish_session().unwrap();
    }

    #[test]
    fn malformed_slot3_options_and_unreadable_import_transform_emit_unresolved_not_remove() {
        let key_imp = mp_bytes(|b| {
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_i64(b, 10);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_i64(b, 0);
        });
        let call_imp = mp_bytes(|b| {
            crate::msgpack::test_encode::write_array_len(b, 6);
            crate::msgpack::test_encode::write_i64(b, 0);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_i64(b, 0);
            // slots 2, 3, 4 empty
            for _ in 0..3 {
                crate::msgpack::test_encode::write_array_len(b, 2);
                crate::msgpack::test_encode::write_bool(b, false);
                crate::msgpack::test_encode::write_nil(b);
            }
            // slot 5: import_id=5, pid=200, tag=1
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, true);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_array_len(b, 4);
            crate::msgpack::test_encode::write_i64(b, 5);
            crate::msgpack::test_encode::write_i64(b, 200);
            crate::msgpack::test_encode::write_i64(b, 0);
            crate::msgpack::test_encode::write_i64(b, 1);
        });
        let key_bad = mp_bytes(|b| {
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_i64(b, 20);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_i64(b, 0);
        });
        let call_bad = mp_bytes(|b| {
            crate::msgpack::test_encode::write_array_len(b, 6);
            crate::msgpack::test_encode::write_i64(b, 0);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_i64(b, 0);
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, false);
            crate::msgpack::test_encode::write_nil(b);
            // slot 3: tag=1 has copyOpt=[true, "bad"] and moveOpt=[false, nil]
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, true);
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_array_len(b, 0);
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_array_len(b, 3);
            crate::msgpack::test_encode::write_i64(b, 1);
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, true);
            crate::msgpack::test_encode::write_str(b, "bad");
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_bool(b, false);
            crate::msgpack::test_encode::write_nil(b);
            for _ in 0..2 {
                crate::msgpack::test_encode::write_array_len(b, 2);
                crate::msgpack::test_encode::write_bool(b, false);
                crate::msgpack::test_encode::write_nil(b);
            }
        });
        let root_mp = mp_bytes(|b| {
            crate::msgpack::test_encode::write_array_len(b, 1);
            crate::msgpack::test_encode::write_array_len(b, 2);
            crate::msgpack::test_encode::write_i64(b, 10);
            crate::msgpack::test_encode::write_i64(b, 20);
        });
        let step_imp = mp_bytes(|b| {
            crate::msgpack::test_encode::write_array_len(b, 5);
            crate::msgpack::test_encode::write_i64(b, 1);
            crate::msgpack::test_encode::write_i64(b, 95);
            crate::msgpack::test_encode::write_str(b, "Import");
            crate::msgpack::test_encode::write_str(b, "MaterializeImportedBodies");
            crate::msgpack::test_encode::write_array_len(b, 0);
        });
        let step_move = mp_bytes(|b| {
            crate::msgpack::test_encode::write_array_len(b, 5);
            crate::msgpack::test_encode::write_i64(b, 1);
            crate::msgpack::test_encode::write_i64(b, 95);
            crate::msgpack::test_encode::write_str(b, "Move");
            crate::msgpack::test_encode::write_str(b, "Transform");
            crate::msgpack::test_encode::write_array_len(b, 0);
        });
        let bad_xf = [0xc1_u8];
        let db_bytes = sqlite_db_with_tables(&[
            TableData {
                name: "HistoryTreeNodes",
                sql: "CREATE TABLE HistoryTreeNodes(HistoryTreeNodeID INTEGER PRIMARY KEY, HistoryTreeNodeType INTEGER, Properties BLOB)",
                without_rowid: false,
                rows: vec![
                    (1, vec![Field::Int(1), Field::Int(0), Field::Blob(&root_mp)]),
                    (10, vec![Field::Int(10), Field::Int(2), Field::Blob(&step_imp)]),
                    (20, vec![Field::Int(20), Field::Int(2), Field::Blob(&step_move)]),
                ],
            },
            TableData {
                name: "HistoryImportedBodies",
                sql: "CREATE TABLE HistoryImportedBodies(ImportedBodyID INTEGER PRIMARY KEY, Transform BLOB)",
                without_rowid: false,
                rows: vec![(5, vec![Field::Int(5), Field::Blob(&bad_xf)])],
            },
            TableData {
                name: "PersistedCalls",
                sql: "CREATE TABLE PersistedCalls(CallKey BLOB, CallData BLOB)",
                without_rowid: false,
                rows: vec![
                    (1, vec![Field::Blob(&key_imp), Field::Blob(&call_imp)]),
                    (2, vec![Field::Blob(&key_bad), Field::Blob(&call_bad)]),
                ],
            },
        ]);
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&db_bytes, &arena, &DecodePolicy::default()).unwrap();
        let db = SqliteDb::open(root, &ctx).unwrap();
        let calls = read_calls(&db).unwrap();
        assert!(calls.unreadable_import_transforms.contains(&5));
        let replay = replay_instances(&calls, &HistoryNameTable::default()).unwrap();
        assert!(replay.instances.contains_key(&1));
        assert!(!replay.deleted_partitions.contains(&200));
        assert_eq!(replay.unresolved_placements, 2);
        ctx.finish_session().unwrap();
    }

    #[test]
    fn replay_move_rejects_overflowing_composition_and_preserves_canceling_translations() {
        let run_move = |first: [f64; 16], second: [f64; 16]| {
            let key_imp = mp_bytes(|b| {
                crate::msgpack::test_encode::write_array_len(b, 2);
                crate::msgpack::test_encode::write_i64(b, 10);
                crate::msgpack::test_encode::write_array_len(b, 1);
                crate::msgpack::test_encode::write_i64(b, 0);
            });
            let call_imp = mp_bytes(|b| {
                crate::msgpack::test_encode::write_array_len(b, 6);
                crate::msgpack::test_encode::write_i64(b, 0);
                crate::msgpack::test_encode::write_array_len(b, 1);
                crate::msgpack::test_encode::write_i64(b, 0);
                for _ in 0..3 {
                    crate::msgpack::test_encode::write_array_len(b, 2);
                    crate::msgpack::test_encode::write_bool(b, false);
                    crate::msgpack::test_encode::write_nil(b);
                }
                crate::msgpack::test_encode::write_array_len(b, 2);
                crate::msgpack::test_encode::write_bool(b, true);
                crate::msgpack::test_encode::write_array_len(b, 1);
                crate::msgpack::test_encode::write_array_len(b, 1);
                crate::msgpack::test_encode::write_array_len(b, 4);
                crate::msgpack::test_encode::write_i64(b, 5);
                crate::msgpack::test_encode::write_i64(b, 200);
                crate::msgpack::test_encode::write_i64(b, 0);
                crate::msgpack::test_encode::write_i64(b, 1);
            });
            let first_mp = mp_bytes(|b| {
                crate::msgpack::test_encode::write_array_len(b, 16);
                for v in first {
                    crate::msgpack::test_encode::write_f64(b, v);
                }
            });
            let key_move = mp_bytes(|b| {
                crate::msgpack::test_encode::write_array_len(b, 2);
                crate::msgpack::test_encode::write_i64(b, 20);
                crate::msgpack::test_encode::write_array_len(b, 1);
                crate::msgpack::test_encode::write_i64(b, 0);
            });
            let call_move = mp_bytes(|b| {
                crate::msgpack::test_encode::write_array_len(b, 6);
                crate::msgpack::test_encode::write_i64(b, 0);
                crate::msgpack::test_encode::write_array_len(b, 1);
                crate::msgpack::test_encode::write_i64(b, 0);
                crate::msgpack::test_encode::write_array_len(b, 2);
                crate::msgpack::test_encode::write_bool(b, false);
                crate::msgpack::test_encode::write_nil(b);
                crate::msgpack::test_encode::write_array_len(b, 2);
                crate::msgpack::test_encode::write_bool(b, true);
                crate::msgpack::test_encode::write_array_len(b, 2);
                crate::msgpack::test_encode::write_array_len(b, 1);
                crate::msgpack::test_encode::write_array_len(b, 16);
                for v in second {
                    crate::msgpack::test_encode::write_f64(b, v);
                }
                crate::msgpack::test_encode::write_array_len(b, 1);
                crate::msgpack::test_encode::write_array_len(b, 3);
                crate::msgpack::test_encode::write_i64(b, 1);
                crate::msgpack::test_encode::write_array_len(b, 2);
                crate::msgpack::test_encode::write_bool(b, false);
                crate::msgpack::test_encode::write_nil(b);
                crate::msgpack::test_encode::write_array_len(b, 2);
                crate::msgpack::test_encode::write_bool(b, true);
                crate::msgpack::test_encode::write_i64(b, 0);
                for _ in 0..2 {
                    crate::msgpack::test_encode::write_array_len(b, 2);
                    crate::msgpack::test_encode::write_bool(b, false);
                    crate::msgpack::test_encode::write_nil(b);
                }
            });
            let root_mp = mp_bytes(|b| {
                crate::msgpack::test_encode::write_array_len(b, 1);
                crate::msgpack::test_encode::write_array_len(b, 2);
                crate::msgpack::test_encode::write_i64(b, 10);
                crate::msgpack::test_encode::write_i64(b, 20);
            });
            let step_imp = mp_bytes(|b| {
                crate::msgpack::test_encode::write_array_len(b, 5);
                crate::msgpack::test_encode::write_i64(b, 1);
                crate::msgpack::test_encode::write_i64(b, 95);
                crate::msgpack::test_encode::write_str(b, "Import");
                crate::msgpack::test_encode::write_str(b, "MaterializeImportedBodies");
                crate::msgpack::test_encode::write_array_len(b, 0);
            });
            let step_move = mp_bytes(|b| {
                crate::msgpack::test_encode::write_array_len(b, 5);
                crate::msgpack::test_encode::write_i64(b, 1);
                crate::msgpack::test_encode::write_i64(b, 95);
                crate::msgpack::test_encode::write_str(b, "Move");
                crate::msgpack::test_encode::write_str(b, "Transform");
                crate::msgpack::test_encode::write_array_len(b, 0);
            });
            let db_bytes = sqlite_db_with_tables(&[
                TableData {
                    name: "HistoryTreeNodes",
                    sql: "CREATE TABLE HistoryTreeNodes(HistoryTreeNodeID INTEGER PRIMARY KEY, HistoryTreeNodeType INTEGER, Properties BLOB)",
                    without_rowid: false,
                    rows: vec![
                        (1, vec![Field::Int(1), Field::Int(0), Field::Blob(&root_mp)]),
                        (10, vec![Field::Int(10), Field::Int(2), Field::Blob(&step_imp)]),
                        (20, vec![Field::Int(20), Field::Int(2), Field::Blob(&step_move)]),
                    ],
                },
                TableData {
                    name: "HistoryImportedBodies",
                    sql: "CREATE TABLE HistoryImportedBodies(ImportedBodyID INTEGER PRIMARY KEY, Transform BLOB)",
                    without_rowid: false,
                    rows: vec![(5, vec![Field::Int(5), Field::Blob(&first_mp)])],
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
                DecodeContext::from_root_bytes(&db_bytes, &arena, &DecodePolicy::default())
                    .unwrap();
            let db = SqliteDb::open(root, &ctx).unwrap();
            let calls = read_calls(&db).unwrap();
            let replay = replay_instances(&calls, &HistoryNameTable::default()).unwrap();
            ctx.finish_session().unwrap();
            (replay.instances[&1].motion, replay.unresolved_placements)
        };

        let huge_x = [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.5e308, 0.0, 0.0, 1.0,
        ];
        let (motion, unresolved) = run_move(huge_x, huge_x);
        assert!(
            motion.iter().all(|v| v.is_finite()),
            "overflow must not leave Inf/NaN in instance motion: {motion:?}"
        );
        assert_eq!(unresolved, 1);

        let local = [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.29e308, 1.29e308, 0.0,
            1.0,
        ];
        let move_rot = [
            0.6, -0.8, 0.0, 0.0, 0.8, 0.6, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.79e308, 0.258e308, 0.0,
            1.0,
        ];
        let (motion, unresolved) = run_move(local, move_rot);
        assert_eq!(unresolved, 0);
        assert!((motion[12] - 1.6e306).abs() < 1.0e293, "got {}", motion[12]);
    }
}
