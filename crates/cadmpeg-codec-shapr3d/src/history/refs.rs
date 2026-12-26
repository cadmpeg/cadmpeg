// SPDX-License-Identifier: Apache-2.0
//! Exact resolution of `Shapr3D` `HistoryNames` identifiers into current
//! bodies, faces, edges, and vertices via Parasolid `node_id` values.
//!
//! A reference whose target no longer exists or cannot be narrowed to a unique
//! entity stays a native `Shapr3D` pick with an `Unresolved` resolution; this
//! module never matches by position, centroid, bounding box, or size.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use cadmpeg_ir::design::names::{
    CodecId, GenerationRole, NameKind, NativeName, NativeNameValue, TopoName,
};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{
    Anchor, Members, OrderedSelection, PickResolution, PickTarget, Picked, Picks, Selection,
    SetSelection, UnresolvedPick, UnresolvedPickReason,
};
use cadmpeg_ir::ids::{BodyId, EdgeId, FaceId, VertexId};
use cadmpeg_parasolid::xt::node_kind::NodeKind;
use cadmpeg_parasolid::xt::topology::Graph;
use serde_json::Value as JsonValue;

use crate::names::{CallTable, HistoryNameTable, BODY_QUALIFIER, SELF_TAG_LEGACY, SELF_TAG_MODERN};

use super::ids::step_feature_id;

/// Maximum wrapper and anchor indirection depth when resolving a name.
// resource-cap: MAX_REF_DEPTH = 2
const MAX_REF_DEPTH: usize = 32;
/// Maximum graph visits performed while resolving one history reference.
// resource-cap: MAX_REF_VISITS = 2
const MAX_REF_VISITS: usize = 4096;
/// Maximum partition lineage steps visited during active-partition lookup.
// resource-cap: MAX_LINEAGE_VISITS = 2
const MAX_LINEAGE_VISITS: usize = 256;
/// Maximum forward lineage edges recorded across a workspace call table.
// resource-cap: MAX_LINEAGE_EDGES = 2
const MAX_LINEAGE_EDGES: usize = 16_384;
/// Maximum candidate entities retained on an ambiguous pick.
// resource-cap: MAX_CANDIDATE_ENTITIES = 2
const MAX_CANDIDATE_ENTITIES: usize = 64;

/// Expected entity family when resolving a history topology name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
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

/// Unique `node_id` and incidence index for one live decoded partition.
#[derive(Debug, Clone)]
pub(crate) struct PartitionTopology {
    pub(crate) body_id: Option<BodyId>,
    faces_by_node: BTreeMap<u32, FaceId>,
    edges_by_node: BTreeMap<u32, EdgeId>,
    vertices_by_node: BTreeMap<u32, VertexId>,
    edges_by_xmt: BTreeMap<u32, EdgeId>,
    face_edge_xmts: BTreeMap<u32, BTreeSet<u32>>,
    face_edges: BTreeMap<FaceId, BTreeSet<EdgeId>>,
    edge_vertices: BTreeMap<EdgeId, BTreeSet<u32>>,
    face_body: BTreeMap<FaceId, BodyId>,
    edge_body: BTreeMap<EdgeId, BodyId>,
}

impl PartitionTopology {
    /// Build a topology index from a parsed Parasolid [`Graph`].
    ///
    /// Duplicate `node_id` values within one family are marked ambiguous and
    /// omitted so lookup never guesses among multiple entities.
    pub(crate) fn from_graph(graph: &Graph, scope: &str, body_id: Option<BodyId>) -> Self {
        let mut shell_body: BTreeMap<u32, BodyId> = BTreeMap::new();
        let mut body_xmts = BTreeSet::new();
        for shell in graph.body_shape_shells() {
            if let Some(xmt) = shell.shell_fields().and_then(|f| f.body.map(u32::from)) {
                body_xmts.insert(xmt);
                if let Ok(bid) = BodyId::mint(format!("{scope}:body#{xmt}")) {
                    shell_body.insert(shell.xmt(), bid);
                }
            }
        }
        let resolved_body = body_id.or_else(|| {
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
        let mut face_id_by_xmt: BTreeMap<u32, FaceId> = BTreeMap::new();
        let mut face_body: BTreeMap<FaceId, BodyId> = BTreeMap::new();
        for node in graph.of_kind(NodeKind::Face) {
            if let Ok(face_id) = FaceId::mint(format!("{scope}:face#{}", node.xmt())) {
                face_id_by_xmt.insert(node.xmt(), face_id.clone());
                if let Some(owner) = node
                    .face_fields()
                    .and_then(|f| f.shell.map(u32::from))
                    .and_then(|sx| shell_body.get(&sx).cloned())
                    .or_else(|| resolved_body.clone())
                {
                    face_body.insert(face_id.clone(), owner);
                }
                if let Some(node_id) = node.node_id() {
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
        let mut loop_face_id: BTreeMap<u32, FaceId> = BTreeMap::new();
        for node in graph.of_kind(NodeKind::Loop) {
            if let Some(face_xmt) = node
                .loop_fields()
                .and_then(|fields| fields.face.map(u32::from))
            {
                if let Some(&face_node_id) = face_node_by_xmt.get(&face_xmt) {
                    loop_face_node.insert(node.xmt(), face_node_id);
                }
                if let Some(face_id) = face_id_by_xmt.get(&face_xmt) {
                    loop_face_id.insert(node.xmt(), face_id.clone());
                }
            }
        }

        let mut face_edge_xmts: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
        let mut face_edges: BTreeMap<FaceId, BTreeSet<EdgeId>> = BTreeMap::new();
        let mut edge_vertices: BTreeMap<EdgeId, BTreeSet<u32>> = BTreeMap::new();
        let mut edge_body: BTreeMap<EdgeId, BodyId> = BTreeMap::new();
        let mut ambiguous_edge_bodies = BTreeSet::new();
        for node in graph.of_kind(NodeKind::Fin) {
            let Some(fields) = node.fin_fields() else {
                continue;
            };
            let Some(edge_xmt) = fields.edge.map(u32::from) else {
                continue;
            };
            let edge_id = edges_by_xmt.get(&edge_xmt);
            if let (Some(edge_id), Some(vtx_xmt)) = (edge_id, fields.vertex.map(u32::from)) {
                edge_vertices
                    .entry(edge_id.clone())
                    .or_default()
                    .insert(vtx_xmt);
            }
            let Some(loop_xmt) = fields.loop_xmt.map(u32::from) else {
                continue;
            };
            if let Some(&face_node_id) = loop_face_node.get(&loop_xmt) {
                face_edge_xmts
                    .entry(face_node_id)
                    .or_default()
                    .insert(edge_xmt);
            }
            if let (Some(face_id), Some(edge_id)) = (loop_face_id.get(&loop_xmt), edge_id) {
                face_edges
                    .entry(face_id.clone())
                    .or_default()
                    .insert(edge_id.clone());
                if let Some(owner) = face_body.get(face_id) {
                    if !ambiguous_edge_bodies.contains(edge_id) {
                        match edge_body.get(edge_id) {
                            None => {
                                edge_body.insert(edge_id.clone(), owner.clone());
                            }
                            Some(existing) if existing == owner => {}
                            Some(_) => {
                                edge_body.remove(edge_id);
                                ambiguous_edge_bodies.insert(edge_id.clone());
                            }
                        }
                    }
                }
            }
        }
        if let Some(single_body) = &resolved_body {
            for edge_id in edges_by_xmt.values() {
                if !ambiguous_edge_bodies.contains(edge_id) {
                    edge_body
                        .entry(edge_id.clone())
                        .or_insert_with(|| single_body.clone());
                }
            }
        }

        Self {
            body_id: resolved_body,
            faces_by_node,
            edges_by_node,
            vertices_by_node,
            edges_by_xmt,
            face_edge_xmts,
            face_edges,
            edge_vertices,
            face_body,
            edge_body,
        }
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

    fn face_contains_all_edges(&self, face_id: &FaceId, required: &BTreeSet<EdgeId>) -> bool {
        let Some(edges) = self.face_edges.get(face_id) else {
            return false;
        };
        required.iter().all(|edge| edges.contains(edge))
    }

    fn edges_share_vertex(&self, a: &EdgeId, b: &EdgeId) -> bool {
        let (Some(va), Some(vb)) = (self.edge_vertices.get(a), self.edge_vertices.get(b)) else {
            return false;
        };
        va.intersection(vb).next().is_some()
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

struct VisitState {
    remaining: usize,
    in_progress: BTreeSet<(i64, TargetKind)>,
    memo: BTreeMap<(i64, TargetKind), ResolvedRef>,
}

impl VisitState {
    fn new() -> Self {
        Self {
            remaining: MAX_REF_VISITS,
            in_progress: BTreeSet::new(),
            memo: BTreeMap::new(),
        }
    }

    fn spend(&mut self) -> bool {
        if self.remaining == 0 {
            return false;
        }
        self.remaining -= 1;
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum TopoKey {
    Partition(i64),
    Import(i64),
}

/// Exact `HistoryNames` to current-topology resolver backed by live Parasolid
/// `node_id` indexes supplied by the body decoder and call-table lineage.
#[derive(Debug)]
pub(crate) struct TopologyResolver<'a> {
    partitions: &'a BTreeMap<i64, PartitionTopology>,
    imported_topologies: &'a BTreeMap<i64, (BodyId, PartitionTopology)>,
    imported_bodies: BTreeMap<i64, (TopoKey, BodyId)>,
    name_tags: BTreeMap<i64, Vec<(i64, i64)>>,
    forward_lineage: BTreeMap<i64, BTreeSet<i64>>,
    extrude_steps: BTreeSet<i64>,
    generated_face_names: RefCell<BTreeMap<FaceId, TopoName>>,
}

impl<'a> TopologyResolver<'a> {
    /// Build a resolver from `HistoryNames`, optional call records, live body
    /// partition topologies decoded by `bodies.rs`, and the set of `Extrude`
    /// step node IDs present in the history tree.
    pub(crate) fn from_history(
        names: &HistoryNameTable,
        calls: Option<&CallTable>,
        partitions: &'a BTreeMap<i64, PartitionTopology>,
        imported_topologies: &'a BTreeMap<i64, (BodyId, PartitionTopology)>,
        extrude_steps: &BTreeSet<i64>,
    ) -> Self {
        let mut imported_bodies: BTreeMap<i64, (TopoKey, BodyId)> = BTreeMap::new();
        for (&imp_id, (body_id, _)) in imported_topologies {
            imported_bodies.insert(imp_id, (TopoKey::Import(imp_id), body_id.clone()));
        }

        let mut name_tags: BTreeMap<i64, Vec<(i64, i64)>> = BTreeMap::new();
        let mut forward_lineage: BTreeMap<i64, BTreeSet<i64>> = BTreeMap::new();
        let mut lineage_edges = 0usize;

        if let Some(table) = calls {
            for rec in &table.records {
                let mut used_up = BTreeSet::new();
                let mut changed = BTreeSet::new();
                for entry in &rec.touched {
                    if entry.tags.len() == entry.name_ids.len() {
                        for (&tag, &name_id) in entry.tags.iter().zip(&entry.name_ids) {
                            let canon = names.canonical(name_id);
                            push_unique_pair(&mut name_tags, canon, (entry.partition_id, tag));
                        }
                    }
                    match entry.state {
                        crate::names::TouchState::UsedUp => {
                            used_up.insert(entry.partition_id);
                        }
                        crate::names::TouchState::Changed => {
                            changed.insert(entry.partition_id);
                        }
                        crate::names::TouchState::Kept => {}
                    }
                }
                for &(pid, state) in &rec.partition_states {
                    match state {
                        crate::names::TouchState::UsedUp => {
                            used_up.insert(pid);
                        }
                        crate::names::TouchState::Changed => {
                            changed.insert(pid);
                        }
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
                        used_up.insert(entry.partition_id);
                    } else if entry.mark >= 0 {
                        changed.insert(entry.partition_id);
                    }
                }
                if lineage_edges < MAX_LINEAGE_EDGES {
                    'lineage: for &old_pid in &used_up {
                        for &new_pid in &changed {
                            if old_pid == new_pid {
                                continue;
                            }
                            if forward_lineage.entry(old_pid).or_default().insert(new_pid) {
                                lineage_edges += 1;
                                if lineage_edges >= MAX_LINEAGE_EDGES {
                                    break 'lineage;
                                }
                            }
                        }
                    }
                }
                if rec.op_name.as_deref() == Some("MaterializeImportedBodies") {
                    for created in &rec.created {
                        if let Some(body_id) = partitions
                            .get(&created.partition_id)
                            .and_then(|topo| topo.body_id.clone())
                        {
                            imported_bodies
                                .entry(created.first_id)
                                .or_insert((TopoKey::Partition(created.partition_id), body_id));
                        }
                    }
                    for entry in &rec.record_entries {
                        if let Some(&first_name_id) = entry.name_ids.first() {
                            if let Some((_, imp_id)) = names.unwrap_import_body_name(first_name_id)
                            {
                                if let Some(body_id) = partitions
                                    .get(&entry.partition_id)
                                    .and_then(|topo| topo.body_id.clone())
                                {
                                    imported_bodies.entry(imp_id).or_insert((
                                        TopoKey::Partition(entry.partition_id),
                                        body_id,
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }

        Self {
            partitions,
            imported_topologies,
            imported_bodies,
            name_tags,
            forward_lineage,
            extrude_steps: extrude_steps.clone(),
            generated_face_names: RefCell::new(BTreeMap::new()),
        }
    }

    /// Take all neutral [`TopoName::Generated`] face names assigned while
    /// resolving uniquely matched `Extrude` `type 1` references.
    pub(crate) fn take_generated_face_names(&self) -> BTreeMap<FaceId, TopoName> {
        std::mem::take(&mut *self.generated_face_names.borrow_mut())
    }

    fn topology(&self, key: TopoKey) -> Option<&PartitionTopology> {
        match key {
            TopoKey::Partition(pid) => self.partitions.get(&pid),
            TopoKey::Import(imp_id) => self.imported_topologies.get(&imp_id).map(|(_, topo)| topo),
        }
    }

    fn body_of_entity(&self, entity: &EntityRef) -> Option<BodyId> {
        match entity {
            EntityRef::Body(body_id) => Some(body_id.clone()),
            EntityRef::Face(face_id) => self
                .partitions
                .values()
                .chain(self.imported_topologies.values().map(|(_, t)| t))
                .find_map(|topo| {
                    topo.face_body.get(face_id).cloned().or_else(|| {
                        topo.face_edges
                            .contains_key(face_id)
                            .then(|| topo.body_id.clone())
                            .flatten()
                    })
                }),
            EntityRef::Edge(edge_id) => self
                .partitions
                .values()
                .chain(self.imported_topologies.values().map(|(_, t)| t))
                .find_map(|topo| topo.edge_body.get(edge_id).cloned()),
            _ => None,
        }
    }

    fn topo_for_face(&self, face_id: &FaceId) -> Option<&PartitionTopology> {
        self.partitions
            .values()
            .chain(self.imported_topologies.values().map(|(_, t)| t))
            .find(|topo| {
                topo.face_body.contains_key(face_id) || topo.face_edges.contains_key(face_id)
            })
    }

    fn topo_for_edge(&self, edge_id: &EdgeId) -> Option<&PartitionTopology> {
        self.partitions
            .values()
            .chain(self.imported_topologies.values().map(|(_, t)| t))
            .find(|topo| {
                topo.edge_vertices.contains_key(edge_id) || topo.edge_body.contains_key(edge_id)
            })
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
        let mut state = VisitState::new();
        self.resolve_inner(names, name_id, kind, 0, &mut state)
    }

    fn resolve_inner(
        &self,
        names: &HistoryNameTable,
        raw_id: i64,
        kind: TargetKind,
        depth: usize,
        state: &mut VisitState,
    ) -> ResolvedRef {
        if depth > MAX_REF_DEPTH || !state.spend() {
            return unresolved_not_found();
        }
        let id = names.unwrap_wrappers(raw_id);
        let key = (id, kind);
        if let Some(cached) = state.memo.get(&key) {
            return cached.clone();
        }
        if !state.in_progress.insert(key) {
            return unresolved_not_found();
        }
        let before_rem = state.remaining;
        let result = match names.get(id) {
            None => unresolved_not_found(),
            Some(row) => match row.kind {
                18 => match names.anchor_target(id) {
                    Some(target) => self.resolve_inner(names, target, kind, depth + 1, state),
                    None => unresolved_not_found(),
                },
                16 => resolve_principal(&row.data),
                11 => self.resolve_import(&row.data, kind),
                0 => self.resolve_step_output(names, id, &row.data, kind, depth, state),
                1 => self.resolve_prefix(names, &row.data, kind, depth, state),
                5 => self.resolve_group(names, &row.data, TargetKind::Body, depth, state),
                6 => self.resolve_group(
                    names,
                    &row.data,
                    kind_or(kind, TargetKind::Face),
                    depth,
                    state,
                ),
                7 => self.resolve_edge_pair(names, id, &row.data, depth, state),
                8 => self.resolve_weak_body(names, &row.data, depth, state),
                9 => self.resolve_weak_face(names, &row.data, depth, state),
                10 => self.resolve_weak_edge(names, &row.data, depth, state),
                13 => self.resolve_group(
                    names,
                    &row.data,
                    kind_or(kind, TargetKind::Vertex),
                    depth,
                    state,
                ),
                _ => unresolved_not_found(),
            },
        };
        state.in_progress.remove(&key);
        if state.remaining > 0
            && (matches!(result, ResolvedRef::Entities(_)) || state.remaining == before_rem)
        {
            state.memo.insert(key, result.clone());
        }
        result
    }

    fn resolve_import(&self, data: &JsonValue, kind: TargetKind) -> ResolvedRef {
        let Some(body_id_raw) = data.get("bodyID").and_then(JsonValue::as_i64) else {
            return unresolved_not_found();
        };
        let Some((source, body_id)) = self.imported_bodies.get(&body_id_raw) else {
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
                self.lookup_node_in_source(*source, ident, kind)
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
        state: &mut VisitState,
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
                        return self.resolve_inner(names, src_id, kind, depth + 1, state);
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
        state: &mut VisitState,
    ) -> ResolvedRef {
        let Some(qualifier) = data.get("qualifier").and_then(JsonValue::as_i64) else {
            return unresolved_not_found();
        };
        let target_kind = match qualifier {
            BODY_QUALIFIER => kind_or(kind, TargetKind::Body),
            0..=2 => match kind {
                TargetKind::Body | TargetKind::Edge | TargetKind::Vertex => {
                    return unresolved_not_found();
                }
                TargetKind::Plane => TargetKind::Plane,
                TargetKind::Face | TargetKind::Axis | TargetKind::Any => TargetKind::Face,
            },
            _ => return unresolved_not_found(),
        };
        let Some(prefix_obj) = data.get("callKeyPrefix") else {
            return unresolved_not_found();
        };
        let Some(step_id) = prefix_obj.get("nodeID").and_then(JsonValue::as_i64) else {
            return unresolved_not_found();
        };
        let prefix = json_i64_list(prefix_obj.get("entropyPrefix"));
        let matches = names.names_for_step_and_qualifier(step_id, qualifier, &prefix);
        if matches.is_empty() {
            return unresolved_not_found();
        }
        self.collect_unique_refs(names, &matches, target_kind, depth, state)
    }

    fn resolve_group(
        &self,
        names: &HistoryNameTable,
        data: &JsonValue,
        kind: TargetKind,
        depth: usize,
        state: &mut VisitState,
    ) -> ResolvedRef {
        let originals = json_i64_list(data.get("originals"));
        if originals.is_empty() {
            return unresolved_not_found();
        }
        self.collect_unique_refs(names, &originals, kind, depth, state)
    }

    fn collect_unique_refs(
        &self,
        names: &HistoryNameTable,
        ids: &[i64],
        kind: TargetKind,
        depth: usize,
        state: &mut VisitState,
    ) -> ResolvedRef {
        let mut out = BTreeSet::new();
        let mut ambiguous = false;
        for &child_id in ids {
            if state.remaining == 0 {
                break;
            }
            match self.resolve_inner(names, child_id, kind, depth + 1, state) {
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
                        out.insert(entity);
                    }
                }
                ResolvedRef::PrincipalPlane { .. }
                | ResolvedRef::PrincipalAxis { .. }
                | ResolvedRef::Unresolved { .. } => {}
            }
        }
        if ambiguous && out.len() <= 1 {
            return ResolvedRef::Unresolved {
                reason: UnresolvedPickReason::MultipleCandidates,
                candidates: bounded_vec(out),
            };
        }
        single_or_unresolved(out)
    }

    fn resolve_edge_pair(
        &self,
        names: &HistoryNameTable,
        canon_id: i64,
        data: &JsonValue,
        depth: usize,
        state: &mut VisitState,
    ) -> ResolvedRef {
        if let Some(entries) = self.name_tags.get(&canon_id) {
            let direct = self.resolve_tag_entries(entries, TargetKind::Edge);
            if matches!(direct, ResolvedRef::Entities(_)) {
                return direct;
            }
        }
        let originals = json_i64_list(data.get("originals"));
        if !originals.is_empty() {
            let direct =
                self.collect_unique_refs(names, &originals, TargetKind::Edge, depth, state);
            if matches!(direct, ResolvedRef::Entities(_)) {
                return direct;
            }
        }
        let faces_a = json_i64_list(data.get("neighborFaceOriginals0"));
        let faces_b = json_i64_list(data.get("neighborFaceOriginals1"));
        self.shared_edges_for_face_sets(names, &faces_a, &faces_b, depth, state)
    }

    fn shared_edges_for_face_sets(
        &self,
        names: &HistoryNameTable,
        faces_a: &[i64],
        faces_b: &[i64],
        depth: usize,
        state: &mut VisitState,
    ) -> ResolvedRef {
        if faces_a.is_empty() || faces_b.is_empty() {
            return unresolved_not_found();
        }
        let side_a = self.collect_face_nodes(names, faces_a, depth + 1, state);
        let side_b = self.collect_face_nodes(names, faces_b, depth + 1, state);
        if side_a.is_empty() || side_b.is_empty() {
            return unresolved_not_found();
        }
        let mut matched = BTreeSet::new();
        for &(key_a, node_a) in &side_a {
            let active_a = self.active_sources_for(key_a);
            for &(key_b, node_b) in &side_b {
                if !state.spend() {
                    return unresolved_not_found();
                }
                if (key_a, node_a) == (key_b, node_b) {
                    continue;
                }
                let active_b = self.active_sources_for(key_b);
                for key in active_a.intersection(&active_b) {
                    if let Some(topo) = self.topology(*key) {
                        for edge_id in topo.shared_edges(node_a, node_b) {
                            matched.insert(EntityRef::Edge(edge_id));
                        }
                    }
                }
            }
        }
        single_or_unresolved(matched)
    }

    fn resolve_weak_body(
        &self,
        names: &HistoryNameTable,
        data: &JsonValue,
        depth: usize,
        state: &mut VisitState,
    ) -> ResolvedRef {
        let weak_res = data
            .get("weakName")
            .and_then(JsonValue::as_i64)
            .map_or_else(unresolved_not_found, |id| {
                self.resolve_inner(names, id, TargetKind::Body, depth + 1, state)
            });
        let face_names = json_i64_list(data.get("faceNames"));
        let edge_names = json_i64_list(data.get("edgeNames"));
        if face_names.is_empty() && edge_names.is_empty() {
            return match weak_res {
                ResolvedRef::Entities(ref items) if items.len() == 1 => weak_res,
                _ => unresolved_not_found(),
            };
        }
        let mut owners = BTreeSet::new();
        for fid in face_names {
            if let ResolvedRef::Entities(items) =
                self.resolve_inner(names, fid, TargetKind::Face, depth + 1, state)
            {
                for item in items {
                    if let Some(body_id) = self.body_of_entity(&item) {
                        owners.insert(body_id);
                    }
                }
            }
        }
        for eid in edge_names {
            if let ResolvedRef::Entities(items) =
                self.resolve_inner(names, eid, TargetKind::Edge, depth + 1, state)
            {
                for item in items {
                    if let Some(body_id) = self.body_of_entity(&item) {
                        owners.insert(body_id);
                    }
                }
            }
        }
        if owners.is_empty() {
            return unresolved_not_found();
        }
        if owners.len() > 1 {
            return ResolvedRef::Unresolved {
                reason: UnresolvedPickReason::MultipleCandidates,
                candidates: bounded_vec(owners.into_iter().map(EntityRef::Body).collect()),
            };
        }
        let Some(owner) = owners.into_iter().next() else {
            return unresolved_not_found();
        };
        let owner_ref = EntityRef::Body(owner);
        match weak_res {
            ResolvedRef::Entities(items) => {
                if items.contains(&owner_ref) {
                    ResolvedRef::Entities(vec![owner_ref])
                } else {
                    ResolvedRef::Unresolved {
                        reason: UnresolvedPickReason::ConflictingIdentities,
                        candidates: bounded_vec(
                            items
                                .into_iter()
                                .chain(std::iter::once(owner_ref))
                                .collect(),
                        ),
                    }
                }
            }
            ResolvedRef::Unresolved {
                reason: UnresolvedPickReason::MultipleCandidates,
                candidates,
            } => {
                if candidates.contains(&owner_ref) {
                    ResolvedRef::Entities(vec![owner_ref])
                } else {
                    ResolvedRef::Unresolved {
                        reason: UnresolvedPickReason::ConflictingIdentities,
                        candidates,
                    }
                }
            }
            _ => unresolved_not_found(),
        }
    }

    fn resolve_weak_face(
        &self,
        names: &HistoryNameTable,
        data: &JsonValue,
        depth: usize,
        state: &mut VisitState,
    ) -> ResolvedRef {
        let weak_res = data
            .get("weakName")
            .and_then(JsonValue::as_i64)
            .map_or_else(unresolved_not_found, |id| {
                self.resolve_inner(names, id, TargetKind::Face, depth + 1, state)
            });
        let mut candidates: BTreeSet<EntityRef> = match weak_res {
            ResolvedRef::Entities(items) => items.into_iter().collect(),
            ResolvedRef::Unresolved {
                reason: UnresolvedPickReason::MultipleCandidates,
                candidates: items,
            } => items.into_iter().collect(),
            _ => return unresolved_not_found(),
        };
        if let Some(parent_id) = data.get("parentBodyName").and_then(JsonValue::as_i64) {
            if let ResolvedRef::Entities(items) =
                self.resolve_inner(names, parent_id, TargetKind::Body, depth + 1, state)
            {
                if let [EntityRef::Body(parent_body)] = items.as_slice() {
                    candidates
                        .retain(|entity| self.body_of_entity(entity).as_ref() == Some(parent_body));
                }
            }
        }
        if candidates.is_empty() {
            return unresolved_not_found();
        }
        let mut edge_ids = BTreeSet::new();
        if let Some(corners) = data.get("corners").and_then(JsonValue::as_array) {
            for pair in corners {
                for eid in json_i64_list(Some(pair)) {
                    edge_ids.insert(eid);
                }
            }
        }
        for eid in json_i64_list(data.get("unsortedEdges")) {
            edge_ids.insert(eid);
        }
        if edge_ids.is_empty() {
            return single_or_unresolved(candidates);
        }
        let mut resolved_edges = BTreeSet::new();
        for eid in edge_ids {
            if let ResolvedRef::Entities(items) =
                self.resolve_inner(names, eid, TargetKind::Edge, depth + 1, state)
            {
                if let [EntityRef::Edge(edge_id)] = items.as_slice() {
                    resolved_edges.insert(edge_id.clone());
                }
            }
        }
        if resolved_edges.is_empty() {
            return unresolved_not_found();
        }
        candidates.retain(|entity| {
            let EntityRef::Face(face_id) = entity else {
                return false;
            };
            self.topo_for_face(face_id)
                .is_some_and(|topo| topo.face_contains_all_edges(face_id, &resolved_edges))
        });
        single_or_unresolved(candidates)
    }

    fn resolve_weak_edge(
        &self,
        names: &HistoryNameTable,
        data: &JsonValue,
        depth: usize,
        state: &mut VisitState,
    ) -> ResolvedRef {
        let weak_res = data
            .get("weakName")
            .and_then(JsonValue::as_i64)
            .map_or_else(unresolved_not_found, |id| {
                self.resolve_inner(names, id, TargetKind::Edge, depth + 1, state)
            });
        let parent_body = data
            .get("parentBodyName")
            .and_then(JsonValue::as_i64)
            .and_then(|parent_id| {
                match self.resolve_inner(names, parent_id, TargetKind::Body, depth + 1, state) {
                    ResolvedRef::Entities(items) => match items.as_slice() {
                        [EntityRef::Body(body_id)] => Some(body_id.clone()),
                        _ => None,
                    },
                    _ => None,
                }
            });

        let fins = data.get("fins").and_then(JsonValue::as_array);
        let Some(fins) = fins.filter(|items| !items.is_empty()) else {
            let mut candidates: BTreeSet<EntityRef> = match weak_res {
                ResolvedRef::Entities(items) => items.into_iter().collect(),
                ResolvedRef::Unresolved {
                    reason: UnresolvedPickReason::MultipleCandidates,
                    candidates: items,
                } => items.into_iter().collect(),
                _ => return unresolved_not_found(),
            };
            if let Some(ref body_id) = parent_body {
                candidates.retain(|entity| self.body_of_entity(entity).as_ref() == Some(body_id));
            }
            return single_or_unresolved(candidates);
        };

        let mut fin_faces = Vec::new();
        let mut adj_edge_ids = BTreeSet::new();
        for fin in fins {
            if let Some(face_id) = fin.get("originalFace").and_then(JsonValue::as_i64) {
                fin_faces.push(face_id);
            }
            if let Some(next_id) = fin.get("nextFinEdge").and_then(JsonValue::as_i64) {
                adj_edge_ids.insert(next_id);
            }
            if let Some(prev_id) = fin.get("prevFinEdge").and_then(JsonValue::as_i64) {
                adj_edge_ids.insert(prev_id);
            }
        }
        let mut candidates: BTreeSet<EntityRef> = BTreeSet::new();
        if fin_faces.len() >= 2 {
            let shared = self.shared_edges_for_face_sets(
                names,
                &[fin_faces[0]],
                &[fin_faces[1]],
                depth,
                state,
            );
            match shared {
                ResolvedRef::Entities(items) => candidates.extend(items),
                ResolvedRef::Unresolved {
                    reason: UnresolvedPickReason::MultipleCandidates,
                    candidates: items,
                } => candidates.extend(items),
                _ => {}
            }
        }
        if let Some(ref body_id) = parent_body {
            candidates.retain(|entity| self.body_of_entity(entity).as_ref() == Some(body_id));
        }
        if candidates.len() > 1 && !adj_edge_ids.is_empty() {
            let mut resolved_adj = Vec::new();
            for eid in adj_edge_ids {
                if let ResolvedRef::Entities(items) =
                    self.resolve_inner(names, eid, TargetKind::Edge, depth + 1, state)
                {
                    if let [EntityRef::Edge(edge_id)] = items.as_slice() {
                        resolved_adj.push(edge_id.clone());
                    }
                }
            }
            if !resolved_adj.is_empty() {
                let narrowed: BTreeSet<EntityRef> = candidates
                    .iter()
                    .filter(|entity| {
                        let EntityRef::Edge(edge_id) = entity else {
                            return false;
                        };
                        self.topo_for_edge(edge_id).is_some_and(|topo| {
                            resolved_adj
                                .iter()
                                .all(|adj| topo.edges_share_vertex(edge_id, adj))
                        })
                    })
                    .cloned()
                    .collect();
                if !narrowed.is_empty() {
                    candidates = narrowed;
                }
            }
        }
        match weak_res {
            ResolvedRef::Entities(items) => {
                let weak_set: BTreeSet<EntityRef> = items.into_iter().collect();
                if candidates.is_empty() {
                    unresolved_not_found()
                } else {
                    let inter: BTreeSet<EntityRef> =
                        candidates.intersection(&weak_set).cloned().collect();
                    single_or_unresolved(inter)
                }
            }
            ResolvedRef::Unresolved {
                reason: UnresolvedPickReason::MultipleCandidates,
                candidates: weak_cands,
            } => {
                let weak_set: BTreeSet<EntityRef> = weak_cands.into_iter().collect();
                let inter: BTreeSet<EntityRef> =
                    candidates.intersection(&weak_set).cloned().collect();
                single_or_unresolved(inter)
            }
            _ => single_or_unresolved(candidates),
        }
    }

    fn collect_face_nodes(
        &self,
        names: &HistoryNameTable,
        ids: &[i64],
        start_depth: usize,
        state: &mut VisitState,
    ) -> BTreeSet<(TopoKey, u32)> {
        let mut out = BTreeSet::new();
        let mut stack: Vec<(i64, usize)> = ids.iter().map(|&id| (id, start_depth)).collect();
        let mut seen = BTreeSet::new();
        while let Some((raw_id, depth)) = stack.pop() {
            if depth > MAX_REF_DEPTH || !state.spend() {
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
                            out.insert((TopoKey::Partition(pid), node_id));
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
                        if let Some((source, _)) = self.imported_bodies.get(&body_id) {
                            out.insert((*source, ident));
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
            let source = TopoKey::Partition(pid);
            if is_self_tag(tag) {
                if matches!(kind, TargetKind::Body | TargetKind::Any) {
                    if let Some(body_id) =
                        self.topology(source).and_then(|topo| topo.body_id.clone())
                    {
                        matched.insert(EntityRef::Body(body_id));
                    }
                }
                continue;
            }
            let Ok(node_id) = u32::try_from(tag) else {
                continue;
            };
            match self.lookup_node_in_source(source, node_id, kind) {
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

    fn lookup_node_in_source(
        &self,
        source: TopoKey,
        node_id: u32,
        kind: TargetKind,
    ) -> ResolvedRef {
        let active = self.active_sources_for(source);
        let mut matched = BTreeSet::new();
        for active_key in active {
            let Some(topo) = self.topology(active_key) else {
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

    fn active_sources_for(&self, start: TopoKey) -> BTreeSet<TopoKey> {
        let start_pid = match start {
            TopoKey::Import(imp_id) => {
                return if self.imported_topologies.contains_key(&imp_id) {
                    BTreeSet::from([start])
                } else {
                    BTreeSet::new()
                };
            }
            TopoKey::Partition(pid) => pid,
        };
        if self.partitions.contains_key(&start_pid) {
            return BTreeSet::from([start]);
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
                        out.insert(TopoKey::Partition(next));
                    } else if visited.insert(next) {
                        queue.push_back(next);
                    }
                }
            }
        }
        out
    }

    fn extrude_generated_target(
        &self,
        names: &HistoryNameTable,
        raw_name_id: u64,
        entities: &[EntityRef],
    ) -> Option<PickTarget> {
        let [EntityRef::Face(face_id)] = entities else {
            return None;
        };
        let signed = i64::try_from(raw_name_id).ok()?;
        let id = names.unwrap_wrappers(signed);
        let row = names.get(id)?;
        if row.kind != 1 {
            return None;
        }
        let qualifier = row.data.get("qualifier").and_then(JsonValue::as_i64)?;
        let role = match qualifier {
            0 => GenerationRole::Side,
            1 => GenerationRole::End,
            2 => GenerationRole::Start,
            _ => return None,
        };
        let step_id = row
            .data
            .get("callKeyPrefix")
            .and_then(|p| p.get("nodeID"))
            .and_then(JsonValue::as_i64)?;
        if !self.extrude_steps.contains(&step_id) {
            return None;
        }
        let topo_name = TopoName::Generated {
            kind: NameKind::Face,
            feature: step_feature_id(step_id),
            role: Some(role),
            generator: None,
            index: None,
        };
        self.generated_face_names
            .borrow_mut()
            .entry(face_id.clone())
            .or_insert_with(|| topo_name.clone());
        Some(PickTarget::Entity(topo_name))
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
            ResolvedRef::Entities(entities) => {
                let target = self
                    .extrude_generated_target(names, raw_name_id, &entities)
                    .unwrap_or(PickTarget::Native { within: None });
                (
                    Picked {
                        target,
                        context: None,
                        native,
                        domain: None,
                        witness: None,
                        resolved: Some(entities),
                        resolution: None,
                    },
                    false,
                )
            }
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
