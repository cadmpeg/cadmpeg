// SPDX-License-Identifier: Apache-2.0
//! Persistent copy-on-write (`CoW`) `Arc`-paged snapshots for stored states:
//! - [`PagedRowArena`] & [`PagedArcIrArenas`]: `O(1)`-clonable persistent IR
//!   topology arenas keyed by [`RowOrderKey`] (preserving `cadmpeg_asm::OrderKey`
//!   ordering for exact `delta.removed` emission and `O(Δ)` structural diffing
//!   that skips `Arc::ptr_eq` subtrees in `O(1)`).
//! - [`SlotRevisionTree`]: `O(1)`-clonable archive-bound persistent `SlotId -> RevisionId`
//!   map tracked in [`MemoryLedger`] for `O(Δ)` revision diffing.
//! - [`RowSnapshot`], [`InitialHeadSnapshot`], [`RequestedSnapshot`],
//!   [`PersistentTargetMeta`], [`PersistentOrderedBodies`], and [`SourceMeta`].

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::sync::Arc;

use cadmpeg_asm::brep::incremental::{OrderKey, SlotDiffEntry, SlotPagedMap};
use cadmpeg_asm::history::{
    ArchiveKey, DeltaStateView, MemoryLedger, MemoryReservation, SlotVersions,
};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::schema::ArenaRecord;
use cadmpeg_ir::topology_arenas;

use super::{Revisions, Slots, StateRecords};
use crate::geometry_admission::Note;

/// Canonical row ordering key inside [`PagedRowArena`].
///
/// Incremental steps preserve exact `cadmpeg_asm::brep::incremental::OrderKey`
/// ordering; fallback dense `Topology` snapshots (`Purpose::State` / `Fresh`)
/// assign monotonic `Dense` ordinals matching baseline vector order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum RowOrderKey {
    Asm(OrderKey),
    Dense(u64),
}

// ---------------------------------------------------------------------------
// Persistent CoW Arc-paged B-tree (`CowTree<K, V>`)
// ---------------------------------------------------------------------------

/// Minimum degree of [`CowTree`]. Each node holds up to `MAX_KEYS = 2 * B - 1`
/// entries (`31`), keeping per-edit page copy overhead low (`O(log N)`) while
/// giving strong `Arc::ptr_eq` subtree sharing for `O(Δ)` diffs.
const TREE_MIN_DEGREE: usize = 16;
const TREE_MAX_KEYS: usize = 2 * TREE_MIN_DEGREE - 1;
const TREE_MIN_KEYS: usize = TREE_MIN_DEGREE - 1;
const TREE_MAX_CHILDREN: usize = TREE_MAX_KEYS + 1;

/// Fixed-capacity safe inline buffer eliminating per-node secondary heap `Vec`
/// allocations inside [`CowNode`].
#[derive(Clone, Debug)]
struct InlineBuf<T, const N: usize> {
    len: u8,
    data: [Option<T>; N],
}

impl<T, const N: usize> InlineBuf<T, N> {
    #[inline]
    fn new() -> Self {
        Self {
            len: 0,
            data: std::array::from_fn(|_| None),
        }
    }

    #[inline]
    fn one(val: T) -> Self {
        let mut buf = Self::new();
        buf.push(val);
        buf
    }

    #[inline]
    fn two(a: T, b: T) -> Self {
        let mut buf = Self::new();
        buf.push(a);
        buf.push(b);
        buf
    }

    #[inline]
    fn len(&self) -> usize {
        usize::from(self.len)
    }

    #[inline]
    fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline]
    fn get(&self, idx: usize) -> Option<&T> {
        if idx < self.len() {
            self.data[idx].as_ref()
        } else {
            None
        }
    }

    #[inline]
    fn get_mut(&mut self, idx: usize) -> Option<&mut T> {
        if idx < self.len() {
            self.data[idx].as_mut()
        } else {
            None
        }
    }

    #[inline]
    fn last(&self) -> Option<&T> {
        self.len().checked_sub(1).and_then(|idx| self.get(idx))
    }

    #[inline]
    fn push(&mut self, val: T) {
        let idx = self.len();
        self.data[idx] = Some(val);
        if let Some(next) = self.len.checked_add(1_u8) {
            self.len = next;
        }
    }

    #[inline]
    fn pop(&mut self) -> Option<T> {
        let next = self.len.checked_sub(1_u8)?;
        self.len = next;
        self.data[self.len()].take()
    }

    #[inline]
    fn insert(&mut self, idx: usize, val: T) {
        let len = self.len();
        self.data[idx..=len].rotate_right(1);
        self.data[idx] = Some(val);
        if let Some(next) = self.len.checked_add(1_u8) {
            self.len = next;
        }
    }

    #[inline]
    fn remove(&mut self, idx: usize) -> Option<T> {
        let len = self.len();
        if idx >= len {
            return None;
        }
        let val = self.data[idx].take()?;
        self.data[idx..len].rotate_left(1);
        self.len = self.len.checked_sub(1_u8)?;
        Some(val)
    }

    #[inline]
    fn replace(&mut self, idx: usize, val: T) -> Option<T> {
        self.get_mut(idx).map(|slot| std::mem::replace(slot, val))
    }

    #[inline]
    fn split_off(&mut self, at: usize) -> Self {
        let mut right = Self::new();
        let len = self.len();
        for slot in &mut self.data[at.min(len)..len] {
            if let Some(val) = slot.take() {
                right.push(val);
            }
        }
        if let Ok(new_len) = u8::try_from(at.min(len)) {
            self.len = new_len;
        }
        right
    }

    #[inline]
    fn extend(&mut self, other: Self) {
        for val in other
            .data
            .into_iter()
            .take(usize::from(other.len))
            .flatten()
        {
            self.push(val);
        }
    }
}

impl<K: Copy + Ord, const N: usize> InlineBuf<K, N> {
    #[inline]
    fn binary_search(&self, target: &K) -> Result<usize, usize> {
        let mut low = 0_usize;
        let mut high = self.len();
        while low < high {
            let Some(diff) = high.checked_sub(low) else {
                break;
            };
            let Some(mid) = low.checked_add(diff / 2) else {
                break;
            };
            let Some(key) = self.data[mid].as_ref() else {
                break;
            };
            match key.cmp(target) {
                std::cmp::Ordering::Less => {
                    let Some(next) = mid.checked_add(1_usize) else {
                        break;
                    };
                    low = next;
                }
                std::cmp::Ordering::Greater => high = mid,
                std::cmp::Ordering::Equal => return Ok(mid),
            }
        }
        Err(low)
    }
}

#[derive(Clone, Debug)]
enum CowNode<K: Copy + Ord, V: Clone> {
    Leaf {
        keys: InlineBuf<K, TREE_MAX_KEYS>,
        vals: InlineBuf<V, TREE_MAX_KEYS>,
    },
    Internal {
        keys: InlineBuf<K, TREE_MAX_KEYS>,
        vals: InlineBuf<V, TREE_MAX_KEYS>,
        children: Box<InlineBuf<Arc<Self>, TREE_MAX_CHILDREN>>,
    },
}

impl<K: Copy + Ord, V: Clone> CowNode<K, V> {
    fn new_leaf() -> Self {
        Self::Leaf {
            keys: InlineBuf::new(),
            vals: InlineBuf::new(),
        }
    }

    fn is_full(&self) -> bool {
        self.keys().len() >= TREE_MAX_KEYS
    }

    fn keys(&self) -> &InlineBuf<K, TREE_MAX_KEYS> {
        match self {
            Self::Leaf { keys, .. } | Self::Internal { keys, .. } => keys,
        }
    }

    fn get(&self, key: K) -> Option<&V> {
        let mut node = self;
        loop {
            match node {
                Self::Leaf { keys, vals } => {
                    return keys.binary_search(&key).ok().and_then(|idx| vals.get(idx));
                }
                Self::Internal {
                    keys,
                    vals,
                    children,
                } => match keys.binary_search(&key) {
                    Ok(idx) => return vals.get(idx),
                    Err(idx) => node = children.get(idx)?,
                },
            }
        }
    }

    fn split(&mut self) -> Option<(K, V, Self)> {
        match self {
            Self::Leaf { keys, vals } => {
                let right_keys = keys.split_off(TREE_MIN_DEGREE);
                let right_vals = vals.split_off(TREE_MIN_DEGREE);
                let mid_key = keys.pop()?;
                let mid_val = vals.pop()?;
                Some((
                    mid_key,
                    mid_val,
                    Self::Leaf {
                        keys: right_keys,
                        vals: right_vals,
                    },
                ))
            }
            Self::Internal {
                keys,
                vals,
                children,
            } => {
                let right_keys = keys.split_off(TREE_MIN_DEGREE);
                let right_vals = vals.split_off(TREE_MIN_DEGREE);
                let right_children = children.split_off(TREE_MIN_DEGREE);
                let mid_key = keys.pop()?;
                let mid_val = vals.pop()?;
                Some((
                    mid_key,
                    mid_val,
                    Self::Internal {
                        keys: right_keys,
                        vals: right_vals,
                        children: Box::new(right_children),
                    },
                ))
            }
        }
    }

    fn insert_non_full(&mut self, key: K, val: V) -> Option<V> {
        match self {
            Self::Leaf { keys, vals } => match keys.binary_search(&key) {
                Ok(idx) => vals.replace(idx, val),
                Err(idx) => {
                    keys.insert(idx, key);
                    vals.insert(idx, val);
                    None
                }
            },
            Self::Internal {
                keys,
                vals,
                children,
            } => match keys.binary_search(&key) {
                Ok(idx) => vals.replace(idx, val),
                Err(mut idx) => {
                    if children.get(idx).is_some_and(|c| c.is_full()) {
                        if let Some((mid_k, mid_v, right)) =
                            children.get_mut(idx).and_then(|c| Arc::make_mut(c).split())
                        {
                            keys.insert(idx, mid_k);
                            vals.insert(idx, mid_v);
                            let right_idx = idx.checked_add(1_usize)?;
                            children.insert(right_idx, Arc::new(right));
                            if let Some(inserted_key) = keys.get(idx) {
                                match key.cmp(inserted_key) {
                                    std::cmp::Ordering::Equal => {
                                        return vals.replace(idx, val);
                                    }
                                    std::cmp::Ordering::Greater => idx = right_idx,
                                    std::cmp::Ordering::Less => {}
                                }
                            }
                        }
                    }
                    children
                        .get_mut(idx)
                        .and_then(|c| Arc::make_mut(c).insert_non_full(key, val))
                }
            },
        }
    }

    fn remove_min(&mut self) -> Option<(K, V)> {
        match self {
            Self::Leaf { keys, vals } => {
                if keys.is_empty() {
                    return None;
                }
                Some((keys.remove(0)?, vals.remove(0)?))
            }
            Self::Internal { children, .. } => {
                if children
                    .get(0)
                    .is_some_and(|c| c.keys().len() <= TREE_MIN_KEYS)
                {
                    self.ensure_child_can_remove(0);
                }
                match self {
                    Self::Internal { children, .. } => {
                        Arc::make_mut(children.get_mut(0)?).remove_min()
                    }
                    Self::Leaf { keys, vals } => {
                        if keys.is_empty() {
                            return None;
                        }
                        Some((keys.remove(0)?, vals.remove(0)?))
                    }
                }
            }
        }
    }

    fn remove_max(&mut self) -> Option<(K, V)> {
        match self {
            Self::Leaf { keys, vals } => Some((keys.pop()?, vals.pop()?)),
            Self::Internal { children, .. } => {
                let last = children.len().checked_sub(1)?;
                if children
                    .get(last)
                    .is_some_and(|c| c.keys().len() <= TREE_MIN_KEYS)
                {
                    self.ensure_child_can_remove(last);
                }
                match self {
                    Self::Internal { children, .. } => {
                        let last = children.len().checked_sub(1)?;
                        Arc::make_mut(children.get_mut(last)?).remove_max()
                    }
                    Self::Leaf { keys, vals } => Some((keys.pop()?, vals.pop()?)),
                }
            }
        }
    }

    fn merge_children(&mut self, idx: usize) {
        let Self::Internal {
            keys,
            vals,
            children,
        } = self
        else {
            return;
        };
        let Some(right_idx) = idx.checked_add(1_usize) else {
            return;
        };
        let (Some(sep_k), Some(sep_v), Some(right)) = (
            keys.remove(idx),
            vals.remove(idx),
            children.remove(right_idx),
        ) else {
            return;
        };
        let Some(left_arc) = children.get_mut(idx) else {
            return;
        };
        let left = Arc::make_mut(left_arc);
        match (left, (*right).clone()) {
            (Self::Leaf { keys: lk, vals: lv }, Self::Leaf { keys: rk, vals: rv }) => {
                lk.push(sep_k);
                lv.push(sep_v);
                lk.extend(rk);
                lv.extend(rv);
            }
            (
                Self::Internal {
                    keys: lk,
                    vals: lv,
                    children: lc,
                },
                Self::Internal {
                    keys: rk,
                    vals: rv,
                    children: rc,
                },
            ) => {
                lk.push(sep_k);
                lv.push(sep_v);
                lk.extend(rk);
                lv.extend(rv);
                lc.extend(*rc);
            }
            _ => {}
        }
    }

    fn ensure_child_can_remove(&mut self, idx: usize) -> usize {
        let Self::Internal {
            keys,
            vals,
            children,
        } = self
        else {
            return idx;
        };
        // Try borrowing from left sibling.
        if let Some(left_idx) = idx.checked_sub(1_usize) {
            if children
                .get(left_idx)
                .is_some_and(|c| c.keys().len() > TREE_MIN_KEYS)
            {
                let borrowed = children
                    .get_mut(left_idx)
                    .and_then(|c| match Arc::make_mut(c) {
                        Self::Leaf { keys: lk, vals: lv } => {
                            lk.pop().zip(lv.pop()).map(|(k, v)| (k, v, None))
                        }
                        Self::Internal {
                            keys: lk,
                            vals: lv,
                            children: lc,
                        } => lk.pop().zip(lv.pop()).map(|(k, v)| (k, v, lc.pop())),
                    });
                if let Some((borrowed_k, borrowed_v, borrowed_child)) = borrowed {
                    if let (Some(down_k), Some(down_v), Some(child_arc)) = (
                        keys.replace(left_idx, borrowed_k),
                        vals.replace(left_idx, borrowed_v),
                        children.get_mut(idx),
                    ) {
                        match Arc::make_mut(child_arc) {
                            Self::Leaf { keys: ck, vals: cv } => {
                                ck.insert(0, down_k);
                                cv.insert(0, down_v);
                            }
                            Self::Internal {
                                keys: ck,
                                vals: cv,
                                children: cc,
                            } => {
                                ck.insert(0, down_k);
                                cv.insert(0, down_v);
                                if let Some(child) = borrowed_child {
                                    cc.insert(0, child);
                                }
                            }
                        }
                        return idx;
                    }
                }
            }
        }
        // Try borrowing from right sibling.
        let right_idx = idx.checked_add(1_usize);
        if let Some(right_idx) = right_idx {
            if right_idx < children.len()
                && children
                    .get(right_idx)
                    .is_some_and(|c| c.keys().len() > TREE_MIN_KEYS)
            {
                let borrowed = children
                    .get_mut(right_idx)
                    .and_then(|c| match Arc::make_mut(c) {
                        Self::Leaf { keys: rk, vals: rv } => {
                            Some((rk.remove(0)?, rv.remove(0)?, None))
                        }
                        Self::Internal {
                            keys: rk,
                            vals: rv,
                            children: rc,
                        } => Some((rk.remove(0)?, rv.remove(0)?, Some(rc.remove(0)?))),
                    });
                if let Some((borrowed_k, borrowed_v, borrowed_child)) = borrowed {
                    if let (Some(down_k), Some(down_v), Some(child_arc)) = (
                        keys.replace(idx, borrowed_k),
                        vals.replace(idx, borrowed_v),
                        children.get_mut(idx),
                    ) {
                        match Arc::make_mut(child_arc) {
                            Self::Leaf { keys: ck, vals: cv } => {
                                ck.push(down_k);
                                cv.push(down_v);
                            }
                            Self::Internal {
                                keys: ck,
                                vals: cv,
                                children: cc,
                            } => {
                                ck.push(down_k);
                                cv.push(down_v);
                                if let Some(child) = borrowed_child {
                                    cc.push(child);
                                }
                            }
                        }
                        return idx;
                    }
                }
            }
        }
        // Merge with a sibling.
        if right_idx.is_some_and(|right| right < children.len()) {
            self.merge_children(idx);
            idx
        } else if let Some(left_idx) = idx.checked_sub(1_usize) {
            self.merge_children(left_idx);
            left_idx
        } else {
            idx
        }
    }

    fn remove(&mut self, key: K) -> Option<V> {
        match self {
            Self::Leaf { keys, vals } => {
                let idx = keys.binary_search(&key).ok()?;
                keys.remove(idx)?;
                vals.remove(idx)
            }
            Self::Internal {
                keys,
                vals,
                children,
            } => match keys.binary_search(&key) {
                Ok(idx) => {
                    if children
                        .get(idx)
                        .is_some_and(|c| c.keys().len() > TREE_MIN_KEYS)
                    {
                        let (pred_k, pred_v) =
                            Arc::make_mut(children.get_mut(idx)?).remove_max()?;
                        keys.replace(idx, pred_k)?;
                        vals.replace(idx, pred_v)
                    } else if idx
                        .checked_add(1_usize)
                        .and_then(|right| children.get(right))
                        .is_some_and(|c| c.keys().len() > TREE_MIN_KEYS)
                    {
                        let right = idx.checked_add(1_usize)?;
                        let (succ_k, succ_v) =
                            Arc::make_mut(children.get_mut(right)?).remove_min()?;
                        keys.replace(idx, succ_k)?;
                        vals.replace(idx, succ_v)
                    } else {
                        self.merge_children(idx);
                        match self {
                            Self::Internal { children, .. } => {
                                Arc::make_mut(children.get_mut(idx)?).remove(key)
                            }
                            Self::Leaf { .. } => None,
                        }
                    }
                }
                Err(idx) => {
                    let target = if children
                        .get(idx)
                        .is_some_and(|c| c.keys().len() <= TREE_MIN_KEYS)
                    {
                        self.ensure_child_can_remove(idx)
                    } else {
                        idx
                    };
                    match self {
                        Self::Internal { children, .. } => {
                            Arc::make_mut(children.get_mut(target)?).remove(key)
                        }
                        Self::Leaf { .. } => None,
                    }
                }
            },
        }
    }

    fn visit_all<'a>(&'a self, f: &mut impl FnMut(K, &'a V)) {
        match self {
            Self::Leaf { keys, vals } => {
                for i in 0..keys.len() {
                    if let (Some(&k), Some(v)) = (keys.get(i), vals.get(i)) {
                        f(k, v);
                    }
                }
            }
            Self::Internal {
                keys,
                vals,
                children,
            } => {
                for i in 0..keys.len() {
                    if let Some(child) = children.get(i) {
                        child.visit_all(f);
                    }
                    if let (Some(&k), Some(v)) = (keys.get(i), vals.get(i)) {
                        f(k, v);
                    }
                }
                if let Some(last) = children.last() {
                    last.visit_all(f);
                }
            }
        }
    }
}

/// Persistent `CoW` `Arc`-paged ordered map with `O(1)` clone, `O(log N)`
/// point updates, and `O(Δ)` structural diff skipping identical `Arc::ptr_eq`
/// subtrees in `O(1)`.
#[derive(Clone, Debug)]
pub(crate) struct CowTree<K: Copy + Ord, V: Clone> {
    root: Option<Arc<CowNode<K, V>>>,
    len: usize,
    height: u8,
}

impl<K: Copy + Ord, V: Clone> Default for CowTree<K, V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Copy + Ord, V: Clone> CowTree<K, V> {
    #[inline]
    pub(crate) const fn new() -> Self {
        Self {
            root: None,
            len: 0,
            height: 0,
        }
    }

    #[inline]
    pub(crate) const fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub(crate) const fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline]
    pub(crate) fn get(&self, key: K) -> Option<&V> {
        self.root.as_deref()?.get(key)
    }

    pub(crate) fn insert(&mut self, key: K, val: V) -> Option<V> {
        let needs_split = self.root.as_deref().is_some_and(CowNode::is_full);
        if needs_split {
            if let Some(mut old_root) = self.root.take() {
                if let Some((mid_k, mid_v, right)) = Arc::make_mut(&mut old_root).split() {
                    let new_root = CowNode::Internal {
                        keys: InlineBuf::one(mid_k),
                        vals: InlineBuf::one(mid_v),
                        children: Box::new(InlineBuf::two(old_root, Arc::new(right))),
                    };
                    self.root = Some(Arc::new(new_root));
                    if let Some(next_h) = self.height.checked_add(1) {
                        self.height = next_h;
                    }
                } else {
                    self.root = Some(old_root);
                }
            }
        }
        if self.root.is_none() {
            self.root = Some(Arc::new(CowNode::new_leaf()));
            self.height = 1;
        }
        let root_arc = self.root.as_mut()?;
        let replaced = Arc::make_mut(root_arc).insert_non_full(key, val);
        if replaced.is_none() {
            if let Some(next_len) = self.len.checked_add(1_usize) {
                self.len = next_len;
            }
        }
        replaced
    }

    pub(crate) fn remove(&mut self, key: K) -> Option<V> {
        // Avoid CoW cloning or tree mutation when `key` is absent.
        self.get(key)?;
        let root_arc = self.root.as_mut()?;
        let removed = Arc::make_mut(root_arc).remove(key);
        if removed.is_some() {
            if let Some(next_len) = self.len.checked_sub(1_usize) {
                self.len = next_len;
            }
        }
        if let Some(root) = self.root.as_ref() {
            match root.as_ref() {
                CowNode::Leaf { keys, .. } if keys.is_empty() => {
                    self.root = None;
                    self.height = 0;
                }
                CowNode::Internal { keys, children, .. } if keys.is_empty() => {
                    let only_child = children.get(0).cloned();
                    self.root = only_child;
                    if let Some(next_h) = self.height.checked_sub(1) {
                        self.height = next_h;
                    }
                }
                _ => {}
            }
        }
        removed
    }

    pub(crate) fn iter(&self) -> CowTreeIter<'_, K, V> {
        let mut iter = CowTreeIter { stack: Vec::new() };
        if let Some(root) = self.root.as_deref() {
            iter.push_left(root);
        }
        iter
    }

    /// Visits every key where `self` (before) and `other` (after) differ,
    /// skipping identical `Arc::ptr_eq` subtrees at any depth in `O(1)`.
    pub(crate) fn diff_each<'a>(
        &'a self,
        other: &'a Self,
        same_val: impl Fn(&V, &V) -> bool,
        mut on_diff: impl FnMut(DiffEntry<'a, K, V>),
    ) {
        match (&self.root, &other.root) {
            (None, None) => {}
            (Some(a), Some(b)) if Arc::ptr_eq(a, b) => {}
            (Some(a), None) => a.visit_all(&mut |k, v| on_diff(DiffEntry::Removed(k, v))),
            (None, Some(b)) => b.visit_all(&mut |k, v| on_diff(DiffEntry::Added(k, v))),
            (Some(a), Some(b)) => {
                let mut left = DiffCursor::new(a, self.height);
                let mut right = DiffCursor::new(b, other.height);
                loop {
                    // Align heights and skip any shared `Arc<CowNode>` subtree at
                    // any depth in `O(1)` before descending to leaves.
                    while let (Some((la, lh)), Some((ra, rh))) = (left.pending, right.pending) {
                        if Arc::ptr_eq(la, ra) {
                            left.skip_pending();
                            right.skip_pending();
                            continue;
                        }
                        if lh > rh {
                            left.enter_pending();
                            continue;
                        }
                        if rh > lh {
                            right.enter_pending();
                            continue;
                        }
                        if lh > 1 {
                            left.enter_pending();
                            right.enter_pending();
                            continue;
                        }
                        break;
                    }
                    match (left.peek_item(), right.peek_item()) {
                        (None, None) => break,
                        (Some((lk, lv)), None) => {
                            on_diff(DiffEntry::Removed(lk, lv));
                            left.advance_item();
                        }
                        (None, Some((rk, rv))) => {
                            on_diff(DiffEntry::Added(rk, rv));
                            right.advance_item();
                        }
                        (Some((lk, lv)), Some((rk, rv))) => match lk.cmp(&rk) {
                            std::cmp::Ordering::Less => {
                                on_diff(DiffEntry::Removed(lk, lv));
                                left.advance_item();
                            }
                            std::cmp::Ordering::Greater => {
                                on_diff(DiffEntry::Added(rk, rv));
                                right.advance_item();
                            }
                            std::cmp::Ordering::Equal => {
                                if !same_val(lv, rv) {
                                    on_diff(DiffEntry::Updated(lk, lv, rv));
                                }
                                left.advance_item();
                                right.advance_item();
                            }
                        },
                    }
                }
            }
        }
    }

    /// Convenience wrapper over [`Self::diff_each`] splitting removed/added/updated.
    pub(crate) fn diff_against<'a>(
        &'a self,
        other: &'a Self,
        same_val: impl Fn(&V, &V) -> bool,
        mut on_removed: impl FnMut(K, &'a V),
        mut on_added: impl FnMut(K, &'a V),
        mut on_updated: impl FnMut(K, &'a V, &'a V),
    ) {
        self.diff_each(other, same_val, |entry| match entry {
            DiffEntry::Removed(k, v) => on_removed(k, v),
            DiffEntry::Added(k, v) => on_added(k, v),
            DiffEntry::Updated(k, old, new) => on_updated(k, old, new),
        });
    }
}

/// One difference yielded by [`CowTree::diff_each`].
pub(crate) enum DiffEntry<'a, K, V> {
    Removed(K, &'a V),
    Added(K, &'a V),
    Updated(K, &'a V, &'a V),
}

struct IterFrame<'a, K: Copy + Ord, V: Clone> {
    node: &'a CowNode<K, V>,
    idx: usize,
}

pub(crate) struct CowTreeIter<'a, K: Copy + Ord, V: Clone> {
    stack: Vec<IterFrame<'a, K, V>>,
}

impl<'a, K: Copy + Ord, V: Clone> CowTreeIter<'a, K, V> {
    fn push_left(&mut self, mut node: &'a CowNode<K, V>) {
        loop {
            self.stack.push(IterFrame { node, idx: 0 });
            match node {
                CowNode::Leaf { .. } => break,
                CowNode::Internal { children, .. } => {
                    if let Some(first) = children.get(0) {
                        node = first;
                    } else {
                        break;
                    }
                }
            }
        }
    }
}

impl<'a, K: Copy + Ord, V: Clone> Iterator for CowTreeIter<'a, K, V> {
    type Item = (K, &'a V);

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let frame = self.stack.last_mut()?;
            match frame.node {
                CowNode::Leaf { keys, vals } => {
                    if frame.idx < keys.len() {
                        let idx = frame.idx;
                        frame.idx = idx.checked_add(1_usize)?;
                        return keys.get(idx).copied().zip(vals.get(idx));
                    }
                    self.stack.pop();
                }
                CowNode::Internal {
                    keys,
                    vals,
                    children,
                } => {
                    if frame.idx < keys.len() {
                        let idx = frame.idx;
                        let next_idx = idx.checked_add(1_usize)?;
                        frame.idx = next_idx;
                        let item = keys.get(idx).copied().zip(vals.get(idx));
                        if let Some(right_child) = children.get(next_idx) {
                            self.push_left(right_child);
                        }
                        return item;
                    }
                    self.stack.pop();
                }
            }
        }
    }
}

/// Cursor supporting `O(1)` subtree skipping whenever two `CowTree`s share
/// `Arc` nodes at any depth along their lockstep in-order traversal.
struct DiffFrame<'a, K: Copy + Ord, V: Clone> {
    arc: &'a Arc<CowNode<K, V>>,
    /// For `Leaf`: next entry index `0..=keys.len()`.
    /// For `Internal`: even `2*i` means before child `i`; odd `2*i + 1` means
    /// at separator key `i`; `> 2*keys.len()` means exhausted.
    pos: usize,
    height: u8,
}

struct DiffCursor<'a, K: Copy + Ord, V: Clone> {
    /// Unentered subtree sitting immediately ahead of the cursor (root or
    /// `Internal::children[i]`), eligible for `O(1)` `Arc::ptr_eq` skip.
    pending: Option<(&'a Arc<CowNode<K, V>>, u8)>,
    stack: Vec<DiffFrame<'a, K, V>>,
}

impl<'a, K: Copy + Ord, V: Clone> DiffCursor<'a, K, V> {
    fn new(root: &'a Arc<CowNode<K, V>>, height: u8) -> Self {
        Self {
            pending: Some((root, height)),
            stack: Vec::new(),
        }
    }

    fn normalize(&mut self) {
        while self.pending.is_none() {
            let Some(top) = self.stack.last_mut() else {
                return;
            };
            match top.arc.as_ref() {
                CowNode::Leaf { keys, .. } => {
                    if top.pos < keys.len() {
                        return;
                    }
                    self.stack.pop();
                }
                CowNode::Internal { keys, children, .. } => {
                    if keys
                        .len()
                        .checked_mul(2_usize)
                        .is_none_or(|end| top.pos > end)
                    {
                        self.stack.pop();
                    } else if top.pos.is_multiple_of(2) {
                        let child_idx = top.pos / 2;
                        let Some(child) = children.get(child_idx) else {
                            self.stack.pop();
                            continue;
                        };
                        let Some(child_height) = top.height.checked_sub(1_u8) else {
                            self.stack.pop();
                            continue;
                        };
                        let Some(next_pos) = top.pos.checked_add(1_usize) else {
                            self.stack.pop();
                            continue;
                        };
                        top.pos = next_pos;
                        self.pending = Some((child, child_height));
                        return;
                    } else {
                        return;
                    }
                }
            }
        }
    }

    fn enter_pending(&mut self) {
        let Some((arc, height)) = self.pending.take() else {
            return;
        };
        self.stack.push(DiffFrame {
            arc,
            pos: 0,
            height,
        });
        self.normalize();
    }

    fn skip_pending(&mut self) {
        self.pending = None;
        self.normalize();
    }

    fn peek_item(&mut self) -> Option<(K, &'a V)> {
        while self.pending.is_some() {
            self.enter_pending();
        }
        self.normalize();
        let top = self.stack.last()?;
        match top.arc.as_ref() {
            CowNode::Leaf { keys, vals } => keys.get(top.pos).copied().zip(vals.get(top.pos)),
            CowNode::Internal { keys, vals, .. } => {
                let key_idx = top.pos / 2;
                keys.get(key_idx).copied().zip(vals.get(key_idx))
            }
        }
    }

    fn advance_item(&mut self) {
        if let Some(top) = self.stack.last_mut() {
            if let Some(next_pos) = top.pos.checked_add(1_usize) {
                top.pos = next_pos;
            }
        }
        self.normalize();
    }
}

// ---------------------------------------------------------------------------
// `PagedRowArena<T>` & `PagedArcIrArenas`
// ---------------------------------------------------------------------------

/// Compact slot-to-keys entry avoiding heap allocation for single-key slots.
#[derive(Clone, Debug)]
enum SlotKeys {
    One(RowOrderKey),
    Many(Arc<[RowOrderKey]>),
}

impl SlotKeys {
    #[inline]
    fn as_slice(&self) -> &[RowOrderKey] {
        match self {
            Self::One(k) => std::slice::from_ref(k),
            Self::Many(arc) => arc.as_ref(),
        }
    }
}

/// Persistent `CoW` `Arc`-paged arena of IR rows keyed by [`RowOrderKey`], with
/// a secondary flat 2-level `CoW` `slot -> keys` index for `O(1)` revised-slot lookup.
#[derive(Clone, Debug)]
pub(crate) struct PagedRowArena<T: Clone> {
    rows: CowTree<RowOrderKey, Arc<T>>,
    slot_keys: SlotPagedMap<SlotKeys>,
}

impl<T: Clone> Default for PagedRowArena<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Clone> PagedRowArena<T> {
    #[inline]
    pub(crate) const fn new() -> Self {
        Self {
            rows: CowTree::new(),
            slot_keys: SlotPagedMap::new(),
        }
    }

    #[inline]
    pub(crate) const fn len(&self) -> usize {
        self.rows.len()
    }

    #[inline]
    pub(crate) const fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    #[inline]
    pub(crate) fn get(&self, key: RowOrderKey) -> Option<&Arc<T>> {
        self.rows.get(key)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (RowOrderKey, &Arc<T>)> + '_ {
        self.rows.iter()
    }

    pub(crate) fn values(&self) -> impl Iterator<Item = &Arc<T>> + '_ {
        self.rows.iter().map(|(_, v)| v)
    }

    pub(crate) fn keys_for_slot(&self, slot: i64) -> &[RowOrderKey] {
        self.slot_keys.get(slot).map_or(&[], SlotKeys::as_slice)
    }

    pub(crate) fn insert_with_slot(&mut self, key: RowOrderKey, val: Arc<T>, slot: Option<i64>) {
        let existed = self.rows.insert(key, val).is_some();
        if !existed {
            if let Some(slot) = slot {
                self.add_slot_key(slot, key);
            }
        }
    }

    pub(crate) fn remove_with_slot(
        &mut self,
        key: RowOrderKey,
        slot: Option<i64>,
    ) -> Option<Arc<T>> {
        let removed = self.rows.remove(key)?;
        if let Some(slot) = slot {
            self.remove_slot_key(slot, key);
        }
        Some(removed)
    }

    fn add_slot_key(&mut self, slot: i64, key: RowOrderKey) {
        match self.slot_keys.get(slot) {
            None => {
                self.slot_keys.insert(slot, SlotKeys::One(key));
            }
            Some(SlotKeys::One(existing)) => {
                let existing = *existing;
                if existing == key {
                    return;
                }
                let pair = if key < existing {
                    [key, existing]
                } else {
                    [existing, key]
                };
                self.slot_keys.insert(slot, SlotKeys::Many(Arc::from(pair)));
            }
            Some(SlotKeys::Many(existing)) => {
                if existing.binary_search(&key).is_ok() {
                    return;
                }
                let Some(cap) = existing.len().checked_add(1_usize) else {
                    return;
                };
                let mut next = Vec::with_capacity(cap);
                next.extend_from_slice(existing);
                let pos = next.partition_point(|&k| k < key);
                next.insert(pos, key);
                self.slot_keys.insert(slot, SlotKeys::Many(Arc::from(next)));
            }
        }
    }

    fn remove_slot_key(&mut self, slot: i64, key: RowOrderKey) {
        match self.slot_keys.get(slot) {
            None => {}
            Some(SlotKeys::One(existing)) => {
                if *existing == key {
                    self.slot_keys.remove(slot);
                }
            }
            Some(SlotKeys::Many(existing)) => {
                let Ok(pos) = existing.binary_search(&key) else {
                    return;
                };
                if existing.len() <= 1 {
                    self.slot_keys.remove(slot);
                } else if existing.len() == 2 {
                    let survivor_idx = match pos {
                        0 => 1_usize,
                        1 => 0_usize,
                        _ => return,
                    };
                    let survivor = existing[survivor_idx];
                    self.slot_keys.insert(slot, SlotKeys::One(survivor));
                } else {
                    let Some(cap) = existing.len().checked_sub(1_usize) else {
                        return;
                    };
                    let Some(after) = pos.checked_add(1_usize) else {
                        return;
                    };
                    let mut next = Vec::with_capacity(cap);
                    next.extend_from_slice(&existing[..pos]);
                    next.extend_from_slice(&existing[after..]);
                    self.slot_keys.insert(slot, SlotKeys::Many(Arc::from(next)));
                }
            }
        }
    }

    pub(crate) fn to_vec(&self) -> Vec<T> {
        let mut out = Vec::with_capacity(self.len());
        for (_, row) in self.iter() {
            out.push((**row).clone());
        }
        out
    }

    pub(crate) fn diff_against<'a>(
        &'a self,
        other: &'a Self,
        on_removed: impl FnMut(RowOrderKey, &'a Arc<T>),
        on_added: impl FnMut(RowOrderKey, &'a Arc<T>),
        on_updated: impl FnMut(RowOrderKey, &'a Arc<T>, &'a Arc<T>),
    ) where
        T: PartialEq,
    {
        self.rows.diff_against(
            &other.rows,
            |a, b| Arc::ptr_eq(a, b) || **a == **b,
            on_removed,
            on_added,
            on_updated,
        );
    }
}

impl<T: ArenaRecord + Clone> PagedRowArena<T> {
    pub(crate) fn insert_record(&mut self, key: RowOrderKey, val: Arc<T>) {
        let new_slot = crate::history::body_closures::stable_ref(val.record_identity());
        let old = self.rows.insert(key, val);
        match old {
            Some(prev) => {
                let old_slot = crate::history::body_closures::stable_ref(prev.record_identity());
                if old_slot != new_slot {
                    if let Some(slot) = old_slot {
                        self.remove_slot_key(slot, key);
                    }
                    if let Some(slot) = new_slot {
                        self.add_slot_key(slot, key);
                    }
                }
            }
            None => {
                if let Some(slot) = new_slot {
                    self.add_slot_key(slot, key);
                }
            }
        }
    }

    pub(crate) fn remove_record(&mut self, key: RowOrderKey) -> Option<Arc<T>> {
        let removed = self.rows.remove(key)?;
        if let Some(slot) = crate::history::body_closures::stable_ref(removed.record_identity()) {
            self.remove_slot_key(slot, key);
        }
        Some(removed)
    }

    pub(crate) fn from_dense(slice: &[T]) -> Self {
        let mut arena = Self::new();
        for (idx, row) in slice.iter().enumerate() {
            arena.insert_record(
                RowOrderKey::Dense(u64_from_index(idx)),
                Arc::new(row.clone()),
            );
        }
        arena
    }
}

/// Persistent `Arc`-paged IR topology arenas for all 15 `Topology` record families.
#[derive(Clone, Default)]
pub(crate) struct PagedArcIrArenas {
    pub(crate) bodies: PagedRowArena<cadmpeg_ir::topology::Body>,
    pub(crate) regions: PagedRowArena<cadmpeg_ir::topology::Region>,
    pub(crate) shells: PagedRowArena<cadmpeg_ir::topology::Shell>,
    pub(crate) faces: PagedRowArena<cadmpeg_ir::topology::Face>,
    pub(crate) loops: PagedRowArena<cadmpeg_ir::topology::Loop>,
    pub(crate) coedges: PagedRowArena<cadmpeg_ir::topology::Coedge>,
    pub(crate) edges: PagedRowArena<cadmpeg_ir::topology::Edge>,
    pub(crate) vertices: PagedRowArena<cadmpeg_ir::topology::Vertex>,
    pub(crate) points: PagedRowArena<cadmpeg_ir::topology::Point>,
    pub(crate) surfaces: PagedRowArena<cadmpeg_ir::geometry::Surface>,
    pub(crate) curves: PagedRowArena<cadmpeg_ir::geometry::Curve>,
    pub(crate) subds: PagedRowArena<cadmpeg_ir::subd::SubdSurface>,
    pub(crate) pcurves: PagedRowArena<cadmpeg_ir::geometry::pcurve::Pcurve>,
    pub(crate) procedural_surfaces: PagedRowArena<cadmpeg_ir::geometry::ProceduralSurface>,
    pub(crate) procedural_curves: PagedRowArena<cadmpeg_ir::geometry::ProceduralCurve>,
}

impl PagedArcIrArenas {
    pub(crate) const fn new() -> Self {
        Self {
            bodies: PagedRowArena::new(),
            regions: PagedRowArena::new(),
            shells: PagedRowArena::new(),
            faces: PagedRowArena::new(),
            loops: PagedRowArena::new(),
            coedges: PagedRowArena::new(),
            edges: PagedRowArena::new(),
            vertices: PagedRowArena::new(),
            points: PagedRowArena::new(),
            surfaces: PagedRowArena::new(),
            curves: PagedRowArena::new(),
            subds: PagedRowArena::new(),
            pcurves: PagedRowArena::new(),
            procedural_surfaces: PagedRowArena::new(),
            procedural_curves: PagedRowArena::new(),
        }
    }

    /// Exact logical entity count matching `Topology::entity_count()`.
    #[inline]
    pub(crate) fn entity_count(&self) -> usize {
        let total = [
            self.bodies.len(),
            self.regions.len(),
            self.shells.len(),
            self.faces.len(),
            self.loops.len(),
            self.coedges.len(),
            self.edges.len(),
            self.vertices.len(),
            self.points.len(),
            self.surfaces.len(),
            self.curves.len(),
            self.subds.len(),
            self.pcurves.len(),
            self.procedural_surfaces.len(),
            self.procedural_curves.len(),
        ]
        .into_iter()
        .try_fold(0_usize, usize::checked_add);
        assert!(total.is_some(), "F3D logical entity count overflow");
        let Some(total) = total else {
            return 0_usize;
        };
        total
    }

    pub(crate) fn from_topology(topology: &Topology) -> Self {
        let mut out = Self::new();
        macro_rules! load {
            ($($field:ident $arm:ident),*) => {
                $(out.$field = PagedRowArena::from_dense(&topology.$field);)*
            };
        }
        topology_arenas!(load);
        out
    }

    pub(crate) fn to_topology(&self) -> Topology {
        let mut out = Topology::default();
        macro_rules! dump {
            ($($field:ident $arm:ident),*) => {
                $(out.$field = self.$field.to_vec();)*
            };
        }
        topology_arenas!(dump);
        out
    }
}

// ---------------------------------------------------------------------------
// `SlotRevisionTree` (CoW persistent `SlotId -> RevisionId` tracked in MemoryLedger)
// ---------------------------------------------------------------------------

/// Estimated per-entry memory footprint for [`SlotRevisionTree`] reservations.
const SLOT_REV_ENTRY_BYTES: u64 = 24;

/// Persistent flat 2-level `CoW` `Arc`-chunked `SlotId -> RevisionId` map bound
/// to an optional [`ArchiveKey`] and tracked in [`MemoryLedger`].
#[derive(Clone)]
pub(crate) struct SlotRevisionTree {
    archive: Option<ArchiveKey>,
    slots: SlotPagedMap<i64>,
    base_reservation: Option<Arc<MemoryReservation>>,
    delta_reservation: Option<Arc<MemoryReservation>>,
}

impl Default for SlotRevisionTree {
    fn default() -> Self {
        Self::new(None)
    }
}

impl SlotRevisionTree {
    pub(crate) const fn new(archive: Option<ArchiveKey>) -> Self {
        Self {
            archive,
            slots: SlotPagedMap::new(),
            base_reservation: None,
            delta_reservation: None,
        }
    }

    #[inline]
    pub(crate) const fn len(&self) -> usize {
        self.slots.len()
    }

    #[inline]
    pub(crate) fn get(&self, slot: i64) -> Option<i64> {
        self.slots.get(slot).copied()
    }

    /// Total bytes reserved by this tree's base and incremental `CoW` delta pages
    /// in [`MemoryLedger`].
    #[inline]
    pub(crate) fn reserved_bytes(&self) -> u64 {
        let base = self.base_reservation.as_ref().map_or(0_u64, |r| r.bytes());
        let delta = self.delta_reservation.as_ref().map_or(0_u64, |r| r.bytes());
        let total = base.checked_add(delta);
        assert!(total.is_some(), "slot revision tree reservation overflow");
        if let Some(total) = total {
            total
        } else {
            base
        }
    }

    pub(crate) fn from_slot_versions(
        versions: &SlotVersions,
        archive: Option<ArchiveKey>,
        ledger: Option<&MemoryLedger>,
    ) -> Self {
        let slots = SlotPagedMap::from_sorted_iter(versions.iter());
        let bytes = u64_from_index(slots.len()).checked_mul(SLOT_REV_ENTRY_BYTES);
        let base_reservation = ledger
            .and_then(|l| bytes.and_then(|b| l.try_reserve(b)))
            .map(Arc::new);
        Self {
            archive,
            slots,
            base_reservation,
            delta_reservation: None,
        }
    }

    /// Incrementally applies the undone changes of `state` in `O(Δ)`,
    /// copying only touched 64-slot leaf chunks and sharing the rest via `Arc`,
    /// keeping `base_reservation` shared across clones and resizing or replacing
    /// a single capped `delta_reservation` without dropping existing reservations
    /// on pressure.
    pub(crate) fn apply_undo(
        &mut self,
        state: &DeltaStateView<'_>,
        versions_after: &SlotVersions,
        ledger: Option<&MemoryLedger>,
    ) {
        let touched = state.changes.len();
        for change in &state.changes {
            let slot = change.slot();
            match versions_after.get(slot) {
                Some(rev) => {
                    self.slots.insert(slot, rev);
                }
                None => {
                    self.slots.remove(slot);
                }
            }
        }
        if touched > 0 {
            if let Some(ledger) = ledger {
                let Some(delta_bytes) =
                    u64_from_index(touched).checked_mul(SLOT_REV_ENTRY_BYTES * 2)
                else {
                    return;
                };
                let Some(cap) = u64_from_index(self.slots.len()).checked_mul(SLOT_REV_ENTRY_BYTES)
                else {
                    return;
                };
                if let Some(res) = self.delta_reservation.as_mut().and_then(Arc::get_mut) {
                    if let Some(next_bytes) = res.bytes().checked_add(delta_bytes) {
                        let target = next_bytes.min(cap);
                        if target > res.bytes() {
                            res.resize(target);
                        }
                    }
                } else if let Some(res) = ledger.try_reserve(delta_bytes.min(cap)) {
                    self.delta_reservation = Some(Arc::new(res));
                }
            }
        }
    }

    /// Returns the exact set of slots present in `self` whose revision differs
    /// from `before` (`before.get(slot) != Some(self[slot])`), skipping
    /// `Arc::ptr_eq` super-chunks (`4,096` slots) and leaf chunks (`64` slots) in `O(1)`.
    pub(crate) fn diff_changed(&self, before: Option<&Self>) -> Slots {
        let mut changed = Slots::default();
        match before {
            None => {
                for (slot, _) in &self.slots {
                    changed.insert(slot);
                }
            }
            Some(before) => {
                let same_archive = match (before.archive, self.archive) {
                    (Some(a), Some(b)) => a == b,
                    _ => true,
                };
                if !same_archive {
                    for (slot, _) in &self.slots {
                        changed.insert(slot);
                    }
                    return changed;
                }
                before.slots.diff_each(
                    &self.slots,
                    |a, b| a == b,
                    |entry| match entry {
                        SlotDiffEntry::Removed(_, _) => {}
                        SlotDiffEntry::Added(slot, _) | SlotDiffEntry::Updated(slot, _, _) => {
                            changed.insert(slot);
                        }
                    },
                );
            }
        }
        changed
    }

    /// Whether `slot` in `self` holds a revision that differs from `head`
    /// (`O(1)` query with zero full-table scan).
    #[inline]
    pub(crate) fn is_historical(&self, slot: i64, head: Option<&Self>) -> bool {
        if let Some(head) = head {
            if let (Some(a), Some(b)) = (head.archive, self.archive) {
                if a != b {
                    return self.get(slot).is_some();
                }
            }
        }
        self.get(slot)
            .is_some_and(|rev| head.and_then(|h| h.get(slot)) != Some(rev))
    }

    /// Materializes a [`SlotVersions`] map on demand (used only on rare
    /// `Purpose::State` fallbacks or shadow oracle verification).
    pub(crate) fn to_slot_versions(&self) -> SlotVersions {
        let mut versions = SlotVersions::new(0);
        for (slot, &rev) in &self.slots {
            versions.insert(slot, rev);
        }
        versions
    }

    /// Materializes a legacy [`Revisions`] slice for non-snapshot sinks.
    pub(crate) fn to_revisions(&self) -> Revisions {
        self.slots.iter().map(|(s, &r)| (s, r)).collect()
    }

    pub(crate) fn from_revisions(revs: &Revisions) -> Self {
        let slots = SlotPagedMap::from_sorted_iter(revs.0.iter().copied());
        Self {
            archive: None,
            slots,
            base_reservation: None,
            delta_reservation: None,
        }
    }
}

// ---------------------------------------------------------------------------
// `PersistentOrderedBodies`, `PersistentTargetMeta`, `RowSnapshot`
// ---------------------------------------------------------------------------

/// `O(1)`-clonable ordered body list preserving exact `Body` emission order.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub(crate) struct PersistentOrderedBodies {
    bodies: Arc<[BodyId]>,
}

impl PersistentOrderedBodies {
    pub(crate) fn from_arena(arena: &PagedRowArena<cadmpeg_ir::topology::Body>) -> Self {
        let vec: Vec<BodyId> = arena.values().map(|body| body.id.clone()).collect();
        Self {
            bodies: Arc::from(vec),
        }
    }

    pub(crate) fn from_slice(bodies: &[cadmpeg_ir::topology::Body]) -> Self {
        let vec: Vec<BodyId> = bodies.iter().map(|body| body.id.clone()).collect();
        Self {
            bodies: Arc::from(vec),
        }
    }

    pub(crate) fn to_vec(&self) -> Vec<BodyId> {
        self.bodies.to_vec()
    }
}

/// Source-side metadata attached to a requested stored state (distinct from
/// initial Head which carries no `SourceMeta`).
#[derive(Clone, Default)]
#[cfg_attr(test, derive(Debug, PartialEq))]
pub(crate) struct SourceMeta {
    pub(crate) projected_ends: usize,
    pub(crate) unknowns: Arc<[UnknownRecord]>,
    pub(crate) notes: Arc<[Note]>,
    pub(crate) helix_axes_assumed: usize,
}

/// Minimal `Arc`-shared target metadata preserving exact baseline ordering.
#[derive(Clone, Default)]
pub(crate) struct PersistentTargetMeta {
    pub(crate) bodies: PersistentOrderedBodies,
    pub(crate) unknowns: Arc<[UnknownRecord]>,
    pub(crate) notes: Arc<[Note]>,
    pub(crate) projected_ends: usize,
    pub(crate) helix_axes_assumed: usize,
}

/// Persistent `CoW` snapshot of a retained stored state.
///
/// Cloning is `O(1)` (bumping root `Arc` refcounts across the 15 arenas and
/// metadata). Diffing two `RowSnapshot`s skips untouched `Arc::ptr_eq` subtrees
/// in `O(1)` for `O(Δ)` incremental emission.
#[derive(Clone, Default)]
pub(crate) struct RowSnapshot {
    pub(crate) arenas: PagedArcIrArenas,
    pub(crate) target_meta: PersistentTargetMeta,
    pub(crate) logical_entity_count: usize,
}

impl RowSnapshot {
    pub(crate) fn new(
        arenas: PagedArcIrArenas,
        unknowns: Arc<[UnknownRecord]>,
        notes: Arc<[Note]>,
        projected_ends: usize,
        helix_axes_assumed: usize,
    ) -> Self {
        let bodies = PersistentOrderedBodies::from_arena(&arenas.bodies);
        let logical_entity_count = arenas.entity_count();
        Self {
            arenas,
            target_meta: PersistentTargetMeta {
                bodies,
                unknowns,
                notes,
                projected_ends,
                helix_axes_assumed,
            },
            logical_entity_count,
        }
    }

    pub(crate) fn from_state_records(records: &StateRecords) -> Self {
        let arenas = PagedArcIrArenas::from_topology(&records.records);
        let bodies = PersistentOrderedBodies::from_slice(&records.records.bodies);
        let logical_entity_count = records.records.entity_count();
        Self {
            arenas,
            target_meta: PersistentTargetMeta {
                bodies,
                unknowns: Arc::from(records.unknowns.clone()),
                notes: Arc::from(records.notes.clone()),
                projected_ends: records.projected_ends,
                helix_axes_assumed: records.helix_axes_assumed,
            },
            logical_entity_count,
        }
    }

    pub(crate) fn to_state_records(&self, sequence: u64) -> StateRecords {
        StateRecords {
            records: self.arenas.to_topology(),
            projected_ends: self.target_meta.projected_ends,
            unknowns: self.target_meta.unknowns.to_vec(),
            notes: self.target_meta.notes.to_vec(),
            helix_axes_assumed: self.target_meta.helix_axes_assumed,
            sequence,
        }
    }

    pub(crate) fn source_meta(&self) -> SourceMeta {
        SourceMeta {
            projected_ends: self.target_meta.projected_ends,
            unknowns: Arc::clone(&self.target_meta.unknowns),
            notes: Arc::clone(&self.target_meta.notes),
            helix_axes_assumed: self.target_meta.helix_axes_assumed,
        }
    }
}

/// Snapshot of the initial Head state (carries no [`SourceMeta`]).
#[derive(Clone)]
pub(crate) struct InitialHeadSnapshot {
    pub(crate) rows: RowSnapshot,
    pub(crate) sequence: u64,
}

/// Snapshot of a requested stored state (including projected plain Head).
#[derive(Clone)]
pub(crate) struct RequestedSnapshot {
    pub(crate) rows: RowSnapshot,
    pub(crate) source: SourceMeta,
    pub(crate) sequence: u64,
}

impl RequestedSnapshot {
    pub(crate) fn from_rows(rows: RowSnapshot, sequence: u64) -> Self {
        let source = rows.source_meta();
        Self {
            rows,
            source,
            sequence,
        }
    }

    pub(crate) fn from_state_records(records: &StateRecords) -> Self {
        let rows = RowSnapshot::from_state_records(records);
        Self::from_rows(rows, records.sequence)
    }

    pub(crate) fn to_state_records(&self) -> StateRecords {
        self.rows.to_state_records(self.sequence)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::ids::PointId;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::topology::Point;

    #[test]
    fn cow_tree_insert_remove_and_arc_skip_diff() {
        let mut a = CowTree::<u64, Arc<u64>>::new();
        for i in 0..500_u64 {
            assert_eq!(a.insert(i, Arc::new(i * 10)), None);
        }
        assert_eq!(a.len(), 500);
        for i in 0..500_u64 {
            assert_eq!(a.get(i).map(|v| **v), Some(i * 10));
        }

        let mut b = a.clone();
        // Modify 3 keys, remove 2 keys, add 2 keys.
        b.insert(10, Arc::new(999));
        b.insert(250, Arc::new(888));
        b.insert(499, Arc::new(777));
        assert_eq!(b.remove(5).map(|v| *v), Some(50));
        assert_eq!(b.remove(300).map(|v| *v), Some(3000));
        b.insert(500, Arc::new(5000));
        b.insert(600, Arc::new(6000));

        // Original `a` is untouched (CoW).
        assert_eq!(a.len(), 500);
        assert_eq!(a.get(10).map(|v| **v), Some(100));
        assert_eq!(a.get(5).map(|v| **v), Some(50));
        assert_eq!(b.len(), 500);

        let mut removed = Vec::new();
        let mut added = Vec::new();
        let mut updated = Vec::new();
        a.diff_against(
            &b,
            |x, y| Arc::ptr_eq(x, y) || **x == **y,
            |k, v| removed.push((k, **v)),
            |k, v| added.push((k, **v)),
            |k, old, new| updated.push((k, **old, **new)),
        );
        assert_eq!(removed, vec![(5, 50), (300, 3000)]);
        assert_eq!(added, vec![(500, 5000), (600, 6000)]);
        assert_eq!(
            updated,
            vec![(10, 100, 999), (250, 2500, 888), (499, 4990, 777)]
        );

        // Removing every key returns an empty tree cleanly.
        for i in 0..500_u64 {
            assert!(a.remove(i).is_some(), "missing key {i}");
        }
        assert!(a.is_empty());
        assert_eq!(a.iter().count(), 0);
    }

    #[test]
    fn paged_row_arena_tracks_slot_keys_and_diffs_in_order() {
        let mut arena = PagedRowArena::<Point>::new();
        for i in 1..=200_u32 {
            let pt = Point::new(
                PointId::mint(format!("f3d:brep:point#{i}")).unwrap(),
                FinitePoint3::new(Point3::new(f64::from(i), 0.0, 0.0)).unwrap(),
                None,
            );
            arena.insert_record(RowOrderKey::Dense(u64::from(i)), Arc::new(pt));
        }
        assert_eq!(arena.len(), 200);
        assert_eq!(arena.keys_for_slot(42), &[RowOrderKey::Dense(42)]);

        let mut next = arena.clone();
        next.remove_record(RowOrderKey::Dense(17));
        let updated_pt = Point::new(
            PointId::mint("f3d:brep:point#42").unwrap(),
            FinitePoint3::new(Point3::new(99.0, 1.0, 2.0)).unwrap(),
            None,
        );
        next.insert_record(RowOrderKey::Dense(42), Arc::new(updated_pt));

        let mut removed = Vec::new();
        let mut updated = Vec::new();
        arena.diff_against(
            &next,
            |k, v| removed.push((k, v.id.as_str().to_owned())),
            |_k, _v| {},
            |k, _old, new| updated.push((k, new.id.as_str().to_owned())),
        );
        assert_eq!(
            removed,
            vec![(RowOrderKey::Dense(17), "f3d:brep:point#17".to_owned())]
        );
        assert_eq!(
            updated,
            vec![(RowOrderKey::Dense(42), "f3d:brep:point#42".to_owned())]
        );
        assert!(next.keys_for_slot(17).is_empty());
    }

    #[test]
    fn slot_revision_tree_matches_legacy_revisions_changes() {
        let mut before_tree = SlotRevisionTree::new(None);
        for s in 0..100_i64 {
            before_tree.slots.insert(s, s);
        }
        let head_tree = before_tree.clone();
        let mut after_tree = before_tree.clone();
        after_tree.slots.insert(10, 500);
        after_tree.slots.insert(50, 501);
        after_tree.slots.remove(20);
        after_tree.slots.insert(105, 502);

        let before_legacy = before_tree.to_revisions();
        let after_legacy = after_tree.to_revisions();
        let head_legacy = head_tree.to_revisions();

        let (legacy_changed, legacy_hist) =
            after_legacy.changes(Some(&before_legacy), Some(&head_legacy));
        let tree_changed = after_tree.diff_changed(Some(&before_tree));

        let mut l_ch: Vec<i64> = legacy_changed.iter().collect();
        l_ch.sort_unstable();
        let mut t_ch: Vec<i64> = tree_changed.iter().collect();
        t_ch.sort_unstable();
        assert_eq!(t_ch, l_ch);

        for s in 0..110_i64 {
            assert_eq!(
                after_tree.is_historical(s, Some(&head_tree)),
                legacy_hist.contains(s),
                "historical mismatch for slot {s}"
            );
        }
    }

    #[test]
    fn cow_tree_diff_skips_shared_subtrees_and_handles_absent_remove_and_collapse() {
        let mut base = CowTree::<u64, u64>::new();
        for k in 1..=20_000_u64 {
            base.insert(k, k * 10);
        }
        assert!(base.height >= 3, "20k-entry B-tree must have height >= 3");

        let mut next = base.clone();
        assert_eq!(next.remove(500), Some(5_000));
        assert_eq!(next.insert(10_000, 999_999), Some(100_000));
        assert_eq!(next.insert(20_001, 200_010), None);

        let same_val_calls = std::cell::Cell::new(0_usize);
        let mut removed = Vec::new();
        let mut added = Vec::new();
        let mut updated = Vec::new();
        base.diff_against(
            &next,
            |a, b| {
                same_val_calls.set(same_val_calls.get() + 1);
                a == b
            },
            |k, &v| removed.push((k, v)),
            |k, &v| added.push((k, v)),
            |k, &old, &new| updated.push((k, old, new)),
        );
        assert_eq!(removed, vec![(500, 5_000)]);
        assert_eq!(added, vec![(20_001, 200_010)]);
        assert_eq!(updated, vec![(10_000, 100_000, 999_999)]);
        assert!(
            same_val_calls.get() < 256,
            "O(Δ log N) diff must skip shared Arc subtrees, saw {} same_val calls",
            same_val_calls.get()
        );

        // Minimal 2-child root (1 key, two TREE_MIN_KEYS children): absent
        // remove must NOT mutate or clone the root, and actual remove must
        // collapse the empty Internal root cleanly.
        let mut small = CowTree::<u64, u64>::new();
        for k in 0..=31_u64 {
            small.insert(k, k);
        }
        small.remove(31);
        assert_eq!(small.height, 2);
        let snap = small.clone();
        assert_eq!(small.remove(999), None);
        assert!(
            Arc::ptr_eq(small.root.as_ref().unwrap(), snap.root.as_ref().unwrap()),
            "absent remove must not clone CoW root"
        );
        assert_eq!(small.height, 2);
        assert_eq!(small.remove(0), Some(0));
        assert_eq!(small.height, 1);
        let mut diff_removed = Vec::new();
        snap.diff_against(
            &small,
            |a, b| a == b,
            |k, &v| diff_removed.push((k, v)),
            |_, _| panic!("unexpected add"),
            |_, _, _| panic!("unexpected update"),
        );
        assert_eq!(diff_removed, vec![(0, 0)]);
    }

    #[test]
    fn slot_revision_tree_retains_base_reservation_across_apply_undo_and_pressure() {
        use cadmpeg_asm::history::EntityChange;

        let ledger = MemoryLedger::with_budget(1 << 20);
        assert_eq!(ledger.live_bytes(), 0);
        {
            let mut versions = SlotVersions::new(200);
            let head = SlotRevisionTree::from_slot_versions(&versions, None, Some(&ledger));
            let base_bytes = ledger.live_bytes();
            assert!(base_bytes > 0);
            assert_eq!(head.reserved_bytes(), base_bytes);

            let mut child = head.clone();
            drop(head);
            assert_eq!(ledger.live_bytes(), base_bytes);

            versions.insert(5, 500);
            let state = DeltaStateView {
                state_id: 2,
                node_index: 1,
                previous_ref: None,
                next_ref: None,
                records: Vec::new(),
                changes: vec![EntityChange::Update { old: 500, new: 5 }],
            };
            child.apply_undo(&state, &versions, Some(&ledger));
            assert!(
                ledger.live_bytes() > base_bytes,
                "base reservation must remain live alongside delta reservation"
            );
            assert_eq!(child.reserved_bytes(), ledger.live_bytes());

            // Under exhausted ledger (`try_reserve` == None), existing reservations
            // must NOT be overwritten or dropped.
            let tight = MemoryLedger::with_budget(1);
            let before_tight = ledger.live_bytes();
            let mut shared_child = child.clone();
            shared_child.apply_undo(&state, &versions, Some(&tight));
            assert_eq!(ledger.live_bytes(), before_tight);
            assert_eq!(shared_child.reserved_bytes(), before_tight);
            drop(shared_child);

            // Repeated in-place `apply_undo` resizes in place and caps delta at
            // `slots.len() * SLOT_REV_ENTRY_BYTES` with zero unbounded growth.
            for _ in 0..500 {
                child.apply_undo(&state, &versions, Some(&ledger));
            }
            assert!(
                ledger.live_bytes() <= base_bytes * 2,
                "repeated in-place apply_undo must remain capped at 2x base_bytes: {} vs {}",
                ledger.live_bytes(),
                base_bytes * 2
            );
        }
        assert_eq!(ledger.live_bytes(), 0);
    }
}
