// SPDX-License-Identifier: Apache-2.0
//! Selected-face split operands.

use std::collections::HashSet;

use cadmpeg_ir::design::ids::{FeatureId, SketchEntityId};

use super::super::operation::{Operation, SplitFaceTool};
use crate::{
    feature::{
        motion::BODY_SELECTION_TYPE, PmDcFeature, PmDcFeatureProperty, PmDcFeaturePropertyKind,
        PmDcFeatureReferenceFamily, BOOLEAN_TYPE, BOUNDARY_PATCH_TYPE, FACE_COLLECTION_TYPE,
        FACE_ITEM_TYPE, FEATURE_TYPE, PROFILE_SELECTION_TYPE, SURFACE_BODY_TYPE,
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
    let records = super::Operands(&resolve);
    if records.enumeration(*mode, super::SPLIT_ENUM_TYPE, 3) != Some(2)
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
    if !matches!(
        records.record(*target, SURFACE_BODY_TYPE)?.kind,
        PmDcFeaturePropertyKind::SurfaceBody { .. }
    ) {
        return None;
    }
    let [face] = records.references(
        *faces,
        FACE_COLLECTION_TYPE,
        PmDcFeatureReferenceFamily::FaceCollection,
    )?
    else {
        return None;
    };
    let PmDcFeaturePropertyKind::FaceItem { index_references } =
        &records.record(*face, FACE_ITEM_TYPE)?.kind
    else {
        return None;
    };
    if index_references.marker() != 2
        || !matches!(index_references.values(), [value] if *value != 0)
    {
        return None;
    }
    let patch_refs = records.references(
        *patches,
        BOUNDARY_PATCH_TYPE,
        PmDcFeatureReferenceFamily::BoundaryPatch,
    )?;
    let tool = match records.enumeration(*tool_kind, super::TOOL_ENUM_TYPE, 4)? {
        super::TOOL_WORK_PLANE => {
            if !work_plane.qualified() || !patch_refs.is_empty() {
                return None;
            }
            SplitFaceTool::Plane {
                plane: plane(work_plane.record_ordinal()?)?,
            }
        }
        super::TOOL_SKETCH => {
            if work_plane.qualified() || work_plane.index() != 0 || patch_refs.is_empty() {
                return None;
            }
            let mut distinct = HashSet::new();
            let mut links = Vec::with_capacity(patch_refs.len());
            for reference in patch_refs {
                if !distinct.insert(reference.index()) {
                    return None;
                }
                let selection = records.record(*reference, PROFILE_SELECTION_TYPE)?;
                let PmDcFeaturePropertyKind::ProfileSelection {
                    entity_link,
                    value: 0,
                } = selection.kind
                else {
                    return None;
                };
                if !entity_link.qualified() || entity_link.index() == 0 {
                    return None;
                }
                links.push(entity_link);
            }
            let curves = sketch(&links)?;
            SplitFaceTool::Sketch {
                native: resolve(patches.index())?.id(),
                curves,
            }
        }
        _ => return None,
    };
    Some(Operation::SplitFace {
        targets: resolve(faces.index())?.id(),
        tool,
    })
}

pub(super) fn controls_assumed(source: &PmDcFeature) -> bool {
    source.save_version_major != 19
}

#[cfg(test)]
pub(crate) mod tests;
