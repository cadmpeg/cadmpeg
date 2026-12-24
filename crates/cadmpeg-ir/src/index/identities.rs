// SPDX-License-Identifier: Apache-2.0
//! Scoped lookup of borrowed identity text.

use std::collections::{hash_map::Entry, HashMap};
use std::hash::{BuildHasherDefault, Hasher};

/// Fast deterministic hasher for bounded internal document identity tables.
///
/// The final mix makes the low bits, by which a hash table places a key,
/// depend on every byte of the key. Without it they depend mostly on its last
/// bytes, and ids that differ only before a shared tail collide in long probe
/// runs.
#[derive(Default)]
pub struct IdentityHasher(u64);

impl IdentityHasher {
    #[inline]
    fn mix(&mut self, word: u64) {
        let mixed = self.0.rotate_left(5) ^ word;
        // wrapping-exception: 64-bit multiplicative hash mixing operates modulo 2^64
        self.0 = mixed.wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl Hasher for IdentityHasher {
    #[inline]
    fn finish(&self) -> u64 {
        let folded = self.0 ^ (self.0 >> 32);
        // wrapping-exception: 64-bit multiplicative hash mixing operates modulo 2^64
        let mixed = folded.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed ^ (mixed >> 29)
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for chunk in &mut chunks {
            if let Ok(arr) = <[u8; 8]>::try_from(chunk) {
                self.mix(u64::from_ne_bytes(arr));
            }
        }
        let rem = chunks.remainder();
        if !rem.is_empty() {
            let mut tail = [0_u8; 8];
            tail[..rem.len()].copy_from_slice(rem);
            self.mix(u64::from_ne_bytes(tail));
        }
    }

    #[inline]
    fn write_u64(&mut self, value: u64) {
        self.mix(value);
    }

    #[inline]
    fn write_i64(&mut self, value: i64) {
        self.mix(u64::from_ne_bytes(value.to_ne_bytes()));
    }

    #[inline]
    fn write_u32(&mut self, value: u32) {
        self.mix(u64::from(value));
    }

    #[inline]
    fn write_usize(&mut self, value: usize) {
        self.mix(cadmpeg_core::decode::u64_from_index(value));
    }
}

/// Builds the fast deterministic hasher of identity tables.
pub type FastBuildHasher = BuildHasherDefault<IdentityHasher>;

/// Hash a string key directly with [`IdentityHasher`].
#[inline]
pub(crate) fn hash_str(key: &str) -> u64 {
    let mut hasher = IdentityHasher::default();
    hasher.write(key.as_bytes());
    hasher.finish()
}

struct FlatStrSlot<'a, V> {
    hash: u64,
    key: &'a str,
    value: V,
}

/// Append-only open-addressing map keyed by borrowed `&'a str`.
pub(crate) struct FlatStrMap<'a, V> {
    slots: Vec<Option<FlatStrSlot<'a, V>>>,
    len: usize,
}

impl<V> Default for FlatStrMap<'_, V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<'a, V> FlatStrMap<'a, V> {
    pub(crate) const fn new() -> Self {
        Self {
            slots: Vec::new(),
            len: 0,
        }
    }

    pub(crate) fn with_capacity(capacity: usize) -> Self {
        if capacity == 0 {
            return Self::new();
        }
        let target = capacity
            .checked_add(capacity / 3)
            .and_then(|n| n.checked_add(1))
            .map_or(8, |n| n.max(8));
        let cap = target.checked_next_power_of_two().unwrap_or(8);
        let mut slots = Vec::with_capacity(cap);
        slots.resize_with(cap, || None);
        Self { slots, len: 0 }
    }

    #[inline]
    fn slot_index(hash: u64, mask: usize) -> usize {
        let mask_u64 = cadmpeg_core::decode::u64_from_index(mask);
        usize::try_from(hash & mask_u64).unwrap_or(0)
    }

    fn grow(&mut self) {
        let new_cap = if self.slots.is_empty() {
            8
        } else if let Some(cap) = self.slots.len().checked_mul(2) {
            cap
        } else {
            return;
        };
        let mut new_slots = Vec::with_capacity(new_cap);
        new_slots.resize_with(new_cap, || None);
        let mask = new_cap - 1;
        for slot in self.slots.drain(..).flatten() {
            let mut idx = Self::slot_index(slot.hash, mask);
            while new_slots[idx].is_some() {
                idx = (idx + 1) & mask;
            }
            new_slots[idx] = Some(slot);
        }
        self.slots = new_slots;
    }

    #[inline]
    fn ensure_space(&mut self) {
        let cap = self.slots.len();
        if cap == 0 || self.len >= (cap / 4) * 3 {
            self.grow();
        }
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub(crate) fn get(&self, key: &str) -> Option<&V> {
        if self.slots.is_empty() {
            return None;
        }
        self.get_with_hash(key, hash_str(key))
    }

    #[inline]
    pub(crate) fn get_with_hash(&self, key: &str, hash: u64) -> Option<&V> {
        if self.slots.is_empty() {
            return None;
        }
        let mask = self.slots.len() - 1;
        let mut idx = Self::slot_index(hash, mask);
        loop {
            let slot = self.slots[idx].as_ref()?;
            if slot.hash == hash
                && slot.key.len() == key.len()
                && (std::ptr::eq(slot.key.as_ptr(), key.as_ptr()) || slot.key == key)
            {
                return Some(&slot.value);
            }
            idx = (idx + 1) & mask;
        }
    }

    pub(crate) fn insert(&mut self, key: &'a str, value: V) -> Option<V> {
        let hash = hash_str(key);
        self.insert_with_hash(key, hash, value)
    }

    pub(crate) fn insert_with_hash(&mut self, key: &'a str, hash: u64, value: V) -> Option<V> {
        self.ensure_space();
        let mask = self.slots.len() - 1;
        let mut idx = Self::slot_index(hash, mask);
        loop {
            match &mut self.slots[idx] {
                Some(slot)
                    if slot.hash == hash
                        && slot.key.len() == key.len()
                        && (std::ptr::eq(slot.key.as_ptr(), key.as_ptr()) || slot.key == key) =>
                {
                    return Some(std::mem::replace(&mut slot.value, value));
                }
                Some(_) => idx = (idx + 1) & mask,
                empty @ None => {
                    *empty = Some(FlatStrSlot { hash, key, value });
                    self.len += 1;
                    return None;
                }
            }
        }
    }

    #[inline]
    pub(crate) fn entry_or_insert_with(
        &mut self,
        key: &'a str,
        value: impl FnOnce() -> V,
    ) -> &mut V {
        let hash = hash_str(key);
        self.entry_or_insert_with_hash(key, hash, value)
    }

    pub(crate) fn entry_or_insert_with_hash(
        &mut self,
        key: &'a str,
        hash: u64,
        value: impl FnOnce() -> V,
    ) -> &mut V {
        self.ensure_space();
        let mask = self.slots.len() - 1;
        let mut idx = Self::slot_index(hash, mask);
        let target_idx = loop {
            match &self.slots[idx] {
                Some(slot)
                    if slot.hash == hash
                        && slot.key.len() == key.len()
                        && (std::ptr::eq(slot.key.as_ptr(), key.as_ptr()) || slot.key == key) =>
                {
                    break idx;
                }
                Some(_) => idx = (idx + 1) & mask,
                None => break idx,
            }
        };
        let slot = &mut self.slots[target_idx];
        if slot.is_none() {
            self.len += 1;
        }
        &mut slot
            .get_or_insert_with(|| FlatStrSlot {
                hash,
                key,
                value: value(),
            })
            .value
    }

    pub(crate) fn keys(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.slots
            .iter()
            .filter_map(|slot| slot.as_ref().map(|entry| entry.key))
    }
}

/// Membership query over a set of identities.
pub(crate) trait IdentitySet {
    fn contains(&self, id: &str) -> bool;
}

impl<T> IdentitySet for BorrowedIdentities<'_, T> {
    fn contains(&self, id: &str) -> bool {
        self.slots.contains_key(id)
    }
}

impl IdentitySet for super::ModelIndex<'_> {
    fn contains(&self, id: &str) -> bool {
        super::ModelIndex::contains(self, id, super::StandardIndex)
    }
}

pub(crate) struct BorrowedIdentities<'ir, T = ()> {
    slots: HashMap<&'ir str, Slots<T>, FastBuildHasher>,
    /// Number of slots, counting every duplicate of an identity.
    len: usize,
}

/// The values stored under one identity, in insertion order.
struct Slots<T> {
    first: T,
    /// Duplicate slots after `first`; empty, and unallocated, for a unique identity.
    later: Vec<T>,
}

impl<T> Slots<T> {
    fn new(first: T) -> Self {
        Self {
            first,
            later: Vec::new(),
        }
    }

    fn count(&self) -> usize {
        1 + self.later.len()
    }

    fn last(&self) -> &T {
        self.later.last().unwrap_or(&self.first)
    }

    fn last_mut(&mut self) -> &mut T {
        self.later.last_mut().unwrap_or(&mut self.first)
    }
}

impl<'ir, T> BorrowedIdentities<'ir, T> {
    pub(crate) fn new() -> Self {
        Self {
            slots: HashMap::with_hasher(FastBuildHasher::default()),
            len: 0,
        }
    }

    pub(crate) fn build(visit: impl FnOnce(&mut dyn FnMut(&'ir str, T))) -> Self {
        let mut index = Self::new();
        visit(&mut |id, value| {
            match index.slots.entry(id) {
                Entry::Vacant(entry) => {
                    entry.insert(Slots::new(value));
                }
                Entry::Occupied(mut entry) => entry.get_mut().later.push(value),
            }
            index.len += 1;
        });
        index
    }

    pub(crate) fn contains(&self, id: &str) -> bool {
        self.slots.contains_key(id)
    }

    /// Return the last inserted value with the complete identity.
    pub(crate) fn get(&self, id: &str) -> Option<&T> {
        self.slots.get(id).map(Slots::last)
    }

    /// Return a value only when the complete identity occurs once.
    pub(crate) fn get_unique(&self, id: &str) -> Option<&T> {
        self.slots
            .get(id)
            .filter(|slots| slots.later.is_empty())
            .map(|slots| &slots.first)
    }

    /// Insert one absent identity.
    pub(crate) fn insert_unique(&mut self, id: &'ir str, value: T) -> bool {
        match self.slots.entry(id) {
            Entry::Occupied(_) => false,
            Entry::Vacant(entry) => {
                entry.insert(Slots::new(value));
                self.len += 1;
                true
            }
        }
    }

    /// Replace the last matching value or admit a new identity slot.
    pub(crate) fn insert(&mut self, id: &'ir str, value: T) -> Option<T> {
        match self.slots.entry(id) {
            Entry::Occupied(mut entry) => {
                Some(std::mem::replace(entry.get_mut().last_mut(), value))
            }
            Entry::Vacant(entry) => {
                entry.insert(Slots::new(value));
                self.len += 1;
                None
            }
        }
    }

    pub(crate) fn get_mut(&mut self, id: &str) -> Option<&mut T> {
        self.slots.get_mut(id).map(Slots::last_mut)
    }

    pub(crate) fn match_count(&self, id: &str) -> usize {
        self.slots.get(id).map_or(0, Slots::count)
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// Yield one identity per slot, including duplicates, in unspecified iteration order.
    pub(crate) fn identities(&self) -> impl Iterator<Item = &'ir str> + '_ {
        self.slots
            .iter()
            .flat_map(|(id, slots)| std::iter::repeat_n(*id, slots.count()))
    }
}

impl<'ir> BorrowedIdentities<'ir> {
    pub(crate) fn extend_unique(&mut self, identities: impl IntoIterator<Item = &'ir str>) {
        for identity in identities {
            self.insert_unique(identity, ());
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn identity_hash_low_bits_spread_ids_that_share_a_tail() {
        use std::hash::BuildHasher;
        const COUNT: usize = 4096;
        let hasher = super::FastBuildHasher::default();
        let slots: std::collections::BTreeSet<u64> = (0..COUNT)
            .map(|index| hasher.hash_one(format!("test:model:curve#D{index}").as_str()) & 0x1fff)
            .collect();
        // 4096 keys over 8192 slots fill about 3200 when the hash is uniform.
        assert!(slots.len() > 3000, "{} distinct slots", slots.len());
    }

    #[test]
    fn borrowed_identity_values_preserve_last_duplicate() {
        let index = super::BorrowedIdentities::build(|add| {
            add("test:model:point#same", 1);
            add("test:model:point#other", 2);
            add("test:model:point#same", 3);
        });
        assert_eq!(index.get("test:model:point#same"), Some(&3));
        assert_eq!(index.get("test:model:point#other"), Some(&2));
        let query = "test:model:point#absent";
        assert_eq!(index.get(query), None);
    }

    #[test]
    fn borrowed_identity_unique_lookup_distinguishes_duplicates() {
        let index = super::BorrowedIdentities::build(|add| {
            add("test:model:point#duplicate", 1);
            add("test:model:point#unique", 2);
            add("test:model:point#duplicate", 3);
        });
        assert_eq!(index.get_unique("test:model:point#duplicate"), None);
        assert_eq!(index.get_unique("test:model:point#unique"), Some(&2));
        assert_eq!(index.get("test:model:point#duplicate"), Some(&3));
        let missing = "test:model:point#missing";
        assert_eq!(index.get_unique(missing), None);
    }

    #[test]
    fn borrowed_identity_replacement_mutation_and_counts_keep_shared_lookup_semantics() {
        let id = "test:model:point#same";
        let mut index = super::BorrowedIdentities::build(|add| {
            add(id, 1);
            add(id, 2);
        });
        assert_eq!(index.match_count(id), 2);
        assert_eq!(index.insert(id, 3), Some(2));
        *index.get_mut(id).unwrap() = 4;
        assert_eq!(index.get(id), Some(&4));
        assert_eq!(index.len(), 2);
        assert_eq!(index.insert("test:model:point#new", 5), None);
        assert_eq!(index.match_count("test:model:point#new"), 1);
        assert_eq!(index.match_count("test:model:point#missing"), 0);
        assert_eq!(index.len(), 3);
    }

    #[test]
    fn borrowed_identity_set_keeps_one_slot_per_identity() {
        let mut index = super::BorrowedIdentities::new();
        index.extend_unique([
            "test:model:point#first",
            "test:model:point#second",
            "test:model:point#first",
        ]);
        assert_eq!(index.len(), 2);
        assert!(!index.insert_unique("test:model:point#second", ()));
        assert!(index.contains("test:model:point#first"));
        assert!(index.contains("test:model:point#second"));
        assert!(!index.contains("test:model:point#missing"));
    }

    #[test]
    fn borrowed_identity_large_incremental_index_preserves_duplicate_slots() {
        const COUNT: usize = 64;
        let ids: Vec<_> = (0..COUNT)
            .map(|index| format!("test:model:point#{index}"))
            .collect();
        let mut index = super::BorrowedIdentities::new();
        for (value, id) in ids.iter().enumerate() {
            assert!(index.insert_unique(id, value));
        }
        assert_eq!(index.len(), COUNT);
        for (value, id) in ids.iter().enumerate() {
            assert_eq!(index.match_count(id), 1);
            assert_eq!(index.get(id), Some(&value));
            assert_eq!(index.get_unique(id), Some(&value));
        }
        assert!(!index.insert_unique(&ids[42], COUNT));
        assert_eq!(index.len(), COUNT);

        let duplicates = [0, 42, COUNT - 1];
        let mut index = super::BorrowedIdentities::build(|add| {
            for (value, id) in ids.iter().enumerate() {
                add(id, value);
            }
            for value in duplicates {
                add(&ids[value], COUNT + value);
                add(&ids[value], 2 * COUNT + value);
            }
        });
        assert_eq!(index.len(), COUNT + 6);
        assert_eq!(index.identities().count(), COUNT + 6);
        assert_eq!(index.get_unique(&ids[1]), Some(&1));
        for value in duplicates {
            let id = ids[value].as_str();
            assert_eq!(index.match_count(id), 3);
            assert_eq!(index.get(id), Some(&(2 * COUNT + value)));
            assert_eq!(index.get_unique(id), None);
            assert!(!index.insert_unique(id, COUNT));
            assert_eq!(index.insert(id, 3 * COUNT + value), Some(2 * COUNT + value));
            assert_eq!(index.match_count(id), 3);
            assert_eq!(index.get(id), Some(&(3 * COUNT + value)));
        }
        assert_eq!(index.len(), COUNT + 6);
    }

    #[test]
    fn flat_str_map_handles_pointer_hits_misses_collisions_and_resize() {
        let mut map = super::FlatStrMap::new();
        assert_eq!(map.get("missing"), None);
        assert_eq!(map.len(), 0);

        let shared = String::from("test:model:face#42");
        let distinct_same = shared.clone();
        assert_eq!(map.insert(&shared, 10_u32), None);
        assert_eq!(map.get(&shared), Some(&10));
        assert_eq!(map.get(&distinct_same), Some(&10));
        assert_eq!(map.insert(&distinct_same, 20_u32), Some(10));
        assert_eq!(map.get(&shared), Some(&20));
        assert_eq!(map.len(), 1);

        let keys: Vec<String> = (0..128).map(|i| format!("test:model:edge#{i}")).collect();
        let forced_hash = 0x1234_5678_9abc_def0_u64;
        assert_eq!(map.insert_with_hash(&keys[0], forced_hash, 100), None);
        assert_eq!(map.insert_with_hash(&keys[1], forced_hash, 101), None);
        assert_eq!(map.insert_with_hash(&keys[2], forced_hash, 102), None);
        assert_eq!(map.get_with_hash(&keys[0], forced_hash), Some(&100));
        assert_eq!(map.get_with_hash(&keys[1], forced_hash), Some(&101));
        assert_eq!(map.get_with_hash(&keys[2], forced_hash), Some(&102));
        let keys_0_copy = keys[0].clone();
        assert_eq!(map.get_with_hash(&keys_0_copy, forced_hash), Some(&100));
        assert_eq!(map.get_with_hash("absent", forced_hash), None);

        for (i, key) in keys.iter().enumerate().skip(3) {
            let value = u32::try_from(i).unwrap();
            assert_eq!(map.entry_or_insert_with(key, || value), &value);
        }
        assert_eq!(map.len(), 129);
        for (i, key) in keys.iter().enumerate().skip(3) {
            let value = u32::try_from(i).unwrap();
            assert_eq!(map.get(key), Some(&value));
            let copy = key.clone();
            assert_eq!(map.get(&copy), Some(&value));
        }
        assert_eq!(map.keys().count(), 129);
    }
}
