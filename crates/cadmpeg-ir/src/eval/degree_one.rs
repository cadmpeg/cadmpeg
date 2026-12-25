// SPDX-License-Identifier: Apache-2.0
//! The place of a point on a spline of degree one.

use crate::geometry::nurbs::NurbsCurve;
use crate::math::{interpolate, Point3};
use crate::scalar::FiniteReal;

/// The multiple of the allowance within which the pole between two chords lies
/// where a point near both chords has one place on them. A pole at a corner
/// lies farther from the point than either chord.
const CORNER_REACH: f64 = 2.0;

/// A spline of degree one that is not periodic and has positive weights: the
/// chords between its poles.
#[derive(Debug, Clone, Copy)]
pub struct DegreeOneSpline<'curve>(&'curve NurbsCurve);

/// The point of a [`DegreeOneSpline`] nearest to a target.
#[derive(Debug, Clone, Copy)]
pub struct ChordFoot {
    /// The nearest point.
    pub point: Point3,
    /// Its parameter on the spline.
    pub parameter: f64,
    /// Its distance from the target.
    pub distance: f64,
    /// The middle of the chord that holds it.
    pub chord_middle: Point3,
}

impl<'curve> DegreeOneSpline<'curve> {
    /// `curve`, where it is such a spline.
    #[must_use]
    pub fn of(curve: &'curve NurbsCurve) -> Option<Self> {
        (curve.degree() == 1
            && !curve.periodic()
            && curve.weighted_poles().all(|(_, weight)| weight > 0.0))
        .then_some(Self(curve))
    }

    /// Whether the last pole is the first pole.
    #[must_use]
    pub fn is_closed(self) -> bool {
        self.pole(0) == self.pole(self.0.pole_count() - 1)
    }

    /// The point of the spline nearest to `target`, where the spline passes the
    /// target once: one connected part of it lies within
    /// `allowance(nearest distance)` of the target.
    #[must_use]
    pub fn only_foot(
        self,
        target: Point3,
        allowance: impl FnOnce(f64) -> f64,
    ) -> Option<ChordFoot> {
        let feet =
            || (1..self.0.pole_count()).filter_map(|end| Some((end, self.foot(end, target)?)));
        let (_, nearest) =
            feet().min_by(|(_, left), (_, right)| left.distance.total_cmp(&right.distance))?;
        let bound = allowance(nearest.distance);
        let mut places = 0_usize;
        let mut previous_within = None;
        for (end, foot) in feet() {
            if foot.distance > bound {
                previous_within = None;
                continue;
            }
            let connected = previous_within.is_some_and(|previous| {
                self.joins(previous, end - 1)
                    && self
                        .pole(end - 1)
                        .is_some_and(|corner| corner.distance(target) <= CORNER_REACH * bound)
            });
            if !connected {
                places += 1;
            }
            previous_within = Some(end);
        }
        (places == 1).then_some(nearest)
    }

    /// Whether the spline goes from the pole `first` to the pole `last`, which
    /// has the same parameter, without a jump.
    fn joins(self, first: usize, last: usize) -> bool {
        (first..last).all(|index| self.pole(index) == self.pole(index + 1))
    }

    fn pole(self, index: usize) -> Option<Point3> {
        Some(self.0.pole_rows().point_at(index)?.get())
    }

    /// The point nearest to `target` on the chord that ends at the pole `end`.
    /// `None` for a chord over no parameters or outside the finite range.
    fn foot(self, end: usize, target: Point3) -> Option<ChordFoot> {
        let [low, high] = [self.0.knots()[end], self.0.knots()[end + 1]];
        if low >= high {
            return None;
        }
        let origin = self.pole(end - 1)?;
        let chord = self.pole(end)?.vector_from(origin);
        let squared = chord.dot(chord);
        let fraction = if squared > 0.0 {
            (target.vector_from(origin).dot(chord) / squared).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let point = origin.translated(chord, fraction);
        let poles = self.0.pole_rows();
        let local = match (poles.weight_at(end - 1), poles.weight_at(end)) {
            (Some(first), Some(last)) => {
                fraction * first / (last * (1.0 - fraction) + fraction * first)
            }
            _ => fraction,
        };
        let width = high - low;
        let parameter = if width.is_finite() {
            low + width * local
        } else {
            interpolate(low, high, local).map(FiniteReal::get)?
        };
        let distance = point.distance(target);
        (distance.is_finite() && parameter.is_finite()).then_some(ChordFoot {
            point,
            parameter,
            distance,
            chord_middle: origin.translated(chord, 0.5),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::DegreeOneSpline;
    use crate::geometry::nurbs::NurbsCurve;
    use crate::math::Point3;

    const EPS: f64 = 1e-12;

    fn spline(poles: &[[f64; 3]], weights: Option<Vec<f64>>) -> NurbsCurve {
        let last = poles.len() - 1;
        let mut knots = vec![0.0];
        knots.extend((0..=last).map(|index| f64::from(u32::try_from(index).expect("few poles"))));
        knots.push(knots[last + 1]);
        let points = poles
            .iter()
            .map(|&[x, y, z]| Point3::new(x, y, z))
            .collect();
        NurbsCurve::from_lanes(1, knots, points, weights, false).expect("degree-one spline")
    }

    fn place(curve: &NurbsCurve, target: [f64; 3], allowance: f64) -> Option<f64> {
        let [x, y, z] = target;
        DegreeOneSpline::of(curve)?
            .only_foot(Point3::new(x, y, z), |_| allowance)
            .map(|foot| foot.parameter)
    }

    #[test]
    fn a_point_takes_the_nearest_place_over_all_chords() {
        let curve = spline(
            &[
                [0.0; 3],
                [0.0, 10.0, 0.0],
                [10.0, 10.0, 0.0],
                [10.0, 0.0, 0.0],
            ],
            None,
        );
        let parameter = place(&curve, [10.0, 2.0, 0.0], 1e-6).expect("on the last chord");
        assert!((parameter - 2.8).abs() < EPS);
    }

    #[test]
    fn a_point_past_the_end_takes_the_end() {
        let curve = spline(&[[0.0; 3], [1.0, 0.0, 0.0]], None);
        assert_eq!(place(&curve, [1.01, 0.0, 0.0], 0.02), Some(1.0));
    }

    #[test]
    fn a_point_beyond_the_allowance_has_no_place() {
        let curve = spline(&[[0.0; 3], [1.0, 0.0, 0.0]], None);
        assert_eq!(place(&curve, [0.5, 0.01, 0.0], 0.02), Some(0.5));
        assert_eq!(place(&curve, [0.5, 0.01, 0.0], 1e-6), None);
        assert_eq!(place(&curve, [0.5, 0.03, 0.0], 0.02), None);
    }

    #[test]
    fn a_point_that_the_spline_passes_twice_has_no_only_place() {
        let crossing = spline(
            &[
                [0.0; 3],
                [10.0, 0.0, 0.0],
                [10.0, 10.0, 0.0],
                [5.0, 0.0, 0.0],
            ],
            None,
        );
        assert_eq!(place(&crossing, [5.0, 0.0, 0.0], 0.01), None);
        let folded = spline(&[[-1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]], None);
        assert_eq!(place(&folded, [0.0; 3], 1e-9), None);
        assert_eq!(place(&folded, [1.0, 0.0, 0.0], 1e-9), Some(1.0));
    }

    #[test]
    fn a_jump_at_a_double_knot_parts_two_places() {
        let double_knot = |poles: [[f64; 3]; 4]| {
            let points = poles.map(|[x, y, z]| Point3::new(x, y, z)).to_vec();
            NurbsCurve::from_lanes(1, vec![0.0, 0.0, 1.0, 1.0, 2.0, 2.0], points, None, false)
                .expect("degree-one spline")
        };
        let (near, far) = ([0.0; 3], [1.0, 0.0, 0.0]);
        // Both chords start at the target, at the parameters 0 and 1.
        assert_eq!(
            place(&double_knot([near, far, near, far]), near, 0.01),
            None
        );
        // The repeated pole joins the chords at the parameter 1.
        let joined = double_knot([near, far, far, [1.0, 1.0, 0.0]]);
        assert_eq!(place(&joined, far, 0.01), Some(1.0));
    }

    #[test]
    fn a_point_beside_a_corner_has_one_place() {
        // 0.0099 from both chords, 0.014 from the corner.
        let curve = spline(&[[0.0; 3], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]], None);
        assert!(place(&curve, [0.9901, 0.0099, 0.0], 0.01).is_some());
    }

    #[test]
    fn chords_shorter_than_the_allowance_hold_a_place() {
        let poles = (0..=100_u32)
            .map(|index| [0.001 * f64::from(index), 0.0, 0.0])
            .collect::<Vec<_>>();
        let parameter = place(&spline(&poles, None), [0.0505, 0.0, 0.0], 0.01);
        assert!((parameter.expect("inside the spline") - 50.5).abs() < 1e-9);
    }

    #[test]
    fn a_rational_chord_inverts_through_its_weights() {
        // With the first pole at the origin, C(t) = 2t P1 / (1 + t), which is
        // the middle of the chord at t = 1/3.
        let curve = spline(&[[0.0; 3], [2.0, 0.0, 0.0]], Some(vec![1.0, 2.0]));
        let parameter = place(&curve, [1.0, 0.0, 0.0], 1e-9).expect("on the chord");
        assert!((parameter - 1.0 / 3.0).abs() < EPS);
    }

    #[test]
    fn only_an_open_spline_of_degree_one_with_positive_weights_is_read() {
        let line = [[0.0; 3], [2.0, 0.0, 0.0]];
        assert!(DegreeOneSpline::of(&spline(&line, Some(vec![1.0, -1.0]))).is_none());
        assert!(DegreeOneSpline::of(&spline(&line, None)).is_some_and(|line| !line.is_closed()));
        let closed = spline(&[line[0], line[1], line[0]], None);
        assert!(DegreeOneSpline::of(&closed).is_some_and(DegreeOneSpline::is_closed));
    }
}
