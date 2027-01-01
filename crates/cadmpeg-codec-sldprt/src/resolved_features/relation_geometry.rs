//! Relation point and solved geometry projection.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::curve_cells::{marker_locus, Locus};
use super::curves::slot_curve_and_center_indices;
use super::endpoints::{
    feature_roster, inferred_point_coordinates_by_index, legacy_undetailed_profile_line,
    sorted_markers,
};
use super::grid::{located, native_cell, quantize, GridPoint, QUANTUM};
use super::markers::{marker_native_code, spatial_relation_marker_coordinates};
use super::measure;
use super::names::operand_kind_name;
use super::operands::{
    coordinate_line_endpoints_with_linked_point, linked_coordinate_line_endpoints,
};
use super::relation_loci::{
    at_angle, marker_transform_candidates_by_feature, profile_axis_for_relation,
    profile_loci_by_marker, profile_locus_point, relation_contradicts_geometry,
    relation_operand_marker, same_dimension_angle, same_dimension_length,
    same_relation_dimension_length, typed_relation_definition_with_profile_axis,
};
use super::relation_records::{
    relation_uses_dynamic_operands, relation_uses_solver_points, CircleHandleDrivers,
};
use super::roster::SketchRelationEntities;
use super::sketch_lists::record_markers;
use super::transforms::{
    is_compact_sketch, marker_entities, sketch_entity_locus_points, sketch_frame_transforms,
    MarkerEntityFilter, MarkerTransform, SketchFrameTransform,
};
use super::typed_relations::{
    current_undetailed_bounded_curve_is_line, marker_curve_endpoint_markers,
    marker_relation_contradicts_geometry, native_marker_relation_definition,
    sketch_entity_contains_point, typed_marker_relation_definition_in_sketch,
};
use crate::classification::FeatureInputRelationFamily;
use crate::design_read::nodes::Node;
use crate::design_read::parameters::{Parameter, ParameterValue};
use crate::design_read::relations::{
    RowRelations, SketchConstraint, SketchConstraintDefinitionInput, SketchNativeOperand,
};
use crate::design_read::sketches::{
    Sketch, SketchEntity, SketchGeometry, SketchGeometryDefinition,
};
use crate::design_read::spatial_sketches::{
    SpatialSketch, SpatialSketchConstraint, SpatialSketchConstraintDefinitionInput,
    SpatialSketchEntity, SpatialSketchGeometry, SpatialSketchGeometryDefinition,
};
use crate::records::operand_tag::NativeOperandTag;
use crate::records::{
    FeatureInputLane, FeatureInputOperand, FeatureInputOperandKind, FeatureInputRelationInstance,
    FeatureInputScalar, FeatureInputScalarRole, SketchInputEntity, SketchInputKind,
    SketchRelationKind,
};
use crate::sole::{only_pair, same_ends, sole, unanimous, unanimous_by};
use crate::stored::NATIVE_TO_IR;
use cadmpeg_core::decode::{index_from_u64, u64_from_index, DecodeContext, View};
use cadmpeg_ir::design::ids::SpatialSketchConstraintId;
use cadmpeg_ir::design::ids::{
    ParameterId, SketchConstraintId, SketchEntityId, SketchId, SpatialSketchEntityId,
};
use cadmpeg_ir::design::sketch_measure::Straight;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};

pub(super) const RELATION_PARAMETER_ID_PROPERTY: &str = "sldprt_relation_id";
pub(super) const RELATION_PARAMETER_ROLE_PROPERTY: &str = "sldprt_relation_parameter_role";
pub(super) const RELATION_PARAMETER_ROLE_REFERENCE: &str = "reference";
pub(super) const RELATION_PARAMETER_ROLE_DRIVING: &str = "driving";
pub(super) const RELATION_DISPLAY_SCALAR_ID_PROPERTY: &str = "sldprt_display_scalar_id";

fn fitted_place(fit: &[MarkerTransform], native: GridPoint) -> Option<Point2> {
    unanimous(fit.iter().filter_map(|transform| transform.apply(native))).and_then(located)
}

/// The place of a marker in its sketch: where the fitted transforms agree on
/// it, and otherwise where the frame of the sketch puts it.
pub(super) fn marker_place(
    fit: &[MarkerTransform],
    frame: Option<MarkerTransform>,
    native: GridPoint,
) -> Option<Point2> {
    fitted_place(fit, native).or_else(|| frame?.place(native))
}

/// Charge the places `drawn` for the markers at `native` where the frame of
/// the sketch puts none of those markers there.
pub(super) fn charge_contradiction(
    notes: &mut RelationPointNotes,
    frame: Option<MarkerTransform>,
    sketch: &SketchId,
    marker: &str,
    drawn: &[Point2],
    native: &[GridPoint],
) {
    let Some(framed) = native
        .iter()
        .map(|native| frame?.place(*native))
        .collect::<Option<Vec<_>>>()
    else {
        return;
    };
    let apart = |drawn: &&Point2| {
        framed
            .iter()
            .all(|framed| (drawn.u - framed.u).hypot(drawn.v - framed.v) > LINEAR_RESOLUTION_MM)
    };
    let Some(drawn) = drawn.iter().find(apart) else {
        return;
    };
    notes.charge(
        MarkerPart::Contradicted,
        marker,
        crate::loss::SldprtLossCode::SketchRelationPointPlaceUnsettled
            .note(format!(
                "sketch {} marker {marker}: the sketch's fitted marker transform places it at ({}, {}) mm and the sketch frame does not, so the fitted place is assumed",
                sketch.as_str(),
                drawn.u,
                drawn.v,
            ))
            .about(sketch),
    );
}

/// Charge the place `center` of the circle centre at `native`: a `fitted`
/// place that the frame of the sketch contradicts, or a place that neither a
/// fit nor a frame gives.
pub(super) fn charge_circle_place(
    notes: &mut RelationPointNotes,
    frame: Option<SketchFrameTransform>,
    sketch: &SketchId,
    marker: &str,
    fitted: bool,
    center: Point2,
    native: GridPoint,
) {
    if fitted || !matches!(frame, Some(SketchFrameTransform::Assumed)) {
        let read = frame.and_then(SketchFrameTransform::read);
        charge_contradiction(notes, read, sketch, marker, &[center], &[native]);
        return;
    }
    notes.charge(
        MarkerPart::AssumedPoint,
        marker,
        crate::loss::SldprtLossCode::SketchRelationPointPlaceUnsettled
            .note(format!(
                "sketch {} marker {marker}: no unique fitted marker transform places the circle and the sketch has no resolved frame, so its place ({}, {}) mm is assumed from the stored marker coordinates",
                sketch.as_str(),
                center.u,
                center.v,
            ))
            .about(sketch),
    );
}

/// Where the markers of the sketch features stand in their sketches. The
/// fitted transforms of a feature place a marker where they agree, and the
/// frame of the sketch places it otherwise.
struct MarkerPlacement<'a> {
    sketches_by_feature: HashMap<&'a str, &'a SketchId>,
    markers_by_id: HashMap<&'a str, &'a SketchInputEntity>,
    fits: HashMap<&'a str, Vec<MarkerTransform>>,
    frames: HashMap<SketchId, Option<SketchFrameTransform>>,
    /// The configuration of the stream that each sketch is drawn from.
    configurations: HashMap<&'a SketchId, &'a str>,
}

impl<'a> MarkerPlacement<'a> {
    fn new(
        nodes: &'a [Node],
        sketches: &'a [Sketch],
        entities: &[SketchEntity],
        lanes: &'a [FeatureInputLane],
    ) -> Self {
        let bound = nodes
            .iter()
            .filter_map(|node| Some((node.native_ref.as_str(), node.sketch()?)));
        let markers = lanes.iter().flat_map(|lane| &lane.sketch_entities);
        let of_lane = lanes.iter();
        let of_lane = of_lane.filter_map(|lane| Some((&*lane.id, lane.configuration.as_deref()?)));
        let of_lane = of_lane.collect::<HashMap<_, _>>();
        let configurations = sketches.iter().filter_map(|sketch| {
            // `lanes` need not hold the stream that the sketch is drawn from.
            let native = sketch.native_ref.as_deref();
            let drawn = native.and_then(|native| of_lane.get(native).copied());
            Some((&sketch.id, drawn.or(sketch.configuration.as_deref())?))
        });
        Self {
            configurations: configurations.collect(),
            sketches_by_feature: bound.collect(),
            markers_by_id: markers.map(|marker| (marker.id(), marker)).collect(),
            fits: marker_transform_candidates_by_feature(nodes, sketches, entities, lanes),
            frames: sketch_frame_transforms(sketches, QUANTUM),
        }
    }

    /// Whether `lane` is the stream of another configuration than the one that `sketch` is drawn
    /// from. The solved places of its records are not those of the sketch.
    fn elsewhere(&self, lane: &FeatureInputLane, sketch: &SketchId) -> bool {
        let drawn = self.configurations.get(sketch);
        let own = lane.configuration.as_deref();
        drawn.zip(own).is_some_and(|(drawn, own)| *drawn != own)
    }

    fn fit(&self, feature: &str) -> &[MarkerTransform] {
        self.fits.get(feature).map_or(&[], Vec::as_slice)
    }

    /// The transform that places a pair of `sketch` without a fit.
    fn frame(&self, sketch: &SketchId) -> Option<MarkerTransform> {
        let frame = self.frames.get(sketch).copied().flatten();
        frame.map(SketchFrameTransform::transform)
    }

    /// The transform that the resolved frame of `sketch` gives.
    fn read_frame(&self, sketch: &SketchId) -> Option<MarkerTransform> {
        let frame = self.frames.get(sketch).copied().flatten();
        frame.and_then(SketchFrameTransform::read)
    }

    fn framed(&self, sketch: &SketchId, native: GridPoint) -> Option<Point2> {
        self.frame(sketch)?.place(native)
    }

    fn point(&self, feature: &str, sketch: &SketchId, coordinates_m: [f64; 2]) -> Option<Point2> {
        marker_place(
            self.fit(feature),
            self.frame(sketch),
            native_cell(coordinates_m),
        )
    }

    fn line(
        &self,
        feature: &str,
        sketch: &SketchId,
        ends_m: [[f64; 2]; 2],
        admits: impl Fn([Point2; 2]) -> bool,
    ) -> Option<[Point2; 2]> {
        let native = ends_m.map(native_cell);
        let along = |transform: &MarkerTransform| {
            let ends = [transform.apply(native[0])?, transform.apply(native[1])?];
            (ends[0] != ends[1]).then_some(ends)
        };
        let points = |ends: [(i64, i64); 2]| Some([located(ends[0])?, located(ends[1])?]);
        let fitted = self.fit(feature).iter().filter_map(along);
        let fitted = fitted
            .filter(|ends| points(*ends).is_some_and(&admits))
            .collect::<Vec<_>>();
        let same = |line: &[(i64, i64); 2], first: &[(i64, i64); 2]| {
            line == first || *line == [first[1], first[0]]
        };
        let ends = unanimous_by(fitted.iter().copied(), same).map(|[start, end]| {
            if end < start && fitted.contains(&[end, start]) {
                [end, start]
            } else {
                [start, end]
            }
        });
        points(ends.or_else(|| along(&self.frame(sketch)?))?)
    }
}

/// The parameter that each dimensional relation owns.
struct RelationValues<'a> {
    owned: HashMap<String, Option<ParameterId>>,
    parameters_by_id: HashMap<&'a ParameterId, &'a Parameter>,
}

impl<'a> RelationValues<'a> {
    fn new(
        cache: Option<&super::lane_cache::LaneScanCache<'_>>,
        nodes: &[Node],
        parameters: &'a [Parameter],
        lanes: &[FeatureInputLane],
    ) -> Self {
        let by_id = parameters
            .iter()
            .map(|parameter| (&parameter.id, parameter));
        Self {
            owned: owned_relation_parameters_with_cache(cache, nodes, parameters, lanes),
            parameters_by_id: by_id.collect(),
        }
    }

    fn parameter(&self, relation: &FeatureInputRelationInstance) -> Option<&'a Parameter> {
        let id = self.owned.get(&relation.id)?.as_ref()?;
        self.parameters_by_id.get(id).copied()
    }
}

fn first_by_native_ref<'a>(
    native_refs: impl Iterator<Item = Option<&'a str>>,
) -> HashMap<String, usize> {
    let mut first = HashMap::new();
    for (index, native_ref) in native_refs.enumerate() {
        if let Some(native_ref) = native_ref {
            first.entry(native_ref.to_owned()).or_insert(index);
        }
    }
    first
}

pub(crate) fn is_reference_relation_parameter(
    properties: &BTreeMap<cadmpeg_core::text::NonBlankString, String>,
) -> bool {
    properties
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

/// The construction point of a marker, with the entity where the sketch has
/// none yet.
fn spatial_relation_point(
    entities: &[SpatialSketchEntity],
    sketch: &cadmpeg_ir::design::ids::SpatialSketchId,
    marker: &SketchInputEntity,
    position: Point3,
) -> Option<(SpatialSketchEntityId, Option<SpatialSketchEntity>)> {
    let mut matches = entities.iter().filter(|entity| {
        entity.sketch == *sketch && entity.native_ref.as_deref() == Some(marker.id())
    });
    if let Some(entity) = matches.next() {
        let entity = sole(std::iter::once(entity).chain(matches))?;
        let drawn = matches!(
            *entity.geometry.definition(),
            SpatialSketchGeometryDefinition::Point { position: candidate } if candidate == position
        );
        return drawn.then(|| (entity.id().clone(), None));
    }
    let id_text = format!("{}:relation-point:{}", sketch.as_str(), marker.offset());
    let id = SpatialSketchEntityId::mint(id_text).ok()?;
    let geometry =
        SpatialSketchGeometry::try_from(SpatialSketchGeometryDefinition::Point { position })
            .ok()?;
    let entity = SpatialSketchEntity::new(id.clone(), sketch.clone(), geometry)
        .with_construction(true)
        .with_native_ref(Some(marker.id().to_owned()));
    Some((id, Some(entity)))
}

fn spatial_relation_point_line_entities(
    relation: &FeatureInputRelationInstance,
    sketch: &cadmpeg_ir::design::ids::SpatialSketchId,
    parameter: &Parameter,
    lane: &FeatureInputLane,
    entities: &mut Vec<SpatialSketchEntity>,
) -> Option<(SpatialSketchEntityId, SpatialSketchEntityId)> {
    let value = parameter.value.as_ref()?;
    let expected = match value {
        ParameterValue::Length(length) => length.get().abs(),
        _ => return None,
    };
    let feature_markers = feature_roster(&lane.sketch_entities, Some(&relation.feature_ref));
    let point_markers = feature_markers
        .iter()
        .filter_map(|marker| {
            let offset = usize::try_from(marker.offset()).ok()?;
            let code = marker_native_code(&lane.native_payload, offset)?;
            matches!(code, 2..=5).then_some(())?;
            Some((
                *marker,
                spatial_relation_marker_coordinates(&lane.native_payload, offset)?,
            ))
        })
        .collect::<Vec<_>>();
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

    let line_markers = feature_markers
        .iter()
        .filter(|marker| marker.object_index().is_some())
        .filter_map(|marker| {
            let offset = usize::try_from(marker.offset()).ok()?;
            (marker_native_code(&lane.native_payload, offset) == Some(0)).then_some(())?;
            Some((
                *marker,
                spatial_relation_marker_coordinates(&lane.native_payload, offset)?,
            ))
        })
        .collect::<Vec<_>>();
    let place = |at: Point3| Vector3::new(at.x, at.y, at.z);
    let line_matches = line_markers.chunks_exact(2).filter_map(|pair| {
        let ((first_marker, first), (second_marker, second)) = (pair[0], pair[1]);
        (first != second
            && Straight::segment(place(first), place(second))
                .is_some_and(|line| same_dimension_length(line.distance(place(point)), expected)))
        .then_some((first_marker, first, second_marker, second))
    });
    let (start_marker, start, end_marker, end) = sole(line_matches)?;

    let (start_id, start_point) = spatial_relation_point(entities, sketch, start_marker, start)?;
    let (end_id, end_point) = spatial_relation_point(entities, sketch, end_marker, end)?;
    let (point_id, point_entity) = spatial_relation_point(entities, sketch, point_marker, point)?;
    let existing_line_id = entities
        .iter()
        .find(|entity| {
            entity.sketch == *sketch
                && matches!(
                    *entity.geometry.definition(),
                    SpatialSketchGeometryDefinition::Line { .. }
                )
                && matches!(entity.endpoint_refs.as_slice(), [first, second]
                    if same_ends([first, second], [&start_id, &end_id], |held, id| held == id.as_str()))
        })
        .map(SpatialSketchEntity::id);
    let (line_id, line) = if let Some(line_id) = existing_line_id {
        (line_id.clone(), None)
    } else {
        let line_ref = format!("{}:relation-line", relation.id);
        let id = SpatialSketchEntityId::mint(line_ref.clone()).ok()?;
        let geometry =
            SpatialSketchGeometry::try_from(SpatialSketchGeometryDefinition::Line { start, end })
                .ok()?;
        let ends = [&start_id, &end_id].map(|id| id.as_str().to_owned());
        let line = SpatialSketchEntity::new(id.clone(), sketch.clone(), geometry)
            .with_construction(true)
            .with_geometry_ref(Some(line_ref))
            .with_endpoint_refs(ends.to_vec());
        (id, Some(line))
    };
    entities.extend(
        [start_point, end_point, point_entity, line]
            .into_iter()
            .flatten(),
    );
    Some((point_id, line_id))
}

pub(crate) fn project_spatial_relation_bindings(
    constraints: &mut Vec<SpatialSketchConstraint>,
    entities: &mut Vec<SpatialSketchEntity>,
    sketches: &[SpatialSketch],
    nodes: &[Node],
    parameters: &[Parameter],
    lanes: &[FeatureInputLane],
) {
    let mut spatial_sketch_ids = HashSet::new();
    for sketch in sketches {
        spatial_sketch_ids.insert(&sketch.id);
    }
    let mut sketches_by_feature = HashMap::new();
    for node in nodes {
        let Some(sketch) = node.spatial_sketch() else {
            continue;
        };
        if !spatial_sketch_ids.contains(sketch) {
            continue;
        }
        sketches_by_feature.insert(node.native_ref.as_str(), sketch);
    }
    let values = RelationValues::new(None, nodes, parameters, lanes);
    let mut constraints_by_native_ref = first_by_native_ref(
        constraints
            .iter()
            .map(|constraint| constraint.native_ref.as_deref()),
    );
    for lane in lanes {
        let lane_key = lane.key();
        let ids = LaneIds::new(lane);
        for relation in &lane.relation_instances {
            let Some(sketch) = sketches_by_feature.get(relation.feature_ref.as_str()) else {
                continue;
            };
            let parameter = values.parameter(relation);
            let typed_definition = parameter
                .filter(|_| relation.family == FeatureInputRelationFamily::PointLineDistance)
                .and_then(|parameter| {
                    let (point, line) = spatial_relation_point_line_entities(
                        relation, sketch, parameter, lane, entities,
                    )?;
                    Some((point, line, &parameter.id))
                });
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
                        object_index: Some(u32::from(operand.entity_index)),
                        native_ref,
                    });
                }
                SpatialSketchConstraintDefinitionInput::Native {
                    native_kind,
                    parameter: parameter.map(|parameter| parameter.id.clone()),
                    operands,
                }
            };
            let Ok(definition) =
                crate::design_read::spatial_sketches::SpatialSketchConstraintDefinition::try_from(
                    definition,
                )
            else {
                continue;
            };
            let id_text = format!(
                "sldprt:model:spatial-sketch-constraint#relation:{lane_key}:{}",
                relation.offset
            );
            let projected = SpatialSketchConstraint {
                driving: relation_driving(relation, &ids),
                id: match SpatialSketchConstraintId::mint(id_text) {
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

fn close_over_links<'a>(
    markers_by_id: &HashMap<&'a str, &'a SketchInputEntity>,
    referenced: &mut HashSet<&'a str>,
) {
    let mut neighbors = HashMap::<&str, Vec<&str>>::new();
    for marker in markers_by_id.values() {
        for link in marker.links() {
            let target = link.entity_ref.as_str();
            neighbors.entry(marker.id()).or_default().push(target);
            neighbors.entry(target).or_default().push(marker.id());
        }
    }
    let mut pending = referenced.iter().copied().collect::<Vec<_>>();
    while let Some(id) = pending.pop() {
        for &other in neighbors.get(id).into_iter().flatten() {
            if referenced.insert(other) {
                pending.push(other);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum MarkerPart {
    Point,
    AssumedPoint,
    Line,
    Contradicted,
}

#[derive(Debug, Default)]
pub(crate) struct RelationPointNotes(BTreeMap<(MarkerPart, String), Option<LossNote>>);

impl RelationPointNotes {
    fn hold(&mut self, part: MarkerPart, marker: &str) {
        self.0.insert((part, marker.to_owned()), None);
    }

    fn charge(&mut self, part: MarkerPart, marker: &str, note: LossNote) {
        self.0.insert((part, marker.to_owned()), Some(note));
    }

    pub(crate) fn extend(&mut self, later: Self) {
        self.0.extend(later.0);
    }

    pub(crate) fn into_notes(self) -> impl Iterator<Item = LossNote> {
        self.0.into_values().flatten()
    }
}

pub(super) const RELATION_POINT_PREFIX: &str = "sldprt:model:sketch-entity#relation-point:";

const LISTED_RELATION_POINT_PREFIX: &str = "sldprt:model:sketch-entity#relation-point:listed:";

pub(super) fn is_listed_relation_point(entity: &SketchEntity) -> bool {
    entity
        .id()
        .as_str()
        .starts_with(LISTED_RELATION_POINT_PREFIX)
}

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

pub(crate) fn project_relation_point_geometry(
    entities: &mut Vec<SketchEntity>,
    sketches: &[Sketch],
    nodes: &[Node],
    lanes: &[FeatureInputLane],
    solid: &super::stream_readings::SolidEdges,
) -> RelationPointNotes {
    let mut decisions = RelationPointNotes::default();
    let placement = MarkerPlacement::new(nodes, sketches, entities, lanes);
    let added_transforms = entities
        .iter()
        .any(|entity| entity.id().as_str().starts_with(RELATION_POINT_PREFIX))
        .then(|| {
            let independent = entities
                .iter()
                .filter(|entity| !entity.id().as_str().starts_with(RELATION_POINT_PREFIX))
                .cloned()
                .collect::<Vec<_>>();
            marker_transform_candidates_by_feature(nodes, sketches, &independent, lanes)
        });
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
    close_over_links(&placement.markers_by_id, &mut point_reach);
    let mut records = HashMap::new();
    for sketch in sketches {
        records.entry(&sketch.id).or_insert(sketch);
    }
    let mut points = HashMap::<String, HashSet<_>>::new();
    let mut endpoints_seen = HashSet::new();
    let mut native_refs = HashSet::new();
    let mut by_sketch = HashMap::<_, Vec<usize>>::new();
    let mut indexed = 0;
    let mut native_indexed = 0;
    for lane in lanes {
        let lane_key = lane.key();
        for (index, entity) in entities.iter().enumerate().skip(indexed) {
            by_sketch
                .entry(entity.sketch.clone())
                .or_default()
                .push(index);
            endpoints_seen.extend(entity.endpoint_refs.iter().cloned());
            if matches!(
                *entity.geometry.definition(),
                SketchGeometryDefinition::Point { .. }
            ) {
                for key in entity.native_ref.iter().chain(&entity.geometry_ref) {
                    points
                        .entry(key.clone())
                        .or_default()
                        .insert(entity.sketch.clone());
                }
            }
        }
        for marker in &lane.sketch_entities {
            let qualified_point = point_operands.contains(marker.id());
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
            if points.contains_key(marker.id()) || endpoints_seen.contains(marker.id()) {
                decisions.hold(MarkerPart::Point, marker.id());
                continue;
            }
            let (Some(feature), Some([u, v])) = (
                marker.feature_ref.as_deref(),
                marker
                    .coordinates_m
                    .map(cadmpeg_ir::scalar::FiniteVector::get),
            ) else {
                continue;
            };
            let Some(&sketch) = placement.sketches_by_feature.get(feature) else {
                continue;
            };
            if placement.elsewhere(lane, sketch) {
                continue;
            }
            if is_compact_sketch(sketch)
                && index_from_u64(marker.offset()).is_none_or(|offset| {
                    marker_locus(&lane.native_payload, offset) != Some(Locus::Geometry)
                })
            {
                continue;
            }
            let main_reach = referenced.contains(marker.id());
            let record = records.get(sketch).copied();
            if let Some(owner) = record
                .and_then(|record| record.native_ref.as_deref())
                .filter(|owner| !main_reach && *owner != lane.id)
            {
                decisions.charge(
                    MarkerPart::Point,
                    marker.id(),
                    crate::loss::SldprtLossCode::SketchRelationPointPlaceUnsettled.note(format!(
                        "sketch {} marker {}: the sketch that the marker's feature binds is read from feature-input lane {owner}, and the marker belongs to lane {}, so its relation point is not drawn in it",
                        sketch.as_str(),
                        marker.id(),
                        lane.id,
                    )).about(sketch),
                );
                continue;
            }
            let native = native_cell([u, v]);
            let fit = match &added_transforms {
                Some(added) if !main_reach => added.get(feature).map_or(&[][..], Vec::as_slice),
                _ => placement.fit(feature),
            };
            let fitted = fitted_place(fit, native);
            let framed = placement.framed(sketch, native);
            if fitted.or(framed).is_none() {
                decisions.charge(
                    MarkerPart::Point,
                    marker.id(),
                    crate::loss::SldprtLossCode::SketchRelationPointPlaceUnsettled.note(format!(
                        "sketch {} marker {}: no unique fitted marker transform and no sketch frame places the relation point, so the point is not drawn",
                        sketch.as_str(),
                        marker.id(),
                    )).about(sketch),
                );
                continue;
            }
            if [u, v]
                .into_iter()
                .any(|value| value != 0.0 && !value.is_normal())
            {
                decisions.charge(
                    MarkerPart::Point,
                    marker.id(),
                    crate::loss::SldprtLossCode::SketchPointCoordinatesSubnormal.note(format!(
                        "sketch marker {}: the 16 bytes its record form reads as a coordinate pair hold a subnormal value ({u:e}, {v:e}), so its relation point is not drawn",
                        marker.id()
                    )),
                );
                continue;
            }
            let read = placement
                .read_frame(sketch)
                .and_then(|frame| frame.place(native));
            let position = match (fitted, read) {
                (Some(fitted), Some(framed))
                    if (fitted.u - framed.u).hypot(fitted.v - framed.v) > LINEAR_RESOLUTION_MM =>
                {
                    let witnessed = |position: Point2| {
                        by_sketch
                            .get(sketch)
                            .into_iter()
                            .flatten()
                            .filter_map(|&index| entities.get(index))
                            .flat_map(|entity| {
                                sketch_entity_locus_points(entity).into_iter().flatten()
                            })
                            .any(|(locus, role)| {
                                role.is_some()
                                    && (locus.u - position.u).hypot(locus.v - position.v)
                                        <= LINEAR_RESOLUTION_MM
                            })
                            || record
                                .and_then(Sketch::resolved_placement)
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
                                (true, false) => {
                                    "a curve end or centre of the sketch, or a vertex or circular-edge centre of the solid, lies on each of them"
                                }
                                (true, true) => {
                                    "a curve end or centre of the sketch lies on each of them"
                                }
                                (false, false) => {
                                    "when the decoder places the sketch's relation points, no curve end or centre of the sketch and no vertex or circular-edge centre of the solid lies on either of them"
                                }
                                (false, true) => {
                                    "when the decoder places the sketch's relation points, no curve end or centre of the sketch lies on either of them, and the decode holds no solid vertex or circular edge to compare"
                                }
                            };
                            let (part, outcome) = if main_reach {
                                let outcome = "the point is drawn at the fitted place";
                                (MarkerPart::AssumedPoint, outcome)
                            } else {
                                (MarkerPart::Point, "the point is not drawn")
                            };
                            decisions.charge(
                                part,
                                marker.id(),
                                crate::loss::SldprtLossCode::SketchRelationPointPlaceUnsettled
                                    .note(format!(
                                        "sketch {} marker {}: the sketch's fitted marker transform places the relation point at ({}, {}) mm and the sketch frame places it at ({}, {}) mm; {witnesses}, so its place is not settled between the two readings and {outcome}",
                                        sketch.as_str(),
                                        marker.id(),
                                        fitted.u,
                                        fitted.v,
                                        framed.u,
                                        framed.v,
                                    )).about(sketch),
                            );
                            if !main_reach {
                                continue;
                            }
                            fitted
                        }
                    }
                }
                _ => match fitted.or(framed) {
                    Some(position) => position,
                    None => continue,
                },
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
            points
                .entry(marker.id().to_owned())
                .or_default()
                .insert(sketch_id.clone());
            by_sketch
                .entry(sketch_id.clone())
                .or_default()
                .push(entities.len());
            entities.push(
                SketchEntity::new(id, sketch_id, geometry)
                    .with_construction(true)
                    .with_native_ref(native_ref)
                    .with_geometry_ref(geometry_ref),
            );
            decisions.hold(MarkerPart::Point, marker.id());
        }
        indexed = entities.len();
        let mut markers_by_id = HashMap::new();
        let mut marker_roster = Vec::new();
        for marker in &lane.sketch_entities {
            markers_by_id.insert(marker.id(), marker);
            marker_roster.push(marker);
        }
        let lists = super::sketch_lists::SketchRecordLists::new(&lane.native_payload);
        let marker_roster =
            super::endpoints::coordinate_rosters::CoordinateRosters::new(marker_roster, &lists);
        for marker in &lane.sketch_entities {
            native_refs.extend(
                entities
                    .iter()
                    .skip(native_indexed)
                    .filter_map(|entity| entity.native_ref.clone()),
            );
            native_indexed = entities.len();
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
                || native_refs.contains(marker.id())
            {
                continue;
            }
            let Some(feature) = marker.feature_ref.as_deref() else {
                continue;
            };
            let Some(&sketch) = placement.sketches_by_feature.get(feature) else {
                continue;
            };
            if placement.elsewhere(lane, sketch) {
                continue;
            }
            let mut endpoints = marker_curve_endpoint_markers(
                &lane.native_payload,
                marker,
                &markers_by_id,
                &marker_roster,
            );
            let stated = marker_roster.stated_points(&lane.native_payload, marker);
            if stated.is_none() && endpoints.len() != 2 && linked_curve_handle {
                endpoints = linked_coordinate_line_endpoints(marker, &markers_by_id)
                    .or_else(|| coordinate_line_endpoints_with_linked_point(marker, &markers_by_id))
                    .into_iter()
                    .flatten()
                    .collect();
            }
            if stated.is_none() && endpoints.len() != 2 {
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
                            && points
                                .get(endpoint.id())
                                .is_some_and(|owners| owners.contains(sketch))
                    })
                {
                    endpoints.push(endpoint);
                }
                endpoints.sort_unstable_by_key(|left| left.offset());
                endpoints.dedup_by_key(|endpoint| endpoint.id());
            }
            let ends = match endpoints.as_slice() {
                [first, second] => first.coordinates_m.zip(second.coordinates_m),
                _ => None,
            };
            let drawn = || {
                let place = marker
                    .coordinates_m
                    .and_then(|at| placement.point(feature, sketch, at.get()));
                place.is_some_and(|place| {
                    entities.iter().any(|entity| {
                        entity.sketch == *sketch
                            && measure::line(entity).is_some()
                            && sketch_entity_contains_point(entity, place)
                    })
                })
            };
            let undrawn = match ends {
                None if !curve_operands.contains(marker.id()) || drawn() => continue,
                None => "the record names no two end points with coordinates",
                Some((first, second)) if first == second => continue,
                Some(_) => "no fitted marker transform and no sketch frame places its two ends",
            };
            let line = ends.and_then(|(first, second)| {
                placement.line(feature, sketch, [first.get(), second.get()], |_| true)
            });
            let Some([start, end]) = line else {
                decisions.charge(
                    MarkerPart::Line,
                    marker.id(),
                    crate::loss::SldprtLossCode::SketchRelationLineUnplaced.note(format!(
                        "sketch {} marker {}: {undrawn}, so the line that a relation names is not drawn",
                        sketch.as_str(),
                        marker.id(),
                    )).about(sketch),
                );
                continue;
            };
            decisions.hold(MarkerPart::Line, marker.id());
            if let Some((first, second)) = ends {
                charge_contradiction(
                    &mut decisions,
                    placement.read_frame(sketch),
                    sketch,
                    marker.id(),
                    &[start, end],
                    &[first, second].map(|at| native_cell(at.get())),
                );
            }
            let already_present = entities.iter().any(|entity| {
                entity.sketch == *sketch
                    && line_ends(entity)
                        .is_some_and(|ends| unordered_cells(ends) == unordered_cells([start, end]))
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
            if entities.iter().any(|entity| entity.id() == &id) {
                continue;
            }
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
            let endpoint_refs = endpoints.iter().map(|end| end.id().to_owned()).collect();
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

fn line_ends(entity: &SketchEntity) -> Option<[Point2; 2]> {
    match entity.geometry.definition() {
        SketchGeometryDefinition::Line { start, end } => Some([start.get(), end.get()]),
        _ => None,
    }
}

fn unordered_cells(ends: [Point2; 2]) -> [GridPoint; 2] {
    let mut cells = ends.map(|end| quantize(end, QUANTUM));
    cells.sort_unstable();
    cells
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
    sketches: &[Sketch],
    nodes: &[Node],
    parameters: &[Parameter],
    lanes: &[FeatureInputLane],
) -> RelationPointNotes {
    use FeatureInputRelationFamily::{Angle, LineLineDistance, PointLineDistance};
    let mut notes = RelationPointNotes::default();
    let placement = MarkerPlacement::new(nodes, sketches, entities, lanes);
    let values = RelationValues::new(None, nodes, parameters, lanes);
    for lane in lanes {
        let lists = super::sketch_lists::SketchRecordLists::new(&lane.native_payload);
        let marker_roster = super::endpoints::coordinate_rosters::CoordinateRosters::new(
            lane.sketch_entities.iter().collect(),
            &lists,
        );
        let in_lane = |id: &str| lane.sketch_entities.iter().find(|marker| marker.id() == id);
        for relation in &lane.relation_instances {
            let feature = relation.feature_ref.as_str();
            let [first_operand, second_operand] = relation.operands.as_slice() else {
                continue;
            };
            let Some(&sketch) = placement.sketches_by_feature.get(feature) else {
                continue;
            };
            if placement.elsewhere(lane, sketch) {
                continue;
            }
            let mut line_operands = match relation.family {
                LineLineDistance | Angle
                    if relation_uses_solver_line_operand(relation, 0)
                        && relation_uses_solver_line_operand(relation, 1)
                        && first_operand.entity_index != second_operand.entity_index =>
                {
                    vec![(0, first_operand), (1, second_operand)]
                }
                PointLineDistance if relation_uses_solver_line_operand(relation, 1) => {
                    vec![(1, second_operand)]
                }
                _ => continue,
            };
            line_operands.retain(|(_, operand)| {
                let Some(entity_ref) = operand.entity_ref.as_deref() else {
                    return true;
                };
                let named = entities.iter().filter(|entity| {
                    entity.sketch == *sketch
                        && entity.native_ref.as_deref() == Some(entity_ref)
                        && line_ends(entity).is_some()
                });
                sole(named).is_none()
            });
            if line_operands.is_empty() {
                continue;
            }
            let value = values
                .parameter(relation)
                .and_then(|parameter| parameter.value.as_ref());
            let expected = match (relation.family, value) {
                (LineLineDistance | PointLineDistance, Some(ParameterValue::Length(expected))) => {
                    expected.get()
                }
                (Angle, Some(ParameterValue::Angle(expected))) => expected.get(),
                _ => continue,
            };
            if !expected.is_finite() || expected < 0.0 {
                continue;
            }
            let points = sorted_markers(lane.sketch_entities.iter(), Some(feature), |marker| {
                marker.coordinates_m.is_some()
                    && matches!(
                        marker.kind(),
                        SketchInputKind::Point | SketchInputKind::ConstrainedPoint
                    )
            });
            let named_ends = |operand_index: usize| {
                let marker = relation_operand_marker(
                    relation,
                    operand_index,
                    sketch,
                    &placement.markers_by_id,
                )?;
                let ends = marker_curve_endpoint_markers(
                    &lane.native_payload,
                    in_lane(marker)?,
                    &placement.markers_by_id,
                    &marker_roster,
                );
                <[&SketchInputEntity; 2]>::try_from(ends).ok()
            };
            let roster_ends = |index: u16| {
                let pair = usize::from(index).checked_mul(2)?;
                Some([*points.get(pair)?, *points.get(pair.checked_add(1)?)?])
            };
            let point_position = || {
                let explicit = first_operand.entity_ref.as_deref().and_then(in_lane);
                let marker = explicit
                    .or_else(|| {
                        in_lane(relation_operand_marker(
                            relation,
                            0,
                            sketch,
                            &placement.markers_by_id,
                        )?)
                    })
                    .or_else(|| {
                        (first_operand.kind
                            == FeatureInputOperandKind::Native(NativeOperandTag::TAG_81DD))
                        .then(|| points.get(usize::from(first_operand.entity_index)).copied())
                        .flatten()
                    })?;
                let drawn = entities.iter().find(|entity| {
                    entity.sketch == *sketch && entity.native_ref.as_deref() == Some(marker.id())
                });
                match drawn.map(|entity| entity.geometry.definition()) {
                    Some(SketchGeometryDefinition::Point { position }) => Some(position.get()),
                    _ => placement.point(feature, sketch, marker.coordinates_m?.get()),
                }
            };
            let point_position = (relation.family == PointLineDistance)
                .then(point_position)
                .flatten();
            let beside_point = |[start, end]: [Point2; 2]| {
                measure::carrier(start, end)
                    .zip(point_position)
                    .is_some_and(|(line, point)| {
                        let measured = line.distance(measure::planar(point));
                        same_relation_dimension_length(measured, expected)
                    })
            };
            let build = |by_name: bool| {
                let lines = line_operands.iter().map(|&(operand_index, operand)| {
                    let markers = by_name
                        .then(|| named_ends(operand_index))
                        .flatten()
                        .or_else(|| roster_ends(operand.entity_index))?;
                    let [first, second] = markers.map(|marker| marker.coordinates_m);
                    let line =
                        placement.line(feature, sketch, [first?.get(), second?.get()], |line| {
                            relation.family != PointLineDistance || beside_point(line)
                        })?;
                    Some((operand, markers, line))
                });
                lines.collect::<Option<Vec<_>>>()
            };
            let holds =
                |lines: &[(&FeatureInputOperand, [&SketchInputEntity; 2], [Point2; 2])]| {
                    let carrier = |[start, end]: [Point2; 2]| measure::carrier(start, end);
                    match (relation.family, lines) {
                        (PointLineDistance, [(_, _, line)]) => beside_point(*line),
                        (family, [(_, _, first), (_, _, second)]) => carrier(*first)
                            .zip(carrier(*second))
                            .is_some_and(|(first, second)| match family {
                                Angle => at_angle(first, second, expected),
                                _ => {
                                    measure::line_distance(first, second).is_some_and(|measured| {
                                        same_relation_dimension_length(measured, expected)
                                    })
                                }
                            }),
                        _ => false,
                    }
                };
            let mut lines = build(true).unwrap_or_default();
            if !holds(&lines) {
                lines = build(false).unwrap_or(lines);
            }
            if holds(&lines) {
                for (operand, markers, line) in lines {
                    if let [Some(first), Some(second)] = markers.map(|marker| marker.coordinates_m)
                    {
                        charge_contradiction(
                            &mut notes,
                            placement.read_frame(sketch),
                            sketch,
                            markers[0].id(),
                            &line,
                            &[first, second].map(|at| native_cell(at.get())),
                        );
                    }
                    let ends = markers.map(|marker| marker.id().to_owned()).to_vec();
                    push_solver_line(
                        entities,
                        sketch,
                        lane.key(),
                        relation,
                        operand,
                        (line, ends),
                    );
                }
                continue;
            }
            if relation.family != LineLineDistance || !relation_uses_dynamic_operands(relation) {
                continue;
            }
            let [(_, _, first), (_, _, second)] = lines[..] else {
                continue;
            };
            let Some(selected) =
                unique_dynamic_line_pair(expected, sketch, entities, [first, second])
            else {
                continue;
            };
            let aliases_match = relation
                .operands
                .iter()
                .zip(&selected)
                .all(|(operand, line)| {
                    let aliases = entities.iter().filter(|entity| {
                        entity.sketch == *sketch
                            && entity.geometry_ref.as_deref().is_some_and(|geometry_ref| {
                                solver_line_geometry_ref_matches(
                                    geometry_ref,
                                    feature,
                                    operand.entity_index,
                                )
                            })
                    });
                    aliases
                        .map(|entity| line_ends(entity).map(unordered_cells))
                        .all(|alias| alias == Some(unordered_cells(line.0)))
                });
            if aliases_match {
                for (operand, line) in relation.operands.iter().zip(selected) {
                    push_solver_line(entities, sketch, lane.key(), relation, operand, line);
                }
            }
        }
    }
    notes
}

/// The two ends of a line and the markers that they stand for.
type SolverLine = ([Point2; 2], Vec<String>);

fn push_solver_line(
    entities: &mut Vec<SketchEntity>,
    sketch: &SketchId,
    lane_key: &str,
    relation: &FeatureInputRelationInstance,
    operand: &FeatureInputOperand,
    ([start, end], endpoint_refs): SolverLine,
) {
    let feature = relation.feature_ref.as_str();
    let index = operand.entity_index;
    let geometry_ref = format!("{feature}:solver-line:{index}");
    if entities.iter().any(|entity| {
        entity.sketch == *sketch && entity.geometry_ref.as_deref() == Some(geometry_ref.as_str())
    }) {
        return;
    }
    let feature_key = feature.rsplit_once('#').map_or(feature, |(_, key)| key);
    let id = SketchEntityId::mint(format!(
        "sldprt:model:sketch-entity#solver-line:{lane_key}:{feature_key}:{index}"
    ));
    let geometry = SketchGeometry::try_from(SketchGeometryDefinition::Line { start, end });
    if let (Ok(id), Ok(geometry)) = (id, geometry) {
        entities.push(
            SketchEntity::new(id, sketch.clone(), geometry)
                .with_construction(true)
                .with_geometry_ref(Some(geometry_ref))
                .with_endpoint_refs(endpoint_refs),
        );
    }
}

#[derive(Clone, Copy)]
enum PointPointDistanceFamily {
    Direct,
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

fn unique_dynamic_line_pair(
    expected: f64,
    sketch: &SketchId,
    entities: &[SketchEntity],
    generated: [[Point2; 2]; 2],
) -> Option<[SolverLine; 2]> {
    let existing = entities
        .iter()
        .filter(|entity| entity.sketch == *sketch)
        .filter_map(|entity| Some((line_ends(entity)?, entity.endpoint_refs.as_slice())));
    let mut seen = HashSet::new();
    let candidates = generated
        .into_iter()
        .map(|ends| (ends, &[][..]))
        .chain(existing)
        .filter(|(ends, _)| seen.insert(unordered_cells(*ends)))
        .collect::<Vec<_>>();
    let lines = candidates
        .iter()
        .enumerate()
        .filter_map(|(index, ([start, end], _))| Some((index, measure::carrier(*start, *end)?)))
        .collect::<Vec<_>>();
    let pair = only_pair(&lines, |first, second| {
        measure::line_distance(first, second)
            .is_some_and(|measured| same_relation_dimension_length(measured, expected))
    })?;
    let [first, second] = pair.map(|index| candidates[index]);
    let [first_key, second_key] = [first, second].map(|(ends, _)| unordered_cells(ends));
    let [first_operand, second_operand] = generated.map(unordered_cells);
    let reversed =
        first_key != first_operand && (second_key == first_operand || first_key == second_operand);
    let ordered = if reversed {
        [second, first]
    } else {
        [first, second]
    };
    Some(ordered.map(|(ends, refs)| (ends, refs.to_vec())))
}

pub(crate) fn project_relation_solved_point_geometry(
    ctx: &DecodeContext<'_>,
    entities: &mut Vec<SketchEntity>,
    sketches: &[Sketch],
    nodes: &[Node],
    parameters: &[Parameter],
    lanes: &[FeatureInputLane],
    losses: &mut Vec<LossNote>,
) -> Result<RelationPointNotes, cadmpeg_core::CodecError> {
    let mut notes = RelationPointNotes::default();
    let placement = MarkerPlacement::new(nodes, sketches, entities, lanes);
    let values = RelationValues::new(None, nodes, parameters, lanes);
    let loci_by_marker = profile_loci_by_marker(ctx, nodes, sketches, entities, lanes)?;

    for lane in lanes {
        let mut solved_points = HashMap::new();
        for relation in &lane.relation_instances {
            let feature = relation.feature_ref.as_str();
            let Some(family) = PointPointDistanceFamily::of(relation.family) else {
                continue;
            };
            if relation.operands.len() != 2 {
                continue;
            }
            let Some(&sketch) = placement.sketches_by_feature.get(feature) else {
                continue;
            };
            if placement.elsewhere(lane, sketch) {
                continue;
            }
            let Some(ParameterValue::Length(distance)) = values
                .parameter(relation)
                .and_then(|parameter| parameter.value.as_ref())
            else {
                continue;
            };
            let undrawn = |entities: &[SketchEntity], index: usize| {
                let geometry_ref = format!("{}:operand:{index}", relation.id);
                let mut refs = entities.iter().filter_map(|x| x.geometry_ref.as_deref());
                (!refs.any(|drawn| drawn == geometry_ref)).then_some(geometry_ref)
            };
            if relation_uses_solver_points(relation) {
                let coordinates_by_index = match solved_points.entry(feature) {
                    Entry::Occupied(solved) => solved.into_mut(),
                    Entry::Vacant(unsolved) => unsolved.insert(
                        inferred_point_coordinates_by_index(ctx, lane, feature, losses)?,
                    ),
                };
                let mut places = Vec::new();
                let complete = relation
                    .operands
                    .iter()
                    .enumerate()
                    .all(|(index, operand)| {
                        let Some(geometry_ref) = undrawn(entities, index) else {
                            return true;
                        };
                        let at = coordinates_by_index.get(&u32::from(operand.entity_index));
                        let place = at.and_then(|at| placement.point(feature, sketch, *at));
                        places.extend(
                            place
                                .zip(at)
                                .map(|(position, at)| (index, geometry_ref, position, *at)),
                        );
                        place.is_some()
                    });
                if complete {
                    for (index, geometry_ref, position, at) in places {
                        charge_contradiction(
                            &mut notes,
                            placement.read_frame(sketch),
                            sketch,
                            &geometry_ref,
                            &[position],
                            &[native_cell(at)],
                        );
                        let id = format!("solver-point:{}:{}:{index}", lane.key(), relation.offset);
                        push_operand_point(entities, sketch, &id, geometry_ref, position);
                    }
                }
                continue;
            }
            let resolved = [0, 1].map(|index: usize| {
                loci_by_marker.point(relation.operands[index].entity_ref.as_deref()?)
            });
            let (known, missing_index) = match resolved {
                [Some(known), None] => (known, 1),
                [None, Some(known)] => (known, 0),
                _ => continue,
            };
            let Some(missing_marker) = relation.operands[missing_index]
                .entity_ref
                .as_deref()
                .and_then(|marker| placement.markers_by_id.get(marker).copied())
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
            let profile_axis =
                profile_axis_for_relation(relation, placement.fits.get(feature).map(Vec::as_slice));
            let candidates = entities
                .iter()
                .filter(|entity| entity.sketch == *sketch)
                .flat_map(|entity| sketch_entity_locus_points(entity).into_iter().flatten())
                .filter_map(|(point, _)| {
                    let measured = match family {
                        PointPointDistanceFamily::Direct => {
                            (point.u - known_point.u).hypot(point.v - known_point.v)
                        }
                        PointPointDistanceFamily::AxisAligned => {
                            profile_axis?.separation(known_point, point)
                        }
                    };
                    same_relation_dimension_length(measured, distance.get())
                        .then_some(quantize(point, QUANTUM))
                });
            let position = unanimous(candidates).and_then(|point| point.point(QUANTUM));
            if let (Some(position), Some(geometry_ref)) =
                (position, undrawn(entities, missing_index))
            {
                let id = format!(
                    "dimension-point:{}:{}:{missing_index}",
                    lane.key(),
                    relation.offset
                );
                push_operand_point(entities, sketch, &id, geometry_ref, position);
            }
        }
    }
    Ok(notes)
}

fn push_operand_point(
    entities: &mut Vec<SketchEntity>,
    sketch: &SketchId,
    id: &str,
    geometry_ref: String,
    position: Point2,
) {
    let id = SketchEntityId::mint(format!("sldprt:model:sketch-entity#{id}"));
    let geometry = SketchGeometry::try_from(SketchGeometryDefinition::Point { position });
    if let (Ok(id), Ok(geometry)) = (id, geometry) {
        entities.push(
            SketchEntity::new(id, sketch.clone(), geometry)
                .with_construction(true)
                .with_geometry_ref(Some(geometry_ref)),
        );
    }
}

/// The distance in millimetres between a centre and a rim point, where it is
/// the radius that a dimension states.
fn rim_radius(
    center: &SketchInputEntity,
    radial: &SketchInputEntity,
    expected_radius: f64,
) -> Option<f64> {
    let [cu, cv] = center.coordinates_m?.get();
    let [ru, rv] = radial.coordinates_m?.get();
    let radius = (ru - cu).hypot(rv - cv) * NATIVE_TO_IR;
    same_dimension_length(radius, expected_radius).then_some(radius)
}

pub(super) fn implicit_circle_marker<'a>(
    lane: &'a FeatureInputLane,
    feature: &str,
    operand: &FeatureInputOperand,
    expected_radius: f64,
) -> Option<(&'a SketchInputEntity, f64)> {
    let FeatureInputOperandKind::Native(tag) = operand.kind else {
        return None;
    };
    if !expected_radius.is_finite() || expected_radius <= 0.0 {
        return None;
    }
    let relation_index = u32::from(operand.entity_index).checked_add(1)?;
    let mut located = sorted_markers(lane.sketch_entities.iter(), Some(feature), |marker| {
        marker.coordinates_m.is_some()
    });
    let related = || {
        let relation = lane.sketch_entities.iter().find(|marker| {
            marker.feature_ref.as_deref() == Some(feature)
                && marker.object_index() == Some(relation_index)
                && marker.kind() == SketchInputKind::Relation(SketchRelationKind::Distance)
                && matches!(marker.links(), [first, second]
                    if first.entity_ref == second.entity_ref && first.local_id == second.local_id)
        })?;
        let center_id = relation.links().first()?.entity_ref.as_str();
        let center = lane
            .sketch_entities
            .iter()
            .find(|marker| marker.id() == center_id && marker.coordinates_m.is_some())?;
        let radial = located
            .iter()
            .find(|marker| marker.offset() > center.offset())?;
        Some((center, rim_radius(center, radial, expected_radius)?))
    };
    if let Some(found) = related() {
        return Some(found);
    }
    located.retain(|marker| {
        matches!(
            marker.kind(),
            SketchInputKind::Point | SketchInputKind::ConstrainedPoint
        )
    });
    let radials = located.iter().filter(|marker| marker.local_id().is_none());
    let terminal = radials.flat_map(|radial| {
        let centers = located
            .iter()
            .filter(|center| center.local_id().is_some() && center.offset() < radial.offset());
        centers.filter_map(|center| Some((*center, rim_radius(center, radial, expected_radius)?)))
    });
    let same = |left: &(&SketchInputEntity, f64), right: &(&SketchInputEntity, f64)| {
        left.0.id() == right.0.id() && left.1.to_bits() == right.1.to_bits()
    };
    if let Some(found) = unanimous_by(terminal, same) {
        return Some(found);
    }
    // Only 83fe defines an ordered center/radial point roster. Other native
    // carriers may use the relation-qualified witness tiers above, but their
    // point-marker order does not identify a circular-dimension pair.
    if tag != NativeOperandTag::TAG_83FE {
        return None;
    }
    located.retain(|marker| marker.local_id() != Some(0));
    if located.len() % 2 != 0 {
        return None;
    }
    let pair = located
        .chunks_exact(2)
        .nth(usize::from(operand.entity_index))?;
    Some((pair[0], rim_radius(pair[0], pair[1], expected_radius)?))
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
        let slot_classes = lane.classes.iter().filter(|class| {
            class.name == "sgSlotHandle"
                && class.offset > entity_class.offset
                && class.offset < marker.offset()
        });
        let slot_class = sole(slot_classes)?;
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
            offset.checked_add(2)?,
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
    let points = sorted_markers(lane.sketch_entities.iter(), Some(feature), |candidate| {
        candidate.coordinates_m.is_some()
            && matches!(
                candidate.kind(),
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            )
    });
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
    let markers = sorted_markers(lane.sketch_entities.iter(), Some(feature), |marker| {
        marker
            .coordinates_m
            .is_some_and(|coordinates| coordinates.into_iter().all(f64::is_finite))
            && matches!(
                marker.kind(),
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            )
    });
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
    let pair = markers
        .chunks_exact(2)
        .nth(usize::from(operand.entity_index))?;
    rim_radius(pair[0], pair[1], expected_radius).map(|_| pair[0])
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
        if radial.id() == marker.id() && rim_radius(center, radial, expected_radius).is_some() {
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
                return rim_radius(center, radial, expected_radius).map(|radius| (center, radius));
            }
        }
    }
    if let [child_pair] = child_pairs.as_slice() {
        let operand_identifies_child = operand
            .entity_ref
            .as_deref()
            .is_some_and(|entity_ref| child_pair[1].id() == entity_ref);
        if operand.entity_ref.is_some() && !operand_identifies_child {
            return None;
        }
        let [center, radial] = *child_pair;
        return rim_radius(center, radial, expected_radius).map(|radius| (center, radius));
    }
    if !child_pairs.is_empty() {
        return None;
    }
    sole(pairs.into_iter().filter_map(|[center, radial]| {
        Some((center, rim_radius(center, radial, expected_radius)?))
    }))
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

fn declared_entity_handle_indexed_point_pairs<'a>(
    lane: &'a FeatureInputLane,
    feature: &str,
) -> Vec<[&'a SketchInputEntity; 2]> {
    declared_entity_handle_adjacent_pairs(
        lane,
        feature,
        |kind| {
            matches!(
                kind,
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            )
        },
        |radial| radial.local_id().is_some_and(|local_id| local_id != 0),
    )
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
    let feature_markers = feature_roster(lane.sketch_entities.iter(), Some(feature));
    let markers = sorted_markers(feature_markers.iter().copied(), Some(feature), |marker| {
        marker.coordinates_m.is_some()
            && matches!(
                marker.kind(),
                SketchInputKind::Point
                    | SketchInputKind::ConstrainedPoint
                    | SketchInputKind::LineOrCircle
                    | SketchInputKind::Arc
            )
    });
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
    declared_entity_handle_adjacent_pairs(
        lane,
        feature,
        |kind| {
            matches!(
                kind,
                SketchInputKind::Point
                    | SketchInputKind::ConstrainedPoint
                    | SketchInputKind::LineOrCircle
                    | SketchInputKind::Arc
            )
        },
        |radial| {
            matches!(
                radial.kind(),
                SketchInputKind::Point
                    | SketchInputKind::ConstrainedPoint
                    | SketchInputKind::LineOrCircle
            ) && matches!(radial.local_id(), None | Some(0))
        },
    )
}

fn declared_entity_handle_adjacent_pairs<'a>(
    lane: &'a FeatureInputLane,
    feature: &str,
    admits_kind: impl Fn(SketchInputKind) -> bool,
    admits_radial: impl Fn(&SketchInputEntity) -> bool,
) -> Vec<[&'a SketchInputEntity; 2]> {
    let markers = sorted_markers(lane.sketch_entities.iter(), Some(feature), |marker| {
        marker.coordinates_m.is_some() && admits_kind(marker.kind())
    });
    let mut pairs = Vec::new();
    for (center, radial) in markers.iter().zip(markers.iter().skip(1)) {
        let Some(center_local_id) = center.local_id() else {
            continue;
        };
        if center_local_id == 0
            || radial.object_index() != Some(center_local_id)
            || !admits_radial(radial)
        {
            continue;
        }
        pairs.push([*center, *radial]);
    }
    pairs
}

fn names_only_own_entities(
    definition: &SketchConstraintDefinitionInput,
    sketch: &SketchId,
    owners: &HashMap<&str, &SketchId>,
) -> bool {
    let (_, stated) = definition.stated();
    stated.places().into_iter().all(|(entity, _)| {
        owners
            .get(entity.as_str())
            .is_none_or(|owner| *owner == sketch)
    })
}

#[cfg(test)]
pub(crate) fn project_relation_bindings(
    ctx: &DecodeContext<'_>,
    constraints: &mut Vec<SketchConstraint>,
    sketches: &[Sketch],
    nodes: &[Node],
    sketch_entities: &[SketchEntity],
    parameters: &[Parameter],
    lanes: &[FeatureInputLane],
) -> Result<RowRelations, cadmpeg_core::CodecError> {
    project_relation_bindings_with_cache(
        ctx,
        constraints,
        sketches,
        nodes,
        sketch_entities,
        parameters,
        super::lane_cache::CachedLanes {
            lanes,
            context: super::lane_cache::CachedLaneContext::default(),
        },
    )
    .map(|(rows, _)| rows)
}

pub(crate) fn project_relation_bindings_with_cache(
    ctx: &DecodeContext<'_>,
    constraints: &mut Vec<SketchConstraint>,
    sketches: &[Sketch],
    nodes: &[Node],
    sketch_entities: &[SketchEntity],
    parameters: &[Parameter],
    input_lanes: super::lane_cache::CachedLanes<'_, '_, '_>,
) -> Result<(RowRelations, Vec<cadmpeg_ir::report::loss::LossNote>), cadmpeg_core::CodecError> {
    let mut losses = Vec::new();
    let lanes = input_lanes.lanes;
    let cache = input_lanes.context.cache;
    let placement = MarkerPlacement::new(nodes, sketches, sketch_entities, lanes);
    let markers_by_id = &placement.markers_by_id;
    let loci_by_marker = profile_loci_by_marker(ctx, nodes, sketches, sketch_entities, lanes)?;
    let values = RelationValues::new(cache, nodes, parameters, lanes);
    let mut slot_records = HashSet::new();
    let entity_sketches = sketch_entities
        .iter()
        .map(|entity| (entity.id().as_str(), &entity.sketch))
        .collect::<HashMap<_, _>>();
    let mut constraints_by_native_ref = first_by_native_ref(
        constraints
            .iter()
            .map(|constraint| constraint.native_ref.as_deref()),
    );
    for lane in lanes {
        let cached = cache.and_then(|cache| cache.get(lane));
        let lane_key = lane.key();
        let owned_ids;
        let ids = if let Some(cached) = cached {
            cached.lane_ids()
        } else {
            owned_ids = LaneIds::new(lane);
            &owned_ids
        };
        let owned_listed_markers;
        let listed_markers = if let Some(cached) = cached {
            cached.record_markers()
        } else {
            owned_listed_markers = record_markers(lane);
            &owned_listed_markers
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
            if !values.owned.contains_key(&relation.id) {
                continue;
            }
            let feature = relation.feature_ref.as_str();
            let Some(sketch) = placement.sketches_by_feature.get(feature) else {
                continue;
            };
            let parameter = values.parameter(relation);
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
                    markers_by_id,
                    &loci_by_marker,
                    MarkerEntityFilter::All,
                )? {
                    entities.push(entity);
                }
            }
            entities.sort_unstable_by(|left, right| left.as_str().cmp(right.as_str()));
            entities.dedup();
            entities.retain(|entity| entity_sketches.get(entity.as_str()) == Some(sketch));
            let (typed_definition, relation_loss) = match relation.family {
                FeatureInputRelationFamily::PointPointHorizontalDistance
                | FeatureInputRelationFamily::PointPointVerticalDistance => {
                    profile_axis_for_relation(
                        relation,
                        placement.fits.get(feature).map(Vec::as_slice),
                    )
                    .map(|profile_axis| {
                        typed_relation_definition_with_profile_axis(
                            ctx,
                            relation,
                            parameter,
                            SketchRelationEntities {
                                sketch,
                                sketch_entities,
                            },
                            markers_by_id,
                            &loci_by_marker,
                            Some(profile_axis),
                        )
                    })
                    .transpose()?
                    .unwrap_or((None, None))
                }
                _ => typed_relation_definition_with_profile_axis(
                    ctx,
                    relation,
                    parameter,
                    super::roster::SketchRelationEntities {
                        sketch,
                        sketch_entities,
                    },
                    markers_by_id,
                    &loci_by_marker,
                    None,
                )?,
            };
            losses.extend(relation_loss);
            let typed_definition = typed_definition
                .filter(|definition| names_only_own_entities(definition, sketch, &entity_sketches));
            let typed_definition = match typed_definition {
                Some(definition)
                    if relation_contradicts_geometry(parameter, &definition, sketch_entities) =>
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
                        object_index: Some(u32::from(operand.entity_index)),
                        native_ref,
                    });
                }
                SketchConstraintDefinitionInput::Native {
                    native_kind,
                    native_flags: None,
                    native_properties: std::collections::BTreeMap::new(),
                    entities,
                    parameter: parameter.map(|parameter| parameter.id.clone()),
                    operands,
                }
            };
            let Ok(definition) =
                crate::design_read::relations::SketchConstraintDefinition::try_from(definition)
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
                driving: relation_driving(relation, ids),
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
            let exact = input_lanes.context.exact;
            if exact.is_some_and(|exact| exact.is_slot(&lane.id, marker.offset())) {
                slot_records.insert(marker.id().to_owned());
                continue;
            }
            if listed_markers.contains(marker.id()) {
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
                .and_then(|feature| placement.sketches_by_feature.get(feature))
            else {
                continue;
            };
            let Some(mut definition) = typed_marker_relation_definition_in_sketch(
                ctx,
                marker,
                sketch,
                sketch_entities,
                markers_by_id,
                &loci_by_marker,
            )?
            else {
                continue;
            };
            if !matches!(definition, SketchConstraintDefinitionInput::Native { .. })
                && (!names_only_own_entities(&definition, sketch, &entity_sketches)
                    || marker_relation_contradicts_geometry(&definition, sketch_entities))
            {
                definition =
                    native_marker_relation_definition(ctx, marker, markers_by_id, &loci_by_marker)?;
            }
            if let SketchConstraintDefinitionInput::Native { entities, .. } = &mut definition {
                entities.retain(|entity| entity_sketches.get(entity.as_str()) == Some(sketch));
            }
            let Ok(definition) =
                crate::design_read::relations::SketchConstraintDefinition::try_from(definition)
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
                driving: None,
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
    let read = super::relation_table::project_relation_tables_with_cache(
        input_lanes.context,
        constraints,
        &placement.sketches_by_feature,
        sketch_entities,
        lanes,
    );
    constraints.retain(|constraint| !read.repeats(constraint));
    let read = RowRelations {
        slot_records,
        ..read
    };
    Ok((read, losses))
}

pub(crate) fn owned_relation_parameters<'a>(
    nodes: &[Node],
    parameters: &[Parameter],
    lanes: impl IntoIterator<Item = &'a FeatureInputLane>,
) -> HashMap<String, Option<ParameterId>> {
    owned_relation_parameters_with_cache(None, nodes, parameters, lanes)
}

fn owned_relation_parameters_with_cache<'a>(
    cache: Option<&super::lane_cache::LaneScanCache<'_>>,
    nodes: &[Node],
    parameters: &[Parameter],
    lanes: impl IntoIterator<Item = &'a FeatureInputLane>,
) -> HashMap<String, Option<ParameterId>> {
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
    let named = RelationParameters::new(nodes, parameters);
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
    let mut claimed = HashMap::new();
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
                claimed.insert(parameter.clone(), relation);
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
            let exact_matches = relation
                .scalar_refs()
                .iter()
                .filter_map(|scalar| parameters_by_scalar.get(scalar.as_str()).copied());
            let exact = sole(exact_matches);
            let mut parameter = exact.or_else(|| named.by_relation_id(relation));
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
            let holder = parameter.and_then(|parameter| claimed.get(&parameter.id));
            if holder.is_some_and(|holder| repeats_relation(relation, holder)) {
                continue;
            }
            let parameter = parameter.filter(|_| holder.is_none());
            if let Some(parameter) = parameter {
                claimed.insert(parameter.id.clone(), relation);
            }
            owned.insert(
                relation.id.clone(),
                parameter.map(|parameter| parameter.id.clone()),
            );
        }
    }
    owned
}

/// Whether two records state one dimension: one family of one feature over
/// operands with the same addresses.
fn repeats_relation(
    relation: &FeatureInputRelationInstance,
    holder: &FeatureInputRelationInstance,
) -> bool {
    let address = |operand: &FeatureInputOperand| (operand.kind, operand.entity_index);
    relation.family == holder.family
        && relation.feature_ref == holder.feature_ref
        && relation.operands.len() == holder.operands.len()
        && relation
            .operands
            .iter()
            .zip(&holder.operands)
            .all(|(left, right)| address(left) == address(right))
}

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

pub(super) struct RelationParameters<'a> {
    owners: HashMap<&'a str, &'a cadmpeg_ir::design::ids::FeatureId>,
    by_owner_name:
        HashMap<&'a cadmpeg_ir::design::ids::FeatureId, HashMap<&'a str, Vec<&'a Parameter>>>,
    by_relation_id: HashMap<&'a str, Vec<&'a Parameter>>,
}

impl<'a> RelationParameters<'a> {
    pub(super) fn new(nodes: &'a [Node], parameters: &'a [Parameter]) -> Self {
        let mut owners = HashMap::new();
        for node in nodes {
            owners.entry(node.native_ref.as_str()).or_insert(&node.id);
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
                if is_reference_relation_parameter(&parameter.properties) {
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

    fn named(
        &self,
        relation: &FeatureInputRelationInstance,
        name: &str,
    ) -> Option<&[&'a Parameter]> {
        let owner = self.owners.get(relation.feature_ref.as_str())?;
        Some(
            self.by_owner_name
                .get(owner)
                .and_then(|names| names.get(name))
                .map_or(&[], Vec::as_slice),
        )
    }

    fn by_relation_id(&self, relation: &FeatureInputRelationInstance) -> Option<&'a Parameter> {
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
    let scalars = relation.scalar_refs().iter();
    sole(
        scalars
            .filter_map(|scalar_id| ids.first_scalar(scalar_id))
            .filter(|scalar| scalar.role == FeatureInputScalarRole::Display),
    )
}

/// Whether the dimension of a relation drives its sketch: it does when the
/// relation holds the scalar of a parameter, and it measures when it holds the
/// scalar of a display alone.
fn relation_driving(relation: &FeatureInputRelationInstance, ids: &LaneIds<'_>) -> Option<bool> {
    let displayed = || relation_display_scalar_for_parameter(relation, ids).map(|_| false);
    relation
        .parameter_scalar_ref()
        .map(|_| true)
        .or_else(displayed)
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
        if let Some(next) = pair[0].ordinal.checked_add(1) {
            pair[1].ordinal != next
        } else {
            pair[1].ordinal != pair[0].ordinal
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
    parameter: &Parameter,
    family: FeatureInputRelationFamily,
    scalar: &FeatureInputScalar,
) -> bool {
    let Some(scalar_value) = scalar.value else {
        return false;
    };
    match family {
        FeatureInputRelationFamily::Angle => match parameter.value.as_ref() {
            Some(ParameterValue::Angle(value)) => {
                same_dimension_angle(value.get(), scalar_value.get())
            }
            Some(ParameterValue::Real(value)) => {
                same_dimension_angle(value.get(), scalar_value.get())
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
                Some(ParameterValue::Length(value)) => {
                    same_dimension_length(value.get(), scalar_value.get() * NATIVE_TO_IR)
                }
                Some(ParameterValue::Integer(value)) => {
                    crate::history::parameters::eval::exact_integer_f64(*value).is_some_and(
                        |value| same_dimension_length(value, scalar_value.get() * NATIVE_TO_IR),
                    )
                }
                Some(ParameterValue::Real(value)) => {
                    same_dimension_length(value.get(), scalar_value.get())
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
) -> Option<&'a Parameter> {
    let driving_names = relation
        .parameter_scalar_ref()
        .into_iter()
        .chain(relation.scalar_refs().iter().map(String::as_str))
        .filter_map(|scalar| ids.last_scalar(scalar))
        .filter(|scalar| scalar.role == FeatureInputScalarRole::Driving)
        .filter_map(|scalar| ids.last_name(&scalar.name));
    let name = unanimous(driving_names)?;
    let [parameter] = named.named(relation, name)? else {
        return None;
    };
    Some(*parameter)
}

pub(super) fn relation_parameter_by_display_name<'a>(
    relation: &FeatureInputRelationInstance,
    ids: &LaneIds<'_>,
    named: &RelationParameters<'a>,
) -> Option<&'a Parameter> {
    let display_scalar = relation_display_scalar_for_parameter(relation, ids)?;
    let name = ids.last_name(&display_scalar.name)?;
    let named = named.named(relation, name)?.iter();
    let parameter = unanimous_by(named, |other, first| other.id == first.id)?;
    relation_parameter_matches_display_scalar(parameter, relation.family, display_scalar)
        .then_some(*parameter)
}

#[cfg(test)]
mod relation_geometry_tests {
    use super::{
        indexed_geometry_ref_matches, project_relation_bindings,
        project_relation_solved_line_geometry, project_relation_solved_point_geometry,
        unique_dynamic_line_pair,
    };
    use crate::classification::FeatureInputRelationFamily;
    use crate::design_read::relations::SketchConstraintDefinitionInput;
    use crate::design_read::sketches::SketchEntity;
    use crate::design_read::sketches::SketchGeometry;
    use crate::design_read::sketches::SketchGeometryDefinition;
    use crate::records::operand_tag::NativeOperandTag;
    use crate::records::FeatureInputLane;
    use crate::records::FeatureInputOperand;
    use crate::records::FeatureInputOperandKind;
    use crate::records::FeatureInputRelationInstance;
    use crate::records::FeatureInputScalar;
    use crate::records::FeatureInputScalarRole;
    use crate::records::SketchInputEntity;
    use crate::records::SketchInputKind;
    use crate::stored::NATIVE_TO_IR;
    use cadmpeg_ir::design::ids::SketchEntityId;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_test_support::ids::mint;
    use std::collections::HashMap;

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
        use crate::design_read::parameters::ParameterValue;
        use crate::design_read::sketches::{Sketch, SketchPlacement};
        use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
        use cadmpeg_ir::design::stated_relation::SketchLocus;
        use cadmpeg_ir::scalar::Length;
        use std::collections::BTreeMap;

        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            b"relation test",
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();

        let sketch = mint::<cadmpeg_ir::design::ids::SketchId>("synthetic:test:id#sketch");
        let feature = crate::design_read::nodes::Node {
            id: mint::<FeatureId>("synthetic:test:id#feature"),
            name: None,
            suppressed: false,
            native_ref: "feature-native".into(),
            role: crate::design_read::nodes::Role::Sketch(Some(sketch.clone())),
            references: Vec::new(),
            repeats: None,
        };
        let marker = |id: &str, ordinal: u32, offset: u64, coordinates_m: Option<[f64; 2]>| {
            let mut marker =
                SketchInputEntity::new(id, "lane#test", ordinal, offset, SketchInputKind::Point);
            marker.feature_ref = Some("feature-native".into());
            marker.coordinates_m = coordinates_m.and_then(cadmpeg_ir::scalar::FiniteVector::new);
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
                object_id: Some(0),
                name: "distance".into(),
                value: Some(
                    cadmpeg_ir::scalar::FiniteReal::new(value).expect("finite test scalar"),
                ),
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
        let parameter = crate::design_read::parameters::Parameter {
            id: mint::<ParameterId>("synthetic:test:id#distance"),
            owner: Some(feature.id.clone()),
            ordinal: 0,
            name: "distance".into(),
            expression: "7mm".into(),
            display: None,
            value: Some(ParameterValue::Length(Length::new(7.0).unwrap())),
            dependencies: Vec::new(),
            properties: BTreeMap::new(),
            pmi: None,
            native_ref: Some("terminal".into()),
        };
        let sketches = vec![Sketch {
            id: sketch.clone(),
            name: None,
            configuration: None,
            placement: SketchPlacement::Unresolved {},
            profiles: crate::design_read::sketches::SketchProfiles::default(),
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
            &mut Vec::new(),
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
                    mint::<SketchEntityId>("sldprt:model:sketch-entity#solver-point:test:30:0")
                ) && second == &SketchLocus::Entity(
                    mint::<SketchEntityId>("sldprt:model:sketch-entity#solver-point:test:30:1")
                )
        ));
    }

    #[test]
    fn solver_line_relation_prefers_marker_endpoint_join() {
        use crate::design_read::parameters::ParameterValue;
        use crate::design_read::sketches::{Sketch, SketchPlacement};
        use cadmpeg_ir::design::ids::SketchId;
        use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
        use cadmpeg_ir::math::{Point3, Vector3};
        use cadmpeg_ir::scalar::Length;
        use std::collections::BTreeMap;
        const FEATURE: &str = "feature-native";
        const LANE: &str = "lane#test";

        let sketch_id = mint::<SketchId>("synthetic:test:id#sketch");
        let feature = crate::design_read::nodes::Node {
            id: mint::<FeatureId>("synthetic:test:id#feature"),
            name: None,
            suppressed: false,
            native_ref: FEATURE.into(),
            role: crate::design_read::nodes::Role::Sketch(Some(sketch_id.clone())),
            references: Vec::new(),
            repeats: None,
        };
        let point = |id: &str, ordinal: u32, offset: u64, u: f64, v: f64| {
            let mut marker =
                SketchInputEntity::new(id, LANE, ordinal, offset, SketchInputKind::Point);
            marker.feature_ref = Some(FEATURE.into());
            marker.coordinates_m =
                cadmpeg_ir::scalar::FiniteVector::new([u / NATIVE_TO_IR, v / NATIVE_TO_IR]);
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
                object_id: Some(0),
                name: "distance".into(),
                value: Some(
                    cadmpeg_ir::scalar::FiniteReal::new(0.005).expect("finite test scalar"),
                ),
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
        let parameter = crate::design_read::parameters::Parameter {
            id: mint::<ParameterId>("synthetic:test:id#distance"),
            owner: Some(feature.id.clone()),
            ordinal: 0,
            name: "distance".into(),
            expression: "5mm".into(),
            display: None,
            value: Some(ParameterValue::Length(Length::new(5.0).unwrap())),
            dependencies: Vec::new(),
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
        let fallback_parameter = crate::design_read::parameters::Parameter {
            id: mint::<ParameterId>("synthetic:test:id#fallback-distance"),
            native_ref: Some("fallback-scalar".into()),
            ..parameter.clone()
        };
        let sketches = vec![Sketch {
            id: sketch_id,
            name: None,
            configuration: None,
            placement: SketchPlacement::try_resolved(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
            profiles: crate::design_read::sketches::SketchProfiles::default(),
            native_ref: Some(LANE.into()),
        }];
        let mut entities = Vec::new();

        project_relation_solved_line_geometry(
            &mut entities,
            &sketches,
            std::slice::from_ref(&feature),
            std::slice::from_ref(&parameter),
            std::slice::from_ref(&lane),
        );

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
        assert!(entities
            .iter()
            .filter(|entity| entity.geometry_ref.is_some())
            .all(|entity| entity
                .id()
                .as_str()
                .starts_with("sldprt:model:sketch-entity#solver-line:test:")));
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
        );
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
        let sketch = mint::<cadmpeg_ir::design::ids::SketchId>("synthetic:test:id#sketch");
        let line = |id: &str, start: Point2, end: Point2| {
            SketchEntity::new(
                SketchEntityId::mint(id).unwrap(),
                sketch.clone(),
                SketchGeometry::try_from(SketchGeometryDefinition::Line { start, end }).unwrap(),
            )
            .with_construction(true)
        };
        let generated = [
            [Point2::new(-13.0, 3.0), Point2::new(0.0, 3.0)],
            [Point2::new(0.0, 0.0), Point2::new(0.0, 13.0)],
        ];
        let existing = vec![line(
            "synthetic:test:id#profile-line",
            Point2::new(-16.0, 3.0),
            Point2::new(-16.0, 7.0),
        )];

        let [first, second] = unique_dynamic_line_pair(16.0, &sketch, &existing, generated)
            .expect("one existing line pairs with the roster solver line");
        assert_eq!(first.0, [Point2::new(-16.0, 3.0), Point2::new(-16.0, 7.0)]);
        assert_eq!(second.0, [Point2::new(0.0, 0.0), Point2::new(0.0, 13.0)]);
    }
}

#[cfg(test)]
mod constraint_ownership_tests {
    use cadmpeg_test_support::ids::mint;
    use std::collections::HashMap;

    use crate::design_read::relations::SketchConstraintDefinitionInput;
    use cadmpeg_ir::design::ids::ParameterId;
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};

    use super::names_only_own_entities;

    #[test]
    fn a_typed_constraint_naming_another_sketch_s_entities_is_not_its_sketch_s() {
        let stream = mint::<SketchId>("synthetic:test:id#stream");
        let marker = mint::<SketchId>("synthetic:test:id#marker");
        let [own, other] = ["own", "other"]
            .map(|name| SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap());
        let owners = HashMap::from([(own.as_str(), &stream), (other.as_str(), &marker)]);
        let distance = |entities: Vec<SketchEntityId>| SketchConstraintDefinitionInput::Distance {
            entities,
            parameter: mint::<ParameterId>("synthetic:test:id#length"),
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
mod ownership_tests;

#[cfg(test)]
mod placement_tests;

#[cfg(test)]
mod planar_projection_tests;

#[cfg(test)]
mod point_coordinate_tests;
