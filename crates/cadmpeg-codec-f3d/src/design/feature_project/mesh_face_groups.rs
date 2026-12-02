use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::parameters::DesignParameter;
use cadmpeg_ir::features::mesh::{
    MeshFaceGroupGenerationSettings, MeshFaceGroupMethod, MeshSelection,
};
use cadmpeg_ir::features::selections::{NativeSelections, SelectionReference};
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
use cadmpeg_ir::scalar::{Angle, Fraction, NonNegativeLength};

pub(super) fn project(
    scope: &DesignParameterScope,
    parameters: &[(u32, &DesignParameter)],
) -> FeatureDefinition {
    let construction = scope.mesh_face_groups();
    let mut members = None;
    if let Some(value) = construction {
        if let Some(count) = &value.group_count {
            let values = value
                .groups
                .iter()
                .map(|group| group.value.clone())
                .collect::<Vec<_>>();
            if usize::try_from(count.value).ok() == Some(values.len()) {
                members = NativeSelections::try_from(values).ok();
            }
        }
    }
    let source = match SelectionReference::try_from(scope.id.clone()) {
        Ok(native) => MeshSelection::Native { native, members },
        Err(_) => MeshSelection::Unresolved {
            feature: crate::ids::neutral_feature_id(scope),
        },
    };
    if scope.kind() == DesignFeatureKind::CombineFaceGroups {
        return FeatureDefinition::Operation(FeatureOperation::MeshCombineFaceGroups { source });
    }
    let method = match construction
        .and_then(|value| value.method_code.as_ref())
        .map(|field| field.value)
    {
        Some(code @ (0 | 1)) => Some(if code == 0 {
            MeshFaceGroupMethod::Fast
        } else {
            MeshFaceGroupMethod::Accurate
        }),
        _ => None,
    };
    let mut settings = MeshFaceGroupGenerationSettings {
        method,
        ..Default::default()
    };
    let is_referenced = |parameter: &DesignParameter| {
        parameter.owner_record_index().is_some_and(|owner| {
            scope
                .reference_members()
                .values()
                .any(|reference| *reference == owner)
        })
    };
    for (_, parameter) in parameters {
        let role = parameter.source_kind_str();
        let same_role = parameters
            .iter()
            .filter(|(_, candidate)| {
                candidate.source_kind_str() == role && is_referenced(candidate)
            })
            .count();
        let reciprocal = is_referenced(parameter);
        let unit = parameter.unit().map(|field| field.value.as_str());
        let value = parameter.evaluated_value().get();
        if same_role != 1 || !reciprocal {
            continue;
        }
        match role {
            "Angle Threshold" if unit.is_some_and(crate::design::parameters::design_angle_unit) => {
                settings.angle_threshold = Angle::new(value);
            }
            "Boundary Tolerance"
                if unit.is_some_and(crate::design::parameters::design_length_unit) =>
            {
                settings.boundary_tolerance = NonNegativeLength::new(
                    value * crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE,
                );
            }
            "Minimum Face Group Size" if unit.is_none() => {
                settings.minimum_area_fraction = Fraction::new(value);
            }
            _ => {}
        }
    }
    FeatureDefinition::Operation(FeatureOperation::MeshGenerateFaceGroups { source, settings })
}

#[cfg(test)]
mod tests;
