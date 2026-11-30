// SPDX-License-Identifier: Apache-2.0
//! The body or body-face target of a one-sided to-object `Revolve`.

use super::unique_feature_match;
use crate::design::decode::meta::{OriginClassification, OriginEntity};
use crate::design::face_resolve::{resolved_body_recipe_selection, resolved_historical_face_group};
use crate::ids::native_stream;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::topology::body_recipe::DesignBodyRecipeOperand;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::entity_selection::DesignEntitySelectionOperand;
use crate::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::features::extents::{AngularTermination, PlaneTargetSource};
use cadmpeg_ir::features::geometry::FeatureSupportPlaneFrame;
use cadmpeg_ir::features::revolve::{
    PartialRevolveConstruction, RevolveConstruction, RevolveExtent,
};
use cadmpeg_ir::features::selections::FaceSelection;
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

/// Scope records a one-sided `Revolve` target can name.
pub(super) struct RevolveTargetInputs<'a> {
    pub(super) scope: &'a DesignParameterScope,
    pub(super) scopes: &'a [DesignParameterScope],
    pub(super) construction_groups: &'a [DesignConstructionOperandGroup],
    pub(super) entity_selection_operands: &'a [DesignEntitySelectionOperand],
    pub(super) face_operands: &'a [DesignFaceOperand],
    pub(super) body_recipe_operands: &'a [DesignBodyRecipeOperand],
    pub(super) histories: &'a [crate::history_records::AsmHistory],
    pub(super) design_types: &'a [crate::records::entity_header::SegmentType],
    pub(super) component_naming_spaces: &'a [crate::records::recipes::DesignComponentNamingSpace],
}

/// Replace the native target group of a projected one-sided `Revolve` with
/// what it selects: every face of a body-recipe target in the feature's
/// input state, the one face of a face-recipe target, or the plane of a
/// `WorkPlane` or origin-plane entity selection. A face recipe that resolves
/// several faces keeps the native group.
pub(super) fn bind_revolve_shape_target(
    definition: &mut FeatureDefinition,
    inputs: &RevolveTargetInputs<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let RevolveTargetInputs {
        scope,
        construction_groups,
        face_operands,
        body_recipe_operands,
        histories,
        ..
    } = *inputs;
    let FeatureDefinition::Operation(FeatureOperation::Revolve { construction, .. }) = definition
    else {
        return;
    };
    let (RevolveConstruction::Resolved {
        extent: RevolveExtent::OneSided { termination },
        ..
    }
    | RevolveConstruction::Unresolved(PartialRevolveConstruction::Axis {
        extent: Some(RevolveExtent::OneSided { termination }),
        ..
    })) = construction
    else {
        return;
    };
    let AngularTermination::ToShape {
        target: FaceSelection::Native(native),
    } = termination
    else {
        return;
    };
    let stream = native_stream(&scope.id);
    let Some(group) = unique_feature_match(construction_groups.iter().filter(|group| {
        group.id == *native
            && group.scope_record_index == scope.record_index
            && native_stream(&group.id) == stream
    })) else {
        return;
    };
    if let Some(target) = resolved_body_recipe_selection(scope, group, body_recipe_operands) {
        *termination = AngularTermination::ToShape { target };
    } else if let Some((plane, work_plane)) = selected_target_plane(inputs, group) {
        let Some(native) = cadmpeg_core::text::NonBlankString::new(native.clone()) else {
            return;
        };
        let source = work_plane.map(|work_plane| {
            losses.push(
                crate::loss::F3dLossCode::FeatureRevolvePlaneWorkPlaneAssumed.note(format!(
                    "Revolve scope {} reads its target plane from WorkPlane scope {}, the record after its plane selection identity (DR-400).",
                    scope.id, work_plane.id
                )),
            );
            PlaneTargetSource::WorkPlane
        });
        *termination = AngularTermination::ToPlane {
            plane,
            native,
            source,
        };
    } else if let Some(face) = resolved_historical_face_group(
        scope,
        crate::history::history_states::effective_scope_previous_history_state_id(scope, histories),
        group,
        face_operands,
    )
    .filter(|face| matches!(face, FaceSelection::Historical { faces, .. } if faces.len() == 1))
    {
        *termination = AngularTermination::ToFace { face, offset: None };
    }
}

/// Return the frame of the plane a target group's sole entity selection
/// names in a Design stream that binds one component: the `WorkPlane` scope
/// at the next record, returned with the frame, or an origin plane. The
/// `WorkPlane` reading requires an identity that the Design type table rules
/// out as an origin entity. A group with a face-recipe member names no
/// plane.
fn selected_target_plane<'a>(
    inputs: &RevolveTargetInputs<'a>,
    group: &DesignConstructionOperandGroup,
) -> Option<(FeatureSupportPlaneFrame, Option<&'a DesignParameterScope>)> {
    let RevolveTargetInputs {
        scope,
        scopes,
        entity_selection_operands,
        face_operands,
        design_types,
        component_naming_spaces,
        ..
    } = *inputs;
    if !crate::design::feature_project::draft::scope_stream_has_one_component(
        scope,
        component_naming_spaces,
    ) {
        return None;
    }
    let stream = native_stream(&scope.id);
    if face_operands.iter().any(|operand| {
        native_stream(&operand.id) == stream
            && operand.scope_record_index == scope.record_index
            && operand.group_record_index() == Some(group.record_index)
    }) {
        return None;
    }
    match (
        crate::design::feature_project::draft::selected_work_plane(
            scope,
            group,
            entity_selection_operands,
            scopes,
        ),
        super::selected_origin_class(scope, group, entity_selection_operands, design_types)?,
    ) {
        (Some(work_plane), OriginClassification::NotOrigin) => {
            let frame = crate::design::datum::Frame::from(work_plane.work_plane_transform()?)
                .support_plane()?;
            Some((frame, Some(work_plane)))
        }
        (_, OriginClassification::Origin(OriginEntity::Plane(ordinal))) => {
            let frame = crate::history::selection::design_geometry_origin_plane_frame(ordinal)?;
            Some((frame, None))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
