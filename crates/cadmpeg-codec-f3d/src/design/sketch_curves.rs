// SPDX-License-Identifier: Apache-2.0
//! The sketch curve that a stored selection names by its persistent numbers.

use crate::history_records::fast_map::FastMap;
use crate::ids::native_stream;
use crate::records::feature::scope_layout::sole;
use crate::records::sketch_geometry::SketchCurveIdentity;
use crate::records::topology::entity_selection::DesignEntitySelectionOperand;
use crate::records::topology::sketch_profile::DesignSketchProfileRegionMember;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId, SpatialSketchEntityId, SpatialSketchId};

/// The persistent numbers that name a curve of one Sketch.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CurveName<'a> {
    pub(crate) stream: &'a str,
    /// The record index of the Sketch.
    pub(crate) owner: u32,
    pub(crate) primary: u64,
    /// `None` where the selection states only the primary number.
    pub(crate) secondary: Option<u64>,
}

impl<'a> CurveName<'a> {
    /// The name in an entry of a stored loop, whose secondary number is zero
    /// where it states none.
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

    /// The name in an entity selection. `None` when the selection names no
    /// sketch curve.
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
            && native_stream(&curve.id) == Some(self.stream)
    }

    /// The only curve of `curves` that has the name.
    pub(crate) fn sole_of<'c>(
        &self,
        curves: &'c [SketchCurveIdentity],
    ) -> Option<&'c SketchCurveIdentity> {
        sole(curves.iter().filter(|curve| self.names(curve)))
    }
}

/// Curve records of Sketches by their persistent numbers.
#[derive(Default)]
pub(crate) struct SketchCurveIndex<'a> {
    curves: FastMap<(&'a str, u32, u64), Vec<&'a SketchCurveIdentity>>,
}

impl<'a> SketchCurveIndex<'a> {
    pub(crate) fn new(curves: impl IntoIterator<Item = &'a SketchCurveIdentity>) -> Self {
        let mut index = Self::default();
        for curve in curves {
            if let (Some(stream), Some(owner)) = (native_stream(&curve.id), curve.owner_reference) {
                index
                    .curves
                    .entry((stream, owner, curve.primary_id.get()))
                    .or_default()
                    .push(curve);
            }
        }
        index
    }

    /// The curves that have the name, in record order.
    pub(crate) fn named<'n>(
        &'n self,
        name: CurveName<'n>,
    ) -> impl Iterator<Item = &'a SketchCurveIdentity> + 'n {
        self.curves
            .get(&(name.stream, name.owner, name.primary))
            .into_iter()
            .flatten()
            .copied()
            .filter(move |curve| {
                name.secondary
                    .is_none_or(|secondary| curve.secondary_id == secondary)
            })
    }

    /// The only curve that has the name.
    pub(crate) fn sole(&self, name: CurveName<'_>) -> Option<&'a SketchCurveIdentity> {
        sole(self.named(name))
    }

    /// The entity that `curve` gives in the planar `sketch`.
    pub(crate) fn entity_id(
        &self,
        sketch: &SketchId,
        curve: &SketchCurveIdentity,
    ) -> SketchEntityId {
        if self.shares_name(curve) {
            crate::ids::neutral_sketch_record_id(sketch, curve.record_index)
        } else {
            crate::ids::neutral_sketch_curve_id(sketch, curve.primary_id.get(), curve.secondary_id)
        }
    }

    /// The entity that `curve` gives in the spatial `sketch`.
    pub(crate) fn spatial_entity_id(
        &self,
        sketch: &SpatialSketchId,
        curve: &SketchCurveIdentity,
    ) -> SpatialSketchEntityId {
        if self.shares_name(curve) {
            crate::ids::neutral_spatial_sketch_record_id(sketch, curve.record_index)
        } else {
            crate::ids::neutral_spatial_sketch_curve_id(
                sketch,
                curve.primary_id.get(),
                curve.secondary_id,
            )
        }
    }

    /// Whether several curve records of the Sketch of `curve` have both its
    /// numbers. Such a pair names no single record.
    fn shares_name(&self, curve: &SketchCurveIdentity) -> bool {
        let (Some(stream), Some(owner)) = (native_stream(&curve.id), curve.owner_reference) else {
            return false;
        };
        let name = CurveName {
            stream,
            owner,
            primary: curve.primary_id.get(),
            secondary: Some(curve.secondary_id),
        };
        self.named(name).nth(1).is_some()
    }
}

#[cfg(test)]
mod tests;
