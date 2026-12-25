#![allow(warnings, clippy::all, clippy::pedantic)]
// SPDX-License-Identifier: Apache-2.0
//! Endpoint frames and fitted offset distance for sketch NURBS curves.

use super::nurbs_pcurve_parameter_domain;
use crate::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles};
use crate::math::portable::Portable;
use crate::math::{Point2, Vector3};
use crate::scalar::FiniteReal;
use crate::units::FiniteVector3;

const EPS_EVAL_CLAMPED_NURBS_PCURVE_ENDPOINT_FRAMES_E12: f64 = 1.0e-12;
const EPS_EVAL_FITTED_NURBS_OFFSET_CANDIDATE_E12: f64 = 1.0e-12;
const EPS_EVAL_FITTED_NURBS_OFFSET_CANDIDATE_E9: f64 = 1.0e-9;

pub(super) fn clamped_nurbs_pcurve_endpoint_frames(
    curve: &PcurveNurbs,
) -> Option<[(Point2, Point2); 2]> {
    let knots = curve.knots();
    let points = curve.pole_rows();
    let domain = nurbs_pcurve_parameter_domain(curve.degree(), knots, points.count())?;
    let [lower, upper] = domain.endpoints();
    let degree = cadmpeg_core::decode::index_from_u32(curve.degree());
    for knot in knots.iter().take(degree + 1) {
        if *knot != lower {
            return None;
        }
    }
    for knot in knots.iter().skip(points.count()).take(degree + 1) {
        if *knot != upper {
            return None;
        }
    }
    if let PcurveNurbsPoles::Rational { points } = points {
        for pole in points {
            if pole.weight.get() <= 0.0 {
                return None;
            }
        }
    }
    let start = points.point_at(0).map(crate::units::FinitePoint2::get)?;
    let last = points.count().checked_sub(1)?;
    let end = points.point_at(last).map(crate::units::FinitePoint2::get)?;
    let mut start_tangent = None;
    for index in 1..points.count() {
        let point = points.point_at(index)?;
        let tangent = Point2::new(point.u - start.u, point.v - start.v);
        if tangent.u.portable_hypot(tangent.v) > EPS_EVAL_CLAMPED_NURBS_PCURVE_ENDPOINT_FRAMES_E12 {
            start_tangent = Some(tangent);
            break;
        }
    }
    let start_tangent = start_tangent?;
    let mut end_tangent = None;
    for index in (0..last).rev() {
        let point = points.point_at(index)?;
        let tangent = Point2::new(end.u - point.u, end.v - point.v);
        if tangent.u.portable_hypot(tangent.v) > EPS_EVAL_CLAMPED_NURBS_PCURVE_ENDPOINT_FRAMES_E12 {
            end_tangent = Some(tangent);
            break;
        }
    }
    end_tangent.map(|end_tangent| [(start, start_tangent), (end, end_tangent)])
}

pub(super) fn fitted_nurbs_offset_candidate(
    source: [(Point2, Point2); 2],
    result: [(Point2, Point2); 2],
    linear_tolerance: f64,
) -> Option<FiniteReal> {
    let mut distances = [0.0; 2];
    for ordinal in 0..2 {
        let (source_point, source_tangent) = source[ordinal];
        let (result_point, result_tangent) = result[ordinal];
        let source_length = source_tangent.u.portable_hypot(source_tangent.v);
        let result_length = result_tangent.u.portable_hypot(result_tangent.v);
        if source_length <= EPS_EVAL_FITTED_NURBS_OFFSET_CANDIDATE_E12
            || result_length <= EPS_EVAL_FITTED_NURBS_OFFSET_CANDIDATE_E12
        {
            return None;
        }
        let source_unit =
            FiniteVector3::new(Vector3::new(source_tangent.u, source_tangent.v, 0.0))?
                .unit_nonzero()?;
        let result_unit =
            FiniteVector3::new(Vector3::new(result_tangent.u, result_tangent.v, 0.0))?
                .unit_nonzero()?;
        if source_unit.cross(result_unit).norm() > EPS_EVAL_FITTED_NURBS_OFFSET_CANDIDATE_E9 {
            return None;
        }
        let offset_projection = |x, y| {
            crate::math::sum::finite_dot(
                [
                    result_point.u,
                    -source_point.u,
                    result_point.v,
                    -source_point.v,
                ],
                [x, x, y, y],
            )
            .ok()
        };
        let tangential = offset_projection(source_unit.x, source_unit.y)?.get();
        let coordinate_scale = 1.0
            + source_point
                .u
                .abs()
                .max(source_point.v.abs())
                .max(result_point.u.abs())
                .max(result_point.v.abs());
        if tangential.abs()
            > linear_tolerance.max(EPS_EVAL_FITTED_NURBS_OFFSET_CANDIDATE_E9 * coordinate_scale)
        {
            return None;
        }
        distances[ordinal] = offset_projection(-source_unit.y, source_unit.x)?.get();
    }
    let scale = 1.0 + distances[0].abs().max(distances[1].abs());
    // Both thresholds are comparison thresholds of this predicate, not the
    // document tolerance: the constant is the double-precision noise floor of
    // the distance arithmetic above, it is never read from the source, and no
    // stated tolerance is stored or reported at the floored magnitude.
    ((distances[0] - distances[1]).abs()
        <= linear_tolerance.max(EPS_EVAL_FITTED_NURBS_OFFSET_CANDIDATE_E9 * scale)
        && distances[0].abs() > linear_tolerance.max(EPS_EVAL_FITTED_NURBS_OFFSET_CANDIDATE_E9))
    .then(|| crate::math::interpolate(distances[0], distances[1], 0.5))
    .flatten()
}

pub(super) fn fitted_nurbs_offset_frame_distance(
    source: &crate::geometry::pcurve::PcurveNurbs,
    result: &crate::geometry::pcurve::PcurveNurbs,
    linear_tolerance: f64,
) -> Option<FiniteReal> {
    if !linear_tolerance.is_finite() || linear_tolerance < 0.0 {
        return None;
    }
    if source.periodic() || result.periodic() {
        return None;
    }
    let source_frames = clamped_nurbs_pcurve_endpoint_frames(source)?;
    let result_frames = clamped_nurbs_pcurve_endpoint_frames(result)?;
    let same = fitted_nurbs_offset_candidate(source_frames, result_frames, linear_tolerance);
    let reversed = fitted_nurbs_offset_candidate(
        source_frames,
        [
            (
                result_frames[1].0,
                Point2::new(-result_frames[1].1.u, -result_frames[1].1.v),
            ),
            (
                result_frames[0].0,
                Point2::new(-result_frames[0].1.u, -result_frames[0].1.v),
            ),
        ],
        linear_tolerance,
    );
    match (same, reversed) {
        (Some(distance), None) | (None, Some(distance)) => Some(distance),
        _ => None,
    }
}

struct Rng(u64);
impl Rng {
    fn unit(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn pick(&mut self, n: usize) -> usize {
        (self.unit() * n as f64) as usize
    }
    fn jitter(&mut self) -> f64 {
        [0.0, 0.0, 1e-12, 1e-10, 1e-8, 5e-7, 2e-6][self.pick(7)] * (self.unit() * 2.0 - 1.0)
    }
}
#[test]
fn throwaway_offset() {
    let mut rng = Rng(99);
    let (mut same, mut none, mut only_old, mut only_new, mut other) = (0, 0, 0, 0, 0);
    for _ in 0..300_000 {
        let tol = [0.0, 1e-6][rng.pick(2)];
        let mut p: Vec<Point2> = (0..4)
            .map(|_| Point2::new(rng.pick(9) as f64, rng.pick(9) as f64))
            .collect();
        if rng.pick(6) == 0 {
            p[3] = p[0];
            let d = Point2::new(p[1].u - p[0].u, p[1].v - p[0].v);
            p[2] = Point2::new(p[0].u - d.u, p[0].v - d.v);
        }
        let d = rng.pick(5) as f64 - 2.0;
        let n = |a: Point2, b: Point2| {
            let l = (b.u - a.u).hypot(b.v - a.v);
            Point2::new(-(b.v - a.v) / l, (b.u - a.u) / l)
        };
        let (n0, n1) = (n(p[0], p[1]), n(p[2], p[3]));
        let mut q: Vec<Point2> = vec![(p[0], n0), (p[1], n0), (p[2], n1), (p[3], n1)]
            .into_iter()
            .map(|(p, n)| Point2::new(p.u + d * n.u + rng.jitter(), p.v + d * n.v + rng.jitter()))
            .collect();
        if rng.pick(2) == 0 {
            q.reverse();
        }
        let make = |p: Vec<Point2>| {
            PcurveNurbs::from_lanes(3, vec![0., 0., 0., 0., 1., 1., 1., 1.], p, None, false)
        };
        let (Ok(a), Ok(b)) = (make(p), make(q)) else {
            continue;
        };
        let old = fitted_nurbs_offset_frame_distance(&a, &b, tol).map(FiniteReal::get);
        let new = super::sketch_offset::EndFrames::of_clamped(&a)
            .zip(super::sketch_offset::EndFrames::of_clamped(&b))
            .and_then(|(a, b)| a.offset_to(&b, tol, 0.0))
            .map(FiniteReal::get);
        match (old, new) {
            (None, None) => none += 1,
            (Some(o), Some(n)) if o == n => same += 1,
            (Some(o), Some(n)) => {
                other += 1;
                if other < 5 {
                    eprintln!("OTHER {o} {n}")
                }
            }
            (Some(_), None) => {
                only_old += 1;
                if only_old < 5 {
                    eprintln!("ONLY OLD {a:?} {b:?}")
                }
            }
            (None, Some(_)) => {
                only_new += 1;
                if only_new < 4 {
                    eprintln!("ONLY NEW {tol} {a:?} {b:?}")
                }
            }
        }
    }
    eprintln!(
        "OFFSET same {same} none {none} other {other} only_old {only_old} only_new {only_new}"
    );
}
