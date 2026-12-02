use super::{merge_edge_selections, native_stream, unique_feature_match, ProjectInputs};
use crate::design::edge_resolve::arena::resolved_edge_flange_group;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::sheet_metal::{DesignBendPosition, DesignSheetMetalHeightDatum};
use crate::records::parameters::{DesignParameter, DesignParameterOwner};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::sheet_metal::{SheetMetalEdgeFlangeConstruction, SheetMetalFlangeOffset};
use cadmpeg_ir::features::sheet_metal_forms::{
    SheetMetalBendPosition, SheetMetalFlangeHeight, SheetMetalFlangeWidth, SheetMetalHeightDatum,
};
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
use cadmpeg_ir::scalar::{Angle, Length, NonNegativeLength, PositiveLength};
use cadmpeg_ir::{
    features::selections::{EdgeSelection, SelectionReference},
    members::NonEmptyMembers,
};

mod legacy_inputs;

fn role_owner(scope: &DesignParameterScope, kind: &str, inputs: &ProjectInputs<'_>) -> Option<u32> {
    let stream = native_stream(&scope.id)?;
    let owners = inputs
        .owners
        .iter()
        .filter(|owner| {
            native_stream(owner.id()) == Some(stream)
                && owner.scope_record_index() == scope.record_index
                && inputs.native.iter().any(|parameter| {
                    native_stream(&parameter.id) == Some(stream)
                        && parameter.record_index == owner.parameter_record_index()
                        && parameter.source_kind() == kind
                })
        })
        .map(DesignParameterOwner::record_index);
    let backlinks = inputs
        .native
        .iter()
        .filter(|parameter| {
            native_stream(&parameter.id) == Some(stream) && parameter.source_kind() == kind
        })
        .filter_map(DesignParameter::owner_record_index)
        .filter(|index| {
            scope
                .reference_members()
                .values()
                .any(|value| value == index)
                && !inputs.owners.iter().any(|owner| {
                    native_stream(owner.id()) == Some(stream) && owner.record_index() == *index
                })
        });
    let mut found = None;
    for index in owners.chain(backlinks) {
        if found.is_some_and(|previous| previous != index) {
            return None;
        }
        found = Some(index);
    }
    found
}

fn scalar(
    scope: &DesignParameterScope,
    index: Option<u32>,
    kind: &str,
    inputs: &ProjectInputs<'_>,
) -> Option<f64> {
    let index = index?;
    let stream = native_stream(&scope.id)?;
    let mut owners = inputs.owners.iter().filter(|owner| {
        native_stream(owner.id()) == Some(stream)
            && owner.scope_record_index() == scope.record_index
            && owner.record_index() == index
    });
    let owner = owners.next();
    if owners.next().is_some() {
        return None;
    }
    let mut parameters = inputs.native.iter().filter(|parameter| {
        native_stream(&parameter.id) == Some(stream)
            && parameter.source_kind() == kind
            && match owner {
                Some(owner) => parameter.record_index == owner.parameter_record_index(),
                None => parameter.owner_record_index() == Some(index),
            }
    });
    let parameter = parameters.next();
    if parameters.next().is_some() {
        return None;
    }
    let angular = kind == "FlangeAngle";
    let value = if let Some(parameter) = parameter {
        parameter.evaluated_value().get()
    } else {
        let owner = owner?;
        if inputs.native.iter().any(|parameter| {
            native_stream(&parameter.id) == Some(stream)
                && parameter.record_index == owner.parameter_record_index()
        }) {
            return None;
        }
        owner.evaluated_value().get()
    };
    let value = value * if angular { 1.0 } else { 10.0 };
    value.is_finite().then_some(value)
}

fn boundary(
    scope: &DesignParameterScope,
    index: Option<u32>,
    inputs: &ProjectInputs<'_>,
) -> Option<SelectionReference> {
    let group = index.and_then(|index| {
        unique_feature_match(inputs.construction_groups.iter().filter(|group| {
            native_stream(&group.id) == native_stream(&scope.id)
                && group.scope_record_index == scope.record_index
                && group.record_index == index
        }))
    });
    SelectionReference::new(group.map_or_else(|| scope.id.clone(), |group| group.id.clone())).ok()
}

pub(super) fn project(
    scope: &DesignParameterScope,
    inputs: &ProjectInputs<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<FeatureDefinition, CodecError> {
    let mut explicit_radii = inputs.native.iter().filter(|parameter| {
        native_stream(&parameter.id) == native_stream(&scope.id)
            && parameter.source_kind() == "BendRadius"
            && parameter.owner_record_index().is_some_and(|index| {
                scope
                    .reference_members()
                    .values()
                    .any(|value| *value == index)
            })
    });
    let explicit_radius = explicit_radii.next();
    let preferred_radius = if explicit_radii.next().is_none() {
        explicit_radius
            .and_then(|parameter| {
                scalar(scope, parameter.owner_record_index(), "BendRadius", inputs)
            })
            .and_then(NonNegativeLength::new)
    } else {
        None
    };
    if let Some(mut definition) =
        crate::design::feature_project::sheet_metal::project_edge_flange(scope, inputs, ctx)?
    {
        if let (
            Some(radius),
            FeatureDefinition::Operation(FeatureOperation::SheetMetalEdgeFlange(construction)),
        ) = (preferred_radius, &mut definition)
        {
            construction.bend_radius = Some(radius);
        }
        return Ok(definition);
    }
    let reference = scope.edge_flange_construction();
    let legacy = scope.edge_flange_operation();
    let mut construction = SheetMetalEdgeFlangeConstruction::default();
    let position = reference
        .and_then(|value| value.bend_position.as_ref())
        .map(|value| DesignBendPosition::from_code(value.value))
        .or_else(|| legacy.map(|value| value.bend_position));
    construction.bend_position = match position {
        Some(DesignBendPosition::Outside) => Some(SheetMetalBendPosition::Outside),
        Some(DesignBendPosition::Inside) => Some(SheetMetalBendPosition::Inside),
        Some(DesignBendPosition::Adjacent) => Some(SheetMetalBendPosition::Adjacent),
        Some(DesignBendPosition::TangentToSide) => Some(SheetMetalBendPosition::TangentToSide),
        _ => None,
    };
    let datum = reference
        .and_then(|value| value.height_datum.as_ref())
        .map(|value| DesignSheetMetalHeightDatum::from_code(value.value))
        .or_else(|| legacy.map(|value| value.height_datum));
    construction.height_datum = match datum {
        Some(DesignSheetMetalHeightDatum::InnerFaces) => Some(SheetMetalHeightDatum::InnerFaces),
        Some(DesignSheetMetalHeightDatum::OuterFaces) => Some(SheetMetalHeightDatum::OuterFaces),
        _ => None,
    };
    let height_owner = reference
        .and_then(|value| value.height_owner.as_ref())
        .map(|value| value.value)
        .or_else(|| legacy.map(|value| value.height_owner_record_index))
        .or_else(|| role_owner(scope, "FlangeHeight", inputs));
    let angle_owner = reference
        .and_then(|value| value.angle_owner.as_ref())
        .map(|value| value.value)
        .or_else(|| legacy.map(|value| value.angle_owner_record_index))
        .or_else(|| role_owner(scope, "FlangeAngle", inputs));
    construction.height = if legacy.is_some() {
        legacy_inputs::height(scope, inputs)
    } else {
        scalar(scope, height_owner, "FlangeHeight", inputs)
            .and_then(PositiveLength::new)
            .map(SheetMetalFlangeHeight::Distance)
    };
    construction.angle = scalar(scope, angle_owner, "FlangeAngle", inputs).and_then(Angle::new);
    construction.bend_radius = preferred_radius;
    if construction.bend_radius.is_none() {
        construction.bend_radius = reference
            .and_then(|value| value.radius_control.as_ref())
            .map(|value| value.value.get())
            .or_else(|| legacy.map(|value| value.bend_radius.get()))
            .and_then(|value| NonNegativeLength::new(value * 10.0));
    }
    let mut selections = Vec::new();
    let indices: Vec<_> = match reference {
        Some(value) => value
            .edges
            .iter()
            .map(|edge| edge.group.as_ref().map(|group| group.value))
            .collect(),
        None => legacy
            .map(|value| {
                value
                    .selection
                    .shape()
                    .edges()
                    .map(|edge| Some(edge.group_record_index.get()))
                    .collect()
            })
            .unwrap_or_default(),
    };
    for index in indices {
        let group = index.and_then(|index| {
            unique_feature_match(inputs.construction_groups.iter().filter(|group| {
                native_stream(&group.id) == native_stream(&scope.id)
                    && group.scope_record_index == scope.record_index
                    && group.record_index == index
                    && group.role()
                        == crate::records::topology::extrude_selection::DesignOperandRole::BODIES_B
            }))
        });
        let selection = match group {
            Some(group) => resolved_edge_flange_group(
                group,
                inputs.construction_groups,
                inputs.edge_operands,
                inputs.edge_identity_operands,
                scope.previous_history_state_id(),
                &crate::ids::neutral_feature_id(scope),
                ctx,
            )?,
            None => EdgeSelection::Native(scope.id.clone()),
        };
        selections.push(selection);
    }
    construction.edges = match selections.len() {
        0 => None,
        1 => selections.pop(),
        _ => Some(merge_edge_selections(scope, &selections)),
    };
    if let Some(reference) = reference {
        if reference.edges.iter().any(|edge| {
            edge.wrapper_member_count
                .as_ref()
                .is_some_and(|count| count.value == 5)
        }) {
            let mut offsets = ctx.alloc_filled(
                reference.edges.len(),
                SheetMetalFlangeOffset::default(),
                "projecting EdgeFlange offsets",
            )?;
            for (row, edge) in offsets.iter_mut().zip(&reference.edges) {
                row.first = scalar(
                    scope,
                    edge.first_owner.as_ref().map(|value| value.value),
                    "EdgeOffset_1",
                    inputs,
                )
                .and_then(Length::new);
                row.second = scalar(
                    scope,
                    edge.second_owner.as_ref().map(|value| value.value),
                    "EdgeOffset_2",
                    inputs,
                )
                .and_then(Length::new);
                row.first_reference = boundary(
                    scope,
                    edge.first_boundary.as_ref().map(|value| value.value),
                    inputs,
                );
                row.second_reference = boundary(
                    scope,
                    edge.second_boundary.as_ref().map(|value| value.value),
                    inputs,
                );
            }
            construction.width = NonEmptyMembers::try_from(offsets)
                .ok()
                .map(|offsets| SheetMetalFlangeWidth::TwoOffsetsPerEdge { offsets });
        } else if !reference.edges.is_empty() {
            construction.width = Some(SheetMetalFlangeWidth::FullEdge);
        }
    }
    if reference.is_none() {
        construction.width = legacy_inputs::width(scope, inputs, ctx)?;
    }
    Ok(FeatureDefinition::Operation(
        FeatureOperation::SheetMetalEdgeFlange(construction),
    ))
}

#[cfg(test)]
mod tests;
