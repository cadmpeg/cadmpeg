// SPDX-License-Identifier: Apache-2.0
//! Maps that hold a key's value only while the source states it without
//! conflict.

use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::hash::{BuildHasher, Hash};

/// The value of each key, or `None` when the key repeats.
pub fn unique_values<K: Eq + Hash, V>(
    pairs: impl IntoIterator<Item = (K, V)>,
) -> HashMap<K, Option<V>> {
    let mut values = HashMap::new();
    for (key, value) in pairs {
        values
            .entry(key)
            .and_modify(|held| *held = None)
            .or_insert(Some(value));
    }
    values
}

/// Keeps `value` for `key` while each insert for the key states an equal
/// value. A different value leaves the key with `None`.
pub fn insert_consistent<K: Eq + Hash, V: PartialEq, S: BuildHasher>(
    map: &mut HashMap<K, Option<V>, S>,
    key: K,
    value: V,
) {
    match map.entry(key) {
        Entry::Vacant(entry) => {
            entry.insert(Some(value));
        }
        Entry::Occupied(mut entry) => {
            if entry.get().as_ref().is_some_and(|held| *held != value) {
                entry.insert(None);
            }
        }
    }
}
