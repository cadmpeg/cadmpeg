// SPDX-License-Identifier: Apache-2.0
//! Comparison of curve points with a distance limit.
//!
//! The plain de Boor value of a curve point decides a comparison, unless the
//! distance is within its rounding margin of the limit. The admitted value
//! decides such a comparison, and those on curves without a plain value.

use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::math::Point3;

use super::curve_point;

/// Largest degree with a plain value.
const PLAIN_DEGREE: usize = 5;
/// Rounding margin of a plain and of an admitted value, as a part of the
/// largest pole coordinate.
const ROUNDING: f64 = 4096.0 * f64::EPSILON;

pub(super) struct CurveGauge<'a> {
    curve: &'a NurbsCurve,
    plain: Option<Plain<'a>>,
}

/// A polynomial curve that is continuous inside its domain.
struct Plain<'a> {
    degree: usize,
    knots: &'a [f64],
    poles: Vec<[f64; 3]>,
    margin: f64,
}

impl<'a> CurveGauge<'a> {
    pub(super) fn new(curve: &'a NurbsCurve) -> Self {
        Self {
            curve,
            plain: Plain::new(curve),
        }
    }

    /// Whether the curve has a point at `t` within `limit` of `point`.
    pub(super) fn within(&self, t: f64, point: Point3, limit: f64) -> bool {
        self.plain
            .as_ref()
            .and_then(|plain| decided(plain.point(t)?.distance(point), limit, 2.0 * plain.margin))
            .unwrap_or_else(|| {
                curve_point(self.curve, t).is_some_and(|on| on.distance(point) <= limit)
            })
    }

    /// Whether the curve at `t` and `other` at `s` have points within `limit`
    /// of each other.
    pub(super) fn meets(&self, t: f64, other: &Self, s: f64, limit: f64) -> bool {
        self.plain
            .as_ref()
            .zip(other.plain.as_ref())
            .and_then(|(a, b)| {
                let distance = a.point(t)?.distance(b.point(s)?);
                decided(distance, limit, a.margin + b.margin)
            })
            .unwrap_or_else(|| {
                curve_point(self.curve, t)
                    .zip(curve_point(other.curve, s))
                    .is_some_and(|(a, b)| a.distance(b) <= limit)
            })
    }
}

/// Whether `distance`, which is known within `margin`, is within `limit`.
fn decided(distance: f64, limit: f64, margin: f64) -> Option<bool> {
    ((distance - limit).abs() > margin).then_some(distance <= limit)
}

impl<'a> Plain<'a> {
    fn new(curve: &'a NurbsCurve) -> Option<Self> {
        let degree = usize::try_from(curve.degree()).ok()?;
        if !(1..=PLAIN_DEGREE).contains(&degree) || curve.weights().is_some() {
            return None;
        }
        let knots: &[f64] = curve.knots();
        let poles = curve
            .control_points()
            .into_iter()
            .map(|pole| pole.get().into())
            .collect::<Vec<[f64; 3]>>();
        let domain = knots.get(degree..=poles.len())?;
        let [low, inner @ .., high] = domain else {
            return None;
        };
        let continuous = inner
            .windows(degree + 1)
            .all(|knots| knots[0] < knots[degree]);
        let largest = poles
            .iter()
            .flatten()
            .fold(0.0_f64, |largest, value| largest.max(value.abs()));
        let min_span = domain
            .windows(2)
            .filter_map(|pair| {
                let span = pair[1] - pair[0];
                (span > 0.0).then_some(span)
            })
            .fold(f64::INFINITY, f64::min);
        let max_knot = domain
            .iter()
            .fold(0.0_f64, |largest, knot| largest.max(knot.abs()));
        let well_conditioned = max_knot <= 1.0e6 * min_span;
        (continuous
            && well_conditioned
            && inner.iter().all(|knot| low < knot && knot < high)
            && low < high)
            .then_some(Self {
                degree,
                knots,
                poles,
                margin: ROUNDING * largest,
            })
    }

    fn point(&self, t: f64) -> Option<Point3> {
        let degree = self.degree;
        let last = self.poles.len();
        if !(self.knots[degree]..=self.knots[last]).contains(&t) {
            return None;
        }
        let first = self.knots[degree + 1..last].partition_point(|knot| *knot <= t);
        let mut poles = [[0.0; 3]; PLAIN_DEGREE + 1];
        poles[..=degree].copy_from_slice(&self.poles[first..=first + degree]);
        for level in 1..=degree {
            for index in (level..=degree).rev() {
                let low = self.knots[first + index];
                let high = self.knots[first + index + degree + 1 - level];
                let part = (t - low) / (high - low);
                let [before, at] = [poles[index - 1], poles[index]];
                poles[index] = [
                    before[0] * (1.0 - part) + at[0] * part,
                    before[1] * (1.0 - part) + at[1] * part,
                    before[2] * (1.0 - part) + at[2] * part,
                ];
            }
        }
        Some(poles[degree].into())
    }
}

#[cfg(test)]
mod tests {
    use super::{decided, CurveGauge, Plain};
    use crate::families::freeform::owned_patch::curve_point;
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::math::Point3;

    fn curve(degree: u32, knots: &[f64], weights: Option<Vec<f64>>) -> NurbsCurve {
        let count = knots.len() - usize::try_from(degree).expect("degree") - 1;
        let poles = (0..count)
            .map(|index| {
                let at = f64::from(u8::try_from(index).expect("index"));
                Point3::new(100.0 * at.sin(), 90.0 - 7.0 * at * at, 11.0 * at.cos())
            })
            .collect();
        NurbsCurve::from_lanes(degree, knots.to_vec(), poles, weights, false).expect("curve")
    }

    #[test]
    fn a_plain_value_is_within_its_margin_of_the_admitted_value() {
        let cases = [
            curve(1, &[0.0, 0.0, 0.3, 2.0, 2.0], None),
            curve(
                3,
                &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 3.0, 3.0, 3.0, 3.0],
                None,
            ),
            curve(3, &[-2.0, -1.0, 0.0, 0.5, 1.0, 1.5, 2.5, 3.0], None),
            curve(
                5,
                &[
                    1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 4.0, 5.0, 5.0, 5.0, 5.0, 5.0, 5.0,
                ],
                None,
            ),
        ];
        for curve in &cases {
            let plain = Plain::new(curve).expect("plain");
            let [low, high] = curve.full_knot_endpoints().endpoints();
            for step in 0..=60 {
                let t = low + (high - low) * f64::from(step) / 60.0;
                let Some(value) = plain.point(t) else {
                    assert!(!(0.5..=1.0).contains(&t));
                    continue;
                };
                let admitted = curve_point(curve, t).expect("point");
                assert!(value.distance(admitted) <= plain.margin, "{t}");
            }
        }
    }

    #[test]
    fn a_broken_curve_and_a_rational_curve_have_no_plain_value() {
        let broken = curve(1, &[0.0, 0.0, 1.0, 1.0, 2.0, 2.0], None);
        assert!(Plain::new(&broken).is_none());
        let shifted = curve(1, &[1.0e9, 1.0e9, 1.0e9 + 1.0e-3, 1.0e9 + 1.0e-3], None);
        assert!(Plain::new(&shifted).is_none());
        let rational = curve(1, &[0.0, 0.0, 1.0, 1.0], Some(vec![1.0, 2.0]));
        assert!(Plain::new(&rational).is_none());
        let gauge = CurveGauge::new(&rational);
        let on = curve_point(&rational, 0.25).expect("point");
        assert!(gauge.within(0.25, on, 0.0));
        assert!(gauge.meets(0.25, &gauge, 0.25, 0.0));
        assert!(!gauge.within(0.5, on, 1.0e-3));
    }

    #[test]
    fn a_distance_at_the_limit_needs_the_admitted_value() {
        assert_eq!(decided(1.0, 2.0, 0.5), Some(true));
        assert_eq!(decided(3.0, 2.0, 0.5), Some(false));
        assert_eq!(decided(2.0, 2.0, 0.5), None);
        let line = curve(1, &[0.0, 0.0, 1.0, 1.0], None);
        let gauge = CurveGauge::new(&line);
        for step in 0..=10 {
            let t = f64::from(step) / 10.0;
            let on = curve_point(&line, t).expect("point");
            assert!(gauge.within(t, on, 0.0));
            assert!(gauge.meets(t, &gauge, t, 0.0));
        }
    }
}
