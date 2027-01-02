// SPDX-License-Identifier: Apache-2.0
//! Source claims collected by decode stages.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::HashSet;

#[derive(Debug)]
pub(super) struct Claims {
    dense: Vec<u64>,
    sparse: HashSet<u64>,
    len: Option<usize>,
}

impl Default for Claims {
    fn default() -> Self {
        Self {
            dense: Vec::new(),
            sparse: HashSet::new(),
            len: Some(0),
        }
    }
}

fn dense_bit(id: u64) -> Option<(usize, u64)> {
    let bit = usize::try_from(id).ok()?;
    let shift = u32::try_from(bit.checked_rem(64)?).ok()?;
    Some((bit.checked_div(64)?, 1_u64.checked_shl(shift)?))
}

fn dense_name(word: usize, bit: u32) -> Option<u64> {
    u64::try_from(word)
        .ok()
        .and_then(|word| word.checked_mul(64))
        .and_then(|base| base.checked_add(u64::from(bit)))
}

fn grow_dense_zeroed(dense: &mut Vec<u64>, new_len: usize) -> bool {
    let Some(additional) = new_len.checked_sub(dense.len()) else {
        return true;
    };
    if dense.try_reserve_exact(additional).is_err() {
        return false;
    }
    dense.extend((0..additional).map(|_| 0_u64));
    true
}

impl Claims {
    fn within_dense_bound(&self, word: usize) -> bool {
        word < self.dense.len()
            || self
                .len
                .and_then(|len| len.checked_mul(2))
                .and_then(|words| words.checked_add(64))
                .is_some_and(|bound| word < bound)
    }

    fn sparse_holds(&self, id: u64) -> bool {
        !self.sparse.is_empty() && self.sparse.contains(&id)
    }

    pub(super) fn insert(&mut self, id: u64) -> bool {
        let dense = dense_bit(id).filter(|(word, _)| self.within_dense_bound(*word));
        let Some((word, bit)) = dense else {
            let inserted = self.sparse.insert(id);
            if inserted {
                self.len = self.len.and_then(|len| len.checked_add(1));
            }
            return inserted;
        };
        if self.sparse_holds(id) {
            return false;
        }
        if word >= self.dense.len() {
            let Some(new_len) = word.checked_add(1) else {
                let inserted = self.sparse.insert(id);
                if inserted {
                    self.len = self.len.and_then(|len| len.checked_add(1));
                }
                return inserted;
            };
            if !grow_dense_zeroed(&mut self.dense, new_len) {
                let inserted = self.sparse.insert(id);
                if inserted {
                    self.len = self.len.and_then(|len| len.checked_add(1));
                }
                return inserted;
            }
        }
        let Some(slot) = self.dense.get_mut(word) else {
            let inserted = self.sparse.insert(id);
            if inserted {
                self.len = self.len.and_then(|len| len.checked_add(1));
            }
            return inserted;
        };
        let held = *slot & bit != 0;
        *slot |= bit;
        if !held {
            self.len = self.len.and_then(|len| len.checked_add(1));
        }
        !held
    }

    pub(super) fn contains(&self, id: u64) -> bool {
        dense_bit(id)
            .and_then(|(word, bit)| self.dense.get(word).map(|claimed| claimed & bit != 0))
            .unwrap_or(false)
            || self.sparse_holds(id)
    }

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
        if removed {
            self.len = self.len.and_then(|len| len.checked_sub(1));
        }
        removed
    }

    pub(super) fn retain(&mut self, mut keep: impl FnMut(u64) -> bool) {
        for (word, claimed) in self.dense.iter_mut().enumerate() {
            let mut bits = *claimed;
            while bits != 0 {
                let bit = bits.trailing_zeros();
                let Some(mask) = 1_u64.checked_shl(bit) else {
                    break;
                };
                bits &= !mask;
                if dense_name(word, bit).is_some_and(|id| !keep(id)) {
                    *claimed &= !mask;
                    self.len = self.len.and_then(|len| len.checked_sub(1));
                }
            }
        }
        let before = self.sparse.len();
        self.sparse.retain(|id| keep(*id));
        let dropped = before.abs_diff(self.sparse.len());
        self.len = self.len.and_then(|len| len.checked_sub(dropped));
    }

    pub(super) fn append(&mut self, mut other: Claims) {
        if matches!((self.len, other.len), (Some(_), None))
            || matches!((self.len, other.len), (Some(left), Some(right)) if right > left)
        {
            std::mem::swap(self, &mut other);
        }
        if self.dense.len() < other.dense.len() {
            // discarded-value: words that cannot fit densely remain in `other` or fall back via sparse insert
            let _ = grow_dense_zeroed(&mut self.dense, other.dense.len());
        }
        for (claimed, added) in self.dense.iter_mut().zip(&other.dense) {
            *claimed |= added;
        }
        if self.dense.len() < other.dense.len() {
            for (word, &added) in other.dense.iter().enumerate().skip(self.dense.len()) {
                let mut bits = added;
                while bits != 0 {
                    let bit = bits.trailing_zeros();
                    let Some(mask) = 1_u64.checked_shl(bit) else {
                        break;
                    };
                    bits &= !mask;
                    if let Some(id) = dense_name(word, bit) {
                        self.sparse.insert(id);
                    }
                }
            }
        }
        let dense = &mut self.dense;
        self.sparse.retain(|id| match dense_bit(*id) {
            Some((word, bit)) => match dense.get_mut(word) {
                Some(slot) => {
                    *slot |= bit;
                    false
                }
                None => true,
            },
            None => true,
        });
        let dense_len = self.dense.iter().try_fold(0_usize, |total, word| {
            total.checked_add(cadmpeg_core::decode::index_from_u32(word.count_ones()))
        });
        self.len = dense_len.and_then(|dense| self.sparse.len().checked_add(dense));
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
    fn sparse_and_maximum_identities_do_not_require_dense_storage() {
        let mut ids = Claims::default();
        for id in [0, 63, 64, 127, u64::MAX - 1, u64::MAX] {
            assert!(ids.insert(id));
            assert!(ids.contains(id));
        }
        assert!(!ids.contains(128));
        assert!(!ids.contains(u64::MAX - 2));
    }

    #[test]
    fn names_past_the_dense_bound_are_claimed_and_withdrawn_alike() {
        let mut claims = Claims::default();
        claims.extend([3, 1 << 40, u64::MAX]);
        for id in [3, 1 << 40, u64::MAX] {
            assert!(claims.contains(id), "#{id}");
            assert!(!claims.insert(id), "#{id}");
        }
        assert_eq!(claims.len, Some(3));
        assert!(!claims.contains(4));
        assert!(!claims.contains((1 << 40) + 1));
        claims.retain(|id| id != u64::MAX);
        assert!(!claims.contains(u64::MAX));
        assert!(claims.remove(1 << 40));
        assert!(!claims.remove(1 << 40));
        assert!(claims.contains(3));
        assert_eq!(claims.len, Some(1));
    }

    #[test]
    fn a_name_is_claimed_once_when_the_dense_table_reaches_it() {
        let late = 64 * 200;
        let mut claims = Claims::default();
        assert!(claims.insert(late));
        claims.extend(0..400);
        assert!(!claims.insert(late));
        assert_eq!(claims.len, Some(401));

        let mut covering = Claims::default();
        covering.extend(0..100);
        assert!(covering.insert(late));
        claims.append(covering);
        assert_eq!(claims.len, Some(401));
        assert!(claims.contains(late));
        assert!(claims.remove(late));
        assert!(!claims.contains(late));
        assert_eq!(claims.len, Some(400));
    }
}
