// SPDX-License-Identifier: Apache-2.0
//! Subphase 0: Persistent `LiveSlotGraph`, reverse dependency maps, and complete
//! structural reachability across faces, saved free edges, and wire shells.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::sync::Arc;

use cadmpeg_core::graph::follow;
use cadmpeg_core::parallelism::Schedule;

use super::paged::{dec_slot_u32, inc_slot_u32, SlotPagedMap, SlotPagedSet, SmallRevSet};
use super::types::{AsmSlotChange, SlotRecord};
use crate::brep::attributes::{attribute_next, attribute_owner};
use crate::brep::dense::{
    record_flags, RecordKind, FLAG_ENDS_WITH_ATTRIB, R_COEDGE, R_EDGE, R_FACE, R_LOOP, R_POINT,
    R_VERTEX,
};
use crate::brep::entity::{RecordGraph, TolerantUse};
use crate::brep::geometry::{coedge_pcurve_ref, vertex_point_ref};
use crate::brep::topology::walk_subshells;
use crate::fast_hash::{FastMap, FastSet};
use crate::sab::{Record, Token};

/// Fewest affected faces that Subphase 0 walks on worker threads.
const PARALLEL_FACE_WALKS: usize = 256;
/// Faces one worker claims at a time.
const FACE_WALK_CHUNK: usize = 64;
/// Fewest initial sorted upserts that parallelize reverse-edge extraction.
const PARALLEL_SEED_SLOTS: usize = 4_096;

/// Extra reachability bit marking a pcurve encountered by at least one reached
/// coedge during Subphase 0 (distinct from `PcurveDecoded` / `R_PCURVE` finalized
/// in Subphase 1).
pub(super) const R_PCURVE_ENCOUNTERED: u32 = 1 << 24;

/// One coedge's face-walk use of a pcurve, ordered canonically by `(face_slot, walk_ordinal)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct PcurveUseSite {
    pub(crate) face_slot: i64,
    pub(crate) walk_ordinal: usize,
    pub(crate) coedge_slot: i64,
    pub(crate) edge_slot: Option<i64>,
    pub(crate) surface_slot: Option<i64>,
}

/// One coedge's face-walk use of an edge, ordered canonically by `(face_slot, walk_ordinal)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct EdgeFaceUse {
    pub(crate) face_slot: i64,
    pub(crate) walk_ordinal: usize,
    pub(crate) coedge_slot: i64,
    pub(crate) surface_slot: Option<i64>,
    pub(crate) pcurve_slot: Option<i64>,
}

/// Per-face structural walk result computed during Subphase 0.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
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
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ShellWireSummary {
    pub(crate) wire_edges: Arc<[i64]>,
    pub(crate) free_vertices: Arc<[i64]>,
    pub(crate) watch_slots: Arc<[i64]>,
}

/// Cached hot topology reference fields `[ref3, ref5, ref6, ref7, ref8]`
/// covering `next`, `owner`, `edge/face`, `surface/shell`, and `curve/loop`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SlotRefs([i64; 5]);

impl SlotRefs {
    const NONE: i64 = -1;

    fn from_record(rec: &Record) -> Option<Self> {
        if !rec.tokens.has_ref() {
            return None;
        }
        let mut refs = [Self::NONE; 5];
        let mut any = false;
        if rec.tokens.has_flat_chunks() {
            let slice = rec.tokens.as_slice();
            for (dst, field) in refs.iter_mut().zip([3_usize, 5, 6, 7, 8]) {
                if let Some(Token::Ref(v)) = slice.get(field) {
                    if *v >= 0 {
                        *dst = *v;
                        any = true;
                    }
                }
            }
        } else {
            for (idx, tok) in rec.chunks().enumerate() {
                let slot = match idx {
                    3 => 0,
                    5 => 1,
                    6 => 2,
                    7 => 3,
                    8 => 4,
                    n if n > 8 => break,
                    _ => continue,
                };
                if let Token::Ref(v) = *tok {
                    if v >= 0 {
                        refs[slot] = v;
                        any = true;
                    }
                }
            }
        }
        any.then_some(Self(refs))
    }

    #[inline]
    fn get(self, field: usize) -> Option<i64> {
        let idx = match field {
            3 => 0,
            5 => 1,
            6 => 2,
            7 => 3,
            8 => 4,
            _ => return None,
        };
        let v = self.0[idx];
        (v >= 0).then_some(v)
    }
}

/// Persistent flat 2-level `CoW` live slot graph + inline reverse adjacency maps
/// + Subphase 0 structural reachability state. `Clone` is `O(1)`.
#[derive(Clone, Debug, Default)]
pub(crate) struct LiveSlotGraph {
    pub(crate) records: SlotPagedMap<SlotRecord>,
    pub(crate) slot_refs: SlotPagedMap<SlotRefs>,
    pub(crate) kinds: SlotPagedMap<RecordKind>,
    pub(crate) flags: SlotPagedMap<u8>,

    // Live kind indices (ordered by slot).
    pub(crate) live_faces: SlotPagedSet,
    pub(crate) live_shells: SlotPagedSet,
    pub(crate) live_subshells: SlotPagedSet,
    pub(crate) live_regions: SlotPagedSet,
    pub(crate) live_bodies: SlotPagedSet,
    pub(crate) live_edges: SlotPagedSet,
    pub(crate) live_attribs: SlotPagedSet,

    // Reverse adjacency maps (updated in `O(Δ)` per changed slot).
    pub(crate) surface_faces: SlotPagedMap<SmallRevSet<i64>>,
    pub(crate) face_loops_rev: SlotPagedMap<SmallRevSet<i64>>,
    pub(crate) loop_coedges_rev: SlotPagedMap<SmallRevSet<i64>>,
    pub(crate) edge_coedges_rev: SlotPagedMap<SmallRevSet<i64>>,
    pub(crate) coedge_partner_rev: SlotPagedMap<SmallRevSet<i64>>,
    pub(crate) pcurve_coedges_rev: SlotPagedMap<SmallRevSet<i64>>,
    pub(crate) intcurve_pcurves_rev: SlotPagedMap<SmallRevSet<i64>>,
    pub(crate) curve_edges_rev: SlotPagedMap<SmallRevSet<i64>>,
    pub(crate) vertex_edges_rev: SlotPagedMap<SmallRevSet<i64>>,
    pub(crate) point_vertices_rev: SlotPagedMap<SmallRevSet<i64>>,
    pub(crate) transform_bodies_rev: SlotPagedMap<SmallRevSet<i64>>,
    pub(crate) subshell_children_rev: SlotPagedMap<SmallRevSet<i64>>,
    pub(crate) subshell_faces_rev: SlotPagedMap<SmallRevSet<i64>>,
    pub(crate) region_shells_rev: SlotPagedMap<SmallRevSet<i64>>,
    pub(crate) body_regions_rev: SlotPagedMap<SmallRevSet<i64>>,
    pub(crate) attr_next_rev: SlotPagedMap<SmallRevSet<i64>>,
    pub(crate) attr_owner_rev: SlotPagedMap<SmallRevSet<i64>>,
    pub(crate) attr_first_rev: SlotPagedMap<SmallRevSet<i64>>,
    pub(crate) wire_owner_rev: SlotPagedMap<SmallRevSet<i64>>,
    pub(crate) shell_ref_faces_rev: SlotPagedMap<SmallRevSet<i64>>,

    // Subphase 0 reachability outputs.
    pub(crate) subshell_ancestor_shells: SlotPagedMap<i64>,
    pub(crate) face_walks: SlotPagedMap<Arc<FaceWalkSummary>>,
    pub(crate) shell_wires: SlotPagedMap<Arc<ShellWireSummary>>,
    pub(crate) shell_faces: SlotPagedMap<Arc<[i64]>>,
    pub(crate) region_shells: SlotPagedMap<Arc<[i64]>>,
    pub(crate) body_regions: SlotPagedMap<Arc<[i64]>>,

    // Structural reference counts from face walks / saved edges / wire shells.
    pub(crate) face_loop_counts: SlotPagedMap<u32>,
    pub(crate) face_coedge_counts: SlotPagedMap<u32>,
    pub(crate) face_edge_counts: SlotPagedMap<u32>,
    pub(crate) face_surface_counts: SlotPagedMap<u32>,
    pub(crate) walked_loop_faces_rev: SlotPagedMap<SmallRevSet<i64>>,
    pub(crate) walked_coedge_faces_rev: SlotPagedMap<SmallRevSet<i64>>,
    pub(crate) pcurve_walk_faces_rev: SlotPagedMap<SmallRevSet<i64>>,
    pub(crate) edge_walk_faces_rev: SlotPagedMap<SmallRevSet<i64>>,
    pub(crate) saved_free_edges: SlotPagedSet,
    pub(crate) shells_with_wire_roots: SlotPagedSet,
    pub(crate) shell_wire_root_counts: SlotPagedMap<u32>,
    pub(crate) wire_edge_counts: SlotPagedMap<u32>,
    pub(crate) wire_edge_shells_rev: SlotPagedMap<SmallRevSet<(i64, usize)>>,
    pub(crate) free_vertex_counts: SlotPagedMap<u32>,
    pub(crate) wire_watch_slots: SlotPagedMap<u32>,
    pub(crate) pcurve_use_sites: SlotPagedMap<Arc<[PcurveUseSite]>>,
    pub(crate) edge_face_uses: SlotPagedMap<Arc<[EdgeFaceUse]>>,
    /// Structural reach bits computed by Subphase 0 (`R_FACE`, `R_LOOP`,
    /// `R_COEDGE`, `R_EDGE`, `R_VERTEX`, `R_POINT`, `R_PCURVE_ENCOUNTERED`).
    pub(crate) reach_bits: SlotPagedMap<u32>,
}

#[inline]
pub(super) fn into_sorted_vec(set: FastSet<i64>) -> Vec<i64> {
    let mut vec: Vec<i64> = set.into_iter().collect();
    vec.sort_unstable();
    vec
}

#[inline]
pub(super) fn sort_dedup(vec: &mut Vec<i64>) {
    if vec.len() > 1 {
        vec.sort_unstable();
        vec.dedup();
    }
}

#[derive(Default)]
struct FaceWalkAccum {
    touched_edges_for_saved: FastSet<i64>,
    touched_pcurves: FastSet<i64>,
    touched_edges_for_uses: FastSet<i64>,
    shared_loops: Vec<i64>,
    shared_coedges: Vec<i64>,
}

#[derive(Default)]
struct PreChangeAffected {
    faces: FastSet<i64>,
    subshell_roots: FastSet<i64>,
    shells: FastSet<i64>,
    regions: FastSet<i64>,
    bodies: FastSet<i64>,
    wire_dirty: bool,
}

#[derive(Default)]
struct Subphase0Builder {
    changed_slots: Vec<i64>,
    dirty_faces: FastSet<i64>,
    dirty_loops: FastSet<i64>,
    dirty_coedges: FastSet<i64>,
    dirty_edges: FastSet<i64>,
    dirty_vertices: FastSet<i64>,
    dirty_points: FastSet<i64>,
    dirty_surfaces: FastSet<i64>,
    dirty_pcurves: FastSet<i64>,
    dirty_curves: FastSet<i64>,
    dirty_shells: FastSet<i64>,
    dirty_regions: FastSet<i64>,
    dirty_bodies: FastSet<i64>,
    dirty_saved_edges: FastSet<i64>,
    dirty_attribs: FastSet<i64>,
    face_walk_missing_surface_removed: Vec<&'static str>,
    face_walk_missing_surface_added: Vec<&'static str>,
    face_walk_dangling_pcurves_delta: i64,
    face_surface_count_deltas: BTreeMap<i64, i64>,
}

#[inline]
fn capped_workers(workers: usize) -> usize {
    match cadmpeg_core::parallelism::available_helpers().checked_add(1) {
        Some(limit) => workers.min(limit),
        None => workers,
    }
}

impl Subphase0Builder {
    fn add_dangling_pcurves(&mut self, count: usize) {
        if let Ok(value) = i64::try_from(count) {
            if let Some(next) = self.face_walk_dangling_pcurves_delta.checked_add(value) {
                self.face_walk_dangling_pcurves_delta = next;
            }
        }
    }

    fn sub_dangling_pcurves(&mut self, count: usize) {
        if let Ok(value) = i64::try_from(count) {
            if let Some(next) = self.face_walk_dangling_pcurves_delta.checked_sub(value) {
                self.face_walk_dangling_pcurves_delta = next;
            }
        }
    }

    fn finalize(self) -> Subphase0Delta {
        Subphase0Delta {
            changed_slots: self.changed_slots,
            dirty_faces: into_sorted_vec(self.dirty_faces),
            dirty_loops: into_sorted_vec(self.dirty_loops),
            dirty_coedges: into_sorted_vec(self.dirty_coedges),
            dirty_edges: into_sorted_vec(self.dirty_edges),
            dirty_vertices: into_sorted_vec(self.dirty_vertices),
            dirty_points: into_sorted_vec(self.dirty_points),
            dirty_surfaces: into_sorted_vec(self.dirty_surfaces),
            dirty_pcurves: into_sorted_vec(self.dirty_pcurves),
            dirty_curves: into_sorted_vec(self.dirty_curves),
            dirty_shells: into_sorted_vec(self.dirty_shells),
            dirty_regions: into_sorted_vec(self.dirty_regions),
            dirty_bodies: into_sorted_vec(self.dirty_bodies),
            dirty_saved_edges: into_sorted_vec(self.dirty_saved_edges),
            dirty_attribs: into_sorted_vec(self.dirty_attribs),
            face_walk_missing_surface_removed: self.face_walk_missing_surface_removed,
            face_walk_missing_surface_added: self.face_walk_missing_surface_added,
            face_walk_dangling_pcurves_delta: self.face_walk_dangling_pcurves_delta,
            face_surface_count_deltas: self.face_surface_count_deltas,
        }
    }
}

/// Summary of every slot and structural entity invalidated by Subphase 0.
/// All `dirty_*` vectors are sorted in strictly ascending order and deduplicated.
#[derive(Clone, Debug, Default)]
pub(crate) struct Subphase0Delta {
    pub(crate) changed_slots: Vec<i64>,
    pub(crate) dirty_faces: Vec<i64>,
    pub(crate) dirty_loops: Vec<i64>,
    pub(crate) dirty_coedges: Vec<i64>,
    pub(crate) dirty_edges: Vec<i64>,
    pub(crate) dirty_vertices: Vec<i64>,
    pub(crate) dirty_points: Vec<i64>,
    pub(crate) dirty_surfaces: Vec<i64>,
    pub(crate) dirty_pcurves: Vec<i64>,
    pub(crate) dirty_curves: Vec<i64>,
    pub(crate) dirty_shells: Vec<i64>,
    pub(crate) dirty_regions: Vec<i64>,
    pub(crate) dirty_bodies: Vec<i64>,
    pub(crate) dirty_saved_edges: Vec<i64>,
    pub(crate) dirty_attribs: Vec<i64>,
    pub(crate) face_walk_missing_surface_removed: Vec<&'static str>,
    pub(crate) face_walk_missing_surface_added: Vec<&'static str>,
    pub(crate) face_walk_dangling_pcurves_delta: i64,
    pub(crate) face_surface_count_deltas: BTreeMap<i64, i64>,
}

impl Subphase0Delta {
    pub(crate) fn sort_dedup_all(&mut self) {
        sort_dedup(&mut self.dirty_faces);
        sort_dedup(&mut self.dirty_loops);
        sort_dedup(&mut self.dirty_coedges);
        sort_dedup(&mut self.dirty_edges);
        sort_dedup(&mut self.dirty_vertices);
        sort_dedup(&mut self.dirty_points);
        sort_dedup(&mut self.dirty_surfaces);
        sort_dedup(&mut self.dirty_pcurves);
        sort_dedup(&mut self.dirty_curves);
        sort_dedup(&mut self.dirty_shells);
        sort_dedup(&mut self.dirty_regions);
        sort_dedup(&mut self.dirty_bodies);
        sort_dedup(&mut self.dirty_saved_edges);
        sort_dedup(&mut self.dirty_attribs);
    }
}

impl RecordGraph for LiveSlotGraph {
    fn record(&self, index: i64) -> Option<&Record> {
        LiveSlotGraph::record(self, index)
    }

    fn kind(&self, index: i64) -> Option<RecordKind> {
        LiveSlotGraph::kind(self, index)
    }

    fn has_reach(&self, index: i64, flag: u32) -> bool {
        LiveSlotGraph::has_reach(self, index, flag)
    }
}

impl LiveSlotGraph {
    #[inline]
    pub(crate) fn record(&self, slot: i64) -> Option<&Record> {
        self.records.get(slot).map(SlotRecord::as_record)
    }

    /// Coedges whose extension is read against the curve of `edge`.
    pub(super) fn curve_dependent_coedges(&self, edge: i64) -> impl Iterator<Item = i64> + '_ {
        self.edge_coedges_rev
            .get(edge)
            .into_iter()
            .flat_map(SmallRevSet::iter)
            .filter(move |&slot| {
                self.kind(slot) == Some(RecordKind::TCoedge)
                    && self.record(slot).is_some_and(TolerantUse::reads_edge_curve)
            })
    }

    #[inline]
    pub(crate) fn kind(&self, slot: i64) -> Option<RecordKind> {
        self.kinds.get(slot).copied()
    }

    #[inline]
    pub(crate) fn flag(&self, slot: i64) -> u8 {
        self.flags.get(slot).copied().unwrap_or(0)
    }

    #[inline]
    pub(crate) fn has_reach(&self, slot: i64, bit: u32) -> bool {
        (self.reach_bits.get(slot).copied().unwrap_or(0) & bit) != 0
    }

    #[inline]
    pub(crate) fn ref_at_slot(&self, slot: i64, field: usize) -> Option<i64> {
        match field {
            3 | 5 | 6 | 7 | 8 => self.slot_refs.get(slot)?.get(field),
            _ => self.record(slot)?.ref_at(field),
        }
    }

    /// Apply slot changes and execute Subphase 0 sequentially in `O(Δ)`.
    pub(crate) fn apply_subphase0(
        &mut self,
        changes: &[AsmSlotChange],
        saved_entity_limit: Option<i64>,
        workers: usize,
    ) -> Subphase0Delta {
        let mut delta = Subphase0Builder::default();
        if changes.is_empty() {
            return delta.finalize();
        }

        let was_empty = self.records.is_empty();
        // Fast path for initial Head seeding: strictly ascending `Upsert`s on an empty graph
        // skip `BTreeMap` coalescing, pre-change dependent scans, and `unlink_slot`.
        let fast_sorted_upserts = was_empty && {
            let mut prev: Option<i64> = None;
            let mut ok = true;
            for change in changes {
                match change {
                    AsmSlotChange::Upsert { slot, .. } => {
                        if prev.is_some_and(|p| *slot <= p) {
                            ok = false;
                            break;
                        }
                        prev = Some(*slot);
                    }
                    AsmSlotChange::Remove { .. } | AsmSlotChange::Unresolved { .. } => {
                        ok = false;
                        break;
                    }
                }
            }
            ok
        };

        // Collect affected entities BEFORE unlinking old reverse edges.
        let mut affected = PreChangeAffected::default();
        let mut face_chain_before =
            FastMap::<i64, (Option<i64>, Option<i64>, Option<i64>, bool)>::default();

        if fast_sorted_upserts {
            delta.changed_slots.reserve(changes.len());
            for change in changes {
                delta.changed_slots.push(change.slot());
            }
            if changes.len() >= PARALLEL_SEED_SLOTS
                && workers >= 2
                && cadmpeg_core::parallelism::available_helpers() >= 1
            {
                let seed_workers = capped_workers(workers);
                self.link_sorted_upserts_parallel(changes, seed_workers);
            } else {
                for change in changes {
                    if let AsmSlotChange::Upsert { slot, record } = change {
                        self.link_slot(*slot, record.clone());
                    }
                }
            }
            for change in changes {
                self.collect_pre_change_dependents(change.slot(), &mut delta, &mut affected);
            }
        } else {
            // Coalesce changes by slot (stable sort + last-wins dedup).
            let mut coalesced: Vec<(i64, Option<SlotRecord>)> = Vec::with_capacity(changes.len());
            for change in changes {
                match change {
                    AsmSlotChange::Upsert { slot, record } => {
                        coalesced.push((*slot, Some(record.clone())));
                    }
                    AsmSlotChange::Remove { slot } | AsmSlotChange::Unresolved { slot } => {
                        coalesced.push((*slot, None));
                    }
                }
            }
            coalesced.sort_by_key(|(slot, _)| *slot);
            coalesced.dedup_by(|later, earlier| {
                if later.0 == earlier.0 {
                    earlier.1 = later.1.take();
                    true
                } else {
                    false
                }
            });
            delta.changed_slots = coalesced.iter().map(|(slot, _)| *slot).collect();

            if !was_empty {
                // Snapshot pre-change face-chain linkage `(ref3, owner_ref5, resolved_shell, kept)`
                // for any changed Face slot so we ONLY re-walk a shell's face chain when
                // chain links or kept status actually change!
                for &(slot, _) in &coalesced {
                    if self.kind(slot) == Some(RecordKind::Face) {
                        let ref3 = self.ref_at_slot(slot, 3);
                        let owner = self.ref_at_slot(slot, 5);
                        let shell = owner
                            .map(|o| self.subshell_ancestor_shells.get(o).copied().unwrap_or(o));
                        let kept = self.face_walks.get(slot).is_some_and(|w| w.kept);
                        face_chain_before.insert(slot, (ref3, owner, shell, kept));
                    }
                    self.collect_pre_change_dependents(slot, &mut delta, &mut affected);
                }
            }

            // Unlink old records and collect batched leaf-level mutations for
            // `records`, `slot_refs`, `kinds`, and `flags` (each touched
            // SuperChunk & LeafChunk undergoes at most one `Arc::make_mut`).
            let mut rec_edits: Vec<(i64, Option<SlotRecord>)> = Vec::with_capacity(coalesced.len());
            let mut ref_edits: Vec<(i64, Option<SlotRefs>)> = Vec::with_capacity(coalesced.len());
            let mut kind_edits: Vec<(i64, Option<RecordKind>)> =
                Vec::with_capacity(coalesced.len());
            let mut flag_edits: Vec<(i64, Option<u8>)> = Vec::with_capacity(coalesced.len());

            for &(slot, ref new_rec_opt) in &coalesced {
                if !was_empty {
                    if let Some(old_slot_rec) = self.records.get(slot).cloned() {
                        let old_rec = old_slot_rec.as_record();
                        let old_kind = self.kinds.get(slot).copied().unwrap_or(RecordKind::Other);
                        let old_flags = self.flags.get(slot).copied().unwrap_or(0);
                        self.sync_slot_indices(slot, old_rec, old_kind, old_flags, false);
                        if old_kind == RecordKind::Subshell {
                            if let Some(old_anc) = self.subshell_ancestor_shells.remove(slot) {
                                if old_rec.ref_at(7).is_some() {
                                    self.dec_shell_wire_root_count(old_anc);
                                }
                            }
                        }
                    }
                }
                if let Some(new_rec) = new_rec_opt {
                    let rec = new_rec.as_record();
                    let kind = RecordKind::from_head(rec.head());
                    let flags = record_flags(rec);
                    let refs = SlotRefs::from_record(rec);
                    self.sync_slot_indices(slot, rec, kind, flags, true);
                    rec_edits.push((slot, Some(new_rec.clone())));
                    ref_edits.push((slot, refs));
                    kind_edits.push((slot, Some(kind)));
                    flag_edits.push((slot, Some(flags)));
                } else if !was_empty {
                    rec_edits.push((slot, None));
                    ref_edits.push((slot, None));
                    kind_edits.push((slot, None));
                    flag_edits.push((slot, None));
                }
            }
            self.records.apply_sorted_mutations(rec_edits);
            self.slot_refs.apply_sorted_mutations(ref_edits);
            self.kinds.apply_sorted_mutations(kind_edits);
            self.flags.apply_sorted_mutations(flag_edits);

            // Collect affected entities AFTER linking new reverse edges.
            for &(slot, _) in &coalesced {
                self.collect_pre_change_dependents(slot, &mut delta, &mut affected);
            }
        }

        let PreChangeAffected {
            faces: affected_faces,
            subshell_roots: affected_subshell_roots,
            shells: mut affected_shells,
            regions: mut affected_regions,
            bodies: mut affected_bodies,
            mut wire_dirty,
        } = affected;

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
        let mut accum = FaceWalkAccum::default();
        let mut surface_count_before = FastMap::<i64, u32>::default();
        let affected_faces = into_sorted_vec(affected_faces);
        let mut ready_walks = self.walk_faces_in_parallel(&affected_faces, workers);

        for &face_slot in &affected_faces {
            let ready_walk = ready_walks.as_mut().and_then(Iterator::next).flatten();
            delta.dirty_faces.insert(face_slot);
            let old_walk = self.face_walks.get(face_slot).cloned();
            let prior_chain = face_chain_before.get(&face_slot).copied().or_else(|| {
                let old_walk = old_walk.as_deref()?;
                let ref3 = self.ref_at_slot(face_slot, 3);
                let owner = old_walk.owner_slot;
                let shell =
                    owner.map(|o| self.subshell_ancestor_shells.get(o).copied().unwrap_or(o));
                Some((ref3, owner, shell, old_walk.kept))
            });
            if self.kind(face_slot) == Some(RecordKind::Face) {
                let new_walk =
                    Arc::new(ready_walk.unwrap_or_else(|| self.walk_face_structure(face_slot)));
                let new_ref3 = self.ref_at_slot(face_slot, 3);
                let new_owner = new_walk.owner_slot;
                let new_shell =
                    new_owner.map(|o| self.subshell_ancestor_shells.get(o).copied().unwrap_or(o));
                let new_chain = (new_ref3, new_owner, new_shell, new_walk.kept);
                if prior_chain != Some(new_chain) {
                    if let Some((_, _, Some(old_sh), _)) = prior_chain {
                        affected_shells.insert(old_sh);
                    }
                    if let Some(sh) = new_shell {
                        affected_shells.insert(sh);
                    }
                }
                if old_walk.as_deref() == Some(new_walk.as_ref()) {
                    if new_walk.kept {
                        for &lp in new_walk.loops.iter() {
                            if self.face_loop_counts.get(lp).copied().unwrap_or(0) > 1 {
                                accum.shared_loops.push(lp);
                            }
                            delta.dirty_loops.insert(lp);
                        }
                        for &ce in new_walk.coedges.iter() {
                            if self.face_coedge_counts.get(ce).copied().unwrap_or(0) > 1 {
                                accum.shared_coedges.push(ce);
                            }
                            delta.dirty_coedges.insert(ce);
                        }
                        for &e in new_walk.edges.iter() {
                            accum.touched_edges_for_saved.insert(e);
                            delta.dirty_edges.insert(e);
                        }
                        for &(pc, _) in new_walk.pcurve_uses.iter() {
                            delta.dirty_pcurves.insert(pc);
                        }
                        for &v in new_walk.vertices.iter() {
                            delta.dirty_vertices.insert(v);
                        }
                        for &p in new_walk.points.iter() {
                            delta.dirty_points.insert(p);
                        }
                    }
                } else {
                    if let Some(old_walk) = old_walk {
                        if let Some(missing) = old_walk.missing_surface_kind {
                            delta.face_walk_missing_surface_removed.push(missing);
                        }
                        delta.sub_dangling_pcurves(old_walk.dangling_pcurve_count);
                        if let Some(surf) = old_walk.surface_slot {
                            surface_count_before.entry(surf).or_insert_with(|| {
                                self.face_surface_counts.get(surf).copied().unwrap_or(0)
                            });
                        }
                        self.sync_face_walk(face_slot, &old_walk, false, &mut delta, &mut accum);
                    }
                    if let Some(missing) = new_walk.missing_surface_kind {
                        delta.face_walk_missing_surface_added.push(missing);
                    }
                    delta.add_dangling_pcurves(new_walk.dangling_pcurve_count);
                    if let Some(surf) = new_walk.surface_slot {
                        surface_count_before.entry(surf).or_insert_with(|| {
                            self.face_surface_counts.get(surf).copied().unwrap_or(0)
                        });
                    }
                    self.sync_face_walk(face_slot, &new_walk, true, &mut delta, &mut accum);
                    self.face_walks.insert(face_slot, new_walk);
                }
            } else {
                if let Some(old_walk) = old_walk {
                    if let Some(missing) = old_walk.missing_surface_kind {
                        delta.face_walk_missing_surface_removed.push(missing);
                    }
                    delta.sub_dangling_pcurves(old_walk.dangling_pcurve_count);
                    if let Some(surf) = old_walk.surface_slot {
                        surface_count_before.entry(surf).or_insert_with(|| {
                            self.face_surface_counts.get(surf).copied().unwrap_or(0)
                        });
                    }
                    self.sync_face_walk(face_slot, &old_walk, false, &mut delta, &mut accum);
                }
                if let Some((_, _, Some(old_sh), _)) = prior_chain {
                    affected_shells.insert(old_sh);
                }
                self.face_walks.remove(face_slot);
                self.set_reach_bit(face_slot, R_FACE, false);
            }
        }

        let FaceWalkAccum {
            mut touched_edges_for_saved,
            mut touched_pcurves,
            mut touched_edges_for_uses,
            shared_loops,
            shared_coedges,
        } = accum;

        // Propagate dirtiness locally for any shared loop or coedge instead of
        // expanding to a whole-table decode.
        for lp in shared_loops {
            delta.dirty_loops.insert(lp);
            if let Some(owner_face) = self.ref_at_slot(lp, 5) {
                delta.dirty_faces.insert(owner_face);
            }
            if let Some(faces) = self.walked_loop_faces_rev.get(lp) {
                for f in faces.iter() {
                    delta.dirty_faces.insert(f);
                }
            }
            if let Some(coedges) = self.loop_coedges_rev.get(lp) {
                for ce in coedges.iter() {
                    delta.dirty_coedges.insert(ce);
                }
            }
        }
        for ce in shared_coedges {
            delta.dirty_coedges.insert(ce);
            if let Some(faces) = self.walked_coedge_faces_rev.get(ce) {
                for f in faces.iter() {
                    delta.dirty_faces.insert(f);
                }
            }
            if let Some(lp) = self.ref_at_slot(ce, 8) {
                delta.dirty_loops.insert(lp);
                if let Some(owner_face) = self.ref_at_slot(lp, 5) {
                    delta.dirty_faces.insert(owner_face);
                }
                if let Some(faces) = self.walked_loop_faces_rev.get(lp) {
                    for f in faces.iter() {
                        delta.dirty_faces.insert(f);
                    }
                }
            }
            if let Some(e) = self.ref_at_slot(ce, 6) {
                delta.dirty_edges.insert(e);
                touched_edges_for_uses.insert(e);
                touched_edges_for_saved.insert(e);
                if let Some(cv) = self.ref_at_slot(e, 8) {
                    delta.dirty_curves.insert(cv);
                }
                if let Some(faces) = self.edge_walk_faces_rev.get(e) {
                    for f in faces.iter() {
                        delta.dirty_faces.insert(f);
                    }
                }
            }
            if let Some(pc) = self.record(ce).and_then(coedge_pcurve_ref) {
                touched_pcurves.insert(pc);
                delta.dirty_pcurves.insert(pc);
            }
            if let Some(referrers) = self.coedge_partner_rev.get(ce) {
                for r in referrers.iter() {
                    delta.dirty_coedges.insert(r);
                }
            }
        }

        // Only mark a surface dirty via face re-walk when its active face count
        // transitioned between `0` and `> 0` (newly reached or newly unreachable).
        // Also record exact per-surface face count deltas for incremental `Stats`.
        for (surf, before) in surface_count_before {
            let after = self.face_surface_counts.get(surf).copied().unwrap_or(0);
            if before != after {
                if let Some(diff) = i64::from(after).checked_sub(i64::from(before)) {
                    delta.face_surface_count_deltas.insert(surf, diff);
                }
            }
            if (before == 0) != (after == 0) {
                delta.dirty_surfaces.insert(surf);
            }
        }

        // Also mark edges directly changed in `delta.changed_slots` for saved-edge check and endpoint reach.
        for &slot in &delta.changed_slots {
            if self.kind(slot).is_some_and(RecordKind::is_edge)
                || self.saved_free_edges.contains(slot)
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
            let was_saved = self.saved_free_edges.contains(edge_slot);
            let is_live_edge = self.kind(edge_slot).is_some_and(RecordKind::is_edge);
            let in_limit = saved_entity_limit.is_some_and(|limit| (1..limit).contains(&edge_slot));
            let face_count = self.face_edge_counts.get(edge_slot).copied().unwrap_or(0);
            let now_saved = is_live_edge && in_limit && face_count == 0;
            if was_saved && !now_saved {
                self.saved_free_edges.remove(edge_slot);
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

        // 5. Recompute wire shells ONLY if a wire, wire-bearing shell/subshell,
        //    or watched wire slot changed.
        if wire_dirty
            || affected_shells.iter().any(|&s| {
                self.shells_with_wire_roots.contains(s) || self.shell_wires.contains_key(s)
            })
        {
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
                self.shell_faces.remove(shell_slot);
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
                self.region_shells.remove(region_slot);
            }
        }
        for &body_slot in &affected_bodies {
            delta.dirty_bodies.insert(body_slot);
            if self.kind(body_slot) == Some(RecordKind::Body) {
                let regions = self.walk_body_region_chain(body_slot);
                self.body_regions.insert(body_slot, Arc::from(regions));
            } else {
                self.body_regions.remove(body_slot);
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
            if let Some(referrers) = self.coedge_partner_rev.get(coedge_slot) {
                for referrer in referrers.iter() {
                    delta.dirty_coedges.insert(referrer);
                }
            }
        }

        delta.finalize()
    }

    fn collect_pre_change_dependents(
        &self,
        slot: i64,
        delta: &mut Subphase0Builder,
        affected: &mut PreChangeAffected,
    ) {
        if self.wire_watch_slots.contains_key(slot) {
            affected.wire_dirty = true;
        }
        let kind = self.kind(slot);
        match kind {
            Some(RecordKind::Face) => {
                affected.faces.insert(slot);
            }
            Some(RecordKind::Loop) => {
                delta.dirty_loops.insert(slot);
                if let Some(face) = self.ref_at_slot(slot, 5) {
                    affected.faces.insert(face);
                }
                // Any face whose forward walk previously traversed this loop (`O(deg)`).
                if let Some(faces) = self.walked_loop_faces_rev.get(slot) {
                    for f in faces.iter() {
                        affected.faces.insert(f);
                    }
                }
            }
            Some(RecordKind::Coedge | RecordKind::TCoedge) => {
                delta.dirty_coedges.insert(slot);
                if let Some(faces) = self.walked_coedge_faces_rev.get(slot) {
                    for f in faces.iter() {
                        affected.faces.insert(f);
                    }
                }
                if let Some(lp) = self.ref_at_slot(slot, 8) {
                    delta.dirty_loops.insert(lp);
                    if let Some(face) = self.ref_at_slot(lp, 5) {
                        affected.faces.insert(face);
                    }
                    if let Some(faces) = self.walked_loop_faces_rev.get(lp) {
                        for f in faces.iter() {
                            affected.faces.insert(f);
                        }
                    }
                    if self.kind(lp) == Some(RecordKind::Wire) {
                        affected.wire_dirty = true;
                    }
                }
                if let Some(e) = self.ref_at_slot(slot, 6) {
                    delta.dirty_edges.insert(e);
                    if let Some(cv) = self.ref_at_slot(e, 8) {
                        delta.dirty_curves.insert(cv);
                    }
                    if let Some(faces) = self.edge_walk_faces_rev.get(e) {
                        for f in faces.iter() {
                            affected.faces.insert(f);
                        }
                    }
                }
                if let Some(rec) = self.record(slot) {
                    if let Some(pc) = coedge_pcurve_ref(rec) {
                        delta.dirty_pcurves.insert(pc);
                    }
                }
                if let Some(referrers) = self.coedge_partner_rev.get(slot) {
                    for r in referrers.iter() {
                        delta.dirty_coedges.insert(r);
                    }
                }
            }
            Some(RecordKind::Edge | RecordKind::TEdge) => {
                delta.dirty_edges.insert(slot);
                if let Some(cv) = self.ref_at_slot(slot, 8) {
                    delta.dirty_curves.insert(cv);
                }
                if let Some(faces) = self.edge_walk_faces_rev.get(slot) {
                    for f in faces.iter() {
                        affected.faces.insert(f);
                    }
                }
                if let Some(coedges) = self.edge_coedges_rev.get(slot) {
                    for ce in coedges.iter() {
                        delta.dirty_coedges.insert(ce);
                        if let Some(rec) = self.record(ce) {
                            if let Some(pc) = coedge_pcurve_ref(rec) {
                                delta.dirty_pcurves.insert(pc);
                            }
                        }
                        if let Some(lp) = self.ref_at_slot(ce, 8) {
                            if let Some(face) = self.ref_at_slot(lp, 5) {
                                affected.faces.insert(face);
                            }
                        }
                    }
                }
                if self.wire_edge_counts.contains_key(slot) {
                    affected.wire_dirty = true;
                }
            }
            Some(RecordKind::Vertex | RecordKind::TVertex) => {
                delta.dirty_vertices.insert(slot);
                if let Some(edges) = self.vertex_edges_rev.get(slot) {
                    for e in edges.iter() {
                        delta.dirty_edges.insert(e);
                        if let Some(cv) = self.ref_at_slot(e, 8) {
                            delta.dirty_curves.insert(cv);
                        }
                        if let Some(faces) = self.edge_walk_faces_rev.get(e) {
                            for f in faces.iter() {
                                affected.faces.insert(f);
                            }
                        }
                        if let Some(coedges) = self.edge_coedges_rev.get(e) {
                            for ce in coedges.iter() {
                                delta.dirty_coedges.insert(ce);
                                if let Some(lp) = self.ref_at_slot(ce, 8) {
                                    if let Some(face) = self.ref_at_slot(lp, 5) {
                                        affected.faces.insert(face);
                                    }
                                }
                            }
                        }
                    }
                }
                if self.free_vertex_counts.contains_key(slot) {
                    affected.wire_dirty = true;
                }
            }
            Some(RecordKind::Point) => {
                delta.dirty_points.insert(slot);
                if let Some(verts) = self.point_vertices_rev.get(slot) {
                    for v in verts.iter() {
                        delta.dirty_vertices.insert(v);
                        if let Some(edges) = self.vertex_edges_rev.get(v) {
                            for e in edges.iter() {
                                delta.dirty_edges.insert(e);
                                if let Some(cv) = self.ref_at_slot(e, 8) {
                                    delta.dirty_curves.insert(cv);
                                }
                                if let Some(coedges) = self.edge_coedges_rev.get(e) {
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
                if let Some(faces) = self.surface_faces.get(slot) {
                    for f in faces.iter() {
                        affected.faces.insert(f);
                        // Also mark pcurves & curves used by this face dirty (SupportChart / SSI!).
                        if let Some(walk) = self.face_walks.get(f) {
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
                if let Some(edges) = self.curve_edges_rev.get(slot) {
                    for e in edges.iter() {
                        delta.dirty_edges.insert(e);
                        for ce in self.curve_dependent_coedges(e) {
                            delta.dirty_coedges.insert(ce);
                        }
                    }
                }
                if let Some(pcurves) = self.intcurve_pcurves_rev.get(slot) {
                    for pc in pcurves.iter() {
                        delta.dirty_pcurves.insert(pc);
                    }
                }
            }
            Some(RecordKind::Pcurve) => {
                delta.dirty_pcurves.insert(slot);
                if let Some(coedges) = self.pcurve_coedges_rev.get(slot) {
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
                affected.shells.insert(slot);
                affected.subshell_roots.insert(slot);
                if self.ref_at_slot(slot, 6).is_some()
                    || self.shells_with_wire_roots.contains(slot)
                    || self.shell_wires.contains_key(slot)
                {
                    affected.wire_dirty = true;
                }
                if let Some(reg) = self.ref_at_slot(slot, 7) {
                    affected.regions.insert(reg);
                }
                if let Some(faces) = self.subshell_faces_rev.get(slot) {
                    for f in faces.iter() {
                        delta.dirty_faces.insert(f);
                    }
                }
            }
            Some(RecordKind::Subshell) => {
                affected.subshell_roots.insert(slot);
                let has_wire_root = self.ref_at_slot(slot, 7).is_some();
                if let Some(&old_shell) = self.subshell_ancestor_shells.get(slot) {
                    affected.shells.insert(old_shell);
                    if has_wire_root
                        || self.shells_with_wire_roots.contains(old_shell)
                        || self.shell_wires.contains_key(old_shell)
                    {
                        affected.wire_dirty = true;
                    }
                } else if has_wire_root {
                    affected.wire_dirty = true;
                }
            }
            Some(RecordKind::Wire) => {
                affected.wire_dirty = true;
                if let Some(owner) = self.ref_at_slot(slot, 5) {
                    let shell = self
                        .subshell_ancestor_shells
                        .get(owner)
                        .copied()
                        .unwrap_or(owner);
                    affected.shells.insert(shell);
                }
            }
            Some(RecordKind::RegionOrLump) => {
                affected.regions.insert(slot);
                if let Some(body) = self.ref_at_slot(slot, 5) {
                    affected.bodies.insert(body);
                }
                if let Some(shells) = self.region_shells_rev.get(slot) {
                    for s in shells.iter() {
                        affected.shells.insert(s);
                    }
                }
            }
            Some(RecordKind::Body) => {
                affected.bodies.insert(slot);
                if let Some(regions) = self.body_regions_rev.get(slot) {
                    for r in regions.iter() {
                        affected.regions.insert(r);
                    }
                }
            }
            Some(RecordKind::Transform) => {
                if let Some(bodies) = self.transform_bodies_rev.get(slot) {
                    for b in bodies.iter() {
                        affected.bodies.insert(b);
                    }
                }
            }
            _ => {}
        }

        // Any slot referenced by faces (e.g., a newly inserted/removed surface!)
        if let Some(faces) = self.surface_faces.get(slot) {
            for f in faces.iter() {
                affected.faces.insert(f);
            }
        }
        // Any slot referenced by bodies as a transform (even if kind changed!).
        if let Some(bodies) = self.transform_bodies_rev.get(slot) {
            for b in bodies.iter() {
                affected.bodies.insert(b);
            }
        }
        // Any slot referenced as a face's shell/subshell owner.
        if let Some(faces) = self.shell_ref_faces_rev.get(slot) {
            for f in faces.iter() {
                delta.dirty_faces.insert(f);
            }
        }
        // Any attribute change (or entity pointing to an attribute): propagate
        // backward along `attr_next_rev`, `attr_owner_rev`, and `attr_first_rev`
        // to mark owning `Body`, `Face`, `Edge`, and dependent attributes dirty!
        if (self.flag(slot) & FLAG_ENDS_WITH_ATTRIB) != 0
            || self.attr_first_rev.contains_key(slot)
            || self.attr_next_rev.contains_key(slot)
            || self.attr_owner_rev.contains_key(slot)
        {
            self.collect_attr_dependents(slot, delta, &mut affected.bodies);
        }
    }

    fn collect_attr_dependents(
        &self,
        start_attr: i64,
        delta: &mut Subphase0Builder,
        affected_bodies: &mut FastSet<i64>,
    ) {
        let mut stack = vec![start_attr];
        let mut seen = FastSet::default();
        while let Some(cur) = stack.pop() {
            if !seen.insert(cur) {
                continue;
            }
            delta.dirty_attribs.insert(cur);
            if let Some(prev_attrs) = self.attr_next_rev.get(cur) {
                for prev in prev_attrs.iter() {
                    stack.push(prev);
                }
            }
            if let Some(child_attrs) = self.attr_owner_rev.get(cur) {
                for child in child_attrs.iter() {
                    stack.push(child);
                }
            }
            if let Some(hosts) = self.attr_first_rev.get(cur) {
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

    #[inline]
    fn sync_rev(map: &mut SlotPagedMap<SmallRevSet<i64>>, target: i64, referrer: i64, link: bool) {
        if link {
            map.insert_rev(target, referrer);
        } else {
            map.remove_rev(target, &referrer);
        }
    }

    #[inline]
    fn sync_set(set: &mut SlotPagedSet, slot: i64, link: bool) {
        if link {
            set.insert(slot);
        } else {
            set.remove(slot);
        }
    }

    fn sync_slot_indices(
        &mut self,
        slot: i64,
        rec: &Record,
        kind: RecordKind,
        flags: u8,
        link: bool,
    ) {
        if (flags & FLAG_ENDS_WITH_ATTRIB) != 0 {
            Self::sync_set(&mut self.live_attribs, slot, link);
            if let Some(next) = attribute_next(rec) {
                Self::sync_rev(&mut self.attr_next_rev, next, slot, link);
            }
            if let Some(owner) = attribute_owner(rec) {
                Self::sync_rev(&mut self.attr_owner_rev, owner, slot, link);
            }
        }

        if let Some(first_attr) = rec.ref_at(0) {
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
                Self::sync_rev(&mut self.attr_first_rev, first_attr, slot, link);
            }
        }

        match kind {
            RecordKind::Face => {
                Self::sync_set(&mut self.live_faces, slot, link);
                if let Some(surf) = rec.ref_at(7) {
                    Self::sync_rev(&mut self.surface_faces, surf, slot, link);
                }
                if let Some(owner) = rec.ref_at(5) {
                    Self::sync_rev(&mut self.subshell_faces_rev, owner, slot, link);
                    Self::sync_rev(&mut self.shell_ref_faces_rev, owner, slot, link);
                }
            }
            RecordKind::Loop => {
                if let Some(face) = rec.ref_at(5) {
                    Self::sync_rev(&mut self.face_loops_rev, face, slot, link);
                }
            }
            RecordKind::Coedge | RecordKind::TCoedge => {
                if let Some(lp) = rec.ref_at(8) {
                    Self::sync_rev(&mut self.loop_coedges_rev, lp, slot, link);
                }
                if let Some(edge) = rec.ref_at(6) {
                    Self::sync_rev(&mut self.edge_coedges_rev, edge, slot, link);
                }
                if let Some(partner) = rec.ref_at(5) {
                    Self::sync_rev(&mut self.coedge_partner_rev, partner, slot, link);
                }
                if let Some(pc) = coedge_pcurve_ref(rec) {
                    Self::sync_rev(&mut self.pcurve_coedges_rev, pc, slot, link);
                }
            }
            RecordKind::Edge | RecordKind::TEdge => {
                Self::sync_set(&mut self.live_edges, slot, link);
                if let Some(cv) = rec.ref_at(8) {
                    Self::sync_rev(&mut self.curve_edges_rev, cv, slot, link);
                }
                for field in [3, 5] {
                    if let Some(v) = rec.ref_at(field) {
                        Self::sync_rev(&mut self.vertex_edges_rev, v, slot, link);
                    }
                }
            }
            RecordKind::Vertex | RecordKind::TVertex => {
                if let Some(pt) = vertex_point_ref(rec) {
                    Self::sync_rev(&mut self.point_vertices_rev, pt, slot, link);
                }
            }
            RecordKind::Pcurve => {
                if let Some(ic) = rec.ref_at(4) {
                    Self::sync_rev(&mut self.intcurve_pcurves_rev, ic, slot, link);
                }
            }
            RecordKind::Shell => {
                Self::sync_set(&mut self.live_shells, slot, link);
                if rec.ref_at(6).is_some() {
                    if link {
                        self.inc_shell_wire_root_count(slot);
                    } else {
                        self.dec_shell_wire_root_count(slot);
                    }
                }
                if let Some(reg) = rec.ref_at(7) {
                    Self::sync_rev(&mut self.region_shells_rev, reg, slot, link);
                }
            }
            RecordKind::Subshell => {
                Self::sync_set(&mut self.live_subshells, slot, link);
                if let Some(parent) = rec.ref_at(3) {
                    Self::sync_rev(&mut self.subshell_children_rev, parent, slot, link);
                }
            }
            RecordKind::Wire => {
                if let Some(owner) = rec.ref_at(5) {
                    Self::sync_rev(&mut self.wire_owner_rev, owner, slot, link);
                }
            }
            RecordKind::RegionOrLump => {
                Self::sync_set(&mut self.live_regions, slot, link);
                if let Some(body) = rec.ref_at(5) {
                    Self::sync_rev(&mut self.body_regions_rev, body, slot, link);
                }
            }
            RecordKind::Body => {
                Self::sync_set(&mut self.live_bodies, slot, link);
                if let Some(tr) = rec.ref_at(5) {
                    Self::sync_rev(&mut self.transform_bodies_rev, tr, slot, link);
                }
            }
            _ => {}
        }
    }

    fn link_sorted_upserts_parallel(&mut self, changes: &[AsmSlotChange], workers: usize) {
        #[derive(Default)]
        struct SeedChunk {
            records: Vec<(i64, SlotRecord)>,
            slot_refs: Vec<(i64, SlotRefs)>,
            kinds: Vec<(i64, RecordKind)>,
            flags: Vec<(i64, u8)>,
            live_faces: Vec<i64>,
            live_shells: Vec<i64>,
            live_subshells: Vec<i64>,
            live_regions: Vec<i64>,
            live_bodies: Vec<i64>,
            live_edges: Vec<i64>,
            live_attribs: Vec<i64>,
            shell_wire_roots: Vec<i64>,
            rev: [Vec<(i64, i64)>; 19],
        }

        const REV_SURFACE_FACES: usize = 0;
        const REV_FACE_LOOPS: usize = 1;
        const REV_LOOP_COEDGES: usize = 2;
        const REV_EDGE_COEDGES: usize = 3;
        const REV_COEDGE_PARTNER: usize = 4;
        const REV_PCURVE_COEDGES: usize = 5;
        const REV_INTCURVE_PCURVES: usize = 6;
        const REV_CURVE_EDGES: usize = 7;
        const REV_VERTEX_EDGES: usize = 8;
        const REV_POINT_VERTICES: usize = 9;
        const REV_TRANSFORM_BODIES: usize = 10;
        const REV_SUBSHELL_CHILDREN: usize = 11;
        const REV_SUBSHELL_FACES: usize = 12;
        const REV_REGION_SHELLS: usize = 13;
        const REV_BODY_REGIONS: usize = 14;
        const REV_ATTR_NEXT: usize = 15;
        const REV_ATTR_OWNER: usize = 16;
        const REV_ATTR_FIRST: usize = 17;
        const REV_WIRE_OWNER: usize = 18;
        const REV_SHELL_REF_FACES: usize = 12;

        fn build_rev_map(mut pairs: Vec<(i64, i64)>) -> SlotPagedMap<SmallRevSet<i64>> {
            if pairs.is_empty() {
                return SlotPagedMap::new();
            }
            pairs.sort_unstable();
            pairs.dedup();
            let mut entries = Vec::new();
            for group in pairs.chunk_by(|a, b| a.0 == b.0) {
                let Some(&(target, _)) = group.first() else {
                    continue;
                };
                let refs: Vec<i64> = group.iter().map(|&(_, r)| r).collect();
                entries.push((target, SmallRevSet::from_sorted_dedup(&refs)));
            }
            SlotPagedMap::from_sorted_iter(entries)
        }

        let chunk_size = changes
            .len()
            .checked_sub(1)
            .and_then(|last| last.checked_div(workers))
            .and_then(|quot| quot.checked_add(1))
            .map_or_else(|| changes.len().max(1_024), |size| size.max(1_024));
        let chunks: Vec<&[AsmSlotChange]> = changes.chunks(chunk_size).collect();
        let extracted: Vec<SeedChunk> = Schedule::at_once(workers).map(chunks.len(), |at| {
            let slice = chunks[at];
            let mut out = SeedChunk {
                records: Vec::with_capacity(slice.len()),
                kinds: Vec::with_capacity(slice.len()),
                flags: Vec::with_capacity(slice.len()),
                ..SeedChunk::default()
            };
            for change in slice {
                let AsmSlotChange::Upsert { slot, record } = change else {
                    continue;
                };
                let slot = *slot;
                let rec = record.as_record();
                let kind = RecordKind::from_head(rec.head());
                let flags = record_flags(rec);
                if (flags & FLAG_ENDS_WITH_ATTRIB) != 0 {
                    out.live_attribs.push(slot);
                    if let Some(next) = attribute_next(rec) {
                        out.rev[REV_ATTR_NEXT].push((next, slot));
                    }
                    if let Some(owner) = attribute_owner(rec) {
                        out.rev[REV_ATTR_OWNER].push((owner, slot));
                    }
                }
                if let Some(first_attr) = rec.ref_at(0) {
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
                        out.rev[REV_ATTR_FIRST].push((first_attr, slot));
                    }
                }
                match kind {
                    RecordKind::Face => {
                        out.live_faces.push(slot);
                        if let Some(surf) = rec.ref_at(7) {
                            out.rev[REV_SURFACE_FACES].push((surf, slot));
                        }
                        if let Some(owner) = rec.ref_at(5) {
                            out.rev[REV_SUBSHELL_FACES].push((owner, slot));
                        }
                    }
                    RecordKind::Loop => {
                        if let Some(face) = rec.ref_at(5) {
                            out.rev[REV_FACE_LOOPS].push((face, slot));
                        }
                    }
                    RecordKind::Coedge | RecordKind::TCoedge => {
                        if let Some(lp) = rec.ref_at(8) {
                            out.rev[REV_LOOP_COEDGES].push((lp, slot));
                        }
                        if let Some(edge) = rec.ref_at(6) {
                            out.rev[REV_EDGE_COEDGES].push((edge, slot));
                        }
                        if let Some(partner) = rec.ref_at(5) {
                            out.rev[REV_COEDGE_PARTNER].push((partner, slot));
                        }
                        if let Some(pc) = coedge_pcurve_ref(rec) {
                            out.rev[REV_PCURVE_COEDGES].push((pc, slot));
                        }
                    }
                    RecordKind::Edge | RecordKind::TEdge => {
                        out.live_edges.push(slot);
                        if let Some(cv) = rec.ref_at(8) {
                            out.rev[REV_CURVE_EDGES].push((cv, slot));
                        }
                        for field in [3, 5] {
                            if let Some(v) = rec.ref_at(field) {
                                out.rev[REV_VERTEX_EDGES].push((v, slot));
                            }
                        }
                    }
                    RecordKind::Vertex | RecordKind::TVertex => {
                        if let Some(pt) = vertex_point_ref(rec) {
                            out.rev[REV_POINT_VERTICES].push((pt, slot));
                        }
                    }
                    RecordKind::Pcurve => {
                        if let Some(ic) = rec.ref_at(4) {
                            out.rev[REV_INTCURVE_PCURVES].push((ic, slot));
                        }
                    }
                    RecordKind::Shell => {
                        out.live_shells.push(slot);
                        if rec.ref_at(6).is_some() {
                            out.shell_wire_roots.push(slot);
                        }
                        if let Some(reg) = rec.ref_at(7) {
                            out.rev[REV_REGION_SHELLS].push((reg, slot));
                        }
                    }
                    RecordKind::Subshell => {
                        out.live_subshells.push(slot);
                        if let Some(parent) = rec.ref_at(3) {
                            out.rev[REV_SUBSHELL_CHILDREN].push((parent, slot));
                        }
                    }
                    RecordKind::Wire => {
                        if let Some(owner) = rec.ref_at(5) {
                            out.rev[REV_WIRE_OWNER].push((owner, slot));
                        }
                    }
                    RecordKind::RegionOrLump => {
                        out.live_regions.push(slot);
                        if let Some(body) = rec.ref_at(5) {
                            out.rev[REV_BODY_REGIONS].push((body, slot));
                        }
                    }
                    RecordKind::Body => {
                        out.live_bodies.push(slot);
                        if let Some(tr) = rec.ref_at(5) {
                            out.rev[REV_TRANSFORM_BODIES].push((tr, slot));
                        }
                    }
                    _ => {}
                }
                out.records.push((slot, record.clone()));
                if let Some(sr) = SlotRefs::from_record(rec) {
                    out.slot_refs.push((slot, sr));
                }
                out.kinds.push((slot, kind));
                out.flags.push((slot, flags));
            }
            out
        });

        let mut merged_rev: [Vec<(i64, i64)>; 19] = std::array::from_fn(|_| Vec::new());
        let mut records_all = Vec::with_capacity(changes.len());
        let mut slot_refs_all = Vec::with_capacity(changes.len());
        let mut kinds_all = Vec::with_capacity(changes.len());
        let mut flags_all = Vec::with_capacity(changes.len());
        let mut live_faces = Vec::new();
        let mut live_shells = Vec::new();
        let mut live_subshells = Vec::new();
        let mut live_regions = Vec::new();
        let mut live_bodies = Vec::new();
        let mut live_edges = Vec::new();
        let mut live_attribs = Vec::new();
        let mut shell_wire_roots = Vec::new();
        for mut part in extracted {
            records_all.append(&mut part.records);
            slot_refs_all.append(&mut part.slot_refs);
            kinds_all.append(&mut part.kinds);
            flags_all.append(&mut part.flags);
            live_faces.append(&mut part.live_faces);
            live_shells.append(&mut part.live_shells);
            live_subshells.append(&mut part.live_subshells);
            live_regions.append(&mut part.live_regions);
            live_bodies.append(&mut part.live_bodies);
            live_edges.append(&mut part.live_edges);
            live_attribs.append(&mut part.live_attribs);
            shell_wire_roots.append(&mut part.shell_wire_roots);
            for (dst, src) in merged_rev.iter_mut().zip(part.rev.iter_mut()) {
                dst.append(src);
            }
        }

        self.records = SlotPagedMap::from_sorted_iter(records_all);
        self.slot_refs = SlotPagedMap::from_sorted_iter(slot_refs_all);
        self.kinds = SlotPagedMap::from_sorted_iter(kinds_all);
        self.flags = SlotPagedMap::from_sorted_iter(flags_all);
        self.live_faces = SlotPagedSet::from_sorted_iter(live_faces);
        self.live_shells = SlotPagedSet::from_sorted_iter(live_shells);
        self.live_subshells = SlotPagedSet::from_sorted_iter(live_subshells);
        self.live_regions = SlotPagedSet::from_sorted_iter(live_regions);
        self.live_bodies = SlotPagedSet::from_sorted_iter(live_bodies);
        self.live_edges = SlotPagedSet::from_sorted_iter(live_edges);
        self.live_attribs = SlotPagedSet::from_sorted_iter(live_attribs);
        self.shell_wire_root_counts =
            SlotPagedMap::from_sorted_iter(shell_wire_roots.iter().map(|&s| (s, 1_u32)));
        self.shells_with_wire_roots = SlotPagedSet::from_sorted_iter(shell_wire_roots);

        let rev_slots: Vec<std::sync::Mutex<Vec<(i64, i64)>>> =
            merged_rev.into_iter().map(std::sync::Mutex::new).collect();
        let mut built_maps: Vec<SlotPagedMap<SmallRevSet<i64>>> =
            Schedule::at_once(workers).map(rev_slots.len(), |idx| {
                let pairs = std::mem::take(
                    &mut *rev_slots[idx]
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner),
                );
                build_rev_map(pairs)
            });
        let mut take_map = |idx: usize| std::mem::take(&mut built_maps[idx]);
        self.surface_faces = take_map(REV_SURFACE_FACES);
        self.face_loops_rev = take_map(REV_FACE_LOOPS);
        self.loop_coedges_rev = take_map(REV_LOOP_COEDGES);
        self.edge_coedges_rev = take_map(REV_EDGE_COEDGES);
        self.coedge_partner_rev = take_map(REV_COEDGE_PARTNER);
        self.pcurve_coedges_rev = take_map(REV_PCURVE_COEDGES);
        self.intcurve_pcurves_rev = take_map(REV_INTCURVE_PCURVES);
        self.curve_edges_rev = take_map(REV_CURVE_EDGES);
        self.vertex_edges_rev = take_map(REV_VERTEX_EDGES);
        self.point_vertices_rev = take_map(REV_POINT_VERTICES);
        self.transform_bodies_rev = take_map(REV_TRANSFORM_BODIES);
        self.subshell_children_rev = take_map(REV_SUBSHELL_CHILDREN);
        let subshell_faces = take_map(REV_SHELL_REF_FACES);
        self.shell_ref_faces_rev = subshell_faces.clone();
        self.subshell_faces_rev = subshell_faces;
        self.region_shells_rev = take_map(REV_REGION_SHELLS);
        self.body_regions_rev = take_map(REV_BODY_REGIONS);
        self.attr_next_rev = take_map(REV_ATTR_NEXT);
        self.attr_owner_rev = take_map(REV_ATTR_OWNER);
        self.attr_first_rev = take_map(REV_ATTR_FIRST);
        self.wire_owner_rev = take_map(REV_WIRE_OWNER);
    }

    fn link_slot(&mut self, slot: i64, slot_rec: SlotRecord) {
        let rec = slot_rec.as_record();
        let kind = RecordKind::from_head(rec.head());
        let flags = record_flags(rec);
        let refs = SlotRefs::from_record(rec);
        self.sync_slot_indices(slot, rec, kind, flags, true);
        if let Some(sr) = refs {
            self.slot_refs.insert(slot, sr);
        } else {
            self.slot_refs.remove(slot);
        }
        self.records.insert(slot, slot_rec);
        self.kinds.insert(slot, kind);
        self.flags.insert(slot, flags);
    }

    fn recompute_subshell_ancestors(
        &mut self,
        roots: &FastSet<i64>,
        affected_shells: &mut FastSet<i64>,
        delta: &mut Subphase0Builder,
        wire_dirty: &mut bool,
    ) {
        // BFS downwards from every changed shell/subshell through `subshell_children_rev`.
        let mut affected_subshells = Vec::<i64>::new();
        let mut stack: Vec<i64> = roots.iter().copied().collect();
        let mut visited = FastSet::default();
        while let Some(cur) = stack.pop() {
            if !visited.insert(cur) {
                continue;
            }
            if self.kind(cur) == Some(RecordKind::Subshell) {
                affected_subshells.push(cur);
            }
            if let Some(children) = self.subshell_children_rev.get(cur) {
                for ch in children.iter() {
                    stack.push(ch);
                }
            }
        }
        affected_subshells.sort_unstable();
        let mut known = FastMap::default();
        for sub in affected_subshells {
            let old_shell = self.subshell_ancestor_shells.get(sub).copied();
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
                let has_wire_root = self.ref_at_slot(sub, 7).is_some();
                if let Some(os) = old_shell {
                    affected_shells.insert(os);
                    if has_wire_root {
                        self.dec_shell_wire_root_count(os);
                    }
                }
                if let Some(ns) = new_shell {
                    affected_shells.insert(ns);
                    if has_wire_root {
                        self.inc_shell_wire_root_count(ns);
                    }
                }
                if let Some(ns) = new_shell {
                    self.subshell_ancestor_shells.insert(sub, ns);
                } else {
                    self.subshell_ancestor_shells.remove(sub);
                }
                // Any face owned by `sub` needs its `Face.shell` updated in Subphase 3a!
                if let Some(faces) = self.subshell_faces_rev.get(sub) {
                    for f in faces.iter() {
                        delta.dirty_faces.insert(f);
                    }
                }
                if has_wire_root
                    || old_shell.is_some_and(|os| {
                        self.shells_with_wire_roots.contains(os)
                            || self.shell_wires.contains_key(os)
                    })
                    || new_shell.is_some_and(|ns| {
                        self.shells_with_wire_roots.contains(ns)
                            || self.shell_wires.contains_key(ns)
                    })
                {
                    *wire_dirty = true;
                }
            }
        }
    }

    /// The walks of `faces` that are faces, in `faces` order, when they are
    /// many enough to walk on worker threads.
    fn walk_faces_in_parallel(
        &self,
        faces: &[i64],
        workers: usize,
    ) -> Option<std::vec::IntoIter<Option<FaceWalkSummary>>> {
        if faces.len() < PARALLEL_FACE_WALKS
            || workers < 2
            || cadmpeg_core::parallelism::available_helpers() < 1
        {
            return None;
        }
        let walk_workers = capped_workers(workers);
        let walks: Vec<Option<FaceWalkSummary>> = Schedule::at_once(walk_workers)
            .map_chunks(faces, FACE_WALK_CHUNK, |&face_slot| {
                (self.kind(face_slot) == Some(RecordKind::Face))
                    .then(|| self.walk_face_structure(face_slot))
            })
            .collect();
        Some(walks.into_iter())
    }

    fn walk_face_structure(&self, face_slot: i64) -> FaceWalkSummary {
        let Some(face) = self.record(face_slot) else {
            return FaceWalkSummary::default();
        };
        let owner_slot = face.ref_at(5);
        if owner_slot.is_none() {
            return FaceWalkSummary {
                kept: false,
                missing_surface_kind: None,
                surface_slot: face.ref_at(7),
                owner_slot: None,
                ..FaceWalkSummary::default()
            };
        }
        let Some(surf_ref) = face.ref_at(7) else {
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
        let mut walk_ordinal = 0_usize;

        let Ok(()) = crate::brep::topology::walk_face_coedges::<std::convert::Infallible>(
            face_slot,
            face,
            |idx| self.record(idx),
            |idx| self.kind(idx),
            |entry| match entry {
                crate::brep::topology::FaceLink::Loop(li, _) => {
                    if !seen_loops.insert(li) {
                        return Ok(false);
                    }
                    loops.push(li);
                    Ok(true)
                }
                crate::brep::topology::FaceLink::MismatchedCoedge(_) => Ok(false),
                crate::brep::topology::FaceLink::Coedge(ci, ce_rec) => {
                    if !seen_coedges.insert(ci) {
                        return Ok(false);
                    }
                    coedges.push(ci);
                    let edge_ref = ce_rec.ref_at(6);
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
                        } else if let Some(next) = dangling_pcurve_count.checked_add(1) {
                            dangling_pcurve_count = next;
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
                    if let Some(next) = walk_ordinal.checked_add(1) {
                        walk_ordinal = next;
                    }
                    Ok(true)
                }
            },
        );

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
        for slot in [3_usize, 5] {
            let Some(vi) = edge.ref_at(slot) else {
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

    #[inline]
    fn dec_count(map: &mut SlotPagedMap<u32>, key: i64) -> u32 {
        dec_slot_u32(map, key)
    }

    #[inline]
    fn inc_count(map: &mut SlotPagedMap<u32>, key: i64) -> u32 {
        inc_slot_u32(map, key)
    }

    fn inc_shell_wire_root_count(&mut self, shell_slot: i64) {
        Self::inc_count(&mut self.shell_wire_root_counts, shell_slot);
        self.shells_with_wire_roots.insert(shell_slot);
    }

    fn dec_shell_wire_root_count(&mut self, shell_slot: i64) {
        if Self::dec_count(&mut self.shell_wire_root_counts, shell_slot) == 0 {
            self.shells_with_wire_roots.remove(shell_slot);
        }
    }

    #[inline]
    fn adjust_count(map: &mut SlotPagedMap<u32>, key: i64, link: bool) -> u32 {
        if link {
            Self::inc_count(map, key)
        } else {
            Self::dec_count(map, key)
        }
    }

    fn sync_face_walk(
        &mut self,
        face_slot: i64,
        walk: &FaceWalkSummary,
        link: bool,
        delta: &mut Subphase0Builder,
        accum: &mut FaceWalkAccum,
    ) {
        if !walk.kept {
            return;
        }
        if let Some(surf) = walk.surface_slot {
            Self::adjust_count(&mut self.face_surface_counts, surf, link);
        }
        let shared_threshold = u32::from(link);
        for &lp in walk.loops.iter() {
            Self::sync_rev(&mut self.walked_loop_faces_rev, lp, face_slot, link);
            let count = Self::adjust_count(&mut self.face_loop_counts, lp, link);
            if count > shared_threshold {
                accum.shared_loops.push(lp);
            }
            if link || count == 0 {
                self.set_reach_bit(lp, R_LOOP, link);
            }
            delta.dirty_loops.insert(lp);
        }
        for &ce in walk.coedges.iter() {
            Self::sync_rev(&mut self.walked_coedge_faces_rev, ce, face_slot, link);
            let count = Self::adjust_count(&mut self.face_coedge_counts, ce, link);
            if count > shared_threshold {
                accum.shared_coedges.push(ce);
            }
            if link || count == 0 {
                self.set_reach_bit(ce, R_COEDGE, link);
            }
            delta.dirty_coedges.insert(ce);
        }
        for &e in walk.edges.iter() {
            Self::sync_rev(&mut self.edge_walk_faces_rev, e, face_slot, link);
            Self::adjust_count(&mut self.face_edge_counts, e, link);
            accum.touched_edges_for_saved.insert(e);
            accum.touched_edges_for_uses.insert(e);
            delta.dirty_edges.insert(e);
        }
        for &(pc, _) in walk.pcurve_uses.iter() {
            Self::sync_rev(&mut self.pcurve_walk_faces_rev, pc, face_slot, link);
            accum.touched_pcurves.insert(pc);
        }
        for &v in walk.vertices.iter() {
            delta.dirty_vertices.insert(v);
        }
        for &p in walk.points.iter() {
            delta.dirty_points.insert(p);
        }
    }

    fn set_reach_bit(&mut self, slot: i64, bit: u32, present: bool) {
        let cur = self.reach_bits.get(slot).copied().unwrap_or(0);
        let next = if present { cur | bit } else { cur & !bit };
        if next == cur {
            return;
        }
        if next == 0 {
            self.reach_bits.remove(slot);
        } else if let Some(entry) = self.reach_bits.get_mut_dense(slot) {
            *entry = next;
        } else {
            self.reach_bits.insert(slot, next);
        }
    }

    fn rebuild_pcurve_use_sites(&mut self, pc_slot: i64) {
        let mut sites = Vec::new();
        if let Some(faces) = self.pcurve_walk_faces_rev.get(pc_slot) {
            for face in faces.iter() {
                if let Some(walk) = self.face_walks.get(face) {
                    for &(pc, site) in walk.pcurve_uses.iter() {
                        if pc == pc_slot {
                            sites.push(site);
                        }
                    }
                }
            }
        }
        sites.sort_unstable();
        let present = !sites.is_empty();
        if present {
            self.pcurve_use_sites.insert(pc_slot, Arc::from(sites));
        } else {
            self.pcurve_use_sites.remove(pc_slot);
        }
        self.set_reach_bit(pc_slot, R_PCURVE_ENCOUNTERED, present);
    }

    fn rebuild_edge_face_uses(&mut self, edge_slot: i64) {
        let mut uses = Vec::new();
        if let Some(faces) = self.edge_walk_faces_rev.get(edge_slot) {
            for face in faces.iter() {
                if let Some(walk) = self.face_walks.get(face) {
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
            self.edge_face_uses.remove(edge_slot);
        } else {
            self.edge_face_uses.insert(edge_slot, Arc::from(uses));
        }
    }

    fn update_edge_reach_and_ends(&mut self, edge_slot: i64, delta: &mut Subphase0Builder) {
        let is_live_edge = self.kind(edge_slot).is_some_and(RecordKind::is_edge);
        let reached = is_live_edge
            && (self.face_edge_counts.get(edge_slot).copied().unwrap_or(0) > 0
                || self.saved_free_edges.contains(edge_slot)
                || self.wire_edge_counts.get(edge_slot).copied().unwrap_or(0) > 0);
        let was_reached = self.has_reach(edge_slot, R_EDGE);
        self.set_reach_bit(edge_slot, R_EDGE, reached);
        if reached || was_reached {
            if let Some(edge) = self.record(edge_slot) {
                for field in [3_usize, 5] {
                    if let Some(v) = edge.ref_at(field) {
                        delta.dirty_vertices.insert(v);
                        if let Some(vrec) = self.record(v) {
                            if let Some(p) = vertex_point_ref(vrec) {
                                delta.dirty_points.insert(p);
                            }
                        }
                    }
                }
                if let Some(cv) = edge.ref_at(8) {
                    delta.dirty_curves.insert(cv);
                }
            }
        }
    }

    fn recompute_wire_shells(
        &mut self,
        affected_shells: &mut FastSet<i64>,
        delta: &mut Subphase0Builder,
    ) {
        // Walk ONLY shells that carry wire roots or previously had wire members,
        // in ascending `shell_slot` order (matching global `walked_coedges` at
        // `topology.rs:735`). Never iterates `live_shells`!
        let mut candidate_shells = Vec::<i64>::new();
        for (shell_slot, _) in &self.shell_wires {
            candidate_shells.push(shell_slot);
        }
        for shell_slot in self.shells_with_wire_roots.iter() {
            candidate_shells.push(shell_slot);
        }
        if candidate_shells.is_empty() {
            return;
        }
        sort_dedup(&mut candidate_shells);

        let mut walked_coedges = FastSet::default();
        for shell_slot in candidate_shells {
            let old_summary = self.shell_wires.get(shell_slot).cloned();
            let new_summary = if self.kind(shell_slot) == Some(RecordKind::Shell) {
                self.walk_single_shell_wires(shell_slot, &mut walked_coedges)
            } else {
                ShellWireSummary::default()
            };
            let unchanged = match &old_summary {
                Some(old) => **old == new_summary,
                None => {
                    new_summary.wire_edges.is_empty()
                        && new_summary.free_vertices.is_empty()
                        && new_summary.watch_slots.is_empty()
                }
            };
            if unchanged {
                continue;
            }
            affected_shells.insert(shell_slot);

            // Subtract old shell summary incrementally.
            if let Some(old) = &old_summary {
                for (ord, &e) in old.wire_edges.iter().enumerate() {
                    Self::dec_count(&mut self.wire_edge_counts, e);
                    self.wire_edge_shells_rev.remove_rev(e, &(shell_slot, ord));
                }
                for &v in old.free_vertices.iter() {
                    Self::dec_count(&mut self.free_vertex_counts, v);
                }
                for &w in old.watch_slots.iter() {
                    Self::dec_count(&mut self.wire_watch_slots, w);
                }
            }

            // Add new shell summary incrementally.
            for (ord, &e) in new_summary.wire_edges.iter().enumerate() {
                Self::inc_count(&mut self.wire_edge_counts, e);
                self.wire_edge_shells_rev.insert_rev(e, (shell_slot, ord));
            }
            for &v in new_summary.free_vertices.iter() {
                Self::inc_count(&mut self.free_vertex_counts, v);
            }
            for &w in new_summary.watch_slots.iter() {
                Self::inc_count(&mut self.wire_watch_slots, w);
            }

            // Mark ONLY wire edges / free vertices whose membership or order changed!
            let old_edges: &[i64] = old_summary.as_deref().map_or(&[], |s| &s.wire_edges);
            let old_verts: &[i64] = old_summary.as_deref().map_or(&[], |s| &s.free_vertices);
            if old_edges != &*new_summary.wire_edges {
                for &e in old_edges.iter().chain(new_summary.wire_edges.iter()) {
                    let old_pos = old_edges.iter().position(|&x| x == e);
                    let new_pos = new_summary.wire_edges.iter().position(|&x| x == e);
                    if old_pos != new_pos {
                        delta.dirty_edges.insert(e);
                    }
                }
            }
            if old_verts != &*new_summary.free_vertices {
                for &v in old_verts.iter().chain(new_summary.free_vertices.iter()) {
                    let in_old = old_verts.contains(&v);
                    let in_new = new_summary.free_vertices.contains(&v);
                    if in_old != in_new {
                        delta.dirty_vertices.insert(v);
                        if let Some(vrec) = self.record(v) {
                            if let Some(p) = vertex_point_ref(vrec) {
                                delta.dirty_points.insert(p);
                            }
                        }
                    }
                }
            }

            if new_summary.wire_edges.is_empty()
                && new_summary.free_vertices.is_empty()
                && new_summary.watch_slots.is_empty()
            {
                self.shell_wires.remove(shell_slot);
            } else {
                self.shell_wires.insert(shell_slot, Arc::new(new_summary));
            }
        }
    }

    fn walk_single_shell_wires(
        &self,
        shell_slot: i64,
        walked_coedges: &mut FastSet<i64>,
    ) -> ShellWireSummary {
        let mut wire_edges = Vec::new();
        let mut free_vertices = Vec::new();
        let mut watch_slots = Vec::new();
        let mut watch_set = FastSet::default();
        let mut shell_edges_set = FastSet::default();
        let mut shell_verts_set = FastSet::default();
        let mut wire_guard = FastSet::default();

        for root in self.shell_wire_roots(shell_slot) {
            let mut wire_ref = Some(root);
            while let Some(wire_index) = wire_ref {
                if watch_set.insert(wire_index) {
                    watch_slots.push(wire_index);
                }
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
                        if watch_set.insert(coedge_index) {
                            watch_slots.push(coedge_index);
                        }
                        if !walked_coedges.insert(coedge_index) {
                            break;
                        }
                        if !self.kind(coedge_index).is_some_and(RecordKind::is_coedge) {
                            break;
                        }
                        if let Some(edge_index) = self.ref_at_slot(coedge_index, 6) {
                            if watch_set.insert(edge_index) {
                                watch_slots.push(edge_index);
                            }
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
                    if let Some(v) = self.ref_at_slot(wire_index, 6) {
                        if watch_set.insert(v) {
                            watch_slots.push(v);
                        }
                        self.kind(v).is_some_and(RecordKind::is_vertex).then_some(v)
                    } else {
                        None
                    }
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
            watch_slots: Arc::from(watch_slots),
        }
    }

    /// Give each subshell of a shell to `visit`.
    fn walk_shell_subshells(&self, shell_slot: i64, mut visit: impl FnMut(i64)) {
        walk_subshells(self.ref_at_slot(shell_slot, 4), |index| {
            if self.kind(index) != Some(RecordKind::Subshell)
                || self.subshell_ancestor_shells.get(index) != Some(&shell_slot)
            {
                return None;
            }
            visit(index);
            Some([4, 5].map(|slot| self.ref_at_slot(index, slot)))
        });
    }

    fn shell_wire_roots(&self, shell_slot: i64) -> Vec<i64> {
        let mut out = Vec::from_iter(self.ref_at_slot(shell_slot, 6));
        self.walk_shell_subshells(shell_slot, |index| out.extend(self.ref_at_slot(index, 7)));
        out
    }

    #[inline]
    pub(crate) fn resolves_to_shell(&self, owner: i64, shell_slot: i64) -> bool {
        owner == shell_slot || self.subshell_ancestor_shells.get(owner) == Some(&shell_slot)
    }

    /// The kept faces that a shell and its subshells list, in chain order.
    pub(crate) fn walk_shell_faces(&self, shell_slot: i64) -> Vec<i64> {
        let mut out = Vec::new();
        let mut visited = FastSet::default();
        self.walk_face_chain(
            self.ref_at_slot(shell_slot, 5),
            |f| self.ref_at_slot(f, 5) == Some(shell_slot),
            &mut visited,
            &mut out,
        );
        self.walk_shell_subshells(shell_slot, |index| {
            self.walk_face_chain(
                self.ref_at_slot(index, 6),
                |f| {
                    self.ref_at_slot(f, 5)
                        .is_some_and(|owner| self.resolves_to_shell(owner, shell_slot))
                },
                &mut visited,
                &mut out,
            );
        });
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
            if self.face_walks.get(index).is_some_and(|w| w.kept) {
                out.push(index);
            }
            cur = self.ref_at_slot(index, 3);
        }
    }

    fn walk_owned_chain(
        &self,
        owner_slot: i64,
        head_field: usize,
        expected_kind: RecordKind,
        owner_field: usize,
        required_reach: u32,
    ) -> Vec<i64> {
        let mut out = Vec::new();
        let mut visited = FastSet::default();
        let mut cur = self.ref_at_slot(owner_slot, head_field);
        while let Some(index) = cur {
            if !visited.insert(index) || self.kind(index) != Some(expected_kind) {
                break;
            }
            if self.ref_at_slot(index, owner_field) != Some(owner_slot) {
                break;
            }
            if required_reach == 0 || self.has_reach(index, required_reach) {
                out.push(index);
            }
            cur = self.ref_at_slot(index, 3);
        }
        out
    }

    pub(crate) fn walk_region_shell_chain(&self, region_slot: i64) -> Vec<i64> {
        self.walk_owned_chain(region_slot, 4, RecordKind::Shell, 7, 0)
    }

    pub(crate) fn walk_body_region_chain(&self, body_slot: i64) -> Vec<i64> {
        self.walk_owned_chain(body_slot, 3, RecordKind::RegionOrLump, 5, 0)
    }

    /// Recompute `R_VERTEX` and `R_POINT` reachability strictly for dirty vertices
    /// and points (and update `R_FACE` for dirty faces).
    fn recompute_vertex_point_reach(&mut self, delta: &mut Subphase0Builder) {
        for &face_slot in &delta.dirty_faces {
            let kept = self.face_walks.get(face_slot).is_some_and(|w| w.kept);
            self.set_reach_bit(face_slot, R_FACE, kept);
        }

        // Dirty vertices: reached iff live vertex AND (referenced by at least one
        // `R_EDGE` edge OR listed as a free vertex of some live wire shell).
        let dirty_verts: Vec<i64> = delta.dirty_vertices.iter().copied().collect();
        for v_slot in dirty_verts {
            let reached = self.is_vertex_structurally_reached(v_slot);
            self.set_reach_bit(v_slot, R_VERTEX, reached);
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
                    .get(p_slot)
                    .is_some_and(|verts| verts.iter().any(|v| self.has_reach(v, R_VERTEX)));
            self.set_reach_bit(p_slot, R_POINT, reached);
        }
    }

    fn is_vertex_structurally_reached(&self, v_slot: i64) -> bool {
        if !self.kind(v_slot).is_some_and(RecordKind::is_vertex) {
            return false;
        }
        if self
            .vertex_edges_rev
            .get(v_slot)
            .is_some_and(|edges| edges.iter().any(|e| self.has_reach(e, R_EDGE)))
        {
            return true;
        }
        self.free_vertex_counts.get(v_slot).copied().unwrap_or(0) > 0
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

    #[inline]
    pub(crate) fn face_loop_chain(&self, face_slot: i64) -> Vec<i64> {
        self.walk_owned_chain(face_slot, 4, RecordKind::Loop, 5, R_LOOP)
    }
}
