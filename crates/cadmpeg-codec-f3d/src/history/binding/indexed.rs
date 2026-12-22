// SPDX-License-Identifier: Apache-2.0
use super::Slots;
use crate::history_records::fast_map::FastMap;
use crate::history_records::{
    AsmHistoricalBodyDesignLink, AsmHistoricalCarrierBinding, AsmHistoricalCoedge,
    AsmHistoricalCone, AsmHistoricalCurveAxis, AsmHistoricalCylinder, AsmHistoricalEdge,
    AsmHistoricalEdgeSample, AsmHistoricalEnvelope, AsmHistoricalFaceSample,
    AsmHistoricalFaceSense, AsmHistoricalOptionalCarrierBinding,
    AsmHistoricalPersistentSubentityTag, AsmHistoricalPlane, AsmHistoricalPoint,
    AsmHistoricalRelation, AsmHistoricalSurfaceAxis, AsmHistoricalSurfaceRadius,
    AsmHistoricalTopology,
};
use std::collections::hash_map::Entry;

/// One bit per topology family.
type Families = u64;

/// Dense slot-to-index map with direct array indexing for `0..direct_cap` and
/// a hash overflow table for sparse or negative synthetic keys.
#[derive(Default)]
struct SlotTable {
    direct_cap: usize,
    overflow: FastMap<i64, u32>,
    overflow_slots: Vec<i64>,
    families: Vec<Families>,
    marks: Vec<u32>,
    written: Vec<Families>,
    gen: u32,
}

impl SlotTable {
    fn with_direct_cap(direct_cap: usize) -> Self {
        Self {
            direct_cap,
            overflow: FastMap::default(),
            overflow_slots: Vec::new(),
            families: std::iter::repeat_n(0, direct_cap).collect(),
            marks: std::iter::repeat_n(0, direct_cap).collect(),
            written: std::iter::repeat_n(0, direct_cap).collect(),
            gen: 0,
        }
    }

    #[inline]
    fn has_overflow(&self) -> bool {
        !self.overflow_slots.is_empty()
    }

    #[inline]
    fn get(&self, slot: i64) -> Option<usize> {
        if slot >= 0 {
            if let Ok(idx) = usize::try_from(slot) {
                if idx < self.direct_cap {
                    return Some(idx);
                }
            }
        }
        self.overflow
            .get(&slot)
            .and_then(|&id| usize::try_from(id).ok())
    }

    #[inline]
    fn intern(&mut self, slot: i64) -> Option<usize> {
        if slot >= 0 {
            if let Ok(idx) = usize::try_from(slot) {
                if idx < self.direct_cap {
                    return Some(idx);
                }
            }
        }
        match self.overflow.entry(slot) {
            Entry::Occupied(entry) => usize::try_from(*entry.get()).ok(),
            Entry::Vacant(entry) => {
                let raw = self.direct_cap.checked_add(self.overflow_slots.len())?;
                let id = u32::try_from(raw).ok()?;
                self.overflow_slots.push(slot);
                self.families.push(0);
                self.marks.push(0);
                self.written.push(0);
                entry.insert(id);
                Some(raw)
            }
        }
    }

    #[inline]
    fn slot_at(&self, idx: usize) -> i64 {
        if idx < self.direct_cap {
            i64::try_from(idx).unwrap_or_default()
        } else {
            self.overflow_slots[idx - self.direct_cap]
        }
    }

    #[inline]
    fn next_gen(&mut self) -> u32 {
        if let Some(next) = self.gen.checked_add(1) {
            self.gen = next;
        } else {
            self.marks.fill(0);
            self.gen = 1;
        }
        self.gen
    }
}

/// Inline storage for the common single-row key, spilling to a heap vector
/// only when multiple rows share the same key.
#[derive(Default)]
enum Rows<T> {
    #[default]
    Empty,
    One(T),
    Many(Vec<T>),
}

impl<T> Rows<T> {
    #[inline]
    fn push(&mut self, value: T) {
        match self {
            Self::Empty => *self = Self::One(value),
            Self::Many(items) => items.push(value),
            Self::One(_) => {
                let Self::One(first) = std::mem::replace(self, Self::Empty) else {
                    return;
                };
                *self = Self::Many(vec![first, value]);
            }
        }
    }

    #[inline]
    fn as_slice(&self) -> &[T] {
        match self {
            Self::Empty => &[],
            Self::One(item) => std::slice::from_ref(item),
            Self::Many(items) => items.as_slice(),
        }
    }
}

impl<T: Clone> Rows<T> {
    #[inline]
    fn assign_slice(&mut self, rows: &[T]) {
        match rows {
            [] => *self = Self::Empty,
            [single] => *self = Self::One(single.clone()),
            _ => match self {
                Self::Many(vec) => {
                    vec.clear();
                    vec.extend_from_slice(rows);
                }
                _ => *self = Self::Many(rows.to_vec()),
            },
        }
    }

    #[inline]
    fn extend_from_slice(&mut self, rows: &[T]) {
        match self {
            Self::Empty => self.assign_slice(rows),
            Self::Many(items) => items.extend_from_slice(rows),
            Self::One(_) => {
                let Self::One(first) = std::mem::replace(self, Self::Empty) else {
                    return;
                };
                let mut items = Vec::with_capacity(1 + rows.len());
                items.push(first);
                items.extend_from_slice(rows);
                *self = Self::Many(items);
            }
        }
    }
}

/// Dense-indexed per-family row store backed by a compact pool with free slots.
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
        if idx >= self.index.len() {
            self.index.resize(idx + 1, u32::MAX);
        }
        let p = self.index[idx];
        if p == u32::MAX {
            let slot_p = if let Some(recycled) = self.free.pop() {
                if let Some(pi) = pool_index(recycled) {
                    self.pool[pi] = Rows::One(value);
                }
                recycled
            } else {
                let Ok(next) = u32::try_from(self.pool.len()) else {
                    return;
                };
                self.pool.push(Rows::One(value));
                next
            };
            self.index[idx] = slot_p;
        } else if let Some(pi) = pool_index(p) {
            self.pool[pi].push(value);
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
        if idx >= self.index.len() {
            self.index.resize(idx + 1, u32::MAX);
        }
        let p = self.index[idx];
        if p == u32::MAX {
            let mut slot = Rows::Empty;
            slot.assign_slice(rows);
            let slot_p = if let Some(recycled) = self.free.pop() {
                if let Some(pi) = pool_index(recycled) {
                    self.pool[pi] = slot;
                }
                recycled
            } else {
                let Ok(next) = u32::try_from(self.pool.len()) else {
                    return;
                };
                self.pool.push(slot);
                next
            };
            self.index[idx] = slot_p;
        } else if let Some(pi) = pool_index(p) {
            self.pool[pi].assign_slice(rows);
        }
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
        if !slots.has_overflow() {
            map.index.resize(slots.families.len(), u32::MAX);
        }
        map.pool.reserve(hint);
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

fn ordered_rows<T>(rows: &[T], key: impl Fn(&T) -> i64) -> bool {
    rows.windows(2).all(|pair| key(&pair[0]) <= key(&pair[1]))
}

fn strictly_sorted_slice(keys: &[i64]) -> bool {
    keys.windows(2).all(|pair| pair[0] < pair[1])
}

/// Overwrite the rows of each edited key in place. A key's first run replaces
/// its old rows and later runs append, so an unsorted part keeps every row.
fn write_family<T: Clone>(
    current: &mut FamilyMap<T>,
    slots: &mut SlotTable,
    gen: u32,
    rows: &[T],
    key: impl Fn(&T) -> i64,
    family: Families,
) {
    for run in rows.chunk_by(|left, right| key(left) == key(right)) {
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

macro_rules! indexed_topology {
    (entities { $($entity:ident = $ebit:literal: $ety:ty => $ekey:expr),* $(,)? }
     containers { $($container:ident = $cbit:literal: $cty:ty => $ckey:expr),* $(,)? }) => {
        /// Rows of each family grouped by dense slot index. `slots.families` holds
        /// the families with rows at each slot, so a keyed edit visits only those.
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
                let approx_keys = topology.faces.len()
                    + topology.loops.len()
                    + topology.coedges.len()
                    + topology.edges.len()
                    + topology.vertices.len()
                    + topology.points.len()
                    + topology.surfaces.len()
                    + topology.curves.len()
                    + topology.pcurves.len()
                    + topology.bodies.len()
                    + topology.regions.len()
                    + topology.shells.len();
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
                let direct_cap = if approx_keys > 0
                    && approx_keys
                        .max(1024)
                        .checked_mul(4)
                        .is_none_or(|limit| max_slot < limit)
                {
                    max_slot + 1
                } else {
                    0
                };
                let mut slots = SlotTable::with_direct_cap(direct_cap);
                $(let $entity = group(topology.$entity, $ekey, 1 << $ebit, &mut slots);)*
                $(let $container = group(topology.$container, $ckey, 1 << $cbit, &mut slots);)*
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
                    $(if masked & (1 << $cbit) != 0 {
                        if let Some(rows) = self.$container.get(idx) {
                            out.$container.extend_from_slice(rows);
                        }
                    })*
                } else {
                    let masked = present & Self::ENTITIES;
                    if masked == 0 {
                        return;
                    }
                    $(if masked & (1 << $ebit) != 0 {
                        if let Some(rows) = self.$entity.get(idx) {
                            out.$entity.extend_from_slice(rows);
                        }
                    })*
                }
            }

            pub(super) fn materialize(&self) -> AsmHistoricalTopology {
                let mut out = AsmHistoricalTopology::default();
                if !self.slots.has_overflow() {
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
                        .map(|(idx, _)| (self.slots.slot_at(idx), idx))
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
                        $(if present & (1 << $cbit) != 0 {
                            if let Some(rows) = self.$container.get(idx) {
                                prior.$container.extend_from_slice(rows);
                                older.$container.extend_from_slice(rows);
                            }
                        })*
                    } else {
                        $(if present & (1 << $ebit) != 0 {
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
                let mut marked = Vec::with_capacity(keys.len());
                for &key in keys {
                    if let Some(idx) = self.slots.intern(key) {
                        marked.push(idx);
                    }
                }
                let gen = self.slots.next_gen();
                let mut unique = Vec::with_capacity(marked.len());
                for idx in marked {
                    if self.slots.marks[idx] != gen {
                        self.slots.marks[idx] = gen;
                        self.slots.written[idx] = 0;
                        unique.push(idx);
                    }
                }
                if containers {
                    $(write_family(&mut self.$container, &mut self.slots, gen, &part.$container, $ckey, 1 << $cbit);)*
                } else {
                    $(write_family(&mut self.$entity, &mut self.slots, gen, &part.$entity, $ekey, 1 << $ebit);)*
                }
                for idx in unique {
                    let old_present = self.slots.families[idx];
                    let written = self.slots.written[idx];
                    let stale = old_present & half & !written;
                    if stale != 0 {
                        if containers {
                            $(if stale & (1 << $cbit) != 0 {
                                self.$container.remove(idx);
                            })*
                        } else {
                            $(if stale & (1 << $ebit) != 0 {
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
                {
                    let mut merged: Vec<i64> = Vec::with_capacity(keys.len() + restamped.len());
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
                    $(let mut $container = 0_usize;)*
                    while ki < keys.len() || ri < restamped.len() {
                        let (key, in_keys, in_restamped) = match (keys.get(ki), restamped.get(ri)) {
                            (Some(&k), Some(&r)) => match k.cmp(&r) {
                                std::cmp::Ordering::Less => {
                                    ki += 1;
                                    (k, true, false)
                                }
                                std::cmp::Ordering::Greater => {
                                    ri += 1;
                                    (r, false, true)
                                }
                                std::cmp::Ordering::Equal => {
                                    ki += 1;
                                    ri += 1;
                                    (k, true, true)
                                }
                            },
                            (Some(&k), None) => {
                                ki += 1;
                                (k, true, false)
                            }
                            (None, Some(&r)) => {
                                ri += 1;
                                (r, false, true)
                            }
                            (None, None) => break,
                        };
                        while changed_iter.peek().is_some_and(|&c| c < key) {
                            changed_iter.next();
                        }
                        let is_changed = in_restamped || changed_iter.peek() == Some(&key);
                        if !in_keys {
                            if let Some(idx) = self.slots.get(key) {
                                let present = self.slots.families[idx] & Self::CONTAINERS;
                                if present != 0 {
                                    $(if present & (1 << $cbit) != 0 {
                                        if let Some(rows) = self.$container.get(idx) {
                                            prior.$container.extend_from_slice(rows);
                                            older.$container.extend_from_slice(rows);
                                        }
                                    })*
                                }
                            }
                            continue;
                        }
                        let Some(idx) = self.slots.intern(key) else {
                            continue;
                        };
                        let present = self.slots.families[idx] & Self::CONTAINERS;
                        let mut written: Families = 0;
                        let mut diff_mask: Families = 0;
                        $(
                            while $container < part.$container.len()
                                && $ckey(&part.$container[$container]) < key
                            {
                                $container += 1;
                            }
                            let c_start = $container;
                            while $container < part.$container.len()
                                && $ckey(&part.$container[$container]) == key
                            {
                                $container += 1;
                            }
                            let $container = &part.$container[c_start..$container];
                            if !$container.is_empty() {
                                let bit = 1 << $cbit;
                                written |= bit;
                                if present & bit == 0 || self.$container.get(idx) != Some($container)
                                {
                                    diff_mask |= bit;
                                }
                            }
                        )*
                        let stale = present & !written;
                        diff_mask |= stale;
                        if diff_mask == 0 && !is_changed {
                            continue;
                        }
                        if present != 0 {
                            $(if present & (1 << $cbit) != 0 {
                                if let Some(rows) = self.$container.get(idx) {
                                    prior.$container.extend_from_slice(rows);
                                }
                            })*
                        }
                        if stale != 0 {
                            $(if stale & (1 << $cbit) != 0 {
                                self.$container.remove(idx);
                            })*
                        }
                        if written != 0 {
                            $(if written & (1 << $cbit) != 0 {
                                older.$container.extend_from_slice($container);
                                if diff_mask & (1 << $cbit) != 0 {
                                    self.$container.set_slice(idx, $container);
                                }
                            })*
                        }
                        if diff_mask != 0 {
                            self.slots.families[idx] =
                                (self.slots.families[idx] & !Self::CONTAINERS) | written;
                        }
                    }
                } else {
                    $(let mut $entity = 0_usize;)*
                    while ki < keys.len() || ri < restamped.len() {
                        let (key, in_keys, in_restamped) = match (keys.get(ki), restamped.get(ri)) {
                            (Some(&k), Some(&r)) => match k.cmp(&r) {
                                std::cmp::Ordering::Less => {
                                    ki += 1;
                                    (k, true, false)
                                }
                                std::cmp::Ordering::Greater => {
                                    ri += 1;
                                    (r, false, true)
                                }
                                std::cmp::Ordering::Equal => {
                                    ki += 1;
                                    ri += 1;
                                    (k, true, true)
                                }
                            },
                            (Some(&k), None) => {
                                ki += 1;
                                (k, true, false)
                            }
                            (None, Some(&r)) => {
                                ri += 1;
                                (r, false, true)
                            }
                            (None, None) => break,
                        };
                        while changed_iter.peek().is_some_and(|&c| c < key) {
                            changed_iter.next();
                        }
                        let is_changed = in_restamped || changed_iter.peek() == Some(&key);
                        if !in_keys {
                            if let Some(idx) = self.slots.get(key) {
                                let present = self.slots.families[idx] & Self::ENTITIES;
                                if present != 0 {
                                    $(if present & (1 << $ebit) != 0 {
                                        if let Some(rows) = self.$entity.get(idx) {
                                            prior.$entity.extend_from_slice(rows);
                                            older.$entity.extend_from_slice(rows);
                                        }
                                    })*
                                }
                            }
                            continue;
                        }
                        let Some(idx) = self.slots.intern(key) else {
                            continue;
                        };
                        let present = self.slots.families[idx] & Self::ENTITIES;
                        let mut written: Families = 0;
                        let mut diff_mask: Families = 0;
                        $(
                            while $entity < part.$entity.len()
                                && $ekey(&part.$entity[$entity]) < key
                            {
                                $entity += 1;
                            }
                            let e_start = $entity;
                            while $entity < part.$entity.len()
                                && $ekey(&part.$entity[$entity]) == key
                            {
                                $entity += 1;
                            }
                            let $entity = &part.$entity[e_start..$entity];
                            if !$entity.is_empty() {
                                let bit = 1 << $ebit;
                                written |= bit;
                                if present & bit == 0 || self.$entity.get(idx) != Some($entity) {
                                    diff_mask |= bit;
                                }
                            }
                        )*
                        let stale = present & !written;
                        diff_mask |= stale;
                        if diff_mask == 0 && !is_changed {
                            continue;
                        }
                        if present != 0 {
                            $(if present & (1 << $ebit) != 0 {
                                if let Some(rows) = self.$entity.get(idx) {
                                    prior.$entity.extend_from_slice(rows);
                                }
                            })*
                        }
                        if stale != 0 {
                            $(if stale & (1 << $ebit) != 0 {
                                self.$entity.remove(idx);
                            })*
                        }
                        if written != 0 {
                            $(if written & (1 << $ebit) != 0 {
                                older.$entity.extend_from_slice($entity);
                                if diff_mask & (1 << $ebit) != 0 {
                                    self.$entity.set_slice(idx, $entity);
                                }
                            })*
                        }
                        if diff_mask != 0 {
                            self.slots.families[idx] =
                                (self.slots.families[idx] & !Self::ENTITIES) | written;
                        }
                    }
                }
            }
        }
    };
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
    use crate::history_records::{AsmHistoricalTransition, AsmStateSnapshot};
    use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
    use std::collections::BTreeMap;

    #[test]
    fn keyed_chain_matches_full_diffs_with_repeats_and_tag_groups() {
        let tag = |ordinal| AsmHistoricalPersistentSubentityTag {
            entity_kind: AsmHistoricalEntityKind::Face,
            entity_ref: 1,
            selector: 7,
            token: "face".into(),
            token_integer: 0,
            design_references: vec![8],
            ordinal,
        };
        let mut newer = AsmHistoricalTopology {
            faces: vec![1],
            surfaces: vec![10, 10, 20],
            curves: vec![40, 40],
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
            let older_fast: crate::history_records::fast_map::FastMap<i64, i64> =
                older_versions.iter().map(|(&k, &v)| (k, v)).collect();
            let newer_fast: crate::history_records::fast_map::FastMap<i64, i64> =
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
    fn sparse_edit_preserves_other_slots() {
        let mut indexed = IndexedTopology::from(AsmHistoricalTopology {
            surfaces: vec![10, 20, 30],
            ..Default::default()
        });
        let keys = [20];
        assert_eq!(indexed.project(&keys, false).surfaces, vec![20]);
        indexed.replace(
            AsmHistoricalTopology {
                surfaces: vec![20, 20],
                ..Default::default()
            },
            &keys,
            false,
        );
        assert_eq!(indexed.materialize().surfaces, vec![10, 20, 20, 30]);
        assert_eq!(indexed.project(&keys, false).surfaces, vec![20, 20]);
    }

    #[test]
    fn replace_keeps_every_row_of_an_unsorted_part() {
        let mut indexed = IndexedTopology::from(AsmHistoricalTopology {
            surfaces: vec![10, 20, 30],
            ..Default::default()
        });
        indexed.replace(
            AsmHistoricalTopology {
                surfaces: vec![20, 10, 20],
                ..Default::default()
            },
            &[10, 20],
            false,
        );
        assert_eq!(indexed.materialize().surfaces, vec![10, 20, 20, 30]);
    }

    #[test]
    fn replace_keeps_the_other_half_of_a_slot() {
        let mut indexed = IndexedTopology::from(AsmHistoricalTopology {
            faces: vec![5],
            surfaces: vec![5],
            bodies: vec![5],
            ..Default::default()
        });
        let keys = [5];
        indexed.replace(
            AsmHistoricalTopology {
                surfaces: vec![5],
                ..Default::default()
            },
            &keys,
            false,
        );
        let replaced = indexed.materialize();
        assert!(replaced.faces.is_empty());
        assert_eq!(replaced.surfaces, vec![5]);
        assert_eq!(replaced.bodies, vec![5]);
        indexed.replace(AsmHistoricalTopology::default(), &keys, true);
        assert!(indexed.project(&keys, true).bodies.is_empty());
        assert_eq!(indexed.project(&keys, false).surfaces, vec![5]);
    }

    #[test]
    fn replace_diff_matches_project_replace_across_steps_and_restamps() {
        let initial = AsmHistoricalTopology {
            faces: vec![-5, 10, 1_000_000],
            surfaces: vec![-5, 20, 20, 30],
            bodies: vec![1, 50],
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
                    faces: vec![10, 1_000_000],
                    surfaces: vec![20, 30],
                    ..Default::default()
                },
                vec![-5, 10, 20, 30, 1_000_000],
                AsmHistoricalTopology {
                    bodies: vec![1, 50],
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
                    faces: vec![10, 40],
                    surfaces: vec![30, 30],
                    ..Default::default()
                },
                vec![10, 30, 40, 1_000_000],
                AsmHistoricalTopology {
                    bodies: vec![1, 50],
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

            let shown_e: Vec<i64> = keys
                .iter()
                .chain(&restamped)
                .copied()
                .collect::<Slots>()
                .into_iter()
                .collect();
            let shown_c: Vec<i64> = ckeys
                .iter()
                .chain(&restamped)
                .copied()
                .collect::<Slots>()
                .into_iter()
                .collect();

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
            surfaces: vec![10, 20, 30],
            ..Default::default()
        });
        let mut prior = AsmHistoricalTopology::default();
        let mut older = AsmHistoricalTopology::default();
        indexed.replace_diff(
            AsmHistoricalTopology {
                surfaces: vec![20, 10, 20],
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
}
