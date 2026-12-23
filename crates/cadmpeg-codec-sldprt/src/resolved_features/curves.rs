//! Marker arc, circle and rectangle profile resolution.

use super::compact_reference_planes::principal_sketch_frame;
use super::endpoints::{
    compact_legacy_code_one_line_endpoint_indices, compact_legacy_curve_endpoint_indices,
    marker_profile_curve_role, minor_arc_angles, minor_arc_geometry, one_based_u16_endpoint_pair,
    unique_arc_center_marker, wide_indexed_curve_endpoint_indices,
};
use super::grid::quantize;
use super::markers::{
    compact_legacy_marker_body, finite_coordinate_pair, marker_native_code, sketch_marker_prefix_at,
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
use cadmpeg_core::decode::{bounded_len, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, Length};
use std::borrow::Borrow;
use std::collections::{BTreeSet, HashMap, HashSet};

const EPS_CURVE_POSITION: f64 = 1.0e-8;
const EPS_CURVE_GEOMETRY: f64 = 1.0e-9;
const EPS_CURVES_STORED_OFFSET_PLANE_NORMAL: f64 = 1.0e-8;
const EPS_CURVES_STORED_OFFSET_PLANE_U_AXIS: f64 = 1.0e-9;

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
    /// The principal plane whose frame this is, when the frame comes from a
    /// principal-plane feature rather than from a stored or derived frame.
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
    payload.get(offset..offset + SKETCH_MARKER.len()) == Some(SKETCH_MARKER)
        && marker_native_code(payload, offset) == Some(2)
        && payload.get(offset + 23..offset + 27) == Some(&[0x05, 0x00, 0x01, 0x00])
        && marker_profile_curve_role(payload, offset) == Some(1)
        && payload.get(offset + 29..offset + 31) == Some(&1u16.to_le_bytes())
        && payload.get(offset + 31..offset + 39)
            == Some(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00])
        && payload.get(offset + 48..offset + 56) == Some(&1.0f64.to_le_bytes())
        && payload.get(offset + 56..offset + 64) == Some(&[0; 8])
        && payload.get(offset + 64..offset + 66) != payload.get(offset + 66..offset + 68)
        && payload.get(offset + 68..offset + 72) == Some(&1u32.to_le_bytes())
        && payload.get(offset + 72..offset + 80) == Some(&(-1.0f64).to_le_bytes())
        && payload.get(offset + 80..offset + 84) == Some(&1u32.to_le_bytes())
        && payload.get(offset + 86..offset + 102)
            == Some(&[
                0xfe, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff, 0xff, 0xfe, 0xff,
                0xff, 0xff,
            ])
        && payload.get(offset + 102..offset + 104) == Some(&[0; 2])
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
    let mut centers = Vec::new();
    for (center_index, (center_ref, center)) in points.iter().enumerate() {
        let mut pairs = points
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != center_index)
            .flat_map(|(first_index, first)| {
                points
                    .iter()
                    .enumerate()
                    .skip(first_index + 1)
                    .filter(move |(second_index, _)| *second_index != center_index)
                    .filter_map(move |(_, second)| {
                        let midpoint = Point2::new(
                            (first.1.u + second.1.u) * 0.5,
                            (first.1.v + second.1.v) * 0.5,
                        );
                        let first_radius = (first.1.u - center.u).hypot(first.1.v - center.v);
                        let second_radius = (second.1.u - center.u).hypot(second.1.v - center.v);
                        (same_dimension_length(midpoint.u, center.u)
                            && same_dimension_length(midpoint.v, center.v)
                            && first_radius > tolerance
                            && same_dimension_length(first_radius, second_radius))
                        .then_some((
                            [first.0.as_str(), second.0.as_str()],
                            [first.1, second.1],
                            first_radius,
                        ))
                    })
            });
        let Some((endpoint_refs, endpoints, radius)) = pairs.next() else {
            continue;
        };
        if pairs.next().is_some() {
            continue;
        }
        let mut linked_records = records.iter().copied().filter(|record| {
            record
                .links()
                .iter()
                .any(|link| link.entity_ref.as_str() == center_ref.as_str())
        });
        let Some(record) = linked_records.next() else {
            continue;
        };
        if linked_records.next().is_some() {
            continue;
        }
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
        let sweep = (end_raw - start_raw).rem_euclid(std::f64::consts::TAU);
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
    if !sketch_marker_prefix_at(payload, detail)
        || payload.get(detail + 5..detail + 13)
            != Some(&[0xff, 0xff, 0xff, 0xff, 0x04, 0x00, 0xff, 0xff])
        || payload.get(detail + 13..detail + 17) != Some(&[0x00, 0x00, 0x80, 0xbf])
        || payload.get(detail + 23..detail + 27) != payload.get(offset + 23..offset + 27)
        || marker_profile_curve_role(payload, detail) != Some(2)
        || payload.get(detail + 31..detail + 35) != Some(&[0x00, 0x00, 0x80, 0xbf])
        || payload.get(detail + 35..detail + 39) != Some(&[0x00, 0x00, 0x0c, 0x00])
        || View::f64_le_at(payload, detail + 48)? != 1.0
    {
        return None;
    }
    let u = View::f64_le_at(payload, detail + 64)?;
    let v = View::f64_le_at(payload, detail + 72)?;
    (u.is_finite() && v.is_finite() && (u.hypot(v) - 1.0).abs() <= EPS_CURVE_GEOMETRY)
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
    let radius = (start.u - center.u).hypot(start.v - center.v);
    let end_radius = (end.u - center.u).hypot(end.v - center.v);
    if !radius.is_finite() || radius <= tolerance || !same_dimension_length(radius, end_radius) {
        return None;
    }
    let first = (start.v - center.v).atan2(start.u - center.u);
    let second = (end.v - center.v).atan2(end.u - center.u);
    let (start_angle, end_angle, _) = minor_arc_angles(first, second);
    SketchGeometry::try_from(SketchGeometryDefinition::Arc {
        center,
        radius: Length::new(radius)?,
        start_angle: Angle::new(start_angle)?,
        end_angle: Angle::new(end_angle)?,
    })
    .ok()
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
        || payload.get(offset + 23..offset + 29) != Some(&[0x05, 0x00, 0x01, 0x00, 0x01, 0x00])
        || payload.get(offset + 31..offset + 39)
            != Some(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00])
        || payload.get(offset + 48..offset + 56) != Some(&1.0f64.to_le_bytes())
    {
        return None;
    }
    let layouts = match payload.get(offset..offset + SKETCH_MARKER.len()) {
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
            let cells: [(u16, usize); 6] = (0..6)
                .map(|index| {
                    let start = offset.checked_add(cells_offset + index * cell_size)?;
                    let cell = payload.get(start..start + cell_size)?;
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
    curves.sort_unstable_by_key(|left| left.offset());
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
        cycle[index + 1..]
            .iter()
            .any(|other| marker.id() == other.id())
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
    points.sort_unstable_by_key(|left| left.offset());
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
    let mut native_arcs = cycle_entities.iter().filter(|index| {
        matches!((
            entities[**index].geometry).definition(),
            SketchGeometryDefinition::Native { ref native_kind }
                if native_kind == "sldprt:marker-geometry:2"
        )
    });
    let mut resolved_arcs = cycle_entities.iter().filter(|index| {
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
    let (Some(target), Some(resolved_arc)) = (native_arcs.next(), resolved_arcs.next()) else {
        return;
    };
    if native_arcs.next().is_some() || resolved_arcs.next().is_some() {
        return;
    }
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
    if (target_position + 2) % 4 != resolved_position {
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
        let mut unique = entity
            .into_iter()
            .filter(|endpoint| !other.contains(endpoint));
        let endpoint = unique.next()?;
        unique.next().is_none().then_some(endpoint)
    };
    let previous = cycle_entities[(target_position + 3) % 4];
    let previous_other = cycle_entities[(target_position + 2) % 4];
    let next = cycle_entities[(target_position + 1) % 4];
    let next_other = cycle_entities[(target_position + 2) % 4];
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
    let mut remaining = centers.into_iter().filter(|center| {
        !same_dimension_length(center.u, used.u) || !same_dimension_length(center.v, used.v)
    });
    let Some(center) = remaining.next() else {
        return;
    };
    if remaining.next().is_some() {
        return;
    }
    let Some(geometry) = minor_arc_geometry(start, end, center, tolerance) else {
        return;
    };
    let endpoint_refs = vec![start_ref.to_owned(), end_ref.to_owned()];
    entities[*target].endpoint_refs = endpoint_refs;
    entities[*target].geometry = geometry;
}

/// The profile lines and arcs of a set of sketch entities, by the markers at
/// their ends.
struct EndpointCurves<'a> {
    lines: HashMap<&'a str, Vec<usize>>,
    witnesses: Vec<CircularArcWitness<'a>>,
    /// Positions in `witnesses`.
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

    /// The lines that end at one of `endpoints`, in entity order.
    fn lines_at(&self, endpoints: [&str; 2]) -> BTreeSet<usize> {
        endpoints
            .iter()
            .filter_map(|endpoint| self.lines.get(endpoint))
            .flatten()
            .copied()
            .collect()
    }

    /// The arcs that share an end with one of `lines`, in entity order.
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
    let mut candidates = witnesses.into_iter().filter_map(|witness| {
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
                                (same_dimension_length(start.u, first.u)
                                    && same_dimension_length(start.v, first.v)
                                    && same_dimension_length(end.u, second.u)
                                    && same_dimension_length(end.v, second.v))
                                    || (same_dimension_length(start.u, second.u)
                                        && same_dimension_length(start.v, second.v)
                                        && same_dimension_length(end.u, first.u)
                                        && same_dimension_length(end.v, first.v))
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
    });
    let geometry = candidates.next()?;
    candidates.next().is_none().then_some(geometry)
}

pub(super) fn resolve_connected_marker_arcs(entities: &mut [SketchEntity], tolerance: f64) {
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
    let mut replacements = Vec::new();
    for first in arcs.iter().copied() {
        if visited.contains(&first) {
            continue;
        }
        visited.insert(first);
        let mut component = Vec::new();
        component.push(first);
        let mut cursor = 0;
        while let Some(&current) = component.get(cursor) {
            cursor += 1;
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
            replacements.extend(component_replacements);
        }
    }
    for (index, geometry) in replacements {
        entities[index].geometry = geometry;
    }
    for entity in entities {
        let SketchGeometryDefinition::Arc {
            center,
            radius,
            start_angle,
            ..
        } = *entity.geometry.definition()
        else {
            continue;
        };
        let [first_ref, second_ref] = entity.endpoint_refs.as_slice() else {
            continue;
        };
        let (Some(first), Some(second)) = (points.get(first_ref), points.get(second_ref)) else {
            continue;
        };
        let geometry_start = Point2::new(
            center.u + radius.get() * start_angle.get().cos(),
            center.v + radius.get() * start_angle.get().sin(),
        );
        let first_distance = (geometry_start.u - first.u).hypot(geometry_start.v - first.v);
        let second_distance = (geometry_start.u - second.u).hypot(geometry_start.v - second.v);
        if second_distance < first_distance {
            entity.endpoint_refs.reverse();
        }
    }
}

pub(super) fn closed_marker_profiles<E: Borrow<SketchEntity>>(
    entities: &[E],
) -> Vec<Vec<SketchEntityUse>> {
    closed_marker_profiles_with_policy(entities, true)
}

/// Recover closed curve cycles when endpoint markers are shared by construction geometry.
pub(super) fn closed_marker_profiles_allowing_shared_endpoints<E: Borrow<SketchEntity>>(
    entities: &[E],
) -> Vec<Vec<SketchEntityUse>> {
    closed_marker_profiles_with_policy(entities, false)
}

fn closed_marker_profiles_with_policy<E: Borrow<SketchEntity>>(
    entities: &[E],
    reject_branching_components: bool,
) -> Vec<Vec<SketchEntityUse>> {
    let mut profiles = Vec::new();
    let mut curves = Vec::new();
    for (index, item) in entities.iter().enumerate() {
        let entity = item.borrow();
        if !entity.construction
            && matches!(
                *entity.geometry.definition(),
                SketchGeometryDefinition::Circle { .. }
            )
        {
            profiles.push(vec![SketchEntityUse {
                entity: entity.id().clone(),
                reversed: false,
            }]);
        }
        if !entity.construction
            && entity.endpoint_refs.len() == 2
            && matches!(
                *entity.geometry.definition(),
                SketchGeometryDefinition::Line { .. } | SketchGeometryDefinition::Arc { .. }
            )
        {
            curves.push(index);
        }
    }
    let mut incidence = HashMap::<&str, Vec<usize>>::new();
    for index in &curves {
        let entity = entities[*index].borrow();
        for endpoint in &entity.endpoint_refs {
            let adjacent = incidence.entry(endpoint.as_str()).or_default();
            adjacent.push(*index);
        }
    }
    let mut unused = HashSet::new();
    for index in &curves {
        unused.insert(*index);
    }
    while let Some(&first) = unused.iter().min() {
        let mut component = HashSet::new();
        component.insert(first);
        let mut frontier = Vec::new();
        frontier.push(first);
        while let Some(curve) = frontier.pop() {
            for endpoint in &entities[curve].borrow().endpoint_refs {
                for adjacent in incidence.get(endpoint.as_str()).into_iter().flatten() {
                    if !component.contains(adjacent) {
                        component.insert(*adjacent);
                        frontier.push(*adjacent);
                    }
                }
            }
        }
        if reject_branching_components
            && component.iter().any(|curve| {
                entities[*curve]
                    .borrow()
                    .endpoint_refs
                    .iter()
                    .any(|endpoint| {
                        incidence
                            .get(endpoint.as_str())
                            .is_none_or(|curves| curves.len() != 2)
                    })
            })
        {
            unused.retain(|curve| !component.contains(curve));
            continue;
        }
        let start = entities[first].borrow().endpoint_refs[0].as_str();
        let mut current = start;
        let mut curve = first;
        let mut profile = Vec::new();
        loop {
            if !unused.remove(&curve) {
                profile.clear();
                break;
            }
            let [curve_start, curve_end] = entities[curve].borrow().endpoint_refs.as_slice() else {
                profile.clear();
                break;
            };
            let (reversed, next) = if curve_start == current {
                (false, curve_end.as_str())
            } else if curve_end == current {
                (true, curve_start.as_str())
            } else {
                profile.clear();
                break;
            };
            let id = entities[curve].borrow().id().clone();
            profile.push(SketchEntityUse {
                entity: id,
                reversed,
            });
            current = next;
            if current == start {
                break;
            }
            let Some(candidates) = incidence.get(current) else {
                profile.clear();
                break;
            };
            if reject_branching_components && candidates.len() != 2 {
                profile.clear();
                break;
            }
            let Some(next_curve) = candidates
                .iter()
                .copied()
                .find(|index| unused.contains(index))
            else {
                profile.clear();
                break;
            };
            curve = next_curve;
        }
        if profile.len() >= 2 {
            orient_profile_arcs_by_geometry(&mut profile, entities);
            profiles.push(profile);
        }
    }
    profiles
}

/// Largest gap, in millimetres, at which two profile curve ends form one junction.
const EPS_CURVES_PROFILE_JUNCTION_MM: f64 = 1.0e-6;

/// Reverse each arc use whose stored sweep runs opposite to its endpoint
/// references, so that its geometric start meets the preceding curve's end.
fn orient_profile_arcs_by_geometry<E: Borrow<SketchEntity>>(
    profile: &mut [SketchEntityUse],
    entities: &[E],
) {
    let by_id = entities
        .iter()
        .map(|entity| (entity.borrow().id(), entity.borrow()))
        .collect::<HashMap<_, _>>();
    let oriented = |use_: &SketchEntityUse, reversed: bool| -> Option<(Point2, Point2)> {
        let entity = by_id.get(&use_.entity)?;
        let (start, end) = match *entity.geometry.definition() {
            SketchGeometryDefinition::Line { start, end } => (start.get(), end.get()),
            SketchGeometryDefinition::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => {
                let center = center.get();
                let radius = radius.get();
                let at = |angle: f64| {
                    Point2::new(
                        center.u + radius * angle.cos(),
                        center.v + radius * angle.sin(),
                    )
                };
                (at(start_angle.get()), at(end_angle.get()))
            }
            _ => return None,
        };
        Some(if reversed { (end, start) } else { (start, end) })
    };
    let gap = |left: Point2, right: Point2| (left.u - right.u).hypot(left.v - right.v);
    let count = profile.len();
    for index in 0..count {
        let is_arc = by_id.get(&profile[index].entity).is_some_and(|entity| {
            matches!(
                *entity.geometry.definition(),
                SketchGeometryDefinition::Arc { .. }
            )
        });
        if !is_arc {
            continue;
        }
        let previous = &profile[(index + count - 1) % count];
        let next = &profile[(index + 1) % count];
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
        for third in &rest[second_index + 1..] {
            let determinant = 2.0
                * (first.u * (second.v - third.v)
                    + second.u * (third.v - first.v)
                    + third.u * (first.v - second.v));
            if !determinant.is_finite() || determinant.abs() <= tolerance * tolerance {
                continue;
            }
            let first_norm = first.u * first.u + first.v * first.v;
            let second_norm = second.u * second.u + second.v * second.v;
            let third_norm = third.u * third.u + third.v * third.v;
            let center = Point2::new(
                (first_norm * (second.v - third.v)
                    + second_norm * (third.v - first.v)
                    + third_norm * (first.v - second.v))
                    / determinant,
                (first_norm * (third.u - second.u)
                    + second_norm * (first.u - third.u)
                    + third_norm * (second.u - first.u))
                    / determinant,
            );
            let radius = (first.u - center.u).hypot(first.v - center.v);
            if radius.is_finite()
                && radius > tolerance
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

/// The first node of each record.
fn nodes_by_record(nodes: &[Node]) -> HashMap<&str, &Node> {
    let mut by_record = HashMap::new();
    for node in nodes {
        by_record.entry(node.native_ref.as_str()).or_insert(node);
    }
    by_record
}

/// The u axis that an offset plane stores with its own frame (`sldprt.md` §2,
/// offset reference planes). The decoder takes it only when the stored normal
/// points the way of the normal the plane inherits and the axis lies in that
/// plane, so that the derived frame stays admissible.
fn stored_offset_plane_u_axis(
    (normal, u_axis): (Vector3, Vector3),
    inherited_normal: Vector3,
) -> Option<Vector3> {
    let lengths = [inherited_normal.norm(), normal.norm(), u_axis.norm()];
    if !lengths
        .iter()
        .all(|length| length.is_finite() && *length > f64::EPSILON)
    {
        return None;
    }
    let codirectional = inherited_normal.dot(normal)
        >= (1.0 - EPS_CURVES_STORED_OFFSET_PLANE_NORMAL) * lengths[0] * lengths[1];
    let in_plane = inherited_normal.dot(u_axis).abs()
        <= EPS_CURVES_STORED_OFFSET_PLANE_U_AXIS * lengths[0] * lengths[2];
    (codirectional && in_plane).then_some(u_axis)
}

/// The frame that the node states for its plane.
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

pub(super) fn sketch_plane_frames(
    nodes: &[Node],
    histories: &[crate::records::FeatureHistory],
) -> HashMap<u32, SketchPlaneFrame> {
    let by_record = nodes_by_record(nodes);
    let mut source_by_node = HashMap::new();
    for feature in histories.iter().flat_map(|history| &history.features) {
        let Some((id, source)) = by_record
            .get(feature.id.as_str())
            .and_then(|node| Some((node.id.as_str(), feature.source_value()?)))
        else {
            continue;
        };
        source_by_node.entry(id).or_insert(source);
    }
    let mut frames_by_node = HashMap::new();
    for node in nodes {
        if let Some(frame) = stated_plane_frame(node) {
            frames_by_node.insert(node.id.as_str(), frame);
        }
    }
    loop {
        let mut derived = Vec::new();
        for node in nodes
            .iter()
            .filter(|node| !frames_by_node.contains_key(node.id.as_str()))
        {
            let Role::Plane(Plane::Offset {
                reference: Some(reference),
                distance,
                stored,
            }) = &node.role
            else {
                continue;
            };
            let frame = match reference {
                PlaneReference::Feature(plane) => frames_by_node.get(plane.as_str()).copied(),
                PlaneReference::Support(frame) => Some(SketchPlaneFrame::from_frame(
                    (
                        frame.origin().get(),
                        frame.normal().get(),
                        frame.u_axis().get(),
                    ),
                    SketchPlaneUAxisSource::ResolvedSupportPlane,
                )),
                PlaneReference::Face => None,
            };
            let Some(frame) = frame else {
                continue;
            };
            derived.push((
                node.id.as_str(),
                SketchPlaneFrame {
                    origin: Point3::new(
                        frame.origin.x + frame.normal.x * distance.get(),
                        frame.origin.y + frame.normal.y * distance.get(),
                        frame.origin.z + frame.normal.z * distance.get(),
                    ),
                    u_axis: stored
                        .and_then(|stored| stored_offset_plane_u_axis(stored, frame.normal))
                        .unwrap_or(frame.u_axis),
                    principal: None,
                    ..frame
                },
            ));
        }
        if derived.is_empty() {
            break;
        }
        for (id, frame) in derived {
            frames_by_node.insert(id, frame);
        }
    }
    let mut frames = HashMap::new();
    for (node, source) in source_by_node {
        let Some(frame) = frames_by_node.get(node).copied() else {
            continue;
        };
        frames.insert(source, frame);
    }
    frames
}

pub(crate) fn lane_sketch_plane_frames(
    nodes: &[Node],
    histories: &[crate::records::FeatureHistory],
    lane: &FeatureInputLane,
) -> HashMap<u32, SketchPlaneFrame> {
    let mut frames = sketch_plane_frames(nodes, histories);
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
            frames.entry(source).or_insert(*frame);
        }
    }
    frames
}

pub(super) fn ordered_rectangle_corners(points: &[Point2]) -> Option<[Point2; 4]> {
    let [_, _, _, _] = points else {
        return None;
    };
    let mut u = points.iter().map(|point| point.u).collect::<Vec<_>>();
    u.sort_by(f64::total_cmp);
    u.dedup();
    let mut v = points.iter().map(|point| point.v).collect::<Vec<_>>();
    v.sort_by(f64::total_cmp);
    v.dedup();
    let ([u0, u1], [v0, v1]) = (u.as_slice(), v.as_slice()) else {
        return None;
    };
    let corners = [
        Point2::new(*u0, *v0),
        Point2::new(*u1, *v0),
        Point2::new(*u1, *v1),
        Point2::new(*u0, *v1),
    ];
    corners
        .iter()
        .all(|corner| points.iter().filter(|point| *point == corner).count() == 1)
        .then_some(corners)
}

fn ordered_tolerant_rectangle_corners(points: &[Point2]) -> Option<[Point2; 4]> {
    let [_, _, _, _] = points else {
        return None;
    };
    let mut u = points.iter().map(|point| point.u).collect::<Vec<_>>();
    u.sort_by(f64::total_cmp);
    u.dedup_by(|left, right| same_dimension_length(*left, *right));
    let mut v = points.iter().map(|point| point.v).collect::<Vec<_>>();
    v.sort_by(f64::total_cmp);
    v.dedup_by(|left, right| same_dimension_length(*left, *right));
    let ([u0, u1], [v0, v1]) = (u.as_slice(), v.as_slice()) else {
        return None;
    };
    let corners = [
        Point2::new(*u0, *v0),
        Point2::new(*u1, *v0),
        Point2::new(*u1, *v1),
        Point2::new(*u0, *v1),
    ];
    corners
        .iter()
        .all(|corner| {
            points
                .iter()
                .filter(|point| {
                    same_dimension_length(point.u, corner.u)
                        && same_dimension_length(point.v, corner.v)
                })
                .count()
                == 1
        })
        .then_some(corners)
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
    roster.sort_unstable_by_key(|left| left.offset());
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
                alternate_locus: payload.get(offset + 23..offset + 27)
                    == Some(&[0x05, 0x00, 0x01, 0x00]),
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
    let mut current_code_count = 0;
    let mut code_one_count = 0;
    let mut code_two_count = 0;
    for code in records.iter().filter_map(|record| match record {
        RectangleLineRecord::CurrentWide { code, .. } => *code,
        RectangleLineRecord::Indexed { .. } => None,
    }) {
        current_code_count += 1;
        code_one_count += usize::from(code == 1);
        code_two_count += usize::from(code == 2);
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
    vertices[..edge_count * 2].sort_unstable();
    let mut unique_vertices = [0u32; 4];
    let mut vertex_count = 0;
    for vertex in &vertices[..edge_count * 2] {
        if vertex_count == 0 || unique_vertices[vertex_count - 1] != *vertex {
            if vertex_count == unique_vertices.len() {
                return None;
            }
            unique_vertices[vertex_count] = *vertex;
            vertex_count += 1;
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
    let mut known_count = 0;
    for vertex in vertices {
        let candidate = (|| {
            let marker = match endpoint_space {
                EndpointSpace::Roster => *roster.get(usize::try_from(*vertex).ok()?)?,
                EndpointSpace::Object => {
                    let mut candidates = markers.iter().copied().filter(|marker| {
                        marker.object_index() == Some(*vertex)
                            && marker.coordinates_m.is_some()
                            && matches!(
                                marker.kind(),
                                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
                            )
                    });
                    let marker = candidates.next()?;
                    candidates.next().is_none().then_some(marker)?
                }
            };
            (matches!(
                marker.kind(),
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            ) && marker.coordinates_m.is_some())
            .then_some((*vertex, marker.coordinates_m?.get()))
        })();
        if let Some(candidate) = candidate {
            known[known_count] = candidate;
            known_count += 1;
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
        [_, _, _] => {
            let axis_aligned = (|| {
                let mut u = [0.0; 3];
                let mut v = [0.0; 3];
                let mut u_len = 0;
                let mut v_len = 0;
                for (_, [point_u, point_v]) in known {
                    if u[..u_len]
                        .iter()
                        .all(|candidate| !same_dimension_length(*candidate, *point_u))
                    {
                        u[u_len] = *point_u;
                        u_len += 1;
                    }
                    if v[..v_len]
                        .iter()
                        .all(|candidate| !same_dimension_length(*candidate, *point_v))
                    {
                        v[v_len] = *point_v;
                        v_len += 1;
                    }
                }
                u[..u_len].sort_by(f64::total_cmp);
                v[..v_len].sort_by(f64::total_cmp);
                let ([u0, u1], [v0, v1]) = (&u[..u_len], &v[..v_len]) else {
                    return None;
                };
                let products = [
                    Point2::new(*u0, *v0),
                    Point2::new(*u1, *v0),
                    Point2::new(*u1, *v1),
                    Point2::new(*u0, *v1),
                ];
                let mut occupied = [false; 4];
                for (_, [point_u, point_v]) in known {
                    let mut matches = products.iter().enumerate().filter(|(_, product)| {
                        same_dimension_length(product.u, *point_u)
                            && same_dimension_length(product.v, *point_v)
                    });
                    let (index, _) = matches.next()?;
                    if matches.next().is_some() || occupied[index] {
                        return None;
                    }
                    occupied[index] = true;
                }
                (occupied.iter().filter(|occupied| **occupied).count() == 3).then_some(products)
            })();
            if let Some(corners) = axis_aligned {
                corners
            } else {
                let missing = *vertices
                    .iter()
                    .find(|vertex| known.iter().all(|(known, _)| known != *vertex))?;
                let mut neighbors = edges
                    .iter()
                    .filter(|edge| edge.contains(&missing))
                    .map(|edge| edge[usize::from(edge[0] == missing)]);
                let (Some(first_neighbor), Some(second_neighbor), None) =
                    (neighbors.next(), neighbors.next(), neighbors.next())
                else {
                    return None;
                };
                let opposite = *vertices.iter().find(|vertex| {
                    **vertex != missing && **vertex != first_neighbor && **vertex != second_neighbor
                })?;
                let coordinates = |vertex| {
                    known
                        .iter()
                        .find_map(|(known, coordinates)| (*known == vertex).then_some(*coordinates))
                };
                let [first_u, first_v] = coordinates(first_neighbor)?;
                let [second_u, second_v] = coordinates(second_neighbor)?;
                let [opposite_u, opposite_v] = coordinates(opposite)?;
                let inferred = [
                    first_u + second_u - opposite_u,
                    first_v + second_v - opposite_v,
                ];
                let [(_, first), (_, second), (_, third)] = known else {
                    return None;
                };
                [
                    Point2::new(first[0], first[1]),
                    Point2::new(second[0], second[1]),
                    Point2::new(third[0], third[1]),
                    Point2::new(inferred[0], inferred[1]),
                ]
            }
        }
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
        ordered_tolerant_rectangle_corners(&corners)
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
    if !compact_legacy_marker_body(payload, offset)
        || marker_native_code(payload, offset) != Some(1)
        || marker_profile_curve_role(payload, offset) != Some(1)
        || payload.get(offset + 25..offset + 27) != Some(&1u16.to_le_bytes())
        || payload.get(offset + 31..offset + 42) != Some(&[0x04, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])
        || payload.get(offset + 46..offset + 50) != Some(&1u32.to_le_bytes())
        || payload.get(offset + 50..offset + 58) != Some(&(-1.0f64).to_le_bytes())
    {
        return None;
    }
    one_based_u16_endpoint_pair(payload, offset, 42)
        .filter(|endpoints| endpoints[0] != endpoints[1])
}

pub(super) fn legacy_extended_rectangle_line_endpoints(
    payload: &[u8],
    offset: usize,
) -> Option<[u32; 2]> {
    if payload.get(offset..offset + LEGACY_EXTENDED_SKETCH_MARKER.len())
        != Some(LEGACY_EXTENDED_SKETCH_MARKER)
        || payload.get(offset + 5..offset + 13) != Some(&[0xff; 8])
        || payload.get(offset + 13..offset + 17) != Some(&[0x00, 0x00, 0x80, 0xbf])
        || !matches!(marker_native_code(payload, offset), Some(1 | 2))
        || payload.get(offset + 23..offset + 27) != Some(&[0x04, 0x00, 0x02, 0x00])
        || payload.get(offset + 27..offset + 29) != Some(&1u16.to_le_bytes())
        || payload.get(offset + 29..offset + 31) != Some(&1u16.to_le_bytes())
        || payload.get(offset + 31..offset + 39)
            != Some(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00])
        || payload.get(offset + 48..offset + 56) != Some(&1.0f64.to_le_bytes())
        || payload.get(offset + 60..offset + 64) != Some(&1u32.to_le_bytes())
        || payload.get(offset + 64..offset + 72) != Some(&(-1.0f64).to_le_bytes())
        || payload.get(offset + 72..offset + 74) != Some(&[0; 2])
    {
        return None;
    }
    let endpoint = |relative: usize| View::u16_le_at(payload, offset + relative).map(u32::from);
    let endpoints = [endpoint(56)?, endpoint(58)?];
    let terminal_state = View::u16_le_at(payload, offset + 74)?;
    let continued = offset
        .checked_add(84)
        .is_some_and(|at| sketch_marker_prefix_at(payload, at));
    let terminal = payload.get(offset + 72..offset + 84) == Some(&[0; 12]);
    (matches!(terminal_state, 0 | 2) && endpoints[0] != endpoints[1] && (continued || terminal))
        .then_some(endpoints)
}

pub(super) fn current_compact_rectangle_line_endpoints(
    payload: &[u8],
    offset: usize,
) -> Option<[u32; 2]> {
    if payload.get(offset..offset + SKETCH_MARKER.len()) != Some(SKETCH_MARKER)
        || payload.get(offset + 5..offset + 13) != Some(&[0xff; 8])
        || payload.get(offset + 13..offset + 17) != Some(&[0x00, 0x00, 0x80, 0xbf])
        || !matches!(marker_native_code(payload, offset), Some(1 | 2))
        || !matches!(
            payload.get(offset + 23..offset + 27),
            Some([0x04, 0x00, 0x02, 0x00] | [0x05, 0x00, 0x01, 0x00])
        )
        || marker_profile_curve_role(payload, offset) != Some(1)
        || payload.get(offset + 29..offset + 31) != Some(&1u16.to_le_bytes())
        || payload.get(offset + 31..offset + 39)
            != Some(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00])
        || payload.get(offset + 48..offset + 56) != Some(&1.0f64.to_le_bytes())
        || payload.get(offset + 60..offset + 64) != Some(&1u32.to_le_bytes())
        || payload.get(offset + 64..offset + 72) != Some(&(-1.0f64).to_le_bytes())
        || payload.get(offset + 72..offset + 74) != Some(&[0; 2])
    {
        return None;
    }
    let endpoints = one_based_u16_endpoint_pair(payload, offset, 56)?;
    let terminal_state = View::u16_le_at(payload, offset + 74)?;
    let continued = offset
        .checked_add(84)
        .is_some_and(|at| sketch_marker_prefix_at(payload, at));
    let terminal = payload.get(offset + 72..offset + 84) == Some(&[0; 12]);
    (matches!(terminal_state, 0 | 2) && endpoints[0] != endpoints[1] && (continued || terminal))
        .then_some(endpoints)
}

pub(super) fn current_wide_rectangle_line_endpoints(
    payload: &[u8],
    offset: usize,
) -> Option<[u32; 2]> {
    if payload.get(offset..offset + SKETCH_MARKER.len()) != Some(SKETCH_MARKER)
        || !matches!(marker_native_code(payload, offset), Some(1 | 2))
        || !matches!(
            payload.get(offset + 23..offset + 27),
            Some([0x04, 0x00, 0x02, 0x00] | [0x05, 0x00, 0x01, 0x00])
        )
        || marker_profile_curve_role(payload, offset) != Some(1)
        || payload.get(offset + 29..offset + 31) != Some(&1u16.to_le_bytes())
        || payload.get(offset + 31..offset + 39)
            != Some(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00])
        || payload.get(offset + 48..offset + 56) != Some(&1.0f64.to_le_bytes())
        || wide_indexed_curve_endpoint_indices(payload, offset).is_none()
        || !offset
            .checked_add(92)
            .is_some_and(|at| sketch_marker_prefix_at(payload, at))
    {
        return None;
    }
    let endpoint = |relative: usize| View::u16_le_at(payload, offset + relative).map(u32::from);
    let endpoints = [endpoint(64)?, endpoint(66)?];
    (endpoints[0] != endpoints[1]).then_some(endpoints)
}

pub(super) fn legacy_extended_rectangle_diagonal_endpoint(
    payload: &[u8],
    marker: &SketchInputEntity,
) -> Option<cadmpeg_ir::units::FiniteVector<2>> {
    let offset = usize::try_from(marker.offset()).ok()?;
    if marker.kind() != SketchInputKind::LineOrCircle
        || payload.get(offset..offset + LEGACY_EXTENDED_SKETCH_MARKER.len())
            != Some(LEGACY_EXTENDED_SKETCH_MARKER)
        || payload.get(offset + 5..offset + 13) != Some(&[0xff; 8])
        || payload.get(offset + 13..offset + 17) != Some(&[0x00, 0x00, 0x80, 0xbf])
        || marker_native_code(payload, offset) != Some(2)
        || payload.get(offset + 23..offset + 27) != Some(&[0x04, 0x00, 0x02, 0x00])
        || marker_profile_curve_role(payload, offset) != Some(1)
        || payload.get(offset + 29..offset + 31) != Some(&[0; 2])
        || payload.get(offset + 31..offset + 39)
            != Some(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00])
        || payload.get(offset + 48..offset + 56) != Some(&1.0f64.to_le_bytes())
        || payload.get(offset + 56..offset + 58) != Some(&[0x1e, 0x00])
    {
        return None;
    }
    let (first, second, tail_valid) = if payload.get(offset + 74..offset + 78)
        == Some(&[0x00, 0x00, 0x03, 0x00])
    {
        let identity_end = payload.get(offset + 100..offset + 136) == Some(&[0; 36])
            && payload.get(offset + 136..offset + 140) == Some(&1u32.to_le_bytes())
            && payload.get(offset + 140..offset + 142) == Some(&[0; 2])
            && payload
                .get(offset + 142..offset + 146)
                .is_some_and(|identity| identity != [0; 4] && identity != [0xff; 4])
            && offset
                .checked_add(146)
                .is_some_and(|at| sketch_marker_prefix_at(payload, at));
        let terminal_end = payload.get(offset + 100..offset + 142) == Some(&[0; 42])
            && payload.get(offset + 142..offset + 146) == Some(&[0xff; 4])
            && offset
                .checked_add(146)
                .is_some_and(|at| sketch_marker_prefix_at(payload, at));
        (
            payload.get(offset + 78..offset + 86)?,
            payload.get(offset + 86..offset + 94)?,
            payload.get(offset + 94..offset + 100) == Some(&[0x00, 0x00, 0xfe, 0xff, 0xff, 0xff])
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
    finite_coordinate_pair(payload, offset + 58)
}

pub(super) fn unique_dimensioned_rectangle_markers<'a>(
    markers: &[&'a SketchInputEntity],
    dimensions_mm: &[f64],
) -> Option<[&'a SketchInputEntity; 4]> {
    const NATIVE_TO_IR: f64 = 1000.0;
    const QUANTUM: f64 = EPS_CURVE_POSITION;
    if dimensions_mm.len() < 2 {
        return None;
    }
    // A corner is a grid cell that holds exactly one marker.
    let mut cells = HashMap::<(i64, i64), Option<&'a SketchInputEntity>>::new();
    for marker in markers {
        let Some([u, v]) = marker
            .coordinates_m
            .map(cadmpeg_ir::units::FiniteVector::get)
        else {
            continue;
        };
        let Some(cell) = quantize(Point2::new(u * NATIVE_TO_IR, v * NATIVE_TO_IR), QUANTUM).cells()
        else {
            continue;
        };
        cells
            .entry(cell)
            .and_modify(|slot| *slot = None)
            .or_insert(Some(*marker));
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
    // The dimensions whose length a span of grid cells matches, by span.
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
    // Two distinct dimensions give the two spans.
    let distinct_pair = |first: &[usize], second: &[usize]| {
        first
            .iter()
            .any(|left| second.iter().any(|right| left != right))
    };
    let mut selected = None;
    for (&v0, lower) in &rows {
        for (first_u_index, &u0) in lower.iter().enumerate() {
            for &u1 in &lower[first_u_index + 1..] {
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
                    let rectangle = [(u0, v0), (u1, v0), (u1, v1), (u0, v1)]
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

fn ordered_compact_line_profile(
    ctx: &DecodeContext<'_>,
    lines: &[(
        SketchEntityId,
        &SketchInputEntity,
        &SketchInputEntity,
        Point2,
        Point2,
    )],
) -> Result<Option<Vec<SketchEntityUse>>, CodecError> {
    if lines.len() < 3 {
        return Ok(None);
    }
    let mut used = ctx.alloc_filled(lines.len(), false, "SLDPRT compact line profile usage")?;
    let mut profile = Vec::new();
    let Some(first) = lines.first() else {
        return Ok(None);
    };
    used[0] = true;
    profile.push(SketchEntityUse {
        entity: first.0.clone(),
        reversed: false,
    });
    let origin = first.3;
    let mut current = first.4;
    while profile.len() < lines.len() {
        let mut candidates = lines.iter().enumerate().filter_map(|(index, line)| {
            if used[index] {
                None
            } else if line.3 == current {
                Some((index, false, line.4))
            } else if line.4 == current {
                Some((index, true, line.3))
            } else {
                None
            }
        });
        let Some(candidate) = candidates.next() else {
            return Ok(None);
        };
        if candidates.next().is_some() {
            return Ok(None);
        }
        used[candidate.0] = true;
        profile.push(SketchEntityUse {
            entity: lines[candidate.0].0.clone(),
            reversed: candidate.1,
        });
        current = candidate.2;
    }
    Ok((current == origin).then_some(profile))
}

pub(super) fn complete_ordered_compact_line_profile(
    ctx: &DecodeContext<'_>,
    lines: &[(
        SketchEntityId,
        &SketchInputEntity,
        &SketchInputEntity,
        Point2,
        Point2,
    )],
    marker_count: usize,
) -> Result<Option<Vec<SketchEntityUse>>, CodecError> {
    if lines.len() != marker_count {
        return Ok(None);
    }
    ordered_compact_line_profile(ctx, lines)
}

pub(super) fn compact_line_region_addresses(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
) -> Result<Option<Vec<u16>>, CodecError> {
    const NAME: &[u8] = b"moSketchRegion_c";
    let mut matches = payload
        .windows(NAME.len())
        .enumerate()
        .filter_map(|(offset, bytes)| (bytes == NAME).then_some(offset));
    let Some(offset) = matches.next() else {
        return Ok(None);
    };
    if matches.next().is_some() {
        return Ok(None);
    }
    let Some(header) = offset.checked_add(NAME.len()) else {
        return Ok(None);
    };
    let Some(region_token) = View::u16_le_at(payload, header) else {
        return Ok(None);
    };
    if region_token == 0 {
        return Ok(None);
    }
    let Some(count) = View::u16_le_at(payload, header + 2).map(usize::from) else {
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
        let Some(entry) = header.checked_add(4 + index * 12) else {
            return Ok(None);
        };
        let Some(token) = View::u16_le_at(payload, entry) else {
            return Ok(None);
        };
        if !matches!(token, 0x80e1 | 0x8386 | 0xbc87)
            || entry_token.is_some_and(|existing| existing != token)
            || payload.get(entry + 4..entry + 8) != Some(&[0xff; 4])
            || payload.get(entry + 8..entry + 12) != Some(&[0; 4])
        {
            return Ok(None);
        }
        entry_token = Some(token);
        let Some(address) = View::u16_le_at(payload, entry + 2) else {
            return Ok(None);
        };
        *slot = address;
    }
    let mut seen = ctx.alloc_filled(count, false, "validate SLDPRT compact region addresses")?;
    for address in &addresses {
        let Some(index) = usize::from(*address)
            .checked_sub(1)
            .filter(|index| *index < count)
        else {
            return Ok(None);
        };
        if seen[index] {
            return Ok(None);
        }
        seen[index] = true;
    }
    Ok(Some(addresses))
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
                || View::u32_le_at(trailer, 6)? != u32::try_from(count + 2).ok()?
                || trailer.get(10..14)? != [0xff; 4]
                || trailer.get(14..22)?.iter().any(|byte| *byte != 0)
                || View::u32_le_at(trailer, 22)? != u32::try_from(count + 1).ok()?
                || View::u32_le_at(trailer, 26)? != u32::try_from(count + 1).ok()?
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
            let parsed =
                View::u32_le_at(bytes, 2 + index * 4).and_then(|value| u16::try_from(value).ok());
            let Some(parsed) = parsed else {
                valid = false;
                break;
            };
            let Some(position) = usize::from(parsed)
                .checked_sub(1)
                .filter(|value| *value < count)
            else {
                valid = false;
                break;
            };
            if seen[position] {
                valid = false;
                break;
            }
            seen[position] = true;
            *address = parsed;
        }
        if !valid {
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
