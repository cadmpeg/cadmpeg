// SPDX-License-Identifier: Apache-2.0
//! A point inside a face whose boundary has no parameter curves.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::surface_point;
use cadmpeg_ir::eval::{
    analytic_surface_parameters_solved, finite_or_refusal,
    nurbs_surface_parameter_and_point_near_point, surface_partials, SurfacePartials,
};
use cadmpeg_ir::geometry::nurbs::nurbs_pcurve_parameter_domain;
use cadmpeg_ir::geometry::revolved::apex_height;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::topology::Sense;
use std::cmp::Ordering;

use super::track::point_segment_distance;
use super::EDGE_SAMPLES;

const FIRST_STEP: f64 = 1.0 / 1024.0;
const STEP_GROWTH: f64 = 1.5;
const LONGEST_WALK: usize = 28;
const RING_REACH: f64 = 0.75;
const EDGE_GAP: f64 = 1.0 / 16.0;
const MIDDLE_SAMPLE: usize = EDGE_SAMPLES / 2;
const BEFORE_MIDDLE_SAMPLE: usize = MIDDLE_SAMPLE - 1;
const AFTER_MIDDLE_SAMPLE: usize = MIDDLE_SAMPLE + 1;

pub(super) struct RingedFace<'a> {
    pub(super) surface: &'a SolvedSurfaceGeometry,
    pub(super) sense: Sense,
    pub(super) rings: &'a [Vec<Point3>],
}

struct Start {
    place: Point2,
    point: Point3,
    per_length: [f64; 2],
}

struct Walk {
    middle: Point3,
    length: f64,
    at_ring: bool,
}

impl RingedFace<'_> {
    pub(super) fn inside_point(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<Option<Point3>, CodecError> {
        let Some(surface) = self.surface.flattened() else {
            return Ok(None);
        };
        let edges = || self.rings.iter().flat_map(|ring| ring.chunks(EDGE_SAMPLES));
        let points = || edges().flat_map(|edge| edge.iter().skip(1));
        let span = |axis: fn(&Point3) -> f64| {
            points().map(axis).fold(f64::NEG_INFINITY, f64::max)
                - points().map(axis).fold(f64::INFINITY, f64::min)
        };
        let extent = Vector3::new(span(|p| p.x), span(|p| p.y), span(|p| p.z)).norm();
        if !(extent.is_finite() && extent > 0.0) {
            return Ok(None);
        }
        let mut starts = Vec::new();
        for edge in edges() {
            starts.extend(self.start(&surface, edge, extent, ctx)?);
        }
        let walks = |side: f64| -> Result<Vec<Option<Walk>>, CodecError> {
            let walk = |start| self.walk(&surface, start, side, extent, ctx);
            starts.iter().map(walk).collect()
        };
        let bounded = |walks: &[Option<Walk>]| {
            let at_ring = |walk: &Option<Walk>| walk.as_ref().is_some_and(|walk| walk.at_ring);
            walks.iter().all(at_ring)
        };
        let left = walks(1.0)?;
        if !bounded(&left) && bounded(&walks(-1.0)?) {
            return Ok(None);
        }
        let longest = left.into_iter().flatten().max_by(|one, other| {
            let by_length = one.length.total_cmp(&other.length);
            (one.at_ring.cmp(&other.at_ring))
                .then(by_length)
                .then_with(|| by_coordinates(one.middle, other.middle))
        });
        Ok(longest.map(|walk| walk.middle))
    }

    fn start(
        &self,
        surface: &SolvedSurfaceGeometry,
        edge: &[Point3],
        extent: f64,
        ctx: &DecodeContext<'_>,
    ) -> Result<Option<Start>, CodecError> {
        let (Some(&before), Some(&start), Some(&after)) = (
            edge.get(BEFORE_MIDDLE_SAMPLE),
            edge.get(MIDDLE_SAMPLE),
            edge.get(AFTER_MIDDLE_SAMPLE),
        ) else {
            return Ok(None);
        };
        let admission = EvaluationAdmission::Decode(ctx);
        let place = match surface {
            SolvedSurfaceGeometry::Nurbs(nurbs) => {
                nurbs_surface_parameter_and_point_near_point(admission, nurbs, start, None)
                    .map(|found| found.map(|(uv, _)| uv))?
            }
            _ => analytic_surface_parameters_solved(surface, start),
        };
        let Some(place) = place.map(cadmpeg_ir::scalar::FinitePoint2::get) else {
            return Ok(None);
        };
        let partials = surface_partials(admission, surface, place.u, place.v);
        let Some(here) = finite_or_refusal(partials)?.map(SurfacePartials::into_raw) else {
            return Ok(None);
        };
        if here.point.distance(start) > EDGE_GAP * extent {
            return Ok(None);
        }
        let along = after.vector_from(before);
        let left = match self.sense {
            Sense::Forward => here.du.cross(here.dv).cross(along),
            Sense::Reversed => along.cross(here.du.cross(here.dv)),
        };
        Ok(parameters_per_length(&here, left).map(|per_length| Start {
            place,
            point: here.point,
            per_length,
        }))
    }

    fn walk(
        &self,
        surface: &SolvedSurfaceGeometry,
        start: &Start,
        side: f64,
        extent: f64,
        ctx: &DecodeContext<'_>,
    ) -> Result<Option<Walk>, CodecError> {
        let place = [start.place.u, start.place.v];
        let direction = start.per_length.map(|rate| side * rate);
        let point_at = |reach: f64| -> Result<Option<Point3>, CodecError> {
            let [u, v] = [0, 1].map(|axis| place[axis] + reach * direction[axis]);
            let admission = EvaluationAdmission::Decode(ctx);
            let point = surface_point(admission, surface, u, v);
            Ok(finite_or_refusal(point)?.map(cadmpeg_ir::scalar::FinitePoint3::get))
        };
        let way_out = |axis: usize, [low, high]: [f64; 2]| {
            let (from, rate) = (place[axis], direction[axis]);
            let side = if rate > 0.0 { high } else { low };
            let reach = (side - from) / rate;
            if rate == 0.0 {
                f64::INFINITY
            } else {
                reach
            }
        };
        let [across, up] = domain_about(surface, start.place);
        let exit = way_out(0, across).min(way_out(1, up));

        let mut step = FIRST_STEP * extent;
        if exit < step {
            return Ok(None);
        }
        let (mut reach, mut previous, mut length) = (0.0, start.point, 0.0);
        for _ in 0..LONGEST_WALK {
            let next = exit.min(reach + step);
            let Some(point) = point_at(next)? else {
                return Ok(None);
            };
            let advance = previous.distance(point);
            length += advance;
            let near = RING_REACH * advance * (step / (next - reach));
            let at_ring = self.rings.iter().any(|ring| {
                let following = ring.iter().cycle().skip(1);
                ring.iter()
                    .zip(following)
                    .any(|(&from, &to)| point_segment_distance(point, from, to) < near)
            });
            if at_ring || next >= exit {
                return Ok(point_at(0.5 * next)?.map(|middle| Walk {
                    middle,
                    length,
                    at_ring,
                }));
            }
            (reach, previous) = (next, point);
            step *= STEP_GROWTH;
        }
        Ok(None)
    }
}

fn parameters_per_length(here: &SurfacePartials, direction: Vector3) -> Option<[f64; 2]> {
    let (uu, uv, vv) = (
        here.du.dot(here.du),
        here.du.dot(here.dv),
        here.dv.dot(here.dv),
    );
    let (u, v) = (direction.dot(here.du), direction.dot(here.dv));
    let scale = (direction.norm() * (uu * vv - uv * uv)).recip();
    let moved = [(u * vv - v * uv) * scale, (v * uu - u * uv) * scale];
    moved
        .iter()
        .all(|parameter| parameter.is_finite())
        .then_some(moved)
}

fn domain_about(surface: &SolvedSurfaceGeometry, place: Point2) -> [[f64; 2]; 2] {
    let all = [f64::NEG_INFINITY, f64::INFINITY];
    match surface {
        SolvedSurfaceGeometry::Nurbs(nurbs) => {
            let u =
                nurbs_pcurve_parameter_domain(nurbs.u_degree(), nurbs.u_knots(), nurbs.u_count());
            let v =
                nurbs_pcurve_parameter_domain(nurbs.v_degree(), nurbs.v_knots(), nurbs.v_count());
            [u, v].map(|domain| domain.map_or(all, IncreasingParameterInterval::endpoints))
        }
        SolvedSurfaceGeometry::Cone(cone) => {
            let slope = cone.half_angle().get().tan();
            apex_height(cone.radius().get(), slope).map_or([all, all], |apex| {
                if place.v < apex {
                    [all, [f64::NEG_INFINITY, apex]]
                } else {
                    [all, [apex, f64::INFINITY]]
                }
            })
        }
        _ => [all, all],
    }
}

fn by_coordinates(one: Point3, other: Point3) -> Ordering {
    (one.x.total_cmp(&other.x))
        .then(one.y.total_cmp(&other.y))
        .then(one.z.total_cmp(&other.z))
}
