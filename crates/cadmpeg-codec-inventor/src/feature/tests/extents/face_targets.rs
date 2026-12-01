// SPDX-License-Identifier: Apache-2.0
//! Face targets of the arena copy of an extrusion.

use super::*;

pub(super) fn native_selected_face_targets(
    definition: &cadmpeg_ir::features::FeatureDefinition,
) -> usize {
    use cadmpeg_ir::features::selections::FaceSelection;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
    let FeatureDefinition::Operation(FeatureOperation::Extrude { extent, .. }) = definition else {
        return 0;
    };
    let is_native = |side: &cadmpeg_ir::features::extents::ExtrudeSide| {
        usize::from(matches!(
            side.termination,
            LinearTermination::ToFace {
                face: FaceSelection::Native(_),
                ..
            }
        ))
    };
    match extent {
        ExtrudeExtent::OneSided { side } | ExtrudeExtent::Symmetric { side } => is_native(side),
        ExtrudeExtent::TwoSided { first, second } => is_native(first) + is_native(second),
    }
}

pub(super) fn native_face_targets(definition: &cadmpeg_ir::features::FeatureDefinition) -> usize {
    use cadmpeg_ir::features::extents::{ExtrudeStart, PlaneTargetSource};
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
    let FeatureDefinition::Operation(FeatureOperation::Extrude { start, extent, .. }) = definition
    else {
        return 0;
    };
    let is_face = |side: &cadmpeg_ir::features::extents::ExtrudeSide| {
        usize::from(matches!(
            side.termination,
            LinearTermination::ToPlane {
                source: Some(PlaneTargetSource::FaceSurface),
                ..
            }
        ))
    };
    usize::from(matches!(
        start,
        ExtrudeStart::FromPlane {
            source: Some(PlaneTargetSource::FaceSurface),
            ..
        }
    )) + match extent {
        ExtrudeExtent::OneSided { side } | ExtrudeExtent::Symmetric { side } => is_face(side),
        ExtrudeExtent::TwoSided { first, second } => is_face(first) + is_face(second),
    }
}
