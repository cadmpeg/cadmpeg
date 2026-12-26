// SPDX-License-Identifier: Apache-2.0
//! The record table of the state a walk of a history visits, patched from
//! the table of the last decoded state by the slots that the boards of the
//! states walked since then change.

use std::sync::Arc;

use cadmpeg_asm::brep::units::TableDelta;
use cadmpeg_asm::history::{
    ArchiveLease, ArchivedRecord, DeltaStateView, ExecutionAuthority, MemoryLedger, SlotVersions,
};
use cadmpeg_asm::sab::{Record, Token, TokenSlice};

use cadmpeg_f3d_native::history_records::archive::HistoricalRecordArchive;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;

/// Backing archive for [`RecordTable`] and [`super::StateDecoder`].
#[derive(Clone, Copy)]
pub(super) enum StateArchive<'a> {
    Lease {
        lease: ArchiveLease<'a>,
        ledger: &'a MemoryLedger,
        authority: ExecutionAuthority,
    },
    Legacy(&'a HistoricalRecordArchive),
}

impl<'a> StateArchive<'a> {
    /// The record of `revision` where it carries `slot`.
    #[inline]
    pub(super) fn load<T>(
        self,
        slot: i64,
        revision: i64,
        archived: impl FnOnce(ArchivedRecord) -> T,
        borrowed: impl FnOnce(&'a Record) -> T,
    ) -> Option<T> {
        match self {
            Self::Lease {
                lease,
                ledger,
                authority,
            } => {
                let key = lease.archive().key_at_slot(revision, slot)?;
                Some(archived(lease.materialize_as(key, ledger, authority).ok()?))
            }
            Self::Legacy(archive) => archive
                .get(revision)
                .filter(|record| i64::try_from(record.index) == Ok(slot))
                .map(borrowed),
        }
    }

    pub(super) fn record(self, slot: i64, revision: i64) -> Option<TableRecord<'a>> {
        self.load(
            slot,
            revision,
            |record| TableRecord::Archived(Arc::new(record)),
            TableRecord::Borrowed,
        )
    }
}

/// One live record held by [`RecordTable`], either materialized on demand from
/// an [`ArchiveLease`] or borrowed from a legacy [`HistoricalRecordArchive`].
#[derive(Clone)]
pub(super) enum TableRecord<'a> {
    Archived(Arc<ArchivedRecord>),
    Borrowed(&'a Record),
}

impl AsRef<Record> for TableRecord<'_> {
    #[inline]
    fn as_ref(&self) -> &Record {
        match self {
            Self::Archived(rec) => rec.as_record(),
            Self::Borrowed(rec) => rec,
        }
    }
}

impl TableRecord<'_> {
    #[inline]
    fn index(&self) -> usize {
        self.as_ref().index
    }
}

pub(super) trait VersionMap {
    fn is_empty(&self) -> bool;
    fn contains_slot(&self, slot: i64) -> bool;
    fn get_revision(&self, slot: i64) -> Option<i64>;
    fn sorted_slots(&self) -> Vec<i64>;
}

impl VersionMap for FastMap<i64, i64> {
    fn is_empty(&self) -> bool {
        Self::is_empty(self)
    }

    fn contains_slot(&self, slot: i64) -> bool {
        self.contains_key(&slot)
    }

    fn get_revision(&self, slot: i64) -> Option<i64> {
        self.get(&slot).copied()
    }

    fn sorted_slots(&self) -> Vec<i64> {
        let mut slots = self.keys().copied().collect::<Vec<_>>();
        slots.sort_unstable();
        slots
    }
}

impl VersionMap for SlotVersions {
    fn is_empty(&self) -> bool {
        Self::is_empty(self)
    }

    fn contains_slot(&self, slot: i64) -> bool {
        self.contains_key(slot)
    }

    fn get_revision(&self, slot: i64) -> Option<i64> {
        self.get(slot)
    }

    fn sorted_slots(&self) -> Vec<i64> {
        let mut slots = self.keys().collect::<Vec<_>>();
        if self.has_overflow() {
            slots.sort_unstable();
        }
        slots
    }
}

/// Upper bound on dense slot arrays before spilling out-of-range slots into
/// sparse overflow maps.
const DENSE_SLOT_LIMIT: usize = 1 << 19;

const ABSENT_POS: u32 = u32::MAX;

/// The record table of the last state a read decoded, in slot order, and
/// what makes it incomplete.
#[derive(Default)]
#[cfg_attr(test, derive(Clone))]
pub(super) struct RecordTable<'a> {
    records: Vec<TableRecord<'a>>,
    unread: Vec<i64>,
    /// Persistent slot-to-position index for `0 <= slot < DENSE_SLOT_LIMIT`.
    slot_to_pos: Vec<u32>,
    /// Overflow slot-to-position map for out-of-range slots.
    slot_to_pos_overflow: FastMap<i64, u32>,
    /// Persistent reference counts to each slot for `0 <= slot < DENSE_SLOT_LIMIT`.
    ref_counts: Vec<u32>,
    /// Overflow reference counts for out-of-range slots or counts > `u32::MAX`.
    ref_counts_overflow: FastMap<i64, usize>,
    dangling: usize,
    changed: Option<Vec<i64>>,
    unreported: Option<Vec<i64>>,
    delta_buf: Vec<i64>,
    scratch: Vec<TableRecord<'a>>,
    /// Reusable lookup buffer of held positions matching `slots`.
    held_buf: Vec<Option<usize>>,
    /// Reusable liveness flags matching `slots`.
    was_live_buf: Vec<bool>,
    /// Reusable removed-position buffer matching `patch`.
    removed_buf: Vec<usize>,
    /// Reusable placed-record buffer matching `patch`.
    placed_buf: Vec<TableRecord<'a>>,
}

impl<'a> RecordTable<'a> {
    #[inline]
    fn dense_slot(slot: i64) -> Option<usize> {
        usize::try_from(slot)
            .ok()
            .filter(|&idx| idx < DENSE_SLOT_LIMIT)
    }

    #[inline]
    fn pos_of(&self, slot: i64) -> Option<usize> {
        let raw = match Self::dense_slot(slot) {
            Some(idx) => self.slot_to_pos.get(idx).copied().unwrap_or(ABSENT_POS),
            None => self
                .slot_to_pos_overflow
                .get(&slot)
                .copied()
                .unwrap_or(ABSENT_POS),
        };
        (raw != ABSENT_POS).then(|| cadmpeg_core::decode::index_from_u32(raw))
    }

    #[inline]
    fn set_pos(&mut self, slot: i64, pos: Option<usize>) {
        let raw = match pos {
            Some(p) => u32::try_from(p).unwrap_or(ABSENT_POS),
            None => ABSENT_POS,
        };
        if let Some(idx) = Self::dense_slot(slot) {
            if raw == ABSENT_POS {
                if let Some(entry) = self.slot_to_pos.get_mut(idx) {
                    *entry = ABSENT_POS;
                }
            } else {
                if idx >= self.slot_to_pos.len() {
                    self.slot_to_pos.resize(idx + 1, ABSENT_POS);
                }
                self.slot_to_pos[idx] = raw;
            }
        } else if raw == ABSENT_POS {
            self.slot_to_pos_overflow.remove(&slot);
        } else {
            self.slot_to_pos_overflow.insert(slot, raw);
        }
    }

    #[inline]
    fn ref_count(&self, slot: i64) -> usize {
        if let Some(idx) = Self::dense_slot(slot) {
            if let Some(&overflow) = self.ref_counts_overflow.get(&slot) {
                return overflow;
            }
            self.ref_counts
                .get(idx)
                .map_or(0, |&c| usize::try_from(c).unwrap_or(0))
        } else {
            self.ref_counts_overflow.get(&slot).copied().unwrap_or(0)
        }
    }

    #[inline]
    fn inc_ref(&mut self, slot: i64) {
        if let Some(idx) = Self::dense_slot(slot) {
            if let Some(overflow) = self.ref_counts_overflow.get_mut(&slot) {
                *overflow += 1;
                return;
            }
            if idx >= self.ref_counts.len() {
                self.ref_counts.resize(idx + 1, 0);
            }
            let entry = &mut self.ref_counts[idx];
            if let Some(next) = entry.checked_add(1) {
                *entry = next;
            } else {
                self.ref_counts_overflow
                    .insert(slot, usize::try_from(*entry).unwrap_or(0) + 1);
            }
        } else {
            *self.ref_counts_overflow.entry(slot).or_default() += 1;
        }
    }

    #[inline]
    fn dec_ref(&mut self, slot: i64) {
        if let Some(idx) = Self::dense_slot(slot) {
            if let Some(overflow) = self.ref_counts_overflow.get_mut(&slot) {
                *overflow -= 1;
                if let Ok(count) = u32::try_from(*overflow) {
                    self.ref_counts_overflow.remove(&slot);
                    self.ref_counts[idx] = count;
                }
                return;
            }
            self.ref_counts[idx] -= 1;
        } else {
            let entry = self.ref_counts_overflow.entry(slot).or_default();
            *entry -= 1;
            if *entry == 0 {
                self.ref_counts_overflow.remove(&slot);
            }
        }
    }

    /// Takes the changes of `state`, the state the walk undid last.
    pub(super) fn undo(&mut self, state: &DeltaStateView<'_>) {
        let Some(changed) = &mut self.changed else {
            return;
        };
        changed.extend(
            state
                .changes
                .iter()
                .filter_map(|change| change.new_ref().or_else(|| change.old_ref())),
        );
    }

    /// Marks `slots` as dirty when an incremental walk tracks slot changes
    /// outside `RecordTable` (used only by test/shadow oracle checks).
    pub(super) fn mark_changed(&mut self, slots: &[i64]) {
        if let Some(changed) = &mut self.changed {
            changed.extend_from_slice(slots);
        }
    }

    #[cfg(test)]
    pub(super) fn records<V: VersionMap>(
        &mut self,
        versions: &V,
        archive: &'a HistoricalRecordArchive,
    ) -> Option<&[TableRecord<'a>]> {
        self.records_and_changes_from(versions, StateArchive::Legacy(archive))
            .map(|(records, _)| records)
    }

    pub(super) fn records_and_changes_from<V: VersionMap>(
        &mut self,
        versions: &V,
        archive: StateArchive<'a>,
    ) -> Option<(&[TableRecord<'a>], TableDelta<'_>)> {
        match self.changed.replace(Vec::new()) {
            None => {
                let slots = versions.sorted_slots();
                if let Some(&max_slot) = slots.last() {
                    if let Some(idx) = Self::dense_slot(max_slot) {
                        if idx + 1 > self.slot_to_pos.len() {
                            self.slot_to_pos.resize(idx + 1, ABSENT_POS);
                        }
                        if idx + 1 > self.ref_counts.len() {
                            self.ref_counts.resize(idx + 1, 0);
                        }
                    }
                }
                self.patch(&slots, versions, archive);
            }
            Some(mut slots) => {
                slots.sort_unstable();
                slots.dedup();
                if let Some(unreported) = &mut self.unreported {
                    unreported.extend_from_slice(&slots);
                }
                self.patch(&slots, versions, archive);
            }
        }
        if versions.is_empty() || !self.unread.is_empty() || self.dangling != 0 {
            return None;
        }
        let delta = match &mut self.unreported {
            None => {
                self.unreported = Some(Vec::new());
                TableDelta::Full
            }
            Some(unreported) => {
                self.delta_buf.clear();
                self.delta_buf.append(unreported);
                self.delta_buf.sort_unstable();
                self.delta_buf.dedup();
                TableDelta::Changed {
                    slots: &self.delta_buf,
                }
            }
        };
        Some((self.records.as_slice(), delta))
    }

    fn patch<V: VersionMap>(&mut self, slots: &[i64], versions: &V, archive: StateArchive<'a>) {
        if slots.is_empty() {
            return;
        }
        let mut held = std::mem::take(&mut self.held_buf);
        held.clear();
        held.reserve(slots.len());
        let mut was_live = std::mem::take(&mut self.was_live_buf);
        was_live.clear();
        was_live.reserve(slots.len());
        for &slot in slots {
            let pos = self.pos_of(slot);
            held.push(pos);
            was_live.push(pos.is_some() || self.unread.binary_search(&slot).is_ok());
        }
        // A slot outside `slots` holds the same revision before and after.
        let mut old_targets = Vec::new();
        for &pos in &held {
            let Some(position) = pos else {
                continue;
            };
            old_targets.clear();
            old_targets.extend(references(&self.records[position].as_ref().tokens));
            for &target in &old_targets {
                self.dec_ref(target);
                let live_before = match slots.binary_search(&target) {
                    Ok(at) => was_live[at],
                    Err(_) => versions.contains_slot(target),
                };
                if !live_before {
                    self.dangling -= 1;
                }
            }
        }
        for (&slot, &was_live_slot) in slots.iter().zip(&was_live) {
            let referrers = self.ref_count(slot);
            match (was_live_slot, versions.contains_slot(slot)) {
                (true, false) => self.dangling += referrers,
                (false, true) => self.dangling -= referrers,
                _ => {}
            }
        }
        let mut removed = std::mem::take(&mut self.removed_buf);
        removed.clear();
        let mut placed = std::mem::take(&mut self.placed_buf);
        placed.clear();
        for (&slot, &held_pos) in slots.iter().zip(&held) {
            if let Ok(pos) = self.unread.binary_search(&slot) {
                self.unread.remove(pos);
            }
            let record = versions.get_revision(slot).map(|revision| {
                let record = archive.record(slot, revision)?;
                let refs = match archive {
                    StateArchive::Lease { lease, .. } => {
                        let raw = lease.archive();
                        raw.record_key(revision).map(|key| raw.nonneg_refs(key))
                    }
                    StateArchive::Legacy(_) => None,
                };
                Some((record, refs))
            });
            let record = match record {
                Some(Some((rec, precomputed_refs))) => {
                    if let Some(refs) = precomputed_refs {
                        for &target in refs {
                            let target = target.get();
                            self.inc_ref(target);
                            if !versions.contains_slot(target) {
                                self.dangling += 1;
                            }
                        }
                    } else {
                        for target in references(&rec.as_ref().tokens) {
                            self.inc_ref(target);
                            if !versions.contains_slot(target) {
                                self.dangling += 1;
                            }
                        }
                    }
                    Some(Some(rec))
                }
                Some(None) => Some(None),
                None => None,
            };
            match (held_pos, record) {
                (Some(position), Some(Some(record))) => self.records[position] = record,
                (Some(position), other) => {
                    removed.push(position);
                    if matches!(other, Some(None)) {
                        if let Err(pos) = self.unread.binary_search(&slot) {
                            self.unread.insert(pos, slot);
                        }
                    }
                }
                (None, Some(Some(record))) => placed.push(record),
                (None, Some(None)) => {
                    if let Err(pos) = self.unread.binary_search(&slot) {
                        self.unread.insert(pos, slot);
                    }
                }
                (None, None) => {}
            }
        }
        self.held_buf = held;
        self.was_live_buf = was_live;
        if removed.is_empty() && placed.is_empty() {
            self.removed_buf = removed;
            self.placed_buf = placed;
            return;
        }
        for &rem_pos in &removed {
            let slot = i64::try_from(self.records[rem_pos].index()).unwrap_or(-1);
            self.set_pos(slot, None);
        }
        let first_rem = removed.first().copied().unwrap_or(self.records.len());
        let first_ins = placed.first().map_or(self.records.len(), |record| {
            self.records
                .partition_point(|existing| existing.index() < record.index())
        });
        let first_pos = first_rem.min(first_ins);
        let old_len = self.records.len();

        if placed.is_empty() {
            // In-place tail shift for deletion-only updates.
            let mut write = first_pos;
            let mut read = first_pos;
            let mut rem_idx = 0_usize;
            while read < old_len {
                if removed.get(rem_idx).copied() == Some(read) {
                    rem_idx += 1;
                } else {
                    if write != read {
                        self.records.swap(write, read);
                    }
                    write += 1;
                }
                read += 1;
            }
            self.records.truncate(write);
        } else if removed.len() == 1 && placed.len() == 1 {
            // Single delete + single insert: shift only the span between them.
            let rem_pos = removed[0];
            if let Some(record) = placed.pop() {
                let ins_pos = self
                    .records
                    .partition_point(|existing| existing.index() < record.index());
                if ins_pos <= rem_pos {
                    self.records[ins_pos..=rem_pos].rotate_right(1);
                    self.records[ins_pos] = record;
                } else {
                    let target = ins_pos - 1;
                    self.records[rem_pos..=target].rotate_left(1);
                    self.records[target] = record;
                }
            }
        } else {
            // Single-pass tail rebuild starting at `first_pos` only.
            let tail_len = old_len - first_pos;
            let cap = tail_len - removed.len() + placed.len();
            self.scratch.clear();
            if self.scratch.capacity() < cap {
                self.scratch.reserve(cap - self.scratch.capacity());
            }
            let mut tail = self.records.split_off(first_pos).into_iter();
            let mut old_idx = first_pos;
            let mut rem_idx = 0_usize;
            let mut next_old = tail.next();
            let mut placed_iter = placed.drain(..);
            let mut next_placed = placed_iter.next();
            loop {
                if let Some(rem_pos) = removed.get(rem_idx).copied() {
                    if old_idx == rem_pos && next_old.is_some() {
                        next_old = tail.next();
                        old_idx += 1;
                        rem_idx += 1;
                        continue;
                    }
                }
                match (next_old.take(), next_placed.take()) {
                    (Some(old_rec), Some(ins_rec)) => {
                        if old_rec.index() < ins_rec.index() {
                            self.scratch.push(old_rec);
                            next_old = tail.next();
                            next_placed = Some(ins_rec);
                            old_idx += 1;
                        } else {
                            self.scratch.push(ins_rec);
                            next_old = Some(old_rec);
                            next_placed = placed_iter.next();
                        }
                    }
                    (Some(old_rec), None) => {
                        self.scratch.push(old_rec);
                        next_old = tail.next();
                        old_idx += 1;
                    }
                    (None, Some(ins_rec)) => {
                        self.scratch.push(ins_rec);
                        next_placed = placed_iter.next();
                    }
                    (None, None) => break,
                }
            }
            drop(placed_iter);
            self.records.append(&mut self.scratch);
        }
        let new_len = self.records.len();
        for pos in first_pos..new_len {
            let slot = i64::try_from(self.records[pos].index()).unwrap_or(-1);
            self.set_pos(slot, Some(pos));
        }
        self.removed_buf = removed;
        self.placed_buf = placed;
    }
}

fn references(tokens: &TokenSlice) -> impl Iterator<Item = i64> + '_ {
    let slice = if tokens.has_ref() {
        tokens.as_slice()
    } else {
        &[]
    };
    slice.iter().filter_map(|token| match *token {
        Token::Ref(target) if target >= 0 => Some(target),
        _ => None,
    })
}

#[cfg(test)]
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Identity(usize, usize, usize, *const Token);

#[cfg(test)]
impl Identity {
    pub(super) fn of(record: &Record) -> Self {
        Self(
            record.index,
            record.offset,
            record.len,
            record.tokens.as_ptr(),
        )
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod persistent_tests {
    use super::{Identity, RecordTable};
    use cadmpeg_asm::history::{DeltaStateView, EntityChange};
    use cadmpeg_asm::sab::{Record, Token};
    use cadmpeg_f3d_native::history_records::archive::HistoricalRecordArchive;
    use cadmpeg_f3d_native::history_records::fast_map::FastMap;

    fn make_record(slot: i64, revision: i64, targets: &[i64]) -> Record {
        Record {
            index: usize::try_from(slot).unwrap(),
            name: "edge".into(),
            tokens: targets
                .iter()
                .map(|&t| Token::Ref(t))
                .chain([Token::Long(revision)])
                .collect::<Vec<_>>()
                .into(),
            offset: usize::try_from(revision).unwrap(),
            len: 1,
        }
    }

    fn undo_state(changes: Vec<EntityChange>) -> DeltaStateView<'static> {
        DeltaStateView {
            state_id: 1,
            node_index: 1,
            previous_ref: None,
            next_ref: None,
            changes,
            records: Vec::new(),
        }
    }

    fn assert_matches_fresh<'a>(
        table: &mut RecordTable<'a>,
        versions: &FastMap<i64, i64>,
        archive: &'a HistoricalRecordArchive,
        label: &str,
    ) {
        let patched = table.records(versions, archive).map(|recs| {
            recs.iter()
                .map(|r| Identity::of(r.as_ref()))
                .collect::<Vec<_>>()
        });
        let fresh = crate::history::history_bodies::materialize_hashed_table(versions, archive)
            .map(|recs| recs.iter().copied().map(Identity::of).collect::<Vec<_>>());
        assert_eq!(patched, fresh, "{label}");
        for (pos, rec) in table.records.iter().enumerate() {
            let slot = i64::try_from(rec.index()).unwrap();
            assert_eq!(
                table.pos_of(slot),
                Some(pos),
                "{label}: slot_to_pos[{slot}]"
            );
        }
    }

    #[test]
    fn persistent_record_table_handles_tail_shifts_single_swaps_and_dangling_refs() {
        let mut archive = HistoricalRecordArchive::new();
        for s in 0..8_i64 {
            archive.insert(100 + s, make_record(s, 100 + s, &[0]));
        }
        archive.insert(200, make_record(20, 200, &[0]));
        archive.insert(201, make_record(2, 201, &[99])); // dangling ref
        archive.insert(202, make_record(99, 202, &[0]));
        let mut versions: FastMap<i64, i64> = (0..8_i64).map(|s| (s, 100 + s)).collect();
        let mut table = RecordTable::default();
        assert_matches_fresh(&mut table, &versions, &archive, "initial");

        // Delete-only in-place tail shift (slots 1 and 5).
        versions.remove(&1);
        versions.remove(&5);
        table.undo(&undo_state(vec![
            EntityChange::Insert { new: 1 },
            EntityChange::Insert { new: 5 },
        ]));
        assert_matches_fresh(&mut table, &versions, &archive, "delete tail shift");

        // Single delete + single insert (rotate path: remove 3, insert 20).
        versions.remove(&3);
        versions.insert(20, 200);
        table.undo(&undo_state(vec![
            EntityChange::Insert { new: 3 },
            EntityChange::Delete { old: 20 },
        ]));
        assert_matches_fresh(&mut table, &versions, &archive, "single swap");

        // Dangling ref becomes incomplete, then resolves once target arrives.
        versions.insert(2, 201);
        table.undo(&undo_state(vec![EntityChange::Update { old: 102, new: 2 }]));
        assert!(table.records(&versions, &archive).is_none());
        assert_matches_fresh(&mut table, &versions, &archive, "dangling");

        versions.insert(99, 202);
        table.undo(&undo_state(vec![EntityChange::Delete { old: 99 }]));
        assert!(table.records(&versions, &archive).is_some());
        assert_matches_fresh(&mut table, &versions, &archive, "resolved");
    }
}
