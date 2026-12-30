// SPDX-License-Identifier: Apache-2.0
//! Incremental F3D retention graph ([`WitnessReachState`]) and post-retention
//! admission pipeline ([`F3dRetentionState`]) producing `CoW` [`RowSnapshot`]s
//! directly from [`AsmStepOutput`] with zero dense `AsmBrep` or full-`Topology`
//! materialization on the incremental hot path.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;
use std::sync::Arc;

use cadmpeg_asm::brep::incremental::{ArenaKind, AsmStepOutput, OrderKey};
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_ir::ids::{BodyId, ProceduralCurveId};
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use cadmpeg_ir::units::Tolerances;

use super::reach_witness::{EdgeId as ReachEdgeId, NodeId, WitnessReachGraph};
use super::row_snapshot::{PagedArcIrArenas, PagedRowArena, RowOrderKey, RowSnapshot};
use super::subset_spring::RetentionAdmissionState;
use crate::geometry_admission::Note;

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

const NONE_ENTITY_KIND: u8 = u8::MAX;

#[inline]
const fn arena_kind_code(kind: ArenaKind) -> u8 {
    match kind {
        ArenaKind::Bodies => 0,
        ArenaKind::Regions => 1,
        ArenaKind::Shells => 2,
        ArenaKind::Faces => 3,
        ArenaKind::Loops => 4,
        ArenaKind::Coedges => 5,
        ArenaKind::Edges => 6,
        ArenaKind::Vertices => 7,
        ArenaKind::Points => 8,
        ArenaKind::Surfaces => 9,
        ArenaKind::Curves => 10,
        ArenaKind::Pcurves => 11,
        ArenaKind::ProceduralSurfaces => 12,
        ArenaKind::ProceduralCurves => 13,
        ArenaKind::BodyNativeKeys => 14,
        ArenaKind::Unknowns => 15,
        ArenaKind::Attributes => 16,
        ArenaKind::UnboundedFaces => 17,
        ArenaKind::UndecodedProceduralCurveEdges => 18,
        ArenaKind::ApproximatedProceduralCurveEdges => 19,
    }
}

#[inline]
const fn entity_arena_code(kind: ArenaKind) -> Option<u8> {
    let code = arena_kind_code(kind);
    if code < 12 {
        Some(code)
    } else {
        None
    }
}

/// Compact 16-byte row binding key packing `(ArenaKind, OrderKey)` tightly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct PackedRowKey {
    slot: i64,
    tag: u64,
}

impl PackedRowKey {
    #[inline]
    fn new(kind: ArenaKind, key: OrderKey) -> Self {
        let tag = (u64::from(arena_kind_code(kind)) << 40)
            | (u64::from(key.pass_ordinal()) << 32)
            | u64::from(key.sub_ordinal());
        Self {
            slot: key.slot(),
            tag,
        }
    }
}

/// Inline small `(EdgeId, NodeId)` list eliminating heap `Vec` allocations for rows with `<= 4` edges.
#[derive(Clone, Debug)]
enum SmallEdgeList {
    Empty,
    One((ReachEdgeId, NodeId)),
    Two([(ReachEdgeId, NodeId); 2]),
    Three([(ReachEdgeId, NodeId); 3]),
    Four([(ReachEdgeId, NodeId); 4]),
    Many(Box<[(ReachEdgeId, NodeId)]>),
}

impl SmallEdgeList {
    #[inline]
    fn from_slice(edges: &[(ReachEdgeId, NodeId)]) -> Self {
        match edges {
            [] => Self::Empty,
            [a] => Self::One(*a),
            [a, b] => Self::Two([*a, *b]),
            [a, b, c] => Self::Three([*a, *b, *c]),
            [a, b, c, d] => Self::Four([*a, *b, *c, *d]),
            more => Self::Many(more.into()),
        }
    }

    #[inline]
    fn as_slice(&self) -> &[(ReachEdgeId, NodeId)] {
        match self {
            Self::Empty => &[],
            Self::One(a) => std::slice::from_ref(a),
            Self::Two(a) => a,
            Self::Three(a) => a,
            Self::Four(a) => a,
            Self::Many(b) => b,
        }
    }

    #[inline]
    fn targets_eq(&self, targets: &[NodeId]) -> bool {
        let slice = self.as_slice();
        if slice.len() != targets.len() {
            return false;
        }
        slice
            .iter()
            .zip(targets)
            .all(|(&(_, dst), &target)| dst == target)
    }
}

/// Inline small row list indexed by dense `NodeId`, eliminating heap `Vec`
/// allocations for the 99.9% of nodes owned by a single row.
#[derive(Clone, Debug, Default)]
enum SmallRowList {
    #[default]
    Empty,
    One((ArenaKind, OrderKey)),
    Many(Vec<(ArenaKind, OrderKey)>),
}

impl SmallRowList {
    #[inline]
    fn as_slice(&self) -> &[(ArenaKind, OrderKey)] {
        match self {
            Self::Empty => &[],
            Self::One(item) => std::slice::from_ref(item),
            Self::Many(v) => v.as_slice(),
        }
    }

    #[inline]
    fn push(&mut self, item: (ArenaKind, OrderKey)) {
        match self {
            Self::Empty => *self = Self::One(item),
            Self::One(first) => {
                let first = *first;
                *self = Self::Many(vec![first, item]);
            }
            Self::Many(v) => v.push(item),
        }
    }

    #[inline]
    fn remove_item(&mut self, target: (ArenaKind, OrderKey)) {
        match self {
            Self::Empty => {}
            Self::One(first) => {
                if *first == target {
                    *self = Self::Empty;
                }
            }
            Self::Many(v) => {
                if let Some(pos) = v.iter().position(|&item| item == target) {
                    v.swap_remove(pos);
                }
                if v.len() == 1 {
                    let only = v.swap_remove(0);
                    *self = Self::One(only);
                } else if v.is_empty() {
                    *self = Self::Empty;
                }
            }
        }
    }
}

/// Compact per-`NodeId` entity/keyed-body counters (`8` bytes per node).
#[derive(Clone, Copy, Debug)]
struct NodeCountMeta {
    entity_count: u32,
    keyed_body_count: u16,
    entity_kind: u8,
}

impl Default for NodeCountMeta {
    #[inline]
    fn default() -> Self {
        Self {
            entity_count: 0,
            keyed_body_count: 0,
            entity_kind: NONE_ENTITY_KIND,
        }
    }
}

#[derive(Clone, Debug)]
struct BoundRow {
    key_node: NodeId,
    extra_parent: bool,
    edges: SmallEdgeList,
}

/// Incremental `O(1)`-unlink retention graph wrapper over [`WitnessReachGraph`]
/// synced directly from [`AsmStepOutput::dirty_manifest`].
#[derive(Clone, Default)]
pub(super) struct WitnessReachState {
    graph: WitnessReachGraph,
    row_bindings: FastMap<PackedRowKey, BoundRow>,
    node_to_rows: Vec<SmallRowList>,
    node_meta: Vec<NodeCountMeta>,
    overflow_entity_counts: FastMap<(ArenaKind, NodeId), u32>,
    overflow_keyed_body_counts: FastMap<NodeId, u32>,
    live_bodies: BTreeMap<OrderKey, (BodyId, NodeId)>,
    duplicate_entity_keys: usize,
    edges_scratch: Vec<(ReachEdgeId, NodeId)>,
    targets_scratch: Vec<NodeId>,
    initialized: bool,
}

#[cfg(test)]
pub(super) struct ReachSyncResult {
    pub(super) gained_nodes: Vec<NodeId>,
    pub(super) lost_nodes: Vec<NodeId>,
    #[allow(dead_code)]
    pub(super) removed_while_reached: Vec<(ArenaKind, OrderKey)>,
    #[allow(dead_code)]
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

    #[inline]
    pub(super) fn rows_for_node(&self, node: NodeId) -> &[(ArenaKind, OrderKey)] {
        self.node_to_rows
            .get(node.index())
            .map_or(&[], SmallRowList::as_slice)
    }

    /// Resolves the live [`OrderKey`] for an entity whose `WitnessReachGraph`
    /// node identity matches `id`, reusing the dense `NodeId`-indexed
    /// `node_to_rows` table instead of duplicating four string-keyed `FastMap`s.
    #[inline]
    pub(super) fn entity_order_key(
        &mut self,
        kind: ArenaKind,
        id: &str,
    ) -> Result<Option<OrderKey>, CodecError> {
        let node = self.graph.intern(id)?;
        Ok(self
            .rows_for_node(node)
            .iter()
            .find_map(|&(k, ok)| (k == kind).then_some(ok)))
    }

    #[inline]
    fn ensure_node_slot(&mut self, node: NodeId) {
        let idx = node.index();
        if idx >= self.node_to_rows.len() {
            let next_idx = idx.checked_add(1_usize);
            assert!(next_idx.is_some(), "retention node slot index overflow");
            if let Some(next_idx) = next_idx {
                let new_len = self.graph.node_count().max(next_idx);
                self.node_to_rows
                    .resize_with(new_len, SmallRowList::default);
                self.node_meta.resize(new_len, NodeCountMeta::default());
            }
        }
    }

    #[inline]
    fn is_keyed_body(&self, node: NodeId) -> bool {
        let idx = node.index();
        self.node_meta
            .get(idx)
            .is_some_and(|m| m.keyed_body_count > 0)
            || self.overflow_keyed_body_counts.contains_key(&node)
    }

    fn inc_keyed_body(&mut self, node: NodeId) {
        self.ensure_node_slot(node);
        let meta = &mut self.node_meta[node.index()];
        if let Some(next) = meta.keyed_body_count.checked_add(1_u16) {
            meta.keyed_body_count = next;
        } else {
            let count = self.overflow_keyed_body_counts.entry(node).or_default();
            let next = count.checked_add(1_u32);
            assert!(next.is_some(), "keyed body overflow counter overflow");
            if let Some(next) = next {
                *count = next;
            }
        }
    }

    fn dec_keyed_body(&mut self, node: NodeId) {
        if let Some(ov) = self.overflow_keyed_body_counts.get_mut(&node) {
            if *ov <= 1 {
                self.overflow_keyed_body_counts.remove(&node);
            } else if let Some(next) = ov.checked_sub(1_u32) {
                *ov = next;
            }
            return;
        }
        if let Some(meta) = self.node_meta.get_mut(node.index()) {
            if let Some(next) = meta.keyed_body_count.checked_sub(1_u16) {
                meta.keyed_body_count = next;
            }
        }
    }

    fn bump_duplicate_entity_keys(&mut self, add: bool) {
        let next = if add {
            self.duplicate_entity_keys.checked_add(1_usize)
        } else {
            self.duplicate_entity_keys.checked_sub(1_usize)
        };
        assert!(next.is_some(), "duplicate entity key counter overflow");
        if let Some(next) = next {
            self.duplicate_entity_keys = next;
        }
    }

    fn inc_entity_key(&mut self, kind: ArenaKind, code: u8, node: NodeId) {
        self.ensure_node_slot(node);
        if !self.overflow_entity_counts.is_empty() {
            if let Some(count) = self.overflow_entity_counts.get_mut(&(kind, node)) {
                let next = count.checked_add(1_u32);
                assert!(next.is_some(), "entity key overflow counter overflow");
                if let Some(next) = next {
                    *count = next;
                    if next == 2 {
                        self.bump_duplicate_entity_keys(true);
                    }
                }
                return;
            }
        }
        let meta = &mut self.node_meta[node.index()];
        if meta.entity_kind == NONE_ENTITY_KIND || meta.entity_kind == code {
            meta.entity_kind = code;
            let next = meta.entity_count.checked_add(1_u32);
            assert!(next.is_some(), "entity key counter overflow");
            if let Some(next) = next {
                meta.entity_count = next;
                if next == 2 {
                    self.bump_duplicate_entity_keys(true);
                }
            }
        } else {
            let count = self.overflow_entity_counts.entry((kind, node)).or_default();
            let next = count.checked_add(1_u32);
            assert!(next.is_some(), "entity key overflow counter overflow");
            if let Some(next) = next {
                *count = next;
                if next == 2 {
                    self.bump_duplicate_entity_keys(true);
                }
            }
        }
    }

    fn dec_entity_key(&mut self, kind: ArenaKind, code: u8, node: NodeId) {
        let mut matched_meta = false;
        let mut dropped_dup = false;
        if let Some(meta) = self.node_meta.get_mut(node.index()) {
            if meta.entity_kind == code && meta.entity_count > 0 {
                matched_meta = true;
                dropped_dup = meta.entity_count == 2;
                if let Some(next) = meta.entity_count.checked_sub(1_u32) {
                    meta.entity_count = next;
                    if next == 0 {
                        meta.entity_kind = NONE_ENTITY_KIND;
                    }
                }
            }
        }
        if matched_meta {
            if dropped_dup {
                self.bump_duplicate_entity_keys(false);
            }
            return;
        }
        if let Some(count) = self.overflow_entity_counts.get_mut(&(kind, node)) {
            dropped_dup = *count == 2;
            if *count <= 1 {
                self.overflow_entity_counts.remove(&(kind, node));
            } else if let Some(next) = count.checked_sub(1_u32) {
                *count = next;
            }
        }
        if dropped_dup {
            self.bump_duplicate_entity_keys(false);
        }
    }

    /// Applies `out`'s dirty manifest (or seeds all arenas on first call) to
    /// [`WitnessReachGraph`] in `O(Δ)`, then computes reachability for
    /// `selected_bodies ∪ unkeyed live_bodies`.
    #[cfg(test)]
    pub(super) fn sync_and_reach(
        &mut self,
        ctx: &DecodeContext<'_>,
        out: &AsmStepOutput,
        selected_bodies: &[BodyId],
        skip_manifest: bool,
    ) -> Result<ReachSyncResult, CodecError> {
        let mut scratch = RetentionScratch::default();
        self.sync_and_reach_into(ctx, out, selected_bodies, skip_manifest, &mut scratch)?;
        Ok(ReachSyncResult {
            gained_nodes: scratch.gained_nodes,
            lost_nodes: scratch.lost_nodes,
            removed_while_reached: scratch.removed_while_reached,
            upserted_rows: scratch.upserted_rows,
        })
    }

    /// Reuses `scratch` buffers across wave steps to avoid per-step allocations.
    /// Returns `true` when this call performed a `full_seed`.
    pub(super) fn sync_and_reach_into(
        &mut self,
        ctx: &DecodeContext<'_>,
        out: &AsmStepOutput,
        selected_bodies: &[BodyId],
        skip_manifest: bool,
        scratch: &mut RetentionScratch,
    ) -> Result<bool, CodecError> {
        scratch.removed_while_reached.clear();
        scratch.upserted_rows.clear();
        scratch.gained_nodes.clear();
        scratch.lost_nodes.clear();
        scratch.seeds.clear();
        let full_seed = !self.initialized;

        if full_seed {
            self.clear();
            let arenas = out.arenas();
            let total_rows = [
                arenas.bodies().len(),
                arenas.regions().len(),
                arenas.shells().len(),
                arenas.faces().len(),
                arenas.loops().len(),
                arenas.coedges().len(),
                arenas.edges().len(),
                arenas.vertices().len(),
                arenas.points().len(),
                arenas.surfaces().len(),
                arenas.curves().len(),
                arenas.pcurves().len(),
                arenas.procedural_surfaces().len(),
                arenas.procedural_curves().len(),
                arenas.body_native_keys().len(),
                arenas.unknowns().len(),
            ]
            .into_iter()
            .try_fold(0_usize, usize::checked_add)
            .ok_or_else(|| CodecError::malformed("F3D retention row count overflow"))?;
            let node_cap = total_rows
                .checked_add(1_usize)
                .ok_or_else(|| CodecError::malformed("F3D retention node capacity overflow"))?;
            self.graph.reserve_nodes(total_rows);
            self.row_bindings.reserve(total_rows);
            self.node_to_rows.reserve(node_cap);
            self.node_meta.reserve(node_cap);
            scratch.upserted_rows.reserve(total_rows);
            for kind in RETENTION_ARENAS {
                self.seed_arena(ctx, out, kind, &mut scratch.upserted_rows)?;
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
                            scratch.removed_while_reached.push((kind, key));
                        }
                    }
                }
                for &key in dirty.upserted() {
                    if let Some(node) = self.rebind_row_from_output(
                        ctx,
                        out,
                        kind,
                        key,
                        &mut scratch.removed_while_reached,
                    )? {
                        scratch.upserted_rows.push((kind, key, node));
                    }
                }
            }
        }

        // Build seed set: selected_bodies ∪ { b ∈ live_bodies | b ∉ body_native_keys }.
        let seed_cap = selected_bodies
            .len()
            .checked_add(self.live_bodies.len())
            .ok_or_else(|| CodecError::malformed("F3D retention seed capacity overflow"))?;
        scratch.seeds.reserve(seed_cap);
        for body in selected_bodies {
            scratch.seeds.push(self.graph.intern(body.as_str())?);
        }
        for &(_, node) in self.live_bodies.values() {
            if !self.is_keyed_body(node) {
                scratch.seeds.push(node);
            }
        }

        let update = self.graph.reach(&scratch.seeds)?;
        scratch.gained_nodes.extend_from_slice(update.gained);
        scratch.lost_nodes.extend_from_slice(update.lost);
        Ok(full_seed)
    }

    fn seed_arena(
        &mut self,
        ctx: &DecodeContext<'_>,
        out: &AsmStepOutput,
        kind: ArenaKind,
        upserted_rows: &mut Vec<(ArenaKind, OrderKey, NodeId)>,
    ) -> Result<(), CodecError> {
        let arenas = out.arenas();
        match kind {
            ArenaKind::Bodies => {
                for (key, row) in arenas.bodies().iter() {
                    let node = self.bind_body_row(ctx, key, row)?;
                    upserted_rows.push((kind, key, node));
                }
            }
            ArenaKind::Regions => {
                for (key, row) in arenas.regions().iter() {
                    let node = self.bind_row_ref(
                        ctx,
                        kind,
                        key,
                        row.id.as_str(),
                        Some(row.body.as_str()),
                        row.as_ref(),
                    )?;
                    upserted_rows.push((kind, key, node));
                }
            }
            ArenaKind::Shells => {
                for (key, row) in arenas.shells().iter() {
                    let node = self.bind_row_ref(
                        ctx,
                        kind,
                        key,
                        row.id.as_str(),
                        Some(row.region.as_str()),
                        row.as_ref(),
                    )?;
                    upserted_rows.push((kind, key, node));
                }
            }
            ArenaKind::Faces => {
                for (key, row) in arenas.faces().iter() {
                    let node = self.bind_row_ref(
                        ctx,
                        kind,
                        key,
                        row.id.as_str(),
                        Some(row.shell.as_str()),
                        row.as_ref(),
                    )?;
                    upserted_rows.push((kind, key, node));
                }
            }
            ArenaKind::Loops => {
                for (key, row) in arenas.loops().iter() {
                    let node =
                        self.bind_row_ref(ctx, kind, key, row.id.as_str(), None, row.as_ref())?;
                    upserted_rows.push((kind, key, node));
                }
            }
            ArenaKind::Coedges => {
                for (key, row) in arenas.coedges().iter() {
                    let node =
                        self.bind_row_ref(ctx, kind, key, row.id.as_str(), None, row.as_ref())?;
                    upserted_rows.push((kind, key, node));
                }
            }
            ArenaKind::Edges => {
                for (key, row) in arenas.edges().iter() {
                    let node =
                        self.bind_row_ref(ctx, kind, key, row.id.as_str(), None, row.as_ref())?;
                    upserted_rows.push((kind, key, node));
                }
            }
            ArenaKind::Vertices => {
                for (key, row) in arenas.vertices().iter() {
                    let node =
                        self.bind_row_ref(ctx, kind, key, row.id.as_str(), None, row.as_ref())?;
                    upserted_rows.push((kind, key, node));
                }
            }
            ArenaKind::Points => {
                for (key, row) in arenas.points().iter() {
                    let node =
                        self.bind_row_ref(ctx, kind, key, row.id.as_str(), None, row.as_ref())?;
                    upserted_rows.push((kind, key, node));
                }
            }
            ArenaKind::Surfaces => {
                for (key, row) in arenas.surfaces().iter() {
                    let node =
                        self.bind_row_ref(ctx, kind, key, row.id.as_str(), None, row.as_ref())?;
                    upserted_rows.push((kind, key, node));
                }
            }
            ArenaKind::Curves => {
                for (key, row) in arenas.curves().iter() {
                    let node =
                        self.bind_row_ref(ctx, kind, key, row.id.as_str(), None, row.as_ref())?;
                    upserted_rows.push((kind, key, node));
                }
            }
            ArenaKind::Pcurves => {
                for (key, row) in arenas.pcurves().iter() {
                    let node =
                        self.bind_row_ref(ctx, kind, key, row.id.as_str(), None, row.as_ref())?;
                    upserted_rows.push((kind, key, node));
                }
            }
            ArenaKind::ProceduralSurfaces => {
                for (key, row) in arenas.procedural_surfaces().iter() {
                    let node = self.bind_row_ref(ctx, kind, key, row.0.as_str(), None, &row.1)?;
                    upserted_rows.push((kind, key, node));
                }
            }
            ArenaKind::ProceduralCurves => {
                for (key, row) in arenas.procedural_curves().iter() {
                    let node = self.bind_row_ref(ctx, kind, key, row.0.as_str(), None, &row.1)?;
                    upserted_rows.push((kind, key, node));
                }
            }
            ArenaKind::BodyNativeKeys => {
                for (key, row) in arenas.body_native_keys().iter() {
                    let node =
                        self.bind_row_ref(ctx, kind, key, row.body.as_str(), None, row.as_ref())?;
                    upserted_rows.push((kind, key, node));
                }
            }
            ArenaKind::Unknowns => {
                for (key, row) in arenas.unknowns().iter() {
                    let node =
                        self.bind_row_ref(ctx, kind, key, row.id().as_str(), None, row.as_ref())?;
                    upserted_rows.push((kind, key, node));
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn unbind_row(&mut self, kind: ArenaKind, key: OrderKey) -> Option<NodeId> {
        let packed = PackedRowKey::new(kind, key);
        let bound = self.row_bindings.remove(&packed)?;
        for &(eid, _) in bound.edges.as_slice() {
            self.graph.remove_edge(eid);
        }
        if let Some(list) = self.node_to_rows.get_mut(bound.key_node.index()) {
            list.remove_item((kind, key));
        }
        if kind == ArenaKind::Bodies {
            self.live_bodies.remove(&key);
        } else if kind == ArenaKind::BodyNativeKeys {
            self.dec_keyed_body(bound.key_node);
        }
        if let Some(code) = entity_arena_code(kind) {
            self.dec_entity_key(kind, code, bound.key_node);
        }
        Some(bound.key_node)
    }

    fn rebind_row_from_output(
        &mut self,
        ctx: &DecodeContext<'_>,
        out: &AsmStepOutput,
        kind: ArenaKind,
        key: OrderKey,
        removed_while_reached: &mut Vec<(ArenaKind, OrderKey)>,
    ) -> Result<Option<NodeId>, CodecError> {
        if kind == ArenaKind::ProceduralCurves {
            if let Some(old_node) = self.unbind_row(kind, key) {
                if self.graph.is_reached(old_node) {
                    removed_while_reached.push((kind, key));
                }
            }
            return self.bind_row_from_output(ctx, out, kind, key);
        }
        let arenas = out.arenas();
        macro_rules! rebind_one {
            ($row_opt:expr, |$row:ident| $owner:expr, $extra:expr, $rw:expr, $is_body:expr) => {{
                let Some($row) = $row_opt else {
                    if let Some(old_node) = self.unbind_row(kind, key) {
                        if self.graph.is_reached(old_node) {
                            removed_while_reached.push((kind, key));
                        }
                    }
                    return Ok(None);
                };
                let owner = $owner;
                let extra_parent: Option<&str> = $extra;
                let packed = PackedRowKey::new(kind, key);
                let node = match self.row_bindings.get(&packed) {
                    Some(bound) if self.graph.name_matches(bound.key_node, owner) => bound.key_node,
                    _ => self.graph.intern(owner)?,
                };
                self.targets_scratch.clear();
                collect_target_nodes(ctx, &mut self.graph, owner, $rw, &mut self.targets_scratch)?;
                let extra_node = match extra_parent {
                    Some(parent) => {
                        let parent_node = self.graph.intern(parent)?;
                        self.targets_scratch.push(parent_node);
                        Some(parent_node)
                    }
                    None => None,
                };
                if let Some(bound) = self.row_bindings.get(&packed) {
                    if bound.key_node == node
                        && bound.extra_parent == extra_node.is_some()
                        && bound.edges.targets_eq(&self.targets_scratch)
                    {
                        if self.graph.is_reached(node) {
                            removed_while_reached.push((kind, key));
                        }
                        return Ok(Some(node));
                    }
                }
                if let Some(old_node) = self.unbind_row(kind, key) {
                    if self.graph.is_reached(old_node) {
                        removed_while_reached.push((kind, key));
                    }
                }
                self.edges_scratch.clear();
                let regular_len = self
                    .targets_scratch
                    .len()
                    .checked_sub(usize::from(extra_node.is_some()))
                    .ok_or_else(|| CodecError::malformed("F3D retention target list underflow"))?;
                for &dst in &self.targets_scratch[..regular_len] {
                    self.edges_scratch
                        .push((self.graph.add_edge(node, dst)?, dst));
                }
                if let Some(parent_node) = extra_node {
                    self.edges_scratch
                        .push((self.graph.add_edge(parent_node, node)?, parent_node));
                }
                if $is_body {
                    if let Some(body_row) = arenas.bodies().get(key) {
                        self.live_bodies.insert(key, (body_row.id.clone(), node));
                    }
                } else if kind == ArenaKind::BodyNativeKeys {
                    self.inc_keyed_body(node);
                }
                let edges = SmallEdgeList::from_slice(&self.edges_scratch);
                self.finish_bind(kind, key, node, extra_node.is_some(), edges);
                Ok(Some(node))
            }};
        }
        match kind {
            ArenaKind::Bodies => {
                rebind_one!(
                    arenas.bodies().get(key),
                    |row| row.id.as_str(),
                    None,
                    row.as_ref(),
                    true
                )
            }
            ArenaKind::Regions => {
                rebind_one!(
                    arenas.regions().get(key),
                    |row| row.id.as_str(),
                    Some(row.body.as_str()),
                    row.as_ref(),
                    false
                )
            }
            ArenaKind::Shells => {
                rebind_one!(
                    arenas.shells().get(key),
                    |row| row.id.as_str(),
                    Some(row.region.as_str()),
                    row.as_ref(),
                    false
                )
            }
            ArenaKind::Faces => {
                rebind_one!(
                    arenas.faces().get(key),
                    |row| row.id.as_str(),
                    Some(row.shell.as_str()),
                    row.as_ref(),
                    false
                )
            }
            ArenaKind::Loops => {
                rebind_one!(
                    arenas.loops().get(key),
                    |row| row.id.as_str(),
                    None,
                    row.as_ref(),
                    false
                )
            }
            ArenaKind::Coedges => {
                rebind_one!(
                    arenas.coedges().get(key),
                    |row| row.id.as_str(),
                    None,
                    row.as_ref(),
                    false
                )
            }
            ArenaKind::Edges => {
                rebind_one!(
                    arenas.edges().get(key),
                    |row| row.id.as_str(),
                    None,
                    row.as_ref(),
                    false
                )
            }
            ArenaKind::Vertices => {
                rebind_one!(
                    arenas.vertices().get(key),
                    |row| row.id.as_str(),
                    None,
                    row.as_ref(),
                    false
                )
            }
            ArenaKind::Points => {
                rebind_one!(
                    arenas.points().get(key),
                    |row| row.id.as_str(),
                    None,
                    row.as_ref(),
                    false
                )
            }
            ArenaKind::Surfaces => {
                rebind_one!(
                    arenas.surfaces().get(key),
                    |row| row.id.as_str(),
                    None,
                    row.as_ref(),
                    false
                )
            }
            ArenaKind::Curves => {
                rebind_one!(
                    arenas.curves().get(key),
                    |row| row.id.as_str(),
                    None,
                    row.as_ref(),
                    false
                )
            }
            ArenaKind::Pcurves => {
                rebind_one!(
                    arenas.pcurves().get(key),
                    |row| row.id.as_str(),
                    None,
                    row.as_ref(),
                    false
                )
            }
            ArenaKind::ProceduralSurfaces => {
                rebind_one!(
                    arenas.procedural_surfaces().get(key),
                    |row| row.0.as_str(),
                    None,
                    &row.1,
                    false
                )
            }
            ArenaKind::BodyNativeKeys => {
                rebind_one!(
                    arenas.body_native_keys().get(key),
                    |row| row.body.as_str(),
                    None,
                    row.as_ref(),
                    false
                )
            }
            ArenaKind::Unknowns => {
                rebind_one!(
                    arenas.unknowns().get(key),
                    |row| row.id().as_str(),
                    None,
                    row.as_ref(),
                    false
                )
            }
            _ => Ok(None),
        }
    }

    fn bind_body_row(
        &mut self,
        ctx: &DecodeContext<'_>,
        key: OrderKey,
        row: &cadmpeg_ir::topology::Body,
    ) -> Result<NodeId, CodecError> {
        let owner = row.id.as_str();
        let node = self.graph.intern(owner)?;
        self.edges_scratch.clear();
        collect_dep_edges(
            ctx,
            &mut self.graph,
            node,
            owner,
            row,
            &mut self.edges_scratch,
        )?;
        self.live_bodies.insert(key, (row.id.clone(), node));
        let edges = SmallEdgeList::from_slice(&self.edges_scratch);
        self.finish_bind(ArenaKind::Bodies, key, node, false, edges);
        Ok(node)
    }

    fn bind_row_ref(
        &mut self,
        ctx: &DecodeContext<'_>,
        kind: ArenaKind,
        key: OrderKey,
        owner: &str,
        extra_parent: Option<&str>,
        row: &impl RewriteIdentities,
    ) -> Result<NodeId, CodecError> {
        let node = self.graph.intern(owner)?;
        self.edges_scratch.clear();
        collect_dep_edges(
            ctx,
            &mut self.graph,
            node,
            owner,
            row,
            &mut self.edges_scratch,
        )?;
        if let Some(parent) = extra_parent {
            let parent_node = self.graph.intern(parent)?;
            self.edges_scratch
                .push((self.graph.add_edge(parent_node, node)?, parent_node));
        }
        if kind == ArenaKind::BodyNativeKeys {
            self.inc_keyed_body(node);
        }
        let edges = SmallEdgeList::from_slice(&self.edges_scratch);
        self.finish_bind(kind, key, node, extra_parent.is_some(), edges);
        Ok(node)
    }

    fn bind_row_from_output(
        &mut self,
        ctx: &DecodeContext<'_>,
        out: &AsmStepOutput,
        kind: ArenaKind,
        key: OrderKey,
    ) -> Result<Option<NodeId>, CodecError> {
        let arenas = out.arenas();
        match kind {
            ArenaKind::Bodies => {
                let Some(row) = arenas.bodies().get(key) else {
                    return Ok(None);
                };
                Ok(Some(self.bind_body_row(ctx, key, row.as_ref())?))
            }
            ArenaKind::Regions => {
                let Some(row) = arenas.regions().get(key) else {
                    return Ok(None);
                };
                Ok(Some(self.bind_row_ref(
                    ctx,
                    kind,
                    key,
                    row.id.as_str(),
                    Some(row.body.as_str()),
                    row.as_ref(),
                )?))
            }
            ArenaKind::Shells => {
                let Some(row) = arenas.shells().get(key) else {
                    return Ok(None);
                };
                Ok(Some(self.bind_row_ref(
                    ctx,
                    kind,
                    key,
                    row.id.as_str(),
                    Some(row.region.as_str()),
                    row.as_ref(),
                )?))
            }
            ArenaKind::Faces => {
                let Some(row) = arenas.faces().get(key) else {
                    return Ok(None);
                };
                Ok(Some(self.bind_row_ref(
                    ctx,
                    kind,
                    key,
                    row.id.as_str(),
                    Some(row.shell.as_str()),
                    row.as_ref(),
                )?))
            }
            ArenaKind::Loops => {
                let Some(row) = arenas.loops().get(key) else {
                    return Ok(None);
                };
                Ok(Some(self.bind_row_ref(
                    ctx,
                    kind,
                    key,
                    row.id.as_str(),
                    None,
                    row.as_ref(),
                )?))
            }
            ArenaKind::Coedges => {
                let Some(row) = arenas.coedges().get(key) else {
                    return Ok(None);
                };
                Ok(Some(self.bind_row_ref(
                    ctx,
                    kind,
                    key,
                    row.id.as_str(),
                    None,
                    row.as_ref(),
                )?))
            }
            ArenaKind::Edges => {
                let Some(row) = arenas.edges().get(key) else {
                    return Ok(None);
                };
                Ok(Some(self.bind_row_ref(
                    ctx,
                    kind,
                    key,
                    row.id.as_str(),
                    None,
                    row.as_ref(),
                )?))
            }
            ArenaKind::Vertices => {
                let Some(row) = arenas.vertices().get(key) else {
                    return Ok(None);
                };
                Ok(Some(self.bind_row_ref(
                    ctx,
                    kind,
                    key,
                    row.id.as_str(),
                    None,
                    row.as_ref(),
                )?))
            }
            ArenaKind::Points => {
                let Some(row) = arenas.points().get(key) else {
                    return Ok(None);
                };
                Ok(Some(self.bind_row_ref(
                    ctx,
                    kind,
                    key,
                    row.id.as_str(),
                    None,
                    row.as_ref(),
                )?))
            }
            ArenaKind::Surfaces => {
                let Some(row) = arenas.surfaces().get(key) else {
                    return Ok(None);
                };
                Ok(Some(self.bind_row_ref(
                    ctx,
                    kind,
                    key,
                    row.id.as_str(),
                    None,
                    row.as_ref(),
                )?))
            }
            ArenaKind::Curves => {
                let Some(row) = arenas.curves().get(key) else {
                    return Ok(None);
                };
                Ok(Some(self.bind_row_ref(
                    ctx,
                    kind,
                    key,
                    row.id.as_str(),
                    None,
                    row.as_ref(),
                )?))
            }
            ArenaKind::Pcurves => {
                let Some(row) = arenas.pcurves().get(key) else {
                    return Ok(None);
                };
                Ok(Some(self.bind_row_ref(
                    ctx,
                    kind,
                    key,
                    row.id.as_str(),
                    None,
                    row.as_ref(),
                )?))
            }
            ArenaKind::ProceduralSurfaces => {
                let Some(row) = arenas.procedural_surfaces().get(key) else {
                    return Ok(None);
                };
                Ok(Some(self.bind_row_ref(
                    ctx,
                    kind,
                    key,
                    row.0.as_str(),
                    None,
                    &row.1,
                )?))
            }
            ArenaKind::ProceduralCurves => {
                let Some(row) = arenas.procedural_curves().get(key) else {
                    return Ok(None);
                };
                Ok(Some(self.bind_row_ref(
                    ctx,
                    kind,
                    key,
                    row.0.as_str(),
                    None,
                    &row.1,
                )?))
            }
            ArenaKind::BodyNativeKeys => {
                let Some(row) = arenas.body_native_keys().get(key) else {
                    return Ok(None);
                };
                Ok(Some(self.bind_row_ref(
                    ctx,
                    kind,
                    key,
                    row.body.as_str(),
                    None,
                    row.as_ref(),
                )?))
            }
            ArenaKind::Unknowns => {
                let Some(row) = arenas.unknowns().get(key) else {
                    return Ok(None);
                };
                Ok(Some(self.bind_row_ref(
                    ctx,
                    kind,
                    key,
                    row.id().as_str(),
                    None,
                    row.as_ref(),
                )?))
            }
            _ => Ok(None),
        }
    }

    fn finish_bind(
        &mut self,
        kind: ArenaKind,
        key: OrderKey,
        node: NodeId,
        extra_parent: bool,
        edges: SmallEdgeList,
    ) {
        let packed = PackedRowKey::new(kind, key);
        self.row_bindings.insert(
            packed,
            BoundRow {
                key_node: node,
                extra_parent,
                edges,
            },
        );
        self.ensure_node_slot(node);
        self.node_to_rows[node.index()].push((kind, key));
        if let Some(code) = entity_arena_code(kind) {
            self.inc_entity_key(kind, code, node);
        }
    }
}

fn collect_target_nodes(
    ctx: &DecodeContext<'_>,
    graph: &mut WitnessReachGraph,
    owner: &str,
    row: &impl RewriteIdentities,
    targets: &mut Vec<NodeId>,
) -> Result<(), CodecError> {
    row.visit_identity_references(ctx, &mut |target| {
        if owner != target {
            targets.push(graph.intern(target)?);
        }
        Ok(())
    })
}

fn collect_dep_edges(
    ctx: &DecodeContext<'_>,
    graph: &mut WitnessReachGraph,
    source: NodeId,
    owner: &str,
    row: &impl RewriteIdentities,
    edges: &mut Vec<(ReachEdgeId, NodeId)>,
) -> Result<(), CodecError> {
    row.visit_identity_references(ctx, &mut |target| {
        if owner != target {
            let dst = graph.intern(target)?;
            edges.push((graph.add_edge(source, dst)?, dst));
        }
        Ok(())
    })
}

#[derive(Default)]
pub(super) struct RetentionScratch {
    removed_while_reached: Vec<(ArenaKind, OrderKey)>,
    upserted_rows: Vec<(ArenaKind, OrderKey, NodeId)>,
    gained_nodes: Vec<NodeId>,
    lost_nodes: Vec<NodeId>,
    seeds: Vec<NodeId>,
    dirty_prefix: FastSet<(ArenaKind, OrderKey)>,
    removed_prefix: Vec<(ArenaKind, OrderKey)>,
    removed_rows: Vec<(ArenaKind, OrderKey)>,
    gained_set: FastSet<NodeId>,
    to_upsert: Vec<(ArenaKind, OrderKey)>,
}

impl Clone for RetentionScratch {
    fn clone(&self) -> Self {
        Self::default()
    }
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
    /// `ProceduralCurve`s are bound in `WitnessReachState` under their carrier
    /// `CurveId` (`row.0`), not `row.1.id`, so keep a separate map for them.
    proc_curve_keys: FastMap<ProceduralCurveId, OrderKey>,
    framing_losses: std::collections::BTreeMap<OrderKey, cadmpeg_ir::report::loss::LossNote>,
    synced: bool,
    scratch: RetentionScratch,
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
            proc_curve_keys: FastMap::default(),
            framing_losses: std::collections::BTreeMap::new(),
            synced: false,
            scratch: RetentionScratch::default(),
        }
    }

    pub(super) fn reset(&mut self, tolerances: Tolerances) {
        let scratch = std::mem::take(&mut self.scratch);
        *self = Self::new(tolerances);
        self.scratch = scratch;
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

        let mut scratch = std::mem::take(&mut self.scratch);
        scratch.removed_while_reached.clear();
        scratch.upserted_rows.clear();
        scratch.gained_nodes.clear();
        scratch.lost_nodes.clear();
        scratch.seeds.clear();
        scratch.dirty_prefix.clear();
        scratch.removed_prefix.clear();
        scratch.removed_rows.clear();
        scratch.gained_set.clear();
        scratch.to_upsert.clear();

        let result = self.retain_and_admit_inner(
            ctx,
            out,
            selected_bodies,
            prefix,
            skip_manifest,
            &mut scratch,
        );
        self.scratch = scratch;
        result
    }

    fn retain_and_admit_inner(
        &mut self,
        ctx: &DecodeContext<'_>,
        out: &AsmStepOutput,
        selected_bodies: &[BodyId],
        prefix: &str,
        skip_manifest: bool,
        scratch: &mut RetentionScratch,
    ) -> Result<Option<(RowSnapshot, bool)>, CodecError> {
        let full_seed =
            self.reach
                .sync_and_reach_into(ctx, out, selected_bodies, skip_manifest, scratch)?;
        if !self.reach.all_entities_unique() {
            if full_seed {
                scratch.upserted_rows = Vec::new();
            }
            return Ok(None);
        }

        let needs_prefix = !prefix.is_empty();

        // 1. Remove rows belonging to lost nodes or removed while reached.
        scratch
            .removed_rows
            .extend_from_slice(&scratch.removed_while_reached);
        for &lost_node in &scratch.lost_nodes {
            scratch
                .removed_rows
                .extend_from_slice(self.reach.rows_for_node(lost_node));
        }
        for &(kind, key) in &scratch.removed_rows {
            self.remove_retained_row(kind, key);
            if needs_prefix {
                scratch.removed_prefix.push((kind, key));
            }
        }

        // 2. Insert/update rows belonging to gained nodes and reached upserted rows.
        for &node in &scratch.gained_nodes {
            scratch.gained_set.insert(node);
        }
        for &gained_node in &scratch.gained_nodes {
            scratch
                .to_upsert
                .extend_from_slice(self.reach.rows_for_node(gained_node));
        }
        for &(kind, key, node) in &scratch.upserted_rows {
            if self.reach.is_node_reached(node) && !scratch.gained_set.contains(&node) {
                scratch.to_upsert.push((kind, key));
            }
        }
        if full_seed {
            // Release full-seed peak capacity so steady-state incremental steps do not retain it.
            scratch.upserted_rows = Vec::new();
        }
        for &(kind, key) in &scratch.to_upsert {
            self.upsert_retained_row(out, kind, key);
            if needs_prefix {
                scratch.dirty_prefix.insert((kind, key));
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
            if let (Some(key), Some(row)) = (
                self.reach
                    .entity_order_key(ArenaKind::Surfaces, sid.as_str())?,
                self.subset_and_spring.attached_surface_arc(&sid),
            ) {
                self.retained_arenas
                    .surfaces
                    .insert_record(RowOrderKey::Asm(key), row);
                if needs_prefix {
                    scratch.dirty_prefix.insert((ArenaKind::Surfaces, key));
                }
            }
        }
        for cid in writebacks.curves {
            if let (Some(key), Some(row)) = (
                self.reach
                    .entity_order_key(ArenaKind::Curves, cid.as_str())?,
                self.subset_and_spring.localized_curve_arc(&cid),
            ) {
                self.retained_arenas
                    .curves
                    .insert_record(RowOrderKey::Asm(key), row);
                if needs_prefix {
                    scratch.dirty_prefix.insert((ArenaKind::Curves, key));
                }
            }
        }
        for eid in writebacks.edges {
            if let (Some(key), Some(row)) = (
                self.reach
                    .entity_order_key(ArenaKind::Edges, eid.as_str())?,
                self.subset_and_spring.admitted_edge_arc(&eid),
            ) {
                self.retained_arenas
                    .edges
                    .insert_record(RowOrderKey::Asm(key), row);
                if needs_prefix {
                    scratch.dirty_prefix.insert((ArenaKind::Edges, key));
                }
            }
        }
        for ceid in writebacks.coedges {
            if let (Some(key), Some(row)) = (
                self.reach
                    .entity_order_key(ArenaKind::Coedges, ceid.as_str())?,
                self.subset_and_spring.localized_coedge_arc(&ceid),
            ) {
                self.retained_arenas
                    .coedges
                    .insert_record(RowOrderKey::Asm(key), row);
                if needs_prefix {
                    scratch.dirty_prefix.insert((ArenaKind::Coedges, key));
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
                    scratch
                        .dirty_prefix
                        .insert((ArenaKind::ProceduralCurves, key));
                }
            }
        }

        // 8. Member prefixing ONLY AFTER admission succeeds (`O(Δ)` incremental mirror
        //    when `!prefix.is_empty()`, zero work when `prefix.is_empty()`!).
        let final_arenas = if needs_prefix {
            self.update_prefixed_mirror(
                ctx,
                prefix,
                &scratch.removed_prefix,
                &scratch.dirty_prefix,
            )?;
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
        self.sync_framing_losses(out, full_seed)?;
        let notes: Vec<Note> = self
            .framing_losses
            .values()
            .cloned()
            .map(|loss| Note::FramingLoss(Box::new(loss)))
            .chain(outcome.notes)
            .collect();
        self.synced = true;

        let snapshot = RowSnapshot::new(
            final_arenas,
            Arc::clone(&self.cached_unknowns),
            Arc::from(notes),
            outcome.projected_ends,
            out.helix_axes_assumed(),
        );
        Ok(Some((snapshot, is_live_eligible)))
    }

    fn sync_framing_losses(
        &mut self,
        out: &AsmStepOutput,
        full_seed: bool,
    ) -> Result<(), CodecError> {
        let attributes = out.arenas().attributes();
        if full_seed {
            self.framing_losses.clear();
            for (key, attribute) in attributes.iter() {
                if let Some(loss) = crate::brep::subentity_tag_framing_loss(attribute)? {
                    self.framing_losses.insert(key, loss);
                }
            }
            return Ok(());
        }
        let Some(dirty) = out.dirty_manifest().arena(ArenaKind::Attributes) else {
            return Ok(());
        };
        for &key in dirty.removed() {
            self.framing_losses.remove(&key);
        }
        for &key in dirty.upserted() {
            match attributes.get(key) {
                Some(attribute) => match crate::brep::subentity_tag_framing_loss(attribute)? {
                    Some(loss) => {
                        self.framing_losses.insert(key, loss);
                    }
                    None => {
                        self.framing_losses.remove(&key);
                    }
                },
                None => {
                    self.framing_losses.remove(&key);
                }
            }
        }
        Ok(())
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
                    self.subset_and_spring.remove_coedge(&old.id);
                }
            }
            ArenaKind::Edges => {
                if let Some(old) = self.retained_arenas.edges.remove_record(rk) {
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
                    self.subset_and_spring.remove_surface(&old.id);
                }
            }
            ArenaKind::Curves => {
                if let Some(old) = self.retained_arenas.curves.remove_record(rk) {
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
                    self.subset_and_spring.upsert_surface_arc(Arc::clone(row));
                    self.retained_arenas
                        .surfaces
                        .insert_record(rk, Arc::clone(row));
                }
            }
            ArenaKind::Curves => {
                if let Some(row) = arenas.curves().get(key) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_asm::brep::incremental::{
        AsmIncrementalEngine, AsmSlotChange, AsmStepInput, SlotRecord,
    };
    use cadmpeg_asm::ids::IdFormat;
    use cadmpeg_asm::nurbs::toks::SubtypeTable;
    use cadmpeg_asm::sab::{Record, Token, TokenSlice};
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};

    const F3D_FMT: IdFormat = cadmpeg_f3d_native::ids::ID_FORMAT;

    fn mk_rec(index: usize, name: &str, tokens: Vec<Token>) -> Record {
        Record {
            index,
            name: name.to_owned(),
            tokens: TokenSlice::from_vec(tokens),
            offset: 0,
            len: 8,
        }
    }

    #[test]
    fn dense_witness_reach_state_handles_bind_unbind_keyed_and_unkeyed_bodies() {
        let bytes = vec![b'R'; 128];
        let b0 = mk_rec(
            0,
            "body",
            vec![
                Token::Ref(-1),
                Token::Long(100),
                Token::Ref(-1),
                Token::Ref(1),
                Token::Ref(-1),
                Token::Ref(-1),
            ],
        );
        let r1 = mk_rec(
            1,
            "lump",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(0),
            ],
        );
        let b2 = mk_rec(
            2,
            "body",
            vec![
                Token::Ref(-1),
                Token::Ref(-1), // unkeyed body -> always seeded!
                Token::Ref(-1),
                Token::Ref(3),
                Token::Ref(-1),
                Token::Ref(-1),
            ],
        );
        let r3 = mk_rec(
            3,
            "lump",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(2),
            ],
        );
        let recs = vec![b0, r1, b2, r3];
        let table = SubtypeTable::from_records(&recs);
        let changes: Vec<AsmSlotChange> = recs
            .iter()
            .map(|r| AsmSlotChange::Upsert {
                slot: i64::try_from(r.index).unwrap(),
                record: SlotRecord::from_record(Arc::new(r.clone())),
            })
            .collect();

        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();

        let mut engine = AsmIncrementalEngine::new(F3D_FMT, None);
        let out = engine
            .apply_step(
                &ctx,
                &AsmStepInput {
                    changes,
                    bulletin_duplicates: Vec::new(),
                    bytes: &bytes,
                    header: None,
                    token_table: &table,
                    shared: None,
                    stream: "dense-reach",
                    subtype_defs_mutated: false,
                    force_whole_decode: None,
                },
                1,
            )
            .expect("step succeeds");

        let mut reach = WitnessReachState::new();
        // Select nothing: keyed body#0 is unreached, unkeyed body#2 + region#3 are reached!
        let s0 = reach.sync_and_reach(&ctx, &out, &[], false).unwrap();
        assert!(reach.all_entities_unique());
        assert_eq!(s0.gained_nodes.len(), 2);
        assert!(s0.lost_nodes.is_empty());

        // Select keyed body#0 -> gains body#0, body_native_key#0, and region#1.
        assert_eq!(out.arenas().body_native_keys().len(), 1);
        let body0 = out
            .arenas()
            .bodies()
            .iter()
            .next()
            .expect("keyed body#0")
            .1
            .id
            .clone();
        let s1 = reach
            .sync_and_reach(&ctx, &out, std::slice::from_ref(&body0), true)
            .unwrap();
        assert_eq!(s1.gained_nodes.len(), 3);
        assert!(s1.lost_nodes.is_empty());

        // Deselect body#0 -> loses body#0, body_native_key#0, and region#1 while unkeyed body#2 stays live.
        let s2 = reach.sync_and_reach(&ctx, &out, &[], true).unwrap();
        assert!(s2.gained_nodes.is_empty());
        assert_eq!(s2.lost_nodes.len(), 3);

        // Verify `SmallEdgeList` and `SmallRowList` round-trip across >4 entries.
        let mut edges_buf = Vec::new();
        for i in 0..6_usize {
            let src = reach.graph.intern(&format!("edge:src#{i}")).unwrap();
            let dst = reach.graph.intern(&format!("edge:dst#{i}")).unwrap();
            edges_buf.push((reach.graph.add_edge(src, dst).unwrap(), dst));
        }
        let edge_list = SmallEdgeList::from_slice(&edges_buf);
        assert_eq!(edge_list.as_slice(), edges_buf.as_slice());

        let mut rows = SmallRowList::default();
        let k0 = out.arenas().bodies().iter().next().unwrap().0;
        for kind in [
            ArenaKind::Bodies,
            ArenaKind::BodyNativeKeys,
            ArenaKind::Regions,
        ] {
            rows.push((kind, k0));
        }
        assert_eq!(rows.as_slice().len(), 3);
        rows.remove_item((ArenaKind::BodyNativeKeys, k0));
        rows.remove_item((ArenaKind::Regions, k0));
        assert!(matches!(rows, SmallRowList::One((ArenaKind::Bodies, _))));
        rows.remove_item((ArenaKind::Bodies, k0));
        assert!(matches!(rows, SmallRowList::Empty));
    }

    #[test]
    fn entity_key_overflow_tracks_duplicates_across_kind_transitions() {
        let mut reach = WitnessReachState::new();
        let node = reach.graph.intern("f3d:brep:shared#0").unwrap();
        let k1 = ArenaKind::Faces;
        let k2 = ArenaKind::Edges;
        let c1 = entity_arena_code(k1).unwrap();
        let c2 = entity_arena_code(k2).unwrap();

        // K1 in node_meta, K2 spills to overflow_entity_counts.
        reach.inc_entity_key(k1, c1, node);
        reach.inc_entity_key(k2, c2, node);
        assert!(reach.all_entities_unique());

        // Removing K1 frees node_meta while K2 stays in overflow; incrementing K2 again
        // MUST increment overflow (not split into node_meta) and flag duplicate_entity_keys!
        reach.dec_entity_key(k1, c1, node);
        assert!(reach.all_entities_unique());
        reach.inc_entity_key(k2, c2, node);
        assert!(!reach.all_entities_unique());
        assert_eq!(reach.duplicate_entity_keys, 1);

        // Decrementing K2 twice clears duplicate and removes the overflow entry cleanly.
        reach.dec_entity_key(k2, c2, node);
        assert!(reach.all_entities_unique());
        assert_eq!(reach.duplicate_entity_keys, 0);
        reach.dec_entity_key(k2, c2, node);
        assert!(reach.all_entities_unique());
        assert!(reach.overflow_entity_counts.is_empty());
    }

    #[test]
    fn row_node_cache_stays_consistent_across_rebind_unbind_and_identity_change() {
        let bytes = vec![b'R'; 128];
        let b0 = mk_rec(
            0,
            "body",
            vec![
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
            ],
        );
        let recs = vec![b0];
        let table = SubtypeTable::from_records(&recs);
        let changes: Vec<AsmSlotChange> = recs
            .iter()
            .map(|r| AsmSlotChange::Upsert {
                slot: i64::try_from(r.index).unwrap(),
                record: SlotRecord::from_record(Arc::new(r.clone())),
            })
            .collect();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let mut engine = AsmIncrementalEngine::new(F3D_FMT, None);
        let out = engine
            .apply_step(
                &ctx,
                &AsmStepInput {
                    changes,
                    bulletin_duplicates: Vec::new(),
                    bytes: &bytes,
                    header: None,
                    token_table: &table,
                    shared: None,
                    stream: "row-node-cache",
                    subtype_defs_mutated: false,
                    force_whole_decode: None,
                },
                1,
            )
            .expect("step succeeds");
        let k0 = out.arenas().bodies().iter().next().expect("body key").0;

        let mut reach = WitnessReachState::new();
        let packed = PackedRowKey::new(ArenaKind::Faces, k0);
        let n1 = reach.graph.intern("f3d:brep:face#1").unwrap();
        let n2 = reach.graph.intern("f3d:brep:face#2").unwrap();

        reach.finish_bind(ArenaKind::Faces, k0, n1, false, SmallEdgeList::Empty);
        assert_eq!(
            reach.row_bindings.get(&packed).map(|b| b.key_node),
            Some(n1)
        );
        assert!(reach.graph.name_matches(n1, "f3d:brep:face#1"));
        assert!(!reach.graph.name_matches(n1, "f3d:brep:face#2"));

        // Unbind clears row_bindings cleanly.
        assert_eq!(reach.unbind_row(ArenaKind::Faces, k0), Some(n1));
        assert!(!reach.row_bindings.contains_key(&packed));

        // Rebinding the same PackedRowKey to a new identity updates key_node.
        reach.finish_bind(ArenaKind::Faces, k0, n2, false, SmallEdgeList::Empty);
        assert_eq!(
            reach.row_bindings.get(&packed).map(|b| b.key_node),
            Some(n2)
        );
        assert!(reach.graph.name_matches(n2, "f3d:brep:face#2"));

        // Clear empties row_bindings.
        reach.clear();
        assert!(reach.row_bindings.is_empty());
    }

    #[test]
    fn retention_scratch_reuses_buffers_across_steps() {
        let bytes = vec![b'R'; 128];
        let b0 = mk_rec(
            0,
            "body",
            vec![
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(1),
                Token::Ref(-1),
                Token::Ref(-1),
            ],
        );
        let r1 = mk_rec(
            1,
            "lump",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(0),
            ],
        );
        let recs = vec![b0, r1];
        let table = SubtypeTable::from_records(&recs);
        let changes: Vec<AsmSlotChange> = recs
            .iter()
            .map(|r| AsmSlotChange::Upsert {
                slot: i64::try_from(r.index).unwrap(),
                record: SlotRecord::from_record(Arc::new(r.clone())),
            })
            .collect();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let mut engine = AsmIncrementalEngine::new(F3D_FMT, None);
        let out = engine
            .apply_step(
                &ctx,
                &AsmStepInput {
                    changes,
                    bulletin_duplicates: Vec::new(),
                    bytes: &bytes,
                    header: None,
                    token_table: &table,
                    shared: None,
                    stream: "scratch-reuse",
                    subtype_defs_mutated: false,
                    force_whole_decode: None,
                },
                1,
            )
            .expect("step succeeds");

        let mut ret = F3dRetentionState::new(Tolerances::default());
        assert!(ret
            .retain_and_admit(&ctx, &out, &[], "", Tolerances::default(), false)
            .unwrap()
            .is_some());
        // Full-seed peak `upserted_rows` allocation is released immediately after step 2.
        assert_eq!(ret.scratch.upserted_rows.capacity(), 0);
        let cap_gained = ret.scratch.gained_nodes.capacity();
        let cap_seeds = ret.scratch.seeds.capacity();
        assert!(cap_gained >= 2 && cap_seeds >= 1);

        // Second step reuses the exact same scratch allocations without shrinking/dropping.
        assert!(ret
            .retain_and_admit(&ctx, &out, &[], "", Tolerances::default(), true)
            .unwrap()
            .is_some());
        assert_eq!(ret.scratch.gained_nodes.capacity(), cap_gained);
        assert_eq!(ret.scratch.seeds.capacity(), cap_seeds);
        assert!(ret.scratch.upserted_rows.is_empty());
        assert!(ret.scratch.gained_nodes.is_empty());
        assert!(ret.scratch.lost_nodes.is_empty());
    }

    #[test]
    fn framing_loss_matches_between_stage1_and_stage2() {
        let bytes = vec![b'R'; 128];
        let b0 = mk_rec(
            0,
            "body",
            vec![
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(1),
                Token::Ref(-1),
                Token::Ref(-1),
            ],
        );
        let r1 = mk_rec(
            1,
            "lump",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(2),
                Token::Ref(0),
            ],
        );
        let s2 = mk_rec(
            2,
            "shell",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(3),
                Token::Ref(-1),
                Token::Ref(1),
            ],
        );
        let f3 = mk_rec(
            3,
            "face",
            vec![
                Token::Ref(5),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(2),
                Token::Ref(-1),
                Token::Ref(4),
                Token::False,
                Token::False,
                Token::False,
            ],
        );
        let p4 = mk_rec(
            4,
            "plane",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Position([0.0, 0.0, 0.0]),
                Token::Vector3([0.0, 0.0, 1.0]),
                Token::Vector3([1.0, 0.0, 0.0]),
                Token::False,
            ],
        );
        let a5 = mk_rec(
            5,
            "attrib",
            vec![
                Token::Ref(-1),
                Token::Long(0),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(3),
                Token::Str("generic_tag_attrib_def".into()),
                Token::Long(3),
                Token::Long(3),
                Token::Long(-1),
                Token::Str("generic_tag_attrib_def ".into()),
                Token::Long(-1),
            ],
        );
        let recs = vec![b0, r1, s2, f3, p4, a5];
        let table = SubtypeTable::from_records(&recs);
        let changes: Vec<AsmSlotChange> = recs
            .iter()
            .map(|r| AsmSlotChange::Upsert {
                slot: i64::try_from(r.index).unwrap(),
                record: SlotRecord::from_record(Arc::new(r.clone())),
            })
            .collect();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let mut engine = AsmIncrementalEngine::new(F3D_FMT, None);
        let out = engine
            .apply_step(
                &ctx,
                &AsmStepInput {
                    changes,
                    bulletin_duplicates: Vec::new(),
                    bytes: &bytes,
                    header: None,
                    token_table: &table,
                    shared: None,
                    stream: "framing-loss-parity",
                    subtype_defs_mutated: false,
                    force_whole_decode: None,
                },
                1,
            )
            .expect("step succeeds");

        // Stage 2 (`Brep::from_asm`) collects the negative group_count loss.
        let brep = crate::brep::Brep::from_asm(out.to_asm_brep()).unwrap();
        let stage2_notes: Vec<Note> = brep
            .framing_losses
            .into_iter()
            .map(|loss| Note::FramingLoss(Box::new(loss)))
            .collect();
        assert_eq!(
            stage2_notes.len(),
            1,
            "expected one framing loss from Stage 2, got {stage2_notes:?}"
        );
        assert!(matches!(
            &stage2_notes[0],
            Note::FramingLoss(loss)
                if loss.code == crate::loss::F3dLossCode::PersistentSubentityTagUnreadable.kind()
        ));

        // Stage 1 (`retain_and_admit`) emits the exact same loss note.
        let mut ret = F3dRetentionState::new(Tolerances::default());
        let (snapshot, _) = ret
            .retain_and_admit(&ctx, &out, &[], "", Tolerances::default(), false)
            .unwrap()
            .expect("stage 1 admits");
        assert_eq!(
            snapshot.target_meta.notes.as_ref(),
            stage2_notes.as_slice(),
            "Stage 1 and Stage 2 framing loss notes must agree"
        );
    }
}
