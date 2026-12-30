// SPDX-License-Identifier: Apache-2.0
//! The sketch curve that a stored selection names by its persistent numbers.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity;
use cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperand;
use cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileRegionMember;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId, SpatialSketchEntityId, SpatialSketchId};
use std::cell::{Cell, RefCell};
use std::collections::hash_map::Entry;
use std::hash::BuildHasherDefault;
use std::marker::PhantomData;
use std::sync::Arc;

#[inline]
pub(crate) fn native_stream_fast(id: &str) -> Option<&str> {
    let bytes = id.as_bytes();
    let prefix_len = if bytes.starts_with(b"f3d:") {
        4_usize
    } else {
        0_usize
    };
    let rest = bytes.get(prefix_len..)?;
    let rel = rest.iter().position(|&b| b == b':')?;
    id.get(..prefix_len.checked_add(rel)?)
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct CurveName<'a> {
    pub(crate) stream: &'a str,
    pub(crate) owner: u32,
    pub(crate) primary: u64,
    pub(crate) secondary: Option<u64>,
}

impl<'a> CurveName<'a> {
    pub(crate) fn of_entry(stream: &'a str, owner: u32, primary: u64, secondary: u64) -> Self {
        Self {
            stream,
            owner,
            primary,
            secondary: (secondary != 0).then_some(secondary),
        }
    }

    pub(crate) fn of_member(
        stream: &'a str,
        owner: u32,
        member: &DesignSketchProfileRegionMember,
    ) -> Self {
        Self {
            stream,
            owner,
            primary: u64::from(member.curve_primary_id.get()),
            secondary: member
                .curve_secondary_id
                .map(|secondary| u64::from(secondary.get())),
        }
    }

    pub(crate) fn of_selection(
        stream: &'a str,
        operand: &DesignEntitySelectionOperand,
    ) -> Option<Self> {
        if operand.sketch_point().is_some() {
            return None;
        }
        let curve = operand.secondary()?;
        Some(Self {
            stream,
            owner: u32::try_from(operand.primary_identity).ok()?,
            primary: curve.identity.value,
            secondary: curve.curve_identity.map(|identity| identity.value),
        })
    }

    pub(crate) fn names(&self, curve: &SketchCurveIdentity) -> bool {
        curve.owner_reference == Some(self.owner)
            && curve.primary_id.get() == self.primary
            && self
                .secondary
                .is_none_or(|secondary| curve.secondary_id == secondary)
            && native_stream_fast(&curve.id) == Some(self.stream)
    }

    pub(crate) fn sole_of<'c>(
        &self,
        curves: &'c [SketchCurveIdentity],
    ) -> Option<&'c SketchCurveIdentity> {
        sole(curves.iter().filter(|curve| self.names(curve)))
    }
}

enum CurveSlot<'a> {
    One(&'a SketchCurveIdentity),
    Many(Vec<&'a SketchCurveIdentity>),
}

enum IndexCurveSlot {
    One(usize),
    Many(Vec<usize>),
}

struct SharedCurveTable {
    streams: Vec<Box<str>>,
    stream_ids: FastMap<Box<str>, u32>,
    curves: FastMap<(u32, u32, u64), IndexCurveSlot>,
    by_owner: Option<FastMap<u32, FastMap<u32, Vec<usize>>>>,
}

impl SharedCurveTable {
    fn build(curves: &[SketchCurveIdentity], include_owners: bool) -> Self {
        let mut table = Self {
            streams: Vec::new(),
            stream_ids: FastMap::default(),
            curves: FastMap::with_capacity_and_hasher(curves.len(), BuildHasherDefault::default()),
            by_owner: include_owners.then(FastMap::default),
        };
        let mut last_stream: Option<(&str, u32)> = None;
        for (idx, curve) in curves.iter().enumerate() {
            let (Some(stream), Some(owner)) =
                (native_stream_fast(&curve.id), curve.owner_reference)
            else {
                continue;
            };
            let stream_id = if let Some((prev, id)) = last_stream {
                if prev == stream {
                    id
                } else {
                    let Some(id) = table.intern_stream(stream) else {
                        continue;
                    };
                    last_stream = Some((stream, id));
                    id
                }
            } else {
                let Some(id) = table.intern_stream(stream) else {
                    continue;
                };
                last_stream = Some((stream, id));
                id
            };
            match table
                .curves
                .entry((stream_id, owner, curve.primary_id.get()))
            {
                Entry::Vacant(slot) => {
                    slot.insert(IndexCurveSlot::One(idx));
                }
                Entry::Occupied(mut slot) => match slot.get_mut() {
                    IndexCurveSlot::One(existing) => {
                        let first = *existing;
                        *slot.get_mut() = IndexCurveSlot::Many(vec![first, idx]);
                    }
                    IndexCurveSlot::Many(list) => list.push(idx),
                },
            }
            if let Some(by_owner) = table.by_owner.as_mut() {
                by_owner
                    .entry(stream_id)
                    .or_default()
                    .entry(owner)
                    .or_default()
                    .push(idx);
            }
        }
        table
    }

    #[inline]
    fn intern_stream(&mut self, stream: &str) -> Option<u32> {
        if let Some(&id) = self.stream_ids.get(stream) {
            return Some(id);
        }
        let id = u32::try_from(self.streams.len()).ok()?;
        let owned: Box<str> = Box::from(stream);
        self.streams.push(owned.clone());
        self.stream_ids.insert(owned, id);
        Some(id)
    }

    #[inline]
    fn lookup_stream(&self, stream: &str) -> Option<u32> {
        if self.streams.len() <= 8 {
            self.streams
                .iter()
                .position(|s| s.as_ref() == stream)
                .and_then(|pos| u32::try_from(pos).ok())
        } else {
            self.stream_ids.get(stream).copied()
        }
    }
}

type ActiveEntry = (usize, usize, Arc<SharedCurveTable>);

std::thread_local! {
    static ACTIVE_CURVE_TOKEN: Cell<u64> = const { Cell::new(0) };
    static ACTIVE_CURVE_TABLE: RefCell<Vec<(u64, ActiveEntry)>> = const { RefCell::new(Vec::new()) };
}

pub(crate) struct ActiveCurveGuard<'a> {
    token: u64,
    _slice: PhantomData<&'a [SketchCurveIdentity]>,
}

impl Drop for ActiveCurveGuard<'_> {
    fn drop(&mut self) {
        let removed = ACTIVE_CURVE_TABLE.try_with(|cell| {
            let mut stack = cell.borrow_mut();
            if stack.last().is_some_and(|&(token, _)| token == self.token) {
                stack.pop()
            } else {
                stack
                    .iter()
                    .rposition(|&(token, _)| token == self.token)
                    .map(|pos| stack.remove(pos))
            }
        });
        // Drop the removed Arc<SharedCurveTable> outside the RefCell borrow.
        drop(removed);
    }
}

enum IndexStorage<'a> {
    Borrowed {
        streams: Vec<&'a str>,
        stream_ids: FastMap<&'a str, u32>,
        curves: FastMap<(u32, u32, u64), CurveSlot<'a>>,
        by_owner: FastMap<u32, FastMap<u32, Vec<&'a SketchCurveIdentity>>>,
    },
    Shared {
        slice: &'a [SketchCurveIdentity],
        table: Arc<SharedCurveTable>,
        owner_refs: FastMap<u32, FastMap<u32, Vec<&'a SketchCurveIdentity>>>,
    },
}

pub(crate) struct SketchCurveIndex<'a> {
    storage: IndexStorage<'a>,
}

impl Default for SketchCurveIndex<'_> {
    fn default() -> Self {
        Self {
            storage: IndexStorage::Borrowed {
                streams: Vec::new(),
                stream_ids: FastMap::default(),
                curves: FastMap::default(),
                by_owner: FastMap::default(),
            },
        }
    }
}

fn materialize_owner_refs<'a>(
    slice: &'a [SketchCurveIdentity],
    table: &SharedCurveTable,
) -> FastMap<u32, FastMap<u32, Vec<&'a SketchCurveIdentity>>> {
    let Some(by_owner) = table.by_owner.as_ref() else {
        return FastMap::default();
    };
    by_owner
        .iter()
        .map(|(&stream_id, owners)| {
            let mapped = owners
                .iter()
                .map(|(&owner, indices)| {
                    let refs = indices.iter().map(|&idx| &slice[idx]).collect();
                    (owner, refs)
                })
                .collect();
            (stream_id, mapped)
        })
        .collect()
}

pub(crate) enum NamedCurveIter<'n, 'a> {
    ByRef {
        iter: std::slice::Iter<'n, &'a SketchCurveIdentity>,
        secondary: Option<u64>,
    },
    ByIndex {
        slice: &'a [SketchCurveIdentity],
        iter: std::slice::Iter<'n, usize>,
        secondary: Option<u64>,
    },
    One {
        curve: Option<&'a SketchCurveIdentity>,
    },
}

impl<'a> Iterator for NamedCurveIter<'_, 'a> {
    type Item = &'a SketchCurveIdentity;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::ByRef { iter, secondary } => iter
                .copied()
                .find(|curve| secondary.is_none_or(|sec| curve.secondary_id == sec)),
            Self::ByIndex {
                slice,
                iter,
                secondary,
            } => iter
                .copied()
                .map(|idx| &slice[idx])
                .find(|curve| secondary.is_none_or(|sec| curve.secondary_id == sec)),
            Self::One { curve } => curve.take(),
        }
    }
}

impl<'a> SketchCurveIndex<'a> {
    pub(crate) fn new(curves: impl IntoIterator<Item = &'a SketchCurveIdentity>) -> Self {
        let iter = curves.into_iter();
        let (lower, _) = iter.size_hint();
        let mut streams = Vec::new();
        let mut stream_ids = FastMap::default();
        let mut map = FastMap::with_capacity_and_hasher(lower, BuildHasherDefault::default());
        let mut last_stream: Option<(&'a str, u32)> = None;
        for curve in iter {
            Self::insert_borrowed(
                &mut streams,
                &mut stream_ids,
                &mut map,
                &mut last_stream,
                curve,
            );
        }
        Self {
            storage: IndexStorage::Borrowed {
                streams,
                stream_ids,
                curves: map,
                by_owner: FastMap::default(),
            },
        }
    }

    #[cfg(test)]
    pub(crate) fn with_owners(curves: impl IntoIterator<Item = &'a SketchCurveIdentity>) -> Self {
        let iter = curves.into_iter();
        let (lower, _) = iter.size_hint();
        let mut streams = Vec::new();
        let mut stream_ids = FastMap::default();
        let mut map = FastMap::with_capacity_and_hasher(lower, BuildHasherDefault::default());
        let mut by_owner: FastMap<u32, FastMap<u32, Vec<&'a SketchCurveIdentity>>> =
            FastMap::default();
        let mut last_stream: Option<(&'a str, u32)> = None;
        for curve in iter {
            if let Some((stream_id, owner)) = Self::insert_borrowed(
                &mut streams,
                &mut stream_ids,
                &mut map,
                &mut last_stream,
                curve,
            ) {
                by_owner
                    .entry(stream_id)
                    .or_default()
                    .entry(owner)
                    .or_default()
                    .push(curve);
            }
        }
        Self {
            storage: IndexStorage::Borrowed {
                streams,
                stream_ids,
                curves: map,
                by_owner,
            },
        }
    }

    pub(crate) fn for_slice(slice: &'a [SketchCurveIdentity]) -> Self {
        let cached = if slice.is_empty() {
            None
        } else {
            let key = (slice.as_ptr().addr(), slice.len());
            ACTIVE_CURVE_TABLE.with(|cell| {
                let stack = cell.borrow();
                stack.iter().rev().find_map(|&(_, (addr, len, ref table))| {
                    ((addr, len) == key).then(|| Arc::clone(table))
                })
            })
        };
        let table = cached.unwrap_or_else(|| Arc::new(SharedCurveTable::build(slice, false)));
        Self {
            storage: IndexStorage::Shared {
                slice,
                table,
                owner_refs: FastMap::default(),
            },
        }
    }

    pub(crate) fn with_owners_for_slice(slice: &'a [SketchCurveIdentity]) -> Self {
        let cached = if slice.is_empty() {
            None
        } else {
            let key = (slice.as_ptr().addr(), slice.len());
            ACTIVE_CURVE_TABLE.with(|cell| {
                let stack = cell.borrow();
                stack.iter().rev().find_map(|&(_, (addr, len, ref table))| {
                    ((addr, len) == key && table.by_owner.is_some()).then(|| Arc::clone(table))
                })
            })
        };
        let table = cached.unwrap_or_else(|| Arc::new(SharedCurveTable::build(slice, true)));
        let owner_refs = materialize_owner_refs(slice, &table);
        Self {
            storage: IndexStorage::Shared {
                slice,
                table,
                owner_refs,
            },
        }
    }

    pub(crate) fn install_active(&self) -> Option<ActiveCurveGuard<'a>> {
        let IndexStorage::Shared { slice, table, .. } = &self.storage else {
            return None;
        };
        if slice.is_empty() {
            return None;
        }
        let token = ACTIVE_CURVE_TOKEN.with(|cell| {
            let next = cell.get().checked_add(1)?;
            cell.set(next);
            Some(next)
        })?;
        let entry = (slice.as_ptr().addr(), slice.len(), Arc::clone(table));
        ACTIVE_CURVE_TABLE.with(|cell| cell.borrow_mut().push((token, entry)));
        Some(ActiveCurveGuard {
            token,
            _slice: PhantomData,
        })
    }

    #[inline]
    fn intern_borrowed(
        streams: &mut Vec<&'a str>,
        stream_ids: &mut FastMap<&'a str, u32>,
        stream: &'a str,
    ) -> Option<u32> {
        if let Some(&id) = stream_ids.get(stream) {
            return Some(id);
        }
        let id = u32::try_from(streams.len()).ok()?;
        streams.push(stream);
        stream_ids.insert(stream, id);
        Some(id)
    }

    #[inline]
    fn insert_borrowed(
        streams: &mut Vec<&'a str>,
        stream_ids: &mut FastMap<&'a str, u32>,
        curves: &mut FastMap<(u32, u32, u64), CurveSlot<'a>>,
        last_stream: &mut Option<(&'a str, u32)>,
        curve: &'a SketchCurveIdentity,
    ) -> Option<(u32, u32)> {
        let (stream, owner) = (native_stream_fast(&curve.id)?, curve.owner_reference?);
        let stream_id = if let Some((prev, id)) = *last_stream {
            if prev == stream {
                id
            } else {
                let id = Self::intern_borrowed(streams, stream_ids, stream)?;
                *last_stream = Some((stream, id));
                id
            }
        } else {
            let id = Self::intern_borrowed(streams, stream_ids, stream)?;
            *last_stream = Some((stream, id));
            id
        };
        match curves.entry((stream_id, owner, curve.primary_id.get())) {
            Entry::Vacant(slot) => {
                slot.insert(CurveSlot::One(curve));
            }
            Entry::Occupied(mut slot) => match slot.get_mut() {
                CurveSlot::One(existing) => {
                    let first = *existing;
                    *slot.get_mut() = CurveSlot::Many(vec![first, curve]);
                }
                CurveSlot::Many(list) => list.push(curve),
            },
        }
        Some((stream_id, owner))
    }

    #[inline]
    fn lookup_borrowed_stream(
        streams: &[&str],
        stream_ids: &FastMap<&str, u32>,
        stream: &str,
    ) -> Option<u32> {
        if streams.len() <= 8 {
            streams
                .iter()
                .position(|&s| s == stream)
                .and_then(|pos| u32::try_from(pos).ok())
        } else {
            stream_ids.get(stream).copied()
        }
    }

    pub(crate) fn owner_curves(&self, stream: &str, owner: u32) -> &[&'a SketchCurveIdentity] {
        match &self.storage {
            IndexStorage::Borrowed {
                streams,
                stream_ids,
                by_owner,
                ..
            } => {
                let Some(stream_id) = Self::lookup_borrowed_stream(streams, stream_ids, stream)
                else {
                    return &[];
                };
                by_owner
                    .get(&stream_id)
                    .and_then(|owners| owners.get(&owner))
                    .map_or(&[], Vec::as_slice)
            }
            IndexStorage::Shared {
                table, owner_refs, ..
            } => {
                let Some(stream_id) = table.lookup_stream(stream) else {
                    return &[];
                };
                owner_refs
                    .get(&stream_id)
                    .and_then(|owners| owners.get(&owner))
                    .map_or(&[], Vec::as_slice)
            }
        }
    }

    pub(crate) fn named<'n>(&'n self, name: CurveName<'n>) -> NamedCurveIter<'n, 'a> {
        match &self.storage {
            IndexStorage::Borrowed {
                streams,
                stream_ids,
                curves,
                ..
            } => {
                let Some(stream_id) =
                    Self::lookup_borrowed_stream(streams, stream_ids, name.stream)
                else {
                    return NamedCurveIter::One { curve: None };
                };
                match curves.get(&(stream_id, name.owner, name.primary)) {
                    Some(CurveSlot::One(curve)) => NamedCurveIter::One {
                        curve: name
                            .secondary
                            .is_none_or(|secondary| curve.secondary_id == secondary)
                            .then_some(*curve),
                    },
                    Some(CurveSlot::Many(list)) => NamedCurveIter::ByRef {
                        iter: list.iter(),
                        secondary: name.secondary,
                    },
                    None => NamedCurveIter::One { curve: None },
                }
            }
            IndexStorage::Shared { slice, table, .. } => {
                let Some(stream_id) = table.lookup_stream(name.stream) else {
                    return NamedCurveIter::One { curve: None };
                };
                match table.curves.get(&(stream_id, name.owner, name.primary)) {
                    Some(IndexCurveSlot::One(idx)) => {
                        let curve = &slice[*idx];
                        NamedCurveIter::One {
                            curve: name
                                .secondary
                                .is_none_or(|secondary| curve.secondary_id == secondary)
                                .then_some(curve),
                        }
                    }
                    Some(IndexCurveSlot::Many(list)) => NamedCurveIter::ByIndex {
                        slice,
                        iter: list.iter(),
                        secondary: name.secondary,
                    },
                    None => NamedCurveIter::One { curve: None },
                }
            }
        }
    }

    pub(crate) fn sole(&self, name: CurveName<'_>) -> Option<&'a SketchCurveIdentity> {
        match &self.storage {
            IndexStorage::Borrowed {
                streams,
                stream_ids,
                curves,
                ..
            } => {
                let stream_id = Self::lookup_borrowed_stream(streams, stream_ids, name.stream)?;
                match curves.get(&(stream_id, name.owner, name.primary))? {
                    CurveSlot::One(curve) => name
                        .secondary
                        .is_none_or(|secondary| curve.secondary_id == secondary)
                        .then_some(*curve),
                    CurveSlot::Many(list) => sole(list.iter().copied().filter(|curve| {
                        name.secondary
                            .is_none_or(|secondary| curve.secondary_id == secondary)
                    })),
                }
            }
            IndexStorage::Shared { slice, table, .. } => {
                let stream_id = table.lookup_stream(name.stream)?;
                match table.curves.get(&(stream_id, name.owner, name.primary))? {
                    IndexCurveSlot::One(idx) => {
                        let curve = &slice[*idx];
                        name.secondary
                            .is_none_or(|secondary| curve.secondary_id == secondary)
                            .then_some(curve)
                    }
                    IndexCurveSlot::Many(list) => {
                        sole(list.iter().map(|&idx| &slice[idx]).filter(|curve| {
                            name.secondary
                                .is_none_or(|secondary| curve.secondary_id == secondary)
                        }))
                    }
                }
            }
        }
    }

    pub(crate) fn entity_id(
        &self,
        sketch: &SketchId,
        curve: &SketchCurveIdentity,
    ) -> SketchEntityId {
        self.id_in(sketch, curve)
    }

    pub(crate) fn spatial_entity_id(
        &self,
        sketch: &SpatialSketchId,
        curve: &SketchCurveIdentity,
    ) -> SpatialSketchEntityId {
        self.id_in(sketch, curve)
    }

    fn id_in<S: cadmpeg_f3d_native::ids::SketchIdSpace>(
        &self,
        sketch: &S,
        curve: &SketchCurveIdentity,
    ) -> S::EntityId {
        if self.shares_name(curve) {
            cadmpeg_f3d_native::ids::neutral_sketch_record_id(sketch, curve.record_index)
        } else {
            cadmpeg_f3d_native::ids::neutral_sketch_curve_id(
                sketch,
                curve.primary_id.get(),
                curve.secondary_id,
            )
        }
    }

    fn shares_name(&self, curve: &SketchCurveIdentity) -> bool {
        let (Some(stream), Some(owner)) = (native_stream_fast(&curve.id), curve.owner_reference)
        else {
            return false;
        };
        let secondary = curve.secondary_id;
        match &self.storage {
            IndexStorage::Borrowed {
                streams,
                stream_ids,
                curves,
                ..
            } => {
                let Some(stream_id) = Self::lookup_borrowed_stream(streams, stream_ids, stream)
                else {
                    return false;
                };
                match curves.get(&(stream_id, owner, curve.primary_id.get())) {
                    Some(CurveSlot::One(_)) | None => false,
                    Some(CurveSlot::Many(list)) => list
                        .iter()
                        .filter(|other| other.secondary_id == secondary)
                        .nth(1)
                        .is_some(),
                }
            }
            IndexStorage::Shared { slice, table, .. } => {
                let Some(stream_id) = table.lookup_stream(stream) else {
                    return false;
                };
                match table
                    .curves
                    .get(&(stream_id, owner, curve.primary_id.get()))
                {
                    Some(IndexCurveSlot::One(_)) | None => false,
                    Some(IndexCurveSlot::Many(list)) => list
                        .iter()
                        .filter(|&&idx| slice[idx].secondary_id == secondary)
                        .nth(1)
                        .is_some(),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
