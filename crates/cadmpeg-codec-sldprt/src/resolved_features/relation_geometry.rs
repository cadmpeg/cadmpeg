//! Relation point and solved geometry projection.

use super::curves::slot_curve_and_center_indices;
use super::endpoints::{inferred_point_coordinates_by_index, legacy_undetailed_profile_line};
use super::grid::{quantize, GridPoint};
use super::markers::{
    marker_is_geometry_locus, marker_native_code, spatial_relation_marker_coordinates,
};
use super::names::operand_kind_name;
use super::operands::{
    coordinate_line_endpoints_with_linked_point, linked_coordinate_line_endpoints,
};
use super::relation_loci::{
    line_line_angle, line_line_distance, marker_point_locus,
    marker_transform_candidates_by_feature, point_line_distance_value, profile_axis_for_relation,
    profile_loci_by_marker, profile_locus_point, relation_contradicts_geometry,
    relation_operand_marker, same_dimension_angle, same_dimension_length,
    typed_relation_definition, typed_relation_definition_with_profile_axis,
    unoriented_line_line_angle,
};
use super::relation_records::{
    relation_uses_dynamic_operands, relation_uses_solver_points, CircleHandleDrivers,
};
use super::sketch_lists::curve_record_markers;
use super::transforms::{
    feature_sketch_marker_transform, marker_entities, sketch_entity_locus_points,
    MarkerEntityFilter, ProfileAxis, SketchLocusRole,
};
use super::typed_relations::{
    current_undetailed_bounded_curve_is_line, marker_curve_endpoint_markers,
    marker_relation_contradicts_geometry, native_marker_relation_definition,
    typed_marker_relation_definition_in_sketch,
};
use crate::brep::graph::LINEAR_RESOLUTION_MM;
use crate::records::operand_tag::NativeOperandTag;
use crate::records::{
    FeatureInputLane, FeatureInputOperand, FeatureInputOperandKind, FeatureInputRelationFamily,
    FeatureInputRelationInstance, FeatureInputScalar, FeatureInputScalarRole, SketchInputEntity,
    SketchInputKind, SketchRelationKind,
};
use cadmpeg_core::convert::f64_from_i64;
use cadmpeg_core::decode::{index_from_u64, u64_from_index, DecodeContext, View};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::sketches::{
    SketchConstraint, SketchConstraintDefinitionInput, SketchConstraintId, SketchEntity,
    SketchEntityId, SketchGeometry, SketchGeometryDefinition, SketchLocus, SketchNativeOperand,
    SpatialSketch, SpatialSketchConstraint, SpatialSketchConstraintDefinitionInput,
    SpatialSketchEntity, SpatialSketchEntityId, SpatialSketchGeometry,
    SpatialSketchGeometryDefinition,
};
use std::collections::{BTreeMap, HashMap, HashSet};

pub(super) const RELATION_PARAMETER_ID_PROPERTY: &str = "sldprt_relation_id";
pub(super) const RELATION_PARAMETER_ROLE_PROPERTY: &str = "sldprt_relation_parameter_role";
pub(super) const RELATION_PARAMETER_ROLE_REFERENCE: &str = "reference";
pub(super) const RELATION_PARAMETER_ROLE_DRIVING: &str = "driving";
pub(super) const RELATION_DISPLAY_SCALAR_ID_PROPERTY: &str = "sldprt_display_scalar_id";

pub(crate) fn is_reference_relation_parameter(
    parameter: &cadmpeg_ir::features::parameters::DesignParameter,
) -> bool {
    parameter
        .properties
        .get(RELATION_PARAMETER_ROLE_PROPERTY)
        .map(String::as_str)
        == Some(RELATION_PARAMETER_ROLE_REFERENCE)
}

fn relation_native_kind(family: FeatureInputRelationFamily) -> cadmpeg_core::text::NonBlankString {
    use cadmpeg_core::nonblank_literal;
    match family {
        FeatureInputRelationFamily::LineLineDistance => nonblank_literal!("sgLLDist"),
        FeatureInputRelationFamily::PointPointDistance => nonblank_literal!("sgPntPntDist"),
        FeatureInputRelationFamily::PointLineDistance => nonblank_literal!("sgPntLineDist"),
        FeatureInputRelationFamily::PointPointHorizontalDistance => {
            nonblank_literal!("sgPntPntHorDist")
        }
        FeatureInputRelationFamily::PointPointVerticalDistance => {
            nonblank_literal!("sgPntPntVertDist")
        }
        FeatureInputRelationFamily::Angle => nonblank_literal!("sgAnglDim"),
        FeatureInputRelationFamily::CircleDiameter => nonblank_literal!("sgCircleDim"),
    }
}

fn spatial_point_line_distance(point: Point3, start: Point3, end: Point3) -> Option<f64> {
    let direction = Vector3::new(end.x - start.x, end.y - start.y, end.z - start.z);
    let length = direction.norm();
    if !length.is_finite() || length == 0.0 {
        return None;
    }
    let offset = Vector3::new(point.x - start.x, point.y - start.y, point.z - start.z);
    Some(
        Vector3::new(
            offset.y * direction.z - offset.z * direction.y,
            offset.z * direction.x - offset.x * direction.z,
            offset.x * direction.y - offset.y * direction.x,
        )
        .norm()
            / length,
    )
}

fn ensure_spatial_relation_point(
    entities: &mut Vec<SpatialSketchEntity>,
    sketch: &cadmpeg_ir::sketches::SpatialSketchId,
    marker: &crate::records::SketchInputEntity,
    position: Point3,
) -> Option<SpatialSketchEntityId> {
    let mut matches = entities.iter().filter(|entity| {
        entity.sketch == *sketch && entity.native_ref.as_deref() == Some(marker.id())
    });
    let first = matches.next();
    if matches.next().is_some() || first.is_some_and(|entity| {
        !matches!(*entity.geometry.definition(),
            SpatialSketchGeometryDefinition::Point { position: candidate } if candidate == position
        )
    }) {
        return None;
    }
    if let Some(entity) = first {
        return Some(entity.id().clone());
    }
    let id_text = format!("{}:relation-point:{}", sketch.as_str(), marker.offset());
    let Ok(id) = SpatialSketchEntityId::mint(id_text) else {
        return None;
    };
    let entity_id = id.clone();
    let sketch_id = sketch.clone();
    let native_ref = marker.id().to_string();
    let geometry =
        SpatialSketchGeometry::try_from(SpatialSketchGeometryDefinition::Point { position })
            .ok()?;
    entities.push(
        SpatialSketchEntity::new(entity_id, sketch_id, geometry)
            .with_construction(true)
            .with_native_ref(Some(native_ref)),
    );
    Some(id)
}

fn spatial_relation_point_line_entities(
    relation: &FeatureInputRelationInstance,
    sketch: &cadmpeg_ir::sketches::SpatialSketchId,
    parameter: &cadmpeg_ir::features::parameters::DesignParameter,
    lane: &FeatureInputLane,
    entities: &mut Vec<SpatialSketchEntity>,
) -> Option<(SpatialSketchEntityId, SpatialSketchEntityId)> {
    let value = parameter.value.as_ref()?;
    let expected = match value {
        cadmpeg_ir::features::parameters::ParameterValue::Length(length) => length.get().abs(),
        _ => return None,
    };
    let point_candidates = lane
        .sketch_entities
        .iter()
        .filter(|marker| marker.feature_ref.as_deref() == Some(relation.feature_ref.as_str()))
        .filter_map(|marker| {
            let offset = usize::try_from(marker.offset()).ok()?;
            let code = marker_native_code(&lane.native_payload, offset)?;
            matches!(code, 2..=5).then_some(())?;
            Some((
                marker,
                spatial_relation_marker_coordinates(&lane.native_payload, offset)?,
            ))
        });
    let mut point_markers = Vec::new();
    for candidate in point_candidates {
        point_markers.push(candidate);
    }
    point_markers.sort_unstable_by_key(|(left, _)| left.offset());
    let point_operand = relation.operands.first()?;
    let point_marker = point_operand
        .entity_ref
        .as_deref()
        .and_then(|entity_ref| {
            point_markers
                .iter()
                .find(|(marker, _)| marker.id() == entity_ref)
        })
        .or_else(|| point_markers.get(usize::from(point_operand.entity_index)))?;
    let (point_marker, point) = *point_marker;

    let line_candidates = lane
        .sketch_entities
        .iter()
        .filter(|marker| {
            marker.feature_ref.as_deref() == Some(relation.feature_ref.as_str())
                && marker.object_index().is_some()
        })
        .filter_map(|marker| {
            let offset = usize::try_from(marker.offset()).ok()?;
            (marker_native_code(&lane.native_payload, offset) == Some(0)).then_some(())?;
            Some((
                marker,
                spatial_relation_marker_coordinates(&lane.native_payload, offset)?,
            ))
        });
    let mut line_markers = Vec::new();
    for candidate in line_candidates {
        line_markers.push(candidate);
    }
    line_markers.sort_unstable_by_key(|(left, _)| left.offset());
    let mut line_matches = line_markers.chunks_exact(2).filter_map(|pair| {
        let ((first_marker, first), (second_marker, second)) = (pair[0], pair[1]);
        (first != second
            && spatial_point_line_distance(point, first, second)
                .is_some_and(|distance| same_dimension_length(distance, expected)))
        .then_some((first_marker, first, second_marker, second))
    });
    let (Some((start_marker, start, end_marker, end)), None) =
        (line_matches.next(), line_matches.next())
    else {
        return None;
    };

    let start_id = ensure_spatial_relation_point(entities, sketch, start_marker, start)?;
    let end_id = ensure_spatial_relation_point(entities, sketch, end_marker, end)?;
    let point_id = ensure_spatial_relation_point(entities, sketch, point_marker, point)?;
    let existing_line_id = entities
        .iter()
        .find(|entity| {
            entity.sketch == *sketch
                && matches!(
                    *entity.geometry.definition(),
                    SpatialSketchGeometryDefinition::Line { .. }
                )
                && matches!(entity.endpoint_refs.as_slice(), [first, second]
                    if (first == start_id.as_str() && second == end_id.as_str())
                        || (first == end_id.as_str() && second == start_id.as_str()))
        })
        .map(SpatialSketchEntity::id);
    let line_id = if let Some(line_id) = existing_line_id {
        line_id.clone()
    } else {
        let id_text = format!("{}:relation-line", relation.id);
        let Ok(id) = SpatialSketchEntityId::mint(id_text) else {
            return None;
        };
        let entity_id = id.clone();
        let sketch_id = sketch.clone();
        let geometry_ref = format!("{}:relation-line", relation.id);
        let start_ref = start_id.as_str().to_string();
        let end_ref = end_id.as_str().to_string();
        let geometry =
            SpatialSketchGeometry::try_from(SpatialSketchGeometryDefinition::Line { start, end })
                .ok()?;
        entities.push(
            SpatialSketchEntity::new(entity_id, sketch_id, geometry)
                .with_construction(true)
                .with_geometry_ref(Some(geometry_ref))
                .with_endpoint_refs(vec![start_ref, end_ref]),
        );
        id
    };
    Some((point_id, line_id))
}

/// Project spatial-feature relation records while retaining native records
/// whenever the source marker roster cannot identify complete neutral geometry.
pub(crate) fn project_spatial_relation_bindings(
    constraints: &mut Vec<SpatialSketchConstraint>,
    entities: &mut Vec<SpatialSketchEntity>,
    sketches: &[SpatialSketch],
    features: &[cadmpeg_ir::features::Feature],
    parameters: &[cadmpeg_ir::features::parameters::DesignParameter],
    lanes: &[FeatureInputLane],
) {
    let mut spatial_sketch_ids = HashSet::new();
    for sketch in sketches {
        spatial_sketch_ids.insert(&sketch.id);
    }
    let mut sketches_by_feature = HashMap::new();
    for feature in features {
        let cadmpeg_ir::features::FeatureDefinition::Operation(
            cadmpeg_ir::features::FeatureOperation::SpatialSketch {
                sketch: Some(sketch),
            },
        ) = feature.evaluation.definition()
        else {
            continue;
        };
        if !spatial_sketch_ids.contains(sketch) {
            continue;
        }
        let Some(native_ref) = feature.native_ref.as_deref() else {
            continue;
        };
        sketches_by_feature.insert(native_ref, sketch);
    }
    let relation_parameters = owned_relation_parameters(features, parameters, lanes);
    let mut parameters_by_id = HashMap::new();
    for parameter in parameters {
        parameters_by_id.insert(&parameter.id, parameter);
    }
    let mut constraints_by_native_ref = HashMap::<String, usize>::new();
    for (index, constraint) in constraints.iter().enumerate() {
        if let Some(native_ref) = constraint.native_ref.as_deref() {
            if !constraints_by_native_ref.contains_key(native_ref) {
                let key = native_ref.to_string();
                constraints_by_native_ref.insert(key, index);
            }
        }
    }
    for lane in lanes {
        let lane_key = lane
            .id
            .rsplit_once('#')
            .map_or(lane.id.as_str(), |(_, key)| key);
        for relation in &lane.relation_instances {
            let Some(sketch) = sketches_by_feature.get(relation.feature_ref.as_str()) else {
                continue;
            };
            let parameter_id = relation_parameters
                .get(&relation.id)
                .and_then(Option::as_ref);
            let parameter = parameter_id
                .and_then(|parameter| parameters_by_id.get(parameter))
                .copied();
            let typed_definition =
                if relation.family == FeatureInputRelationFamily::PointLineDistance {
                    if let (Some(parameter), Some(parameter_id)) = (parameter, parameter_id) {
                        spatial_relation_point_line_entities(
                            relation, sketch, parameter, lane, entities,
                        )
                        .map(|(point, line)| (point, line, parameter_id))
                    } else {
                        None
                    }
                } else {
                    None
                };
            let native_kind = relation_native_kind(relation.family);
            let definition = if let Some((point, line, parameter_id)) = typed_definition {
                SpatialSketchConstraintDefinitionInput::PointLineDistance {
                    point,
                    line,
                    parameter: parameter_id.clone(),
                }
            } else {
                let mut operands = Vec::new();
                for operand in &relation.operands {
                    let native_ref = operand.entity_ref.as_deref().map(str::to_owned);
                    operands.push(SketchNativeOperand {
                        native_kind: operand_kind_name(operand.kind),
                        field: None,
                        object_index: Some(u32::from(operand.entity_index)),
                        native_ref,
                    });
                }
                SpatialSketchConstraintDefinitionInput::Native {
                    native_kind,
                    native_state: None,
                    parameter: parameter_id.cloned(),
                    operands,
                }
            };
            let Ok(definition) =
                cadmpeg_ir::sketches::SpatialSketchConstraintDefinition::try_from(definition)
            else {
                continue;
            };
            let id_text = format!(
                "sldprt:model:spatial-sketch-constraint#relation:{lane_key}:{}",
                relation.offset
            );
            let projected = SpatialSketchConstraint {
                id: match SketchConstraintId::mint(id_text) {
                    Ok(id) => id,
                    Err(_) => continue,
                },
                sketch: (*sketch).clone(),
                definition,
                native_ref: Some(relation.id.clone()),
            };
            if let Some(index) = constraints_by_native_ref.get(relation.id.as_str()).copied() {
                if matches!(
                    constraints[index].definition.kind(),
                    SpatialSketchConstraintDefinitionInput::Native { .. }
                ) && !matches!(
                    projected.definition.kind(),
                    SpatialSketchConstraintDefinitionInput::Native { .. }
                ) {
                    constraints[index] = projected;
                }
            } else {
                let key = relation.id.clone();
                constraints_by_native_ref.insert(key, constraints.len());
                constraints.push(projected);
            }
        }
    }
}

/// Adds every marker linked to or from a member of `referenced` until no
/// marker is added.
fn close_over_links<'a>(
    markers_by_id: &HashMap<&'a str, &'a SketchInputEntity>,
    referenced: &mut HashSet<&'a str>,
) {
    loop {
        let mut linked = Vec::new();
        for marker in markers_by_id.values() {
            let marker_referenced = referenced.contains(marker.id());
            for link in marker.links() {
                let adjacent = if marker_referenced {
                    Some(link.entity_ref.as_str())
                } else if referenced.contains(link.entity_ref.as_str()) {
                    Some(marker.id())
                } else {
                    None
                };
                if let Some(id) = adjacent.filter(|id| !referenced.contains(id)) {
                    linked.push(id);
                }
            }
        }
        if linked.is_empty() {
            break;
        }
        referenced.extend(linked);
    }
}

/// The decision of [`project_relation_point_geometry`] on each point marker
/// it reaches: the sketch entities hold the point, or a note says why they
/// do not.
#[derive(Debug, Default)]
pub(crate) struct RelationPointNotes(BTreeMap<String, Option<cadmpeg_ir::report::loss::LossNote>>);

impl RelationPointNotes {
    /// The sketch entities hold the marker's point.
    fn hold(&mut self, marker: &str) {
        self.0.insert(marker.to_owned(), None);
    }

    fn charge(&mut self, marker: &str, note: cadmpeg_ir::report::loss::LossNote) {
        self.0.insert(marker.to_owned(), Some(note));
    }

    /// Takes the decisions of a later pass: its decision on a marker replaces
    /// the one held, so a marker the later pass draws loses its note.
    pub(crate) fn extend(&mut self, later: Self) {
        self.0.extend(later.0);
    }

    /// The notes of the markers whose points are not drawn, in marker order.
    pub(crate) fn into_notes(self) -> impl Iterator<Item = cadmpeg_ir::report::loss::LossNote> {
        self.0.into_values().flatten()
    }
}

/// The id prefix of a relation point that [`project_relation_point_geometry`]
/// draws.
pub(super) const RELATION_POINT_PREFIX: &str = "sldprt:model:sketch-entity#relation-point:";

/// The id prefix of a relation point drawn for a marker that only a
/// list-read record whose stored code is a relation reaches.
const LISTED_RELATION_POINT_PREFIX: &str = "sldprt:model:sketch-entity#relation-point:listed:";

/// Whether `entity` is a relation point drawn for a marker that only a
/// list-read record reaches.
pub(super) fn is_listed_relation_point(entity: &SketchEntity) -> bool {
    entity
        .id()
        .as_str()
        .starts_with(LISTED_RELATION_POINT_PREFIX)
}

/// The markers a relation reaches without a list-read record: each relation
/// operand, each marker of relation kind, and the markers linked to them.
fn main_relation_reach(lanes: &[FeatureInputLane]) -> HashSet<&str> {
    let mut markers_by_id = HashMap::new();
    let mut reach = HashSet::new();
    for lane in lanes {
        for marker in &lane.sketch_entities {
            markers_by_id.insert(marker.id(), marker);
            if matches!(marker.kind(), SketchInputKind::Relation(_)) {
                reach.insert(marker.id());
            }
        }
        for operand in lane
            .relation_instances
            .iter()
            .flat_map(|relation| &relation.operands)
        {
            if let Some(id) = operand.entity_ref.as_deref() {
                reach.insert(id);
            }
        }
    }
    close_over_links(&markers_by_id, &mut reach);
    reach
}

/// Materialize relation-addressed point geometry omitted from selected profile streams.
///
/// A point marker that a relation reaches as on main (a relation operand, a
/// marker of relation kind, and the markers linked to them) is placed as on
/// main: at the unique fitted marker-transform place, else at the sketch
/// frame's reading. A point marker reached only through a list-read record
/// whose stored code is a relation (DI-77) is drawn only in a sketch read
/// from its own lane. It is placed where the two readings agree within the
/// linear resolution, or where only one exists, by a fit that leaves out the
/// relation points already drawn; where they differ, at the one place that
/// a curve end or centre of its sketch or a vertex or circular-edge centre of
/// `solid` marks. A marker whose feature's sketch is found and whose point
/// is not drawn gets a note.
pub(crate) fn project_relation_point_geometry(
    entities: &mut Vec<SketchEntity>,
    sketches: &[cadmpeg_ir::sketches::Sketch],
    features: &[cadmpeg_ir::features::Feature],
    lanes: &[FeatureInputLane],
    solid: &super::stream_readings::SolidEdges,
) -> RelationPointNotes {
    const NATIVE_TO_IR: f64 = 1000.0;
    const QUANTUM: f64 = 1.0e-8;

    let mut decisions = RelationPointNotes::default();
    let mut sketches_by_feature = HashMap::new();
    for feature in features {
        let cadmpeg_ir::features::FeatureDefinition::Operation(
            cadmpeg_ir::features::FeatureOperation::Sketch {
                sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(Some(sketch)),
            },
        ) = feature.evaluation.definition()
        else {
            continue;
        };
        let Some(native_ref) = feature.native_ref.as_deref() else {
            continue;
        };
        let sketch_id = sketch.clone();
        sketches_by_feature.insert(native_ref, sketch_id);
    }
    let transforms = marker_transform_candidates_by_feature(features, sketches, entities, lanes);
    // The fit of an added point leaves out every relation point drawn before,
    // which come from the same markers.
    let added_transforms = entities
        .iter()
        .any(|entity| entity.id().as_str().starts_with(RELATION_POINT_PREFIX))
        .then(|| {
            let independent = entities
                .iter()
                .filter(|entity| !entity.id().as_str().starts_with(RELATION_POINT_PREFIX))
                .cloned()
                .collect::<Vec<_>>();
            marker_transform_candidates_by_feature(features, sketches, &independent, lanes)
        });
    let mut frame_transforms = HashMap::new();
    let mut markers_by_id = HashMap::new();
    for marker in lanes.iter().flat_map(|lane| &lane.sketch_entities) {
        markers_by_id.insert(marker.id(), marker);
    }
    let mut point_operands = HashSet::new();
    let mut curve_operands = HashSet::new();
    let mut listed_relations = Vec::new();
    for lane in lanes {
        for relation in &lane.relation_instances {
            let count = match relation.family {
                FeatureInputRelationFamily::PointPointDistance
                | FeatureInputRelationFamily::PointPointHorizontalDistance
                | FeatureInputRelationFamily::PointPointVerticalDistance => 2,
                FeatureInputRelationFamily::PointLineDistance => 1,
                _ => 0,
            };
            for operand in relation.operands.iter().take(count) {
                let Some(id) = operand.entity_ref.as_deref() else {
                    continue;
                };
                point_operands.insert(id);
            }
            let first = match relation.family {
                FeatureInputRelationFamily::LineLineDistance
                | FeatureInputRelationFamily::Angle => 0,
                FeatureInputRelationFamily::PointLineDistance => 1,
                _ => relation.operands.len(),
            };
            for operand in relation.operands.iter().skip(first) {
                let Some(id) = operand.entity_ref.as_deref() else {
                    continue;
                };
                curve_operands.insert(id);
            }
        }
        for marker in &lane.sketch_entities {
            // A list-curve reading (DI-77) replaces the kind, not the stored
            // relation code: the points the record's links reach stay drawn,
            // and the record itself stays a curve.
            if !matches!(marker.kind(), SketchInputKind::Relation(_))
                && matches!(marker.stored_kind(), SketchInputKind::Relation(_))
            {
                listed_relations.push(marker.id());
            }
        }
    }
    let referenced = main_relation_reach(lanes);
    let mut point_reach = referenced.clone();
    point_reach.extend(listed_relations);
    close_over_links(&markers_by_id, &mut point_reach);
    for lane in lanes {
        let lane_key = lane
            .id
            .rsplit_once('#')
            .map_or(lane.id.as_str(), |(_, key)| key);
        for marker in &lane.sketch_entities {
            let qualified_point = point_operands.contains(marker.id());
            let has_existing_point = entities.iter().any(|entity| {
                (entity.native_ref.as_deref() == Some(marker.id())
                    || entity.geometry_ref.as_deref() == Some(marker.id()))
                    && matches!(
                        *entity.geometry.definition(),
                        SketchGeometryDefinition::Point { .. }
                    )
            });
            if !point_reach.contains(marker.id())
                || !(qualified_point
                    && matches!(
                        marker.kind(),
                        SketchInputKind::Point
                            | SketchInputKind::ConstrainedPoint
                            | SketchInputKind::LineOrCircle
                            | SketchInputKind::Arc
                    )
                    || matches!(
                        marker.kind(),
                        SketchInputKind::Point | SketchInputKind::ConstrainedPoint
                    ))
            {
                continue;
            }
            if has_existing_point
                || entities.iter().any(|entity| {
                    entity
                        .endpoint_refs
                        .iter()
                        .any(|reference| reference == marker.id())
                })
            {
                decisions.hold(marker.id());
                continue;
            }
            let (Some(feature), Some([u, v])) = (
                marker.feature_ref.as_deref(),
                marker
                    .coordinates_m
                    .map(cadmpeg_ir::units::FiniteVector::get),
            ) else {
                continue;
            };
            let Some(sketch) = sketches_by_feature.get(feature) else {
                continue;
            };
            if sketch.as_str().contains("sketch#compact:")
                && index_from_u64(marker.offset())
                    .is_none_or(|offset| !marker_is_geometry_locus(&lane.native_payload, offset))
                && !entities.iter().any(|entity| {
                    entity
                        .endpoint_refs
                        .iter()
                        .any(|reference| reference == marker.id())
                })
            {
                continue;
            }
            let main_reach = referenced.contains(marker.id());
            let record = sketches.iter().find(|candidate| candidate.id == *sketch);
            if let Some(owner) = record
                .and_then(|record| record.native_ref.as_deref())
                .filter(|owner| !main_reach && *owner != lane.id)
            {
                decisions.charge(
                    marker.id(),
                    crate::loss::SldprtLossCode::SketchRelationPointPlaceUnsettled.note(format!(
                        "sketch {} marker {}: the sketch that the marker's feature binds is read from feature-input lane {owner}, and the marker belongs to lane {}, so its relation point is not drawn in it",
                        sketch.as_str(),
                        marker.id(),
                        lane.id,
                    )),
                );
                continue;
            }
            let native = quantize(Point2::new(u * NATIVE_TO_IR, v * NATIVE_TO_IR), QUANTUM);
            let fit = match &added_transforms {
                Some(added) if !main_reach => added,
                _ => &transforms,
            };
            let mut unique_position = None;
            let mut ambiguous = false;
            for transform in fit.get(feature).into_iter().flatten() {
                let Some(position) = transform.apply(native) else {
                    continue;
                };
                if unique_position.is_some_and(|previous| previous != position) {
                    ambiguous = true;
                } else if unique_position.is_none() {
                    unique_position = Some(position);
                }
            }
            let to_point = |(position_u, position_v): (i64, i64)| {
                Some(Point2::new(
                    f64_from_i64(position_u)? * QUANTUM,
                    f64_from_i64(position_v)? * QUANTUM,
                ))
            };
            let fitted = unique_position.filter(|_| !ambiguous).and_then(to_point);
            let framed = frame_transforms
                .entry(sketch)
                .or_insert_with(|| {
                    record.and_then(|sketch| {
                        feature_sketch_marker_transform(sketch, QUANTUM, features)
                    })
                })
                .and_then(|transform| transform.apply(native))
                .and_then(to_point);
            if fitted.or(framed).is_none() {
                decisions.charge(
                    marker.id(),
                    crate::loss::SldprtLossCode::SketchRelationPointPlaceUnsettled.note(format!(
                        "sketch {} marker {}: no unique fitted marker transform and no sketch frame places the relation point, so the point is not drawn",
                        sketch.as_str(),
                        marker.id(),
                    )),
                );
                continue;
            }
            if [u, v]
                .into_iter()
                .any(|value| value != 0.0 && !value.is_normal())
            {
                decisions.charge(
                    marker.id(),
                    crate::loss::SldprtLossCode::SketchPointCoordinatesSubnormal.note(format!(
                        "sketch marker {}: the 16 bytes its record form reads as a coordinate pair hold a subnormal value ({u:e}, {v:e}), so its relation point is not drawn",
                        marker.id()
                    )),
                );
                continue;
            }
            let position = match (fitted, framed) {
                (Some(fitted), Some(framed))
                    if !main_reach
                        && (fitted.u - framed.u).hypot(fitted.v - framed.v)
                            > LINEAR_RESOLUTION_MM =>
                {
                    let witnessed = |position: Point2| {
                        entities
                            .iter()
                            .filter(|entity| entity.sketch == *sketch)
                            .flat_map(|entity| {
                                sketch_entity_locus_points(entity).into_iter().flatten()
                            })
                            .any(|(locus, role)| {
                                role != SketchLocusRole::Entity
                                    && (locus.u - position.u).hypot(locus.v - position.v)
                                        <= LINEAR_RESOLUTION_MM
                            })
                            || record
                                .and_then(cadmpeg_ir::sketches::Sketch::resolved_placement)
                                .and_then(|(origin, normal, u_axis)| {
                                    let (normal, u_axis) = (normal.get(), u_axis.get());
                                    Some(
                                        origin
                                            .get()
                                            .translated(u_axis, position.u)
                                            .translated(normal.unit()?.cross(u_axis), position.v),
                                    )
                                })
                                .is_some_and(|point| solid.marks(point))
                    };
                    match (witnessed(fitted), witnessed(framed)) {
                        (true, false) => fitted,
                        (false, true) => framed,
                        (both, _) => {
                            let witnesses = match (both, solid.is_empty()) {
                                (true, false) => "a curve end or centre of the sketch, or a vertex or circular-edge centre of the solid, lies on each of them",
                                (true, true) => "a curve end or centre of the sketch lies on each of them",
                                (false, false) => "when the decoder places the sketch's relation points, no curve end or centre of the sketch and no vertex or circular-edge centre of the solid lies on either of them",
                                (false, true) => "when the decoder places the sketch's relation points, no curve end or centre of the sketch lies on either of them, and the decode holds no solid vertex or circular edge to compare",
                            };
                            decisions.charge(
                                marker.id(),
                                crate::loss::SldprtLossCode::SketchRelationPointPlaceUnsettled
                                    .note(format!(
                                        "sketch {} marker {}: the sketch's fitted marker transform places the relation point at ({}, {}) mm and the sketch frame places it at ({}, {}) mm; {witnesses}, so its place is not settled between the two readings and the point is not drawn",
                                        sketch.as_str(),
                                        marker.id(),
                                        fitted.u,
                                        fitted.v,
                                        framed.u,
                                        framed.v,
                                    )),
                            );
                            continue;
                        }
                    }
                }
                (Some(position), _) | (None, Some(position)) => position,
                (None, None) => continue,
            };
            let id_prefix = if main_reach {
                RELATION_POINT_PREFIX
            } else {
                LISTED_RELATION_POINT_PREFIX
            };
            let id_text = format!("{id_prefix}{lane_key}:{}", marker.offset());
            let Ok(id) = SketchEntityId::mint(id_text) else {
                continue;
            };
            let Ok(geometry) =
                SketchGeometry::try_from(SketchGeometryDefinition::Point { position })
            else {
                continue;
            };
            let sketch_id = sketch.clone();
            let native_ref = if matches!(
                marker.kind(),
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            ) {
                Some(marker.id().to_string())
            } else {
                None
            };
            let geometry_ref = if qualified_point
                && matches!(
                    marker.kind(),
                    SketchInputKind::LineOrCircle | SketchInputKind::Arc
                ) {
                Some(marker.id().to_string())
            } else {
                None
            };
            entities.push(
                SketchEntity::new(id, sketch_id, geometry)
                    .with_construction(true)
                    .with_native_ref(native_ref)
                    .with_geometry_ref(geometry_ref),
            );
            decisions.hold(marker.id());
        }
        let mut markers_by_id = HashMap::new();
        let mut marker_roster = Vec::new();
        for marker in &lane.sketch_entities {
            markers_by_id.insert(marker.id(), marker);
            marker_roster.push(marker);
        }
        let marker_roster =
            super::endpoints::coordinate_rosters::CoordinateRosters::new(marker_roster);
        for marker in &lane.sketch_entities {
            let marker_offset = usize::try_from(marker.offset()).ok();
            let undetailed_arc_line = marker.kind() == SketchInputKind::Arc
                && marker_offset.is_some_and(|offset| {
                    current_undetailed_bounded_curve_is_line(&lane.native_payload, offset)
                        || legacy_undetailed_profile_line(&lane.native_payload, offset)
                });
            let self_linked_curve_handle = curve_operands.contains(marker.id())
                && marker.coordinates_m.is_some()
                && marker
                    .links()
                    .iter()
                    .any(|link| link.entity_ref == marker.id())
                && marker
                    .links()
                    .iter()
                    .filter(|link| link.entity_ref != marker.id())
                    .filter_map(|link| markers_by_id.get(link.entity_ref.as_str()))
                    .filter(|linked| linked.coordinates_m.is_some())
                    .count()
                    == 1;
            let linked_curve_handle = curve_operands.contains(marker.id())
                && !marker
                    .links()
                    .iter()
                    .any(|link| link.entity_ref == marker.id())
                && (linked_coordinate_line_endpoints(marker, &markers_by_id).is_some()
                    || coordinate_line_endpoints_with_linked_point(marker, &markers_by_id)
                        .is_some());
            if !referenced.contains(marker.id())
                || !(marker.kind() == SketchInputKind::LineOrCircle
                    || undetailed_arc_line
                    || self_linked_curve_handle
                    || linked_curve_handle)
                || entities
                    .iter()
                    .any(|entity| entity.native_ref.as_deref() == Some(marker.id()))
            {
                continue;
            }
            let Some(feature) = marker.feature_ref.as_deref() else {
                continue;
            };
            let Some(sketch) = sketches_by_feature.get(feature) else {
                continue;
            };
            let mut endpoints = marker_curve_endpoint_markers(
                &lane.native_payload,
                marker,
                &markers_by_id,
                &marker_roster,
            );
            if endpoints.len() != 2 && linked_curve_handle {
                endpoints = linked_coordinate_line_endpoints(marker, &markers_by_id)
                    .or_else(|| coordinate_line_endpoints_with_linked_point(marker, &markers_by_id))
                    .into_iter()
                    .flatten()
                    .collect();
            }
            if endpoints.len() != 2 {
                endpoints.clear();
                if self_linked_curve_handle {
                    endpoints.push(marker);
                }
                for endpoint in marker
                    .links()
                    .iter()
                    .filter_map(|link| markers_by_id.get(link.entity_ref.as_str()).copied())
                    .filter(|endpoint| endpoint.id() != marker.id())
                    .filter(|endpoint| {
                        endpoint.feature_ref == marker.feature_ref
                            && endpoint.coordinates_m.is_some()
                            && entities.iter().any(|entity| {
                                entity.sketch == *sketch
                                    && matches!(
                                        *entity.geometry.definition(),
                                        SketchGeometryDefinition::Point { .. }
                                    )
                                    && (entity.native_ref.as_deref() == Some(endpoint.id())
                                        || entity.geometry_ref.as_deref() == Some(endpoint.id()))
                            })
                    })
                {
                    endpoints.push(endpoint);
                }
                endpoints.sort_unstable_by_key(|left| left.offset());
                endpoints.dedup_by_key(|endpoint| endpoint.id());
            }
            let [first_marker, second_marker] = endpoints.as_slice() else {
                continue;
            };
            let (Some(first), Some(second)) =
                (first_marker.coordinates_m, second_marker.coordinates_m)
            else {
                continue;
            };
            let first_native = quantize(
                Point2::new(first[0] * NATIVE_TO_IR, first[1] * NATIVE_TO_IR),
                QUANTUM,
            );
            let second_native = quantize(
                Point2::new(second[0] * NATIVE_TO_IR, second[1] * NATIVE_TO_IR),
                QUANTUM,
            );
            let mut unique_candidate = None;
            let mut ambiguous = false;
            for transform in transforms.get(feature).into_iter().flatten() {
                let (Some(start), Some(end)) = (
                    transform.apply(first_native),
                    transform.apply(second_native),
                ) else {
                    continue;
                };
                let candidate = (start, end);
                if unique_candidate.is_some_and(|previous| previous != candidate) {
                    ambiguous = true;
                } else if unique_candidate.is_none() {
                    unique_candidate = Some(candidate);
                }
            }
            let Some((start, end)) = unique_candidate.filter(|_| !ambiguous) else {
                continue;
            };
            if start == end {
                continue;
            }
            let (Some(start_u), Some(start_v), Some(end_u), Some(end_v)) = (
                f64_from_i64(start.0),
                f64_from_i64(start.1),
                f64_from_i64(end.0),
                f64_from_i64(end.1),
            ) else {
                continue;
            };
            let start = Point2::new(start_u * QUANTUM, start_v * QUANTUM);
            let end = Point2::new(end_u * QUANTUM, end_v * QUANTUM);
            let already_present = entities.iter().any(|entity| {
                entity.sketch == *sketch
                    && matches!(entity.geometry.definition(), SketchGeometryDefinition::Line { start: existing_start, end: existing_end }
                        if (quantize(existing_start.get(), QUANTUM) == quantize(start, QUANTUM)
                            && quantize(existing_end.get(), QUANTUM) == quantize(end, QUANTUM))
                            || (quantize(existing_start.get(), QUANTUM) == quantize(end, QUANTUM)
                                && quantize(existing_end.get(), QUANTUM) == quantize(start, QUANTUM)))
            });
            if already_present {
                continue;
            }
            let id_text = format!(
                "sldprt:model:sketch-entity#relation-line:{lane_key}:{}",
                marker.offset()
            );
            let Ok(id) = SketchEntityId::mint(id_text) else {
                continue;
            };
            let Ok(geometry) =
                SketchGeometry::try_from(SketchGeometryDefinition::Line { start, end })
            else {
                continue;
            };
            let sketch_id = sketch.clone();
            let native_ref = if matches!(marker.kind(), SketchInputKind::Relation(_)) {
                None
            } else {
                Some(marker.id().to_string())
            };
            let geometry_ref = if matches!(marker.kind(), SketchInputKind::Relation(_)) {
                Some(marker.id().to_string())
            } else {
                None
            };
            let endpoint_refs = vec![
                first_marker.id().to_string(),
                second_marker.id().to_string(),
            ];
            entities.push(
                SketchEntity::new(id, sketch_id, geometry)
                    .with_construction(true)
                    .with_native_ref(native_ref)
                    .with_geometry_ref(geometry_ref)
                    .with_endpoint_refs(endpoint_refs),
            );
        }
    }
    decisions
}

fn indexed_geometry_ref_matches(value: &str, owner: &str, kind: &str, index: usize) -> bool {
    let Some(suffix) = value
        .strip_prefix(owner)
        .and_then(|rest| rest.strip_prefix(kind))
    else {
        return false;
    };
    !suffix.is_empty()
        && (suffix == "0" || !suffix.starts_with('0'))
        && suffix.bytes().all(|byte| byte.is_ascii_digit())
        && suffix.parse::<usize>() == Ok(index)
}

pub(super) fn relation_operand_geometry_ref_matches(
    value: &str,
    relation: &FeatureInputRelationInstance,
    operand_index: usize,
) -> bool {
    indexed_geometry_ref_matches(value, &relation.id, ":operand:", operand_index)
}

pub(super) fn solver_line_geometry_ref_matches(value: &str, feature: &str, index: u16) -> bool {
    indexed_geometry_ref_matches(value, feature, ":solver-line:", usize::from(index))
}

fn is_solver_line_operand(kind: FeatureInputOperandKind) -> bool {
    matches!(
        kind,
        FeatureInputOperandKind::E1 | FeatureInputOperandKind::Native(NativeOperandTag::TAG_81E7)
    )
}

pub(super) fn relation_uses_solver_line_operand(
    relation: &FeatureInputRelationInstance,
    index: usize,
) -> bool {
    let Some(operand) = relation.operands.get(index) else {
        return false;
    };
    is_solver_line_operand(operand.kind)
        || (relation_uses_dynamic_operands(relation)
            && matches!(
                (relation.family, index),
                (
                    FeatureInputRelationFamily::LineLineDistance
                        | FeatureInputRelationFamily::Angle,
                    0 | 1
                ) | (FeatureInputRelationFamily::PointLineDistance, 1)
            ))
}

pub(crate) fn project_relation_solved_line_geometry(
    entities: &mut Vec<SketchEntity>,
    sketches: &[cadmpeg_ir::sketches::Sketch],
    features: &[cadmpeg_ir::features::Feature],
    parameters: &[cadmpeg_ir::features::parameters::DesignParameter],
    lanes: &[FeatureInputLane],
) -> Result<(), cadmpeg_core::CodecError> {
    const NATIVE_TO_IR: f64 = 1000.0;
    const QUANTUM: f64 = 1.0e-8;

    let mut sketches_by_feature = HashMap::new();
    for feature in features {
        let cadmpeg_ir::features::FeatureDefinition::Operation(
            cadmpeg_ir::features::FeatureOperation::Sketch {
                sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(Some(sketch)),
            },
        ) = feature.evaluation.definition()
        else {
            continue;
        };
        let Some(native_ref) = feature.native_ref.as_deref() else {
            continue;
        };
        let sketch_id = sketch.clone();
        sketches_by_feature.insert(native_ref, sketch_id);
    }
    let ownership = owned_relation_parameters(features, parameters, lanes);
    let mut parameters_by_id = HashMap::new();
    for parameter in parameters {
        parameters_by_id.insert(&parameter.id, parameter);
    }
    let transforms = marker_transform_candidates_by_feature(features, sketches, entities, lanes);
    let mut markers_by_id = HashMap::new();
    for marker in lanes.iter().flat_map(|lane| &lane.sketch_entities) {
        markers_by_id.insert(marker.id(), marker);
    }

    for lane in lanes {
        let marker_roster: Vec<_> = lane.sketch_entities.iter().collect();
        let marker_roster =
            super::endpoints::coordinate_rosters::CoordinateRosters::new(marker_roster);
        for relation in &lane.relation_instances {
            let [first_operand, second_operand] = relation.operands.as_slice() else {
                continue;
            };
            let Some(sketch) = sketches_by_feature.get(relation.feature_ref.as_str()) else {
                continue;
            };
            let direct_line_reference = |operand: &FeatureInputOperand| {
                let Some(entity_ref) = operand.entity_ref.as_deref() else {
                    return false;
                };
                let mut matches = entities.iter().filter(|entity| {
                    entity.sketch == *sketch
                        && entity.native_ref.as_deref() == Some(entity_ref)
                        && matches!(
                            *entity.geometry.definition(),
                            SketchGeometryDefinition::Line { .. }
                        )
                });
                matches.next().is_some() && matches.next().is_none()
            };
            let line_operands = match relation.family {
                FeatureInputRelationFamily::LineLineDistance
                    if relation_uses_solver_line_operand(relation, 0)
                        && relation_uses_solver_line_operand(relation, 1)
                        && first_operand.entity_index != second_operand.entity_index =>
                {
                    [first_operand, second_operand]
                        .into_iter()
                        .enumerate()
                        .filter(|(_, operand)| !direct_line_reference(operand))
                        .collect::<Vec<_>>()
                }
                FeatureInputRelationFamily::PointLineDistance
                    if relation_uses_solver_line_operand(relation, 1)
                        && !direct_line_reference(second_operand) =>
                {
                    vec![(1, second_operand)]
                }
                FeatureInputRelationFamily::Angle
                    if relation_uses_solver_line_operand(relation, 0)
                        && relation_uses_solver_line_operand(relation, 1)
                        && first_operand.entity_index != second_operand.entity_index =>
                {
                    [first_operand, second_operand]
                        .into_iter()
                        .enumerate()
                        .filter(|(_, operand)| !direct_line_reference(operand))
                        .collect::<Vec<_>>()
                }
                _ => continue,
            };
            if line_operands.is_empty() {
                continue;
            }
            let Some(parameter_value) = ownership
                .get(&relation.id)
                .and_then(Option::as_ref)
                .and_then(|parameter| parameters_by_id.get(parameter))
                .and_then(|parameter| parameter.value.as_ref())
            else {
                continue;
            };
            let expected = match (relation.family, parameter_value) {
                (
                    FeatureInputRelationFamily::LineLineDistance
                    | FeatureInputRelationFamily::PointLineDistance,
                    cadmpeg_ir::features::parameters::ParameterValue::Length(expected),
                ) => expected.get(),
                (
                    FeatureInputRelationFamily::Angle,
                    cadmpeg_ir::features::parameters::ParameterValue::Angle(expected),
                ) => expected.get(),
                _ => continue,
            };
            if !expected.is_finite() || expected < 0.0 {
                continue;
            }
            let mut points = Vec::new();
            for marker in &lane.sketch_entities {
                if marker.feature_ref.as_deref() == Some(relation.feature_ref.as_str())
                    && marker.coordinates_m.is_some()
                    && matches!(
                        marker.kind(),
                        SketchInputKind::Point | SketchInputKind::ConstrainedPoint
                    )
                {
                    points.push(marker);
                }
            }
            points.sort_by_key(|left| left.offset());
            let endpoint_line_markers = |operand_index: usize| -> Option<[&SketchInputEntity; 2]> {
                let marker =
                    relation_operand_marker(relation, operand_index, sketch, &markers_by_id)
                        .and_then(|marker_id| {
                            lane.sketch_entities
                                .iter()
                                .find(|marker| marker.id() == marker_id)
                        });
                let marker = marker?;
                let endpoints = marker_curve_endpoint_markers(
                    &lane.native_payload,
                    marker,
                    &markers_by_id,
                    &marker_roster,
                );
                let [first, second] = endpoints.as_slice() else {
                    return None;
                };
                Some([*first, *second])
            };
            let fallback_line_markers = |index: u16| {
                let pair = usize::from(index).checked_mul(2)?;
                Some([*points.get(pair)?, *points.get(pair + 1)?])
            };
            let point_marker = if relation.family == FeatureInputRelationFamily::PointLineDistance {
                let explicit = first_operand
                    .entity_ref
                    .as_deref()
                    .and_then(|id| lane.sketch_entities.iter().find(|marker| marker.id() == id));
                let resolved = match explicit {
                    Some(marker) => Some(marker),
                    None => relation_operand_marker(relation, 0, sketch, &markers_by_id).and_then(
                        |id| lane.sketch_entities.iter().find(|marker| marker.id() == id),
                    ),
                };
                resolved.or_else(|| {
                    (first_operand.kind
                        == FeatureInputOperandKind::Native(NativeOperandTag::TAG_81DD))
                    .then(|| points.get(usize::from(first_operand.entity_index)).copied())
                    .flatten()
                })
            } else {
                None
            };
            let point_position = (|| -> Option<Point2> {
                let marker = point_marker?;
                let resolved = entities
                    .iter()
                    .find(|entity| {
                        entity.sketch == *sketch
                            && entity.native_ref.as_deref() == Some(marker.id())
                    })
                    .and_then(|entity| match entity.geometry.definition() {
                        SketchGeometryDefinition::Point { position } => Some(position.get()),
                        _ => None,
                    });
                if resolved.is_some() {
                    return resolved;
                }
                let [u, v] = marker
                    .coordinates_m
                    .map(cadmpeg_ir::units::FiniteVector::get)?;
                let native = quantize(Point2::new(u * NATIVE_TO_IR, v * NATIVE_TO_IR), QUANTUM);
                let mut unique_position = None;
                let mut ambiguous = false;
                for transform in transforms
                    .get(relation.feature_ref.as_str())
                    .into_iter()
                    .flatten()
                {
                    let Some(position) = transform.apply(native) else {
                        continue;
                    };
                    if unique_position.is_some_and(|previous| previous != position) {
                        ambiguous = true;
                    } else if unique_position.is_none() {
                        unique_position = Some(position);
                    }
                }
                let position = if ambiguous || unique_position.is_none() {
                    sketches
                        .iter()
                        .find(|candidate| candidate.id == *sketch)
                        .and_then(|sketch| {
                            feature_sketch_marker_transform(sketch, QUANTUM, features)
                        })
                        .and_then(|transform| transform.apply(native))
                } else {
                    unique_position
                };
                let position = position?;
                let (Some(position_u), Some(position_v)) =
                    (f64_from_i64(position.0), f64_from_i64(position.1))
                else {
                    return None;
                };
                Some(Point2::new(position_u * QUANTUM, position_v * QUANTUM))
            })();
            let candidate = |start,
                             end|
             -> Result<Option<SketchEntity>, cadmpeg_core::CodecError> {
                let Ok(id) = SketchEntityId::mint("sldprt:model:sketch-entity#solver-line") else {
                    return Ok(None);
                };
                let Ok(geometry) =
                    SketchGeometry::try_from(SketchGeometryDefinition::Line { start, end })
                else {
                    return Ok(None);
                };
                let sketch_id = sketch.clone();
                Ok(Some(
                    SketchEntity::new(id, sketch_id, geometry).with_construction(true),
                ))
            };
            let transformed_line = |markers: [&SketchInputEntity; 2]| -> Result<
                Option<(Point2, Point2)>,
                cadmpeg_core::CodecError,
            > {
                let native = markers.map(|marker| {
                    marker.coordinates_m.map(|coordinates| {
                        let [u, v] = coordinates.get();
                        quantize(Point2::new(u * NATIVE_TO_IR, v * NATIVE_TO_IR), QUANTUM)
                    })
                });
                let [Some(first), Some(second)] = native else {
                    return Ok(None);
                };
                let transform_candidates = transforms
                    .get(relation.feature_ref.as_str())
                    .map_or(&[][..], Vec::as_slice);
                let fallback = transform_candidates
                    .is_empty()
                    .then(|| {
                        sketches
                            .iter()
                            .find(|candidate| candidate.id == *sketch)
                            .and_then(|sketch| {
                                feature_sketch_marker_transform(sketch, QUANTUM, features)
                            })
                    })
                    .flatten();
                let mut candidates = Vec::new();
                for transform in transform_candidates.iter().chain(fallback.iter()) {
                    let (Some(start), Some(end)) =
                        (transform.apply(first), transform.apply(second))
                    else {
                        continue;
                    };
                    let pair = (start, end);
                    if start != end && !candidates.contains(&pair) {
                        candidates.push(pair);
                    }
                }
                let candidates = if relation.family == FeatureInputRelationFamily::PointLineDistance
                {
                    let mut filtered = Vec::new();
                    for (start, end) in candidates {
                        let (Some(start_u), Some(start_v), Some(end_u), Some(end_v)) = (
                            f64_from_i64(start.0),
                            f64_from_i64(start.1),
                            f64_from_i64(end.0),
                            f64_from_i64(end.1),
                        ) else {
                            continue;
                        };
                        let Some(line) = candidate(
                            Point2::new(start_u * QUANTUM, start_v * QUANTUM),
                            Point2::new(end_u * QUANTUM, end_v * QUANTUM),
                        )?
                        else {
                            continue;
                        };
                        if point_position.is_some_and(|point| {
                            point_line_distance_value(point, &line)
                                .is_some_and(|measured| same_dimension_length(measured, expected))
                        }) {
                            filtered.push((start, end));
                        }
                    }
                    let Some(&(first_start, first_end)) = filtered.first() else {
                        return Ok(None);
                    };
                    let orientation_is_ambiguous = filtered
                        .iter()
                        .any(|(start, end)| *start == first_end && *end == first_start);
                    if filtered.iter().all(|(start, end)| {
                        (*start == first_start && *end == first_end)
                            || (*start == first_end && *end == first_start)
                    }) {
                        let representative = if orientation_is_ambiguous {
                            if first_start <= first_end {
                                (first_start, first_end)
                            } else {
                                (first_end, first_start)
                            }
                        } else {
                            (first_start, first_end)
                        };
                        filtered.truncate(1);
                        filtered[0] = representative;
                    } else {
                        return Ok(None);
                    }
                    filtered
                } else {
                    candidates
                };
                let [(start, end)] = candidates.as_slice() else {
                    return Ok(None);
                };
                let (Some(start_u), Some(start_v), Some(end_u), Some(end_v)) = (
                    f64_from_i64(start.0),
                    f64_from_i64(start.1),
                    f64_from_i64(end.0),
                    f64_from_i64(end.1),
                ) else {
                    return Ok(None);
                };
                Ok(Some((
                    Point2::new(start_u * QUANTUM, start_v * QUANTUM),
                    Point2::new(end_u * QUANTUM, end_v * QUANTUM),
                )))
            };
            let build_lines =
                |prefer_marker_endpoints: bool| -> Result<Vec<_>, cadmpeg_core::CodecError> {
                    let mut lines = Vec::with_capacity(line_operands.len());
                    for &(operand_index, operand) in &line_operands {
                        let markers = if prefer_marker_endpoints {
                            endpoint_line_markers(operand_index)
                                .or_else(|| fallback_line_markers(operand.entity_index))
                        } else {
                            fallback_line_markers(operand.entity_index)
                        };
                        let Some(markers) = markers else {
                            return Ok(Vec::new());
                        };
                        let Some((start, end)) = transformed_line(markers)? else {
                            return Ok(Vec::new());
                        };
                        let Some(line) = candidate(start, end)? else {
                            return Ok(Vec::new());
                        };
                        lines.push((operand, markers, line));
                    }
                    Ok(lines)
                };
            let relation_lines_valid =
                |lines: &[(&FeatureInputOperand, [&SketchInputEntity; 2], SketchEntity)]| {
                    match relation.family {
                        FeatureInputRelationFamily::LineLineDistance => match lines {
                            [(_, _, first), (_, _, second)] => line_line_distance(first, second)
                                .is_some_and(|measured| same_dimension_length(measured, expected)),
                            _ => false,
                        },
                        FeatureInputRelationFamily::PointLineDistance => match lines {
                            [(_, _, line)] => point_position.is_some_and(|point| {
                                point_line_distance_value(point, line).is_some_and(|measured| {
                                    same_dimension_length(measured, expected)
                                })
                            }),
                            _ => false,
                        },
                        FeatureInputRelationFamily::Angle => match lines {
                            [(_, _, first), (_, _, second)] => {
                                let angle = if relation_uses_dynamic_operands(relation) {
                                    unoriented_line_line_angle(first, second)
                                } else {
                                    line_line_angle(first, second)
                                };
                                angle.is_some_and(|measured| {
                                    same_dimension_angle(measured, expected)
                                })
                            }
                            _ => false,
                        },
                        _ => false,
                    }
                };
            let mut lines = build_lines(true)?;
            let mut valid = relation_lines_valid(&lines);
            if !valid {
                let fallback_lines = build_lines(false)?;
                if !fallback_lines.is_empty() {
                    lines = fallback_lines;
                    valid = relation_lines_valid(&lines);
                }
            }
            if !valid {
                if relation.family == FeatureInputRelationFamily::LineLineDistance
                    && relation_uses_dynamic_operands(relation)
                {
                    let generated = lines.iter().map(|(_, _, line)| line).collect::<Vec<_>>();
                    if let Some([first, second]) =
                        unique_dynamic_line_pair(expected, sketch, entities, &generated, QUANTUM)
                    {
                        let selected = [first, second];
                        let mut aliases_match = true;
                        'operands: for (operand, line) in
                            relation.operands.iter().zip(selected.iter())
                        {
                            for entity in entities.iter().filter(|entity| {
                                entity.sketch == *sketch
                                    && entity.geometry_ref.as_deref().is_some_and(|geometry_ref| {
                                        solver_line_geometry_ref_matches(
                                            geometry_ref,
                                            &relation.feature_ref,
                                            operand.entity_index,
                                        )
                                    })
                            }) {
                                if dynamic_line_geometry_key(entity, QUANTUM)
                                    != dynamic_line_geometry_key(line, QUANTUM)
                                {
                                    aliases_match = false;
                                    break 'operands;
                                }
                            }
                        }
                        if !aliases_match {
                            continue;
                        }
                        let feature_key = relation
                            .feature_ref
                            .rsplit_once('#')
                            .map_or(relation.feature_ref.as_str(), |(_, key)| key);
                        for (operand, line) in relation.operands.iter().zip(selected) {
                            let geometry_ref = format!(
                                "{}:solver-line:{}",
                                relation.feature_ref, operand.entity_index
                            );
                            if entities.iter().any(|entity| {
                                entity.sketch == *sketch
                                    && entity.geometry_ref.as_deref() == Some(geometry_ref.as_str())
                            }) {
                                continue;
                            }
                            let id_text = format!(
                                "sldprt:model:sketch-entity#solver-line:{feature_key}:{}",
                                operand.entity_index
                            );
                            let Ok(id) = SketchEntityId::mint(id_text) else {
                                continue;
                            };
                            let sketch_id = line.sketch.clone();
                            let mut endpoint_refs = Vec::new();
                            for reference in &line.endpoint_refs {
                                let reference = reference.clone();
                                endpoint_refs.push(reference);
                            }
                            entities.push(
                                SketchEntity::new(id, sketch_id, line.geometry.clone())
                                    .with_construction(true)
                                    .with_geometry_ref(Some(geometry_ref))
                                    .with_endpoint_refs(endpoint_refs),
                            );
                        }
                        continue;
                    }
                }
                continue;
            }
            let feature_key = relation
                .feature_ref
                .rsplit_once('#')
                .map_or(relation.feature_ref.as_str(), |(_, key)| key);
            for (operand, markers, line) in lines {
                let geometry_ref = format!(
                    "{}:solver-line:{}",
                    relation.feature_ref, operand.entity_index
                );
                if entities.iter().any(|entity| {
                    entity.sketch == *sketch
                        && entity.geometry_ref.as_deref() == Some(geometry_ref.as_str())
                }) {
                    continue;
                }
                let id_text = format!(
                    "sldprt:model:sketch-entity#solver-line:{feature_key}:{}",
                    operand.entity_index
                );
                let Ok(id) = SketchEntityId::mint(id_text) else {
                    continue;
                };
                let sketch_id = line.sketch.clone();
                let native_ref = line.native_ref.as_deref().map(str::to_owned);
                let first_ref = markers[0].id().to_string();
                let second_ref = markers[1].id().to_string();
                let endpoint_refs = vec![first_ref, second_ref];
                let mut entity = SketchEntity::new(id, sketch_id, line.geometry.clone())
                    .with_construction(line.construction)
                    .with_native_ref(native_ref)
                    .with_geometry_ref(Some(geometry_ref))
                    .with_endpoint_refs(endpoint_refs);
                if line.construction_read() {
                    entity.read_construction(line.construction);
                }
                entities.push(entity);
            }
        }
    }
    Ok(())
}

/// The point-to-point distance relation families that project a missing endpoint.
#[derive(Clone, Copy)]
enum PointPointDistanceFamily {
    /// Straight-line distance between the two points.
    Direct,
    /// Distance along one of the profile's axes.
    AxisAligned,
}

impl PointPointDistanceFamily {
    fn of(family: FeatureInputRelationFamily) -> Option<Self> {
        match family {
            FeatureInputRelationFamily::PointPointDistance => Some(Self::Direct),
            FeatureInputRelationFamily::PointPointHorizontalDistance
            | FeatureInputRelationFamily::PointPointVerticalDistance => Some(Self::AxisAligned),
            _ => None,
        }
    }
}

fn unique_dynamic_line_pair<'a>(
    expected: f64,
    sketch: &cadmpeg_ir::sketches::SketchId,
    entities: &'a [SketchEntity],
    generated: &[&'a SketchEntity],
    quantum: f64,
) -> Option<[SketchEntity; 2]> {
    if generated.len() != 2 {
        return None;
    }
    let mut candidates = Vec::<([GridPoint; 2], &SketchEntity)>::new();
    for entity in generated.iter().copied().chain(entities.iter()) {
        if entity.sketch != *sketch
            || !matches!(
                *entity.geometry.definition(),
                SketchGeometryDefinition::Line { .. }
            )
        {
            continue;
        }
        let Some(key) = dynamic_line_geometry_key(entity, quantum) else {
            continue;
        };
        if candidates.iter().any(|(candidate, _)| *candidate == key) {
            continue;
        }
        candidates.push((key, entity));
    }
    let mut match_pair = None;
    for (first_index, (first_key, first)) in candidates.iter().enumerate() {
        for (second_key, second) in candidates.iter().skip(first_index + 1) {
            if line_line_distance(first, second)
                .is_some_and(|measured| same_dimension_length(measured, expected))
            {
                let mut pair_key = [*first_key, *second_key];
                pair_key.sort_unstable_by(Ord::cmp);
                if let Some((previous, _)) = match_pair {
                    if previous != pair_key {
                        return None;
                    }
                } else {
                    match_pair = Some((pair_key, [*first, *second]));
                }
            }
        }
    }
    let (_, pair) = match_pair?;
    let first_key = dynamic_line_geometry_key(generated[0], quantum)?;
    let second_key = dynamic_line_geometry_key(generated[1], quantum)?;
    let ordered = if dynamic_line_geometry_key(pair[0], quantum) == Some(first_key) {
        pair
    } else if dynamic_line_geometry_key(pair[1], quantum) == Some(first_key)
        || dynamic_line_geometry_key(pair[0], quantum) == Some(second_key)
    {
        [pair[1], pair[0]]
    } else {
        pair
    };
    Some([ordered[0].clone(), ordered[1].clone()])
}

fn dynamic_line_geometry_key(entity: &SketchEntity, quantum: f64) -> Option<[GridPoint; 2]> {
    let SketchGeometryDefinition::Line { start, end } = entity.geometry.definition() else {
        return None;
    };
    let mut endpoints = [quantize(start.get(), quantum), quantize(end.get(), quantum)];
    endpoints.sort_unstable_by(Ord::cmp);
    Some(endpoints)
}

pub(crate) fn project_relation_solved_point_geometry(
    ctx: &DecodeContext<'_>,
    entities: &mut Vec<SketchEntity>,
    sketches: &[cadmpeg_ir::sketches::Sketch],
    features: &[cadmpeg_ir::features::Feature],
    parameters: &[cadmpeg_ir::features::parameters::DesignParameter],
    lanes: &[FeatureInputLane],
) -> Result<(), cadmpeg_core::CodecError> {
    const NATIVE_TO_IR: f64 = 1000.0;
    const QUANTUM: f64 = 1.0e-8;

    let mut sketches_by_feature = HashMap::new();
    for feature in features {
        let cadmpeg_ir::features::FeatureDefinition::Operation(
            cadmpeg_ir::features::FeatureOperation::Sketch {
                sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(Some(sketch)),
            },
        ) = feature.evaluation.definition()
        else {
            continue;
        };
        let Some(native_ref) = feature.native_ref.as_deref() else {
            continue;
        };
        sketches_by_feature.insert(native_ref, sketch);
    }
    let transforms = marker_transform_candidates_by_feature(features, sketches, entities, lanes);
    let ownership = owned_relation_parameters(features, parameters, lanes);
    let mut parameters_by_id = HashMap::new();
    for parameter in parameters {
        parameters_by_id.insert(&parameter.id, parameter);
    }
    let mut markers_by_id = HashMap::new();
    for marker in lanes.iter().flat_map(|lane| &lane.sketch_entities) {
        markers_by_id.insert(marker.id(), marker);
    }
    let loci_by_marker = profile_loci_by_marker(ctx, features, sketches, entities, lanes)?;

    for lane in lanes {
        let lane_key = lane
            .id
            .rsplit_once('#')
            .map_or(lane.id.as_str(), |(_, key)| key);
        for relation in &lane.relation_instances {
            let Some(family) = PointPointDistanceFamily::of(relation.family) else {
                continue;
            };
            if relation.operands.len() != 2 {
                continue;
            }
            let Some(sketch) = sketches_by_feature.get(relation.feature_ref.as_str()) else {
                continue;
            };
            let parameter = ownership
                .get(&relation.id)
                .and_then(Option::as_ref)
                .and_then(|parameter| parameters_by_id.get(parameter))
                .copied();
            let Some(cadmpeg_ir::features::parameters::ParameterValue::Length(distance)) =
                parameter.and_then(|parameter| parameter.value.as_ref())
            else {
                continue;
            };
            let profile_axis = profile_axis_for_relation(
                relation,
                transforms
                    .get(relation.feature_ref.as_str())
                    .map(Vec::as_slice),
            );
            if relation_uses_solver_points(relation) {
                let coordinates_by_index =
                    inferred_point_coordinates_by_index(ctx, lane, relation.feature_ref.as_str())?;
                let mut resolved_positions = Vec::with_capacity(relation.operands.len());
                for (index, operand) in relation.operands.iter().enumerate() {
                    let geometry_ref = format!("{}:operand:{index}", relation.id);
                    if entities
                        .iter()
                        .any(|entity| entity.geometry_ref.as_deref() == Some(geometry_ref.as_str()))
                    {
                        resolved_positions.push(None);
                        continue;
                    }
                    let Some(coordinates) = coordinates_by_index
                        .get(&u32::from(operand.entity_index))
                        .copied()
                    else {
                        resolved_positions.clear();
                        break;
                    };
                    let native = quantize(
                        Point2::new(coordinates[0] * NATIVE_TO_IR, coordinates[1] * NATIVE_TO_IR),
                        QUANTUM,
                    );
                    let mut unique_position = None;
                    let mut ambiguous = false;
                    for transform in transforms
                        .get(relation.feature_ref.as_str())
                        .into_iter()
                        .flatten()
                    {
                        let Some(position) = transform.apply(native) else {
                            continue;
                        };
                        if unique_position.is_some_and(|previous| previous != position) {
                            ambiguous = true;
                        } else if unique_position.is_none() {
                            unique_position = Some(position);
                        }
                    }
                    let position = if ambiguous || unique_position.is_none() {
                        sketches
                            .iter()
                            .find(|candidate| candidate.id == **sketch)
                            .and_then(|sketch| {
                                feature_sketch_marker_transform(sketch, QUANTUM, features)
                            })
                            .and_then(|transform| transform.apply(native))
                    } else {
                        unique_position
                    };
                    let Some(position) = position else {
                        resolved_positions.clear();
                        break;
                    };
                    resolved_positions.push(Some(position));
                }
                if resolved_positions.len() != relation.operands.len() {
                    continue;
                }
                for (index, position) in resolved_positions
                    .into_iter()
                    .enumerate()
                    .filter_map(|(index, position)| position.map(|position| (index, position)))
                {
                    let geometry_ref = format!("{}:operand:{index}", relation.id);
                    let id_text = format!(
                        "sldprt:model:sketch-entity#solver-point:{lane_key}:{}:{index}",
                        relation.offset
                    );
                    let Ok(id) = SketchEntityId::mint(id_text) else {
                        continue;
                    };
                    let (Some(position_u), Some(position_v)) =
                        (f64_from_i64(position.0), f64_from_i64(position.1))
                    else {
                        continue;
                    };
                    let Ok(geometry) = SketchGeometry::try_from(SketchGeometryDefinition::Point {
                        position: Point2::new(position_u * QUANTUM, position_v * QUANTUM),
                    }) else {
                        continue;
                    };
                    let sketch_id = (*sketch).clone();
                    entities.push(
                        SketchEntity::new(id, sketch_id, geometry)
                            .with_construction(true)
                            .with_geometry_ref(Some(geometry_ref)),
                    );
                }
                continue;
            }
            let resolve = |index: usize| -> Result<Option<SketchLocus>, cadmpeg_core::CodecError> {
                match relation.operands[index].entity_ref.as_deref() {
                    Some(marker) => {
                        marker_point_locus(ctx, marker, &markers_by_id, &loci_by_marker)
                    }
                    None => Ok(None),
                }
            };
            let resolved = [resolve(0)?, resolve(1)?];
            let (known, missing_index) = match resolved {
                [Some(known), None] => (known, 1),
                [None, Some(known)] => (known, 0),
                _ => continue,
            };
            let Some(missing_marker) = relation.operands[missing_index]
                .entity_ref
                .as_deref()
                .and_then(|marker| markers_by_id.get(marker).copied())
            else {
                continue;
            };
            if missing_marker.coordinates_m.is_some()
                || !matches!(
                    missing_marker.kind(),
                    SketchInputKind::Point | SketchInputKind::ConstrainedPoint
                )
            {
                continue;
            }
            let Some(known_point) = profile_locus_point(&known, entities) else {
                continue;
            };
            let mut candidates = entities
                .iter()
                .filter(|entity| entity.sketch == **sketch)
                .flat_map(|entity| sketch_entity_locus_points(entity).into_iter().flatten())
                .filter_map(|(point, _)| {
                    let measured = match family {
                        PointPointDistanceFamily::Direct => {
                            (point.u - known_point.u).hypot(point.v - known_point.v)
                        }
                        PointPointDistanceFamily::AxisAligned => match profile_axis? {
                            ProfileAxis::U => (point.u - known_point.u).abs(),
                            ProfileAxis::V => (point.v - known_point.v).abs(),
                        },
                    };
                    same_dimension_length(measured, distance.get())
                        .then_some(quantize(point, QUANTUM))
                });
            let Some(point) = candidates.next() else {
                continue;
            };
            if candidates.any(|candidate| candidate != point) {
                continue;
            }
            let geometry_ref = format!("{}:operand:{missing_index}", relation.id);
            if entities
                .iter()
                .any(|entity| entity.geometry_ref.as_deref() == Some(geometry_ref.as_str()))
            {
                continue;
            }
            let id_text = format!(
                "sldprt:model:sketch-entity#dimension-point:{lane_key}:{}:{missing_index}",
                relation.offset
            );
            let Ok(id) = SketchEntityId::mint(id_text) else {
                continue;
            };
            let Some(position) = point.point(QUANTUM) else {
                continue;
            };
            let Ok(geometry) =
                SketchGeometry::try_from(SketchGeometryDefinition::Point { position })
            else {
                continue;
            };
            let sketch_id = (*sketch).clone();
            entities.push(
                SketchEntity::new(id, sketch_id, geometry)
                    .with_construction(true)
                    .with_geometry_ref(Some(geometry_ref)),
            );
        }
    }
    Ok(())
}

fn collect_handle_markers<'a>(
    markers: impl Iterator<Item = &'a SketchInputEntity>,
    feature: &str,
    keep: impl Fn(&SketchInputEntity) -> bool,
) -> Vec<&'a SketchInputEntity> {
    let mut result = Vec::new();
    for marker in markers {
        if marker.feature_ref.as_deref() != Some(feature) || !keep(marker) {
            continue;
        }
        result.push(marker);
    }
    result
}

fn sort_handle_markers(markers: &mut [&SketchInputEntity]) {
    markers.sort_unstable_by_key(|left| left.offset());
}

pub(super) fn implicit_circle_marker<'a>(
    lanes: &'a [FeatureInputLane],
    feature: &str,
    operand_kind: FeatureInputOperandKind,
    index: u16,
    expected_radius: f64,
) -> Option<(&'a SketchInputEntity, f64)> {
    // CircleDiameter selects the semantic family; native operand tags are only
    // carrier kinds and must not narrow the geometric witness search.
    if !matches!(operand_kind, FeatureInputOperandKind::Native(_))
        || !expected_radius.is_finite()
        || expected_radius <= 0.0
    {
        return None;
    }
    let relation_index = u32::from(index).checked_add(1)?;
    let mut candidate: Option<(&SketchInputEntity, f64)> = None;
    let mut disagree = false;
    for lane in lanes {
        let Some(relation) = lane.sketch_entities.iter().find(|marker| marker.feature_ref.as_deref() == Some(feature)
            && marker.object_index() == Some(relation_index) && marker.kind() == SketchInputKind::Relation(SketchRelationKind::Distance)
            && matches!(marker.links(), [first, second] if first.entity_ref == second.entity_ref && first.local_id == second.local_id)) else { continue; };
        let Some(link) = relation.links().first() else {
            continue;
        };
        let center_id = link.entity_ref.as_str();
        let resolved = (|| {
            let center = lane
                .sketch_entities
                .iter()
                .find(|marker| marker.id() == center_id && marker.coordinates_m.is_some())?;
            let radial = lane
                .sketch_entities
                .iter()
                .filter(|marker| {
                    marker.feature_ref.as_deref() == Some(feature)
                        && marker.offset() > center.offset()
                        && marker.coordinates_m.is_some()
                })
                .min_by_key(|marker| marker.offset())?;
            let [cu, cv] = center.coordinates_m?.get();
            let [ru, rv] = radial.coordinates_m?.get();
            let radius = (ru - cu).hypot(rv - cv) * 1000.0;
            same_dimension_length(radius, expected_radius).then_some((center, radius))
        })();
        let Some(resolved) = resolved else {
            continue;
        };
        if let Some(first) = candidate {
            if first.0.id() != resolved.0.id() || first.1.to_bits() != resolved.1.to_bits() {
                disagree = true;
                break;
            }
        } else {
            candidate = Some(resolved);
        }
    }
    if !disagree && candidate.is_some() {
        return candidate;
    }
    let mut terminal_pair: Option<(&SketchInputEntity, f64)> = None;
    let mut terminal_ambiguous = false;
    for lane in lanes {
        let feature_markers =
            collect_handle_markers(lane.sketch_entities.iter(), feature, |marker| {
                marker.coordinates_m.is_some()
                    && matches!(
                        marker.kind(),
                        SketchInputKind::Point | SketchInputKind::ConstrainedPoint
                    )
            });
        for radial in feature_markers
            .iter()
            .copied()
            .filter(|marker| marker.local_id().is_none())
        {
            for center in feature_markers.iter().copied() {
                if center.local_id().is_none() || center.offset() >= radial.offset() {
                    continue;
                }
                let [cu, cv] = center
                    .coordinates_m
                    .map(cadmpeg_ir::units::FiniteVector::get)?;
                let [ru, rv] = radial
                    .coordinates_m
                    .map(cadmpeg_ir::units::FiniteVector::get)?;
                let radius = (ru - cu).hypot(rv - cv) * 1000.0;
                if !same_dimension_length(radius, expected_radius) {
                    continue;
                }
                if let Some(first) = terminal_pair {
                    if first.0.id() != center.id() || first.1.to_bits() != radius.to_bits() {
                        terminal_ambiguous = true;
                    }
                } else {
                    terminal_pair = Some((center, radius));
                }
            }
        }
    }
    if !terminal_ambiguous && terminal_pair.is_some() {
        return terminal_pair;
    }
    // Only 83fe defines an ordered center/radial point roster. Other native
    // carriers may use the relation-qualified witness tiers above, but their
    // point-marker order does not identify a circular-dimension pair.
    if operand_kind != FeatureInputOperandKind::Native(NativeOperandTag::TAG_83FE) {
        return None;
    }
    let mut markers = collect_handle_markers(
        lanes.iter().flat_map(|lane| &lane.sketch_entities),
        feature,
        |marker| {
            marker.local_id() != Some(0)
                && marker.coordinates_m.is_some()
                && matches!(
                    marker.kind(),
                    SketchInputKind::Point | SketchInputKind::ConstrainedPoint
                )
        },
    );
    sort_handle_markers(&mut markers);
    (|| {
        let pair = (markers.len() % 2 == 0)
            .then(|| markers.chunks_exact(2).nth(usize::from(index)))
            .flatten()?;
        let [center, radial] = pair else {
            return None;
        };
        let [cu, cv] = center.coordinates_m?.get();
        let [ru, rv] = radial.coordinates_m?.get();
        let radius = (ru - cu).hypot(rv - cv) * 1000.0;
        same_dimension_length(radius, expected_radius).then_some((*center, radius))
    })()
}

#[derive(Clone, Copy)]
pub(super) enum DeclaredEntityHandleOwner<'a> {
    Absent,
    Unique(&'a FeatureInputLane),
    Ambiguous,
}

pub(super) fn declared_entity_handle_owner<'a>(
    lanes: &'a [FeatureInputLane],
    operand: &FeatureInputOperand,
) -> DeclaredEntityHandleOwner<'a> {
    let mut owner = None;
    for lane in lanes {
        let Some(reference) = lane
            .references
            .iter()
            .find(|reference| reference.id == operand.reference_ref)
        else {
            continue;
        };
        let Some(class_ref) = reference.class_ref.as_deref() else {
            continue;
        };
        let Some(class) = lane.classes.iter().find(|class| class.id == class_ref) else {
            continue;
        };
        if class.name != "sgEntHandle" {
            continue;
        }
        if owner.is_some() {
            return DeclaredEntityHandleOwner::Ambiguous;
        }
        owner = Some(lane);
    }
    owner.map_or(
        DeclaredEntityHandleOwner::Absent,
        DeclaredEntityHandleOwner::Unique,
    )
}

/// Resolve the circular-dimension center carried by a slot handle.
///
/// A slot is an aggregate boundary descriptor, not an independent circle. Its
/// radial dimension handle therefore identifies the slot marker first and a
/// selected center point second. The two exact `sgSlotHandle` reference cells
/// are required so a slot's center cannot be guessed from its radius or from
/// the slot's boundary roster alone.
pub(super) fn declared_slot_handle_dimension_center<'a>(
    lanes: &'a [FeatureInputLane],
    feature: &str,
    operand: &FeatureInputOperand,
) -> Option<(&'a SketchInputEntity, &'a SketchInputEntity)> {
    let entity_ref = operand.entity_ref.as_deref()?;
    let DeclaredEntityHandleOwner::Unique(lane) = declared_entity_handle_owner(lanes, operand)
    else {
        return None;
    };
    let marker = lane.sketch_entities.iter().find(|marker| {
        marker.id() == entity_ref
            && marker.feature_ref.as_deref() == Some(feature)
            && matches!(
                marker.kind(),
                SketchInputKind::Native(_) | SketchInputKind::NativeHandle(_)
            )
    })?;
    let Ok(marker_offset) = usize::try_from(marker.offset()) else {
        return None;
    };
    let (_, center_indices) = slot_curve_and_center_indices(&lane.native_payload, marker_offset)?;
    let class_ref = lane
        .references
        .iter()
        .find(|reference| reference.id == operand.reference_ref)
        .and_then(|reference| reference.class_ref.as_deref())?;
    let entity_class = lane
        .classes
        .iter()
        .find(|class| class.id == class_ref)
        .filter(|class| class.name == "sgEntHandle")?;
    let bounds = (|| {
        let mut slot_classes = lane.classes.iter().filter(|class| {
            class.name == "sgSlotHandle"
                && class.offset > entity_class.offset
                && class.offset < marker.offset()
        });
        let (Some(slot_class), None) = (slot_classes.next(), slot_classes.next()) else {
            return None;
        };
        let class_end = lane
            .classes
            .iter()
            .filter(|class| class.offset > slot_class.offset)
            .map(|class| class.offset)
            .min()
            .unwrap_or_else(|| u64_from_index(lane.native_payload.len()))
            .min(marker.offset());
        let class_start = usize::try_from(slot_class.offset).ok()?;
        let class_end =
            super::DeclaredEnd::of(usize::try_from(class_end).ok()?, lane.native_payload.len())?
                .get();
        (class_start < class_end).then_some((class_start, class_end))
    })();
    let (class_start, class_end) = bounds?;
    let mut reference_indices = (class_start..class_end).filter_map(|offset| {
        let cell_end = offset.checked_add(12)?;
        if cell_end > class_end {
            return None;
        }
        let cell = lane.native_payload.get(offset..cell_end)?;
        if cell.get(..2) != Some(&[0xe7, 0x88])
            || cell.get(4..8) != Some(&[0xff; 4])
            || cell.get(8..12) != Some(&[0; 4])
        {
            return None;
        }
        Some(usize::from(View::u16_le_at(
            &lane.native_payload,
            offset + 2,
        )?))
    });
    let (Some(slot_index), Some(center_index), None) = (
        reference_indices.next(),
        reference_indices.next(),
        reference_indices.next(),
    ) else {
        return None;
    };
    let (Ok(slot_index), Ok(center_index)) =
        (u32::try_from(slot_index), u32::try_from(center_index))
    else {
        return None;
    };
    if slot_index != u32::from(operand.entity_index) || marker.local_id() != Some(slot_index) {
        return None;
    }
    let mut points = collect_handle_markers(lane.sketch_entities.iter(), feature, |candidate| {
        candidate.coordinates_m.is_some()
            && matches!(
                candidate.kind(),
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            )
    });
    sort_handle_markers(&mut points);
    let [first, second] = center_indices.map(|index| points.get(index).copied());
    let (Some(first), Some(second)) = (first, second) else {
        return None;
    };
    let center = match (
        first.local_id() == Some(center_index),
        second.local_id() == Some(center_index),
    ) {
        (true, false) => first,
        (false, true) => second,
        _ => return None,
    };
    center.coordinates_m?;
    Some((marker, center))
}

/// Resolve the indexed point-pair form of a circular dimension.
///
/// The `6e 83` operand has no explicit sketch marker. Its `sgEntHandle`
/// reference scopes an ordered point roster, while the operand index selects
/// one adjacent center/radial pair. Every pair must carry the indexed
/// center-to-radial object/local join; a radius match cannot establish the
/// carrier on its own.
pub(super) fn declared_entity_handle_indexed_circle_dimension_center<'a>(
    lanes: &'a [FeatureInputLane],
    feature: &str,
    operand: &FeatureInputOperand,
    expected_radius: f64,
) -> Option<&'a SketchInputEntity> {
    if operand.kind != FeatureInputOperandKind::Native(NativeOperandTag::TAG_836E)
        || operand.entity_ref.is_some()
        || !expected_radius.is_finite()
        || expected_radius <= 0.0
    {
        return None;
    }
    let DeclaredEntityHandleOwner::Unique(lane) = declared_entity_handle_owner(lanes, operand)
    else {
        return None;
    };
    let mut markers = collect_handle_markers(lane.sketch_entities.iter(), feature, |marker| {
        marker
            .coordinates_m
            .is_some_and(|coordinates| coordinates.into_iter().all(f64::is_finite))
            && matches!(
                marker.kind(),
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            )
    });
    sort_handle_markers(&mut markers);
    if !markers.chunks_exact(2).remainder().is_empty() {
        return None;
    }
    for pair in markers.chunks_exact(2) {
        let [center, radial] = pair else {
            return None;
        };
        let center_local_id = center.local_id()?;
        if center_local_id == 0
            || radial.object_index() != Some(center_local_id)
            || radial.local_id().is_none_or(|local_id| local_id == 0)
        {
            return None;
        }
    }
    (|| {
        let pair = markers
            .chunks_exact(2)
            .nth(usize::from(operand.entity_index))?;
        let [center, radial] = pair else {
            return None;
        };
        let [cu, cv] = center.coordinates_m?.get();
        let [ru, rv] = radial.coordinates_m?.get();
        let radius = (ru - cu).hypot(rv - cv) * 1000.0;
        same_dimension_length(radius, expected_radius).then_some(*center)
    })()
}

fn point_dimension_marker_matches_operand(
    marker: &SketchInputEntity,
    feature: &str,
    operand: &FeatureInputOperand,
) -> bool {
    let Some(entity_ref) = operand.entity_ref.as_deref() else {
        return false;
    };
    let address = u32::from(operand.entity_index);
    let identity_matches = match operand.kind {
        FeatureInputOperandKind::Native(NativeOperandTag::TAG_814C) => {
            marker.object_index() == Some(address)
        }
        FeatureInputOperandKind::Native(_) => marker.local_id() == Some(address),
        _ => false,
    };
    marker.id() == entity_ref
        && marker.feature_ref.as_deref() == Some(feature)
        && identity_matches
        && matches!(
            marker.kind(),
            SketchInputKind::Point | SketchInputKind::ConstrainedPoint
        )
}

/// Resolve the explicit point-center form of a circular dimension.
///
/// A native operand tag carries the point identity in the resolved operand
/// reference. The reference must resolve to a point marker in the unique
/// `sgEntHandle` lane. Native tag `4c 81` uses the marker's feature-local
/// object index as the identity; other native point identities use the local
/// identifier. No radius-based pair or marker-family fallback is valid for
/// this explicit identity form.
pub(super) fn declared_entity_handle_point_dimension_center<'a>(
    lanes: &'a [FeatureInputLane],
    feature: &str,
    operand: &FeatureInputOperand,
) -> Option<&'a SketchInputEntity> {
    if !matches!(operand.kind, FeatureInputOperandKind::Native(_)) {
        return None;
    }
    let DeclaredEntityHandleOwner::Unique(lane) = declared_entity_handle_owner(lanes, operand)
    else {
        return None;
    };
    for marker in &lane.sketch_entities {
        if !point_dimension_marker_matches_operand(marker, feature, operand) {
            continue;
        }
        return marker
            .coordinates_m
            .is_some_and(|coordinates| coordinates.into_iter().all(f64::is_finite))
            .then_some(marker);
    }
    None
}

/// Resolve a classless direct point identity for a circular dimension.
///
/// Some circular dimensions carry a reference cell and an explicit point
/// marker without an `sgEntHandle` class declaration. The reference kind,
/// feature, object index, marker identity, and marker-local address must all
/// agree. A point that is the radial member of an encoded center/radial pair
/// at the dimension's radius is not a circle center.
pub(super) fn direct_point_dimension_center<'a>(
    lanes: &'a [FeatureInputLane],
    feature: &str,
    operand: &FeatureInputOperand,
    expected_radius: f64,
) -> Option<&'a SketchInputEntity> {
    if !matches!(operand.kind, FeatureInputOperandKind::Native(_))
        || !expected_radius.is_finite()
        || expected_radius <= 0.0
    {
        return None;
    }
    let mut unique = None;
    for lane in lanes {
        let Some(reference) = lane
            .references
            .iter()
            .find(|reference| reference.id == operand.reference_ref)
        else {
            continue;
        };
        if reference.feature_ref.as_deref() != Some(feature)
            || reference.kind != operand.kind
            || reference.object_index != operand.entity_index
            || reference.class_ref.is_some()
        {
            continue;
        }
        let mut found = None;
        for marker in &lane.sketch_entities {
            if point_dimension_marker_matches_operand(marker, feature, operand) {
                found = Some(marker);
                break;
            }
        }
        let Some(marker) = found else {
            continue;
        };
        if !marker
            .coordinates_m
            .is_some_and(|coordinates| coordinates.into_iter().all(f64::is_finite))
        {
            continue;
        }
        if unique.is_some() {
            return None;
        }
        unique = Some((lane, marker));
    }
    let (lane, marker) = unique?;
    for [center, radial] in declared_entity_handle_pairs(lane, feature) {
        if radial.id() != marker.id() {
            continue;
        }
        let [cu, cv] = center
            .coordinates_m
            .map(cadmpeg_ir::units::FiniteVector::get)?;
        let [ru, rv] = radial
            .coordinates_m
            .map(cadmpeg_ir::units::FiniteVector::get)?;
        if same_dimension_length((ru - cu).hypot(rv - cv) * 1000.0, expected_radius) {
            return None;
        }
    }
    Some(marker)
}

pub(super) fn declared_entity_handle_circular_marker<'a>(
    lanes: &'a [FeatureInputLane],
    feature: &str,
    operand: &FeatureInputOperand,
    expected_radius: f64,
) -> Option<(&'a SketchInputEntity, f64)> {
    if !expected_radius.is_finite() || expected_radius <= 0.0 {
        return None;
    }
    let DeclaredEntityHandleOwner::Unique(lane) = declared_entity_handle_owner(lanes, operand)
    else {
        return None;
    };
    let child_pairs = declared_entity_handle_declared_child_pairs(lane, feature);
    let pairs = declared_entity_handle_pairs(lane, feature);
    // An explicit radial identity is stronger than one feature-scoped child
    // declaration. Resolve it first because an unrelated line or arc child
    // can coexist with the circular-dimension point pair. Multiple child
    // declarations remain ambiguous, even when one point pair also matches.
    if child_pairs.len() <= 1 {
        if let Some(entity_ref) = operand.entity_ref.as_deref() {
            let mut unique = None;
            for [center, radial] in &pairs {
                if radial.id() != entity_ref {
                    continue;
                }
                if unique.is_some() {
                    return None;
                }
                unique = Some([*center, *radial]);
            }
            if let Some([center, radial]) = unique {
                return (|| {
                    let [cu, cv] = center.coordinates_m?.get();
                    let [ru, rv] = radial.coordinates_m?.get();
                    let radius = (ru - cu).hypot(rv - cv) * 1000.0;
                    same_dimension_length(radius, expected_radius).then_some((center, radius))
                })();
            }
        }
    }
    if let [child_pair] = child_pairs.as_slice() {
        // The relation operand identifies the radial child when present. Use
        // that identity to reject a mismatched child. The scoped child
        // declaration already identifies this pair, so unrelated linked
        // pairs in the same feature do not make it ambiguous.
        let operand_identifies_child = operand
            .entity_ref
            .as_deref()
            .is_some_and(|entity_ref| child_pair[1].id() == entity_ref);
        if operand.entity_ref.is_some() && !operand_identifies_child {
            return None;
        }
        let [center, radial] = *child_pair;
        return (|| {
            let [cu, cv] = center.coordinates_m?.get();
            let [ru, rv] = radial.coordinates_m?.get();
            let radius = (ru - cu).hypot(rv - cv) * 1000.0;
            same_dimension_length(radius, expected_radius).then_some((center, radius))
        })();
    }
    if !child_pairs.is_empty() {
        return None;
    }
    let mut unique = None;
    for [center, radial] in pairs {
        let Some([cu, cv]) = center
            .coordinates_m
            .map(cadmpeg_ir::units::FiniteVector::get)
        else {
            continue;
        };
        let Some([ru, rv]) = radial
            .coordinates_m
            .map(cadmpeg_ir::units::FiniteVector::get)
        else {
            continue;
        };
        let radius = (ru - cu).hypot(rv - cv) * 1000.0;
        if !same_dimension_length(radius, expected_radius) {
            continue;
        }
        if unique.is_some() {
            return None;
        }
        unique = Some((center, radius));
    }
    unique
}

pub(super) fn declared_entity_handle_has_resolved_pair(
    lanes: &[FeatureInputLane],
    feature: &str,
    operand: &FeatureInputOperand,
) -> bool {
    let DeclaredEntityHandleOwner::Unique(lane) = declared_entity_handle_owner(lanes, operand)
    else {
        return false;
    };
    !declared_entity_handle_pairs(lane, feature).is_empty()
}

/// Test whether an explicit point reference is the radial member of a
/// declared entity-handle pair. Radial identity cannot be reinterpreted as a
/// center by the native point-identity fallback.
pub(super) fn declared_entity_handle_point_is_declared_radial(
    lanes: &[FeatureInputLane],
    feature: &str,
    operand: &FeatureInputOperand,
) -> bool {
    let Some(entity_ref) = operand.entity_ref.as_deref() else {
        return false;
    };
    let DeclaredEntityHandleOwner::Unique(lane) = declared_entity_handle_owner(lanes, operand)
    else {
        return false;
    };
    for [_, radial] in declared_entity_handle_pairs(lane, feature) {
        if radial.id() == entity_ref {
            return true;
        }
    }
    false
}

fn declared_entity_handle_pairs<'a>(
    lane: &'a FeatureInputLane,
    feature: &str,
) -> Vec<[&'a SketchInputEntity; 2]> {
    let mut pairs = declared_entity_handle_linked_pairs(lane, feature);
    let children = declared_entity_handle_declared_child_pairs(lane, feature);
    pairs.extend(children);
    let indexed = declared_entity_handle_indexed_point_pairs(lane, feature);
    pairs.extend(indexed);
    pairs.sort_unstable_by(|[left_center, left_radial], [right_center, right_radial]| {
        (left_center.offset(), left_radial.offset())
            .cmp(&(right_center.offset(), right_radial.offset()))
    });
    pairs.dedup_by(|left, right| left[0].id() == right[0].id() && left[1].id() == right[1].id());
    pairs
}

/// Resolve the indexed point form used by a declared entity handle when the
/// radial point carries its own local identifier. The adjacent roster order
/// and the center-to-radial object/local join are both required; a radius
/// match alone is not a carrier identity.
fn declared_entity_handle_indexed_point_pairs<'a>(
    lane: &'a FeatureInputLane,
    feature: &str,
) -> Vec<[&'a SketchInputEntity; 2]> {
    let mut markers = collect_handle_markers(lane.sketch_entities.iter(), feature, |marker| {
        marker.coordinates_m.is_some()
            && matches!(
                marker.kind(),
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            )
    });
    sort_handle_markers(&mut markers);
    let mut pairs = Vec::new();
    for (center, radial) in markers.iter().zip(markers.iter().skip(1)) {
        let Some(center_local_id) = center.local_id() else {
            continue;
        };
        if center_local_id == 0
            || radial.object_index() != Some(center_local_id)
            || radial.local_id().is_none_or(|local_id| local_id == 0)
        {
            continue;
        }
        pairs.push([*center, *radial]);
    }
    pairs
}

/// Resolve the wide child form where a curve marker is followed by its radial
/// point and the point interval declares the curve handle class. The class
/// declaration is scoped to the following marker interval; a radius match
/// alone is not sufficient because the same feature can contain repeated
/// circular construction carriers.
fn declared_entity_handle_declared_child_pairs<'a>(
    lane: &'a FeatureInputLane,
    feature: &str,
) -> Vec<[&'a SketchInputEntity; 2]> {
    let mut feature_markers =
        collect_handle_markers(lane.sketch_entities.iter(), feature, |_| true);
    sort_handle_markers(&mut feature_markers);
    let mut markers = collect_handle_markers(feature_markers.iter().copied(), feature, |marker| {
        marker.coordinates_m.is_some()
            && matches!(
                marker.kind(),
                SketchInputKind::Point
                    | SketchInputKind::ConstrainedPoint
                    | SketchInputKind::LineOrCircle
                    | SketchInputKind::Arc
            )
    });
    sort_handle_markers(&mut markers);
    let mut pairs = Vec::new();
    for (center, radial) in markers.iter().zip(markers.iter().skip(1)) {
        let class_name = match center.kind() {
            SketchInputKind::Arc => "sgArcHandle",
            SketchInputKind::LineOrCircle => "sgLineHandle",
            _ => continue,
        };
        if !matches!(
            radial.kind(),
            SketchInputKind::Point | SketchInputKind::ConstrainedPoint
        ) {
            continue;
        }
        let next_marker_offset = feature_markers
            .iter()
            .find(|marker| marker.offset() > radial.offset())
            .map(|marker| marker.offset());
        if !lane.classes.iter().any(|class| {
            class.name == class_name
                && class.offset > radial.offset()
                && next_marker_offset.is_none_or(|end| class.offset < end)
        }) {
            continue;
        }
        pairs.push([*center, *radial]);
    }
    pairs
}

fn declared_entity_handle_linked_pairs<'a>(
    lane: &'a FeatureInputLane,
    feature: &str,
) -> Vec<[&'a SketchInputEntity; 2]> {
    let mut markers = collect_handle_markers(lane.sketch_entities.iter(), feature, |marker| {
        marker.coordinates_m.is_some()
            && matches!(
                marker.kind(),
                SketchInputKind::Point
                    | SketchInputKind::ConstrainedPoint
                    | SketchInputKind::LineOrCircle
                    | SketchInputKind::Arc
            )
    });
    sort_handle_markers(&mut markers);
    let mut pairs = Vec::new();
    for (center, radial) in markers.iter().zip(markers.iter().skip(1)) {
        if !matches!(
            radial.kind(),
            SketchInputKind::Point
                | SketchInputKind::ConstrainedPoint
                | SketchInputKind::LineOrCircle
        ) {
            continue;
        }
        let Some(center_local_id) = center.local_id() else {
            continue;
        };
        if center_local_id == 0
            || radial.object_index() != Some(center_local_id)
            || !matches!(radial.local_id(), None | Some(0))
        {
            continue;
        }
        pairs.push([*center, *radial]);
    }
    pairs
}

/// Whether every sketch entity that `definition` names belongs to `sketch`,
/// by `owners`, the sketch of each entity. A string of the definition's wire
/// form that is no entity id names no entity.
fn names_only_own_entities(
    definition: &SketchConstraintDefinitionInput,
    sketch: &cadmpeg_ir::sketches::SketchId,
    owners: &HashMap<&str, &cadmpeg_ir::sketches::SketchId>,
) -> bool {
    let Ok(value) = cadmpeg_core::serde_erase::to_json_value(definition) else {
        return false;
    };
    let mut pending = vec![&value];
    while let Some(value) = pending.pop() {
        match value {
            serde_json::Value::String(text) => {
                if owners
                    .get(text.as_str())
                    .is_some_and(|owner| *owner != sketch)
                {
                    return false;
                }
            }
            serde_json::Value::Array(values) => pending.extend(values),
            serde_json::Value::Object(fields) => pending.extend(fields.values()),
            _ => {}
        }
    }
    true
}

#[cfg(test)]
pub(crate) fn project_relation_bindings(
    ctx: &DecodeContext<'_>,
    constraints: &mut Vec<SketchConstraint>,
    sketches: &[cadmpeg_ir::sketches::Sketch],
    features: &[cadmpeg_ir::features::Feature],
    sketch_entities: &[SketchEntity],
    parameters: &[cadmpeg_ir::features::parameters::DesignParameter],
    lanes: &[FeatureInputLane],
) -> Result<(), cadmpeg_core::CodecError> {
    project_relation_bindings_with_cache(
        ctx,
        constraints,
        sketches,
        features,
        sketch_entities,
        parameters,
        super::lane_cache::CachedLanes {
            lanes,
            context: super::lane_cache::CachedLaneContext::default(),
        },
    )
}

pub(crate) fn project_relation_bindings_with_cache(
    ctx: &DecodeContext<'_>,
    constraints: &mut Vec<SketchConstraint>,
    sketches: &[cadmpeg_ir::sketches::Sketch],
    features: &[cadmpeg_ir::features::Feature],
    sketch_entities: &[SketchEntity],
    parameters: &[cadmpeg_ir::features::parameters::DesignParameter],
    input_lanes: super::lane_cache::CachedLanes<'_, '_, '_>,
) -> Result<(), cadmpeg_core::CodecError> {
    let lanes = input_lanes.lanes;
    let cache = input_lanes.context.cache;
    let mut sketches_by_feature = HashMap::new();
    for feature in features {
        let cadmpeg_ir::features::FeatureDefinition::Operation(
            cadmpeg_ir::features::FeatureOperation::Sketch {
                sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(Some(sketch)),
            },
        ) = feature.evaluation.definition()
        else {
            continue;
        };
        let Some(native_ref) = feature.native_ref.as_deref() else {
            continue;
        };
        sketches_by_feature.insert(native_ref, sketch);
    }
    let transforms =
        marker_transform_candidates_by_feature(features, sketches, sketch_entities, lanes);
    let loci_by_marker = profile_loci_by_marker(ctx, features, sketches, sketch_entities, lanes)?;
    let mut markers_by_id = HashMap::new();
    for marker in lanes.iter().flat_map(|lane| &lane.sketch_entities) {
        markers_by_id.insert(marker.id(), marker);
    }
    let relation_parameters =
        owned_relation_parameters_with_cache(cache, features, parameters, lanes);
    let entity_sketches = sketch_entities
        .iter()
        .map(|entity| (entity.id().as_str(), &entity.sketch))
        .collect::<HashMap<_, _>>();
    let mut parameters_by_id = HashMap::new();
    for parameter in parameters {
        parameters_by_id.insert(&parameter.id, parameter);
    }
    // The native-reference index keeps the earliest constraint for duplicate
    // references and is updated when this projection appends a constraint.
    let mut constraints_by_native_ref = HashMap::<String, usize>::new();
    for (index, constraint) in constraints.iter().enumerate() {
        if let Some(native_ref) = constraint.native_ref.as_deref() {
            if !constraints_by_native_ref.contains_key(native_ref) {
                let key = native_ref.to_string();
                constraints_by_native_ref.insert(key, index);
            }
        }
    }
    for lane in lanes {
        let cached = cache.and_then(|cache| cache.get(lane));
        let lane_key = lane
            .id
            .rsplit_once('#')
            .map_or(lane.id.as_str(), |(_, key)| key);
        let owned_ids;
        let ids = if let Some(cached) = cached {
            cached.lane_ids()
        } else {
            owned_ids = LaneIds::new(lane);
            &owned_ids
        };
        let owned_curve_markers;
        let curve_markers = if let Some(cached) = cached {
            cached.curve_markers()
        } else {
            owned_curve_markers = curve_record_markers(lane);
            &owned_curve_markers
        };
        for relation in &lane.relation_instances {
            let existing = constraints_by_native_ref.get(relation.id.as_str()).copied();
            if existing.is_some_and(|index| {
                !matches!(
                    constraints[index].definition.kind(),
                    SketchConstraintDefinitionInput::Native { .. }
                )
            }) {
                continue;
            }
            let Some(parameter_id) = relation_parameters.get(&relation.id) else {
                continue;
            };
            let Some(sketch) = sketches_by_feature.get(relation.feature_ref.as_str()) else {
                continue;
            };
            let parameter = parameter_id
                .as_ref()
                .and_then(|parameter| parameters_by_id.get(parameter))
                .copied();
            let native_kind = relation_native_kind(relation.family);
            let mut entities = Vec::new();
            for marker in relation
                .operands
                .iter()
                .filter_map(|operand| operand.entity_ref.as_deref())
            {
                for entity in marker_entities(
                    ctx,
                    marker,
                    &markers_by_id,
                    &loci_by_marker,
                    MarkerEntityFilter::All,
                )? {
                    entities.push(entity);
                }
            }
            entities.sort_unstable_by(|left, right| left.as_str().cmp(right.as_str()));
            entities.dedup();
            // A marker can also have an entity in a sketch the feature does
            // not bind, such as its unbound marker sketch beside a stream
            // circle; the constraint names only entities of its own sketch.
            entities.retain(|entity| entity_sketches.get(entity.as_str()) == Some(sketch));
            let typed_definition = match relation.family {
                FeatureInputRelationFamily::PointPointHorizontalDistance
                | FeatureInputRelationFamily::PointPointVerticalDistance => {
                    profile_axis_for_relation(
                        relation,
                        transforms
                            .get(relation.feature_ref.as_str())
                            .map(Vec::as_slice),
                    )
                    .map(|profile_axis| {
                        typed_relation_definition_with_profile_axis(
                            ctx,
                            relation,
                            parameter,
                            crate::resolved_features::relation_loci::SketchRelationEntities {
                                sketch,
                                sketch_entities,
                            },
                            &markers_by_id,
                            &loci_by_marker,
                            Some(profile_axis),
                        )
                    })
                    .transpose()?
                    .flatten()
                }
                _ => typed_relation_definition(
                    ctx,
                    relation,
                    parameter,
                    sketch,
                    sketch_entities,
                    &markers_by_id,
                    &loci_by_marker,
                )?,
            };
            let typed_definition = typed_definition
                .filter(|definition| names_only_own_entities(definition, sketch, &entity_sketches));
            let typed_definition = match typed_definition {
                Some(definition)
                    if relation_contradicts_geometry(parameter, &definition, sketch_entities)? =>
                {
                    None
                }
                definition => definition,
            };
            let definition = if let Some(definition) = typed_definition {
                definition
            } else {
                let mut operands = Vec::new();
                for operand in &relation.operands {
                    let native_ref = operand.entity_ref.as_deref().map(str::to_owned);
                    operands.push(SketchNativeOperand {
                        native_kind: operand_kind_name(operand.kind),
                        field: None,
                        object_index: Some(u32::from(operand.entity_index)),
                        native_ref,
                    });
                }
                SketchConstraintDefinitionInput::Native {
                    native_kind,
                    native_state: None,
                    native_flags: None,
                    native_properties: std::collections::BTreeMap::new(),
                    entities,
                    parameter: parameter.map(|parameter| parameter.id.clone()),
                    operands,
                }
            };
            let has_display_scalar = relation_display_scalar_for_parameter(relation, ids).is_some();
            let Ok(definition) =
                cadmpeg_ir::sketches::SketchConstraintDefinition::try_from(definition)
            else {
                continue;
            };
            let id_text = format!(
                "sldprt:model:sketch-constraint#relation:{lane_key}:{}",
                relation.offset
            );
            let projected = SketchConstraint {
                id: match SketchConstraintId::mint(id_text) {
                    Ok(id) => id,
                    Err(_) => continue,
                },
                sketch: (*sketch).clone(),
                definition,
                name: None,
                driving: relation
                    .parameter_scalar_ref()
                    .map(|_| true)
                    .or_else(|| has_display_scalar.then_some(false)),
                active: None,
                virtual_space: None,
                visible: None,
                orientation: None,
                label_distance: None,
                label_position: None,
                metadata: None,
                native_ref: Some(relation.id.clone()),
            };
            if let Some(index) = existing {
                if !matches!(
                    projected.definition.kind(),
                    SketchConstraintDefinitionInput::Native { .. }
                ) {
                    constraints[index] = projected;
                }
            } else {
                let key = relation.id.clone();
                constraints_by_native_ref.insert(key, constraints.len());
                constraints.push(projected);
            }
        }
        for marker in &lane.sketch_entities {
            if curve_markers.contains(marker.id()) {
                continue;
            }
            let existing = constraints_by_native_ref.get(marker.id()).copied();
            if existing.is_some_and(|index| {
                !matches!(
                    constraints[index].definition.kind(),
                    SketchConstraintDefinitionInput::Native { .. }
                )
            }) {
                continue;
            }
            let Some(sketch) = marker
                .feature_ref
                .as_deref()
                .and_then(|feature| sketches_by_feature.get(feature))
            else {
                continue;
            };
            let Some(mut definition) = typed_marker_relation_definition_in_sketch(
                ctx,
                marker,
                sketch,
                sketch_entities,
                &markers_by_id,
                &loci_by_marker,
            )?
            else {
                continue;
            };
            if !matches!(definition, SketchConstraintDefinitionInput::Native { .. })
                && marker_relation_contradicts_geometry(marker, &definition, sketch_entities)?
            {
                definition = native_marker_relation_definition(
                    ctx,
                    marker,
                    &markers_by_id,
                    &loci_by_marker,
                )?;
            }
            let Ok(definition) =
                cadmpeg_ir::sketches::SketchConstraintDefinition::try_from(definition)
            else {
                continue;
            };
            let id_text = format!(
                "sldprt:model:sketch-constraint#marker:{lane_key}:{}",
                marker.offset()
            );
            let projected = SketchConstraint {
                id: match SketchConstraintId::mint(id_text) {
                    Ok(id) => id,
                    Err(_) => continue,
                },
                sketch: (*sketch).clone(),
                definition,
                name: None,
                driving: None,
                active: None,
                virtual_space: None,
                visible: None,
                orientation: None,
                label_distance: None,
                label_position: None,
                metadata: None,
                native_ref: Some(marker.id().to_string()),
            };
            if let Some(index) = existing {
                if !matches!(
                    projected.definition.kind(),
                    SketchConstraintDefinitionInput::Native { .. }
                ) {
                    constraints[index] = projected;
                }
            } else {
                let key = marker.id().to_string();
                constraints_by_native_ref.insert(key, constraints.len());

                constraints.push(projected);
            }
        }
    }
    super::relation_table::project_relation_tables_with_cache(
        cache,
        constraints,
        &sketches_by_feature,
        sketch_entities,
        lanes,
    );
    Ok(())
}

pub(crate) fn owned_relation_parameters<'a>(
    features: &[cadmpeg_ir::features::Feature],
    parameters: &[cadmpeg_ir::features::parameters::DesignParameter],
    lanes: impl IntoIterator<Item = &'a FeatureInputLane>,
) -> HashMap<String, Option<cadmpeg_ir::features::ParameterId>> {
    owned_relation_parameters_with_cache(None, features, parameters, lanes)
}

fn owned_relation_parameters_with_cache<'a>(
    cache: Option<&super::lane_cache::LaneScanCache<'_>>,
    features: &[cadmpeg_ir::features::Feature],
    parameters: &[cadmpeg_ir::features::parameters::DesignParameter],
    lanes: impl IntoIterator<Item = &'a FeatureInputLane>,
) -> HashMap<String, Option<cadmpeg_ir::features::ParameterId>> {
    let mut lane_refs = Vec::new();
    for lane in lanes {
        lane_refs.push(lane);
    }
    let mut owned = HashMap::new();
    if lane_refs
        .iter()
        .all(|lane| lane.relation_instances.is_empty())
    {
        return owned;
    }
    let mut parameters_by_scalar = HashMap::<&str, _>::new();
    for parameter in parameters {
        let Some(native_ref) = parameter.native_ref.as_deref() else {
            continue;
        };
        parameters_by_scalar.insert(native_ref, parameter);
    }
    let named = RelationParameters::new(features, parameters);
    let lane_id_storage = lane_refs
        .iter()
        .map(|lane| match cache.and_then(|cache| cache.get(lane)) {
            Some(cached) => Ok(cached.lane_ids()),
            None => Err(LaneIds::new(lane)),
        })
        .collect::<Vec<_>>();
    let lane_ids = lane_refs
        .iter()
        .zip(&lane_id_storage)
        .map(|(lane, slot)| match slot {
            Ok(ids) => (*lane, *ids),
            Err(ids) => (*lane, ids),
        })
        .collect::<Vec<_>>();
    let mut claimed = HashSet::new();
    for (lane, ids) in &lane_ids {
        for relation in &lane.relation_instances {
            let Some(scalar) = relation.parameter_scalar_ref() else {
                continue;
            };
            let parameter = if let Some(parameter) = parameters_by_scalar.get(scalar) {
                Some(&parameter.id)
            } else {
                relation_parameter_by_driving_name(relation, ids, &named)
                    .map(|parameter| &parameter.id)
            };
            if let Some(parameter) = parameter {
                claimed.insert(parameter.clone());
            }
            owned.insert(relation.id.clone(), parameter.cloned());
        }
    }
    for (lane, ids) in &lane_ids {
        let mut circle_drivers = None;
        for relation in &lane.relation_instances {
            if relation.parameter_scalar_ref().is_some() {
                continue;
            }
            let mut exact_matches = relation
                .scalar_refs()
                .iter()
                .filter_map(|scalar| parameters_by_scalar.get(scalar.as_str()).copied());
            if let (Some(parameter), None) = (exact_matches.next(), exact_matches.next()) {
                if claimed.insert(parameter.id.clone()) {
                    owned.insert(relation.id.clone(), Some(parameter.id.clone()));
                }
                continue;
            }
            let mut parameter = named.by_relation_id(relation);
            if parameter.is_none() {
                parameter = relation_parameter_by_driving_name(relation, ids, &named);
            }
            if parameter.is_none() {
                if let Some(scalar) = circle_drivers
                    .get_or_insert_with(|| CircleHandleDrivers::new(lane))
                    .driver(relation)
                {
                    parameter = parameters_by_scalar.get(scalar.id.as_str()).copied();
                }
            }
            if parameter.is_none() {
                parameter = relation_parameter_by_display_name(relation, ids, &named);
            }
            let Some(parameter) = parameter else {
                continue;
            };
            if claimed.insert(parameter.id.clone()) {
                owned.insert(relation.id.clone(), Some(parameter.id.clone()));
            }
        }
    }
    owned
}

/// One lane's scalars and object-name values by id.
///
/// A payload can repeat an id. The `first_` lookups give the earliest record
/// with it, as a forward search does; the `last_` lookups give the latest, as
/// a map collected in lane order does.
pub(crate) struct LaneIds<'a> {
    scalars: HashMap<&'a str, [&'a FeatureInputScalar; 2]>,
    names: HashMap<&'a str, [&'a str; 2]>,
}

impl<'a> LaneIds<'a> {
    pub(crate) fn new(lane: &'a FeatureInputLane) -> Self {
        fn first_and_last<'a, T: Copy>(
            records: impl Iterator<Item = (&'a str, T)>,
        ) -> HashMap<&'a str, [T; 2]> {
            let mut by_id = HashMap::<_, [T; 2]>::new();
            for (id, record) in records {
                by_id
                    .entry(id)
                    .and_modify(|[_, last]| *last = record)
                    .or_insert([record, record]);
            }
            by_id
        }
        Self {
            scalars: first_and_last(
                lane.scalars
                    .iter()
                    .map(|scalar| (scalar.id.as_str(), scalar)),
            ),
            names: first_and_last(
                lane.names
                    .iter()
                    .map(|name| (name.id.as_str(), name.value.as_str())),
            ),
        }
    }

    fn first_scalar(&self, id: &str) -> Option<&'a FeatureInputScalar> {
        self.scalars.get(id).map(|[first, _]| *first)
    }

    fn last_scalar(&self, id: &str) -> Option<&'a FeatureInputScalar> {
        self.scalars.get(id).map(|[_, last]| *last)
    }

    fn first_name(&self, id: &str) -> Option<&'a str> {
        self.names.get(id).map(|[first, _]| *first)
    }

    fn last_name(&self, id: &str) -> Option<&'a str> {
        self.names.get(id).map(|[_, last]| *last)
    }
}

/// The design parameters relation ownership can name, by owner and name and
/// by recorded relation id.
pub(super) struct RelationParameters<'a> {
    /// The first feature with each native ref.
    owners: HashMap<&'a str, &'a cadmpeg_ir::features::FeatureId>,
    by_owner_name: HashMap<
        &'a cadmpeg_ir::features::FeatureId,
        HashMap<&'a str, Vec<&'a cadmpeg_ir::features::parameters::DesignParameter>>,
    >,
    /// Reference relation parameters by their recorded relation id.
    by_relation_id: HashMap<&'a str, Vec<&'a cadmpeg_ir::features::parameters::DesignParameter>>,
}

impl<'a> RelationParameters<'a> {
    pub(super) fn new(
        features: &'a [cadmpeg_ir::features::Feature],
        parameters: &'a [cadmpeg_ir::features::parameters::DesignParameter],
    ) -> Self {
        let mut owners = HashMap::new();
        for feature in features {
            if let Some(native_ref) = feature.native_ref.as_deref() {
                owners.entry(native_ref).or_insert(&feature.id);
            }
        }
        let mut by_owner_name = HashMap::<_, HashMap<_, Vec<_>>>::new();
        let mut by_relation_id = HashMap::<_, Vec<_>>::new();
        for parameter in parameters {
            if let Some(owner) = parameter.owner.as_ref() {
                by_owner_name
                    .entry(owner)
                    .or_default()
                    .entry(parameter.name.as_str())
                    .or_default()
                    .push(parameter);
            }
            if let Some(relation_id) = parameter.properties.get(RELATION_PARAMETER_ID_PROPERTY) {
                if is_reference_relation_parameter(parameter) {
                    by_relation_id
                        .entry(relation_id.as_str())
                        .or_default()
                        .push(parameter);
                }
            }
        }
        Self {
            owners,
            by_owner_name,
            by_relation_id,
        }
    }

    /// The parameters named `name` of the feature that owns `relation`, in
    /// order; `None` when no feature owns it.
    fn named(
        &self,
        relation: &FeatureInputRelationInstance,
        name: &str,
    ) -> Option<&[&'a cadmpeg_ir::features::parameters::DesignParameter]> {
        let owner = self.owners.get(relation.feature_ref.as_str())?;
        Some(
            self.by_owner_name
                .get(owner)
                .and_then(|names| names.get(name))
                .map_or(&[], Vec::as_slice),
        )
    }

    fn by_relation_id(
        &self,
        relation: &FeatureInputRelationInstance,
    ) -> Option<&'a cadmpeg_ir::features::parameters::DesignParameter> {
        match self.by_relation_id.get(relation.id.as_str())?.as_slice() {
            [parameter] => Some(*parameter),
            _ => None,
        }
    }
}

fn relation_display_scalar<'a>(
    relation: &FeatureInputRelationInstance,
    ids: &LaneIds<'a>,
) -> Option<&'a FeatureInputScalar> {
    if let Some(display_id) = relation.display_scalar_ref() {
        return ids
            .first_scalar(display_id)
            .filter(|scalar| scalar.role == FeatureInputScalarRole::Display);
    }
    let mut candidates = relation
        .scalar_refs()
        .iter()
        .filter_map(|scalar_id| ids.first_scalar(scalar_id))
        .filter(|scalar| scalar.role == FeatureInputScalarRole::Display);
    let (Some(scalar), None) = (candidates.next(), candidates.next()) else {
        return None;
    };
    Some(scalar)
}

pub(super) fn relation_display_scalar_for_parameter<'a>(
    relation: &FeatureInputRelationInstance,
    ids: &LaneIds<'a>,
) -> Option<&'a FeatureInputScalar> {
    if let Some(scalar) = relation_display_scalar(relation, ids) {
        return Some(scalar);
    }
    if relation.family != FeatureInputRelationFamily::CircleDiameter
        || relation.parameter_scalar_ref().is_some()
        || relation.display_scalar_ref().is_some()
        || relation.scalar_refs().len() < 2
        || relation.operands.len() != 1
    {
        return None;
    }
    let mut scalars = Vec::new();
    for scalar_id in relation.scalar_refs() {
        if let Some(scalar) = ids.first_scalar(scalar_id) {
            scalars.push(scalar);
        }
    }
    let &first = scalars.first()?;
    if scalars.windows(2).any(|pair| {
        pair[1].ordinal
            != if pair[0].ordinal == u32::MAX {
                pair[0].ordinal
            } else {
                pair[0].ordinal + 1
            }
    }) {
        return None;
    }
    let first_name = ids.first_name(&first.name)?;
    let first_kind = first.operands.first().map(|operand| operand.kind)?;
    let mut entity_indices = HashSet::new();
    for scalar in &scalars {
        let [operand] = scalar.operands.as_slice() else {
            return None;
        };
        let name = ids.first_name(&scalar.name)?;
        if scalar.role != FeatureInputScalarRole::Display
            || operand.kind != first_kind
            || operand.kind != relation.operands[0].kind
            || name != first_name
            || !entity_indices.insert(operand.entity_index)
        {
            return None;
        }
    }
    (scalars.len() == relation.scalar_refs().len()).then_some(first)
}

fn relation_parameter_matches_display_scalar(
    parameter: &cadmpeg_ir::features::parameters::DesignParameter,
    family: FeatureInputRelationFamily,
    scalar: &FeatureInputScalar,
) -> bool {
    match family {
        FeatureInputRelationFamily::Angle => match parameter.value.as_ref() {
            Some(cadmpeg_ir::features::parameters::ParameterValue::Angle(value)) => {
                same_dimension_angle(value.get(), scalar.value.get())
            }
            Some(cadmpeg_ir::features::parameters::ParameterValue::Real(value)) => {
                same_dimension_angle(value.get(), scalar.value.get())
            }
            _ => false,
        },
        FeatureInputRelationFamily::CircleDiameter
        | FeatureInputRelationFamily::LineLineDistance
        | FeatureInputRelationFamily::PointPointDistance
        | FeatureInputRelationFamily::PointLineDistance
        | FeatureInputRelationFamily::PointPointHorizontalDistance
        | FeatureInputRelationFamily::PointPointVerticalDistance => {
            match parameter.value.as_ref() {
                Some(cadmpeg_ir::features::parameters::ParameterValue::Length(value)) => {
                    same_dimension_length(value.get(), scalar.value.get() * 1000.0)
                }
                Some(cadmpeg_ir::features::parameters::ParameterValue::Integer(value)) => {
                    crate::history::parameters::eval::exact_integer_f64(*value).is_some_and(
                        |value| same_dimension_length(value, scalar.value.get() * 1000.0),
                    )
                }
                // An untyped native real is still in the source scalar's SI
                // units until relation typing applies the family unit.
                Some(cadmpeg_ir::features::parameters::ParameterValue::Real(value)) => {
                    same_dimension_length(value.get(), scalar.value.get())
                }
                _ => false,
            }
        }
    }
}

fn relation_parameter_by_driving_name<'a>(
    relation: &FeatureInputRelationInstance,
    ids: &LaneIds<'_>,
    named: &RelationParameters<'a>,
) -> Option<&'a cadmpeg_ir::features::parameters::DesignParameter> {
    let mut driving_names = relation
        .parameter_scalar_ref()
        .into_iter()
        .chain(relation.scalar_refs().iter().map(String::as_str))
        .filter_map(|scalar| ids.last_scalar(scalar))
        .filter(|scalar| scalar.role == FeatureInputScalarRole::Driving)
        .filter_map(|scalar| ids.last_name(&scalar.name));
    let name = driving_names.next()?;
    if driving_names.any(|candidate| candidate != name) {
        return None;
    }
    let [parameter] = named.named(relation, name)? else {
        return None;
    };
    Some(*parameter)
}

pub(super) fn relation_parameter_by_display_name<'a>(
    relation: &FeatureInputRelationInstance,
    ids: &LaneIds<'_>,
    named: &RelationParameters<'a>,
) -> Option<&'a cadmpeg_ir::features::parameters::DesignParameter> {
    let display_scalar = relation_display_scalar_for_parameter(relation, ids)?;
    let name = ids.last_name(&display_scalar.name)?;
    let (first, rest) = named.named(relation, name)?.split_first()?;
    (rest.iter().all(|parameter| parameter.id == first.id)
        && relation_parameter_matches_display_scalar(first, relation.family, display_scalar))
    .then_some(*first)
}

#[cfg(test)]
mod relation_geometry_tests {
    use super::super::relation_loci::same_dimension_length;
    use super::{
        indexed_geometry_ref_matches, project_relation_bindings,
        project_relation_solved_line_geometry, project_relation_solved_point_geometry,
        project_spatial_relation_bindings, spatial_point_line_distance, unique_dynamic_line_pair,
    };
    use crate::records::operand_tag::NativeOperandTag;
    use crate::records::FeatureInputLane;
    use crate::records::FeatureInputOperand;
    use crate::records::FeatureInputOperandKind;
    use crate::records::FeatureInputRelationFamily;
    use crate::records::FeatureInputRelationInstance;
    use crate::records::FeatureInputScalar;
    use crate::records::FeatureInputScalarRole;
    use crate::records::SketchInputEntity;
    use crate::records::SketchInputKind;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::sketches::SketchConstraintDefinitionInput;
    use cadmpeg_ir::sketches::SketchEntity;
    use cadmpeg_ir::sketches::SketchEntityId;
    use cadmpeg_ir::sketches::SketchGeometry;
    use cadmpeg_ir::sketches::SketchGeometryDefinition;
    use std::collections::HashMap;

    const TEST_LINE_GEOMETRY_QUANTUM: f64 = 1.0 / 100_000_000.0;

    #[test]
    fn indexed_geometry_refs_match_only_canonical_exact_ids() {
        assert!(indexed_geometry_ref_matches(
            "feature:solver-line:12",
            "feature",
            ":solver-line:",
            12,
        ));
        for value in [
            "feature-extra:solver-line:12",
            "feature:solver-line:012",
            "feature:solver-line:+12",
            "feature:solver-line:12-extra",
            "feature:operand:12",
        ] {
            assert!(!indexed_geometry_ref_matches(
                value,
                "feature",
                ":solver-line:",
                12,
            ));
        }
    }

    #[test]
    fn solver_point_relation_projects_graph_resolved_operands() {
        use cadmpeg_ir::features::parameters::ParameterValue;
        use cadmpeg_ir::features::{
            Feature, FeatureDefinition, FeatureId, FeatureOperation, ParameterId,
        };
        use cadmpeg_ir::scalar::Length;
        use cadmpeg_ir::sketches::{Sketch, SketchLocus, SketchPlacement};
        use std::collections::BTreeMap;

        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            b"relation test",
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();

        let sketch = cadmpeg_ir::sketches::SketchId::mint("synthetic:test:id#sketch").unwrap();
        let feature = Feature {
            product_definition: None,
            id: FeatureId::mint("synthetic:test:id#feature").expect("identity grammar"),
            ordinal: 0,
            name: None,
            suppressed: Some(false),
            dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
            source_properties: BTreeMap::new(),
            source_tag: None,
            source_text: None,
            source_content: cadmpeg_ir::features::FeatureContent::default(),
            evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::from_definition(
                FeatureDefinition::Operation(FeatureOperation::Sketch {
                    sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(Some(
                        sketch.clone(),
                    )),
                }),
            ),
            native_ref: Some("feature-native".into()),
        };
        let marker = |id: &str, ordinal: u32, offset: u64, coordinates_m: Option<[f64; 2]>| {
            let mut marker =
                SketchInputEntity::new(id, "lane#test", ordinal, offset, SketchInputKind::Point);
            marker.feature_ref = Some("feature-native".into());
            marker.coordinates_m = coordinates_m.and_then(cadmpeg_ir::units::FiniteVector::new);
            marker
        };
        let operand = |offset: u64, entity_index: u16| FeatureInputOperand {
            offset,
            reference_ref: format!("reference-{offset}"),
            kind: FeatureInputOperandKind::Native(NativeOperandTag::TAG_8100),
            entity_index,
            entity_ref: None,
        };
        let scalar =
            |id: &str, offset: u64, value: f64, operands| crate::records::FeatureInputScalar {
                id: id.into(),
                parent: "lane#test".into(),
                feature_ref: Some("feature-native".into()),
                ordinal: 0,
                offset,
                object_id: 0,
                name: "distance".into(),
                value: cadmpeg_ir::scalar::FiniteReal::new(value).expect("finite test scalar"),
                role: FeatureInputScalarRole::Driving,
                operands,
                archive_class: None,
                archive_object_id: None,
            };
        let relation = FeatureInputRelationInstance {
            id: "relation".into(),
            parent: "lane#test".into(),
            ordinal: 0,
            offset: 30,
            family: FeatureInputRelationFamily::PointPointDistance,
            class_ref: "class".into(),
            feature_ref: "feature-native".into(),
            scalars: crate::records::relation_scalars::RelationScalars::from_refs(
                vec!["terminal".into()],
                Some("terminal".into()),
                None,
            )
            .unwrap(),
            operands: vec![operand(40, 12), operand(52, 13)],
        };
        let lane = FeatureInputLane {
            id: "lane#test".into(),
            configuration: None,
            native_payload: Vec::new().into(),
            classes: Vec::new(),
            names: Vec::new(),
            scalars: vec![
                scalar("center-1", 10, 0.008, vec![operand(11, 13), operand(12, 3)]),
                scalar(
                    "center-2",
                    20,
                    0.0015,
                    vec![operand(21, 13), operand(22, 4)],
                ),
                scalar(
                    "terminal",
                    30,
                    0.007,
                    vec![operand(31, 12), operand(32, 13)],
                ),
            ],
            relation_bindings: Vec::new(),
            relation_instances: vec![relation.clone()],
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: vec![
                marker("origin", 0, 0, Some([0.0, 0.0])),
                marker("negative", 1, 1, Some([-0.007, 0.0])),
                marker("first-center", 2, 2, Some([0.008, 0.0])),
                marker("second-center", 3, 3, Some([0.0015, 0.0])),
            ],
        };
        let parameter = cadmpeg_ir::features::parameters::DesignParameter {
            product_definition: None,
            id: ParameterId::mint("synthetic:test:id#distance").expect("identity grammar"),
            owner: Some(feature.id.clone()),
            ordinal: 0,
            name: "distance".into(),
            expression: "7mm".into(),
            display: None,
            value: Some(ParameterValue::Length(Length::new(7.0).unwrap())),
            dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
            properties: BTreeMap::new(),
            pmi: None,
            native_ref: Some("terminal".into()),
        };
        let sketches = vec![Sketch {
            id: sketch.clone(),
            name: None,
            configuration: None,
            visible: None,
            placement: SketchPlacement::Unresolved {},
            profiles: cadmpeg_ir::sketches::SketchProfiles::default(),
            native_ref: Some("lane#test".into()),
        }];
        let mut entities = Vec::new();

        project_relation_solved_point_geometry(
            &ctx,
            &mut entities,
            &sketches,
            std::slice::from_ref(&feature),
            std::slice::from_ref(&parameter),
            std::slice::from_ref(&lane),
        )
        .unwrap();

        let mut positions = entities
            .iter()
            .filter_map(|entity| {
                let geometry_ref = entity.geometry_ref.as_deref()?;
                let SketchGeometryDefinition::Point { position } = *entity.geometry.definition()
                else {
                    return None;
                };
                Some((geometry_ref, position.get()))
            })
            .collect::<HashMap<_, _>>();
        assert_eq!(
            positions.remove("relation:operand:0"),
            Some(Point2::new(-7.0, 0.0))
        );
        assert_eq!(
            positions.remove("relation:operand:1"),
            Some(Point2::new(0.0, 0.0))
        );
        assert!(positions.is_empty());

        let mut constraints = Vec::new();
        project_relation_bindings(
            &ctx,
            &mut constraints,
            &sketches,
            std::slice::from_ref(&feature),
            &entities,
            std::slice::from_ref(&parameter),
            std::slice::from_ref(&lane),
        )
        .unwrap();
        let [constraint] = constraints.as_slice() else {
            panic!("one solver-point constraint");
        };
        assert!(matches!(
            constraint.definition.kind(),
            SketchConstraintDefinitionInput::DistanceLoci { first, second, .. }
                if first == &SketchLocus::Entity(
                    SketchEntityId::mint("sldprt:model:sketch-entity#solver-point:test:30:0").unwrap()
                ) && second == &SketchLocus::Entity(
                    SketchEntityId::mint("sldprt:model:sketch-entity#solver-point:test:30:1").unwrap()
                )
        ));
    }

    #[test]
    fn solver_line_relation_prefers_marker_endpoint_join() {
        use cadmpeg_ir::features::parameters::ParameterValue;
        use cadmpeg_ir::features::{
            Feature, FeatureDefinition, FeatureId, FeatureOperation, ParameterId,
        };
        use cadmpeg_ir::math::{Point3, Vector3};
        use cadmpeg_ir::scalar::Length;
        use cadmpeg_ir::sketches::{Sketch, SketchId, SketchPlacement};
        use std::collections::BTreeMap;
        const FEATURE: &str = "feature-native";
        const LANE: &str = "lane#test";

        let sketch_id = SketchId::mint("synthetic:test:id#sketch").unwrap();
        let feature = Feature {
            product_definition: None,
            id: FeatureId::mint("synthetic:test:id#feature").expect("identity grammar"),
            ordinal: 0,
            name: None,
            suppressed: Some(false),
            dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
            source_properties: BTreeMap::new(),
            source_tag: None,
            source_text: None,
            source_content: cadmpeg_ir::features::FeatureContent::default(),
            evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::from_definition(
                FeatureDefinition::Operation(FeatureOperation::Sketch {
                    sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(Some(
                        sketch_id.clone(),
                    )),
                }),
            ),
            native_ref: Some(FEATURE.into()),
        };
        let point = |id: &str, ordinal: u32, offset: u64, u: f64, v: f64| {
            let mut marker =
                SketchInputEntity::new(id, LANE, ordinal, offset, SketchInputKind::Point);
            marker.feature_ref = Some(FEATURE.into());
            marker.coordinates_m = cadmpeg_ir::units::FiniteVector::new([u / 1000.0, v / 1000.0]);
            marker
        };
        let mut first_start = point("first-start", 2, 10, 0.0, 0.0);
        first_start = first_start.with_test_identity(Some(2), first_start.local_id());
        let mut first_end = point("first-end", 3, 11, 10.0, 0.0);
        first_end = first_end.with_test_identity(Some(3), first_end.local_id());
        let mut second_start = point("second-start", 4, 12, 0.0, 5.0);
        second_start = second_start.with_test_identity(Some(4), second_start.local_id());
        let mut second_end = point("second-end", 5, 13, 10.0, 5.0);
        second_end = second_end.with_test_identity(Some(5), second_end.local_id());
        let mut first_line =
            SketchInputEntity::new("first-line", LANE, 6, 20, SketchInputKind::LineOrCircle);
        first_line.feature_ref = Some(FEATURE.into());
        first_line = first_line.with_test_identity(Some(0), first_line.local_id());
        first_line.links = crate::records::SketchInputLinks::new(
            0,
            vec![
                crate::records::SketchInputLink {
                    local_id: 0,
                    entity_ref: first_start.id().to_string(),
                },
                crate::records::SketchInputLink {
                    local_id: 1,
                    entity_ref: first_end.id().to_string(),
                },
            ],
        );
        let mut second_line =
            SketchInputEntity::new("second-line", LANE, 7, 21, SketchInputKind::LineOrCircle);
        second_line.feature_ref = Some(FEATURE.into());
        second_line = second_line.with_test_identity(Some(1), second_line.local_id());
        second_line.links = crate::records::SketchInputLinks::new(
            0,
            vec![
                crate::records::SketchInputLink {
                    local_id: 2,
                    entity_ref: second_start.id().to_string(),
                },
                crate::records::SketchInputLink {
                    local_id: 3,
                    entity_ref: second_end.id().to_string(),
                },
            ],
        );
        let relation = FeatureInputRelationInstance {
            id: "relation".into(),
            parent: LANE.into(),
            ordinal: 0,
            offset: 30,
            family: FeatureInputRelationFamily::LineLineDistance,
            class_ref: "class".into(),
            feature_ref: FEATURE.into(),
            scalars: crate::records::relation_scalars::RelationScalars::from_refs(
                vec!["scalar".into()],
                Some("scalar".into()),
                None,
            )
            .unwrap(),
            operands: [0_u16, 1]
                .into_iter()
                .enumerate()
                .map(|(index, entity_index)| FeatureInputOperand {
                    offset: 40 + cadmpeg_core::decode::u64_from_index(index),
                    reference_ref: format!("reference-{index}"),
                    kind: FeatureInputOperandKind::Native(
                        NativeOperandTag::try_from(0x812a).unwrap(),
                    ),
                    entity_index,
                    entity_ref: None,
                })
                .collect(),
        };
        let lane = FeatureInputLane {
            id: LANE.into(),
            configuration: None,
            native_payload: Vec::new().into(),
            classes: Vec::new(),
            names: Vec::new(),
            scalars: vec![FeatureInputScalar {
                id: "scalar".into(),
                parent: LANE.into(),
                feature_ref: Some(FEATURE.into()),
                ordinal: 0,
                offset: 30,
                object_id: 0,
                name: "distance".into(),
                value: cadmpeg_ir::scalar::FiniteReal::new(0.005).expect("finite test scalar"),
                role: FeatureInputScalarRole::Driving,
                operands: relation.operands.clone(),
                archive_class: None,
                archive_object_id: None,
            }],
            relation_bindings: Vec::new(),
            relation_instances: vec![relation],
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: vec![
                point("distractor-start", 0, 0, 0.0, 50.0),
                point("distractor-end", 1, 1, 10.0, 50.0),
                first_start,
                first_end,
                second_start,
                second_end,
                first_line,
                second_line,
            ],
        };
        let parameter = cadmpeg_ir::features::parameters::DesignParameter {
            product_definition: None,
            id: ParameterId::mint("synthetic:test:id#distance").expect("identity grammar"),
            owner: Some(feature.id.clone()),
            ordinal: 0,
            name: "distance".into(),
            expression: "5mm".into(),
            display: None,
            value: Some(ParameterValue::Length(Length::new(5.0).unwrap())),
            dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
            properties: BTreeMap::new(),
            pmi: None,
            native_ref: Some("scalar".into()),
        };
        let mut fallback_lane = lane.clone();
        let fallback_relation = fallback_lane
            .relation_instances
            .first_mut()
            .expect("synthetic relation");
        fallback_relation.id = "fallback-relation".into();
        fallback_relation.offset = 31;
        fallback_relation.scalars = crate::records::relation_scalars::RelationScalars::from_refs(
            vec!["fallback-scalar".into()],
            Some("fallback-scalar".into()),
            None,
        )
        .unwrap();
        for (operand, entity_index) in fallback_relation.operands.iter_mut().zip([1_u16, 2]) {
            operand.entity_index = entity_index;
        }
        let fallback_operands = fallback_relation.operands.clone();
        let fallback_scalar = fallback_lane.scalars.first_mut().expect("synthetic scalar");
        fallback_scalar.id = "fallback-scalar".into();
        fallback_scalar.offset = 31;

        fallback_scalar.operands = fallback_operands;
        for marker in &mut fallback_lane.sketch_entities {
            match marker.id() {
                "first-line" => {
                    *marker = marker.with_test_identity(Some(1), marker.local_id());
                    marker.links = crate::records::SketchInputLinks::new(
                        0,
                        vec![
                            crate::records::SketchInputLink {
                                local_id: 4,
                                entity_ref: "distractor-start".into(),
                            },
                            crate::records::SketchInputLink {
                                local_id: 5,
                                entity_ref: "distractor-end".into(),
                            },
                        ],
                    );
                }
                "second-line" => {
                    *marker = marker.with_test_identity(Some(2), marker.local_id());
                    marker.links = crate::records::SketchInputLinks::new(
                        0,
                        vec![
                            crate::records::SketchInputLink {
                                local_id: 6,
                                entity_ref: "distractor-start".into(),
                            },
                            crate::records::SketchInputLink {
                                local_id: 7,
                                entity_ref: "distractor-end".into(),
                            },
                        ],
                    );
                }
                _ => {}
            }
        }
        let fallback_parameter = cadmpeg_ir::features::parameters::DesignParameter {
            id: ParameterId::mint("synthetic:test:id#fallback-distance").expect("identity grammar"),
            native_ref: Some("fallback-scalar".into()),
            ..parameter.clone()
        };
        let sketches = vec![Sketch {
            id: sketch_id,
            name: None,
            configuration: None,
            visible: None,
            placement: SketchPlacement::try_resolved(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
            profiles: cadmpeg_ir::sketches::SketchProfiles::default(),
            native_ref: Some(LANE.into()),
        }];
        let mut entities = Vec::new();

        project_relation_solved_line_geometry(
            &mut entities,
            &sketches,
            std::slice::from_ref(&feature),
            std::slice::from_ref(&parameter),
            std::slice::from_ref(&lane),
        )
        .unwrap();

        let solver_lines = entities
            .iter()
            .filter(|entity| entity.geometry_ref.is_some())
            .filter_map(|entity| match *entity.geometry.definition() {
                SketchGeometryDefinition::Line { start, end } => Some((start, end)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(solver_lines.len(), 2);
        assert!(solver_lines.iter().any(|(start, end)| {
            *start == Point2::new(0.0, 0.0) && *end == Point2::new(10.0, 0.0)
        }));
        assert!(solver_lines.iter().any(|(start, end)| {
            *start == Point2::new(0.0, 5.0) && *end == Point2::new(10.0, 5.0)
        }));

        let mut fallback_entities = Vec::new();
        project_relation_solved_line_geometry(
            &mut fallback_entities,
            &sketches,
            std::slice::from_ref(&feature),
            std::slice::from_ref(&fallback_parameter),
            std::slice::from_ref(&fallback_lane),
        )
        .unwrap();
        let fallback_lines = fallback_entities
            .iter()
            .filter(|entity| entity.geometry_ref.is_some())
            .filter_map(|entity| match *entity.geometry.definition() {
                SketchGeometryDefinition::Line { start, end } => Some((start, end)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(fallback_lines.len(), 2);
        assert!(fallback_lines.iter().any(|(start, end)| {
            *start == Point2::new(0.0, 0.0) && *end == Point2::new(10.0, 0.0)
        }));
        assert!(fallback_lines.iter().any(|(start, end)| {
            *start == Point2::new(0.0, 5.0) && *end == Point2::new(10.0, 5.0)
        }));
    }

    #[test]
    fn dynamic_line_pair_fallback_preserves_the_existing_solver_slot() {
        let sketch = cadmpeg_ir::sketches::SketchId::mint("synthetic:test:id#sketch").unwrap();
        let line = |id: &str, start: Point2, end: Point2| {
            SketchEntity::new(
                SketchEntityId::mint(id).unwrap(),
                sketch.clone(),
                SketchGeometry::try_from(SketchGeometryDefinition::Line { start, end }).unwrap(),
            )
            .with_construction(true)
        };
        let generated = [
            line(
                "synthetic:test:id#roster-4",
                Point2::new(-13.0, 3.0),
                Point2::new(0.0, 3.0),
            ),
            line(
                "synthetic:test:id#roster-0",
                Point2::new(0.0, 0.0),
                Point2::new(0.0, 13.0),
            ),
        ];
        let existing = vec![line(
            "synthetic:test:id#profile-line",
            Point2::new(-16.0, 3.0),
            Point2::new(-16.0, 7.0),
        )];

        let generated_refs = [&generated[0], &generated[1]];
        let [first, second] = unique_dynamic_line_pair(
            16.0,
            &sketch,
            &existing,
            &generated_refs,
            TEST_LINE_GEOMETRY_QUANTUM,
        )
        .expect("one existing line pairs with the roster solver line");
        assert!(matches!(*first.geometry.definition(),
            SketchGeometryDefinition::Line { start, end }
                if start == Point2::new(-16.0, 3.0) && end == Point2::new(-16.0, 7.0)
        ));
        assert!(matches!(*second.geometry.definition(),
            SketchGeometryDefinition::Line { start, end }
                if start == Point2::new(0.0, 0.0) && end == Point2::new(0.0, 13.0)
        ));
    }

    #[test]
    fn spatial_point_line_relation_uses_unique_tagged_marker_roster() {
        use cadmpeg_ir::features::parameters::ParameterValue;
        use cadmpeg_ir::features::{
            Feature, FeatureDefinition, FeatureId, FeatureOperation, ParameterId,
        };
        use cadmpeg_ir::scalar::Length;
        use cadmpeg_ir::sketches::{
            SpatialSketch, SpatialSketchConstraintDefinitionInput, SpatialSketchGeometryDefinition,
            SpatialSketchId,
        };
        use std::collections::BTreeMap;
        fn marker(
            payload: &mut [u8],
            offset: usize,
            code: u32,
            object_index: u32,
            locus: [u8; 4],
            position: Point3,
        ) -> SketchInputEntity {
            payload[offset - 4..offset].copy_from_slice(&object_index.to_le_bytes());
            payload[offset..offset + 5].copy_from_slice(&[0xff, 0xff, 0x1f, 0x00, 0x01]);
            payload[offset + 5..offset + 13].fill(0xff);
            payload[offset + 13..offset + 17].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
            payload[offset + 17..offset + 21].copy_from_slice(&code.to_le_bytes());
            payload[offset + 21..offset + 23].fill(0);
            payload[offset + 23..offset + 27].copy_from_slice(&locus);
            payload[offset + 27..offset + 29].copy_from_slice(&1u16.to_le_bytes());
            payload[offset + 29..offset + 31].fill(0);
            payload[offset + 56..offset + 58].copy_from_slice(&[0x0e, 0x00]);
            for (index, value) in [position.x, position.y, position.z].into_iter().enumerate() {
                payload[offset + 58 + index * 8..offset + 66 + index * 8]
                    .copy_from_slice(&(value / 1000.0).to_le_bytes());
            }
            let mut marker = SketchInputEntity::new(
                format!("marker-{offset}"),
                LANE,
                u32::try_from(offset).unwrap(),
                cadmpeg_core::decode::u64_from_index(offset),
                SketchInputKind::Point,
            );
            marker.feature_ref = Some(FEATURE.into());
            marker = marker.with_test_identity(Some(object_index), marker.local_id());
            marker
        }
        const FEATURE: &str = "synthetic:test:id#feature";
        const LANE: &str = "lane";

        let source_position = Point3::new(0.0, 16.0, 12.0);

        let mut payload = vec![0u8; 800];
        let source = marker(
            &mut payload,
            4,
            2,
            1,
            [0x05, 0x00, 0x01, 0x00],
            source_position,
        );
        let first = marker(
            &mut payload,
            200,
            0,
            4,
            [0x04, 0x00, 0x02, 0x00],
            Point3::new(22.5, 22.5, 12.0),
        );
        let second = marker(
            &mut payload,
            400,
            0,
            5,
            [0x04, 0x00, 0x02, 0x00],
            Point3::new(-22.5, 22.5, 12.0),
        );
        let scalar = FeatureInputScalar {
            id: "scalar".into(),
            parent: LANE.into(),
            feature_ref: Some(FEATURE.into()),
            ordinal: 0,
            offset: 600,
            object_id: 0,
            name: "distance".into(),
            value: cadmpeg_ir::scalar::FiniteReal::new(0.0065).expect("finite test scalar"),
            role: FeatureInputScalarRole::Driving,
            operands: Vec::new(),
            archive_class: None,
            archive_object_id: None,
        };
        let operand = |entity_index| FeatureInputOperand {
            offset: 700 + u64::from(entity_index),
            reference_ref: format!("reference-{entity_index}"),
            kind: FeatureInputOperandKind::Native(NativeOperandTag::TAG_8100),
            entity_index,
            entity_ref: None,
        };
        let relation = FeatureInputRelationInstance {
            id: "synthetic:test:relation#point-line".into(),
            parent: LANE.into(),
            ordinal: 0,
            offset: 650,
            family: FeatureInputRelationFamily::PointLineDistance,
            class_ref: "class".into(),
            feature_ref: FEATURE.into(),
            scalars: crate::records::relation_scalars::RelationScalars::from_refs(
                vec!["scalar".into()],
                Some("scalar".into()),
                None,
            )
            .unwrap(),
            operands: vec![operand(0), operand(1)],
        };
        let lane = FeatureInputLane {
            id: LANE.into(),
            configuration: None,
            native_payload: payload.into(),
            classes: Vec::new(),
            names: Vec::new(),
            scalars: vec![scalar],
            relation_bindings: Vec::new(),
            relation_instances: vec![relation.clone()],
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: vec![source, first, second],
        };
        let sketch = SpatialSketch {
            id: SpatialSketchId::mint("synthetic:test:id#spatial-sketch").unwrap(),
            name: None,
            configuration: None,
            visible: None,
            profiles: Vec::new(),
            native_ref: Some(LANE.into()),
        };
        let feature = Feature {
            product_definition: None,
            id: FeatureId::mint(FEATURE).expect("identity grammar"),
            ordinal: 0,
            name: None,
            suppressed: Some(false),
            dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
            source_properties: BTreeMap::new(),
            source_tag: None,
            source_text: None,
            source_content: cadmpeg_ir::features::FeatureContent::default(),
            evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::from_definition(
                FeatureDefinition::Operation(FeatureOperation::SpatialSketch {
                    sketch: Some(sketch.id.clone()),
                }),
            ),
            native_ref: Some(FEATURE.into()),
        };
        let parameter = cadmpeg_ir::features::parameters::DesignParameter {
            product_definition: None,
            id: ParameterId::mint("synthetic:test:id#parameter").expect("identity grammar"),
            owner: Some(feature.id.clone()),
            ordinal: 0,
            name: "distance".into(),
            expression: "6.5mm".into(),
            display: None,
            value: Some(ParameterValue::Length(Length::new(6.5).unwrap())),
            dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
            properties: BTreeMap::new(),
            pmi: None,
            native_ref: Some("scalar".into()),
        };

        let mut entities = Vec::new();
        let mut constraints = Vec::new();
        project_spatial_relation_bindings(
            &mut constraints,
            &mut entities,
            std::slice::from_ref(&sketch),
            std::slice::from_ref(&feature),
            std::slice::from_ref(&parameter),
            std::slice::from_ref(&lane),
        );

        let [constraint] = constraints.as_slice() else {
            panic!("one spatial relation constraint");
        };
        let SpatialSketchConstraintDefinitionInput::PointLineDistance {
            point,
            line,
            parameter,
        } = constraint.definition.kind()
        else {
            panic!("tagged marker roster has a unique point-line witness");
        };
        assert_eq!(
            parameter,
            &ParameterId::mint("synthetic:test:id#parameter").expect("identity grammar")
        );
        let point_entity = entities
            .iter()
            .find(|entity| entity.id().clone() == *point)
            .unwrap();
        assert!(matches!(*point_entity.geometry.definition(),
            SpatialSketchGeometryDefinition::Point { position } if position.get() == source_position
        ));
        let line_entity = entities
            .iter()
            .find(|entity| entity.id().clone() == *line)
            .unwrap();
        let SpatialSketchGeometryDefinition::Line { start, end } =
            *line_entity.geometry.definition()
        else {
            panic!("point-line witness is a line");
        };
        assert_eq!(line_entity.endpoint_refs.len(), 2);
        assert!(same_dimension_length(
            spatial_point_line_distance(source_position, start.get(), end.get()).unwrap(),
            6.5
        ));
    }
}

#[cfg(test)]
mod constraint_ownership_tests {
    use std::collections::HashMap;

    use cadmpeg_ir::features::ParameterId;
    use cadmpeg_ir::sketches::{SketchConstraintDefinitionInput, SketchEntityId, SketchId};

    use super::names_only_own_entities;

    /// A typed distance whose entities are those of an unbound marker sketch
    /// does not project onto the stream sketch its feature binds.
    #[test]
    fn a_typed_constraint_naming_another_sketch_s_entities_is_not_its_sketch_s() {
        let stream = SketchId::mint("synthetic:test:id#stream").unwrap();
        let marker = SketchId::mint("synthetic:test:id#marker").unwrap();
        let [own, other] = ["own", "other"]
            .map(|name| SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap());
        let owners = HashMap::from([(own.as_str(), &stream), (other.as_str(), &marker)]);
        let distance = |entities: Vec<SketchEntityId>| SketchConstraintDefinitionInput::Distance {
            entities,
            parameter: ParameterId::mint("synthetic:test:id#length").unwrap(),
        };
        assert!(names_only_own_entities(
            &distance(vec![own.clone()]),
            &stream,
            &owners
        ));
        assert!(!names_only_own_entities(
            &distance(vec![own.clone(), other.clone()]),
            &stream,
            &owners
        ));
        assert!(names_only_own_entities(
            &distance(vec![own, other]),
            &stream,
            &HashMap::new()
        ));
    }
}

#[cfg(test)]
mod point_point_distance_family_tests {
    use super::{FeatureInputRelationFamily, PointPointDistanceFamily};

    #[test]
    fn only_the_three_point_point_distance_families_are_admitted() {
        assert!(matches!(
            PointPointDistanceFamily::of(FeatureInputRelationFamily::PointPointDistance),
            Some(PointPointDistanceFamily::Direct)
        ));
        assert!(matches!(
            PointPointDistanceFamily::of(FeatureInputRelationFamily::PointPointHorizontalDistance),
            Some(PointPointDistanceFamily::AxisAligned)
        ));
        assert!(matches!(
            PointPointDistanceFamily::of(FeatureInputRelationFamily::PointPointVerticalDistance),
            Some(PointPointDistanceFamily::AxisAligned)
        ));
        for family in [
            FeatureInputRelationFamily::CircleDiameter,
            FeatureInputRelationFamily::LineLineDistance,
            FeatureInputRelationFamily::PointLineDistance,
            FeatureInputRelationFamily::Angle,
        ] {
            assert!(PointPointDistanceFamily::of(family).is_none());
        }
    }
}

#[cfg(test)]
mod ownership_tests;

#[cfg(test)]
mod planar_projection_tests;

#[cfg(test)]
mod point_coordinate_tests;

#[cfg(test)]
mod spatial_projection_tests;
