// SPDX-License-Identifier: Apache-2.0
//! Convex hull bounds for homogeneous spline derivatives.

use crate::geometry::nurbs::NurbsCurve;
use crate::math::Vector3;

pub(super) struct Nets<'a> {
    knots: &'a [f64],
    degree: usize,
    orders: Vec<Vec<[f64; 4]>>,
}

pub(super) fn prepare(curve: &NurbsCurve) -> Option<Nets<'_>> {
    if curve.degree() == 0 {
        return None;
    }
    let points = curve.pole_rows().raw_points();
    let origin = *points.first()?;
    let weights = curve
        .pole_rows()
        .weights()
        .unwrap_or_else(|| vec![1.0; points.len()]);
    let maximum = weights.iter().copied().fold(0.0_f64, f64::max);
    if weights.iter().any(|w| *w <= 0.0) || maximum <= 0.0 {
        return None;
    }
    let degree_index = usize::try_from(curve.degree()).ok()?;
    let mut orders = Vec::with_capacity(4);
    let mut net: Vec<[f64; 4]> = points
        .iter()
        .zip(&weights)
        .map(|(p, w)| {
            let w = w / maximum;
            [
                (p.x - origin.x) * w,
                (p.y - origin.y) * w,
                (p.z - origin.z) * w,
                w,
            ]
        })
        .collect();
    let mut knots = curve.knots().as_slice();
    let mut degree = curve.degree();
    for order in 0..4 {
        if net.iter().flatten().any(|value| !value.is_finite()) {
            return None;
        }
        let d = usize::try_from(degree).ok()?;
        if degree == 0 || order == 3 {
            orders.push(net);
            break;
        }
        if !knots.windows(2).any(|p| p[0] < p[1]) {
            return None;
        }
        if order == 0
            && knots[d + 1..knots.len() - d - 1]
                .windows(d + 1)
                .any(|p| p[0] == p[d])
        {
            return None;
        }
        let next = net
            .windows(2)
            .enumerate()
            .map(|(i, p)| {
                let span = knots[i + d + 1] - knots[i + 1];
                let factor = if span > 0.0 {
                    f64::from(degree) / span
                } else {
                    0.0
                };
                std::array::from_fn(|j| (p[1][j] - p[0][j]) * factor)
            })
            .collect();
        orders.push(net);
        net = next;
        knots = &knots[1..knots.len() - 1];
        degree -= 1;
    }
    Some(Nets {
        knots: curve.knots().as_slice(),
        degree: degree_index,
        orders,
    })
}

impl Nets<'_> {
    pub(super) fn on_span(&self, range: [f64; 2]) -> Option<[f64; 3]> {
        // Order r control i has support [U[i+r], U[i+degree+1]].
        let first = self
            .knots
            .get(self.degree + 1..)?
            .partition_point(|&k| k <= range[0]);
        let end = self.knots.partition_point(|&k| k < range[1]);
        let mut minimum = 1.0_f64;
        let mut numerator = [0.0_f64; 4];
        let mut denominator = [0.0_f64; 4];
        for (order, net) in self.orders.iter().enumerate() {
            for p in net.get(first..end.checked_sub(order)?.min(net.len()))? {
                if order == 0 {
                    minimum = minimum.min(p[3]);
                }
                numerator[order] = numerator[order].max(Vector3::new(p[0], p[1], p[2]).norm());
                denominator[order] = denominator[order].max(p[3].abs());
            }
        }
        if minimum <= 0.0 {
            return None;
        }
        let position = numerator[0] / minimum;
        let speed = (numerator[1] + denominator[1] * position) / minimum;
        let acceleration =
            (numerator[2] + 2.0 * denominator[1] * speed + denominator[2] * position) / minimum;
        let jerk = (numerator[3]
            + 3.0 * denominator[1] * acceleration
            + 3.0 * denominator[2] * speed
            + denominator[3] * position)
            / minimum;
        let result = [speed, acceleration, jerk];
        result.iter().all(|v| v.is_finite()).then_some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Point3;

    fn bounds(curve: &NurbsCurve) -> Option<[f64; 3]> {
        prepare(curve)?.on_span(crate::eval::nurbs_curve_parameter_domain(curve)?.endpoints())
    }

    #[test]
    fn quadratic_derivative_hulls_bound_known_polynomial() {
        let curve = NurbsCurve::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(0.5, 0.0, 0.0),
                Point3::new(1.0, 1.0, 0.0),
            ],
            None,
            false,
        )
        .unwrap();
        let [speed, acceleration, jerk] = bounds(&curve).unwrap();
        assert!((speed - 5.0_f64.sqrt()).abs() < 1.0e-12);
        assert!((acceleration - 2.0).abs() < 1.0e-12);
        assert_eq!(jerk, 0.0);
    }

    #[test]
    fn rational_bounds_cover_quotient_derivatives_and_weight_scale() {
        let make = |scale| {
            NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
                Some(vec![scale, 2.0 * scale]),
                false,
            )
            .unwrap()
        };
        let result = bounds(&make(1.0)).unwrap();
        assert_eq!(result, bounds(&make(1.0e100)).unwrap());
        assert!(result[0] >= 2.0);
        assert!(result[1] >= 4.0);
        assert!(result[2] >= 12.0);
    }

    #[test]
    fn discontinuities_and_nonpositive_weights_have_no_bound() {
        let points = vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(3.0, 0.0, 0.0),
        ];
        let discontinuous =
            NurbsCurve::from_lanes(1, vec![0.0, 0.0, 0.5, 0.5, 1.0, 1.0], points, None, false)
                .unwrap();
        assert!(bounds(&discontinuous).is_none());
        let signed = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            Some(vec![1.0, -1.0]),
            false,
        )
        .unwrap();
        assert!(bounds(&signed).is_none());
    }
}
