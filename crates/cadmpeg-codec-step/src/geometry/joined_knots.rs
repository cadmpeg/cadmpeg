// SPDX-License-Identifier: Apache-2.0
//! The knots and poles of a spline as a STEP record can state them.

use cadmpeg_ir::geometry::nurbs::sides::side_gap;
use cadmpeg_ir::math::Point3;

/// One parameter direction of a spline as its record states it.
pub(super) struct Joined {
    pub(super) knots: Vec<f64>,
    pub(super) multiplicities: Vec<usize>,
    /// The poles that the record states, each with the factor of its weight.
    pub(super) poles: Vec<(usize, f64)>,
}

/// The direction with these `knots` and `count` rows of poles.
///
/// ISO 10303-42 admits no weight that is not positive, and no interior
/// multiplicity above `degree`. At an interior knot of a higher multiplicity
/// the spline has two pieces with no pole in common. Where the last row of the
/// one is the first row of the other within `tolerance`, the record states that
/// row once, and the weights of the second piece take the ratio of the first.
/// `None` for a spline that no record states.
pub(super) fn joined<R: Iterator<Item = (Point3, f64)>>(
    knots: &[f64],
    degree: u32,
    periodic: bool,
    count: usize,
    tolerance: f64,
    row: impl Fn(usize) -> R,
) -> Option<Joined> {
    if (0..count).flat_map(&row).any(|(_, weight)| weight <= 0.0) {
        return None;
    }
    let (knots, mut multiplicities) = compress_knots(knots);
    let degree = usize::try_from(degree).ok()?;
    let mut poles = Vec::with_capacity(count);
    let (mut next, mut factor) = (0, 1.0);
    if !periodic && degree > 0 {
        let interior = multiplicities.len().saturating_sub(1);
        let mut before = 0;
        for (index, multiplicity) in multiplicities.iter_mut().enumerate() {
            let stated = *multiplicity;
            if index > 0 && index < interior && stated > degree {
                let (last, first) = (before - 1, before + stated - degree - 1);
                side_gap(row(last), row(first)).filter(|gap| *gap <= tolerance)?;
                poles.extend((next..before).map(|pole| (pole, factor)));
                factor *= row(last).next()?.1 / row(first).next()?.1;
                next = first + 1;
                *multiplicity = degree;
            }
            before += stated;
        }
    }
    poles.extend((next..count).map(|pole| (pole, factor)));
    Some(Joined {
        knots,
        multiplicities,
        poles,
    })
}

fn compress_knots(knots: &[f64]) -> (Vec<f64>, Vec<usize>) {
    let mut runs: Vec<(f64, usize)> = Vec::new();
    for &k in knots {
        match runs.last_mut() {
            Some((value, multiplicity)) if *value == k => *multiplicity += 1,
            _ => runs.push((k, 1)),
        }
    }
    runs.into_iter().unzip()
}

#[cfg(test)]
mod tests;
