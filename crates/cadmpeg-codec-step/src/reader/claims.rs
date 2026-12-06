// SPDX-License-Identifier: Apache-2.0
//! Source claims collected by decode stages.

use std::collections::HashSet;

pub(super) trait SourceClaims {
    fn contains(&self, id: u64) -> bool;
    fn remove(&mut self, id: u64) -> bool;
    fn retain(&mut self, keep: &mut dyn FnMut(&u64) -> bool);
}

impl SourceClaims for HashSet<u64> {
    fn contains(&self, id: u64) -> bool {
        HashSet::contains(self, &id)
    }
    fn remove(&mut self, id: u64) -> bool {
        HashSet::remove(self, &id)
    }
    fn retain(&mut self, keep: &mut dyn FnMut(&u64) -> bool) {
        HashSet::retain(self, keep);
    }
}

/// The claims of every stage. A name below 64 times the admitted claim count
/// is one bit of the dense table, so the table holds at most one word for each
/// claim; the other names sit in a hash set.
#[derive(Default)]
pub(super) struct ClaimSets {
    dense: Vec<u64>,
    sparse: HashSet<u64>,
    admitted: usize,
}

/// The dense word and bit of instance name `id`.
fn dense_bit(id: u64) -> Option<(usize, u64)> {
    let bit = usize::try_from(id).ok()?;
    Some((bit / 64, 1_u64 << (bit % 64)))
}

impl ClaimSets {
    pub(super) fn admit(&mut self, claims: HashSet<u64>) {
        // A count past the address space keeps the old bound, which sends
        // more names to the sparse set.
        if let Some(admitted) = self.admitted.checked_add(claims.len()) {
            self.admitted = admitted;
        }
        let words = self.admitted;
        for id in claims {
            match dense_bit(id).filter(|(word, _)| *word < words) {
                Some((word, bit)) => {
                    if word >= self.dense.len() {
                        self.dense.resize(word + 1, 0);
                    }
                    self.dense[word] |= bit;
                }
                None => {
                    self.sparse.insert(id);
                }
            }
        }
    }
}

impl SourceClaims for ClaimSets {
    fn contains(&self, id: u64) -> bool {
        dense_bit(id)
            .and_then(|(word, bit)| self.dense.get(word).map(|claimed| claimed & bit != 0))
            .unwrap_or(false)
            || (!self.sparse.is_empty() && self.sparse.contains(&id))
    }
    fn remove(&mut self, id: u64) -> bool {
        let dense = dense_bit(id)
            .and_then(|(word, bit)| {
                let claimed = self.dense.get_mut(word)?;
                let held = *claimed & bit != 0;
                *claimed &= !bit;
                Some(held)
            })
            .unwrap_or(false);
        let sparse = !self.sparse.is_empty() && self.sparse.remove(&id);
        dense | sparse
    }
    fn retain(&mut self, keep: &mut dyn FnMut(&u64) -> bool) {
        for (word, claimed) in self.dense.iter_mut().enumerate() {
            let mut bits = *claimed;
            while bits != 0 {
                let bit = bits.trailing_zeros();
                bits &= bits - 1;
                let id = u64::try_from(word)
                    .ok()
                    .and_then(|word| word.checked_mul(64))
                    .and_then(|base| base.checked_add(u64::from(bit)));
                if id.is_some_and(|id| !keep(&id)) {
                    *claimed &= !(1_u64 << bit);
                }
            }
        }
        self.sparse.retain(|id| keep(id));
    }
}

#[cfg(test)]
mod tests {
    use super::{ClaimSets, SourceClaims};

    #[test]
    fn stage_storage_transfers_without_copying_claims_and_withdraws_every_copy() {
        let first = (0..1000).collect();
        let second = (500..1500).collect();
        let mut claims = ClaimSets::default();
        claims.admit(first);
        claims.admit(second);
        for id in 0..1500 {
            assert!(claims.contains(id));
        }
        assert!(!claims.contains(1500));
        assert!(claims.remove(750));
        assert!(!claims.contains(750));
        claims.retain(&mut |id| id % 2 == 0);
        assert!(claims.contains(748));
        assert!(!claims.contains(749));
        assert!(!claims.contains(750));
    }

    #[test]
    fn names_past_the_dense_bound_are_claimed_and_withdrawn_alike() {
        let mut claims = ClaimSets::default();
        claims.admit([3, 1 << 40, u64::MAX].into_iter().collect());
        for id in [3, 1 << 40, u64::MAX] {
            assert!(claims.contains(id), "#{id}");
        }
        assert!(!claims.contains(4));
        assert!(!claims.contains((1 << 40) + 1));
        claims.retain(&mut |id| *id != u64::MAX);
        assert!(!claims.contains(u64::MAX));
        assert!(claims.remove(1 << 40));
        assert!(!claims.remove(1 << 40));
        assert!(claims.contains(3));
    }
}
