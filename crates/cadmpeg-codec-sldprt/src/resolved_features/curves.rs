//! Marker arc, circle and rectangle profile resolution.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::compact_reference_planes::principal_sketch_frame;
use super::curve_cells::{
    curve_body, identity, marker_locus, wide_curve_body, ArcTail, CurveHead, Locus,
};
use super::datums::{offset_frame, place_chains};
use super::endpoints::{
    arc_from, common_radius, compact_legacy_code_one_line_endpoint_indices,
    compact_legacy_curve_endpoint_indices, distinct_one_based_u16_endpoint_pair,
    distinct_u16_endpoints, marker_profile_curve_role, minor_arc, minor_arc_geometry,
    one_based_u16_endpoint_pair, same_relative_radius, unique_arc_center_marker,
    wide_indexed_curve_endpoint_indices,
};
use super::grid::{native_cell, QUANTUM};
use super::markers::{
    compact_legacy_marker_body, has_prefix, marker_head, marker_native_code, sketch_marker_follows,
    sketch_marker_prefix_at,
};
use super::reference_geometry::reference_plane_frame_key;
use super::relation_loci::same_dimension_length;
use super::scalars::FeatureObjectNames;
use super::{LEGACY_EXTENDED_SKETCH_MARKER, LEGACY_SKETCH_MARKER, SKETCH_MARKER};
use crate::design_read::nodes::{Node, Plane, PlaneReference, Role};
use crate::design_read::sketches::{
    SketchEntity, SketchEntityUse, SketchGeometry, SketchGeometryDefinition,
};
use crate::records::ObjectId;
use crate::records::{FeatureInputLane, SketchInputEntity, SketchInputKind};
use crate::sole::{same_ends, sole};
use cadmpeg_core::decode::{bounded_len, DecodeContext, ResourceLimit, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::{FeatureId, SketchEntityId, SketchId};
use cadmpeg_ir::design::regions::chains::{bounds_area, chains, Chain, Link};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::planar::circle;
use cadmpeg_ir::scalar::{Angle, FinitePoint2, Length};
use std::borrow::Borrow;
use std::collections::{BTreeSet, HashMap, HashSet};

const EPS_CURVE_GEOMETRY: f64 = 1.0e-9;

#[derive(Clone, Copy, Debug)]
struct CircularArcWitness<'a> {
    index: usize,
    sketch: &'a SketchId,
    endpoints: [&'a str; 2],
    center: Point2,
    radius: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum SketchPlaneUAxisSource {
    Native,
    ConstructedMidPlane,
    ResolvedSupportPlane,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SketchPlaneFrame {
    pub(super) origin: Point3,
    pub(super) normal: Vector3,
    pub(super) u_axis: Vector3,
    pub(super) u_axis_source: SketchPlaneUAxisSource,
    pub(super) principal: Option<crate::classification::PrincipalPlane>,
}

impl SketchPlaneFrame {
    pub(crate) fn principal(plane: crate::classification::PrincipalPlane) -> Self {
        let (origin, normal, u_axis) = principal_sketch_frame(plane);
        Self {
            origin,
            normal,
            u_axis,
            u_axis_source: SketchPlaneUAxisSource::Native,
            principal: Some(plane),
        }
    }

    pub(super) fn from_frame(
        (origin, normal, u_axis): (Point3, Vector3, Vector3),
        u_axis_source: SketchPlaneUAxisSource,
    ) -> Self {
        Self {
            origin,
            normal,
            u_axis,
            u_axis_source,
            principal: None,
        }
    }

    pub(crate) fn as_tuple(self) -> (Point3, Vector3, Vector3) {
        (self.origin, self.normal, self.u_axis)
    }
}

fn current_linked_semicircle_record(payload: &[u8], offset: usize) -> bool {
    has_prefix(payload, offset, SKETCH_MARKER)
        && CurveHead::at(payload, offset) == Some(CurveHead(2, Locus::Geometry, 1, 1, 0x04))
        && wide_curve_body(payload, offset, 1)
        && matches!(ArcTail::at(payload, offset, 64), Some(ArcTail(1, _, 0)))
        && offset
            .checked_add(64)
            .zip(offset.checked_add(66))
            .and_then(|(s, e)| payload.get(s..e))
            != offset
                .checked_add(66)
                .zip(offset.checked_add(68))
                .and_then(|(s, e)| payload.get(s..e))
}

pub(super) fn resolve_two_center_semicircle_profile(
    payload: &[u8],
    markers: &[&SketchInputEntity],
    entities: &mut Vec<SketchEntity>,
    tolerance: f64,
) {
    fn order_endpoints(
        center: Point2,
        refs: [&str; 2],
        endpoints: [Point2; 2],
        perpendicular: Point2,
    ) -> ([&str; 2], [Point2; 2]) {
        let signed = endpoints.map(|point| {
            (
                (point.u - center.u) * perpendicular.u + (point.v - center.v) * perpendicular.v,
                point,
            )
        });
        if signed[0].0 > signed[1].0 {
            ([refs[0], refs[1]], [signed[0].1, signed[1].1])
        } else {
            ([refs[1], refs[0]], [signed[1].1, signed[0].1])
        }
    }

    let mut records = Vec::new();
    for marker in markers {
        if usize::try_from(marker.offset())
            .ok()
            .is_some_and(|offset| current_linked_semicircle_record(payload, offset))
        {
            records.push(*marker);
        }
    }
    let [first_record, second_record] = records.as_slice() else {
        return;
    };
    let record_refs = [first_record.id(), second_record.id()];
    let mut curve_entities = Vec::new();
    for entity in entities.iter() {
        if matches!(
            *entity.geometry.definition(),
            SketchGeometryDefinition::Line { .. }
                | SketchGeometryDefinition::Arc { .. }
                | SketchGeometryDefinition::Circle { .. }
                | SketchGeometryDefinition::Ellipse { .. }
                | SketchGeometryDefinition::Nurbs { .. }
                | SketchGeometryDefinition::Native { .. }
        ) {
            curve_entities.push(entity);
        }
    }
    if curve_entities.len() != 2
        || curve_entities.iter().any(|entity| {
            !entity
                .native_ref
                .as_deref()
                .is_some_and(|id| record_refs.contains(&id))
        })
    {
        return;
    }
    let mut points = Vec::new();
    for entity in entities.iter() {
        let SketchGeometryDefinition::Point { position } = *entity.geometry.definition() else {
            continue;
        };
        let Some(native_ref) = entity.native_ref.as_deref() else {
            continue;
        };
        points.push((native_ref.to_owned(), position.get()));
    }
    if points.len() != 6 {
        return;
    }
    let points = points.as_slice();
    let mut centers = Vec::new();
    for (center_index, (center_ref, center)) in points.iter().enumerate() {
        let pairs = points
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != center_index)
            .flat_map(|(first_index, first)| {
                first_index
                    .checked_add(1)
                    .into_iter()
                    .flat_map(move |start_second| {
                        points
                            .iter()
                            .enumerate()
                            .skip(start_second)
                            .filter(move |(second_index, _)| *second_index != center_index)
                            .filter_map(move |(_, second)| {
                                let midpoint = Point2::new(
                                    (first.1.u + second.1.u) * 0.5,
                                    (first.1.v + second.1.v) * 0.5,
                                );
                                let ends = [first.1, second.1].map(<[f64; 2]>::from);
                                let radius = common_radius(
                                    ends,
                                    (*center).into(),
                                    tolerance,
                                    same_dimension_length,
                                )?;
                                (same_dimension_length(midpoint.u, center.u)
                                    && same_dimension_length(midpoint.v, center.v))
                                .then_some((
                                    [first.0.as_str(), second.0.as_str()],
                                    [first.1, second.1],
                                    radius,
                                ))
                            })
                    })
            });
        let Some((endpoint_refs, endpoints, radius)) = sole(pairs) else {
            continue;
        };
        let Some(record) = sole(records.iter().copied().filter(|record| {
            record
                .links()
                .iter()
                .any(|link| link.entity_ref.as_str() == center_ref.as_str())
        })) else {
            continue;
        };
        centers.push((
            record.id(),
            center_ref.as_str(),
            *center,
            endpoint_refs,
            endpoints,
            radius,
        ));
    }
    let [first, second] = centers.as_slice() else {
        return;
    };
    if first.0 == second.0 || !same_dimension_length(first.5, second.5) {
        return;
    }
    let center_delta = Point2::new(second.2.u - first.2.u, second.2.v - first.2.v);
    let center_distance = center_delta.u.hypot(center_delta.v);
    if center_distance <= tolerance {
        return;
    }
    let direction = Point2::new(
        center_delta.u / center_distance,
        center_delta.v / center_distance,
    );
    let perpendicular = Point2::new(-direction.v, direction.u);
    let first_radial = Point2::new(first.4[0].u - first.2.u, first.4[0].v - first.2.v);
    let second_radial = Point2::new(second.4[0].u - second.2.u, second.4[0].v - second.2.v);
    if (first_radial.u * direction.u + first_radial.v * direction.v).abs() > tolerance
        || (second_radial.u * direction.u + second_radial.v * direction.v).abs() > tolerance
    {
        return;
    }
    let (first_refs, first_endpoints) = order_endpoints(first.2, first.3, first.4, perpendicular);
    let (second_refs, second_endpoints) =
        order_endpoints(second.2, second.3, second.4, perpendicular);
    let arc = |center: Point2,
               radius: f64,
               refs: &[&str; 2],
               endpoints: [Point2; 2],
               reverse: bool|
     -> Option<_> {
        let (start_ref, end_ref, start, end) = if reverse {
            (&refs[1], &refs[0], endpoints[1], endpoints[0])
        } else {
            (&refs[0], &refs[1], endpoints[0], endpoints[1])
        };
        let radius = Length::new(radius)?;
        let start_raw = (start.v - center.v).atan2(start.u - center.u);
        let end_raw = (end.v - center.v).atan2(end.u - center.u);
        let sweep = f64::rem_euclid(end_raw - start_raw, std::f64::consts::TAU);
        if sweep <= 0.0 {
            return None;
        }
        let start_angle = Angle::new(start_raw)?;
        let end_angle = Angle::new(start_raw + sweep)?;
        let Ok(geometry) = SketchGeometry::try_from(SketchGeometryDefinition::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        }) else {
            return None;
        };
        let endpoint_refs = vec![(*start_ref).to_owned(), (*end_ref).to_owned()];
        Some((geometry, endpoint_refs))
    };
    let Some((first_geometry, first_endpoint_refs)) =
        arc(first.2, first.5, &first_refs, first_endpoints, false)
    else {
        return;
    };
    let Some((second_geometry, second_endpoint_refs)) =
        arc(second.2, second.5, &second_refs, second_endpoints, true)
    else {
        return;
    };

    let Some(first_entity) = entities
        .iter_mut()
        .find(|entity| entity.native_ref.as_deref() == Some(first.0))
    else {
        return;
    };
    first_entity.construction = false;
    first_entity.endpoint_refs = first_endpoint_refs;
    first_entity.geometry = first_geometry;
    let sketch = first_entity.sketch.clone();
    let Some(second_entity) = entities
        .iter_mut()
        .find(|entity| entity.native_ref.as_deref() == Some(second.0))
    else {
        return;
    };
    second_entity.construction = false;
    second_entity.endpoint_refs = second_endpoint_refs;
    second_entity.geometry = second_geometry;
    let sketch_key = sketch
        .as_str()
        .rsplit_once('#')
        .map_or(sketch.as_str(), |(_, key)| key);
    for (index, (start_ref, end_ref, start, end)) in [
        (
            &first_refs[0],
            &second_refs[0],
            first_endpoints[0],
            second_endpoints[0],
        ),
        (
            &first_refs[1],
            &second_refs[1],
            first_endpoints[1],
            second_endpoints[1],
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let id_text = format!("sldprt:model:sketch-entity#linked-semicircle:{sketch_key}:{index}");
        let Ok(id) = SketchEntityId::mint(id_text) else {
            continue;
        };
        let Ok(geometry) = SketchGeometry::try_from(SketchGeometryDefinition::Line { start, end })
        else {
            continue;
        };
        let endpoint_refs = vec![(*start_ref).to_owned(), (*end_ref).to_owned()];
        entities.push(
            SketchEntity::new(id, sketch.clone(), geometry).with_endpoint_refs(endpoint_refs),
        );
    }
}

pub(super) fn compact_bounded_curve_tangent(payload: &[u8], offset: usize) -> Option<[f64; 2]> {
    let record_size = if wide_indexed_curve_endpoint_indices(payload, offset).is_some() {
        if sketch_marker_prefix_at(payload, offset.checked_add(92)?) {
            92
        } else if sketch_marker_prefix_at(payload, offset.checked_add(112)?) {
            112
        } else {
            return None;
        }
    } else {
        84
    };
    let detail = offset.checked_add(record_size)?;
    let slice = |base: usize, start: usize, end: usize| {
        base.checked_add(start)
            .zip(base.checked_add(end))
            .and_then(|(s, e)| payload.get(s..e))
    };
    if !super::markers::has_sketch_marker_head(payload, detail)
        || slice(detail, 5, 13) != Some(&[0xff, 0xff, 0xff, 0xff, 0x04, 0x00, 0xff, 0xff])
        || slice(detail, 23, 27) != slice(offset, 23, 27)
        || marker_profile_curve_role(payload, detail) != Some(2)
        || slice(detail, 31, 35) != Some(&super::markers::NEG_ONE_F32)
        || slice(detail, 35, 39) != Some(&[0x00, 0x00, 0x0c, 0x00])
        || View::f64_le_at(payload, detail.checked_add(48)?)? != 1.0
    {
        return None;
    }
    let u = View::f64_le_at(payload, detail.checked_add(64)?)?;
    let v = View::f64_le_at(payload, detail.checked_add(72)?)?;
    (u.is_finite() && v.is_finite() && Vector3::new(u, v, 0.0).is_unit_within(EPS_CURVE_GEOMETRY))
        .then_some([u, v])
}

pub(super) fn tangent_bounded_curve(
    start: Point2,
    end: Point2,
    tangent: [f64; 2],
    tolerance: f64,
) -> Option<SketchGeometry> {
    let tangent_length = tangent[0].hypot(tangent[1]);
    if !tangent_length.is_finite() || tangent_length <= tolerance {
        return None;
    }
    let tangent = [tangent[0] / tangent_length, tangent[1] / tangent_length];
    let chord = [end.u - start.u, end.v - start.v];
    let chord_length = chord[0].hypot(chord[1]);
    if !chord_length.is_finite() || chord_length <= tolerance {
        return None;
    }
    let cross = tangent[0] * chord[1] - tangent[1] * chord[0];
    if cross.abs() <= tolerance * chord_length {
        return SketchGeometry::try_from(SketchGeometryDefinition::Line { start, end }).ok();
    }
    let normal = [-tangent[1], tangent[0]];
    let denominator = 2.0 * (chord[0] * normal[0] + chord[1] * normal[1]);
    if !denominator.is_finite() || denominator.abs() <= tolerance {
        return None;
    }
    let scale = (chord[0] * chord[0] + chord[1] * chord[1]) / denominator;
    let center = Point2::new(start.u + normal[0] * scale, start.v + normal[1] * scale);
    minor_arc(start, end, center, tolerance, same_dimension_length).map(|(geometry, _)| geometry)
}

pub(super) fn slot_curve_and_center_indices(
    payload: &[u8],
    offset: usize,
) -> Option<([usize; 4], [usize; 2])> {
    const SLOT_DECLARATION: &[u8] = b"\xff\xff\x01\x00\x08\x00sgSlot_c\0\0\0\0\x01\0\0\0";
    let layout = slot_curve_reference_cells(payload, offset)?;
    let declared = if payload.get(offset.checked_sub(SLOT_DECLARATION.len())?..offset)
        == Some(SLOT_DECLARATION)
    {
        true
    } else if let Some(stride) = layout.continuation_stride {
        let mut cursor = offset;
        loop {
            cursor = cursor.checked_sub(stride)?;
            if payload.get(cursor.checked_sub(SLOT_DECLARATION.len())?..cursor)
                == Some(SLOT_DECLARATION)
            {
                break true;
            }
            if slot_curve_reference_cells(payload, cursor)
                .is_none_or(|candidate| candidate.continuation_stride != Some(stride))
            {
                break false;
            }
        }
    } else {
        false
    };
    if !declared {
        return None;
    }
    Some((
        [
            layout.indices[0],
            layout.indices[1],
            layout.indices[2],
            layout.indices[3],
        ],
        [layout.indices[4], layout.indices[5]],
    ))
}

struct SlotReferenceLayout {
    indices: [usize; 6],
    continuation_stride: Option<usize>,
}

fn slot_curve_reference_cells(payload: &[u8], offset: usize) -> Option<SlotReferenceLayout> {
    if marker_native_code(payload, offset).is_none()
        || !matches!(
            CurveHead::at(payload, offset),
            Some(CurveHead(_, Locus::Geometry, 1, _, 0x04))
        )
    {
        return None;
    }
    let layouts = match offset
        .checked_add(SKETCH_MARKER.len())
        .and_then(|end| payload.get(offset..end))
    {
        Some(prefix) if prefix == SKETCH_MARKER => vec![(72, 12, None)],
        Some(prefix) if prefix == LEGACY_SKETCH_MARKER => {
            vec![(64, 8, Some(126))]
        }
        Some(prefix) if prefix == LEGACY_EXTENDED_SKETCH_MARKER => {
            vec![(64, 8, Some(126)), (64, 12, None)]
        }
        _ => return None,
    };
    layouts
        .into_iter()
        .find_map(|(cells_offset, cell_size, continuation_stride)| {
            let cells: [(u16, usize); 6] = (0_usize..6)
                .map(|index| {
                    let start = offset
                        .checked_add(cells_offset)?
                        .checked_add(index.checked_mul(cell_size)?)?;
                    let cell = payload.get(start..start.checked_add(cell_size)?)?;
                    (cell[4..8] == [0xff; 4]
                        && (cell_size == 8 || cell.get(8..12) == Some(&[0; 4])))
                    .then_some((
                        View::u16_le_at(cell, 0)?,
                        usize::from(View::u16_le_at(cell, 2)?),
                    ))
                })
                .collect::<Option<Vec<_>>>()?
                .try_into()
                .ok()?;
            let component_tag = cells[0].0;
            (component_tag != 0
                && cells[1].0 != 0
                && cells[1].0 != component_tag
                && cells[2].0 == component_tag
                && cells[3].0 == component_tag
                && cells[4].0 != 0
                && cells[4].0 != component_tag
                && cells[4].0 != cells[1].0
                && cells[5].0 == cells[4].0)
                .then_some(SlotReferenceLayout {
                    indices: cells.map(|(_, index)| index),
                    continuation_stride,
                })
        })
}

pub(super) fn resolve_slot_marker_arcs(
    payload: &[u8],
    markers: &[&SketchInputEntity],
    entities: &mut [SketchEntity],
    tolerance: f64,
) {
    let Some((curve_indices, center_indices)) = markers.iter().find_map(|marker| {
        let offset = usize::try_from(marker.offset()).ok()?;
        slot_curve_and_center_indices(payload, offset)
    }) else {
        return;
    };
    let mut curves = Vec::new();
    for marker in markers {
        if marker.coordinates_m.is_none()
            && matches!(
                marker.kind(),
                SketchInputKind::LineOrCircle | SketchInputKind::Arc
            )
        {
            curves.push(*marker);
        }
    }
    super::endpoints::sort_markers_by_position(&mut curves);
    if curves.len() != 4 {
        return;
    }
    let [Some(first), Some(second), Some(third), Some(fourth)] =
        curve_indices.map(|index| curves.get(index).copied())
    else {
        return;
    };
    let cycle = [first, second, third, fourth];
    if cycle.iter().enumerate().any(|(index, marker)| {
        index
            .checked_add(1)
            .is_some_and(|start| cycle[start..].iter().any(|other| marker.id() == other.id()))
    }) {
        return;
    }
    let mut points = Vec::new();
    for marker in markers {
        if marker.coordinates_m.is_some()
            && matches!(
                marker.kind(),
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            )
        {
            points.push(*marker);
        }
    }
    super::endpoints::sort_markers_by_position(&mut points);
    let [Some(first_center), Some(second_center)] =
        center_indices.map(|index| points.get(index).map(|point| point.id()))
    else {
        return;
    };
    let center_refs = [first_center, second_center];
    if center_refs[0] == center_refs[1] {
        return;
    }
    let [Some(first), Some(second), Some(third), Some(fourth)] = cycle.map(|marker| {
        entities
            .iter()
            .rposition(|entity| entity.native_ref.as_deref() == Some(marker.id()))
    }) else {
        return;
    };
    let cycle_entities = [first, second, third, fourth];
    let native_arcs = cycle_entities.iter().filter(|index| {
        matches!((
            entities[**index].geometry).definition(),
            SketchGeometryDefinition::Native { ref native_kind }
                if native_kind == "sldprt:marker-geometry:2"
        )
    });
    let resolved_arcs = cycle_entities.iter().filter(|index| {
        matches!(
            (entities[**index].geometry).definition(),
            SketchGeometryDefinition::Arc { .. }
        )
    });
    let lines = cycle_entities
        .iter()
        .copied()
        .filter(|index| {
            matches!(
                (entities[*index].geometry).definition(),
                SketchGeometryDefinition::Line { .. }
            )
        })
        .count();
    let (Some(target), Some(resolved_arc)) = (sole(native_arcs), sole(resolved_arcs)) else {
        return;
    };
    if lines != 2 {
        return;
    }
    let Some(target_position) = cycle_entities
        .iter()
        .position(|candidate| candidate == target)
    else {
        return;
    };
    let Some(resolved_position) = cycle_entities
        .iter()
        .position(|candidate| candidate == resolved_arc)
    else {
        return;
    };
    if target_position
        .checked_add(2)
        .is_none_or(|pos| pos % 4 != resolved_position)
    {
        return;
    }
    let endpoint_refs = |index: usize| {
        let refs = entities[index].endpoint_refs.as_slice();
        let [first, second] = refs else {
            return None;
        };
        Some([first.as_str(), second.as_str()])
    };
    let endpoint_not_shared = |entity: usize, other: usize| {
        let entity = endpoint_refs(entity)?;
        let other = endpoint_refs(other)?;
        sole(
            entity
                .into_iter()
                .filter(|endpoint| !other.contains(endpoint)),
        )
    };
    let cycle_at = |delta: usize| -> Option<usize> {
        Some(cycle_entities[target_position.checked_add(delta)? % 4])
    };
    let (Some(previous), Some(previous_other), Some(next), Some(next_other)) =
        (cycle_at(3), cycle_at(2), cycle_at(1), cycle_at(2))
    else {
        return;
    };
    let Some(start_ref) = endpoint_not_shared(previous, previous_other) else {
        return;
    };
    let Some(end_ref) = endpoint_not_shared(next, next_other) else {
        return;
    };
    if start_ref == end_ref {
        return;
    }
    let point_position = |reference: &str| {
        entities.iter().rev().find_map(|entity| {
            if entity.native_ref.as_deref() != Some(reference) {
                return None;
            }
            match *entity.geometry.definition() {
                SketchGeometryDefinition::Point { position } => Some(position.get()),
                _ => None,
            }
        })
    };
    let (Some(start), Some(end)) = (point_position(start_ref), point_position(end_ref)) else {
        return;
    };
    let [Some(first_center), Some(second_center)] = center_refs.map(point_position) else {
        return;
    };
    let centers = [first_center, second_center];
    let SketchGeometryDefinition::Arc { center: used, .. } =
        *(entities[*resolved_arc].geometry).definition()
    else {
        return;
    };
    let Some(center) = sole(centers.into_iter().filter(|center| {
        !same_dimension_length(center.u, used.u) || !same_dimension_length(center.v, used.v)
    })) else {
        return;
    };
    let away = (end.u - start.u) * (used.v - start.v) - (end.v - start.v) * (used.u - start.u);
    let same_radius = same_relative_radius(tolerance);
    let Some((geometry, _)) = arc_from(start, end, center, tolerance, same_radius, |_| away > 0.0)
    else {
        return;
    };
    let endpoint_refs = vec![start_ref.to_owned(), end_ref.to_owned()];
    entities[*target].endpoint_refs = endpoint_refs;
    entities[*target].geometry = geometry;
}

struct EndpointCurves<'a> {
    lines: HashMap<&'a str, Vec<usize>>,
    witnesses: Vec<CircularArcWitness<'a>>,
    witnesses_by_endpoint: HashMap<&'a str, Vec<usize>>,
}

impl<'a> EndpointCurves<'a> {
    fn new(entities: &'a [SketchEntity]) -> Self {
        let mut curves = Self {
            lines: HashMap::new(),
            witnesses: Vec::new(),
            witnesses_by_endpoint: HashMap::new(),
        };
        for (index, entity) in entities.iter().enumerate() {
            let [start, end] = entity.endpoint_refs.as_slice() else {
                continue;
            };
            if entity.construction {
                continue;
            }
            match *entity.geometry.definition() {
                SketchGeometryDefinition::Line { .. } => {
                    for endpoint in [start, end] {
                        curves
                            .lines
                            .entry(endpoint.as_str())
                            .or_default()
                            .push(index);
                    }
                }
                SketchGeometryDefinition::Arc { center, radius, .. } => {
                    for endpoint in [start, end] {
                        curves
                            .witnesses_by_endpoint
                            .entry(endpoint.as_str())
                            .or_default()
                            .push(curves.witnesses.len());
                    }
                    curves.witnesses.push(CircularArcWitness {
                        index,
                        sketch: &entity.sketch,
                        endpoints: [start.as_str(), end.as_str()],
                        center: center.get(),
                        radius: radius.get(),
                    });
                }
                _ => {}
            }
        }
        curves
    }

    fn lines_at(&self, endpoints: [&str; 2]) -> BTreeSet<usize> {
        endpoints
            .iter()
            .filter_map(|endpoint| self.lines.get(endpoint))
            .flatten()
            .copied()
            .collect()
    }

    fn witnesses_along(
        &self,
        lines: &BTreeSet<usize>,
        entities: &[SketchEntity],
    ) -> Vec<&CircularArcWitness<'a>> {
        lines
            .iter()
            .flat_map(|line| &entities[*line].endpoint_refs)
            .filter_map(|endpoint| self.witnesses_by_endpoint.get(endpoint.as_str()))
            .flatten()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(|position| &self.witnesses[position])
            .collect()
    }
}

fn closed_cycle_marker_arc_geometry(
    target_index: usize,
    target: &SketchEntity,
    entities: &[SketchEntity],
    point_by_ref: &HashMap<&str, Point2>,
    curves: &EndpointCurves<'_>,
    tolerance: f64,
) -> Option<SketchGeometry> {
    if !matches!((
        target.geometry).definition(),
        SketchGeometryDefinition::Native { ref native_kind }
            if native_kind == "sldprt:marker-geometry:2"
    ) || target.construction
        || target.endpoint_refs.len() != 2
    {
        return None;
    }
    let [target_start, target_end] = target.endpoint_refs.as_slice() else {
        return None;
    };
    let target_endpoints = [target_start.as_str(), target_end.as_str()];
    let (Some(target_start_point), Some(target_end_point)) = (
        point_by_ref.get(target_start.as_str()),
        point_by_ref.get(target_end.as_str()),
    ) else {
        return None;
    };
    let target_lines = curves.lines_at(target_endpoints);
    let witnesses = curves.witnesses_along(&target_lines, entities);
    sole(witnesses.into_iter().filter_map(|witness| {
        if witness.index == target_index
            || witness.sketch != &target.sketch
            || !witness.radius.is_finite()
            || witness.radius <= 0.0
        {
            return None;
        }
        let [witness_start, witness_end] = &witness.endpoints;
        let witness_endpoints = [*witness_start, *witness_end];
        if target_endpoints
            .iter()
            .any(|endpoint| witness_endpoints.contains(endpoint))
        {
            return None;
        }
        let (Some(witness_start_point), Some(witness_end_point)) = (
            point_by_ref.get(*witness_start),
            point_by_ref.get(*witness_end),
        ) else {
            return None;
        };
        let on_witness_circle = |point: Point2| {
            same_dimension_length(
                (point.u - witness.center.u).hypot(point.v - witness.center.v),
                witness.radius,
            )
        };
        if !on_witness_circle(*witness_start_point)
            || !on_witness_circle(*witness_end_point)
            || !on_witness_circle(*target_start_point)
            || !on_witness_circle(*target_end_point)
        {
            return None;
        }
        let mut connecting_lines =
            target_lines
                .iter()
                .map(|line| &entities[*line])
                .filter(|entity| {
                    entity.sketch == target.sketch
                        && entity
                            .endpoint_refs
                            .iter()
                            .any(|endpoint| witness_endpoints.contains(&endpoint.as_str()))
                        && match (
                            entity.endpoint_refs.as_slice(),
                            entity.geometry.definition(),
                        ) {
                            (
                                [first_ref, second_ref],
                                SketchGeometryDefinition::Line { start, end },
                            ) => {
                                let (Some(first), Some(second)) = (
                                    point_by_ref.get(first_ref.as_str()),
                                    point_by_ref.get(second_ref.as_str()),
                                ) else {
                                    return false;
                                };
                                same_ends([start, end], [first, second], |a, b| {
                                    same_dimension_length(a.u, b.u)
                                        && same_dimension_length(a.v, b.v)
                                })
                            }
                            _ => false,
                        }
                });
        let (Some(first_line), Some(second_line), None) = (
            connecting_lines.next(),
            connecting_lines.next(),
            connecting_lines.next(),
        ) else {
            return None;
        };
        let connecting_lines = [first_line, second_line];
        if connecting_lines.iter().any(|line| {
            let [first, second] = line.endpoint_refs.as_slice() else {
                return true;
            };
            first == second
                || (target_endpoints.contains(&first.as_str())
                    && target_endpoints.contains(&second.as_str()))
                || (witness_endpoints.contains(&first.as_str())
                    && witness_endpoints.contains(&second.as_str()))
        }) {
            return None;
        }
        let both_connected = |endpoints: [&str; 2]| {
            endpoints.iter().all(|endpoint| {
                connecting_lines.iter().any(|line| {
                    line.endpoint_refs
                        .iter()
                        .any(|reference| reference.as_str() == *endpoint)
                })
            })
        };
        if target_endpoints[0] == target_endpoints[1]
            || witness_endpoints[0] == witness_endpoints[1]
            || !both_connected(target_endpoints)
            || !both_connected(witness_endpoints)
        {
            return None;
        }
        minor_arc_geometry(
            *target_start_point,
            *target_end_point,
            witness.center,
            tolerance,
        )
    }))
}

pub(super) fn resolve_connected_marker_arcs(
    entities: &mut [SketchEntity],
    tolerance: f64,
) -> usize {
    let mut points = HashMap::new();
    let mut point_records = HashMap::<&SketchId, Vec<(&str, Point2)>>::new();
    for entity in entities.iter() {
        let SketchGeometryDefinition::Point { position } = *entity.geometry.definition() else {
            continue;
        };
        let Some(native_ref) = entity.native_ref.as_deref() else {
            continue;
        };
        points.insert(native_ref.to_owned(), position.get());
        point_records
            .entry(&entity.sketch)
            .or_default()
            .push((native_ref, position.get()));
    }
    let mut center_replacements = Vec::new();
    for (index, entity) in entities.iter().enumerate() {
        if !matches!((
            entity.geometry).definition(),
            SketchGeometryDefinition::Native { ref native_kind }
                if native_kind == "sldprt:marker-geometry:2"
        ) {
            continue;
        }
        let [start_ref, end_ref] = entity.endpoint_refs.as_slice() else {
            continue;
        };
        let (Some(start), Some(end)) =
            (points.get(start_ref).copied(), points.get(end_ref).copied())
        else {
            continue;
        };
        let mut candidates = Vec::new();
        for (reference, center) in point_records.get(&entity.sketch).into_iter().flatten() {
            if *reference != start_ref.as_str() && *reference != end_ref.as_str() {
                candidates.push(*center);
            }
        }
        let Some(center) = unique_arc_center_marker(start, end, &candidates, tolerance) else {
            continue;
        };
        let Some(geometry) = minor_arc_geometry(start, end, center, tolerance) else {
            continue;
        };
        center_replacements.push((index, geometry));
    }
    for (index, geometry) in center_replacements {
        entities[index].geometry = geometry;
    }
    let curves = EndpointCurves::new(entities);
    let mut point_by_ref = HashMap::new();
    for entity in entities.iter() {
        let SketchGeometryDefinition::Point { position } = *entity.geometry.definition() else {
            continue;
        };
        let Some(native_ref) = entity.native_ref.as_deref() else {
            continue;
        };
        point_by_ref.insert(native_ref, position.get());
    }
    let mut cycle_replacements = Vec::new();
    for (target_index, target) in entities.iter().enumerate() {
        if let Some(geometry) = closed_cycle_marker_arc_geometry(
            target_index,
            target,
            entities,
            &point_by_ref,
            &curves,
            tolerance,
        ) {
            cycle_replacements.push((target_index, geometry));
        }
    }
    for (index, geometry) in cycle_replacements {
        entities[index].geometry = geometry;
    }
    let mut arcs = Vec::new();
    for (index, entity) in entities.iter().enumerate() {
        if entity.endpoint_refs.len() == 2
            && matches!((entity.geometry).definition(),
                SketchGeometryDefinition::Native { ref native_kind }
                    if native_kind == "sldprt:marker-geometry:2")
        {
            arcs.push(index);
        }
    }
    let mut arcs_by_endpoint = HashMap::<&str, Vec<usize>>::new();
    for &index in &arcs {
        for endpoint in &entities[index].endpoint_refs {
            arcs_by_endpoint
                .entry(endpoint.as_str())
                .or_default()
                .push(index);
        }
    }
    let mut visited = HashSet::new();
    let mut arc_components = Vec::new();
    for first in arcs.iter().copied() {
        if visited.contains(&first) {
            continue;
        }
        visited.insert(first);
        let mut component = Vec::new();
        component.push(first);
        let mut cursor = 0_usize;
        while let Some(&current) = component.get(cursor) {
            let Some(next) = cursor.checked_add(1) else {
                break;
            };
            cursor = next;
            for endpoint in &entities[current].endpoint_refs {
                for candidate in arcs_by_endpoint
                    .remove(endpoint.as_str())
                    .unwrap_or_default()
                {
                    if visited.insert(candidate) {
                        component.push(candidate);
                    }
                }
            }
        }
        let mut endpoint_refs = Vec::new();
        for index in &component {
            for reference in &entities[*index].endpoint_refs {
                endpoint_refs.push(reference);
            }
        }
        endpoint_refs.sort_unstable_by(Ord::cmp);
        endpoint_refs.dedup();
        let mut component_points = Vec::new();
        let mut missing_point = false;
        for endpoint in &endpoint_refs {
            let Some(point) = points.get(endpoint.as_str()).copied() else {
                missing_point = true;
                break;
            };
            component_points.push(point);
        }
        if missing_point {
            continue;
        }
        let Some((center, _)) = fitted_marker_circle(&component_points, tolerance) else {
            continue;
        };
        let mut component_replacements = Vec::new();
        for index in component {
            let [start_ref, end_ref] = entities[index].endpoint_refs.as_slice() else {
                continue;
            };
            let (Some(start), Some(end)) = (
                points.get(start_ref.as_str()).copied(),
                points.get(end_ref.as_str()).copied(),
            ) else {
                component_replacements.clear();
                break;
            };
            let Some(geometry) = minor_arc_geometry(start, end, center, tolerance) else {
                component_replacements.clear();
                break;
            };
            component_replacements.push((index, geometry));
        }
        if component_replacements.len() >= 2 {
            let mut distinct_positions = Vec::<Point2>::new();
            for &point in &component_points {
                if !distinct_positions
                    .iter()
                    .any(|&seen| (seen.u - point.u).hypot(seen.v - point.v) <= tolerance)
                {
                    distinct_positions.push(point);
                }
            }
            arc_components.push((distinct_positions.len() < 4, component_replacements));
        }
    }
    let assumed_three_point = arc_components
        .iter()
        .filter(|(three_point, _)| *three_point)
        .count();
    for (index, geometry) in arc_components
        .into_iter()
        .flat_map(|(_, replacements)| replacements)
    {
        entities[index].geometry = geometry;
    }
    for entity in entities {
        let (SketchGeometryDefinition::Arc { .. }, Some([geometry_start, _])) =
            (entity.geometry.definition(), entity.geometry.ends())
        else {
            continue;
        };
        let [first_ref, second_ref] = entity.endpoint_refs.as_slice() else {
            continue;
        };
        let (Some(first), Some(second)) = (points.get(first_ref), points.get(second_ref)) else {
            continue;
        };
        let first_distance = (geometry_start.u - first.u).hypot(geometry_start.v - first.v);
        let second_distance = (geometry_start.u - second.u).hypot(geometry_start.v - second.v);
        if second_distance < first_distance {
            entity.endpoint_refs.reverse();
        }
    }
    assumed_three_point
}

/// The computed ends of the splines of `entities` whose knots state none, by
/// entity. A periodic spline has no ends.
pub(super) fn spline_ends<'e>(
    ctx: &DecodeContext<'_>,
    entities: impl IntoIterator<Item = &'e SketchEntity>,
) -> Result<HashMap<SketchEntityId, [Point2; 2]>, ResourceLimit> {
    let mut found = HashMap::new();
    for entity in entities {
        if !matches!(
            entity.geometry.definition(),
            SketchGeometryDefinition::Nurbs { .. }
        ) || entity.geometry.ends().is_some()
        {
            continue;
        }
        let Some(curve) = entity.geometry.planar_curve() else {
            continue;
        };
        if let Some(ends) = curve.evaluated_ends(ctx)? {
            found.insert(entity.id().clone(), ends.map(FinitePoint2::get));
        }
    }
    Ok(found)
}

pub(super) fn closed_marker_profiles<E: Borrow<SketchEntity>>(
    entities: &[E],
    spline_ends: &HashMap<SketchEntityId, [Point2; 2]>,
) -> Vec<Vec<SketchEntityUse>> {
    closed_marker_profiles_with_policy(entities, spline_ends, true)
}

pub(super) fn closed_marker_profiles_allowing_shared_endpoints<E: Borrow<SketchEntity>>(
    entities: &[E],
    spline_ends: &HashMap<SketchEntityId, [Point2; 2]>,
) -> Vec<Vec<SketchEntityUse>> {
    closed_marker_profiles_with_policy(entities, spline_ends, false)
}

fn closed_marker_profiles_with_policy<E: Borrow<SketchEntity>>(
    entities: &[E],
    spline_ends: &HashMap<SketchEntityId, [Point2; 2]>,
    reject_branching_components: bool,
) -> Vec<Vec<SketchEntityUse>> {
    let drawn = entities
        .iter()
        .map(|entity| -> &SketchEntity { entity.borrow() })
        .filter(|entity| !entity.construction)
        .collect::<Vec<_>>();
    let is_line = |entity: &SketchEntity| {
        matches!(
            entity.geometry.definition(),
            SketchGeometryDefinition::Line { .. }
        )
    };
    let mut profiles = drawn
        .iter()
        .filter(|entity| {
            matches!(
                entity.geometry.definition(),
                SketchGeometryDefinition::Circle { .. }
                    | SketchGeometryDefinition::Ellipse { bounds: None, .. }
            )
        })
        .map(|entity| {
            vec![SketchEntityUse {
                entity: entity.id().clone(),
                reversed: false,
            }]
        })
        .collect::<Vec<_>>();
    let mut curves = Vec::new();
    let mut ends = Vec::new();
    for entity in drawn {
        let joins = matches!(
            entity.geometry.definition(),
            SketchGeometryDefinition::Line { .. }
                | SketchGeometryDefinition::Arc { .. }
                | SketchGeometryDefinition::Ellipse {
                    bounds: Some(_),
                    ..
                }
                | SketchGeometryDefinition::Nurbs { .. }
        );
        if let ([start, end], true) = (entity.endpoint_refs.as_slice(), joins) {
            curves.push(entity);
            ends.push([start.as_str(), end.as_str()]);
        }
    }
    let mut loops = Vec::new();
    for chain in chains(&ends) {
        match chain {
            Chain::Closed(links) => loops.push(links),
            Chain::Branched(part) if !reject_branching_components => {
                loops.extend(first_free_loops(&ends, part));
            }
            Chain::Branched(_) | Chain::Open(_) => {}
        }
    }
    let is_spline = |curve: usize| {
        matches!(
            curves[curve].geometry.definition(),
            SketchGeometryDefinition::Nurbs { .. }
        )
    };
    loops.retain(|links| {
        (links.len() > 1 || is_spline(links[0].curve))
            && bounds_area(links, |curve| is_line(curves[curve]))
    });
    loops.sort_by_key(|links| links[0].curve);
    for links in loops {
        let mut profile = links
            .into_iter()
            .map(|link| SketchEntityUse {
                entity: curves[link.curve].id().clone(),
                reversed: link.reversed,
            })
            .collect::<Vec<_>>();
        orient_profile_curves_by_geometry(&mut profile, entities, spline_ends);
        profiles.push(profile);
    }
    profiles
}

fn first_free_loops(ends: &[[&str; 2]], part: Vec<usize>) -> Vec<Vec<Link>> {
    let mut left = part.into_iter().collect::<BTreeSet<_>>();
    let mut beside = HashMap::<&str, Vec<usize>>::new();
    for curve in &left {
        for end in ends[*curve] {
            beside.entry(end).or_default().push(*curve);
        }
    }
    let mut loops = Vec::new();
    while let Some(first) = left.pop_first() {
        let [start, mut at] = ends[first];
        let mut links = vec![Link {
            curve: first,
            reversed: false,
        }];
        while at != start {
            let Some(curve) = beside[at]
                .iter()
                .copied()
                .find(|curve| left.contains(curve))
            else {
                break;
            };
            left.remove(&curve);
            let reversed = ends[curve][0] != at;
            at = ends[curve][usize::from(!reversed)];
            links.push(Link { curve, reversed });
        }
        if at == start {
            loops.push(links);
        }
    }
    loops
}

const EPS_CURVES_PROFILE_JUNCTION_MM: f64 = 1.0e-6;

fn orient_profile_curves_by_geometry<E: Borrow<SketchEntity>>(
    profile: &mut [SketchEntityUse],
    entities: &[E],
    spline_ends: &HashMap<SketchEntityId, [Point2; 2]>,
) {
    let by_id = entities
        .iter()
        .map(|entity| (entity.borrow().id(), entity.borrow()))
        .collect::<HashMap<_, _>>();
    let oriented = |use_: &SketchEntityUse, reversed: bool| -> Option<(Point2, Point2)> {
        let entity = by_id.get(&use_.entity)?;
        let [start, end] =
            (entity.geometry.ends()).or_else(|| spline_ends.get(&use_.entity).copied())?;
        Some(if reversed { (end, start) } else { (start, end) })
    };
    let gap = |left: Point2, right: Point2| (left.u - right.u).hypot(left.v - right.v);
    let count = profile.len();
    for index in 0..count {
        let is_line = by_id.get(&profile[index].entity).is_some_and(|entity| {
            matches!(
                *entity.geometry.definition(),
                SketchGeometryDefinition::Line { .. }
            )
        });
        if is_line {
            continue;
        }
        let Some(prev_idx) = index
            .checked_add(count)
            .and_then(|v| v.checked_sub(1))
            .and_then(|v| v.checked_rem(count))
        else {
            continue;
        };
        let Some(next_idx) = index.checked_add(1).and_then(|v| v.checked_rem(count)) else {
            continue;
        };
        let previous = &profile[prev_idx];
        let next = &profile[next_idx];
        let (Some((_, previous_end)), Some((next_start, _))) = (
            oriented(previous, previous.reversed),
            oriented(next, next.reversed),
        ) else {
            continue;
        };
        let current = &profile[index];
        let (Some((start, end)), Some((flipped_start, flipped_end))) = (
            oriented(current, current.reversed),
            oriented(current, !current.reversed),
        ) else {
            continue;
        };
        let stored = gap(previous_end, start) + gap(end, next_start);
        let flipped = gap(previous_end, flipped_start) + gap(flipped_end, next_start);
        if stored > EPS_CURVES_PROFILE_JUNCTION_MM && flipped <= EPS_CURVES_PROFILE_JUNCTION_MM {
            profile[index].reversed = !profile[index].reversed;
        }
    }
}

pub(super) fn fitted_marker_circle(points: &[Point2], tolerance: f64) -> Option<(Point2, f64)> {
    let [first, rest @ ..] = points else {
        return None;
    };
    for (second_index, second) in rest.iter().enumerate() {
        let Some(start) = second_index.checked_add(1) else {
            continue;
        };
        for third in &rest[start..] {
            let Some((center, radius)) = circle::through(*first, *second, *third) else {
                continue;
            };
            let center = center.get();
            if radius > tolerance
                && points.iter().all(|point| {
                    same_dimension_length((point.u - center.u).hypot(point.v - center.v), radius)
                })
            {
                return Some((center, radius));
            }
        }
    }
    None
}

fn nodes_by_record(nodes: &[Node]) -> HashMap<&str, &Node> {
    let mut by_record = HashMap::new();
    for node in nodes {
        by_record.entry(node.native_ref.as_str()).or_insert(node);
    }
    by_record
}

fn stated_plane_frame(node: &Node) -> Option<SketchPlaneFrame> {
    match &node.role {
        Role::Plane(Plane::Principal(plane)) => Some(SketchPlaneFrame::principal(*plane)),
        Role::Plane(Plane::Placed { frame, constructed }) => Some(SketchPlaneFrame::from_frame(
            (
                frame.origin().get(),
                frame.normal().get(),
                frame.u_axis().get(),
            ),
            if *constructed {
                SketchPlaneUAxisSource::ConstructedMidPlane
            } else {
                SketchPlaneUAxisSource::Native
            },
        )),
        _ => None,
    }
}

pub(crate) fn reference_plane_frame(
    reference: &PlaneReference,
    frames: &HashMap<&FeatureId, SketchPlaneFrame>,
) -> Option<SketchPlaneFrame> {
    match reference {
        PlaneReference::Feature(plane) => frames.get(plane).copied(),
        PlaneReference::Support(frame) => Some(SketchPlaneFrame::from_frame(
            (
                frame.origin().get(),
                frame.normal().get(),
                frame.u_axis().get(),
            ),
            SketchPlaneUAxisSource::ResolvedSupportPlane,
        )),
        PlaneReference::Face => None,
    }
}

pub(crate) fn node_plane_frames(nodes: &[Node]) -> HashMap<&FeatureId, SketchPlaneFrame> {
    let stated = nodes
        .iter()
        .filter_map(|node| Some((&node.id, stated_plane_frame(node)?)))
        .collect::<HashMap<_, _>>();
    let mut offsets = Vec::new();
    for node in nodes {
        if let Role::Plane(Plane::Offset {
            reference: Some(reference),
            distance,
            stored,
        }) = &node.role
        {
            offsets.push((&node.id, reference, *distance, *stored));
        }
    }
    let index = offsets
        .iter()
        .enumerate()
        .map(|(index, (id, ..))| (*id, index))
        .collect::<HashMap<_, _>>();
    let place = |index: usize, source: SketchPlaneFrame| {
        let (_, _, distance, stored) = offsets.get(index)?;
        let (origin, normal, u_axis) = offset_frame(source.as_tuple(), *distance, *stored);
        Some(SketchPlaneFrame {
            origin,
            normal,
            u_axis,
            principal: None,
            ..source
        })
    };
    let mut placed = offsets
        .iter()
        .enumerate()
        .map(|(index, (_, reference, ..))| place(index, reference_plane_frame(reference, &stated)?))
        .collect::<Vec<_>>();
    place_chains(
        &mut placed,
        |child| match offsets.get(child)?.1 {
            PlaneReference::Feature(plane) => index.get(plane).copied(),
            PlaneReference::Support(_) | PlaneReference::Face => None,
        },
        place,
    );
    let mut frames = stated;
    for ((id, ..), frame) in offsets.iter().zip(placed) {
        if let Some(frame) = frame {
            frames.insert(*id, frame);
        }
    }
    frames
}

fn sketch_plane_frame_table(
    nodes: &[Node],
    histories: &[crate::records::FeatureHistory],
) -> HashMap<u32, Option<SketchPlaneFrame>> {
    let by_record = nodes_by_record(nodes);
    let frames = node_plane_frames(nodes);
    let mut by_source = HashMap::<u32, Option<SketchPlaneFrame>>::new();
    for feature in histories.iter().flat_map(|history| &history.features) {
        let Some(source) = feature.source_value() else {
            continue;
        };
        let frame = by_record
            .get(feature.id.as_str())
            .and_then(|node| frames.get(&node.id).copied());
        cadmpeg_core::decode::insert_unique_with(&mut by_source, source, || frame);
    }
    by_source
}

#[cfg(test)]
pub(super) fn sketch_plane_frames(
    nodes: &[Node],
    histories: &[crate::records::FeatureHistory],
) -> HashMap<u32, SketchPlaneFrame> {
    sketch_plane_frame_table(nodes, histories)
        .into_iter()
        .filter_map(|(source, frame)| Some((source, frame?)))
        .collect()
}

pub(crate) fn lane_sketch_plane_frames(
    nodes: &[Node],
    histories: &[crate::records::FeatureHistory],
    lane: &FeatureInputLane,
) -> HashMap<u32, SketchPlaneFrame> {
    let mut table = sketch_plane_frame_table(nodes, histories);
    let by_record = nodes_by_record(nodes);
    let mut lane_candidates = HashMap::<u32, Vec<SketchPlaneFrame>>::new();
    let names = FeatureObjectNames::new(&lane.names);
    for native in histories.iter().flat_map(|history| &history.features) {
        let Some(source) = names
            .of(native)
            .and_then(|name| name.object_id.and_then(ObjectId::value))
        else {
            continue;
        };
        let Some(frame) = by_record
            .get(native.id.as_str())
            .and_then(|node| stated_plane_frame(node))
        else {
            continue;
        };
        let candidates = lane_candidates.entry(source).or_default();
        candidates.push(frame);
    }
    for (source, mut candidates) in lane_candidates {
        candidates.sort_by(|left, right| {
            (
                reference_plane_frame_key(&left.as_tuple()),
                left.u_axis_source,
            )
                .cmp(&(
                    reference_plane_frame_key(&right.as_tuple()),
                    right.u_axis_source,
                ))
        });
        candidates.dedup_by_key(|frame| reference_plane_frame_key(&frame.as_tuple()));
        if let [frame] = candidates.as_slice() {
            table.entry(source).or_insert(Some(*frame));
        }
    }
    table
        .into_iter()
        .filter_map(|(source, frame)| Some((source, frame?)))
        .collect()
}

pub(super) fn ordered_rectangle_corners(points: &[Point2]) -> Option<[Point2; 4]> {
    ordered_corners(points, |left, right| left == right)
}

fn product_corners<T: Copy>(u: [T; 2], v: [T; 2]) -> [(T, T); 4] {
    [(u[0], v[0]), (u[1], v[0]), (u[1], v[1]), (u[0], v[1])]
}

fn ordered_corners(points: &[Point2], same: impl Fn(f64, f64) -> bool) -> Option<[Point2; 4]> {
    if !matches!(points.len(), 3 | 4) {
        return None;
    }
    let mut u = points.iter().map(|point| point.u).collect::<Vec<_>>();
    u.sort_by(f64::total_cmp);
    u.dedup_by(|left, right| same(*left, *right));
    let mut v = points.iter().map(|point| point.v).collect::<Vec<_>>();
    v.sort_by(f64::total_cmp);
    v.dedup_by(|left, right| same(*left, *right));
    let (&[u0, u1], &[v0, v1]) = (u.as_slice(), v.as_slice()) else {
        return None;
    };
    let corners = product_corners([u0, u1], [v0, v1]).map(|(u, v)| Point2::new(u, v));
    let mut occupied = [false; 4];
    for point in points {
        let (index, _) = sole(
            corners
                .iter()
                .enumerate()
                .filter(|(_, corner)| same(point.u, corner.u) && same(point.v, corner.v)),
        )?;
        if occupied[index] {
            return None;
        }
        occupied[index] = true;
    }
    Some(corners)
}

pub(super) fn indexed_rectangle_from_line_cycle(
    payload: &[u8],
    markers: &[&SketchInputEntity],
) -> Option<[Point2; 4]> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum EndpointSpace {
        Roster,
        Object,
    }

    enum RectangleLineRecord {
        Indexed {
            endpoints: [u32; 2],
            space: EndpointSpace,
        },
        CurrentWide {
            endpoints: [u32; 2],
            code: Option<u32>,
            alternate_locus: bool,
        },
    }

    impl RectangleLineRecord {
        fn endpoint_space(&self) -> EndpointSpace {
            match self {
                Self::Indexed { space, .. } => *space,
                Self::CurrentWide { .. } => EndpointSpace::Roster,
            }
        }
    }

    let mut roster = Vec::new();
    roster.extend_from_slice(markers);
    super::endpoints::sort_markers_by_position(&mut roster);
    let mut records = Vec::new();
    for marker in markers {
        let record = (|| {
            let offset = usize::try_from(marker.offset()).ok()?;
            if let Some(endpoints) = legacy_extended_rectangle_line_endpoints(payload, offset) {
                return (marker.kind() == SketchInputKind::LineOrCircle).then_some(
                    RectangleLineRecord::Indexed {
                        endpoints,
                        space: EndpointSpace::Roster,
                    },
                );
            }
            if let Some(endpoints) = current_compact_rectangle_line_endpoints(payload, offset) {
                return matches!(
                    marker.kind(),
                    SketchInputKind::LineOrCircle | SketchInputKind::Arc
                )
                .then_some(RectangleLineRecord::Indexed {
                    endpoints,
                    space: EndpointSpace::Object,
                });
            }
            if let Some(endpoints) = compact_legacy_rectangle_line_endpoints(payload, offset) {
                return (marker.kind() == SketchInputKind::LineOrCircle).then_some(
                    RectangleLineRecord::Indexed {
                        endpoints,
                        space: EndpointSpace::Object,
                    },
                );
            }
            if let Some(endpoints) = compact_legacy_curve_endpoint_indices(payload, offset)
                .or_else(|| compact_legacy_code_one_line_endpoint_indices(payload, offset))
            {
                return (marker.kind() == SketchInputKind::LineOrCircle).then_some(
                    RectangleLineRecord::Indexed {
                        endpoints,
                        space: EndpointSpace::Object,
                    },
                );
            }
            let endpoints = current_wide_rectangle_line_endpoints(payload, offset)?;
            if endpoints.iter().any(|endpoint| {
                usize::try_from(*endpoint)
                    .ok()
                    .and_then(|endpoint| roster.get(endpoint))
                    .is_none_or(|endpoint| {
                        endpoint.coordinates_m.is_none()
                            || !matches!(
                                endpoint.kind(),
                                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
                            )
                    })
            }) {
                return None;
            }
            matches!(
                marker.kind(),
                SketchInputKind::LineOrCircle | SketchInputKind::Arc
            )
            .then_some(RectangleLineRecord::CurrentWide {
                endpoints,
                code: marker_native_code(payload, offset),
                alternate_locus: marker_locus(payload, offset) == Some(Locus::Geometry),
            })
        })();
        if let Some(record) = record {
            records.push(record);
            if records.len() > 4 {
                return None;
            }
        }
    }
    let endpoint_space = records.first().map(RectangleLineRecord::endpoint_space)?;
    if records
        .iter()
        .any(|record| record.endpoint_space() != endpoint_space)
    {
        return None;
    }
    let mut current_code_count = 0_usize;
    let mut code_one_count = 0_usize;
    let mut code_two_count = 0_usize;
    for code in records.iter().filter_map(|record| match record {
        RectangleLineRecord::CurrentWide { code, .. } => *code,
        RectangleLineRecord::Indexed { .. } => None,
    }) {
        current_code_count = current_code_count.checked_add(1)?;
        code_one_count = code_one_count.checked_add(usize::from(code == 1))?;
        code_two_count = code_two_count.checked_add(usize::from(code == 2))?;
    }
    if !(current_code_count == 0
        || current_code_count == 4 && code_one_count == 3 && code_two_count == 1
        || current_code_count == 3 && code_one_count == 2 && code_two_count == 1)
    {
        return None;
    }
    let edge_count = records.len();
    if !matches!(edge_count, 3 | 4) || edge_count == 3 && current_code_count != 3 {
        return None;
    }
    let mut edges = [[0u32; 2]; 4];
    for (index, record) in records.iter().enumerate() {
        let (endpoints, alternate_locus) = match record {
            RectangleLineRecord::Indexed { endpoints, .. } => (*endpoints, false),
            RectangleLineRecord::CurrentWide {
                endpoints,
                alternate_locus,
                ..
            } => (*endpoints, *alternate_locus),
        };
        if edge_count == 4 && alternate_locus {
            return None;
        }
        edges[index] = endpoints;
    }
    edges[..edge_count].sort_unstable();
    let edges = &edges[..edge_count];
    if edges.windows(2).any(|pair| pair[0] == pair[1])
        || edges.iter().any(|edge| edge[0] == edge[1])
    {
        return None;
    }
    let mut vertices = [0u32; 8];
    for (index, vertex) in edges.iter().flatten().enumerate() {
        vertices[index] = *vertex;
    }
    let vertex_slice_len = edge_count.checked_mul(2)?;
    vertices[..vertex_slice_len].sort_unstable();
    let mut unique_vertices = [0u32; 4];
    let mut vertex_count = 0_usize;
    for vertex in &vertices[..vertex_slice_len] {
        if vertex_count == 0
            || vertex_count
                .checked_sub(1)
                .is_some_and(|prev| unique_vertices[prev] != *vertex)
        {
            if vertex_count == unique_vertices.len() {
                return None;
            }
            unique_vertices[vertex_count] = *vertex;
            vertex_count = vertex_count.checked_add(1)?;
        }
    }
    if vertex_count != 4 {
        return None;
    }
    let vertices = &unique_vertices;
    let mut degrees = [0usize; 4];
    for (index, vertex) in vertices.iter().enumerate() {
        degrees[index] = edges.iter().filter(|edge| edge.contains(vertex)).count();
    }
    degrees.sort_unstable();
    if !matches!(degrees, [2, 2, 2, 2] | [1, 1, 2, 2]) {
        return None;
    }
    let mut known = [(0u32, [0.0f64; 2]); 4];
    let mut known_count = 0_usize;
    for vertex in vertices {
        let candidate = (|| {
            let marker = match endpoint_space {
                EndpointSpace::Roster => *roster.get(usize::try_from(*vertex).ok()?)?,
                EndpointSpace::Object => sole(markers.iter().copied().filter(|marker| {
                    marker.object_index() == Some(*vertex)
                        && marker.coordinates_m.is_some()
                        && matches!(
                            marker.kind(),
                            SketchInputKind::Point | SketchInputKind::ConstrainedPoint
                        )
                }))?,
            };
            (matches!(
                marker.kind(),
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            ) && marker.coordinates_m.is_some())
            .then_some((*vertex, marker.coordinates_m?.get()))
        })();
        if let Some(candidate) = candidate {
            known[known_count] = candidate;
            known_count = known_count.checked_add(1)?;
        }
    }
    let known = &known[..known_count];
    if edge_count == 3 && known.len() != 4 {
        return None;
    }
    let corners = match known {
        [(first_vertex, [first_u, first_v]), (second_vertex, [second_u, second_v])] => {
            if edges
                .iter()
                .any(|edge| edge.contains(first_vertex) && edge.contains(second_vertex))
                || first_u == second_u
                || first_v == second_v
            {
                return None;
            }
            [
                Point2::new(*first_u, *first_v),
                Point2::new(*first_u, *second_v),
                Point2::new(*second_u, *first_v),
                Point2::new(*second_u, *second_v),
            ]
        }
        [(_, a), (_, b), (_, c)] => ordered_corners(
            &[
                Point2::new(a[0], a[1]),
                Point2::new(b[0], b[1]),
                Point2::new(c[0], c[1]),
            ],
            same_dimension_length,
        )?,
        [(_, first), (_, second), (_, third), (_, fourth)] => [
            Point2::new(first[0], first[1]),
            Point2::new(second[0], second[1]),
            Point2::new(third[0], third[1]),
            Point2::new(fourth[0], fourth[1]),
        ],
        _ => return None,
    };
    if !corners.iter().all(Point2::is_finite) {
        return None;
    }
    let corners = if edges.len() == 3 {
        ordered_corners(&corners, same_dimension_length)
    } else {
        ordered_rectangle_corners(&corners)
    }?;
    (edges.len() == 4
        || edges.iter().all(|[first, second]| {
            let (Some(first), Some(second)) = (
                known
                    .iter()
                    .find(|(vertex, _)| vertex == first)
                    .map(|(_, point)| point),
                known
                    .iter()
                    .find(|(vertex, _)| vertex == second)
                    .map(|(_, point)| point),
            ) else {
                return false;
            };
            same_dimension_length(first[0], second[0]) ^ same_dimension_length(first[1], second[1])
        }))
    .then_some(corners)
}

pub(super) fn compact_legacy_rectangle_line_endpoints(
    payload: &[u8],
    offset: usize,
) -> Option<[u32; 2]> {
    let slice = |start: usize, end: usize| {
        offset
            .checked_add(start)
            .zip(offset.checked_add(end))
            .and_then(|(s, e)| payload.get(s..e))
    };
    if !compact_legacy_marker_body(payload, offset)
        || marker_native_code(payload, offset) != Some(1)
        || marker_profile_curve_role(payload, offset) != Some(1)
        || slice(25, 27) != Some(&1u16.to_le_bytes())
        || slice(31, 42) != Some(&[0x04, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])
        || !curve_body(payload, offset, 42, 1)
    {
        return None;
    }
    distinct_one_based_u16_endpoint_pair(payload, offset, 42)
}

pub(super) fn legacy_extended_rectangle_line_endpoints(
    payload: &[u8],
    offset: usize,
) -> Option<[u32; 2]> {
    if marker_locus(payload, offset) == Some(Locus::Geometry) {
        return None;
    }
    compact_rectangle_line_endpoints(payload, offset, LEGACY_EXTENDED_SKETCH_MARKER)
}

pub(super) fn current_compact_rectangle_line_endpoints(
    payload: &[u8],
    offset: usize,
) -> Option<[u32; 2]> {
    compact_rectangle_line_endpoints(payload, offset, SKETCH_MARKER)?;
    one_based_u16_endpoint_pair(payload, offset, 56)
}

fn compact_rectangle_line_endpoints(
    payload: &[u8],
    offset: usize,
    marker: &[u8],
) -> Option<[u32; 2]> {
    let slice = |start: usize, end: usize| {
        offset
            .checked_add(start)
            .zip(offset.checked_add(end))
            .and_then(|(s, e)| payload.get(s..e))
    };
    if !marker_head(payload, offset, marker)
        || !matches!(
            CurveHead::at(payload, offset),
            Some(CurveHead(1 | 2, _, 1, 1, 0x04))
        )
        || !curve_body(payload, offset, 56, 1)
        || slice(72, 74) != Some(&[0; 2])
    {
        return None;
    }
    let endpoint = |relative: usize| {
        offset
            .checked_add(relative)
            .and_then(|at| View::u16_le_at(payload, at))
            .map(u32::from)
    };
    let endpoints = [endpoint(56)?, endpoint(58)?];
    let terminal_state = View::u16_le_at(payload, offset.checked_add(74)?)?;
    let continued = sketch_marker_follows(payload, offset, 84);
    let terminal = slice(72, 84) == Some(&[0; 12]);
    (matches!(terminal_state, 0 | 2) && endpoints[0] != endpoints[1] && (continued || terminal))
        .then_some(endpoints)
}

pub(super) fn current_wide_rectangle_line_endpoints(
    payload: &[u8],
    offset: usize,
) -> Option<[u32; 2]> {
    if !has_prefix(payload, offset, SKETCH_MARKER)
        || !matches!(
            CurveHead::at(payload, offset),
            Some(CurveHead(1 | 2, _, 1, 1, 0x04))
        )
        || wide_indexed_curve_endpoint_indices(payload, offset).is_none()
        || !sketch_marker_follows(payload, offset, 92)
    {
        return None;
    }
    distinct_u16_endpoints(payload, offset, [64, 66], |_| true)
}

pub(super) fn legacy_extended_rectangle_diagonal_endpoint(
    payload: &[u8],
    marker: &SketchInputEntity,
) -> Option<cadmpeg_ir::scalar::FiniteVector<2>> {
    let offset = usize::try_from(marker.offset()).ok()?;
    let slice = |start: usize, end: usize| {
        offset
            .checked_add(start)
            .zip(offset.checked_add(end))
            .and_then(|(s, e)| payload.get(s..e))
    };
    if marker.kind() != SketchInputKind::LineOrCircle
        || !marker_head(payload, offset, LEGACY_EXTENDED_SKETCH_MARKER)
        || CurveHead::at(payload, offset) != Some(CurveHead(2, Locus::Profile, 1, 0, 0x04))
    {
        return None;
    }
    let point = super::markers::tagged_point_body(payload, offset, false)?;
    let (first, second, tail_valid) = if slice(74, 78) == Some(&[0x00, 0x00, 0x03, 0x00]) {
        let identity_end = slice(100, 136) == Some(&[0; 36])
            && slice(136, 140) == Some(&1u32.to_le_bytes())
            && slice(140, 142) == Some(&[0; 2])
            && offset
                .checked_add(142)
                .and_then(|at| identity(payload, at))
                .is_some()
            && sketch_marker_follows(payload, offset, 146);
        let terminal_end = slice(100, 142) == Some(&[0; 42])
            && slice(142, 146) == Some(&[0xff; 4])
            && sketch_marker_follows(payload, offset, 146);
        (
            slice(78, 86)?,
            slice(86, 94)?,
            slice(94, 100) == Some(&[0x00, 0x00, 0xfe, 0xff, 0xff, 0xff])
                && (identity_end || terminal_end),
        )
    } else {
        return None;
    };
    if first[..2] != second[..2]
        || first[..2] == [0; 2]
        || first[2..4] == [0; 2]
        || second[2..4] == [0; 2]
        || first[2..4] == second[2..4]
        || first[4..8] != [0xff; 4]
        || second[4..8] != [0xff; 4]
        || !tail_valid
    {
        return None;
    }
    Some(point)
}

pub(super) fn unique_dimensioned_rectangle_markers<'a>(
    markers: &[&'a SketchInputEntity],
    dimensions_mm: &[f64],
) -> Option<[&'a SketchInputEntity; 4]> {
    if dimensions_mm.len() < 2 {
        return None;
    }
    let mut cells = HashMap::<(i64, i64), Option<&'a SketchInputEntity>>::new();
    for marker in markers {
        let Some(cell) = marker
            .coordinates_m
            .and_then(|stored| native_cell(stored.get()).cells())
        else {
            continue;
        };
        cadmpeg_core::decode::insert_unique(&mut cells, cell, *marker);
    }
    let corners = cells
        .iter()
        .filter_map(|(&cell, marker)| marker.map(|marker| (cell, marker)))
        .collect::<HashMap<_, _>>();
    let mut rows = std::collections::BTreeMap::<i64, Vec<i64>>::new();
    for &(u, v) in corners.keys() {
        rows.entry(v).or_default().push(u);
    }
    for row in rows.values_mut() {
        row.sort_unstable();
    }
    let mut matching = HashMap::<i64, Vec<usize>>::new();
    let mut dimensions_of = |cells: i64| -> Vec<usize> {
        matching
            .entry(cells)
            .or_insert_with(|| {
                let Some(span) = cadmpeg_core::convert::f64_from_i64(cells) else {
                    return Vec::new();
                };
                let span = span * QUANTUM;
                dimensions_mm
                    .iter()
                    .enumerate()
                    .filter(|(_, length)| same_dimension_length(**length, span))
                    .map(|(index, _)| index)
                    .collect()
            })
            .clone()
    };
    let distinct_pair = |first: &[usize], second: &[usize]| {
        first
            .iter()
            .any(|left| second.iter().any(|right| left != right))
    };
    let mut selected = None;
    for (&v0, lower) in &rows {
        for (first_u_index, &u0) in lower.iter().enumerate() {
            let Some(start) = first_u_index.checked_add(1) else {
                continue;
            };
            for &u1 in &lower[start..] {
                let Some(u_cells) = u1.checked_sub(u0) else {
                    continue;
                };
                let u_dimensions = dimensions_of(u_cells);
                if u_dimensions.is_empty() {
                    continue;
                }
                for (&v1, upper) in
                    rows.range((std::ops::Bound::Excluded(v0), std::ops::Bound::Unbounded))
                {
                    if upper.binary_search(&u0).is_err() || upper.binary_search(&u1).is_err() {
                        continue;
                    }
                    let Some(v_cells) = v1.checked_sub(v0) else {
                        continue;
                    };
                    if !distinct_pair(&u_dimensions, &dimensions_of(v_cells)) {
                        continue;
                    }
                    let rectangle = product_corners([u0, u1], [v0, v1])
                        .map(|corner| corners.get(&corner).copied());
                    let [Some(first), Some(second), Some(third), Some(fourth)] = rectangle else {
                        continue;
                    };
                    if selected.replace([first, second, third, fourth]).is_some() {
                        return None;
                    }
                }
            }
        }
    }
    selected
}

pub(super) type CompactLine<'a> = (
    SketchEntityId,
    &'a SketchInputEntity,
    &'a SketchInputEntity,
    Point2,
    Point2,
);

fn ordered_compact_line_profile(lines: &[CompactLine<'_>]) -> Option<Vec<SketchEntityUse>> {
    let ends = lines
        .iter()
        .map(|line| [line.3, line.4].map(|at| [at.u, at.v].map(|x| (x + 0.0).to_bits())))
        .collect::<Vec<_>>();
    let chains = chains(&ends);
    let [Chain::Closed(links)] = chains.as_slice() else {
        return None;
    };
    (links.len() > 2).then(|| {
        links
            .iter()
            .map(|link| SketchEntityUse {
                entity: lines[link.curve].0.clone(),
                reversed: link.reversed,
            })
            .collect()
    })
}

pub(super) fn complete_ordered_compact_line_profile(
    lines: &[CompactLine<'_>],
    marker_count: usize,
) -> Option<Vec<SketchEntityUse>> {
    if lines.len() != marker_count {
        return None;
    }
    ordered_compact_line_profile(lines)
}

pub(super) fn compact_line_region_addresses(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
) -> Result<Option<Vec<u16>>, CodecError> {
    const NAME: &[u8] = b"moSketchRegion_c";
    let Some(offset) = sole(
        payload
            .windows(NAME.len())
            .enumerate()
            .filter_map(|(offset, bytes)| (bytes == NAME).then_some(offset)),
    ) else {
        return Ok(None);
    };
    let Some(header) = offset.checked_add(NAME.len()) else {
        return Ok(None);
    };
    let Some(region_token) = View::u16_le_at(payload, header) else {
        return Ok(None);
    };
    if region_token == 0 {
        return Ok(None);
    }
    let Some(count) = header
        .checked_add(2)
        .and_then(|at| View::u16_le_at(payload, at))
        .map(usize::from)
    else {
        return Ok(None);
    };
    if count < 3 {
        return Ok(None);
    }
    // Each region entry consumes a 12-byte record from `header + 4` onward.
    let Some(entries_start) = header.checked_add(4) else {
        return Ok(None);
    };
    let Some(remaining) = payload.len().checked_sub(entries_start) else {
        return Ok(None);
    };
    if bounded_len(cadmpeg_core::decode::u64_from_index(count), 12, remaining).is_none() {
        return Ok(None);
    }
    let mut addresses = ctx.alloc_filled(count, 0u16, "collect SLDPRT compact region addresses")?;
    let mut entry_token = None;
    for (index, slot) in addresses.iter_mut().enumerate() {
        let Some(entry) = index
            .checked_mul(12)
            .and_then(|offset| 4_usize.checked_add(offset))
            .and_then(|offset| header.checked_add(offset))
        else {
            return Ok(None);
        };
        let Some(token) = View::u16_le_at(payload, entry) else {
            return Ok(None);
        };
        if !matches!(token, 0x80e1 | 0x8386 | 0xbc87)
            || entry_token.is_some_and(|existing| existing != token)
            || entry
                .checked_add(4)
                .zip(entry.checked_add(8))
                .and_then(|(s, e)| payload.get(s..e))
                != Some(&[0xff; 4])
            || entry
                .checked_add(8)
                .zip(entry.checked_add(12))
                .and_then(|(s, e)| payload.get(s..e))
                != Some(&[0; 4])
        {
            return Ok(None);
        }
        entry_token = Some(token);
        let Some(address) = entry
            .checked_add(2)
            .and_then(|at| View::u16_le_at(payload, at))
        else {
            return Ok(None);
        };
        *slot = address;
    }
    let mut seen = ctx.alloc_filled(count, false, "validate SLDPRT compact region addresses")?;
    Ok(is_one_based_order(&addresses, &mut seen).then_some(addresses))
}

fn is_one_based_order(addresses: &[u16], seen: &mut [bool]) -> bool {
    let count = addresses.len();
    let Some(seen) = seen.get_mut(..count) else {
        return false;
    };
    seen.fill(false);
    for &address in addresses {
        let Some(index) = usize::from(address)
            .checked_sub(1)
            .filter(|index| *index < count)
        else {
            return false;
        };
        if seen[index] {
            return false;
        }
        seen[index] = true;
    }
    true
}

pub(super) fn compact_line_chain_addresses(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
) -> Result<Option<Vec<u16>>, CodecError> {
    let mut selected = None;
    for offset in 0..payload.len() {
        let Some((bytes, count)) = (|| {
            let bytes = payload.get(offset..)?;
            let count = usize::from(View::u16_le_at(bytes, 0)?);
            if !(3..=64).contains(&count) {
                return None;
            }
            let addresses_end = 2usize.checked_add(count.checked_mul(4)?)?;
            let trailer = bytes.get(addresses_end..addresses_end.checked_add(40)?)?;
            if View::u32_le_at(trailer, 0)? != 1
                || trailer.get(4..6)? != [0, 0]
                || View::u32_le_at(trailer, 6)?
                    != count.checked_add(2).and_then(|v| u32::try_from(v).ok())?
                || trailer.get(10..14)? != [0xff; 4]
                || trailer.get(14..22)?.iter().any(|byte| *byte != 0)
                || View::u32_le_at(trailer, 22)?
                    != count.checked_add(1).and_then(|v| u32::try_from(v).ok())?
                || View::u32_le_at(trailer, 26)?
                    != count.checked_add(1).and_then(|v| u32::try_from(v).ok())?
                || trailer.get(30..36)? != [0xff, 0xfe, 0xff, 0, 0, 0]
                || trailer.get(36..40)? != [0xff; 4]
            {
                return None;
            }
            Some((bytes, count))
        })() else {
            continue;
        };
        let mut addresses =
            ctx.alloc_filled(count, 0u16, "collect SLDPRT compact chain addresses")?;
        let mut seen = [false; 64];
        let mut valid = true;
        for (index, address) in addresses.iter_mut().enumerate() {
            let Some(parsed) = index
                .checked_mul(4)
                .and_then(|offset| 2_usize.checked_add(offset))
                .and_then(|at| View::u32_le_at(bytes, at))
                .and_then(|value| u16::try_from(value).ok())
            else {
                valid = false;
                break;
            };
            *address = parsed;
        }
        if !valid || !is_one_based_order(&addresses, &mut seen) {
            continue;
        }
        match selected.as_ref() {
            Some(previous) if previous != &addresses => return Ok(None),
            Some(_) => {}
            None => selected = Some(addresses),
        }
    }
    Ok(selected)
}

#[cfg(test)]
mod curves_tests;

#[cfg(test)]
mod rectangle_search_tests;
