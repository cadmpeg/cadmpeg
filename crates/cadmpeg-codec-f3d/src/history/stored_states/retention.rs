// SPDX-License-Identifier: Apache-2.0
//! Incremental F3D retention graph ([`WitnessReachState`]) and post-retention
//! admission pipeline ([`F3dRetentionState`]) producing `CoW` [`RowSnapshot`]s
//! directly from [`AsmStepOutput`] with zero dense `AsmBrep` or full-`Topology`
//! materialization on the incremental hot path.

use std::collections::BTreeMap;
use std::sync::Arc;

use cadmpeg_asm::brep::incremental::{ArenaKind, AsmStepOutput, OrderKey};
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_ir::ids::{BodyId, CoedgeId, CurveId, EdgeId, ProceduralCurveId, SurfaceId};
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use cadmpeg_ir::units::Tolerances;
use cadmpeg_ir::unknown::UnknownRecord;

use super::reach_witness::{EdgeId as ReachEdgeId, NodeId, WitnessReachGraph};
use super::row_snapshot::{PagedArcIrArenas, PagedRowArena, RowOrderKey, RowSnapshot};
use super::subset_spring::RetentionAdmissionState;

/// Row arenas that participate in the F3D retention graph.
const RETENTION_ARENAS: [ArenaKind; 16] = [
    ArenaKind::Bodies,
    ArenaKind::Regions,
    ArenaKind::Shells,
    ArenaKind::Faces,
    ArenaKind::Loops,
    ArenaKind::Coedges,
    ArenaKind::Edges,
    ArenaKind::Vertices,
    ArenaKind::Points,
    ArenaKind::Surfaces,
    ArenaKind::Curves,
    ArenaKind::Pcurves,
    ArenaKind::ProceduralSurfaces,
    ArenaKind::ProceduralCurves,
    ArenaKind::BodyNativeKeys,
    ArenaKind::Unknowns,
];

fn is_entity_arena(kind: ArenaKind) -> bool {
    matches!(
        kind,
        ArenaKind::Bodies
            | ArenaKind::Regions
            | ArenaKind::Shells
            | ArenaKind::Faces
            | ArenaKind::Loops
            | ArenaKind::Coedges
            | ArenaKind::Edges
            | ArenaKind::Vertices
            | ArenaKind::Points
            | ArenaKind::Surfaces
            | ArenaKind::Curves
            | ArenaKind::Pcurves
    )
}

#[derive(Clone, Debug)]
struct BoundRow {
    key_node: NodeId,
    edges: Vec<ReachEdgeId>,
}

/// Incremental `O(1)`-unlink retention graph wrapper over [`WitnessReachGraph`]
/// synced directly from [`AsmStepOutput::dirty_manifest`].
#[derive(Clone, Default)]
pub(super) struct WitnessReachState {
    graph: WitnessReachGraph,
    row_bindings: FastMap<(ArenaKind, OrderKey), BoundRow>,
    node_to_rows: FastMap<NodeId, Vec<(ArenaKind, OrderKey)>>,
    live_bodies: BTreeMap<OrderKey, (BodyId, NodeId)>,
    keyed_body_counts: FastMap<NodeId, u32>,
    entity_key_counts: FastMap<(ArenaKind, NodeId), u32>,
    duplicate_entity_keys: usize,
    initialized: bool,
}

pub(super) struct ReachSyncResult {
    pub(super) gained_nodes: Vec<NodeId>,
    pub(super) lost_nodes: Vec<NodeId>,
    pub(super) removed_while_reached: Vec<(ArenaKind, OrderKey)>,
    pub(super) upserted_rows: Vec<(ArenaKind, OrderKey, NodeId)>,
}

impl WitnessReachState {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn clear(&mut self) {
        *self = Self::new();
    }

    #[inline]
    pub(super) fn all_entities_unique(&self) -> bool {
        self.duplicate_entity_keys == 0
    }

    #[inline]
    pub(super) fn is_node_reached(&self, node: NodeId) -> bool {
        self.graph.is_reached(node)
    }

    pub(super) fn rows_for_node(&self, node: NodeId) -> &[(ArenaKind, OrderKey)] {
        self.node_to_rows.get(&node).map_or(&[], Vec::as_slice)
    }

    /// Applies `out`'s dirty manifest (or seeds all arenas on first call) to
    /// [`WitnessReachGraph`] in `O(Δ)`, then computes reachability for
    /// `selected_bodies ∪ unkeyed live_bodies`.
    pub(super) fn sync_and_reach(
        &mut self,
        ctx: &DecodeContext<'_>,
        out: &AsmStepOutput,
        selected_bodies: &[BodyId],
        skip_manifest: bool,
    ) -> Result<ReachSyncResult, CodecError> {
        let mut removed_while_reached = Vec::new();
        let mut upserted_rows = Vec::new();
        let full_seed = !self.initialized;

        if full_seed {
            self.clear();
            for kind in RETENTION_ARENAS {
                self.seed_arena(ctx, out, kind, &mut upserted_rows)?;
            }
            self.initialized = true;
        } else if !skip_manifest {
            for (kind, dirty) in out.dirty_manifest().touched_arenas() {
                if !RETENTION_ARENAS.contains(&kind) {
                    continue;
                }
                for &key in dirty.removed() {
                    if let Some(old_node) = self.unbind_row(kind, key) {
                        if self.graph.is_reached(old_node) {
                            removed_while_reached.push((kind, key));
                        }
                    }
                }
                for &key in dirty.upserted() {
                    if let Some(old_node) = self.unbind_row(kind, key) {
                        if self.graph.is_reached(old_node) {
                            removed_while_reached.push((kind, key));
                        }
                    }
                    if let Some(node) = self.bind_row_from_output(ctx, out, kind, key)? {
                        upserted_rows.push((kind, key, node));
                    }
                }
            }
        }

        // Build seed set: selected_bodies ∪ { b ∈ live_bodies | b ∉ body_native_keys }.
        let mut seeds = Vec::with_capacity(selected_bodies.len() + self.live_bodies.len());
        for body in selected_bodies {
            seeds.push(self.graph.intern(body.as_str())?);
        }
        for (_, node) in self.live_bodies.values() {
            if !self.keyed_body_counts.contains_key(node) {
                seeds.push(*node);
            }
        }

        let update = self.graph.reach(&seeds)?;
        let gained_nodes = update.gained.to_vec();
        let lost_nodes = update.lost.to_vec();

        Ok(ReachSyncResult {
            gained_nodes,
            lost_nodes,
            removed_while_reached,
            upserted_rows,
        })
    }

    fn seed_arena(
        &mut self,
        ctx: &DecodeContext<'_>,
        out: &AsmStepOutput,
        kind: ArenaKind,
        upserted_rows: &mut Vec<(ArenaKind, OrderKey, NodeId)>,
    ) -> Result<(), CodecError> {
        let arenas = out.arenas();
        macro_rules! seed_keys {
            ($arena:expr) => {{
                let keys: Vec<OrderKey> = $arena.iter().map(|(k, _)| k).collect();
                for key in keys {
                    if let Some(node) = self.bind_row_from_output(ctx, out, kind, key)? {
                        upserted_rows.push((kind, key, node));
                    }
                }
            }};
        }
        match kind {
            ArenaKind::Bodies => seed_keys!(arenas.bodies()),
            ArenaKind::Regions => seed_keys!(arenas.regions()),
            ArenaKind::Shells => seed_keys!(arenas.shells()),
            ArenaKind::Faces => seed_keys!(arenas.faces()),
            ArenaKind::Loops => seed_keys!(arenas.loops()),
            ArenaKind::Coedges => seed_keys!(arenas.coedges()),
            ArenaKind::Edges => seed_keys!(arenas.edges()),
            ArenaKind::Vertices => seed_keys!(arenas.vertices()),
            ArenaKind::Points => seed_keys!(arenas.points()),
            ArenaKind::Surfaces => seed_keys!(arenas.surfaces()),
            ArenaKind::Curves => seed_keys!(arenas.curves()),
            ArenaKind::Pcurves => seed_keys!(arenas.pcurves()),
            ArenaKind::ProceduralSurfaces => seed_keys!(arenas.procedural_surfaces()),
            ArenaKind::ProceduralCurves => seed_keys!(arenas.procedural_curves()),
            ArenaKind::BodyNativeKeys => seed_keys!(arenas.body_native_keys()),
            ArenaKind::Unknowns => seed_keys!(arenas.unknowns()),
            _ => {}
        }
        Ok(())
    }

    fn unbind_row(&mut self, kind: ArenaKind, key: OrderKey) -> Option<NodeId> {
        let bound = self.row_bindings.remove(&(kind, key))?;
        for eid in bound.edges {
            self.graph.remove_edge(eid);
        }
        if let Some(list) = self.node_to_rows.get_mut(&bound.key_node) {
            if let Some(pos) = list.iter().position(|&item| item == (kind, key)) {
                list.swap_remove(pos);
            }
            if list.is_empty() {
                self.node_to_rows.remove(&bound.key_node);
            }
        }
        if kind == ArenaKind::Bodies {
            self.live_bodies.remove(&key);
        } else if kind == ArenaKind::BodyNativeKeys {
            if let Some(count) = self.keyed_body_counts.get_mut(&bound.key_node) {
                if *count <= 1 {
                    self.keyed_body_counts.remove(&bound.key_node);
                } else {
                    *count -= 1;
                }
            }
        }
        if is_entity_arena(kind) {
            if let Some(count) = self.entity_key_counts.get_mut(&(kind, bound.key_node)) {
                if *count == 2 {
                    self.duplicate_entity_keys -= 1;
                }
                if *count <= 1 {
                    self.entity_key_counts.remove(&(kind, bound.key_node));
                } else {
                    *count -= 1;
                }
            }
        }
        Some(bound.key_node)
    }

    fn bind_row_from_output(
        &mut self,
        ctx: &DecodeContext<'_>,
        out: &AsmStepOutput,
        kind: ArenaKind,
        key: OrderKey,
    ) -> Result<Option<NodeId>, CodecError> {
        let arenas = out.arenas();
        let (owner_str, extra_parent): (String, Option<String>) = match kind {
            ArenaKind::Bodies => {
                let Some(row) = arenas.bodies().get(key) else {
                    return Ok(None);
                };
                let owner = row.id.as_str().to_owned();
                let node = self.graph.intern(&owner)?;
                let mut edges = Vec::new();
                collect_dep_edges(ctx, &mut self.graph, node, &owner, row.as_ref(), &mut edges)?;
                self.live_bodies.insert(key, (row.id.clone(), node));
                self.finish_bind(kind, key, node, edges);
                return Ok(Some(node));
            }
            ArenaKind::Regions => {
                let Some(row) = arenas.regions().get(key) else {
                    return Ok(None);
                };
                (
                    row.id.as_str().to_owned(),
                    Some(row.body.as_str().to_owned()),
                )
            }
            ArenaKind::Shells => {
                let Some(row) = arenas.shells().get(key) else {
                    return Ok(None);
                };
                (
                    row.id.as_str().to_owned(),
                    Some(row.region.as_str().to_owned()),
                )
            }
            ArenaKind::Faces => {
                let Some(row) = arenas.faces().get(key) else {
                    return Ok(None);
                };
                (
                    row.id.as_str().to_owned(),
                    Some(row.shell.as_str().to_owned()),
                )
            }
            ArenaKind::Loops => {
                let Some(row) = arenas.loops().get(key) else {
                    return Ok(None);
                };
                (row.id.as_str().to_owned(), None)
            }
            ArenaKind::Coedges => {
                let Some(row) = arenas.coedges().get(key) else {
                    return Ok(None);
                };
                (row.id.as_str().to_owned(), None)
            }
            ArenaKind::Edges => {
                let Some(row) = arenas.edges().get(key) else {
                    return Ok(None);
                };
                (row.id.as_str().to_owned(), None)
            }
            ArenaKind::Vertices => {
                let Some(row) = arenas.vertices().get(key) else {
                    return Ok(None);
                };
                (row.id.as_str().to_owned(), None)
            }
            ArenaKind::Points => {
                let Some(row) = arenas.points().get(key) else {
                    return Ok(None);
                };
                (row.id.as_str().to_owned(), None)
            }
            ArenaKind::Surfaces => {
                let Some(row) = arenas.surfaces().get(key) else {
                    return Ok(None);
                };
                (row.id.as_str().to_owned(), None)
            }
            ArenaKind::Curves => {
                let Some(row) = arenas.curves().get(key) else {
                    return Ok(None);
                };
                (row.id.as_str().to_owned(), None)
            }
            ArenaKind::Pcurves => {
                let Some(row) = arenas.pcurves().get(key) else {
                    return Ok(None);
                };
                (row.id.as_str().to_owned(), None)
            }
            ArenaKind::ProceduralSurfaces => {
                let Some(row) = arenas.procedural_surfaces().get(key) else {
                    return Ok(None);
                };
                (row.0.as_str().to_owned(), None)
            }
            ArenaKind::ProceduralCurves => {
                let Some(row) = arenas.procedural_curves().get(key) else {
                    return Ok(None);
                };
                (row.0.as_str().to_owned(), None)
            }
            ArenaKind::BodyNativeKeys => {
                let Some(row) = arenas.body_native_keys().get(key) else {
                    return Ok(None);
                };
                (row.body.as_str().to_owned(), None)
            }
            ArenaKind::Unknowns => {
                let Some(row) = arenas.unknowns().get(key) else {
                    return Ok(None);
                };
                (row.id().as_str().to_owned(), None)
            }
            _ => return Ok(None),
        };

        let node = self.graph.intern(&owner_str)?;
        let mut edges = Vec::new();
        match kind {
            ArenaKind::Regions => {
                if let Some(row) = arenas.regions().get(key) {
                    collect_dep_edges(
                        ctx,
                        &mut self.graph,
                        node,
                        &owner_str,
                        row.as_ref(),
                        &mut edges,
                    )?;
                }
            }
            ArenaKind::Shells => {
                if let Some(row) = arenas.shells().get(key) {
                    collect_dep_edges(
                        ctx,
                        &mut self.graph,
                        node,
                        &owner_str,
                        row.as_ref(),
                        &mut edges,
                    )?;
                }
            }
            ArenaKind::Faces => {
                if let Some(row) = arenas.faces().get(key) {
                    collect_dep_edges(
                        ctx,
                        &mut self.graph,
                        node,
                        &owner_str,
                        row.as_ref(),
                        &mut edges,
                    )?;
                }
            }
            ArenaKind::Loops => {
                if let Some(row) = arenas.loops().get(key) {
                    collect_dep_edges(
                        ctx,
                        &mut self.graph,
                        node,
                        &owner_str,
                        row.as_ref(),
                        &mut edges,
                    )?;
                }
            }
            ArenaKind::Coedges => {
                if let Some(row) = arenas.coedges().get(key) {
                    collect_dep_edges(
                        ctx,
                        &mut self.graph,
                        node,
                        &owner_str,
                        row.as_ref(),
                        &mut edges,
                    )?;
                }
            }
            ArenaKind::Edges => {
                if let Some(row) = arenas.edges().get(key) {
                    collect_dep_edges(
                        ctx,
                        &mut self.graph,
                        node,
                        &owner_str,
                        row.as_ref(),
                        &mut edges,
                    )?;
                }
            }
            ArenaKind::Vertices => {
                if let Some(row) = arenas.vertices().get(key) {
                    collect_dep_edges(
                        ctx,
                        &mut self.graph,
                        node,
                        &owner_str,
                        row.as_ref(),
                        &mut edges,
                    )?;
                }
            }
            ArenaKind::Points => {
                if let Some(row) = arenas.points().get(key) {
                    collect_dep_edges(
                        ctx,
                        &mut self.graph,
                        node,
                        &owner_str,
                        row.as_ref(),
                        &mut edges,
                    )?;
                }
            }
            ArenaKind::Surfaces => {
                if let Some(row) = arenas.surfaces().get(key) {
                    collect_dep_edges(
                        ctx,
                        &mut self.graph,
                        node,
                        &owner_str,
                        row.as_ref(),
                        &mut edges,
                    )?;
                }
            }
            ArenaKind::Curves => {
                if let Some(row) = arenas.curves().get(key) {
                    collect_dep_edges(
                        ctx,
                        &mut self.graph,
                        node,
                        &owner_str,
                        row.as_ref(),
                        &mut edges,
                    )?;
                }
            }
            ArenaKind::Pcurves => {
                if let Some(row) = arenas.pcurves().get(key) {
                    collect_dep_edges(
                        ctx,
                        &mut self.graph,
                        node,
                        &owner_str,
                        row.as_ref(),
                        &mut edges,
                    )?;
                }
            }
            ArenaKind::ProceduralSurfaces => {
                if let Some(row) = arenas.procedural_surfaces().get(key) {
                    collect_dep_edges(ctx, &mut self.graph, node, &owner_str, &row.1, &mut edges)?;
                }
            }
            ArenaKind::ProceduralCurves => {
                if let Some(row) = arenas.procedural_curves().get(key) {
                    collect_dep_edges(ctx, &mut self.graph, node, &owner_str, &row.1, &mut edges)?;
                }
            }
            ArenaKind::BodyNativeKeys => {
                if let Some(row) = arenas.body_native_keys().get(key) {
                    collect_dep_edges(
                        ctx,
                        &mut self.graph,
                        node,
                        &owner_str,
                        row.as_ref(),
                        &mut edges,
                    )?;
                }
            }
            ArenaKind::Unknowns => {
                if let Some(row) = arenas.unknowns().get(key) {
                    collect_dep_edges(
                        ctx,
                        &mut self.graph,
                        node,
                        &owner_str,
                        row.as_ref(),
                        &mut edges,
                    )?;
                }
            }
            _ => {}
        }
        if let Some(parent) = extra_parent {
            let parent_node = self.graph.intern(&parent)?;
            edges.push(self.graph.add_edge(parent_node, node)?);
        }
        if kind == ArenaKind::BodyNativeKeys {
            *self.keyed_body_counts.entry(node).or_default() += 1;
        }
        self.finish_bind(kind, key, node, edges);
        Ok(Some(node))
    }

    fn finish_bind(
        &mut self,
        kind: ArenaKind,
        key: OrderKey,
        node: NodeId,
        edges: Vec<ReachEdgeId>,
    ) {
        self.row_bindings.insert(
            (kind, key),
            BoundRow {
                key_node: node,
                edges,
            },
        );
        self.node_to_rows.entry(node).or_default().push((kind, key));
        if is_entity_arena(kind) {
            let count = self.entity_key_counts.entry((kind, node)).or_default();
            *count += 1;
            if *count == 2 {
                self.duplicate_entity_keys += 1;
            }
        }
    }
}

fn collect_dep_edges(
    ctx: &DecodeContext<'_>,
    graph: &mut WitnessReachGraph,
    source: NodeId,
    owner: &str,
    row: &impl RewriteIdentities,
    edges: &mut Vec<ReachEdgeId>,
) -> Result<(), CodecError> {
    row.visit_identity_references(ctx, &mut |target| {
        if owner != target {
            let dst = graph.intern(target)?;
            edges.push(graph.add_edge(source, dst)?);
        }
        Ok(())
    })
}

/// Complete persistent F3D retention + admission state held inside
/// [`super::engine::F3dEngineSnapshot`].
///
/// Maintains:
/// - [`WitnessReachState`] (`O(1)`-unlink witness-rooted reachability),
/// - [`RetentionAdmissionState`] (`O(Δ)` subset localization, `AdmitsTracker`,
///   `project_edges`, `support_notes`, `spring_supports`),
/// - [`PagedArcIrArenas`] & [`PagedRowArena<UnknownRecord>`] (`O(1)` `CoW`
///   clonable persistent IR rows, plus optional `O(Δ)` member-prefixed mirror
///   when `!prefix.is_empty()`).
#[derive(Clone)]
pub(super) struct F3dRetentionState {
    reach: WitnessReachState,
    subset_and_spring: RetentionAdmissionState,
    retained_arenas: PagedArcIrArenas,
    retained_unknowns: PagedRowArena<UnknownRecord>,
    prefixed_arenas: Option<PagedArcIrArenas>,
    prefixed_unknowns: Option<PagedRowArena<UnknownRecord>>,
    cached_unknowns: Arc<[UnknownRecord]>,
    unknowns_dirty: bool,
    surface_keys: FastMap<SurfaceId, OrderKey>,
    curve_keys: FastMap<CurveId, OrderKey>,
    edge_keys: FastMap<EdgeId, OrderKey>,
    coedge_keys: FastMap<CoedgeId, OrderKey>,
    proc_curve_keys: FastMap<ProceduralCurveId, OrderKey>,
    synced: bool,
}

impl F3dRetentionState {
    pub(super) fn new(tolerances: Tolerances) -> Self {
        Self {
            reach: WitnessReachState::new(),
            subset_and_spring: RetentionAdmissionState::new(tolerances),
            retained_arenas: PagedArcIrArenas::new(),
            retained_unknowns: PagedRowArena::new(),
            prefixed_arenas: None,
            prefixed_unknowns: None,
            cached_unknowns: Arc::from([]),
            unknowns_dirty: false,
            surface_keys: FastMap::default(),
            curve_keys: FastMap::default(),
            edge_keys: FastMap::default(),
            coedge_keys: FastMap::default(),
            proc_curve_keys: FastMap::default(),
            synced: false,
        }
    }

    pub(super) fn reset(&mut self, tolerances: Tolerances) {
        *self = Self::new(tolerances);
    }

    /// Runs the incremental `WitnessReachGraph` + `RetentionAdmissionState` +
    /// `RowSnapshot` pipeline for one [`AsmStepOutput`].
    ///
    /// Returns `Ok(None)` when the state is ineligible for incremental retention
    /// (for example duplicate live entity keys), instructing the caller to fall
    /// back to Stage-2 `Fresh`. On any `Err`, marks `self.synced = false` so the
    /// next incremental step re-seeds cleanly after rollback.
    pub(super) fn retain_and_admit(
        &mut self,
        ctx: &DecodeContext<'_>,
        out: &AsmStepOutput,
        selected_bodies: &[BodyId],
        prefix: &str,
        tolerances: Tolerances,
        skip_manifest: bool,
    ) -> Result<Option<(RowSnapshot, bool)>, CodecError> {
        if !self.synced {
            self.reset(tolerances);
        }
        // Mark unsynced while mutating; restored to `true` only on clean Ok.
        self.synced = false;

        let sync = self
            .reach
            .sync_and_reach(ctx, out, selected_bodies, skip_manifest)?;
        if !self.reach.all_entities_unique() {
            return Ok(None);
        }

        let needs_prefix = !prefix.is_empty();
        let mut dirty_prefix: FastSet<(ArenaKind, OrderKey)> = FastSet::default();
        let mut removed_prefix: Vec<(ArenaKind, OrderKey)> = Vec::new();

        // 1. Remove rows belonging to lost nodes or removed while reached.
        let mut removed_rows: Vec<(ArenaKind, OrderKey)> = sync.removed_while_reached;
        for &lost_node in &sync.lost_nodes {
            removed_rows.extend_from_slice(self.reach.rows_for_node(lost_node));
        }
        for (kind, key) in removed_rows {
            self.remove_retained_row(kind, key);
            if needs_prefix {
                removed_prefix.push((kind, key));
            }
        }

        // 2. Insert/update rows belonging to gained nodes and reached upserted rows.
        let mut gained_set: FastSet<NodeId> = FastSet::default();
        for &node in &sync.gained_nodes {
            gained_set.insert(node);
        }
        let mut to_upsert: Vec<(ArenaKind, OrderKey)> = Vec::new();
        for &gained_node in &sync.gained_nodes {
            to_upsert.extend_from_slice(self.reach.rows_for_node(gained_node));
        }
        for (kind, key, node) in sync.upserted_rows {
            if self.reach.is_node_reached(node) && !gained_set.contains(&node) {
                to_upsert.push((kind, key));
            }
        }
        for (kind, key) in to_upsert {
            self.upsert_retained_row(out, kind, key);
            if needs_prefix {
                dirty_prefix.insert((kind, key));
            }
        }

        // 3. Per-owner incremental subset localization (`O(Δ)`).
        self.subset_and_spring.localize_dirty_subsets()?;

        // 4. Exact entity-count admission charge matching `finalize_state_topology`
        //    (`attributes = 0` on Stage-1 Patch).
        let total = u64_from_index(self.retained_arenas.entity_count());
        ctx.charge_entities(total, "admit ASM entities")?;

        // 5. Incremental `AdmitsTracker` validation + dirty construction attachment (`O(Δ)`).
        self.subset_and_spring.validate_and_attach_dirty()?;

        // 6. Ordered post-retention admission (`project_edges -> support_notes -> spring_supports`, `O(Δ)`).
        let mut outcome = self.subset_and_spring.admit(ctx)?;

        // 7. Write ONLY the `O(Δ)` localized/attached/projected/spring-replaced
        //    `Arc<Row>`s back into `retained_arenas`!
        let writebacks = self.subset_and_spring.take_writebacks();
        for sid in writebacks.surfaces {
            if let (Some(&key), Some(row)) = (
                self.surface_keys.get(&sid),
                self.subset_and_spring.attached_surface_arc(&sid),
            ) {
                self.retained_arenas
                    .surfaces
                    .insert_record(RowOrderKey::Asm(key), row);
                if needs_prefix {
                    dirty_prefix.insert((ArenaKind::Surfaces, key));
                }
            }
        }
        for cid in writebacks.curves {
            if let (Some(&key), Some(row)) = (
                self.curve_keys.get(&cid),
                self.subset_and_spring.localized_curve_arc(&cid),
            ) {
                self.retained_arenas
                    .curves
                    .insert_record(RowOrderKey::Asm(key), row);
                if needs_prefix {
                    dirty_prefix.insert((ArenaKind::Curves, key));
                }
            }
        }
        for eid in writebacks.edges {
            if let (Some(&key), Some(row)) = (
                self.edge_keys.get(&eid),
                self.subset_and_spring.admitted_edge_arc(&eid),
            ) {
                self.retained_arenas
                    .edges
                    .insert_record(RowOrderKey::Asm(key), row);
                if needs_prefix {
                    dirty_prefix.insert((ArenaKind::Edges, key));
                }
            }
        }
        for ceid in writebacks.coedges {
            if let (Some(&key), Some(row)) = (
                self.coedge_keys.get(&ceid),
                self.subset_and_spring.localized_coedge_arc(&ceid),
            ) {
                self.retained_arenas
                    .coedges
                    .insert_record(RowOrderKey::Asm(key), row);
                if needs_prefix {
                    dirty_prefix.insert((ArenaKind::Coedges, key));
                }
            }
        }
        for pcid in writebacks.proc_curves {
            if let (Some(&key), Some(row)) = (
                self.proc_curve_keys.get(&pcid),
                self.subset_and_spring.admitted_procedural_curve_arc(&pcid),
            ) {
                self.retained_arenas
                    .procedural_curves
                    .insert_record(RowOrderKey::Asm(key), row);
                if needs_prefix {
                    dirty_prefix.insert((ArenaKind::ProceduralCurves, key));
                }
            }
        }

        // 8. Member prefixing ONLY AFTER admission succeeds (`O(Δ)` incremental mirror
        //    when `!prefix.is_empty()`, zero work when `prefix.is_empty()`!).
        let final_arenas = if needs_prefix {
            self.update_prefixed_mirror(ctx, prefix, &removed_prefix, &dirty_prefix)?;
            for note in &mut outcome.notes {
                super::prefix_note(prefix, note);
            }
            self.prefixed_arenas
                .clone()
                .unwrap_or_else(|| self.retained_arenas.clone())
        } else {
            self.retained_arenas.clone()
        };

        if self.unknowns_dirty {
            let source_unknowns = if needs_prefix {
                self.prefixed_unknowns
                    .as_ref()
                    .unwrap_or(&self.retained_unknowns)
            } else {
                &self.retained_unknowns
            };
            self.cached_unknowns = Arc::from(source_unknowns.to_vec());
            self.unknowns_dirty = false;
        }

        let is_live_eligible =
            !self.subset_and_spring.has_retained_subsets() && self.retained_arenas.subds.is_empty();
        self.synced = true;

        let snapshot = RowSnapshot::new(
            final_arenas,
            Arc::clone(&self.cached_unknowns),
            Arc::from(outcome.notes),
            outcome.projected_ends,
            out.helix_axes_assumed(),
        );
        Ok(Some((snapshot, is_live_eligible)))
    }

    fn remove_retained_row(&mut self, kind: ArenaKind, key: OrderKey) {
        let rk = RowOrderKey::Asm(key);
        match kind {
            ArenaKind::Bodies => {
                self.retained_arenas.bodies.remove_record(rk);
            }
            ArenaKind::Regions => {
                self.retained_arenas.regions.remove_record(rk);
            }
            ArenaKind::Shells => {
                self.retained_arenas.shells.remove_record(rk);
            }
            ArenaKind::Faces => {
                self.retained_arenas.faces.remove_record(rk);
            }
            ArenaKind::Loops => {
                self.retained_arenas.loops.remove_record(rk);
            }
            ArenaKind::Coedges => {
                if let Some(old) = self.retained_arenas.coedges.remove_record(rk) {
                    self.coedge_keys.remove(&old.id);
                    self.subset_and_spring.remove_coedge(&old.id);
                }
            }
            ArenaKind::Edges => {
                if let Some(old) = self.retained_arenas.edges.remove_record(rk) {
                    self.edge_keys.remove(&old.id);
                    self.subset_and_spring.remove_edge(&old.id);
                }
            }
            ArenaKind::Vertices => {
                if let Some(old) = self.retained_arenas.vertices.remove_record(rk) {
                    self.subset_and_spring.remove_vertex(&old.id);
                }
            }
            ArenaKind::Points => {
                if let Some(old) = self.retained_arenas.points.remove_record(rk) {
                    self.subset_and_spring.remove_point(&old.id);
                }
            }
            ArenaKind::Surfaces => {
                if let Some(old) = self.retained_arenas.surfaces.remove_record(rk) {
                    self.surface_keys.remove(&old.id);
                    self.subset_and_spring.remove_surface(&old.id);
                }
            }
            ArenaKind::Curves => {
                if let Some(old) = self.retained_arenas.curves.remove_record(rk) {
                    self.curve_keys.remove(&old.id);
                    self.subset_and_spring.remove_curve(&old.id);
                }
            }
            ArenaKind::Pcurves => {
                if let Some(old) = self.retained_arenas.pcurves.remove_record(rk) {
                    self.subset_and_spring.remove_pcurve(&old.id);
                }
            }
            ArenaKind::ProceduralSurfaces => {
                if let Some(old) = self.retained_arenas.procedural_surfaces.remove_record(rk) {
                    self.subset_and_spring.remove_procedural_surface(&old.id);
                }
            }
            ArenaKind::ProceduralCurves => {
                if let Some(old) = self.retained_arenas.procedural_curves.remove_record(rk) {
                    self.proc_curve_keys.remove(&old.id);
                    self.subset_and_spring.remove_procedural_curve(&old.id);
                }
            }
            ArenaKind::Unknowns if self.retained_unknowns.remove_with_slot(rk, None).is_some() => {
                self.unknowns_dirty = true;
            }
            _ => {}
        }
    }

    fn upsert_retained_row(&mut self, out: &AsmStepOutput, kind: ArenaKind, key: OrderKey) {
        let arenas = out.arenas();
        let rk = RowOrderKey::Asm(key);
        match kind {
            ArenaKind::Bodies => {
                if let Some(row) = arenas.bodies().get(key) {
                    self.retained_arenas
                        .bodies
                        .insert_record(rk, Arc::clone(row));
                }
            }
            ArenaKind::Regions => {
                if let Some(row) = arenas.regions().get(key) {
                    self.retained_arenas
                        .regions
                        .insert_record(rk, Arc::clone(row));
                }
            }
            ArenaKind::Shells => {
                if let Some(row) = arenas.shells().get(key) {
                    self.retained_arenas
                        .shells
                        .insert_record(rk, Arc::clone(row));
                }
            }
            ArenaKind::Faces => {
                if let Some(row) = arenas.faces().get(key) {
                    self.retained_arenas
                        .faces
                        .insert_record(rk, Arc::clone(row));
                }
            }
            ArenaKind::Loops => {
                if let Some(row) = arenas.loops().get(key) {
                    self.retained_arenas
                        .loops
                        .insert_record(rk, Arc::clone(row));
                }
            }
            ArenaKind::Coedges => {
                if let Some(row) = arenas.coedges().get(key) {
                    self.coedge_keys.insert(row.id.clone(), key);
                    self.subset_and_spring.upsert_coedge_arc(Arc::clone(row));
                    let stored = self
                        .subset_and_spring
                        .localized_coedge_arc(&row.id)
                        .unwrap_or_else(|| Arc::clone(row));
                    self.retained_arenas.coedges.insert_record(rk, stored);
                }
            }
            ArenaKind::Edges => {
                if let Some(row) = arenas.edges().get(key) {
                    self.edge_keys.insert(row.id.clone(), key);
                    self.subset_and_spring
                        .upsert_edge_ordered(key, Arc::clone(row));
                    self.retained_arenas
                        .edges
                        .insert_record(rk, Arc::clone(row));
                }
            }
            ArenaKind::Vertices => {
                if let Some(row) = arenas.vertices().get(key) {
                    self.subset_and_spring.upsert_vertex_arc(Arc::clone(row));
                    self.retained_arenas
                        .vertices
                        .insert_record(rk, Arc::clone(row));
                }
            }
            ArenaKind::Points => {
                if let Some(row) = arenas.points().get(key) {
                    self.subset_and_spring.upsert_point_arc(Arc::clone(row));
                    self.retained_arenas
                        .points
                        .insert_record(rk, Arc::clone(row));
                }
            }
            ArenaKind::Surfaces => {
                if let Some(row) = arenas.surfaces().get(key) {
                    self.surface_keys.insert(row.id.clone(), key);
                    self.subset_and_spring.upsert_surface_arc(Arc::clone(row));
                    self.retained_arenas
                        .surfaces
                        .insert_record(rk, Arc::clone(row));
                }
            }
            ArenaKind::Curves => {
                if let Some(row) = arenas.curves().get(key) {
                    self.curve_keys.insert(row.id.clone(), key);
                    self.subset_and_spring.upsert_curve_arc(Arc::clone(row));
                    self.retained_arenas
                        .curves
                        .insert_record(rk, Arc::clone(row));
                }
            }
            ArenaKind::Pcurves => {
                if let Some(row) = arenas.pcurves().get(key) {
                    self.subset_and_spring.upsert_pcurve_arc(Arc::clone(row));
                    self.retained_arenas
                        .pcurves
                        .insert_record(rk, Arc::clone(row));
                }
            }
            ArenaKind::ProceduralSurfaces => {
                if let Some(row) = arenas.procedural_surfaces().get(key) {
                    let proc_arc = Arc::new(row.1.clone());
                    self.subset_and_spring
                        .upsert_procedural_surface_arc(Some(row.0.clone()), Arc::clone(&proc_arc));
                    self.retained_arenas
                        .procedural_surfaces
                        .insert_record(rk, proc_arc);
                }
            }
            ArenaKind::ProceduralCurves => {
                if let Some(row) = arenas.procedural_curves().get(key) {
                    let proc_arc = Arc::new(row.1.clone());
                    self.proc_curve_keys.insert(proc_arc.id.clone(), key);
                    self.subset_and_spring.upsert_procedural_curve_ordered(
                        key,
                        Some(row.0.clone()),
                        Arc::clone(&proc_arc),
                    );
                    self.retained_arenas
                        .procedural_curves
                        .insert_record(rk, proc_arc);
                }
            }
            ArenaKind::Unknowns => {
                if let Some(row) = arenas.unknowns().get(key) {
                    self.retained_unknowns
                        .insert_with_slot(rk, Arc::clone(row), None);
                    self.unknowns_dirty = true;
                }
            }
            _ => {}
        }
    }

    fn update_prefixed_mirror(
        &mut self,
        ctx: &DecodeContext<'_>,
        prefix: &str,
        removed: &[(ArenaKind, OrderKey)],
        dirty: &FastSet<(ArenaKind, OrderKey)>,
    ) -> Result<(), CodecError> {
        let owned = prefix.to_owned();
        let mut map = IdentityMap::bijective_prefix("f3d:", prefix, move |id: &str| {
            Ok(super::prefixed(&owned, id))
        })
        .unwrap_or_else(|| IdentityMap::new(|id: &str| Ok(super::prefixed(prefix, id))));

        let fresh_mirror = self.prefixed_arenas.is_none();
        let prefixed = self
            .prefixed_arenas
            .get_or_insert_with(PagedArcIrArenas::new);
        let prefixed_unknowns = self
            .prefixed_unknowns
            .get_or_insert_with(PagedRowArena::new);

        if fresh_mirror {
            macro_rules! prefix_all {
                ($($field:ident),*) => {$(
                    for (rk, row) in self.retained_arenas.$field.iter() {
                        let rewritten = (**row).clone().rewrite_identities(ctx, &mut map)?;
                        prefixed.$field.insert_record(rk, Arc::new(rewritten));
                    }
                )*};
            }
            prefix_all!(
                bodies,
                regions,
                shells,
                faces,
                loops,
                coedges,
                edges,
                vertices,
                points,
                surfaces,
                curves,
                subds,
                pcurves,
                procedural_surfaces,
                procedural_curves
            );
            for (rk, row) in self.retained_unknowns.iter() {
                let rewritten = (**row).clone().rewrite_identities(ctx, &mut map)?;
                prefixed_unknowns.insert_with_slot(rk, Arc::new(rewritten), None);
            }
            self.unknowns_dirty = true;
            map.finish()?;
            return Ok(());
        }

        for &(kind, key) in removed {
            let rk = RowOrderKey::Asm(key);
            match kind {
                ArenaKind::Bodies => {
                    prefixed.bodies.remove_record(rk);
                }
                ArenaKind::Regions => {
                    prefixed.regions.remove_record(rk);
                }
                ArenaKind::Shells => {
                    prefixed.shells.remove_record(rk);
                }
                ArenaKind::Faces => {
                    prefixed.faces.remove_record(rk);
                }
                ArenaKind::Loops => {
                    prefixed.loops.remove_record(rk);
                }
                ArenaKind::Coedges => {
                    prefixed.coedges.remove_record(rk);
                }
                ArenaKind::Edges => {
                    prefixed.edges.remove_record(rk);
                }
                ArenaKind::Vertices => {
                    prefixed.vertices.remove_record(rk);
                }
                ArenaKind::Points => {
                    prefixed.points.remove_record(rk);
                }
                ArenaKind::Surfaces => {
                    prefixed.surfaces.remove_record(rk);
                }
                ArenaKind::Curves => {
                    prefixed.curves.remove_record(rk);
                }
                ArenaKind::Pcurves => {
                    prefixed.pcurves.remove_record(rk);
                }
                ArenaKind::ProceduralSurfaces => {
                    prefixed.procedural_surfaces.remove_record(rk);
                }
                ArenaKind::ProceduralCurves => {
                    prefixed.procedural_curves.remove_record(rk);
                }
                ArenaKind::Unknowns if prefixed_unknowns.remove_with_slot(rk, None).is_some() => {
                    self.unknowns_dirty = true;
                }
                _ => {}
            }
        }

        for &(kind, key) in dirty {
            let rk = RowOrderKey::Asm(key);
            macro_rules! prefix_one {
                ($field:ident) => {
                    if let Some(row) = self.retained_arenas.$field.get(rk) {
                        let rewritten = (**row).clone().rewrite_identities(ctx, &mut map)?;
                        prefixed.$field.insert_record(rk, Arc::new(rewritten));
                    }
                };
            }
            match kind {
                ArenaKind::Bodies => prefix_one!(bodies),
                ArenaKind::Regions => prefix_one!(regions),
                ArenaKind::Shells => prefix_one!(shells),
                ArenaKind::Faces => prefix_one!(faces),
                ArenaKind::Loops => prefix_one!(loops),
                ArenaKind::Coedges => prefix_one!(coedges),
                ArenaKind::Edges => prefix_one!(edges),
                ArenaKind::Vertices => prefix_one!(vertices),
                ArenaKind::Points => prefix_one!(points),
                ArenaKind::Surfaces => prefix_one!(surfaces),
                ArenaKind::Curves => prefix_one!(curves),
                ArenaKind::Pcurves => prefix_one!(pcurves),
                ArenaKind::ProceduralSurfaces => prefix_one!(procedural_surfaces),
                ArenaKind::ProceduralCurves => prefix_one!(procedural_curves),
                ArenaKind::Unknowns => {
                    if let Some(row) = self.retained_unknowns.get(rk) {
                        let rewritten = (**row).clone().rewrite_identities(ctx, &mut map)?;
                        prefixed_unknowns.insert_with_slot(rk, Arc::new(rewritten), None);
                        self.unknowns_dirty = true;
                    }
                }
                _ => {}
            }
        }

        map.finish()?;
        Ok(())
    }
}
