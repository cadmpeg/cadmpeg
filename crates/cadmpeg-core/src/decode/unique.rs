// SPDX-License-Identifier: Apache-2.0
//! One-table indexes that mark every repeated key.

use std::collections::{BTreeMap, HashMap};
use std::hash::{BuildHasher, Hash};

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

/// Adds `entries` to a table that [`unique_index`] describes, whose hasher
/// the caller selects.
pub fn extend_unique<K: Eq + Hash, V, S: BuildHasher>(
    table: &mut HashMap<K, Option<V>, S>,
    entries: impl IntoIterator<Item = (K, V)>,
) {
    for (key, value) in entries {
        insert_unique(table, key, value);
    }
}

/// Inserts `(key, Some(value))` into `table`, or clears `key` to `None` when
/// `key` is already present.
pub fn insert_unique<K: Eq + Hash, V, S: BuildHasher>(
    table: &mut HashMap<K, Option<V>, S>,
    key: K,
    value: V,
) {
    insert_unique_option(table, key, Some(value));
}

/// Inserts `(key, Some(value()))` into `table` when `key` is absent, or clears
/// `key` to `None` without calling `value` when `key` is already present.
pub fn insert_unique_with<K: Eq + Hash, V, S: BuildHasher>(
    table: &mut HashMap<K, Option<V>, S>,
    key: K,
    value: impl FnOnce() -> V,
) {
    table
        .entry(key)
        .and_modify(|held| *held = None)
        .or_insert_with(|| Some(value()));
}

/// Inserts `(key, value)` into `table` when `key` is absent, or clears `key`
/// to `None` when `key` is already present.
pub fn insert_unique_option<K: Eq + Hash, V, S: BuildHasher>(
    table: &mut HashMap<K, Option<V>, S>,
    key: K,
    value: Option<V>,
) {
    table
        .entry(key)
        .and_modify(|held| *held = None)
        .or_insert(value);
}

/// Ordered counterpart of [`unique_index`] backed by [`BTreeMap`].
pub fn unique_btree_index<K: Ord, V>(
    entries: impl IntoIterator<Item = (K, V)>,
) -> BTreeMap<K, Option<V>> {
    let mut table = BTreeMap::new();
    for (key, value) in entries {
        insert_unique_btree(&mut table, key, value);
    }
    table
}

/// Inserts `(key, Some(value))` into an ordered unique index, or clears `key`
/// to `None` when `key` is already present.
pub fn insert_unique_btree<K: Ord, V>(table: &mut BTreeMap<K, Option<V>>, key: K, value: V) {
    insert_unique_btree_option(table, key, Some(value));
}

/// Inserts `(key, Some(value()))` into an ordered unique index when `key` is
/// absent, or clears `key` to `None` without calling `value` when `key` is
/// already present.
pub fn insert_unique_btree_with<K: Ord, V>(
    table: &mut BTreeMap<K, Option<V>>,
    key: K,
    value: impl FnOnce() -> V,
) {
    table
        .entry(key)
        .and_modify(|held| *held = None)
        .or_insert_with(|| Some(value()));
}

/// Inserts `(key, value)` into an ordered unique index when `key` is absent,
/// or clears `key` to `None` when `key` is already present.
pub fn insert_unique_btree_option<K: Ord, V>(
    table: &mut BTreeMap<K, Option<V>>,
    key: K,
    value: Option<V>,
) {
    table
        .entry(key)
        .and_modify(|held| *held = None)
        .or_insert(value);
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};

    use super::{
        insert_unique_btree_option, insert_unique_btree_with, insert_unique_option,
        insert_unique_with, unique_btree_index, unique_index,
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
    fn unique_insert_helpers_handle_lazy_and_optional_entries() {
        let mut map = HashMap::new();
        let mut calls = 0;
        insert_unique_with(&mut map, 1_u32, || {
            calls += 1;
            10
        });
        insert_unique_with(&mut map, 1_u32, || {
            calls += 1;
            20
        });
        assert_eq!(calls, 1);
        assert_eq!(map.get(&1), Some(&None));

        insert_unique_option(&mut map, 2_u32, None);
        insert_unique_option(&mut map, 3_u32, Some(30));
        insert_unique_option(&mut map, 3_u32, None);
        assert_eq!(map.get(&2), Some(&None));
        assert_eq!(map.get(&3), Some(&None));

        let mut btree = BTreeMap::new();
        let mut btree_calls = 0;
        insert_unique_btree_with(&mut btree, 1_u32, || {
            btree_calls += 1;
            10
        });
        insert_unique_btree_with(&mut btree, 1_u32, || {
            btree_calls += 1;
            20
        });
        assert_eq!(btree_calls, 1);
        assert_eq!(btree.get(&1), Some(&None));

        insert_unique_btree_option(&mut btree, 2_u32, Some(20));
        insert_unique_btree_option(&mut btree, 2_u32, Some(20));
        assert_eq!(btree.get(&2), Some(&None));
    }
}
