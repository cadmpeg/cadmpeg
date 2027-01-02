// SPDX-License-Identifier: Apache-2.0
//! Closed-form real roots for analytic planar curve intersections. Coefficients
//! come from stored carriers, never a tessellation or a collection of samples.
use super::Mapping;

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

pub(super) fn roots(coefficients: &[f64]) -> Mapping<Vec<f64>> {
    if coefficients.iter().any(|v| !v.is_finite()) {
        return Err("the analytic intersection exceeds the finite range".into());
    }
    let Some((&leading, rest)) = coefficients.split_last() else {
        return Err("the analytic intersection carriers coincide".into());
    };
    if leading == 0.0 {
        return roots(rest);
    }
    let normalized: Vec<_> = rest.iter().map(|v| v / leading).collect();
    if normalized.iter().any(|n| !n.is_finite()) {
        return Err("the analytic intersection normalization exceeds the finite range".into());
    }
    let mut result = match normalized.as_slice() {
        [] => Vec::new(),
        [c0] => vec![-c0],
        [c0, c1] => quadratic(*c1, *c0)?,
        [c0, c1, c2] => cubic(*c2, *c1, *c0)?,
        [c0, c1, c2, c3] => {
            let depressed_p = c2 - 3.0 * c3 * c3 / 8.0;
            let depressed_q = c3 * c3 * c3 / 8.0 - c3 * c2 / 2.0 + c1;
            let depressed_r = -3.0 * c3.powi(4) / 256.0 + c3 * c3 * c2 / 16.0 - c3 * c1 / 4.0 + c0;
            let mut result = Vec::new();
            // A linear term below the cancellation noise of its own terms is zero:
            // the biquadratic form applies, and the residual check below proves
            // each root against the stored coefficients.
            let q_scale = c3.abs().powi(3) / 8.0 + (c3 * c2).abs() / 2.0 + c1.abs();
            if depressed_q.abs() <= ROUNDOFF * q_scale {
                for z in quadratic(depressed_p, depressed_r)? {
                    if z != 0.0
                        && z.abs() <= ROUNDOFF * (depressed_p.abs() + depressed_r.abs()).max(1.0)
                    {
                        return Err(
                            "the analytic intersection is tangent within arithmetic roundoff"
                                .into(),
                        );
                    }
                    if z >= 0.0 {
                        result.extend([z.sqrt(), -z.sqrt()]);
                    }
                }
            } else {
                // Ferrari factorization into two real quadratics. The largest
                // positive resolvent root avoids cancellation in sqrt(z).
                let z = cubic(
                    2.0 * depressed_p,
                    depressed_p * depressed_p - 4.0 * depressed_r,
                    -depressed_q * depressed_q,
                )?
                .into_iter()
                .filter(|z| *z > 0.0)
                .max_by(f64::total_cmp)
                .ok_or("the analytic intersection resolvent is unresolved")?;
                let u = z.sqrt();
                result.extend(quadratic(u, (depressed_p + z - depressed_q / u) / 2.0)?);
                result.extend(quadratic(-u, (depressed_p + z + depressed_q / u) / 2.0)?);
            }
            result.into_iter().map(|x| x - c3 / 4.0).collect()
        }
        _ => return Err("the analytic intersection degree is not supported yet".into()),
    };
    if result.iter().any(|v| !v.is_finite()) {
        return Err("the analytic intersection roots are unresolved".into());
    }
    let at = |root: f64| coefficients.iter().rev().fold(0.0, |sum, c| sum * root + c);
    for root in &mut result {
        // The closed forms cancel. Newton steps that make the residual smaller
        // give back the digits.
        for _ in 0..4 {
            let (_, slope) = coefficients
                .iter()
                .rev()
                .fold((0.0, 0.0), |(sum, slope), c| {
                    (sum * *root + c, slope * *root + sum)
                });
            let next = *root - at(*root) / slope;
            if at(next).abs() >= at(*root).abs() || !next.is_finite() {
                break;
            }
            *root = next;
        }
        let residual = at(*root);
        let magnitude = coefficients
            .iter()
            .rev()
            .fold(0.0, |sum, c| sum * root.abs() + c.abs());
        if !residual.is_finite() || !magnitude.is_finite() || residual.abs() > ROUNDOFF * magnitude
        {
            return Err("the analytic intersection root residual is unresolved".into());
        }
    }
    Ok(result)
}
fn quadratic(b: f64, c: f64) -> Mapping<Vec<f64>> {
    let discriminant = b * b - 4.0 * c;
    let uncertainty = ROUNDOFF * (b * b + 4.0 * c.abs());
    if discriminant != 0.0 && discriminant.abs() <= uncertainty {
        return Err("the analytic intersection is tangent within arithmetic roundoff".into());
    }
    if discriminant < 0.0 {
        return Ok(Vec::new());
    }
    let q = -0.5 * (b + discriminant.sqrt().copysign(b));
    if q == 0.0 {
        Ok(vec![0.0])
    } else {
        Ok(vec![q, c / q])
    }
}
fn cubic(c2: f64, c1: f64, c0: f64) -> Mapping<Vec<f64>> {
    let depressed_p = c1 - c2 * c2 / 3.0;
    let depressed_q = 2.0 * c2 * c2 * c2 / 27.0 - c2 * c1 / 3.0 + c0;
    let discriminant =
        depressed_q * depressed_q / 4.0 + depressed_p * depressed_p * depressed_p / 27.0;
    let uncertainty = ROUNDOFF
        * (depressed_q * depressed_q / 4.0
            + (depressed_p * depressed_p * depressed_p / 27.0).abs());
    if discriminant != 0.0 && discriminant.abs() <= uncertainty {
        return Err(
            "the analytic intersection resolvent is ambiguous within arithmetic roundoff".into(),
        );
    }
    if discriminant >= 0.0 {
        // The two cube roots have the product -p / 3. The larger one has no
        // cancellation, and it gives the other.
        let half = -depressed_q / 2.0;
        let root = if half == 0.0 {
            0.0
        } else {
            let larger = (half + discriminant.sqrt().copysign(half)).cbrt();
            larger - depressed_p / (3.0 * larger)
        };
        let mut result = vec![root - c2 / 3.0];
        if discriminant == 0.0 {
            result.push(-root / 2.0 - c2 / 3.0);
        }
        Ok(result)
    } else {
        let radius = 2.0 * (-depressed_p / 3.0).sqrt();
        let phase = ((3.0 * depressed_q / (2.0 * depressed_p)) * (-3.0 / depressed_p).sqrt())
            .clamp(-1.0, 1.0)
            .acos()
            / 3.0;
        Ok((0..3)
            .map(|i| radius * (phase - std::f64::consts::TAU * f64::from(i) / 3.0).cos() - c2 / 3.0)
            .collect())
    }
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
