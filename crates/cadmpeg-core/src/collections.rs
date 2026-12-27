// SPDX-License-Identifier: Apache-2.0
//! Maps that hold a key's value only while the source states it without
//! conflict, and the epochs of reusable mark tables.

use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::hash::{BuildHasher, Hash};

/// Keeps `value` for `key` while each insert for the key states an equal
/// value. A different value leaves the key with `None`.
/// [`unique_index`](crate::decode::unique_index) gives an equal repeat `None`
/// too.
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

/// The first value that a source states for a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstStated<V> {
    /// The value that the source states first.
    pub value: V,
    /// Whether the source states a different value for the key later.
    pub contested: bool,
}

/// Keeps the first value for `key` and marks it when `value` differs from it.
/// [`insert_consistent`] is for a key that has no reading once its values
/// differ.
pub fn insert_first<K: Eq + Hash, V: PartialEq, S: BuildHasher>(
    map: &mut HashMap<K, FirstStated<V>, S>,
    key: K,
    value: V,
) {
    match map.entry(key) {
        Entry::Vacant(entry) => {
            entry.insert(FirstStated {
                value,
                contested: false,
            });
        }
        Entry::Occupied(mut entry) => {
            let held = entry.get_mut();
            held.contested |= held.value != value;
        }
    }
}

/// Starts the next epoch of a mark table, in which a slot is marked when it
/// holds `epoch`. The marks are reset only when the counter wraps.
#[inline]
pub fn next_epoch(epoch: &mut u32, marks: &mut [u32]) {
    if let Some(next) = epoch.checked_add(1) {
        *epoch = next;
    } else {
        marks.fill(0);
        *epoch = 1;
    }
}
