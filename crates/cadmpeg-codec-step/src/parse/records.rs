// SPDX-License-Identifier: Apache-2.0
//! The interpreted DATA instances of one exchange, ordered by instance name.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::RawRecord;

/// Instance names may skip numbers; a direct slot table is kept while it
/// costs at most this many slots per instance.
const SLOTS_PER_RECORD: usize = 4;

/// DATA instances in ascending instance-name order.
///
/// The instances sit in one contiguous run, so a pass over the graph reads
/// memory in order, and a name resolves through a slot table when the names
/// are compact or by binary search when they are not.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Records {
    entries: Vec<(u64, RawRecord)>,
    lookup: Lookup,
}

#[derive(Debug, Clone, Default, PartialEq)]
enum Lookup {
    #[default]
    Search,
    /// `slots[name - first]` holds one plus the entry's position, or zero
    /// when no instance has that name.
    Slots { first: u64, slots: Vec<u32> },
}

type Pair<'a> = (&'a u64, &'a RawRecord);
type Iter<'a> =
    std::iter::Map<std::slice::Iter<'a, (u64, RawRecord)>, fn(&'a (u64, RawRecord)) -> Pair<'a>>;

fn pair((id, record): &(u64, RawRecord)) -> Pair<'_> {
    (id, record)
}

impl Records {
    pub(crate) fn get(&self, id: u64) -> Option<&RawRecord> {
        self.position(id).map(|position| &self.entries[position].1)
    }

    pub(crate) fn contains_key(&self, id: u64) -> bool {
        self.position(id).is_some()
    }

    /// The record at `position` in ascending name order.
    pub(crate) fn at(&self, position: usize) -> &RawRecord {
        &self.entries[position].1
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(crate) fn iter(&self) -> Iter<'_> {
        self.entries.iter().map(pair)
    }

    pub(crate) fn keys(&self) -> impl DoubleEndedIterator<Item = &u64> + ExactSizeIterator {
        self.entries.iter().map(|(id, _)| id)
    }

    pub(crate) fn values(&self) -> impl DoubleEndedIterator<Item = &RawRecord> + ExactSizeIterator {
        self.entries.iter().map(|(_, record)| record)
    }

    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    /// The position of `id` in ascending name order.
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
    /// The records of `entries`, which are in ascending name order with
    /// each name once.
    fn new(entries: Vec<(u64, RawRecord)>, ctx: &DecodeContext<'_>) -> Result<Self, CodecError> {
        debug_assert!(entries.windows(2).all(|pair| pair[0].0 < pair[1].0));
        let lookup = slot_table(&entries, ctx)?.unwrap_or_default();
        Ok(Self { entries, lookup })
    }
}

/// The DATA instances of the sections read so far, and every instance name
/// they state.
#[derive(Debug)]
pub(super) struct DataRecords {
    /// Each record whose name's first statement was read, in reading order.
    entries: Vec<(u64, RawRecord)>,
    /// Whether `entries` is in ascending name order.
    ascending: bool,
    /// The position in `entries` of each name, built once `entries` is out
    /// of name order and a name is looked up, and kept from then on.
    positions: Option<BTreeMap<u64, usize>>,
    /// Stated names without a record: their first statement was given up.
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
    /// Whether a statement of `id` was read.
    pub(super) fn is_stated(&mut self, id: u64) -> bool {
        self.given_up.contains(&id) || self.position(id).is_some()
    }

    /// The record of `id`, if its first statement was read as one.
    pub(super) fn get(&mut self, id: u64) -> Option<&RawRecord> {
        let position = self.position(id)?;
        Some(&self.entries[position].1)
    }

    /// States `id` without a record. False when it was already stated.
    pub(super) fn state_given_up(&mut self, id: u64) -> bool {
        !self.is_stated(id) && self.given_up.insert(id)
    }

    /// Adds the record of `id`, which is not stated yet.
    pub(super) fn push(&mut self, id: u64, record: RawRecord) {
        if let Some(positions) = &mut self.positions {
            positions.insert(id, self.entries.len());
        }
        if self.entries.last().is_some_and(|(last, _)| *last >= id) {
            self.ascending = false;
        }
        self.entries.push((id, record));
    }

    /// Adds `records`, whose names are not stated yet and differ.
    pub(super) fn extend(&mut self, records: Vec<(u64, RawRecord)>) {
        if self.entries.is_empty() && self.positions.is_none() {
            self.ascending = records.windows(2).all(|pair| pair[0].0 < pair[1].0);
            self.entries = records;
            return;
        }
        self.entries.reserve(records.len());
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

    /// The records in ascending name order.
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

/// The DATA instances in ascending name order while the exchange's
/// references are checked, from which instances can be removed.
#[derive(Debug)]
pub(super) struct RecordTable {
    records: Records,
    /// Whether the record at each position was removed; empty until one is.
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

    pub(super) fn get(&self, id: u64) -> Option<&RawRecord> {
        let position = self.position(id)?;
        Some(&self.records.entries[position].1)
    }

    pub(super) fn get_mut(&mut self, id: u64) -> Option<&mut RawRecord> {
        let position = self.position(id)?;
        Some(&mut self.records.entries[position].1)
    }

    /// Removes the record of `id` and returns its source extent.
    pub(super) fn remove(&mut self, id: u64) -> Option<Range<usize>> {
        let position = self.position(id)?;
        if self.removed.is_empty() {
            self.removed = vec![false; self.records.entries.len()];
        }
        self.removed[position] = true;
        Some(self.records.entries[position].1.span.clone())
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (u64, &RawRecord)> {
        self.records
            .entries
            .iter()
            .enumerate()
            .filter(|(position, _)| !self.is_removed(*position))
            .map(|(_, (id, record))| (*id, record))
    }

    pub(super) fn iter_mut(&mut self) -> impl Iterator<Item = (u64, &mut RawRecord)> {
        let removed = &self.removed;
        self.records
            .entries
            .iter_mut()
            .enumerate()
            .filter(|(position, _)| !removed.get(*position).copied().unwrap_or(false))
            .map(|(_, (id, record))| (*id, record))
    }

    pub(super) fn keys(&self) -> impl Iterator<Item = u64> + '_ {
        self.iter().map(|(id, _)| id)
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &RawRecord> {
        self.iter().map(|(_, record)| record)
    }

    /// The remaining records.
    pub(super) fn into_records(self, ctx: &DecodeContext<'_>) -> Result<Records, CodecError> {
        if !self.removed.contains(&true) {
            return Ok(self.records);
        }
        let mut entries = self.records.entries;
        let mut position = 0;
        entries.retain(|_| {
            let keep = !self.removed[position];
            position += 1;
            keep
        });
        Records::new(entries, ctx)
    }
}

/// The slot table of `entries`, or `None` when their names are too sparse
/// for one or a position does not fit a slot.
fn slot_table(
    entries: &[(u64, RawRecord)],
    ctx: &DecodeContext<'_>,
) -> Result<Option<Lookup>, CodecError> {
    let (Some((first, _)), Some((last, _))) = (entries.first(), entries.last()) else {
        return Ok(None);
    };
    let Some(span) = usize::try_from(last - first)
        .ok()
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
        let (Ok(offset), Some(slot)) = (
            usize::try_from(id - first),
            u32::try_from(position)
                .ok()
                .and_then(|slot| slot.checked_add(1)),
        ) else {
            return Ok(None);
        };
        slots[offset] = slot;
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
    use super::{DataRecords, RecordTable, Records};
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
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(b"", &arena, &policy)
            .expect("empty root fits the test policy");
        build(&ctx).expect("small record table")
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

    #[test]
    fn data_records_state_each_name_once_in_any_order() {
        let mut data = DataRecords::default();
        data.push(5, record("R5"));
        data.extend(vec![(2, record("R2")), (9, record("R9"))]);
        assert!(data.state_given_up(4));
        assert!(!data.state_given_up(4));
        assert!(!data.state_given_up(9));
        data.push(7, record("R7"));
        for id in [2, 4, 5, 7, 9] {
            assert!(data.is_stated(id), "#{id}");
        }
        assert!(!data.is_stated(3));
        assert!(data.get(4).is_none());
        assert_eq!(
            data.get(7).map(|r| r.partials.first().name.as_str()),
            Some("R7")
        );

        let mut table = with_table(data);
        assert_eq!(table.keys().collect::<Vec<_>>(), [2, 5, 7, 9]);
        assert_eq!(table.remove(5), Some(0..0));
        assert_eq!(table.remove(5), None);
        assert!(!table.contains_key(5));
        assert!(table.get_mut(5).is_none());
        assert_eq!(
            table.iter_mut().map(|(id, _)| id).collect::<Vec<_>>(),
            [2, 7, 9]
        );
        let records = with_context(|ctx| table.into_records(ctx));
        assert_eq!(records.keys().copied().collect::<Vec<_>>(), [2, 7, 9]);
        assert_eq!(records[&9].partials.first().name, "R9");
        assert!(records.get(5).is_none());
    }

    fn with_table(data: DataRecords) -> RecordTable {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(b"", &arena, &policy)
            .expect("empty root fits the test policy");
        data.finish(&ctx).expect("small record table")
    }

    #[test]
    fn empty_records_resolve_nothing() {
        let records = with_context(|ctx| Records::new(Vec::new(), ctx));
        assert!(records.is_empty());
        assert!(records.get(1).is_none());
        assert_eq!(records.iter().count(), 0);
    }
}
