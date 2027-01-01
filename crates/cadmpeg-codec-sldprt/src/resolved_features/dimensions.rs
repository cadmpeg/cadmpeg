//! Dimensioned sketch geometry and radial circle records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::curve_cells::{curve_body, wide_curve_body, ArcTail, CurveHead, Locus};
use super::grid::{native_cell, quantize, GridCoordinate, GridPoint, QUANTUM};
use crate::sole::{sole, unanimous_by};
use crate::stored::NATIVE_TO_IR;
use cadmpeg_core::decode::unique_index;

use super::endpoints::{
    common_radius, compact_indexed_curve_record_end, marker_profile_curve_role, minor_arc,
};
use super::markers::{
    current_geometry_locus_arc_handle_point, has_prefix, inline_arc_coordinates,
    sketch_marker_follows, sketch_marker_offsets, sketch_marker_prefix_at,
};
use super::relation_geometry::{
    charge_circle_place, declared_entity_handle_circular_marker,
    declared_entity_handle_has_resolved_pair,
    declared_entity_handle_indexed_circle_dimension_center, declared_entity_handle_owner,
    declared_entity_handle_point_dimension_center, declared_entity_handle_point_is_declared_radial,
    declared_slot_handle_dimension_center, direct_point_dimension_center, implicit_circle_marker,
    marker_place, owned_relation_parameters, DeclaredEntityHandleOwner, RelationPointNotes,
};
use super::relation_loci::{is_circular_at, marker_transforms_by_feature, same_dimension_length};
use super::transforms::{
    dimensioned_circle_surface_transforms, dimensioned_circle_transform, sketch_frame_transforms,
    SketchFrameTransform,
};
use super::typed_relations::marker_curve_endpoint_markers;
use super::{LEGACY_EXTENDED_SKETCH_MARKER, LEGACY_SKETCH_MARKER, MINUS_TWO_QUAD};
use crate::classification::FeatureInputRelationFamily;
use crate::design_read::nodes::Node;
use crate::design_read::sketches::{
    Sketch, SketchEntity, SketchEntityUse, SketchGeometry, SketchGeometryDefinition,
};
use crate::records::operand_tag::NativeOperandTag;
use crate::records::{
    FeatureInputLane, FeatureInputOperand, FeatureInputOperandKind, FeatureInputRelationInstance,
    SketchInputEntity, SketchInputKind,
};
use cadmpeg_core::decode::id_from_index;
use cadmpeg_core::decode::View;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::Length;
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};

type LaneRecords = OnceCell<Vec<(usize, usize, bool)>>;

/// Whether the sketch has a full circle of this center and this radius.
fn draws_circle(entities: &[SketchEntity], sketch: &SketchId, center: Point2, radius: f64) -> bool {
    let center = quantize(center, QUANTUM);
    entities.iter().any(|entity| {
        entity.sketch == *sketch
            && matches!(
                entity.geometry.definition(),
                SketchGeometryDefinition::Circle { .. }
            )
            && is_circular_at(entity, center, radius)
    })
}

#[derive(Debug, Clone)]
struct DimensionedArcNative {
    center: [f64; 2],
    start: [f64; 2],
    end: [f64; 2],
    endpoints: Option<[String; 2]>,
}

#[derive(Debug, Clone)]
enum DimensionedCurveNative {
    Circle { center: [f64; 2] },
    Arc(DimensionedArcNative),
}

struct DimensionedRelationCarrier<'a> {
    marker: &'a SketchInputEntity,
    geometry: DimensionedCarrierGeometry,
    construction: Option<bool>,
    construction_read: bool,
}

enum DimensionedCarrierGeometry {
    Center([f64; 2]),
    Curve(DimensionedCurveNative),
}

impl DimensionedRelationCarrier<'_> {
    fn center(&self) -> [f64; 2] {
        match &self.geometry {
            DimensionedCarrierGeometry::Center(center) => *center,
            DimensionedCarrierGeometry::Curve(curve) => curve.center(),
        }
    }

    fn curve(&self) -> Option<&DimensionedCurveNative> {
        match &self.geometry {
            DimensionedCarrierGeometry::Center(_) => None,
            DimensionedCarrierGeometry::Curve(curve) => Some(curve),
        }
    }
}

#[cfg(test)]
fn native_dimensioned_circle_construction_state(
    lanes: &[FeatureInputLane],
    feature: &str,
    center: &SketchInputEntity,
    radius: f64,
) -> Option<bool> {
    indexed_construction_state(
        lanes,
        &vec![LaneRecords::new(); lanes.len()],
        feature,
        center,
        radius,
    )
}

fn indexed_construction_state(
    lanes: &[FeatureInputLane],
    records: &[LaneRecords],
    feature: &str,
    center: &SketchInputEntity,
    radius: f64,
) -> Option<bool> {
    let center_coordinates = radial_construction_center(feature, center, radius)?;
    let mut state = None;
    for (lane, records) in lanes.iter().zip(records) {
        if !lane.sketch_entities.iter().any(|marker| {
            marker.id() == center.id() && marker.feature_ref.as_deref() == Some(feature)
        }) {
            continue;
        }
        fold_radial_construction_state(
            &mut state,
            center_coordinates,
            radius,
            lane.sketch_entities
                .iter()
                .filter(|marker| marker.feature_ref.as_deref() == Some(feature)),
            records.get_or_init(|| radial_circle_records(&lane.native_payload)),
        )?;
    }
    state
}

fn radial_construction_center(
    feature: &str,
    center: &SketchInputEntity,
    radius: f64,
) -> Option<[f64; 2]> {
    if center.feature_ref.as_deref() != Some(feature) || !radius.is_finite() || radius <= 0.0 {
        return None;
    }
    center
        .coordinates_m
        .map(cadmpeg_ir::scalar::FiniteVector::get)
}

fn fold_radial_construction_state<'a>(
    state: &mut Option<bool>,
    [cu, cv]: [f64; 2],
    radius: f64,
    feature_markers: impl Iterator<Item = &'a SketchInputEntity>,
    records: &[(usize, usize, bool)],
) -> Option<()> {
    let mut roster = feature_markers
        .filter(|marker| marker.coordinates_m.is_some())
        .collect::<Vec<_>>();
    super::endpoints::sort_markers_by_position(&mut roster);
    for &(_, radial_index, construction) in records {
        let Some(radial) = roster.get(radial_index) else {
            continue;
        };
        let Some([ru, rv]) = radial
            .coordinates_m
            .map(cadmpeg_ir::scalar::FiniteVector::get)
        else {
            continue;
        };
        if same_dimension_length((ru - cu).hypot(rv - cv) * NATIVE_TO_IR, radius) {
            if state.is_some_and(|previous| previous != construction) {
                return None;
            }
            *state = Some(construction);
        }
    }
    Some(())
}

fn native_radial_record_for_marker(
    feature_markers: &[FeatureLaneMarkers<'_>],
    marker_id: &str,
) -> Option<(usize, bool)> {
    feature_markers.iter().find_map(|group| {
        let lane = group.lane;
        let marker = group
            .markers
            .iter()
            .find(|marker| marker.id() == marker_id)?;
        let offset = usize::try_from(marker.offset()).ok()?;
        compact_radial_circle_index(&lane.native_payload, offset)
            .or_else(|| {
                extended_terminal_repeated_radial_circle_index(&lane.native_payload, offset)
            })
            .map(|radial_index| {
                (
                    radial_index,
                    marker_profile_curve_role(&lane.native_payload, offset) == Some(2),
                )
            })
            .or_else(|| {
                let offset = usize::try_from(marker.offset()).ok()?;
                extended_radial_circle_index(&lane.native_payload, offset)
                    .map(|radial_index| (radial_index, false))
            })
    })
}

impl DimensionedCurveNative {
    fn center(&self) -> [f64; 2] {
        match self {
            Self::Circle { center } | Self::Arc(DimensionedArcNative { center, .. }) => *center,
        }
    }

    fn arc(&self) -> Option<&DimensionedArcNative> {
        match self {
            Self::Circle { .. } => None,
            Self::Arc(arc) => Some(arc),
        }
    }
}

fn unique_native_radial_witness(
    lane: &FeatureInputLane,
    center: &SketchInputEntity,
    expected_radius: f64,
) -> bool {
    let Some([cu, cv]) = center
        .coordinates_m
        .map(cadmpeg_ir::scalar::FiniteVector::get)
    else {
        return false;
    };
    let candidate_count = lane
        .sketch_entities
        .iter()
        .filter(|candidate| {
            candidate.feature_ref == center.feature_ref
                && candidate.offset() > center.offset()
                && matches!(
                    candidate.kind(),
                    SketchInputKind::Point | SketchInputKind::ConstrainedPoint
                )
        })
        .filter(|candidate| {
            let Some([ru, rv]) = candidate
                .coordinates_m
                .map(cadmpeg_ir::scalar::FiniteVector::get)
            else {
                return false;
            };
            let radius = (ru - cu).hypot(rv - cv) * NATIVE_TO_IR;
            radius.is_finite() && same_dimension_length(radius, expected_radius)
        })
        .take(2)
        .count();
    candidate_count == 1
}

fn dimensioned_arc_native_geometry(
    lanes: &[FeatureInputLane],
    marker: &SketchInputEntity,
    expected_radius: f64,
) -> Option<DimensionedCurveNative> {
    if marker.kind() != SketchInputKind::Arc {
        return None;
    }
    let mut found = None;
    for lane in lanes {
        if lane
            .sketch_entities
            .iter()
            .any(|candidate| candidate.id() == marker.id())
        {
            found = Some(lane);
            break;
        }
    }
    let lane = found?;
    let mut object_markers = Vec::new();
    let mut markers_by_id = HashMap::<&str, &SketchInputEntity>::new();
    for candidate in &lane.sketch_entities {
        object_markers.push(candidate);
        markers_by_id.insert(candidate.id(), candidate);
    }
    let endpoints = marker_curve_endpoint_markers(
        &lane.native_payload,
        marker,
        &markers_by_id,
        &object_markers,
    );
    let inline = usize::try_from(marker.offset())
        .ok()
        .and_then(|offset| inline_arc_coordinates(&lane.native_payload, offset))
        .map(|coordinates| coordinates.map(cadmpeg_ir::scalar::FiniteVector::get));
    let [center, start, end] = if let Some(coordinates) = inline {
        coordinates
    } else if let [first, second] = endpoints.as_slice() {
        match (
            marker.coordinates_m,
            first.coordinates_m,
            second.coordinates_m,
        ) {
            (Some(center), Some(start), Some(end)) => [center.get(), start.get(), end.get()],
            _ => return None,
        }
    } else {
        if unique_native_radial_witness(lane, marker, expected_radius) {
            let center = marker
                .coordinates_m
                .map(cadmpeg_ir::scalar::FiniteVector::get)?;
            return Some(DimensionedCurveNative::Circle { center });
        }
        return None;
    };
    let endpoint_pair = if let [first, second] = endpoints.as_slice() {
        let first = first.id().to_string();
        let second = second.id().to_string();
        Some([first, second])
    } else {
        None
    };
    let valid = start != end
        && common_radius([start, end], center, 0.0, same_dimension_length)
            .is_some_and(|radius| same_dimension_length(radius * NATIVE_TO_IR, expected_radius));
    valid.then_some(DimensionedCurveNative::Arc(DimensionedArcNative {
        center,
        start,
        end,
        endpoints: endpoint_pair,
    }))
}

fn unique_linked_declared_entity_handle_arc_carrier<'a>(
    lanes: &'a [FeatureInputLane],
    feature: &str,
    operand: &FeatureInputOperand,
    expected_radius: f64,
) -> Option<(&'a SketchInputEntity, DimensionedCurveNative)> {
    if !expected_radius.is_finite() || expected_radius <= 0.0 {
        return None;
    }
    let DeclaredEntityHandleOwner::Unique(lane) = declared_entity_handle_owner(lanes, operand)
    else {
        return None;
    };
    let mut unique = None;
    for handle in &lane.sketch_entities {
        if handle.feature_ref.as_deref() != Some(feature)
            || handle.offset() >= operand.offset
            || handle.coordinates_m.is_some()
            || handle.kind() != SketchInputKind::LineOrCircle
        {
            continue;
        }
        let [first, second] = handle.links() else {
            continue;
        };
        if first.entity_ref != second.entity_ref || first.local_id != second.local_id {
            continue;
        }
        let Some(arc) = lane.sketch_entities.iter().find(|candidate| {
            candidate.id() == first.entity_ref
                && candidate.feature_ref.as_deref() == Some(feature)
                && candidate.offset() < handle.offset()
                && candidate.local_id() == Some(u32::from(first.local_id))
                && candidate.coordinates_m.is_some()
                && candidate.kind() == SketchInputKind::Arc
        }) else {
            continue;
        };
        let Some(curve) = dimensioned_arc_native_geometry(lanes, arc, expected_radius) else {
            continue;
        };
        if unique.is_some() {
            return None;
        }
        unique = Some((arc, curve));
    }
    unique
}

fn unique_declared_entity_handle_circular_carrier<'a>(
    lanes: &'a [FeatureInputLane],
    feature: &str,
    operand: &FeatureInputOperand,
    expected_radius: f64,
) -> Option<(&'a SketchInputEntity, DimensionedCurveNative)> {
    if !expected_radius.is_finite() || expected_radius <= 0.0 {
        return None;
    }
    if let Some(carrier) =
        unique_linked_declared_entity_handle_arc_carrier(lanes, feature, operand, expected_radius)
    {
        return Some(carrier);
    }
    if declared_entity_handle_has_resolved_pair(lanes, feature, operand) {
        return None;
    }
    let DeclaredEntityHandleOwner::Unique(lane) = declared_entity_handle_owner(lanes, operand)
    else {
        return None;
    };
    let mut unique = None;
    for marker in &lane.sketch_entities {
        if marker.feature_ref.as_deref() != Some(feature) {
            continue;
        }
        let Some(center) = marker
            .coordinates_m
            .map(cadmpeg_ir::scalar::FiniteVector::get)
        else {
            continue;
        };
        let curve = match marker.kind() {
            SketchInputKind::Arc => {
                let Some(curve) = dimensioned_arc_native_geometry(lanes, marker, expected_radius)
                else {
                    continue;
                };
                curve
            }
            SketchInputKind::LineOrCircle => {
                if !unique_native_radial_witness(lane, marker, expected_radius) {
                    continue;
                }
                DimensionedCurveNative::Circle { center }
            }
            _ => continue,
        };
        if unique.is_some() {
            return None;
        }
        unique = Some((marker, curve));
    }
    unique
}

#[cfg(test)]
fn dimensioned_relation_carrier<'a>(
    lanes: &'a [FeatureInputLane],
    markers_by_id: &HashMap<&str, &'a SketchInputEntity>,
    feature: &str,
    operand: &FeatureInputOperand,
    radius: f64,
) -> Option<DimensionedRelationCarrier<'a>> {
    indexed_relation_carrier(
        lanes.first()?,
        lanes,
        &vec![LaneRecords::new(); lanes.len()],
        markers_by_id,
        feature,
        operand,
        radius,
    )
}

fn indexed_relation_carrier<'a>(
    lane: &'a FeatureInputLane,
    lanes: &'a [FeatureInputLane],
    records: &[LaneRecords],
    markers_by_id: &HashMap<&str, &'a SketchInputEntity>,
    feature: &str,
    operand: &FeatureInputOperand,
    radius: f64,
) -> Option<DimensionedRelationCarrier<'a>> {
    let explicit = operand
        .entity_ref
        .as_deref()
        .and_then(|id| markers_by_id.get(id).copied());
    let explicit_point_marker = explicit.is_some_and(|marker| {
        matches!(
            marker.kind(),
            SketchInputKind::Point | SketchInputKind::ConstrainedPoint
        )
    });
    if let Some((marker, center)) = declared_slot_handle_dimension_center(lanes, feature, operand) {
        let center = center
            .coordinates_m
            .map(cadmpeg_ir::scalar::FiniteVector::get)?;
        return Some(DimensionedRelationCarrier {
            marker,
            geometry: DimensionedCarrierGeometry::Center(center),
            construction: Some(true),
            construction_read: true,
        });
    }
    if operand.kind == FeatureInputOperandKind::Native(NativeOperandTag::TAG_836E) {
        let marker = declared_entity_handle_indexed_circle_dimension_center(
            lanes, feature, operand, radius,
        )?;
        let center = marker
            .coordinates_m
            .map(cadmpeg_ir::scalar::FiniteVector::get)?;
        return Some(DimensionedRelationCarrier {
            marker,
            geometry: DimensionedCarrierGeometry::Center(center),
            construction: Some(false),
            construction_read: true,
        });
    }
    if matches!(
        operand.kind,
        FeatureInputOperandKind::Native(NativeOperandTag::TAG_80D4 | NativeOperandTag::TAG_80D5)
    ) {
        let marker = declared_entity_handle_point_dimension_center(lanes, feature, operand)?;
        let center = marker
            .coordinates_m
            .map(cadmpeg_ir::scalar::FiniteVector::get)?;
        return Some(DimensionedRelationCarrier {
            marker,
            geometry: DimensionedCarrierGeometry::Center(center),
            construction: Some(false),
            construction_read: true,
        });
    }
    let explicit_circular_marker = explicit.is_some_and(|marker| {
        matches!(
            marker.kind(),
            SketchInputKind::LineOrCircle | SketchInputKind::Arc
        )
    });
    let mut explicit_current_arc_handle_point = false;
    if let Some((marker, offset)) = explicit
        .filter(|_| explicit_point_marker)
        .and_then(|marker| {
            usize::try_from(marker.offset())
                .ok()
                .map(|offset| (marker, offset))
        })
    {
        for lane in lanes {
            if lane.sketch_entities.iter().any(|candidate| {
                candidate.id() == marker.id() && candidate.feature_ref.as_deref() == Some(feature)
            }) && current_geometry_locus_arc_handle_point(&lane.native_payload, offset)
            {
                explicit_current_arc_handle_point = true;
                break;
            }
        }
    }
    let declared_owner = declared_entity_handle_owner(lanes, operand);
    let declared = declared_entity_handle_circular_marker(lanes, feature, operand, radius);
    let declared_entity_handle = !matches!(declared_owner, DeclaredEntityHandleOwner::Absent);
    let (marker, encoded_radius, fallback_curve) = if let Some((marker, radius)) = declared {
        (marker, Some(radius), None)
    } else if declared_entity_handle && explicit_current_arc_handle_point {
        let marker = explicit?;
        (marker, None, None)
    } else if declared_entity_handle && !explicit_circular_marker {
        if explicit.is_none() || explicit_point_marker {
            if let Some((marker, curve)) =
                unique_declared_entity_handle_circular_carrier(lanes, feature, operand, radius)
            {
                (marker, None, Some(curve))
            } else if matches!(operand.kind, FeatureInputOperandKind::Native(_))
                && explicit_point_marker
                && !declared_entity_handle_point_is_declared_radial(lanes, feature, operand)
            {
                let marker =
                    declared_entity_handle_point_dimension_center(lanes, feature, operand)?;
                (marker, None, None)
            } else {
                return None;
            }
        } else {
            return None;
        }
    } else {
        match explicit {
            Some(marker)
                if matches!(
                    marker.kind(),
                    SketchInputKind::Point
                        | SketchInputKind::ConstrainedPoint
                        | SketchInputKind::LineOrCircle
                        | SketchInputKind::Arc
                ) =>
            {
                (marker, None, None)
            }
            _ => {
                let (marker, radius) = implicit_circle_marker(lane, feature, operand, radius)?;
                (marker, Some(radius), None)
            }
        }
    };
    let curve = if fallback_curve.is_some() {
        fallback_curve
    } else if marker.kind() == SketchInputKind::Arc {
        dimensioned_arc_native_geometry(lanes, marker, radius)
    } else {
        None
    };
    if marker.kind() == SketchInputKind::Arc && curve.is_none() {
        return None;
    }
    if !matches!(
        marker.kind(),
        SketchInputKind::Point
            | SketchInputKind::ConstrainedPoint
            | SketchInputKind::LineOrCircle
            | SketchInputKind::Arc
    ) {
        return None;
    }
    if curve
        .as_ref()
        .and_then(DimensionedCurveNative::arc)
        .is_some_and(|arc| {
            !same_dimension_length(
                (arc.start[0] - arc.center[0]).hypot(arc.start[1] - arc.center[1]) * NATIVE_TO_IR,
                radius,
            )
        })
    {
        return None;
    }
    if encoded_radius.is_some_and(|encoded| !same_dimension_length(encoded, radius)) {
        return None;
    }
    let mut construction = indexed_construction_state(lanes, records, feature, marker, radius);
    if construction.is_none() {
        construction =
            direct_point_dimension_center(lanes, feature, operand, radius).map(|_| false);
    }
    let construction_read = construction.is_some();
    let construction = construction.or_else(|| {
        declared_entity_handle.then_some(false).or_else(|| {
            matches!(
                marker.kind(),
                SketchInputKind::LineOrCircle | SketchInputKind::Arc
            )
            .then_some(false)
        })
    });
    let geometry = match curve {
        Some(curve) => DimensionedCarrierGeometry::Curve(curve),
        None => {
            let center = marker
                .coordinates_m
                .map(cadmpeg_ir::scalar::FiniteVector::get)?;
            DimensionedCarrierGeometry::Center(center)
        }
    };
    Some(DimensionedRelationCarrier {
        marker,
        geometry,
        construction,
        construction_read,
    })
}

struct DimensionedArcGeometry {
    geometry: SketchGeometry,
    radius: f64,
    endpoint_refs: Vec<String>,
}

fn transformed_dimensioned_arc(
    transform: super::transforms::MarkerTransform,
    arc: &DimensionedArcNative,
) -> Option<DimensionedArcGeometry> {
    let geometry = (|| {
        let transform_point = |stored: [f64; 2]| transform.place_native(stored);
        let center = transform_point(arc.center)?;
        let start = transform_point(arc.start)?;
        let end = transform_point(arc.end)?;
        let radius = (start.u - center.u).hypot(start.v - center.v);
        let (geometry, reversed) = minor_arc(start, end, center, QUANTUM, same_dimension_length)?;
        Some((geometry, radius, reversed))
    })();
    let (geometry, radius, reversed) = geometry?;
    let mut endpoint_refs = Vec::new();
    if let Some(endpoints) = &arc.endpoints {
        let order = if reversed { [1, 0] } else { [0, 1] };
        for index in order {
            let text = endpoints[index].clone();
            endpoint_refs.push(text);
        }
    }
    Some(DimensionedArcGeometry {
        geometry,
        radius,
        endpoint_refs,
    })
}

pub(crate) fn project_dimensioned_sketch_geometry(
    entities: &mut Vec<SketchEntity>,
    sketches: &[crate::design_read::sketches::Sketch],
    surfaces: &[cadmpeg_ir::geometry::Surface],
    nodes: &[Node],
    parameters: &[crate::design_read::parameters::Parameter],
    lanes: &[FeatureInputLane],
) -> Result<RelationPointNotes, cadmpeg_core::CodecError> {
    let mut sketches_by_feature = HashMap::<&str, _>::new();
    for node in nodes {
        let Some(sketch) = node.sketch() else {
            continue;
        };
        let native = node.native_ref.as_str();
        sketches_by_feature.insert(native, sketch);
    }
    let ownership = owned_relation_parameters(nodes, parameters, lanes);
    let records = vec![LaneRecords::new(); lanes.len()];
    let mut parameters_by_id = HashMap::<&cadmpeg_ir::design::ids::ParameterId, _>::new();
    for parameter in parameters {
        parameters_by_id.insert(&parameter.id, parameter);
    }
    let relation_parameter = |relation: &FeatureInputRelationInstance| {
        ownership
            .get(&relation.id)?
            .as_ref()
            .and_then(|parameter| parameters_by_id.get(parameter))
            .copied()
    };
    let mut markers_by_id = HashMap::<&str, _>::new();
    for marker in lanes.iter().flat_map(|lane| &lane.sketch_entities) {
        markers_by_id.insert(marker.id(), marker);
    }
    let (marker_transforms, fitted) =
        marker_transforms_by_feature(nodes, sketches, entities, lanes);
    let frames = sketch_frame_transforms(sketches, QUANTUM);
    let mut notes = RelationPointNotes::default();
    let mut circles = HashMap::<&str, Vec<_>>::new();
    let mut carriers = Vec::new();
    let relations = lanes.iter().flat_map(|lane| {
        let relations = lane.relation_instances.iter();
        relations.map(move |relation| (lane, relation))
    });
    for (lane, relation) in relations {
        let feature = relation.feature_ref.as_str();
        if relation.family != FeatureInputRelationFamily::CircleDiameter
            || !sketches_by_feature.contains_key(feature)
        {
            continue;
        }
        let ([operand] | [_, operand]) = relation.operands.as_slice() else {
            continue;
        };
        let Some(radius) = relation_parameter(relation)
            .and_then(crate::design_read::parameters::Parameter::radius)
        else {
            continue;
        };
        let Some(carrier) = indexed_relation_carrier(
            lane,
            lanes,
            &records,
            &markers_by_id,
            feature,
            operand,
            radius,
        ) else {
            continue;
        };
        circles.entry(feature).or_default().push((
            native_cell(carrier.center()),
            GridCoordinate::new(radius, QUANTUM),
        ));
        carriers.push((lane, relation, radius, carrier));
    }
    let mut transforms = HashMap::<&str, _>::new();
    for (feature, sketch_id) in &sketches_by_feature {
        let circles = circles.get(feature).map_or(&[][..], Vec::as_slice);
        // The first transform and whether the markers or the surfaces fit it.
        let (candidates, fit) = match marker_transforms.get(*feature) {
            Some(existing) => (existing.clone(), fitted.contains(feature)),
            None => {
                let sketch = sketches.iter().find(|sketch| sketch.id == **sketch_id);
                let surfaced = sketch.map_or_else(Vec::new, |sketch| {
                    dimensioned_circle_surface_transforms(sketch, surfaces, circles, QUANTUM)
                });
                (surfaced, true)
            }
        };
        let frame = frames.get(*sketch_id).copied().flatten();
        let chosen = dimensioned_circle_transform(&candidates, circles);
        let chosen = chosen.map(|transform| (transform, fit));
        let Some(transform) = chosen.or_else(|| Some((frame?.transform(), false))) else {
            continue;
        };
        transforms.insert(*feature, transform);
    }
    for (lane, relation, radius, carrier) in carriers {
        let lane_key = lane.key();
        let (Some(sketch), Some(&(transform, fit))) = (
            sketches_by_feature.get(relation.feature_ref.as_str()),
            transforms.get(relation.feature_ref.as_str()),
        ) else {
            continue;
        };
        let Some(construction) = carrier.construction else {
            continue;
        };
        let Some(center) = transform.place_native(carrier.center()) else {
            continue;
        };
        if entities.iter().any(|entity| {
            entity.sketch == **sketch
                && entity.geometry_ref.as_deref() == Some(relation.id.as_str())
        }) {
            continue;
        }
        if carrier
            .curve()
            .and_then(DimensionedCurveNative::arc)
            .is_none()
            && draws_circle(entities, sketch, center, radius)
        {
            continue;
        }
        let Some(entity) = (if let Some(arc) = carrier.curve().and_then(DimensionedCurveNative::arc)
        {
            let Some(arc) = transformed_dimensioned_arc(transform, arc) else {
                continue;
            };
            if !same_dimension_length(arc.radius, radius) {
                continue;
            }
            let entity_text = format!(
                "sldprt:model:sketch-entity#dimension:{lane_key}:{}",
                relation.offset
            );
            let Ok(entity_id) = SketchEntityId::mint(entity_text) else {
                continue;
            };
            let Ok(sketch_id) = cadmpeg_ir::design::ids::SketchId::mint(sketch.as_str().to_owned())
            else {
                continue;
            };
            Some(
                SketchEntity::new(entity_id, sketch_id, arc.geometry)
                    .with_geometry_ref(Some(relation.id.clone()))
                    .with_endpoint_refs(arc.endpoint_refs),
            )
        } else {
            if cadmpeg_ir::scalar::Length::new(radius).is_none() {
                return Err(cadmpeg_core::CodecError::Malformed(
                    "SolidWorks projected length must be finite".into(),
                ));
            }
            let entity_text = format!(
                "sldprt:model:sketch-entity#dimension:{lane_key}:{}",
                relation.offset
            );
            marker_circle(
                entity_text,
                sketch,
                center,
                radius,
                Some(relation.id.clone()),
            )
        }) else {
            continue;
        };
        let mut entity = entity
            .with_construction(construction)
            .with_native_ref(Some(carrier.marker.id().to_string()));
        if carrier.construction_read {
            entity.read_construction(construction);
        }
        let frame = frames.get(*sketch).copied().flatten();
        let native = native_cell(carrier.center());
        let marker = carrier.marker.id();
        charge_circle_place(&mut notes, frame, sketch, marker, fit, center, native);
        entities.push(entity);
    }

    Ok(notes)
}

pub(crate) fn project_relation_point_dimensioned_circles(
    entities: &mut Vec<SketchEntity>,
    nodes: &[Node],
    parameters: &[crate::design_read::parameters::Parameter],
    lanes: &[FeatureInputLane],
) -> Result<(), cadmpeg_core::CodecError> {
    let mut sketches_by_feature = HashMap::<&str, _>::new();
    for node in nodes {
        let Some(sketch) = node.sketch() else {
            continue;
        };
        let native_ref = node.native_ref.as_str();
        sketches_by_feature.insert(native_ref, sketch);
    }
    let ownership = owned_relation_parameters(nodes, parameters, lanes);
    let records = vec![LaneRecords::new(); lanes.len()];
    let mut parameters_by_id = HashMap::<&cadmpeg_ir::design::ids::ParameterId, _>::new();
    for parameter in parameters {
        parameters_by_id.insert(&parameter.id, parameter);
    }
    let mut markers_by_id = HashMap::<&str, _>::new();
    for marker in lanes.iter().flat_map(|lane| &lane.sketch_entities) {
        markers_by_id.insert(marker.id(), marker);
    }

    for lane in lanes {
        let lane_key = lane.key();
        for relation in &lane.relation_instances {
            if relation.family != FeatureInputRelationFamily::CircleDiameter {
                continue;
            }
            let ([operand] | [_, operand]) = relation.operands.as_slice() else {
                continue;
            };
            let Some(sketch) = sketches_by_feature.get(relation.feature_ref.as_str()) else {
                continue;
            };
            let Some(parameter_id) = ownership.get(&relation.id).and_then(Option::as_ref) else {
                continue;
            };
            let Some(parameter) = parameters_by_id.get(parameter_id) else {
                continue;
            };
            let Some(radius) = parameter.radius() else {
                continue;
            };
            let marker_id = if let Some(reference) = operand.entity_ref.as_deref() {
                Some(reference)
            } else {
                implicit_circle_marker(lane, &relation.feature_ref, operand, radius)
                    .map(|(marker, _)| marker.id())
            };
            let Some(marker_id) = marker_id else {
                continue;
            };
            let Some(marker) = markers_by_id.get(marker_id).copied() else {
                continue;
            };
            if !matches!(
                marker.kind(),
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            ) {
                continue;
            }
            let centers = entities.iter().filter(|entity| {
                entity.sketch == **sketch
                    && entity.native_ref.as_deref() == Some(marker_id)
                    && matches!(
                        *entity.geometry.definition(),
                        SketchGeometryDefinition::Point { .. }
                    )
            });
            let Some(center_entity) = sole(centers) else {
                continue;
            };
            let SketchGeometryDefinition::Point { position: center } =
                *center_entity.geometry.definition()
            else {
                continue;
            };
            let mut construction = indexed_construction_state(
                lanes,
                &records,
                relation.feature_ref.as_str(),
                marker,
                radius,
            );
            if construction.is_none() {
                let explicit_center = operand.entity_ref.is_some()
                    && (declared_entity_handle_point_dimension_center(
                        lanes,
                        relation.feature_ref.as_str(),
                        operand,
                    )
                    .is_some()
                        || direct_point_dimension_center(
                            lanes,
                            relation.feature_ref.as_str(),
                            operand,
                            radius,
                        )
                        .is_some())
                    && !declared_entity_handle_point_is_declared_radial(
                        lanes,
                        relation.feature_ref.as_str(),
                        operand,
                    );
                construction = explicit_center.then_some(false);
            }
            let construction_read = construction.is_some();
            let construction =
                construction.or_else(|| lane.native_payload.is_empty().then_some(false));
            let Some(construction) = construction else {
                continue;
            };
            if draws_circle(entities, sketch, center.get(), radius) {
                continue;
            }
            let entity_id = format!(
                "sldprt:model:sketch-entity#dimension-point:{lane_key}:{}",
                relation.offset
            );
            if Length::new(radius).is_none() {
                return Err(cadmpeg_core::CodecError::Malformed(
                    "SolidWorks projected length must be finite".into(),
                ));
            }
            let Some(mut entity) = marker_circle(
                entity_id,
                sketch,
                center.get(),
                radius,
                Some(relation.id.clone()),
            ) else {
                continue;
            };
            entity = entity
                .with_construction(construction)
                .with_native_ref(Some(marker.id().to_string()));
            if construction_read {
                entity.read_construction(construction);
            }
            entities.push(entity);
        }
    }

    Ok(())
}

fn compact_radial_circle_index(payload: &[u8], offset: usize) -> Option<usize> {
    let slice = |start: usize, end: usize| {
        offset
            .checked_add(start)
            .zip(offset.checked_add(end))
            .and_then(|(s, e)| payload.get(s..e))
    };
    let marker = slice(0, LEGACY_SKETCH_MARKER.len());
    if marker != Some(LEGACY_SKETCH_MARKER) && marker != Some(LEGACY_EXTENDED_SKETCH_MARKER) {
        return None;
    }
    let head = CurveHead::at(payload, offset)?;
    let ordinary = matches!(head, CurveHead(1 | 2, Locus::Profile, 1, 1, 0x04))
        && slice(60, 64) == Some(&1u32.to_le_bytes());
    let construction = marker == Some(LEGACY_SKETCH_MARKER)
        && head == CurveHead(7, Locus::Profile, 2, 0, 0x0c)
        && slice(5, 13) == Some(&[0xff, 0xff, 0xff, 0xff, 0x04, 0x00, 0xff, 0xff])
        && slice(60, 64) == Some(&0u32.to_le_bytes())
        && slice(72, 76) == Some(&1i32.to_le_bytes())
        && slice(76, 78) == Some(&8u16.to_le_bytes())
        && slice(78, 94) == Some(&MINUS_TWO_QUAD)
        && slice(94, 96) == Some(&[0; 2])
        && sketch_marker_follows(payload, offset, 104);
    if !(ordinary || construction)
        || slice(64, 72) != Some(&(-1.0f64).to_le_bytes())
        || (ordinary && compact_indexed_curve_record_end(payload, offset).is_none())
    {
        return None;
    }
    let first = View::u16_le_at(payload, offset.checked_add(56)?)?;
    let second = View::u16_le_at(payload, offset.checked_add(58)?)?;
    (first == second).then_some(usize::from(first))
}

pub(super) fn compact_legacy_radial_circle_index(payload: &[u8], offset: usize) -> Option<usize> {
    (has_prefix(payload, offset, LEGACY_SKETCH_MARKER))
        .then(|| compact_radial_circle_index(payload, offset))
        .flatten()
}

fn radial_circle_records(payload: &[u8]) -> Vec<(usize, usize, bool)> {
    let mut records = Vec::new();
    for offset in sketch_marker_offsets(payload, 0..payload.len()) {
        let Some(radial) = compact_radial_circle_index(payload, offset)
            .or_else(|| extended_terminal_repeated_radial_circle_index(payload, offset))
        else {
            continue;
        };
        records.push((
            offset,
            radial,
            marker_profile_curve_role(payload, offset) == Some(2),
        ));
    }
    records
}

fn extended_terminal_repeated_radial_circle_index(payload: &[u8], offset: usize) -> Option<usize> {
    let slice = |start: usize, end: usize| {
        offset
            .checked_add(start)
            .zip(offset.checked_add(end))
            .and_then(|(s, e)| payload.get(s..e))
    };
    if !has_prefix(payload, offset, LEGACY_EXTENDED_SKETCH_MARKER)
        || CurveHead::at(payload, offset) != Some(CurveHead(2, Locus::Profile, 1, 1, 0x04))
        || !curve_body(payload, offset, 56, 1)
        || !matches!(ArcTail::at(payload, offset, 56), Some(ArcTail(-1, _, _)))
        || slice(56, 58) != slice(58, 60)
        || slice(56, 58) == Some(&[0; 2])
        || slice(94, 104) != Some(&[0; 10])
        || sketch_marker_prefix_at(payload, offset.checked_add(104)?)
    {
        return None;
    }
    Some(usize::from(View::u16_le_at(
        payload,
        offset.checked_add(56)?,
    )?))
}

fn terminal_repeated_radial_circle_pairs<'a>(
    radial_index: usize,
    roster: &[&'a SketchInputEntity],
    radius: f64,
) -> Option<Vec<(&'a SketchInputEntity, &'a SketchInputEntity)>> {
    if radial_index != roster.len() || radius <= 0.0 || !radius.is_finite() {
        return None;
    }
    let terminal = roster.last().copied()?;
    let mut pairs = (roster
        .iter()
        .zip(roster.iter().skip(1))
        .filter_map(|(center, radial)| {
            let center_index = center.object_index()?;
            let radial_index = radial.object_index()?;
            if center_index != radial_index.checked_add(1)? {
                return None;
            }
            let [cu, cv] = center.coordinates_m?.get();
            let [ru, rv] = radial.coordinates_m?.get();
            same_dimension_length((ru - cu).hypot(rv - cv), radius).then_some((*center, *radial))
        }))
    .collect::<Vec<_>>();
    if pairs.len() < 2 || pairs.last().map(|(_, radial)| radial.id()) != Some(terminal.id()) {
        return None;
    }
    let mut used = HashSet::new();
    for (center, radial) in &pairs {
        if !used.insert(center.id()) || !used.insert(radial.id()) {
            return None;
        }
    }
    pairs.sort_unstable_by_key(|(left, _)| left.offset());
    Some(pairs)
}

pub(super) fn extended_radial_circle_index(payload: &[u8], offset: usize) -> Option<usize> {
    let slice = |start: usize, end: usize| {
        offset
            .checked_add(start)
            .zip(offset.checked_add(end))
            .and_then(|(s, e)| payload.get(s..e))
    };
    let index = View::u16_le_at(payload, offset.checked_add(64)?)?;
    let supported = has_prefix(payload, offset, LEGACY_EXTENDED_SKETCH_MARKER)
        && CurveHead::at(payload, offset) == Some(CurveHead(2, Locus::Profile, 1, 1, 0x04))
        && wide_curve_body(payload, offset, 1)
        && slice(64, 66) == slice(66, 68)
        && slice(64, 66) != Some(&[0; 2])
        && slice(80, 84) == Some(&1u32.to_le_bytes());
    supported.then_some(usize::from(index))
}

fn reconcile_direct_circle_dimension_carriers(
    entities: &mut Vec<SketchEntity>,
    sketch: Option<&mut Sketch>,
    sketch_id: &cadmpeg_ir::design::ids::SketchId,
    feature: &str,
    inputs: &MarkerCircleInputs<'_>,
) {
    let mut replacements = HashMap::<&str, &SketchEntityId>::new();
    let mut markers_by_id = None;
    let mut typed_circles = None;
    for relation in inputs.circle_diameters(feature) {
        let ([operand] | [_, operand]) = relation.operands.as_slice() else {
            continue;
        };
        let Some(marker_id) = operand.entity_ref.as_deref() else {
            continue;
        };
        let markers_by_id = markers_by_id.get_or_insert_with(|| {
            unique_index(
                inputs
                    .markers(feature)
                    .iter()
                    .flat_map(|group| group.markers.iter().copied())
                    .map(|marker| (marker.id(), marker)),
            )
        });
        let Some(Some(marker)) = markers_by_id.get(marker_id).copied() else {
            continue;
        };
        if marker.kind() != SketchInputKind::LineOrCircle || marker.coordinates_m.is_none() {
            continue;
        }
        let typed_circles = typed_circles.get_or_insert_with(|| {
            unique_index(entities.iter().filter_map(|entity| {
                let carrier = (
                    entity.native_ref.as_deref()?,
                    entity.geometry_ref.as_deref()?,
                );
                (entity.sketch == *sketch_id
                    && matches!(
                        *entity.geometry.definition(),
                        SketchGeometryDefinition::Circle { .. }
                    ))
                .then(|| (carrier, entity.id()))
            }))
        });
        let Some(Some(typed_entity)) = typed_circles
            .get(&(marker.id(), relation.id.as_str()))
            .copied()
        else {
            continue;
        };
        replacements.insert(marker.id(), typed_entity);
    }
    if replacements.is_empty() {
        return;
    }
    let mut removed = HashMap::<SketchEntityId, SketchEntityId>::new();
    for entity in &*entities {
        if entity.sketch != *sketch_id
            || !matches!(
                *entity.geometry.definition(),
                SketchGeometryDefinition::Native { .. }
            )
        {
            continue;
        }
        let Some(replacement) = entity
            .native_ref
            .as_deref()
            .and_then(|native| replacements.get(native))
        else {
            continue;
        };
        removed.insert(
            SketchEntityId::clone(entity.id()),
            SketchEntityId::clone(replacement),
        );
    }
    if removed.is_empty() {
        return;
    }
    if let Some(sketch) = sketch {
        let mut profiles = Vec::new();
        for profile in &sketch.profiles {
            let mut present = HashSet::<&SketchEntityId>::new();
            for usage in profile {
                if removed.contains_key(&usage.entity) || present.contains(&usage.entity) {
                    continue;
                }
                present.insert(&usage.entity);
            }
            let mut updated = Vec::new();
            for usage in profile {
                let id = if let Some(replacement) = removed.get(&usage.entity) {
                    if present.contains(replacement) {
                        continue;
                    }
                    present.insert(replacement);
                    replacement
                } else {
                    &usage.entity
                };
                updated.push(SketchEntityUse {
                    entity: SketchEntityId::clone(id),
                    reversed: usage.reversed,
                });
            }
            if !updated.is_empty() {
                profiles.push(updated);
            }
        }
        let Ok(profiles) = crate::design_read::sketches::SketchProfiles::try_from(profiles) else {
            return;
        };
        sketch.profiles = profiles;
    }
    entities.retain(|entity| !removed.contains_key(entity.id()));
}

fn marker_circle_carrier_reference(lane_key: &str, offset: usize) -> String {
    format!("sldprt:feature-input:sketch-entity#{lane_key}:{offset}")
}

/// The markers that state a place, each with its coordinates.
fn placed_markers<'a>(markers: &[&'a SketchInputEntity]) -> Vec<(&'a SketchInputEntity, [f64; 2])> {
    markers
        .iter()
        .filter_map(|marker| Some((*marker, marker.coordinates_m?.get())))
        .collect()
}

fn marker_circle_one_to_one(
    markers: &[(&SketchInputEntity, [f64; 2])],
    dimensions: &[(&crate::design_read::parameters::Parameter, f64)],
    center: [f64; 2],
) -> bool {
    if markers.len() != dimensions.len() {
        return false;
    }
    let [cu, cv] = center;
    let mut used = HashSet::new();
    for (_, radius) in dimensions {
        let mut unique = None;
        for (index, (_, [ru, rv])) in markers.iter().enumerate() {
            if !same_dimension_length((ru - cu).hypot(rv - cv) * NATIVE_TO_IR, *radius) {
                continue;
            }
            if unique.is_some() {
                return false;
            }
            unique = Some(index);
        }
        let Some(index) = unique else {
            return false;
        };
        if !used.insert(index) {
            return false;
        }
    }
    used.len() == markers.len()
}

fn removed_entities(
    entities: &[SketchEntity],
    sketch_id: &SketchId,
    remove: impl Fn(&SketchEntity, &str) -> bool,
) -> HashSet<SketchEntityId> {
    entities
        .iter()
        .filter(|entity| {
            entity.sketch == *sketch_id
                && entity
                    .native_ref
                    .as_deref()
                    .is_some_and(|reference| remove(entity, reference))
        })
        .map(|entity| SketchEntityId::clone(entity.id()))
        .collect()
}

/// Take `circles` into the sketch in the place of the entities `removed`. A
/// construction circle is no profile.
fn append_marker_circles(
    entities: &mut Vec<SketchEntity>,
    sketch: &mut Sketch,
    removed: &HashSet<SketchEntityId>,
    circles: Vec<SketchEntity>,
) {
    entities.retain(|entity| !removed.contains(entity.id()));
    sketch
        .profiles
        .retain_uses(|usage| !removed.contains(&usage.entity));
    for circle in circles {
        if !circle.construction {
            sketch.profiles.push_single(SketchEntityUse {
                entity: SketchEntityId::clone(circle.id()),
                reversed: false,
            });
        }
        entities.push(circle);
    }
}

fn marker_circle(
    id: String,
    sketch: &cadmpeg_ir::design::ids::SketchId,
    center: Point2,
    radius: f64,
    geometry_ref: Option<String>,
) -> Option<SketchEntity> {
    let radius = Length::new(radius)?;
    let geometry =
        SketchGeometry::try_from(SketchGeometryDefinition::Circle { center, radius }).ok()?;
    Some(
        SketchEntity::new(SketchEntityId::mint(id).ok()?, sketch.clone(), geometry)
            .with_geometry_ref(geometry_ref),
    )
}

struct FeatureLaneMarkers<'a> {
    position: usize,
    lane: &'a FeatureInputLane,
    markers: Vec<&'a SketchInputEntity>,
}

struct MarkerCircleInputs<'a> {
    radial_dimensions: HashMap<
        &'a cadmpeg_ir::design::ids::FeatureId,
        Vec<(&'a crate::design_read::parameters::Parameter, f64)>,
    >,
    markers: HashMap<&'a str, Vec<FeatureLaneMarkers<'a>>>,
    circle_diameters: HashMap<&'a str, Vec<&'a FeatureInputRelationInstance>>,
    radial_records: Vec<Vec<(usize, usize, bool)>>,
    radial_records_by_lane: HashMap<&'a str, usize>,
}

impl<'a> MarkerCircleInputs<'a> {
    fn new(
        parameters: &'a [crate::design_read::parameters::Parameter],
        lanes: &'a [FeatureInputLane],
    ) -> Self {
        let mut radial_dimensions = HashMap::<_, Vec<_>>::new();
        for parameter in parameters {
            if let (Some(owner), Some(radius)) = (parameter.owner.as_ref(), parameter.radius()) {
                radial_dimensions
                    .entry(owner)
                    .or_default()
                    .push((parameter, radius));
            }
        }
        let mut markers = HashMap::<_, Vec<FeatureLaneMarkers<'a>>>::new();
        let mut circle_diameters = HashMap::<_, Vec<_>>::new();
        let mut radial_records = Vec::with_capacity(lanes.len());
        let mut radial_records_by_lane = HashMap::new();
        for (position, lane) in lanes.iter().enumerate() {
            for marker in &lane.sketch_entities {
                let Some(feature) = marker.feature_ref.as_deref() else {
                    continue;
                };
                let groups = markers.entry(feature).or_default();
                match groups.last_mut() {
                    Some(group) if group.position == position => group.markers.push(marker),
                    _ => groups.push(FeatureLaneMarkers {
                        position,
                        lane,
                        markers: vec![marker],
                    }),
                }
            }
            for relation in &lane.relation_instances {
                if relation.family == FeatureInputRelationFamily::CircleDiameter {
                    circle_diameters
                        .entry(relation.feature_ref.as_str())
                        .or_default()
                        .push(relation);
                }
            }
            radial_records.push(radial_circle_records(&lane.native_payload));
            radial_records_by_lane.insert(lane.id.as_str(), position);
        }
        Self {
            radial_dimensions,
            markers,
            circle_diameters,
            radial_records,
            radial_records_by_lane,
        }
    }

    fn radial_dimensions(
        &self,
        feature: &cadmpeg_ir::design::ids::FeatureId,
    ) -> &[(&'a crate::design_read::parameters::Parameter, f64)] {
        self.radial_dimensions
            .get(feature)
            .map_or(&[], Vec::as_slice)
    }

    fn markers(&self, feature: &str) -> &[FeatureLaneMarkers<'a>] {
        self.markers.get(feature).map_or(&[], Vec::as_slice)
    }

    fn circle_diameters(&self, feature: &str) -> &[&'a FeatureInputRelationInstance] {
        self.circle_diameters
            .get(feature)
            .map_or(&[], Vec::as_slice)
    }

    fn lane_radial_records(&self, lane: &str) -> &[(usize, usize, bool)] {
        self.radial_records_by_lane
            .get(lane)
            .map_or(&[], |&position| &self.radial_records[position])
    }

    fn construction_state(
        &self,
        feature: &str,
        center: &SketchInputEntity,
        radius: f64,
    ) -> Option<bool> {
        let center_coordinates = radial_construction_center(feature, center, radius)?;
        let mut state = None;
        for group in self.markers(feature) {
            if !group
                .markers
                .iter()
                .any(|marker| marker.id() == center.id())
            {
                continue;
            }
            fold_radial_construction_state(
                &mut state,
                center_coordinates,
                radius,
                group.markers.iter().copied(),
                &self.radial_records[group.position],
            )?;
        }
        state
    }
}

fn sketch_at<'s>(
    sketches: &'s mut [Sketch],
    positions: &HashMap<cadmpeg_ir::design::ids::SketchId, usize>,
    id: &cadmpeg_ir::design::ids::SketchId,
) -> Option<&'s mut Sketch> {
    sketches.get_mut(*positions.get(id)?)
}

pub(crate) fn project_marker_dimensioned_circles(
    entities: &mut Vec<SketchEntity>,
    sketches: &mut [Sketch],
    nodes: &[Node],
    parameters: &[crate::design_read::parameters::Parameter],
    lanes: &[FeatureInputLane],
) -> Result<RelationPointNotes, cadmpeg_core::CodecError> {
    let mut notes = RelationPointNotes::default();
    let (transforms, fitted) = marker_transforms_by_feature(nodes, sketches, entities, lanes);
    let inputs = MarkerCircleInputs::new(parameters, lanes);
    let frames = sketch_frame_transforms(sketches, QUANTUM);
    let mut sketch_positions = HashMap::new();
    for (position, sketch) in sketches.iter().enumerate() {
        sketch_positions
            .entry(sketch.id.clone())
            .or_insert(position);
    }
    'feature: for node in nodes {
        let Some(sketch_id) = node.sketch() else {
            continue;
        };
        let native_ref = node.native_ref.as_str();
        reconcile_direct_circle_dimension_carriers(
            entities,
            sketch_at(sketches, &sketch_positions, sketch_id),
            sketch_id,
            native_ref,
            &inputs,
        );
        let radial_dimensions = inputs.radial_dimensions(&node.id).to_vec();
        if radial_dimensions.is_empty() {
            continue;
        }
        let feature_key = node
            .id
            .as_str()
            .rsplit_once('#')
            .map_or(node.id.as_str(), |(_, key)| key);
        let feature_markers = inputs.markers(native_ref);
        // Each stream is searched by itself: two streams can hold one circle.
        let streams = feature_markers
            .iter()
            .map(|group| placed_markers(&group.markers))
            .collect::<Vec<_>>();
        let feature_transforms: &[super::transforms::MarkerTransform] =
            transforms.get(native_ref).map_or(&[], Vec::as_slice);
        let frame = frames.get(sketch_id).copied().flatten();
        let mut place = |marker: &str, native| {
            let placing = frame.map(SketchFrameTransform::transform);
            let center = marker_place(feature_transforms, placing, native)?;
            let fit = fitted.contains(native_ref);
            charge_circle_place(&mut notes, frame, sketch_id, marker, fit, center, native);
            Some(center)
        };
        let native_carriers = (entities.iter().filter(|entity| {
            entity.sketch == *sketch_id
                && matches!(
                    entity.geometry.definition(),
                    SketchGeometryDefinition::Native { .. }
                )
        }))
        .collect::<Vec<_>>();
        let has_resolved_curves = entities.iter().any(|entity| {
            entity.sketch == *sketch_id
                && matches!(
                    entity.geometry.definition(),
                    SketchGeometryDefinition::Line { .. }
                        | SketchGeometryDefinition::Arc { .. }
                        | SketchGeometryDefinition::Circle { .. }
                        | SketchGeometryDefinition::Ellipse { .. }
                        | SketchGeometryDefinition::Nurbs { .. }
                )
        });
        let circle_only_carrier = match native_carriers.as_slice() {
            [carrier] if !has_resolved_curves => {
                if let Some(reference) = carrier.native_ref.as_deref() {
                    native_radial_record_for_marker(feature_markers, reference).map(
                        |(radial_index, construction)| {
                            (carrier.id(), reference, radial_index, construction)
                        },
                    )
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some((carrier_id, carrier_ref, radial_index, carrier_construction)) =
            circle_only_carrier
        {
            let found = streams.iter().filter_map(|markers| {
                let mut roster = markers
                    .iter()
                    .copied()
                    .filter(|(marker, _)| {
                        matches!(
                            marker.kind(),
                            SketchInputKind::Point | SketchInputKind::ConstrainedPoint
                        )
                    })
                    .collect::<Vec<_>>();
                roster.sort_unstable_by(|(left, _), (right, _)| {
                    super::endpoints::marker_position_key(left)
                        .cmp(&super::endpoints::marker_position_key(right))
                });
                let center_index = roster
                    .len()
                    .checked_sub(radial_dimensions.len())?
                    .checked_sub(1)?;
                let (_, [cu, cv]) = roster[center_index];
                let next = center_index.checked_add(1)?;
                marker_circle_one_to_one(&roster[next..], &radial_dimensions, [cu, cv]).then(|| {
                    let carrier_radius = roster
                        .get(radial_index)
                        .map(|(_, [ru, rv])| (ru - cu).hypot(rv - cv) * NATIVE_TO_IR);
                    let (marker, _) = roster[center_index];
                    (native_cell([cu, cv]), carrier_radius, marker)
                })
            });
            let agreed = unanimous_by(found, |(center, radius, _), (other, other_radius, _)| {
                center == other && radius.map(f64::to_bits) == other_radius.map(f64::to_bits)
            });
            if let Some((native_center, carrier_radius, center_marker)) = agreed {
                if let Some(center) = place(center_marker.id(), native_center) {
                    let removed = removed_entities(entities, sketch_id, |entity, _| {
                        entity.id() == carrier_id
                    });
                    let circles = radial_dimensions
                        .iter()
                        .enumerate()
                        .map(|(index, &(parameter, radius))| {
                            let id = format!(
                                "sldprt:model:sketch-entity#radial-roster:{feature_key}:{index}"
                            );
                            let circle = marker_circle(
                                id,
                                sketch_id,
                                center,
                                radius,
                                parameter.native_ref.clone(),
                            )?;
                            let same_carrier = carrier_radius
                                .is_some_and(|carrier| same_dimension_length(carrier, radius));
                            Some(if same_carrier {
                                circle
                                    .with_native_ref(Some(carrier_ref.to_owned()))
                                    .with_read_construction(carrier_construction)
                            } else {
                                circle
                            })
                        })
                        .collect::<Option<Vec<_>>>();
                    if let (Some(circles), Some(sketch)) =
                        (circles, sketch_at(sketches, &sketch_positions, sketch_id))
                    {
                        append_marker_circles(entities, sketch, &removed, circles);
                    }
                    continue;
                }
            }
            continue 'feature;
        }
        let mut radial_records = Vec::new();
        let mut native_carrier_refs = None;
        for group in feature_markers {
            let lane = group.lane;
            let mut range: Option<(usize, usize)> = None;
            for marker in &group.markers {
                let offset = usize::try_from(marker.offset()).map_err(|_| {
                    cadmpeg_core::CodecError::malformed(
                        "SLDPRT sketch marker offset exceeds the address space",
                    )
                })?;
                range = Some(range.map_or((offset, offset), |(start, end)| {
                    (start.min(offset), end.max(offset))
                }));
            }
            let Some((start, end)) = range else {
                continue;
            };
            let lane_key = lane.key();
            for record in inputs.lane_radial_records(lane.id.as_str()) {
                if record.0 < start || record.0 > end {
                    continue;
                }
                let carrier_ref = marker_circle_carrier_reference(lane_key, record.0);
                let native_carrier_refs = native_carrier_refs.get_or_insert_with(|| {
                    entities
                        .iter()
                        .filter(|entity| {
                            entity.sketch == *sketch_id
                                && matches!(
                                    entity.geometry.definition(),
                                    SketchGeometryDefinition::Native { .. }
                                )
                        })
                        .filter_map(|entity| entity.native_ref.as_deref())
                        .collect::<HashSet<_>>()
                });
                if native_carrier_refs.contains(carrier_ref.as_str()) {
                    radial_records.push((group, *record));
                }
            }
        }
        let mut repeated_radial_sets = Vec::new();
        for (group, (offset, radial_index, construction)) in &radial_records {
            if *construction {
                continue;
            }
            let mut roster = group
                .markers
                .iter()
                .copied()
                .filter(|marker| marker.coordinates_m.is_some())
                .collect::<Vec<_>>();
            super::endpoints::sort_markers_by_position(&mut roster);
            for (parameter, radius) in &radial_dimensions {
                let Some(pairs) = terminal_repeated_radial_circle_pairs(
                    *radial_index,
                    &roster,
                    *radius / NATIVE_TO_IR,
                ) else {
                    continue;
                };
                repeated_radial_sets.push((*group, *offset, *parameter, *radius, pairs));
            }
        }
        if let [(group, offset, parameter, radius, pairs)] = repeated_radial_sets.as_slice() {
            let lane = group.lane;
            let circles = pairs
                .iter()
                .enumerate()
                .map(|(index, (center, _))| {
                    let native = native_cell(center.coordinates_m?.get());
                    let center = place(center.id(), native)?;
                    let lane_key = lane.key();
                    let id = format!("sldprt:model:sketch-entity#repeated-radial-circle:{lane_key}:{offset}:{index}");
                    let circle = marker_circle(
                        id,
                        sketch_id,
                        center,
                        *radius,
                        parameter.native_ref.clone(),
                    )?;
                    Some(if pairs.len().checked_sub(1) == Some(index) {
                        circle.with_native_ref(Some(marker_circle_carrier_reference(lane_key, *offset)))
                    } else {
                        circle
                    })
                })
                .collect::<Option<Vec<_>>>();
            if let (Some(circles), Some(sketch)) =
                (circles, sketch_at(sketches, &sketch_positions, sketch_id))
            {
                let lane_key = lane.key();
                let mut pair_radial_object_indices = HashSet::new();
                for (_, radial) in pairs {
                    if let Some(index) = radial.object_index() {
                        pair_radial_object_indices.insert(index);
                    }
                }
                let mut consumed_carrier_refs = HashSet::new();
                for (candidate_offset, candidate_radial_index, construction) in
                    inputs.lane_radial_records(lane.id.as_str())
                {
                    if *construction {
                        continue;
                    }
                    let candidate_offset_u64 =
                        cadmpeg_core::decode::u64_from_index(*candidate_offset);
                    if group
                        .markers
                        .iter()
                        .any(|marker| marker.offset() == candidate_offset_u64)
                        && (*candidate_offset == *offset
                            || id_from_index(*candidate_radial_index)
                                .is_some_and(|index| pair_radial_object_indices.contains(&index)))
                    {
                        let reference =
                            marker_circle_carrier_reference(lane_key, *candidate_offset);
                        consumed_carrier_refs.insert(reference);
                    }
                }
                let removed = removed_entities(entities, sketch_id, |_, reference| {
                    consumed_carrier_refs.contains(reference)
                });
                append_marker_circles(entities, sketch, &removed, circles);
                continue 'feature;
            }
        }
        if !radial_records.is_empty() {
            let radial_record_count = radial_records.len();
            let mut resolved = Vec::new();
            for (group, (offset, radial_index, construction)) in radial_records {
                let lane = group.lane;
                let mut roster = group
                    .markers
                    .iter()
                    .copied()
                    .filter(|marker| marker.coordinates_m.is_some())
                    .collect::<Vec<_>>();
                super::endpoints::sort_markers_by_position(&mut roster);
                let Some(radial) = roster.get(radial_index).copied() else {
                    continue;
                };
                let Some([ru, rv]) = radial
                    .coordinates_m
                    .map(cadmpeg_ir::scalar::FiniteVector::get)
                else {
                    continue;
                };
                let mut candidates = Vec::new();
                for (marker, [cu, cv]) in &placed_markers(&group.markers) {
                    if marker.id() == radial.id() {
                        continue;
                    }
                    let measured_radius = (ru - cu).hypot(rv - cv) * NATIVE_TO_IR;
                    let mut unique = None;
                    let mut ambiguous = false;
                    for (parameter, radius) in &radial_dimensions {
                        if !same_dimension_length(*radius, measured_radius) {
                            continue;
                        }
                        if unique.is_some() {
                            ambiguous = true;
                            break;
                        }
                        unique = Some((*parameter, *radius));
                    }
                    if ambiguous {
                        continue;
                    }
                    let Some((parameter, radius)) = unique else {
                        continue;
                    };
                    candidates.push((
                        quantize(Point2::new(*cu, *cv), QUANTUM),
                        *marker,
                        parameter,
                        radius,
                    ));
                }
                candidates.sort_unstable_by(
                    |(left_center, left_marker, _, _), (right_center, right_marker, _, _)| {
                        (*left_center, left_marker.offset())
                            .cmp(&(*right_center, right_marker.offset()))
                    },
                );
                candidates.dedup_by_key(|(center, _, _, _)| *center);
                let [(center, marker, parameter, radius)] = candidates.as_slice() else {
                    continue;
                };
                resolved.push((
                    lane,
                    offset,
                    construction,
                    *center,
                    *marker,
                    *parameter,
                    *radius,
                ));
            }
            if resolved.len() == radial_record_count {
                let circles = resolved
                    .iter()
                    .map(
                        |(lane, offset, construction, center, marker, parameter, radius)| {
                            let native_point = center.point(QUANTUM)?;
                            let native = native_cell([native_point.u, native_point.v]);
                            let center = place(marker.id(), native)?;
                            let lane_key = lane.key();
                            let id = format!(
                                "sldprt:model:sketch-entity#radial-circle:{lane_key}:{offset}"
                            );
                            let circle = marker_circle(
                                id,
                                sketch_id,
                                center,
                                *radius,
                                parameter.native_ref.clone(),
                            )?;
                            Some(
                                circle
                                    .with_read_construction(*construction)
                                    .with_native_ref(Some(marker_circle_carrier_reference(
                                        lane_key, *offset,
                                    ))),
                            )
                        },
                    )
                    .collect::<Option<Vec<_>>>();
                if let (Some(circles), Some(sketch)) =
                    (circles, sketch_at(sketches, &sketch_positions, sketch_id))
                {
                    let mut carrier_refs = HashSet::new();
                    let mut center_refs = HashSet::new();
                    for (lane, offset, _, _, marker, ..) in &resolved {
                        let lane_key = lane.key();
                        let reference = marker_circle_carrier_reference(lane_key, *offset);
                        carrier_refs.insert(reference);
                        center_refs.insert(marker.id());
                    }
                    let removed = removed_entities(entities, sketch_id, |entity, reference| {
                        carrier_refs.contains(reference)
                            || (center_refs.contains(reference)
                                && !matches!(
                                    entity.geometry.definition(),
                                    SketchGeometryDefinition::Point { .. }
                                ))
                    });
                    append_marker_circles(entities, sketch, &removed, circles);
                    continue;
                }
            }
        }
        let found = streams.iter().filter_map(|markers| {
            let centers = markers
                .iter()
                .filter(|(marker, _)| marker.kind() == SketchInputKind::LineOrCircle);
            let (center_marker, [cu, cv]) = *sole(centers)?;
            let radial = markers
                .iter()
                .copied()
                .filter(|(marker, _)| {
                    matches!(
                        marker.kind(),
                        SketchInputKind::Point | SketchInputKind::ConstrainedPoint
                    )
                })
                .collect::<Vec<_>>();
            marker_circle_one_to_one(&radial, &radial_dimensions, [cu, cv])
                .then(|| (center_marker, native_cell([cu, cv])))
        });
        let same_center =
            |(_, center): &(_, GridPoint), (_, other): &(_, GridPoint)| center == other;
        let Some((center_marker, native_center)) = unanimous_by(found, same_center) else {
            continue;
        };
        let Some(center) = place(center_marker.id(), native_center) else {
            continue;
        };
        let Some(sketch) = sketch_at(sketches, &sketch_positions, sketch_id) else {
            continue;
        };
        for (parameter, radius) in radial_dimensions {
            let Some(construction) = inputs.construction_state(native_ref, center_marker, radius)
            else {
                continue;
            };
            if draws_circle(entities, sketch_id, center, radius) {
                continue;
            }
            let id_text = format!(
                "sldprt:model:sketch-entity#marker-circle:{feature_key}:{}",
                parameter.ordinal
            );
            let circle = marker_circle(
                id_text,
                sketch_id,
                center,
                radius,
                parameter.native_ref.clone(),
            )
            .map(|circle| circle.with_read_construction(construction));
            append_marker_circles(
                entities,
                sketch,
                &HashSet::new(),
                circle.into_iter().collect(),
            );
        }
    }

    Ok(notes)
}

#[cfg(test)]
mod dimensions_tests;
