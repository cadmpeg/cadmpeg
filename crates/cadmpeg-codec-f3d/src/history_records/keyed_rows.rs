// SPDX-License-Identifier: Apache-2.0
//! The rows of one historical topology family by key.

use super::{AsmHistoricalRelation, AsmHistoricalRow};

/// The first row rank and the occupied keys in a block of 64 consecutive slots.
struct RankBlock {
    first: usize,
    keys: u64,
}

/// The rows of one family by key.
pub(crate) struct KeyedRows<'a, T> {
    rows: &'a [T],
    /// Row positions in key order, when the rows are not already in key order.
    order: Option<Vec<usize>>,
    blocks: Vec<RankBlock>,
}

impl<'a, T: AsmHistoricalRow> KeyedRows<'a, T> {
    pub(crate) fn new(rows: &'a [T]) -> Self {
        let order = (!rows.is_sorted_by_key(T::key)).then(|| {
            let mut order = (0..rows.len()).collect::<Vec<_>>();
            order.sort_by_key(|&row| rows[row].key());
            order
        });
        Self {
            rows,
            order,
            blocks: Vec::new(),
        }
    }

    /// Index dense families for closure walks. Allocate at most one
    /// block per two rows, including gaps between occupied blocks.
    pub(crate) fn indexed(rows: &'a [T]) -> Self {
        let mut keyed = Self::new(rows);
        if rows.len() < 64 || keyed.order.is_some() {
            return keyed;
        }
        let first = rows[0].key();
        let span = rows[rows.len() - 1].key().abs_diff(first);
        let Ok(count) = usize::try_from(span / 64 + 1) else {
            return keyed;
        };
        if count > rows.len() / 2 {
            return keyed;
        }
        let mut blocks = Vec::new();
        for (rank, row) in rows.iter().enumerate() {
            let offset = row.key().abs_diff(first);
            let Ok(index) = usize::try_from(offset / 64) else {
                return keyed;
            };
            while blocks.len() <= index {
                blocks.push(RankBlock {
                    first: rank,
                    keys: 0,
                });
            }
            let bit = 1_u64 << (offset % 64);
            if blocks[index].keys & bit != 0 {
                return keyed;
            }
            blocks[index].keys |= bit;
        }
        keyed.blocks = blocks;
        keyed
    }

    pub(crate) fn len(&self) -> usize {
        self.rows.len()
    }

    /// The row at `rank` in key order.
    pub(crate) fn at(&self, rank: usize) -> &'a T {
        &self.rows[self.order.as_ref().map_or(rank, |order| order[rank])]
    }

    /// The key-order rank of the row with `key`; distinct keys have distinct
    /// ranks below `len`.
    pub(crate) fn rank(&self, key: i64) -> Option<usize> {
        if !self.blocks.is_empty() {
            let first = self.rows[0].key();
            if key < first {
                return None;
            }
            let offset = key.abs_diff(first);
            let block = self.blocks.get(usize::try_from(offset / 64).ok()?)?;
            let bit = 1_u64 << (offset % 64);
            if block.keys & bit == 0 {
                return None;
            }
            let preceding = (block.keys & (bit - 1)).count_ones();
            return Some(block.first + usize::try_from(preceding).ok()?);
        }
        let after = match &self.order {
            Some(order) => order.partition_point(|&row| self.rows[row].key() <= key),
            None => self.rows.partition_point(|row| row.key() <= key),
        };
        let rank = after.checked_sub(1)?;
        (self.at(rank).key() == key).then_some(rank)
    }

    /// Reuse a related family's rank only when it selects the last matching row.
    pub(crate) fn get_at_rank(&self, key: i64, rank: usize) -> Option<&'a T> {
        if rank < self.len()
            && self.at(rank).key() == key
            && (rank + 1 == self.len() || self.at(rank + 1).key() != key)
        {
            return Some(self.at(rank));
        }
        self.get(key)
    }

    /// The last row with `key`.
    pub(crate) fn get(&self, key: i64) -> Option<&'a T> {
        self.rank(key).map(|rank| self.at(rank))
    }

    /// The first row with `key`.
    pub(crate) fn first(&self, key: i64) -> Option<&'a T> {
        let row = match &self.order {
            Some(order) => {
                let rank = order.partition_point(|&row| self.rows[row].key() < key);
                &self.rows[*order.get(rank)?]
            }
            None => {
                let rank = self.rows.partition_point(|row| row.key() < key);
                self.rows.get(rank)?
            }
        };
        (row.key() == key).then_some(row)
    }

    /// The row with `key`, where only one row has it.
    pub(crate) fn sole(&self, key: i64) -> Option<&'a T> {
        let rank = self.rank(key)?;
        let repeated = rank
            .checked_sub(1)
            .is_some_and(|before| self.at(before).key() == key);
        (!repeated).then(|| self.at(rank))
    }
}

impl<'a> KeyedRows<'a, AsmHistoricalRelation> {
    pub(crate) fn members(&self, owner: i64) -> Option<&'a [i64]> {
        self.get(owner)
            .map(|relation| relation.member_refs.as_slice())
    }
}

#[cfg(test)]
mod tests {
    use super::KeyedRows;
    use crate::history_records::AsmHistoricalCarrierBinding;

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
                .collect::<Vec<_>>();
            let indexed = KeyedRows::indexed(&rows);
            assert_eq!(indexed.blocks.len(), 4);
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
        let mut rows = (0..128).map(binding).collect::<Vec<_>>();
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
            assert!(indexed.blocks.is_empty());
            for key in [0, 63, 64, 127, 128] {
                let last = rows.iter().rfind(|row| row.entity == key);
                for rank in [0, 63, 64, 65, 128, usize::MAX] {
                    assert_eq!(indexed.get_at_rank(key, rank), last);
                }
            }
        }
    }

    #[test]
    fn sparse_keys_stay_searchable_without_a_slot_index() {
        let mut rows = (0..128).map(binding).collect::<Vec<_>>();
        rows[0].entity = i64::MIN;
        rows[127].entity = i64::MAX;
        let indexed = KeyedRows::indexed(&rows);
        assert!(indexed.blocks.is_empty());
        assert_eq!(indexed.rank(i64::MIN), Some(0));
        assert_eq!(indexed.rank(i64::MAX), Some(127));
        assert_eq!(indexed.rank(-1), None);
    }
}
