// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
use super::dense::{DenseId, SlotId, SlotInterner};
use super::Slots;
use crate::history::rows::Rows;
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalBodyDesignLink, AsmHistoricalCarrierBinding, AsmHistoricalCoedge,
    AsmHistoricalCone, AsmHistoricalCurveAxis, AsmHistoricalCylinder, AsmHistoricalEdge,
    AsmHistoricalEdgeSample, AsmHistoricalEnvelope, AsmHistoricalFaceSample,
    AsmHistoricalFaceSense, AsmHistoricalOptionalCarrierBinding,
    AsmHistoricalPersistentSubentityTag, AsmHistoricalPickTags, AsmHistoricalPlane,
    AsmHistoricalPoint, AsmHistoricalRelation, AsmHistoricalSurfaceAxis,
    AsmHistoricalSurfaceRadius, AsmHistoricalTopology,
};

type Families = u64;

#[derive(Default)]
struct SlotTable {
    interner: SlotInterner,
    families: Vec<Families>,
    marks: Vec<u32>,
    written: Vec<Families>,
    gen: u32,
}

fn zeroed_vec<T: Copy>(count: usize, value: T) -> Vec<T> {
    let mut out = Vec::new();
    if out.try_reserve_exact(count).is_ok() {
        out.extend((0..count).map(|_| value));
    }
    out
}

impl SlotTable {
    fn with_direct_cap(direct_cap: usize) -> Self {
        Self {
            interner: SlotInterner::new(direct_cap),
            families: zeroed_vec(direct_cap, 0),
            marks: zeroed_vec(direct_cap, 0),
            written: zeroed_vec(direct_cap, 0),
            gen: 0,
        }
    }

    #[inline]
    fn get(&self, slot: i64) -> Option<usize> {
        self.interner.get(slot).map(DenseId::idx)
    }

    #[inline]
    fn intern(&mut self, slot: i64) -> Option<usize> {
        let idx = self.interner.intern(slot)?.idx();
        if idx == self.families.len() {
            self.families.push(0);
            self.marks.push(0);
            self.written.push(0);
        }
        Some(idx)
    }

    #[inline]
    fn next_gen(&mut self) -> u32 {
        cadmpeg_core::collections::next_epoch(&mut self.gen, &mut self.marks);
        self.gen
    }
}

struct FamilyMap<T> {
    index: Vec<u32>,
    pool: Vec<Rows<T>>,
    free: Vec<u32>,
}

impl<T> Default for FamilyMap<T> {
    fn default() -> Self {
        Self {
            index: Vec::new(),
            pool: Vec::new(),
            free: Vec::new(),
        }
    }
}

#[inline]
fn pool_index(p: u32) -> Option<usize> {
    usize::try_from(p).ok()
}

impl<T> FamilyMap<T> {
    #[inline]
    fn get(&self, idx: usize) -> Option<&[T]> {
        let p = *self.index.get(idx)?;
        if p == u32::MAX {
            None
        } else {
            let pi = pool_index(p)?;
            Some(self.pool[pi].as_slice())
        }
    }

    #[inline]
    fn push_row(&mut self, idx: usize, value: T) {
        self.upsert(idx, value, Rows::One, Rows::push);
    }

    #[inline]
    fn upsert<S>(
        &mut self,
        idx: usize,
        source: S,
        fresh: impl FnOnce(S) -> Rows<T>,
        update: impl FnOnce(&mut Rows<T>, S),
    ) {
        if idx >= self.index.len() {
            let Some(needed) = idx.checked_add(1) else {
                return;
            };
            let Some(additional) = needed.checked_sub(self.index.len()) else {
                return;
            };
            if self.index.try_reserve_exact(additional).is_err() {
                return;
            }
            self.index.extend((0..additional).map(|_| u32::MAX));
        }
        let p = self.index[idx];
        if p == u32::MAX {
            let slot_p = if let Some(recycled) = self.free.pop() {
                if let Some(pi) = pool_index(recycled) {
                    self.pool[pi] = fresh(source);
                }
                recycled
            } else {
                let Ok(next) = u32::try_from(self.pool.len()) else {
                    return;
                };
                self.pool.push(fresh(source));
                next
            };
            self.index[idx] = slot_p;
        } else if let Some(pi) = pool_index(p) {
            update(&mut self.pool[pi], source);
        }
    }

    #[inline]
    fn remove(&mut self, idx: usize) {
        let Some(entry) = self.index.get_mut(idx) else {
            return;
        };
        let p = std::mem::replace(entry, u32::MAX);
        if p != u32::MAX {
            if let Some(pi) = pool_index(p) {
                self.pool[pi] = Rows::Empty;
                self.free.push(p);
            }
        }
    }
}

impl<T: Clone> FamilyMap<T> {
    #[inline]
    fn set_slice(&mut self, idx: usize, rows: &[T]) {
        self.upsert(
            idx,
            rows,
            |rows| {
                let mut slot = Rows::Empty;
                slot.assign_slice(rows);
                slot
            },
            Rows::assign_slice,
        );
    }

    #[inline]
    fn extend_slice(&mut self, idx: usize, rows: &[T]) {
        if let Some(&p) = self.index.get(idx).filter(|&&p| p != u32::MAX) {
            if let Some(pi) = pool_index(p) {
                self.pool[pi].extend_from_slice(rows);
            }
        } else {
            self.set_slice(idx, rows);
        }
    }

    #[inline]
    fn set_shared_range(
        &mut self,
        idx: usize,
        rows: &cadmpeg_f3d_native::history_records::SharedVec<T>,
        start: usize,
        end: usize,
    ) {
        if start == end {
            self.set_slice(idx, &[]);
            return;
        }
        let mut first = true;
        if !for_each_shared_chunk(rows, start, end, |chunk| {
            if first {
                self.set_slice(idx, chunk);
                first = false;
            } else {
                self.extend_slice(idx, chunk);
            }
            true
        }) {
            self.set_slice(idx, &[]);
        }
    }
}

fn group<T>(
    rows: impl IntoIterator<Item = T>,
    key: impl Fn(&T) -> i64,
    family: Families,
    slots: &mut SlotTable,
) -> FamilyMap<T> {
    let iter = rows.into_iter();
    let (hint, _) = iter.size_hint();
    let mut map = FamilyMap::default();
    if hint > 0 {
        if !slots.interner.has_overflow() {
            let len = slots.families.len();
            if map.index.try_reserve_exact(len).is_ok() {
                map.index.extend((0..len).map(|_| u32::MAX));
            }
        }
        // discarded-value: best-effort preallocation; pushes below preserve behavior
        let _ = map.pool.try_reserve(hint);
    }
    for row in iter {
        let slot = key(&row);
        let Some(idx) = slots.intern(slot) else {
            continue;
        };
        slots.families[idx] |= family;
        map.push_row(idx, row);
    }
    map
}

fn ordered_rows<T>(
    rows: &cadmpeg_f3d_native::history_records::SharedVec<T>,
    key: impl Fn(&T) -> i64,
) -> bool {
    rows.is_sorted_by_key(key)
}

fn strictly_sorted_slice(keys: &[i64]) -> bool {
    keys.windows(2).all(|pair| pair[0] < pair[1])
}

fn write_family<T: Clone>(
    current: &mut FamilyMap<T>,
    slots: &mut SlotTable,
    gen: u32,
    rows: &cadmpeg_f3d_native::history_records::SharedVec<T>,
    key: impl Fn(&T) -> i64,
    family: Families,
) {
    for page in rows.pages() {
        for run in page.chunk_by(|left, right| key(left) == key(right)) {
            let slot = key(&run[0]);
            let Some(idx) = slots.get(slot) else {
                continue;
            };
            if slots.marks[idx] != gen {
                continue;
            }
            if slots.written[idx] & family == 0 {
                current.set_slice(idx, run);
                slots.written[idx] |= family;
            } else {
                current.extend_slice(idx, run);
            }
        }
    }
}

/// Visit contiguous page slices covering `rows[start..end]`. Stops early if
/// `visit` returns `false`, returning whether every slice was accepted.
#[inline]
fn for_each_shared_chunk<T>(
    rows: &cadmpeg_f3d_native::history_records::SharedVec<T>,
    start: usize,
    end: usize,
    mut visit: impl FnMut(&[T]) -> bool,
) -> bool {
    if start == end {
        return true;
    }
    let pages = rows.pages();
    if let [flat] = pages {
        return visit(&flat[start..end]);
    }
    let prefix = rows.page_prefix();
    let Some(mut page_idx) = prefix.partition_point(|&p| p <= start).checked_sub(1) else {
        return false;
    };
    let Some(mut offset) = start.checked_sub(prefix[page_idx]) else {
        return false;
    };
    let Some(mut remaining) = end.checked_sub(start) else {
        return false;
    };
    while remaining > 0 {
        let Some(page) = pages.get(page_idx) else {
            return false;
        };
        let Some(avail) = page.len().checked_sub(offset) else {
            return false;
        };
        let take = avail.min(remaining);
        let Some(chunk_end) = offset.checked_add(take) else {
            return false;
        };
        if !visit(&page[offset..chunk_end]) {
            return false;
        }
        let Some(next_remaining) = remaining.checked_sub(take) else {
            return false;
        };
        remaining = next_remaining;
        if remaining > 0 {
            let Some(next_page) = page_idx.checked_add(1) else {
                return false;
            };
            page_idx = next_page;
            offset = 0;
        }
    }
    true
}

/// Compare `existing` against `rows[start..end]` without cloning or allocating.
#[inline]
fn eq_shared_range<T: PartialEq>(
    existing: &[T],
    rows: &cadmpeg_f3d_native::history_records::SharedVec<T>,
    start: usize,
    end: usize,
) -> bool {
    if Some(existing.len()) != end.checked_sub(start) {
        return false;
    }
    let mut pos = 0_usize;
    for_each_shared_chunk(rows, start, end, |chunk| {
        let Some(next_pos) = pos.checked_add(chunk.len()) else {
            return false;
        };
        let ok = existing.get(pos..next_pos) == Some(chunk);
        pos = next_pos;
        ok
    })
}

/// Extend `dst` with clones of `rows[start..end]` without an intermediate `Vec`.
#[inline]
fn extend_shared_range<T: Clone>(
    dst: &mut cadmpeg_f3d_native::history_records::SharedVec<T>,
    rows: &cadmpeg_f3d_native::history_records::SharedVec<T>,
    start: usize,
    end: usize,
) {
    for_each_shared_chunk(rows, start, end, |chunk| {
        dst.extend_from_slice(chunk);
        true
    });
}

macro_rules! indexed_topology {
    (entities { $($entity:ident = $ebit:literal: $ety:ty => $ekey:expr),* $(,)? }
     containers { $($container:ident = $cbit:literal: $cty:ty => $ckey:expr),* $(,)? }) => {
        #[derive(Default)]
        pub(super) struct IndexedTopology {
            slots: SlotTable,
            $($entity: FamilyMap<$ety>),*,
            $($container: FamilyMap<$cty>),*
        }
        impl IndexedTopology {
            const ENTITIES: Families = $((1 << $ebit))|*;
            const CONTAINERS: Families = $((1 << $cbit))|*;
        }
        const _: () = assert!(
            IndexedTopology::ENTITIES | IndexedTopology::CONTAINERS
                == (1 << [$($ebit,)* $($cbit,)*].len()) - 1,
            "family bits are distinct and dense"
        );
        impl From<AsmHistoricalTopology> for IndexedTopology {
            fn from(topology: AsmHistoricalTopology) -> Self {
                let approx_keys = [
                    topology.faces.len(),
                    topology.loops.len(),
                    topology.coedges.len(),
                    topology.edges.len(),
                    topology.vertices.len(),
                    topology.points.len(),
                    topology.surfaces.len(),
                    topology.curves.len(),
                    topology.pcurves.len(),
                    topology.bodies.len(),
                    topology.regions.len(),
                    topology.shells.len(),
                ]
                .into_iter()
                .try_fold(0_usize, usize::checked_add);
                let mut max_slot = 0_usize;
                $(for row in topology.$entity.iter() {
                    if let Ok(u) = usize::try_from($ekey(row)) {
                        max_slot = max_slot.max(u);
                    }
                })*
                $(for row in topology.$container.iter() {
                    if let Ok(u) = usize::try_from($ckey(row)) {
                        max_slot = max_slot.max(u);
                    }
                })*
                let direct_cap = match (approx_keys, max_slot.checked_add(1)) {
                    (Some(approx_keys), Some(cap))
                        if approx_keys > 0
                            && approx_keys
                                .max(1024)
                                .checked_mul(4)
                                .is_none_or(|limit| max_slot < limit) =>
                    {
                        cap
                    }
                    _ => 0,
                };
                let mut slots = SlotTable::with_direct_cap(direct_cap);
                $(let $entity = group(topology.$entity, $ekey, { const BIT: Families = 1 << $ebit; BIT }, &mut slots);)*
                $(let $container = group(topology.$container, $ckey, { const BIT: Families = 1 << $cbit; BIT }, &mut slots);)*
                Self { slots, $($entity),*, $($container),* }
            }
        }
        impl IndexedTopology {
            pub(super) fn ordered(topology: &AsmHistoricalTopology) -> bool {
                $(ordered_rows(&topology.$entity, $ekey))&&*
                    && $(ordered_rows(&topology.$container, $ckey))&&*
            }

            pub(super) fn ordered_part(topology: &AsmHistoricalTopology, containers: bool) -> bool {
                if containers {
                    $(ordered_rows(&topology.$container, $ckey))&&*
                } else {
                    $(ordered_rows(&topology.$entity, $ekey))&&*
                }
            }

            fn emit_slot_rows(
                &self,
                idx: usize,
                present: Families,
                containers: bool,
                out: &mut AsmHistoricalTopology,
            ) {
                if containers {
                    let masked = present & Self::CONTAINERS;
                    if masked == 0 {
                        return;
                    }
                    $(if masked & { const BIT: Families = 1 << $cbit; BIT } != 0 {
                        if let Some(rows) = self.$container.get(idx) {
                            out.$container.extend_from_slice(rows);
                        }
                    })*
                } else {
                    let masked = present & Self::ENTITIES;
                    if masked == 0 {
                        return;
                    }
                    $(if masked & { const BIT: Families = 1 << $ebit; BIT } != 0 {
                        if let Some(rows) = self.$entity.get(idx) {
                            out.$entity.extend_from_slice(rows);
                        }
                    })*
                }
            }

            pub(super) fn materialize(&self) -> AsmHistoricalTopology {
                let mut out = AsmHistoricalTopology::default();
                if !self.slots.interner.has_overflow() {
                    for (idx, &present) in self.slots.families.iter().enumerate() {
                        if present == 0 {
                            continue;
                        }
                        if present & Self::ENTITIES != 0 {
                            self.emit_slot_rows(idx, present, false, &mut out);
                        }
                        if present & Self::CONTAINERS != 0 {
                            self.emit_slot_rows(idx, present, true, &mut out);
                        }
                    }
                } else {
                    let mut keys: Vec<(i64, usize)> = self
                        .slots
                        .families
                        .iter()
                        .enumerate()
                        .filter(|&(_, &present)| present != 0)
                        .filter_map(|(idx, _)| Some((self.slots.interner.slot(SlotId::from_idx(idx)?), idx)))
                        .collect();
                    keys.sort_unstable_by_key(|&(slot, _)| slot);
                    for (_, idx) in keys {
                        let present = self.slots.families[idx];
                        if present & Self::ENTITIES != 0 {
                            self.emit_slot_rows(idx, present, false, &mut out);
                        }
                        if present & Self::CONTAINERS != 0 {
                            self.emit_slot_rows(idx, present, true, &mut out);
                        }
                    }
                }
                out
            }

            pub(super) fn project(&self, keys: &[i64], containers: bool) -> AsmHistoricalTopology {
                let mut out = AsmHistoricalTopology::default();
                let half = if containers { Self::CONTAINERS } else { Self::ENTITIES };
                for &key in keys {
                    let Some(idx) = self.slots.get(key) else {
                        continue;
                    };
                    let present = self.slots.families[idx] & half;
                    if present != 0 {
                        self.emit_slot_rows(idx, present, containers, &mut out);
                    }
                }
                out
            }

            pub(super) fn project_both(
                &self,
                keys: &[i64],
                containers: bool,
                prior: &mut AsmHistoricalTopology,
                older: &mut AsmHistoricalTopology,
            ) {
                let half = if containers { Self::CONTAINERS } else { Self::ENTITIES };
                for &key in keys {
                    let Some(idx) = self.slots.get(key) else {
                        continue;
                    };
                    let present = self.slots.families[idx] & half;
                    if present == 0 {
                        continue;
                    }
                    if containers {
                        $(if present & { const BIT: Families = 1 << $cbit; BIT } != 0 {
                            if let Some(rows) = self.$container.get(idx) {
                                prior.$container.extend_from_slice(rows);
                                older.$container.extend_from_slice(rows);
                            }
                        })*
                    } else {
                        $(if present & { const BIT: Families = 1 << $ebit; BIT } != 0 {
                            if let Some(rows) = self.$entity.get(idx) {
                                prior.$entity.extend_from_slice(rows);
                                older.$entity.extend_from_slice(rows);
                            }
                        })*
                    }
                }
            }

            pub(super) fn replace(
                &mut self,
                part: AsmHistoricalTopology,
                keys: &[i64],
                containers: bool,
            ) {
                let half = if containers { Self::CONTAINERS } else { Self::ENTITIES };
                let mut marked = Vec::new();
                // discarded-value: best-effort preallocation; pushes below preserve behavior
                let _ = marked.try_reserve_exact(keys.len());
                for &key in keys {
                    if let Some(idx) = self.slots.intern(key) {
                        marked.push(idx);
                    }
                }
                let gen = self.slots.next_gen();
                let mut unique = Vec::new();
                // discarded-value: best-effort preallocation; pushes below preserve behavior
                let _ = unique.try_reserve_exact(marked.len());
                for idx in marked {
                    if self.slots.marks[idx] != gen {
                        self.slots.marks[idx] = gen;
                        self.slots.written[idx] = 0;
                        unique.push(idx);
                    }
                }
                if containers {
                    $(write_family(&mut self.$container, &mut self.slots, gen, &part.$container, $ckey, { const BIT: Families = 1 << $cbit; BIT });)*
                } else {
                    $(write_family(&mut self.$entity, &mut self.slots, gen, &part.$entity, $ekey, { const BIT: Families = 1 << $ebit; BIT });)*
                }
                for idx in unique {
                    let old_present = self.slots.families[idx];
                    let written = self.slots.written[idx];
                    let stale = old_present & half & !written;
                    if stale != 0 {
                        if containers {
                            $(if stale & { const BIT: Families = 1 << $cbit; BIT } != 0 {
                                self.$container.remove(idx);
                            })*
                        } else {
                            $(if stale & { const BIT: Families = 1 << $ebit; BIT } != 0 {
                                self.$entity.remove(idx);
                            })*
                        }
                    }
                    let present = (old_present & !half) | written;
                    if present != old_present {
                        self.slots.families[idx] = present;
                    }
                }
            }

            /// Updates `self` from `part` over `keys` while emitting only the
            /// changed keys (plus any `changed` / `restamped` keys) into `prior`
            /// and `older` in sorted key order.
            pub(super) fn replace_diff(
                &mut self,
                part: AsmHistoricalTopology,
                keys: &[i64],
                restamped: &[i64],
                changed: &Slots,
                containers: bool,
                diff_out: (&mut AsmHistoricalTopology, &mut AsmHistoricalTopology),
            ) {
                let (prior, older) = diff_out;
                if keys.is_empty() && restamped.is_empty() {
                    return;
                }
                if !Self::ordered_part(&part, containers)
                    || !strictly_sorted_slice(keys)
                    || !strictly_sorted_slice(restamped)
                    || !strictly_sorted_slice(changed)
                {
                    let mut merged: Vec<i64> = Vec::new();
                    if let Some(cap) = keys.len().checked_add(restamped.len()) {
                        // discarded-value: best-effort preallocation; extend below preserves behavior
                        let _ = merged.try_reserve_exact(cap);
                    }
                    merged.extend_from_slice(keys);
                    merged.extend_from_slice(restamped);
                    merged.sort_unstable();
                    merged.dedup();
                    let p = self.project(&merged, containers);
                    self.replace(part, keys, containers);
                    let o = self.project(&merged, containers);
                    if containers {
                        $(
                            prior.$container.extend(p.$container);
                            older.$container.extend(o.$container);
                        )*
                    } else {
                        $(
                            prior.$entity.extend(p.$entity);
                            older.$entity.extend(o.$entity);
                        )*
                    }
                    return;
                }
                let mut changed_iter = changed.iter().copied().peekable();
                let mut ki = 0_usize;
                let mut ri = 0_usize;
                if containers {
                    replace_diff_half!(
                        self, part, keys, restamped, &mut changed_iter, &mut ki, &mut ri,
                        prior, older, Self::CONTAINERS, $(($container, $cbit, $ckey)),*
                    );
                } else {
                    replace_diff_half!(
                        self, part, keys, restamped, &mut changed_iter, &mut ki, &mut ri,
                        prior, older, Self::ENTITIES, $(($entity, $ebit, $ekey)),*
                    );
                }
            }
        }
    };
}

macro_rules! replace_diff_half {
    (
        $self:ident, $part:ident, $keys:ident, $restamped:ident,
        $changed_iter:expr, $ki:expr, $ri:expr,
        $prior:ident, $older:ident, $half:expr,
        $(($field:ident, $bit:expr, $key:expr)),* $(,)?
    ) => {{
        let mut part_mask: Families = 0;
        $(if !$part.$field.is_empty() {
            const BIT: Families = 1 << $bit;
            part_mask |= BIT;
        })*
        $(let mut $field = 0_usize;)*
        while let Some((key, in_keys, in_restamped)) =
            next_merged_key($keys, $restamped, $ki, $ri)
        {
            while $changed_iter.peek().is_some_and(|&c| c < key) {
                $changed_iter.next();
            }
            let is_changed = in_restamped || $changed_iter.peek() == Some(&key);
            if !in_keys {
                if let Some(idx) = $self.slots.get(key) {
                    let present = $self.slots.families[idx] & $half;
                    if present != 0 {
                        $(if present & { const BIT: Families = 1 << $bit; BIT } != 0 {
                            if let Some(rows) = $self.$field.get(idx) {
                                $prior.$field.extend_from_slice(rows);
                                $older.$field.extend_from_slice(rows);
                            }
                        })*
                    }
                }
                continue;
            }
            let existing_idx = $self.slots.get(key);
            if part_mask == 0 {
                let Some(idx) = existing_idx else {
                    continue;
                };
                let present = $self.slots.families[idx] & $half;
                if present == 0 {
                    continue;
                }
                $(if present & { const BIT: Families = 1 << $bit; BIT } != 0 {
                    if let Some(rows) = $self.$field.get(idx) {
                        $prior.$field.extend_from_slice(rows);
                    }
                    $self.$field.remove(idx);
                })*
                $self.slots.families[idx] &= !$half;
                continue;
            }
            let present = existing_idx.map_or(0, |idx| $self.slots.families[idx] & $half);
            let mut written: Families = 0;
            let mut diff_mask: Families = 0;
            $(
                let $field = if part_mask & { const BIT: Families = 1 << $bit; BIT } != 0 {
                    let len = $part.$field.len();
                    while $field < len && $key(&$part.$field[$field]) < key {
                        let Some(next) = $field.checked_add(1) else {
                            break;
                        };
                        $field = next;
                    }
                    let start = $field;
                    while $field < len && $key(&$part.$field[$field]) == key {
                        let Some(next) = $field.checked_add(1) else {
                            break;
                        };
                        $field = next;
                    }
                    let end = $field;
                    if start != end {
                        const BIT: Families = 1 << $bit;
                        written |= BIT;
                        if present & BIT == 0
                            || existing_idx
                                .and_then(|idx| $self.$field.get(idx))
                                .is_none_or(|existing| {
                                    !eq_shared_range(existing, &$part.$field, start, end)
                                })
                        {
                            diff_mask |= BIT;
                        }
                    }
                    (start, end)
                } else {
                    (0, 0)
                };
            )*
            let stale = present & !written;
            diff_mask |= stale;
            if (present | written) == 0 || (diff_mask == 0 && !is_changed) {
                continue;
            }
            let Some(idx) = (match existing_idx {
                Some(idx) => Some(idx),
                None => $self.slots.intern(key),
            }) else {
                continue;
            };
            if present != 0 {
                $(if present & { const BIT: Families = 1 << $bit; BIT } != 0 {
                    if let Some(rows) = $self.$field.get(idx) {
                        $prior.$field.extend_from_slice(rows);
                    }
                })*
            }
            if stale != 0 {
                $(if stale & { const BIT: Families = 1 << $bit; BIT } != 0 {
                    $self.$field.remove(idx);
                })*
            }
            if written != 0 {
                $(if written & { const BIT: Families = 1 << $bit; BIT } != 0 {
                    extend_shared_range(
                        &mut $older.$field,
                        &$part.$field,
                        $field.0,
                        $field.1,
                    );
                    if diff_mask & { const BIT: Families = 1 << $bit; BIT } != 0 {
                        $self.$field.set_shared_range(
                            idx,
                            &$part.$field,
                            $field.0,
                            $field.1,
                        );
                    }
                })*
            }
            if diff_mask != 0 {
                $self.slots.families[idx] =
                    ($self.slots.families[idx] & !$half) | written;
            }
        }
    }};
}

fn next_merged_key(
    keys: &[i64],
    restamped: &[i64],
    ki: &mut usize,
    ri: &mut usize,
) -> Option<(i64, bool, bool)> {
    let step = |idx: &mut usize| -> Option<()> {
        *idx = idx.checked_add(1)?;
        Some(())
    };
    match (keys.get(*ki), restamped.get(*ri)) {
        (Some(&k), Some(&r)) => match k.cmp(&r) {
            std::cmp::Ordering::Less => {
                step(ki)?;
                Some((k, true, false))
            }
            std::cmp::Ordering::Greater => {
                step(ri)?;
                Some((r, false, true))
            }
            std::cmp::Ordering::Equal => {
                step(ki)?;
                step(ri)?;
                Some((k, true, true))
            }
        },
        (Some(&k), None) => {
            step(ki)?;
            Some((k, true, false))
        }
        (None, Some(&r)) => {
            step(ri)?;
            Some((r, false, true))
        }
        (None, None) => None,
    }
}

indexed_topology! {
    entities {
        faces = 0: i64 => |row: &i64| *row,
        loops = 1: i64 => |row: &i64| *row,
        coedges = 2: i64 => |row: &i64| *row,
        edges = 3: i64 => |row: &i64| *row,
        vertices = 4: i64 => |row: &i64| *row,
        points = 5: i64 => |row: &i64| *row,
        surfaces = 6: i64 => |row: &i64| *row,
        surface_radii = 7: AsmHistoricalSurfaceRadius => |row: &AsmHistoricalSurfaceRadius| row.surface,
        surface_cylinders = 8: AsmHistoricalCylinder => |row: &AsmHistoricalCylinder| row.surface,
        surface_planes = 9: AsmHistoricalPlane => |row: &AsmHistoricalPlane| row.surface,
        surface_axes = 10: AsmHistoricalSurfaceAxis => |row: &AsmHistoricalSurfaceAxis| row.surface,
        curves = 11: i64 => |row: &i64| *row,
        curve_axes = 12: AsmHistoricalCurveAxis => |row: &AsmHistoricalCurveAxis| row.curve,
        pcurves = 13: i64 => |row: &i64| *row,
        persistent_subentity_tags = 14: AsmHistoricalPersistentSubentityTag => |row: &AsmHistoricalPersistentSubentityTag| row.entity_ref,
        pick_tags = 39: AsmHistoricalPickTags => |row: &AsmHistoricalPickTags| row.entity_ref,
        face_loops = 15: AsmHistoricalRelation => |row: &AsmHistoricalRelation| row.owner_ref,
        loop_coedges = 16: AsmHistoricalRelation => |row: &AsmHistoricalRelation| row.owner_ref,
        coedge_topology = 17: AsmHistoricalCoedge => |row: &AsmHistoricalCoedge| row.coedge,
        edge_vertices = 18: AsmHistoricalEdge => |row: &AsmHistoricalEdge| row.edge,
        face_surfaces = 19: AsmHistoricalCarrierBinding => |row: &AsmHistoricalCarrierBinding| row.entity,
        face_senses = 37: AsmHistoricalFaceSense => |row: &AsmHistoricalFaceSense| row.face,
        edge_curves = 20: AsmHistoricalOptionalCarrierBinding => |row: &AsmHistoricalOptionalCarrierBinding| row.entity,
        coedge_pcurves = 21: AsmHistoricalOptionalCarrierBinding => |row: &AsmHistoricalOptionalCarrierBinding| row.entity,
        vertex_points = 22: AsmHistoricalCarrierBinding => |row: &AsmHistoricalCarrierBinding| row.entity,
        point_positions = 23: AsmHistoricalPoint => |row: &AsmHistoricalPoint| row.point,
        edge_samples = 24: AsmHistoricalEdgeSample => |row: &AsmHistoricalEdgeSample| row.edge,
        face_envelopes = 34: AsmHistoricalEnvelope => |row: &AsmHistoricalEnvelope| row.entity,
        edge_envelopes = 35: AsmHistoricalEnvelope => |row: &AsmHistoricalEnvelope| row.entity,
        face_samples = 36: AsmHistoricalFaceSample => |row: &AsmHistoricalFaceSample| row.face,
        surface_cones = 38: AsmHistoricalCone => |row: &AsmHistoricalCone| row.surface,
    }
    containers {
        bodies = 25: i64 => |row: &i64| *row,
        regions = 26: i64 => |row: &i64| *row,
        shells = 27: i64 => |row: &i64| *row,
        body_regions = 28: AsmHistoricalRelation => |row: &AsmHistoricalRelation| row.owner_ref,
        region_shells = 29: AsmHistoricalRelation => |row: &AsmHistoricalRelation| row.owner_ref,
        shell_faces = 30: AsmHistoricalRelation => |row: &AsmHistoricalRelation| row.owner_ref,
        shell_wire_edges = 31: AsmHistoricalRelation => |row: &AsmHistoricalRelation| row.owner_ref,
        shell_free_vertices = 32: AsmHistoricalRelation => |row: &AsmHistoricalRelation| row.owner_ref,
        body_design_links = 33: AsmHistoricalBodyDesignLink => |row: &AsmHistoricalBodyDesignLink| row.body,
    }
}

#[cfg(test)]
mod tests {
    use super::super::Slots;
    use super::*;
    use cadmpeg_f3d_native::history_records::{AsmHistoricalTransition, AsmStateSnapshot};
    use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;
    use std::collections::BTreeMap;

    #[test]
    fn keyed_chain_matches_full_diffs_with_repeats_and_tag_groups() {
        let tag = |ordinal| AsmHistoricalPersistentSubentityTag {
            entity_kind: AsmHistoricalEntityKind::Face,
            entity_ref: 1,
            selector: 7,
            token: "face".into(),
            token_integer: 0,
            discriminator: 0,
            design_references: vec![8].into(),
            ordinal,
        };
        let picks = |record| AsmHistoricalPickTags {
            entity_ref: 1,
            entity_kind: AsmHistoricalEntityKind::Face,
            picks: vec![record],
        };
        let mut newer = AsmHistoricalTopology {
            faces: vec![1].into(),
            surfaces: vec![10, 10, 20].into(),
            curves: vec![40, 40].into(),
            persistent_subentity_tags: vec![tag(0), tag(1)].into(),
            ..Default::default()
        };
        let mut indexed = IndexedTopology::from(newer.clone());
        let mut newer_versions = BTreeMap::from([(1, 1), (10, 10), (20, 20), (40, 40)]);
        let keys = [1, 10, 40];
        let key_set = Slots::from(keys);
        for state_id in [2, 1] {
            let mut older = newer.clone();
            older.surfaces.retain(|slot| *slot != 10);
            older.surfaces.insert(0, 10);
            older.curves.clear();
            older.persistent_subentity_tags = vec![tag(2)].into();
            older.pick_tags = vec![picks(if state_id == 2 { 5 } else { 6 })].into();
            let mut older_versions = newer_versions.clone();
            for slot in &keys {
                older_versions.insert(*slot, *slot + state_id * 100);
            }
            let newer_part = indexed.project(&keys, false);
            indexed.replace(older.clone(), &keys, false);
            let older_part = indexed.project(&keys, false);
            assert_eq!(indexed.materialize(), older);
            let old = AsmStateSnapshot {
                state_id,
                topology: &older,
                versions: &older_versions,
            };
            let new = AsmStateSnapshot {
                state_id: state_id + 1,
                topology: &newer,
                versions: &newer_versions,
            };
            let older_fast: cadmpeg_f3d_native::history_records::fast_map::FastMap<i64, i64> =
                older_versions.iter().map(|(&k, &v)| (k, v)).collect();
            let newer_fast: cadmpeg_f3d_native::history_records::fast_map::FastMap<i64, i64> =
                newer_versions.iter().map(|(&k, &v)| (k, v)).collect();
            assert_eq!(
                super::super::transition_for_changes(
                    old.state_id,
                    &older_part,
                    &older_fast,
                    new.state_id,
                    &newer_part,
                    &newer_fast,
                    &key_set,
                ),
                AsmHistoricalTransition::between(Some(old), new),
            );
            newer = older;
            newer_versions = older_versions;
        }
    }

    #[test]
    fn replace_diff_matches_project_replace_across_steps_and_restamps() {
        let initial = AsmHistoricalTopology {
            faces: vec![-5, 10, 1_000_000].into(),
            surfaces: vec![-5, 20, 20, 30].into(),
            bodies: vec![1, 50].into(),
            shell_faces: vec![AsmHistoricalRelation {
                owner_ref: 3,
                member_refs: vec![10, 1_000_000],
            }]
            .into(),
            ..Default::default()
        };
        let mut ref_idx = IndexedTopology::from(initial.clone());
        let mut diff_idx = IndexedTopology::from(initial);

        let steps = vec![
            (
                AsmHistoricalTopology {
                    faces: vec![10, 1_000_000].into(),
                    surfaces: vec![20, 30].into(),
                    ..Default::default()
                },
                vec![-5, 10, 20, 30, 1_000_000],
                AsmHistoricalTopology {
                    bodies: vec![1, 50].into(),
                    shell_faces: vec![AsmHistoricalRelation {
                        owner_ref: 3,
                        member_refs: vec![10],
                    }]
                    .into(),
                    ..Default::default()
                },
                vec![1, 3, 50],
                vec![50],
                Slots::from([-5, 50]),
            ),
            (
                AsmHistoricalTopology {
                    faces: vec![10, 40].into(),
                    surfaces: vec![30, 30].into(),
                    ..Default::default()
                },
                vec![10, 30, 40, 1_000_000],
                AsmHistoricalTopology {
                    bodies: vec![1, 50].into(),
                    shell_faces: vec![AsmHistoricalRelation {
                        owner_ref: 3,
                        member_refs: vec![10],
                    }]
                    .into(),
                    ..Default::default()
                },
                vec![1, 3, 50],
                vec![10],
                Slots::from([10, 40, 1_000_000]),
            ),
        ];

        let mut versions_prev: BTreeMap<i64, i64> = BTreeMap::from([
            (-5, 1),
            (1, 2),
            (3, 3),
            (10, 4),
            (20, 5),
            (30, 6),
            (40, 7),
            (50, 8),
            (1_000_000, 9),
        ]);
        for (step_idx, (part, keys, cpart, ckeys, restamped, changed)) in
            steps.into_iter().enumerate()
        {
            let mut versions_next = versions_prev.clone();
            for &s in &changed {
                let next_rev = versions_next.get(&s).copied().unwrap_or(100)
                    + 100
                    + i64::try_from(step_idx).unwrap();
                versions_next.insert(s, next_rev);
            }

            let shown_e: Vec<i64> =
                super::super::sorted_slots(keys.iter().chain(&restamped).copied());
            let shown_c: Vec<i64> =
                super::super::sorted_slots(ckeys.iter().chain(&restamped).copied());

            let mut ref_prior = ref_idx.project(&shown_e, false);
            let ref_prior_c = ref_idx.project(&shown_c, true);
            ref_prior.bodies = ref_prior_c.bodies;
            ref_prior.shell_faces = ref_prior_c.shell_faces;
            ref_idx.replace(part.clone(), &keys, false);
            ref_idx.replace(cpart.clone(), &ckeys, true);
            let mut ref_older = ref_idx.project(&shown_e, false);
            let ref_older_c = ref_idx.project(&shown_c, true);
            ref_older.bodies = ref_older_c.bodies;
            ref_older.shell_faces = ref_older_c.shell_faces;

            let mut diff_prior = AsmHistoricalTopology::default();
            let mut diff_older = AsmHistoricalTopology::default();
            diff_idx.replace_diff(
                part,
                &keys,
                &restamped,
                &changed,
                false,
                (&mut diff_prior, &mut diff_older),
            );
            diff_idx.replace_diff(
                cpart,
                &ckeys,
                &restamped,
                &changed,
                true,
                (&mut diff_prior, &mut diff_older),
            );

            assert_eq!(diff_idx.materialize(), ref_idx.materialize());

            let ref_transition = AsmHistoricalTransition::between(
                Some(AsmStateSnapshot {
                    state_id: 1,
                    topology: &ref_older,
                    versions: &versions_next,
                }),
                AsmStateSnapshot {
                    state_id: 2,
                    topology: &ref_prior,
                    versions: &versions_prev,
                },
            )
            .unwrap();
            let diff_transition = AsmHistoricalTransition::between(
                Some(AsmStateSnapshot {
                    state_id: 1,
                    topology: &diff_older,
                    versions: &versions_next,
                }),
                AsmStateSnapshot {
                    state_id: 2,
                    topology: &diff_prior,
                    versions: &versions_prev,
                },
            )
            .unwrap();
            assert_eq!(diff_transition, ref_transition);
            versions_prev = versions_next;
        }
    }

    #[test]
    fn replace_diff_handles_unsorted_part_fallback() {
        let mut indexed = IndexedTopology::from(AsmHistoricalTopology {
            surfaces: vec![10, 20, 30].into(),
            ..Default::default()
        });
        let mut prior = AsmHistoricalTopology::default();
        let mut older = AsmHistoricalTopology::default();
        indexed.replace_diff(
            AsmHistoricalTopology {
                surfaces: vec![20, 10, 20].into(),
                ..Default::default()
            },
            &[10, 20],
            &[],
            &Slots::from([10, 20]),
            false,
            (&mut prior, &mut older),
        );
        assert_eq!(prior.surfaces, vec![10, 20]);
        assert_eq!(older.surfaces, vec![10, 20, 20]);
        assert_eq!(indexed.materialize().surfaces, vec![10, 20, 20, 30]);
    }

    #[test]
    fn replace_diff_multipage_shared_vec_matches_project_replace() {
        let mut init_surfaces = Vec::new();
        for i in 0..300_i64 {
            init_surfaces.push(i * 2);
            init_surfaces.push(i * 2);
        }
        let mut init_bodies = Vec::new();
        for i in 0..200_i64 {
            init_bodies.push(i);
        }
        let initial = AsmHistoricalTopology {
            surfaces: init_surfaces.into(),
            bodies: init_bodies.into(),
            ..Default::default()
        };
        let mut ref_idx = IndexedTopology::from(initial.clone());
        let mut diff_idx = IndexedTopology::from(initial);

        let mut part_surfaces = Vec::new();
        for i in 0..300_i64 {
            if i % 3 == 0 {
                // unchanged
                part_surfaces.push(i * 2);
                part_surfaces.push(i * 2);
            } else if i % 3 == 1 {
                // changed count
                part_surfaces.push(i * 2);
            }
            // i % 3 == 2 deleted
        }
        let keys: Vec<i64> = (0..300_i64).map(|i| i * 2).collect();
        let restamped: Vec<i64> = (0..300_i64).filter(|i| i % 5 == 0).map(|i| i * 2).collect();
        let changed: Slots = (0..300_i64)
            .filter(|i| i % 3 != 0 || i % 5 == 0)
            .map(|i| i * 2)
            .collect();
        let part = AsmHistoricalTopology {
            surfaces: part_surfaces.into(),
            ..Default::default()
        };

        // Reference via project + replace.
        let mut shown = keys.clone();
        shown.extend_from_slice(&restamped);
        shown.sort_unstable();
        shown.dedup();
        let ref_prior = ref_idx.project(&shown, false);
        ref_idx.replace(part.clone(), &keys, false);
        let ref_older = ref_idx.project(&shown, false);

        // Diff path using eq_shared_range / extend_shared_range / collect_shared_range.
        let mut diff_prior = AsmHistoricalTopology::default();
        let mut diff_older = AsmHistoricalTopology::default();
        diff_idx.replace_diff(
            part,
            &keys,
            &restamped,
            &changed,
            false,
            (&mut diff_prior, &mut diff_older),
        );

        assert_eq!(diff_idx.materialize(), ref_idx.materialize());
        let versions_prev: BTreeMap<i64, i64> = (0..300_i64).map(|i| (i * 2, 1)).collect();
        let mut versions_next = versions_prev.clone();
        for &s in &changed {
            versions_next.insert(s, 2);
        }
        let ref_transition = AsmHistoricalTransition::between(
            Some(AsmStateSnapshot {
                state_id: 1,
                topology: &ref_older,
                versions: &versions_next,
            }),
            AsmStateSnapshot {
                state_id: 2,
                topology: &ref_prior,
                versions: &versions_prev,
            },
        )
        .unwrap();
        let diff_transition = AsmHistoricalTransition::between(
            Some(AsmStateSnapshot {
                state_id: 1,
                topology: &diff_older,
                versions: &versions_next,
            }),
            AsmStateSnapshot {
                state_id: 2,
                topology: &diff_prior,
                versions: &versions_prev,
            },
        )
        .unwrap();
        assert_eq!(diff_transition, ref_transition);

        // Verify helpers directly across both single-page and multi-page SharedVecs.
        let single: cadmpeg_f3d_native::history_records::SharedVec<i64> =
            (0..32_i64).collect::<Vec<_>>().into();
        assert_eq!(single.pages().len(), 1);
        let single_flat = single.iter().copied().collect::<Vec<_>>();
        let mut fmap = super::FamilyMap::<i64>::default();
        for (start, end) in [(0, 0), (0, 1), (3, 15), (0, 32)] {
            assert!(super::eq_shared_range(
                &single_flat[start..end],
                &single,
                start,
                end
            ));
            fmap.set_shared_range(0, &single, start, end);
            assert_eq!(fmap.get(0).unwrap_or_default(), &single_flat[start..end]);
            let mut dst = cadmpeg_f3d_native::history_records::SharedVec::default();
            super::extend_shared_range(&mut dst, &single, start, end);
            assert_eq!(
                dst.iter().copied().collect::<Vec<_>>(),
                single_flat[start..end]
            );
        }
        assert!(!super::eq_shared_range(&single_flat[2..6], &single, 3, 7));

        let sv: cadmpeg_f3d_native::history_records::SharedVec<i64> =
            (0..1000_i64).collect::<Vec<_>>().into();
        assert!(sv.pages().len() > 1);
        let flat = sv.iter().copied().collect::<Vec<_>>();
        for (start, end) in [
            (0, 0),
            (0, 63),
            (0, 260),
            (240, 270),
            (200, 760),
            (999, 1000),
        ] {
            assert!(super::eq_shared_range(&flat[start..end], &sv, start, end));
            fmap.set_shared_range(1, &sv, start, end);
            assert_eq!(fmap.get(1).unwrap_or_default(), &flat[start..end]);
            let mut dst = cadmpeg_f3d_native::history_records::SharedVec::default();
            super::extend_shared_range(&mut dst, &sv, start, end);
            assert_eq!(dst.iter().copied().collect::<Vec<_>>(), flat[start..end]);
        }
        assert!(!super::eq_shared_range(&flat[10..20], &sv, 11, 21));
    }

    #[test]
    fn replace_diff_single_and_multi_page_matches_project_replace() {
        use cadmpeg_f3d_native::history_records::{
            AsmHistoricalEdge, AsmHistoricalRelation, AsmHistoricalTopology, SharedVec,
        };

        for (count, label) in [(24_i64, "single-page"), (1100_i64, "multi-page")] {
            let mut base = AsmHistoricalTopology::default();
            let mut part = AsmHistoricalTopology::default();
            let mut keys = Vec::new();
            let mut restamped = Vec::new();
            let mut changed = super::Slots::default();

            for i in 0..count {
                let slot = i * 2;
                base.edges.push(slot);
                base.edge_vertices.push(AsmHistoricalEdge {
                    edge: slot,
                    start_vertex: slot + 1000,
                    end_vertex: slot + 2000,
                });
                base.body_regions.push(AsmHistoricalRelation {
                    owner_ref: slot,
                    member_refs: vec![slot + 1],
                });
                base.bodies.push(slot);

                if i % 5 == 0 {
                    // Restamped only (not in keys).
                    restamped.push(slot);
                } else {
                    keys.push(slot);
                    if i % 4 == 1 {
                        // Deleted in part (stale family removal).
                        continue;
                    }
                    part.edges.push(slot);
                    part.bodies.push(slot);
                    if i % 3 == 0 {
                        // Mutated edge_vertices & body_regions.
                        part.edge_vertices.push(AsmHistoricalEdge {
                            edge: slot,
                            start_vertex: slot + 5000,
                            end_vertex: slot + 6000,
                        });
                        part.body_regions.push(AsmHistoricalRelation {
                            owner_ref: slot,
                            member_refs: vec![slot + 1, slot + 2],
                        });
                        changed.push(slot);
                    } else {
                        // Unchanged rows (tests eq_shared_range + skip).
                        part.edge_vertices.push(AsmHistoricalEdge {
                            edge: slot,
                            start_vertex: slot + 1000,
                            end_vertex: slot + 2000,
                        });
                        part.body_regions.push(AsmHistoricalRelation {
                            owner_ref: slot,
                            member_refs: vec![slot + 1],
                        });
                    }
                }
            }
            // Add a brand-new key absent from base.
            let fresh = count * 2 + 10;
            keys.push(fresh);
            part.edges.push(fresh);
            part.edge_vertices.push(AsmHistoricalEdge {
                edge: fresh,
                start_vertex: 77,
                end_vertex: 88,
            });
            part.bodies.push(fresh);
            part.body_regions.push(AsmHistoricalRelation {
                owner_ref: fresh,
                member_refs: vec![99],
            });
            // Ensure multi-page case genuinely spans >1 page in SharedVec.
            let pages_edges = part.edges.pages().len();
            if count > 100 {
                assert!(
                    pages_edges > 1,
                    "{label}: expected multi-page SharedVec, got {pages_edges}"
                );
            } else {
                assert_eq!(pages_edges, 1, "{label}: expected single-page SharedVec");
            }

            // Exercise both entities (containers = false) and containers (containers = true).
            for containers in [false, true] {
                let mut ref_idx = super::IndexedTopology::from(base.clone());
                let mut diff_idx = super::IndexedTopology::from(base.clone());

                let mut merged = keys.clone();
                merged.extend_from_slice(&restamped);
                merged.sort_unstable();
                merged.dedup();
                let ref_prior = ref_idx.project(&merged, containers);
                ref_idx.replace(part.clone(), &keys, containers);
                let ref_older = ref_idx.project(&merged, containers);

                let mut diff_prior = AsmHistoricalTopology::default();
                let mut diff_older = AsmHistoricalTopology::default();
                diff_idx.replace_diff(
                    part.clone(),
                    &keys,
                    &restamped,
                    &changed,
                    containers,
                    (&mut diff_prior, &mut diff_older),
                );

                assert_eq!(
                    diff_idx.materialize(),
                    ref_idx.materialize(),
                    "{label} containers={containers}"
                );
                // Every mutated/restamped key emitted in diff_prior/diff_older must agree
                // with ref_prior/ref_older on materialized transitions.
                let mut diff_state = super::IndexedTopology::from(base.clone());
                let mut all_emitted: Vec<i64> = if containers {
                    diff_prior
                        .bodies
                        .iter()
                        .chain(diff_older.bodies.iter())
                        .copied()
                        .collect()
                } else {
                    diff_prior
                        .edges
                        .iter()
                        .chain(diff_older.edges.iter())
                        .copied()
                        .collect()
                };
                all_emitted.sort_unstable();
                all_emitted.dedup();
                diff_state.replace(diff_older.clone(), &all_emitted, containers);
                assert_eq!(
                    diff_state.materialize(),
                    ref_idx.materialize(),
                    "{label} containers={containers} diff_older replay"
                );
                let _ = (ref_prior, ref_older, SharedVec::<i64>::default());
            }
        }
    }
}
