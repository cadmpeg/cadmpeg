// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(test, allow(clippy::needless_range_loop))]
//! Project sketch constraint relations.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::sketches::{
    CircularStep, NativeOperandField, SketchCircularPattern, SketchCircularPatternInstance,
    SketchConstraint, SketchGeometry, SketchNativeOperand,
};
use crate::loss::named_records::NamedRecords;
use cadmpeg_core::convert::f64_from_index;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;

use crate::design::dimensions::{
    exact_atomic_constraint, exact_carrier_symmetry, exact_coincident_loci,
    exact_offset_constraint, relation_kind_name,
};
use crate::design::parameters::{design_angle, design_length};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::{
    parameters::DesignParameter,
    sketch_geometry::{SketchCurveIdentity, SketchPoint, SketchText},
    sketch_placement::DesignSketchPlacement,
    sketch_relations::{SketchConstraintKind, SketchRelation},
};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::topology::sameness::ParameterRelation;
use cadmpeg_ir::topology::Sense;
use std::collections::{HashMap, HashSet};

const EPS_CONSTRAINTS_EXACT_RECTANGULAR_PATTERN_E9: f64 = 1.0e-9;
const EPS_CONSTRAINTS_SCALAR_CLOSE_E9: f64 = 1.0e-9;

pub(crate) fn project_sketch_constraints(
    ctx: &DecodeContext<'_>,
    placements: &[DesignSketchPlacement],
    parameters: &[DesignParameter],
    (points, curves, texts): (&[SketchPoint], &[SketchCurveIdentity], &[SketchText]),
    relations: &[SketchRelation],
    entities: &[crate::design::sketches::SketchEntity],
    linear_tolerance: f64,
) -> Result<Vec<crate::design::sketches::SketchConstraint>, CodecError> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    let with_entities = entities
        .iter()
        .map(|entity| &entity.sketch)
        .collect::<HashSet<_>>();
    let mut sketches = HashMap::new();
    for placement in placements {
        let id = crate::record_ids::neutral_sketch_id(placement);
        if let Some(owner) = placement
            .owner_key()
            .filter(|_| with_entities.contains(&id))
        {
            sketches.insert(owner, id);
        }
    }
    let mut record_keys_by_native_ref = HashMap::new();
    for point in points {
        if let Some(scope) = native_stream(&point.id) {
            record_keys_by_native_ref.insert(point.id.as_str(), (scope, point.record_index));
        }
    }
    for curve in curves {
        if let Some(scope) = native_stream(&curve.id) {
            record_keys_by_native_ref.insert(curve.id.as_str(), (scope, curve.record_index));
        }
    }
    for text in texts {
        if let Some(scope) = native_stream(&text.id) {
            record_keys_by_native_ref.insert(text.id.as_str(), (scope, text.record_index));
        }
    }
    let mut projected = HashMap::new();
    for entity in entities {
        if let Some(key) = entity
            .native_ref
            .as_deref()
            .and_then(|native_ref| record_keys_by_native_ref.get(native_ref).copied())
        {
            projected.insert(key, entity);
        }
    }
    let mut point_native_refs = HashMap::new();
    for point in points {
        if let Some(scope) = native_stream(&point.id) {
            point_native_refs.insert((scope, point.record_index), point.id.as_str());
        }
    }
    let mut curve_native_refs = HashMap::new();
    for curve in curves {
        if let Some(scope) = native_stream(&curve.id) {
            curve_native_refs.insert((scope, curve.record_index), curve.id.as_str());
        }
    }
    let mut text_native_refs = HashMap::new();
    for text in texts {
        if let Some(scope) = native_stream(&text.id) {
            text_native_refs.insert((scope, text.record_index), text.id.as_str());
        }
    }
    let native_operand = |scope: &str,
                          field: cadmpeg_core::text::NonBlankString,
                          record_index: u32| {
        let (family, native_ref) = if let Some(native_ref) =
            point_native_refs.get(&(scope, record_index)).copied()
        {
            (cadmpeg_core::nonblank_literal!("point"), Some(native_ref))
        } else if let Some(native_ref) = curve_native_refs.get(&(scope, record_index)).copied() {
            (cadmpeg_core::nonblank_literal!("curve"), Some(native_ref))
        } else if let Some(native_ref) = text_native_refs.get(&(scope, record_index)).copied() {
            (cadmpeg_core::nonblank_literal!("text"), Some(native_ref))
        } else {
            (cadmpeg_core::nonblank_literal!("record"), None)
        };
        SketchNativeOperand {
            native_kind: family,
            field: Some(NativeOperandField {
                name: field,
                role: None,
            }),
            object_index: Some(record_index),
            native_ref: native_ref.map(std::borrow::ToOwned::to_owned),
        }
    };

    let project_relation =
        |relation: &SketchRelation| -> Result<Option<SketchConstraint>, CodecError> {
            let Some(scope) = native_stream(&relation.id) else {
                return Ok(None);
            };
            let Some(sketch) = sketches.get(&(scope, relation.owner_reference)) else {
                return Ok(None);
            };
            let sketch = sketch.clone();
            let mut input_entities = Vec::new();
            for member in relation.members().iter() {
                if let Some(entity) = projected.get(&(scope, member.reference.record_index())) {
                    input_entities.push(*entity);
                }
            }
            // The second reference run is the relation's semantic member order.
            // The interleaved first run is retained separately because
            // circular-pattern decoding verifies both reference sets before using
            // the semantic order.
            let mut semantic_entities = Vec::new();
            for member in relation.return_members().iter() {
                if let Some(entity) = projected.get(&(scope, member.reference.record_index())) {
                    semantic_entities.push(*entity);
                }
            }
            let sole_kind = crate::design::relation_kinds::sole_constraint_kind(relation)
                .filter(|_| semantic_entities.len() == relation.return_members().len());
            let mut definition = if let Some(kind) = sole_kind {
                let loci = if kind == SketchConstraintKind::Coincident {
                    exact_coincident_loci(&semantic_entities, linear_tolerance, ctx)?
                } else {
                    None
                };
                match loci {
                    Some(loci) => Some(loci),
                    None => exact_atomic_constraint(kind, &semantic_entities, linear_tolerance)
                        .or_else(|| match kind {
                            SketchConstraintKind::Symmetry => {
                                exact_carrier_symmetry(&semantic_entities, linear_tolerance)
                            }
                            _ => None,
                        }),
                }
            } else {
                None
            };
            if definition.is_none() {
                definition = exact_rectangular_pattern(
                    relation,
                    scope,
                    parameters,
                    &semantic_entities,
                    linear_tolerance,
                )?;
            }
            if definition.is_none() {
                definition = exact_circular_pattern(
                    relation,
                    scope,
                    parameters,
                    &input_entities,
                    &semantic_entities,
                    linear_tolerance,
                );
            }
            let definition = if definition.is_some() {
                definition
            } else {
                exact_offset_constraint(relation, scope, &projected, linear_tolerance)
            };
            let definition = match definition {
                Some(definition) => Some(definition),
                None => exact_text_relation(relation, scope, &projected)?,
            };
            let definition = if let Some(definition) = definition {
                definition
            } else {
                let Some(native_kind) =
                    cadmpeg_core::text::NonBlankString::new(relation_kind_name(relation))
                else {
                    return Ok(None);
                };
                let member_indices = relation
                    .members()
                    .iter()
                    .map(|member| member.reference.record_index());
                let auxiliary_indices = relation.auxiliary_references().values().copied();
                let return_indices = relation
                    .return_members()
                    .iter()
                    .map(|member| member.reference.record_index());
                let mut native_entities = Vec::new();
                for record_index in member_indices
                    .chain(auxiliary_indices)
                    .chain(return_indices)
                {
                    if let Some(entity) = projected.get(&(scope, record_index)) {
                        native_entities.push(entity.id().clone());
                    }
                }
                let mut operands = Vec::new();
                for member in relation.members().iter() {
                    let operand = native_operand(
                        scope,
                        cadmpeg_core::nonblank_literal!("member"),
                        member.reference.record_index(),
                    );
                    operands.push(operand);
                }
                for record_index in relation.auxiliary_references().values() {
                    let operand = native_operand(
                        scope,
                        cadmpeg_core::nonblank_literal!("auxiliary"),
                        *record_index,
                    );
                    operands.push(operand);
                }
                for member in relation.return_members().iter() {
                    let operand = native_operand(
                        scope,
                        cadmpeg_core::nonblank_literal!("return"),
                        member.reference.record_index(),
                    );
                    operands.push(operand);
                }
                Definition::Native {
                    native_kind,
                    native_state: Some(relation.definition.state()),
                    native_properties: std::collections::BTreeMap::new(),
                    entities: native_entities,
                    parameter: None,
                    operands,
                }
            };
            let Some(definition) = definition.consistent() else {
                return Ok(None);
            };
            Ok(Some(SketchConstraint {
                id: cadmpeg_f3d_native::ids::neutral_sketch_constraint_id(
                    &relation.id,
                    relation.record_index,
                ),
                sketch,
                definition,
                driving: None,
                native_ref: Some(relation.id.clone()),
            }))
        };
    let mut constraints = Vec::new();
    for (point, entity) in fixed_points(points, entities) {
        let Some(entity) = entity else {
            continue;
        };
        constraints.push(SketchConstraint {
            id: cadmpeg_f3d_native::ids::neutral_sketch_constraint_id(
                &point.id,
                point.record_index,
            ),
            sketch: entity.sketch.clone(),
            definition: Definition::Fixed {
                entity: entity.id().clone(),
            },
            driving: None,
            native_ref: Some(point.id.clone()),
        });
    }
    for relation in relations {
        if let Some(constraint) = project_relation(relation)? {
            constraints.push(constraint);
        }
    }
    for curve in curves.iter().filter(|curve| curve.fixed == Some(true)) {
        let Some(entity) =
            native_stream(&curve.id).and_then(|scope| projected.get(&(scope, curve.record_index)))
        else {
            continue;
        };
        constraints.push(SketchConstraint {
            id: cadmpeg_f3d_native::ids::neutral_sketch_constraint_id(
                &curve.id,
                curve.record_index,
            ),
            sketch: entity.sketch.clone(),
            definition: Definition::Fixed {
                entity: entity.id().clone(),
            },
            driving: None,
            native_ref: Some(curve.id.clone()),
        });
    }
    constraints.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(constraints)
}

struct RectangularPatternSourceDirection {
    direction: [f64; 2],
    count: u32,
    distance: cadmpeg_ir::scalar::Length,
    distance_parameter: Option<cadmpeg_ir::design::ids::ParameterId>,
    count_parameter: Option<cadmpeg_ir::design::ids::ParameterId>,
}

#[derive(Clone, Copy)]
enum RectangularPatternDistanceForm {
    AdjacentSpacing,
    SeedToFinalSpan,
}

fn exact_rectangular_pattern(
    relation: &SketchRelation,
    scope: &str,
    parameters: &[DesignParameter],
    entities: &[&crate::design::sketches::SketchEntity],
    linear_tolerance: f64,
) -> Result<Option<crate::design::sketches::SketchConstraintDefinition>, CodecError> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;
    use cadmpeg_f3d_native::records::sketch_relations::SketchPatternDefinition;

    if crate::design::relation_kinds::sole_constraint_kind(relation).is_none()
        || entities.len() != relation.return_members().len()
    {
        return Ok(None);
    }
    let Some(state) = crate::design::decode::sketch::sketch_pattern_state(relation) else {
        return Ok(None);
    };
    let distance_form = match state.rectangular_flags {
        Some([0, 0, 0]) => RectangularPatternDistanceForm::AdjacentSpacing,
        Some([1, 0, 0]) => RectangularPatternDistanceForm::SeedToFinalSpan,
        _ => return Ok(None),
    };
    let suppressed = state.suppressed;
    let pattern = relation.definition.pattern();
    let Some(SketchPatternDefinition::Rectangular { directions }) = pattern else {
        return Ok(None);
    };
    let project_direction =
        |direction: &cadmpeg_f3d_native::records::sketch_relations::SketchPatternDirection| -> Option<_> {
            let source_direction = direction.direction.get();
            if source_direction[2].abs() > EPS_CONSTRAINTS_EXACT_RECTANGULAR_PATTERN_E9 {
                return None;
            }
            let count_parameter = parameters.iter().find(|parameter| {
                native_stream(&parameter.id) == Some(scope)
                    && direction
                        .count_parameter
                        .is_some_and(|record| parameter.owner_record_index() == Some(record))
            });
            let distance_parameter = parameters.iter().find(|parameter| {
                native_stream(&parameter.id) == Some(scope)
                    && direction
                        .distance_parameter
                        .is_some_and(|record| parameter.owner_record_index() == Some(record))
            });
            let count = direction.evaluated_count.get();
            if count_parameter.is_some_and(|parameter| {
                !scalar_close(parameter.evaluated_value().get(), f64::from(count))
            }) {
                return None;
            }
            let distance =
                cadmpeg_ir::scalar::Length::new(
                    direction.evaluated_distance.get()
                        * crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE,
                );
            let distance = distance?;
            if distance_parameter.is_some_and(|parameter| {
                design_length(parameter)
                    .is_none_or(|value| !scalar_close(value.get(), distance.get()))
            }) {
                return None;
            }
            Some(RectangularPatternSourceDirection {
                direction: [source_direction[0], source_direction[1]],
                count,
                distance,
                distance_parameter: distance_parameter.map(crate::record_ids::neutral_parameter_id),
                count_parameter: count_parameter.map(crate::record_ids::neutral_parameter_id),
            })
        };
    let Some(first) = project_direction(&directions[0]) else {
        return Ok(None);
    };
    let Some(second) = project_direction(&directions[1]) else {
        return Ok(None);
    };
    let source = [first, second];
    if source
        .iter()
        .any(|direction| !scalar_close(direction.direction[0].hypot(direction.direction[1]), 1.0))
    {
        return Ok(None);
    }
    let dot = source[0].direction[0] * source[1].direction[0]
        + source[0].direction[1] * source[1].direction[1];
    if dot.abs() > EPS_CONSTRAINTS_EXACT_RECTANGULAR_PATTERN_E9 {
        return Ok(None);
    }
    let Some(directions) = rectangular_pattern_directions(&source, distance_form)? else {
        return Ok(None);
    };
    let counts = source.each_ref().map(|direction| direction.count);
    let Some(rows) = exact_rectangular_pattern_instances(
        &directions,
        counts,
        entities,
        &suppressed,
        linear_tolerance,
    ) else {
        return Ok(None);
    };
    Ok(Definition::RectangularPattern {
        pattern: crate::design::sketches::SketchRectangularPattern { directions, rows },
    }
    .consistent())
}

fn rectangular_pattern_directions(
    source: &[RectangularPatternSourceDirection; 2],
    distance_form: RectangularPatternDistanceForm,
) -> Result<Option<[crate::design::sketches::SketchPatternDirection; 2]>, CodecError> {
    let make = |source: &RectangularPatternSourceDirection| -> Result<Option<_>, CodecError> {
        let spacing = match distance_form {
            RectangularPatternDistanceForm::AdjacentSpacing => source.distance.get(),
            RectangularPatternDistanceForm::SeedToFinalSpan => {
                if let Some(gaps) = source.count.checked_sub(1_u32).filter(|gaps| *gaps > 0_u32) {
                    source.distance.get() / f64::from(gaps)
                } else {
                    0.0
                }
            }
        };
        if !spacing.is_finite() {
            return Ok(None);
        }
        let distance = source
            .distance_parameter
            .clone()
            .map(|parameter| match distance_form {
                RectangularPatternDistanceForm::AdjacentSpacing => {
                    crate::design::sketches::SketchPatternDistance::Spacing { parameter }
                }
                RectangularPatternDistanceForm::SeedToFinalSpan => {
                    crate::design::sketches::SketchPatternDistance::Span { parameter }
                }
            });
        let count_parameter = source.count_parameter.clone();
        let (Some(direction), Some(spacing)) = (
            cadmpeg_ir::scalar::UnitVector2::new(source.direction),
            cadmpeg_ir::scalar::Length::new(spacing),
        ) else {
            return Ok(None);
        };
        Ok(Some(crate::design::sketches::SketchPatternDirection {
            direction,
            spacing,
            distance,
            count_parameter,
        }))
    };
    let Some(first) = make(&source[0])? else {
        return Ok(None);
    };
    let Some(second) = make(&source[1])? else {
        return Ok(None);
    };
    Ok(Some([first, second]))
}

/// The members of each full-pattern instance of a pattern of `count`
/// instances, the seed first, where `entities` holds the instances whose
/// ordinals `suppressed` does not name. A suppressed instance has no members.
fn pattern_instances<'a, T>(
    entities: &'a [T],
    count: usize,
    suppressed: &[u32],
) -> Option<Vec<Option<&'a [T]>>> {
    let mut ordinals = HashSet::new();
    for ordinal in suppressed {
        let ordinal = usize::try_from(*ordinal).ok()?;
        if ordinal == 0 || ordinal >= count || !ordinals.insert(ordinal) {
            return None;
        }
    }
    let active = count.checked_sub(ordinals.len())?;
    if entities.is_empty()
        || active == 0
        || active == 1 && !ordinals.is_empty()
        || !entities.len().is_multiple_of(active)
    {
        return None;
    }
    let group_len = entities.len().checked_div(active)?;
    let mut groups = entities.chunks_exact(group_len);
    (0..count)
        .map(|ordinal| {
            if ordinals.contains(&ordinal) {
                Some(None)
            } else {
                groups.next().map(Some)
            }
        })
        .collect()
}

fn exact_rectangular_pattern_instances(
    directions: &[crate::design::sketches::SketchPatternDirection; 2],
    counts: [u32; 2],
    entities: &[&crate::design::sketches::SketchEntity],
    suppressed: &[u32],
    linear_tolerance: f64,
) -> Option<Vec<Vec<Vec<cadmpeg_ir::design::ids::SketchEntityId>>>> {
    let instance_count = usize::try_from(counts[0]).ok().and_then(|first| {
        usize::try_from(counts[1])
            .ok()
            .and_then(|second| first.checked_mul(second))
    });
    let slots = pattern_instances(entities, instance_count?, suppressed)?;
    let seed = (*slots.first()?)?;
    let Ok(first_count) = usize::try_from(counts[0]) else {
        return None;
    };
    let mut instances = Vec::new();
    for (position, instance) in slots.into_iter().enumerate() {
        let Some(instance) = instance else {
            instances.push(Vec::new());
            continue;
        };
        let expected = [
            u32::try_from(position.checked_rem(first_count)?).ok()?,
            u32::try_from(position.checked_div(first_count)?).ok()?,
        ];
        let mut matched = false;
        for first in 0..counts[0] {
            for second in 0..counts[1] {
                let indices = [first, second];
                let translation = Point2::new(
                    f64::from(indices[0])
                        * directions[0].spacing.get()
                        * directions[0].direction.get()[0]
                        + f64::from(indices[1])
                            * directions[1].spacing.get()
                            * directions[1].direction.get()[0],
                    f64::from(indices[0])
                        * directions[0].spacing.get()
                        * directions[0].direction.get()[1]
                        + f64::from(indices[1])
                            * directions[1].spacing.get()
                            * directions[1].direction.get()[1],
                );
                if seed.iter().zip(instance).all(|(source, result)| {
                    translated_sketch_geometry_matches(
                        &source.geometry,
                        &result.geometry,
                        translation,
                        linear_tolerance,
                    )
                }) {
                    if matched || indices != expected {
                        return None;
                    }
                    matched = true;
                }
            }
        }
        if !matched {
            return None;
        }
        instances.push(
            instance
                .iter()
                .map(|entity| entity.id().clone())
                .collect::<Vec<_>>(),
        );
    }
    Some(
        (0..first_count)
            .map(|first| {
                instances
                    .iter()
                    .skip(first)
                    .step_by(first_count)
                    .cloned()
                    .collect()
            })
            .collect(),
    )
}

fn exact_text_relation(
    relation: &SketchRelation,
    scope: &str,
    projected: &HashMap<(&str, u32), &crate::design::sketches::SketchEntity>,
) -> Result<Option<crate::design::sketches::SketchConstraintDefinition>, CodecError> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;
    use cadmpeg_f3d_native::records::sketch_relations::SketchPatternDefinition;

    if crate::design::relation_kinds::sole_constraint_kind(relation).is_none() {
        return Ok(None);
    }
    let pattern = relation.definition.pattern();
    Ok(match pattern {
        Some(SketchPatternDefinition::TextFrame { text_reference })
            if relation
                .members()
                .first()
                .map(|member| member.reference.record_index())
                == Some(*text_reference)
                && relation
                    .auxiliary_references()
                    .values()
                    .copied()
                    .eq([*text_reference])
                && relation
                    .return_members()
                    .iter()
                    .map(|member| member.reference.record_index())
                    .eq(relation
                        .members()
                        .iter()
                        .skip(1)
                        .map(|member| member.reference.record_index())) =>
        {
            let Some(text) = projected.get(&(scope, *text_reference)) else {
                return Ok(None);
            };
            if !matches!(text.geometry, SketchGeometry::Text(_)) {
                return Ok(None);
            }
            let mut frame = Vec::new();
            for member in relation.return_members().iter() {
                let Some(entity) = projected.get(&(scope, member.reference.record_index())) else {
                    return Ok(None);
                };
                if entity.id() == text.id() || matches!(entity.geometry, SketchGeometry::Text(_)) {
                    return Ok(None);
                }
                frame.push(entity.id().clone());
            }
            if frame.is_empty() {
                return Ok(None);
            }
            Some(Definition::TextFrame {
                text: text.id().clone(),
                frame,
            })
        }
        Some(SketchPatternDefinition::TextPath {
            text_reference,
            glyph_transforms,
        }) if relation.members().len() == 2
            && relation.members()[1].reference.record_index() == *text_reference
            && relation
                .auxiliary_references()
                .values()
                .copied()
                .eq([*text_reference])
            && relation
                .return_members()
                .iter()
                .map(|member| member.reference.record_index())
                .eq([relation.members()[0].reference.record_index()]) =>
        {
            let Some(path) =
                projected.get(&(scope, relation.members()[0].reference.record_index()))
            else {
                return Ok(None);
            };
            let Some(text) = projected.get(&(scope, *text_reference)) else {
                return Ok(None);
            };
            if path.id() == text.id()
                || matches!(
                    path.geometry,
                    SketchGeometry::Curve(PlanarCurve::Point(_)) | SketchGeometry::Text(_)
                )
                || !matches!(text.geometry, SketchGeometry::Text(_))
                || glyph_transforms.is_empty()
            {
                return Ok(None);
            }
            let mut glyphs = Vec::new();
            for source in glyph_transforms {
                let Some(glyph) = super::components::neutral_motion(source.rows()) else {
                    return Ok(None);
                };
                glyphs.push(glyph);
            }
            Some(Definition::TextPath {
                text: text.id().clone(),
                path: path.id().clone(),
                glyph_transforms: glyphs,
            })
        }
        _ => None,
    })
}

fn exact_circular_pattern(
    relation: &SketchRelation,
    scope: &str,
    parameters: &[DesignParameter],
    members: &[&crate::design::sketches::SketchEntity],
    returned: &[&crate::design::sketches::SketchEntity],
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;
    use cadmpeg_f3d_native::records::sketch_relations::SketchPatternDefinition;

    if crate::design::relation_kinds::sole_constraint_kind(relation).is_none()
        || members.len() != relation.members().len()
        || returned.len() != relation.return_members().len()
    {
        return None;
    }
    let suppressed = crate::design::decode::sketch::sketch_pattern_state(relation)?.suppressed;
    let pattern = relation.definition.pattern();
    let Some(SketchPatternDefinition::Circular {
        angle_parameter,
        count_parameter,
        evaluated_angle,
        evaluated_count,
    }) = pattern
    else {
        return None;
    };
    let angle_parameter = parameters.iter().find(|parameter| {
        native_stream(&parameter.id) == Some(scope)
            && angle_parameter.is_some_and(|record| parameter.owner_record_index() == Some(record))
    });
    let count_parameter = parameters.iter().find(|parameter| {
        native_stream(&parameter.id) == Some(scope)
            && count_parameter.is_some_and(|record| parameter.owner_record_index() == Some(record))
    });
    let angle = cadmpeg_ir::scalar::Angle::from_assigned_real(*evaluated_angle);
    if angle_parameter.is_some_and(|parameter| {
        design_angle(parameter).is_none_or(|value| !scalar_close(value.get(), angle.get()))
    }) || count_parameter.is_some_and(|parameter| {
        !scalar_close(
            parameter.evaluated_value().get(),
            f64::from(evaluated_count.get()),
        )
    }) {
        return None;
    }
    let mut member_ids = HashSet::new();
    for entity in members {
        member_ids.insert(entity.id());
    }
    let mut returned_ids = HashSet::new();
    for entity in returned {
        returned_ids.insert(entity.id());
    }
    if member_ids.len() != members.len()
        || returned_ids.len() != returned.len()
        || member_ids != returned_ids
    {
        return None;
    }
    let mut candidates = Vec::new();
    for center in members.iter().copied() {
        let SketchGeometry::Curve(PlanarCurve::Point(center_position)) = center.geometry else {
            continue;
        };
        let center_position = center_position.get();
        let mut patterned = Vec::new();
        for entity in returned
            .iter()
            .copied()
            .filter(|entity| entity.id() != center.id())
        {
            patterned.push(entity);
        }
        let Ok(count) = usize::try_from(evaluated_count.get()) else {
            return None;
        };
        let Some(slots) = pattern_instances(&patterned, count, &suppressed) else {
            continue;
        };
        let per_instance = f64::from(evaluated_count.get());
        let per_gap = per_instance - 1.0;
        let found_before = candidates.len();
        for seed_index in 0..slots.len() {
            let Some(Some(seed)) = slots.get(seed_index).copied() else {
                continue;
            };
            for (step, divisor) in [
                (CircularStep::PerInstance, per_instance),
                (CircularStep::PerGap, per_gap),
            ] {
                if step == CircularStep::PerGap
                    && (per_gap < 1.0 || scalar_close(per_instance, per_gap))
                {
                    continue;
                }
                let mut instances = Vec::new();
                let mut valid = true;
                for offset in 1..slots.len() {
                    let index = seed_index.checked_add(offset)?.checked_rem(slots.len())?;
                    let instance = slots[index].unwrap_or_default();
                    let step_index = f64_from_index(offset)?;
                    let rotation = evaluated_angle.get() * step_index / divisor;
                    if !seed.iter().zip(instance).all(|(source, result)| {
                        rotated_sketch_geometry_matches(
                            &source.geometry,
                            &result.geometry,
                            center_position,
                            rotation,
                            linear_tolerance,
                        )
                    }) {
                        valid = false;
                        break;
                    }
                    let Some(angle) = cadmpeg_ir::scalar::NonZeroAngle::new(rotation) else {
                        valid = false;
                        break;
                    };
                    let entity_ids: Vec<_> =
                        instance.iter().map(|entity| entity.id().clone()).collect();
                    instances.push(SketchCircularPatternInstance {
                        angle,
                        entities: entity_ids,
                    });
                }
                if valid {
                    let seed_entities: Vec<_> =
                        seed.iter().map(|entity| entity.id().clone()).collect();
                    let center = center.id().clone();
                    candidates.push((center, step, seed_entities, instances));
                }
            }
            if seed_index == 0 && candidates.len() > found_before {
                break;
            }
        }
    }
    candidates.dedup();
    if candidates.len() != 1 {
        return None;
    }
    let (center, step, seed_entities, instances) = candidates.pop()?;
    Definition::CircularPattern {
        pattern: SketchCircularPattern {
            center,
            angle,
            step,
            angle_parameter: angle_parameter.map(crate::record_ids::neutral_parameter_id),
            count_parameter: count_parameter.map(crate::record_ids::neutral_parameter_id),
            seed: seed_entities,
            instances,
        },
    }
    .consistent()
}

fn rotated_sketch_geometry_matches(
    source: &crate::design::sketches::SketchGeometry,
    result: &crate::design::sketches::SketchGeometry,
    center: Point2,
    angle: f64,
    linear_tolerance: f64,
) -> bool {
    let rotate = |point: Point2| {
        let (sin, cos) = angle.sin_cos();
        let u = point.u - center.u;
        let v = point.v - center.v;
        Point2::new(center.u + cos * u - sin * v, center.v + sin * u + cos * v)
    };
    let point_matches = |first: Point2, second: Point2| {
        let first = rotate(first);
        scalar_within(first.u, second.u, linear_tolerance)
            && scalar_within(first.v, second.v, linear_tolerance)
    };
    mapped_sketch_geometry_matches(source, result, point_matches, angle, linear_tolerance)
}

fn scalar_within(first: f64, second: f64, tolerance: f64) -> bool {
    scalar_close(first, second) || (first - second).abs() <= tolerance
}

pub(crate) fn scalar_close(first: f64, second: f64) -> bool {
    scalar_close_at(first, second, EPS_CONSTRAINTS_SCALAR_CLOSE_E9)
}

pub(crate) fn scalar_close_at(first: f64, second: f64, eps: f64) -> bool {
    first.is_finite()
        && second.is_finite()
        && (first - second).abs() <= eps * (1.0 + first.abs().max(second.abs()))
}

fn translated_sketch_geometry_matches(
    source: &crate::design::sketches::SketchGeometry,
    result: &crate::design::sketches::SketchGeometry,
    translation: Point2,
    linear_tolerance: f64,
) -> bool {
    let point_matches = |first: Point2, second: Point2| {
        scalar_within(first.u + translation.u, second.u, linear_tolerance)
            && scalar_within(first.v + translation.v, second.v, linear_tolerance)
    };
    mapped_sketch_geometry_matches(source, result, point_matches, 0.0, linear_tolerance)
}

/// Whether `result` is `source` under a map that `point_matches` recognizes and
/// that turns directions by `turn`. Arc angles agree up to whole turns, within
/// the angle that `linear_tolerance` subtends on the arc. Radii agree within
/// `linear_tolerance`; NURBS knots and weights do not change.
fn mapped_sketch_geometry_matches(
    source: &crate::design::sketches::SketchGeometry,
    result: &crate::design::sketches::SketchGeometry,
    point_matches: impl Fn(Point2, Point2) -> bool,
    turn: f64,
    linear_tolerance: f64,
) -> bool {
    let angle_matches = |first: f64, second: f64, tolerance: f64| {
        let delta = f64::rem_euclid(first + turn - second, std::f64::consts::TAU);
        scalar_within(delta, 0.0, tolerance)
            || scalar_within(delta, std::f64::consts::TAU, tolerance)
    };
    match (source, result) {
        (
            SketchGeometry::Curve(PlanarCurve::Point(first)),
            SketchGeometry::Curve(PlanarCurve::Point(second)),
        ) => point_matches(first.get(), second.get()),
        (
            SketchGeometry::Curve(PlanarCurve::Line { start: a, end: b }),
            SketchGeometry::Curve(PlanarCurve::Line { start: c, end: d }),
        ) => point_matches(a.get(), c.get()) && point_matches(b.get(), d.get()),
        (
            SketchGeometry::Curve(PlanarCurve::Circle {
                center: a,
                radius: ar,
            }),
            SketchGeometry::Curve(PlanarCurve::Circle {
                center: b,
                radius: br,
            }),
        ) => point_matches(a.get(), b.get()) && scalar_within(ar.get(), br.get(), linear_tolerance),
        (
            SketchGeometry::Curve(PlanarCurve::Arc {
                center: a,
                radius: ar,
                start: as_,
                end: ae,
            }),
            SketchGeometry::Curve(PlanarCurve::Arc {
                center: b,
                radius: br,
                start: bs,
                end: be,
            }),
        ) => {
            let angular_tolerance = linear_tolerance / ar.get().abs().min(br.get().abs());
            point_matches(a.get(), b.get())
                && scalar_within(ar.get(), br.get(), linear_tolerance)
                && angle_matches(as_.get(), bs.get(), angular_tolerance)
                && angle_matches(ae.get(), be.get(), angular_tolerance)
        }
        (
            SketchGeometry::Curve(PlanarCurve::Nurbs(first)),
            SketchGeometry::Curve(PlanarCurve::Nurbs(second)),
        ) => first.is_same_curve(
            second,
            Sense::Forward,
            ParameterRelation::Affine,
            EPS_CONSTRAINTS_SCALAR_CLOSE_E9,
            point_matches,
        ),
        _ => false,
    }
}

fn fixed_points<'a>(
    points: &'a [SketchPoint],
    entities: &'a [crate::design::sketches::SketchEntity],
) -> impl Iterator<
    Item = (
        &'a SketchPoint,
        Option<&'a crate::design::sketches::SketchEntity>,
    ),
> {
    let mut by_native_ref: HashMap<&str, &crate::design::sketches::SketchEntity> = HashMap::new();
    for entity in entities {
        if let Some(native_ref) = entity.native_ref.as_deref() {
            by_native_ref.entry(native_ref).or_insert(entity);
        }
    }
    points
        .iter()
        .filter(|point| point.fixed_form())
        .map(move |point| {
            let entity = native_stream(&point.id)
                .and_then(|_| by_native_ref.get(point.id.as_str()).copied());
            (point, entity)
        })
}

/// A Fixed relation for each point of `points` of the fixed form that sets
/// no flag lane but lane 3, that no relation of `relations` names in either
/// member run, and that projects to a point of a spatial sketch of
/// `entities` that no relation or dimension of `constraints` uses.
pub(crate) fn spatial_fixed_point_constraints(
    points: &[SketchPoint],
    relations: &[SketchRelation],
    entities: &[crate::design::sketches::SpatialSketchEntity],
    constraints: &[crate::design::sketches::SpatialSketchConstraint],
) -> Vec<crate::design::sketches::SpatialSketchConstraint> {
    use crate::design::sketches::{
        SpatialSketchConstraintDefinition as Definition, SpatialSketchGeometry,
    };
    let used = constraints
        .iter()
        .flat_map(|constraint| point_operands(&constraint.definition))
        .collect::<std::collections::BTreeSet<_>>();
    let named = constraints
        .iter()
        .filter_map(|constraint| match &constraint.definition {
            Definition::Native { operands, .. } => Some(operands),
            _ => None,
        })
        .flatten()
        .filter_map(|operand| operand.native_ref.as_deref())
        .collect::<std::collections::BTreeSet<_>>();
    let mut members = std::collections::BTreeSet::new();
    for relation in relations {
        let Some(stream) = native_stream(&relation.id) else {
            continue;
        };
        members.extend(
            relation
                .members()
                .iter()
                .map(|member| (stream, member.reference.record_index())),
        );
        members.extend(
            relation
                .return_members()
                .iter()
                .map(|member| (stream, member.reference.record_index())),
        );
    }
    let mut point_entities: HashMap<&str, &crate::design::sketches::SpatialSketchEntity> =
        HashMap::new();
    for entity in entities {
        if matches!(entity.geometry, SpatialSketchGeometry::Point { .. }) {
            if let Some(native_ref) = entity.native_ref.as_deref() {
                point_entities.entry(native_ref).or_insert(entity);
            }
        }
    }
    points
        .iter()
        .filter(|point| {
            point.fixed_form()
                && point
                    .stored_flags()
                    .iter()
                    .enumerate()
                    .all(|(lane, set)| *set == (lane == 3))
                && !named.contains(point.id.as_str())
                && native_stream(&point.id)
                    .is_some_and(|stream| !members.contains(&(stream, point.record_index)))
        })
        .filter_map(|point| {
            let entity = point_entities.get(point.id.as_str()).copied()?;
            (!used.contains(entity.id())).then(|| {
                crate::design::sketches::SpatialSketchConstraint {
                    id: cadmpeg_f3d_native::ids::neutral_sketch_constraint_id(
                        &point.id,
                        point.record_index,
                    ),
                    sketch: entity.sketch.clone(),
                    definition: Definition::Fixed {
                        entity: entity.id().clone(),
                    },
                    driving: None,
                    native_ref: Some(point.id.clone()),
                }
            })
        })
        .collect()
}

fn point_operands(
    definition: &crate::design::sketches::SpatialSketchConstraintDefinition,
) -> Vec<&cadmpeg_ir::design::ids::SpatialSketchEntityId> {
    use crate::design::sketches::SpatialSketchConstraintDefinition as Definition;
    match definition {
        Definition::Fixed { entity } => vec![entity],
        Definition::Coincident { first, second }
        | Definition::Tangent { first, second }
        | Definition::PointDistance { first, second, .. } => vec![first, second],
        Definition::Symmetric {
            first,
            second,
            axis,
        } => vec![first, second, axis],
        Definition::PointOnSurface { point, .. }
        | Definition::Midpoint { point, .. }
        | Definition::PointLineDistance { point, .. } => vec![point],
        Definition::SplineGroup { entities } => entities.iter().collect(),
        Definition::Offset {
            sources, results, ..
        } => sources.iter().chain(results).collect(),
        _ => Vec::new(),
    }
}

/// The losses of the points of `points` that set flag lane 3, per stream: one
/// for the points of the fixed form that project to a planar sketch entity of
/// `entities`, or that state a Fixed relation of `spatial`, one for the other
/// points of that form, and one for the points that set lane 3 and clear
/// lane 5 outside it. The last loss omits a point whose incident curves are
/// all fixed curves of `curves`: those curves state the fixed state of the
/// point.
pub(crate) fn fixed_point_losses(
    points: &[SketchPoint],
    curves: &[SketchCurveIdentity],
    entities: &[crate::design::sketches::SketchEntity],
    spatial: &[crate::design::sketches::SpatialSketchConstraint],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    fn stream(point: &SketchPoint) -> &str {
        native_stream(&point.id).unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM)
    }
    let stated = spatial
        .iter()
        .filter(|constraint| {
            matches!(
                constraint.definition,
                crate::design::sketches::SpatialSketchConstraintDefinition::Fixed { .. }
            )
        })
        .filter_map(|constraint| constraint.native_ref.as_deref())
        .collect::<std::collections::BTreeSet<_>>();
    let mut counts = std::collections::BTreeMap::<&str, [NamedRecords; 3]>::new();
    for (point, entity) in fixed_points(points, entities) {
        let projected = entity.is_some() || stated.contains(point.id.as_str());
        counts.entry(stream(point)).or_default()[usize::from(!projected)].push(&point.id);
    }
    let fixed_curves = curves
        .iter()
        .filter(|curve| curve.fixed == Some(true))
        .filter_map(|curve| Some((native_stream(&curve.id)?, curve.record_index)))
        .collect::<std::collections::BTreeSet<_>>();
    let ends_fixed_curves = |point: &SketchPoint| {
        let incident = &point.companion().incident_curves;
        !incident.is_empty()
            && incident
                .iter()
                .all(|&curve| fixed_curves.contains(&(stream(point), curve)))
    };
    for point in points
        .iter()
        .filter(|point| point.fixed_lane_outside_form() && !ends_fixed_curves(point))
    {
        counts.entry(stream(point)).or_default()[2].push(&point.id);
    }
    let mut losses = Vec::new();
    for (stream, [projected, unprojected, outside]) in counts {
        if !projected.is_empty() {
            losses.push(crate::loss::F3dLossCode::SketchFixedPointAssumed.note_records(
                &projected,
                &format!("sketch point(s) in {stream} have the form that f3d.md §3.1 gives for a fixed point; each projects to a planar sketch entity, or to a point of a spatial sketch that sets no other flag lane, that no relation names, and that no stated relation or dimension uses, is read as a fixed point, and states a Fixed relation."),
            ));
        }
        if !unprojected.is_empty() {
            losses.push(crate::loss::F3dLossCode::SketchFixedPointUnprojected.note_records(
                &unprojected,
                &format!("sketch point(s) in {stream} have the form that f3d.md §3.1 gives for a fixed point but project to no planar sketch entity and to no point of a spatial sketch that sets no other flag lane, that no relation names, and that no stated relation or dimension uses; the reader emits no Fixed relation for them."),
            ));
        }
        if !outside.is_empty() {
            losses.push(crate::loss::F3dLossCode::SketchFixedLaneUnassigned.note_records(
                &outside,
                &format!("sketch point(s) in {stream} store `1` in flag lane 3 and `0` in lane 5 without the form that f3d.md §3.1 gives for a fixed point, and a curve that ends at each is not fixed or the point ends no curve; the reader emits no Fixed relation for them, and their native flags keep lane 3."),
            ));
        }
    }
    losses
}

#[cfg(test)]
mod tests;
