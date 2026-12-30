// SPDX-License-Identifier: Apache-2.0
//! The sketch curve that a stored selection names by its persistent numbers.

use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity;
use cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperand;
use cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileRegionMember;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId, SpatialSketchEntityId, SpatialSketchId};
use std::collections::hash_map::Entry;
use std::hash::BuildHasherDefault;

#[inline]
pub(crate) fn native_stream_fast(id: &str) -> Option<&str> {
    let bytes = id.as_bytes();
    let prefix_len = if bytes.starts_with(b"f3d:") { 4 } else { 0 };
    let rest = bytes.get(prefix_len..)?;
    let rel = rest.iter().position(|&b| b == b':')?;
    id.get(..prefix_len + rel)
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

#[derive(Default)]
pub(crate) struct SketchCurveIndex<'a> {
    curves: FastMap<(&'a str, u32, u64), CurveSlot<'a>>,
    by_owner: FastMap<&'a str, FastMap<u32, Vec<&'a SketchCurveIdentity>>>,
}

impl<'a> SketchCurveIndex<'a> {
    pub(crate) fn new(curves: impl IntoIterator<Item = &'a SketchCurveIdentity>) -> Self {
        let iter = curves.into_iter();
        let (lower, _) = iter.size_hint();
        let mut index = Self {
            curves: FastMap::with_capacity_and_hasher(lower, BuildHasherDefault::default()),
            by_owner: FastMap::default(),
        };
        for curve in iter {
            index.insert_curve(curve);
        }
        index
    }

    pub(crate) fn with_owners(curves: impl IntoIterator<Item = &'a SketchCurveIdentity>) -> Self {
        let iter = curves.into_iter();
        let (lower, _) = iter.size_hint();
        let mut index = Self {
            curves: FastMap::with_capacity_and_hasher(lower, BuildHasherDefault::default()),
            by_owner: FastMap::default(),
        };
        for curve in iter {
            if let Some((stream, owner)) = index.insert_curve(curve) {
                index
                    .by_owner
                    .entry(stream)
                    .or_default()
                    .entry(owner)
                    .or_default()
                    .push(curve);
            }
        }
        index
    }

    #[inline]
    fn insert_curve(&mut self, curve: &'a SketchCurveIdentity) -> Option<(&'a str, u32)> {
        let (stream, owner) = (native_stream_fast(&curve.id)?, curve.owner_reference?);
        match self.curves.entry((stream, owner, curve.primary_id.get())) {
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
        Some((stream, owner))
    }

    pub(crate) fn owner_curves(&self, stream: &str, owner: u32) -> &[&'a SketchCurveIdentity] {
        self.by_owner
            .get(stream)
            .and_then(|owners| owners.get(&owner))
            .map_or(&[], Vec::as_slice)
    }

    pub(crate) fn named<'n>(
        &'n self,
        name: CurveName<'n>,
    ) -> impl Iterator<Item = &'a SketchCurveIdentity> + 'n {
        let slice = match self.curves.get(&(name.stream, name.owner, name.primary)) {
            Some(CurveSlot::One(curve)) => std::slice::from_ref(curve),
            Some(CurveSlot::Many(list)) => list.as_slice(),
            None => &[],
        };
        slice.iter().copied().filter(move |curve| {
            name.secondary
                .is_none_or(|secondary| curve.secondary_id == secondary)
        })
    }

    pub(crate) fn sole(&self, name: CurveName<'_>) -> Option<&'a SketchCurveIdentity> {
        match self.curves.get(&(name.stream, name.owner, name.primary))? {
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
        match self.curves.get(&(stream, owner, curve.primary_id.get())) {
            Some(CurveSlot::One(_)) | None => false,
            Some(CurveSlot::Many(list)) => {
                let secondary = curve.secondary_id;
                list.iter()
                    .filter(|other| other.secondary_id == secondary)
                    .nth(1)
                    .is_some()
            }
        }
    }
}

#[cfg(test)]
mod tests;
