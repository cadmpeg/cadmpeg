// SPDX-License-Identifier: Apache-2.0
//! Source claims collected by decode stages.

use std::collections::HashSet;

/// Instance names that decode stages claim. A name whose dense word lies below
/// 64 plus twice the claim count is one bit of the dense table, so the table
/// holds at most two words for each claim past the first 64 words; the other
/// names sit in a hash set. A name is held in only one of the two.
#[derive(Debug, Default)]
pub(super) struct Claims {
    dense: Vec<u64>,
    sparse: HashSet<u64>,
    len: usize,
}

/// The dense word and bit of instance name `id`.
fn dense_bit(id: u64) -> Option<(usize, u64)> {
    let bit = usize::try_from(id).ok()?;
    Some((bit / 64, 1_u64 << (bit % 64)))
}

/// The instance name of `bit` in dense `word`.
fn dense_name(word: usize, bit: u32) -> Option<u64> {
    u64::try_from(word)
        .ok()
        .and_then(|word| word.checked_mul(64))
        .and_then(|base| base.checked_add(u64::from(bit)))
}

impl Claims {
    /// Whether dense `word` lies within the words the table may grow to.
    fn within_dense_bound(&self, word: usize) -> bool {
        word < self.dense.len()
            || self
                .len
                .checked_mul(2)
                .and_then(|words| words.checked_add(64))
                .is_some_and(|bound| word < bound)
    }

    fn sparse_holds(&self, id: u64) -> bool {
        !self.sparse.is_empty() && self.sparse.contains(&id)
    }

    /// Claims `id`; returns whether it was not yet claimed.
    pub(super) fn insert(&mut self, id: u64) -> bool {
        let dense = dense_bit(id).filter(|(word, _)| self.within_dense_bound(*word));
        let Some((word, bit)) = dense else {
            let inserted = self.sparse.insert(id);
            self.len += usize::from(inserted);
            return inserted;
        };
        if self.sparse_holds(id) {
            return false;
        }
        if word >= self.dense.len() {
            self.dense.resize(word + 1, 0);
        }
        let held = self.dense[word] & bit != 0;
        self.dense[word] |= bit;
        self.len += usize::from(!held);
        !held
    }

    pub(super) fn contains(&self, id: u64) -> bool {
        dense_bit(id)
            .and_then(|(word, bit)| self.dense.get(word).map(|claimed| claimed & bit != 0))
            .unwrap_or(false)
            || self.sparse_holds(id)
    }

    /// Withdraws the claim on `id`; returns whether it was claimed.
    pub(super) fn remove(&mut self, id: u64) -> bool {
        let dense = dense_bit(id)
            .and_then(|(word, bit)| {
                let claimed = self.dense.get_mut(word)?;
                let held = *claimed & bit != 0;
                *claimed &= !bit;
                Some(held)
            })
            .unwrap_or(false);
        let removed = dense || (!self.sparse.is_empty() && self.sparse.remove(&id));
        self.len -= usize::from(removed);
        removed
    }

    pub(super) fn retain(&mut self, mut keep: impl FnMut(u64) -> bool) {
        for (word, claimed) in self.dense.iter_mut().enumerate() {
            let mut bits = *claimed;
            while bits != 0 {
                let bit = bits.trailing_zeros();
                bits &= bits - 1;
                if dense_name(word, bit).is_some_and(|id| !keep(id)) {
                    *claimed &= !(1_u64 << bit);
                    self.len -= 1;
                }
            }
        }
        let before = self.sparse.len();
        self.sparse.retain(|id| keep(*id));
        self.len -= before - self.sparse.len();
    }

    /// Claims every name `other` claims.
    pub(super) fn append(&mut self, mut other: Claims) {
        if other.len > self.len {
            std::mem::swap(self, &mut other);
        }
        if self.dense.len() < other.dense.len() {
            self.dense.resize(other.dense.len(), 0);
        }
        for (claimed, added) in self.dense.iter_mut().zip(&other.dense) {
            *claimed |= added;
        }
        let dense = &mut self.dense;
        self.sparse.retain(
            |id| match dense_bit(*id).filter(|(word, _)| *word < dense.len()) {
                Some((word, bit)) => {
                    dense[word] |= bit;
                    false
                }
                None => true,
            },
        );
        self.len = self.sparse.len()
            + self
                .dense
                .iter()
                .map(|word| usize::try_from(word.count_ones()).unwrap_or(64))
                .sum::<usize>();
        for id in other.sparse {
            self.insert(id);
        }
    }
}

impl Extend<u64> for Claims {
    fn extend<I: IntoIterator<Item = u64>>(&mut self, ids: I) {
        for id in ids {
            self.insert(id);
        }
    }
}

impl FromIterator<u64> for Claims {
    fn from_iter<I: IntoIterator<Item = u64>>(ids: I) -> Self {
        let mut claims = Self::default();
        claims.extend(ids);
        claims
    }
}

impl From<HashSet<u64>> for Claims {
    fn from(ids: HashSet<u64>) -> Self {
        ids.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::Claims;

    #[test]
    fn stage_claims_transfer_and_withdraw_every_name() {
        let mut claims = Claims::default();
        claims.extend(0..1000);
        let mut second = Claims::default();
        second.extend(500..1500);
        claims.append(second);
        assert_eq!(claims.len, 1500);
        for id in 0..1500 {
            assert!(claims.contains(id));
        }
        assert!(!claims.contains(1500));
        assert!(claims.remove(750));
        assert!(!claims.remove(750));
        assert!(!claims.contains(750));
        claims.retain(|id| id % 2 == 0);
        assert!(claims.contains(748));
        assert!(!claims.contains(749));
        assert!(!claims.contains(750));
        assert_eq!(claims.len, 749);
    }

    #[test]
    fn names_past_the_dense_bound_are_claimed_and_withdrawn_alike() {
        let mut claims = Claims::default();
        claims.extend([3, 1 << 40, u64::MAX]);
        for id in [3, 1 << 40, u64::MAX] {
            assert!(claims.contains(id), "#{id}");
            assert!(!claims.insert(id), "#{id}");
        }
        assert_eq!(claims.len, 3);
        assert!(!claims.contains(4));
        assert!(!claims.contains((1 << 40) + 1));
        claims.retain(|id| id != u64::MAX);
        assert!(!claims.contains(u64::MAX));
        assert!(claims.remove(1 << 40));
        assert!(!claims.remove(1 << 40));
        assert!(claims.contains(3));
        assert_eq!(claims.len, 1);
    }

    /// A name first held in the hash set stays claimed once, after the dense
    /// table grows over it or another set's table is merged over it.
    #[test]
    fn a_name_is_claimed_once_when_the_dense_table_reaches_it() {
        let late = 64 * 200;
        let mut claims = Claims::default();
        assert!(claims.insert(late));
        claims.extend(0..400);
        assert!(!claims.insert(late));
        assert_eq!(claims.len, 401);

        let mut covering = Claims::default();
        covering.extend(0..100);
        assert!(covering.insert(late));
        claims.append(covering);
        assert_eq!(claims.len, 401);
        assert!(claims.contains(late));
        assert!(claims.remove(late));
        assert!(!claims.contains(late));
        assert_eq!(claims.len, 400);
    }
}
