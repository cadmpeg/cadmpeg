// SPDX-License-Identifier: Apache-2.0
//! Selected-face split operands.

use std::collections::HashSet;

use cadmpeg_ir::design::ids::{FeatureId, SketchEntityId};

use super::super::operation::{Operation, SplitFaceTool};
use crate::{
    feature::{
        motion::BODY_SELECTION_TYPE, PmDcFeature, PmDcFeatureEnumFamily, PmDcFeatureProperty,
        PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily, ProjectionIndex, BOOLEAN_TYPE,
        BOUNDARY_PATCH_TYPE, FACE_COLLECTION_TYPE, FACE_ITEM_TYPE, FEATURE_TYPE, SURFACE_BODY_TYPE,
    },
    pmdc::PmDcReference,
    record_identity::RecordTypeId,
};

pub(super) fn definition<'a>(
    source: &PmDcFeature,
    resolve: impl Fn(u32) -> Option<&'a PmDcFeatureProperty>,
    plane: impl Fn(u32) -> Option<FeatureId>,
    sketch: impl Fn(&[PmDcReference]) -> Option<Vec<SketchEntityId>>,
) -> Option<Operation> {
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
        .any(|(slot, reference)| {
            if slot == 5 {
                false
            } else {
                reference.qualified() != matches!(slot, 0..=4 | 6 | 7)
            }
        })
        || surface.index() != 0
        || results.index() != 0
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
    let enumeration_value =
        |reference: PmDcReference, record_type, expected_type| match typed(reference, record_type)
            .map(|p| &p.kind)
        {
            Some(PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::Auxiliary,
                type_value,
                value,
            }) if *type_value == expected_type => Some(*value),
            _ => None,
        };
    if enumeration_value(*mode, super::SPLIT_ENUM_TYPE, 3) != Some(2)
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
    let references =
        |reference: PmDcReference, type_id, expected| match &typed(reference, type_id)?.kind {
            PmDcFeaturePropertyKind::References { family, items }
                if *family == expected && items.marker() == 2 =>
            {
                Some(items.references())
            }
            _ => None,
        };
    let [target] = references(
        *inputs,
        BODY_SELECTION_TYPE,
        PmDcFeatureReferenceFamily::BodySelection,
    )?
    else {
        return None;
    };
    if !matches!(
        typed(*target, SURFACE_BODY_TYPE)?.kind,
        PmDcFeaturePropertyKind::SurfaceBody { .. }
    ) {
        return None;
    }
    let items = references(
        *faces,
        FACE_COLLECTION_TYPE,
        PmDcFeatureReferenceFamily::FaceCollection,
    )?;
    if items.is_empty() {
        return None;
    }
    let mut distinct_items = HashSet::new();
    for item in items {
        if !distinct_items.insert(item.index()) {
            return None;
        }
        let PmDcFeaturePropertyKind::FaceItem { index_references } =
            &typed(*item, FACE_ITEM_TYPE)?.kind
        else {
            return None;
        };
        if index_references.marker() != 2
            || index_references.values().is_empty()
            || index_references.values().contains(&0)
        {
            return None;
        }
    }
    let patch_refs = references(
        *patches,
        BOUNDARY_PATCH_TYPE,
        PmDcFeatureReferenceFamily::BoundaryPatch,
    )?;
    let tool = match enumeration_value(*tool_kind, super::TOOL_ENUM_TYPE, 4)? {
        super::TOOL_WORK_PLANE => {
            if !work_plane.qualified() || !patch_refs.is_empty() {
                return None;
            }
            SplitFaceTool::Plane {
                plane: plane(work_plane.record_ordinal()?)?,
            }
        }
        super::TOOL_SKETCH => {
            if work_plane.qualified() || work_plane.index() != 0 {
                return None;
            }
            let (native, curves) = super::sketch_selection(*patches, &resolve, &sketch)?;
            SplitFaceTool::Sketch { native, curves }
        }
        _ => return None,
    };
    Some(Operation::SplitFace {
        targets: resolve(faces.index())?.id(),
        tool,
    })
}

/// Whether the face collection selects more than one item or selector.
pub(super) fn count_assumed(source: &PmDcFeature, index: &ProjectionIndex<'_>) -> bool {
    let token = source.identity.segment_token.as_str();
    let Some(PmDcFeaturePropertyKind::References { items, .. }) =
        crate::feature::slot_property(source, 2, index).map(|property| &property.kind)
    else {
        return false;
    };
    items.references().len() > 1
        || items.references().iter().any(|item| {
            matches!(
                crate::feature::resolve_property(token, item.index(), index)
                    .map(|property| &property.kind),
                Some(PmDcFeaturePropertyKind::FaceItem { index_references })
                    if index_references.values().len() > 1
            )
        })
}

pub(super) fn controls_assumed(source: &PmDcFeature) -> bool {
    source.save_version_major != 19
}

#[cfg(test)]
pub(crate) mod tests;
