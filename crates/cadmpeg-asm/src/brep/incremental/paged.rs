// SPDX-License-Identifier: Apache-2.0
//! Persistent `Arc`-paged copy-on-write ordered maps and arenas.
//!
//! Snapshotting any [`PagedMap`], [`PagedSet`], or [`PagedArena`] is `O(1)`
//! (one [`Arc::clone`]). Mutating `Δ` keys copies only the touched root-to-leaf
//! path (`O(Δ log N)`), avoiding dense `O(N)` arena copies on incremental steps.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::sync::Arc;

use cadmpeg_core::decode::index_from_u32;

use super::types::OrderKey;

/// Leaf chunk width in slots (`64` slots per leaf bitmask).
const SLOT_LEAF_BITS: usize = 6;
const SLOT_LEAF_LEN: usize = 1 << SLOT_LEAF_BITS;
const SLOT_LEAF_MASK: usize = SLOT_LEAF_LEN - 1;

/// Super-chunk width in leaves (`64` leaves = `4,096` slots per super-chunk).
const SLOT_SUPER_BITS: usize = 6;
const SLOT_SUPER_LEN: usize = 1 << SLOT_SUPER_BITS;
const SLOT_SUPER_MASK: usize = SLOT_SUPER_LEN - 1;
const SLOT_SUPER_SHIFT: usize = SLOT_LEAF_BITS + SLOT_SUPER_BITS;
const SLOT_SUPER_SPAN: usize = SLOT_LEAF_LEN * SLOT_SUPER_LEN;

/// Maximum dense slot index stored in the 2-level `CoW` radix array (`4,194,304`
/// = `1,024` super-chunks). Negative slots and slots `>= MAX_DENSE_SLOT` fall
/// back transparently to an ordered overflow [`PagedMap`] / [`PagedSet`].
// resource-cap: MAX_DENSE_SLOT = N
pub(crate) const MAX_DENSE_SLOT: usize = 1024 * SLOT_SUPER_SPAN;

#[inline]
fn dense_slot_index(slot: i64) -> Option<usize> {
    let idx = usize::try_from(slot).ok()?;
    (idx < MAX_DENSE_SLOT).then_some(idx)
}

#[inline]
fn slot_from_dense(idx: usize) -> i64 {
    i64::try_from(idx).unwrap_or(0)
}

#[inline]
fn bit_for(idx: usize) -> Option<u64> {
    let shift = u32::try_from(idx).ok()?;
    1_u64.checked_shl(shift)
}

#[inline]
fn pop_lowest_bit(bits: &mut u64) -> Option<(usize, u64)> {
    if *bits == 0 {
        return None;
    }
    let tz = bits.trailing_zeros();
    let bit = 1_u64.checked_shl(tz)?;
    *bits &= !bit;
    Some((index_from_u32(tz), bit))
}

#[inline]
fn rank_in_mask(present: u64, bit_idx: usize) -> usize {
    let masked = match bit_for(bit_idx) {
        Some(bit) => present & bit.abs_diff(1_u64),
        None => present,
    };
    index_from_u32(masked.count_ones())
}

/// Minimum degree of the internal persistent B-tree (`MAX_KEYS = 2 * B - 1 = 31`).
const B: usize = 16;
// resource-cap: MAX_KEYS = N
const MAX_KEYS: usize = 2 * B - 1;
const MIN_KEYS: usize = B - 1;
const NODE_SPLIT_DIV: usize = MAX_KEYS + 1;

/// Partition `total` keys across `parts = ceil((total + 1) / NODE_SPLIT_DIV)`
/// balanced nodes separated by `seps = parts - 1` promoted keys.
///
/// Writing `total = q * d + r` (`0 <= r < d`) gives
/// `ceil((total + 1) / d) = q + 1`, avoiding `total + 1` overflow near `usize::MAX`.
#[inline]
fn split_layout(total: usize) -> Option<(usize, usize, usize, usize)> {
    let seps = total.checked_div(NODE_SPLIT_DIV)?;
    let parts = seps.checked_add(1_usize)?;
    let payload = total.checked_sub(seps)?;
    let base = payload.checked_div(parts)?;
    let rem = payload.checked_rem(parts)?;
    Some((parts, seps, base, rem))
}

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

struct SplitResult<K, V> {
    up_keys: Vec<K>,
    up_vals: Vec<V>,
    rights: Vec<Arc<Node<K, V>>>,
}

struct InternalSplit<K, V> {
    keys: Vec<K>,
    values: Vec<V>,
    children: Vec<Arc<Node<K, V>>>,
    split: SplitResult<K, V>,
}

struct Promoted<K, V> {
    key: K,
    val: V,
    right: Arc<Node<K, V>>,
}

struct JoinOutcome<K, V> {
    left: Arc<Node<K, V>>,
    promoted: Option<Promoted<K, V>>,
}

impl<K, V> SplitResult<K, V> {
    fn empty() -> Self {
        Self {
            up_keys: Vec::new(),
            up_vals: Vec::new(),
            rights: Vec::new(),
        }
    }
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
                        let Some(right_start) = mid.checked_add(1_usize) else {
                            return InsertOutcome::Inserted;
                        };
                        let right_keys = keys.split_off(right_start);
                        let right_values = values.split_off(right_start);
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
                        let Some(child_pos) = idx.checked_add(1_usize) else {
                            return InsertOutcome::Inserted;
                        };
                        keys.insert(idx, median_key);
                        values.insert(idx, median_val);
                        children.insert(child_pos, right);
                        if keys.len() <= MAX_KEYS {
                            InsertOutcome::Inserted
                        } else {
                            let mid = keys.len() / 2;
                            let Some(right_start) = mid.checked_add(1_usize) else {
                                return InsertOutcome::Inserted;
                            };
                            let right_keys = keys.split_off(right_start);
                            let right_values = values.split_off(right_start);
                            let right_children = children.split_off(right_start);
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

    fn insert_batch_sorted(&mut self, items: &[(K, V)], inserted: &mut usize) -> SplitResult<K, V> {
        if items.is_empty() {
            return SplitResult::empty();
        }
        match self {
            Self::Leaf { keys, values } => {
                if let [(key, value)] = items {
                    return match keys.binary_search(key) {
                        Ok(idx) => {
                            values[idx] = value.clone();
                            SplitResult::empty()
                        }
                        Err(idx) => {
                            keys.insert(idx, *key);
                            values.insert(idx, value.clone());
                            if let Some(next_ins) = inserted.checked_add(1_usize) {
                                *inserted = next_ins;
                            }
                            if keys.len() <= MAX_KEYS {
                                return SplitResult::empty();
                            }
                            let old_k = std::mem::take(keys);
                            let old_v = std::mem::take(values);
                            let (fk, fv, split) = Self::split_leaf_parts(old_k, old_v);
                            *keys = fk;
                            *values = fv;
                            split
                        }
                    };
                }
                let cap = keys.len().checked_add(items.len()).unwrap_or(keys.len());
                let mut merged_k = Vec::with_capacity(cap);
                let mut merged_v = Vec::with_capacity(cap);
                let mut i = 0_usize;
                let mut j = 0_usize;
                while i < keys.len() && j < items.len() {
                    match keys[i].cmp(&items[j].0) {
                        std::cmp::Ordering::Less => {
                            merged_k.push(keys[i]);
                            merged_v.push(values[i].clone());
                            let Some(next_i) = i.checked_add(1_usize) else {
                                break;
                            };
                            i = next_i;
                        }
                        std::cmp::Ordering::Greater => {
                            merged_k.push(items[j].0);
                            merged_v.push(items[j].1.clone());
                            if let Some(next_ins) = inserted.checked_add(1_usize) {
                                *inserted = next_ins;
                            }
                            let Some(next_j) = j.checked_add(1_usize) else {
                                break;
                            };
                            j = next_j;
                        }
                        std::cmp::Ordering::Equal => {
                            merged_k.push(items[j].0);
                            merged_v.push(items[j].1.clone());
                            let Some(next_i) = i.checked_add(1_usize) else {
                                break;
                            };
                            let Some(next_j) = j.checked_add(1_usize) else {
                                break;
                            };
                            i = next_i;
                            j = next_j;
                        }
                    }
                }
                while i < keys.len() {
                    merged_k.push(keys[i]);
                    merged_v.push(values[i].clone());
                    let Some(next_i) = i.checked_add(1_usize) else {
                        break;
                    };
                    i = next_i;
                }
                while j < items.len() {
                    merged_k.push(items[j].0);
                    merged_v.push(items[j].1.clone());
                    if let Some(next_ins) = inserted.checked_add(1_usize) {
                        *inserted = next_ins;
                    }
                    let Some(next_j) = j.checked_add(1_usize) else {
                        break;
                    };
                    j = next_j;
                }
                if merged_k.len() <= MAX_KEYS {
                    *keys = merged_k;
                    *values = merged_v;
                    return SplitResult::empty();
                }
                let total = merged_k.len();
                let Some((parts, seps, base, rem)) = split_layout(total) else {
                    *keys = merged_k;
                    *values = merged_v;
                    return SplitResult::empty();
                };
                let mut cursor = 0_usize;
                let mut up_keys = Vec::with_capacity(seps);
                let mut up_vals = Vec::with_capacity(seps);
                let mut rights = Vec::with_capacity(seps);
                let mut k_iter = merged_k.into_iter();
                let mut v_iter = merged_v.into_iter();
                let take_n =
                    |ki: &mut std::vec::IntoIter<K>, vi: &mut std::vec::IntoIter<V>, n: usize| {
                        let mut ks = Vec::with_capacity(n);
                        let mut vs = Vec::with_capacity(n);
                        for _ in 0..n {
                            if let (Some(k), Some(v)) = (ki.next(), vi.next()) {
                                ks.push(k);
                                vs.push(v);
                            }
                        }
                        (ks, vs)
                    };
                for part in 0..parts {
                    let count = base.checked_add(usize::from(part < rem)).unwrap_or(base);
                    let (pk, pv) = take_n(&mut k_iter, &mut v_iter, count);
                    if let Some(next_cursor) = cursor.checked_add(count) {
                        cursor = next_cursor;
                    }
                    if part == 0 {
                        *keys = pk;
                        *values = pv;
                    } else {
                        rights.push(Arc::new(Self::Leaf {
                            keys: pk,
                            values: pv,
                        }));
                    }
                    if part < seps {
                        if let (Some(sk), Some(sv)) = (k_iter.next(), v_iter.next()) {
                            up_keys.push(sk);
                            up_vals.push(sv);
                            if let Some(next_cursor) = cursor.checked_add(1_usize) {
                                cursor = next_cursor;
                            }
                        }
                    }
                }
                debug_assert_eq!(cursor, total);
                SplitResult {
                    up_keys,
                    up_vals,
                    rights,
                }
            }
            Self::Internal {
                keys,
                values,
                children,
            } => {
                if let [(key, value)] = items {
                    return match keys.binary_search(key) {
                        Ok(idx) => {
                            values[idx] = value.clone();
                            SplitResult::empty()
                        }
                        Err(idx) => {
                            let split = Arc::make_mut(&mut children[idx])
                                .insert_batch_sorted(items, inserted);
                            if split.up_keys.is_empty() {
                                return SplitResult::empty();
                            }
                            let Some(mut right_pos) = idx.checked_add(1_usize) else {
                                return SplitResult::empty();
                            };
                            let mut ins_pos = idx;
                            for ((uk, uv), r) in split
                                .up_keys
                                .into_iter()
                                .zip(split.up_vals)
                                .zip(split.rights)
                            {
                                keys.insert(ins_pos, uk);
                                values.insert(ins_pos, uv);
                                children.insert(right_pos, r);
                                if let Some(next_ins) = ins_pos.checked_add(1_usize) {
                                    ins_pos = next_ins;
                                }
                                if let Some(next_right) = right_pos.checked_add(1_usize) {
                                    right_pos = next_right;
                                }
                            }
                            if keys.len() <= MAX_KEYS {
                                return SplitResult::empty();
                            }
                            let old_k = std::mem::take(keys);
                            let old_v = std::mem::take(values);
                            let old_c = std::mem::take(children);
                            let parted = Self::split_internal_parts(old_k, old_v, old_c);
                            *keys = parted.keys;
                            *values = parted.values;
                            *children = parted.children;
                            parted.split
                        }
                    };
                }
                let mut new_keys = Vec::with_capacity(keys.len());
                let mut new_vals = Vec::with_capacity(values.len());
                let mut new_children = Vec::with_capacity(children.len());
                let mut pos = 0_usize;
                let old_keys = std::mem::take(keys);
                let old_vals = std::mem::take(values);
                let old_children = std::mem::take(children);
                let mut val_iter = old_vals.into_iter();
                let mut child_iter = old_children.into_iter();
                for sep_k in old_keys {
                    let sep_v = val_iter.next();
                    let mut child = child_iter.next();
                    let start = pos;
                    while pos < items.len() && items[pos].0 < sep_k {
                        let Some(next_pos) = pos.checked_add(1_usize) else {
                            break;
                        };
                        pos = next_pos;
                    }
                    if let Some(mut ch_arc) = child.take() {
                        let split = if pos > start {
                            Arc::make_mut(&mut ch_arc)
                                .insert_batch_sorted(&items[start..pos], inserted)
                        } else {
                            SplitResult::empty()
                        };
                        new_children.push(ch_arc);
                        new_keys.extend(split.up_keys);
                        new_vals.extend(split.up_vals);
                        new_children.extend(split.rights);
                    }
                    if pos < items.len() && items[pos].0 == sep_k {
                        new_keys.push(sep_k);
                        new_vals.push(items[pos].1.clone());
                        if let Some(next_pos) = pos.checked_add(1_usize) {
                            pos = next_pos;
                        }
                    } else if let Some(sv) = sep_v {
                        new_keys.push(sep_k);
                        new_vals.push(sv);
                    }
                }
                if let Some(mut last_ch) = child_iter.next() {
                    let split = if pos < items.len() {
                        Arc::make_mut(&mut last_ch).insert_batch_sorted(&items[pos..], inserted)
                    } else {
                        SplitResult::empty()
                    };
                    new_children.push(last_ch);
                    new_keys.extend(split.up_keys);
                    new_vals.extend(split.up_vals);
                    new_children.extend(split.rights);
                }
                if new_keys.len() <= MAX_KEYS {
                    *keys = new_keys;
                    *values = new_vals;
                    *children = new_children;
                    return SplitResult::empty();
                }
                let total = new_keys.len();
                let Some((parts, seps, base, rem)) = split_layout(total) else {
                    *keys = new_keys;
                    *values = new_vals;
                    *children = new_children;
                    return SplitResult::empty();
                };
                let mut up_keys = Vec::with_capacity(seps);
                let mut up_vals = Vec::with_capacity(seps);
                let mut rights = Vec::with_capacity(seps);
                let mut ki = new_keys.into_iter();
                let mut vi = new_vals.into_iter();
                let mut ci = new_children.into_iter();
                for part in 0..parts {
                    let count = base.checked_add(usize::from(part < rem)).unwrap_or(base);
                    let mut pk = Vec::with_capacity(count);
                    let mut pv = Vec::with_capacity(count);
                    let pc_cap = count.checked_add(1_usize).unwrap_or(count);
                    let mut pc = Vec::with_capacity(pc_cap);
                    for _ in 0..count {
                        if let (Some(k), Some(v)) = (ki.next(), vi.next()) {
                            pk.push(k);
                            pv.push(v);
                        }
                    }
                    for _ in 0..=count {
                        if let Some(c) = ci.next() {
                            pc.push(c);
                        }
                    }
                    if part == 0 {
                        *keys = pk;
                        *values = pv;
                        *children = pc;
                    } else {
                        rights.push(Arc::new(Self::Internal {
                            keys: pk,
                            values: pv,
                            children: pc,
                        }));
                    }
                    if part < seps {
                        if let (Some(sk), Some(sv)) = (ki.next(), vi.next()) {
                            up_keys.push(sk);
                            up_vals.push(sv);
                        }
                    }
                }
                SplitResult {
                    up_keys,
                    up_vals,
                    rights,
                }
            }
        }
    }

    fn key_len(&self) -> usize {
        match self {
            Self::Leaf { keys, .. } | Self::Internal { keys, .. } => keys.len(),
        }
    }

    fn split_leaf_parts(keys: Vec<K>, values: Vec<V>) -> (Vec<K>, Vec<V>, SplitResult<K, V>) {
        if keys.len() <= MAX_KEYS {
            return (keys, values, SplitResult::empty());
        }
        let total = keys.len();
        let Some((parts, seps, base, rem)) = split_layout(total) else {
            return (keys, values, SplitResult::empty());
        };
        let mut up_keys = Vec::with_capacity(seps);
        let mut up_vals = Vec::with_capacity(seps);
        let mut rights = Vec::with_capacity(seps);
        let mut ki = keys.into_iter();
        let mut vi = values.into_iter();
        let mut first_k = Vec::new();
        let mut first_v = Vec::new();
        for part in 0..parts {
            let count = base.checked_add(usize::from(part < rem)).unwrap_or(base);
            let mut pk = Vec::with_capacity(count);
            let mut pv = Vec::with_capacity(count);
            for _ in 0..count {
                if let (Some(k), Some(v)) = (ki.next(), vi.next()) {
                    pk.push(k);
                    pv.push(v);
                }
            }
            if part == 0 {
                first_k = pk;
                first_v = pv;
            } else {
                rights.push(Arc::new(Self::Leaf {
                    keys: pk,
                    values: pv,
                }));
            }
            if part < seps {
                if let (Some(sk), Some(sv)) = (ki.next(), vi.next()) {
                    up_keys.push(sk);
                    up_vals.push(sv);
                }
            }
        }
        (
            first_k,
            first_v,
            SplitResult {
                up_keys,
                up_vals,
                rights,
            },
        )
    }

    fn split_internal_parts(
        keys: Vec<K>,
        values: Vec<V>,
        children: Vec<Arc<Self>>,
    ) -> InternalSplit<K, V> {
        if keys.len() <= MAX_KEYS {
            return InternalSplit {
                keys,
                values,
                children,
                split: SplitResult::empty(),
            };
        }
        let total = keys.len();
        let Some((parts, seps, base, rem)) = split_layout(total) else {
            return InternalSplit {
                keys,
                values,
                children,
                split: SplitResult::empty(),
            };
        };
        let mut up_keys = Vec::with_capacity(seps);
        let mut up_vals = Vec::with_capacity(seps);
        let mut rights = Vec::with_capacity(seps);
        let mut ki = keys.into_iter();
        let mut vi = values.into_iter();
        let mut ci = children.into_iter();
        let mut first_k = Vec::new();
        let mut first_v = Vec::new();
        let mut first_c = Vec::new();
        for part in 0..parts {
            let count = base.checked_add(usize::from(part < rem)).unwrap_or(base);
            let mut pk = Vec::with_capacity(count);
            let mut pv = Vec::with_capacity(count);
            let pc_cap = count.checked_add(1_usize).unwrap_or(count);
            let mut pc = Vec::with_capacity(pc_cap);
            for _ in 0..count {
                if let (Some(k), Some(v)) = (ki.next(), vi.next()) {
                    pk.push(k);
                    pv.push(v);
                }
            }
            for _ in 0..=count {
                if let Some(c) = ci.next() {
                    pc.push(c);
                }
            }
            if part == 0 {
                first_k = pk;
                first_v = pv;
                first_c = pc;
            } else {
                rights.push(Arc::new(Self::Internal {
                    keys: pk,
                    values: pv,
                    children: pc,
                }));
            }
            if part < seps {
                if let (Some(sk), Some(sv)) = (ki.next(), vi.next()) {
                    up_keys.push(sk);
                    up_vals.push(sv);
                }
            }
        }
        InternalSplit {
            keys: first_k,
            values: first_v,
            children: first_c,
            split: SplitResult {
                up_keys,
                up_vals,
                rights,
            },
        }
    }

    fn unwrap_owned(arc: Arc<Self>) -> Self {
        match Arc::try_unwrap(arc) {
            Ok(node) => node,
            Err(shared) => (*shared).clone(),
        }
    }

    /// Join two sibling subtrees of identical height, optionally separated by `sep`.
    /// Preserves exact uniform leaf depth and splits whenever the merged node exceeds `MAX_KEYS`.
    fn join_same_height(
        left: Arc<Self>,
        sep: Option<(K, V)>,
        right: Arc<Self>,
    ) -> JoinOutcome<K, V> {
        match (Self::unwrap_owned(left), Self::unwrap_owned(right)) {
            (
                Self::Leaf {
                    keys: mut lk,
                    values: mut lv,
                },
                Self::Leaf {
                    keys: rk,
                    values: rv,
                },
            ) => {
                if let Some((sk, sv)) = sep {
                    lk.push(sk);
                    lv.push(sv);
                }
                lk.extend(rk);
                lv.extend(rv);
                let (fk, fv, mut split) = Self::split_leaf_parts(lk, lv);
                let left_arc = Arc::new(Self::Leaf {
                    keys: fk,
                    values: fv,
                });
                let promoted = if let (Some(key), Some(val), Some(right)) =
                    (split.up_keys.pop(), split.up_vals.pop(), split.rights.pop())
                {
                    Some(Promoted { key, val, right })
                } else {
                    None
                };
                JoinOutcome {
                    left: left_arc,
                    promoted,
                }
            }
            (
                Self::Internal {
                    keys: mut lk,
                    values: mut lv,
                    children: mut lc,
                },
                Self::Internal {
                    keys: rk,
                    values: rv,
                    children: mut rc,
                },
            ) => {
                if let (Some(l_last), Some(r_first)) =
                    (lc.pop(), (!rc.is_empty()).then(|| rc.remove(0)))
                {
                    let mid = Self::join_same_height(l_last, sep, r_first);
                    lc.push(mid.left);
                    if let Some(p) = mid.promoted {
                        lk.push(p.key);
                        lv.push(p.val);
                        lc.push(p.right);
                    }
                }
                lk.extend(rk);
                lv.extend(rv);
                lc.extend(rc);
                let mut parted = Self::split_internal_parts(lk, lv, lc);
                let left_arc = Arc::new(Self::Internal {
                    keys: parted.keys,
                    values: parted.values,
                    children: parted.children,
                });
                let promoted = if let (Some(key), Some(val), Some(right)) = (
                    parted.split.up_keys.pop(),
                    parted.split.up_vals.pop(),
                    parted.split.rights.pop(),
                ) {
                    Some(Promoted { key, val, right })
                } else {
                    None
                };
                JoinOutcome {
                    left: left_arc,
                    promoted,
                }
            }
            (l, _) => JoinOutcome {
                left: Arc::new(l),
                promoted: None,
            },
        }
    }

    fn apply_sorted_edits(
        &mut self,
        edits: &[(K, Option<V>)],
        len_delta: &mut isize,
        on_dirty: &mut impl FnMut(K, bool),
    ) -> SplitResult<K, V> {
        if edits.is_empty() {
            return SplitResult::empty();
        }
        match self {
            Self::Leaf { keys, values } => {
                if let [(k, v_opt)] = edits {
                    return match (keys.binary_search(k), v_opt) {
                        (Ok(idx), Some(v)) => {
                            values[idx] = v.clone();
                            on_dirty(*k, true);
                            SplitResult::empty()
                        }
                        (Ok(idx), None) => {
                            keys.remove(idx);
                            values.remove(idx);
                            if let Some(next_delta) = len_delta.checked_sub(1) {
                                *len_delta = next_delta;
                            }
                            on_dirty(*k, false);
                            SplitResult::empty()
                        }
                        (Err(idx), Some(v)) => {
                            keys.insert(idx, *k);
                            values.insert(idx, v.clone());
                            if let Some(next_delta) = len_delta.checked_add(1) {
                                *len_delta = next_delta;
                            }
                            on_dirty(*k, true);
                            if keys.len() <= MAX_KEYS {
                                return SplitResult::empty();
                            }
                            let old_k = std::mem::take(keys);
                            let old_v = std::mem::take(values);
                            let (fk, fv, split) = Self::split_leaf_parts(old_k, old_v);
                            *keys = fk;
                            *values = fv;
                            split
                        }
                        (Err(_), None) => SplitResult::empty(),
                    };
                }
                let cap = keys.len().checked_add(edits.len()).unwrap_or(keys.len());
                let mut merged_k = Vec::with_capacity(cap);
                let mut merged_v = Vec::with_capacity(cap);
                let mut i = 0_usize;
                let mut j = 0_usize;
                while i < keys.len() && j < edits.len() {
                    match keys[i].cmp(&edits[j].0) {
                        std::cmp::Ordering::Less => {
                            merged_k.push(keys[i]);
                            merged_v.push(values[i].clone());
                            let Some(next_i) = i.checked_add(1_usize) else {
                                break;
                            };
                            i = next_i;
                        }
                        std::cmp::Ordering::Greater => {
                            let (k, ref v_opt) = edits[j];
                            if let Some(v) = v_opt {
                                merged_k.push(k);
                                merged_v.push(v.clone());
                                if let Some(next_delta) = len_delta.checked_add(1) {
                                    *len_delta = next_delta;
                                }
                                on_dirty(k, true);
                            }
                            let Some(next_j) = j.checked_add(1_usize) else {
                                break;
                            };
                            j = next_j;
                        }
                        std::cmp::Ordering::Equal => {
                            let (k, ref v_opt) = edits[j];
                            match v_opt {
                                Some(v) => {
                                    merged_k.push(k);
                                    merged_v.push(v.clone());
                                    on_dirty(k, true);
                                }
                                None => {
                                    if let Some(next_delta) = len_delta.checked_sub(1) {
                                        *len_delta = next_delta;
                                    }
                                    on_dirty(k, false);
                                }
                            }
                            let Some(next_i) = i.checked_add(1_usize) else {
                                break;
                            };
                            let Some(next_j) = j.checked_add(1_usize) else {
                                break;
                            };
                            i = next_i;
                            j = next_j;
                        }
                    }
                }
                while i < keys.len() {
                    merged_k.push(keys[i]);
                    merged_v.push(values[i].clone());
                    let Some(next_i) = i.checked_add(1_usize) else {
                        break;
                    };
                    i = next_i;
                }
                while j < edits.len() {
                    let (k, ref v_opt) = edits[j];
                    if let Some(v) = v_opt {
                        merged_k.push(k);
                        merged_v.push(v.clone());
                        if let Some(next_delta) = len_delta.checked_add(1) {
                            *len_delta = next_delta;
                        }
                        on_dirty(k, true);
                    }
                    let Some(next_j) = j.checked_add(1_usize) else {
                        break;
                    };
                    j = next_j;
                }
                let (fk, fv, split) = Self::split_leaf_parts(merged_k, merged_v);
                *keys = fk;
                *values = fv;
                split
            }
            Self::Internal {
                keys,
                values,
                children,
            } => {
                if let [(k, v_opt)] = edits {
                    match keys.binary_search(k) {
                        Ok(idx) => {
                            if let Some(v) = v_opt {
                                values[idx] = v.clone();
                                on_dirty(*k, true);
                                return SplitResult::empty();
                            }
                        }
                        Err(idx) => {
                            let split = Arc::make_mut(&mut children[idx])
                                .apply_sorted_edits(edits, len_delta, on_dirty);
                            if split.up_keys.is_empty() && children[idx].key_len() >= MIN_KEYS {
                                return SplitResult::empty();
                            }
                            let old_keys = std::mem::take(keys);
                            let old_vals = std::mem::take(values);
                            let old_children = std::mem::take(children);
                            let ch_cap = old_keys.len().checked_add(1).unwrap_or(old_keys.len());
                            let mut flat_children: Vec<Arc<Self>> = Vec::with_capacity(ch_cap);
                            let mut flat_seps: Vec<Option<(K, V)>> =
                                Vec::with_capacity(old_keys.len());
                            let mut val_iter = old_vals.into_iter();
                            let mut child_iter = old_children.into_iter();
                            let mut split_opt = Some(split);
                            for (i, sep_k) in old_keys.into_iter().enumerate() {
                                if let Some(ch_arc) = child_iter.next() {
                                    flat_children.push(ch_arc);
                                    if i == idx {
                                        if let Some(sp) = split_opt.take() {
                                            for ((uk, uv), r) in sp
                                                .up_keys
                                                .into_iter()
                                                .zip(sp.up_vals)
                                                .zip(sp.rights)
                                            {
                                                flat_seps.push(Some((uk, uv)));
                                                flat_children.push(r);
                                            }
                                        }
                                    }
                                }
                                flat_seps.push(val_iter.next().map(|sv| (sep_k, sv)));
                            }
                            if let Some(last_ch) = child_iter.next() {
                                flat_children.push(last_ch);
                                if let Some(sp) = split_opt.take() {
                                    for ((uk, uv), r) in
                                        sp.up_keys.into_iter().zip(sp.up_vals).zip(sp.rights)
                                    {
                                        flat_seps.push(Some((uk, uv)));
                                        flat_children.push(r);
                                    }
                                }
                            }
                            let mut cur_children: Vec<Arc<Self>> =
                                Vec::with_capacity(flat_children.len());
                            let mut cur_seps: Vec<(K, V)> = Vec::with_capacity(flat_seps.len());
                            let mut ch_iter = flat_children.into_iter();
                            if let Some(first) = ch_iter.next() {
                                cur_children.push(first);
                            }
                            for (sep_opt, right_ch) in flat_seps.into_iter().zip(ch_iter) {
                                if let Some(sep) = sep_opt {
                                    cur_seps.push(sep);
                                    cur_children.push(right_ch);
                                }
                            }
                            let mut ridx = 0_usize;
                            while cur_children.len() > 1 && ridx < cur_children.len() {
                                if cur_children[ridx].key_len() >= MIN_KEYS {
                                    if let Some(next_idx) = ridx.checked_add(1_usize) {
                                        ridx = next_idx;
                                    } else {
                                        break;
                                    }
                                    continue;
                                }
                                let merge_left = if ridx > 0 {
                                    let Some(prev) = ridx.checked_sub(1_usize) else {
                                        break;
                                    };
                                    prev
                                } else {
                                    0
                                };
                                let sep = cur_seps.remove(merge_left);
                                let Some(right_idx) = merge_left.checked_add(1_usize) else {
                                    break;
                                };
                                let right_ch = cur_children.remove(right_idx);
                                let left_ch = std::mem::replace(
                                    &mut cur_children[merge_left],
                                    Arc::new(Self::new_leaf()),
                                );
                                let joined = Self::join_same_height(left_ch, Some(sep), right_ch);
                                cur_children[merge_left] = joined.left;
                                if let Some(p) = joined.promoted {
                                    cur_seps.insert(merge_left, (p.key, p.val));
                                    cur_children.insert(right_idx, p.right);
                                    ridx = right_idx;
                                } else {
                                    ridx = merge_left;
                                }
                            }
                            let mut new_keys = Vec::with_capacity(cur_seps.len());
                            let mut new_vals = Vec::with_capacity(cur_seps.len());
                            for (sk, sv) in cur_seps {
                                new_keys.push(sk);
                                new_vals.push(sv);
                            }
                            let parted =
                                Self::split_internal_parts(new_keys, new_vals, cur_children);
                            *keys = parted.keys;
                            *values = parted.values;
                            *children = parted.children;
                            return parted.split;
                        }
                    }
                }
                let old_keys = std::mem::take(keys);
                let old_vals = std::mem::take(values);
                let old_children = std::mem::take(children);
                let mut val_iter = old_vals.into_iter();
                let mut child_iter = old_children.into_iter();

                // Build alternating child list and optional separator slots (`None` = deleted separator).
                let ch_cap = old_keys.len().checked_add(1).unwrap_or(old_keys.len());
                let mut flat_children: Vec<Arc<Self>> = Vec::with_capacity(ch_cap);
                let mut flat_seps: Vec<Option<(K, V)>> = Vec::with_capacity(old_keys.len());
                let mut pos = 0_usize;

                for sep_k in old_keys {
                    let sep_v = val_iter.next();
                    let start = pos;
                    while pos < edits.len() && edits[pos].0 < sep_k {
                        let Some(next_pos) = pos.checked_add(1_usize) else {
                            break;
                        };
                        pos = next_pos;
                    }
                    if let Some(mut ch_arc) = child_iter.next() {
                        let split = if pos > start {
                            Arc::make_mut(&mut ch_arc).apply_sorted_edits(
                                &edits[start..pos],
                                len_delta,
                                on_dirty,
                            )
                        } else {
                            SplitResult::empty()
                        };
                        flat_children.push(ch_arc);
                        for ((uk, uv), r) in split
                            .up_keys
                            .into_iter()
                            .zip(split.up_vals)
                            .zip(split.rights)
                        {
                            flat_seps.push(Some((uk, uv)));
                            flat_children.push(r);
                        }
                    }
                    if pos < edits.len() && edits[pos].0 == sep_k {
                        match &edits[pos].1 {
                            Some(new_v) => {
                                flat_seps.push(Some((sep_k, new_v.clone())));
                                on_dirty(sep_k, true);
                            }
                            None => {
                                flat_seps.push(None);
                                if let Some(next_delta) = len_delta.checked_sub(1) {
                                    *len_delta = next_delta;
                                }
                                on_dirty(sep_k, false);
                            }
                        }
                        if let Some(next_pos) = pos.checked_add(1_usize) {
                            pos = next_pos;
                        }
                    } else {
                        flat_seps.push(sep_v.map(|sv| (sep_k, sv)));
                    }
                }
                if let Some(mut last_ch) = child_iter.next() {
                    let split = if pos < edits.len() {
                        Arc::make_mut(&mut last_ch).apply_sorted_edits(
                            &edits[pos..],
                            len_delta,
                            on_dirty,
                        )
                    } else {
                        SplitResult::empty()
                    };
                    flat_children.push(last_ch);
                    for ((uk, uv), r) in split
                        .up_keys
                        .into_iter()
                        .zip(split.up_vals)
                        .zip(split.rights)
                    {
                        flat_seps.push(Some((uk, uv)));
                        flat_children.push(r);
                    }
                }

                // Pass 1: Collapse deleted separators by joining their adjacent same-height children.
                let mut cur_children: Vec<Arc<Self>> = Vec::with_capacity(flat_children.len());
                let mut cur_seps: Vec<(K, V)> = Vec::with_capacity(flat_seps.len());
                let mut ch_iter = flat_children.into_iter();
                if let Some(first) = ch_iter.next() {
                    cur_children.push(first);
                }
                for (sep_opt, right_ch) in flat_seps.into_iter().zip(ch_iter) {
                    match sep_opt {
                        Some(sep) => {
                            cur_seps.push(sep);
                            cur_children.push(right_ch);
                        }
                        None => {
                            if let Some(left_ch) = cur_children.pop() {
                                let joined = Self::join_same_height(left_ch, None, right_ch);
                                cur_children.push(joined.left);
                                if let Some(p) = joined.promoted {
                                    cur_seps.push((p.key, p.val));
                                    cur_children.push(p.right);
                                }
                            } else {
                                cur_children.push(right_ch);
                            }
                        }
                    }
                }

                // Pass 2: Repair any underfull children (`key_len() < MIN_KEYS`) by joining with a sibling.
                let mut idx = 0_usize;
                while cur_children.len() > 1 && idx < cur_children.len() {
                    if cur_children[idx].key_len() >= MIN_KEYS {
                        if let Some(next_idx) = idx.checked_add(1_usize) {
                            idx = next_idx;
                        } else {
                            break;
                        }
                        continue;
                    }
                    let merge_left = if idx > 0 {
                        let Some(prev) = idx.checked_sub(1_usize) else {
                            break;
                        };
                        prev
                    } else {
                        0
                    };
                    let sep = cur_seps.remove(merge_left);
                    let Some(right_idx) = merge_left.checked_add(1_usize) else {
                        break;
                    };
                    let right_ch = cur_children.remove(right_idx);
                    let left_ch = std::mem::replace(
                        &mut cur_children[merge_left],
                        Arc::new(Self::new_leaf()),
                    );
                    let joined = Self::join_same_height(left_ch, Some(sep), right_ch);
                    cur_children[merge_left] = joined.left;
                    if let Some(p) = joined.promoted {
                        cur_seps.insert(merge_left, (p.key, p.val));
                        cur_children.insert(right_idx, p.right);
                        // Both halves now have >= MIN_KEYS keys.
                        idx = right_idx;
                    } else {
                        idx = merge_left;
                    }
                }

                let mut new_keys = Vec::with_capacity(cur_seps.len());
                let mut new_vals = Vec::with_capacity(cur_seps.len());
                for (sk, sv) in cur_seps {
                    new_keys.push(sk);
                    new_vals.push(sv);
                }
                let parted = Self::split_internal_parts(new_keys, new_vals, cur_children);
                *keys = parted.keys;
                *values = parted.values;
                *children = parted.children;
                parted.split
            }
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
                    let right_idx = idx.checked_add(1_usize)?;
                    let (succ_k, succ_v) = Arc::make_mut(&mut children[right_idx]).remove_min();
                    keys[idx] = succ_k;
                    let old = std::mem::replace(&mut values[idx], succ_v);
                    self.rebalance_child(right_idx);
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
        if let Some(prev_idx) = idx.checked_sub(1_usize) {
            if children[prev_idx].key_len() > MIN_KEYS {
                let sep_k = keys[prev_idx];
                let sep_v = values[prev_idx].clone();
                let borrowed = match Arc::make_mut(&mut children[prev_idx]) {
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
                keys[prev_idx] = borrowed_k;
                values[prev_idx] = borrowed_v;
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
        }
        // Try borrowing from right sibling.
        if let Some(next_idx) = idx.checked_add(1_usize) {
            if next_idx < children.len() && children[next_idx].key_len() > MIN_KEYS {
                let sep_k = keys[idx];
                let sep_v = values[idx].clone();
                let (borrowed_k, borrowed_v, borrowed_child) =
                    match Arc::make_mut(&mut children[next_idx]) {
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
        }
        // Merge with a sibling.
        let left_idx = idx.checked_sub(1_usize).unwrap_or(idx);
        let Some(right_idx) = left_idx.checked_add(1_usize) else {
            return;
        };
        let sep_k = keys.remove(left_idx);
        let sep_v = values.remove(left_idx);
        let right_arc = children.remove(right_idx);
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
    pub(crate) fn last(&self) -> Option<(K, &V)> {
        self.root.as_deref()?.last()
    }

    pub(crate) fn insert(&mut self, key: K, value: V) -> Option<V> {
        let root_arc = self.root.get_or_insert_with(|| Arc::new(Node::new_leaf()));
        match Arc::make_mut(root_arc).insert(key, value) {
            InsertOutcome::Replaced(old) => Some(old),
            InsertOutcome::Inserted => {
                if let Some(next_len) = self.len.checked_add(1_usize) {
                    self.len = next_len;
                }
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
                if let Some(next_len) = self.len.checked_add(1_usize) {
                    self.len = next_len;
                }
                None
            }
        }
    }

    /// Insert a strictly ascending, deduplicated slice of `(K, V)` pairs,
    /// cloning each touched node at most once.
    pub(crate) fn insert_batch_sorted(&mut self, items: &[(K, V)]) {
        if items.is_empty() {
            return;
        }
        let mut inserted = 0_usize;
        let root_arc = self.root.get_or_insert_with(|| Arc::new(Node::new_leaf()));
        let mut split = Arc::make_mut(root_arc).insert_batch_sorted(items, &mut inserted);
        while !split.up_keys.is_empty() {
            let Some(left) = self.root.take() else {
                break;
            };
            let ch_cap = split
                .rights
                .len()
                .checked_add(1_usize)
                .unwrap_or(split.rights.len());
            let mut children = Vec::with_capacity(ch_cap);
            children.push(left);
            children.extend(split.rights);
            let total = split.up_keys.len();
            if total <= MAX_KEYS {
                self.root = Some(Arc::new(Node::Internal {
                    keys: split.up_keys,
                    values: split.up_vals,
                    children,
                }));
                break;
            }
            let Some((parts, seps, base, rem)) = split_layout(total) else {
                self.root = Some(Arc::new(Node::Internal {
                    keys: split.up_keys,
                    values: split.up_vals,
                    children,
                }));
                break;
            };
            let mut up_keys = Vec::with_capacity(seps);
            let mut up_vals = Vec::with_capacity(seps);
            let mut rights = Vec::with_capacity(parts);
            let mut ki = split.up_keys.into_iter();
            let mut vi = split.up_vals.into_iter();
            let mut ci = children.into_iter();
            let mut first = None;
            for part in 0..parts {
                let count = base.checked_add(usize::from(part < rem)).unwrap_or(base);
                let mut pk = Vec::with_capacity(count);
                let mut pv = Vec::with_capacity(count);
                let pc_cap = count.checked_add(1_usize).unwrap_or(count);
                let mut pc = Vec::with_capacity(pc_cap);
                for _ in 0..count {
                    if let (Some(k), Some(v)) = (ki.next(), vi.next()) {
                        pk.push(k);
                        pv.push(v);
                    }
                }
                for _ in 0..=count {
                    if let Some(c) = ci.next() {
                        pc.push(c);
                    }
                }
                let node = Arc::new(Node::Internal {
                    keys: pk,
                    values: pv,
                    children: pc,
                });
                if part == 0 {
                    first = Some(node);
                } else {
                    rights.push(node);
                }
                if part < seps {
                    if let (Some(sk), Some(sv)) = (ki.next(), vi.next()) {
                        up_keys.push(sk);
                        up_vals.push(sv);
                    }
                }
            }
            self.root = first;
            split = SplitResult {
                up_keys,
                up_vals,
                rights,
            };
        }
        if let Some(next_len) = self.len.checked_add(inserted) {
            self.len = next_len;
        }
    }

    /// Apply a slice of `(K, Option<V>)` edits in one bulk pass (stably
    /// sorted by key, duplicate keys resolved last-write-wins, deleting `None`
    /// entries, and pruning empty leaves while preserving exact B-tree invariants).
    #[cfg(test)]
    pub(crate) fn apply_sorted_edits(&mut self, edits: &mut [(K, Option<V>)]) {
        self.apply_sorted_edits_with_diff(edits, |_, _| {});
    }

    /// Apply a slice of `(K, Option<V>)` edits in one bulk pass, invoking
    /// `on_dirty(key, inserted)` for every key inserted, updated, or removed.
    #[cfg(test)]
    pub(crate) fn apply_sorted_edits_with_diff(
        &mut self,
        edits: &mut [(K, Option<V>)],
        mut on_dirty: impl FnMut(K, bool),
    ) {
        if edits.is_empty() {
            return;
        }
        edits.sort_by_key(|(k, _)| *k);
        // Coalesce duplicate keys (last write wins) into a strictly ascending slice.
        let mut deduped: Vec<(K, Option<V>)> = Vec::with_capacity(edits.len());
        for (k, v) in edits.iter() {
            if let Some(last) = deduped.last_mut() {
                if last.0 == *k {
                    last.1 = v.clone();
                    continue;
                }
            }
            deduped.push((*k, v.clone()));
        }
        self.apply_deduped_sorted_edits(&deduped, &mut on_dirty);
    }

    /// Apply a strictly ascending, deduplicated slice of `(K, Option<V>)` edits
    /// in a single bulk traversal (`Arc::make_mut` at most once per touched node).
    pub(crate) fn apply_deduped_sorted_edits(
        &mut self,
        edits: &[(K, Option<V>)],
        mut on_dirty: impl FnMut(K, bool),
    ) {
        if edits.is_empty() {
            return;
        }
        if self.root.is_none() {
            let inserts: Vec<(K, V)> = edits
                .iter()
                .filter_map(|(k, v)| v.as_ref().map(|val| (*k, val.clone())))
                .collect();
            if inserts.is_empty() {
                return;
            }
            for (k, _) in &inserts {
                on_dirty(*k, true);
            }
            self.insert_batch_sorted(&inserts);
            return;
        }
        let mut len_delta = 0_isize;
        let root_arc = self.root.get_or_insert_with(|| Arc::new(Node::new_leaf()));
        let mut split =
            Arc::make_mut(root_arc).apply_sorted_edits(edits, &mut len_delta, &mut on_dirty);
        while !split.up_keys.is_empty() {
            let Some(left) = self.root.take() else {
                break;
            };
            let ch_cap = split
                .rights
                .len()
                .checked_add(1_usize)
                .unwrap_or(split.rights.len());
            let mut children = Vec::with_capacity(ch_cap);
            children.push(left);
            children.extend(split.rights);
            let parted = Node::split_internal_parts(split.up_keys, split.up_vals, children);
            self.root = Some(Arc::new(Node::Internal {
                keys: parted.keys,
                values: parted.values,
                children: parted.children,
            }));
            split = parted.split;
        }
        loop {
            let collapse_to = match self.root.as_deref() {
                Some(Node::Leaf { keys, .. }) if keys.is_empty() => Some(None),
                Some(Node::Internal { keys, children, .. }) if keys.is_empty() => {
                    Some(children.first().cloned())
                }
                _ => None,
            };
            match collapse_to {
                Some(next_root) => self.root = next_root,
                None => break,
            }
        }
        if len_delta > 0 {
            if let Some(next_len) = self.len.checked_add(len_delta.unsigned_abs()) {
                self.len = next_len;
            }
        } else if len_delta < 0 {
            if let Some(next_len) = self.len.checked_sub(len_delta.unsigned_abs()) {
                self.len = next_len;
            }
        }
    }

    pub(crate) fn remove(&mut self, key: &K) -> Option<V> {
        let root_arc = self.root.as_mut()?;
        let removed = Arc::make_mut(root_arc).remove(key)?;
        if let Some(next_len) = self.len.checked_sub(1_usize) {
            self.len = next_len;
        }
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
                        if let Some(next_idx) = idx.checked_add(1_usize) {
                            if next_idx < keys.len() {
                                self.stack.push((node, next_idx));
                            }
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
                        if let Some(next_idx) = idx.checked_add(1_usize) {
                            self.stack.push((node, next_idx));
                            if let Some(right_child) = children.get(next_idx) {
                                PagedMap::push_leftmost(&mut self.stack, right_child);
                            }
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
    pub(crate) fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    #[must_use]
    #[inline]
    pub(crate) fn contains(&self, key: &K) -> bool {
        self.map.contains_key(key)
    }

    #[cfg(test)]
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

    /// Sort `edits` once and apply all upserts/removals in a single bulk B-tree
    /// traversal (duplicate keys resolved last-write-wins, empty leaves pruned).
    #[cfg(test)]
    pub(crate) fn apply_sorted_edits(&mut self, edits: &mut [(OrderKey, Option<Arc<T>>)]) {
        self.map.apply_sorted_edits(edits);
    }

    /// Apply a strictly ascending, deduplicated slice of edits in one B-tree
    /// traversal, invoking `on_dirty(key, inserted)` for every mutated key.
    pub(crate) fn apply_deduped_sorted_edits(
        &mut self,
        edits: &[(OrderKey, Option<Arc<T>>)],
        on_dirty: impl FnMut(OrderKey, bool),
    ) {
        self.map.apply_deduped_sorted_edits(edits, on_dirty);
    }

    pub(crate) fn remove(&mut self, key: OrderKey) -> Option<Arc<T>> {
        self.map.remove(&key)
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

// ---------------------------------------------------------------------------
// Flat 2-level CoW chunked slot map (`SlotPagedMap<V>`), bitset (`SlotPagedSet`),
// and inline small sorted set (`SmallRevSet<T>`).
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct LeafChunk<V> {
    present: u64,
    values: Vec<V>,
}

impl<V> LeafChunk<V> {
    #[inline]
    const fn new() -> Self {
        Self {
            present: 0,
            values: Vec::new(),
        }
    }

    #[inline]
    fn get(&self, bit_idx: usize) -> Option<&V> {
        let bit = bit_for(bit_idx)?;
        if (self.present & bit) == 0 {
            return None;
        }
        self.values.get(rank_in_mask(self.present, bit_idx))
    }

    #[inline]
    fn get_mut(&mut self, bit_idx: usize) -> Option<&mut V> {
        let bit = bit_for(bit_idx)?;
        if (self.present & bit) == 0 {
            return None;
        }
        let pos = rank_in_mask(self.present, bit_idx);
        self.values.get_mut(pos)
    }

    #[inline]
    fn contains(&self, bit_idx: usize) -> bool {
        bit_for(bit_idx).is_some_and(|bit| (self.present & bit) != 0)
    }

    fn insert(&mut self, bit_idx: usize, value: V) -> Option<V> {
        let bit = bit_for(bit_idx)?;
        let pos = rank_in_mask(self.present, bit_idx);
        if (self.present & bit) != 0 {
            Some(std::mem::replace(&mut self.values[pos], value))
        } else {
            self.present |= bit;
            self.values.insert(pos, value);
            None
        }
    }

    fn remove(&mut self, bit_idx: usize) -> Option<V> {
        let bit = bit_for(bit_idx)?;
        if (self.present & bit) == 0 {
            return None;
        }
        let pos = rank_in_mask(self.present, bit_idx);
        self.present &= !bit;
        Some(self.values.remove(pos))
    }

    #[inline]
    fn first(&self) -> Option<(usize, &V)> {
        if self.present == 0 {
            return None;
        }
        let bit_idx = index_from_u32(self.present.trailing_zeros());
        self.values.first().map(|v| (bit_idx, v))
    }

    #[inline]
    fn last(&self) -> Option<(usize, &V)> {
        if self.present == 0 {
            return None;
        }
        let bit_idx = SLOT_LEAF_MASK.checked_sub(index_from_u32(self.present.leading_zeros()))?;
        self.values.last().map(|v| (bit_idx, v))
    }
}

#[derive(Debug)]
struct SuperChunk<V> {
    present: u64,
    leaves: [Option<Arc<LeafChunk<V>>>; SLOT_SUPER_LEN],
}

impl<V> Clone for SuperChunk<V> {
    fn clone(&self) -> Self {
        Self {
            present: self.present,
            leaves: self.leaves.clone(),
        }
    }
}

impl<V> SuperChunk<V> {
    fn new() -> Self {
        Self {
            present: 0,
            leaves: std::array::from_fn(|_| None),
        }
    }

    #[inline]
    fn is_empty(&self) -> bool {
        self.present == 0
    }

    #[inline]
    fn get(&self, sub_idx: usize, bit_idx: usize) -> Option<&V> {
        self.leaves[sub_idx].as_deref()?.get(bit_idx)
    }

    #[inline]
    fn contains(&self, sub_idx: usize, bit_idx: usize) -> bool {
        self.leaves[sub_idx]
            .as_deref()
            .is_some_and(|leaf| leaf.contains(bit_idx))
    }

    fn first(&self) -> Option<(usize, &V)> {
        if self.present == 0 {
            return None;
        }
        let sub_idx = index_from_u32(self.present.trailing_zeros());
        let (bit_idx, v) = self.leaves[sub_idx].as_deref()?.first()?;
        let sub_base = sub_idx.checked_mul(SLOT_LEAF_LEN)?;
        Some((sub_base | bit_idx, v))
    }

    fn last(&self) -> Option<(usize, &V)> {
        if self.present == 0 {
            return None;
        }
        let sub_idx = SLOT_SUPER_MASK.checked_sub(index_from_u32(self.present.leading_zeros()))?;
        let (bit_idx, v) = self.leaves[sub_idx].as_deref()?.last()?;
        let sub_base = sub_idx.checked_mul(SLOT_LEAF_LEN)?;
        Some((sub_base | bit_idx, v))
    }
}

impl<V: Clone> SuperChunk<V> {
    fn get_mut(&mut self, sub_idx: usize, bit_idx: usize) -> Option<&mut V> {
        let leaf = self.leaves[sub_idx].as_mut()?;
        if !leaf.contains(bit_idx) {
            return None;
        }
        Arc::make_mut(leaf).get_mut(bit_idx)
    }

    fn insert(&mut self, sub_idx: usize, bit_idx: usize, value: V) -> Option<V> {
        let bit = bit_for(sub_idx)?;
        self.present |= bit;
        let leaf = self.leaves[sub_idx].get_or_insert_with(|| Arc::new(LeafChunk::new()));
        Arc::make_mut(leaf).insert(bit_idx, value)
    }

    fn remove(&mut self, sub_idx: usize, bit_idx: usize) -> Option<V> {
        let leaf = self.leaves[sub_idx].as_mut()?;
        if !leaf.contains(bit_idx) {
            return None;
        }
        let bit = bit_for(sub_idx)?;
        let leaf_mut = Arc::make_mut(leaf);
        let removed = leaf_mut.remove(bit_idx);
        if leaf_mut.present == 0 {
            self.leaves[sub_idx] = None;
            self.present &= !bit;
        }
        removed
    }
}

/// One difference yielded by [`SlotPagedMap::diff_each`].
#[derive(Debug, PartialEq, Eq)]
pub enum SlotDiffEntry<'a, V> {
    /// Slot was present in `self` and removed in `other`.
    Removed(i64, &'a V),
    /// Slot was absent in `self` and added in `other`.
    Added(i64, &'a V),
    /// Slot was present in both `self` and `other` with different values.
    Updated(i64, &'a V, &'a V),
}

/// Persistent 2-level copy-on-write (`CoW`) chunked slot map keyed by `i64`.
///
/// Dense slots in `0..MAX_DENSE_SLOT` (`4,194,304`) live in a 2-level `64 x 64`
/// (`4,096`-slot super-chunk, `64`-slot bitmask-packed leaf) `Arc` radix array,
/// giving `O(1)` lookup, compact memory on sparse slot subsets, and `Arc::ptr_eq`
/// subtree skipping at both super-chunk and leaf levels during diffs. Out-of-range
/// slots (negative or `>= MAX_DENSE_SLOT`) transparently fall back to an ordered
/// overflow [`PagedMap`].
#[derive(Debug)]
pub struct SlotPagedMap<V> {
    top: Vec<Option<Arc<SuperChunk<V>>>>,
    overflow: Option<Box<PagedMap<i64, V>>>,
    len: usize,
}

impl<V> Clone for SlotPagedMap<V> {
    #[inline]
    fn clone(&self) -> Self {
        Self {
            top: self.top.clone(),
            overflow: self.overflow.clone(),
            len: self.len,
        }
    }
}

impl<V> Default for SlotPagedMap<V> {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl<V> SlotPagedMap<V> {
    /// Empty persistent slot map.
    #[must_use]
    #[inline]
    pub const fn new() -> Self {
        Self {
            top: Vec::new(),
            overflow: None,
            len: 0,
        }
    }

    /// Number of populated slots.
    #[must_use]
    #[inline]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Whether no slot is populated.
    #[must_use]
    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn trim_top(&mut self) {
        while self.top.last().is_some_and(Option::is_none) {
            self.top.pop();
        }
    }
}

impl<V: Clone> SlotPagedMap<V> {
    /// Look up the value stored at `slot` in `O(1)` for dense slots.
    #[must_use]
    #[inline]
    pub fn get(&self, slot: i64) -> Option<&V> {
        if let Some(idx) = dense_slot_index(slot) {
            let super_idx = idx >> SLOT_SUPER_SHIFT;
            let sub_idx = (idx >> SLOT_LEAF_BITS) & SLOT_SUPER_MASK;
            let bit_idx = idx & SLOT_LEAF_MASK;
            self.top.get(super_idx)?.as_deref()?.get(sub_idx, bit_idx)
        } else {
            self.overflow.as_deref()?.get(&slot)
        }
    }

    /// Whether `slot` is populated.
    #[must_use]
    #[inline]
    pub fn contains_key(&self, slot: i64) -> bool {
        if let Some(idx) = dense_slot_index(slot) {
            let super_idx = idx >> SLOT_SUPER_SHIFT;
            let sub_idx = (idx >> SLOT_LEAF_BITS) & SLOT_SUPER_MASK;
            let bit_idx = idx & SLOT_LEAF_MASK;
            self.top
                .get(super_idx)
                .and_then(Option::as_deref)
                .is_some_and(|sc| sc.contains(sub_idx, bit_idx))
        } else {
            self.overflow
                .as_deref()
                .is_some_and(|ov| ov.contains_key(&slot))
        }
    }

    /// Mutable access to an existing dense slot via copy-on-write (returns `None`
    /// with zero allocation or `Arc` clone when `slot` is absent).
    pub(crate) fn get_mut_dense(&mut self, slot: i64) -> Option<&mut V> {
        let idx = dense_slot_index(slot)?;
        let super_idx = idx >> SLOT_SUPER_SHIFT;
        let sub_idx = (idx >> SLOT_LEAF_BITS) & SLOT_SUPER_MASK;
        let bit_idx = idx & SLOT_LEAF_MASK;
        let super_arc = self.top.get_mut(super_idx)?.as_mut()?;
        if !super_arc.contains(sub_idx, bit_idx) {
            return None;
        }
        Arc::make_mut(super_arc).get_mut(sub_idx, bit_idx)
    }

    /// Insert or replace `value` at `slot`, returning any displaced value.
    pub fn insert(&mut self, slot: i64, value: V) -> Option<V> {
        if let Some(idx) = dense_slot_index(slot) {
            let super_idx = idx >> SLOT_SUPER_SHIFT;
            let sub_idx = (idx >> SLOT_LEAF_BITS) & SLOT_SUPER_MASK;
            let bit_idx = idx & SLOT_LEAF_MASK;
            if super_idx >= self.top.len() {
                let new_len = super_idx.checked_add(1_usize)?;
                self.top.resize_with(new_len, || None);
            }
            let super_arc = self.top[super_idx].get_or_insert_with(|| Arc::new(SuperChunk::new()));
            let prev = Arc::make_mut(super_arc).insert(sub_idx, bit_idx, value);
            if prev.is_none() {
                if let Some(next_len) = self.len.checked_add(1_usize) {
                    self.len = next_len;
                }
            }
            prev
        } else {
            let ov = self
                .overflow
                .get_or_insert_with(|| Box::new(PagedMap::new()));
            let prev = ov.insert(slot, value);
            if prev.is_none() {
                if let Some(next_len) = self.len.checked_add(1_usize) {
                    self.len = next_len;
                }
            }
            prev
        }
    }

    /// Insert a sorted slice of `(slot, value)` pairs, performing at most one
    /// `Arc::make_mut` clone per touched `SuperChunk` and `LeafChunk`.
    pub fn insert_batch_sorted(&mut self, items: impl IntoIterator<Item = (i64, V)>) {
        let mut iter = items.into_iter().peekable();
        let mut prev_dense: Option<usize> = None;
        while let Some(&(slot, _)) = iter.peek() {
            let Some(idx) = dense_slot_index(slot) else {
                if let Some((s, v)) = iter.next() {
                    self.insert(s, v);
                }
                continue;
            };
            if prev_dense.is_some_and(|p| idx < p) {
                if let Some((s, v)) = iter.next() {
                    self.insert(s, v);
                }
                continue;
            }
            let super_idx = idx >> SLOT_SUPER_SHIFT;
            if super_idx >= self.top.len() {
                let Some(new_len) = super_idx.checked_add(1_usize) else {
                    break;
                };
                self.top.resize_with(new_len, || None);
            }
            let super_arc = self.top[super_idx].get_or_insert_with(|| Arc::new(SuperChunk::new()));
            let super_mut = Arc::make_mut(super_arc);
            while let Some(&(next_slot, _)) = iter.peek() {
                let Some(next_idx) = dense_slot_index(next_slot) else {
                    break;
                };
                if prev_dense.is_some_and(|p| next_idx < p) {
                    break;
                }
                if (next_idx >> SLOT_SUPER_SHIFT) != super_idx {
                    break;
                }
                let sub_idx = (next_idx >> SLOT_LEAF_BITS) & SLOT_SUPER_MASK;
                let Some(sub_bit) = bit_for(sub_idx) else {
                    break;
                };
                super_mut.present |= sub_bit;
                let leaf_arc =
                    super_mut.leaves[sub_idx].get_or_insert_with(|| Arc::new(LeafChunk::new()));
                let leaf_mut = Arc::make_mut(leaf_arc);
                while let Some(&(leaf_slot, _)) = iter.peek() {
                    let Some(leaf_idx) = dense_slot_index(leaf_slot) else {
                        break;
                    };
                    if prev_dense.is_some_and(|p| leaf_idx < p) {
                        break;
                    }
                    if (leaf_idx >> SLOT_LEAF_BITS) != (next_idx >> SLOT_LEAF_BITS) {
                        break;
                    }
                    if let Some((_, val)) = iter.next() {
                        let bit_idx = leaf_idx & SLOT_LEAF_MASK;
                        if leaf_mut.insert(bit_idx, val).is_none() {
                            if let Some(next_len) = self.len.checked_add(1_usize) {
                                self.len = next_len;
                            }
                        }
                        prev_dense = Some(leaf_idx);
                    }
                }
            }
        }
    }

    /// Apply a strictly ascending, deduplicated stream of `(slot, Option<V>)`
    /// mutations, performing at most one `Arc::make_mut` clone per touched
    /// `SuperChunk` and `LeafChunk` (and zero clones for removals of absent slots).
    pub(crate) fn apply_sorted_mutations(
        &mut self,
        items: impl IntoIterator<Item = (i64, Option<V>)>,
    ) {
        let mut iter = items.into_iter().peekable();
        let mut prev_dense: Option<usize> = None;
        while let Some((slot, _)) = iter.peek() {
            let slot = *slot;
            let Some(idx) = dense_slot_index(slot) else {
                if let Some((s, v_opt)) = iter.next() {
                    match v_opt {
                        Some(v) => {
                            self.insert(s, v);
                        }
                        None => {
                            self.remove(s);
                        }
                    }
                }
                continue;
            };
            if prev_dense.is_some_and(|p| idx < p) {
                if let Some((s, v_opt)) = iter.next() {
                    match v_opt {
                        Some(v) => {
                            self.insert(s, v);
                        }
                        None => {
                            self.remove(s);
                        }
                    }
                }
                continue;
            }
            let super_idx = idx >> SLOT_SUPER_SHIFT;
            let mut super_cloned = false;
            while let Some((next_slot, _)) = iter.peek() {
                let next_slot = *next_slot;
                let Some(next_idx) = dense_slot_index(next_slot) else {
                    break;
                };
                if prev_dense.is_some_and(|p| next_idx < p) {
                    break;
                }
                if (next_idx >> SLOT_SUPER_SHIFT) != super_idx {
                    break;
                }
                let sub_idx = (next_idx >> SLOT_LEAF_BITS) & SLOT_SUPER_MASK;
                let leaf_id = next_idx >> SLOT_LEAF_BITS;
                let mut leaf_cloned = false;
                while let Some((leaf_slot, _)) = iter.peek() {
                    let leaf_slot = *leaf_slot;
                    let Some(leaf_idx) = dense_slot_index(leaf_slot) else {
                        break;
                    };
                    if prev_dense.is_some_and(|p| leaf_idx < p) {
                        break;
                    }
                    if (leaf_idx >> SLOT_LEAF_BITS) != leaf_id {
                        break;
                    }
                    let Some((_, val_opt)) = iter.next() else {
                        break;
                    };
                    prev_dense = Some(leaf_idx);
                    let bit_idx = leaf_idx & SLOT_LEAF_MASK;
                    match val_opt {
                        Some(val) => {
                            if super_idx >= self.top.len() {
                                let Some(new_len) = super_idx.checked_add(1_usize) else {
                                    break;
                                };
                                self.top.resize_with(new_len, || None);
                            }
                            let super_arc = self.top[super_idx]
                                .get_or_insert_with(|| Arc::new(SuperChunk::new()));
                            super_cloned = true;
                            let sm = Arc::make_mut(super_arc);
                            let Some(sub_bit) = bit_for(sub_idx) else {
                                break;
                            };
                            sm.present |= sub_bit;
                            let leaf_arc = sm.leaves[sub_idx]
                                .get_or_insert_with(|| Arc::new(LeafChunk::new()));
                            leaf_cloned = true;
                            let lm = Arc::make_mut(leaf_arc);
                            if lm.insert(bit_idx, val).is_none() {
                                if let Some(next_len) = self.len.checked_add(1_usize) {
                                    self.len = next_len;
                                }
                            }
                        }
                        None => {
                            let present = self
                                .top
                                .get(super_idx)
                                .and_then(Option::as_deref)
                                .is_some_and(|sc| sc.contains(sub_idx, bit_idx));
                            if !present {
                                continue;
                            }
                            let Some(super_arc) =
                                self.top.get_mut(super_idx).and_then(Option::as_mut)
                            else {
                                continue;
                            };
                            super_cloned = true;
                            let sm = Arc::make_mut(super_arc);
                            let Some(leaf_arc) = sm.leaves[sub_idx].as_mut() else {
                                continue;
                            };
                            leaf_cloned = true;
                            let lm = Arc::make_mut(leaf_arc);
                            if lm.remove(bit_idx).is_some() {
                                if let Some(next_len) = self.len.checked_sub(1_usize) {
                                    self.len = next_len;
                                }
                            }
                        }
                    }
                }
                if leaf_cloned {
                    if let Some(super_arc) = self.top.get_mut(super_idx).and_then(Option::as_mut) {
                        let empty_leaf = super_arc.leaves[sub_idx]
                            .as_deref()
                            .is_some_and(|l| l.present == 0);
                        if empty_leaf {
                            let sm = Arc::make_mut(super_arc);
                            sm.leaves[sub_idx] = None;
                            if let Some(sub_bit) = bit_for(sub_idx) {
                                sm.present &= !sub_bit;
                            }
                        }
                    }
                }
            }
            if super_cloned {
                let empty_super = self
                    .top
                    .get(super_idx)
                    .and_then(Option::as_deref)
                    .is_some_and(SuperChunk::is_empty);
                if empty_super {
                    self.top[super_idx] = None;
                    self.trim_top();
                }
            }
        }
    }

    /// Remove `slot` if present, returning its prior value with zero copy-on-write
    /// churn when `slot` is absent.
    pub fn remove(&mut self, slot: i64) -> Option<V> {
        if let Some(idx) = dense_slot_index(slot) {
            let super_idx = idx >> SLOT_SUPER_SHIFT;
            let sub_idx = (idx >> SLOT_LEAF_BITS) & SLOT_SUPER_MASK;
            let bit_idx = idx & SLOT_LEAF_MASK;
            let super_arc = self.top.get_mut(super_idx)?.as_mut()?;
            if !super_arc.contains(sub_idx, bit_idx) {
                return None;
            }
            let super_mut = Arc::make_mut(super_arc);
            let removed = super_mut.remove(sub_idx, bit_idx)?;
            if super_mut.is_empty() {
                self.top[super_idx] = None;
                self.trim_top();
            }
            if let Some(next_len) = self.len.checked_sub(1_usize) {
                self.len = next_len;
            }
            Some(removed)
        } else {
            let ov = self.overflow.as_deref_mut()?;
            let removed = ov.remove(&slot)?;
            if ov.is_empty() {
                self.overflow = None;
            }
            if let Some(next_len) = self.len.checked_sub(1_usize) {
                self.len = next_len;
            }
            Some(removed)
        }
    }

    /// Smallest `(slot, &V)` in ascending `i64` order.
    #[must_use]
    pub fn first(&self) -> Option<(i64, &V)> {
        if let Some(ov) = self.overflow.as_deref() {
            if let Some((k, v)) = ov.first() {
                if k < 0 {
                    return Some((k, v));
                }
            }
        }
        for (super_idx, slot_opt) in self.top.iter().enumerate() {
            if let Some(sc) = slot_opt.as_deref() {
                if let Some((off, v)) = sc.first() {
                    let base = super_idx.checked_mul(SLOT_SUPER_SPAN)?;
                    return Some((slot_from_dense(base | off), v));
                }
            }
        }
        self.overflow.as_deref()?.first()
    }

    /// Largest `(slot, &V)` in ascending `i64` order.
    #[must_use]
    pub fn last(&self) -> Option<(i64, &V)> {
        if let Some(ov) = self.overflow.as_deref() {
            if let Some((k, v)) = ov.last() {
                if k >= slot_from_dense(MAX_DENSE_SLOT) {
                    return Some((k, v));
                }
            }
        }
        for (super_idx, slot_opt) in self.top.iter().enumerate().rev() {
            if let Some(sc) = slot_opt.as_deref() {
                if let Some((off, v)) = sc.last() {
                    let base = super_idx.checked_mul(SLOT_SUPER_SPAN)?;
                    return Some((slot_from_dense(base | off), v));
                }
            }
        }
        self.overflow.as_deref()?.last()
    }

    /// Build a [`SlotPagedMap`] directly from an iterator of `(slot, value)` pairs.
    /// When the input is ascending over dense slots, constructs chunks linearly
    /// with zero intermediate `Arc::make_mut` lookups.
    #[must_use]
    pub fn from_sorted_iter(iter: impl IntoIterator<Item = (i64, V)>) -> Self {
        let mut map = Self::new();
        let mut cur_super_idx: Option<usize> = None;
        let mut cur_super: Option<SuperChunk<V>> = None;
        let mut cur_sub_idx: Option<usize> = None;
        let mut cur_leaf: Option<LeafChunk<V>> = None;
        let mut last_dense: Option<usize> = None;

        let flush_leaf = |cur_super: &mut Option<SuperChunk<V>>,
                          cur_sub_idx: &mut Option<usize>,
                          cur_leaf: &mut Option<LeafChunk<V>>| {
            if let (Some(sub), Some(leaf)) = (cur_sub_idx.take(), cur_leaf.take()) {
                if leaf.present != 0 {
                    if let Some(sub_bit) = bit_for(sub) {
                        let sc = cur_super.get_or_insert_with(SuperChunk::new);
                        sc.present |= sub_bit;
                        sc.leaves[sub] = Some(Arc::new(leaf));
                    }
                }
            }
        };

        let flush_super = |map: &mut Self,
                           cur_super_idx: &mut Option<usize>,
                           cur_super: &mut Option<SuperChunk<V>>,
                           cur_sub_idx: &mut Option<usize>,
                           cur_leaf: &mut Option<LeafChunk<V>>| {
            flush_leaf(cur_super, cur_sub_idx, cur_leaf);
            if let (Some(sidx), Some(sc)) = (cur_super_idx.take(), cur_super.take()) {
                if !sc.is_empty() {
                    if sidx >= map.top.len() {
                        let Some(new_len) = sidx.checked_add(1_usize) else {
                            return;
                        };
                        map.top.resize_with(new_len, || None);
                    }
                    map.top[sidx] = Some(Arc::new(sc));
                }
            }
        };

        for (slot, val) in iter {
            if let Some(idx) = dense_slot_index(slot) {
                if last_dense.is_none_or(|prev| idx > prev) {
                    let sidx = idx >> SLOT_SUPER_SHIFT;
                    let sub_idx = (idx >> SLOT_LEAF_BITS) & SLOT_SUPER_MASK;
                    let bit_idx = idx & SLOT_LEAF_MASK;
                    if cur_super_idx != Some(sidx) {
                        flush_super(
                            &mut map,
                            &mut cur_super_idx,
                            &mut cur_super,
                            &mut cur_sub_idx,
                            &mut cur_leaf,
                        );
                        cur_super_idx = Some(sidx);
                        cur_super = Some(SuperChunk::new());
                    }
                    if cur_sub_idx != Some(sub_idx) {
                        flush_leaf(&mut cur_super, &mut cur_sub_idx, &mut cur_leaf);
                        cur_sub_idx = Some(sub_idx);
                        cur_leaf = Some(LeafChunk::new());
                    }
                    if let (Some(leaf), Some(bit)) = (cur_leaf.as_mut(), bit_for(bit_idx)) {
                        leaf.present |= bit;
                        leaf.values.push(val);
                        last_dense = Some(idx);
                        if let Some(next_len) = map.len.checked_add(1_usize) {
                            map.len = next_len;
                        }
                        continue;
                    }
                }
            }
            // Out-of-order, duplicate, or overflow slot: flush builder state and use `insert`.
            flush_super(
                &mut map,
                &mut cur_super_idx,
                &mut cur_super,
                &mut cur_sub_idx,
                &mut cur_leaf,
            );
            last_dense = Some(usize::MAX);
            map.insert(slot, val);
        }

        flush_super(
            &mut map,
            &mut cur_super_idx,
            &mut cur_super,
            &mut cur_sub_idx,
            &mut cur_leaf,
        );
        map
    }

    /// Iterate over `(slot, &V)` pairs in exact ascending `i64` order.
    pub fn iter(&self) -> SlotPagedMapIter<'_, V> {
        let mut neg = Vec::new();
        let mut pos = Vec::new();
        if let Some(ov) = self.overflow.as_deref() {
            for (k, v) in ov.iter() {
                if k < 0 {
                    neg.push((k, v));
                } else {
                    pos.push((k, v));
                }
            }
        }
        SlotPagedMapIter {
            neg: neg.into_iter(),
            top: &self.top,
            super_idx: 0,
            sub_mask: 0,
            cur_super: None,
            cur_sub_idx: 0,
            leaf_mask: 0,
            cur_leaf: None,
            leaf_val_pos: 0,
            pos: pos.into_iter(),
            phase: IterPhase::Neg,
        }
    }

    /// Visit every slot where `self` (before) and `other` (after) differ in exact
    /// ascending `i64` order, skipping identical `Arc::ptr_eq` super-chunks
    /// (`4,096` slots) and leaf chunks (`64` slots) in `O(1)`.
    pub fn diff_each<'a>(
        &'a self,
        other: &'a Self,
        same_val: impl Fn(&V, &V) -> bool,
        mut on_diff: impl FnMut(SlotDiffEntry<'a, V>),
    ) {
        // 1. Negative overflow entries (< 0).
        let (a_neg, a_pos) = split_overflow(self.overflow.as_deref());
        let (b_neg, b_pos) = split_overflow(other.overflow.as_deref());
        diff_sorted_slices(&a_neg, &b_neg, &same_val, &mut on_diff);

        // 2. Dense 2-level CoW chunks (`0..MAX_DENSE_SLOT`).
        let max_super = self.top.len().max(other.top.len());
        for sidx in 0..max_super {
            let a_sc = self.top.get(sidx).and_then(Option::as_ref);
            let b_sc = other.top.get(sidx).and_then(Option::as_ref);
            let Some(super_base) = sidx.checked_mul(SLOT_SUPER_SPAN) else {
                continue;
            };
            match (a_sc, b_sc) {
                (None, None) => {}
                (Some(a), Some(b)) if Arc::ptr_eq(a, b) => {}
                (Some(a), None) => {
                    visit_super(a, super_base, &mut |slot, v| {
                        on_diff(SlotDiffEntry::Removed(slot, v));
                    });
                }
                (None, Some(b)) => {
                    visit_super(b, super_base, &mut |slot, v| {
                        on_diff(SlotDiffEntry::Added(slot, v));
                    });
                }
                (Some(a), Some(b)) => {
                    let mut sub_bits = a.present | b.present;
                    while let Some((sub_idx, _)) = pop_lowest_bit(&mut sub_bits) {
                        let leaf_base = super_base | (sub_idx << SLOT_LEAF_BITS);
                        match (&a.leaves[sub_idx], &b.leaves[sub_idx]) {
                            (None, None) => {}
                            (Some(la), Some(lb)) if Arc::ptr_eq(la, lb) => {}
                            (Some(la), None) => {
                                visit_leaf(la, leaf_base, &mut |slot, v| {
                                    on_diff(SlotDiffEntry::Removed(slot, v));
                                });
                            }
                            (None, Some(lb)) => {
                                visit_leaf(lb, leaf_base, &mut |slot, v| {
                                    on_diff(SlotDiffEntry::Added(slot, v));
                                });
                            }
                            (Some(la), Some(lb)) => {
                                let mut a_pos_idx = 0_usize;
                                let mut b_pos_idx = 0_usize;
                                let mut bits = la.present | lb.present;
                                while let Some((bit_idx, bit)) = pop_lowest_bit(&mut bits) {
                                    let slot = slot_from_dense(leaf_base | bit_idx);
                                    let in_a = (la.present & bit) != 0;
                                    let in_b = (lb.present & bit) != 0;
                                    match (in_a, in_b) {
                                        (true, false) => {
                                            on_diff(SlotDiffEntry::Removed(
                                                slot,
                                                &la.values[a_pos_idx],
                                            ));
                                            if let Some(next_pos) = a_pos_idx.checked_add(1_usize) {
                                                a_pos_idx = next_pos;
                                            }
                                        }
                                        (false, true) => {
                                            on_diff(SlotDiffEntry::Added(
                                                slot,
                                                &lb.values[b_pos_idx],
                                            ));
                                            if let Some(next_pos) = b_pos_idx.checked_add(1_usize) {
                                                b_pos_idx = next_pos;
                                            }
                                        }
                                        (true, true) => {
                                            let va = &la.values[a_pos_idx];
                                            let vb = &lb.values[b_pos_idx];
                                            if !same_val(va, vb) {
                                                on_diff(SlotDiffEntry::Updated(slot, va, vb));
                                            }
                                            if let Some(next_pos) = a_pos_idx.checked_add(1_usize) {
                                                a_pos_idx = next_pos;
                                            }
                                            if let Some(next_pos) = b_pos_idx.checked_add(1_usize) {
                                                b_pos_idx = next_pos;
                                            }
                                        }
                                        (false, false) => {}
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // 3. Positive overflow entries (>= MAX_DENSE_SLOT).
        diff_sorted_slices(&a_pos, &b_pos, &same_val, &mut on_diff);
    }
}

type SlotSlice<'a, V> = Vec<(i64, &'a V)>;

fn split_overflow<V: Clone>(ov: Option<&PagedMap<i64, V>>) -> (SlotSlice<'_, V>, SlotSlice<'_, V>) {
    let mut neg = Vec::new();
    let mut pos = Vec::new();
    if let Some(ov) = ov {
        for (k, v) in ov.iter() {
            if k < 0 {
                neg.push((k, v));
            } else {
                pos.push((k, v));
            }
        }
    }
    (neg, pos)
}

fn diff_sorted_slices<'a, V>(
    a: &[(i64, &'a V)],
    b: &[(i64, &'a V)],
    same_val: &impl Fn(&V, &V) -> bool,
    on_diff: &mut impl FnMut(SlotDiffEntry<'a, V>),
) {
    let mut i = 0_usize;
    let mut j = 0_usize;
    while i < a.len() && j < b.len() {
        let (ak, av) = a[i];
        let (bk, bv) = b[j];
        match ak.cmp(&bk) {
            std::cmp::Ordering::Less => {
                on_diff(SlotDiffEntry::Removed(ak, av));
                let Some(next_i) = i.checked_add(1_usize) else {
                    break;
                };
                i = next_i;
            }
            std::cmp::Ordering::Greater => {
                on_diff(SlotDiffEntry::Added(bk, bv));
                let Some(next_j) = j.checked_add(1_usize) else {
                    break;
                };
                j = next_j;
            }
            std::cmp::Ordering::Equal => {
                if !same_val(av, bv) {
                    on_diff(SlotDiffEntry::Updated(ak, av, bv));
                }
                let Some(next_i) = i.checked_add(1_usize) else {
                    break;
                };
                let Some(next_j) = j.checked_add(1_usize) else {
                    break;
                };
                i = next_i;
                j = next_j;
            }
        }
    }
    while i < a.len() {
        on_diff(SlotDiffEntry::Removed(a[i].0, a[i].1));
        let Some(next_i) = i.checked_add(1_usize) else {
            break;
        };
        i = next_i;
    }
    while j < b.len() {
        on_diff(SlotDiffEntry::Added(b[j].0, b[j].1));
        let Some(next_j) = j.checked_add(1_usize) else {
            break;
        };
        j = next_j;
    }
}

fn visit_super<'a, V>(sc: &'a SuperChunk<V>, super_base: usize, f: &mut impl FnMut(i64, &'a V)) {
    let mut sub_bits = sc.present;
    while let Some((sub_idx, _)) = pop_lowest_bit(&mut sub_bits) {
        if let Some(leaf) = sc.leaves[sub_idx].as_deref() {
            visit_leaf(leaf, super_base | (sub_idx << SLOT_LEAF_BITS), f);
        }
    }
}

fn visit_leaf<'a, V>(leaf: &'a LeafChunk<V>, leaf_base: usize, f: &mut impl FnMut(i64, &'a V)) {
    let mut bits = leaf.present;
    let mut pos = 0_usize;
    while let Some((bit_idx, _)) = pop_lowest_bit(&mut bits) {
        f(slot_from_dense(leaf_base | bit_idx), &leaf.values[pos]);
        if let Some(next_pos) = pos.checked_add(1_usize) {
            pos = next_pos;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum IterPhase {
    Neg,
    Dense,
    Pos,
}

/// Exact ascending `i64` iterator over a [`SlotPagedMap`].
pub struct SlotPagedMapIter<'a, V> {
    neg: std::vec::IntoIter<(i64, &'a V)>,
    top: &'a [Option<Arc<SuperChunk<V>>>],
    super_idx: usize,
    sub_mask: u64,
    cur_super: Option<&'a SuperChunk<V>>,
    cur_sub_idx: usize,
    leaf_mask: u64,
    cur_leaf: Option<&'a LeafChunk<V>>,
    leaf_val_pos: usize,
    pos: std::vec::IntoIter<(i64, &'a V)>,
    phase: IterPhase,
}

impl<'a, V> Iterator for SlotPagedMapIter<'a, V> {
    type Item = (i64, &'a V);

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            match self.phase {
                IterPhase::Neg => {
                    if let Some(item) = self.neg.next() {
                        return Some(item);
                    }
                    self.phase = IterPhase::Dense;
                }
                IterPhase::Dense => {
                    if let Some((bit_idx, _)) = pop_lowest_bit(&mut self.leaf_mask) {
                        let pos = self.leaf_val_pos;
                        if let Some(next_pos) = self.leaf_val_pos.checked_add(1_usize) {
                            self.leaf_val_pos = next_pos;
                        }
                        let leaf = self.cur_leaf?;
                        let super_idx = self.super_idx.checked_sub(1_usize)?;
                        let super_base = super_idx.checked_mul(SLOT_SUPER_SPAN)?;
                        let sub_base = self.cur_sub_idx.checked_mul(SLOT_LEAF_LEN)?;
                        let slot_dense = super_base | sub_base | bit_idx;
                        return Some((slot_from_dense(slot_dense), &leaf.values[pos]));
                    }
                    if let Some((sub_idx, _)) = pop_lowest_bit(&mut self.sub_mask) {
                        if let Some(sc) = self.cur_super {
                            if let Some(leaf) = sc.leaves[sub_idx].as_deref() {
                                self.cur_sub_idx = sub_idx;
                                self.cur_leaf = Some(leaf);
                                self.leaf_mask = leaf.present;
                                self.leaf_val_pos = 0;
                                continue;
                            }
                        }
                    }
                    let mut found = false;
                    while self.super_idx < self.top.len() {
                        let idx = self.super_idx;
                        let Some(next_super) = self.super_idx.checked_add(1_usize) else {
                            break;
                        };
                        self.super_idx = next_super;
                        if let Some(sc) = self.top[idx].as_deref() {
                            if sc.present != 0 {
                                self.cur_super = Some(sc);
                                self.sub_mask = sc.present;
                                found = true;
                                break;
                            }
                        }
                    }
                    if !found {
                        self.phase = IterPhase::Pos;
                    }
                }
                IterPhase::Pos => return self.pos.next(),
            }
        }
    }
}

impl<'a, V: Clone> IntoIterator for &'a SlotPagedMap<V> {
    type Item = (i64, &'a V);
    type IntoIter = SlotPagedMapIter<'a, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// Dense `CoW` bitset chunk covering `4,096` consecutive slots (`520` bytes).
#[derive(Clone, Debug)]
struct BitChunk {
    words: [u64; SLOT_SUPER_LEN],
    count: u16,
}

impl BitChunk {
    #[inline]
    const fn new() -> Self {
        Self {
            words: [0; SLOT_SUPER_LEN],
            count: 0,
        }
    }

    #[inline]
    fn contains(&self, word_idx: usize, bit_idx: usize) -> bool {
        bit_for(bit_idx).is_some_and(|bit| (self.words[word_idx] & bit) != 0)
    }

    #[cfg(test)]
    fn first(&self) -> Option<usize> {
        for (word_idx, &word) in self.words.iter().enumerate() {
            if word != 0 {
                return Some((word_idx << SLOT_LEAF_BITS) | index_from_u32(word.trailing_zeros()));
            }
        }
        None
    }

    #[cfg(test)]
    fn last(&self) -> Option<usize> {
        for (word_idx, &word) in self.words.iter().enumerate().rev() {
            if word != 0 {
                let bit_idx = SLOT_LEAF_MASK - index_from_u32(word.leading_zeros());
                return Some((word_idx << SLOT_LEAF_BITS) | bit_idx);
            }
        }
        None
    }
}

/// Persistent copy-on-write (`CoW`) dense bitset keyed by `i64` slot.
///
/// Each leaf chunk covers `4,096` slots in `520` bytes (`299k` slots = `~38 KiB`).
/// Out-of-range slots fall back transparently to an ordered overflow [`PagedSet`].
#[derive(Debug)]
pub(crate) struct SlotPagedSet {
    chunks: Vec<Option<Arc<BitChunk>>>,
    overflow: Option<Box<PagedSet<i64>>>,
    len: usize,
}

impl Clone for SlotPagedSet {
    #[inline]
    fn clone(&self) -> Self {
        Self {
            chunks: self.chunks.clone(),
            overflow: self.overflow.clone(),
            len: self.len,
        }
    }
}

impl Default for SlotPagedSet {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl SlotPagedSet {
    #[must_use]
    #[inline]
    pub(crate) const fn new() -> Self {
        Self {
            chunks: Vec::new(),
            overflow: None,
            len: 0,
        }
    }

    #[must_use]
    #[inline]
    pub(crate) const fn len(&self) -> usize {
        self.len
    }

    #[must_use]
    #[inline]
    pub(crate) const fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[must_use]
    #[inline]
    pub(crate) fn contains(&self, slot: i64) -> bool {
        if let Some(idx) = dense_slot_index(slot) {
            let chunk_idx = idx >> SLOT_SUPER_SHIFT;
            let word_idx = (idx >> SLOT_LEAF_BITS) & SLOT_SUPER_MASK;
            let bit_idx = idx & SLOT_LEAF_MASK;
            self.chunks
                .get(chunk_idx)
                .and_then(Option::as_deref)
                .is_some_and(|chunk| chunk.contains(word_idx, bit_idx))
        } else {
            self.overflow
                .as_deref()
                .is_some_and(|ov| ov.contains(&slot))
        }
    }

    /// Build a [`SlotPagedSet`] directly from a strictly ascending iterator of
    /// slots without per-element `Arc::make_mut` clones.
    pub(crate) fn from_sorted_iter(iter: impl IntoIterator<Item = i64>) -> Self {
        let mut set = Self::new();
        let mut cur_chunk_idx: Option<usize> = None;
        let mut cur_chunk: Option<BitChunk> = None;
        let mut last_dense: Option<usize> = None;
        let flush = |set: &mut Self,
                     cur_chunk_idx: &mut Option<usize>,
                     cur_chunk: &mut Option<BitChunk>| {
            if let (Some(cidx), Some(chunk)) = (cur_chunk_idx.take(), cur_chunk.take()) {
                if chunk.count != 0 {
                    if cidx >= set.chunks.len() {
                        let Some(new_len) = cidx.checked_add(1_usize) else {
                            return;
                        };
                        set.chunks.resize_with(new_len, || None);
                    }
                    set.chunks[cidx] = Some(Arc::new(chunk));
                }
            }
        };
        for slot in iter {
            if let Some(idx) = dense_slot_index(slot) {
                if last_dense.is_none_or(|prev| idx > prev) {
                    let cidx = idx >> SLOT_SUPER_SHIFT;
                    let word_idx = (idx >> SLOT_LEAF_BITS) & SLOT_SUPER_MASK;
                    let bit_idx = idx & SLOT_LEAF_MASK;
                    if cur_chunk_idx != Some(cidx) {
                        flush(&mut set, &mut cur_chunk_idx, &mut cur_chunk);
                        cur_chunk_idx = Some(cidx);
                        cur_chunk = Some(BitChunk::new());
                    }
                    if let (Some(chunk), Some(bit)) = (cur_chunk.as_mut(), bit_for(bit_idx)) {
                        if let Some(next_count) = chunk.count.checked_add(1_u16) {
                            chunk.words[word_idx] |= bit;
                            chunk.count = next_count;
                            last_dense = Some(idx);
                            if let Some(next_len) = set.len.checked_add(1_usize) {
                                set.len = next_len;
                            }
                            continue;
                        }
                    }
                }
            }
            flush(&mut set, &mut cur_chunk_idx, &mut cur_chunk);
            last_dense = Some(usize::MAX);
            set.insert(slot);
        }
        flush(&mut set, &mut cur_chunk_idx, &mut cur_chunk);
        set
    }

    pub(crate) fn insert(&mut self, slot: i64) -> bool {
        if let Some(idx) = dense_slot_index(slot) {
            let chunk_idx = idx >> SLOT_SUPER_SHIFT;
            let word_idx = (idx >> SLOT_LEAF_BITS) & SLOT_SUPER_MASK;
            let bit_idx = idx & SLOT_LEAF_MASK;
            if self
                .chunks
                .get(chunk_idx)
                .and_then(Option::as_deref)
                .is_some_and(|c| c.contains(word_idx, bit_idx))
            {
                return false;
            }
            let Some(bit) = bit_for(bit_idx) else {
                return false;
            };
            if chunk_idx >= self.chunks.len() {
                let Some(new_len) = chunk_idx.checked_add(1_usize) else {
                    return false;
                };
                self.chunks.resize_with(new_len, || None);
            }
            let chunk_arc = self.chunks[chunk_idx].get_or_insert_with(|| Arc::new(BitChunk::new()));
            let chunk_mut = Arc::make_mut(chunk_arc);
            let Some(next_count) = chunk_mut.count.checked_add(1_u16) else {
                return false;
            };
            chunk_mut.words[word_idx] |= bit;
            chunk_mut.count = next_count;
            if let Some(next_len) = self.len.checked_add(1_usize) {
                self.len = next_len;
            }
            true
        } else {
            let ov = self
                .overflow
                .get_or_insert_with(|| Box::new(PagedSet::new()));
            if ov.insert(slot) {
                if let Some(next_len) = self.len.checked_add(1_usize) {
                    self.len = next_len;
                }
                true
            } else {
                false
            }
        }
    }

    pub(crate) fn remove(&mut self, slot: i64) -> bool {
        if let Some(idx) = dense_slot_index(slot) {
            let chunk_idx = idx >> SLOT_SUPER_SHIFT;
            let word_idx = (idx >> SLOT_LEAF_BITS) & SLOT_SUPER_MASK;
            let bit_idx = idx & SLOT_LEAF_MASK;
            let Some(chunk_arc) = self.chunks.get_mut(chunk_idx).and_then(Option::as_mut) else {
                return false;
            };
            if !chunk_arc.contains(word_idx, bit_idx) {
                return false;
            }
            let Some(bit) = bit_for(bit_idx) else {
                return false;
            };
            let chunk_mut = Arc::make_mut(chunk_arc);
            chunk_mut.words[word_idx] &= !bit;
            if let Some(next_count) = chunk_mut.count.checked_sub(1_u16) {
                chunk_mut.count = next_count;
            }
            if chunk_mut.count == 0 {
                self.chunks[chunk_idx] = None;
                while self.chunks.last().is_some_and(Option::is_none) {
                    self.chunks.pop();
                }
            }
            if let Some(next_len) = self.len.checked_sub(1_usize) {
                self.len = next_len;
            }
            true
        } else {
            let Some(ov) = self.overflow.as_deref_mut() else {
                return false;
            };
            if ov.remove(&slot) {
                if ov.is_empty() {
                    self.overflow = None;
                }
                if let Some(next_len) = self.len.checked_sub(1_usize) {
                    self.len = next_len;
                }
                true
            } else {
                false
            }
        }
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn first(&self) -> Option<i64> {
        if let Some(ov) = self.overflow.as_deref() {
            if let Some(k) = ov.first() {
                if k < 0 {
                    return Some(k);
                }
            }
        }
        for (chunk_idx, chunk_opt) in self.chunks.iter().enumerate() {
            if let Some(chunk) = chunk_opt.as_deref() {
                if let Some(off) = chunk.first() {
                    return Some(slot_from_dense((chunk_idx << SLOT_SUPER_SHIFT) | off));
                }
            }
        }
        self.overflow.as_deref()?.first()
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn last(&self) -> Option<i64> {
        if let Some(ov) = self.overflow.as_deref() {
            if let Some(k) = ov.last() {
                if k >= slot_from_dense(MAX_DENSE_SLOT) {
                    return Some(k);
                }
            }
        }
        for (chunk_idx, chunk_opt) in self.chunks.iter().enumerate().rev() {
            if let Some(chunk) = chunk_opt.as_deref() {
                if let Some(off) = chunk.last() {
                    return Some(slot_from_dense((chunk_idx << SLOT_SUPER_SHIFT) | off));
                }
            }
        }
        self.overflow.as_deref()?.last()
    }

    pub(crate) fn iter(&self) -> SlotPagedSetIter<'_> {
        let mut neg = Vec::new();
        let mut pos = Vec::new();
        if let Some(ov) = self.overflow.as_deref() {
            for k in ov.iter() {
                if k < 0 {
                    neg.push(k);
                } else {
                    pos.push(k);
                }
            }
        }
        SlotPagedSetIter {
            neg: neg.into_iter(),
            chunks: &self.chunks,
            chunk_idx: 0,
            cur_chunk: None,
            word_idx: 0,
            cur_word: 0,
            pos: pos.into_iter(),
            phase: IterPhase::Neg,
        }
    }
}

/// Exact ascending `i64` iterator over a [`SlotPagedSet`].
pub(crate) struct SlotPagedSetIter<'a> {
    neg: std::vec::IntoIter<i64>,
    chunks: &'a [Option<Arc<BitChunk>>],
    chunk_idx: usize,
    cur_chunk: Option<&'a BitChunk>,
    word_idx: usize,
    cur_word: u64,
    pos: std::vec::IntoIter<i64>,
    phase: IterPhase,
}

impl Iterator for SlotPagedSetIter<'_> {
    type Item = i64;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            match self.phase {
                IterPhase::Neg => {
                    if let Some(k) = self.neg.next() {
                        return Some(k);
                    }
                    self.phase = IterPhase::Dense;
                }
                IterPhase::Dense => {
                    if let Some((bit_idx, _)) = pop_lowest_bit(&mut self.cur_word) {
                        let chunk_idx = self.chunk_idx.checked_sub(1_usize)?;
                        let word_idx = self.word_idx.checked_sub(1_usize)?;
                        let super_base = chunk_idx.checked_mul(SLOT_SUPER_SPAN)?;
                        let word_base = word_idx.checked_mul(SLOT_LEAF_LEN)?;
                        let dense = super_base | word_base | bit_idx;
                        return Some(slot_from_dense(dense));
                    }
                    if let Some(chunk) = self.cur_chunk {
                        let mut found_word = false;
                        while self.word_idx < SLOT_SUPER_LEN {
                            let w = chunk.words[self.word_idx];
                            let Some(next_word) = self.word_idx.checked_add(1_usize) else {
                                break;
                            };
                            self.word_idx = next_word;
                            if w != 0 {
                                self.cur_word = w;
                                found_word = true;
                                break;
                            }
                        }
                        if found_word {
                            continue;
                        }
                        self.cur_chunk = None;
                    }
                    let mut found_chunk = false;
                    while self.chunk_idx < self.chunks.len() {
                        let idx = self.chunk_idx;
                        let Some(next_chunk) = self.chunk_idx.checked_add(1_usize) else {
                            break;
                        };
                        self.chunk_idx = next_chunk;
                        if let Some(chunk) = self.chunks[idx].as_deref() {
                            if chunk.count != 0 {
                                self.cur_chunk = Some(chunk);
                                self.word_idx = 0;
                                found_chunk = true;
                                break;
                            }
                        }
                    }
                    if !found_chunk {
                        self.phase = IterPhase::Pos;
                    }
                }
                IterPhase::Pos => return self.pos.next(),
            }
        }
    }
}

/// Inline small sorted copy-on-write set storing up to `4` elements inline with
/// zero heap allocation, spilling to `Arc<Vec<T>>` only for `>= 5` elements.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum SmallRevSet<T> {
    #[default]
    Empty,
    One(T),
    Two([T; 2]),
    Three([T; 3]),
    Four([T; 4]),
    Many(Arc<Vec<T>>),
}

impl<T: Copy + Ord> SmallRevSet<T> {
    #[must_use]
    pub(crate) fn from_sorted_dedup(vals: &[T]) -> Self {
        match vals {
            [] => Self::Empty,
            [a] => Self::One(*a),
            [a, b] => Self::Two([*a, *b]),
            [a, b, c] => Self::Three([*a, *b, *c]),
            [a, b, c, d] => Self::Four([*a, *b, *c, *d]),
            many => Self::Many(Arc::new(many.to_vec())),
        }
    }

    #[must_use]
    #[inline]
    pub(crate) const fn new() -> Self {
        Self::Empty
    }

    #[must_use]
    #[inline]
    pub(crate) fn as_slice(&self) -> &[T] {
        match self {
            Self::Empty => &[],
            Self::One(a) => std::slice::from_ref(a),
            Self::Two(a) => a,
            Self::Three(a) => a,
            Self::Four(a) => a,
            Self::Many(v) => v.as_slice(),
        }
    }

    #[must_use]
    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.as_slice().len()
    }

    #[must_use]
    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        matches!(self, Self::Empty)
    }

    #[must_use]
    #[inline]
    pub(crate) fn first(&self) -> Option<T> {
        self.as_slice().first().copied()
    }

    #[must_use]
    #[inline]
    pub(crate) fn contains(&self, val: &T) -> bool {
        self.as_slice().binary_search(val).is_ok()
    }

    #[inline]
    pub(crate) fn iter(&self) -> std::iter::Copied<std::slice::Iter<'_, T>> {
        self.as_slice().iter().copied()
    }

    pub(crate) fn insert(&mut self, val: T) -> bool {
        match self {
            Self::Empty => {
                *self = Self::One(val);
                true
            }
            Self::One(a) => match val.cmp(a) {
                std::cmp::Ordering::Equal => false,
                std::cmp::Ordering::Less => {
                    *self = Self::Two([val, *a]);
                    true
                }
                std::cmp::Ordering::Greater => {
                    *self = Self::Two([*a, val]);
                    true
                }
            },
            Self::Two([a, b]) => {
                let (a, b) = (*a, *b);
                if val == a || val == b {
                    return false;
                }
                *self = if val < a {
                    Self::Three([val, a, b])
                } else if val < b {
                    Self::Three([a, val, b])
                } else {
                    Self::Three([a, b, val])
                };
                true
            }
            Self::Three([a, b, c]) => {
                let (a, b, c) = (*a, *b, *c);
                if val == a || val == b || val == c {
                    return false;
                }
                *self = if val < a {
                    Self::Four([val, a, b, c])
                } else if val < b {
                    Self::Four([a, val, b, c])
                } else if val < c {
                    Self::Four([a, b, val, c])
                } else {
                    Self::Four([a, b, c, val])
                };
                true
            }
            Self::Four(arr) => match arr.binary_search(&val) {
                Ok(_) => false,
                Err(pos) => {
                    let mut v = Vec::with_capacity(5);
                    v.extend_from_slice(&arr[..pos]);
                    v.push(val);
                    v.extend_from_slice(&arr[pos..]);
                    *self = Self::Many(Arc::new(v));
                    true
                }
            },
            Self::Many(arc) => match arc.binary_search(&val) {
                Ok(_) => false,
                Err(pos) => {
                    Arc::make_mut(arc).insert(pos, val);
                    true
                }
            },
        }
    }

    pub(crate) fn remove(&mut self, val: &T) -> bool {
        match self {
            Self::Empty => false,
            Self::One(a) => {
                if val == a {
                    *self = Self::Empty;
                    true
                } else {
                    false
                }
            }
            Self::Two([a, b]) => {
                if val == a {
                    *self = Self::One(*b);
                    true
                } else if val == b {
                    *self = Self::One(*a);
                    true
                } else {
                    false
                }
            }
            Self::Three([a, b, c]) => {
                let (a, b, c) = (*a, *b, *c);
                if *val == a {
                    *self = Self::Two([b, c]);
                    true
                } else if *val == b {
                    *self = Self::Two([a, c]);
                    true
                } else if *val == c {
                    *self = Self::Two([a, b]);
                    true
                } else {
                    false
                }
            }
            Self::Four([a, b, c, d]) => {
                let (a, b, c, d) = (*a, *b, *c, *d);
                if *val == a {
                    *self = Self::Three([b, c, d]);
                    true
                } else if *val == b {
                    *self = Self::Three([a, c, d]);
                    true
                } else if *val == c {
                    *self = Self::Three([a, b, d]);
                    true
                } else if *val == d {
                    *self = Self::Three([a, b, c]);
                    true
                } else {
                    false
                }
            }
            Self::Many(arc) => {
                let Ok(pos) = arc.binary_search(val) else {
                    return false;
                };
                if arc.len() <= 5 {
                    let mut rem = [arc[0]; 4];
                    let mut out = 0_usize;
                    for (idx, &item) in arc.iter().enumerate() {
                        if idx != pos && out < 4 {
                            rem[out] = item;
                            if let Some(next_out) = out.checked_add(1_usize) {
                                out = next_out;
                            }
                        }
                    }
                    *self = match out {
                        0 => Self::Empty,
                        1 => Self::One(rem[0]),
                        2 => Self::Two([rem[0], rem[1]]),
                        3 => Self::Three([rem[0], rem[1], rem[2]]),
                        _ => Self::Four(rem),
                    };
                } else {
                    Arc::make_mut(arc).remove(pos);
                }
                true
            }
        }
    }
}

impl<T: Copy + Ord> SlotPagedMap<SmallRevSet<T>> {
    /// Insert `referrer` into the reverse set stored at `target` in one pass.
    pub(crate) fn insert_rev(&mut self, target: i64, referrer: T) -> bool {
        if let Some(set) = self.get_mut_dense(target) {
            return set.insert(referrer);
        }
        if dense_slot_index(target).is_some() {
            self.insert(target, SmallRevSet::One(referrer));
            return true;
        }
        let mut set = self.get(target).cloned().unwrap_or_default();
        if set.insert(referrer) {
            self.insert(target, set);
            true
        } else {
            false
        }
    }

    /// Remove `referrer` from the reverse set stored at `target`, deleting the
    /// key when the set becomes empty (zero `CoW` churn when absent).
    pub(crate) fn remove_rev(&mut self, target: i64, referrer: &T) -> bool {
        let Some(existing) = self.get(target) else {
            return false;
        };
        if !existing.contains(referrer) {
            return false;
        }
        if existing.len() <= 1 {
            self.remove(target);
            return true;
        }
        if let Some(set) = self.get_mut_dense(target) {
            return set.remove(referrer);
        }
        let Some(mut set) = self.get(target).cloned() else {
            return false;
        };
        let removed = set.remove(referrer);
        if removed {
            if set.is_empty() {
                self.remove(target);
            } else {
                self.insert(target, set);
            }
        }
        removed
    }
}

/// Decrement a `u32` reference count stored in `map`, removing `slot` at zero.
pub(crate) fn dec_slot_u32(map: &mut SlotPagedMap<u32>, slot: i64) -> u32 {
    let Some(&cur) = map.get(slot) else {
        return 0;
    };
    if cur <= 1 {
        map.remove(slot);
        return 0;
    }
    let Some(next) = cur.checked_sub(1_u32) else {
        map.remove(slot);
        return 0;
    };
    if let Some(entry) = map.get_mut_dense(slot) {
        *entry = next;
    } else {
        map.insert(slot, next);
    }
    next
}

/// Increment a `u32` reference count stored in `map`, returning the new count.
pub(crate) fn inc_slot_u32(map: &mut SlotPagedMap<u32>, slot: i64) -> u32 {
    if let Some(entry) = map.get_mut_dense(slot) {
        if let Some(next) = entry.checked_add(1_u32) {
            *entry = next;
        }
        return *entry;
    }
    let cur = map.get(slot).copied().unwrap_or(0);
    let Some(next) = cur.checked_add(1_u32) else {
        return cur;
    };
    map.insert(slot, next);
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_paged_map_dense_overflow_cow_and_diff() {
        let mut map = SlotPagedMap::<u64>::new();
        let high = i64::try_from(MAX_DENSE_SLOT).unwrap();
        let keys = [
            -100_i64,
            -1,
            0,
            1,
            63,
            64,
            4_095,
            4_096,
            12_345,
            299_999,
            high,
            high + 77,
        ];
        for &k in &keys {
            assert_eq!(map.insert(k, k.unsigned_abs() * 10 + 1), None);
        }
        assert_eq!(map.len(), keys.len());
        assert_eq!(map.first().map(|(k, &v)| (k, v)), Some((-100, 1_001)));
        assert_eq!(
            map.last().map(|(k, &v)| (k, v)),
            Some((high + 77, u64::try_from(high + 77).unwrap() * 10 + 1))
        );
        let collected: Vec<i64> = map.iter().map(|(k, _)| k).collect();
        assert_eq!(collected, keys);

        // CoW isolation: mutating clone must not affect base.
        let mut next = map.clone();
        assert_eq!(next.insert(64, 999_999), Some(641));
        assert_eq!(next.remove(4_095), Some(40_951));
        assert_eq!(next.remove(-1), Some(11));
        assert_eq!(next.insert(5_000, 50_001), None);
        assert_eq!(next.insert(high + 99, 888), None);
        // Absent remove must not touch base/clone.
        assert_eq!(next.remove(77_777), None);

        assert_eq!(map.get(64), Some(&641));
        assert_eq!(map.get(4_095), Some(&40_951));
        assert_eq!(map.get(-1), Some(&11));
        assert_eq!(map.get(5_000), None);

        let mut removed = Vec::new();
        let mut added = Vec::new();
        let mut updated = Vec::new();
        map.diff_each(
            &next,
            |a, b| a == b,
            |entry| match entry {
                SlotDiffEntry::Removed(k, &v) => removed.push((k, v)),
                SlotDiffEntry::Added(k, &v) => added.push((k, v)),
                SlotDiffEntry::Updated(k, &old, &new) => updated.push((k, old, new)),
            },
        );
        assert_eq!(removed, vec![(-1, 11), (4_095, 40_951)]);
        assert_eq!(added, vec![(5_000, 50_001), (high + 99, 888)]);
        assert_eq!(updated, vec![(64, 641, 999_999)]);

        // `from_sorted_iter` matches point-by-point construction and skips shared chunks.
        let bulk = SlotPagedMap::from_sorted_iter((0_i64..20_000).map(|s| (s, s * 3)));
        assert_eq!(bulk.len(), 20_000);
        let mut bulk2 = bulk.clone();
        bulk2.insert(10_000, -1);
        let calls = std::cell::Cell::new(0_usize);
        bulk.diff_each(
            &bulk2,
            |a, b| {
                calls.set(calls.get() + 1);
                a == b
            },
            |_| {},
        );
        assert!(
            calls.get() <= 64,
            "2-level Arc::ptr_eq skip must inspect <= 1 leaf chunk, saw {}",
            calls.get()
        );
    }

    #[test]
    fn slot_paged_set_dense_overflow_and_cow() {
        let mut set = SlotPagedSet::new();
        let high = i64::try_from(MAX_DENSE_SLOT).unwrap();
        let vals = [-5_i64, 0, 63, 64, 4_095, 4_096, 150_000, high, high + 3];
        for &v in &vals {
            assert!(set.insert(v));
            assert!(!set.insert(v));
        }
        assert_eq!(set.len(), vals.len());
        assert_eq!(set.first(), Some(-5));
        assert_eq!(set.last(), Some(high + 3));
        assert_eq!(set.iter().collect::<Vec<_>>(), vals);

        let mut clone = set.clone();
        assert!(clone.remove(4_096));
        assert!(!clone.remove(4_096));
        assert!(clone.remove(-5));
        assert!(set.contains(4_096));
        assert!(set.contains(-5));
        assert!(!clone.contains(4_096));
        assert!(!clone.contains(-5));
    }

    #[test]
    fn small_rev_set_inline_to_many_and_cow() {
        let mut set = SmallRevSet::<i64>::new();
        for v in [50_i64, 10, 30, 20, 40, 80, 60, 70] {
            assert!(set.insert(v));
            assert!(!set.insert(v));
        }
        assert_eq!(set.as_slice(), &[10, 20, 30, 40, 50, 60, 70, 80]);
        assert_eq!(set.first(), Some(10));

        let snap = set.clone();
        for v in [80_i64, 10, 60, 20] {
            assert!(set.remove(&v));
        }
        assert_eq!(set.as_slice(), &[30, 40, 50, 70]);
        assert!(matches!(set, SmallRevSet::Four(_)));
        assert_eq!(snap.as_slice(), &[10, 20, 30, 40, 50, 60, 70, 80]);

        for v in [30_i64, 40, 50, 70] {
            assert!(set.remove(&v));
        }
        assert!(set.is_empty());
    }

    #[test]
    fn rank_in_mask_and_split_layout_handle_boundaries() {
        assert_eq!(rank_in_mask(u64::MAX, 0), 0);
        assert_eq!(rank_in_mask(u64::MAX, 1), 1);
        assert_eq!(rank_in_mask(u64::MAX, 63), 63);
        assert_eq!(rank_in_mask(u64::MAX, 64), 64);
        assert_eq!(rank_in_mask(u64::MAX, 128), 64);
        assert_eq!(rank_in_mask(0b1011, 2), 2);
        assert_eq!(bit_for(64), None);

        let mut leaf = LeafChunk::<u32>::new();
        assert_eq!(leaf.insert(64, 99), None);
        assert_eq!(leaf.get(64), None);
        assert_eq!(leaf.get_mut(64), None);
        assert!(!leaf.contains(64));
        assert_eq!(leaf.remove(64), None);

        for total in [31_usize, 32, 63, 64, 1_000, usize::MAX] {
            let (parts, seps, base, rem) = split_layout(total).unwrap();
            assert_eq!(parts, seps + 1);
            assert_eq!(parts * base + rem + seps, total);
            assert!(base + usize::from(rem > 0) <= MAX_KEYS);
        }

        let mut counts = SlotPagedMap::<u32>::new();
        assert_eq!(inc_slot_u32(&mut counts, 7), 1);
        assert_eq!(dec_slot_u32(&mut counts, 7), 0);
        assert_eq!(counts.get(7), None);
        counts.insert(7, u32::MAX);
        assert_eq!(inc_slot_u32(&mut counts, 7), u32::MAX);
        assert_eq!(dec_slot_u32(&mut counts, 7), u32::MAX - 1);
        counts.insert(-5, u32::MAX);
        assert_eq!(inc_slot_u32(&mut counts, -5), u32::MAX);
        assert_eq!(dec_slot_u32(&mut counts, -5), u32::MAX - 1);
    }

    fn check_btree_invariants<K: Ord + Copy + std::fmt::Debug, V: Clone>(map: &PagedMap<K, V>) {
        fn check_node<K: Ord + Copy + std::fmt::Debug, V: Clone>(
            node: &Node<K, V>,
            is_root: bool,
            min_bound: Option<K>,
            max_bound: Option<K>,
        ) -> (usize, usize) {
            match node {
                Node::Leaf { keys, values } => {
                    assert_eq!(keys.len(), values.len());
                    assert!(keys.len() <= MAX_KEYS, "leaf overflow: {}", keys.len());
                    if !is_root {
                        assert!(keys.len() >= MIN_KEYS, "leaf underflow: {}", keys.len());
                    }
                    for pair in keys.windows(2) {
                        assert!(pair[0] < pair[1], "unsorted leaf: {pair:?}");
                    }
                    if let (Some(lo), Some(&first)) = (min_bound, keys.first()) {
                        assert!(lo < first, "leaf min bound violated: {lo:?} >= {first:?}");
                    }
                    if let (Some(hi), Some(&last)) = (max_bound, keys.last()) {
                        assert!(last < hi, "leaf max bound violated: {last:?} >= {hi:?}");
                    }
                    (0, keys.len())
                }
                Node::Internal {
                    keys,
                    values,
                    children,
                } => {
                    assert_eq!(keys.len(), values.len());
                    assert_eq!(children.len(), keys.len() + 1);
                    assert!(keys.len() <= MAX_KEYS, "internal overflow: {}", keys.len());
                    if !is_root {
                        assert!(keys.len() >= MIN_KEYS, "internal underflow: {}", keys.len());
                    }
                    for pair in keys.windows(2) {
                        assert!(pair[0] < pair[1], "unsorted internal: {pair:?}");
                    }
                    let mut total = keys.len();
                    let mut depth = None;
                    for (i, child) in children.iter().enumerate() {
                        let lo = if i == 0 { min_bound } else { Some(keys[i - 1]) };
                        let hi = if i == keys.len() {
                            max_bound
                        } else {
                            Some(keys[i])
                        };
                        let (cd, cnt) = check_node(child, false, lo, hi);
                        match depth {
                            None => depth = Some(cd),
                            Some(d) => assert_eq!(d, cd, "uneven btree leaf depth"),
                        }
                        total += cnt;
                    }
                    (depth.unwrap_or(0) + 1, total)
                }
            }
        }
        match map.root.as_deref() {
            None => assert_eq!(map.len, 0),
            Some(root) => {
                let (_, cnt) = check_node(root, true, None, None);
                assert_eq!(cnt, map.len, "len mismatch");
            }
        }
    }

    #[test]
    fn paged_map_apply_sorted_edits_invariants_and_cow() {
        let mut map = PagedMap::<i64, u64>::new();
        let mut ref_map = std::collections::BTreeMap::<i64, u64>::new();
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next_u64 = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };

        // Seed initial multi-level tree.
        let mut init_edits: Vec<(i64, Option<u64>)> = (0_i64..1_200)
            .map(|k| (k * 2, Some(k.unsigned_abs())))
            .collect();
        map.apply_sorted_edits(&mut init_edits);
        for k in 0_i64..1_200 {
            ref_map.insert(k * 2, k.unsigned_abs());
        }
        check_btree_invariants(&map);
        assert_eq!(
            map.iter().map(|(k, &v)| (k, v)).collect::<Vec<_>>(),
            ref_map.iter().map(|(&k, &v)| (k, v)).collect::<Vec<_>>()
        );

        // Randomized rounds including duplicates (last-write-wins), deletes, inserts, and CoW checks.
        for round in 0_u64..80 {
            let snap = map.clone();
            let snap_ref = ref_map.clone();
            let batch_len = usize::try_from((next_u64() % 180) + 1).unwrap();
            let mut edits = Vec::with_capacity(batch_len);
            for _ in 0..batch_len {
                let key = i64::try_from(next_u64() % 2_600).unwrap();
                let val = if (next_u64() % 3) == 0 {
                    None
                } else {
                    Some((round << 16) ^ (next_u64() & 0xffff))
                };
                edits.push((key, val));
            }
            // Stable order mirrors `apply_sorted_edits`: last edit for duplicate key wins.
            let mut ordered = edits.clone();
            ordered.sort_by_key(|(k, _)| *k);
            for (k, v) in ordered {
                match v {
                    Some(val) => {
                        ref_map.insert(k, val);
                    }
                    None => {
                        ref_map.remove(&k);
                    }
                }
            }
            map.apply_sorted_edits(&mut edits);
            check_btree_invariants(&map);
            assert_eq!(
                map.iter().map(|(k, &v)| (k, v)).collect::<Vec<_>>(),
                ref_map.iter().map(|(&k, &v)| (k, v)).collect::<Vec<_>>(),
                "mismatch at round {round}"
            );
            // Prior CoW snapshot must remain unchanged.
            assert_eq!(
                snap.iter().map(|(k, &v)| (k, v)).collect::<Vec<_>>(),
                snap_ref.iter().map(|(&k, &v)| (k, v)).collect::<Vec<_>>()
            );
        }

        // Delete every remaining key in one bulk pass.
        let mut del_all: Vec<(i64, Option<u64>)> = ref_map.keys().map(|&k| (k, None)).collect();
        map.apply_sorted_edits(&mut del_all);
        check_btree_invariants(&map);
        assert!(map.is_empty());
    }

    #[test]
    fn slot_paged_map_apply_sorted_mutations_matches_reference() {
        let mut map = SlotPagedMap::<u64>::new();
        let mut ref_map = std::collections::BTreeMap::<i64, u64>::new();
        let high = i64::try_from(MAX_DENSE_SLOT).unwrap();
        let init: Vec<(i64, Option<u64>)> = [
            (-10, Some(1)),
            (0, Some(2)),
            (1, Some(3)),
            (63, Some(4)),
            (64, Some(5)),
            (4_095, Some(6)),
            (4_096, Some(7)),
            (high + 5, Some(8)),
        ]
        .into_iter()
        .collect();
        map.apply_sorted_mutations(init.clone());
        for (k, v) in init {
            if let Some(val) = v {
                ref_map.insert(k, val);
            }
        }
        assert_eq!(map.len(), ref_map.len());
        let snap = map.clone();
        let batch: Vec<(i64, Option<u64>)> = [
            (-10, None),
            (0, Some(20)),
            (1, None),
            (2, Some(30)),
            (62, None), // absent removal
            (63, None),
            (64, None),
            (4_095, Some(60)),
            (4_096, None),
            (high + 5, None),
            (high + 9, Some(90)),
        ]
        .into_iter()
        .collect();
        map.apply_sorted_mutations(batch.clone());
        for (k, v) in batch {
            match v {
                Some(val) => {
                    ref_map.insert(k, val);
                }
                None => {
                    ref_map.remove(&k);
                }
            }
        }
        assert_eq!(
            map.iter().map(|(k, &v)| (k, v)).collect::<Vec<_>>(),
            ref_map.iter().map(|(&k, &v)| (k, v)).collect::<Vec<_>>()
        );
        assert_eq!(map.len(), ref_map.len());
        assert_eq!(snap.get(0), Some(&2));
        assert_eq!(snap.get(64), Some(&5));
        assert_eq!(snap.get(-10), Some(&1));
    }

    #[test]
    fn paged_arena_apply_sorted_edits_last_write_wins() {
        let mut arena = PagedArena::<u64>::new();
        let k1 = OrderKey::new(super::super::types::OrderPass::Points, 1, 0);
        let k2 = OrderKey::new(super::super::types::OrderPass::Points, 2, 0);
        let k3 = OrderKey::new(super::super::types::OrderPass::Points, 3, 0);
        let mut edits = vec![
            (k2, Some(Arc::new(20))),
            (k1, Some(Arc::new(10))),
            (k2, Some(Arc::new(21))),
            (k3, Some(Arc::new(30))),
        ];
        arena.apply_sorted_edits(&mut edits);
        assert_eq!(arena.len(), 3);
        assert_eq!(arena.get(k1).map(|v| **v), Some(10));
        assert_eq!(arena.get(k2).map(|v| **v), Some(21));
        assert_eq!(arena.get(k3).map(|v| **v), Some(30));

        let mut remove_edits = vec![(k2, None), (k1, Some(Arc::new(11))), (k1, None)];
        arena.apply_sorted_edits(&mut remove_edits);
        assert_eq!(arena.len(), 1);
        assert_eq!(arena.get(k1), None);
        assert_eq!(arena.get(k2), None);
        assert_eq!(arena.get(k3).map(|v| **v), Some(30));
    }
}
