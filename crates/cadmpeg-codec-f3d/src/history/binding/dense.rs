// SPDX-License-Identifier: Apache-2.0
//! Dense slot/part identifiers, reusable generation-stamped mark sets, and
//! compact inline lists for incremental history planning.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use std::collections::hash_map::Entry;

pub(super) trait DenseId: Copy + Eq {
    fn idx(self) -> usize;
    fn from_idx(index: usize) -> Option<Self>;
}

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
#[derive(Default)]
pub(super) struct SlotInterner {
    direct_cap: usize,
    total_len: usize,
    overflow: FastMap<i64, SlotId>,
    overflow_slots: Vec<i64>,
}

impl SlotInterner {
    pub(super) fn new(direct_cap: usize) -> Self {
        Self {
            direct_cap,
            total_len: direct_cap,
            overflow: FastMap::default(),
            overflow_slots: Vec::new(),
        }
    }

    #[inline]
    pub(super) fn len(&self) -> usize {
        self.total_len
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
                let next_len = raw.checked_add(1)?;
                self.overflow_slots.push(slot);
                self.total_len = next_len;
                entry.insert(id);
                Some(id)
            }
        }
    }

    #[inline]
    pub(super) fn slot(&self, id: SlotId) -> i64 {
        let index = id.idx();
        if let Some(offset) = index.checked_sub(self.direct_cap) {
            self.overflow_slots
                .get(offset)
                .copied()
                .unwrap_or_else(|| i64::from(id.0))
        } else {
            i64::from(id.0)
        }
    }
}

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
        let mut marks = Vec::new();
        if marks.try_reserve_exact(cap).is_ok() {
            marks.extend((0..cap).map(|_| 0_u32));
        }
        Self {
            marks,
            gen: 1,
            items: Vec::new(),
        }
    }

    #[inline]
    pub(super) fn clear(&mut self) {
        cadmpeg_core::collections::next_epoch(&mut self.gen, &mut self.marks);
        self.items.clear();
    }

    #[cfg(test)]
    pub(super) fn set_gen_max(&mut self) {
        self.gen = u32::MAX;
    }

    #[inline]
    pub(super) fn ensure_cap(&mut self, cap: usize) {
        if let Some(additional) = cap.checked_sub(self.marks.len()) {
            if additional > 0 && self.marks.try_reserve_exact(additional).is_ok() {
                self.marks.extend((0..additional).map(|_| 0_u32));
            }
        }
    }

    #[inline]
    pub(super) fn insert(&mut self, id: Id) -> bool {
        let idx = id.idx();
        if idx >= self.marks.len() {
            let Some(needed) = idx.checked_add(1) else {
                return false;
            };
            let Some(additional) = needed.checked_sub(self.marks.len()) else {
                return false;
            };
            if self.marks.try_reserve_exact(additional).is_err() {
                return false;
            }
            self.marks.extend((0..additional).map(|_| 0_u32));
        }
        let Some(mark) = self.marks.get_mut(idx) else {
            return false;
        };
        if *mark == self.gen {
            false
        } else {
            *mark = self.gen;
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
