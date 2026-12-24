// SPDX-License-Identifier: Apache-2.0
//! The maps of the archive walk, which a speculative read saves and gives back.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Arc;

/// A map whose clones share their entries.
///
/// The entries are in layers. A clone shares every layer, and the first write after it opens a new
/// layer in place of a copy of the map. A layer has more than twice the entries of the next one, so
/// a map of `n` entries has at most about `log2(n)` layers. A write that ends this joins the last
/// layers, so new entries are copied a few times each and not once for each write.
#[derive(Clone, Debug)]
pub(crate) struct LayeredMap<K, V> {
    /// The oldest layer first. The entry of a later layer hides that of an earlier one.
    layers: Arc<Vec<Arc<HashMap<K, V>>>>,
}

impl<K, V> Default for LayeredMap<K, V> {
    fn default() -> Self {
        Self {
            layers: Arc::default(),
        }
    }
}

impl<K, V> From<HashMap<K, V>> for LayeredMap<K, V> {
    fn from(entries: HashMap<K, V>) -> Self {
        Self {
            layers: Arc::new(vec![Arc::new(entries)]),
        }
    }
}

impl<K: Copy + Eq + Hash, V> LayeredMap<K, V> {
    pub(crate) fn get(&self, key: &K) -> Option<&V> {
        self.layers.iter().rev().find_map(|layer| layer.get(key))
    }

    pub(crate) fn contains_key(&self, key: &K) -> bool {
        self.get(key).is_some()
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.layers.iter().all(|layer| layer.is_empty())
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.iter().count()
    }

    /// Every entry once, in no order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.layers.iter().enumerate().flat_map(|(at, layer)| {
            let later = self.layers.get(at + 1..).unwrap_or_default();
            layer
                .iter()
                .filter(move |(key, _)| !later.iter().any(|layer| layer.contains_key(key)))
        })
    }
}

impl<K: Copy + Eq + Hash, V: Clone> LayeredMap<K, V> {
    pub(crate) fn insert(&mut self, key: K, value: V) {
        // A layer that a clone shares is not unique, so it is never written to.
        let layers = Arc::make_mut(&mut self.layers);
        if let Some(own) = layers.last_mut().and_then(Arc::get_mut) {
            own.insert(key, value);
        } else {
            layers.push(Arc::new(HashMap::from([(key, value)])));
        }
        settle(layers);
    }

    /// Changes the value of `key`, which is the default value where the map has none.
    pub(crate) fn update(&mut self, key: K, change: impl FnOnce(&mut V))
    where
        V: Default,
    {
        let own = Arc::get_mut(&mut self.layers)
            .and_then(|layers| layers.last_mut())
            .and_then(Arc::get_mut)
            .and_then(|layer| layer.get_mut(&key));
        if let Some(value) = own {
            change(value);
            return;
        }
        let mut value = self.get(&key).cloned().unwrap_or_default();
        change(&mut value);
        self.insert(key, value);
    }

    /// Gives every entry the key that `rekey` makes of its own.
    pub(crate) fn rekey(&mut self, rekey: impl Fn(K) -> K) {
        let entries = std::mem::take(self).into_map();
        *self = entries
            .into_iter()
            .map(|(key, value)| (rekey(key), value))
            .collect::<HashMap<_, _>>()
            .into();
    }

    pub(crate) fn into_map(self) -> HashMap<K, V> {
        let mut layers = Arc::unwrap_or_clone(self.layers).into_iter();
        let mut entries = layers.next().map(Arc::unwrap_or_clone).unwrap_or_default();
        for layer in layers {
            entries.extend(Arc::unwrap_or_clone(layer));
        }
        entries
    }
}

/// Joins the last layers until each layer has more than twice the entries of the next one.
fn settle<K: Copy + Eq + Hash, V: Clone>(layers: &mut Vec<Arc<HashMap<K, V>>>) {
    while let [.., below, last] = layers.as_slice() {
        if below.len() / 2 > last.len() {
            break;
        }
        let Some(last) = layers.pop() else {
            break;
        };
        let Some(below) = layers.pop() else {
            break;
        };
        let mut joined = Arc::unwrap_or_clone(below);
        joined.extend(Arc::unwrap_or_clone(last));
        layers.push(Arc::new(joined));
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::HashMap;

    use super::LayeredMap;

    #[test]
    fn a_clone_keeps_its_entries_when_the_map_goes_on() {
        let mut map = LayeredMap::default();
        let mut plain = HashMap::new();
        let mut kept = Vec::new();
        for step in 0..200_usize {
            let key = step * 7 % 61;
            map.insert(key, step);
            plain.insert(key, step);
            if step % 3 == 0 {
                kept.push((map.clone(), plain.clone()));
            }
        }
        kept.push((map, plain));
        for (map, plain) in kept {
            assert_eq!(map.iter().count(), plain.len());
            for key in 0..61 {
                assert_eq!(map.get(&key), plain.get(&key));
                assert_eq!(map.contains_key(&key), plain.contains_key(&key));
            }
            assert_eq!(map.into_map(), plain);
        }
    }

    #[test]
    fn a_map_that_goes_back_to_a_clone_takes_other_entries() {
        let mut map = LayeredMap::from(HashMap::from([(1_u32, vec![1])]));
        let kept = map.clone();
        map.update(1, |list| list.push(2));
        map.insert(2, vec![3]);
        assert_eq!(map.get(&1), Some(&vec![1, 2]));
        map = kept;
        assert_eq!(map.get(&1), Some(&vec![1]));
        assert!(!map.contains_key(&2));
        map.update(4, |list| list.push(5));
        map.rekey(|key| if key == 4 { 6 } else { key });
        assert_eq!(map.into_map(), HashMap::from([(1, vec![1]), (6, vec![5])]));
    }

    #[test]
    fn a_write_after_each_clone_copies_few_entries() {
        thread_local! {
            static COPIES: Cell<usize> = const { Cell::new(0) };
        }
        struct Counted;
        impl Clone for Counted {
            fn clone(&self) -> Self {
                COPIES.set(COPIES.get() + 1);
                Self
            }
        }
        const ENTRIES: usize = 4096;
        let mut map = LayeredMap::default();
        for key in 0..ENTRIES {
            let kept = map.clone();
            map.insert(key, Counted);
            drop(kept);
        }
        // A copy of the map for each write would be about eight million.
        assert!(COPIES.get() <= ENTRIES * 24, "{}", COPIES.get());
        assert_eq!(map.into_map().len(), ENTRIES);
    }
}
