// SPDX-License-Identifier: Apache-2.0
//! Exact resolution of `Shapr3D` `HistoryNames` identifiers into current
//! bodies, faces, edges, and vertices via Parasolid `node_id` values.
//!
//! A reference whose target no longer exists or cannot be narrowed to a unique
//! entity stays a native `Shapr3D` pick with an `Unresolved` resolution; this
//! module never matches by position, centroid, bounding box, or size.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::names::{CodecId, NativeName, NativeNameValue};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{
    Anchor, Members, OrderedSelection, PickResolution, PickTarget, Picked, Picks, Selection,
    SetSelection, UnresolvedPick, UnresolvedPickReason,
};
use cadmpeg_ir::ids::{BodyId, EdgeId, FaceId, VertexId};
use cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;
use cadmpeg_parasolid::xt::node_kind::NodeKind;
use cadmpeg_parasolid::xt::topology::Graph;
use serde_json::Value as JsonValue;

use crate::names::{
    CallTable, HistoryNameTable, ReplayResult, BODY_QUALIFIER, SELF_TAG_LEGACY, SELF_TAG_MODERN,
};
use crate::sqlite::{ScanOutcome, SqliteDb};

/// Maximum wrapper and anchor indirection depth when resolving a name.
// resource-cap: MAX_REF_DEPTH = 2
const MAX_REF_DEPTH: usize = 32;
/// Maximum partition lineage steps visited during active-partition lookup.
// resource-cap: MAX_LINEAGE_VISITS = 2
const MAX_LINEAGE_VISITS: usize = 256;
/// Maximum candidate entities retained on an ambiguous pick.
// resource-cap: MAX_CANDIDATE_ENTITIES = 2
const MAX_CANDIDATE_ENTITIES: usize = 64;

/// Expected entity family when resolving a history topology name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TargetKind {
    Body,
    Face,
    Edge,
    Vertex,
    Plane,
    Axis,
    Any,
}

/// Exact outcome of resolving one `HistoryNames.NameID`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ResolvedRef {
    Entities(Vec<EntityRef>),
    PrincipalPlane {
        kind_code: i64,
        normal: [f64; 3],
    },
    PrincipalAxis {
        kind_code: i64,
    },
    Unresolved {
        reason: UnresolvedPickReason,
        candidates: Vec<EntityRef>,
    },
}

/// Unique `node_id` and face-to-edge incidence index for one active partition.
#[derive(Debug, Clone)]
pub(crate) struct PartitionTopology {
    pub(crate) body_id: Option<BodyId>,
    faces_by_node: BTreeMap<u32, FaceId>,
    edges_by_node: BTreeMap<u32, EdgeId>,
    vertices_by_node: BTreeMap<u32, VertexId>,
    edges_by_xmt: BTreeMap<u32, EdgeId>,
    face_edge_xmts: BTreeMap<u32, BTreeSet<u32>>,
}

impl PartitionTopology {
    /// Build a topology index from a parsed Parasolid [`Graph`].
    ///
    /// Duplicate `node_id` values within one family are marked ambiguous and
    /// omitted so lookup never guesses among multiple entities.
    pub(crate) fn from_graph(graph: &Graph, scope: &str, body_id: Option<BodyId>) -> Self {
        let resolved_body = body_id.or_else(|| {
            let mut body_xmts = BTreeSet::new();
            for shell in graph.body_shape_shells() {
                if let Some(xmt) = shell.shell_fields().and_then(|f| f.body.map(u32::from)) {
                    body_xmts.insert(xmt);
                }
            }
            if body_xmts.len() == 1 {
                let xmt = *body_xmts.iter().next()?;
                BodyId::mint(format!("{scope}:body#{xmt}")).ok()
            } else {
                None
            }
        });
        let mut faces_by_node: BTreeMap<u32, FaceId> = BTreeMap::new();
        let mut ambiguous_faces = BTreeSet::new();
        let mut face_node_by_xmt: BTreeMap<u32, u32> = BTreeMap::new();
        for node in graph.of_kind(NodeKind::Face) {
            if let Some(node_id) = node.node_id() {
                if let Ok(face_id) = FaceId::mint(format!("{scope}:face#{}", node.xmt())) {
                    face_node_by_xmt.insert(node.xmt(), node_id);
                    insert_unique(&mut faces_by_node, &mut ambiguous_faces, node_id, face_id);
                }
            }
        }

        let mut edges_by_node: BTreeMap<u32, EdgeId> = BTreeMap::new();
        let mut ambiguous_edges = BTreeSet::new();
        let mut edges_by_xmt: BTreeMap<u32, EdgeId> = BTreeMap::new();
        for node in graph.of_kind(NodeKind::Edge) {
            if let Ok(edge_id) = EdgeId::mint(format!("{scope}:edge#{}", node.xmt())) {
                edges_by_xmt.insert(node.xmt(), edge_id.clone());
                if let Some(node_id) = node.node_id() {
                    insert_unique(&mut edges_by_node, &mut ambiguous_edges, node_id, edge_id);
                }
            }
        }

        let mut vertices_by_node: BTreeMap<u32, VertexId> = BTreeMap::new();
        let mut ambiguous_vertices = BTreeSet::new();
        for node in graph.of_kind(NodeKind::Vertex) {
            if let Some(node_id) = node.node_id() {
                if let Ok(vertex_id) = VertexId::mint(format!("{scope}:vertex#{}", node.xmt())) {
                    insert_unique(
                        &mut vertices_by_node,
                        &mut ambiguous_vertices,
                        node_id,
                        vertex_id,
                    );
                }
            }
        }

        let mut loop_face_node: BTreeMap<u32, u32> = BTreeMap::new();
        for node in graph.of_kind(NodeKind::Loop) {
            if let Some(face_xmt) = node
                .loop_fields()
                .and_then(|fields| fields.face.map(u32::from))
            {
                if let Some(&face_node_id) = face_node_by_xmt.get(&face_xmt) {
                    loop_face_node.insert(node.xmt(), face_node_id);
                }
            }
        }

        let mut face_edge_xmts: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
        for node in graph.of_kind(NodeKind::Fin) {
            let Some(fields) = node.fin_fields() else {
                continue;
            };
            let (Some(loop_xmt), Some(edge_xmt)) =
                (fields.loop_xmt.map(u32::from), fields.edge.map(u32::from))
            else {
                continue;
            };
            if let Some(&face_node_id) = loop_face_node.get(&loop_xmt) {
                face_edge_xmts
                    .entry(face_node_id)
                    .or_default()
                    .insert(edge_xmt);
            }
        }

        Self {
            body_id: resolved_body,
            faces_by_node,
            edges_by_node,
            vertices_by_node,
            edges_by_xmt,
            face_edge_xmts,
        }
    }

    /// Parse a Parasolid transmit payload and index its topology records.
    pub(crate) fn from_parasolid_stream(
        bytes: &[u8],
        scope: &str,
        body_id: Option<BodyId>,
    ) -> Self {
        let graph = Graph::parse(bytes, &ParasolidFixedLayout);
        Self::from_graph(&graph, scope, body_id)
    }

    fn face(&self, node_id: u32) -> Option<FaceId> {
        self.faces_by_node.get(&node_id).cloned()
    }

    fn edge(&self, node_id: u32) -> Option<EdgeId> {
        self.edges_by_node.get(&node_id).cloned()
    }

    fn vertex(&self, node_id: u32) -> Option<VertexId> {
        self.vertices_by_node.get(&node_id).cloned()
    }

    fn shared_edges(&self, face_a: u32, face_b: u32) -> Vec<EdgeId> {
        let (Some(edges_a), Some(edges_b)) = (
            self.face_edge_xmts.get(&face_a),
            self.face_edge_xmts.get(&face_b),
        ) else {
            return Vec::new();
        };
        edges_a
            .intersection(edges_b)
            .filter_map(|xmt| self.edges_by_xmt.get(xmt).cloned())
            .collect()
    }
}

fn insert_unique<T>(
    map: &mut BTreeMap<u32, T>,
    ambiguous: &mut BTreeSet<u32>,
    node_id: u32,
    value: T,
) {
    if ambiguous.contains(&node_id) {
        return;
    }
    if let std::collections::btree_map::Entry::Vacant(e) = map.entry(node_id) {
        e.insert(value);
    } else {
        map.remove(&node_id);
        ambiguous.insert(node_id);
    }
}

/// Exact `HistoryNames` to current-topology resolver backed by Parasolid
/// `node_id` maps and call-table lineage.
#[derive(Debug, Default)]
pub(crate) struct TopologyResolver {
    partitions: BTreeMap<i64, PartitionTopology>,
    imported_bodies: BTreeMap<i64, (i64, BodyId)>,
    name_tags: BTreeMap<i64, Vec<(i64, i64)>>,
    forward_lineage: BTreeMap<i64, BTreeSet<i64>>,
}

impl TopologyResolver {
    /// Build a resolver from `HistoryNames`, optional call records, and live
    /// body partition topology tables.
    pub(crate) fn from_history(
        names: &HistoryNameTable,
        calls: Option<&CallTable>,
        partitions: BTreeMap<i64, PartitionTopology>,
        mut imported_bodies: BTreeMap<i64, (i64, BodyId)>,
    ) -> Self {
        let mut name_tags: BTreeMap<i64, Vec<(i64, i64)>> = BTreeMap::new();
        let mut forward_lineage: BTreeMap<i64, BTreeSet<i64>> = BTreeMap::new();

        if let Some(table) = calls {
            for rec in &table.records {
                let mut used_up = Vec::new();
                let mut changed = Vec::new();
                for entry in &rec.touched {
                    if entry.tags.len() == entry.name_ids.len() {
                        for (&tag, &name_id) in entry.tags.iter().zip(&entry.name_ids) {
                            let canon = names.canonical(name_id);
                            push_unique_pair(&mut name_tags, canon, (entry.partition_id, tag));
                        }
                    }
                    match entry.state {
                        crate::names::TouchState::UsedUp => used_up.push(entry.partition_id),
                        crate::names::TouchState::Changed => changed.push(entry.partition_id),
                        crate::names::TouchState::Kept => {}
                    }
                }
                for &(pid, state) in &rec.partition_states {
                    match state {
                        crate::names::TouchState::UsedUp => used_up.push(pid),
                        crate::names::TouchState::Changed => changed.push(pid),
                        crate::names::TouchState::Kept => {}
                    }
                }
                for entry in &rec.record_entries {
                    if entry.tags.len() == entry.name_ids.len() {
                        for (&tag, &name_id) in entry.tags.iter().zip(&entry.name_ids) {
                            let canon = names.canonical(name_id);
                            push_unique_pair(&mut name_tags, canon, (entry.partition_id, tag));
                        }
                    }
                    if entry.mark == -1 || entry.consumed {
                        used_up.push(entry.partition_id);
                    } else if entry.mark >= 0 {
                        changed.push(entry.partition_id);
                    }
                }
                for old_pid in &used_up {
                    for &new_pid in &changed {
                        if *old_pid != new_pid {
                            forward_lineage.entry(*old_pid).or_default().insert(new_pid);
                        }
                    }
                }
                for created in &rec.created {
                    if let Some(body_id) = partitions
                        .get(&created.partition_id)
                        .and_then(|topo| topo.body_id.clone())
                    {
                        imported_bodies
                            .entry(created.first_id)
                            .or_insert((created.partition_id, body_id));
                    }
                }
                if rec.op_name.as_deref() == Some("MaterializeImportedBodies") {
                    for entry in &rec.record_entries {
                        if let Some(&first_name_id) = entry.name_ids.first() {
                            if let Some((_, imp_id)) = names.unwrap_import_body_name(first_name_id)
                            {
                                if let Some(body_id) = partitions
                                    .get(&entry.partition_id)
                                    .and_then(|topo| topo.body_id.clone())
                                {
                                    imported_bodies
                                        .entry(imp_id)
                                        .or_insert((entry.partition_id, body_id));
                                }
                            }
                        }
                    }
                }
            }
        }

        Self {
            partitions,
            imported_bodies,
            name_tags,
            forward_lineage,
        }
    }

    /// Resolve one `HistoryNames.NameID` against the indexed active partitions.
    pub(crate) fn resolve_name(
        &self,
        names: &HistoryNameTable,
        raw_name_id: u64,
        kind: TargetKind,
    ) -> ResolvedRef {
        let Ok(name_id) = i64::try_from(raw_name_id) else {
            return unresolved_not_found();
        };
        let mut seen = BTreeSet::new();
        self.resolve_inner(names, name_id, kind, 0, &mut seen)
    }

    fn resolve_inner(
        &self,
        names: &HistoryNameTable,
        raw_id: i64,
        kind: TargetKind,
        depth: usize,
        seen: &mut BTreeSet<i64>,
    ) -> ResolvedRef {
        if depth > MAX_REF_DEPTH {
            return unresolved_not_found();
        }
        let id = names.unwrap_wrappers(raw_id);
        if !seen.insert(id) {
            return unresolved_not_found();
        }
        let Some(row) = names.get(id) else {
            return unresolved_not_found();
        };
        match row.kind {
            18 => {
                let Some(target) = names.anchor_target(id) else {
                    return unresolved_not_found();
                };
                self.resolve_inner(names, target, kind, depth + 1, seen)
            }
            16 => resolve_principal(&row.data),
            11 => self.resolve_import(&row.data, kind),
            0 => self.resolve_step_output(names, id, &row.data, kind, depth, seen),
            1 => self.resolve_prefix(names, &row.data, kind, depth, seen),
            5 => self.resolve_group(names, &row.data, TargetKind::Body, depth, seen),
            6 => self.resolve_group(
                names,
                &row.data,
                kind_or(kind, TargetKind::Face),
                depth,
                seen,
            ),
            7 => self.resolve_edge_pair(names, id, &row.data),
            13 => self.resolve_group(
                names,
                &row.data,
                kind_or(kind, TargetKind::Vertex),
                depth,
                seen,
            ),
            8 | 9 | 10 | 20 => unresolved_not_found(),
            _ => unresolved_not_found(),
        }
    }

    fn resolve_import(&self, data: &JsonValue, kind: TargetKind) -> ResolvedRef {
        let Some(body_id_raw) = data.get("bodyID").and_then(JsonValue::as_i64) else {
            return unresolved_not_found();
        };
        let Some((pid, body_id)) = self.imported_bodies.get(&body_id_raw) else {
            return unresolved_not_found();
        };
        match data.get("identifier") {
            Some(JsonValue::Null) | None => {
                if matches!(kind, TargetKind::Body | TargetKind::Any) {
                    ResolvedRef::Entities(vec![EntityRef::Body(body_id.clone())])
                } else {
                    unresolved_not_found()
                }
            }
            Some(val) => {
                let Some(ident) = val.as_i64().and_then(|v| u32::try_from(v).ok()) else {
                    return unresolved_not_found();
                };
                self.lookup_node_in_partition(*pid, ident, kind)
            }
        }
    }

    fn resolve_step_output(
        &self,
        names: &HistoryNameTable,
        canon_id: i64,
        data: &JsonValue,
        kind: TargetKind,
        depth: usize,
        seen: &mut BTreeSet<i64>,
    ) -> ResolvedRef {
        if let Some(entries) = self.name_tags.get(&canon_id) {
            let resolved = self.resolve_tag_entries(entries, kind);
            if !matches!(
                resolved,
                ResolvedRef::Unresolved {
                    reason: UnresolvedPickReason::NotFound,
                    ..
                }
            ) {
                return resolved;
            }
        }
        if let Some(sources) = data
            .get("sourceTopologyNames")
            .and_then(JsonValue::as_array)
        {
            if let [single] = sources.as_slice() {
                if let Some(src_id) = single.as_i64() {
                    if names.get(src_id).is_some_and(|row| row.kind == 11) {
                        return self.resolve_inner(names, src_id, kind, depth + 1, seen);
                    }
                }
            }
        }
        unresolved_not_found()
    }

    fn resolve_prefix(
        &self,
        names: &HistoryNameTable,
        data: &JsonValue,
        kind: TargetKind,
        depth: usize,
        seen: &mut BTreeSet<i64>,
    ) -> ResolvedRef {
        if data.get("qualifier").and_then(JsonValue::as_i64) != Some(BODY_QUALIFIER) {
            return unresolved_not_found();
        }
        let Some(prefix_obj) = data.get("callKeyPrefix") else {
            return unresolved_not_found();
        };
        let Some(step_id) = prefix_obj.get("nodeID").and_then(JsonValue::as_i64) else {
            return unresolved_not_found();
        };
        let prefix = json_i64_list(prefix_obj.get("entropyPrefix"));
        let body_names = names.body_names_for_step(step_id, &prefix);
        if body_names.is_empty() {
            return unresolved_not_found();
        }
        self.collect_unique_refs(
            names,
            &body_names,
            kind_or(kind, TargetKind::Body),
            depth,
            seen,
        )
    }

    fn resolve_group(
        &self,
        names: &HistoryNameTable,
        data: &JsonValue,
        kind: TargetKind,
        depth: usize,
        seen: &mut BTreeSet<i64>,
    ) -> ResolvedRef {
        let originals = json_i64_list(data.get("originals"));
        if originals.is_empty() {
            return unresolved_not_found();
        }
        self.collect_unique_refs(names, &originals, kind, depth, seen)
    }

    fn collect_unique_refs(
        &self,
        names: &HistoryNameTable,
        ids: &[i64],
        kind: TargetKind,
        depth: usize,
        seen: &mut BTreeSet<i64>,
    ) -> ResolvedRef {
        let mut out = BTreeSet::new();
        let mut candidates = BTreeSet::new();
        let mut ambiguous = false;
        for &child_id in ids {
            match self.resolve_inner(names, child_id, kind, depth + 1, seen) {
                ResolvedRef::Entities(entities) => {
                    for entity in entities {
                        out.insert(entity);
                    }
                }
                ResolvedRef::Unresolved {
                    reason: UnresolvedPickReason::MultipleCandidates,
                    candidates: found,
                } => {
                    ambiguous = true;
                    for entity in found {
                        candidates.insert(entity);
                    }
                }
                ResolvedRef::PrincipalPlane { .. }
                | ResolvedRef::PrincipalAxis { .. }
                | ResolvedRef::Unresolved { .. } => {}
            }
        }
        if ambiguous && out.is_empty() {
            return ResolvedRef::Unresolved {
                reason: UnresolvedPickReason::MultipleCandidates,
                candidates: bounded_vec(candidates),
            };
        }
        if out.is_empty() {
            unresolved_not_found()
        } else {
            ResolvedRef::Entities(out.into_iter().collect())
        }
    }

    fn resolve_edge_pair(
        &self,
        names: &HistoryNameTable,
        canon_id: i64,
        data: &JsonValue,
    ) -> ResolvedRef {
        if let Some(entries) = self.name_tags.get(&canon_id) {
            let direct = self.resolve_tag_entries(entries, TargetKind::Edge);
            if matches!(direct, ResolvedRef::Entities(_)) {
                return direct;
            }
        }
        let originals = json_i64_list(data.get("originals"));
        if !originals.is_empty() {
            let mut seen = BTreeSet::new();
            let direct =
                self.collect_unique_refs(names, &originals, TargetKind::Edge, 0, &mut seen);
            if matches!(direct, ResolvedRef::Entities(_)) {
                return direct;
            }
        }
        let side_a =
            self.collect_face_nodes(names, &json_i64_list(data.get("neighborFaceOriginals0")));
        let side_b =
            self.collect_face_nodes(names, &json_i64_list(data.get("neighborFaceOriginals1")));
        if side_a.is_empty() || side_b.is_empty() {
            return unresolved_not_found();
        }
        let mut matched = BTreeSet::new();
        for &(pid_a, node_a) in &side_a {
            let active_a = self.active_partitions_for(pid_a);
            for &(pid_b, node_b) in &side_b {
                if (pid_a, node_a) == (pid_b, node_b) {
                    continue;
                }
                let active_b = self.active_partitions_for(pid_b);
                for pid in active_a.intersection(&active_b) {
                    if let Some(topo) = self.partitions.get(pid) {
                        for edge_id in topo.shared_edges(node_a, node_b) {
                            matched.insert(EntityRef::Edge(edge_id));
                        }
                    }
                }
            }
        }
        single_or_unresolved(matched)
    }

    fn collect_face_nodes(&self, names: &HistoryNameTable, ids: &[i64]) -> BTreeSet<(i64, u32)> {
        let mut out = BTreeSet::new();
        let mut stack: Vec<(i64, usize)> = ids.iter().map(|&id| (id, 0)).collect();
        let mut seen = BTreeSet::new();
        while let Some((raw_id, depth)) = stack.pop() {
            if depth > MAX_REF_DEPTH {
                continue;
            }
            let id = names.unwrap_wrappers(raw_id);
            if !seen.insert(id) {
                continue;
            }
            if let Some(entries) = self.name_tags.get(&id) {
                for &(pid, tag) in entries {
                    if !is_self_tag(tag) {
                        if let Ok(node_id) = u32::try_from(tag) {
                            out.insert((pid, node_id));
                        }
                    }
                }
            }
            let Some(row) = names.get(id) else {
                continue;
            };
            match row.kind {
                11 => {
                    if let (Some(body_id), Some(ident)) = (
                        row.data.get("bodyID").and_then(JsonValue::as_i64),
                        row.data
                            .get("identifier")
                            .and_then(JsonValue::as_i64)
                            .and_then(|v| u32::try_from(v).ok()),
                    ) {
                        if let Some((pid, _)) = self.imported_bodies.get(&body_id) {
                            out.insert((*pid, ident));
                        }
                    }
                }
                18 => {
                    if let Some(target) = names.anchor_target(id) {
                        stack.push((target, depth + 1));
                    }
                }
                6 => {
                    for orig in json_i64_list(row.data.get("originals")) {
                        stack.push((orig, depth + 1));
                    }
                }
                0 => {
                    if let Some(sources) = row
                        .data
                        .get("sourceTopologyNames")
                        .and_then(JsonValue::as_array)
                    {
                        if let [single] = sources.as_slice() {
                            if let Some(src_id) = single.as_i64() {
                                if names.get(src_id).is_some_and(|r| r.kind == 11) {
                                    stack.push((src_id, depth + 1));
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    fn resolve_tag_entries(&self, entries: &[(i64, i64)], kind: TargetKind) -> ResolvedRef {
        let mut matched = BTreeSet::new();
        for &(pid, tag) in entries {
            if is_self_tag(tag) {
                if matches!(kind, TargetKind::Body | TargetKind::Any) {
                    if let Some(body_id) = self
                        .partitions
                        .get(&pid)
                        .and_then(|topo| topo.body_id.clone())
                    {
                        matched.insert(EntityRef::Body(body_id));
                    }
                }
                continue;
            }
            let Ok(node_id) = u32::try_from(tag) else {
                continue;
            };
            match self.lookup_node_in_partition(pid, node_id, kind) {
                ResolvedRef::Entities(entities) => {
                    for entity in entities {
                        matched.insert(entity);
                    }
                }
                ResolvedRef::Unresolved {
                    reason: UnresolvedPickReason::MultipleCandidates,
                    candidates,
                } => {
                    for entity in candidates {
                        matched.insert(entity);
                    }
                }
                ResolvedRef::PrincipalPlane { .. }
                | ResolvedRef::PrincipalAxis { .. }
                | ResolvedRef::Unresolved { .. } => {}
            }
        }
        single_or_unresolved(matched)
    }

    fn lookup_node_in_partition(&self, pid: i64, node_id: u32, kind: TargetKind) -> ResolvedRef {
        let active = self.active_partitions_for(pid);
        let mut matched = BTreeSet::new();
        for active_pid in active {
            let Some(topo) = self.partitions.get(&active_pid) else {
                continue;
            };
            match kind {
                TargetKind::Face | TargetKind::Plane => {
                    if let Some(id) = topo.face(node_id) {
                        matched.insert(EntityRef::Face(id));
                    }
                }
                TargetKind::Edge | TargetKind::Axis => {
                    if let Some(id) = topo.edge(node_id) {
                        matched.insert(EntityRef::Edge(id));
                    }
                }
                TargetKind::Vertex => {
                    if let Some(id) = topo.vertex(node_id) {
                        matched.insert(EntityRef::Vertex(id));
                    }
                }
                TargetKind::Body => {}
                TargetKind::Any => {
                    if let Some(id) = topo.face(node_id) {
                        matched.insert(EntityRef::Face(id));
                    }
                    if let Some(id) = topo.edge(node_id) {
                        matched.insert(EntityRef::Edge(id));
                    }
                    if let Some(id) = topo.vertex(node_id) {
                        matched.insert(EntityRef::Vertex(id));
                    }
                }
            }
        }
        single_or_unresolved(matched)
    }

    fn active_partitions_for(&self, start_pid: i64) -> BTreeSet<i64> {
        if self.partitions.contains_key(&start_pid) {
            return BTreeSet::from([start_pid]);
        }
        let mut out = BTreeSet::new();
        let mut visited = BTreeSet::new();
        let mut queue = VecDeque::new();
        visited.insert(start_pid);
        queue.push_back(start_pid);
        while let Some(pid) = queue.pop_front() {
            if visited.len() > MAX_LINEAGE_VISITS {
                break;
            }
            if let Some(next_pids) = self.forward_lineage.get(&pid) {
                for &next in next_pids {
                    if self.partitions.contains_key(&next) {
                        out.insert(next);
                    } else if visited.insert(next) {
                        queue.push_back(next);
                    }
                }
            }
        }
        out
    }

    /// Build a CADIR [`Picked`] retaining the raw `HistoryNames.NameID`.
    pub(crate) fn build_picked(
        &self,
        names: &HistoryNameTable,
        raw_name_id: u64,
        kind: TargetKind,
    ) -> (Picked, bool) {
        let native = shapr3d_name(raw_name_id);
        match self.resolve_name(names, raw_name_id, kind) {
            ResolvedRef::Entities(entities) => (
                Picked {
                    target: PickTarget::Native { within: None },
                    context: None,
                    native,
                    domain: None,
                    witness: None,
                    resolved: Some(entities),
                    resolution: None,
                },
                false,
            ),
            ResolvedRef::PrincipalPlane { .. } | ResolvedRef::PrincipalAxis { .. } => (
                Picked {
                    target: PickTarget::Native { within: None },
                    context: None,
                    native,
                    domain: None,
                    witness: None,
                    resolved: None,
                    resolution: None,
                },
                false,
            ),
            ResolvedRef::Unresolved { reason, candidates } => (
                Picked {
                    target: PickTarget::Native { within: None },
                    context: None,
                    native,
                    domain: None,
                    witness: None,
                    resolved: None,
                    resolution: Some(PickResolution::Unresolved(UnresolvedPick {
                        reason,
                        candidates: (!candidates.is_empty()).then_some(candidates),
                    })),
                },
                true,
            ),
        }
    }

    /// Build an unordered [`SetSelection`] from a list of `HistoryNames.NameID`s.
    pub(crate) fn build_set_selection(
        &self,
        names: &HistoryNameTable,
        raw_ids: &[u64],
        kind: TargetKind,
    ) -> (SetSelection, usize) {
        let (picks, unresolved) = self.build_dedup_picks(names, raw_ids, kind);
        let selection = Members::new(picks).map_or_else(
            |_| Selection {
                at: Anchor::Current,
                picks: Picks::Unread,
                native: None,
            },
            |members| Selection {
                at: Anchor::Current,
                picks: Picks::Named(members),
                native: None,
            },
        );
        (selection, unresolved)
    }

    /// Build an ordered [`OrderedSelection`] from a list of `HistoryNames.NameID`s.
    pub(crate) fn build_ordered_selection(
        &self,
        names: &HistoryNameTable,
        raw_ids: &[u64],
        kind: TargetKind,
    ) -> (OrderedSelection, usize) {
        let (picks, unresolved) = self.build_dedup_picks(names, raw_ids, kind);
        let selection = Members::new(picks).map_or_else(
            |_| Selection {
                at: Anchor::Current,
                picks: Picks::Unread,
                native: None,
            },
            |members| Selection {
                at: Anchor::Current,
                picks: Picks::Named(members),
                native: None,
            },
        );
        (selection, unresolved)
    }

    fn build_dedup_picks(
        &self,
        names: &HistoryNameTable,
        raw_ids: &[u64],
        kind: TargetKind,
    ) -> (Vec<Picked>, usize) {
        let mut seen = BTreeSet::new();
        let mut out = Vec::with_capacity(raw_ids.len());
        let mut unresolved = 0;
        for &raw_id in raw_ids {
            if !seen.insert(raw_id) {
                continue;
            }
            let (pick, is_unresolved) = self.build_picked(names, raw_id, kind);
            if is_unresolved {
                unresolved += 1;
            }
            out.push(pick);
        }
        (out, unresolved)
    }
}

/// Build a CADIR principal [`PlaneValue`] passing through the world origin.
pub(crate) fn principal_plane_value(
    normal: [f64; 3],
) -> Option<cadmpeg_ir::design::construction::PlaneValue> {
    let x_hint = if normal[0].abs() > 0.5 {
        [0.0, 1.0, 0.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    Some(cadmpeg_ir::design::construction::PlaneValue {
        origin: cadmpeg_ir::units::FinitePoint3::new([0.0, 0.0, 0.0].into())?,
        normal: cadmpeg_ir::units::UnitVector3::normalized(normal.into())?,
        x_axis: cadmpeg_ir::units::UnitVector3::normalized(x_hint.into())?,
    })
}

fn resolve_principal(data: &JsonValue) -> ResolvedRef {
    let Some(kind_code) = data.get("kind").and_then(JsonValue::as_i64) else {
        return unresolved_not_found();
    };
    match kind_code {
        3 => ResolvedRef::PrincipalPlane {
            kind_code,
            normal: [0.0, 0.0, 1.0],
        },
        4 => ResolvedRef::PrincipalPlane {
            kind_code,
            normal: [0.0, 1.0, 0.0],
        },
        5 => ResolvedRef::PrincipalPlane {
            kind_code,
            normal: [1.0, 0.0, 0.0],
        },
        0..=2 => ResolvedRef::PrincipalAxis { kind_code },
        _ => unresolved_not_found(),
    }
}

fn shapr3d_name(raw_name_id: u64) -> Option<NativeName> {
    let encoded = i64::try_from(raw_name_id).ok()?;
    let codec = CodecId::new(crate::dialect::registry_ids::FORMAT)?;
    Some(NativeName {
        codec,
        value: NativeNameValue::Integers(vec![encoded]),
    })
}

const fn is_self_tag(tag: i64) -> bool {
    tag == SELF_TAG_MODERN || tag == SELF_TAG_LEGACY
}

const fn kind_or(preferred: TargetKind, fallback: TargetKind) -> TargetKind {
    match preferred {
        TargetKind::Any => fallback,
        other => other,
    }
}

const fn unresolved_not_found() -> ResolvedRef {
    ResolvedRef::Unresolved {
        reason: UnresolvedPickReason::NotFound,
        candidates: Vec::new(),
    }
}

fn single_or_unresolved(matched: BTreeSet<EntityRef>) -> ResolvedRef {
    match matched.len() {
        0 => unresolved_not_found(),
        1 => ResolvedRef::Entities(matched.into_iter().collect()),
        _ => ResolvedRef::Unresolved {
            reason: UnresolvedPickReason::MultipleCandidates,
            candidates: bounded_vec(matched),
        },
    }
}

fn bounded_vec(entities: BTreeSet<EntityRef>) -> Vec<EntityRef> {
    entities.into_iter().take(MAX_CANDIDATE_ENTITIES).collect()
}

fn push_unique_pair(map: &mut BTreeMap<i64, Vec<(i64, i64)>>, key: i64, pair: (i64, i64)) {
    let entries = map.entry(key).or_default();
    if !entries.contains(&pair) {
        entries.push(pair);
    }
}

fn json_i64_list(value: Option<&JsonValue>) -> Vec<i64> {
    value
        .and_then(JsonValue::as_array)
        .map(|items| items.iter().filter_map(JsonValue::as_i64).collect())
        .unwrap_or_default()
}

/// Active partition topology maps and import bindings loaded from the workspace.
pub(crate) struct ActivePartitions {
    pub(crate) partitions: BTreeMap<i64, PartitionTopology>,
    pub(crate) imported_bodies: BTreeMap<i64, (i64, BodyId)>,
    pub(crate) scan_capped: bool,
}

type PartitionChunks = (i64, Vec<(i64, Vec<u8>)>);

/// Load active body partitions from `BodyRevisionBlocks`,
/// `BodyRevisionPartitions`, or `HistoryImportedBodies` so the history
/// resolver can bind `node_id` values against exact current Parasolid graphs.
pub(crate) fn load_active_partitions(
    db: &SqliteDb<'_>,
    replay: Option<&ReplayResult>,
) -> Result<ActivePartitions, CodecError> {
    let mut partitions = BTreeMap::new();
    let mut imported_bodies = BTreeMap::new();
    let mut scan_capped = false;

    let mut loaded_tier = false;
    if db.has_table("BodyRevisionBlocks") && db.table_has_rows("BodyRevisionBlocks")? {
        let mut by_pid: BTreeMap<i64, PartitionChunks> = BTreeMap::new();
        let outcome = db.scan_table("BodyRevisionBlocks", |row| {
            if row.has_column("IsDeleted") && row.get_bool("IsDeleted").unwrap_or(false) {
                return Ok(());
            }
            let Some(pid) = row.get_i64("PartitionID") else {
                return Ok(());
            };
            let phase = row.get_i64("Phase").unwrap_or(0);
            let chunk_idx = row.get_i64("ChunkIndex").unwrap_or(0);
            let Some(block) = row.get_bytes("Block").filter(|b| !b.is_empty()) else {
                return Ok(());
            };
            let entry = by_pid.entry(pid).or_insert((phase, Vec::new()));
            if phase > entry.0 {
                *entry = (phase, vec![(chunk_idx, block.to_vec())]);
            } else if phase == entry.0 {
                entry.1.push((chunk_idx, block.to_vec()));
            }
            Ok(())
        })?;
        scan_capped |= outcome == ScanOutcome::Capped;
        if !by_pid.is_empty() {
            loaded_tier = true;
            for (pid, (_, mut chunks)) in by_pid {
                if replay.is_some_and(|r| {
                    r.deleted_partitions.contains(&pid)
                        || r.live_instances_for_partition(pid).len() > 1
                }) {
                    continue;
                }
                chunks.sort_by_key(|(idx, _)| *idx);
                let mut joined = Vec::new();
                for (_, bytes) in chunks {
                    joined.extend_from_slice(&bytes);
                }
                let scope = signed_scope("shapr3d:p", pid);
                partitions.insert(
                    pid,
                    PartitionTopology::from_parasolid_stream(&joined, &scope, None),
                );
            }
        }
    }
    if !loaded_tier
        && db.has_table("BodyRevisionPartitions")
        && db.table_has_rows("BodyRevisionPartitions")?
    {
        let mut rows: BTreeMap<i64, (Option<i64>, Option<Vec<u8>>)> = BTreeMap::new();
        let outcome = db.scan_table("BodyRevisionPartitions", |row| {
            let Some(pid) = row.get_i64("PartitionID") else {
                return Ok(());
            };
            let is_deleted =
                row.has_column("IsDeleted") && row.get_bool("IsDeleted").unwrap_or(false);
            let phase = row
                .has_column("Phase")
                .then(|| row.get_i64("Phase").unwrap_or(0));
            let replace = match (rows.get(&pid), phase) {
                (None, _) => true,
                (Some((old, _)), Some(new)) => {
                    old.is_none_or(|p| new > p || (new == p && is_deleted))
                }
                (Some(_), None) => is_deleted,
            };
            if !replace {
                return Ok(());
            }
            if is_deleted {
                rows.insert(pid, (phase, None));
                return Ok(());
            }
            let Some(block) = row.get_bytes("Block").filter(|b| !b.is_empty()) else {
                return Ok(());
            };
            rows.insert(pid, (phase, Some(block.to_vec())));
            Ok(())
        })?;
        scan_capped |= outcome == ScanOutcome::Capped;
        let live_rows: Vec<(i64, Vec<u8>)> = rows
            .into_iter()
            .filter_map(|(pid, (_, maybe_bytes))| Some((pid, maybe_bytes?)))
            .collect();
        if !live_rows.is_empty() {
            loaded_tier = true;
            for (pid, bytes) in live_rows {
                if replay.is_some_and(|r| {
                    r.deleted_partitions.contains(&pid)
                        || r.live_instances_for_partition(pid).len() > 1
                }) {
                    continue;
                }
                let scope = signed_scope("shapr3d:p", pid);
                partitions.insert(
                    pid,
                    PartitionTopology::from_parasolid_stream(&bytes, &scope, None),
                );
            }
        }
    }
    if !loaded_tier && db.has_table("Shapes") && db.table_has_rows("Shapes")? {
        // Shapes workspaces do not emit HistoryImportedBodies entities.
        loaded_tier = true;
    }
    if !loaded_tier
        && db.has_table("HistoryImportedBodies")
        && db.table_has_rows("HistoryImportedBodies")?
    {
        let mut prototypes: BTreeMap<i64, Vec<u8>> = BTreeMap::new();
        if db.has_table("HistoryImportedPrototypes")
            && db.table_has_rows("HistoryImportedPrototypes")?
        {
            let outcome = db.scan_table("HistoryImportedPrototypes", |row| {
                if let (Some(proto_id), Some(bytes)) = (
                    row.get_i64("ImportedPrototypeID"),
                    row.get_bytes("BodyData").filter(|b| !b.is_empty()),
                ) {
                    prototypes.insert(proto_id, bytes.to_vec());
                }
                Ok(())
            })?;
            scan_capped |= outcome == ScanOutcome::Capped;
        }
        let outcome = db.scan_table("HistoryImportedBodies", |row| {
            let Some(imp_id) = row.get_i64("ImportedBodyID") else {
                return Ok(());
            };
            let bytes = if let Some(proto_id) = row.get_i64("ImportedPrototypeID") {
                prototypes.get(&proto_id).cloned()
            } else {
                row.get_bytes("BodyData")
                    .filter(|b| !b.is_empty())
                    .map(<[u8]>::to_vec)
            };
            if let Some(bytes) = bytes {
                let scope = signed_scope("shapr3d:i", imp_id);
                let topo = PartitionTopology::from_parasolid_stream(&bytes, &scope, None);
                if let Some(body_id) = topo.body_id.clone() {
                    imported_bodies.insert(imp_id, (imp_id, body_id));
                }
                partitions.insert(imp_id, topo);
            }
            Ok(())
        })?;
        scan_capped |= outcome == ScanOutcome::Capped;
    }

    Ok(ActivePartitions {
        partitions,
        imported_bodies,
        scan_capped,
    })
}

fn signed_scope(prefix: &str, id: i64) -> String {
    if id >= 0 {
        format!("{prefix}{id}")
    } else {
        format!("{prefix}n{}", id.unsigned_abs())
    }
}
