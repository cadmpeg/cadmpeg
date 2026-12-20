// SPDX-License-Identifier: Apache-2.0
//! Section constraint reconciliation, incidence, and dimension emission.

use crate::decode::sketch::axis::SectionAxis;

use crate::decode::sketch::equations_scalar::SectionScalarVariable;
use crate::feature::definitions::SolverSubtable;

use super::super::feature_history::dimensions::{
    feature_relation_table_complete, resolved_feature_dimension_parameter,
};
#[cfg(test)]
use super::super::sketch::coordinates::resolved_section_coordinates;
use super::super::sketch::coordinates::{
    saved_section_coordinate_witnesses, section_linear_distance_coordinate,
};
use super::super::sketch::equations_coordinate::{
    approximately_equal, section_equation_function_six_distance_rows,
    section_equation_point_on_line_constraint_rows, section_equation_radius_dimensions,
    section_equation_unsigned_coordinate_distance_rows,
};
use super::super::sketch::equations_scalar::{
    section_equation_function_five_scalar_equality_rows,
    section_equation_function_forty_three_axis_distance_rows,
    section_equation_function_forty_two_midpoint_coordinate_rows,
    section_equation_function_sixteen_angle_difference_rows,
    section_equation_function_thirty_one_point_coordinate_rows,
    section_equation_radial_constraint_rows,
};
use super::super::sketch::radii::section_radius_relation_arc;
use super::super::sketch::skamp::{section_segment_rows, unique_decoded_section_segment};
use super::super::sketch_ids::{sketch_constraint_id, sketch_entity_id};
use crate::decode::section::relation::{
    LocusPair, SameCoordinate, SectionLocus, SectionRelation, SectionRelationKind,
};
use crate::decode::sketch_transfer::identity::{
    opaque_section_segment_identity_suffix, section_entity_external_ids,
    section_segment_identity_suffix, unique_section_segment_external_ids,
};
use crate::decode::sketch_transfer::loci::{
    section_point_locus, section_skamp_active, section_skamp_locus,
};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::{
    design::ids::ParameterId,
    scalar::{Angle, Length},
};
use std::collections::{BTreeMap, BTreeSet};

const EPS_POLAR_ZERO: f64 = 1.0e-12;

fn collect_constraint_candidates<I, T>(candidates: I) -> Result<Vec<T>, cadmpeg_core::CodecError>
where
    I: IntoIterator<Item = Result<Option<T>, cadmpeg_core::CodecError>>,
{
    let mut collected = Vec::new();
    for candidate in candidates {
        if let Some(candidate) = candidate? {
            collected.push(candidate);
        }
    }
    Ok(collected)
}

fn equation_constraint(
    sketch: &SketchId,
    equation_id: u32,
    definition: SectionRelationKind,
    active: bool,
    offset: usize,
) -> Option<(SectionRelation, usize)> {
    let id = sketch_constraint_id(sketch, format_args!("equation:{equation_id}"))?;
    Some((SectionRelation::new(id, definition, Some(active))?, offset))
}

pub(in super::super) fn section_segment_verhor_definition(
    segment: &crate::feature::definitions::FeatureSegment,
    entity: SketchEntityId,
) -> Option<SectionRelationKind> {
    let verhor = segment.vertical_horizontal?;
    Some(match (segment.kind, verhor) {
        (crate::feature::definitions::FeatureSegmentKind::Line(_), 0) => {
            SectionRelationKind::Vertical { entity }
        }
        (crate::feature::definitions::FeatureSegmentKind::Line(_), 1) => {
            SectionRelationKind::Horizontal { entity }
        }
        _ => native_section_segment_verhor_definition(entity),
    })
}

pub(super) fn native_section_segment_verhor_definition(
    entity: SketchEntityId,
) -> SectionRelationKind {
    SectionRelationKind::Native {
        native_kind: cadmpeg_core::nonblank_literal!("creo:segtab:verhor"),
        entities: vec![entity],
        parameter: None,
        indexed: true,
    }
}

pub(in super::super) fn reconcile_constraint_entity_references(
    definition: &mut SectionRelationKind,
    emitted: &BTreeSet<SketchEntityId>,
) -> bool {
    if let SectionRelationKind::Native { entities, .. } = definition {
        entities.retain(|entity| emitted.contains(entity));
        return true;
    }
    definition
        .loci()
        .iter()
        .all(|locus| emitted.contains(locus.entity()))
        && definition
            .entities()
            .iter()
            .all(|entity| emitted.contains(*entity))
}

pub(in super::super) fn reconcile_constraint_parameter_reference(
    definition: &mut SectionRelationKind,
    emitted: &BTreeSet<ParameterId>,
) -> bool {
    if let Some(parameter) = definition.optional_parameter() {
        if parameter
            .as_ref()
            .is_some_and(|parameter| !emitted.contains(parameter))
        {
            *parameter = None;
        }
        return true;
    }
    definition
        .required_parameter()
        .is_none_or(|parameter| emitted.contains(parameter))
}

pub(in super::super) fn joined_relation_incidence(
    definition: &crate::feature::definitions::FeatureDefinition,
    relation_id: u32,
) -> Option<&crate::feature::definitions::FeatureSkamp> {
    let Some(relations) = &definition.relations else {
        return None;
    };
    if !relations
        .triples
        .as_ref()
        .is_none_or(SolverSubtable::is_complete)
        || !relations
            .skamps
            .as_ref()
            .is_none_or(SolverSubtable::is_complete)
    {
        return None;
    }
    let incidence_id = crate::decode::uniqueness::exactly_one(
        relations
            .triples()
            .iter()
            .filter(|triple| triple.relation_id == Some(relation_id))
            .filter_map(|triple| triple.skamp_id),
    )?;
    crate::decode::uniqueness::exactly_one(
        relations
            .skamps()
            .iter()
            .filter(|skamp| skamp.id == incidence_id),
    )
}

pub(in super::super) fn section_solver_relation_is_disabled(
    definition: &crate::feature::definitions::FeatureDefinition,
    relation_id: u32,
) -> bool {
    let Some(relations) = definition
        .relations
        .as_ref()
        .filter(|relations| feature_relation_table_complete(relations))
    else {
        return false;
    };
    if relations
        .rows
        .iter()
        .filter(|relation| relation.relation_id == relation_id)
        .count()
        != 1
    {
        return false;
    }
    joined_relation_incidence(definition, relation_id)
        .is_some_and(|incidence| !section_skamp_active(incidence.status))
}

pub(in super::super) fn section_solver_equation_is_disabled(
    definition: &crate::feature::definitions::FeatureDefinition,
    equation_id: u32,
) -> bool {
    let Some(relations) = &definition.relations else {
        return false;
    };
    if !relations
        .triples
        .as_ref()
        .is_none_or(SolverSubtable::is_complete)
        || !relations
            .skamps
            .as_ref()
            .is_none_or(SolverSubtable::is_complete)
    {
        return false;
    }
    let incidence_id = crate::decode::uniqueness::exactly_one(
        relations
            .triples()
            .iter()
            .filter(|triple| triple.equation_id == Some(equation_id))
            .filter_map(|triple| triple.skamp_id),
    );
    let Some(incidence_id) = incidence_id else {
        return false;
    };
    let incidence = crate::decode::uniqueness::exactly_one(
        relations
            .skamps()
            .iter()
            .filter(|skamp| skamp.id == incidence_id),
    );
    let Some(incidence) = incidence else {
        return false;
    };
    !section_skamp_active(incidence.status)
}

pub(in super::super) fn relation_incidence(
    definition: &crate::feature::definitions::FeatureDefinition,
    relation_id: u32,
) -> Option<&crate::feature::definitions::FeatureSkamp> {
    let incidence = joined_relation_incidence(definition, relation_id)?;
    section_skamp_active(incidence.status).then_some(incidence)
}

pub(in super::super) fn relation_incidence_entities(
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
    relation_id: u32,
) -> Vec<SketchEntityId> {
    let Some(incidence) = relation_incidence(definition, relation_id) else {
        return Vec::new();
    };
    let mut entities = Vec::new();
    for item in &incidence.items {
        if let Some(entity) = sketch_entity_id(sketch, item.entity_id) {
            entities.push(entity);
        }
    }
    entities
}

pub(in super::super) fn joined_relation_incidence_entities(
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
    relation_id: u32,
) -> Vec<SketchEntityId> {
    let Some(incidence) = joined_relation_incidence(definition, relation_id) else {
        return Vec::new();
    };
    let mut entities = Vec::new();
    for item in &incidence.items {
        if let Some(entity) = sketch_entity_id(sketch, item.entity_id) {
            entities.push(entity);
        }
    }
    entities
}

fn relation_incidence_loci(
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
    relation_id: u32,
) -> Option<[SectionLocus; 2]> {
    let incidence = relation_incidence(definition, relation_id)?;
    let [first, second] = incidence.items.as_slice() else {
        return None;
    };
    Some([
        section_skamp_locus(definition, sketch, first)?,
        section_skamp_locus(definition, sketch, second)?,
    ])
}

fn section_angular_entities(
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
    segments: &[&crate::feature::definitions::FeatureSegment],
    vectors: [[Option<u32>; 4]; 3],
    known_entities: &BTreeSet<u32>,
) -> Option<[SketchEntityId; 2]> {
    let [Some(first_internal), Some(second_internal), None, Some(1)] = vectors[0] else {
        return None;
    };
    let order_table = definition.order_table.as_ref()?;
    let external_id = |internal_id| {
        let external_id = order_table.external_id(internal_id)?;
        let matching_segments = segments
            .iter()
            .filter(|segment| {
                segment.external_id == external_id
                    && matches!(
                        segment.kind,
                        crate::feature::definitions::FeatureSegmentKind::Line(_)
                    )
            })
            .count();
        (known_entities.contains(&external_id) && matching_segments == 1).then_some(external_id)
    };
    let [first, second] = [first_internal, second_internal].map(external_id);
    let [Some(first), Some(second)] = [first, second] else {
        return None;
    };
    if first == second {
        return None;
    }
    let first = sketch_entity_id(sketch, first)?;
    let second = sketch_entity_id(sketch, second)?;
    Some([first, second])
}

fn native_section_segment_radius_definition(
    entity: SketchEntityId,
    field: &str,
) -> Result<SectionRelationKind, cadmpeg_core::CodecError> {
    Ok(SectionRelationKind::Native {
        native_kind: cadmpeg_core::text::NonBlankString::new(format!("creo:segtab:{field}"))
            .ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("radius native kind must not be empty")
            })?,
        entities: vec![entity],
        parameter: None,
        indexed: true,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SegmentRadiusField {
    Primary,
    Secondary,
}

impl SegmentRadiusField {
    const fn key(self) -> &'static str {
        match self {
            Self::Primary => "radius",
            Self::Secondary => "radius2",
        }
    }
}

struct SectionSegmentRadiusBinding {
    suffix: String,
    field: SegmentRadiusField,
    offset: usize,
    typed_circle: Option<(u32, ParameterId)>,
}

fn section_segment_radius_bindings(
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
) -> Result<Vec<SectionSegmentRadiusBinding>, cadmpeg_core::CodecError> {
    let unique_segment_ids = unique_section_segment_external_ids(definition);
    let mut bindings = Vec::new();
    let Some(segments) = definition.segments.as_ref() else {
        return Ok(bindings);
    };
    for segment in segments.rows.ordinary() {
        if segment.radius_ref.is_none() && segment.radius2_ref.is_none() {
            continue;
        }
        let suffix = section_segment_identity_suffix(&unique_segment_ids, segment);
        for (field, ordinal) in [
            (SegmentRadiusField::Primary, segment.radius_ref),
            (SegmentRadiusField::Secondary, segment.radius2_ref),
        ] {
            if ordinal.is_none() {
                continue;
            }
            bindings.push(SectionSegmentRadiusBinding {
                suffix: suffix.clone(),
                field,
                offset: segment.offset,
                typed_circle: None,
            });
        }
    }
    for segment in segments.rows.circles() {
        let suffix = if unique_segment_ids.contains(&segment.external_id) {
            format!("{}", segment.external_id)
        } else {
            format!("circle:offset:{}", segment.offset)
        };
        let typed_circle = if unique_segment_ids.contains(&segment.external_id) {
            match (
                usize::try_from(segment.radius_ref).ok(),
                definition.dimensions.as_ref(),
            ) {
                (Some(ordinal), Some(dimensions)) => {
                    resolved_feature_dimension_parameter(sketch, dimensions, ordinal)?
                        .map(|(dimension, parameter)| (dimension.dimension_type, parameter))
                }
                _ => None,
            }
        } else {
            None
        };
        bindings.push(SectionSegmentRadiusBinding {
            suffix,
            field: SegmentRadiusField::Primary,
            offset: segment.offset,
            typed_circle,
        });
    }
    for segment in segments.rows.opaque() {
        if segment.radius_ref.is_none() && segment.radius2_ref.is_none() {
            continue;
        }
        let suffix = opaque_section_segment_identity_suffix(&unique_segment_ids, segment);
        for (field, ordinal) in [
            (SegmentRadiusField::Primary, segment.radius_ref),
            (SegmentRadiusField::Secondary, segment.radius2_ref),
        ] {
            if ordinal.is_none() {
                continue;
            }
            bindings.push(SectionSegmentRadiusBinding {
                suffix: suffix.clone(),
                field,
                offset: segment.offset,
                typed_circle: None,
            });
        }
    }
    Ok(bindings)
}

fn section_segment_radius_constraint(
    binding: SectionSegmentRadiusBinding,
    sketch: &SketchId,
) -> Result<Option<(SectionRelation, usize)>, cadmpeg_core::CodecError> {
    let Some(entity) = sketch_entity_id(sketch, &binding.suffix) else {
        return Ok(None);
    };
    let (definition, kind) = match binding.typed_circle {
        Some((dimension_type, parameter)) if matches!(dimension_type, 3 | 4) => (
            circular_dimension_constraint(entity, parameter, dimension_type),
            if dimension_type == 4 {
                "diameter"
            } else {
                "radius"
            },
        ),
        _ => (
            native_section_segment_radius_definition(entity, binding.field.key())?,
            if binding.field == SegmentRadiusField::Secondary {
                "segtab-radius2"
            } else {
                "segtab-radius"
            },
        ),
    };
    let Some(id) = sketch_constraint_id(sketch, format_args!("{kind}:{}", binding.suffix)) else {
        return Ok(None);
    };
    Ok(SectionRelation::new(id, definition, None).map(|constraint| (constraint, binding.offset)))
}

pub(in super::super) fn section_segment_radius_constraints(
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
) -> Result<Vec<(SectionRelation, usize)>, cadmpeg_core::CodecError> {
    let mut constraints = Vec::new();
    for binding in section_segment_radius_bindings(definition, sketch)? {
        if let Some(constraint) = section_segment_radius_constraint(binding, sketch)? {
            constraints.push(constraint);
        }
    }
    Ok(constraints)
}

pub(in super::super) fn section_segment_radius_constraints_for_emitted(
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
    emitted: &BTreeSet<SketchEntityId>,
    available_parameters: &BTreeSet<ParameterId>,
) -> Result<Vec<(SectionRelation, usize)>, cadmpeg_core::CodecError> {
    let bindings = section_segment_radius_bindings(definition, sketch)?;
    let mut constraints = Vec::new();
    for ((mut constraint, offset), binding) in
        section_segment_radius_constraints(definition, sketch)?
            .into_iter()
            .zip(bindings)
    {
        let reconciled = reconcile_section_segment_radius_constraint(
            &mut constraint.kind,
            sketch,
            &binding,
            emitted,
            available_parameters,
        )? && constraint.kind.is_stated();
        if reconciled {
            constraints.push((constraint, offset));
        }
    }
    Ok(constraints)
}

fn reconcile_section_segment_radius_constraint(
    constraint_definition: &mut SectionRelationKind,
    sketch: &SketchId,
    binding: &SectionSegmentRadiusBinding,
    emitted: &BTreeSet<SketchEntityId>,
    available_parameters: &BTreeSet<ParameterId>,
) -> Result<bool, cadmpeg_core::CodecError> {
    let entity_reconciled = reconcile_constraint_entity_references(constraint_definition, emitted);
    let parameter_reconciled =
        reconcile_constraint_parameter_reference(constraint_definition, available_parameters);
    if entity_reconciled && parameter_reconciled {
        return Ok(true);
    }
    let Some(entity) = sketch_entity_id(sketch, &binding.suffix) else {
        return Ok(false);
    };
    let native_definition = native_section_segment_radius_definition(entity, binding.field.key())?;
    *constraint_definition = native_definition;
    Ok(
        reconcile_constraint_entity_references(constraint_definition, emitted)
            && reconcile_constraint_parameter_reference(
                constraint_definition,
                available_parameters,
            ),
    )
}

pub(in super::super) fn section_equation_radius_dimension_constraints(
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
) -> Result<Vec<(SectionRelation, usize)>, cadmpeg_core::CodecError> {
    let Some(segments) = definition.segments.as_ref() else {
        return Ok(Vec::new());
    };
    let Some(dimensions) = definition.dimensions.as_ref() else {
        return Ok(Vec::new());
    };
    let unique_segment_ids = unique_section_segment_external_ids(definition);
    let mut entities_by_radius = BTreeMap::<u32, Vec<u32>>::new();
    for segment in segments.rows.ordinary().filter(|segment| {
        matches!(
            segment.kind,
            crate::feature::definitions::FeatureSegmentKind::Arc(_)
        ) && unique_segment_ids.contains(&segment.external_id)
    }) {
        if let Some(radius) = segment.radius_ref {
            let entities = entities_by_radius.entry(radius).or_default();
            entities.push(segment.external_id);
        }
    }
    for segment in segments
        .rows
        .circles()
        .filter(|segment| unique_segment_ids.contains(&segment.external_id))
    {
        let entities = entities_by_radius.entry(segment.radius_ref).or_default();
        entities.push(segment.external_id);
    }

    let mut constraints = Vec::new();
    for equation in section_equation_radius_dimensions(definition) {
        let Ok(ordinal) = usize::try_from(equation.scalar.1) else {
            continue;
        };
        let Some((dimension, parameter)) =
            resolved_feature_dimension_parameter(sketch, dimensions, ordinal)?
        else {
            continue;
        };
        let Some(dimension_value) = dimension
            .value
            .resolved()
            .filter(|value| value.is_finite() && *value > 0.0)
        else {
            continue;
        };
        if dimension.dimension_type != 3
            || !(FiniteReal::new(dimension_value))
                .zip(FiniteReal::new(equation.value.get()))
                .is_some_and(|(first, second)| approximately_equal(first, second))
        {
            continue;
        }
        let Some(entities) = entities_by_radius.get(&equation.radius) else {
            continue;
        };
        for &external_id in entities {
            let Some(entity) = sketch_entity_id(sketch, external_id) else {
                continue;
            };
            let Some(id) = sketch_constraint_id(
                sketch,
                format_args!("equation:{}:radius:{}", equation.equation_id, external_id),
            ) else {
                continue;
            };
            let parameter = parameter.clone();
            let Some(constraint) = SectionRelation::new(
                id,
                SectionRelationKind::Radius { entity, parameter },
                Some(equation.active),
            ) else {
                continue;
            };
            constraints.push((constraint, equation.offset));
        }
    }
    Ok(constraints)
}

pub(in super::super) fn section_equation_equal_distance_constraints(
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
) -> Result<Vec<(SectionRelation, usize)>, cadmpeg_core::CodecError> {
    let ambiguous_point_ids = definition
        .variables
        .as_ref()
        .filter(|variables| variables.is_complete())
        .map(|variables| variables.reconciled_points().ambiguous)
        .unwrap_or_default();
    collect_constraint_candidates(
        super::super::sketch::equations_coordinate::section_equation_equal_length_constraint_rows(
            definition,
            &ambiguous_point_ids,
        )
        .into_iter()
        .map(|equation| {
            let Some(first_start) = section_point_locus(definition, sketch, equation.first[0])
            else {
                return Ok(None);
            };
            let Some(first_end) = section_point_locus(definition, sketch, equation.first[1]) else {
                return Ok(None);
            };
            let Some(second_start) = section_point_locus(definition, sketch, equation.second[0])
            else {
                return Ok(None);
            };
            let Some(second_end) = section_point_locus(definition, sketch, equation.second[1])
            else {
                return Ok(None);
            };
            let first = LocusPair {
                first: first_start,
                second: first_end,
            };
            let second = LocusPair {
                first: second_start,
                second: second_end,
            };
            Ok(equation_constraint(
                sketch,
                equation.equation_id,
                SectionRelationKind::EqualDistance { first, second },
                equation.active,
                equation.offset,
            ))
        }),
    )
}

fn section_equation_radius_dimension_parameters(
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
) -> Result<BTreeMap<SectionScalarVariable, Option<(ParameterId, f64)>>, cadmpeg_core::CodecError> {
    let mut dimension_parameters =
        BTreeMap::<SectionScalarVariable, Option<(ParameterId, f64)>>::new();
    let Some(dimensions) = definition.dimensions.as_ref() else {
        return Ok(dimension_parameters);
    };
    for equation in section_equation_radius_dimensions(definition) {
        let Some(ordinal) = usize::try_from(equation.scalar.1).ok() else {
            continue;
        };
        let Some((dimension, parameter)) =
            resolved_feature_dimension_parameter(sketch, dimensions, ordinal)?
        else {
            continue;
        };
        let Some(dimension_value) = dimension.value.resolved() else {
            continue;
        };
        if dimension.dimension_type != 3
            || !dimension_value.is_finite()
            || dimension_value <= 0.0
            || !(FiniteReal::new(dimension_value))
                .zip(FiniteReal::new(equation.value.get()))
                .is_some_and(|(first, second)| approximately_equal(first, second))
        {
            continue;
        }
        let candidate = (parameter, dimension_value);
        for variable in [equation.radius_variable, equation.scalar] {
            if let Some(slot) = dimension_parameters.get_mut(&variable) {
                if slot.as_ref() != Some(&candidate) {
                    *slot = None;
                }
            } else {
                let copied_parameter = candidate.0.clone();
                dimension_parameters.insert(variable, Some((copied_parameter, candidate.1)));
            }
        }
    }
    Ok(dimension_parameters)
}

fn section_equation_dimension_parameter(
    parameters: &BTreeMap<SectionScalarVariable, Option<(ParameterId, f64)>>,
    variable: SectionScalarVariable,
    value: f64,
) -> Option<ParameterId> {
    let Some(Some((parameter, dimension_value))) = parameters.get(&variable) else {
        return None;
    };
    if (FiniteReal::new(*dimension_value))
        .zip(FiniteReal::new(value))
        .is_some_and(|(first, second)| approximately_equal(first, second))
    {
        Some(parameter.clone())
    } else {
        None
    }
}

#[cfg(test)]
pub(in super::super) fn section_equation_function_six_distance_constraints(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
) -> Result<Vec<(SectionRelation, usize)>, cadmpeg_core::CodecError> {
    section_equation_function_six_distance_constraints_resolved(
        &resolved_section_coordinates(ctx, definition)?,
        definition,
        sketch,
    )
}

pub(super) fn section_equation_function_six_distance_constraints_resolved(
    coordinates: &BTreeMap<u32, [Option<f64>; 2]>,
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
) -> Result<Vec<(SectionRelation, usize)>, cadmpeg_core::CodecError> {
    let ambiguous_point_ids = definition
        .variables
        .as_ref()
        .filter(|variables| variables.is_complete())
        .map(|variables| variables.reconciled_points().ambiguous)
        .unwrap_or_default();
    let dimension_parameters = section_equation_radius_dimension_parameters(definition, sketch)?;
    collect_constraint_candidates(
        section_equation_function_six_distance_rows(definition, coordinates, &ambiguous_point_ids)
            .into_iter()
            .map(|equation| {
                let Some(distance) = equation.constraint_distance() else {
                    return Ok(None);
                };
                let Some(first) = section_point_locus(definition, sketch, equation.first) else {
                    return Ok(None);
                };
                let Some(second) = section_point_locus(definition, sketch, equation.second) else {
                    return Ok(None);
                };
                let parameter = section_equation_dimension_parameter(
                    &dimension_parameters,
                    equation.radius,
                    distance.get(),
                );
                Ok(equation_constraint(
                    sketch,
                    equation.equation_id,
                    SectionRelationKind::DistanceLociValue {
                        first,
                        second,
                        distance: Length::from(distance),
                        parameter,
                    },
                    equation.active(),
                    equation.offset,
                ))
            }),
    )
}

#[cfg(test)]
pub(in super::super) fn section_equation_function_forty_two_midpoint_coordinate_constraints(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
) -> Result<Vec<(SectionRelation, usize)>, cadmpeg_core::CodecError> {
    section_equation_function_forty_two_midpoint_coordinate_constraints_resolved(
        &resolved_section_coordinates(ctx, definition)?,
        definition,
        sketch,
    )
}

pub(super) fn section_equation_function_forty_two_midpoint_coordinate_constraints_resolved(
    coordinates: &BTreeMap<u32, [Option<f64>; 2]>,
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
) -> Result<Vec<(SectionRelation, usize)>, cadmpeg_core::CodecError> {
    let ambiguous_point_ids = definition
        .variables
        .as_ref()
        .filter(|variables| variables.is_complete())
        .map(|variables| variables.reconciled_points().ambiguous)
        .unwrap_or_default();
    collect_constraint_candidates(
        section_equation_function_forty_two_midpoint_coordinate_rows(
            definition,
            coordinates,
            &ambiguous_point_ids,
        )
        .into_iter()
        .map(|equation| {
            let Some(value) = equation.value else {
                return Ok(None);
            };
            if !value.is_finite() {
                return Ok(None);
            }
            let Some(first) = section_point_locus(definition, sketch, equation.first) else {
                return Ok(None);
            };
            let Some(second) = section_point_locus(definition, sketch, equation.second) else {
                return Ok(None);
            };
            let axis = equation.coordinate;
            let Some(value) = Length::new(value) else {
                return Ok(None);
            };
            Ok(equation_constraint(
                sketch,
                equation.equation_id,
                SectionRelationKind::MidpointCoordinate {
                    first,
                    second,
                    axis,
                    value,
                },
                equation.active,
                equation.offset,
            ))
        }),
    )
}

#[cfg(test)]
pub(in super::super) fn section_equation_function_thirty_one_point_coordinate_constraints(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
) -> Result<Vec<(SectionRelation, usize)>, cadmpeg_core::CodecError> {
    section_equation_function_thirty_one_point_coordinate_constraints_resolved(
        &resolved_section_coordinates(ctx, definition)?,
        definition,
        sketch,
    )
}

pub(super) fn section_equation_function_thirty_one_point_coordinate_constraints_resolved(
    coordinates: &BTreeMap<u32, [Option<f64>; 2]>,
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
) -> Result<Vec<(SectionRelation, usize)>, cadmpeg_core::CodecError> {
    let ambiguous_point_ids = definition
        .variables
        .as_ref()
        .filter(|variables| variables.is_complete())
        .map(|variables| variables.reconciled_points().ambiguous)
        .unwrap_or_default();
    collect_constraint_candidates(
        section_equation_function_thirty_one_point_coordinate_rows(
            definition,
            coordinates,
            &ambiguous_point_ids,
        )
        .into_iter()
        .map(|equation| {
            let [u, v] = equation.values;
            let (Some(u), Some(v)) = (u, v) else {
                return Ok(None);
            };
            if !u.is_finite() || !v.is_finite() {
                return Ok(None);
            }
            let Some(point) = section_point_locus(definition, sketch, equation.point) else {
                return Ok(None);
            };
            let (Some(u), Some(v)) = (Length::new(u), Length::new(v)) else {
                return Ok(None);
            };
            Ok(equation_constraint(
                sketch,
                equation.equation_id,
                SectionRelationKind::PointCoordinateValues {
                    point,
                    values: [u, v],
                },
                equation.active,
                equation.offset,
            ))
        }),
    )
}

pub(super) fn section_equation_function_sixteen_angle_difference_constraints(
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
) -> Result<Vec<(SectionRelation, usize)>, cadmpeg_core::CodecError> {
    collect_constraint_candidates(
        section_equation_function_sixteen_angle_difference_rows(definition)
            .into_iter()
            .map(|equation| {
                let Some(value) = Angle::new(equation.value) else {
                    return Ok(None);
                };
                Ok(equation_constraint(
                    sketch,
                    equation.equation_id,
                    SectionRelationKind::AngleDifference {
                        first: equation.first.1,
                        second: equation.second.1,
                        difference: equation.difference.1,
                        value,
                    },
                    equation.active,
                    equation.offset,
                ))
            }),
    )
}

pub(super) fn section_equation_function_five_scalar_equality_constraints(
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
) -> Result<Vec<(SectionRelation, usize)>, cadmpeg_core::CodecError> {
    collect_constraint_candidates(
        section_equation_function_five_scalar_equality_rows(definition)
            .into_iter()
            .map(|equation| {
                Ok(equation_constraint(
                    sketch,
                    equation.equation_id,
                    SectionRelationKind::ScalarEquality {
                        first: equation.first.1,
                        second: equation.second.1,
                    },
                    true,
                    equation.offset,
                ))
            }),
    )
}

#[cfg(test)]
pub(in super::super) fn section_equation_polar_distance_constraints(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
) -> Result<Vec<(SectionRelation, usize)>, cadmpeg_core::CodecError> {
    section_equation_polar_distance_constraints_resolved(
        &resolved_section_coordinates(ctx, definition)?,
        definition,
        sketch,
    )
}

pub(super) fn section_equation_polar_distance_constraints_resolved(
    coordinates: &BTreeMap<u32, [Option<f64>; 2]>,
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
) -> Result<Vec<(SectionRelation, usize)>, cadmpeg_core::CodecError> {
    let ambiguous_point_ids = definition
        .variables
        .as_ref()
        .filter(|variables| variables.is_complete())
        .map(|variables| variables.reconciled_points().ambiguous)
        .unwrap_or_default();
    let dimension_parameters = section_equation_radius_dimension_parameters(definition, sketch)?;
    collect_constraint_candidates(
        section_equation_radial_constraint_rows(definition, coordinates, &ambiguous_point_ids)
            .into_iter()
            .map(|equation| {
                let Some(distance) = equation.radius_value else {
                    return Ok(None);
                };
                let angle = if distance.get() <= EPS_POLAR_ZERO {
                    None
                } else {
                    let Some(angle) = equation.angle_value else {
                        return Ok(None);
                    };
                    Some(angle)
                };
                let Some(first) = section_point_locus(definition, sketch, equation.first) else {
                    return Ok(None);
                };
                let Some(second) = section_point_locus(definition, sketch, equation.second) else {
                    return Ok(None);
                };
                let distance_parameter = section_equation_dimension_parameter(
                    &dimension_parameters,
                    equation.radius,
                    distance.get(),
                );
                Ok(equation_constraint(
                    sketch,
                    equation.equation_id,
                    SectionRelationKind::PolarDistance {
                        first,
                        second,
                        distance: distance.into(),
                        angle,
                        distance_parameter,
                    },
                    equation.active,
                    equation.offset,
                ))
            }),
    )
}

fn native_equation_nonblank(
    value: std::fmt::Arguments<'_>,
) -> Result<cadmpeg_core::text::NonBlankString, cadmpeg_core::CodecError> {
    cadmpeg_core::text::NonBlankString::new(std::fmt::format(value)).ok_or_else(|| {
        cadmpeg_core::CodecError::malformed("native equation text must not be blank")
    })
}

pub(in super::super) fn section_equation_native_constraints(
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
    typed_offsets: &BTreeSet<usize>,
) -> Result<Vec<(SectionRelation, usize)>, cadmpeg_core::CodecError> {
    let Some(table) =
        crate::feature::definitions::equation_table(&definition.body, 0, definition.body.len())
    else {
        return Ok(Vec::new());
    };
    let mut constraints = Vec::new();
    for equation in table.rows {
        if typed_offsets.contains(&equation.offset) {
            continue;
        }
        let active = !section_solver_equation_is_disabled(definition, equation.equation_id);
        let Some(id) =
            sketch_constraint_id(sketch, format_args!("equation:offset:{}", equation.offset))
        else {
            continue;
        };
        let Some(constraint) = SectionRelation::new(
            id,
            SectionRelationKind::Native {
                native_kind: native_equation_nonblank(format_args!(
                    "creo:equation:{}",
                    equation.function_id
                ))?,
                entities: Vec::new(),
                parameter: None,
                indexed: true,
            },
            Some(active),
        ) else {
            continue;
        };
        constraints.push((constraint, equation.offset));
    }
    Ok(constraints)
}

pub(in super::super) fn section_equation_same_coordinate_constraints(
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
) -> Result<Vec<(SectionRelation, usize)>, cadmpeg_core::CodecError> {
    let ambiguous_point_ids = definition
        .variables
        .as_ref()
        .filter(|variables| variables.is_complete())
        .map(|variables| variables.reconciled_points().ambiguous)
        .unwrap_or_default();
    let rows = super::super::sketch::equations_scalar::section_equation_coordinate_equality_rows(
        definition,
        &ambiguous_point_ids,
    );
    collect_constraint_candidates(
        rows.into_iter()
            .filter(|equation| matches!(equation.function_id, 2 | 10 | 13))
            .map(|equation| {
                let Some(first) = section_point_locus(definition, sketch, equation.first) else {
                    return Ok(None);
                };
                let Some(second) = section_point_locus(definition, sketch, equation.second) else {
                    return Ok(None);
                };
                let Ok(relation) = SameCoordinate::try_new(first, second, equation.axis) else {
                    return Ok(None);
                };
                Ok(equation_constraint(
                    sketch,
                    equation.equation_id,
                    SectionRelationKind::SameCoordinate { relation },
                    equation.active,
                    equation.offset,
                ))
            }),
    )
}

pub(in super::super) fn section_equation_point_on_line_constraints(
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
) -> Result<Vec<(SectionRelation, usize)>, cadmpeg_core::CodecError> {
    let ambiguous_point_ids = definition
        .variables
        .as_ref()
        .filter(|variables| variables.is_complete())
        .map(|variables| variables.reconciled_points().ambiguous)
        .unwrap_or_default();
    let unique_segment_ids = unique_section_segment_external_ids(definition);
    let segments = section_segment_rows(definition);
    collect_constraint_candidates(
        section_equation_point_on_line_constraint_rows(definition, &ambiguous_point_ids)
            .into_iter()
            .map(|equation| {
                let Some(point) = section_point_locus(definition, sketch, equation.target) else {
                    return Ok(None);
                };
                let Some(line_external_id) = crate::decode::uniqueness::exactly_one(
                    segments
                        .iter()
                        .filter(|segment| {
                            matches!(
                                segment.kind,
                                crate::feature::definitions::FeatureSegmentKind::Line(_)
                            ) && unique_segment_ids.contains(&segment.external_id)
                                && (segment.point_ids() == [equation.first, equation.second]
                                    || segment.point_ids() == [equation.second, equation.first])
                        })
                        .map(|segment| segment.external_id)
                        .chain(
                            definition
                                .segments
                                .iter()
                                .flat_map(|table| table.rows.reference_lines())
                                .filter(|segment| {
                                    unique_segment_ids.contains(&segment.external_id)
                                        && (segment.point_ids
                                            == [Some(equation.first), Some(equation.second)]
                                            || segment.point_ids
                                                == [Some(equation.second), Some(equation.first)])
                                })
                                .map(|segment| segment.external_id),
                        )
                        .chain(
                            definition
                                .segments
                                .iter()
                                .flat_map(|table| table.rows.centered_lines())
                                .filter(|segment| {
                                    unique_segment_ids.contains(&segment.external_id)
                                        && matches!(
                                            [equation.first, equation.second],
                                            [0, 1] | [1, 0]
                                        )
                                })
                                .map(|segment| segment.external_id),
                        ),
                ) else {
                    return Ok(None);
                };
                let Some(entity) = sketch_entity_id(sketch, line_external_id) else {
                    return Ok(None);
                };
                Ok(equation_constraint(
                    sketch,
                    equation.equation_id,
                    SectionRelationKind::PointOnObject { point, entity },
                    equation.active,
                    equation.offset,
                ))
            }),
    )
}

#[cfg(test)]
pub(in super::super) fn section_equation_axis_distance_constraints(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
) -> Result<Vec<(SectionRelation, usize)>, cadmpeg_core::CodecError> {
    section_equation_axis_distance_constraints_resolved(
        &resolved_section_coordinates(ctx, definition)?,
        definition,
        sketch,
    )
}

pub(super) fn section_equation_axis_distance_constraints_resolved(
    coordinates: &BTreeMap<u32, [Option<f64>; 2]>,
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
) -> Result<Vec<(SectionRelation, usize)>, cadmpeg_core::CodecError> {
    let Some(dimensions) = definition.dimensions.as_ref() else {
        return Ok(Vec::new());
    };
    let ambiguous_point_ids = definition
        .variables
        .as_ref()
        .filter(|variables| variables.is_complete())
        .map(|variables| variables.reconciled_points().ambiguous)
        .unwrap_or_default();
    collect_constraint_candidates(
        section_equation_function_forty_three_axis_distance_rows(
            definition,
            coordinates,
            &ambiguous_point_ids,
        )
        .into_iter()
        .map(|equation| {
            let Some(first) = section_point_locus(definition, sketch, equation.first) else {
                return Ok(None);
            };
            let Some(second) = section_point_locus(definition, sketch, equation.second) else {
                return Ok(None);
            };
            let Ok(ordinal) = usize::try_from(equation.scalar.1) else {
                return Ok(None);
            };
            let Some((dimension, parameter)) =
                resolved_feature_dimension_parameter(sketch, dimensions, ordinal)?
            else {
                return Ok(None);
            };
            let Some(dimension_value) =
                crate::decode::feature_history::dimensions::dimension_measurement_value(dimension)
            else {
                return Ok(None);
            };
            if !matches!(dimension.dimension_type, 1..=5)
                || !dimension_value.is_finite()
                || dimension_value < 0.0
                || !(FiniteReal::new(dimension_value))
                    .zip(FiniteReal::new(equation.value))
                    .is_some_and(|(first, second)| approximately_equal(first, second))
            {
                return Ok(None);
            }
            let definition = match equation.coordinate {
                SectionAxis::U => SectionRelationKind::HorizontalDistance {
                    first,
                    second,
                    parameter,
                },
                SectionAxis::V => SectionRelationKind::VerticalDistance {
                    first,
                    second,
                    parameter,
                },
            };
            Ok(equation_constraint(
                sketch,
                equation.equation_id,
                definition,
                equation.active,
                equation.offset,
            ))
        }),
    )
}

pub(in super::super) fn section_equation_unsigned_distance_constraints(
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
) -> Result<Vec<(SectionRelation, usize)>, cadmpeg_core::CodecError> {
    let Some(dimensions) = definition.dimensions.as_ref() else {
        return Ok(Vec::new());
    };
    let ambiguous_point_ids = definition
        .variables
        .as_ref()
        .filter(|variables| variables.is_complete())
        .map(|variables| variables.reconciled_points().ambiguous)
        .unwrap_or_default();
    collect_constraint_candidates(
        section_equation_unsigned_coordinate_distance_rows(definition, &ambiguous_point_ids)
            .into_iter()
            .map(|equation| {
                let Some(first) = section_point_locus(definition, sketch, equation.first) else {
                    return Ok(None);
                };
                let Some(second) = section_point_locus(definition, sketch, equation.second) else {
                    return Ok(None);
                };
                let Ok(ordinal) = usize::try_from(equation.scalar.1) else {
                    return Ok(None);
                };
                let Some((_, parameter)) =
                    resolved_feature_dimension_parameter(sketch, dimensions, ordinal)?
                else {
                    return Ok(None);
                };
                let definition = match equation.coordinate {
                    SectionAxis::U => SectionRelationKind::HorizontalDistance {
                        first,
                        second,
                        parameter,
                    },
                    SectionAxis::V => SectionRelationKind::VerticalDistance {
                        first,
                        second,
                        parameter,
                    },
                };
                Ok(equation_constraint(
                    sketch,
                    equation.equation_id,
                    definition,
                    equation.active,
                    equation.offset,
                ))
            }),
    )
}

fn circular_dimension_constraint(
    entity: SketchEntityId,
    parameter: ParameterId,
    dimension_type: u32,
) -> SectionRelationKind {
    if dimension_type == 4 {
        SectionRelationKind::Diameter { entity, parameter }
    } else {
        SectionRelationKind::Radius { entity, parameter }
    }
}

fn native_section_dimension_constraint_definition(
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
    relation: &crate::feature::definitions::FeatureRelation,
) -> Result<Option<SectionRelationKind>, cadmpeg_core::CodecError> {
    let native_kind = format!("creo:relation:{}", relation.relation_type);
    let native_kind = cadmpeg_core::text::NonBlankString::new(native_kind).ok_or_else(|| {
        cadmpeg_core::CodecError::malformed("native relation kind must not be empty")
    })?;
    let Some(relations) = definition.relations.as_ref() else {
        return Ok(Some(SectionRelationKind::Native {
            native_kind,
            entities: Vec::new(),
            parameter: None,
            indexed: false,
        }));
    };
    let unique_relation_id = feature_relation_table_complete(relations)
        && relations
            .rows
            .iter()
            .filter(|candidate| candidate.relation_id == relation.relation_id)
            .count()
            == 1;
    let parameter = match definition
        .dimensions
        .as_ref()
        .zip(usize::try_from(relation.dimension_id).ok())
    {
        Some((dimensions, ordinal)) => {
            resolved_feature_dimension_parameter(sketch, dimensions, ordinal)?
                .map(|(_, parameter)| parameter)
        }
        None => None,
    };
    let entities = if unique_relation_id {
        joined_relation_incidence_entities(definition, sketch, relation.relation_id)
    } else {
        Vec::new()
    };
    Ok(Some(SectionRelationKind::Native {
        native_kind,
        entities,
        parameter,
        indexed: unique_relation_id,
    }))
}

pub(super) fn reconcile_section_dimension_constraint(
    constraint_definition: &mut SectionRelationKind,
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
    relation: &crate::feature::definitions::FeatureRelation,
    emitted: &BTreeSet<SketchEntityId>,
    available_parameters: &BTreeSet<ParameterId>,
) -> Result<bool, cadmpeg_core::CodecError> {
    let entity_reconciled = reconcile_constraint_entity_references(constraint_definition, emitted);
    let parameter_reconciled =
        reconcile_constraint_parameter_reference(constraint_definition, available_parameters);
    if entity_reconciled && parameter_reconciled {
        return Ok(true);
    }
    let Some(native_definition) =
        native_section_dimension_constraint_definition(definition, sketch, relation)?
    else {
        return Ok(false);
    };
    *constraint_definition = native_definition;
    Ok(
        reconcile_constraint_entity_references(constraint_definition, emitted)
            && reconcile_constraint_parameter_reference(
                constraint_definition,
                available_parameters,
            ),
    )
}

fn capture_constraint_refusal<T>(
    refusal: &mut Option<cadmpeg_core::CodecError>,
    result: Result<T, cadmpeg_core::CodecError>,
) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            *refusal = Some(error);
            None
        }
    }
}

#[cfg(test)]
pub(in super::super) fn section_dimension_constraints(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
) -> Result<Vec<(SectionRelation, usize, usize)>, cadmpeg_core::CodecError> {
    section_dimension_constraints_with_losses(ctx, definition, sketch, &mut Vec::new())
}

const EPS_SECTION_DIMENSION_BINDING: f64 = 1.0e-9;

fn linear_binding_contradicts(
    value: f64,
    first: [f64; 2],
    second: [f64; 2],
    axis: Option<SectionAxis>,
) -> bool {
    let delta = [second[0] - first[0], second[1] - first[1]];
    let distance = axis.map_or_else(
        || delta[0].hypot(delta[1]),
        |axis| delta[axis.index()].abs(),
    );
    (distance - value).abs()
        > EPS_SECTION_DIMENSION_BINDING * distance.abs().max(value.abs()).max(1.0)
}

/// Whether a type-5 or type-6 relation names a dimension that another stored
/// statement of the same radius variable refutes: its `var_arr` scalar, or a
/// type-14 radial relation on that variable.
fn radius_binding_contradicts(
    definition: &crate::feature::definitions::FeatureDefinition,
    relation: &crate::feature::definitions::FeatureRelation,
) -> bool {
    let Some(dimensions) = definition.dimensions.as_ref() else {
        return false;
    };
    // A radial dimension stores the radius, also for the diameter type.
    let radius_of = |ordinal: u32| {
        let dimension = dimensions.rows.get(usize::try_from(ordinal).ok()?)?;
        matches!(dimension.dimension_type, 1..=5)
            .then(|| dimension.value.resolved())
            .flatten()
            .map(f64::abs)
    };
    let radius_id = relation.dimension_id;
    let Some(bound) = radius_of(radius_id) else {
        return false;
    };
    let scalars = definition
        .variables
        .iter()
        .filter(|variables| variables.is_complete())
        .flat_map(|variables| &variables.rows)
        .filter(|row| {
            row.variable_type == crate::feature::definitions::VariableType::Radius
                && row.key == radius_id
        })
        .filter_map(|row| row.value.value());
    let radial_relations = definition
        .relations
        .iter()
        .flat_map(|relations| &relations.rows)
        .filter(|row| {
            row.relation_type == 14
                && row.sign == 1
                && row.operand_vectors.is_some_and(|vectors| {
                    vectors[0] == [Some(radius_id), Some(0), Some(0), Some(0)]
                        && vectors[1] == [Some(0); 4]
                        && vectors[2] == [Some(15), Some(0), Some(0), Some(0)]
                })
        })
        .filter_map(|row| radius_of(row.dimension_id));
    scalars
        .chain(radial_relations)
        .any(|stated| linear_binding_contradicts(bound, [0.0; 2], [stated, 0.0], None))
}

fn linear_locus_point_id(
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
    locus: &SectionLocus,
) -> Option<u32> {
    let table = definition.segments.as_ref()?;
    Some(match locus {
        SectionLocus::Start(entity) | SectionLocus::End(entity) => {
            let segment =
                crate::decode::uniqueness::exactly_one(table.rows.ordinary().filter(|segment| {
                    sketch_entity_id(sketch, segment.external_id).as_ref() == Some(entity)
                }))?;
            segment.point_ids()[usize::from(matches!(locus, SectionLocus::End(_)))]
        }
        SectionLocus::Entity(entity) => crate::decode::uniqueness::exactly_one(
            table
                .rows
                .points()
                .filter(|segment| {
                    sketch_entity_id(sketch, segment.external_id).as_ref() == Some(entity)
                })
                .map(|segment| segment.point_id)
                .chain(
                    table
                        .rows
                        .ordinary()
                        .filter(|segment| {
                            sketch_entity_id(sketch, segment.external_id).as_ref() == Some(entity)
                        })
                        .filter_map(|segment| {
                            if let crate::feature::definitions::FeatureSegmentKind::Point(point) =
                                segment.kind
                            {
                                Some(point)
                            } else {
                                None
                            }
                        }),
                ),
        )?,
        SectionLocus::Center(entity) => crate::decode::uniqueness::exactly_one(
            table
                .rows
                .ordinary()
                .filter(|segment| {
                    sketch_entity_id(sketch, segment.external_id).as_ref() == Some(entity)
                })
                .filter_map(|segment| segment.center_id)
                .chain(
                    table
                        .rows
                        .circles()
                        .filter(|segment| {
                            sketch_entity_id(sketch, segment.external_id).as_ref() == Some(entity)
                        })
                        .map(|segment| segment.center_id),
                ),
        )?,
    })
}

fn linear_constraint_contradicts(
    constraint: &SectionRelationKind,
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
    relation: &crate::feature::definitions::FeatureRelation,
    coordinates: &BTreeMap<u32, [Option<f64>; 2]>,
    value: f64,
) -> bool {
    let entity_loci = if let SectionRelationKind::Distance { entities, .. } = constraint {
        if let [first, second] = entities.as_slice() {
            Some([
                SectionLocus::Entity(first.clone()),
                SectionLocus::Entity(second.clone()),
            ])
        } else {
            None
        }
    } else {
        None
    };
    let (first, second, axis) = match constraint {
        SectionRelationKind::HorizontalDistance { first, second, .. } => {
            (first, second, Some(SectionAxis::U))
        }
        SectionRelationKind::VerticalDistance { first, second, .. } => {
            (first, second, Some(SectionAxis::V))
        }
        SectionRelationKind::DistanceLoci { first, second, .. } => (first, second, None),
        SectionRelationKind::Distance { .. } => {
            let Some([first, second]) = entity_loci.as_ref() else {
                return false;
            };
            (first, second, None)
        }
        _ => return false,
    };
    if let Some(axis) = axis {
        if let Some(vectors) = relation
            .operand_vectors
            .filter(|vectors| section_linear_distance_vectors(*vectors))
        {
            if let [Some(first), Some(second), _, _] = vectors[0] {
                if let Some((first, second)) = coordinates
                    .get(&first)
                    .and_then(|point| point[axis.index()])
                    .zip(
                        coordinates
                            .get(&second)
                            .and_then(|point| point[axis.index()]),
                    )
                {
                    return linear_binding_contradicts(
                        value,
                        [first, 0.0],
                        [second, 0.0],
                        Some(SectionAxis::U),
                    );
                }
            }
        }
    }
    let point = |locus: &SectionLocus| {
        let point_id = linear_locus_point_id(definition, sketch, locus)?;
        let point = coordinates.get(&point_id)?;
        match axis {
            Some(SectionAxis::U) => Some([point[0]?, 0.0]),
            Some(SectionAxis::V) => Some([0.0, point[1]?]),
            None => Some([point[0]?, point[1]?]),
        }
    };
    point(first)
        .zip(point(second))
        .is_some_and(|(first, second)| linear_binding_contradicts(value, first, second, axis))
}

fn single_dimension_reference(
    dimension: &crate::feature::definitions::FeatureDimension,
) -> Option<u32> {
    let table = dimension.references.as_ref()?;
    (usize::try_from(table.declared_count).ok()? == table.rows.len()).then_some(())?;
    let row = crate::decode::uniqueness::exactly_one(
        table.rows.iter().filter(|row| row.item_id.is_some()),
    )?;
    (row.sense == Some(4)).then_some(())?;
    row.item_id
}

fn reference_distance_constraint(
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
    item_id: u32,
    value: f64,
    parameter: ParameterId,
    coordinates: &BTreeMap<u32, [Option<f64>; 2]>,
) -> Option<SectionRelationKind> {
    let external_id = definition.order_table.as_ref()?.external_id(item_id)?;
    let saved = super::loci::section_saved_entity(definition, external_id)?;
    let endpoints = match saved {
        crate::feature::definitions::FeatureSavedEntity::Line(line) => line.endpoints,
        crate::feature::definitions::FeatureSavedEntity::Arc(arc) => arc.endpoints,
        _ => return None,
    };
    let [[Some(x1), Some(y1), _], [Some(x2), Some(y2), _]] = endpoints else {
        return None;
    };
    let segment = unique_decoded_section_segment(definition, external_id)?;
    let [first_id, second_id]: [u32; 2] = segment.point_ids().as_slice().try_into().ok()?;
    let [Some(u1), Some(v1)] = *coordinates.get(&first_id)? else {
        return None;
    };
    let [Some(u2), Some(v2)] = *coordinates.get(&second_id)? else {
        return None;
    };
    let axis = if linear_binding_contradicts(value, [x1, y1], [x2, y2], None) {
        Some(crate::decode::uniqueness::exactly_one(
            [SectionAxis::U, SectionAxis::V]
                .into_iter()
                .filter(|axis| !linear_binding_contradicts(value, [x1, y1], [x2, y2], Some(*axis))),
        )?)
    } else {
        None
    };
    if linear_binding_contradicts(value, [u1, v1], [u2, v2], axis) {
        return None;
    }
    let entity = sketch_entity_id(sketch, external_id)?;
    let first = SectionLocus::Start(entity.clone());
    let second = SectionLocus::End(entity);
    Some(match axis {
        None => SectionRelationKind::DistanceLoci {
            first,
            second,
            parameter,
        },
        Some(SectionAxis::U) => SectionRelationKind::HorizontalDistance {
            first,
            second,
            parameter,
        },
        Some(SectionAxis::V) => SectionRelationKind::VerticalDistance {
            first,
            second,
            parameter,
        },
    })
}

#[cfg(test)]
pub(in super::super) fn section_dimension_constraints_with_losses(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<(SectionRelation, usize, usize)>, cadmpeg_core::CodecError> {
    section_dimension_constraints_with_losses_resolved(
        &resolved_section_coordinates(ctx, definition)?,
        definition,
        sketch,
        losses,
    )
}

pub(super) fn section_dimension_constraints_with_losses_resolved(
    resolved_coordinates: &BTreeMap<u32, [Option<f64>; 2]>,
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<(SectionRelation, usize, usize)>, cadmpeg_core::CodecError> {
    let Some(relations) = &definition.relations else {
        return Ok(Vec::new());
    };
    let segments = section_segment_rows(definition);

    let known_entities = section_entity_external_ids(definition);
    let ambiguous_point_ids = definition
        .variables
        .as_ref()
        .filter(|variables| variables.is_complete())
        .map(|variables| variables.reconciled_points().ambiguous)
        .unwrap_or_default();
    let saved_coordinate_witnesses =
        saved_section_coordinate_witnesses(definition, &ambiguous_point_ids);
    let mut constraints = Vec::new();
    for (relation_index, relation) in relations.rows.iter().enumerate() {
        let mut coordinate_refusal = None;
        let candidate = (|| {
            Some({
                let unique_relation_id = feature_relation_table_complete(relations)
                    && relations
                        .rows
                        .iter()
                        .filter(|candidate| candidate.relation_id == relation.relation_id)
                        .count()
                        == 1;
                let dimension = match definition
                    .dimensions
                    .as_ref()
                    .zip(usize::try_from(relation.dimension_id).ok())
                {
                    Some((dimensions, ordinal)) => capture_constraint_refusal(
                        &mut coordinate_refusal,
                        resolved_feature_dimension_parameter(sketch, dimensions, ordinal),
                    )?,
                    None => None,
                };
                let parameter = dimension.as_ref().map(|(_, parameter)| parameter.clone());
                let joined_incidence = unique_relation_id
                    .then(|| joined_relation_incidence(definition, relation.relation_id))
                    .flatten();
                let typed = (|| {
                    unique_relation_id.then_some(())?;
                    let (dimension, _) = dimension.as_ref()?;
                    let parameter = parameter.as_ref()?.clone();
                    if relation.relation_type == 1
                        && dimension.unit() == crate::feature::definitions::DimensionUnit::Radians
                    {
                        let [first, second] = capture_constraint_refusal(
                            &mut coordinate_refusal,
                            Ok(section_angular_entities(
                                definition,
                                sketch,
                                &segments,
                                relation.operand_vectors?,
                                &known_entities,
                            )),
                        )??;
                        return Some(SectionRelationKind::Angle {
                            first,
                            second,
                            parameter,
                        });
                    }
                    if relation.relation_type == 0
                        && matches!(relation.sign, 0 | 1 | 0xf6)
                        && dimension.unit()
                            == crate::feature::definitions::DimensionUnit::SchemaDefined
                        && dimension.value.resolved() == Some(0.0)
                    {
                        let vectors = relation.operand_vectors?;
                        if section_linear_distance_vectors(vectors) {
                            let [Some(first_id), Some(second_id), _, _] = vectors[0] else {
                                return None;
                            };
                            let incidence = joined_incidence?;
                            let [item] = incidence.items.as_slice() else {
                                return None;
                            };
                            if !section_skamp_active(incidence.status) {
                                return None;
                            }
                            let expected_coordinate = match incidence.kind {
                                1 => 1,
                                2 => 0,
                                _ => return None,
                            };
                            if item.sense != 0 {
                                return None;
                            }
                            let measured =
                                unique_decoded_section_segment(definition, item.entity_id)?;
                            if matches!(
                                measured.kind,
                                crate::feature::definitions::FeatureSegmentKind::Line(_)
                            ) && (measured.point_ids() == [first_id, second_id]
                                || measured.point_ids() == [second_id, first_id])
                                && measured.vertical_horizontal == Some(expected_coordinate)
                                && known_entities.contains(&measured.external_id)
                            {
                                let entity = sketch_entity_id(sketch, measured.external_id)?;
                                return Some(if incidence.kind == 1 {
                                    SectionRelationKind::Horizontal { entity }
                                } else {
                                    SectionRelationKind::Vertical { entity }
                                });
                            }
                        }
                    }
                    if dimension.unit() != crate::feature::definitions::DimensionUnit::Millimeters {
                        return None;
                    }
                    if matches!(relation.relation_type, 5 | 6) && relation.sign == 1 {
                        let segment = section_radius_relation_arc(definition, relation)?;
                        return Some(circular_dimension_constraint(
                            sketch_entity_id(sketch, segment.external_id)?,
                            parameter,
                            dimension.dimension_type,
                        ));
                    }
                    if relation.relation_type == 14
                        && relation.sign == 1
                        && matches!(dimension.dimension_type, 1..=5)
                        && relation.operand_vectors?[1] == [Some(0); 4]
                        && relation.operand_vectors?[2] == [Some(15), Some(0), Some(0), Some(0)]
                    {
                        let vectors = relation.operand_vectors?;
                        let [Some(radius_id), Some(0), Some(0), Some(0)] = vectors[0] else {
                            return None;
                        };
                        let (external_id, _) = crate::decode::uniqueness::exactly_one(
                            segments
                                .iter()
                                .filter(|segment| {
                                    matches!(
                                        segment.kind,
                                        crate::feature::definitions::FeatureSegmentKind::Arc(_)
                                    )
                                })
                                .map(|segment| (segment.external_id, segment.radius_ref))
                                .chain(
                                    definition
                                        .segments
                                        .iter()
                                        .flat_map(|table| table.rows.circles())
                                        .map(|segment| {
                                            (segment.external_id, Some(segment.radius_ref))
                                        }),
                                )
                                .filter(|(_, radius_ref)| *radius_ref == Some(radius_id)),
                        )?;
                        known_entities.contains(&external_id).then_some(())?;
                        return Some(circular_dimension_constraint(
                            sketch_entity_id(sketch, external_id)?,
                            parameter,
                            dimension.dimension_type,
                        ));
                    }
                    if relation.relation_type != 0 || !matches!(relation.sign, 0 | 1 | 0xf6) {
                        return None;
                    }
                    if let Some(vectors) = relation.operand_vectors {
                        if section_linear_distance_vectors(vectors) {
                            if let [Some(first_id), Some(second_id), _, _] = vectors[0] {
                                let coordinate = section_linear_distance_coordinate(
                                    definition,
                                    &segments,
                                    [first_id, second_id],
                                    resolved_coordinates,
                                    &saved_coordinate_witnesses,
                                    &ambiguous_point_ids,
                                );
                                let measured = crate::decode::uniqueness::exactly_one(
                                    segments.iter().filter(|segment| {
                                        segment.point_ids() == [first_id, second_id]
                                            || segment.point_ids() == [second_id, first_id]
                                    }),
                                );
                                if let Some(measured) = measured {
                                    if matches!(
                                        measured.kind,
                                        crate::feature::definitions::FeatureSegmentKind::Line(_)
                                    ) && known_entities.contains(&measured.external_id)
                                    {
                                        let entity =
                                            sketch_entity_id(sketch, measured.external_id)?;
                                        let [first, second] =
                                            if measured.point_ids() == [first_id, second_id] {
                                                [
                                                    SectionLocus::Start(entity.clone()),
                                                    SectionLocus::End(entity),
                                                ]
                                            } else {
                                                [
                                                    SectionLocus::End(entity.clone()),
                                                    SectionLocus::Start(entity),
                                                ]
                                            };
                                        if let Some(coordinate) = coordinate {
                                            return Some(match coordinate {
                                                SectionAxis::U => {
                                                    SectionRelationKind::HorizontalDistance {
                                                        first,
                                                        second,
                                                        parameter,
                                                    }
                                                }
                                                SectionAxis::V => {
                                                    SectionRelationKind::VerticalDistance {
                                                        first,
                                                        second,
                                                        parameter,
                                                    }
                                                }
                                            });
                                        }
                                    }
                                }
                                if let (Some(coordinate), Some(first), Some(second)) = (
                                    coordinate,
                                    capture_constraint_refusal(
                                        &mut coordinate_refusal,
                                        Ok(section_point_locus(definition, sketch, first_id)),
                                    )?,
                                    capture_constraint_refusal(
                                        &mut coordinate_refusal,
                                        Ok(section_point_locus(definition, sketch, second_id)),
                                    )?,
                                ) {
                                    return Some(match coordinate {
                                        SectionAxis::U => SectionRelationKind::HorizontalDistance {
                                            first,
                                            second,
                                            parameter,
                                        },
                                        SectionAxis::V => SectionRelationKind::VerticalDistance {
                                            first,
                                            second,
                                            parameter,
                                        },
                                    });
                                }
                            }
                        }
                    }
                    if let Some([first, second]) =
                        relation_incidence_loci(definition, sketch, relation.relation_id)
                    {
                        return Some(SectionRelationKind::DistanceLoci {
                            first,
                            second,
                            parameter,
                        });
                    }
                    if let Some(incidence) =
                        joined_incidence.filter(|incidence| !section_skamp_active(incidence.status))
                    {
                        if let [first, second] = incidence.items.as_slice() {
                            if let (Some(first), Some(second)) = (
                                section_skamp_locus(definition, sketch, first),
                                section_skamp_locus(definition, sketch, second),
                            ) {
                                return Some(SectionRelationKind::DistanceLoci {
                                    first,
                                    second,
                                    parameter,
                                });
                            }
                        }
                        if !incidence.items.is_empty() {
                            return Some(SectionRelationKind::Distance {
                                entities: capture_constraint_refusal(
                                    &mut coordinate_refusal,
                                    Ok(joined_relation_incidence_entities(
                                        definition,
                                        sketch,
                                        relation.relation_id,
                                    )),
                                )?,
                                parameter,
                            });
                        }
                    }
                    let entities = capture_constraint_refusal(
                        &mut coordinate_refusal,
                        Ok(relation_incidence_entities(
                            definition,
                            sketch,
                            relation.relation_id,
                        )),
                    )?;
                    (!entities.is_empty()).then_some(SectionRelationKind::Distance {
                        entities,
                        parameter,
                    })
                })();
                let active =
                    joined_incidence.map(|incidence| section_skamp_active(incidence.status));
                if coordinate_refusal.is_some() {
                    return None;
                }
                let radius_contradicts = matches!(relation.relation_type, 5 | 6)
                    && matches!(
                        typed,
                        Some(
                            SectionRelationKind::Radius { .. }
                                | SectionRelationKind::Diameter { .. }
                        )
                    )
                    && radius_binding_contradicts(definition, relation);
                let mut distance_contradicts = typed.as_ref().zip(dimension.as_ref()).is_some_and(
                    |(typed, (dimension, _))| {
                        dimension.value.resolved().is_some_and(|value| {
                            linear_constraint_contradicts(
                                typed,
                                definition,
                                sketch,
                                relation,
                                resolved_coordinates,
                                value,
                            )
                        })
                    },
                );
                let mut typed = typed;
                if (distance_contradicts || typed.is_none())
                    && unique_relation_id
                    && relation.relation_type == 0
                    && matches!(relation.sign, 0 | 1 | 0xf6)
                {
                    if let Some((dimension, parameter)) = dimension.as_ref() {
                        let linear = dimension.unit()
                            == crate::feature::definitions::DimensionUnit::Millimeters;
                        let value = dimension.value.resolved().filter(|_| linear);
                        let item_id = single_dimension_reference(dimension);
                        if let Some((value, item_id)) = value.zip(item_id) {
                            let mut referenced_relation = relation.clone();
                            referenced_relation.operand_vectors = None;
                            // Only a reference binding that passes every check replaces
                            // the operand reading. A failed join or a disagreement leaves
                            // the relation as the operand reading stated it.
                            if let Some(candidate) = reference_distance_constraint(
                                definition,
                                sketch,
                                item_id,
                                value,
                                parameter.clone(),
                                resolved_coordinates,
                            )
                            .filter(|candidate| {
                                !linear_constraint_contradicts(
                                    candidate,
                                    definition,
                                    sketch,
                                    &referenced_relation,
                                    resolved_coordinates,
                                    value,
                                )
                            }) {
                                typed = Some(candidate);
                                distance_contradicts = false;
                            }
                        }
                    }
                }
                let typed = if distance_contradicts { None } else { typed };
                let mut constraint_definition = match typed {
                    Some(typed) => typed,
                    None => capture_constraint_refusal(
                        &mut coordinate_refusal,
                        native_section_dimension_constraint_definition(
                            definition, sketch, relation,
                        ),
                    )??,
                };
                if distance_contradicts {
                    if let SectionRelationKind::Native { parameter, .. } =
                        &mut constraint_definition
                    {
                        *parameter = None;
                    }
                    losses.push(
                        crate::loss::CreoLossCode::SectionDimensionBindingContradiction.note(
                            "Section distance parameter disagrees with solved operand distance; relation retains native operands without the parameter.",
                        ),
                    );
                } else if radius_contradicts {
                    losses.push(
                        crate::loss::CreoLossCode::SectionDimensionBindingContradiction.note(
                            "Section radius parameter disagrees with the stored radius of its arc; the radial constraint keeps its selected dimension parameter.",
                        ),
                    );
                }
                let id = if unique_relation_id {
                    sketch_constraint_id(sketch, format_args!("relation:{}", relation.relation_id))?
                } else {
                    sketch_constraint_id(
                        sketch,
                        format_args!("relation:offset:{}", relation.offset),
                    )?
                };
                (
                    SectionRelation::new(id, constraint_definition, active)?,
                    relation.offset,
                    relation_index,
                )
            })
        })();
        if let Some(error) = coordinate_refusal {
            return Err(error);
        }
        if let Some(candidate) = candidate {
            constraints.push(candidate);
        }
    }
    Ok(constraints)
}

pub(in super::super) fn section_linear_distance_vectors(vectors: [[Option<u32>; 4]; 3]) -> bool {
    vectors[0][2..] == [None, Some(1)]
        && matches!(
            vectors[1],
            [Some(0), Some(0), Some(0), Some(0)] | [Some(1), Some(1), Some(0), Some(1)]
        )
        && vectors[2] == [Some(15), Some(16), Some(15), Some(1)]
}

#[cfg(test)]
mod tests {
    use super::{
        reconcile_section_dimension_constraint,
        section_equation_function_five_scalar_equality_constraints,
        section_equation_function_sixteen_angle_difference_constraints,
    };
    use crate::decode::section::relation::SectionRelationKind;
    use cadmpeg_ir::design::ids::ParameterId;
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use std::collections::BTreeSet;

    fn reference_fixture(value: f64, item: u32) -> crate::feature::definitions::FeatureDefinition {
        use crate::feature::definitions::*;
        let bytes = b"feat_defs_1\0dimtab_ptr\0\xf3\xf8\x01\xf7\x58\xfb\xe2\
            \xe0\x01type\0\x01\xe0\x02value\0\x46\x08\0\0\0\0\0\0\
            \xe0\x01direct\0\x00\xe0\x02aux_value\0\x18\xe0\x01ext_id\0\x02\
            dim_ref\0\xf1\xf8\x01\xf7\x60\xfb\xe2\
            \xe0\x01item_id\0\x07\xe0\x01sense\0\x04\
            \xe0\x01point\0\xf8\x02\xf6\xf6\xf3\xf7\x58\xe2";
        let mut definition = definitions(bytes).expect("synthetic bytes").remove(0);
        let dimension = definition
            .dimensions
            .as_mut()
            .expect("dimension")
            .rows
            .first_mut()
            .expect("row");
        dimension.value = DimensionValue::Resolved(value);
        dimension
            .references
            .as_mut()
            .expect("references")
            .rows
            .first_mut()
            .expect("reference")
            .item_id = Some(item);
        definition.order_table = Some(FeatureOrderTable {
            declared_count: 1,
            has_prototype: false,
            entity_ref: None,
            rows: vec![FeatureOrderRow {
                internal_id: 7,
                external_id: 42,
                bitmask: 0,
                offset: 0,
            }],
            offset: 0,
        });
        definition.saved_section = Some(FeatureSavedSection {
            entities: vec![FeatureSavedEntity::Line(FeatureSavedLine {
                entity_id: 7,
                references: vec![],
                attributes: vec![],
                endpoints: [[Some(0.0); 3], [Some(3.0), Some(4.0), Some(0.0)]],
                body: vec![],
                offset: 0,
            })],
            offset: 0,
        });
        definition.segments = Some(FeatureSegmentTable {
            declared_count: 1,
            has_elided_prototype: false,
            entity_ref: None,
            rows: [crate::feature::segment_rows::SegmentRow::Ordinary(
                FeatureSegment {
                    kind: FeatureSegmentKind::Line([10, 11]),
                    directions: [None; 3],
                    center_id: None,
                    arc_orientation: None,
                    vertical_horizontal: None,
                    radius_ref: None,
                    radius2_ref: None,
                    external_id: 42,
                    body: vec![],
                    offset: 0,
                },
            )]
            .into_iter()
            .collect(),
            offset: 0,
        });
        definition.variables = Some(FeatureVariableTable {
            declared_count: 4,
            entity_ref: None,
            rows_end: 0,
            offset: 0,
            rows: [
                (10, VariableType::U, 0.0),
                (10, VariableType::V, 0.0),
                (11, VariableType::U, 3.0),
                (11, VariableType::V, 4.0),
            ]
            .into_iter()
            .map(|(key, variable_type, value)| FeatureVariableRow {
                variable_type,
                key,
                value: ScalarLane::Value(value),
                value_body: vec![],
                guess: ScalarLane::Undefined,
                guess_body: vec![],
                known: Some(0),
                homogeneity: Some(1),
                uvar_id: None,
                offset: 0,
            })
            .collect(),
        });
        definition.relations = Some(FeatureRelationTable {
            declared_count: 3,
            entity_ref: None,
            rows_end: None,
            offset: 0,
            rows: vec![FeatureRelation {
                relation_id: 1,
                used: 1,
                operands: vec![],
                operand_vectors: None,
                sign: 1,
                dimension_id: 0,
                relation_type: 0,
                body: vec![],
                offset: 0,
            }],
            skamps: None,
            triples: None,
        });
        definition
    }

    #[test]
    fn saved_reference_distance_binding() {
        let sketch = SketchId::mint("creo:model:sketch#1").expect("sketch");
        let parameter = ParameterId::mint("creo:model:parameter#2").expect("parameter");
        let coordinates = std::collections::BTreeMap::from([
            (10, [Some(0.0), Some(0.0)]),
            (11, [Some(3.0), Some(4.0)]),
        ]);
        // (value, item, dimension type, resolved, reference binds)
        for (value, item, dimension_type, resolved, expected) in [
            (5.0, 7, 1, true, true),
            (8.0, 7, 1, true, false),
            (5.0, 9, 1, true, false),
            (5.0, 7, 0x0a, true, false),
            (5.0, 7, 0x20, true, false),
            (5.0, 7, 1, false, false),
        ] {
            let mut definition = reference_fixture(value, item);
            let dimension = &mut definition.dimensions.as_mut().expect("dimensions").rows[0];
            dimension.dimension_type = dimension_type;
            if !resolved {
                dimension.value = crate::feature::definitions::DimensionValue::Undefined;
            }
            let dimension = &definition.dimensions.as_ref().expect("dimensions").rows[0];
            assert_eq!(super::single_dimension_reference(dimension), Some(item));
            let constraint = super::reference_distance_constraint(
                &definition,
                &sketch,
                item,
                value,
                parameter.clone(),
                &coordinates,
            );
            if dimension_type == 1 && resolved {
                assert_eq!(constraint.is_some(), expected);
            }
            let arena = cadmpeg_core::decode::DecodeArena::new();
            let policy = cadmpeg_core::decode::DecodePolicy::default();
            let (ctx, _) =
                cadmpeg_core::decode::DecodeContext::from_root_bytes(&[0], &arena, &policy)
                    .expect("context");
            let mut losses = Vec::new();
            let rows = super::section_dimension_constraints_with_losses(
                &ctx,
                &definition,
                &sketch,
                &mut losses,
            )
            .expect("constraints");
            assert_eq!(rows.len(), 1);
            // A reference that does not bind leaves the untyped relation as it was:
            // native, with its parameter, and without a contradiction loss.
            match &rows[0].0.kind {
                SectionRelationKind::Native { parameter, .. } => {
                    assert!(!expected);
                    assert!(parameter.is_some());
                }
                _ => assert!(expected),
            }
            assert!(losses.is_empty());

            if let Some(SectionRelationKind::DistanceLoci { first, second, .. }) = constraint {
                assert_eq!(
                    first,
                    super::SectionLocus::Start(
                        super::sketch_entity_id(&sketch, 42).expect("entity")
                    )
                );
                assert_eq!(
                    second,
                    super::SectionLocus::End(super::sketch_entity_id(&sketch, 42).expect("entity"))
                );
            }
        }
    }

    #[test]
    fn equation_constraint_collects_one_scalar_equality_row() {
        let sketch = SketchId::mint("creo:model:sketch#5").expect("valid sketch ID");
        let definition = SectionRelationKind::ScalarEquality {
            first: 10,
            second: 11,
        };
        let rows = super::collect_constraint_candidates([Ok(super::equation_constraint(
            &sketch, 1, definition, true, 7,
        ))])
        .expect("one equation row");
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].0.id.as_str(),
            "creo:featdefs:sketch_constraint#5:equation:1"
        );
        assert_eq!(rows[0].1, 7);
    }

    #[test]
    fn segment_radius_rows_name_constraint_for_segment() {
        let segment = crate::feature::definitions::FeatureSegment {
            kind: crate::feature::definitions::FeatureSegmentKind::Line([7, 9]),
            directions: [None; 3],
            center_id: None,
            arc_orientation: None,
            vertical_horizontal: None,
            radius_ref: Some(2),
            radius2_ref: None,
            external_id: 42,
            body: Vec::new(),
            offset: 40,
        };
        let definition = crate::feature::definitions::FeatureDefinition {
            identity: crate::feature::definitions::DefinitionIdentity::Parsed {
                schema_id: std::num::NonZeroU32::new(5),
                owner_feature_id: None,
            },
            body: Vec::new(),
            parameter_frames: Vec::new(),
            outlines: Vec::new(),
            variables: None,
            segments: Some(crate::feature::definitions::FeatureSegmentTable {
                declared_count: 1,
                has_elided_prototype: false,
                entity_ref: None,
                rows: [crate::feature::segment_rows::SegmentRow::Ordinary(segment)]
                    .into_iter()
                    .collect(),
                offset: 38,
            }),
            trim_entities: None,
            trim_vertices: None,
            order_table: None,
            section_3d: None,
            dimensions: None,
            relations: None,
            saved_section: None,
            offset: 0,
        };
        let sketch = SketchId::mint("creo:model:sketch#5").expect("valid sketch ID");
        let rows =
            super::section_segment_radius_constraints(&definition, &sketch).expect("radius row");
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].0.id.as_str(),
            "creo:featdefs:sketch_constraint#5:segtab-radius:42"
        );
        let emitted = BTreeSet::from([
            SketchEntityId::mint("creo:featdefs:sketch_entity#5:42").expect("valid entity ID")
        ]);
        assert_eq!(
            super::section_segment_radius_constraints_for_emitted(
                &definition,
                &sketch,
                &emitted,
                &BTreeSet::new(),
            )
            .expect("emitted radius row")
            .len(),
            1
        );
    }

    #[test]
    fn segment_radius_constraints_emit_without_emitted_entities() {
        let definition = crate::feature::definitions::FeatureDefinition {
            identity: crate::feature::definitions::DefinitionIdentity::Parsed {
                schema_id: std::num::NonZeroU32::new(1),
                owner_feature_id: None,
            },
            body: Vec::new(),
            parameter_frames: Vec::new(),
            outlines: Vec::new(),
            variables: None,
            segments: Some(crate::feature::definitions::FeatureSegmentTable {
                declared_count: 1,
                has_elided_prototype: false,
                entity_ref: None,
                rows: [crate::feature::segment_rows::SegmentRow::Ordinary(
                    crate::feature::definitions::FeatureSegment {
                        kind: crate::feature::definitions::FeatureSegmentKind::Line([1, 2]),
                        directions: [None; 3],
                        center_id: None,
                        arc_orientation: None,
                        vertical_horizontal: None,
                        radius_ref: Some(0),
                        radius2_ref: None,
                        external_id: 7,
                        body: Vec::new(),
                        offset: 0,
                    },
                )]
                .into_iter()
                .collect(),
                offset: 0,
            }),
            trim_entities: None,
            trim_vertices: None,
            order_table: None,
            section_3d: None,
            dimensions: None,
            relations: None,
            saved_section: None,
            offset: 0,
        };
        let sketch = SketchId::mint("creo:model:sketch#1").expect("valid sketch identity");
        ({
            assert_eq!(
                super::section_segment_radius_constraints(&definition, &sketch)
                    .expect("build the section segment radius constraints")
                    .len(),
                1
            );
            assert_eq!(
                super::section_segment_radius_constraints_for_emitted(
                    &definition,
                    &sketch,
                    &BTreeSet::new(),
                    &BTreeSet::new()
                )
                .expect("build the emitted section segment radius constraints")
                .len(),
                1
            );
        });
    }

    #[test]
    fn direct_angle_difference_transfers_solver_scalar_operands() {
        let row = |variable_type, key, value: Option<f64>| {
            crate::feature::definitions::FeatureVariableRow {
                variable_type: crate::feature::definitions::VariableType::from(variable_type),
                key,
                value: value.map_or(
                    crate::feature::definitions::ScalarLane::Undefined,
                    crate::feature::definitions::ScalarLane::Value,
                ),
                value_body: Vec::new(),
                guess: value.map_or(
                    crate::feature::definitions::ScalarLane::Undefined,
                    crate::feature::definitions::ScalarLane::Value,
                ),
                guess_body: Vec::new(),

                known: Some(0),
                homogeneity: Some(1),
                uvar_id: None,

                offset: 0,
            }
        };
        let definition = crate::feature::definitions::FeatureDefinition {
            identity: crate::feature::definitions::DefinitionIdentity::Parsed {
                schema_id: std::num::NonZeroU32::new(40),
                owner_feature_id: None,
            },
            body: b"eqtn_arr\0\xf2\xf8\x02\xf7\x80\x9f\xfb\xe2\
                    \xe0\x01id\0\x00\xf1\xf7\x80\x9f\xe2\
                    \x01\x10\xf8\x04\x00\x01\x02\x03\xf6\xe2"
                .to_vec(),
            parameter_frames: Vec::new(),
            outlines: Vec::new(),
            variables: Some(crate::feature::definitions::FeatureVariableTable {
                rows_end: 0,
                declared_count: 4,
                entity_ref: None,
                rows: vec![
                    row(4, 10, Some(2.5)),
                    row(4, 11, Some(1.0)),
                    row(0, 20, Some(1.5)),
                    row(5, 0, Some(0.0)),
                ],
                offset: 0,
            }),
            segments: None,
            trim_entities: None,
            trim_vertices: None,
            order_table: None,
            section_3d: None,
            dimensions: None,
            relations: None,
            saved_section: None,
            offset: 0,
        };
        let sketch =
            SketchId::mint("creo:model:sketch#angle-difference").expect("valid test fixture");
        let constraints =
            section_equation_function_sixteen_angle_difference_constraints(&definition, &sketch)
                .expect("section_equation_function_sixteen_angle_difference_constraints admitted");
        assert_eq!(constraints.len(), 1);
        assert_eq!(constraints[0].1, 28);
        assert_eq!(constraints[0].0.active, Some(true));
        assert_eq!(
            constraints[0].0.kind,
            SectionRelationKind::AngleDifference {
                first: 10,
                second: 11,
                difference: 20,
                value: cadmpeg_ir::scalar::Angle::new(1.5).expect("finite angle fixture"),
            }
        );
    }

    #[test]
    fn direct_scalar_equality_transfers_solver_scalar_operands() {
        let row = |variable_type, key, value: Option<f64>| {
            crate::feature::definitions::FeatureVariableRow {
                variable_type: crate::feature::definitions::VariableType::from(variable_type),
                key,
                value: value.map_or(
                    crate::feature::definitions::ScalarLane::Undefined,
                    crate::feature::definitions::ScalarLane::Value,
                ),
                value_body: Vec::new(),
                guess: value.map_or(
                    crate::feature::definitions::ScalarLane::Undefined,
                    crate::feature::definitions::ScalarLane::Value,
                ),
                guess_body: Vec::new(),

                known: Some(0),
                homogeneity: Some(1),
                uvar_id: None,

                offset: 0,
            }
        };
        let definition = crate::feature::definitions::FeatureDefinition {
            identity: crate::feature::definitions::DefinitionIdentity::Parsed {
                schema_id: std::num::NonZeroU32::new(40),
                owner_feature_id: None,
            },
            body: b"eqtn_arr\0\xf2\xf8\x02\xf7\x80\x9f\xfb\xe2\
                    \xe0\x01id\0\0\xf1\xf7\x80\x9f\xe2\
                    \x01\x05\xf8\x03\x00\x01\x02\xf6\xe2"
                .to_vec(),
            parameter_frames: Vec::new(),
            outlines: Vec::new(),
            variables: Some(crate::feature::definitions::FeatureVariableTable {
                rows_end: 0,
                declared_count: 3,
                entity_ref: None,
                rows: vec![
                    row(6, 10, Some(2.5)),
                    row(6, 11, Some(2.5)),
                    row(5, 20, Some(0.0)),
                ],
                offset: 0,
            }),
            segments: None,
            trim_entities: None,
            trim_vertices: None,
            order_table: None,
            section_3d: None,
            dimensions: None,
            relations: None,
            saved_section: None,
            offset: 0,
        };
        let sketch =
            SketchId::mint("creo:model:sketch#scalar-equality").expect("valid test fixture");
        let constraints =
            section_equation_function_five_scalar_equality_constraints(&definition, &sketch)
                .expect("section_equation_function_five_scalar_equality_constraints admitted");
        assert_eq!(constraints.len(), 1);
        assert_eq!(constraints[0].0.active, Some(true));
        assert_eq!(
            constraints[0].0.kind,
            SectionRelationKind::ScalarEquality {
                first: 10,
                second: 11,
            }
        );

        let mut conflicting = definition.clone();
        conflicting.variables.as_mut().expect("variables").rows[1].value =
            crate::feature::definitions::ScalarLane::Value(3.5);
        assert!(
            section_equation_function_five_scalar_equality_constraints(&conflicting, &sketch)
                .expect("section_equation_function_five_scalar_equality_constraints admitted")
                .is_empty()
        );
    }

    #[test]
    fn typed_dimension_relation_falls_back_to_native_when_references_are_not_emitted() {
        let relation = crate::feature::definitions::FeatureRelation {
            relation_id: 7,
            used: 1,
            operands: Vec::new(),
            operand_vectors: None,
            sign: 1,
            dimension_id: 0,
            relation_type: 0,
            body: Vec::new(),
            offset: 11,
        };
        let definition = crate::feature::definitions::FeatureDefinition {
            identity: crate::feature::definitions::DefinitionIdentity::Parsed {
                schema_id: std::num::NonZeroU32::new(1),
                owner_feature_id: None,
            },
            body: Vec::new(),
            parameter_frames: Vec::new(),
            outlines: Vec::new(),
            variables: None,
            segments: None,
            trim_entities: None,
            trim_vertices: None,
            order_table: None,
            section_3d: None,
            dimensions: None,
            relations: Some(crate::feature::definitions::FeatureRelationTable {
                rows_end: None,
                declared_count: 3,
                entity_ref: None,
                rows: vec![relation.clone()],
                skamps: None,
                triples: None,
                offset: 0,
            }),
            saved_section: None,
            offset: 0,
        };
        let sketch = SketchId::mint("synthetic:test:id#synthetic:test:dimension-relation")
            .expect("valid test fixture");
        let missing = SketchEntityId::mint("synthetic:test:dimension-relation#missing")
            .expect("valid test fixture");
        let mut constraint = SectionRelationKind::Distance {
            entities: vec![missing],
            parameter: ParameterId::mint("synthetic:test:id#synthetic:test:dimension-parameter")
                .expect("identity grammar"),
        };

        assert!(reconcile_section_dimension_constraint(
            &mut constraint,
            &definition,
            &sketch,
            &relation,
            &BTreeSet::new(),
            &BTreeSet::new()
        )
        .expect("reconcile the section dimension constraint"));
        assert!(matches!(
            constraint,
            SectionRelationKind::Native {
                native_kind,
                entities,
                ..
            } if native_kind == "creo:relation:0" && entities.is_empty()
        ));

        let emitted_entity = SketchEntityId::mint("synthetic:test:dimension-relation#emitted")
            .expect("valid test fixture");
        let mut missing_parameter = SectionRelationKind::Distance {
            entities: vec![emitted_entity.clone()],
            parameter: ParameterId::mint("synthetic:test:id#synthetic:test:dimension-parameter")
                .expect("identity grammar"),
        };
        assert!(reconcile_section_dimension_constraint(
            &mut missing_parameter,
            &definition,
            &sketch,
            &relation,
            &BTreeSet::from([emitted_entity]),
            &BTreeSet::new()
        )
        .expect("reconcile the section dimension constraint"));
        assert!(matches!(
            missing_parameter,
            SectionRelationKind::Native {
                native_kind,
                ..
            } if native_kind == "creo:relation:0"
        ));
    }

    #[test]
    fn section_dimension_constraint_names_relation_row() {
        let relation = crate::feature::definitions::FeatureRelation {
            relation_id: 7,
            used: 1,
            operands: Vec::new(),
            operand_vectors: Some([
                [Some(40), Some(41), None, Some(1)],
                [Some(0), Some(0), Some(0), Some(0)],
                [Some(15), Some(16), Some(15), Some(1)],
            ]),
            sign: 1,
            dimension_id: 0,
            relation_type: 0,
            body: Vec::new(),
            offset: 11,
        };
        let definition = crate::feature::definitions::FeatureDefinition {
            identity: crate::feature::definitions::DefinitionIdentity::Parsed {
                schema_id: std::num::NonZeroU32::new(1),
                owner_feature_id: None,
            },
            body: Vec::new(),
            parameter_frames: Vec::new(),
            outlines: Vec::new(),
            variables: None,
            segments: None,
            trim_entities: None,
            trim_vertices: None,
            order_table: None,
            section_3d: None,
            dimensions: None,
            relations: Some(crate::feature::definitions::FeatureRelationTable {
                rows_end: None,
                declared_count: 3,
                entity_ref: None,
                rows: vec![relation],
                skamps: None,
                triples: None,
                offset: 0,
            }),
            saved_section: None,
            offset: 0,
        };
        let sketch = SketchId::mint("creo:model:sketch#5").expect("valid sketch ID");
        let admitted = crate::decode::with_service_context(|ctx| {
            super::section_dimension_constraints(ctx, &definition, &sketch)
        })
        .expect("dimension row");
        assert_eq!(admitted.len(), 1);
        assert_eq!(
            admitted[0].0.id.as_str(),
            "creo:featdefs:sketch_constraint#5:relation:7"
        );
        assert!(matches!(
            &admitted[0].0.kind,
            SectionRelationKind::Native { indexed: true, .. }
        ));
    }
}

#[cfg(test)]
mod binding_tests {
    use cadmpeg_ir::design::ids::SketchId;
    #[test]
    fn dimension_constraints_preserve_original_row_after_skipped_candidates() {
        let relation = crate::feature::definitions::FeatureRelation {
            relation_id: 7,
            used: 1,
            operands: Vec::new(),
            operand_vectors: None,
            sign: 1,
            dimension_id: 0,
            relation_type: 0,
            body: Vec::new(),
            offset: 11,
        };
        let mut definition = crate::feature::definitions::FeatureDefinition {
            identity: crate::feature::definitions::DefinitionIdentity::Parsed {
                schema_id: std::num::NonZeroU32::new(1),
                owner_feature_id: None,
            },
            body: Vec::new(),
            parameter_frames: Vec::new(),
            outlines: Vec::new(),
            variables: None,
            segments: None,
            trim_entities: None,
            trim_vertices: None,
            order_table: None,
            section_3d: None,
            dimensions: None,
            relations: Some(crate::feature::definitions::FeatureRelationTable {
                rows_end: None,
                declared_count: 5,
                entity_ref: None,
                rows: vec![relation],
                skamps: None,
                triples: None,
                offset: 0,
            }),
            saved_section: None,
            offset: 0,
        };
        let table = definition.relations.as_mut().expect("relations");
        let mut skipped = table.rows[0].clone();
        skipped.offset = 12;
        let mut retained = skipped.clone();
        retained.relation_id = 8;
        retained.offset = 13;
        table.rows.extend([skipped, retained]);
        let sketch = SketchId::mint("creo:model:sketch#5").expect("valid sketch ID");
        let constraints = crate::decode::with_service_context(|ctx| {
            super::section_dimension_constraints(ctx, &definition, &sketch)
        })
        .expect("constraints");
        assert_eq!(constraints.len(), 1);
        assert_eq!(constraints[0].1, 13);
        assert_eq!(constraints[0].2, 2);
        assert_eq!(
            constraints[0].0.id.as_str(),
            "creo:featdefs:sketch_constraint#5:relation:8"
        );
    }
}
