// SPDX-License-Identifier: Apache-2.0
//! Splines whose pieces meet at knots of full multiplicity.

use cadmpeg_ir::math::Point3;

/// Three quintic pieces of the parabola `y = x²` from -2 to 7 that meet at 0 and
/// 3: the distinct points, the point of each pole, and the knots, of which each
/// has the multiplicity six.
pub fn joined_quintics() -> (Vec<Point3>, Vec<usize>, Vec<f64>) {
    let limits = [-2.0_f64, 0.0, 3.0, 7.0];
    let mut points = Vec::new();
    let mut references = Vec::new();
    for pair in limits.windows(2) {
        let a = pair[0];
        let h = pair[1] - a;
        for i in 0..=5 {
            let i = f64::from(i);
            let point = if i == 0.0 || i == 5.0 {
                let t = if i == 0.0 { pair[0] } else { pair[1] };
                Point3::new(t, t * t, 0.0)
            } else {
                Point3::new(
                    a + h * i / 5.0,
                    a * a + 2.0 * a * h * i / 5.0 + h * h * i * (i - 1.0) / 20.0,
                    0.0,
                )
            };
            let index = match points.iter().position(|p| *p == point) {
                Some(index) => index,
                None => {
                    let index = points.len();
                    points.push(point);
                    index
                }
            };
            references.push(index);
        }
    }
    let knots = limits.into_iter().flat_map(|t| [t; 6]).collect();
    (points, references, knots)
}
