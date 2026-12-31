// SPDX-License-Identifier: Apache-2.0
//! Maps that hold a key's value only while the source states it without
//! conflict, and the epochs of reusable mark tables.

use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::hash::{BuildHasher, Hash};

use crate::decode::UniqueTable;

/// Keeps `value` for `key` while each insert for the key states an equal
/// option. Any differing value (including `None` against `Some`, or `Some`
/// against `None`) leaves the key with `None`.
pub fn insert_consistent_option<K, V: PartialEq>(
    table: &mut impl UniqueTable<K, V>,
    key: K,
    value: Option<V>,
) {
    insert_agreeing_option(table, key, value, PartialEq::eq);
}

/// [`insert_agreeing`] of a value that a source can leave unstated. An
/// unstated value agrees with none, so it leaves the key with `None`.
pub fn insert_agreeing_option<K, V>(
    table: &mut impl UniqueTable<K, V>,
    key: K,
    value: Option<V>,
    agrees: impl FnOnce(&V, &V) -> bool,
) {
    match value {
        Some(value) => insert_agreeing(table, key, value, agrees),
        None => table.insert_unique_with(key, || None),
    }
}

/// Keeps the first value of `key` while each later value agrees with it. A
/// value that does not agree leaves the key with `None`.
pub fn insert_agreeing<K, V>(
    table: &mut impl UniqueTable<K, V>,
    key: K,
    value: V,
    agrees: impl FnOnce(&V, &V) -> bool,
) {
    table.insert_agreeing_with(key, value, agrees);
}

/// [`insert_agreeing`] of equal values.
/// [`unique_index`](crate::decode::unique_index) gives an equal repeat `None`
/// too.
pub fn insert_consistent<K, V: PartialEq>(table: &mut impl UniqueTable<K, V>, key: K, value: V) {
    insert_agreeing(table, key, value, PartialEq::eq);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_consistent_option_poisons_on_any_disagreement() {
        let mut map = HashMap::new();
        insert_consistent_option(&mut map, "same", Some(1));
        insert_consistent_option(&mut map, "same", Some(1));
        assert_eq!(map["same"], Some(1));

        insert_consistent_option(&mut map, "diff", Some(1));
        insert_consistent_option(&mut map, "diff", Some(2));
        assert_eq!(map["diff"], None);

        insert_consistent_option(&mut map, "some_then_none", Some(1));
        insert_consistent_option(&mut map, "some_then_none", None);
        assert_eq!(map["some_then_none"], None);

        insert_consistent_option(&mut map, "none_then_some", None);
        insert_consistent_option(&mut map, "none_then_some", Some(1));
        assert_eq!(map["none_then_some"], None);

        insert_consistent_option(&mut map, "both_none", None::<i32>);
        insert_consistent_option(&mut map, "both_none", None);
        assert_eq!(map["both_none"], None);

        insert_consistent(&mut map, "plain", 7);
        insert_consistent(&mut map, "plain", 7);
        assert_eq!(map["plain"], Some(7));
        insert_consistent(&mut map, "plain", 8);
        assert_eq!(map["plain"], None);
    }

    #[test]
    fn an_agreeing_value_keeps_the_first_one_until_one_disagrees() {
        let near = |first: &f64, next: &f64| (first - next).abs() < 0.5;
        let mut map = std::collections::BTreeMap::new();
        for value in [1.0, 1.2] {
            insert_agreeing(&mut map, "key", value, near);
        }
        assert_eq!(map["key"], Some(1.0));
        insert_agreeing(&mut map, "key", 2.0, near);
        insert_agreeing(&mut map, "key", 1.0, near);
        assert_eq!(map["key"], None);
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
