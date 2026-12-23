// SPDX-License-Identifier: Apache-2.0
//! Sketch-tool body-trim operands.

use cadmpeg_ir::design::ids::SketchEntityId;

use crate::{
    feature::{
        motion::BODY_SELECTION_TYPE, PmDcFeature, PmDcFeatureEnumFamily, PmDcFeatureProperty,
        PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily, BOOLEAN_TYPE, FEATURE_TYPE,
        SURFACE_BODY_TYPE,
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
    let typed = |reference: PmDcReference, type_id| {
        if !reference.qualified() {
            return None;
        }
        let property = resolve(reference.index())?;
        (property.identity.type_id == RecordTypeId::from_bytes(type_id)).then_some(property)
    };
    let enumeration = |reference: PmDcReference, record_type, expected_type, expected_value| {
        matches!(
            typed(reference, record_type).map(|p| &p.kind),
            Some(PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::Auxiliary,
                type_value,
                value,
            }) if *type_value == expected_type && *value == expected_value
        )
    };
    if !enumeration(*mode, super::SPLIT_ENUM_TYPE, 3, 1)
        || !enumeration(*tool_kind, super::TOOL_ENUM_TYPE, 4, super::TOOL_SKETCH)
        || !matches!(
            typed(*control, BOOLEAN_TYPE).map(|p| &p.kind),
            Some(PmDcFeaturePropertyKind::Boolean { name, name_value: 0, value: false })
                if name.is_empty()
        )
        || !matches!(
            typed(*side_control, super::SPLIT_BOOLEAN_TYPE).map(|p| &p.kind),
            Some(PmDcFeaturePropertyKind::Boolean { name, name_value: 0, .. })
                if name.is_empty()
        )
    {
        return None;
    }
    let PmDcFeaturePropertyKind::References {
        family: PmDcFeatureReferenceFamily::BodySelection,
        items,
    } = &typed(*inputs, BODY_SELECTION_TYPE)?.kind
    else {
        return None;
    };
    let [target] = items.references() else {
        return None;
    };
    if items.marker() != 2 {
        return None;
    }
    let target = typed(*target, SURFACE_BODY_TYPE)?;
    match target.kind {
        PmDcFeaturePropertyKind::SurfaceBody { body } if body.index() != 0 && !body.qualified() => {
        }
        _ => return None,
    }
    let name = target.id();
    let (native, curves) = super::sketch_selection(*patches, &resolve, &sketch)?;
    Some(super::super::operation::Operation::TrimAtSketch {
        targets: super::super::maps::BodyOperand::one(name),
        native,
        curves,
        // A set of sketch curves states no oriented normal to name a side by.
        keep: super::super::operation::TrimSide::Unread,
    })
}
