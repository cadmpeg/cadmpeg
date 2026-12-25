// SPDX-License-Identifier: Apache-2.0
//! A point inside a face whose boundary has no parameter curves.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::surface_point_solved;
use cadmpeg_ir::eval::{
    analytic_surface_parameters_solved, finite_or_refusal, nurbs_pcurve_parameter_domain,
    nurbs_surface_parameter_near_point, surface_partials_solved, SurfacePartials,
};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::{IncreasingParameterInterval, Sense};
use std::cmp::Ordering;

use super::track::point_segment_distance;
use super::EDGE_SAMPLES;

/// The first step of a walk over the extent of the boundary, and the growth from
/// one step to the next. The step stays below half of the way walked, so that the
/// middle of a walk that ends beside a ring is far from the ring.
const FIRST_STEP: f64 = 1.0 / 1024.0;
const STEP_GROWTH: f64 = 1.5;
/// The steps after which a walk that meets no ring ends.
const LONGEST_WALK: usize = 28;
/// The part of the last step within which a ring ends a walk. Two steps together
/// leave no place between them.
const RING_REACH: f64 = 0.75;
/// How far an edge can lie from the surface, over the extent of the boundary.
const EDGE_GAP: f64 = 1.0 / 16.0;

/// A face as its surface and its rings, each with [`EDGE_SAMPLES`] points on
/// every edge in the direction in which the face runs it. The face lies to the
/// left of its rings about its normal.
pub(super) struct RingedFace<'a> {
    pub(super) surface: &'a SolvedSurfaceGeometry,
    pub(super) sense: Sense,
    pub(super) rings: &'a [Vec<Point3>],
}

/// The middle of an edge, from which a walk leaves to the left along `per_length`
/// in the parameters.
struct Start {
    place: Point2,
    point: Point3,
    per_length: [f64; 2],
}

struct Walk {
    /// The point of the surface halfway in the parameters.
    middle: Point3,
    length: f64,
    /// Whether the walk ends at a ring, and not at a side of the surface.
    at_ring: bool,
}

impl RingedFace<'_> {
    /// A point of the face away from its rings: the middle of the longest walk
    /// that leaves the middle of an edge at a right angle and ends at a ring or
    /// at a side of the surface. `None` where no walk has a length, and where
    /// only the right side of the rings is bounded: a ring that runs against its
    /// face does not tell where the face lies.
    ///
    /// The point does not depend on the direction or on the first edge of the
    /// rings.
    pub(super) fn inside_point(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<Option<Point3>, CodecError> {
        let Some(surface) = self.surface.flattened() else {
            return Ok(None);
        };
        let edges = || self.rings.iter().flat_map(|ring| ring.chunks(EDGE_SAMPLES));
        // The first sample of an edge is its other end where the edge runs back.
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

    /// The start at the middle of `edge`. `None` where the edge or the parameters
    /// of the surface have no direction there.
    fn start(
        &self,
        surface: &SolvedSurfaceGeometry,
        edge: &[Point3],
        extent: f64,
        ctx: &DecodeContext<'_>,
    ) -> Result<Option<Start>, CodecError> {
        let middle = EDGE_SAMPLES / 2;
        let (Some(&before), Some(&start), Some(&after)) =
            (edge.get(middle - 1), edge.get(middle), edge.get(middle + 1))
        else {
            return Ok(None);
        };
        let admission = EvaluationAdmission::Decode(ctx);
        let place = match surface {
            SolvedSurfaceGeometry::Nurbs(nurbs) => {
                nurbs_surface_parameter_near_point(admission, nurbs, start, None)?
            }
            _ => analytic_surface_parameters_solved(surface, start),
        };
        let Some(place) = place.map(cadmpeg_ir::units::FinitePoint2::get) else {
            return Ok(None);
        };
        let partials = surface_partials_solved(admission, surface, place.u, place.v);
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

    /// The walk from `start` to the left for a `side` of 1, to the right for -1.
    /// `None` where the walk has no length or no end.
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
            let point = surface_point_solved(admission, surface, u, v);
            Ok(finite_or_refusal(point)?.map(cadmpeg_ir::units::FinitePoint3::get))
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
            // The last step to a side of the surface can be a short one.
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

/// The change of the parameters at `here` for a move by the unit length along
/// `direction`, which is tangent to the surface. `None` where the parameters do
/// not move the point both ways.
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

/// The parameters of `surface` that a walk from `place` can take. A cone ends at
/// its apex.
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
            let apex = -cone.radius().get() / cone.half_angle().get().tan();
            if place.v < apex {
                [all, [f64::NEG_INFINITY, apex]]
            } else {
                [all, [apex, f64::INFINITY]]
            }
        }
        _ => [all, all],
    }
}

fn by_coordinates(one: Point3, other: Point3) -> Ordering {
    (one.x.total_cmp(&other.x))
        .then(one.y.total_cmp(&other.y))
        .then(one.z.total_cmp(&other.z))
}
