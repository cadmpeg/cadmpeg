// SPDX-License-Identifier: Apache-2.0
//! The rows of one historical topology family by key.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::fast_map::FastMap;
use super::{AsmHistoricalRelation, AsmHistoricalRow, SharedVec};
use std::sync::OnceLock;

#[derive(Clone, Copy)]
struct RankBlock {
    first: usize,
    keys: u64,
}

/// The ranks of the keys of a table, one block for 64 key values.
#[derive(Clone)]
pub struct DenseRanks {
    first: i64,
    blocks: Vec<RankBlock>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Several;

enum RowSource<'a, T> {
    Flat(&'a [T]),
    Refs(Vec<&'a T>),
}

impl<'a, T> From<&'a SharedVec<T>> for RowSource<'a, T> {
    #[inline]
    fn from(rows: &'a SharedVec<T>) -> Self {
        let pages = rows.pages();
        if pages.is_empty() {
            Self::Flat(&[])
        } else if pages.len() == 1 {
            Self::Flat(pages[0].as_slice())
        } else {
            let mut refs = Vec::new();
            drop(refs.try_reserve(rows.len()));
            for page in pages {
                refs.extend(page.iter());
            }
            Self::Refs(refs)
        }
    }
}

impl<'a, T> RowSource<'a, T> {
    #[inline]
    fn len(&self) -> usize {
        match self {
            Self::Flat(rows) => rows.len(),
            Self::Refs(refs) => refs.len(),
        }
    }

    #[inline]
    fn get(&self, index: usize) -> &'a T {
        match self {
            Self::Flat(rows) => &rows[index],
            Self::Refs(refs) => refs[index],
        }
    }

    #[inline]
    fn partition_point(&self, mut pred: impl FnMut(&T) -> bool) -> usize {
        match self {
            Self::Flat(rows) => rows.partition_point(pred),
            Self::Refs(refs) => refs.partition_point(|row| pred(row)),
        }
    }
}

pub struct KeyedRows<'a, T> {
    rows: RowSource<'a, T>,
    order: Option<Vec<usize>>,
    dense: Option<DenseRanks>,
}

impl<'a, T: AsmHistoricalRow> KeyedRows<'a, T> {
    pub fn new(rows: &'a SharedVec<T>) -> Self {
        Self {
            rows: rows.into(),
            order: key_order(rows),
            dense: None,
        }
    }

    pub fn indexed(rows: &'a SharedVec<T>) -> Self {
        let mut keyed = Self::new(rows);
        keyed.dense = DenseRanks::new(rows);
        keyed
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.len() == 0
    }

    #[inline]
    pub fn at(&self, rank: usize) -> &'a T {
        self.rows
            .get(self.order.as_ref().map_or(rank, |order| order[rank]))
    }

    #[inline]
    pub fn rank(&self, key: i64) -> Option<usize> {
        if let Some(dense) = &self.dense {
            return dense.rank(key);
        }
        let after = match &self.order {
            Some(order) => order.partition_point(|&row| self.rows.get(row).key() <= key),
            None => self.rows.partition_point(|row| row.key() <= key),
        };
        let rank = after.checked_sub(1)?;
        (self.at(rank).key() == key).then_some(rank)
    }

    #[inline]
    pub fn get_at_rank(&self, key: i64, rank: usize) -> Option<&'a T> {
        if rank < self.len() {
            let row = self.at(rank);
            if row.key() == key
                && rank
                    .checked_add(1)
                    .is_some_and(|next| next == self.len() || self.at(next).key() != key)
            {
                return Some(row);
            }
        }
        self.get(key)
    }

    #[inline]
    pub fn get(&self, key: i64) -> Option<&'a T> {
        self.rank(key).map(|rank| self.at(rank))
    }

    pub fn each(&self, key: i64) -> impl Iterator<Item = &'a T> + '_ {
        let start = match &self.order {
            Some(order) => order.partition_point(|&row| self.rows.get(row).key() < key),
            None => self.rows.partition_point(|row| row.key() < key),
        };
        (start..self.len())
            .map(|rank| self.at(rank))
            .take_while(move |row| row.key() == key)
    }

    #[inline]
    pub fn first(&self, key: i64) -> Option<&'a T> {
        self.each(key).next()
    }

    #[inline]
    pub fn at_most_one(&self, key: i64) -> Result<Option<&'a T>, Several> {
        let Some(rank) = self.rank(key) else {
            return Ok(None);
        };
        let repeated = rank
            .checked_sub(1)
            .is_some_and(|before| self.at(before).key() == key);
        if repeated {
            return Err(Several);
        }
        Ok(Some(self.at(rank)))
    }

    #[inline]
    pub fn sole(&self, key: i64) -> Option<&'a T> {
        self.at_most_one(key).ok().flatten()
    }
}

impl<'a> KeyedRows<'a, AsmHistoricalRelation> {
    pub fn members(&self, owner: i64) -> Option<&'a [i64]> {
        self.get(owner)
            .map(|relation| relation.member_refs.as_slice())
    }
}

/// The places of `rows` by key, rows of one key in table order. `None` where
/// the table has that order.
fn key_order<T: AsmHistoricalRow>(rows: &SharedVec<T>) -> Option<Vec<usize>> {
    (!rows.in_key_order()).then(|| {
        let mut order: Vec<usize> = (0..rows.len()).collect();
        order.sort_by_key(|&index| rows[index].key());
        order
    })
}

impl DenseRanks {
    /// `None` where the table is small, sparse or not in key order, or repeats
    /// a key.
    pub fn new<T: AsmHistoricalRow>(rows: &SharedVec<T>) -> Option<Self> {
        if rows.len() < 64 || !rows.in_key_order() {
            return None;
        }
        let first = rows[0].key();
        let last_idx = rows.len().checked_sub(1)?;
        let span = rows[last_idx].key().abs_diff(first);
        let count = usize::try_from((span / 64).checked_add(1)?).ok()?;
        if count > rows.len() / 2 {
            return None;
        }
        let mut blocks = Vec::new();
        drop(blocks.try_reserve(count));
        for (rank, row) in rows.iter().enumerate() {
            let offset = row.key().abs_diff(first);
            let index = usize::try_from(offset / 64).ok()?;
            while blocks.len() <= index {
                blocks.push(RankBlock {
                    first: rank,
                    keys: 0,
                });
            }
            let shift = u32::try_from(offset % 64).ok()?;
            let bit = 1_u64.checked_shl(shift)?;
            if blocks[index].keys & bit != 0 {
                return None;
            }
            blocks[index].keys |= bit;
        }
        Some(Self { first, blocks })
    }

    #[inline]
    pub fn rank(&self, key: i64) -> Option<usize> {
        if key < self.first {
            return None;
        }
        let offset = key.abs_diff(self.first);
        let block = self.blocks.get(usize::try_from(offset / 64).ok()?)?;
        let shift = u32::try_from(offset % 64).ok()?;
        let bit = 1_u64.checked_shl(shift)?;
        if block.keys & bit == 0 {
            return None;
        }
        let preceding = (block.keys & bit.checked_sub(1)?).count_ones();
        block.first.checked_add(usize::try_from(preceding).ok()?)
    }
}

/// The rows of a table that a cache owns, which it sorts at the first lookup.
pub struct LazyKeyedRows<T> {
    rows: SharedVec<T>,
    order: OnceLock<Option<Vec<usize>>>,
    dense: OnceLock<Option<DenseRanks>>,
}

impl<T: AsmHistoricalRow> LazyKeyedRows<T> {
    pub fn new(rows: &SharedVec<T>) -> Self {
        Self {
            rows: rows.clone(),
            order: OnceLock::new(),
            dense: OnceLock::new(),
        }
    }

    pub const fn rows(&self) -> &SharedVec<T> {
        &self.rows
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.len() == 0
    }

    #[inline]
    pub fn at(&self, rank: usize) -> &T {
        match self.order() {
            Some(order) => &self.rows[order[rank]],
            None => &self.rows[rank],
        }
    }

    #[inline]
    fn order(&self) -> Option<&[usize]> {
        if self.rows.in_key_order() {
            return None;
        }
        self.order.get_or_init(|| key_order(&self.rows)).as_deref()
    }

    #[inline]
    pub fn rank(&self, key: i64) -> Option<usize> {
        if self.rows.len() >= 64 {
            if let Some(Some(dense)) = self.dense.get() {
                return dense.rank(key);
            }
        }
        let after = match self.order() {
            Some(order) => order.partition_point(|&row| self.rows[row].key() <= key),
            None => self.rows.partition_point(|row| row.key() <= key),
        };
        let rank = after.checked_sub(1)?;
        (self.at(rank).key() == key).then_some(rank)
    }

    #[inline]
    pub fn get(&self, key: i64) -> Option<&T> {
        self.rank(key).map(|rank| self.at(rank))
    }

    pub fn each(&self, key: i64) -> impl Iterator<Item = &T> + '_ {
        let start = match self.order() {
            Some(order) => order.partition_point(|&row| self.rows[row].key() < key),
            None => self.rows.partition_point(|row| row.key() < key),
        };
        (start..self.rows.len())
            .map(|rank| self.at(rank))
            .take_while(move |row| row.key() == key)
    }

    #[inline]
    pub fn first(&self, key: i64) -> Option<&T> {
        self.each(key).next()
    }

    #[inline]
    pub fn at_most_one(&self, key: i64) -> Result<Option<&T>, Several> {
        let Some(rank) = self.rank(key) else {
            return Ok(None);
        };
        let repeated = rank
            .checked_sub(1)
            .is_some_and(|before| self.at(before).key() == key);
        if repeated {
            return Err(Several);
        }
        Ok(Some(self.at(rank)))
    }

    /// The rank in key order of the first row of `key`.
    #[inline]
    pub fn first_rank(&self, key: i64) -> Option<usize> {
        if self.rows.len() >= 64 {
            if let Some(Some(dense)) = self.dense.get() {
                return dense.rank(key);
            }
        }
        let (rank, row) = match self.order() {
            Some(order) => {
                let rank = order.partition_point(|&row| self.rows[row].key() < key);
                (rank, *order.get(rank)?)
            }
            None => {
                let rank = self.rows.partition_point(|row| row.key() < key);
                (rank, rank)
            }
        };
        (self.rows.get(row)?.key() == key).then_some(rank)
    }

    /// Finds the keys of a dense table without a search from now on. Whether
    /// the table is dense.
    pub fn ensure_dense(&self) -> bool {
        if self.rows.len() < 64 || !self.rows.in_key_order() {
            return false;
        }
        self.dense
            .get_or_init(|| DenseRanks::new(&self.rows))
            .is_some()
    }

    /// The precomputed dense ranks, where [`Self::ensure_dense`] found the
    /// table dense.
    #[inline]
    pub fn dense_ranks(&self) -> Option<&DenseRanks> {
        self.dense.get()?.as_ref()
    }

    /// The rank of the row of `key`, where [`Self::ensure_dense`] found the
    /// table dense.
    #[inline]
    pub fn dense_rank(&self, key: i64) -> Option<usize> {
        self.dense.get()?.as_ref()?.rank(key)
    }

    #[inline]
    pub fn sole(&self, key: i64) -> Option<&T> {
        if self.rows.len() >= 64 {
            if let Some(Some(dense)) = self.dense.get() {
                return dense.rank(key).map(|rank| &self.rows[rank]);
            }
        }
        if let Some(order) = self.order() {
            let after = order.partition_point(|&row| self.rows[row].key() <= key);
            return last_if_sole(after, key, |rank| &self.rows[order[rank]]);
        }
        if let [flat] = self.rows.pages() {
            let after = flat.partition_point(|row| row.key() <= key);
            return last_if_sole(after, key, |rank| &flat[rank]);
        }
        let after = self.rows.partition_point(|row| row.key() <= key);
        last_if_sole(after, key, |rank| &self.rows[rank])
    }
}

impl LazyKeyedRows<AsmHistoricalRelation> {
    pub fn members(&self, owner: i64) -> Option<&[i64]> {
        self.get(owner)
            .map(|relation| relation.member_refs.as_slice())
    }
}

/// The row before `after`, where it alone has `key`.
#[inline]
fn last_if_sole<'r, T: AsmHistoricalRow>(
    after: usize,
    key: i64,
    at: impl Fn(usize) -> &'r T,
) -> Option<&'r T> {
    let rank = after.checked_sub(1)?;
    let row = at(rank);
    let repeated = rank
        .checked_sub(1)
        .is_some_and(|prev| at(prev).key() == key);
    (row.key() == key && !repeated).then_some(row)
}

/// The owner of each member that `relations` name once.
pub fn sole_owners(relations: &SharedVec<AsmHistoricalRelation>) -> FastMap<i64, Option<i64>> {
    let members = relations.iter().flat_map(|relation| {
        relation
            .member_refs
            .iter()
            .map(|member| (*member, relation.owner_ref))
    });
    sized_unique_rows(relations.len(), members)
}

pub fn unique_rows<K: Eq + std::hash::Hash, V>(
    rows: impl IntoIterator<Item = (K, V)>,
) -> FastMap<K, Option<V>> {
    let rows = rows.into_iter();
    let (least, most) = rows.size_hint();
    sized_unique_rows(most.unwrap_or(least), rows)
}

pub fn sized_unique_rows<K: Eq + std::hash::Hash, V>(
    capacity: usize,
    rows: impl IntoIterator<Item = (K, V)>,
) -> FastMap<K, Option<V>> {
    let mut table =
        FastMap::with_capacity_and_hasher(capacity, std::hash::BuildHasherDefault::default());
    cadmpeg_core::decode::extend_unique(&mut table, rows);
    table
}

#[cfg(test)]
mod tests {
    use super::{KeyedRows, LazyKeyedRows, Several};
    use crate::history_records::{AsmHistoricalCarrierBinding, AsmHistoricalRow, SharedVec};

    fn binding(entity: i64) -> AsmHistoricalCarrierBinding {
        AsmHistoricalCarrierBinding {
            entity,
            carrier: entity,
        }
    }

    #[test]
    fn dense_ranks_span_gaps_and_signed_slot_boundaries() {
        for first in [i64::MIN, -71, i64::MAX - 255] {
            let rows = (0..=255)
                .filter(|offset| !(64..128).contains(offset) && offset % 5 != 2)
                .map(|offset| binding(first + offset))
                .collect::<SharedVec<_>>();
            let indexed = KeyedRows::indexed(&rows);
            assert_eq!(
                indexed.dense.as_ref().map(|dense| dense.blocks.len()),
                Some(4)
            );
            for key in (first..=first + 255).chain([i64::MIN, i64::MAX]) {
                assert_eq!(
                    indexed.rank(key),
                    rows.iter().position(|row| row.entity == key)
                );
            }
        }
    }

    #[test]
    fn related_ranks_resolve_the_last_matching_row_even_when_keys_differ() {
        let mut rows = (0..128).map(binding).collect::<SharedVec<_>>();
        rows.insert(
            64,
            AsmHistoricalCarrierBinding {
                entity: 63,
                carrier: -1,
            },
        );
        for reverse in [false, true] {
            if reverse {
                rows.reverse();
            }
            let indexed = KeyedRows::indexed(&rows);
            assert!(indexed.dense.is_none());
            for key in [0, 63, 64, 127, 128] {
                let last = rows.iter().rfind(|row| row.entity == key);
                for rank in [0, 63, 64, 65, 128, usize::MAX] {
                    assert_eq!(indexed.get_at_rank(key, rank), last);
                }
            }
        }
    }

    #[test]
    fn a_repeated_key_has_a_first_row_and_no_sole_row_in_any_table_order() {
        let row = |entity, carrier| AsmHistoricalCarrierBinding { entity, carrier };
        let ordered = SharedVec::from(vec![row(10, 100), row(11, 101), row(11, 102)]);
        let unordered = SharedVec::from(vec![row(11, 101), row(11, 102), row(10, 100)]);
        assert!(ordered.in_key_order());
        assert!(!unordered.in_key_order());
        for table in [&ordered, &unordered] {
            let rows = KeyedRows::new(table);
            assert_eq!(rows.at_most_one(10), Ok(Some(&row(10, 100))));
            assert_eq!(rows.at_most_one(11), Err(Several));
            assert_eq!(rows.at_most_one(12), Ok(None));
            assert_eq!(rows.sole(11), None);
            assert_eq!(rows.first(11), Some(&row(11, 101)));
            assert_eq!(rows.get(11), Some(&row(11, 102)));
            assert_eq!(
                rows.each(11).map(|row| row.carrier).collect::<Vec<_>>(),
                [101, 102]
            );
            assert_eq!(rows.each(12).count(), 0);
        }
    }

    #[test]
    fn a_table_that_a_cache_owns_gives_the_sole_rows_of_the_borrowed_one() {
        let ordered: SharedVec<_> = [3, 5, 5, 8, 9, 9, 9, 12].map(binding).into_iter().collect();
        let unordered: SharedVec<_> = [9, 5, 12, 9, 3, 8, 5, 9].map(binding).into_iter().collect();
        let dense: SharedVec<_> = (0..128).map(|key| binding(1000 + key * 2)).collect();
        for (table, keys) in [
            (&ordered, 2..=13),
            (&unordered, 2..=13),
            (&SharedVec::default(), 2..=13),
            (&dense, 999..=1256),
        ] {
            let (owned, borrowed) = (LazyKeyedRows::new(table), KeyedRows::new(table));
            let agree = || {
                for key in keys.clone() {
                    assert_eq!(owned.sole(key), borrowed.sole(key), "{key}");
                    let first = (0..table.len()).find(|&rank| borrowed.at(rank).key() == key);
                    assert_eq!(owned.first_rank(key), first, "{key}");
                }
            };
            agree();
            assert_eq!(owned.dense_rank(1000), None);
            let is_dense = owned.ensure_dense();
            assert_eq!(is_dense, table.len() == dense.len());
            assert_eq!(owned.dense_rank(1002), is_dense.then_some(1));
            agree();
        }
    }

    #[test]
    fn a_table_that_changes_forgets_its_key_order() {
        let mut rows = SharedVec::from(vec![binding(1), binding(2)]);
        assert!(rows.in_key_order());
        rows.reverse();
        assert_eq!(KeyedRows::new(&rows).first(1), Some(&binding(1)));
        assert!(!rows.in_key_order());
    }

    #[test]
    fn sparse_keys_stay_searchable_without_a_slot_index() {
        let mut rows = (0..128).map(binding).collect::<SharedVec<_>>();
        rows[0].entity = i64::MIN;
        rows[127].entity = i64::MAX;
        let indexed = KeyedRows::indexed(&rows);
        assert!(indexed.dense.is_none());
        assert_eq!(indexed.rank(i64::MIN), Some(0));
        assert_eq!(indexed.rank(i64::MAX), Some(127));
        assert_eq!(indexed.rank(-1), None);
    }
}
