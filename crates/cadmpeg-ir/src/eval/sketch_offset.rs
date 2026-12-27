// SPDX-License-Identifier: Apache-2.0
//! Endpoint frames and fitted offset distance for sketch NURBS curves.

use super::nurbs_pcurve_parameter_domain;
use crate::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles};
use crate::math::portable::Portable;
use crate::math::{Point2, Vector3};
use crate::scalar::FiniteReal;
use crate::units::FiniteVector3;

/// Shortest tangent that has a direction.
const EPS_TANGENT_LENGTH: f64 = 1.0e-12;
/// Sine of the angle between parallel tangents that are not quantized.
const EPS_PARALLEL_TANGENTS: f64 = 1.0e-9;
/// Rounding of the distance arithmetic, relative to one plus the coordinates.
const EPS_OFFSET_DISTANCE: f64 = 1.0e-9;

#[derive(Debug, Clone, Copy, PartialEq)]
struct EndFrame {
    point: Point2,
    /// Unit direction of travel.
    tangent: Vector3,
    /// Length of the vector that gave `tangent`.
    span: f64,
}

/// The first and the last end of a bounded planar curve, each with its
/// direction of travel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EndFrames([EndFrame; 2]);

impl EndFrames {
    /// The frames of the ends `[point, tangent]`. `None` for a tangent without
    /// a direction.
    pub fn new(ends: [[Point2; 2]; 2]) -> Option<Self> {
        let frame = |[point, tangent]: [Point2; 2]| {
            let span = tangent.u.portable_hypot(tangent.v);
            (point.is_finite() && span > EPS_TANGENT_LENGTH).then_some(())?;
            Some(EndFrame {
                point,
                tangent: FiniteVector3::new(Vector3::new(tangent.u, tangent.v, 0.0))?
                    .unit_nonzero()?,
                span,
            })
        };
        let [first, last] = ends;
        Some(Self([frame(first)?, frame(last)?]))
    }

    /// The frames of a nonperiodic clamped spline with positive weights. A
    /// tangent runs along the first control-polygon leg that has a length.
    pub fn of_clamped(curve: &PcurveNurbs) -> Option<Self> {
        if curve.periodic() {
            return None;
        }
        let knots = curve.knots();
        let points = curve.pole_rows();
        let domain = nurbs_pcurve_parameter_domain(curve.degree(), knots, points.count())?;
        let [lower, upper] = domain.endpoints();
        let clamp = cadmpeg_core::decode::index_from_u32(curve.degree()) + 1;
        let clamped = knots.iter().take(clamp).all(|knot| *knot == lower)
            && knots
                .iter()
                .skip(points.count())
                .take(clamp)
                .all(|knot| *knot == upper);
        if !clamped {
            return None;
        }
        if let PcurveNurbsPoles::Rational { points } = points {
            if points.iter().any(|pole| pole.weight.get() <= 0.0) {
                return None;
            }
        }
        let last = points.count().checked_sub(1)?;
        let [start, end] = [points.point_at(0)?.get(), points.point_at(last)?.get()];
        let leg = |from: Point2, to: Point2| {
            let leg = Point2::new(to.u - from.u, to.v - from.v);
            (leg.u.portable_hypot(leg.v) > EPS_TANGENT_LENGTH).then_some(leg)
        };
        let start_tangent =
            (1..=last).find_map(|index| leg(start, points.point_at(index)?.get()))?;
        let end_tangent = (0..last)
            .rev()
            .find_map(|index| leg(points.point_at(index)?.get(), end))?;
        Self::new([[start, start_tangent], [end, end_tangent]])
    }

    fn reversed(self) -> Self {
        let [first, last] = self.0;
        Self([last, first].map(|end| EndFrame {
            tangent: end.tangent.scale(-1.0),
            ..end
        }))
    }

    /// Whether the ends meet and the curve runs smoothly through them.
    fn has_smooth_seam(&self, linear_tolerance: f64) -> bool {
        let [first, last] = &self.0;
        let gap = (first.point.u - last.point.u).portable_hypot(first.point.v - last.point.v);
        gap <= linear_tolerance.max(EPS_OFFSET_DISTANCE * coordinate_scale(first.point, last.point))
            && first.tangent.dot(last.tangent) > 0.0
            && first.tangent.cross(last.tangent).norm() <= EPS_PARALLEL_TANGENTS
    }

    /// The signed distance at which `result` is an offset of this curve,
    /// positive on the left.
    ///
    /// The ends must have parallel tangents and one common normal displacement
    /// larger than the tolerance. `result` can run the other way and can have
    /// another degree and other knots. The answer states the frames at the
    /// ends; it does not compare the curves between them.
    ///
    /// Quantized poles turn the tangent of a short leg. When no direction of
    /// travel fits parallel tangents, tangents fit within the angle that
    /// `linear_tolerance` gives the shorter leg, up to the sine
    /// `widest_tangent_sine`. `None` for a bound that is negative or not finite.
    pub fn offset_to(
        &self,
        result: &Self,
        linear_tolerance: f64,
        widest_tangent_sine: f64,
    ) -> Option<FiniteReal> {
        if [linear_tolerance, widest_tangent_sine]
            .iter()
            .any(|bound| !bound.is_finite() || *bound < 0.0)
        {
            return None;
        }
        // Both directions fit two closed curves with a smooth seam and give one
        // distance.
        if self.has_smooth_seam(linear_tolerance) && result.has_smooth_seam(linear_tolerance) {
            return self.frame_offset(result, linear_tolerance, EPS_PARALLEL_TANGENTS);
        }
        let reversed = result.reversed();
        [EPS_PARALLEL_TANGENTS, widest_tangent_sine]
            .into_iter()
            .find_map(|widest| {
                match [result, &reversed]
                    .map(|result| self.frame_offset(result, linear_tolerance, widest))
                {
                    [Some(distance), None] | [None, Some(distance)] => Some(distance),
                    _ => None,
                }
            })
    }

    fn frame_offset(
        &self,
        result: &Self,
        linear_tolerance: f64,
        widest_tangent_sine: f64,
    ) -> Option<FiniteReal> {
        let mut distances = [0.0; 2];
        for ((source, result), distance) in self.0.iter().zip(&result.0).zip(&mut distances) {
            let tangent = source.tangent;
            let parallel = EPS_PARALLEL_TANGENTS
                .max((linear_tolerance / source.span.min(result.span)).min(widest_tangent_sine));
            if tangent.cross(result.tangent).norm() > parallel {
                return None;
            }
            let displacement = |x, y| {
                crate::math::sum::finite_dot(
                    [
                        result.point.u,
                        -source.point.u,
                        result.point.v,
                        -source.point.v,
                    ],
                    [x, x, y, y],
                )
                .ok()
                .map(FiniteReal::get)
            };
            let scale = coordinate_scale(source.point, result.point);
            if displacement(tangent.x, tangent.y)?.abs()
                > linear_tolerance.max(EPS_OFFSET_DISTANCE * scale)
            {
                return None;
            }
            *distance = displacement(-tangent.y, tangent.x)?;
        }
        let [first, last] = distances;
        let scale = 1.0 + first.abs().max(last.abs());
        ((first - last).abs() <= linear_tolerance.max(EPS_OFFSET_DISTANCE * scale)
            && first.abs() > linear_tolerance.max(EPS_OFFSET_DISTANCE))
        .then(|| crate::math::interpolate(first, last, 0.5))
        .flatten()
    }
}

fn coordinate_scale(first: Point2, second: Point2) -> f64 {
    1.0 + first
        .u
        .abs()
        .max(first.v.abs())
        .max(second.u.abs())
        .max(second.v.abs())
}

#[cfg(test)]
mod tests {
    use super::EndFrames;
    use crate::geometry::pcurve::PcurveNurbs;
    use crate::math::Point2;
    use crate::scalar::FiniteReal;

    const TANGENT_SINE: f64 = 1.0e-6;

    fn curve(v: f64, weights: Option<Vec<f64>>) -> PcurveNurbs {
        PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 0.5, 1.0, 1.0],
            vec![
                Point2::new(0.0, v),
                Point2::new(1.0, v),
                Point2::new(2.0, v),
            ],
            weights,
            false,
        )
        .unwrap()
    }

    fn bezier(points: Vec<Point2>) -> EndFrames {
        let curve = PcurveNurbs::from_lanes(
            3,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            points,
            None,
            false,
        )
        .unwrap();
        EndFrames::of_clamped(&curve).unwrap()
    }

    fn offset(source: &EndFrames, result: &EndFrames, linear_tolerance: f64) -> Option<f64> {
        source
            .offset_to(result, linear_tolerance, TANGENT_SINE)
            .map(FiniteReal::get)
    }

    #[test]
    fn clamped_splines_state_the_distance_of_their_end_frames() {
        let source = EndFrames::of_clamped(&curve(0.0, Some(vec![1.0, 2.0, 1.0]))).unwrap();
        let result = EndFrames::of_clamped(&curve(1.0, None)).unwrap();
        assert_eq!(offset(&source, &result, 0.0), Some(1.0));
        assert_eq!(offset(&result, &source, 0.0), Some(-1.0));
        assert_eq!(offset(&source, &result.reversed(), 0.0), Some(1.0));
        assert_eq!(offset(&source, &source, 0.0), None);
        assert_eq!(offset(&source, &result, f64::NAN), None);
    }

    #[test]
    fn a_curve_without_end_tangents_or_with_a_negative_weight_has_no_frames() {
        assert!(EndFrames::of_clamped(&curve(0.0, Some(vec![1.0, -1.0, 1.0]))).is_none());
        let degenerate = PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point2::new(1.0, 2.0); 2],
            None,
            false,
        )
        .unwrap();
        assert!(EndFrames::of_clamped(&degenerate).is_none());
    }

    #[test]
    fn frames_with_extreme_perpendicular_tangents_are_not_an_offset() {
        let frames = |v: f64, tangent: Point2| {
            EndFrames::new([
                [Point2::new(0.0, v), tangent],
                [Point2::new(1.0, v), tangent],
            ])
            .unwrap()
        };
        let source = frames(0.0, Point2::new(1e200, 0.0));
        assert!(offset(&source, &frames(1.0, Point2::new(0.0, 1e200)), 0.0).is_none());
        assert_eq!(
            offset(&source, &frames(1.0, Point2::new(1e200, 0.0)), 0.0),
            Some(1.0)
        );
    }

    #[test]
    fn closed_curves_with_a_smooth_seam_state_one_distance() {
        let seam = |u: f64| {
            let point = Point2::new(u, 0.0);
            let tangent = Point2::new(0.0, 5.0);
            EndFrames::new([[point, tangent], [point, tangent]]).unwrap()
        };
        assert_eq!(offset(&seam(10.0), &seam(8.0), 1.0e-5), Some(2.0));
        let corner = |u: f64| {
            let point = Point2::new(u, 0.0);
            EndFrames::new([
                [point, Point2::new(0.0, 10.0)],
                [point, Point2::new(20.0, -10.0)],
            ])
            .unwrap()
        };
        assert_eq!(offset(&corner(10.0), &corner(8.0), 1.0e-5), None);
    }

    #[test]
    fn a_curve_that_leaves_and_arrives_backwards_is_not_an_offset() {
        let ends = |v: f64, tangent: f64| {
            let tangent = Point2::new(tangent, 0.0);
            EndFrames::new([
                [Point2::new(0.0, v), tangent],
                [Point2::new(10.0, v), tangent],
            ])
            .unwrap()
        };
        assert_eq!(offset(&ends(0.0, 1.0), &ends(5.0, 1.0), 0.0), Some(5.0));
        assert_eq!(offset(&ends(0.0, 1.0), &ends(5.0, -1.0), 0.0), None);
    }

    #[test]
    fn a_closed_offset_has_one_distance_in_both_directions() {
        let ring = |u: f64, tangent: f64| {
            let end = [Point2::new(u, 0.0), Point2::new(0.0, tangent)];
            EndFrames::new([end, end]).unwrap()
        };
        for result in [ring(8.0, 1.0), ring(8.0, -1.0)] {
            assert_eq!(offset(&ring(10.0, 1.0), &result, 0.0), Some(2.0));
        }
    }

    #[test]
    fn a_short_leg_turns_by_the_tolerance_at_most() {
        let line = |v: f64, turn: f64| {
            bezier(vec![
                Point2::new(0.0, v),
                Point2::new(0.1, v + turn),
                Point2::new(1.0, v),
                Point2::new(1.1, v),
            ])
        };
        let source = line(0.0, 0.0);
        assert_eq!(offset(&source, &line(2.0, 5.0e-9), 1.0e-5), Some(2.0));
        assert_eq!(offset(&source, &line(2.0, 5.0e-9), 0.0), None);
        assert_eq!(offset(&source, &line(2.0, 1.0e-4), 1.0e-5), None);
        for sine in [f64::NAN, f64::INFINITY, -1.0] {
            assert_eq!(source.offset_to(&line(2.0, 0.0), 1.0e-5, sine), None);
        }
    }
}
