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

#[inline]
pub(crate) fn hash_str(key: &str) -> u64 {
    let mut hasher = IdentityHasher::default();
    hasher.write(key.as_bytes());
    hasher.finish()
}

struct FlatStrEntry<'a, V> {
    key: &'a str,
    hash_hi: u32,
    value: V,
}

pub(crate) struct FlatStrMap<'a, V> {
    table: Vec<Option<std::num::NonZeroU32>>,
    entries: Vec<FlatStrEntry<'a, V>>,
}

impl<V> Default for FlatStrMap<'_, V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<'a, V> FlatStrMap<'a, V> {
    pub(crate) const fn new() -> Self {
        Self {
            table: Vec::new(),
            entries: Vec::new(),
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
        let mut table = Vec::with_capacity(cap);
        table.resize_with(cap, || None);
        Self {
            table,
            entries: Vec::with_capacity(capacity),
        }
    }

    #[inline]
    fn slot_index(hash: u64, mask: usize) -> usize {
        let mask_u64 = cadmpeg_core::decode::u64_from_index(mask);
        usize::try_from(hash & mask_u64).unwrap_or(0)
    }

    #[inline]
    fn hash_hi(hash: u64) -> u32 {
        u32::try_from(hash >> 32).unwrap_or(0)
    }

    #[inline]
    fn entry_slot(index: usize) -> Option<std::num::NonZeroU32> {
        let plus_one = index.checked_add(1)?;
        let raw = u32::try_from(plus_one).ok()?;
        std::num::NonZeroU32::new(raw)
    }

    #[inline]
    fn entry_index(slot: std::num::NonZeroU32) -> usize {
        usize::try_from(slot.get() - 1).unwrap_or(0)
    }

    fn grow(&mut self) {
        let new_cap = if self.table.is_empty() {
            8
        } else if let Some(cap) = self.table.len().checked_mul(2) {
            cap
        } else {
            return;
        };
        let mut new_table = Vec::with_capacity(new_cap);
        new_table.resize_with(new_cap, || None);
        let mask = new_cap - 1;
        for (entry_idx, entry) in self.entries.iter().enumerate() {
            let Some(slot) = Self::entry_slot(entry_idx) else {
                break;
            };
            let mut idx = Self::slot_index(hash_str(entry.key), mask);
            while new_table[idx].is_some() {
                idx = (idx + 1) & mask;
            }
            new_table[idx] = Some(slot);
        }
        self.table = new_table;
    }

    #[inline]
    fn ensure_space(&mut self) {
        let cap = self.table.len();
        if cap == 0 || self.entries.len() >= (cap / 4) * 3 {
            self.grow();
        }
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    #[inline]
    pub(crate) fn get(&self, key: &str) -> Option<&V> {
        if self.table.is_empty() {
            return None;
        }
        self.get_with_hash(key, hash_str(key))
    }

    #[inline]
    pub(crate) fn get_with_hash(&self, key: &str, hash: u64) -> Option<&V> {
        if self.table.is_empty() {
            return None;
        }
        let mask = self.table.len() - 1;
        let hash_hi = Self::hash_hi(hash);
        let mut idx = Self::slot_index(hash, mask);
        loop {
            let slot = self.table[idx]?;
            let entry = &self.entries[Self::entry_index(slot)];
            if entry.hash_hi == hash_hi
                && entry.key.len() == key.len()
                && (std::ptr::eq(entry.key.as_ptr(), key.as_ptr()) || entry.key == key)
            {
                return Some(&entry.value);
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
        let mask = self.table.len() - 1;
        let hash_hi = Self::hash_hi(hash);
        let mut idx = Self::slot_index(hash, mask);
        loop {
            match self.table[idx] {
                Some(slot) => {
                    let entry = &mut self.entries[Self::entry_index(slot)];
                    if entry.hash_hi == hash_hi
                        && entry.key.len() == key.len()
                        && (std::ptr::eq(entry.key.as_ptr(), key.as_ptr()) || entry.key == key)
                    {
                        return Some(std::mem::replace(&mut entry.value, value));
                    }
                    idx = (idx + 1) & mask;
                }
                None => {
                    let entry_idx = self.entries.len();
                    if let Some(slot) = Self::entry_slot(entry_idx) {
                        self.entries.push(FlatStrEntry {
                            key,
                            hash_hi,
                            value,
                        });
                        self.table[idx] = Some(slot);
                    }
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
        let mask = self.table.len() - 1;
        let hash_hi = Self::hash_hi(hash);
        let mut idx = Self::slot_index(hash, mask);
        let existing = loop {
            match self.table[idx] {
                Some(slot) => {
                    let entry_idx = Self::entry_index(slot);
                    let entry = &self.entries[entry_idx];
                    if entry.hash_hi == hash_hi
                        && entry.key.len() == key.len()
                        && (std::ptr::eq(entry.key.as_ptr(), key.as_ptr()) || entry.key == key)
                    {
                        break Some(entry_idx);
                    }
                    idx = (idx + 1) & mask;
                }
                None => break None,
            }
        };
        if let Some(entry_idx) = existing {
            return &mut self.entries[entry_idx].value;
        }
        let entry_idx = self.entries.len();
        self.entries.push(FlatStrEntry {
            key,
            hash_hi,
            value: value(),
        });
        if let Some(slot) = Self::entry_slot(entry_idx) {
            self.table[idx] = Some(slot);
        }
        &mut self.entries[entry_idx].value
    }

    pub(crate) fn keys(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.entries.iter().map(|entry| entry.key)
    }
}

pub(crate) trait IdentitySet: Sync {
    fn contains(&self, id: &str) -> bool;
}

impl<T: Sync> IdentitySet for BorrowedIdentities<'_, T> {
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
    len: usize,
}

struct Slots<T> {
    first: T,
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

    pub(crate) fn get(&self, id: &str) -> Option<&T> {
        self.slots.get(id).map(Slots::last)
    }

    pub(crate) fn get_unique(&self, id: &str) -> Option<&T> {
        self.slots
            .get(id)
            .filter(|slots| slots.later.is_empty())
            .map(|slots| &slots.first)
    }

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
        assert!(slots.len() > 3000, "{} distinct slots", slots.len());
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

    #[test]
    fn flat_str_map_sentinel_and_standard_index_parity() {
        use crate::index::{IndexQuery, ModelIndex, StandardIndex};

        const { assert!(!StandardIndex::CHARGES_WORK) };
        let mut map = super::FlatStrMap::new();
        assert_eq!(map.insert("", 7_u32), None);
        assert_eq!(map.get(""), Some(&7));
        assert_eq!(map.insert("id:1", 1_u32), None);
        assert_eq!(map.get("id:1"), Some(&1));
        assert_eq!(map.insert("", 9_u32), Some(7));
        assert_eq!(map.get(""), Some(&9));
        assert_eq!(map.len(), 2);
        let mut seen: Vec<&str> = map.keys().collect();
        seen.sort_unstable();
        assert_eq!(seen, vec!["", "id:1"]);

        let ir = crate::examples::unit_cube().unwrap();
        let index = ModelIndex::build(&ir);
        for face in &ir.geometry.faces {
            assert!(index.contains(face.id.as_str(), StandardIndex));
            assert!(index.faces(face.id.as_str(), StandardIndex).is_some());
        }
        assert!(!index.contains("missing:entity#0", StandardIndex));
        assert!(index.faces("missing:entity#0", StandardIndex).is_none());
    }
}
