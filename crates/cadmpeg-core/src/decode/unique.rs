// SPDX-License-Identifier: Apache-2.0
//! One-table indexes that mark every repeated key.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{BuildHasher, Hash};

/// Returns the sole item of `iter`, or `None` when it is empty or yields more than one item.
pub fn exactly_one<T>(mut iter: impl Iterator<Item = T>) -> Option<T> {
    let first = iter.next()?;
    iter.next().is_none().then_some(first)
}

/// Indexes `entries` by key, mapping a key that occurs more than once to `None`.
///
/// A repeated key stays in the table as `None`, so a third occurrence cannot
/// restore it and a caller can tell a repeated key from an absent one. A
/// repeat of an equal value counts too;
/// [`insert_consistent`](crate::collections::insert_consistent) keeps the
/// value while the repeats agree.
pub fn unique_index<K: Eq + Hash, V>(
    entries: impl IntoIterator<Item = (K, V)>,
) -> HashMap<K, Option<V>> {
    let mut table = HashMap::new();
    extend_unique(&mut table, entries);
    table
}

/// [`unique_index`] in key order.
pub fn unique_btree_index<K: Ord, V>(
    entries: impl IntoIterator<Item = (K, V)>,
) -> BTreeMap<K, Option<V>> {
    let mut table = BTreeMap::new();
    extend_unique(&mut table, entries);
    table
}

/// The entries of `entries` whose key occurs exactly once.
pub fn unique_entries<K: Eq + Hash, V, S: BuildHasher + Default>(
    entries: impl IntoIterator<Item = (K, V)>,
) -> HashMap<K, V, S> {
    let mut table = HashMap::<K, Option<V>, S>::default();
    extend_unique(&mut table, entries);
    table
        .into_iter()
        .filter_map(|(key, value)| Some((key, value?)))
        .collect()
}

/// The keys that occur exactly once in `keys`.
pub fn unique_keys<K: Eq + Hash>(keys: impl IntoIterator<Item = K>) -> HashSet<K> {
    unique_index(keys.into_iter().map(|key| (key, ())))
        .into_iter()
        .filter_map(|(key, once)| once.map(|()| key))
        .collect()
}

/// The keys that occur more than once in `keys`.
pub fn repeated_keys<K: Ord>(keys: impl IntoIterator<Item = K>) -> BTreeSet<K> {
    unique_btree_index(keys.into_iter().map(|key| (key, ())))
        .into_iter()
        .filter_map(|(key, once)| once.is_none().then_some(key))
        .collect()
}

/// Adds `entries` to a table that [`unique_index`] describes.
pub fn extend_unique<K, V>(
    table: &mut impl UniqueTable<K, V>,
    entries: impl IntoIterator<Item = (K, V)>,
) {
    for (key, value) in entries {
        insert_unique(table, key, value);
    }
}

/// Adds one entry to a table that [`unique_index`] describes.
pub fn insert_unique<K, V>(table: &mut impl UniqueTable<K, V>, key: K, value: V) {
    table.insert_unique_with(key, || Some(value));
}

/// [`insert_unique`] of a value that is made only for a key that is absent. A
/// key that makes no value is held as a repeated one.
pub fn insert_unique_with<K, V>(
    table: &mut impl UniqueTable<K, V>,
    key: K,
    value: impl FnOnce() -> Option<V>,
) {
    table.insert_unique_with(key, value);
}

/// A map that can hold what [`unique_index`] describes.
pub trait UniqueTable<K, V> {
    /// See [`insert_unique_with`].
    fn insert_unique_with(&mut self, key: K, value: impl FnOnce() -> Option<V>);

    /// See [`insert_agreeing`](crate::collections::insert_agreeing).
    fn insert_agreeing_with(&mut self, key: K, value: V, agrees: impl FnOnce(&V, &V) -> bool);
}

impl<K: Eq + Hash, V, S: BuildHasher> UniqueTable<K, V> for HashMap<K, Option<V>, S> {
    fn insert_agreeing_with(&mut self, key: K, value: V, agrees: impl FnOnce(&V, &V) -> bool) {
        match self.entry(key) {
            std::collections::hash_map::Entry::Vacant(entry) => _ = entry.insert(Some(value)),
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                if entry
                    .get()
                    .as_ref()
                    .is_some_and(|held| !agrees(held, &value))
                {
                    entry.insert(None);
                }
            }
        }
    }

    fn insert_unique_with(&mut self, key: K, value: impl FnOnce() -> Option<V>) {
        self.entry(key)
            .and_modify(|held| *held = None)
            .or_insert_with(value);
    }
}

impl<K: Ord, V> UniqueTable<K, V> for BTreeMap<K, Option<V>> {
    fn insert_agreeing_with(&mut self, key: K, value: V, agrees: impl FnOnce(&V, &V) -> bool) {
        match self.entry(key) {
            std::collections::btree_map::Entry::Vacant(entry) => _ = entry.insert(Some(value)),
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                if entry
                    .get()
                    .as_ref()
                    .is_some_and(|held| !agrees(held, &value))
                {
                    entry.insert(None);
                }
            }
        }
    }

    fn insert_unique_with(&mut self, key: K, value: impl FnOnce() -> Option<V>) {
        self.entry(key)
            .and_modify(|held| *held = None)
            .or_insert_with(value);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeSet, HashMap, HashSet};

    use super::{
        exactly_one, insert_unique_with, repeated_keys, unique_btree_index, unique_entries,
        unique_index, unique_keys,
    };

    #[test]
    fn unique_index_marks_every_repeated_key() {
        let table = unique_index([(1_u32, 2), (1, 3), (1, 4), (2, 5)]);
        assert_eq!(table.len(), 2);
        assert_eq!(table.get(&2), Some(&Some(5)));
        assert_eq!(table.get(&1), Some(&None));
    }

    #[test]
    fn unique_btree_index_preserves_sorted_order_and_marks_repeats() {
        let table = unique_btree_index([(3_u32, "c"), (1, "a"), (2, "b"), (1, "a")]);
        assert_eq!(
            table.into_iter().collect::<Vec<_>>(),
            vec![(1, None), (2, Some("b")), (3, Some("c"))]
        );
    }

    #[test]
    fn a_repeated_key_is_in_neither_the_unique_entries_nor_the_unique_keys() {
        let entries = [(1_u32, 2), (2, 5), (1, 2), (3, 7), (1, 4)];
        let unique: HashMap<_, _> = unique_entries(entries);
        assert_eq!(unique, HashMap::from([(2, 5), (3, 7)]));
        assert_eq!(
            unique_keys(entries.map(|(key, _)| key)),
            HashSet::from([2, 3])
        );
        assert_eq!(
            repeated_keys(entries.map(|(key, _)| key)),
            BTreeSet::from([1])
        );
    }

    #[test]
    fn a_value_is_made_only_for_an_absent_key() {
        let mut table = HashMap::new();
        insert_unique_with(&mut table, 1_u32, || Some(10));
        insert_unique_with(&mut table, 1, || panic!("the key is present"));
        insert_unique_with(&mut table, 2, || None);
        insert_unique_with(&mut table, 2, || Some(20));
        assert_eq!(table, HashMap::from([(1, None), (2, None)]));
    }

    #[test]
    fn exactly_one_accepts_only_single_item() {
        assert_eq!(exactly_one(std::iter::empty::<u32>()), None);
        assert_eq!(exactly_one([7_u32].into_iter()), Some(7));
        assert_eq!(exactly_one([7_u32, 8].into_iter()), None);
    }
}
