// SPDX-License-Identifier: Apache-2.0
//! Sketch profile connectivity, intersection, and containment.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::holes::placement::ExtrusionSpan;
use super::nurbs::{oriented_sketch_nurbs_curve, sketch_nurbs_pcurve};
use crate::decode::analytic::edges::nurbs_intrinsic_parameter_range;
use crate::decode::section::SectionGeometry;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::eval::edge_range::{canonical_periodic_range, forward_arc, seam_allowance};
use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
use cadmpeg_ir::geometry::nurbs::crossings::PlanarSpans;
use cadmpeg_ir::geometry::{nurbs::NurbsCurve, pcurve::PcurveGeometry};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::segment::{loop_winding, PlanarSegment};
use cadmpeg_ir::scalar::is_full_turn;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::{Angle, FinitePoint2, FiniteReal, PositiveLength};

macro_rules! require_some {
    ($value:expr) => {
        match $value {
            Some(value) => value,
            None => return Ok(None),
        }
    };
}

const EPS_ENDPOINT_AGREEMENT: f64 = 1.0e-9;
const EPS_PARAMETER_SCALE: f64 = 1.0e-12;
const EPS_AREA: f64 = 1.0e-12;
const EPS_GEOMETRY_AGREEMENT: f64 = 1.0e-9;

fn oriented_endpoints(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    geometry: &SectionGeometry,
    reversed: bool,
) -> Result<Option<[[f64; 2]; 2]>, cadmpeg_core::CodecError> {
    let mut ends = sketch_geometry_endpoints(ctx, geometry)?;
    if let Some(ends) = ends.as_mut().filter(|_| reversed) {
        ends.reverse();
    }
    Ok(ends)
}

fn uses_close(uses: impl Iterator<Item = [[f64; 2]; 2]> + Clone) -> Option<bool> {
    let scale = uses
        .clone()
        .flatten()
        .flatten()
        .map(f64::abs)
        .fold(1.0, f64::max);
    let meets = |end: [f64; 2], start: [f64; 2]| {
        (end[0] - start[0]).hypot(end[1] - start[1]) <= EPS_ENDPOINT_AGREEMENT * scale
    };
    let mut first = None;
    let mut previous = None;
    for [start, end] in uses {
        first.get_or_insert(start);
        if let Some(previous) = previous.replace(end) {
            meets(previous, start).then_some(())?;
        }
    }
    Some(meets(previous?, first?))
}

fn sketch_geometry_endpoints(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    geometry: &SectionGeometry,
) -> Result<Option<[[f64; 2]; 2]>, cadmpeg_core::CodecError> {
    if let SectionGeometry::Circle { center, radius } = geometry {
        let seam = [center.u + radius.get(), center.v];
        return Ok(seam[0].is_finite().then_some([seam, seam]));
    }
    if let SectionGeometry::Nurbs { curve } = geometry {
        if curve
            .weights()
            .is_some_and(|weights| weights.iter().any(|weight| weight.get() <= 0.0))
        {
            return Ok(None);
        }
    }
    let Some(curve) = geometry.planar() else {
        return Ok(None);
    };
    Ok(curve
        .evaluated_ends(ctx)?
        .map(|ends| ends.map(|end| [end.u, end.v])))
}

pub(in super::super) fn connected_sketch_profile_vertices(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    sketch_id: &SketchId,
) -> Result<
    impl ExactSizeIterator<Item = (usize, Vec<[f64; 2]>)> + std::fmt::Debug,
    cadmpeg_core::CodecError,
> {
    let Some(section) = source_carriers.section(sketch_id) else {
        return Ok(Vec::new().into_iter());
    };
    let mut profiles = Vec::new();
    for (profile_index, profile) in section.profiles.iter().enumerate() {
        if profile.is_empty() {
            continue;
        }
        let mut uses = Vec::new();
        let mut valid = true;
        for entity_use in profile {
            let Some(curve) = section.curve(&entity_use.entity) else {
                valid = false;
                break;
            };
            let Some(ends) = oriented_endpoints(ctx, &curve.stored.geometry, entity_use.reversed)?
            else {
                valid = false;
                break;
            };
            uses.push(ends);
        }
        if !valid {
            continue;
        }
        let Some(closed) = uses_close(uses.iter().copied()) else {
            continue;
        };
        let mut vertices = Vec::new();
        vertices.extend(uses.iter().map(|[start, _]| *start));
        if !closed {
            vertices.extend(uses.last().map(|[_, end]| *end));
        }
        profiles.push((profile_index, vertices));
    }
    Ok(profiles.into_iter())
}

pub(in super::super) const fn arc_axis_sign(reversed: bool) -> f64 {
    if reversed {
        -1.0
    } else {
        1.0
    }
}

pub(in super::super) fn oriented_arc_range(
    reversed: bool,
    start: f64,
    end: f64,
) -> Option<[f64; 2]> {
    let [start, end] = if reversed {
        [-end, -start]
    } else {
        [start, end]
    };
    let span = end - start;
    if span.is_finite()
        && is_full_turn(
            span,
            EPS_PARAMETER_SCALE * span.abs().max(std::f64::consts::TAU),
        )
    {
        return forward_arc([start; 2]);
    }
    let turn = IncreasingParameterInterval::TURN;
    let arc = [start, start + forward_arc_sweep(start, end)];
    canonical_periodic_range(arc, turn, seam_allowance(turn))
}

fn forward_arc_sweep(start: f64, end: f64) -> f64 {
    let raw_span = end - start;
    if raw_span.is_finite()
        && raw_span > 0.0
        && is_full_turn(
            raw_span,
            EPS_PARAMETER_SCALE * raw_span.abs().max(std::f64::consts::TAU),
        )
    {
        std::f64::consts::TAU
    } else if raw_span.is_finite() {
        f64::rem_euclid(raw_span, std::f64::consts::TAU)
    } else {
        f64::rem_euclid(
            f64::rem_euclid(end, std::f64::consts::TAU)
                - f64::rem_euclid(start, std::f64::consts::TAU),
            std::f64::consts::TAU,
        )
    }
}

pub(in super::super) fn line_pcurve(start: [f64; 2], end: [f64; 2]) -> Option<PcurveGeometry> {
    Some(PcurveGeometry::Line(
        cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
            Point2::new(start[0], start[1]),
            Point2::new(end[0] - start[0], end[1] - start[1]),
        )
        .ok()?,
    ))
}

pub(in super::super) fn circular_pcurve(
    center: [f64; 2],
    radius: f64,
    start_angle: f64,
    end_angle: f64,
    record: &dyn std::fmt::Display,
    refusal: &mut crate::lane_refusal::LaneRefusals,
) -> Option<PcurveGeometry> {
    // resource-cap: MAX_CIRCULAR_PCURVE_SEGMENTS = 2
    const MAX_CIRCULAR_PCURVE_SEGMENTS: u32 = 100_000;
    let Some(arc) = RationalArc::circular([start_angle, end_angle], [0.0, 1.0])
        .filter(|arc| arc.spans() <= MAX_CIRCULAR_PCURVE_SEGMENTS)
    else {
        refusal.note(
            format_args!("creo circular pcurve record for {record}"),
            &format_args!(
                "the arc is empty or needs more than {MAX_CIRCULAR_PCURVE_SEGMENTS} quarter-turn segments"
            ),
        );
        return None;
    };
    let nurbs = arc.pcurve(
        Point2::new(center[0], center[1]),
        Point2::new(radius, 0.0),
        Point2::new(0.0, radius),
    );
    match nurbs {
        Ok(nurbs) => Some(PcurveGeometry::Nurbs { nurbs }),
        Err(error) => {
            refusal.note(
                format_args!("creo circular pcurve record for {record}"),
                &error,
            );
            None
        }
    }
}

pub(in super::super) fn extrusion_cap_pcurve(
    geometry: &SectionGeometry,
    reversed: bool,
    start: [f64; 2],
    end: [f64; 2],
    record: &dyn std::fmt::Display,
    refusal: &mut crate::lane_refusal::LaneRefusals,
) -> Option<PcurveGeometry> {
    match geometry {
        SectionGeometry::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => {
            let start = start_angle.get();
            let sweep = forward_arc_sweep(start, end_angle.get());
            let end = if end_angle.get() - start == sweep {
                end_angle.get()
            } else {
                start + sweep
            };
            let [start_angle, end_angle] = if reversed { [end, start] } else { [start, end] };
            circular_pcurve(
                [center.u, center.v],
                radius.get(),
                start_angle,
                end_angle,
                record,
                refusal,
            )
        }
        SectionGeometry::Circle { center, radius } => {
            let [start_angle, end_angle] = oriented_full_turn_angles(reversed);
            circular_pcurve(
                [center.u, center.v],
                radius.get(),
                start_angle,
                end_angle,
                record,
                refusal,
            )
        }
        SectionGeometry::Nurbs { .. } => sketch_nurbs_pcurve(geometry, reversed, record, refusal),
        _ => line_pcurve(start, end),
    }
}

pub(in super::super) fn extrusion_side_uvs(
    geometry: &SectionGeometry,
    reversed: bool,
    start: [f64; 2],
    end: [f64; 2],
    span: ExtrusionSpan,
) -> [[[f64; 2]; 2]; 4] {
    if matches!(geometry, SectionGeometry::Nurbs { .. }) {
        if let SectionGeometry::Nurbs { curve } = geometry {
            let degree = usize::try_from(curve.degree()).ok();
            let range = degree.and_then(|degree| {
                Some([
                    curve.knots().finite_knot(degree)?,
                    curve.knots().finite_knot(curve.pole_rows().count())?,
                ])
            });
            if let Some([lower, upper]) = range
                .filter(|range| range[0] < range[1])
                .map(cadmpeg_ir::scalar::FiniteReal::raw_array)
            {
                return [
                    [[lower, 0.0], [upper, 0.0]],
                    [[upper, 0.0], [upper, 1.0]],
                    [[lower, 1.0], [upper, 1.0]],
                    [[lower, 0.0], [lower, 1.0]],
                ];
            }
        }
    }
    let [first, second] = match geometry {
        SectionGeometry::Arc {
            start_angle,
            end_angle,
            ..
        } if reversed => [end_angle.get(), start_angle.get()],
        SectionGeometry::Arc {
            start_angle,
            end_angle,
            ..
        } => [start_angle.get(), end_angle.get()],
        SectionGeometry::Circle { .. } => oriented_full_turn_angles(reversed),
        _ => [0.0, (end[0] - start[0]).hypot(end[1] - start[1])],
    };
    [
        [[first, span.lower()], [second, span.lower()]],
        [[second, span.lower()], [second, span.upper()]],
        [[first, span.upper()], [second, span.upper()]],
        [[first, span.lower()], [first, span.upper()]],
    ]
}

pub(in super::super) fn extrusion_profile_signed_area(
    profile: &[ProfileEntity],
) -> Option<FiniteReal> {
    let about = profile.first()?.start.get();
    let mut area_twice = 0.0;
    for entity in profile {
        area_twice += match &entity.geometry {
            ProfileGeometry::Nurbs { curve } => {
                let spans = PlanarSpans::build(curve)?;
                let [from, to] = spans.domain();
                let area = spans.doubled_area(from, to, about);
                if entity.reversed {
                    -area
                } else {
                    area
                }
            }
            _ => entity.piece().segment()?.doubled_area(about),
        };
    }
    let mut scale = 0.0_f64;
    let extent = |point: [f64; 2]| (point[0] - about.u).abs().max((point[1] - about.v).abs());
    for entity in profile {
        scale = scale.max(extent(entity.start())).max(extent(entity.end()));
        match &entity.geometry {
            ProfileGeometry::Arc { radius, .. } | ProfileGeometry::Circle { radius, .. } => {
                scale = scale.max(radius.get());
            }
            ProfileGeometry::Nurbs { curve } => {
                for pole in curve.pole_rows().points() {
                    scale = scale.max(extent([pole.u, pole.v]));
                }
            }
            ProfileGeometry::Line { .. } => {}
        }
    }
    (scale.is_finite() && scale > 0.0 && area_twice.abs() > EPS_AREA * scale * scale)
        .then_some(0.5 * area_twice)
        .and_then(FiniteReal::new)
}

#[derive(Debug, Clone, PartialEq)]
pub(in super::super) enum ProfileGeometry {
    Line {
        start: Point2,
        end: Point2,
    },
    Arc {
        center: Point2,
        radius: cadmpeg_ir::scalar::Length,
        start_angle: cadmpeg_ir::scalar::Angle,
        end_angle: cadmpeg_ir::scalar::Angle,
    },
    Circle {
        center: Point2,
        radius: cadmpeg_ir::scalar::Length,
    },
    Nurbs {
        curve: cadmpeg_ir::geometry::pcurve::PcurveNurbs,
    },
}

impl ProfileGeometry {
    fn from_sketch(geometry: SectionGeometry) -> Option<Self> {
        Some(match geometry {
            SectionGeometry::Line { start, end } => Self::Line {
                start: start.get(),
                end: end.get(),
            },
            SectionGeometry::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => Self::Arc {
                center: center.get(),
                radius: cadmpeg_ir::scalar::Length::from(radius),
                start_angle,
                end_angle,
            },
            SectionGeometry::Circle { center, radius } => Self::Circle {
                center: center.get(),
                radius: cadmpeg_ir::scalar::Length::from(radius),
            },
            SectionGeometry::Nurbs { curve } => Self::Nurbs { curve },
            _ => return None,
        })
    }

    pub(super) fn to_sketch(&self) -> Option<SectionGeometry> {
        match self {
            Self::Line { start, end } => SectionGeometry::line(*start, *end),
            Self::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => SectionGeometry::arc(*center, *radius, *start_angle, *end_angle),
            Self::Circle { center, radius } => SectionGeometry::circle(*center, *radius),
            Self::Nurbs { curve } => Ok(SectionGeometry::Nurbs {
                curve: curve.clone(),
            }),
        }
        .ok()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(in super::super) struct ProfileEntity {
    geometry: ProfileGeometry,
    reversed: bool,
    start: cadmpeg_ir::scalar::FinitePoint2,
    end: cadmpeg_ir::scalar::FinitePoint2,
}

impl ProfileEntity {
    pub(in super::super) fn new(
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        geometry: SectionGeometry,
        reversed: bool,
    ) -> Result<Option<Self>, cadmpeg_core::CodecError> {
        let Some([start, end]) = oriented_endpoints(ctx, &geometry, reversed)? else {
            return Ok(None);
        };
        let (Some(start), Some(end)) = (
            cadmpeg_ir::scalar::FinitePoint2::new(Point2::new(start[0], start[1])),
            cadmpeg_ir::scalar::FinitePoint2::new(Point2::new(end[0], end[1])),
        ) else {
            return Ok(None);
        };
        Ok(ProfileGeometry::from_sketch(geometry).map(|geometry| Self {
            geometry,
            reversed,
            start,
            end,
        }))
    }

    fn turned(self) -> Self {
        Self {
            reversed: !self.reversed,
            start: self.end,
            end: self.start,
            geometry: self.geometry,
        }
    }

    pub(in super::super) fn geometry(&self) -> &ProfileGeometry {
        &self.geometry
    }
    pub(super) fn reversed(&self) -> bool {
        self.reversed
    }

    fn piece(&self) -> ProfilePiece {
        profile_arc(self).map_or_else(
            || ProfilePiece::Line([self.start(), self.end()]),
            ProfilePiece::Arc,
        )
    }
    pub(in super::super) fn start(&self) -> [f64; 2] {
        let point = self.start.get();
        [point.u, point.v]
    }
    pub(in super::super) fn end(&self) -> [f64; 2] {
        let point = self.end.get();
        [point.u, point.v]
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(in super::super) struct ValidatedProfile {
    entities: ExtrusionProfile,
    area: FiniteReal,
}

impl ValidatedProfile {
    #[cfg(test)]
    fn new(
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        entities: ExtrusionProfile,
        work: &mut ProfileValidationWork,
    ) -> Result<Option<Self>, cadmpeg_core::CodecError> {
        Self::new_with_cached(ctx, entities, &[], 0.0, work)
    }

    fn new_with_cached(
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        entities: ExtrusionProfile,
        cached_polylines: &[Option<Vec<[f64; 2]>>],
        cached_tolerance: f64,
        work: &mut ProfileValidationWork,
    ) -> Result<Option<Self>, cadmpeg_core::CodecError> {
        for (entity_index, entity) in entities.iter().enumerate() {
            if matches!(entity.geometry, ProfileGeometry::Nurbs { .. }) {
                let scale = entity
                    .start()
                    .into_iter()
                    .chain(entity.end())
                    .map(f64::abs)
                    .fold(1.0, f64::max);
                let tolerance = EPS_GEOMETRY_AGREEMENT * scale;
                let owned_polyline;
                let polyline: &[[f64; 2]] = if tolerance.to_bits() == cached_tolerance.to_bits() {
                    if let Some(cached) = cached_polylines
                        .get(entity_index)
                        .and_then(Option::as_deref)
                    {
                        cached
                    } else {
                        owned_polyline = match profile_nurbs_polyline(ctx, entity, tolerance)? {
                            Ok(polyline) => polyline,
                            Err(stop) => {
                                work.sampling_stopped(stop);
                                return Ok(None);
                            }
                        };
                        &owned_polyline
                    }
                } else {
                    owned_polyline = match profile_nurbs_polyline(ctx, entity, tolerance)? {
                        Ok(polyline) => polyline,
                        Err(stop) => {
                            work.sampling_stopped(stop);
                            return Ok(None);
                        }
                    };
                    &owned_polyline
                };
                let segments = polyline.windows(2);
                let mut ordered = segments
                    .clone()
                    .enumerate()
                    .map(|(index, segment)| {
                        (
                            index,
                            [segment[0], segment[1]],
                            segment[0][0].min(segment[1][0]),
                            segment[0][0].max(segment[1][0]),
                        )
                    })
                    .collect::<Vec<_>>();
                ordered.sort_by(|first, second| first.2.total_cmp(&second.2));
                for (position, first) in ordered.iter().enumerate() {
                    let Some(next_position) = position.checked_add(1) else {
                        return Ok(None);
                    };
                    for second in ordered.iter().skip(next_position) {
                        if second.2 > first.3 + tolerance {
                            break;
                        }
                        if !work.charge(1) {
                            return Ok(None);
                        }
                        if first.1[0][1].min(first.1[1][1])
                            > second.1[0][1].max(second.1[1][1]) + tolerance
                            || second.1[0][1].min(second.1[1][1])
                                > first.1[0][1].max(first.1[1][1]) + tolerance
                        {
                            continue;
                        }
                        let (first, second) = if first.0 < second.0 {
                            (first, second)
                        } else {
                            (second, first)
                        };
                        let Some(first_next) = first.0.checked_add(1) else {
                            return Ok(None);
                        };
                        let Some(second_next) = second.0.checked_add(1) else {
                            return Ok(None);
                        };
                        let contacts = [
                            (second.0 == first_next).then_some(first.1[1]),
                            (first.0 == 0
                                && second_next == segments.len()
                                && polyline.first() == polyline.last())
                            .then_some(first.1[0]),
                        ];
                        if segments_intersect(first.1, second.1, tolerance, contacts) {
                            return Ok(None);
                        }
                    }
                }
            }
        }
        Ok(extrusion_profile_signed_area(&entities).map(|area| Self { entities, area }))
    }

    fn turned(self) -> Self {
        Self {
            entities: self
                .entities
                .into_iter()
                .rev()
                .map(ProfileEntity::turned)
                .collect(),
            area: self.area.negated(),
        }
    }

    pub(in super::super) fn entities(&self) -> &ExtrusionProfile {
        &self.entities
    }
    pub(in super::super) fn area(&self) -> f64 {
        self.area.get()
    }
}

pub(in super::super) type ExtrusionProfile = Vec<ProfileEntity>;

pub(in super::super) fn resolved_sketch_profiles_with_reason(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    sketch_id: &SketchId,
    minimum_entity_count: usize,
) -> Result<Result<Vec<ExtrusionProfile>, String>, cadmpeg_core::CodecError> {
    let Some(section) = source_carriers.section(sketch_id) else {
        return Ok(Err("sketch has no section carriers".to_owned()));
    };
    if section.profiles.is_empty() {
        return Ok(Err("sketch has no profiles".to_owned()));
    }
    let mut profiles = Vec::new();
    for (profile_index, profile) in section.profiles.iter().enumerate() {
        let mut geometries = Vec::new();
        for entity_use in profile {
            let Some(curve) = section.curve(&entity_use.entity) else {
                return Ok(Err(format!(
                    "profile {profile_index} references unresolved curve {}",
                    entity_use.entity
                )));
            };
            let geometry = curve.stored.geometry.clone();
            let Some(row) = ProfileEntity::new(ctx, geometry, entity_use.reversed)? else {
                return Ok(Err(format!(
                    "profile {profile_index} has an unusable curve {}",
                    entity_use.entity
                )));
            };
            geometries.push(row);
        }
        if geometries.len() < minimum_entity_count {
            return Ok(Err(format!(
                "profile {profile_index} has fewer than {minimum_entity_count} curves"
            )));
        }
        let ends = geometries
            .iter()
            .map(|entity| [entity.start(), entity.end()]);
        if uses_close(ends) != Some(true) {
            return Ok(Err(format!(
                "profile {profile_index} is not a closed chain of resolved curves"
            )));
        }
        profiles.push(geometries);
    }
    Ok(Ok(profiles))
}

#[cfg(test)]
pub(in super::super) fn resolved_sketch_profiles(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    sketch_id: &SketchId,
    minimum_entity_count: usize,
) -> Result<Option<Vec<ExtrusionProfile>>, cadmpeg_core::CodecError> {
    Ok(
        resolved_sketch_profiles_with_reason(
            ctx,
            source_carriers,
            sketch_id,
            minimum_entity_count,
        )?
        .ok(),
    )
}

#[cfg(test)]
mod tests;

pub(in super::super) fn profile_arc(segment: &ProfileEntity) -> Option<([f64; 2], f64, f64, f64)> {
    let (center, radius, start, forward_delta) = match &segment.geometry {
        ProfileGeometry::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => (
            [center.u, center.v],
            radius.get(),
            (segment.start()[1] - center.v).atan2(segment.start()[0] - center.u),
            forward_arc_sweep(start_angle.get(), end_angle.get()),
        ),
        ProfileGeometry::Circle { center, radius } => (
            [center.u, center.v],
            radius.get(),
            0.0,
            std::f64::consts::TAU,
        ),
        _ => return None,
    };
    let delta = if segment.reversed {
        -forward_delta
    } else {
        forward_delta
    };
    Some((center, radius, start, delta))
}

pub(in super::super) fn oriented_full_turn_angles(reversed: bool) -> [f64; 2] {
    if reversed {
        [std::f64::consts::TAU, 0.0]
    } else {
        [0.0, std::f64::consts::TAU]
    }
}

fn permitted_contact(point: [f64; 2], contacts: [Option<[f64; 2]>; 2], tolerance: f64) -> bool {
    contacts
        .into_iter()
        .flatten()
        .any(|contact| (point[0] - contact[0]).hypot(point[1] - contact[1]) <= tolerance)
}

fn segments_intersect(
    first: [[f64; 2]; 2],
    second: [[f64; 2]; 2],
    tolerance: f64,
    contacts: [Option<[f64; 2]>; 2],
) -> bool {
    use std::cmp::Ordering::{Greater, Less};
    let orient = |a: [f64; 2], b: [f64; 2], p: [f64; 2]| {
        cadmpeg_ir::numeric::planar::orientation(
            Point2::new(a[0], a[1]),
            Point2::new(b[0], b[1]),
            Point2::new(p[0], p[1]),
        )
    };
    let opposite = |a, b| {
        matches!(
            (a, b),
            (Some(Greater), Some(Less)) | (Some(Less), Some(Greater))
        )
    };
    if opposite(
        orient(first[0], first[1], second[0]),
        orient(first[0], first[1], second[1]),
    ) && opposite(
        orient(second[0], second[1], first[0]),
        orient(second[0], second[1], first[1]),
    ) {
        return true;
    }
    let on_segment = |segment: [[f64; 2]; 2], point: [f64; 2]| {
        let dx = segment[1][0] - segment[0][0];
        let dy = segment[1][1] - segment[0][1];
        let length = dx.hypot(dy);
        let x = point[0] - segment[0][0];
        let y = point[1] - segment[0][1];
        let distance = if length == 0.0 {
            x.hypot(y)
        } else {
            x.mul_add(dy / length, -y * (dx / length)).abs()
        };
        distance.is_finite()
            && distance <= tolerance
            && point[0] >= segment[0][0].min(segment[1][0]) - tolerance
            && point[0] <= segment[0][0].max(segment[1][0]) + tolerance
            && point[1] >= segment[0][1].min(segment[1][1]) - tolerance
            && point[1] <= segment[0][1].max(segment[1][1]) + tolerance
    };
    [
        second[0],
        second[1],
        [
            second[0][0].midpoint(second[1][0]),
            second[0][1].midpoint(second[1][1]),
        ],
    ]
    .into_iter()
    .any(|point| on_segment(first, point) && !permitted_contact(point, contacts, tolerance))
        || [
            first[0],
            first[1],
            [
                first[0][0].midpoint(first[1][0]),
                first[0][1].midpoint(first[1][1]),
            ],
        ]
        .into_iter()
        .any(|point| on_segment(second, point) && !permitted_contact(point, contacts, tolerance))
}

pub(in super::super) fn point_on_profile_arc(
    point: [f64; 2],
    arc: ([f64; 2], f64, f64, f64),
    tolerance: f64,
) -> bool {
    let (center, radius, start, delta) = arc;
    // The arc of the IR runs counterclockwise; a negative `delta` runs from the other end.
    let [first, last] = if delta < 0.0 {
        [start + delta, start]
    } else {
        [start, start + delta]
    };
    let (Some(center), Some(radius), Some(start), Some(end)) = (
        FinitePoint2::new(Point2::new(center[0], center[1])),
        PositiveLength::new(radius),
        Angle::new(first),
        Angle::new(last),
    ) else {
        return false;
    };
    let arc = PlanarCurve::Arc {
        center,
        radius,
        start,
        end,
    };
    arc.passes_through(Point2::new(point[0], point[1]), tolerance)
}

pub(in super::super) fn line_arc_intersect(
    line: [[f64; 2]; 2],
    arc: ([f64; 2], f64, f64, f64),
    tolerance: f64,
    contacts: [Option<[f64; 2]>; 2],
) -> bool {
    let start = Point2::new(line[0][0], line[0][1]);
    let end = Point2::new(line[1][0], line[1][1]);
    let length = (end.u - start.u).hypot(end.v - start.v);
    if !length.is_finite() || !tolerance.is_finite() || tolerance < 0.0 || length <= tolerance {
        return false;
    }
    let parameter_tolerance = tolerance / length;
    let accepts = |(t, point): (cadmpeg_ir::scalar::FiniteReal, FinitePoint2)| {
        (-parameter_tolerance..=1.0 + parameter_tolerance).contains(&t.get())
            && point_on_profile_arc([point.u, point.v], arc, tolerance)
            && !permitted_contact([point.u, point.v], contacts, tolerance)
    };
    match cadmpeg_ir::numeric::planar::line_circle_contacts(
        start,
        end,
        Point2::new(arc.0[0], arc.0[1]),
        arc.1,
        tolerance,
    ) {
        cadmpeg_ir::numeric::planar::LineCircleContacts::None => false,
        cadmpeg_ir::numeric::planar::LineCircleContacts::Touch(t, point) => accepts((t, point)),
        cadmpeg_ir::numeric::planar::LineCircleContacts::Crossings(parameters) => {
            parameters.into_iter().any(accepts)
        }
    }
}

pub(in super::super) fn arcs_intersect(
    first: ([f64; 2], f64, f64, f64),
    second: ([f64; 2], f64, f64, f64),
    tolerance: f64,
    contacts: [Option<[f64; 2]>; 2],
) -> bool {
    let circle = |arc: ([f64; 2], f64, f64, f64)| (Point2::new(arc.0[0], arc.0[1]), arc.1);
    let (center, radius) = circle(first);
    let (other_center, other_radius) = circle(second);
    if cadmpeg_ir::numeric::planar::same_circle(circle(first), circle(second), tolerance) {
        let endpoints = |arc: ([f64; 2], f64, f64, f64)| {
            [
                [
                    arc.0[0] + arc.1 * (arc.2 + arc.3 * 0.5).cos(),
                    arc.0[1] + arc.1 * (arc.2 + arc.3 * 0.5).sin(),
                ],
                [
                    arc.0[0] + arc.1 * arc.2.cos(),
                    arc.0[1] + arc.1 * arc.2.sin(),
                ],
                [
                    arc.0[0] + arc.1 * (arc.2 + arc.3).cos(),
                    arc.0[1] + arc.1 * (arc.2 + arc.3).sin(),
                ],
            ]
        };
        return endpoints(first).into_iter().any(|point| {
            point_on_profile_arc(point, second, tolerance)
                && !permitted_contact(point, contacts, tolerance)
        }) || endpoints(second).into_iter().any(|point| {
            point_on_profile_arc(point, first, tolerance)
                && !permitted_contact(point, contacts, tolerance)
        });
    }
    if (other_center.u - center.u).hypot(other_center.v - center.v) <= tolerance {
        return false;
    }
    let accepts = |point: FinitePoint2| {
        point_on_profile_arc([point.u, point.v], first, tolerance)
            && point_on_profile_arc([point.u, point.v], second, tolerance)
            && !permitted_contact([point.u, point.v], contacts, tolerance)
    };
    if let Some(touch) = cadmpeg_ir::numeric::planar::circle_touch(
        center,
        radius,
        other_center,
        other_radius,
        tolerance,
    ) {
        return accepts(touch);
    }
    cadmpeg_ir::numeric::planar::circle_intersections(center, radius, other_center, other_radius)
        .is_some_and(|points| {
            points.into_iter().flatten().any(|point| {
                point_on_profile_arc([point.u, point.v], first, tolerance)
                    && point_on_profile_arc([point.u, point.v], second, tolerance)
                    && !permitted_contact([point.u, point.v], contacts, tolerance)
            })
        })
}

struct NurbsProfileSpan {
    start: f64,
    end: f64,
    start_point: [f64; 2],
    end_point: [f64; 2],
    tolerance: f64,
    depth: usize,
}

fn nurbs_profile_point(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    evaluator: &mut cadmpeg_ir::eval::decode::NurbsPointEvaluator<'_>,
    nurbs: &NurbsCurve,
    parameter: f64,
) -> Result<Option<[f64; 2]>, cadmpeg_core::CodecError> {
    let parameter = require_some!(cadmpeg_ir::eval::map_nurbs_curve_parameter(
        nurbs,
        require_some!(cadmpeg_ir::scalar::FiniteReal::new(parameter)),
    ));
    let point = require_some!(cadmpeg_ir::eval::finite_or_refusal(
        evaluator.point(ctx, parameter.get())?
    )?);
    Ok(Some([point.x, point.y]))
}

// resource-cap: MAX_NURBS_PROFILE_POINTS = 4
const MAX_NURBS_PROFILE_POINTS: usize = 262_145;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProfileSamplingStop {
    Unresolved,
    Capped { bound: &'static str, value: usize },
}

impl ProfileSamplingStop {
    fn cap_reason(self) -> Option<String> {
        match self {
            Self::Unresolved => None,
            Self::Capped { bound, value } => Some(format!(
                "NURBS profile sampling stopped at {bound} ({value})"
            )),
        }
    }
}

fn append_nurbs_profile_point(
    points: &mut Vec<[f64; 2]>,
    point: [f64; 2],
) -> Result<(), ProfileSamplingStop> {
    if points.len() >= MAX_NURBS_PROFILE_POINTS {
        return Err(ProfileSamplingStop::Capped {
            bound: "MAX_NURBS_PROFILE_POINTS",
            value: MAX_NURBS_PROFILE_POINTS,
        });
    }
    points.push(point);
    Ok(())
}

fn append_nurbs_profile_span(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    evaluator: &mut cadmpeg_ir::eval::decode::NurbsPointEvaluator<'_>,
    nurbs: &NurbsCurve,
    span: &NurbsProfileSpan,
    points: &mut Vec<[f64; 2]>,
) -> Result<Result<(), ProfileSamplingStop>, cadmpeg_core::CodecError> {
    append_nurbs_profile_span_with_midpoint(ctx, evaluator, nurbs, span, None, points)
}

fn append_nurbs_profile_span_with_midpoint(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    evaluator: &mut cadmpeg_ir::eval::decode::NurbsPointEvaluator<'_>,
    nurbs: &NurbsCurve,
    span: &NurbsProfileSpan,
    known_midpoint: Option<(f64, [f64; 2])>,
    points: &mut Vec<[f64; 2]>,
) -> Result<Result<(), ProfileSamplingStop>, cadmpeg_core::CodecError> {
    // resource-cap: MAX_DEPTH = 4
    const MAX_DEPTH: usize = 24;
    enum HalveAbort {
        Stop(ProfileSamplingStop),
        Codec(cadmpeg_core::CodecError),
    }
    if !(span.start.is_finite() && span.end.is_finite() && span.start < span.end) {
        return Ok(Err(ProfileSamplingStop::Unresolved));
    }
    let base_depth = span.depth;
    let tolerance = span.tolerance;
    let base_points = points.len();
    let mut accepted = 0_usize;
    let is_linear = nurbs.degree() == 1 && nurbs.weights().is_none();
    let mut midpoints: std::collections::BTreeMap<u64, [f64; 2]> =
        std::collections::BTreeMap::new();
    if let Some((param, point)) = known_midpoint {
        midpoints.insert(param.to_bits(), point);
    }
    let _depth = ctx.enter_nested("creo NURBS profile sampling depth")?;
    let result = cadmpeg_ir::numeric::halve::halve_spans(
        &[span.start, span.end],
        &[span.start_point, span.end_point],
        |sub, _| {
            let mut accept = || {
                if base_points
                    .checked_add(accepted)
                    .is_none_or(|count| count >= MAX_NURBS_PROFILE_POINTS)
                {
                    return Err(HalveAbort::Stop(ProfileSamplingStop::Capped {
                        bound: "MAX_NURBS_PROFILE_POINTS",
                        value: MAX_NURBS_PROFILE_POINTS,
                    }));
                }
                accepted = accepted.checked_add(1).ok_or(HalveAbort::Stop(
                    ProfileSamplingStop::Capped {
                        bound: "MAX_NURBS_PROFILE_POINTS",
                        value: MAX_NURBS_PROFILE_POINTS,
                    },
                ))?;
                Ok(cadmpeg_ir::numeric::halve::Step::Accept)
            };
            let middle = sub.start + (sub.end - sub.start) * 0.5;
            if middle == sub.start || middle == sub.end {
                return accept();
            }
            if is_linear
                && tolerance.is_finite()
                && tolerance > 0.0
                && sub
                    .from
                    .iter()
                    .all(|coord| coord.is_finite() && coord.abs() < 1.0e100)
                && sub
                    .to
                    .iter()
                    .all(|coord| coord.is_finite() && coord.abs() < 1.0e100)
            {
                return accept();
            }
            let middle_point = match midpoints.remove(&middle.to_bits()) {
                Some(point) => Some(point),
                None => {
                    nurbs_profile_point(ctx, evaluator, nurbs, middle).map_err(HalveAbort::Codec)?
                }
            };
            let first_quarter = sub.start + (sub.end - sub.start) * 0.25;
            let third_quarter = sub.start + (sub.end - sub.start) * 0.75;
            let (Some(middle_point), Some(first_quarter_point), Some(third_quarter_point)) = (
                middle_point,
                nurbs_profile_point(ctx, evaluator, nurbs, first_quarter)
                    .map_err(HalveAbort::Codec)?,
                nurbs_profile_point(ctx, evaluator, nurbs, third_quarter)
                    .map_err(HalveAbort::Codec)?,
            ) else {
                return Err(HalveAbort::Stop(ProfileSamplingStop::Unresolved));
            };
            let flatness =
                cadmpeg_ir::math::array::segment_distance(first_quarter_point, sub.from, sub.to)
                    .max(cadmpeg_ir::math::array::segment_distance(
                        middle_point,
                        sub.from,
                        sub.to,
                    ))
                    .max(cadmpeg_ir::math::array::segment_distance(
                        third_quarter_point,
                        sub.from,
                        sub.to,
                    ));
            if !(flatness.is_finite() && tolerance.is_finite() && tolerance > 0.0) {
                return Err(HalveAbort::Stop(ProfileSamplingStop::Unresolved));
            }
            if flatness <= tolerance {
                return accept();
            }
            let current_depth = usize::try_from(sub.depth)
                .ok()
                .and_then(|d| base_depth.checked_add(d));
            if current_depth.is_none_or(|d| d >= MAX_DEPTH) {
                return Err(HalveAbort::Stop(ProfileSamplingStop::Capped {
                    bound: "MAX_DEPTH",
                    value: MAX_DEPTH,
                }));
            }
            midpoints.insert(first_quarter.to_bits(), first_quarter_point);
            midpoints.insert(third_quarter.to_bits(), third_quarter_point);
            Ok(cadmpeg_ir::numeric::halve::Step::Split {
                middle_t: middle,
                middle: middle_point,
            })
        },
    );
    match result {
        Ok((_, out_points)) => {
            for point in out_points.into_iter().skip(1) {
                if let Err(stop) = append_nurbs_profile_point(points, point) {
                    return Ok(Err(stop));
                }
            }
            Ok(Ok(()))
        }
        Err(HalveAbort::Stop(stop)) => Ok(Err(stop)),
        Err(HalveAbort::Codec(err)) => Err(err),
    }
}

fn nurbs_profile_polyline(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    nurbs: &NurbsCurve,
    tolerance: f64,
) -> Result<Result<Vec<[f64; 2]>, ProfileSamplingStop>, cadmpeg_core::CodecError> {
    let Some(range) = nurbs_intrinsic_parameter_range(nurbs) else {
        return Ok(Err(ProfileSamplingStop::Unresolved));
    };
    let mut evaluator = cadmpeg_ir::eval::decode::NurbsPointEvaluator::new(nurbs);
    let [lower, upper] = cadmpeg_ir::scalar::FiniteReal::raw_array(range);
    let Some(first) = nurbs_profile_point(ctx, &mut evaluator, nurbs, lower)? else {
        return Ok(Err(ProfileSamplingStop::Unresolved));
    };
    let mut points = Vec::new();
    if let Err(stop) = append_nurbs_profile_point(&mut points, first) {
        return Ok(Err(stop));
    }
    let mut previous = Some((lower, first));
    for pair in nurbs.knots().windows(2) {
        let start = pair[0].max(lower);
        let end = pair[1].min(upper);
        if start >= end {
            continue;
        }
        let start_point = if let Some((_, point)) =
            previous.filter(|(param, _)| param.to_bits() == start.to_bits())
        {
            point
        } else {
            let Some(point) = nurbs_profile_point(ctx, &mut evaluator, nurbs, start)? else {
                return Ok(Err(ProfileSamplingStop::Unresolved));
            };
            point
        };
        let Some(end_point) = nurbs_profile_point(ctx, &mut evaluator, nurbs, end)? else {
            return Ok(Err(ProfileSamplingStop::Unresolved));
        };
        previous = Some((end, end_point));
        if points.last().copied() != Some(start_point) {
            if let Err(stop) = append_nurbs_profile_point(&mut points, start_point) {
                return Ok(Err(stop));
            }
        }
        if let Err(stop) = append_nurbs_profile_span(
            ctx,
            &mut evaluator,
            nurbs,
            &NurbsProfileSpan {
                start,
                end,
                start_point,
                end_point,
                tolerance,
                depth: 0,
            },
            &mut points,
        )? {
            return Ok(Err(stop));
        }
    }
    Ok(if points.len() >= 2 {
        Ok(points)
    } else {
        Err(ProfileSamplingStop::Unresolved)
    })
}

fn profile_nurbs_polyline(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    segment: &ProfileEntity,
    tolerance: f64,
) -> Result<Result<Vec<[f64; 2]>, ProfileSamplingStop>, cadmpeg_core::CodecError> {
    let Some(sketch) = segment.geometry.to_sketch() else {
        return Ok(Err(ProfileSamplingStop::Unresolved));
    };
    let Some(nurbs) = oriented_sketch_nurbs_curve(&sketch, segment.reversed) else {
        return Ok(Err(ProfileSamplingStop::Unresolved));
    };
    nurbs_profile_polyline(ctx, &nurbs, tolerance)
}

#[cfg(test)]
fn polylines_intersect(
    first: &[[f64; 2]],
    second: &[[f64; 2]],
    tolerance: f64,
    contacts: [Option<[f64; 2]>; 2],
) -> bool {
    for first_segment in first.windows(2) {
        for second_segment in second.windows(2) {
            if segments_intersect(
                [first_segment[0], first_segment[1]],
                [second_segment[0], second_segment[1]],
                tolerance,
                contacts,
            ) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
pub(in super::super) fn profile_segments_intersect(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    first: &ProfileEntity,
    second: &ProfileEntity,
    tolerance: f64,
    contacts: [Option<[f64; 2]>; 2],
) -> Result<bool, cadmpeg_core::CodecError> {
    let first_nurbs = matches!(first.geometry, ProfileGeometry::Nurbs { .. });
    let second_nurbs = matches!(second.geometry, ProfileGeometry::Nurbs { .. });
    if first_nurbs || second_nurbs {
        if first_nurbs {
            if let Some(arc) = profile_arc(second) {
                let Ok(polyline) = profile_nurbs_polyline(ctx, first, tolerance)? else {
                    return Ok(false);
                };
                for segment in polyline.windows(2) {
                    if line_arc_intersect([segment[0], segment[1]], arc, tolerance, contacts) {
                        return Ok(true);
                    }
                }
                return Ok(false);
            }
        }
        if second_nurbs {
            if let Some(arc) = profile_arc(first) {
                let Ok(polyline) = profile_nurbs_polyline(ctx, second, tolerance)? else {
                    return Ok(false);
                };
                for segment in polyline.windows(2) {
                    if line_arc_intersect([segment[0], segment[1]], arc, tolerance, contacts) {
                        return Ok(true);
                    }
                }
                return Ok(false);
            }
        }
        let first_line = [first.start(), first.end()];
        let second_line = [second.start(), second.end()];
        let first_polyline = if first_nurbs {
            profile_nurbs_polyline(ctx, first, tolerance)?.ok()
        } else {
            None
        };
        if first_nurbs && first_polyline.is_none() {
            return Ok(true);
        }
        let second_polyline = if second_nurbs {
            profile_nurbs_polyline(ctx, second, tolerance)?.ok()
        } else {
            None
        };
        if second_nurbs && second_polyline.is_none() {
            return Ok(true);
        }
        return Ok(polylines_intersect(
            first_polyline
                .as_ref()
                .map_or(first_line.as_slice(), Vec::as_slice),
            second_polyline
                .as_ref()
                .map_or(second_line.as_slice(), Vec::as_slice),
            tolerance,
            contacts,
        ));
    }
    Ok(match (profile_arc(first), profile_arc(second)) {
        (None, None) => segments_intersect(
            [first.start(), first.end()],
            [second.start(), second.end()],
            tolerance,
            contacts,
        ),
        (None, Some(arc)) => {
            line_arc_intersect([first.start(), first.end()], arc, tolerance, contacts)
        }
        (Some(arc), None) => {
            line_arc_intersect([second.start(), second.end()], arc, tolerance, contacts)
        }
        (Some(first), Some(second)) => arcs_intersect(first, second, tolerance, contacts),
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct PieceBounds {
    min: [f64; 2],
    max: [f64; 2],
}

impl PieceBounds {
    const EMPTY: Self = Self {
        min: [f64::INFINITY; 2],
        max: [f64::NEG_INFINITY; 2],
    };

    fn include(&mut self, point: [f64; 2]) {
        for ((min, max), value) in self.min.iter_mut().zip(&mut self.max).zip(point) {
            *min = min.min(value);
            *max = max.max(value);
        }
    }

    fn union(mut self, other: Self) -> Self {
        self.include(other.min);
        self.include(other.max);
        self
    }

    fn widened(self, margin: f64) -> Self {
        Self {
            min: self.min.map(|value| value - margin),
            max: self.max.map(|value| value + margin),
        }
    }

    fn contains(self, point: [f64; 2]) -> bool {
        (0..2).all(|axis| self.min[axis] <= point[axis] && point[axis] <= self.max[axis])
    }

    fn covers(self, other: Self) -> bool {
        self.contains(other.min) && self.contains(other.max)
    }

    fn overlaps(self, other: Self) -> bool {
        (0..2).all(|axis| self.min[axis] <= other.max[axis] && other.min[axis] <= self.max[axis])
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ProfilePiece {
    Line([[f64; 2]; 2]),
    Arc(([f64; 2], f64, f64, f64)),
}

impl ProfilePiece {
    fn segment(self) -> Option<PlanarSegment> {
        Some(match self {
            Self::Line([start, end]) => PlanarSegment::Line {
                start: Point2::new(start[0], start[1]),
                end: Point2::new(end[0], end[1]),
            },
            Self::Arc((center, radius, start, delta)) => PlanarSegment::Arc {
                center: Point2::new(center[0], center[1]),
                radius: PositiveLength::new(radius)?,
                start_angle: start,
                end_angle: start + delta,
            },
        })
    }

    fn bounds(self) -> PieceBounds {
        let mut bounds = PieceBounds::EMPTY;
        match self {
            Self::Line([start, end]) => {
                bounds.include(start);
                bounds.include(end);
            }
            Self::Arc((center, radius, _, _)) => {
                let radius = radius.abs();
                bounds.include([center[0] - radius, center[1] - radius]);
                bounds.include([center[0] + radius, center[1] + radius]);
            }
        }
        bounds
    }

    fn intersects(self, other: Self, tolerance: f64, contacts: [Option<[f64; 2]>; 2]) -> bool {
        match (self, other) {
            (Self::Line(first), Self::Line(second)) => {
                segments_intersect(first, second, tolerance, contacts)
            }
            (Self::Line(line), Self::Arc(arc)) | (Self::Arc(arc), Self::Line(line)) => {
                line_arc_intersect(line, arc, tolerance, contacts)
            }
            (Self::Arc(first), Self::Arc(second)) => {
                arcs_intersect(first, second, tolerance, contacts)
            }
        }
    }
}

struct ContainmentShape {
    segments: Vec<PlanarSegment>,
    bounds: PieceBounds,
    tolerance: f64,
}

impl ContainmentShape {
    fn new_with_cached(
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        profile: &ExtrusionProfile,
        cached_polylines: &[Option<Vec<[f64; 2]>>],
        cached_tolerance: f64,
    ) -> Result<Result<Self, ProfileSamplingStop>, cadmpeg_core::CodecError> {
        let scale = profile
            .iter()
            .flat_map(|entity| entity.start().into_iter().chain(entity.end()))
            .map(f64::abs)
            .fold(1.0, f64::max);
        let tolerance = EPS_GEOMETRY_AGREEMENT * scale;
        let mut pieces = Vec::new();
        let mut bounds = PieceBounds::EMPTY;
        for (segment_index, segment) in profile.iter().enumerate() {
            bounds.include(segment.start());
            bounds.include(segment.end());
            if matches!(segment.geometry, ProfileGeometry::Nurbs { .. }) {
                let owned_polyline;
                let polyline: &[[f64; 2]] = if tolerance.to_bits() == cached_tolerance.to_bits() {
                    if let Some(cached) = cached_polylines
                        .get(segment_index)
                        .and_then(Option::as_deref)
                    {
                        cached
                    } else {
                        owned_polyline = match profile_nurbs_polyline(ctx, segment, tolerance)? {
                            Ok(polyline) => polyline,
                            Err(stop) => return Ok(Err(stop)),
                        };
                        &owned_polyline
                    }
                } else {
                    owned_polyline = match profile_nurbs_polyline(ctx, segment, tolerance)? {
                        Ok(polyline) => polyline,
                        Err(stop) => return Ok(Err(stop)),
                    };
                    &owned_polyline
                };
                pieces.extend(
                    polyline
                        .windows(2)
                        .map(|pair| ProfilePiece::Line([pair[0], pair[1]])),
                );
            } else {
                pieces.push(segment.piece());
            }
        }
        for piece in &pieces {
            bounds = bounds.union(piece.bounds());
        }
        Ok(Ok(Self {
            segments: pieces
                .into_iter()
                .filter_map(ProfilePiece::segment)
                .collect(),
            bounds: bounds.widened(tolerance),
            tolerance,
        }))
    }

    fn strictly_contains(&self, point: [f64; 2]) -> bool {
        let point = Point2::new(point[0], point[1]);
        self.segments
            .iter()
            .all(|segment| segment.distance(point) > self.tolerance)
            && loop_winding(point, self.segments.iter().copied()) != 0
    }
}

#[cfg(test)]
pub(in super::super) fn profile_strictly_contains(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    profile: &ExtrusionProfile,
    point: [f64; 2],
) -> Result<bool, cadmpeg_core::CodecError> {
    Ok(ContainmentShape::new_with_cached(ctx, profile, &[], 0.0)?
        .is_ok_and(|shape| shape.strictly_contains(point)))
}

#[cfg(test)]
pub(in super::super) fn profile_strictly_contains_each<const N: usize>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    profile: &ExtrusionProfile,
    points: [[f64; 2]; N],
) -> Result<[bool; N], cadmpeg_core::CodecError> {
    let shape = ContainmentShape::new_with_cached(ctx, profile, &[], 0.0)?;
    Ok(points.map(|point| {
        shape
            .as_ref()
            .is_ok_and(|shape| shape.strictly_contains(point))
    }))
}

const PROFILE_VALIDATION_WORK_PER_PIECE: usize = 256;
const PROFILE_VALIDATION_WORK_FLOOR: usize = 1 << 22;

struct ProfileValidationWork {
    budget: cadmpeg_core::decode::WorkBudget,
    limit: usize,
    capped: Option<String>,
}

impl ProfileValidationWork {
    fn new(pieces: usize, floor: usize) -> Option<Self> {
        let limit = pieces
            .checked_mul(PROFILE_VALIDATION_WORK_PER_PIECE)?
            .max(floor);
        Some(Self {
            budget: cadmpeg_core::decode::WorkBudget::new(limit),
            limit,
            capped: None,
        })
    }

    fn charge(&mut self, work: usize) -> bool {
        if self.budget.charge_by(work) {
            return true;
        }
        self.capped.get_or_insert_with(|| {
            format!(
                "profile validation reached its local work limit of {} units \
                 (PROFILE_VALIDATION_WORK_PER_PIECE ({PROFILE_VALIDATION_WORK_PER_PIECE}) per \
                 compared piece, at least PROFILE_VALIDATION_WORK_FLOOR \
                 ({PROFILE_VALIDATION_WORK_FLOOR}))",
                self.limit
            )
        });
        false
    }

    fn sampling_stopped(&mut self, stop: ProfileSamplingStop) {
        if self.capped.is_none() {
            self.capped = stop.cap_reason();
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct SourcedPiece {
    source: usize,
    piece: ProfilePiece,
    bounds: PieceBounds,
}

impl SourcedPiece {
    fn new(source: usize, piece: ProfilePiece, tolerance: f64) -> Self {
        Self {
            source,
            piece,
            bounds: piece.bounds().widened(tolerance),
        }
    }
}

type CachedProfilePolylines = Vec<Vec<Option<Vec<[f64; 2]>>>>;

fn profile_set_pieces(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    profiles: &[ExtrusionProfile],
    tolerance: f64,
) -> Result<
    Result<(Vec<SourcedPiece>, CachedProfilePolylines), ProfileSamplingStop>,
    cadmpeg_core::CodecError,
> {
    let mut pieces = Vec::new();
    let mut cached_polylines = Vec::new();
    let mut unresolved = false;
    let mut source = 0usize;
    for profile in profiles {
        let mut profile_polylines = Vec::new();
        for segment in profile {
            if matches!(segment.geometry, ProfileGeometry::Nurbs { .. }) {
                match profile_nurbs_polyline(ctx, segment, tolerance)? {
                    Ok(polyline) => {
                        pieces.extend(polyline.windows(2).map(|pair| {
                            SourcedPiece::new(
                                source,
                                ProfilePiece::Line([pair[0], pair[1]]),
                                tolerance,
                            )
                        }));
                        profile_polylines.push(Some(polyline));
                    }
                    Err(ProfileSamplingStop::Unresolved) => {
                        unresolved = true;
                        profile_polylines.push(None);
                    }
                    Err(stop) => return Ok(Err(stop)),
                }
            } else {
                profile_polylines.push(None);
                pieces.push(SourcedPiece::new(source, segment.piece(), tolerance));
            }
            source = source.checked_add(1).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("profile segment count overflow")
            })?;
        }
        cached_polylines.push(profile_polylines);
    }
    let unarced = profiles
        .iter()
        .flatten()
        .filter(|segment| profile_arc(segment).is_none())
        .count();
    if unresolved && unarced >= 2 {
        return Ok(Err(ProfileSamplingStop::Unresolved));
    }
    Ok(Ok((pieces, cached_polylines)))
}

fn segment_contacts(
    profiles: &[ExtrusionProfile],
    locations: &[(usize, usize)],
    first: usize,
    second: usize,
) -> [Option<[f64; 2]>; 2] {
    let ((first_profile, first_index), (second_profile, second_index)) =
        (locations[first], locations[second]);
    if first_profile != second_profile {
        return [None, None];
    }
    let profile = &profiles[first_profile];
    [
        (first_index.checked_add(1) == Some(second_index)).then_some(profile[first_index].end()),
        (first_index == 0 && second_index.checked_add(1) == Some(profile.len()))
            .then_some(profile[first_index].start()),
    ]
}

fn profile_set_intersects(
    profiles: &[ExtrusionProfile],
    pieces: &mut [SourcedPiece],
    tolerance: f64,
    work: &mut ProfileValidationWork,
) -> bool {
    let locations = profiles
        .iter()
        .enumerate()
        .flat_map(|(profile, segments)| (0..segments.len()).map(move |index| (profile, index)))
        .collect::<Vec<_>>();
    pieces.sort_by(|first, second| first.bounds.min[0].total_cmp(&second.bounds.min[0]));
    for (position, first) in pieces.iter().enumerate() {
        let Some(rest) = position.checked_add(1).and_then(|next| pieces.get(next..)) else {
            return true;
        };
        for second in rest {
            if second.bounds.min[0] > first.bounds.max[0] {
                break;
            }
            if !work.charge(1) {
                return true;
            }
            if first.source == second.source || !first.bounds.overlaps(second.bounds) {
                continue;
            }
            let (first, second) = if first.source < second.source {
                (first, second)
            } else {
                (second, first)
            };
            let contacts = segment_contacts(profiles, &locations, first.source, second.source);
            if first.piece.intersects(second.piece, tolerance, contacts) {
                return true;
            }
        }
    }
    false
}

fn sole_outer_profile(
    first_points: &[[f64; 2]],
    shapes: &[Option<ContainmentShape>],
    work: &mut ProfileValidationWork,
) -> Option<usize> {
    let mut first_point_bounds = PieceBounds::EMPTY;
    for point in first_points {
        first_point_bounds.include(*point);
    }
    let mut outer = None;
    for (candidate, shape) in shapes.iter().enumerate() {
        let Some(shape) = shape
            .as_ref()
            .filter(|shape| shape.bounds.covers(first_point_bounds))
        else {
            continue;
        };
        let mut contains_all = true;
        for (index, point) in first_points.iter().enumerate() {
            if index == candidate {
                continue;
            }
            if !work.charge(cadmpeg_core::decode::work_units(shape.segments.len())) {
                return None;
            }
            if !shape.strictly_contains(*point) {
                contains_all = false;
                break;
            }
        }
        if contains_all && outer.replace(candidate).is_some() {
            return None;
        }
    }
    outer
}

fn inner_profiles_nest(
    first_points: &[[f64; 2]],
    shapes: &[Option<ContainmentShape>],
    outer: usize,
    work: &mut ProfileValidationWork,
) -> bool {
    let mut by_x = (0..first_points.len())
        .filter(|index| *index != outer)
        .collect::<Vec<_>>();
    by_x.sort_by(|first, second| first_points[*first][0].total_cmp(&first_points[*second][0]));
    for (container, shape) in shapes.iter().enumerate() {
        let Some(shape) = shape.as_ref().filter(|_| container != outer) else {
            continue;
        };
        let from = by_x.partition_point(|index| first_points[*index][0] < shape.bounds.min[0]);
        for &other in &by_x[from..] {
            let point = first_points[other];
            if point[0] > shape.bounds.max[0] {
                break;
            }
            if !work.charge(1) {
                return true;
            }
            if other == container || !shape.bounds.contains(point) {
                continue;
            }
            if !work.charge(cadmpeg_core::decode::work_units(shape.segments.len())) {
                return true;
            }
            if shape.strictly_contains(point) {
                return true;
            }
        }
    }
    false
}

/// Order a profile set as one outer profile followed by its holes, when no
/// two segments meet away from their shared endpoints, exactly one profile
/// contains the others, and no hole contains another. Each profile runs with
/// the material on its left: the outer one counterclockwise and the holes
/// clockwise. A stored profile starts along its first curve, so its winding
/// tells nothing, and one that runs the other way is turned.
///
/// A set that is not such a set of profiles gives `None`, and `refusal` states
/// why.
pub(in super::super) fn ordered_extrusion_profiles(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    profiles: Vec<ExtrusionProfile>,
    refusal: &mut crate::lane_refusal::LaneRefusals,
) -> Result<Option<Vec<ValidatedProfile>>, cadmpeg_core::CodecError> {
    ordered_extrusion_profiles_within(ctx, profiles, PROFILE_VALIDATION_WORK_FLOOR, refusal)
}

fn ordered_extrusion_profiles_within(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    profiles: Vec<ExtrusionProfile>,
    work_floor: usize,
    refusal: &mut crate::lane_refusal::LaneRefusals,
) -> Result<Option<Vec<ValidatedProfile>>, cadmpeg_core::CodecError> {
    const RECORD: &str = "extrusion profile set";
    if profiles.is_empty() || profiles.iter().any(Vec::is_empty) {
        refusal.note(RECORD, &"a profile has no curve");
        return Ok(None);
    }
    let scale = profiles
        .iter()
        .flatten()
        .flat_map(|entity| entity.start().into_iter().chain(entity.end()))
        .map(f64::abs)
        .fold(1.0, f64::max);
    let tolerance = EPS_GEOMETRY_AGREEMENT * scale;
    let (mut pieces, cached_polylines) = match profile_set_pieces(ctx, &profiles, tolerance)? {
        Ok(result) => result,
        Err(stop) => {
            match stop.cap_reason() {
                Some(reason) => refusal.note(RECORD, &reason),
                None => refusal.note(RECORD, &UNSAMPLED_PROFILE),
            }
            return Ok(None);
        }
    };
    let Some(mut work) = ProfileValidationWork::new(pieces.len(), work_floor) else {
        refusal.note(
            RECORD,
            &format_args!(
                "{} pieces overflow the profile validation work limit",
                pieces.len()
            ),
        );
        return Ok(None);
    };
    let ordered = order_validated_profiles(
        ctx,
        profiles,
        &mut pieces,
        &cached_polylines,
        tolerance,
        &mut work,
    )?;
    let reason = match (work.capped, ordered) {
        (Some(capped), _) => capped,
        (None, Err(reason)) => reason.to_owned(),
        (None, Ok(ordered)) => return Ok(Some(ordered)),
    };
    refusal.note(RECORD, &reason);
    Ok(None)
}

const UNSAMPLED_PROFILE: &str = "a spline of a profile has a point that is not finite";

fn order_validated_profiles(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    profiles: Vec<ExtrusionProfile>,
    pieces: &mut [SourcedPiece],
    cached_polylines: &[Vec<Option<Vec<[f64; 2]>>>],
    tolerance: f64,
    work: &mut ProfileValidationWork,
) -> Result<Result<Vec<ValidatedProfile>, &'static str>, cadmpeg_core::CodecError> {
    if profile_set_intersects(&profiles, pieces, tolerance, work) {
        return Ok(Err("two curves meet away from a shared end"));
    }
    let outer = if profiles.len() == 1 {
        0
    } else {
        let mut shapes = Vec::new();
        for (profile_index, profile) in profiles.iter().enumerate() {
            shapes.push(
                match ContainmentShape::new_with_cached(
                    ctx,
                    profile,
                    cached_polylines
                        .get(profile_index)
                        .map_or(&[], Vec::as_slice),
                    tolerance,
                )? {
                    Ok(shape) => Some(shape),
                    Err(ProfileSamplingStop::Unresolved) => None,
                    Err(stop) => {
                        work.sampling_stopped(stop);
                        return Ok(Err(UNSAMPLED_PROFILE));
                    }
                },
            );
        }
        let first_points = profiles
            .iter()
            .map(|profile| profile[0].start())
            .collect::<Vec<_>>();
        let Some(outer) = sole_outer_profile(&first_points, &shapes, work) else {
            return Ok(Err("no one profile contains all others"));
        };
        if inner_profiles_nest(&first_points, &shapes, outer, work) {
            return Ok(Err("one hole contains another"));
        }
        outer
    };
    let mut validated = Vec::new();
    for (profile_index, profile) in profiles.into_iter().enumerate() {
        let Some(profile) = ValidatedProfile::new_with_cached(
            ctx,
            profile,
            cached_polylines
                .get(profile_index)
                .map_or(&[], Vec::as_slice),
            tolerance,
            work,
        )?
        else {
            return Ok(Err("a profile encloses no area that can be evaluated"));
        };
        validated.push(profile);
    }
    validated.swap(0, outer);
    let profiles = validated.into_iter().enumerate().map(|(index, profile)| {
        let counterclockwise = profile.area().is_sign_positive();
        if counterclockwise == (index == 0) {
            profile
        } else {
            profile.turned()
        }
    });
    Ok(Ok(profiles.collect()))
}

#[cfg(test)]
mod evaluation_tests;

#[cfg(test)]
mod admission_tests;
