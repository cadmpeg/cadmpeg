// SPDX-License-Identifier: Apache-2.0
//! Combine, align, move, modify and remove-body projection.

use crate::design::feature_project::matrix_axis_angle;
use crate::design::feature_project::single_operand_group;
use crate::ids::native_stream;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_ir::math::Vector3;

pub(in crate::design) fn project_combine(
    scope: &DesignParameterScope,
    native_scope: &str,
) -> Option<cadmpeg_ir::features::FeatureDefinition> {
    use crate::records::feature::combine::DesignCombineDestination;
    use cadmpeg_ir::features::operation_settings::CombineDestination;
    use cadmpeg_ir::features::selections::BodySelection;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

    let operation = scope.combine_operation()?;
    let selection = |record_index| {
        format!(
            "{}{}{}",
            native_scope,
            ":design-record#",
            u64::from(record_index)
        )
    };
    let target = BodySelection::Native(selection(operation.target_record_index));
    let tools = if operation.tools.additional.is_empty() {
        BodySelection::Native(selection(operation.tools.first.record_index))
    } else {
        let mut selected = Vec::new();
        for tool in operation.tools.iter() {
            selected.push(selection(tool.record_index));
        }
        BodySelection::NativeSet(
            cadmpeg_ir::features::selections::NativeSelections::try_from(selected).ok()?,
        )
    };
    let operands = cadmpeg_ir::features::CombineOperands::new(target, tools).ok()?;
    Some(FeatureDefinition::Operation(FeatureOperation::Combine {
        operands,
        op: operation.operation,
        keep_tools: operation.keep_tools,

        destination: match operation.destination {
            DesignCombineDestination::TargetComponent => CombineDestination::TargetComponent,
            DesignCombineDestination::NewComponent { .. } => CombineDestination::NewComponent,
        },
    }))
}

pub(super) fn project_align(
    scope: &DesignParameterScope,
    groups: &[DesignConstructionOperandGroup],
) -> Option<cadmpeg_ir::features::FeatureDefinition> {
    let envelope = scope.align_envelope()?;
    let operation = envelope.motion.as_ref()?;
    let stream = native_stream(&scope.id);
    let mut matching = groups.iter().filter(|group| {
        stream.is_some()
            && native_stream(&group.id) == stream
            && group.scope_record_index == scope.record_index
            && group.scope_reference_ordinal == 0
            && group.record_index == envelope.second_reference.value
            && group.role() == DesignOperandRole::BODIES_A
            && !group.members().is_empty()
    });
    let group = match (matching.next(), matching.next()) {
        (Some(group), None) => Some(group),
        _ => None,
    };
    move_body(
        operation,
        group.map_or(
            cadmpeg_ir::features::selections::BodySelection::Unresolved,
            |group| cadmpeg_ir::features::selections::BodySelection::Native(group.id.clone()),
        ),
    )
}

pub(super) fn project_move(
    scope: &DesignParameterScope,
    groups: &[DesignConstructionOperandGroup],
) -> Option<cadmpeg_ir::features::FeatureDefinition> {
    use cadmpeg_ir::features::selections::BodySelection;

    let operation = scope.move_operation()?;
    let group = single_operand_group(groups, scope, DesignOperandRole::BODIES_A)?;
    let definition = move_body(operation, BodySelection::Native(group.id.clone()))?;
    Some(definition)
}

pub(super) fn move_body(
    operation: &crate::records::feature::direct_face::DesignMoveOperation,
    bodies: cadmpeg_ir::features::selections::BodySelection,
) -> Option<cadmpeg_ir::features::FeatureDefinition> {
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

    if !operation.preserves_orientation() {
        return None;
    }
    Some(FeatureDefinition::Operation(FeatureOperation::MoveBody {
        bodies,
        translation: cadmpeg_ir::features::geometry::FiniteVector3::new(Vector3::new(
            operation.transform[0][3] * 10.0,
            operation.transform[1][3] * 10.0,
            operation.transform[2][3] * 10.0,
        ))?,
        rotation: matrix_axis_angle(operation.transform.as_ref()),
        copies: 0,
    }))
}

pub(in crate::design) fn project_modify(
    scope: &DesignParameterScope,
    groups: &[DesignConstructionOperandGroup],
) -> Option<cadmpeg_ir::features::FeatureDefinition> {
    use cadmpeg_ir::features::selections::BodySelection;

    let operation = scope.modify_operation()?;
    let stream = native_stream(&scope.id)?;
    let body_group = |record_index: u32| {
        groups.iter().find(|group| {
            native_stream(&group.id) == Some(stream)
                && group.scope_record_index == scope.record_index
                && group.record_index == record_index
                && group.role() == DesignOperandRole::BODIES_A
                && group.members().len() == 1
        })
    };
    let selected = operation
        .body_group_record_indices
        .iter()
        .map(|record_index| body_group(*record_index).map(|group| group.id.clone()))
        .collect::<Option<Vec<_>>>()?;
    let bodies = match selected.as_slice() {
        [group] => BodySelection::Native(group.clone()),
        _ => BodySelection::NativeSet(
            cadmpeg_ir::features::selections::NativeSelections::try_from(selected.clone()).ok()?,
        ),
    };
    move_body(&operation.motion, bodies)
}

pub(in crate::design) fn project_remove_body(
    scope: &DesignParameterScope,
    groups: &[DesignConstructionOperandGroup],
) -> Option<cadmpeg_ir::features::FeatureDefinition> {
    use cadmpeg_ir::features::operation_settings::BodyRetentionMode;
    use cadmpeg_ir::features::selections::BodySelection;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

    let group = single_operand_group(groups, scope, DesignOperandRole::BODIES_A)?;
    Some(FeatureDefinition::Operation(FeatureOperation::DeleteBody {
        bodies: BodySelection::Native(group.id.clone()),
        mode: BodyRetentionMode::DeleteSelected,
    }))
}
