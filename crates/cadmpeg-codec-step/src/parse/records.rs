// SPDX-License-Identifier: Apache-2.0
//! The interpreted DATA instances of one exchange, ordered by instance name.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::RawRecord;

const SLOTS_PER_RECORD: usize = 4;

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Records {
    entries: Vec<(u64, RawRecord)>,
    lookup: Lookup,
}

#[derive(Debug, Clone, Default, PartialEq)]
enum Lookup {
    #[default]
    Search,
    Slots {
        first: u64,
        slots: Vec<u32>,
    },
}

type Pair<'a> = (&'a u64, &'a RawRecord);
type Iter<'a> =
    std::iter::Map<std::slice::Iter<'a, (u64, RawRecord)>, fn(&'a (u64, RawRecord)) -> Pair<'a>>;

fn pair((id, record): &(u64, RawRecord)) -> Pair<'_> {
    (id, record)
}

impl Records {
    pub(crate) fn get(&self, id: u64) -> Option<&RawRecord> {
        self.position(id)
            .and_then(|position| self.entries.get(position))
            .map(|(_, record)| record)
    }

    pub(crate) fn contains_key(&self, id: u64) -> bool {
        self.position(id).is_some()
    }

    pub(crate) fn at(&self, position: usize) -> &RawRecord {
        self.entries
            .get(position)
            .map(|(_, record)| record)
            .unwrap_or_else(|| unreachable!("record position came from Records::position"))
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(crate) fn iter(&self) -> Iter<'_> {
        self.entries.iter().map(pair)
    }

    #[cfg(test)]
    pub(crate) fn keys(&self) -> impl DoubleEndedIterator<Item = &u64> + ExactSizeIterator {
        self.entries.iter().map(|(id, _)| id)
    }

    pub(crate) fn values(&self) -> impl DoubleEndedIterator<Item = &RawRecord> + ExactSizeIterator {
        self.entries.iter().map(|(_, record)| record)
    }

    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn position(&self, id: u64) -> Option<usize> {
        match &self.lookup {
            Lookup::Search => self
                .entries
                .binary_search_by_key(&id, |(name, _)| *name)
                .ok(),
            Lookup::Slots { first, slots } => {
                let offset = usize::try_from(id.checked_sub(*first)?).ok()?;
                let slot = usize::try_from(*slots.get(offset)?).ok()?;
                slot.checked_sub(1)
            }
        }
    }
}

impl Records {
    fn new(entries: Vec<(u64, RawRecord)>, ctx: &DecodeContext<'_>) -> Result<Self, CodecError> {
        debug_assert!(entries.windows(2).all(|pair| match pair {
            [(left, _), (right, _)] => left < right,
            _ => true,
        }));
        let lookup = slot_table(&entries, ctx)?.unwrap_or_default();
        Ok(Self { entries, lookup })
    }

    pub(super) fn withhold(
        &mut self,
        ids: &BTreeSet<u64>,
        ctx: &DecodeContext<'_>,
    ) -> Result<Vec<(u64, RawRecord)>, CodecError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let (withheld, kept) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|(id, _)| ids.contains(id));
        *self = Self::new(kept, ctx)?;
        Ok(withheld)
    }

    pub(super) fn restore(
        &mut self,
        withheld: Vec<(u64, RawRecord)>,
        ctx: &DecodeContext<'_>,
    ) -> Result<(), CodecError> {
        if withheld.is_empty() {
            return Ok(());
        }
        let mut entries = std::mem::take(&mut self.entries);
        entries.extend(withheld);
        entries.sort_unstable_by_key(|(id, _)| *id);
        *self = Self::new(entries, ctx)?;
        Ok(())
    }
}

#[derive(Debug)]
pub(super) struct DataRecords {
    entries: Vec<(u64, RawRecord)>,
    ascending: bool,
    positions: Option<BTreeMap<u64, usize>>,
    given_up: BTreeSet<u64>,
}

impl Default for DataRecords {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            ascending: true,
            positions: None,
            given_up: BTreeSet::new(),
        }
    }
}

impl DataRecords {
    pub(super) fn is_stated(&mut self, id: u64) -> bool {
        self.given_up.contains(&id) || self.position(id).is_some()
    }

    pub(super) fn get(&mut self, id: u64) -> Option<&RawRecord> {
        let position = self.position(id)?;
        self.entries.get(position).map(|(_, record)| record)
    }

    pub(super) fn state_given_up(&mut self, id: u64) -> bool {
        !self.is_stated(id) && self.given_up.insert(id)
    }

    pub(super) fn push(&mut self, id: u64, record: RawRecord) {
        if let Some(positions) = &mut self.positions {
            positions.insert(id, self.entries.len());
        }
        if self.entries.last().is_some_and(|(last, _)| *last >= id) {
            self.ascending = false;
        }
        self.entries.push((id, record));
    }

    pub(super) fn extend(&mut self, records: Vec<(u64, RawRecord)>) {
        if self.entries.is_empty() && self.positions.is_none() {
            self.ascending = records.windows(2).all(|pair| match pair {
                [(left, _), (right, _)] => left < right,
                _ => true,
            });
            self.entries = records;
            return;
        }
        // discarded-value: best-effort preallocation before push loop
        let _ = self.entries.try_reserve(records.len());
        for (id, record) in records {
            self.push(id, record);
        }
    }

    fn position(&mut self, id: u64) -> Option<usize> {
        if self.ascending {
            if self.entries.last().is_none_or(|(last, _)| *last < id) {
                return None;
            }
            return self
                .entries
                .binary_search_by_key(&id, |(name, _)| *name)
                .ok();
        }
        let entries = &self.entries;
        self.positions
            .get_or_insert_with(|| {
                entries
                    .iter()
                    .enumerate()
                    .map(|(position, (name, _))| (*name, position))
                    .collect()
            })
            .get(&id)
            .copied()
    }

    pub(super) fn finish(self, ctx: &DecodeContext<'_>) -> Result<RecordTable, CodecError> {
        let mut entries = self.entries;
        if !self.ascending {
            entries.sort_unstable_by_key(|(id, _)| *id);
        }
        Ok(RecordTable {
            records: Records::new(entries, ctx)?,
            removed: Vec::new(),
        })
    }
}

fn live_entries<'a, R: 'a>(
    removed: &'a [bool],
    entries: impl Iterator<Item = (u64, R)> + 'a,
) -> impl Iterator<Item = (u64, R)> + 'a {
    entries
        .enumerate()
        .filter_map(|(i, entry)| (!removed.get(i).copied().unwrap_or(false)).then_some(entry))
}

#[derive(Debug)]
pub(super) struct RecordTable {
    records: Records,
    removed: Vec<bool>,
}

impl RecordTable {
    fn is_removed(&self, position: usize) -> bool {
        self.removed.get(position).copied().unwrap_or(false)
    }

    fn position(&self, id: u64) -> Option<usize> {
        self.records
            .position(id)
            .filter(|&position| !self.is_removed(position))
    }

    pub(super) fn contains_key(&self, id: u64) -> bool {
        self.position(id).is_some()
    }

    pub(super) fn get_mut(&mut self, id: u64) -> Option<&mut RawRecord> {
        let position = self.position(id)?;
        self.records
            .entries
            .get_mut(position)
            .map(|(_, record)| record)
    }

    pub(super) fn remove(&mut self, id: u64) -> Option<Range<usize>> {
        let position = self.position(id)?;
        if self.removed.is_empty() {
            let count = self.records.entries.len();
            self.removed.extend((0..count).map(|_| false));
        }
        if let Some(flag) = self.removed.get_mut(position) {
            *flag = true;
        }
        self.records
            .entries
            .get(position)
            .map(|(_, record)| record.span.clone())
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (u64, &RawRecord)> {
        let entries = self.records.entries.iter().map(|(id, r)| (*id, r));
        live_entries(&self.removed, entries)
    }

    pub(super) fn iter_mut(&mut self) -> impl Iterator<Item = (u64, &mut RawRecord)> {
        let entries = self.records.entries.iter_mut().map(|(id, r)| (*id, r));
        live_entries(&self.removed, entries)
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &RawRecord> {
        self.iter().map(|(_, record)| record)
    }

    pub(super) fn into_records(self, ctx: &DecodeContext<'_>) -> Result<Records, CodecError> {
        if !self.removed.contains(&true) {
            return Ok(self.records);
        }
        let mut entries = self.records.entries;
        let mut keep_flags = self.removed.into_iter();
        entries.retain(|_| !keep_flags.next().unwrap_or(false));
        Records::new(entries, ctx)
    }
}

fn slot_table(
    entries: &[(u64, RawRecord)],
    ctx: &DecodeContext<'_>,
) -> Result<Option<Lookup>, CodecError> {
    let (Some((first, _)), Some((last, _))) = (entries.first(), entries.last()) else {
        return Ok(None);
    };
    let Some(span) = last
        .checked_sub(*first)
        .and_then(|diff| usize::try_from(diff).ok())
        .and_then(|span| span.checked_add(1))
        .filter(|&span| {
            entries
                .len()
                .checked_mul(SLOTS_PER_RECORD)
                .is_some_and(|limit| span <= limit)
        })
    else {
        return Ok(None);
    };
    let mut slots = ctx.alloc_filled(span, 0_u32, "step record name slots")?;
    for (position, (id, _)) in entries.iter().enumerate() {
        let (Some(offset), Some(slot)) = (
            id.checked_sub(*first)
                .and_then(|diff| usize::try_from(diff).ok()),
            u32::try_from(position)
                .ok()
                .and_then(|slot| slot.checked_add(1)),
        ) else {
            return Ok(None);
        };
        if let Some(slot_ref) = slots.get_mut(offset) {
            *slot_ref = slot;
        } else {
            return Ok(None);
        }
    }
    Ok(Some(Lookup::Slots {
        first: *first,
        slots,
    }))
}

#[cfg(test)]
impl std::ops::Index<&u64> for Records {
    type Output = RawRecord;

    fn index(&self, id: &u64) -> &RawRecord {
        self.get(*id)
            .unwrap_or_else(|| panic!("no DATA instance #{id}"))
    }
}

impl<'a> IntoIterator for &'a Records {
    type Item = Pair<'a>;
    type IntoIter = Iter<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::Records;
    use crate::parse::partials::RecordPartials;
    use crate::parse::{PartialRecord, RawRecord};
    use cadmpeg_core::decode::DecodeContext;
    use cadmpeg_core::CodecError;

    fn record(name: &str) -> RawRecord {
        RawRecord {
            partials: RecordPartials::single(PartialRecord {
                name: name.into(),
                parameters: crate::parse::parameters::RecordParameters::default(),
            }),
            span: 0..0,
        }
    }

    fn records(ids: &[u64]) -> Records {
        let records = ids
            .iter()
            .map(|&id| (id, record(&format!("R{id}"))))
            .collect::<Vec<_>>();
        with_context(|ctx| Records::new(records, ctx))
    }

    fn with_context(
        build: impl FnOnce(&DecodeContext<'_>) -> Result<Records, CodecError>,
    ) -> Records {
        cadmpeg_core::decode::test_support::with_decode_context(
            b"",
            &cadmpeg_core::decode::DecodePolicy::default(),
            build,
        )
        .expect("small record table")
    }

    #[test]
    fn compact_and_sparse_names_resolve_the_same_instances() {
        for ids in [&[3_u64, 4, 6, 7][..], &[1, 1_000_000, u64::MAX]] {
            let records = records(ids);
            for &id in ids {
                assert_eq!(records[&id].partials.first().name, format!("R{id}"));
            }
            for missing in [0, 2, 5, 8, 999_999, u64::MAX - 1] {
                assert!(!records.contains_key(missing), "#{missing}");
            }
            assert_eq!(records.keys().copied().collect::<Vec<_>>(), ids);
            assert_eq!(records.len(), ids.len());
        }
    }
}
