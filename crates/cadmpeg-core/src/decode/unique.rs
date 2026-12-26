// SPDX-License-Identifier: Apache-2.0
//! One-table indexes that mark every repeated key.

use std::collections::HashMap;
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
        table
            .entry(key)
            .and_modify(|held| *held = None)
            .or_insert(Some(value));
    }
}

#[cfg(test)]
mod tests {
    use super::unique_index;

    #[test]
    fn unique_index_marks_every_repeated_key() {
        let table = unique_index([(1_u32, 2), (1, 3), (1, 4), (2, 5)]);
        assert_eq!(table.len(), 2);
        assert_eq!(table.get(&2), Some(&Some(5)));
        assert_eq!(table.get(&1), Some(&None));
    }
}
