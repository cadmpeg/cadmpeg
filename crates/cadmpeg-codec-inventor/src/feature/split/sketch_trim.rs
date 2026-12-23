// SPDX-License-Identifier: Apache-2.0
//! Sketch-tool body-trim operands.

use cadmpeg_ir::design::ids::SketchEntityId;

use crate::{
    feature::{
        motion::BODY_SELECTION_TYPE, PmDcFeature, PmDcFeatureProperty, PmDcFeatureReferenceFamily,
        BOOLEAN_TYPE, FEATURE_TYPE,
    },
    pmdc::PmDcReference,
    record_identity::RecordTypeId,
};

pub(super) fn definition<'a>(
    source: &PmDcFeature,
    resolve: impl Fn(u32) -> Option<&'a PmDcFeatureProperty>,
    sketch: impl Fn(&[PmDcReference]) -> Option<Vec<SketchEntityId>>,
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
        .any(|(slot, reference)| reference.qualified() != matches!(slot, 0 | 1 | 3 | 4 | 6 | 7))
        || [faces, work_plane, surface, results]
            .iter()
            .any(|reference| reference.index() != 0)
    {
        return None;
    }
    let records = super::Operands(&resolve);
    if records.enumeration(*mode, super::SPLIT_ENUM_TYPE, 3) != Some(1)
        || records.enumeration(*tool_kind, super::TOOL_ENUM_TYPE, 4) != Some(super::TOOL_SKETCH)
        || records.unnamed_boolean(*control, BOOLEAN_TYPE) != Some(false)
        || records
            .unnamed_boolean(*side_control, super::SPLIT_BOOLEAN_TYPE)
            .is_none()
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
    let (native, curves) = super::sketch_selection(*patches, &resolve, &sketch)?;
    Some(super::super::operation::Operation::TrimAtSketch {
        targets: super::super::maps::BodyOperand::one(name),
        native,
        curves,
        // A set of sketch curves states no oriented normal to name a side by.
        keep: super::super::operation::TrimSide::Unread,
    })
}
