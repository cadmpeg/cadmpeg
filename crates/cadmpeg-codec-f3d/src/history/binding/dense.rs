// SPDX-License-Identifier: Apache-2.0
//! Dense slot/part identifiers, reusable generation-stamped mark sets, and
//! compact inline lists for incremental history planning.

use crate::history_records::fast_map::FastMap;
use std::collections::hash_map::Entry;

/// Dense zero-based index for [`MarkSet`] membership.
pub(super) trait DenseId: Copy + Eq {
    fn idx(self) -> usize;
    fn from_idx(index: usize) -> Option<Self>;
}

/// Compact identifier for a slot in one history's [`SlotInterner`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct SlotId(pub(super) u32);

impl DenseId for SlotId {
    #[inline]
    fn idx(self) -> usize {
        const _: () = assert!(usize::BITS >= 32);
        usize::try_from(self.0).unwrap_or_default()
    }

    #[inline]
    fn from_idx(index: usize) -> Option<Self> {
        u32::try_from(index).ok().map(Self)
    }
}

/// Compact identifier for an active `(face, anchor)` unit part in [`super::Units`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct PartId(pub(super) u32);

impl DenseId for PartId {
    #[inline]
    fn idx(self) -> usize {
        const _: () = assert!(usize::BITS >= 32);
        usize::try_from(self.0).unwrap_or_default()
    }

    #[inline]
    fn from_idx(index: usize) -> Option<Self> {
        u32::try_from(index).ok().map(Self)
    }
}

/// Maps `i64` entity slots to dense `SlotId(u32)`.
///
/// Slots in `0..direct_cap` map directly with zero hash lookups; sparse or
/// negative synthetic slots fall back to an overflow table.
pub(super) struct SlotInterner {
    direct_cap: usize,
    overflow: FastMap<i64, SlotId>,
    overflow_slots: Vec<i64>,
}

impl SlotInterner {
    pub(super) fn new(direct_cap: usize) -> Self {
        Self {
            direct_cap,
            overflow: FastMap::default(),
            overflow_slots: Vec::new(),
        }
    }

    #[inline]
    pub(super) fn len(&self) -> usize {
        self.direct_cap + self.overflow_slots.len()
    }

    #[inline]
    pub(super) fn has_overflow(&self) -> bool {
        !self.overflow_slots.is_empty()
    }

    #[inline]
    pub(super) fn get(&self, slot: i64) -> Option<SlotId> {
        if slot >= 0 {
            if let Ok(index) = usize::try_from(slot) {
                if index < self.direct_cap {
                    return u32::try_from(index).ok().map(SlotId);
                }
            }
        }
        self.overflow.get(&slot).copied()
    }

    #[inline]
    pub(super) fn intern(&mut self, slot: i64) -> Option<SlotId> {
        if slot >= 0 {
            if let Ok(index) = usize::try_from(slot) {
                if index < self.direct_cap {
                    return u32::try_from(index).ok().map(SlotId);
                }
            }
        }
        match self.overflow.entry(slot) {
            Entry::Occupied(entry) => Some(*entry.get()),
            Entry::Vacant(entry) => {
                let raw = self.direct_cap.checked_add(self.overflow_slots.len())?;
                let id = SlotId(u32::try_from(raw).ok()?);
                self.overflow_slots.push(slot);
                entry.insert(id);
                Some(id)
            }
        }
    }

    #[inline]
    pub(super) fn slot(&self, id: SlotId) -> i64 {
        let index = id.idx();
        if index < self.direct_cap {
            i64::from(id.0)
        } else {
            self.overflow_slots[index - self.direct_cap]
        }
    }
}

/// Reusable generation-stamped dense set.
///
/// `clear` bumps the generation counter without zeroing `marks` unless the
/// `u32` counter wraps.
pub(super) struct MarkSet<Id: DenseId> {
    marks: Vec<u32>,
    gen: u32,
    items: Vec<Id>,
}

impl<Id: DenseId> Default for MarkSet<Id> {
    fn default() -> Self {
        Self {
            marks: Vec::new(),
            gen: 1,
            items: Vec::new(),
        }
    }
}

impl<Id: DenseId> MarkSet<Id> {
    pub(super) fn with_capacity(cap: usize) -> Self {
        let marks = std::iter::repeat_n(0, cap).collect();
        Self {
            marks,
            gen: 1,
            items: Vec::new(),
        }
    }

    #[inline]
    pub(super) fn clear(&mut self) {
        if let Some(next) = self.gen.checked_add(1) {
            self.gen = next;
        } else {
            self.marks.fill(0);
            self.gen = 1;
        }
        self.items.clear();
    }

    #[cfg(test)]
    pub(super) fn set_gen_max(&mut self) {
        self.gen = u32::MAX;
    }

    #[inline]
    pub(super) fn ensure_cap(&mut self, cap: usize) {
        if self.marks.len() < cap {
            self.marks.resize(cap, 0);
        }
    }

    #[inline]
    pub(super) fn insert(&mut self, id: Id) -> bool {
        let idx = id.idx();
        if idx >= self.marks.len() {
            self.marks.resize(idx + 1, 0);
        }
        if self.marks[idx] == self.gen {
            false
        } else {
            self.marks[idx] = self.gen;
            self.items.push(id);
            true
        }
    }

    #[inline]
    pub(super) fn contains(&self, id: Id) -> bool {
        self.marks.get(id.idx()).copied() == Some(self.gen)
    }

    #[inline]
    pub(super) fn items(&self) -> &[Id] {
        &self.items
    }

    #[inline]
    pub(super) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    #[inline]
    pub(super) fn len(&self) -> usize {
        self.items.len()
    }

    #[inline]
    pub(super) fn extend(&mut self, iter: impl IntoIterator<Item = Id>) {
        for id in iter {
            self.insert(id);
        }
    }

    pub(super) fn clone_from(&mut self, other: &Self) {
        self.clear();
        self.ensure_cap(other.marks.len());
        self.extend(other.items.iter().copied());
    }
}

/// Two-element inline list that spills to a heap `Vec` only at 3+ items.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(super) enum SmallList<T> {
    #[default]
    Empty,
    One(T),
    Two(T, T),
    Many(Vec<T>),
}

impl<T: Copy + PartialEq> SmallList<T> {
    #[inline]
    pub(super) fn is_empty(&self) -> bool {
        matches!(self, Self::Empty)
    }

    #[inline]
    pub(super) fn contains(&self, value: &T) -> bool {
        match self {
            Self::Empty => false,
            Self::One(a) => a == value,
            Self::Two(a, b) => a == value || b == value,
            Self::Many(items) => items.contains(value),
        }
    }

    #[inline]
    pub(super) fn push_unchecked(&mut self, value: T) {
        match self {
            Self::Empty => *self = Self::One(value),
            Self::One(a) => *self = Self::Two(*a, value),
            Self::Two(a, b) => *self = Self::Many(vec![*a, *b, value]),
            Self::Many(items) => items.push(value),
        }
    }

    #[inline]
    pub(super) fn insert_unique(&mut self, value: T) -> bool {
        if self.contains(&value) {
            return false;
        }
        self.push_unchecked(value);
        true
    }

    #[inline]
    pub(super) fn swap_remove(&mut self, value: &T) -> bool {
        match self {
            Self::Empty => false,
            Self::One(a) => {
                if a == value {
                    *self = Self::Empty;
                    true
                } else {
                    false
                }
            }
            Self::Two(a, b) => {
                if a == value {
                    *self = Self::One(*b);
                    true
                } else if b == value {
                    *self = Self::One(*a);
                    true
                } else {
                    false
                }
            }
            Self::Many(items) => {
                let Some(pos) = items.iter().position(|item| item == value) else {
                    return false;
                };
                items.swap_remove(pos);
                if items.len() == 2 {
                    *self = Self::Two(items[0], items[1]);
                } else if items.len() == 1 {
                    *self = Self::One(items[0]);
                } else if items.is_empty() {
                    *self = Self::Empty;
                }
                true
            }
        }
    }

    #[inline]
    pub(super) fn iter(&self) -> SmallListIter<'_, T> {
        match self {
            Self::Empty => SmallListIter::Inline([None, None], 0),
            Self::One(a) => SmallListIter::Inline([Some(*a), None], 0),
            Self::Two(a, b) => SmallListIter::Inline([Some(*a), Some(*b)], 0),
            Self::Many(items) => SmallListIter::Slice(items.iter()),
        }
    }
}

pub(super) enum SmallListIter<'a, T> {
    Inline([Option<T>; 2], usize),
    Slice(std::slice::Iter<'a, T>),
}

impl<T: Copy> Iterator for SmallListIter<'_, T> {
    type Item = T;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Inline(pair, pos) => {
                let item = pair.get(*pos).copied().flatten()?;
                *pos += 1;
                Some(item)
            }
            Self::Slice(iter) => iter.next().copied(),
        }
    }
}

/// Set with O(1) lookup/update, zero empty allocation, and contiguous iteration.
#[derive(Default)]
pub(super) struct CompactSet {
    index: FastMap<SlotId, u32>,
    items: Vec<SlotId>,
}

impl CompactSet {
    #[inline]
    pub(super) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    #[inline]
    pub(super) fn len(&self) -> usize {
        self.items.len()
    }

    #[inline]
    pub(super) fn contains(&self, id: SlotId) -> bool {
        self.index.contains_key(&id)
    }

    #[inline]
    pub(super) fn items(&self) -> &[SlotId] {
        &self.items
    }

    #[inline]
    pub(super) fn insert(&mut self, id: SlotId) -> bool {
        let Entry::Vacant(entry) = self.index.entry(id) else {
            return false;
        };
        let Ok(pos) = u32::try_from(self.items.len()) else {
            return false;
        };
        self.items.push(id);
        entry.insert(pos);
        true
    }

    #[inline]
    pub(super) fn remove(&mut self, id: SlotId) -> bool {
        let Some(pos) = self.index.remove(&id) else {
            return false;
        };
        let Ok(index) = usize::try_from(pos) else {
            return false;
        };
        self.items.swap_remove(index);
        if let Some(&moved) = self.items.get(index) {
            if let Some(slot) = self.index.get_mut(&moved) {
                *slot = pos;
            }
        }
        true
    }

    pub(super) fn clear(&mut self) {
        self.index.clear();
        self.items.clear();
    }
}
