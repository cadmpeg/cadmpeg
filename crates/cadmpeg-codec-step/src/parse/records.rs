// SPDX-License-Identifier: Apache-2.0
//! The interpreted DATA instances of one exchange, ordered by instance name.

use std::collections::BTreeMap;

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
    pub(crate) fn new(
        records: BTreeMap<u64, RawRecord>,
        ctx: &DecodeContext<'_>,
    ) -> Result<Self, CodecError> {
        let entries = records.into_iter().collect::<Vec<_>>();
        let lookup = slot_table(&entries, ctx)?.unwrap_or_default();
        Ok(Self { entries, lookup })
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
    use super::Records;
    use crate::parse::partials::RecordPartials;
    use crate::parse::{PartialRecord, RawRecord};
    use cadmpeg_core::decode::DecodeContext;
    use cadmpeg_core::CodecError;
    use std::collections::BTreeMap;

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
            .collect::<BTreeMap<_, _>>();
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
    fn empty_records_resolve_nothing() {
        let records = with_context(|ctx| Records::new(BTreeMap::new(), ctx));
        assert!(records.is_empty());
        assert!(records.get(1).is_none());
        assert_eq!(records.iter().count(), 0);
    }
}
