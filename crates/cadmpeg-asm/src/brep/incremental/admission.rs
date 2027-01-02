// SPDX-License-Identifier: Apache-2.0
//! Layer A: `O(Δ)` whole-table admission (`SlotAdmissionTracker`) and complete
//! unknown/withheld tracking (`PassthroughUnknownTracker`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::sync::Arc;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::unknown::UnknownRecord;

use super::minter::ScopeMinter;
use super::paged::{SlotPagedMap, SlotPagedSet};
use super::types::{AdditiveTraceTotals, AsmSlotChange, OrderKey, OrderPass};
use crate::brep::dense::{RecordKind, FLAG_EMPTY_HEAD, FLAG_HAS_SUBTYPE_OPEN};
use crate::brep::entity::{invalid_edge_tolerance, invalid_vertex_tolerance};
use crate::history::{
    ArchiveLease, ArchiveRecordKey, ByteSubtypeTable, EntityChange, ReferenceReach as ArchiveReach,
    RevisionMeta, SlotId,
};
use crate::nurbs::toks::{ReferenceReach as TokenReach, SubtypeTable};
use crate::sab::{Record, Token};

/// Reason [`SlotAdmissionTracker::validate`] rejects the live active table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SlotAdmissionError {
    /// A bulletin board updated the same slot more than once.
    Ambiguous {
        /// Sorted ambiguous slot indices.
        slots: Vec<i64>,
    },
    /// Active record table has zero live slots.
    EmptyTable,
    /// One or more active slots have unresolved revisions.
    UnresolvedSlots {
        /// Sorted unresolved slot indices.
        slots: Vec<i64>,
    },
    /// One or more live records have `record.index != slot`.
    SlotIndexMismatch {
        /// Sorted mismatched slot indices.
        slots: Vec<i64>,
    },
    /// One or more live records hold a nonnegative reference to an absent slot.
    DanglingReferences {
        /// Total count of dangling nonnegative references across all live records.
        count: usize,
    },
}

#[derive(Clone, Debug)]
struct SlotAdmissionEntry {
    record_index: Option<usize>,
    nonneg_refs: Arc<[i64]>,
    has_subtype_open: bool,
    subtype_depth_peak: u64,
}

impl SlotAdmissionEntry {
    fn of(record: &Record, subtype_table: &SubtypeTable, reach: &mut TokenReach) -> Self {
        let has_subtype_open = (record.tokens.flags() & FLAG_HAS_SUBTYPE_OPEN) != 0;
        let subtype_depth_peak = if has_subtype_open {
            geometry_subtype_refs_in_tokens(&record.tokens)
                .into_iter()
                .map(|idx| u64_from_index(reach.of(subtype_table, idx)))
                .max()
                .unwrap_or(0)
        } else {
            0
        };
        Self {
            record_index: Some(record.index),
            nonneg_refs: collect_record_nonneg_refs(record),
            has_subtype_open,
            subtype_depth_peak,
        }
    }
}

/// Incremental `O(Δ)` Layer A whole-table admission tracker (zero `299k`-pointer
/// dense table slice).
///
/// Tracks:
/// - empty active table check,
/// - unresolved slot revision check,
/// - nonnegative dangling-reference count across ALL live records,
/// - slot/index mismatch check,
/// - live-table `ReferenceReach` subtype-depth admission using `geometry_subtype_refs`
///   for ALL live records with `FLAG_HAS_SUBTYPE_OPEN`,
/// - duplicate bulletin `Ambiguous` tracking.
#[derive(Clone, Debug, Default)]
pub struct SlotAdmissionTracker {
    slots: SlotPagedMap<Arc<SlotAdmissionEntry>>,
    ref_counts: SlotPagedMap<usize>,
    unread_slots: SlotPagedSet,
    index_mismatch_slots: SlotPagedSet,
    ambiguous_slots: SlotPagedSet,
    dangling_refs: usize,
    subtype_trace_totals: AdditiveTraceTotals,
}

impl SlotAdmissionTracker {
    /// Empty admission tracker.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of currently live resolved slots.
    #[must_use]
    pub fn live_slot_count(&self) -> usize {
        self.slots.len()
    }

    /// Whether `slot` is currently a live resolved slot.
    #[must_use]
    pub fn holds(&self, slot: i64) -> bool {
        self.slots.get(slot).is_some()
    }

    /// Whether the active table currently has no live slots (and no unread slots).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty() && self.unread_slots.is_empty()
    }

    /// Number of unresolved slots currently in the active table.
    #[must_use]
    pub fn unread_count(&self) -> usize {
        self.unread_slots.len()
    }

    /// Number of live slots whose `record.index != slot`.
    #[must_use]
    pub fn index_mismatch_count(&self) -> usize {
        self.index_mismatch_slots.len()
    }

    /// Current total dangling nonnegative references across ALL live records.
    #[must_use]
    pub fn dangling_ref_count(&self) -> usize {
        self.dangling_refs
    }

    /// Whether duplicate bulletin updates marked this state ambiguous.
    #[must_use]
    pub fn is_ambiguous(&self) -> bool {
        !self.ambiguous_slots.is_empty()
    }

    /// Sorted ambiguous slot indices recorded from bulletin boards.
    #[must_use]
    pub fn ambiguous_slots(&self) -> Vec<i64> {
        self.ambiguous_slots.iter().collect()
    }

    /// Maximum subtype reference chain depth across ALL live records with
    /// `FLAG_HAS_SUBTYPE_OPEN`.
    #[must_use]
    pub fn max_subtype_depth(&self) -> u64 {
        self.subtype_trace_totals
            .summary()
            .map_or(0, |(_, peak)| peak)
    }

    /// Additive trace totals contributed by live-table subtype-depth admission.
    #[must_use]
    pub const fn subtype_trace_totals(&self) -> &AdditiveTraceTotals {
        &self.subtype_trace_totals
    }

    /// Clear accumulated duplicate-bulletin ambiguity markers.
    pub fn clear_ambiguous(&mut self) {
        self.ambiguous_slots = SlotPagedSet::new();
    }

    /// Mark `slot` as ambiguous (e.g., duplicate bulletin update within one state).
    pub fn mark_ambiguous(&mut self, slot: i64) {
        self.ambiguous_slots.insert(slot);
    }

    /// Inspect bulletin-board changes of one delta state, mapping each raw
    /// revision reference to its resolved slot ID, and mark any slot touched
    /// more than once as ambiguous.
    pub fn record_bulletin_changes(
        &mut self,
        changes: &[EntityChange],
        mut resolve_slot: impl FnMut(i64) -> Option<i64>,
    ) {
        self.record_bulletin_slots(changes.iter().filter_map(|change| match *change {
            EntityChange::Insert { new } => resolve_slot(new),
            EntityChange::Delete { old } => resolve_slot(old),
            EntityChange::Update { old, new } => resolve_slot(new).or_else(|| resolve_slot(old)),
        }));
    }

    /// Mark any resolved slot ID appearing more than once in a delta bulletin
    /// board as ambiguous.
    pub fn record_bulletin_slots(&mut self, slots: impl IntoIterator<Item = i64>) {
        for slot in cadmpeg_core::decode::repeated_keys(slots) {
            self.ambiguous_slots.insert(slot);
        }
    }

    /// Apply an `O(Δ)` batch of materialized [`AsmSlotChange`]s, updating
    /// dangling-ref counts, slot/index mismatch checks, unread slots, and
    /// live-table `ReferenceReach` subtype depth.
    pub fn apply_record_changes(
        &mut self,
        changes: &[AsmSlotChange],
        subtype_table: &SubtypeTable,
    ) {
        let mut reach = TokenReach::new(subtype_table);
        self.apply_record_changes_with_reach(changes, subtype_table, &mut reach);
    }

    pub(crate) fn apply_record_changes_with_reach(
        &mut self,
        changes: &[AsmSlotChange],
        subtype_table: &SubtypeTable,
        reach: &mut TokenReach,
    ) {
        if changes.is_empty() {
            return;
        }
        // Fast path for empty-tracker initial seeding with strictly ascending `Upsert`s.
        if self.slots.is_empty() && self.unread_slots.is_empty() {
            let mut prev: Option<i64> = None;
            let mut all_sorted_upserts = true;
            for change in changes {
                match change {
                    AsmSlotChange::Upsert { slot, .. } => {
                        if prev.is_some_and(|p| *slot <= p) {
                            all_sorted_upserts = false;
                            break;
                        }
                        prev = Some(*slot);
                    }
                    AsmSlotChange::Remove { .. } | AsmSlotChange::Unresolved { .. } => {
                        all_sorted_upserts = false;
                        break;
                    }
                }
            }
            if all_sorted_upserts {
                let mut entries: Vec<(i64, Arc<SlotAdmissionEntry>)> =
                    Vec::with_capacity(changes.len());
                for change in changes {
                    if let AsmSlotChange::Upsert { slot, record } = change {
                        let entry =
                            SlotAdmissionEntry::of(record.as_record(), subtype_table, reach);
                        if usize::try_from(*slot).ok() != entry.record_index {
                            self.index_mismatch_slots.insert(*slot);
                        }
                        if entry.has_subtype_open {
                            self.subtype_trace_totals
                                .add_depth_peak(entry.subtype_depth_peak);
                        }
                        entries.push((*slot, Arc::new(entry)));
                    }
                }
                self.slots = SlotPagedMap::from_sorted_iter(
                    entries.iter().map(|(s, e)| (*s, Arc::clone(e))),
                );
                for (_, entry) in &entries {
                    for &target in entry.nonneg_refs.iter() {
                        self.inc_ref_count(target);
                        if !self.is_slot_present(target) {
                            self.add_dangling_refs(1);
                        }
                    }
                }
                return;
            }
        }
        let coalesced = Self::coalesce_record_changes(changes, subtype_table, reach);
        self.apply_coalesced(&coalesced);
    }

    fn coalesce_record_changes(
        changes: &[AsmSlotChange],
        subtype_table: &SubtypeTable,
        reach: &mut TokenReach,
    ) -> Vec<(i64, Option<Arc<SlotAdmissionEntry>>, bool)> {
        // Coalesce duplicate slots via a flat index sort + last-write-wins dedup
        // (zero BTreeMap node allocations, skipping entry builds for overwritten slots).
        let mut order: Vec<(i64, usize)> = changes
            .iter()
            .enumerate()
            .map(|(idx, ch)| (ch.slot(), idx))
            .collect();
        order.sort_by_key(|&(slot, _)| slot);
        order.dedup_by(|later, earlier| {
            if later.0 == earlier.0 {
                earlier.1 = later.1;
                true
            } else {
                false
            }
        });
        let mut coalesced = Vec::with_capacity(order.len());
        for (_, idx) in order {
            match &changes[idx] {
                AsmSlotChange::Upsert { slot, record } => {
                    let entry = SlotAdmissionEntry::of(record.as_record(), subtype_table, reach);
                    coalesced.push((*slot, Some(Arc::new(entry)), false));
                }
                AsmSlotChange::Remove { slot } => {
                    coalesced.push((*slot, None, false));
                }
                AsmSlotChange::Unresolved { slot } => {
                    coalesced.push((*slot, None, true));
                }
            }
        }
        coalesced
    }

    /// Apply an `O(Δ)` batch of archive-backed changes directly from a
    /// [`RawSabArchive`](crate::history::RawSabArchive) + [`ByteSubtypeTable`]
    /// with ZERO record token materialization!
    pub fn apply_archive_changes(
        &mut self,
        lease: &ArchiveLease<'_>,
        changes: &[(SlotId, Option<ArchiveRecordKey>)],
        unresolved: &[SlotId],
        subtype_table: &ByteSubtypeTable,
        reach: &mut ArchiveReach,
    ) {
        if changes.is_empty() && unresolved.is_empty() {
            return;
        }
        let archive = lease.archive();
        let cap = changes
            .len()
            .checked_add(unresolved.len())
            .unwrap_or(changes.len());
        let mut raw: Vec<(i64, Option<ArchiveRecordKey>, bool)> = Vec::with_capacity(cap);
        for &(slot_id, key_opt) in changes {
            raw.push((slot_id.get(), key_opt, false));
        }
        for &slot_id in unresolved {
            raw.push((slot_id.get(), None, true));
        }
        raw.sort_by_key(|&(slot, _, _)| slot);
        raw.dedup_by(|later, earlier| {
            if later.0 == earlier.0 {
                earlier.1 = later.1;
                earlier.2 = later.2;
                true
            } else {
                false
            }
        });
        let mut coalesced = Vec::with_capacity(raw.len());
        for (slot, key_opt, is_unresolved) in raw {
            if is_unresolved {
                coalesced.push((slot, None, true));
                continue;
            }
            match key_opt {
                Some(key) => {
                    let Some(meta) = archive.meta(key) else {
                        coalesced.push((slot, None, true));
                        continue;
                    };
                    let has_subtype_open = meta.has(RevisionMeta::HAS_SUBTYPE_OPEN);
                    let mut peak = 0_u64;
                    if has_subtype_open {
                        for &raw_idx in archive.geometry_subtype_refs(key) {
                            if let Ok(idx) = usize::try_from(raw_idx) {
                                let d = u64_from_index(reach.of(subtype_table, lease, idx));
                                peak = peak.max(d);
                            }
                        }
                    }
                    let nonneg_refs: Arc<[i64]> = archive
                        .nonneg_refs(key)
                        .iter()
                        .map(|s| s.get())
                        .collect::<Vec<_>>()
                        .into();
                    let record_index = meta.resolved_slot().index();
                    coalesced.push((
                        slot,
                        Some(Arc::new(SlotAdmissionEntry {
                            record_index,
                            nonneg_refs,
                            has_subtype_open,
                            subtype_depth_peak: peak,
                        })),
                        false,
                    ));
                }
                None => {
                    coalesced.push((slot, None, false));
                }
            }
        }
        self.apply_coalesced(&coalesced);
    }

    fn apply_coalesced(&mut self, coalesced: &[(i64, Option<Arc<SlotAdmissionEntry>>, bool)]) {
        // Snapshot whether each changed slot was live before this delta.
        let mut was_live = Vec::<bool>::with_capacity(coalesced.len());
        let mut old_entries =
            Vec::<Option<Arc<SlotAdmissionEntry>>>::with_capacity(coalesced.len());
        for &(slot, _, _) in coalesced {
            let old = self.slots.get(slot).cloned();
            let live_before = old.is_some() || self.unread_slots.contains(slot);
            was_live.push(live_before);
            old_entries.push(old);
        }

        // Step 1: Unlink outgoing nonnegative refs of old records in `coalesced`,
        // and remove their old subtype-depth peaks.
        for (&(slot, _, _), old_opt) in coalesced.iter().zip(&old_entries) {
            let Some(old) = old_opt else {
                continue;
            };
            if old.has_subtype_open {
                self.subtype_trace_totals
                    .remove_depth_peak(old.subtype_depth_peak);
            }
            for &target in old.nonneg_refs.iter() {
                self.dec_ref_count(target);
                let target_live_before = coalesced
                    .binary_search_by_key(&target, |&(s, _, _)| s)
                    .ok()
                    .map_or_else(|| self.is_slot_present(target), |idx| was_live[idx]);
                if !target_live_before {
                    self.sub_dangling_refs(1);
                }
            }
            self.index_mismatch_slots.remove(slot);
        }

        // Step 2: Account for incoming refs (from slots OUTSIDE `coalesced`) whose
        // target slot transitioned between live and absent.
        for (&(slot, ref new_opt, now_unresolved), &live_before) in coalesced.iter().zip(&was_live)
        {
            let live_after = new_opt.is_some() || now_unresolved;
            let refs = self.ref_count(slot);
            if live_before && !live_after {
                self.add_dangling_refs(refs);
            } else if !live_before && live_after {
                self.sub_dangling_refs(refs);
            }
        }

        // Step 3: Commit new slot entries, unread flags, and mismatch flags.
        for &(slot, ref new_opt, now_unresolved) in coalesced {
            if now_unresolved {
                self.unread_slots.insert(slot);
            } else {
                self.unread_slots.remove(slot);
            }
            match new_opt {
                Some(entry) => {
                    if usize::try_from(slot).ok() != entry.record_index {
                        self.index_mismatch_slots.insert(slot);
                    }
                    if entry.has_subtype_open {
                        self.subtype_trace_totals
                            .add_depth_peak(entry.subtype_depth_peak);
                    }
                    self.slots.insert(slot, Arc::clone(entry));
                }
                None => {
                    self.slots.remove(slot);
                }
            }
        }

        // Step 4: Link outgoing nonnegative refs of new records in `coalesced`.
        for (_, new_opt, _) in coalesced {
            let Some(new_entry) = new_opt else {
                continue;
            };
            for &target in new_entry.nonneg_refs.iter() {
                self.inc_ref_count(target);
                if !self.is_slot_present(target) {
                    self.add_dangling_refs(1);
                }
            }
        }
    }

    #[inline]
    fn is_slot_present(&self, slot: i64) -> bool {
        self.slots.contains_key(slot) || self.unread_slots.contains(slot)
    }

    #[inline]
    fn ref_count(&self, slot: i64) -> usize {
        self.ref_counts.get(slot).copied().unwrap_or(0)
    }

    #[inline]
    fn add_dangling_refs(&mut self, count: usize) {
        if let Some(next) = self.dangling_refs.checked_add(count) {
            self.dangling_refs = next;
        }
    }

    #[inline]
    fn sub_dangling_refs(&mut self, count: usize) {
        if let Some(next) = self.dangling_refs.checked_sub(count) {
            self.dangling_refs = next;
        }
    }

    fn inc_ref_count(&mut self, slot: i64) {
        if let Some(entry) = self.ref_counts.get_mut_dense(slot) {
            if let Some(next) = entry.checked_add(1) {
                *entry = next;
            }
            return;
        }
        if let Some(next) = self.ref_count(slot).checked_add(1) {
            self.ref_counts.insert(slot, next);
        }
    }

    fn dec_ref_count(&mut self, slot: i64) {
        let cur = self.ref_count(slot);
        if cur <= 1 {
            self.ref_counts.remove(slot);
        } else if let Some(next) = cur.checked_sub(1) {
            if let Some(entry) = self.ref_counts.get_mut_dense(slot) {
                *entry = next;
            } else {
                self.ref_counts.insert(slot, next);
            }
        }
    }

    /// Validate whole-table admission invariants, returning the maximum live
    /// subtype reference depth on success.
    pub fn validate(&self) -> Result<u64, SlotAdmissionError> {
        if !self.ambiguous_slots.is_empty() {
            return Err(SlotAdmissionError::Ambiguous {
                slots: self.ambiguous_slots.iter().collect(),
            });
        }
        if self.is_empty() {
            return Err(SlotAdmissionError::EmptyTable);
        }
        if !self.unread_slots.is_empty() {
            return Err(SlotAdmissionError::UnresolvedSlots {
                slots: self.unread_slots.iter().collect(),
            });
        }
        if !self.index_mismatch_slots.is_empty() {
            return Err(SlotAdmissionError::SlotIndexMismatch {
                slots: self.index_mismatch_slots.iter().collect(),
            });
        }
        if self.dangling_refs != 0 {
            return Err(SlotAdmissionError::DanglingReferences {
                count: self.dangling_refs,
            });
        }
        Ok(self.max_subtype_depth())
    }

    /// Admit live-table subtype reference depth against `ctx`, returning
    /// `Err(CodecError::ResourceLimit(..))` identically to baseline
    /// `admit_subtype_references_with_flags` if depth exceeds policy limits.
    pub fn admit_subtypes_on(&self, ctx: &DecodeContext<'_>) -> Result<(), CodecError> {
        let max_depth = self.max_subtype_depth();
        if max_depth == 0 {
            return Ok(());
        }
        let cap = usize::try_from(max_depth.min(256)).unwrap_or(256);
        let mut guards = Vec::with_capacity(cap);
        for _ in 0..max_depth {
            guards.push(ctx.enter_nested("follow ASM subtype reference")?);
        }
        Ok(())
    }
}

fn collect_record_nonneg_refs(record: &Record) -> Arc<[i64]> {
    static EMPTY: std::sync::OnceLock<Arc<[i64]>> = std::sync::OnceLock::new();
    if !record.tokens.has_ref() {
        return Arc::clone(EMPTY.get_or_init(|| Arc::from([])));
    }
    let mut inline = [0_i64; 8];
    let mut count = 0_usize;
    let mut overflow: Option<Vec<i64>> = None;
    for token in record.tokens.as_slice() {
        if let Token::Ref(v) = *token {
            if v >= 0 {
                if let Some(vec) = overflow.as_mut() {
                    vec.push(v);
                } else if count < inline.len() {
                    inline[count] = v;
                    if let Some(next) = count.checked_add(1) {
                        count = next;
                    }
                } else {
                    let mut vec = Vec::with_capacity(16);
                    vec.extend_from_slice(&inline);
                    vec.push(v);
                    overflow = Some(vec);
                }
            }
        }
    }
    if let Some(vec) = overflow {
        Arc::from(vec)
    } else if count == 0 {
        Arc::clone(EMPTY.get_or_init(|| Arc::from([])))
    } else {
        Arc::from(&inline[..count])
    }
}

/// Exact `nurbs::toks::subtype_refs` geometry grammar over a materialized token slice:
/// `{ ref <nonneg Long>` or `{ <nonneg Long> }`.
fn geometry_subtype_refs_in_tokens(tokens: &[Token]) -> Vec<usize> {
    let mut refs = Vec::new();
    let mut iter = tokens.iter();
    while let Some(token) = iter.next() {
        if matches!(token, Token::SubtypeOpen) {
            let slice = iter.as_slice();
            match (slice.first(), slice.get(1)) {
                (Some(Token::Ident(name)), Some(Token::Long(index))) if name == "ref" => {
                    if let Ok(idx) = usize::try_from(*index) {
                        refs.push(idx);
                    }
                }
                (Some(Token::Long(index)), Some(Token::SubtypeClose)) => {
                    if let Ok(idx) = usize::try_from(*index) {
                        refs.push(idx);
                    }
                }
                _ => {}
            }
        }
    }
    refs
}

/// Bitflags for the 5 triggers of `emit_passthrough_unknowns_dense`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PassthroughTriggerMask(u8);

impl PassthroughTriggerMask {
    /// Sticky `R_UNDECODED_CARRIER`.
    pub const UNDECODED_CARRIER: u8 = 1 << 0;
    /// `cached_unknown_procedural_surfaces`.
    pub const CACHED_UNKNOWN_PROC_SURFACE: u8 = 1 << 1;
    /// `RecordKind::TVertex` with invalid tolerance.
    pub const INVALID_TVERTEX_TOL: u8 = 1 << 2;
    /// `RecordKind::TEdge` with invalid tolerance.
    pub const INVALID_TEDGE_TOL: u8 = 1 << 3;
    /// `FLAG_EMPTY_HEAD`.
    pub const EMPTY_HEAD: u8 = 1 << 4;

    /// Whether any trigger bit is set.
    #[must_use]
    pub const fn any(self) -> bool {
        self.0 != 0
    }

    /// Raw trigger bitmask.
    #[must_use]
    pub const fn bits(self) -> u8 {
        self.0
    }
}

/// Retained unknown entry tracked by [`PassthroughUnknownTracker`].
#[derive(Clone, Debug)]
pub struct TrackedUnknownEntry {
    order_key: OrderKey,
    record: Arc<UnknownRecord>,
    retained_bytes: u64,
    triggers: PassthroughTriggerMask,
}

impl TrackedUnknownEntry {
    /// Canonical [`OrderKey`] (`Pass::Shells` or `Pass::Unknowns`).
    #[must_use]
    pub const fn order_key(&self) -> OrderKey {
        self.order_key
    }

    /// The retained [`UnknownRecord`].
    #[must_use]
    pub fn record(&self) -> &Arc<UnknownRecord> {
        &self.record
    }

    /// Exact retained byte charge (`bytes_in.len()`).
    #[must_use]
    pub const fn retained_bytes(&self) -> u64 {
        self.retained_bytes
    }

    /// Active passthrough trigger mask (zero for `Pass::Shells` entries).
    #[must_use]
    pub const fn triggers(&self) -> PassthroughTriggerMask {
        self.triggers
    }

    /// Structural retention reason for this tracked unknown entry, if any.
    #[must_use]
    pub const fn retained_kind(&self) -> Option<crate::brep::loss::RetainedKind> {
        use crate::brep::loss::RetainedKind;
        if self.order_key.pass_ordinal() == OrderPass::Shells.ordinal() {
            return Some(RetainedKind::Shell);
        }
        if (self.triggers.0 & PassthroughTriggerMask::INVALID_TVERTEX_TOL) != 0 {
            Some(RetainedKind::Vertex)
        } else if (self.triggers.0 & PassthroughTriggerMask::INVALID_TEDGE_TOL) != 0 {
            Some(RetainedKind::Edge)
        } else if (self.triggers.0 & PassthroughTriggerMask::EMPTY_HEAD) != 0 {
            Some(RetainedKind::Unnamed)
        } else {
            None
        }
    }
}

/// Layer A tracker covering:
/// 1. All 5 triggers of `emit_passthrough_unknowns_dense` (`Pass::Unknowns`)
///    across ALL live slots (even unreached ones),
/// 2. Independent `Pass::Shells` forward-chain unknown tracking (ownerless
///    shells or shells with empty `shell_faces`, `wire_edges`, and
///    `free_vertices`), charging `retained_copy(bytes_in)` independently of
///    `Pass::Unknowns`,
/// 3. Cumulative [`AdditiveTraceTotals`] for all retained copies.
#[derive(Clone, Debug, Default)]
pub struct PassthroughUnknownTracker {
    /// Static per-slot triggers derived directly from live records:
    /// `INVALID_TVERTEX_TOL | INVALID_TEDGE_TOL | EMPTY_HEAD`.
    static_triggers: SlotPagedMap<u8>,
    /// Dynamic reach/carrier triggers:
    /// `UNDECODED_CARRIER | CACHED_UNKNOWN_PROC_SURFACE`.
    dynamic_triggers: SlotPagedMap<u8>,
    /// Retained `Pass::Unknowns` entries keyed by `slot`.
    passthrough_entries: SlotPagedMap<Arc<TrackedUnknownEntry>>,
    /// Retained `Pass::Shells` entries keyed by `shell_slot`.
    shell_entries: SlotPagedMap<Arc<TrackedUnknownEntry>>,
    /// Cumulative retained-byte trace totals across BOTH passes.
    trace_totals: AdditiveTraceTotals,
}

impl PassthroughUnknownTracker {
    /// Empty unknown tracker.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Static trigger bitmask for one live record (`TVertex` invalid tol,
    /// `TEdge` invalid tol, `FLAG_EMPTY_HEAD`).
    pub(in crate::brep) fn compute_static_triggers(
        kind: RecordKind,
        flags: u8,
        record: &Record,
    ) -> u8 {
        let mut mask = 0_u8;
        if kind == RecordKind::TVertex && invalid_vertex_tolerance(record) {
            mask |= PassthroughTriggerMask::INVALID_TVERTEX_TOL;
        }
        if kind == RecordKind::TEdge && invalid_edge_tolerance(record) {
            mask |= PassthroughTriggerMask::INVALID_TEDGE_TOL;
        }
        if (flags & FLAG_EMPTY_HEAD) != 0 {
            mask |= PassthroughTriggerMask::EMPTY_HEAD;
        }
        mask
    }

    /// Update static triggers for `slot` (None if removed from live table).
    pub(crate) fn set_static_triggers(&mut self, slot: i64, mask: u8) {
        if mask == 0 {
            self.static_triggers.remove(slot);
        } else {
            self.static_triggers.insert(slot, mask);
        }
    }

    /// Update dynamic triggers (`UNDECODED_CARRIER | CACHED_UNKNOWN_PROC_SURFACE`) for `slot`.
    pub(crate) fn set_dynamic_triggers(&mut self, slot: i64, mask: u8) {
        if mask == 0 {
            self.dynamic_triggers.remove(slot);
        } else {
            self.dynamic_triggers.insert(slot, mask);
        }
    }

    /// Combined 5-trigger bitmask for `slot`.
    #[must_use]
    pub fn triggers_of(&self, slot: i64) -> PassthroughTriggerMask {
        let s = self.static_triggers.get(slot).copied().unwrap_or(0);
        let d = self.dynamic_triggers.get(slot).copied().unwrap_or(0);
        PassthroughTriggerMask(s | d)
    }

    /// Synchronize the `Pass::Unknowns` retained entry for `slot`.
    /// Returns `(old_order_key, new_entry)` if the entry changed.
    pub(crate) fn sync_passthrough_slot(
        &mut self,
        ctx: &DecodeContext<'_>,
        slot: i64,
        record: Option<&Record>,
        bytes: &[u8],
        minter: &ScopeMinter,
    ) -> Result<(Option<OrderKey>, Option<Arc<TrackedUnknownEntry>>), CodecError> {
        let triggers = self.triggers_of(slot);
        sync_tracked_entry(
            &mut self.passthrough_entries,
            &mut self.trace_totals,
            ctx,
            (OrderPass::Unknowns, slot, triggers),
            record.filter(|_| triggers.any()),
            bytes,
            minter,
        )
    }

    /// Synchronize the independent `Pass::Shells` retained entry for `shell_slot`.
    pub(crate) fn sync_shell_unknown(
        &mut self,
        ctx: &DecodeContext<'_>,
        shell_slot: i64,
        retain_record: Option<&Record>,
        bytes: &[u8],
        minter: &ScopeMinter,
    ) -> Result<(Option<OrderKey>, Option<Arc<TrackedUnknownEntry>>), CodecError> {
        sync_tracked_entry(
            &mut self.shell_entries,
            &mut self.trace_totals,
            ctx,
            (OrderPass::Shells, shell_slot, PassthroughTriggerMask(0)),
            retain_record,
            bytes,
            minter,
        )
    }

    /// Retained `Pass::Unknowns` entry for `slot`, if any.
    #[must_use]
    pub fn passthrough_entry(&self, slot: i64) -> Option<&Arc<TrackedUnknownEntry>> {
        self.passthrough_entries.get(slot)
    }

    /// Retained `Pass::Shells` entry for `shell_slot`, if any.
    #[must_use]
    pub fn shell_entry(&self, shell_slot: i64) -> Option<&Arc<TrackedUnknownEntry>> {
        self.shell_entries.get(shell_slot)
    }

    /// Number of retained `Pass::Unknowns` entries.
    #[must_use]
    pub fn passthrough_count(&self) -> usize {
        self.passthrough_entries.len()
    }

    /// Number of retained `Pass::Shells` entries.
    #[must_use]
    pub fn shell_unknown_count(&self) -> usize {
        self.shell_entries.len()
    }

    /// Cumulative [`AdditiveTraceTotals`] across both `Pass::Shells` and `Pass::Unknowns`.
    #[must_use]
    pub const fn trace_totals(&self) -> &AdditiveTraceTotals {
        &self.trace_totals
    }

    /// Iterate all `Pass::Unknowns` entries in ascending slot order.
    pub fn passthrough_entries(&self) -> impl Iterator<Item = (i64, &Arc<TrackedUnknownEntry>)> {
        self.passthrough_entries.iter()
    }

    /// Structural retention reasons across both `Pass::Shells` and `Pass::Unknowns`.
    #[must_use]
    pub fn retained_kinds(
        &self,
    ) -> std::collections::BTreeMap<cadmpeg_ir::ids::UnknownId, crate::brep::loss::RetainedKind>
    {
        self.shell_entries
            .iter()
            .chain(self.passthrough_entries.iter())
            .filter_map(|(_, entry)| {
                entry
                    .retained_kind()
                    .map(|kind| (entry.record().id().clone(), kind))
            })
            .collect()
    }

    /// Iterate all `Pass::Shells` entries in ascending slot order.
    pub fn shell_entries(&self) -> impl Iterator<Item = (i64, &Arc<TrackedUnknownEntry>)> {
        self.shell_entries.iter()
    }
}

fn sync_tracked_entry(
    entries: &mut SlotPagedMap<Arc<TrackedUnknownEntry>>,
    trace_totals: &mut AdditiveTraceTotals,
    ctx: &DecodeContext<'_>,
    (pass, slot, triggers): (OrderPass, i64, PassthroughTriggerMask),
    retain_record: Option<&Record>,
    bytes: &[u8],
    minter: &ScopeMinter,
) -> Result<(Option<OrderKey>, Option<Arc<TrackedUnknownEntry>>), CodecError> {
    let old = entries.get(slot).cloned();
    let Some(rec) = retain_record else {
        if let Some(prev) = entries.remove(slot) {
            trace_totals.remove_retained_bytes(prev.retained_bytes);
            return Ok((Some(prev.order_key), None));
        }
        return Ok((None, None));
    };
    let span = rec.bytes_in(bytes)?;
    let retained = ctx.retained_copy(span, "retain ASM unknown record")?;
    let retained_bytes = u64_from_index(span.len());
    let id = minter.unknown_record_id(rec)?;
    let unknown = Arc::new(UnknownRecord::retained(
        id,
        u64_from_index(rec.offset),
        retained,
        Vec::new(),
    ));
    let order_key = OrderKey::new(pass, slot, 0);
    let entry = Arc::new(TrackedUnknownEntry {
        order_key,
        record: unknown,
        retained_bytes,
        triggers,
    });
    if let Some(prev) = old {
        trace_totals.remove_retained_bytes(prev.retained_bytes);
    }
    trace_totals.add_retained_bytes(retained_bytes);
    entries.insert(slot, Arc::clone(&entry));
    Ok((Some(order_key), Some(entry)))
}
