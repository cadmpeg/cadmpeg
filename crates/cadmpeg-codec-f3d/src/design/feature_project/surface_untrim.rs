// SPDX-License-Identifier: Apache-2.0
use crate::design::face_resolve::{resolved_body_recipe_selection, resolved_historical_face_group};
use crate::ids::native_stream;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::surface_ops::DesignSurfaceUntrimLoops;
use crate::records::topology::{
    body_recipe::DesignBodyRecipeOperand, construction::DesignConstructionOperandGroup,
    face::DesignFaceOperand,
};
use cadmpeg_ir::features::selections::{EdgeSelection, FaceSelection};
use cadmpeg_ir::features::surfaces::UntrimLoops;
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

fn scope_group<'a>(
    scope: &DesignParameterScope,
    groups: &'a [DesignConstructionOperandGroup],
    record_index: u32,
) -> Option<&'a DesignConstructionOperandGroup> {
    let stream = native_stream(&scope.id)?;
    let mut matching = groups.iter().filter(|group| {
        native_stream(&group.id) == Some(stream)
            && group.scope_record_index == scope.record_index
            && group.record_index == record_index
    });
    let (Some(group), None) = (matching.next(), matching.next()) else {
        return None;
    };
    (group.role() == crate::records::topology::extrude_selection::DesignOperandRole::ROLE_0X9
        && !group.members().is_empty())
    .then_some(group)
}

pub(super) fn project_surface_untrim(
    scope: &DesignParameterScope,
    construction_groups: &[DesignConstructionOperandGroup],
    face_operands: &[DesignFaceOperand],
    body_recipe_operands: &[DesignBodyRecipeOperand],
) -> FeatureDefinition {
    let Some(operation) = scope.surface_untrim_operation() else {
        return FeatureDefinition::Operation(FeatureOperation::untrim_surface(
            FaceSelection::Native(scope.id.clone()),
        ));
    };
    let faces = match scope_group(
        scope,
        construction_groups,
        operation.face_group_record_index,
    ) {
        Some(group) => resolved_historical_face_group(
            scope,
            scope.previous_history_state_id(),
            group,
            face_operands,
        )
        .or_else(|| resolved_body_recipe_selection(scope, group, body_recipe_operands))
        .unwrap_or_else(|| FaceSelection::Native(group.id.clone())),
        None => FaceSelection::Native(scope.id.clone()),
    };
    let loops = match operation.loops {
        DesignSurfaceUntrimLoops::All => UntrimLoops::All {},
        DesignSurfaceUntrimLoops::Internal => UntrimLoops::Internal {},
        DesignSurfaceUntrimLoops::External => UntrimLoops::External {},
        DesignSurfaceUntrimLoops::Manual => UntrimLoops::Selected {
            edges: match operation.loop_group_record_indices.as_slice() {
                [loop_group] => scope_group(scope, construction_groups, *loop_group)
                    .map(|group| EdgeSelection::Native(group.id.clone())),
                _ => None,
            }
            .unwrap_or_else(|| EdgeSelection::Native(scope.id.clone())),
        },
    };
    let extension = operation
        .extension
        .and_then(|value| cadmpeg_ir::scalar::Length::new(value.get() * 10.0));
    FeatureDefinition::Operation(FeatureOperation::UntrimSurface {
        faces,
        loops,
        extension,
    })
}
