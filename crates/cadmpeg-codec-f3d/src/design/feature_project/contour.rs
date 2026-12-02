use super::{native_stream, ProjectInputs};
use crate::design::parameters::{design_length, design_length_unit, DESIGN_LENGTH_TO_MILLIMETRE};
use crate::records::{feature::scope::DesignParameterScope, parameters::DesignParameter};
use cadmpeg_ir::features::extents::{ExtrudeExtent, ExtrudeSide, LinearTermination};
use cadmpeg_ir::features::profiles::PlanarProfileRef;
use cadmpeg_ir::features::sheet_metal::{
    SheetMetalContourFlangeConstruction, SheetMetalContourThicknessSide,
};
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
use cadmpeg_ir::scalar::{Length, NonNegativeLength, NonZeroLength, PositiveLength};

fn parameter_length(parameter: &DesignParameter) -> Option<Length> {
    let known_unit = parameter
        .unit()
        .is_some_and(|unit| design_length_unit(unit.value.as_str()));
    if known_unit {
        design_length(parameter)
    } else {
        Length::new(parameter.evaluated_value().get() * DESIGN_LENGTH_TO_MILLIMETRE)
    }
}

pub(super) fn project(
    scope: &DesignParameterScope,
    parameters: &[(u32, &DesignParameter)],
    inputs: &ProjectInputs<'_>,
) -> FeatureDefinition {
    let mut construction = SheetMetalContourFlangeConstruction {
        profile: Some(PlanarProfileRef::Native(scope.id.clone())),
        side: Some(SheetMetalContourThicknessSide::Left),
        ..Default::default()
    };
    let operation = scope.contour_flange_operation();
    if let Some(operation) = operation {
        construction.direction = operation
            .travel
            .as_ref()
            .map(|travel| travel.direction.value);
        if let Some(rule) = &operation.rule {
            construction.thickness =
                PositiveLength::new(rule.thickness.value.get() * DESIGN_LENGTH_TO_MILLIMETRE);
            construction.inside_radius =
                NonNegativeLength::new(rule.first_value.value.get() * DESIGN_LENGTH_TO_MILLIMETRE);
            construction.neutral_factor = Some(rule.material_scalar.value);
        }
        if construction.thickness.is_none() && operation.inline_thickness.is_some() {
            construction.thickness = operation.inline_thickness.as_ref().and_then(|thickness| {
                PositiveLength::new(thickness.value.get() * DESIGN_LENGTH_TO_MILLIMETRE)
            });
        }
    }
    let wanted_owner = operation
        .and_then(|value| value.travel.as_ref())
        .map(|travel| travel.owner.value);
    let stream = native_stream(&scope.id);
    let matches_owner = |parameter: &DesignParameter| {
        wanted_owner.is_none_or(|wanted| {
            parameter.owner_record_index() == Some(wanted)
                || inputs.owners.iter().any(|owner| {
                    owner.record_index() == wanted
                        && owner.scope_record_index() == scope.record_index
                        && native_stream(owner.id()) == stream
                        && owner.parameter_record_index() == parameter.record_index
                })
        })
    };
    let mut candidates: Vec<_> = parameters
        .iter()
        .map(|(_, parameter)| *parameter)
        .filter(|parameter| parameter.source_kind() == "AlongDistance" && matches_owner(parameter))
        .collect();
    if let Some(owner) = wanted_owner {
        for parameter in inputs.native.iter().filter(|parameter| {
            parameter.source_kind() == "AlongDistance"
                && native_stream(&parameter.id) == stream
                && parameter.owner_record_index() == Some(owner)
        }) {
            if !candidates
                .iter()
                .any(|candidate| candidate.record_index == parameter.record_index)
            {
                candidates.push(parameter);
            }
        }
    }
    let distance = match candidates.as_slice() {
        [parameter] => parameter_length(parameter),
        [] => {
            let mut owners = inputs.owners.iter().filter(|owner| {
                Some(owner.record_index()) == wanted_owner
                    && owner.scope_record_index() == scope.record_index
                    && native_stream(owner.id()) == stream
                    && !inputs.native.iter().any(|parameter| {
                        parameter.record_index == owner.parameter_record_index()
                            && native_stream(&parameter.id) == stream
                    })
            });
            let first = owners.next();
            if owners.next().is_none() {
                first.and_then(|owner| {
                    Length::new(owner.evaluated_value().get() * DESIGN_LENGTH_TO_MILLIMETRE)
                })
            } else {
                None
            }
        }
        _ => None,
    };
    if let Some(length) = distance.and_then(|value| NonZeroLength::new(value.get())) {
        construction.extent = Some(ExtrudeExtent::OneSided {
            side: ExtrudeSide {
                termination: LinearTermination::Blind { length },
                draft: None,
            },
        });
    }
    let mut radii = parameters.iter().filter_map(|(_, parameter)| {
        if parameter.source_kind() != "BendRadius" {
            return None;
        }
        NonNegativeLength::new(parameter_length(parameter)?.get())
    });
    if let Some(radius) = radii.next() {
        construction.inside_radius = Some(radius);
    }
    FeatureDefinition::Operation(FeatureOperation::SheetMetalContourFlange { construction })
}

#[cfg(test)]
mod tests;
