// SPDX-License-Identifier: Apache-2.0
//! A point inside a face whose boundary has no parameter curves.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::{
    analytic_surface_parameters_solved, finite_or_refusal, nurbs_pcurve_parameter_domain,
    nurbs_surface_parameter_near_point, surface_partials_solved, SurfacePartials,
};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::Sense;

use super::{point_segment_distance, EDGE_SAMPLES};

/// The steps of a walk over the extent of the boundary.
const STEPS_OVER_EXTENT: f64 = 16.0;
/// The steps after which a walk that meets no boundary ends.
const LONGEST_WALK: u32 = 64;

/// A face as its surface and its rings, each with [`EDGE_SAMPLES`] points on
/// every edge in the direction in which the face runs it. The face lies to the
/// left of its rings about its normal.
pub(super) struct RingedFace<'a> {
    pub(super) surface: &'a SolvedSurfaceGeometry,
    pub(super) sense: Sense,
    pub(super) rings: &'a [Vec<Point3>],
}

impl RingedFace<'_> {
    /// A point of the face away from its rings: the middle of the longest walk
    /// that leaves the middle of an edge at a right angle and ends at the
    /// boundary of the face or of its surface. `None` where no walk has a step.
    pub(super) fn inside_point(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<Option<Point3>, CodecError> {
        let Some(surface) = self.surface.flattened() else {
            return Ok(None);
        };
        let points = || self.rings.iter().flatten();
        let span = |axis: fn(&Point3) -> f64| {
            points().map(axis).fold(f64::NEG_INFINITY, f64::max)
                - points().map(axis).fold(f64::INFINITY, f64::min)
        };
        let extent = Vector3::new(span(|p| p.x), span(|p| p.y), span(|p| p.z)).norm();
        let step = extent / STEPS_OVER_EXTENT;
        if !(step.is_finite() && step > 0.0) {
            return Ok(None);
        }
        let mut longest = Vec::new();
        for edge in self.rings.iter().flat_map(|ring| ring.chunks(EDGE_SAMPLES)) {
            let middle = EDGE_SAMPLES / 2;
            let (Some(&before), Some(&start), Some(&after)) =
                (edge.get(middle - 1), edge.get(middle), edge.get(middle + 1))
            else {
                continue;
            };
            let walk = self.walk(&surface, start, after.vector_from(before), step, ctx)?;
            if walk.len() > longest.len() {
                longest = walk;
            }
        }
        Ok(longest.get(longest.len() / 2).copied())
    }

    /// The points of a walk in steps of the length `step` from `start`, a point
    /// of an edge that runs `along`, to the left.
    fn walk(
        &self,
        surface: &SolvedSurfaceGeometry,
        start: Point3,
        along: Vector3,
        step: f64,
        ctx: &DecodeContext<'_>,
    ) -> Result<Vec<Point3>, CodecError> {
        let partials_at = |uv: Point2| -> Result<Option<SurfacePartials>, CodecError> {
            let admission = EvaluationAdmission::Decode(ctx);
            let partials = surface_partials_solved(admission, surface, uv.u, uv.v);
            Ok(finite_or_refusal(partials)?.map(SurfacePartials::into_raw))
        };
        let mut walked = Vec::new();
        let (place, domain) = match surface {
            SolvedSurfaceGeometry::Nurbs(nurbs) => {
                let admission = EvaluationAdmission::Decode(ctx);
                let place = nurbs_surface_parameter_near_point(admission, nurbs, start, None)?;
                (place, surface_domain(nurbs))
            }
            _ => (analytic_surface_parameters_solved(surface, start), None),
        };
        let Some(place) = place.map(|place| place.get()) else {
            return Ok(walked);
        };
        let Some(here) = partials_at(place)?.filter(|here| here.point.distance(start) < step)
        else {
            return Ok(walked);
        };
        let left = match self.sense {
            Sense::Forward => here.du.cross(here.dv).cross(along),
            Sense::Reversed => along.cross(here.du.cross(here.dv)),
        };
        let Some([along_u, along_v]) = chart_step(&here, left, step) else {
            return Ok(walked);
        };
        let mut previous = here.point;
        for count in (1..=LONGEST_WALK).map(f64::from) {
            let uv = Point2::new(place.u + count * along_u, place.v + count * along_v);
            let holds = |[[u0, u1], [v0, v1]]: [[f64; 2]; 2]| {
                (u0..=u1).contains(&uv.u) && (v0..=v1).contains(&uv.v)
            };
            if !domain.is_none_or(holds) {
                break;
            }
            let Some(point) = partials_at(uv)?.map(|next| next.point) else {
                break;
            };
            let near = 0.5 * previous.distance(point);
            let at_ring = self.rings.iter().any(|ring| {
                let next = ring.iter().cycle().skip(1);
                ring.iter()
                    .zip(next)
                    .any(|(&from, &to)| point_segment_distance(point, from, to) < near)
            });
            if at_ring {
                break;
            }
            walked.push(point);
            previous = point;
        }
        Ok(walked)
    }
}

/// The change of the parameters at `here` that moves the point by the length
/// `step` along `direction`, which is tangent to the surface. `None` where the
/// parameters do not move the point both ways.
fn chart_step(here: &SurfacePartials, direction: Vector3, step: f64) -> Option<[f64; 2]> {
    let (uu, uv, vv) = (
        here.du.dot(here.du),
        here.du.dot(here.dv),
        here.dv.dot(here.dv),
    );
    let (u, v) = (direction.dot(here.du), direction.dot(here.dv));
    let scale = step / (direction.norm() * (uu * vv - uv * uv));
    let moved = [(u * vv - v * uv) * scale, (v * uu - u * uv) * scale];
    moved
        .iter()
        .all(|parameter| parameter.is_finite())
        .then_some(moved)
}

fn surface_domain(surface: &NurbsSurface) -> Option<[[f64; 2]; 2]> {
    let u = nurbs_pcurve_parameter_domain(surface.u_degree(), surface.u_knots(), surface.u_count());
    let v = nurbs_pcurve_parameter_domain(surface.v_degree(), surface.v_knots(), surface.v_count());
    Some([u?.endpoints(), v?.endpoints()])
}
