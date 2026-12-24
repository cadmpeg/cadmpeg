// SPDX-License-Identifier: Apache-2.0
//! Bézier segments and patches through points at equal parameter steps.

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_ir::geometry::nurbs::bezier::value;
use cadmpeg_ir::math::Point3;

use super::interval_parameter;

/// The poles of the cubic segment that has `points` at 0, 1/3, 2/3 and 1.
pub(super) fn cubic_poles<const L: usize>(points: [[f64; L]; 4]) -> [[f64; L]; 4] {
    let [first, _, _, last] = points;
    let inner: [[f64; 2]; L] = std::array::from_fn(|lane| {
        let [a, b, c, d] = points.map(|point| point[lane]);
        let first_residual = 27.0 * (b - a) - (d - a);
        let second_residual = 27.0 * (c - a) - 8.0 * (d - a);
        [
            a + (2.0 * first_residual - second_residual) / 18.0,
            a + (2.0 * second_residual - first_residual) / 18.0,
        ]
    });
    [
        first,
        inner.map(|[pole, _]| pole),
        inner.map(|[_, pole]| pole),
        last,
    ]
}

/// The poles of the quintic segment that has `points` at the fifths of its
/// span.
pub(super) fn quintic_poles<const L: usize>(points: [[f64; L]; 6]) -> [[f64; L]; 6] {
    // The inner rows of the inverse of the Bernstein matrix at the fifths.
    const INNER: [[f64; 6]; 4] = [
        [-77.0 / 60.0, 5.0, -5.0, 10.0 / 3.0, -5.0 / 4.0, 1.0 / 5.0],
        [
            269.0 / 240.0,
            -145.0 / 24.0,
            295.0 / 24.0,
            -115.0 / 12.0,
            185.0 / 48.0,
            -77.0 / 120.0,
        ],
        [
            -77.0 / 120.0,
            185.0 / 48.0,
            -115.0 / 12.0,
            295.0 / 24.0,
            -145.0 / 24.0,
            269.0 / 240.0,
        ],
        [1.0 / 5.0, -5.0 / 4.0, 10.0 / 3.0, -5.0, 5.0, -77.0 / 60.0],
    ];
    let [first, .., last] = points;
    let [second, third, fourth, fifth] = INNER.map(|weights| {
        std::array::from_fn(|lane| {
            points
                .iter()
                .zip(weights)
                .map(|(point, weight)| weight * point[lane])
                .sum()
        })
    });
    [first, second, third, fourth, fifth, last]
}

/// The knots of segments of one degree that share their end poles at the
/// interior `breaks`.
pub(super) fn segment_knots(breaks: &[f64], degree: usize) -> Vec<f64> {
    let mut knots = Vec::new();
    for (index, &at) in breaks.iter().enumerate() {
        let end = index == 0 || index + 1 == breaks.len();
        knots.extend(std::iter::repeat_n(at, degree + usize::from(end)));
    }
    knots
}

/// The poles, as `[u][v]`, of a patch that is cubic along `u` and has `V`
/// poles along `v`.
#[derive(Clone, Copy)]
pub(super) struct BezierPatch<const V: usize>(pub(super) [[[f64; 3]; V]; 4]);

impl<const V: usize> BezierPatch<V> {
    /// The patch through the points of four `rows` at the thirds of its `u`
    /// span. `poles` interpolates the `V` points of one row at equal steps.
    pub(super) fn through(
        rows: &[impl Fn(f64) -> Option<Point3>; 4],
        v: [f64; 2],
        poles: fn([[f64; 3]; V]) -> [[f64; 3]; V],
    ) -> Option<Self> {
        let last = f64_from_index(V.checked_sub(1)?)?;
        let mut grid = [[[0.0; 3]; V]; 4];
        for (row, evaluate) in grid.iter_mut().zip(rows) {
            for (step, point) in row.iter_mut().enumerate() {
                let at = interval_parameter(v, f64_from_index(step)? / last);
                let Point3 { x, y, z } = evaluate(at)?;
                *point = [x, y, z];
            }
            *row = poles(*row);
        }
        for column in 0..V {
            let along_u = cubic_poles(grid.map(|row| row[column]));
            for (row, pole) in grid.iter_mut().zip(along_u) {
                row[column] = pole;
            }
        }
        Some(Self(grid))
    }

    /// The point at the fractions `u` and `v` of its spans.
    pub(super) fn point(&self, u: f64, v: f64) -> Point3 {
        let [x, y, z] = value(&self.0.map(|row| value(&row, v)), u);
        Point3::new(x, y, z)
    }
}

#[cfg(test)]
mod tests {
    use super::{cubic_poles, quintic_poles, segment_knots, value};

    #[test]
    fn segments_pass_through_their_points() {
        let points = |count: u8| {
            (0..count).map(|step| {
                let t = f64::from(step);
                [t * t - 3.0, 100.0 + (1.3 * t).sin()]
            })
        };
        let check = |poles: &[[f64; 2]]| {
            let last = u8::try_from(poles.len() - 1).expect("few poles");
            for (step, expected) in (0..=last).zip(points(last + 1)) {
                let at = value(poles, f64::from(step) / f64::from(last));
                for (at, expected) in at.into_iter().zip(expected) {
                    assert!((at - expected).abs() < 1.0e-12);
                }
            }
        };
        let cubic: Vec<_> = points(4).collect();
        check(&cubic_poles(cubic.try_into().expect("four points")));
        let quintic: Vec<_> = points(6).collect();
        check(&quintic_poles(quintic.try_into().expect("six points")));
    }

    #[test]
    fn interior_breaks_share_one_pole() {
        assert_eq!(
            segment_knots(&[0.0, 1.0, 4.0], 2),
            [0.0, 0.0, 0.0, 1.0, 1.0, 4.0, 4.0, 4.0]
        );
    }
}
