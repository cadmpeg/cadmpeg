// SPDX-License-Identifier: Apache-2.0
//! Section geometry conversion from live and saved section entities.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::axis::SectionAxis;
use crate::vecmath::points_agree_within;

use std::collections::{BTreeMap, BTreeSet};

use crate::decode::section::{distinct_section_endpoints, SectionGeometry, SectionUse};
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::sketch::EllipseAxes;
use cadmpeg_ir::design::regions::chains::{chains, Chain};
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::ccw_range;
use cadmpeg_ir::numeric::planar::segment::on_circle;
use cadmpeg_ir::scalar::{Angle, FinitePoint2, FiniteVector, Length, PositiveLength};

use super::super::sketch_ids::sketch_entity_id;
use super::radii::trim_segment_id;
use super::skamp::section_line_entity_fixed_coordinate;
use crate::decode::sketch_transfer::identity::{
    saved_section_entities, saved_section_internal_id_is_unique,
    saved_section_ordinary_geometry_allowed,
};
use crate::decode::sketch_transfer::loci::section_saved_entity;
use crate::decode::sketch_transfer::profiles::chain_uses;

const EPS_POINT_NONZERO: f64 = 1.0e-12;
const EPS_ARC_PARAMETER_ANGLE: f64 = 1.0e-6;
const EPS_RADIUS_AGREEMENT: f64 = 1.0e-9;
const EPS_DENOMINATOR_NONZERO: f64 = 1.0e-12;
const EPS_SECTION_FRAME_ORTHONORMAL: f64 = 1.0e-9;
const EPS_PARAMETER_AGREEMENT: f64 = 1.0e-9;
const EPS_PARAMETER_FULL_TURN: f64 = 1.0e-9;
const EPS_ANGLE_FULL_TURN: f64 = 1.0e-12;

pub(in crate::decode) fn section_line_geometry(
    points: &BTreeMap<u32, [f64; 2]>,
    segment: &crate::feature::definitions::FeatureSegment,
) -> Option<SectionGeometry> {
    let crate::feature::definitions::FeatureSegmentKind::Line([start, end]) = segment.kind else {
        return None;
    };
    let (start, end) = (*points.get(&start)?, *points.get(&end)?);
    SectionGeometry::line(Point2::new(start[0], start[1]), Point2::new(end[0], end[1])).ok()
}

pub(in crate::decode) fn section_point_id_geometry(
    points: &BTreeMap<u32, [f64; 2]>,
    point: u32,
) -> Option<SectionGeometry> {
    let position = points.get(&point)?;
    SectionGeometry::point(Point2::new(position[0], position[1])).ok()
}

pub(in crate::decode) fn section_arc_geometry(
    points: &BTreeMap<u32, [f64; 2]>,
    segment: &crate::feature::definitions::FeatureSegment,
) -> Option<SectionGeometry> {
    (matches!(
        segment.kind,
        crate::feature::definitions::FeatureSegmentKind::Arc(_)
    ) && segment.arc_orientation == Some(0))
    .then_some(())?;
    let center = points.get(&segment.center_id?)?;
    let first = points.get(&segment.point_ids()[0])?;
    let second = points.get(&segment.point_ids()[1])?;
    let radius = (first[0] - center[0]).portable_hypot(first[1] - center[1]);
    (radius > EPS_POINT_NONZERO).then_some(())?;
    SectionArcCarrier::new(*center, radius)?.arc(*first, *second)
}

pub(in crate::decode) fn section_circle_geometry(
    points: &BTreeMap<u32, [f64; 2]>,
    radii: &BTreeMap<u32, f64>,
    segment: &crate::feature::definitions::FeatureCircleSegment,
) -> Option<SectionGeometry> {
    let center = points.get(&segment.center_id)?;
    let radius = *radii.get(&segment.radius_ref)?;
    SectionGeometry::circle(Point2::new(center[0], center[1]), Length::new(radius)?).ok()
}

pub(in crate::decode) fn section_centered_line_geometry(
    points: &BTreeMap<u32, [f64; 2]>,
    segment: &crate::feature::definitions::FeatureCenteredLineSegment,
) -> Option<SectionGeometry> {
    let start = points.get(&0)?;
    let end = points.get(&1)?;
    let center = points.get(&segment.center_id)?;
    let scale = start
        .iter()
        .chain(end)
        .chain(center)
        .map(|value| value.abs())
        .fold(1.0, f64::max);
    ((end[0] - start[0]).portable_hypot(end[1] - start[1]) > EPS_POINT_NONZERO * scale)
        .then_some(())?;
    ((start[0] + end[0] - 2.0 * center[0]).portable_hypot(start[1] + end[1] - 2.0 * center[1])
        <= EPS_RADIUS_AGREEMENT * scale)
        .then_some(())?;
    SectionGeometry::line(Point2::new(start[0], start[1]), Point2::new(end[0], end[1])).ok()
}

pub(in crate::decode) fn section_reference_line_geometry(
    points: &BTreeMap<u32, [f64; 2]>,
    segment: &crate::feature::definitions::FeatureReferenceLineSegment,
) -> Option<SectionGeometry> {
    let [Some(start_id), Some(end_id)] = segment.point_ids else {
        return None;
    };
    let (start, end) = (*points.get(&start_id)?, *points.get(&end_id)?);
    let (start, end) =
        distinct_section_endpoints(Point2::new(start[0], start[1]), Point2::new(end[0], end[1]))?;
    SectionGeometry::reference_line(start, Point2::new(end.u - start.u, end.v - start.v)).ok()
}

pub(in crate::decode) fn section_axis_aligned_reference_line(
    axis: SectionAxis,
    value: f64,
) -> Option<SectionGeometry> {
    let (origin, direction) = match axis {
        SectionAxis::U => (Point2::new(value, 0.0), Point2::new(0.0, 1.0)),
        SectionAxis::V => (Point2::new(0.0, value), Point2::new(1.0, 0.0)),
    };
    SectionGeometry::reference_line(origin, direction).ok()
}

pub(in crate::decode) fn resolved_section_reference_line_geometry(
    definition: &crate::feature::definitions::FeatureDefinition,
    variable_points: &BTreeMap<u32, [Option<f64>; 2]>,
    points: &BTreeMap<u32, [f64; 2]>,
    segment: &crate::feature::definitions::FeatureReferenceLineSegment,
) -> Option<SectionGeometry> {
    if let Some(geometry) = section_reference_line_geometry(points, segment) {
        return Some(geometry);
    }
    let [Some(start_id), Some(end_id)] = segment.point_ids else {
        return None;
    };
    let fixed_coordinate = section_line_entity_fixed_coordinate(definition, segment.external_id)?;
    (|| {
        let [Some(first), Some(second)] =
            [start_id, end_id].map(|point| variable_points.get(&point)?[fixed_coordinate.index()])
        else {
            return None;
        };
        let scale = first.abs().max(second.abs()).max(1.0);
        ((first - second).abs() <= EPS_PARAMETER_AGREEMENT * scale)
            .then(|| section_axis_aligned_reference_line(fixed_coordinate, first))
            .flatten()
    })()
}

pub(in crate::decode) fn section_segment_geometry(
    points: &BTreeMap<u32, [f64; 2]>,
    segment: &crate::feature::definitions::FeatureSegment,
) -> Option<SectionGeometry> {
    section_line_geometry(points, segment)
        .or_else(|| section_arc_geometry(points, segment))
        .or_else(|| {
            let crate::feature::definitions::FeatureSegmentKind::Point(point) = segment.kind else {
                return None;
            };
            section_point_id_geometry(points, point)
        })
}

pub(in crate::decode) fn saved_section_line_geometry(
    definition: &crate::feature::definitions::FeatureDefinition,
    segment: &crate::feature::definitions::FeatureSegment,
) -> Option<SectionGeometry> {
    matches!(
        segment.kind,
        crate::feature::definitions::FeatureSegmentKind::Line(_)
    )
    .then_some(())?;
    saved_section_ordinary_geometry_allowed(definition, segment).then_some(())?;
    let order_table = definition.order_table.as_ref()?;
    let ordered = |external_id: u32| {
        order_table
            .rows
            .iter()
            .any(|row| row.external_id == external_id)
    };
    let internal_id = order_table
        .internal_id(segment.external_id)
        .or_else(|| {
            (!ordered(segment.external_id)).then_some(())?;
            let segment_table = definition.segments.as_ref()?;
            segment_table.is_complete().then_some(())?;
            let position = segment_table
                .rows
                .ordinary()
                .position(|candidate| candidate.external_id == segment.external_id)?;
            let previous = segment_table
                .rows
                .ordinary()
                .take(position)
                .filter_map(|candidate| order_table.internal_id(candidate.external_id))
                .last()?;
            let next = segment_table
                .rows
                .ordinary()
                .skip(position.checked_add(1_usize)?)
                .find_map(|candidate| order_table.internal_id(candidate.external_id))?;
            let internal_id = previous.checked_add(1)?;
            (next == internal_id.checked_add(1)?
                && saved_section_entities(definition).any(|entity| {
                    matches!(entity, crate::feature::definitions::FeatureSavedEntity::Line(line) if line.entity_id == internal_id)
                }))
            .then_some(internal_id)
        })
        .or_else(|| {
            order_table.is_complete().then_some(())?;
            let trimmed = definition.trim_entities.as_ref()?;
            (trimmed.has_complete_bucket_frame() && trimmed.has_unique_external_ids())
                .then_some(())?;
            let segment_table = definition.segments.as_ref()?;
            segment_table.is_complete().then_some(())?;
            let external_id = cadmpeg_core::decode::exactly_one(segment_table.rows.ordinary()
                .filter(|candidate| {
                    matches!(candidate.kind, crate::feature::definitions::FeatureSegmentKind::Line(_))
                        && trimmed.rows.iter().filter_map(|row| trim_segment_id(definition, row))
                            .any(|id| id == candidate.external_id)
                        && !ordered(candidate.external_id)
                })
                .map(|candidate| candidate.external_id))?;
            let internal_id = cadmpeg_core::decode::exactly_one(saved_section_entities(definition)
                .filter_map(|entity| match entity {
                    crate::feature::definitions::FeatureSavedEntity::Line(line)
                        if !order_table.rows.iter().any(|row| row.internal_id == line.entity_id) =>
                    {
                        Some(line.entity_id)
                    }
                    _ => None,
                }))?;
            (external_id == segment.external_id).then_some(internal_id)
        });
    let internal_id = internal_id?;
    saved_section_internal_id_is_unique(definition, internal_id).then_some(())?;
    let line = saved_section_entities(definition).find_map(|entity| match entity {
        crate::feature::definitions::FeatureSavedEntity::Line(line)
            if line.entity_id == internal_id =>
        {
            Some(line)
        }
        _ => None,
    })?;
    let [[Some(start_u), Some(start_v), _], [Some(end_u), Some(end_v), _]] = line.endpoints else {
        return None;
    };
    SectionGeometry::line(
        cadmpeg_ir::math::Point2::new(start_u, start_v),
        cadmpeg_ir::math::Point2::new(end_u, end_v),
    )
    .ok()
}

pub(super) fn saved_section_arc_record<'a>(
    definition: &'a crate::feature::definitions::FeatureDefinition,
    segment: &crate::feature::definitions::FeatureSegment,
) -> Option<&'a crate::feature::definitions::FeatureSavedArc> {
    (matches!(
        segment.kind,
        crate::feature::definitions::FeatureSegmentKind::Arc(_)
    ) && segment.arc_orientation == Some(0))
    .then_some(())?;
    saved_section_ordinary_geometry_allowed(definition, segment).then_some(())?;
    let internal_id = definition
        .order_table
        .as_ref()?
        .internal_id(segment.external_id)?;
    saved_section_internal_id_is_unique(definition, internal_id).then_some(())?;
    saved_section_entities(definition).find_map(|entity| match entity {
        crate::feature::definitions::FeatureSavedEntity::Arc(arc)
            if arc.entity_id == internal_id =>
        {
            Some(arc)
        }
        _ => None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::decode) struct SectionArcCarrier {
    pub(in crate::decode) center: FinitePoint2,
    pub(in crate::decode) radius: PositiveLength,
}

impl SectionArcCarrier {
    pub(in crate::decode) fn new(center: [f64; 2], radius: f64) -> Option<Self> {
        Some(Self {
            center: FinitePoint2::new(Point2::new(center[0], center[1]))?,
            radius: PositiveLength::new(radius)?,
        })
    }

    pub(in crate::decode) fn raw(self) -> ([f64; 2], f64) {
        let center = self.center.get();
        ([center.u, center.v], self.radius.get())
    }

    pub(super) fn holds(self, point: [f64; 2]) -> bool {
        let (center, radius) = self.raw();
        let distance = (point[0] - center[0]).portable_hypot(point[1] - center[1]);
        distance.is_finite()
            && (distance - radius).abs() <= EPS_RADIUS_AGREEMENT * radius.max(distance)
    }

    /// The carrier whose ends lie on the circle. A stored radius is the circle;
    /// without one, the first end supplies it. `None` where an end is off the circle.
    pub(in crate::decode) fn from_endpoints(
        center: [f64; 2],
        first: [f64; 2],
        second: [f64; 2],
        stored_radius: Option<f64>,
    ) -> Option<Self> {
        let first_radius = (first[0] - center[0]).portable_hypot(first[1] - center[1]);
        let radius = stored_radius.unwrap_or(first_radius);
        if !(radius.is_finite() && radius > EPS_POINT_NONZERO) {
            return None;
        }
        if stored_radius.is_some() {
            let second_radius = (second[0] - center[0]).portable_hypot(second[1] - center[1]);
            if !first_radius.is_finite()
                || !second_radius.is_finite()
                || (first_radius - second_radius).abs()
                    > EPS_RADIUS_AGREEMENT * first_radius.max(second_radius)
            {
                return None;
            }
        }
        let carrier = Self::new(center, radius)?;
        (carrier.holds(first) && carrier.holds(second)).then_some(carrier)
    }

    fn arc_angles(self, first: [f64; 2], second: [f64; 2]) -> Option<[Angle; 2]> {
        ccw_range(
            self.center.get(),
            Point2::new(first[0], first[1]),
            Point2::new(second[0], second[1]),
        )
    }

    /// The point halfway along the counterclockwise arc from `first` to `second`.
    pub(in crate::decode) fn midpoint(
        self,
        first: [f64; 2],
        second: [f64; 2],
    ) -> Option<FiniteVector<2>> {
        let [start, end] = self.arc_angles(first, second)?;
        let angle = f64::midpoint(start.get(), end.get());
        let (center, radius) = self.raw();
        let point = on_circle(Point2::new(center[0], center[1]), radius, angle);
        FiniteVector::new([point.u, point.v])
    }

    /// The arc with the ends `first` and `second`, which runs counterclockwise
    /// from the first to the second. `None` where an end is off the circle.
    pub(super) fn arc(self, first: [f64; 2], second: [f64; 2]) -> Option<SectionGeometry> {
        (self.holds(first) && self.holds(second)).then_some(())?;
        let [start_angle, end_angle] = self.arc_angles(first, second)?;
        Some(SectionGeometry::Arc {
            center: self.center,
            radius: self.radius,
            start_angle,
            end_angle,
        })
    }
}

pub(in crate::decode) fn saved_section_arc_carrier(
    definition: &crate::feature::definitions::FeatureDefinition,
    segment: &crate::feature::definitions::FeatureSegment,
) -> Option<SectionArcCarrier> {
    let arc = saved_section_arc_record(definition, segment)?;
    let carrier = saved_arc_carrier(arc)?;
    saved_arc_parameters_agree(arc, carrier).then_some(carrier)
}

fn saved_arc_parameters_agree(
    arc: &crate::feature::definitions::FeatureSavedArc,
    carrier: SectionArcCarrier,
) -> bool {
    let (center, _) = carrier.raw();
    arc.parameters
        .into_iter()
        .zip(arc.endpoints)
        .all(|(parameter, endpoint)| {
            let (Some(parameter), [Some(u), Some(v), _]) = (parameter, endpoint) else {
                return true;
            };
            let angle = (v - center[1]).portable_atan2(u - center[0]);
            let turn = f64::rem_euclid(parameter - angle, std::f64::consts::TAU);
            turn.min(std::f64::consts::TAU - turn) <= EPS_ARC_PARAMETER_ANGLE
        })
}

pub(in crate::decode) fn saved_arc_carrier(
    arc: &crate::feature::definitions::FeatureSavedArc,
) -> Option<SectionArcCarrier> {
    let [center_u, center_v, _] = arc.center;
    if let ([Some(center_u), Some(center_v)], Some(radius)) = (
        [center_u, center_v],
        arc.radius.filter(|radius| *radius > EPS_POINT_NONZERO),
    ) {
        return SectionArcCarrier::new([center_u, center_v], radius);
    }
    let [[Some(first_u), Some(first_v), _], [Some(second_u), Some(second_v), _]] = arc.endpoints
    else {
        return None;
    };
    let scale = [first_u, first_v, second_u, second_v]
        .into_iter()
        .map(f64::abs)
        .fold(1.0, f64::max);
    let [center_u, center_v] = match [center_u, center_v] {
        [Some(u), Some(v)] => [u, v],
        [Some(u), None] => {
            let denominator = 2.0 * (second_v - first_v);
            if denominator.abs() <= EPS_DENOMINATOR_NONZERO * scale {
                return None;
            }
            let v = ((second_u - u).mul_add(
                second_u - u,
                second_v * second_v - (first_u - u) * (first_u - u) - first_v * first_v,
            )) / denominator;
            [u, v]
        }
        [None, Some(v)] => {
            let denominator = 2.0 * (second_u - first_u);
            if denominator.abs() <= EPS_DENOMINATOR_NONZERO * scale {
                return None;
            }
            let u = ((second_v - v).mul_add(
                second_v - v,
                second_u * second_u - (first_v - v) * (first_v - v) - first_u * first_u,
            )) / denominator;
            [u, v]
        }
        [None, None] => return None,
    };
    SectionArcCarrier::from_endpoints(
        [center_u, center_v],
        [first_u, first_v],
        [second_u, second_v],
        arc.radius,
    )
}

pub(in crate::decode) fn saved_arc_geometry(
    arc: &crate::feature::definitions::FeatureSavedArc,
) -> Option<SectionGeometry> {
    let [[Some(first_u), Some(first_v), _], [Some(second_u), Some(second_v), _]] = arc.endpoints
    else {
        return None;
    };
    let carrier = saved_arc_carrier(arc)?;
    saved_arc_parameters_agree(arc, carrier).then_some(())?;
    carrier.arc([first_u, first_v], [second_u, second_v])
}

pub(in crate::decode) fn saved_section_arc(
    definition: &crate::feature::definitions::FeatureDefinition,
    segment: &crate::feature::definitions::FeatureSegment,
) -> Option<SectionGeometry> {
    saved_arc_geometry(saved_section_arc_record(definition, segment)?)
}

pub(in crate::decode) fn saved_section_segment_point_coordinates(
    definition: &crate::feature::definitions::FeatureDefinition,
    segment: &crate::feature::definitions::FeatureSegment,
) -> Option<impl Iterator<Item = (u32, [f64; 2])>> {
    let coordinates = match segment.kind {
        crate::feature::definitions::FeatureSegmentKind::Line(_) => {
            let geometry = saved_section_line_geometry(definition, segment)?;
            let [start, end] = saved_geometry_endpoints(&geometry)?;
            Some([
                Some((segment.point_ids()[0], start)),
                Some((segment.point_ids()[1], end)),
                None,
            ])
        }
        crate::feature::definitions::FeatureSegmentKind::Arc(_) => {
            let arc = saved_section_arc_record(definition, segment)?;
            saved_arc_geometry(arc)?;
            let center = saved_arc_carrier(arc)?.center.get();
            let [[Some(first_u), Some(first_v), _], [Some(second_u), Some(second_v), _]] =
                arc.endpoints
            else {
                return None;
            };
            Some([
                Some((segment.point_ids()[0], [first_u, first_v])),
                Some((segment.point_ids()[1], [second_u, second_v])),
                Some((segment.center_id?, [center.u, center.v])),
            ])
        }
        crate::feature::definitions::FeatureSegmentKind::Point(_) => None,
    };
    coordinates.map(|points| points.into_iter().flatten())
}

pub(in crate::decode) fn saved_section_circle_values(
    definition: &crate::feature::definitions::FeatureDefinition,
    segment: &crate::feature::definitions::FeatureCircleSegment,
) -> Option<([f64; 2], f64)> {
    let segments = definition.segments.as_ref()?;
    segments.rows.get(segment.external_id)?;
    let entity = section_saved_entity(definition, segment.external_id)?;
    let (_, geometry, _) = saved_section_entity_geometry(entity)?;
    let SectionGeometry::Circle { center, radius } = geometry else {
        return None;
    };
    Some(([center.u, center.v], radius.get()))
}

pub(in crate::decode) fn definition_saved_geometry(
    definition: &crate::feature::definitions::FeatureDefinition,
    entity: &crate::feature::definitions::FeatureSavedEntity,
) -> Option<(u32, SectionGeometry, usize)> {
    if let crate::feature::definitions::FeatureSavedEntity::Arc(arc) = entity {
        let segment = definition
            .order_table
            .as_ref()
            .and_then(|order| order.external_id(arc.entity_id))
            .and_then(|external_id| definition.segments.as_ref()?.unique_segment(external_id));
        if segment.is_some_and(|segment| {
            matches!(
                segment.kind,
                crate::feature::definitions::FeatureSegmentKind::Arc(_)
            ) && segment.arc_orientation != Some(0)
        }) {
            return None;
        }
    }
    saved_section_entity_geometry(entity)
}

pub(in crate::decode) fn saved_section_entity_geometry(
    entity: &crate::feature::definitions::FeatureSavedEntity,
) -> Option<(u32, SectionGeometry, usize)> {
    match entity {
        crate::feature::definitions::FeatureSavedEntity::Line(line) => {
            let [[Some(start_u), Some(start_v), _], [Some(end_u), Some(end_v), _]] = line.endpoints
            else {
                return None;
            };
            Some((
                line.entity_id,
                SectionGeometry::line(Point2::new(start_u, start_v), Point2::new(end_u, end_v))
                    .ok()?,
                line.offset,
            ))
        }
        crate::feature::definitions::FeatureSavedEntity::Arc(arc) => {
            Some((arc.entity_id, saved_arc_geometry(arc)?, arc.offset))
        }
        crate::feature::definitions::FeatureSavedEntity::Circle(circle) => {
            let ([Some(center_u), Some(center_v)], Some(radius)) = (
                [circle.center[0], circle.center[1]],
                circle.radius.filter(|radius| *radius > EPS_POINT_NONZERO),
            ) else {
                return None;
            };
            Some((
                circle.entity_id,
                SectionGeometry::circle(Point2::new(center_u, center_v), Length::new(radius)?)
                    .ok()?,
                circle.offset,
            ))
        }
        crate::feature::definitions::FeatureSavedEntity::Conic(conic) => {
            let (Some(frame), [Some(first_radius), Some(second_radius)]) =
                (conic.local_system, conic.coefficients)
            else {
                return None;
            };
            let [.., [origin_x, origin_y, _]] = crate::vecmath::local_system_lanes(frame.get());
            let first_axis = [frame[0], frame[1]];
            let second_axis = [frame[3], frame[4]];
            let first_length = first_axis[0].portable_hypot(first_axis[1]);
            let second_length = second_axis[0].portable_hypot(second_axis[1]);
            let scale = first_length.max(second_length).max(1.0);
            if first_radius <= EPS_POINT_NONZERO
                || second_radius <= EPS_POINT_NONZERO
                || (first_length - 1.0).abs() > EPS_SECTION_FRAME_ORTHONORMAL * scale
                || (second_length - 1.0).abs() > EPS_SECTION_FRAME_ORTHONORMAL * scale
                || (first_axis[0] * second_axis[0] + first_axis[1] * second_axis[1]).abs()
                    > EPS_SECTION_FRAME_ORTHONORMAL
                || (first_axis[0] * second_axis[1] - first_axis[1] * second_axis[0] - 1.0).abs()
                    > EPS_SECTION_FRAME_ORTHONORMAL
                || frame[2].abs() > EPS_SECTION_FRAME_ORTHONORMAL
                || frame[5].abs() > EPS_SECTION_FRAME_ORTHONORMAL
                || frame[6].abs() > EPS_SECTION_FRAME_ORTHONORMAL
                || frame[7].abs() > EPS_SECTION_FRAME_ORTHONORMAL
                || (frame[8] - 1.0).abs() > EPS_SECTION_FRAME_ORTHONORMAL
                || frame[11].abs() > EPS_SECTION_FRAME_ORTHONORMAL
            {
                return None;
            }
            let coincident_endpoints = conic.endpoints.iter().flatten().all(Option::is_some)
                && conic.endpoints[0]
                    .into_iter()
                    .zip(conic.endpoints[1])
                    .all(|(first, second)| {
                        let (Some(first), Some(second)) = (first, second) else {
                            return false;
                        };
                        let scale = first.abs().max(second.abs()).max(1.0);
                        (first - second).abs() <= EPS_PARAMETER_AGREEMENT * scale
                    });
            let bounds = match conic.parameters {
                [Some(start), Some(end)]
                    if start.is_finite()
                        && end.is_finite()
                        && (end - start - std::f64::consts::TAU).abs()
                            <= EPS_PARAMETER_FULL_TURN =>
                {
                    None
                }
                [Some(start), Some(end)] if start.is_finite() && end > start => Some([start, end]),
                [Some(start), None]
                    if start.is_finite()
                        && start.abs() <= EPS_PARAMETER_FULL_TURN
                        && coincident_endpoints =>
                {
                    None
                }
                _ => return None,
            };
            let axes = EllipseAxes {
                range: bounds,
                ..EllipseAxes::new(
                    first_axis[1].portable_atan2(first_axis[0]),
                    [first_radius, second_radius],
                )
            }
            .major_first();
            Some((
                conic.entity_id,
                SectionGeometry::ellipse(
                    Point2::new(origin_x, origin_y),
                    Angle::new(axes.angle)?,
                    [Length::new(axes.radii[0])?, Length::new(axes.radii[1])?],
                    match axes.range {
                        Some([start, end]) => Some([Angle::new(start)?, Angle::new(end)?]),
                        None => None,
                    },
                )
                .ok()?,
                conic.offset,
            ))
        }
        crate::feature::definitions::FeatureSavedEntity::Spline(_)
        | crate::feature::definitions::FeatureSavedEntity::Dummy(_) => None,
    }
}

pub(in crate::decode) fn is_full_circle_geometry(geometry: &SectionGeometry) -> bool {
    matches!(geometry, SectionGeometry::Circle { .. })
        || matches!(geometry,
            SectionGeometry::Arc {
                start_angle,
                end_angle,
                ..
                } if (end_angle.get() - start_angle.get() - std::f64::consts::TAU).abs()
                    <= EPS_ANGLE_FULL_TURN
        )
}

fn saved_geometry_endpoints(geometry: &SectionGeometry) -> Option<[[f64; 2]; 2]> {
    if is_full_circle_geometry(geometry) {
        return None;
    }
    let ends = geometry.planar()?.ends()?;
    Some(ends.map(|end| [end.u, end.v]))
}

pub(in crate::decode) fn saved_section_missing_line_geometry(
    definition: &crate::feature::definitions::FeatureDefinition,
) -> Option<(usize, SectionGeometry)> {
    let order = definition.order_table.as_ref()?;
    if !order.is_complete() {
        return None;
    }
    let segments = definition.segments.as_ref()?;
    if !segments.is_complete() {
        return None;
    }
    let trim = definition.trim_entities.as_ref()?;
    if !trim.has_complete_bucket_frame() || !trim.has_unique_external_ids() {
        return None;
    }
    let mut trimmed_external_ids = BTreeSet::new();
    for id in trim
        .rows
        .iter()
        .filter_map(|row| trim_segment_id(definition, row))
    {
        trimmed_external_ids.insert(id);
    }
    let missing =
        cadmpeg_core::decode::exactly_one(segments.rows.ordinary().filter(|candidate| {
            matches!(
                candidate.kind,
                crate::feature::definitions::FeatureSegmentKind::Line(_)
            ) && !order
                .rows
                .iter()
                .any(|row| row.external_id == candidate.external_id)
                && trimmed_external_ids.contains(&candidate.external_id)
        }))?;
    let fixed_coordinate = missing
        .vertical_horizontal
        .and_then(SectionAxis::from_selector)?;

    let mut geometries = Vec::new();
    for entity in saved_section_entities(definition) {
        let Some(geometry) = saved_section_entity_geometry(entity) else {
            continue;
        };
        if order.rows.iter().any(|row| row.internal_id == geometry.0) {
            geometries.push(geometry);
        }
    }
    let mut ordered_ids = BTreeSet::new();
    let mut ordered_pairs = BTreeSet::new();
    for row in &order.rows {
        ordered_ids.insert(row.internal_id);
        ordered_pairs.insert((row.external_id, row.internal_id));
    }
    let mut geometry_ids = BTreeSet::new();
    for (internal_id, _, _) in &geometries {
        geometry_ids.insert(*internal_id);
    }
    if ordered_ids.len() != ordered_pairs.len()
        || geometry_ids.len() != geometries.len()
        || geometry_ids != ordered_ids
    {
        return None;
    }
    let mut endpoints = Vec::new();
    for (_, geometry, _) in &geometries {
        if let Some(pair) = saved_geometry_endpoints(geometry) {
            endpoints.extend(pair);
        }
    }
    if geometries.len().checked_mul(2_usize) != Some(endpoints.len()) {
        return None;
    }
    let mut open = [None, None];
    let mut open_count = 0_usize;
    let ends = saved_end_grid(&endpoints);
    for (index, endpoint) in endpoints.iter().enumerate() {
        let mate_count = coincident_ends(&ends, index)
            .filter(|other| *other != index)
            .count();
        if mate_count > 1 {
            return None;
        }
        if mate_count == 0 {
            if open_count == 2 {
                return None;
            }
            *open.get_mut(open_count)? = Some(*endpoint);
            open_count = open_count.checked_add(1_usize)?;
        }
    }
    let [Some(start), Some(end)] = open else {
        return None;
    };
    let scale = start
        .iter()
        .chain(end.iter())
        .map(|value| value.abs())
        .fold(1.0, f64::max);
    if (start[fixed_coordinate.index()] - end[fixed_coordinate.index()]).abs()
        > EPS_PARAMETER_AGREEMENT * scale
    {
        return None;
    }
    SectionGeometry::line(Point2::new(start[0], start[1]), Point2::new(end[0], end[1]))
        .ok()
        .map(|geometry| (missing.offset, geometry))
}

fn saved_points_coincide(first: [f64; 2], second: [f64; 2]) -> bool {
    points_agree_within(first, second, EPS_PARAMETER_AGREEMENT)
}

/// The ends of saved curves in a grid whose cells hold every point that
/// `saved_points_coincide` can join.
fn saved_end_grid(ends: &[[f64; 2]]) -> PointGrid<[f64; 2], 2> {
    let scale = ends
        .iter()
        .flatten()
        .fold(1.0, |scale: f64, value| scale.max(value.abs()));
    PointGrid::of(EPS_PARAMETER_AGREEMENT * scale, ends.iter().copied())
}

/// The numbers of the ends at the point of `end`, itself included, in no order.
fn coincident_ends(ends: &PointGrid<[f64; 2], 2>, end: usize) -> impl Iterator<Item = usize> + '_ {
    let points = ends.points();
    ends.around(points[end])
        .filter(move |other| saved_points_coincide(points[*other], points[end]))
}

pub(in crate::decode) fn saved_profile_chains(
    sketch: &SketchId,
    geometries: &[(u32, SectionGeometry)],
) -> Vec<Vec<SectionUse>> {
    let circles = geometries
        .iter()
        .filter(|(_, geometry)| is_full_circle_geometry(geometry))
        .filter_map(|(external_id, _)| {
            Some(vec![SectionUse {
                entity: sketch_entity_id(sketch, external_id)?,
                reversed: false,
            }])
        });
    let mut rows = geometries
        .iter()
        .filter_map(|(external_id, geometry)| {
            Some((*external_id, saved_geometry_endpoints(geometry)?))
        })
        .collect::<Vec<_>>();
    rows.sort_by_key(|(external_id, _)| *external_id);
    let ends = rows.iter().flat_map(|(_, ends)| *ends).collect::<Vec<_>>();
    let ends = saved_end_grid(&ends);
    let joint = |end: usize| coincident_ends(&ends, end).min().unwrap_or(end);
    let mut joints = Vec::with_capacity(rows.len());
    for row in 0..rows.len() {
        let Some(first) = row.checked_mul(2_usize) else {
            return Vec::new();
        };
        let Some(second) = first.checked_add(1_usize) else {
            return Vec::new();
        };
        joints.push([joint(first), joint(second)]);
    }
    let loops = chains(&joints).into_iter().filter_map(|chain| {
        let Chain::Closed(links) = chain else {
            return None;
        };
        chain_uses(sketch, links, |row| (rows[row].0, false))
    });
    circles.chain(loops).collect()
}

pub(in crate::decode) fn resolved_section_segment_geometry(
    definition: &crate::feature::definitions::FeatureDefinition,
    points: &BTreeMap<u32, [f64; 2]>,
    segment: &crate::feature::definitions::FeatureSegment,
) -> Option<SectionGeometry> {
    let missing_line = saved_section_missing_line_geometry(definition);
    resolved_section_segment_geometry_with_missing_line(
        definition,
        points,
        segment,
        missing_line.as_ref(),
    )
}

pub(in crate::decode) fn resolved_section_segment_geometry_with_missing_line(
    definition: &crate::feature::definitions::FeatureDefinition,
    points: &BTreeMap<u32, [f64; 2]>,
    segment: &crate::feature::definitions::FeatureSegment,
    missing_line: Option<&(usize, SectionGeometry)>,
) -> Option<SectionGeometry> {
    let stored = section_segment_geometry(points, segment);
    let saved = saved_section_line_geometry(definition, segment)
        .or_else(|| saved_section_arc(definition, segment))
        .or_else(|| {
            missing_line
                .filter(|(offset, _)| *offset == segment.offset)
                .map(|(_, geometry)| geometry.clone())
        });
    match (stored, saved) {
        (Some(stored), Some(saved)) => {
            let agree = match (&stored, &saved) {
                (
                    SectionGeometry::Line {
                        start: stored_start,
                        end: stored_end,
                    },
                    SectionGeometry::Line {
                        start: saved_start,
                        end: saved_end,
                    },
                ) => {
                    saved_points_coincide(
                        [stored_start.u, stored_start.v],
                        [saved_start.u, saved_start.v],
                    ) && saved_points_coincide(
                        [stored_end.u, stored_end.v],
                        [saved_end.u, saved_end.v],
                    )
                }
                (
                    SectionGeometry::Arc {
                        center: stored_center,
                        radius: stored_radius,
                        ..
                    },
                    SectionGeometry::Arc {
                        center: saved_center,
                        radius: saved_radius,
                        ..
                    },
                ) => {
                    let radius_scale = stored_radius.get().max(saved_radius.get());
                    saved_points_coincide(
                        [stored_center.u, stored_center.v],
                        [saved_center.u, saved_center.v],
                    ) && (stored_radius.get() - saved_radius.get()).abs()
                        <= EPS_RADIUS_AGREEMENT * radius_scale
                        && match [&stored, &saved].map(saved_geometry_endpoints) {
                            [Some(stored), Some(saved)] => stored
                                .into_iter()
                                .zip(saved)
                                .all(|(stored, saved)| saved_points_coincide(stored, saved)),
                            [None, None] => true,
                            _ => false,
                        }
                }
                _ => false,
            };
            agree.then_some(stored)
        }
        (Some(geometry), None) | (None, Some(geometry)) => Some(geometry),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests;
