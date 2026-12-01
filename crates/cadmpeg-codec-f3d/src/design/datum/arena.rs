// SPDX-License-Identifier: Apache-2.0
//! The datums of a Design as the features of the model arena.

use super::axis;
use super::Frame;
use crate::design::feature_project::work_plane_recipe_state_id;
use crate::ids;
use crate::ids::native_stream;
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use crate::records::feature::work_geometry::{
    DesignWorkPointConstruction, DesignWorkPointInput, DesignWorkPointInputCarrier,
    DesignWorkPointRuleForm,
};
use crate::records::parameters::DesignParameter;
use crate::records::topology::edge_identity::DesignEdgeOperand;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::datums::{
    DatumAxisDraft, DatumPlaneReference, DatumPointConstruction, SketchPointSelection,
};
use cadmpeg_ir::features::geometry::{
    FeatureCoordinateFrame, FeatureDatumPlaneFrame, FeatureSupportPlaneFrame, FeatureUnitPlaneFrame,
};
use cadmpeg_ir::features::selections::{EdgeSelection, VertexSelection};
use cadmpeg_ir::features::{FeatureDefinition, FeatureId, FeatureOperation, UnresolvedFamily};
use cadmpeg_ir::report::loss::LossNote;
use std::collections::HashMap;

pub(in crate::design) fn work_point_edge_operand<'a>(
    scope: &DesignParameterScope,
    input: &DesignWorkPointInput,
    edge_operands: &'a [DesignEdgeOperand],
) -> Option<&'a DesignEdgeOperand> {
    let DesignWorkPointInputCarrier::EdgeRecipe { operand_id } = input.carrier()? else {
        return None;
    };
    let stream = native_stream(&scope.id)?;
    let mut matching = edge_operands.iter().filter(|operand| {
        operand.id == *operand_id
            && native_stream(&operand.id) == Some(stream)
            && operand.scope_record_index == scope.record_index
            && operand.record_index() == input.record_index()
    });
    let operand = matching.next()?;
    matching.next().is_none().then_some(operand)
}

pub(in crate::design) fn work_point_input_history_state_id(
    scope: &DesignParameterScope,
    input: &DesignWorkPointInput,
    edge_operands: &[DesignEdgeOperand],
) -> Option<i64> {
    match input.carrier()? {
        DesignWorkPointInputCarrier::EdgeRecipe { .. } => {
            work_point_edge_operand(scope, input, edge_operands)?.recipe_state_id
        }
        DesignWorkPointInputCarrier::VertexRecipe { recipe } => {
            recipe.resolution.map(|resolution| resolution.state_id)
        }
        DesignWorkPointInputCarrier::WorkPlane { .. }
        | DesignWorkPointInputCarrier::SketchPoint { .. } => None,
    }
}

pub(crate) fn work_point_recipe_state_id(
    scope: &DesignParameterScope,
    edge_operands: &[DesignEdgeOperand],
) -> Option<i64> {
    let construction = scope.work_point_construction()?;
    let mut states = construction
        .rule
        .inputs()
        .iter()
        .filter_map(|input| work_point_input_history_state_id(scope, input, edge_operands));
    let state = states.next()?;
    states.all(|candidate| candidate == state).then_some(state)
}

fn work_point_construction(
    scope: &DesignParameterScope,
    construction: &DesignWorkPointConstruction,
    operands: PointOperands<'_>,
) -> Option<DatumPointConstruction> {
    let stream = native_stream(&scope.id)?;
    let edge = |input: &DesignWorkPointInput| -> Option<EdgeSelection> {
        let operand = work_point_edge_operand(scope, input, operands.edges)?;
        let Some((state_id, edge_slot)) = operand
            .recipe_state_id
            .zip(crate::design::edge_resolve::resolved_edge_operand(operand))
        else {
            return Some(EdgeSelection::Native(operand.id.clone()));
        };
        let feature_id = crate::ids::neutral_feature_id(scope);
        let prefix = crate::ids::feature_input_prefix(&feature_id, state_id);
        Some(
            match EdgeSelection::historical(
                crate::ids::feature_input_topology_id(&feature_id, state_id),
                vec![crate::ids::history_input_edge_id(&prefix, edge_slot)],
                operand.id.clone(),
            ) {
                Ok(selection) => selection,
                Err(_) => EdgeSelection::Native(operand.id.clone()),
            },
        )
    };
    let plane = |input: &DesignWorkPointInput| -> Option<DatumPlaneReference> {
        let Some(DesignWorkPointInputCarrier::WorkPlane { selection }) = input.carrier() else {
            return None;
        };
        operands
            .scopes
            .get(&(stream, selection.work_plane_scope_record_index))
            .map(|feature| DatumPlaneReference::Feature {
                feature: feature.clone(),
            })
    };

    let vertex = |input: &DesignWorkPointInput| -> Option<VertexSelection> {
        let Some(DesignWorkPointInputCarrier::VertexRecipe { recipe }) = input.carrier() else {
            return None;
        };
        if recipe.record_index() != input.record_index() {
            return None;
        }
        let vertex = match recipe.resolution {
            None => VertexSelection::native(recipe.recipe_id.clone())
                .unwrap_or(VertexSelection::Unresolved),
            Some(resolution) => {
                let state_id = resolution.state_id;
                let vertex_slot = resolution.vertex_slot();
                let feature_id = crate::ids::neutral_feature_id(scope);
                let prefix = crate::ids::feature_input_prefix(&feature_id, state_id);
                VertexSelection::historical(
                    crate::ids::feature_input_topology_id(&feature_id, state_id),
                    crate::ids::history_input_vertex_id(&prefix, vertex_slot),
                    recipe.recipe_id.clone(),
                )
                .unwrap_or(VertexSelection::Unresolved)
            }
        };
        Some(vertex)
    };

    Some(match construction.rule.form() {
        DesignWorkPointRuleForm::CircleCenter { input } => {
            DatumPointConstruction::CircleCenter { edge: edge(input)? }
        }
        DesignWorkPointRuleForm::TwoEdgeIntersection { inputs } => {
            DatumPointConstruction::TwoEdgeIntersection {
                edges: [edge(&inputs[0])?, edge(&inputs[1])?],
            }
        }
        DesignWorkPointRuleForm::ThreePlaneIntersection { inputs } => {
            DatumPointConstruction::ThreePlaneIntersection {
                planes: Box::new([plane(&inputs[0])?, plane(&inputs[1])?, plane(&inputs[2])?]),
            }
        }
        DesignWorkPointRuleForm::Vertex { input } => DatumPointConstruction::Vertex {
            vertex: vertex(input)?,
        },
        DesignWorkPointRuleForm::Native {
            reference_type: 1,
            inputs,
        } => {
            let [input] = inputs.as_slice() else {
                return None;
            };
            DatumPointConstruction::Vertex {
                vertex: vertex(input)?,
            }
        }
        DesignWorkPointRuleForm::EdgePlaneIntersection { inputs } => {
            DatumPointConstruction::EdgePlaneIntersection {
                edge: edge(&inputs[0])?,
                plane: plane(&inputs[1])?,
            }
        }
        DesignWorkPointRuleForm::DistanceOnEdge { input } => {
            let mut distances = operands
                .parameters
                .iter()
                .map(|(_, parameter)| *parameter)
                .filter(|parameter| parameter.source_kind() == "PathDistance");
            let distance = distances.next()?;
            if distances.next().is_some()
                || !(0.0..=1.0).contains(&distance.evaluated_value().get())
            {
                return None;
            }
            DatumPointConstruction::DistanceOnEdge {
                edge: edge(input)?,
                fraction: cadmpeg_ir::scalar::Fraction::new(distance.evaluated_value().get())?,
            }
        }
        DesignWorkPointRuleForm::Native { .. } => return None,
    })
}

impl Frame {
    pub(in crate::design) fn support_plane(self) -> Option<FeatureSupportPlaneFrame> {
        FeatureSupportPlaneFrame::new(self.origin, self.z, self.x)
    }
}

/// The records that the references of a work point name.
#[derive(Clone, Copy)]
pub(in crate::design) struct PointOperands<'a> {
    pub(in crate::design) parameters: &'a [(u32, &'a DesignParameter)],
    pub(in crate::design) edges: &'a [DesignEdgeOperand],
    pub(in crate::design) scopes: &'a HashMap<(&'a str, u32), FeatureId>,
}

/// The datum that `scope` stores, absent where it stores none that the arena
/// can hold.
pub(in crate::design) fn definition(
    ctx: &DecodeContext<'_>,
    scope: &DesignParameterScope,
    operands: PointOperands<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<FeatureDefinition>, CodecError> {
    Ok(match scope.payload() {
        DesignScopePayload::JointOrigin(Some(stored)) => Frame::from(stored.joint_origin_transform)
            .coordinate_system()
            .and_then(|value| {
                let plane =
                    FeatureUnitPlaneFrame::from_parts(value.origin, value.x_axis, value.y_axis)?;
                let frame = FeatureCoordinateFrame::from_parts(plane, value.z_axis)?;
                Some(FeatureDefinition::Operation(
                    FeatureOperation::DatumCoordinateSystem { frame },
                ))
            }),
        DesignScopePayload::WorkPlane(Some(stored)) => {
            Some(work_plane(scope, stored.work_plane_transform.into()))
        }
        DesignScopePayload::WorkAxis(_) => {
            let axis = axis::read(ctx, scope, losses)?;
            let draft = DatumAxisDraft {
                inputs: axis.inputs,
                origin: axis.line.as_ref().map(|line| line.origin),
                direction: axis.line.map(|line| line.direction.into()),
                native_options: axis.native_options,
                ..DatumAxisDraft::default()
            };
            let operation = draft.into_operation().map_err(CodecError::malformed)?;
            Some(FeatureDefinition::Operation(operation))
        }
        DesignScopePayload::WorkPoint(Some(stored)) => super::position(stored).map(|position| {
            FeatureDefinition::Operation(FeatureOperation::DatumPoint {
                position,
                construction: work_point_construction(scope, stored, operands).map(Box::new),
            })
        }),
        _ => None,
    })
}

fn work_plane(scope: &DesignParameterScope, frame: Frame) -> FeatureDefinition {
    let Some(frame) = FeatureDatumPlaneFrame::new(frame.origin, frame.z, frame.x) else {
        return FeatureDefinition::Operation(FeatureOperation::Unresolved {
            family: UnresolvedFamily::DatumPlane,
        });
    };
    let Some(construction) = scope.work_plane_construction() else {
        return FeatureDefinition::Operation(FeatureOperation::DatumPlane { frame });
    };
    let Some(state_id) = work_plane_recipe_state_id(scope) else {
        return FeatureDefinition::Operation(FeatureOperation::Unresolved {
            family: UnresolvedFamily::DatumPlane,
        });
    };
    let feature_id = crate::ids::neutral_feature_id(scope);
    let prefix = crate::ids::feature_input_prefix(&feature_id, state_id);
    let vertex = |recipe: &crate::records::feature::work_geometry::DesignVertexRecipe|
        -> Option<VertexSelection> {
            let resolution = recipe.resolution?;
            let native = recipe.recipe_id.clone();
            let selection = VertexSelection::historical(
                crate::ids::feature_input_topology_id(&feature_id, state_id),
                crate::ids::history_input_vertex_id(&prefix, resolution.vertex_slot()),
                native,
            )
            .unwrap_or(VertexSelection::Unresolved);
            Some(selection)
    };
    let [first, second, third] = construction.inputs();
    let (Some(first), Some(second), Some(third)) = (vertex(first), vertex(second), vertex(third))
    else {
        return FeatureDefinition::Operation(FeatureOperation::Unresolved {
            family: UnresolvedFamily::DatumPlane,
        });
    };
    let Ok(points) = cadmpeg_ir::features::profiles::ThreePointSelection::try_from(Box::new([
        first, second, third,
    ])) else {
        return FeatureDefinition::Operation(FeatureOperation::Unresolved {
            family: UnresolvedFamily::DatumPlane,
        });
    };
    FeatureDefinition::Operation(FeatureOperation::DatumThreePointPlane { frame, points })
}

/// Bind `WorkPoint` inputs that select a sketch point after the sketch arenas
/// have been projected. The Design selection identifies a native point record;
/// the neutral point identity depends on whether that record belongs to a
/// planar or model-space sketch.
pub(crate) fn bind_work_point_sketch_point_constructions(
    features: &mut [cadmpeg_ir::features::Feature],
    scopes: &[DesignParameterScope],
    sketch_entities: &[crate::design::sketches::SketchEntity],
    spatial_sketch_entities: &[crate::design::sketches::SpatialSketchEntity],
) {
    for feature in features.iter_mut() {
        feature.evaluation.edit(|definition, _| 'feature_edit: {
            let Some(scope) = feature
                .native_ref
                .as_deref()
                .and_then(|native_ref| scopes.iter().find(|scope| scope.id == native_ref))
            else {
                break 'feature_edit;
            };
            let FeatureDefinition::Operation(FeatureOperation::DatumPoint { construction, .. }) =
                definition
            else {
                break 'feature_edit;
            };
            if construction.is_some() {
                break 'feature_edit;
            }
            let Some(point) = scope.work_point_construction() else {
                break 'feature_edit;
            };
            let DesignWorkPointRuleForm::Vertex { input } = point.rule.form() else {
                break 'feature_edit;
            };
            let Some(carrier) = input.carrier() else {
                break 'feature_edit;
            };
            let record_index = input.record_index();
            let DesignWorkPointInputCarrier::SketchPoint { selection } = carrier else {
                break 'feature_edit;
            };
            let stream = native_stream(&scope.id).unwrap_or(ids::DEFAULT_STREAM);
            if let Some(entity) = sketch_entities.iter().find(|entity| {
                entity.native_ref.as_deref() == Some(selection.point_native_id.as_str())
            }) {
                let native = format!("{}{}{}", stream, ":design-record#", u64::from(record_index));
                *construction = Some(Box::new(DatumPointConstruction::SketchPoint {
                    point: SketchPointSelection::Planar {
                        sketch: entity.sketch.clone(),
                        point: entity.id().clone(),
                        native,
                    },
                }));
            } else if let Some(entity) = spatial_sketch_entities.iter().find(|entity| {
                entity.native_ref.as_deref() == Some(selection.point_native_id.as_str())
            }) {
                let native = format!("{}{}{}", stream, ":design-record#", u64::from(record_index));
                *construction = Some(Box::new(DatumPointConstruction::SketchPoint {
                    point: SketchPointSelection::Spatial {
                        sketch: entity.sketch.clone(),
                        point: entity.id().clone(),
                        native,
                    },
                }));
            }
        });
    }
}

#[cfg(test)]
mod tests;
