// SPDX-License-Identifier: Apache-2.0
//! Subphase 0: Persistent `LiveSlotGraph`, reverse dependency maps, and complete
//! structural reachability across faces, saved free edges, and wire shells.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;
use std::sync::Arc;

use cadmpeg_core::graph::follow;

use super::paged::{PagedMap, PagedSet};
use super::types::{AsmSlotChange, SlotRecord};
use crate::brep::attributes::{attribute_next, attribute_owner};
use crate::brep::dense::{
    RecordKind, FLAG_EMPTY_HEAD, FLAG_ENDS_WITH_ATTRIB, FLAG_HAS_BSPLINE_MARKER,
    FLAG_HAS_PAYLOAD_IDENT, FLAG_HAS_SUBTYPE_OPEN, FLAG_IS_DELIMITER, R_COEDGE, R_EDGE, R_FACE,
    R_LOOP, R_POINT, R_VERTEX,
};
use crate::brep::geometry::{coedge_pcurve_ref, is_stream_delimiter, vertex_point_ref};
use crate::brep::{FastMap, FastSet};
use crate::sab::{Record, Token};

const TOKEN_MASK: u8 = FLAG_HAS_SUBTYPE_OPEN | FLAG_HAS_BSPLINE_MARKER | FLAG_HAS_PAYLOAD_IDENT;

/// Extra reachability bit marking a pcurve encountered by at least one reached
/// coedge during Subphase 0 (distinct from `PcurveDecoded` / `R_PCURVE` finalized
/// in Subphase 1).
pub(crate) const R_PCURVE_ENCOUNTERED: u32 = 1 << 24;

#[inline]
pub(crate) fn record_flags(record: &Record) -> u8 {
    let mut flag = record.tokens.flags() & TOKEN_MASK;
    if record.is_attribute() {
        flag |= FLAG_ENDS_WITH_ATTRIB;
    }
    if is_stream_delimiter(&record.name) {
        flag |= FLAG_IS_DELIMITER;
    }
    if record.head().is_empty() {
        flag |= FLAG_EMPTY_HEAD;
    }
    flag
}

#[inline]
pub(crate) fn chunk_at(flags: u8, record: &Record, slot: usize) -> Option<&Token> {
    if flags & FLAG_HAS_PAYLOAD_IDENT == 0 {
        record.tokens.get(slot)
    } else {
        record.chunk(slot)
    }
}

#[inline]
pub(crate) fn ref_at(flags: u8, record: &Record, slot: usize) -> Option<i64> {
    match chunk_at(flags, record, slot) {
        Some(Token::Ref(v)) if *v >= 0 => Some(*v),
        _ => None,
    }
}

#[inline]
pub(crate) fn double_at(flags: u8, record: &Record, slot: usize) -> Option<f64> {
    match chunk_at(flags, record, slot) {
        Some(Token::Double(v)) => Some(*v),
        _ => None,
    }
}

#[inline]
pub(crate) fn sense_at(flags: u8, record: &Record, slot: usize) -> cadmpeg_ir::topology::Sense {
    match chunk_at(flags, record, slot) {
        Some(Token::True) => cadmpeg_ir::topology::Sense::Reversed,
        _ => cadmpeg_ir::topology::Sense::Forward,
    }
}

/// One coedge's face-walk use of a pcurve, ordered canonically by `(face_slot, walk_ordinal)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct PcurveUseSite {
    pub(crate) face_slot: i64,
    pub(crate) walk_ordinal: u32,
    pub(crate) coedge_slot: i64,
    pub(crate) edge_slot: Option<i64>,
    pub(crate) surface_slot: Option<i64>,
}

/// One coedge's face-walk use of an edge, ordered canonically by `(face_slot, walk_ordinal)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct EdgeFaceUse {
    pub(crate) face_slot: i64,
    pub(crate) walk_ordinal: u32,
    pub(crate) coedge_slot: i64,
    pub(crate) surface_slot: Option<i64>,
    pub(crate) pcurve_slot: Option<i64>,
}

/// Per-face structural walk result computed during Subphase 0.
#[derive(Clone, Debug, Default)]
pub(crate) struct FaceWalkSummary {
    pub(crate) kept: bool,
    pub(crate) missing_surface_kind: Option<&'static str>,
    pub(crate) surface_slot: Option<i64>,
    pub(crate) owner_slot: Option<i64>,
    pub(crate) loops: Arc<[i64]>,
    pub(crate) coedges: Arc<[i64]>,
    pub(crate) edges: Arc<[i64]>,
    pub(crate) vertices: Arc<[i64]>,
    pub(crate) points: Arc<[i64]>,
    pub(crate) pcurve_uses: Arc<[(i64, PcurveUseSite)]>,
    pub(crate) edge_uses: Arc<[(i64, EdgeFaceUse)]>,
    /// Dangling pcurve references encountered during this face walk.
    pub(crate) dangling_pcurve_count: usize,
}

/// Per-shell wire walk result computed during Subphase 0.
#[derive(Clone, Debug, Default)]
pub(crate) struct ShellWireSummary {
    pub(crate) wire_edges: Arc<[i64]>,
    pub(crate) free_vertices: Arc<[i64]>,
}

/// Persistent `Arc`-paged live slot graph + reverse adjacency maps + Subphase 0
/// structural reachability state. `Clone` is `O(1)`.
#[derive(Clone, Debug, Default)]
pub(crate) struct LiveSlotGraph {
    pub(crate) records: PagedMap<i64, SlotRecord>,
    pub(crate) kinds: PagedMap<i64, RecordKind>,
    pub(crate) flags: PagedMap<i64, u8>,

    // Live kind indices (ordered by slot).
    pub(crate) live_faces: PagedSet<i64>,
    pub(crate) live_shells: PagedSet<i64>,
    pub(crate) live_subshells: PagedSet<i64>,
    pub(crate) live_regions: PagedSet<i64>,
    pub(crate) live_bodies: PagedSet<i64>,
    pub(crate) live_edges: PagedSet<i64>,
    pub(crate) live_attribs: PagedSet<i64>,

    // Reverse adjacency maps (updated in `O(Δ)` per changed slot).
    pub(crate) surface_faces: PagedMap<i64, PagedSet<i64>>,
    pub(crate) face_loops_rev: PagedMap<i64, PagedSet<i64>>,
    pub(crate) loop_coedges_rev: PagedMap<i64, PagedSet<i64>>,
    pub(crate) edge_coedges_rev: PagedMap<i64, PagedSet<i64>>,
    pub(crate) coedge_partner_rev: PagedMap<i64, PagedSet<i64>>,
    pub(crate) pcurve_coedges_rev: PagedMap<i64, PagedSet<i64>>,
    pub(crate) intcurve_pcurves_rev: PagedMap<i64, PagedSet<i64>>,
    pub(crate) curve_edges_rev: PagedMap<i64, PagedSet<i64>>,
    pub(crate) vertex_edges_rev: PagedMap<i64, PagedSet<i64>>,
    pub(crate) point_vertices_rev: PagedMap<i64, PagedSet<i64>>,
    pub(crate) transform_bodies_rev: PagedMap<i64, PagedSet<i64>>,
    pub(crate) subshell_children_rev: PagedMap<i64, PagedSet<i64>>,
    pub(crate) subshell_faces_rev: PagedMap<i64, PagedSet<i64>>,
    pub(crate) region_shells_rev: PagedMap<i64, PagedSet<i64>>,
    pub(crate) body_regions_rev: PagedMap<i64, PagedSet<i64>>,
    pub(crate) attr_next_rev: PagedMap<i64, PagedSet<i64>>,
    pub(crate) attr_owner_rev: PagedMap<i64, PagedSet<i64>>,
    pub(crate) attr_first_rev: PagedMap<i64, PagedSet<i64>>,
    pub(crate) wire_owner_rev: PagedMap<i64, PagedSet<i64>>,
    pub(crate) shell_ref_faces_rev: PagedMap<i64, PagedSet<i64>>,

    // Subphase 0 reachability outputs.
    pub(crate) subshell_ancestor_shells: PagedMap<i64, i64>,
    pub(crate) face_walks: PagedMap<i64, Arc<FaceWalkSummary>>,
    pub(crate) shell_wires: PagedMap<i64, Arc<ShellWireSummary>>,
    pub(crate) shell_faces: PagedMap<i64, Arc<[i64]>>,
    pub(crate) region_shells: PagedMap<i64, Arc<[i64]>>,
    pub(crate) body_regions: PagedMap<i64, Arc<[i64]>>,

    // Structural reference counts from face walks / saved edges / wire shells.
    pub(crate) face_loop_counts: PagedMap<i64, u32>,
    pub(crate) face_coedge_counts: PagedMap<i64, u32>,
    pub(crate) face_edge_counts: PagedMap<i64, u32>,
    pub(crate) face_surface_counts: PagedMap<i64, u32>,
    pub(crate) saved_free_edges: PagedSet<i64>,
    pub(crate) wire_edge_counts: PagedMap<i64, u32>,
    pub(crate) pcurve_use_sites: PagedMap<i64, Arc<[PcurveUseSite]>>,
    pub(crate) edge_face_uses: PagedMap<i64, Arc<[EdgeFaceUse]>>,
    /// Structural reach bits computed by Subphase 0 (`R_FACE`, `R_LOOP`,
    /// `R_COEDGE`, `R_EDGE`, `R_VERTEX`, `R_POINT`, `R_PCURVE_ENCOUNTERED`).
    pub(crate) reach_bits: PagedMap<i64, u32>,
}

/// Summary of every slot and structural entity invalidated by Subphase 0.
#[derive(Clone, Debug, Default)]
pub(crate) struct Subphase0Delta {
    pub(crate) changed_slots: Vec<i64>,
    pub(crate) dirty_faces: BTreeSet<i64>,
    pub(crate) dirty_loops: BTreeSet<i64>,
    pub(crate) dirty_coedges: BTreeSet<i64>,
    pub(crate) dirty_edges: BTreeSet<i64>,
    pub(crate) dirty_vertices: BTreeSet<i64>,
    pub(crate) dirty_points: BTreeSet<i64>,
    pub(crate) dirty_surfaces: BTreeSet<i64>,
    pub(crate) dirty_pcurves: BTreeSet<i64>,
    pub(crate) dirty_curves: BTreeSet<i64>,
    pub(crate) dirty_shells: BTreeSet<i64>,
    pub(crate) dirty_regions: BTreeSet<i64>,
    pub(crate) dirty_bodies: BTreeSet<i64>,
    pub(crate) dirty_saved_edges: BTreeSet<i64>,
    pub(crate) dirty_attribs: BTreeSet<i64>,
    pub(crate) touched_shared_loop_or_coedge: bool,
}

impl LiveSlotGraph {
    #[inline]
    pub(crate) fn record(&self, slot: i64) -> Option<&Record> {
        self.records.get(&slot).map(SlotRecord::as_record)
    }

    #[inline]
    pub(crate) fn kind(&self, slot: i64) -> Option<RecordKind> {
        self.kinds.get(&slot).copied()
    }

    #[inline]
    pub(crate) fn flag(&self, slot: i64) -> u8 {
        self.flags.get(&slot).copied().unwrap_or(0)
    }

    #[inline]
    pub(crate) fn has_reach(&self, slot: i64, bit: u32) -> bool {
        (self.reach_bits.get(&slot).copied().unwrap_or(0) & bit) != 0
    }

    #[inline]
    pub(crate) fn ref_at_slot(&self, slot: i64, field: usize) -> Option<i64> {
        let rec = self.record(slot)?;
        ref_at(self.flag(slot), rec, field)
    }

    /// Apply slot changes and execute Subphase 0 sequentially in `O(Δ)`.
    pub(crate) fn apply_subphase0(
        &mut self,
        changes: &[AsmSlotChange],
        saved_entity_limit: Option<i64>,
    ) -> Subphase0Delta {
        let mut delta = Subphase0Delta::default();
        if changes.is_empty() {
            return delta;
        }

        // Coalesce changes by slot.
        let mut coalesced = BTreeMap::<i64, Option<SlotRecord>>::new();
        for change in changes {
            match change {
                AsmSlotChange::Upsert { slot, record } => {
                    coalesced.insert(*slot, Some(record.clone()));
                }
                AsmSlotChange::Remove { slot } | AsmSlotChange::Unresolved { slot } => {
                    coalesced.insert(*slot, None);
                }
            }
        }
        delta.changed_slots = coalesced.keys().copied().collect();

        // Collect affected entities BEFORE unlinking old reverse edges.
        let mut affected_faces = BTreeSet::<i64>::new();
        let mut affected_subshell_roots = BTreeSet::<i64>::new();
        let mut affected_shells = BTreeSet::<i64>::new();
        let mut affected_regions = BTreeSet::<i64>::new();
        let mut affected_bodies = BTreeSet::<i64>::new();
        let mut wire_dirty = false;

        for &slot in coalesced.keys() {
            self.collect_pre_change_dependents(
                slot,
                &mut delta,
                &mut affected_faces,
                &mut affected_subshell_roots,
                &mut affected_shells,
                &mut affected_regions,
                &mut affected_bodies,
                &mut wire_dirty,
            );
        }

        // Unlink old records and insert new records + reverse adjacency.
        for (&slot, new_rec_opt) in &coalesced {
            self.unlink_slot(slot);
            if let Some(new_rec) = new_rec_opt {
                self.link_slot(slot, new_rec.clone());
            }
        }

        // Collect affected entities AFTER linking new reverse edges.
        for &slot in coalesced.keys() {
            self.collect_pre_change_dependents(
                slot,
                &mut delta,
                &mut affected_faces,
                &mut affected_subshell_roots,
                &mut affected_shells,
                &mut affected_regions,
                &mut affected_bodies,
                &mut wire_dirty,
            );
        }

        // 1. Update `subshell_ancestor_shells` for affected subshells/shells.
        if !affected_subshell_roots.is_empty() {
            self.recompute_subshell_ancestors(
                &affected_subshell_roots,
                &mut affected_shells,
                &mut delta,
                &mut wire_dirty,
            );
        }

        // 2. Re-walk affected faces and update face-derived reach counts & use lists.
        let mut touched_edges_for_saved = BTreeSet::<i64>::new();
        let mut touched_pcurves = BTreeSet::<i64>::new();
        let mut touched_edges_for_uses = BTreeSet::<i64>::new();
        let mut surface_count_before = BTreeMap::<i64, u32>::new();

        for &face_slot in &affected_faces {
            delta.dirty_faces.insert(face_slot);
            if let Some(old_walk) = self.face_walks.get(&face_slot).cloned() {
                if let Some(surf) = old_walk.surface_slot {
                    surface_count_before.entry(surf).or_insert_with(|| {
                        self.face_surface_counts.get(&surf).copied().unwrap_or(0)
                    });
                }
                if let Some(owner) = old_walk.owner_slot {
                    let shell_slot = self
                        .subshell_ancestor_shells
                        .get(&owner)
                        .copied()
                        .unwrap_or(owner);
                    affected_shells.insert(shell_slot);
                }
                self.unlink_face_walk(
                    &old_walk,
                    &mut delta,
                    &mut touched_edges_for_saved,
                    &mut touched_pcurves,
                    &mut touched_edges_for_uses,
                );
            }
            if self.kind(face_slot) == Some(RecordKind::Face) {
                let new_walk = Arc::new(self.walk_face_structure(face_slot));
                if let Some(surf) = new_walk.surface_slot {
                    surface_count_before.entry(surf).or_insert_with(|| {
                        self.face_surface_counts.get(&surf).copied().unwrap_or(0)
                    });
                }
                if let Some(owner) = new_walk.owner_slot {
                    let shell_slot = self
                        .subshell_ancestor_shells
                        .get(&owner)
                        .copied()
                        .unwrap_or(owner);
                    affected_shells.insert(shell_slot);
                }
                self.link_face_walk(
                    &new_walk,
                    &mut delta,
                    &mut touched_edges_for_saved,
                    &mut touched_pcurves,
                    &mut touched_edges_for_uses,
                );
                self.face_walks.insert(face_slot, new_walk);
            } else {
                self.face_walks.remove(&face_slot);
                self.clear_reach_bit(face_slot, R_FACE);
            }
        }
        // Only mark a surface dirty via face re-walk when its active face count
        // transitioned between `0` and `> 0` (newly reached or newly unreachable).
        for (surf, before) in surface_count_before {
            let after = self.face_surface_counts.get(&surf).copied().unwrap_or(0);
            if (before == 0) != (after == 0) {
                delta.dirty_surfaces.insert(surf);
            }
        }

        // Also mark edges directly changed in `coalesced` for saved-edge check and endpoint reach.
        for &slot in coalesced.keys() {
            if self.kind(slot).is_some_and(RecordKind::is_edge)
                || self.saved_free_edges.contains(&slot)
            {
                touched_edges_for_saved.insert(slot);
                delta.dirty_edges.insert(slot);
            }
        }

        // 3. Rebuild per-pcurve use sites and per-edge face uses for touched pcurves/edges
        //    in strict canonical `(face_slot, walk_ordinal)` order.
        for &pc_slot in &touched_pcurves {
            self.rebuild_pcurve_use_sites(pc_slot);
            delta.dirty_pcurves.insert(pc_slot);
        }
        for &edge_slot in &touched_edges_for_uses {
            self.rebuild_edge_face_uses(edge_slot);
            delta.dirty_edges.insert(edge_slot);
            if let Some(cv) = self.ref_at_slot(edge_slot, 8) {
                delta.dirty_curves.insert(cv);
            }
        }

        // 4. Evaluate `SavedEdgeUnit` eligibility (`(1..saved_entity_limit) && face_reached_coedge_count == 0`)
        //    BEFORE wire-shell walking.
        for &edge_slot in &touched_edges_for_saved {
            let was_saved = self.saved_free_edges.contains(&edge_slot);
            let is_live_edge = self.kind(edge_slot).is_some_and(RecordKind::is_edge);
            let in_limit = saved_entity_limit.is_some_and(|limit| (1..limit).contains(&edge_slot));
            let face_count = self.face_edge_counts.get(&edge_slot).copied().unwrap_or(0);
            let now_saved = is_live_edge && in_limit && face_count == 0;
            if was_saved && !now_saved {
                self.saved_free_edges.remove(&edge_slot);
                delta.dirty_saved_edges.insert(edge_slot);
                delta.dirty_edges.insert(edge_slot);
                self.update_edge_reach_and_ends(edge_slot, &mut delta);
            } else if !was_saved && now_saved {
                self.saved_free_edges.insert(edge_slot);
                delta.dirty_saved_edges.insert(edge_slot);
                delta.dirty_edges.insert(edge_slot);
                self.update_edge_reach_and_ends(edge_slot, &mut delta);
            } else if now_saved {
                // Edge itself may have changed endpoints/curve while staying saved.
                delta.dirty_saved_edges.insert(edge_slot);
                self.update_edge_reach_and_ends(edge_slot, &mut delta);
            }
        }

        // 5. Recompute wire shells if any shell/subshell/wire/wire-coedge changed.
        if wire_dirty || !affected_shells.is_empty() {
            self.recompute_wire_shells(&mut affected_shells, &mut delta);
        }

        // 6. Recompute explicit forward-chain `shell_faces` for affected shells.
        for &shell_slot in &affected_shells {
            delta.dirty_shells.insert(shell_slot);
            if self.kind(shell_slot) == Some(RecordKind::Shell) {
                let faces = self.walk_shell_faces(shell_slot);
                self.shell_faces.insert(shell_slot, Arc::from(faces));
                if let Some(region_slot) = self.ref_at_slot(shell_slot, 7) {
                    affected_regions.insert(region_slot);
                }
            } else {
                self.shell_faces.remove(&shell_slot);
            }
        }

        // 7. Recompute region shell chains and body region chains.
        for &region_slot in &affected_regions {
            delta.dirty_regions.insert(region_slot);
            if self.kind(region_slot) == Some(RecordKind::RegionOrLump) {
                let shells = self.walk_region_shell_chain(region_slot);
                self.region_shells.insert(region_slot, Arc::from(shells));
                if let Some(body_slot) = self.ref_at_slot(region_slot, 5) {
                    affected_bodies.insert(body_slot);
                }
            } else {
                self.region_shells.remove(&region_slot);
            }
        }
        for &body_slot in &affected_bodies {
            delta.dirty_bodies.insert(body_slot);
            if self.kind(body_slot) == Some(RecordKind::Body) {
                let regions = self.walk_body_region_chain(body_slot);
                self.body_regions.insert(body_slot, Arc::from(regions));
            } else {
                self.body_regions.remove(&body_slot);
            }
        }

        // 8. Recompute reach bits for all dirty edges/vertices/points/coedges so
        //    Subphase 1 gated leaf emission sees exact Subphase 0 reachability!
        let dirty_edges_snapshot: Vec<i64> = delta.dirty_edges.iter().copied().collect();
        for edge_slot in dirty_edges_snapshot {
            self.update_edge_reach_and_ends(edge_slot, &mut delta);
        }
        self.recompute_vertex_point_reach(&mut delta);

        // 9. Cross-face reverse `radial_next` partner reachability:
        //    Whenever any coedge's reachability or existence changed, invalidate
        //    all coedges whose `ref_at(5)` points to that coedge!
        let dirty_coedges_snapshot: Vec<i64> = delta.dirty_coedges.iter().copied().collect();
        for coedge_slot in dirty_coedges_snapshot {
            if let Some(referrers) = self.coedge_partner_rev.get(&coedge_slot) {
                for referrer in referrers.iter() {
                    delta.dirty_coedges.insert(referrer);
                }
            }
        }

        delta
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_pre_change_dependents(
        &self,
        slot: i64,
        delta: &mut Subphase0Delta,
        affected_faces: &mut BTreeSet<i64>,
        affected_subshell_roots: &mut BTreeSet<i64>,
        affected_shells: &mut BTreeSet<i64>,
        affected_regions: &mut BTreeSet<i64>,
        affected_bodies: &mut BTreeSet<i64>,
        wire_dirty: &mut bool,
    ) {
        let kind = self.kind(slot);
        match kind {
            Some(RecordKind::Face) => {
                affected_faces.insert(slot);
                if let Some(owner) = self.ref_at_slot(slot, 5) {
                    let shell = self
                        .subshell_ancestor_shells
                        .get(&owner)
                        .copied()
                        .unwrap_or(owner);
                    affected_shells.insert(shell);
                }
                if let Some(surf) = self.ref_at_slot(slot, 7) {
                    delta.dirty_surfaces.insert(surf);
                }
            }
            Some(RecordKind::Loop) => {
                delta.dirty_loops.insert(slot);
                if let Some(face) = self.ref_at_slot(slot, 5) {
                    affected_faces.insert(face);
                }
                // Also any face that previously walked this loop.
                if let Some(faces) = self.face_loops_rev.get(&slot) {
                    for f in faces.iter() {
                        affected_faces.insert(f);
                    }
                }
                // Walk back via live faces referencing this loop.
                for (f, walk) in self.face_walks.iter() {
                    if walk.loops.contains(&slot) {
                        affected_faces.insert(f);
                    }
                }
            }
            Some(RecordKind::Coedge | RecordKind::TCoedge) => {
                delta.dirty_coedges.insert(slot);
                if let Some(lp) = self.ref_at_slot(slot, 8) {
                    delta.dirty_loops.insert(lp);
                    if let Some(face) = self.ref_at_slot(lp, 5) {
                        affected_faces.insert(face);
                    }
                }
                if let Some(e) = self.ref_at_slot(slot, 6) {
                    delta.dirty_edges.insert(e);
                    if let Some(cv) = self.ref_at_slot(e, 8) {
                        delta.dirty_curves.insert(cv);
                    }
                }
                if let Some(rec) = self.record(slot) {
                    if let Some(pc) = coedge_pcurve_ref(rec) {
                        delta.dirty_pcurves.insert(pc);
                    }
                }
                if let Some(referrers) = self.coedge_partner_rev.get(&slot) {
                    for r in referrers.iter() {
                        delta.dirty_coedges.insert(r);
                    }
                }
                // Could be a wire coedge!
                *wire_dirty = true;
            }
            Some(RecordKind::Edge | RecordKind::TEdge) => {
                delta.dirty_edges.insert(slot);
                if let Some(cv) = self.ref_at_slot(slot, 8) {
                    delta.dirty_curves.insert(cv);
                }
                if let Some(coedges) = self.edge_coedges_rev.get(&slot) {
                    for ce in coedges.iter() {
                        delta.dirty_coedges.insert(ce);
                        if let Some(rec) = self.record(ce) {
                            if let Some(pc) = coedge_pcurve_ref(rec) {
                                delta.dirty_pcurves.insert(pc);
                            }
                        }
                        if let Some(lp) = self.ref_at_slot(ce, 8) {
                            if let Some(face) = self.ref_at_slot(lp, 5) {
                                affected_faces.insert(face);
                            }
                        }
                    }
                }
                *wire_dirty = true;
            }
            Some(RecordKind::Vertex | RecordKind::TVertex) => {
                delta.dirty_vertices.insert(slot);
                if let Some(edges) = self.vertex_edges_rev.get(&slot) {
                    for e in edges.iter() {
                        delta.dirty_edges.insert(e);
                        if let Some(cv) = self.ref_at_slot(e, 8) {
                            delta.dirty_curves.insert(cv);
                        }
                        if let Some(coedges) = self.edge_coedges_rev.get(&e) {
                            for ce in coedges.iter() {
                                delta.dirty_coedges.insert(ce);
                                if let Some(lp) = self.ref_at_slot(ce, 8) {
                                    if let Some(face) = self.ref_at_slot(lp, 5) {
                                        affected_faces.insert(face);
                                    }
                                }
                            }
                        }
                    }
                }
                *wire_dirty = true;
            }
            Some(RecordKind::Point) => {
                delta.dirty_points.insert(slot);
                if let Some(verts) = self.point_vertices_rev.get(&slot) {
                    for v in verts.iter() {
                        delta.dirty_vertices.insert(v);
                        if let Some(edges) = self.vertex_edges_rev.get(&v) {
                            for e in edges.iter() {
                                delta.dirty_edges.insert(e);
                                if let Some(cv) = self.ref_at_slot(e, 8) {
                                    delta.dirty_curves.insert(cv);
                                }
                                if let Some(coedges) = self.edge_coedges_rev.get(&e) {
                                    for ce in coedges.iter() {
                                        delta.dirty_coedges.insert(ce);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Some(
                RecordKind::Plane
                | RecordKind::Cone
                | RecordKind::Sphere
                | RecordKind::Torus
                | RecordKind::Spline
                | RecordKind::MeshSurface,
            ) => {
                delta.dirty_surfaces.insert(slot);
                if let Some(faces) = self.surface_faces.get(&slot) {
                    for f in faces.iter() {
                        affected_faces.insert(f);
                        // Also mark pcurves & curves used by this face dirty (SupportChart / SSI!).
                        if let Some(walk) = self.face_walks.get(&f) {
                            for &(pc, _) in walk.pcurve_uses.iter() {
                                delta.dirty_pcurves.insert(pc);
                            }
                            for &e in walk.edges.iter() {
                                if let Some(cv) = self.ref_at_slot(e, 8) {
                                    delta.dirty_curves.insert(cv);
                                }
                            }
                        }
                    }
                }
            }
            Some(
                RecordKind::Straight
                | RecordKind::Ellipse
                | RecordKind::DegenerateCurve
                | RecordKind::Intcurve,
            ) => {
                delta.dirty_curves.insert(slot);
                if let Some(edges) = self.curve_edges_rev.get(&slot) {
                    for e in edges.iter() {
                        delta.dirty_edges.insert(e);
                    }
                }
                if let Some(pcurves) = self.intcurve_pcurves_rev.get(&slot) {
                    for pc in pcurves.iter() {
                        delta.dirty_pcurves.insert(pc);
                    }
                }
            }
            Some(RecordKind::Pcurve) => {
                delta.dirty_pcurves.insert(slot);
                if let Some(coedges) = self.pcurve_coedges_rev.get(&slot) {
                    for ce in coedges.iter() {
                        delta.dirty_coedges.insert(ce);
                        if let Some(e) = self.ref_at_slot(ce, 6) {
                            if let Some(cv) = self.ref_at_slot(e, 8) {
                                delta.dirty_curves.insert(cv);
                            }
                        }
                    }
                }
            }
            Some(RecordKind::Shell) => {
                affected_shells.insert(slot);
                affected_subshell_roots.insert(slot);
                *wire_dirty = true;
                if let Some(reg) = self.ref_at_slot(slot, 7) {
                    affected_regions.insert(reg);
                }
                if let Some(faces) = self.subshell_faces_rev.get(&slot) {
                    for f in faces.iter() {
                        delta.dirty_faces.insert(f);
                    }
                }
            }
            Some(RecordKind::Subshell) => {
                affected_subshell_roots.insert(slot);
                *wire_dirty = true;
                if let Some(&old_shell) = self.subshell_ancestor_shells.get(&slot) {
                    affected_shells.insert(old_shell);
                }
            }
            Some(RecordKind::Wire) => {
                *wire_dirty = true;
                if let Some(owner) = self.ref_at_slot(slot, 5) {
                    let shell = self
                        .subshell_ancestor_shells
                        .get(&owner)
                        .copied()
                        .unwrap_or(owner);
                    affected_shells.insert(shell);
                }
            }
            Some(RecordKind::RegionOrLump) => {
                affected_regions.insert(slot);
                if let Some(body) = self.ref_at_slot(slot, 5) {
                    affected_bodies.insert(body);
                }
                if let Some(shells) = self.region_shells_rev.get(&slot) {
                    for s in shells.iter() {
                        affected_shells.insert(s);
                    }
                }
            }
            Some(RecordKind::Body) => {
                affected_bodies.insert(slot);
                if let Some(regions) = self.body_regions_rev.get(&slot) {
                    for r in regions.iter() {
                        affected_regions.insert(r);
                    }
                }
            }
            Some(RecordKind::Transform) => {
                if let Some(bodies) = self.transform_bodies_rev.get(&slot) {
                    for b in bodies.iter() {
                        affected_bodies.insert(b);
                    }
                }
            }
            _ => {}
        }

        // Any slot referenced by faces (e.g., a newly inserted/removed surface!)
        if let Some(faces) = self.surface_faces.get(&slot) {
            for f in faces.iter() {
                affected_faces.insert(f);
            }
        }
        // Any slot referenced by bodies as a transform (even if kind changed!).
        if let Some(bodies) = self.transform_bodies_rev.get(&slot) {
            for b in bodies.iter() {
                affected_bodies.insert(b);
            }
        }
        // Any slot referenced as a face's shell/subshell owner.
        if let Some(faces) = self.shell_ref_faces_rev.get(&slot) {
            for f in faces.iter() {
                delta.dirty_faces.insert(f);
            }
        }
        // Any attribute change (or entity pointing to an attribute): propagate
        // backward along `attr_next_rev`, `attr_owner_rev`, and `attr_first_rev`
        // to mark owning `Body`, `Face`, `Edge`, and dependent attributes dirty!
        if (self.flag(slot) & FLAG_ENDS_WITH_ATTRIB) != 0
            || self.attr_first_rev.contains_key(&slot)
            || self.attr_next_rev.contains_key(&slot)
            || self.attr_owner_rev.contains_key(&slot)
        {
            self.collect_attr_dependents(slot, delta, affected_bodies);
        }
    }

    fn collect_attr_dependents(
        &self,
        start_attr: i64,
        delta: &mut Subphase0Delta,
        affected_bodies: &mut BTreeSet<i64>,
    ) {
        let mut stack = vec![start_attr];
        let mut seen = FastSet::default();
        while let Some(cur) = stack.pop() {
            if !seen.insert(cur) {
                continue;
            }
            delta.dirty_attribs.insert(cur);
            if let Some(prev_attrs) = self.attr_next_rev.get(&cur) {
                for prev in prev_attrs.iter() {
                    stack.push(prev);
                }
            }
            if let Some(child_attrs) = self.attr_owner_rev.get(&cur) {
                for child in child_attrs.iter() {
                    stack.push(child);
                }
            }
            if let Some(hosts) = self.attr_first_rev.get(&cur) {
                for host in hosts.iter() {
                    match self.kind(host) {
                        Some(RecordKind::Body) => {
                            affected_bodies.insert(host);
                        }
                        Some(RecordKind::Face) => {
                            delta.dirty_faces.insert(host);
                        }
                        Some(RecordKind::Edge | RecordKind::TEdge) => {
                            delta.dirty_edges.insert(host);
                        }
                        _ => {}
                    }
                    delta.dirty_attribs.insert(host);
                }
            }
        }
    }

    fn add_rev(map: &mut PagedMap<i64, PagedSet<i64>>, target: i64, referrer: i64) {
        let mut set = map.get(&target).cloned().unwrap_or_default();
        if set.insert(referrer) {
            map.insert(target, set);
        }
    }

    fn remove_rev(map: &mut PagedMap<i64, PagedSet<i64>>, target: i64, referrer: i64) {
        let Some(mut set) = map.get(&target).cloned() else {
            return;
        };
        if set.remove(&referrer) {
            if set.is_empty() {
                map.remove(&target);
            } else {
                map.insert(target, set);
            }
        }
    }

    fn unlink_slot(&mut self, slot: i64) {
        let Some(old_slot_rec) = self.records.remove(&slot) else {
            return;
        };
        let rec = old_slot_rec.as_record();
        let kind = self.kinds.remove(&slot).unwrap_or(RecordKind::Other);
        let flags = self.flags.remove(&slot).unwrap_or(0);

        if (flags & FLAG_ENDS_WITH_ATTRIB) != 0 {
            self.live_attribs.remove(&slot);
            if let Some(next) = attribute_next(rec) {
                Self::remove_rev(&mut self.attr_next_rev, next, slot);
            }
            if let Some(owner) = attribute_owner(rec) {
                Self::remove_rev(&mut self.attr_owner_rev, owner, slot);
            }
        }

        if let Some(first_attr) = ref_at(flags, rec, 0) {
            if matches!(
                kind,
                RecordKind::Body
                    | RecordKind::Face
                    | RecordKind::Edge
                    | RecordKind::TEdge
                    | RecordKind::Shell
                    | RecordKind::RegionOrLump
                    | RecordKind::Loop
                    | RecordKind::Coedge
                    | RecordKind::TCoedge
                    | RecordKind::Vertex
                    | RecordKind::TVertex
            ) {
                Self::remove_rev(&mut self.attr_first_rev, first_attr, slot);
            }
        }

        match kind {
            RecordKind::Face => {
                self.live_faces.remove(&slot);
                if let Some(surf) = ref_at(flags, rec, 7) {
                    Self::remove_rev(&mut self.surface_faces, surf, slot);
                }
                if let Some(owner) = ref_at(flags, rec, 5) {
                    Self::remove_rev(&mut self.subshell_faces_rev, owner, slot);
                    Self::remove_rev(&mut self.shell_ref_faces_rev, owner, slot);
                }
            }
            RecordKind::Loop => {
                if let Some(face) = ref_at(flags, rec, 5) {
                    Self::remove_rev(&mut self.face_loops_rev, face, slot);
                }
            }
            RecordKind::Coedge | RecordKind::TCoedge => {
                if let Some(lp) = ref_at(flags, rec, 8) {
                    Self::remove_rev(&mut self.loop_coedges_rev, lp, slot);
                }
                if let Some(edge) = ref_at(flags, rec, 6) {
                    Self::remove_rev(&mut self.edge_coedges_rev, edge, slot);
                }
                if let Some(partner) = ref_at(flags, rec, 5) {
                    Self::remove_rev(&mut self.coedge_partner_rev, partner, slot);
                }
                if let Some(pc) = coedge_pcurve_ref(rec) {
                    Self::remove_rev(&mut self.pcurve_coedges_rev, pc, slot);
                }
            }
            RecordKind::Edge | RecordKind::TEdge => {
                self.live_edges.remove(&slot);
                if let Some(cv) = ref_at(flags, rec, 8) {
                    Self::remove_rev(&mut self.curve_edges_rev, cv, slot);
                }
                for field in [3, 5] {
                    if let Some(v) = ref_at(flags, rec, field) {
                        Self::remove_rev(&mut self.vertex_edges_rev, v, slot);
                    }
                }
            }
            RecordKind::Vertex | RecordKind::TVertex => {
                if let Some(pt) = vertex_point_ref(rec) {
                    Self::remove_rev(&mut self.point_vertices_rev, pt, slot);
                }
            }
            RecordKind::Pcurve => {
                if let Some(ic) = ref_at(flags, rec, 4) {
                    Self::remove_rev(&mut self.intcurve_pcurves_rev, ic, slot);
                }
            }
            RecordKind::Shell => {
                self.live_shells.remove(&slot);
                if let Some(reg) = ref_at(flags, rec, 7) {
                    Self::remove_rev(&mut self.region_shells_rev, reg, slot);
                }
            }
            RecordKind::Subshell => {
                self.live_subshells.remove(&slot);
                if let Some(parent) = ref_at(flags, rec, 3) {
                    Self::remove_rev(&mut self.subshell_children_rev, parent, slot);
                }
                self.subshell_ancestor_shells.remove(&slot);
            }
            RecordKind::Wire => {
                if let Some(owner) = ref_at(flags, rec, 5) {
                    Self::remove_rev(&mut self.wire_owner_rev, owner, slot);
                }
            }
            RecordKind::RegionOrLump => {
                self.live_regions.remove(&slot);
                if let Some(body) = ref_at(flags, rec, 5) {
                    Self::remove_rev(&mut self.body_regions_rev, body, slot);
                }
            }
            RecordKind::Body => {
                self.live_bodies.remove(&slot);
                if let Some(tr) = ref_at(flags, rec, 5) {
                    Self::remove_rev(&mut self.transform_bodies_rev, tr, slot);
                }
            }
            _ => {}
        }
    }

    fn link_slot(&mut self, slot: i64, slot_rec: SlotRecord) {
        let rec = slot_rec.as_record();
        let kind = RecordKind::from_head(rec.head());
        let flags = record_flags(rec);

        if (flags & FLAG_ENDS_WITH_ATTRIB) != 0 {
            self.live_attribs.insert(slot);
            if let Some(next) = attribute_next(rec) {
                Self::add_rev(&mut self.attr_next_rev, next, slot);
            }
            if let Some(owner) = attribute_owner(rec) {
                Self::add_rev(&mut self.attr_owner_rev, owner, slot);
            }
        }

        if let Some(first_attr) = ref_at(flags, rec, 0) {
            if matches!(
                kind,
                RecordKind::Body
                    | RecordKind::Face
                    | RecordKind::Edge
                    | RecordKind::TEdge
                    | RecordKind::Shell
                    | RecordKind::RegionOrLump
                    | RecordKind::Loop
                    | RecordKind::Coedge
                    | RecordKind::TCoedge
                    | RecordKind::Vertex
                    | RecordKind::TVertex
            ) {
                Self::add_rev(&mut self.attr_first_rev, first_attr, slot);
            }
        }

        match kind {
            RecordKind::Face => {
                self.live_faces.insert(slot);
                if let Some(surf) = ref_at(flags, rec, 7) {
                    Self::add_rev(&mut self.surface_faces, surf, slot);
                }
                if let Some(owner) = ref_at(flags, rec, 5) {
                    Self::add_rev(&mut self.subshell_faces_rev, owner, slot);
                    Self::add_rev(&mut self.shell_ref_faces_rev, owner, slot);
                }
            }
            RecordKind::Loop => {
                if let Some(face) = ref_at(flags, rec, 5) {
                    Self::add_rev(&mut self.face_loops_rev, face, slot);
                }
            }
            RecordKind::Coedge | RecordKind::TCoedge => {
                if let Some(lp) = ref_at(flags, rec, 8) {
                    Self::add_rev(&mut self.loop_coedges_rev, lp, slot);
                }
                if let Some(edge) = ref_at(flags, rec, 6) {
                    Self::add_rev(&mut self.edge_coedges_rev, edge, slot);
                }
                if let Some(partner) = ref_at(flags, rec, 5) {
                    Self::add_rev(&mut self.coedge_partner_rev, partner, slot);
                }
                if let Some(pc) = coedge_pcurve_ref(rec) {
                    Self::add_rev(&mut self.pcurve_coedges_rev, pc, slot);
                }
            }
            RecordKind::Edge | RecordKind::TEdge => {
                self.live_edges.insert(slot);
                if let Some(cv) = ref_at(flags, rec, 8) {
                    Self::add_rev(&mut self.curve_edges_rev, cv, slot);
                }
                for field in [3, 5] {
                    if let Some(v) = ref_at(flags, rec, field) {
                        Self::add_rev(&mut self.vertex_edges_rev, v, slot);
                    }
                }
            }
            RecordKind::Vertex | RecordKind::TVertex => {
                if let Some(pt) = vertex_point_ref(rec) {
                    Self::add_rev(&mut self.point_vertices_rev, pt, slot);
                }
            }
            RecordKind::Pcurve => {
                if let Some(ic) = ref_at(flags, rec, 4) {
                    Self::add_rev(&mut self.intcurve_pcurves_rev, ic, slot);
                }
            }
            RecordKind::Shell => {
                self.live_shells.insert(slot);
                if let Some(reg) = ref_at(flags, rec, 7) {
                    Self::add_rev(&mut self.region_shells_rev, reg, slot);
                }
            }
            RecordKind::Subshell => {
                self.live_subshells.insert(slot);
                if let Some(parent) = ref_at(flags, rec, 3) {
                    Self::add_rev(&mut self.subshell_children_rev, parent, slot);
                }
            }
            RecordKind::Wire => {
                if let Some(owner) = ref_at(flags, rec, 5) {
                    Self::add_rev(&mut self.wire_owner_rev, owner, slot);
                }
            }
            RecordKind::RegionOrLump => {
                self.live_regions.insert(slot);
                if let Some(body) = ref_at(flags, rec, 5) {
                    Self::add_rev(&mut self.body_regions_rev, body, slot);
                }
            }
            RecordKind::Body => {
                self.live_bodies.insert(slot);
                if let Some(tr) = ref_at(flags, rec, 5) {
                    Self::add_rev(&mut self.transform_bodies_rev, tr, slot);
                }
            }
            _ => {}
        }

        self.records.insert(slot, slot_rec);
        self.kinds.insert(slot, kind);
        self.flags.insert(slot, flags);
    }

    fn recompute_subshell_ancestors(
        &mut self,
        roots: &BTreeSet<i64>,
        affected_shells: &mut BTreeSet<i64>,
        delta: &mut Subphase0Delta,
        wire_dirty: &mut bool,
    ) {
        // BFS downwards from every changed shell/subshell through `subshell_children_rev`.
        let mut affected_subshells = BTreeSet::<i64>::new();
        let mut stack: Vec<i64> = roots.iter().copied().collect();
        let mut visited = FastSet::default();
        while let Some(cur) = stack.pop() {
            if !visited.insert(cur) {
                continue;
            }
            if self.kind(cur) == Some(RecordKind::Subshell) {
                affected_subshells.insert(cur);
            }
            if let Some(children) = self.subshell_children_rev.get(&cur) {
                for ch in children.iter() {
                    stack.push(ch);
                }
            }
        }
        let mut known = FastMap::default();
        for sub in affected_subshells {
            let old_shell = self.subshell_ancestor_shells.get(&sub).copied();
            let new_shell = follow(sub, &mut known, |s| {
                let Some(owner) = self.ref_at_slot(s, 3) else {
                    return ControlFlow::Break(None);
                };
                match self.kind(owner) {
                    Some(RecordKind::Shell) => ControlFlow::Break(Some(owner)),
                    Some(RecordKind::Subshell) => ControlFlow::Continue(owner),
                    _ => ControlFlow::Break(None),
                }
            });
            if old_shell != new_shell {
                if let Some(os) = old_shell {
                    affected_shells.insert(os);
                }
                if let Some(ns) = new_shell {
                    affected_shells.insert(ns);
                }
                if let Some(ns) = new_shell {
                    self.subshell_ancestor_shells.insert(sub, ns);
                } else {
                    self.subshell_ancestor_shells.remove(&sub);
                }
                // Any face owned by `sub` needs its `Face.shell` updated in Subphase 3a!
                if let Some(faces) = self.subshell_faces_rev.get(&sub) {
                    for f in faces.iter() {
                        delta.dirty_faces.insert(f);
                    }
                }
                *wire_dirty = true;
            }
        }
    }

    fn walk_face_structure(&self, face_slot: i64) -> FaceWalkSummary {
        let Some(face) = self.record(face_slot) else {
            return FaceWalkSummary::default();
        };
        let face_flags = self.flag(face_slot);
        let owner_slot = ref_at(face_flags, face, 5);
        if owner_slot.is_none() {
            return FaceWalkSummary {
                kept: false,
                missing_surface_kind: None,
                surface_slot: ref_at(face_flags, face, 7),
                owner_slot: None,
                ..FaceWalkSummary::default()
            };
        }
        let Some(surf_ref) = ref_at(face_flags, face, 7) else {
            return FaceWalkSummary {
                kept: false,
                missing_surface_kind: Some("null-reference"),
                surface_slot: None,
                owner_slot,
                ..FaceWalkSummary::default()
            };
        };
        if self.record(surf_ref).is_none() {
            return FaceWalkSummary {
                kept: false,
                missing_surface_kind: Some("dangling-reference"),
                surface_slot: Some(surf_ref),
                owner_slot,
                ..FaceWalkSummary::default()
            };
        }

        let mut loops = Vec::new();
        let mut seen_loops = FastSet::default();
        let mut coedges = Vec::new();
        let mut seen_coedges = FastSet::default();
        let mut edges = Vec::new();
        let mut seen_edges = FastSet::default();
        let mut vertices = Vec::new();
        let mut seen_vertices = FastSet::default();
        let mut points = Vec::new();
        let mut seen_points = FastSet::default();
        let mut pcurve_uses = Vec::new();
        let mut edge_uses = Vec::new();
        let mut dangling_pcurve_count = 0_usize;
        let mut walk_ordinal = 0_u32;

        let mut loop_ref = ref_at(face_flags, face, 4);
        while let Some(li) = loop_ref {
            if self.kind(li) != Some(RecordKind::Loop) || !seen_loops.insert(li) {
                break;
            }
            loops.push(li);
            let Some(lp_rec) = self.record(li) else {
                break;
            };
            let lp_flags = self.flag(li);
            if let Some(first_ce) = ref_at(lp_flags, lp_rec, 4) {
                let mut ce_ref = Some(first_ce);
                while let Some(ci) = ce_ref {
                    if !self.kind(ci).is_some_and(RecordKind::is_coedge) || !seen_coedges.insert(ci)
                    {
                        break;
                    }
                    coedges.push(ci);
                    let Some(ce_rec) = self.record(ci) else {
                        break;
                    };
                    let ce_flags = self.flag(ci);
                    let edge_ref = ref_at(ce_flags, ce_rec, 6);
                    let pc_ref = coedge_pcurve_ref(ce_rec);
                    if let Some(pc) = pc_ref {
                        if self.record(pc).is_some() {
                            pcurve_uses.push((
                                pc,
                                PcurveUseSite {
                                    face_slot,
                                    walk_ordinal,
                                    coedge_slot: ci,
                                    edge_slot: edge_ref,
                                    surface_slot: Some(surf_ref),
                                },
                            ));
                        } else {
                            dangling_pcurve_count += 1;
                        }
                    }
                    if let Some(ei) = edge_ref {
                        if self.kind(ei).is_some_and(RecordKind::is_edge) {
                            edge_uses.push((
                                ei,
                                EdgeFaceUse {
                                    face_slot,
                                    walk_ordinal,
                                    coedge_slot: ci,
                                    surface_slot: Some(surf_ref),
                                    pcurve_slot: pc_ref,
                                },
                            ));
                            if seen_edges.insert(ei) {
                                edges.push(ei);
                                self.collect_edge_endpoints(
                                    ei,
                                    &mut seen_vertices,
                                    &mut vertices,
                                    &mut seen_points,
                                    &mut points,
                                );
                            }
                        }
                    }
                    walk_ordinal = walk_ordinal.saturating_add(1);
                    ce_ref = ref_at(ce_flags, ce_rec, 3);
                    if ce_ref == Some(first_ce) {
                        break;
                    }
                }
            }
            loop_ref = ref_at(lp_flags, lp_rec, 3);
        }

        FaceWalkSummary {
            kept: true,
            missing_surface_kind: None,
            surface_slot: Some(surf_ref),
            owner_slot,
            loops: Arc::from(loops),
            coedges: Arc::from(coedges),
            edges: Arc::from(edges),
            vertices: Arc::from(vertices),
            points: Arc::from(points),
            pcurve_uses: Arc::from(pcurve_uses),
            edge_uses: Arc::from(edge_uses),
            dangling_pcurve_count,
        }
    }

    fn collect_edge_endpoints(
        &self,
        edge_slot: i64,
        seen_vertices: &mut FastSet<i64>,
        vertices: &mut Vec<i64>,
        seen_points: &mut FastSet<i64>,
        points: &mut Vec<i64>,
    ) {
        let Some(edge) = self.record(edge_slot) else {
            return;
        };
        let e_flags = self.flag(edge_slot);
        for slot in [3_usize, 5] {
            let Some(vi) = ref_at(e_flags, edge, slot) else {
                continue;
            };
            if !self.kind(vi).is_some_and(RecordKind::is_vertex) {
                continue;
            }
            if seen_vertices.insert(vi) {
                vertices.push(vi);
            }
            if let Some(vrec) = self.record(vi) {
                if let Some(pi) = vertex_point_ref(vrec) {
                    if self.record(pi).is_some() && seen_points.insert(pi) {
                        points.push(pi);
                    }
                }
            }
        }
    }

    fn unlink_face_walk(
        &mut self,
        walk: &FaceWalkSummary,
        delta: &mut Subphase0Delta,
        touched_edges_for_saved: &mut BTreeSet<i64>,
        touched_pcurves: &mut BTreeSet<i64>,
        touched_edges_for_uses: &mut BTreeSet<i64>,
    ) {
        if !walk.kept {
            return;
        }
        if let Some(surf) = walk.surface_slot {
            let next = self
                .face_surface_counts
                .get(&surf)
                .copied()
                .unwrap_or(0)
                .saturating_sub(1);
            if next == 0 {
                self.face_surface_counts.remove(&surf);
            } else {
                self.face_surface_counts.insert(surf, next);
            }
        }
        for &lp in walk.loops.iter() {
            let next = self
                .face_loop_counts
                .get(&lp)
                .copied()
                .unwrap_or(0)
                .saturating_sub(1);
            if next > 0 {
                delta.touched_shared_loop_or_coedge = true;
                self.face_loop_counts.insert(lp, next);
            } else {
                self.face_loop_counts.remove(&lp);
                self.clear_reach_bit(lp, R_LOOP);
            }
            delta.dirty_loops.insert(lp);
        }
        for &ce in walk.coedges.iter() {
            let next = self
                .face_coedge_counts
                .get(&ce)
                .copied()
                .unwrap_or(0)
                .saturating_sub(1);
            if next > 0 {
                delta.touched_shared_loop_or_coedge = true;
                self.face_coedge_counts.insert(ce, next);
            } else {
                self.face_coedge_counts.remove(&ce);
                self.clear_reach_bit(ce, R_COEDGE);
            }
            delta.dirty_coedges.insert(ce);
        }
        for &e in walk.edges.iter() {
            let next = self
                .face_edge_counts
                .get(&e)
                .copied()
                .unwrap_or(0)
                .saturating_sub(1);
            if next == 0 {
                self.face_edge_counts.remove(&e);
            } else {
                self.face_edge_counts.insert(e, next);
            }
            touched_edges_for_saved.insert(e);
            touched_edges_for_uses.insert(e);
            delta.dirty_edges.insert(e);
        }
        for &(pc, _) in walk.pcurve_uses.iter() {
            touched_pcurves.insert(pc);
        }
        for &v in walk.vertices.iter() {
            delta.dirty_vertices.insert(v);
        }
        for &p in walk.points.iter() {
            delta.dirty_points.insert(p);
        }
    }

    fn link_face_walk(
        &mut self,
        walk: &FaceWalkSummary,
        delta: &mut Subphase0Delta,
        touched_edges_for_saved: &mut BTreeSet<i64>,
        touched_pcurves: &mut BTreeSet<i64>,
        touched_edges_for_uses: &mut BTreeSet<i64>,
    ) {
        if !walk.kept {
            return;
        }
        if let Some(surf) = walk.surface_slot {
            let next = self.face_surface_counts.get(&surf).copied().unwrap_or(0) + 1;
            self.face_surface_counts.insert(surf, next);
        }
        for &lp in walk.loops.iter() {
            let next = self.face_loop_counts.get(&lp).copied().unwrap_or(0) + 1;
            if next > 1 {
                delta.touched_shared_loop_or_coedge = true;
            }
            self.face_loop_counts.insert(lp, next);
            self.set_reach_bit(lp, R_LOOP);
            delta.dirty_loops.insert(lp);
        }
        for &ce in walk.coedges.iter() {
            let next = self.face_coedge_counts.get(&ce).copied().unwrap_or(0) + 1;
            if next > 1 {
                delta.touched_shared_loop_or_coedge = true;
            }
            self.face_coedge_counts.insert(ce, next);
            self.set_reach_bit(ce, R_COEDGE);
            delta.dirty_coedges.insert(ce);
        }
        for &e in walk.edges.iter() {
            let next = self.face_edge_counts.get(&e).copied().unwrap_or(0) + 1;
            self.face_edge_counts.insert(e, next);
            touched_edges_for_saved.insert(e);
            touched_edges_for_uses.insert(e);
            delta.dirty_edges.insert(e);
        }
        for &(pc, _) in walk.pcurve_uses.iter() {
            touched_pcurves.insert(pc);
        }
        for &v in walk.vertices.iter() {
            delta.dirty_vertices.insert(v);
        }
        for &p in walk.points.iter() {
            delta.dirty_points.insert(p);
        }
    }

    fn set_reach_bit(&mut self, slot: i64, bit: u32) {
        let cur = self.reach_bits.get(&slot).copied().unwrap_or(0);
        if cur & bit == 0 {
            self.reach_bits.insert(slot, cur | bit);
        }
    }

    fn clear_reach_bit(&mut self, slot: i64, bit: u32) {
        let cur = self.reach_bits.get(&slot).copied().unwrap_or(0);
        let next = cur & !bit;
        if next == 0 {
            self.reach_bits.remove(&slot);
        } else if next != cur {
            self.reach_bits.insert(slot, next);
        }
    }

    fn rebuild_pcurve_use_sites(&mut self, pc_slot: i64) {
        let mut sites = Vec::new();
        if let Some(coedges) = self.pcurve_coedges_rev.get(&pc_slot) {
            let mut candidate_faces = BTreeSet::new();
            for ce in coedges.iter() {
                if let Some(lp) = self.ref_at_slot(ce, 8) {
                    if let Some(face) = self.ref_at_slot(lp, 5) {
                        candidate_faces.insert(face);
                    }
                }
            }
            for face in candidate_faces {
                if let Some(walk) = self.face_walks.get(&face) {
                    for &(pc, site) in walk.pcurve_uses.iter() {
                        if pc == pc_slot {
                            sites.push(site);
                        }
                    }
                }
            }
        }
        sites.sort_unstable();
        if sites.is_empty() {
            self.pcurve_use_sites.remove(&pc_slot);
            self.clear_reach_bit(pc_slot, R_PCURVE_ENCOUNTERED);
        } else {
            self.pcurve_use_sites.insert(pc_slot, Arc::from(sites));
            self.set_reach_bit(pc_slot, R_PCURVE_ENCOUNTERED);
        }
    }

    fn rebuild_edge_face_uses(&mut self, edge_slot: i64) {
        let mut uses = Vec::new();
        if let Some(coedges) = self.edge_coedges_rev.get(&edge_slot) {
            let mut candidate_faces = BTreeSet::new();
            for ce in coedges.iter() {
                if let Some(lp) = self.ref_at_slot(ce, 8) {
                    if let Some(face) = self.ref_at_slot(lp, 5) {
                        candidate_faces.insert(face);
                    }
                }
            }
            for face in candidate_faces {
                if let Some(walk) = self.face_walks.get(&face) {
                    for &(e, u) in walk.edge_uses.iter() {
                        if e == edge_slot {
                            uses.push(u);
                        }
                    }
                }
            }
        }
        uses.sort_unstable();
        if uses.is_empty() {
            self.edge_face_uses.remove(&edge_slot);
        } else {
            self.edge_face_uses.insert(edge_slot, Arc::from(uses));
        }
    }

    fn update_edge_reach_and_ends(&mut self, edge_slot: i64, delta: &mut Subphase0Delta) {
        let is_live_edge = self.kind(edge_slot).is_some_and(RecordKind::is_edge);
        let reached = is_live_edge
            && (self.face_edge_counts.get(&edge_slot).copied().unwrap_or(0) > 0
                || self.saved_free_edges.contains(&edge_slot)
                || self.wire_edge_counts.get(&edge_slot).copied().unwrap_or(0) > 0);
        let was_reached = self.has_reach(edge_slot, R_EDGE);
        if reached {
            self.set_reach_bit(edge_slot, R_EDGE);
        } else {
            self.clear_reach_bit(edge_slot, R_EDGE);
        }
        if reached || was_reached {
            if let Some(edge) = self.record(edge_slot) {
                let e_flags = self.flag(edge_slot);
                for field in [3_usize, 5] {
                    if let Some(v) = ref_at(e_flags, edge, field) {
                        delta.dirty_vertices.insert(v);
                        if let Some(vrec) = self.record(v) {
                            if let Some(p) = vertex_point_ref(vrec) {
                                delta.dirty_points.insert(p);
                            }
                        }
                    }
                }
                if let Some(cv) = ref_at(e_flags, edge, 8) {
                    delta.dirty_curves.insert(cv);
                }
            }
        }
    }

    fn recompute_wire_shells(
        &mut self,
        affected_shells: &mut BTreeSet<i64>,
        delta: &mut Subphase0Delta,
    ) {
        // Because `walked_coedges` is shared globally across shells in ascending
        // `shell_slot` order (`topology.rs:735`), walk shells that carry wire roots
        // (or previously had wires) in ascending slot order!
        let mut shells_with_wires = BTreeSet::<i64>::new();
        for (shell_slot, _) in self.shell_wires.iter() {
            shells_with_wires.insert(shell_slot);
        }
        for shell_slot in self.live_shells.iter() {
            if self.shell_has_potential_wire(shell_slot) {
                shells_with_wires.insert(shell_slot);
            }
        }

        // Unlink old wire edge counts for shells we are re-walking.
        let mut old_wire_edges = BTreeSet::<i64>::new();
        let mut old_free_verts = BTreeSet::<i64>::new();
        for &shell_slot in &shells_with_wires {
            if let Some(old) = self.shell_wires.get(&shell_slot) {
                for &e in old.wire_edges.iter() {
                    old_wire_edges.insert(e);
                }
                for &v in old.free_vertices.iter() {
                    old_free_verts.insert(v);
                }
            }
        }
        self.wire_edge_counts = PagedMap::new();

        let mut walked_coedges = FastSet::default();
        for shell_slot in shells_with_wires {
            let old_summary = self.shell_wires.get(&shell_slot).cloned();
            if self.kind(shell_slot) != Some(RecordKind::Shell) {
                self.shell_wires.remove(&shell_slot);
                affected_shells.insert(shell_slot);
                continue;
            }
            let summary = self.walk_single_shell_wires(shell_slot, &mut walked_coedges);
            let changed = match &old_summary {
                Some(old) => {
                    old.wire_edges != summary.wire_edges
                        || old.free_vertices != summary.free_vertices
                }
                None => !summary.wire_edges.is_empty() || !summary.free_vertices.is_empty(),
            };
            if changed {
                affected_shells.insert(shell_slot);
            }
            for &e in summary.wire_edges.iter() {
                let next = self.wire_edge_counts.get(&e).copied().unwrap_or(0) + 1;
                self.wire_edge_counts.insert(e, next);
                delta.dirty_edges.insert(e);
            }
            for &v in summary.free_vertices.iter() {
                delta.dirty_vertices.insert(v);
                if let Some(vrec) = self.record(v) {
                    if let Some(p) = vertex_point_ref(vrec) {
                        delta.dirty_points.insert(p);
                    }
                }
            }
            if summary.wire_edges.is_empty() && summary.free_vertices.is_empty() {
                self.shell_wires.remove(&shell_slot);
            } else {
                self.shell_wires.insert(shell_slot, Arc::new(summary));
            }
        }
        for e in old_wire_edges {
            delta.dirty_edges.insert(e);
        }
        for v in old_free_verts {
            delta.dirty_vertices.insert(v);
            if let Some(vrec) = self.record(v) {
                if let Some(p) = vertex_point_ref(vrec) {
                    delta.dirty_points.insert(p);
                }
            }
        }
    }

    fn shell_has_potential_wire(&self, shell_slot: i64) -> bool {
        if self.ref_at_slot(shell_slot, 6).is_some() {
            return true;
        }
        self.ref_at_slot(shell_slot, 4).is_some()
    }

    fn walk_single_shell_wires(
        &self,
        shell_slot: i64,
        walked_coedges: &mut FastSet<i64>,
    ) -> ShellWireSummary {
        let mut wire_edges = Vec::new();
        let mut free_vertices = Vec::new();
        let mut shell_edges_set = FastSet::default();
        let mut shell_verts_set = FastSet::default();
        let mut wire_guard = FastSet::default();

        for root in self.shell_wire_roots(shell_slot) {
            let mut wire_ref = Some(root);
            while let Some(wire_index) = wire_ref {
                if !wire_guard.insert(wire_index) {
                    break;
                }
                if self.kind(wire_index) != Some(RecordKind::Wire) {
                    break;
                }
                let owner_ok = self
                    .ref_at_slot(wire_index, 5)
                    .is_some_and(|owner| self.resolves_to_shell(owner, shell_slot));
                if !owner_ok {
                    break;
                }
                if let Some(first_coedge) = self.ref_at_slot(wire_index, 4) {
                    let mut coedge_ref = Some(first_coedge);
                    while let Some(coedge_index) = coedge_ref {
                        if !walked_coedges.insert(coedge_index) {
                            break;
                        }
                        if !self.kind(coedge_index).is_some_and(RecordKind::is_coedge) {
                            break;
                        }
                        if let Some(edge_index) = self.ref_at_slot(coedge_index, 6) {
                            if shell_edges_set.insert(edge_index) {
                                wire_edges.push(edge_index);
                            }
                        }
                        coedge_ref = self.ref_at_slot(coedge_index, 3);
                        if coedge_ref == Some(first_coedge) {
                            break;
                        }
                    }
                }
                let free_vertex = if self.ref_at_slot(wire_index, 4).is_none() {
                    self.ref_at_slot(wire_index, 6)
                        .filter(|&v| self.kind(v).is_some_and(RecordKind::is_vertex))
                } else {
                    None
                };
                if let Some(vertex) = free_vertex {
                    if shell_verts_set.insert(vertex) {
                        free_vertices.push(vertex);
                    }
                }
                wire_ref = self.ref_at_slot(wire_index, 3);
            }
        }

        ShellWireSummary {
            wire_edges: Arc::from(wire_edges),
            free_vertices: Arc::from(free_vertices),
        }
    }

    fn shell_wire_roots(&self, shell_slot: i64) -> Vec<i64> {
        let mut out: Vec<i64> = self.ref_at_slot(shell_slot, 6).into_iter().collect();
        let mut pending: Vec<i64> = self.ref_at_slot(shell_slot, 4).into_iter().collect();
        if pending.is_empty() {
            return out;
        }
        let mut visited = FastSet::default();
        while let Some(index) = pending.pop() {
            if self.kind(index) != Some(RecordKind::Subshell)
                || self.subshell_ancestor_shells.get(&index) != Some(&shell_slot)
            {
                break;
            }
            if !visited.insert(index) {
                break;
            }
            if let Some(wire) = self.ref_at_slot(index, 7) {
                out.push(wire);
            }
            if let Some(next) = self.ref_at_slot(index, 4) {
                pending.push(next);
            }
            if let Some(child) = self.ref_at_slot(index, 5) {
                pending.push(child);
            }
        }
        out
    }

    #[inline]
    pub(crate) fn resolves_to_shell(&self, owner: i64, shell_slot: i64) -> bool {
        owner == shell_slot || self.subshell_ancestor_shells.get(&owner) == Some(&shell_slot)
    }

    /// Exact forward-chain `shell_faces_dense` walk (`topology.rs:1257-1310`).
    pub(crate) fn walk_shell_faces(&self, shell_slot: i64) -> Vec<i64> {
        let mut out = Vec::new();
        let mut visited = FastSet::default();
        self.walk_face_chain(
            self.ref_at_slot(shell_slot, 5),
            |f| self.ref_at_slot(f, 5) == Some(shell_slot),
            &mut visited,
            &mut out,
        );
        let mut pending: Vec<i64> = self.ref_at_slot(shell_slot, 4).into_iter().collect();
        if pending.is_empty() {
            return out;
        }
        let mut guard = FastSet::default();
        while let Some(index) = pending.pop() {
            if !guard.insert(index) {
                break;
            }
            if self.kind(index) != Some(RecordKind::Subshell)
                || !self.resolves_to_shell(index, shell_slot)
            {
                break;
            }
            self.walk_face_chain(
                self.ref_at_slot(index, 6),
                |f| {
                    self.ref_at_slot(f, 5)
                        .is_some_and(|owner| self.resolves_to_shell(owner, shell_slot))
                },
                &mut visited,
                &mut out,
            );
            if let Some(next) = self.ref_at_slot(index, 4) {
                pending.push(next);
            }
            if let Some(child) = self.ref_at_slot(index, 5) {
                pending.push(child);
            }
        }
        out
    }

    fn walk_face_chain(
        &self,
        first: Option<i64>,
        owned: impl Fn(i64) -> bool,
        visited: &mut FastSet<i64>,
        out: &mut Vec<i64>,
    ) {
        let mut cur = first;
        while let Some(index) = cur {
            if !visited.insert(index) || self.kind(index) != Some(RecordKind::Face) {
                break;
            }
            if !owned(index) {
                break;
            }
            if self.face_walks.get(&index).is_some_and(|w| w.kept) {
                out.push(index);
            }
            cur = self.ref_at_slot(index, 3);
        }
    }

    pub(crate) fn walk_region_shell_chain(&self, region_slot: i64) -> Vec<i64> {
        let mut out = Vec::new();
        let mut visited = FastSet::default();
        let mut cur = self.ref_at_slot(region_slot, 4);
        while let Some(index) = cur {
            if !visited.insert(index) || self.kind(index) != Some(RecordKind::Shell) {
                break;
            }
            if self.ref_at_slot(index, 7) != Some(region_slot) {
                break;
            }
            out.push(index);
            cur = self.ref_at_slot(index, 3);
        }
        out
    }

    pub(crate) fn walk_body_region_chain(&self, body_slot: i64) -> Vec<i64> {
        let mut out = Vec::new();
        let mut visited = FastSet::default();
        let mut cur = self.ref_at_slot(body_slot, 3);
        while let Some(index) = cur {
            if !visited.insert(index) || self.kind(index) != Some(RecordKind::RegionOrLump) {
                break;
            }
            if self.ref_at_slot(index, 5) != Some(body_slot) {
                break;
            }
            out.push(index);
            cur = self.ref_at_slot(index, 3);
        }
        out
    }

    /// Recompute `R_VERTEX` and `R_POINT` reachability strictly for dirty vertices
    /// and points (and update `R_FACE` for dirty faces).
    fn recompute_vertex_point_reach(&mut self, delta: &mut Subphase0Delta) {
        for &face_slot in &delta.dirty_faces {
            if self.face_walks.get(&face_slot).is_some_and(|w| w.kept) {
                self.set_reach_bit(face_slot, R_FACE);
            } else {
                self.clear_reach_bit(face_slot, R_FACE);
            }
        }

        // Dirty vertices: reached iff live vertex AND (referenced by at least one
        // `R_EDGE` edge OR listed as a free vertex of some live wire shell).
        let dirty_verts: Vec<i64> = delta.dirty_vertices.iter().copied().collect();
        for v_slot in dirty_verts {
            let reached = self.is_vertex_structurally_reached(v_slot);
            if reached {
                self.set_reach_bit(v_slot, R_VERTEX);
            } else {
                self.clear_reach_bit(v_slot, R_VERTEX);
            }
            if let Some(vrec) = self.record(v_slot) {
                if let Some(pt) = vertex_point_ref(vrec) {
                    delta.dirty_points.insert(pt);
                }
            }
        }

        // Dirty points: reached iff live record AND referenced by at least one
        // `R_VERTEX` vertex.
        let dirty_pts: Vec<i64> = delta.dirty_points.iter().copied().collect();
        for p_slot in dirty_pts {
            let reached = self.record(p_slot).is_some()
                && self
                    .point_vertices_rev
                    .get(&p_slot)
                    .is_some_and(|verts| verts.iter().any(|v| self.has_reach(v, R_VERTEX)));
            if reached {
                self.set_reach_bit(p_slot, R_POINT);
            } else {
                self.clear_reach_bit(p_slot, R_POINT);
            }
        }
    }

    fn is_vertex_structurally_reached(&self, v_slot: i64) -> bool {
        if !self.kind(v_slot).is_some_and(RecordKind::is_vertex) {
            return false;
        }
        if self
            .vertex_edges_rev
            .get(&v_slot)
            .is_some_and(|edges| edges.iter().any(|e| self.has_reach(e, R_EDGE)))
        {
            return true;
        }
        for (_, wire) in self.shell_wires.iter() {
            if wire.free_vertices.contains(&v_slot) {
                return true;
            }
        }
        false
    }

    /// Walk a loop's coedge ring matching `ring_coedges_dense` (`topology.rs:1098-1135`).
    pub(crate) fn ring_coedges(&self, loop_slot: i64) -> Vec<i64> {
        let Some(first) = self.ref_at_slot(loop_slot, 4) else {
            return Vec::new();
        };
        let mut out = Vec::with_capacity(4);
        let mut visited = FastSet::default();
        let mut cur = Some(first);
        while let Some(ci) = cur {
            if !visited.insert(ci)
                || !self.has_reach(ci, R_COEDGE)
                || !self.kind(ci).is_some_and(RecordKind::is_coedge)
            {
                break;
            }
            if self.ref_at_slot(ci, 8) != Some(loop_slot) {
                break;
            }
            out.push(ci);
            cur = self.ref_at_slot(ci, 3);
            if cur == Some(first) {
                break;
            }
        }
        out
    }

    /// Walk a face's loop chain matching `loop_chain_dense` (`topology.rs:1166-1195`).
    pub(crate) fn face_loop_chain(&self, face_slot: i64) -> Vec<i64> {
        let mut out = Vec::new();
        let mut visited = FastSet::default();
        let mut cur = self.ref_at_slot(face_slot, 4);
        while let Some(li) = cur {
            if !visited.insert(li) || self.kind(li) != Some(RecordKind::Loop) {
                break;
            }
            if self.ref_at_slot(li, 5) != Some(face_slot) {
                break;
            }
            if self.has_reach(li, R_LOOP) {
                out.push(li);
            }
            cur = self.ref_at_slot(li, 3);
        }
        out
    }
}
