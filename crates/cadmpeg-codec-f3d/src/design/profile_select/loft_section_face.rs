// SPDX-License-Identifier: Apache-2.0
//! The planar profile section of a Loft whose selection states no region, from
//! the end face that the Loft adds in the plane of the section.

use std::collections::HashSet;

use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::path_features::DesignStoredFlag;
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperand;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::report::loss::LossNote;

use super::named_curves::named_curves;
use super::{
    cap_regions, histories_of_scope, native_stream, region_members, states_of_scope,
    ScopedExtrudeProfileResolution, SketchProfileResolution,
};
use crate::design::profiles::PlanarProfileRef;
use crate::design::sketches::Sketch;

/// The regions of the section of `group` on `sketch`, and the loss that states
/// the reading.
pub(super) fn resolve(
    scope: Option<&DesignParameterScope>,
    group: &DesignConstructionOperandGroup,
    operand: Option<&DesignSketchProfileOperand>,
    sketch: &Sketch,
    resolution: &SketchProfileResolution<'_>,
    scoped: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<(PlanarProfileRef, LossNote)>, CodecError> {
    let Some((scope, joined)) = scope.and_then(|scope| Some((scope, joins(scope)?))) else {
        return Ok(None);
    };
    let histories = histories_of_scope(
        resolution.scope_histories.of(&scope.id),
        resolution.histories,
    );
    let Some((states, named)) =
        states_of_scope(scope, histories).zip(profile_curves(group, operand, sketch, resolution))
    else {
        return Ok(None);
    };
    let shown = cap_regions::section_face::section_face_regions(
        sketch,
        ScopedExtrudeProfileResolution {
            histories,
            ..scoped
        },
        states,
        &named,
        joined,
    )?;
    Ok(shown.map(|shown| {
        let feature = crate::record_ids::neutral_feature_id(scope);
        let loss = crate::loss::F3dLossCode::FeatureProfileAfterStateCapAssumed.note(format!(
            "Feature {feature} takes the profile of its section group {} from the end face that it adds in the plane of the Sketch: the regions of the Sketch whose boundary equals this face, which each curve that the stored rings name and the Sketch holds as profile geometry bounds.",
            group.record_index
        )).with_entity(feature.as_str());
        (shown, loss)
    }))
}

/// Whether a Loft joins a body or makes a new one. `None` when it does neither,
/// or when its solid flag names a surface body.
fn joins(scope: &DesignParameterScope) -> Option<bool> {
    let DesignScopePayload::Loft(Some(stored)) = scope.payload() else {
        return None;
    };
    if stored.solid_flag.and_then(DesignStoredFlag::set) == Some(false) {
        return None;
    }
    match stored.operation {
        DesignExtrudeOperation::Join => Some(true),
        DesignExtrudeOperation::NewBody => Some(false),
        DesignExtrudeOperation::Cut | DesignExtrudeOperation::Intersect => None,
    }
}

/// The curves that the outer rings of the section name and that `sketch` holds
/// as profile geometry.
fn profile_curves(
    group: &DesignConstructionOperandGroup,
    operand: Option<&DesignSketchProfileOperand>,
    sketch: &Sketch,
    resolution: &SketchProfileResolution<'_>,
) -> Option<HashSet<SketchEntityId>> {
    if let Some(operand) = operand.filter(|operand| operand.planar_region_selection().is_some()) {
        return region_members::exterior_curves(
            native_stream(&group.id)?,
            operand,
            sketch,
            resolution.paths.curve_identities,
            resolution.paths.sketch_entities,
        );
    }
    let (named_in, named) = named_curves(group, resolution)?;
    (named_in == sketch.id).then(|| {
        named
            .into_iter()
            .filter(|curve| {
                resolution
                    .paths
                    .sketch_entities
                    .iter()
                    .any(|entity| entity.id() == curve && !entity.construction)
            })
            .collect()
    })
}
