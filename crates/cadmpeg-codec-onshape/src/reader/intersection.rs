// SPDX-License-Identifier: Apache-2.0
//! Real roots for analytic planar curve intersections. Coefficients come from
//! stored carriers, never a tessellation or a collection of samples.
use super::Mapping;
use cadmpeg_ir::numeric::polynomial::{real_polynomial_roots, BoundedCoefficient};

/// The relative error that the arithmetic on stored numbers leaves.
pub(super) const ROUNDOFF: f64 = 64.0 * f64::EPSILON;

/// The largest magnitude among `coordinates`, at least one.
pub(super) fn extent(coordinates: impl IntoIterator<Item = f64>) -> f64 {
    coordinates.into_iter().map(f64::abs).fold(1.0, f64::max)
}

/// The error that such arithmetic leaves on a length built from `coordinates`.
pub(super) fn coordinate_roundoff(coordinates: impl IntoIterator<Item = f64>) -> f64 {
    ROUNDOFF * extent(coordinates)
}

/// The real roots of the polynomial of at most the fourth degree whose
/// coefficient of t^i is `coefficients[i]`. A root that the polynomial only
/// touches within arithmetic roundoff, and not exactly, is refused.
pub(super) fn roots(coefficients: &[f64]) -> Mapping<Vec<f64>> {
    if coefficients.iter().any(|v| !v.is_finite()) {
        return Err("the analytic intersection exceeds the finite range".into());
    }
    let degree = coefficients
        .iter()
        .rposition(|v| *v != 0.0)
        .ok_or("the analytic intersection carriers coincide")?;
    if degree > 4 {
        return Err("the analytic intersection degree is not supported yet".into());
    }
    let bounded: [BoundedCoefficient; 5] = std::array::from_fn(|power| {
        let value = coefficients.get(power).copied().unwrap_or(0.0);
        BoundedCoefficient::summed(value, value.abs())
    });
    real_polynomial_roots(&bounded)
        .iter()
        .map(|root| {
            if root.stationary && !root.multiple {
                Err("the analytic intersection is tangent within arithmetic roundoff".into())
            } else {
                Ok(root.value)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::roots;

    #[test]
    fn a_cubic_with_one_real_root_keeps_its_digits_beside_a_small_linear_term() {
        for sign in [1.0, -1.0] {
            let found = roots(&[sign, 0.001, 0.0, 1.0]).unwrap();
            assert_eq!(found.len(), 1);
            assert!(
                (found[0] + sign * 0.999_666_777_8).abs() < 1e-6,
                "{found:?}"
            );
        }
        assert_eq!(roots(&[0.0, 1.0, 0.0, 1.0]).unwrap(), [0.0]);
    }
}
