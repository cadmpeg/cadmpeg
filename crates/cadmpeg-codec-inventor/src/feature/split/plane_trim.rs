// SPDX-License-Identifier: Apache-2.0
//! Work-plane body-trim operands.

use cadmpeg_ir::design::ids::FeatureId;

use crate::{
    feature::{
        motion::BODY_SELECTION_TYPE, PmDcFeature, PmDcFeatureProperty, PmDcFeatureReferenceFamily,
        BOOLEAN_TYPE, BOUNDARY_PATCH_TYPE, FEATURE_TYPE,
    },
    record_identity::RecordTypeId,
};

pub(super) fn definition<'a>(
    source: &PmDcFeature,
    resolve: impl Fn(u32) -> Option<&'a PmDcFeatureProperty>,
    plane: impl Fn(u32) -> Option<FeatureId>,
) -> Option<super::super::operation::Operation> {
    if source.properties.marker() != 2
        || source.identity.type_id != RecordTypeId::from_bytes(FEATURE_TYPE)
    {
        return None;
    }
    let [mode, control, faces, tool_kind, patches, work_plane, side_control, inputs, surface, results] =
        source.properties.references()
    else {
        return None;
    };
    if source
        .properties
        .references()
        .iter()
        .enumerate()
        .any(|(slot, reference)| reference.qualified() != matches!(slot, 0 | 1 | 3 | 4 | 5 | 6 | 7))
        || [faces, surface, results]
            .iter()
            .any(|reference| reference.index() != 0)
    {
        return None;
    }
    let records = super::Operands(resolve);
    if records.enumeration(*mode, super::SPLIT_ENUM_TYPE, 3) != Some(1)
        || records.enumeration(*tool_kind, super::TOOL_ENUM_TYPE, 4) != Some(super::TOOL_WORK_PLANE)
        || records.unnamed_boolean(*control, BOOLEAN_TYPE) != Some(false)
    {
        return None;
    }
    let keep = if records.unnamed_boolean(*side_control, super::SPLIT_BOOLEAN_TYPE)? {
        super::super::operation::TrimSide::Forward
    } else {
        super::super::operation::TrimSide::Reverse
    };
    if !records
        .references(
            *patches,
            BOUNDARY_PATCH_TYPE,
            PmDcFeatureReferenceFamily::BoundaryPatch,
        )?
        .is_empty()
    {
        return None;
    }
    let [target] = records.references(
        *inputs,
        BODY_SELECTION_TYPE,
        PmDcFeatureReferenceFamily::BodySelection,
    )?
    else {
        return None;
    };
    let name = records.body(*target)?;
    Some(super::super::operation::Operation::TrimAtPlane {
        targets: super::super::maps::BodyOperand::one(name),
        plane: plane(work_plane.record_ordinal()?)?,
        keep,
    })
}

#[cfg(test)]
pub(crate) mod tests;
