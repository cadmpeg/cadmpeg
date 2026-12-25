// SPDX-License-Identifier: Apache-2.0
//! Body-trim operands.

use cadmpeg_ir::design::ids::{FeatureId, SketchEntityId};

use crate::{
    feature::{
        maps::BodyOperand,
        operation::{Operation, TrimSide},
        PmDcFeature, PmDcFeatureProperty, PmDcFeatureReferenceFamily, BOOLEAN_TYPE,
        BOUNDARY_PATCH_TYPE,
    },
    pmdc::PmDcReference,
};

/// The operation of a split that trims one body by a surface, a work plane or
/// sketch curves.
///
/// The three forms store the same slots. The slot of the tool is qualified, and
/// the slots of the other tools are null.
pub(super) fn definition<'a>(
    source: &PmDcFeature,
    resolve: impl Fn(u32) -> Option<&'a PmDcFeatureProperty>,
    plane: impl Fn(u32) -> Option<FeatureId>,
    sketch: impl Fn(&[PmDcReference]) -> Option<Vec<SketchEntityId>>,
) -> Option<Operation> {
    let slots = super::slots(source)?;
    let [mode, control, _, tool_kind, patches, work_plane, side_control, inputs, surface, _] =
        *slots;
    let records = super::Operands(&resolve);
    if records.enumeration(mode, super::SPLIT_ENUM_TYPE, 3) != Some(1)
        || records.unnamed_boolean(control, BOOLEAN_TYPE) != Some(false)
    {
        return None;
    }
    let tool = records.enumeration(tool_kind, super::TOOL_ENUM_TYPE, 4)?;
    let tool_slot = match tool {
        super::TOOL_SKETCH => 4,
        super::TOOL_WORK_PLANE => 5,
        super::TOOL_SURFACE => 8,
        _ => return None,
    };
    let shared = |slot| matches!(slot, 0 | 1 | 3 | 4 | 6 | 7);
    if slots.iter().enumerate().any(|(slot, reference)| {
        let stored = shared(slot) || slot == tool_slot;
        reference.qualified() != stored || (!stored && reference.index() != 0)
    }) {
        return None;
    }
    let side = if records.unnamed_boolean(side_control, super::SPLIT_BOOLEAN_TYPE)? {
        TrimSide::Forward
    } else {
        TrimSide::Reverse
    };
    let target = records.body(records.target(inputs)?)?;
    if tool == super::TOOL_SKETCH {
        let (native, curves) = super::sketch_selection(patches, &resolve, &sketch)?;
        return Some(Operation::TrimAtSketch {
            targets: BodyOperand::one(target),
            native,
            curves,
            // A set of sketch curves states no oriented normal to name a side by.
            keep: TrimSide::Unread,
        });
    }
    if !records
        .references(
            patches,
            BOUNDARY_PATCH_TYPE,
            PmDcFeatureReferenceFamily::BoundaryPatch,
        )?
        .is_empty()
    {
        return None;
    }
    if tool == super::TOOL_WORK_PLANE {
        return Some(Operation::TrimAtPlane {
            targets: BodyOperand::one(target),
            plane: plane(work_plane.record_ordinal()?)?,
            keep: side,
        });
    }
    let surface = records.body(surface)?;
    (target != surface).then(|| Operation::Trim {
        targets: BodyOperand::one(target),
        tools: BodyOperand::one(surface),
        keep: side,
    })
}

pub(super) fn version_assumed(source: &PmDcFeature) -> bool {
    source.save_version_major != 19
}

#[cfg(test)]
mod plane_tests;
#[cfg(test)]
pub(crate) mod tests;
