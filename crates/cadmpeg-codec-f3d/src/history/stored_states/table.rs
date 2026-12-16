// SPDX-License-Identifier: Apache-2.0
//! The record table of the state a walk of a history visits, patched from
//! the table of the last decoded state by the slots that the boards of the
//! states walked since then change.

use std::collections::BTreeSet;

use cadmpeg_asm::sab::{Record, Token, TokenSlice};

use crate::history_records::archive::HistoricalRecordArchive;
use crate::history_records::fast_map::FastMap;
use cadmpeg_asm::history::{DeltaStateView, SlotVersions};

pub(super) trait VersionMap {
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool;
    fn contains_slot(&self, slot: i64) -> bool;
    fn get_revision(&self, slot: i64) -> Option<i64>;
    fn sorted_slots(&self) -> Vec<i64>;
}

impl VersionMap for FastMap<i64, i64> {
    fn len(&self) -> usize {
        Self::len(self)
    }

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
    fn len(&self) -> usize {
        Self::len(self)
    }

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

/// The record table of the last state a read decoded, in slot order, and
/// what makes it incomplete.
#[derive(Default)]
pub(super) struct RecordTable<'a> {
    /// The records of the slots whose revision the archive holds as a record
    /// of that slot, in slot order.
    records: Vec<&'a Record>,
    /// The slots of the table whose revision the archive does not hold, or
    /// holds as a record of another slot.
    unread: BTreeSet<i64>,
    /// The references of `records` to each slot.
    referrers: FastMap<i64, usize>,
    /// The references of `records` to slots the table does not hold.
    dangling: usize,
    /// The slots that the boards of the states walked since the table was
    /// last patched change, or `None` before the first table.
    changed: Option<BTreeSet<i64>>,
}

impl<'a> RecordTable<'a> {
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

    /// The records of the table `versions` maps each slot to the revision
    /// of, in slot order, or `None` where the table is empty, the archive
    /// does not hold a slot's revision as a record of that slot, or a record
    /// refers to a slot the table does not hold.
    pub(super) fn records<V: VersionMap>(
        &mut self,
        versions: &V,
        archive: &'a HistoricalRecordArchive,
    ) -> Option<&[&'a Record]> {
        match self.changed.replace(BTreeSet::new()) {
            None => {
                self.referrers.reserve(versions.len());
                let slots = versions.sorted_slots();
                self.patch(&slots, versions, archive);
            }
            Some(changed) => {
                let slots = changed.into_iter().collect::<Vec<_>>();
                self.patch(&slots, versions, archive);
            }
        }
        (!versions.is_empty() && self.unread.is_empty() && self.dangling == 0)
            .then_some(self.records.as_slice())
    }

    /// Sets each of the sorted `slots` to the record of its revision in
    /// `versions`, where each other slot of the table keeps its revision.
    fn patch<V: VersionMap>(
        &mut self,
        slots: &[i64],
        versions: &V,
        archive: &'a HistoricalRecordArchive,
    ) {
        let held = slots
            .iter()
            .map(|&slot| match usize::try_from(slot) {
                Ok(slot) => self
                    .records
                    .binary_search_by_key(&slot, |record| record.index),
                Err(_) => Err(0),
            })
            .collect::<Vec<_>>();
        let was_live = slots
            .iter()
            .zip(&held)
            .map(|(slot, held)| held.is_ok() || self.unread.contains(slot))
            .collect::<Vec<_>>();
        // A slot outside `slots` holds the same revision before and after.
        let live_before = |target: i64| match slots.binary_search(&target) {
            Ok(at) => was_live[at],
            Err(_) => versions.contains_slot(target),
        };
        for position in held.iter().filter_map(|held| held.ok()) {
            for target in references(&self.records[position].tokens) {
                *self.referrers.entry(target).or_default() -= 1;
                if !live_before(target) {
                    self.dangling -= 1;
                }
            }
        }
        for (slot, was_live) in slots.iter().zip(&was_live) {
            let referrers = self.referrers.get(slot).copied().unwrap_or(0);
            match (*was_live, versions.contains_slot(*slot)) {
                (true, false) => self.dangling += referrers,
                (false, true) => self.dangling -= referrers,
                _ => {}
            }
        }
        let mut removed = Vec::new();
        let mut placed = Vec::new();
        for (slot, held) in slots.iter().zip(held) {
            self.unread.remove(slot);
            let record = versions.get_revision(*slot).map(|revision| {
                archive
                    .get(revision)
                    .filter(|record| i64::try_from(record.index).ok() == Some(*slot))
            });
            if let Some(Some(record)) = record {
                for target in references(&record.tokens) {
                    *self.referrers.entry(target).or_default() += 1;
                    if !versions.contains_slot(target) {
                        self.dangling += 1;
                    }
                }
            }
            match (held, record) {
                (Ok(position), Some(Some(record))) => self.records[position] = record,
                (Ok(position), other) => {
                    removed.push(position);
                    if matches!(other, Some(None)) {
                        self.unread.insert(*slot);
                    }
                }
                (Err(_), Some(Some(record))) => placed.push(record),
                (Err(_), Some(None)) => {
                    self.unread.insert(*slot);
                }
                (Err(_), None) => {}
            }
        }
        if removed.is_empty() && placed.is_empty() {
            return;
        }
        let old_records = std::mem::take(&mut self.records);
        let cap = old_records.len() - removed.len() + placed.len();
        let mut out = Vec::with_capacity(cap);
        let mut old_idx = 0_usize;
        let mut rem_idx = 0_usize;
        for record in placed {
            while old_idx < old_records.len() {
                if rem_idx < removed.len() && removed[rem_idx] == old_idx {
                    old_idx += 1;
                    rem_idx += 1;
                    continue;
                }
                let existing = old_records[old_idx];
                if existing.index >= record.index {
                    break;
                }
                out.push(existing);
                old_idx += 1;
            }
            out.push(record);
        }
        while old_idx < old_records.len() {
            if rem_idx < removed.len() && removed[rem_idx] == old_idx {
                old_idx += 1;
                rem_idx += 1;
                continue;
            }
            out.push(old_records[old_idx]);
            old_idx += 1;
        }
        self.records = out;
    }
}

/// The slots that `tokens` refer to.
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

/// What identifies a record of a table: its slot, its bytes, and its
/// payload as the archive holds it.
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
