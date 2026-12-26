// SPDX-License-Identifier: Apache-2.0
//! Persistent `Arc`-paged copy-on-write ordered maps and arenas.
//!
//! Snapshotting any [`PagedMap`], [`PagedSet`], or [`PagedArena`] is `O(1)`
//! (one [`Arc::clone`]). Mutating `Δ` keys copies only the touched root-to-leaf
//! path (`O(Δ log N)`), avoiding dense `O(N)` arena copies on incremental steps.

use std::sync::Arc;

use super::types::OrderKey;

/// Minimum degree of the internal persistent B-tree (`MAX_KEYS = 2 * B - 1 = 31`).
const B: usize = 16;
const MAX_KEYS: usize = 2 * B - 1;
const MIN_KEYS: usize = B - 1;

#[derive(Debug, Clone)]
enum Node<K, V> {
    Leaf {
        keys: Vec<K>,
        values: Vec<V>,
    },
    Internal {
        keys: Vec<K>,
        values: Vec<V>,
        children: Vec<Arc<Node<K, V>>>,
    },
}

enum InsertOutcome<K, V> {
    Replaced(V),
    Inserted,
    Split {
        median_key: K,
        median_val: V,
        right: Arc<Node<K, V>>,
    },
}

impl<K: Ord + Copy, V: Clone> Node<K, V> {
    fn new_leaf() -> Self {
        Self::Leaf {
            keys: Vec::new(),
            values: Vec::new(),
        }
    }

    fn get(&self, key: &K) -> Option<&V> {
        match self {
            Self::Leaf { keys, values } => keys.binary_search(key).ok().map(|idx| &values[idx]),
            Self::Internal {
                keys,
                values,
                children,
            } => match keys.binary_search(key) {
                Ok(idx) => Some(&values[idx]),
                Err(idx) => children[idx].get(key),
            },
        }
    }

    fn first(&self) -> Option<(K, &V)> {
        match self {
            Self::Leaf { keys, values } => keys.first().copied().zip(values.first()),
            Self::Internal { children, .. } => children.first().and_then(|c| c.first()),
        }
    }

    fn last(&self) -> Option<(K, &V)> {
        match self {
            Self::Leaf { keys, values } => keys.last().copied().zip(values.last()),
            Self::Internal { children, .. } => children.last().and_then(|c| c.last()),
        }
    }

    fn insert(&mut self, key: K, value: V) -> InsertOutcome<K, V> {
        match self {
            Self::Leaf { keys, values } => match keys.binary_search(&key) {
                Ok(idx) => {
                    let old = std::mem::replace(&mut values[idx], value);
                    InsertOutcome::Replaced(old)
                }
                Err(idx) => {
                    keys.insert(idx, key);
                    values.insert(idx, value);
                    if keys.len() <= MAX_KEYS {
                        InsertOutcome::Inserted
                    } else {
                        let mid = keys.len() / 2;
                        let right_keys = keys.split_off(mid + 1);
                        let right_values = values.split_off(mid + 1);
                        if let (Some(median_key), Some(median_val)) = (keys.pop(), values.pop()) {
                            InsertOutcome::Split {
                                median_key,
                                median_val,
                                right: Arc::new(Self::Leaf {
                                    keys: right_keys,
                                    values: right_values,
                                }),
                            }
                        } else {
                            InsertOutcome::Inserted
                        }
                    }
                }
            },
            Self::Internal {
                keys,
                values,
                children,
            } => match keys.binary_search(&key) {
                Ok(idx) => {
                    let old = std::mem::replace(&mut values[idx], value);
                    InsertOutcome::Replaced(old)
                }
                Err(idx) => match Arc::make_mut(&mut children[idx]).insert(key, value) {
                    InsertOutcome::Replaced(old) => InsertOutcome::Replaced(old),
                    InsertOutcome::Inserted => InsertOutcome::Inserted,
                    InsertOutcome::Split {
                        median_key,
                        median_val,
                        right,
                    } => {
                        keys.insert(idx, median_key);
                        values.insert(idx, median_val);
                        children.insert(idx + 1, right);
                        if keys.len() <= MAX_KEYS {
                            InsertOutcome::Inserted
                        } else {
                            let mid = keys.len() / 2;
                            let right_keys = keys.split_off(mid + 1);
                            let right_values = values.split_off(mid + 1);
                            let right_children = children.split_off(mid + 1);
                            if let (Some(up_key), Some(up_val)) = (keys.pop(), values.pop()) {
                                InsertOutcome::Split {
                                    median_key: up_key,
                                    median_val: up_val,
                                    right: Arc::new(Self::Internal {
                                        keys: right_keys,
                                        values: right_values,
                                        children: right_children,
                                    }),
                                }
                            } else {
                                InsertOutcome::Inserted
                            }
                        }
                    }
                },
            },
        }
    }

    fn key_len(&self) -> usize {
        match self {
            Self::Leaf { keys, .. } | Self::Internal { keys, .. } => keys.len(),
        }
    }

    fn remove_min(&mut self) -> (K, V) {
        match self {
            Self::Leaf { keys, values } => (keys.remove(0), values.remove(0)),
            Self::Internal { children, .. } => {
                let res = Arc::make_mut(&mut children[0]).remove_min();
                self.rebalance_child(0);
                res
            }
        }
    }

    fn remove(&mut self, key: &K) -> Option<V> {
        match self {
            Self::Leaf { keys, values } => match keys.binary_search(key) {
                Ok(idx) => {
                    keys.remove(idx);
                    Some(values.remove(idx))
                }
                Err(_) => None,
            },
            Self::Internal {
                keys,
                values,
                children,
            } => match keys.binary_search(key) {
                Ok(idx) => {
                    let (succ_k, succ_v) = Arc::make_mut(&mut children[idx + 1]).remove_min();
                    keys[idx] = succ_k;
                    let old = std::mem::replace(&mut values[idx], succ_v);
                    self.rebalance_child(idx + 1);
                    Some(old)
                }
                Err(idx) => {
                    let removed = Arc::make_mut(&mut children[idx]).remove(key)?;
                    self.rebalance_child(idx);
                    Some(removed)
                }
            },
        }
    }

    fn rebalance_child(&mut self, idx: usize) {
        let Self::Internal {
            keys,
            values,
            children,
        } = self
        else {
            return;
        };
        if children[idx].key_len() >= MIN_KEYS {
            return;
        }
        // Try borrowing from left sibling.
        if idx > 0 && children[idx - 1].key_len() > MIN_KEYS {
            let sep_k = keys[idx - 1];
            let sep_v = values[idx - 1].clone();
            let borrowed = match Arc::make_mut(&mut children[idx - 1]) {
                Self::Leaf {
                    keys: lkeys,
                    values: lvals,
                } => lkeys.pop().zip(lvals.pop()).map(|(k, v)| (k, v, None)),
                Self::Internal {
                    keys: lkeys,
                    values: lvals,
                    children: lch,
                } => lkeys
                    .pop()
                    .zip(lvals.pop())
                    .zip(lch.pop())
                    .map(|((k, v), c)| (k, v, Some(c))),
            };
            let Some((borrowed_k, borrowed_v, borrowed_child)) = borrowed else {
                return;
            };
            keys[idx - 1] = borrowed_k;
            values[idx - 1] = borrowed_v;
            match Arc::make_mut(&mut children[idx]) {
                Self::Leaf {
                    keys: ckeys,
                    values: cvals,
                } => {
                    ckeys.insert(0, sep_k);
                    cvals.insert(0, sep_v);
                }
                Self::Internal {
                    keys: ckeys,
                    values: cvals,
                    children: cch,
                } => {
                    ckeys.insert(0, sep_k);
                    cvals.insert(0, sep_v);
                    if let Some(ch) = borrowed_child {
                        cch.insert(0, ch);
                    }
                }
            }
            return;
        }
        // Try borrowing from right sibling.
        if idx + 1 < children.len() && children[idx + 1].key_len() > MIN_KEYS {
            let sep_k = keys[idx];
            let sep_v = values[idx].clone();
            let (borrowed_k, borrowed_v, borrowed_child) =
                match Arc::make_mut(&mut children[idx + 1]) {
                    Self::Leaf {
                        keys: rkeys,
                        values: rvals,
                    } => (rkeys.remove(0), rvals.remove(0), None),
                    Self::Internal {
                        keys: rkeys,
                        values: rvals,
                        children: rch,
                    } => (rkeys.remove(0), rvals.remove(0), Some(rch.remove(0))),
                };
            keys[idx] = borrowed_k;
            values[idx] = borrowed_v;
            match Arc::make_mut(&mut children[idx]) {
                Self::Leaf {
                    keys: ckeys,
                    values: cvals,
                } => {
                    ckeys.push(sep_k);
                    cvals.push(sep_v);
                }
                Self::Internal {
                    keys: ckeys,
                    values: cvals,
                    children: cch,
                } => {
                    ckeys.push(sep_k);
                    cvals.push(sep_v);
                    if let Some(ch) = borrowed_child {
                        cch.push(ch);
                    }
                }
            }
            return;
        }
        // Merge with a sibling.
        let left_idx = if idx > 0 { idx - 1 } else { idx };
        let sep_k = keys.remove(left_idx);
        let sep_v = values.remove(left_idx);
        let right_arc = children.remove(left_idx + 1);
        let right_node = match Arc::try_unwrap(right_arc) {
            Ok(node) => node,
            Err(shared) => (*shared).clone(),
        };
        match (Arc::make_mut(&mut children[left_idx]), right_node) {
            (
                Self::Leaf {
                    keys: lkeys,
                    values: lvals,
                },
                Self::Leaf {
                    keys: rkeys,
                    values: rvals,
                },
            ) => {
                lkeys.push(sep_k);
                lvals.push(sep_v);
                lkeys.extend(rkeys);
                lvals.extend(rvals);
            }
            (
                Self::Internal {
                    keys: lkeys,
                    values: lvals,
                    children: lch,
                },
                Self::Internal {
                    keys: rkeys,
                    values: rvals,
                    children: rch,
                },
            ) => {
                lkeys.push(sep_k);
                lvals.push(sep_v);
                lkeys.extend(rkeys);
                lvals.extend(rvals);
                lch.extend(rch);
            }
            _ => {}
        }
    }

    fn collect_into<'a>(&'a self, out: &mut Vec<(K, &'a V)>) {
        match self {
            Self::Leaf { keys, values } => {
                for (&k, v) in keys.iter().zip(values.iter()) {
                    out.push((k, v));
                }
            }
            Self::Internal {
                keys,
                values,
                children,
            } => {
                for i in 0..keys.len() {
                    children[i].collect_into(out);
                    out.push((keys[i], &values[i]));
                }
                if let Some(last) = children.last() {
                    last.collect_into(out);
                }
            }
        }
    }

    fn visit(&self, f: &mut impl FnMut(K, &V)) {
        match self {
            Self::Leaf { keys, values } => {
                for (&k, v) in keys.iter().zip(values.iter()) {
                    f(k, v);
                }
            }
            Self::Internal {
                keys,
                values,
                children,
            } => {
                for i in 0..keys.len() {
                    children[i].visit(f);
                    f(keys[i], &values[i]);
                }
                if let Some(last) = children.last() {
                    last.visit(f);
                }
            }
        }
    }
}

/// Persistent `Arc`-paged ordered map with `O(1)` clone and `O(log N)` `CoW` mutation.
#[derive(Debug)]
pub(crate) struct PagedMap<K, V> {
    root: Option<Arc<Node<K, V>>>,
    len: usize,
}

impl<K, V> Clone for PagedMap<K, V> {
    #[inline]
    fn clone(&self) -> Self {
        Self {
            root: self.root.clone(),
            len: self.len,
        }
    }
}

impl<K, V> Default for PagedMap<K, V> {
    fn default() -> Self {
        Self { root: None, len: 0 }
    }
}

impl<K: Ord + Copy, V: Clone> PagedMap<K, V> {
    #[must_use]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    #[must_use]
    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    #[must_use]
    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[must_use]
    #[inline]
    pub(crate) fn get(&self, key: &K) -> Option<&V> {
        self.root.as_deref()?.get(key)
    }

    #[must_use]
    #[inline]
    pub(crate) fn contains_key(&self, key: &K) -> bool {
        self.get(key).is_some()
    }

    #[must_use]
    pub(crate) fn first(&self) -> Option<(K, &V)> {
        self.root.as_deref()?.first()
    }

    #[must_use]
    #[allow(dead_code)]
    pub(crate) fn last(&self) -> Option<(K, &V)> {
        self.root.as_deref()?.last()
    }

    pub(crate) fn insert(&mut self, key: K, value: V) -> Option<V> {
        let root_arc = self.root.get_or_insert_with(|| Arc::new(Node::new_leaf()));
        match Arc::make_mut(root_arc).insert(key, value) {
            InsertOutcome::Replaced(old) => Some(old),
            InsertOutcome::Inserted => {
                self.len += 1;
                None
            }
            InsertOutcome::Split {
                median_key,
                median_val,
                right,
            } => {
                if let Some(left) = self.root.take() {
                    self.root = Some(Arc::new(Node::Internal {
                        keys: vec![median_key],
                        values: vec![median_val],
                        children: vec![left, right],
                    }));
                }
                self.len += 1;
                None
            }
        }
    }

    pub(crate) fn remove(&mut self, key: &K) -> Option<V> {
        let root_arc = self.root.as_mut()?;
        let removed = Arc::make_mut(root_arc).remove(key)?;
        self.len -= 1;
        let collapse_to = match self.root.as_deref() {
            Some(Node::Leaf { keys, .. }) if keys.is_empty() => Some(None),
            Some(Node::Internal { keys, children, .. }) if keys.is_empty() => {
                Some(children.first().cloned())
            }
            _ => None,
        };
        if let Some(next_root) = collapse_to {
            self.root = next_root;
        }
        Some(removed)
    }

    pub(crate) fn clear(&mut self) {
        self.root = None;
        self.len = 0;
    }

    pub(crate) fn iter(&self) -> PagedMapIter<'_, K, V> {
        let mut stack = Vec::new();
        if let Some(root) = self.root.as_deref() {
            Self::push_leftmost(&mut stack, root);
        }
        PagedMapIter { stack }
    }

    fn push_leftmost<'a>(stack: &mut Vec<(&'a Node<K, V>, usize)>, mut node: &'a Node<K, V>) {
        loop {
            stack.push((node, 0));
            match node {
                Node::Leaf { .. } => break,
                Node::Internal { children, .. } => {
                    if let Some(first) = children.first() {
                        node = first;
                    } else {
                        break;
                    }
                }
            }
        }
    }

    pub(crate) fn visit(&self, mut f: impl FnMut(K, &V)) {
        if let Some(root) = self.root.as_deref() {
            root.visit(&mut f);
        }
    }

    #[allow(dead_code)]
    pub(crate) fn to_entries(&self) -> Vec<(K, &V)> {
        let mut out = Vec::with_capacity(self.len);
        if let Some(root) = self.root.as_deref() {
            root.collect_into(&mut out);
        }
        out
    }
}

/// Ordered in-order iterator over a [`PagedMap`].
pub(crate) struct PagedMapIter<'a, K, V> {
    stack: Vec<(&'a Node<K, V>, usize)>,
}

impl<'a, K: Ord + Copy, V: Clone> Iterator for PagedMapIter<'a, K, V> {
    type Item = (K, &'a V);

    fn next(&mut self) -> Option<Self::Item> {
        while let Some((node, idx)) = self.stack.pop() {
            match node {
                Node::Leaf { keys, values } => {
                    if idx < keys.len() {
                        if idx + 1 < keys.len() {
                            self.stack.push((node, idx + 1));
                        }
                        return Some((keys[idx], &values[idx]));
                    }
                }
                Node::Internal {
                    keys,
                    values,
                    children,
                } => {
                    if idx < keys.len() {
                        self.stack.push((node, idx + 1));
                        if let Some(right_child) = children.get(idx + 1) {
                            PagedMap::push_leftmost(&mut self.stack, right_child);
                        }
                        return Some((keys[idx], &values[idx]));
                    }
                }
            }
        }
        None
    }
}

/// Persistent `Arc`-paged ordered set with `O(1)` clone.
#[derive(Debug)]
pub(crate) struct PagedSet<K> {
    map: PagedMap<K, ()>,
}

impl<K> Clone for PagedSet<K> {
    #[inline]
    fn clone(&self) -> Self {
        Self {
            map: self.map.clone(),
        }
    }
}

impl<K> Default for PagedSet<K> {
    fn default() -> Self {
        Self {
            map: PagedMap::default(),
        }
    }
}

impl<K: Ord + Copy> PagedSet<K> {
    #[must_use]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    #[must_use]
    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.map.len()
    }

    #[must_use]
    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    #[must_use]
    #[inline]
    pub(crate) fn contains(&self, key: &K) -> bool {
        self.map.contains_key(key)
    }

    #[must_use]
    pub(crate) fn first(&self) -> Option<K> {
        self.map.first().map(|(k, ())| k)
    }

    #[must_use]
    pub(crate) fn last(&self) -> Option<K> {
        self.map.last().map(|(k, ())| k)
    }

    pub(crate) fn insert(&mut self, key: K) -> bool {
        self.map.insert(key, ()).is_none()
    }

    pub(crate) fn remove(&mut self, key: &K) -> bool {
        self.map.remove(key).is_some()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = K> + '_ {
        self.map.iter().map(|(k, ())| k)
    }
}

/// Persistent `Arc`-paged output arena keyed by canonical [`OrderKey`].
///
/// Cloning is `O(1)`. Incremental steps update only dirty keys without
/// allocating dense `Vec<T>` buffers across untouched rows.
#[derive(Debug)]
pub struct PagedArena<T> {
    map: PagedMap<OrderKey, Arc<T>>,
}

impl<T> Clone for PagedArena<T> {
    #[inline]
    fn clone(&self) -> Self {
        Self {
            map: self.map.clone(),
        }
    }
}

impl<T> Default for PagedArena<T> {
    fn default() -> Self {
        Self {
            map: PagedMap::default(),
        }
    }
}

impl<T> PagedArena<T> {
    /// Empty persistent arena.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of rows currently in the arena.
    #[must_use]
    #[inline]
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// Whether the arena holds no rows.
    #[must_use]
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Look up the row emitted at `key`.
    #[must_use]
    pub fn get(&self, key: OrderKey) -> Option<&Arc<T>> {
        self.map.get(&key)
    }

    /// Iterate over `(OrderKey, &Arc<T>)` pairs in canonical baseline order.
    pub fn iter(&self) -> impl Iterator<Item = (OrderKey, &Arc<T>)> + '_ {
        self.map.iter()
    }

    /// Iterate over rows in canonical baseline order.
    pub fn values(&self) -> impl Iterator<Item = &Arc<T>> + '_ {
        self.map.iter().map(|(_, v)| v)
    }

    pub(crate) fn insert(&mut self, key: OrderKey, value: Arc<T>) -> Option<Arc<T>> {
        self.map.insert(key, value)
    }

    pub(crate) fn remove(&mut self, key: OrderKey) -> Option<Arc<T>> {
        self.map.remove(&key)
    }

    #[allow(dead_code)]
    pub(crate) fn clear(&mut self) {
        self.map.clear();
    }
}

impl<T: Clone> PagedArena<T> {
    /// Materialize a dense `Vec<T>` in canonical baseline order (for test
    /// oracle comparison or whole-graph export).
    #[must_use]
    pub fn to_vec(&self) -> Vec<T> {
        let mut out = Vec::with_capacity(self.map.len());
        self.map.visit(|_, v| out.push((**v).clone()));
        out
    }
}
