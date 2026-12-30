// SPDX-License-Identifier: Apache-2.0
//! Homogeneous Bezier extraction and rational boundary bounds.

use std::borrow::Cow;

use super::{NurbsCurve, PoleValue};
use crate::scalar::sum::ExactSignedSum;
use crate::scalar::FinitePoint3;
use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::index_from_u32;

/// One nonempty knot span and its homogeneous Bezier control polygon.
#[derive(Clone, Debug, cadmpeg_derive::New)]
pub struct HomogeneousBezierSpan<const DIMENSION: usize = 4> {
    /// The span's original parameter interval.
    pub domain: [f64; 2],
    /// Weighted coordinates followed by their weight, such as `(w*x, w*y, w*z, w)`.
    pub controls: Vec<[f64; DIMENSION]>,
}

/// Form a positive-weight homogeneous polygon without common-scale overflow.
/// Refuse a raw pole with a non-finite coordinate, and a relative weight or
/// coordinate product that would disappear. Absent weights read as 1.0.
pub fn positive_controls<P: PoleValue<FinitePoint3>>(
    points: &[P],
    weights: Option<&[f64]>,
) -> Option<Vec<[f64; 4]>> {
    if weights.is_some_and(|weights| points.len() != weights.len()) || points.is_empty() {
        return None;
    }
    let mut scale = 1.0;
    if let Some(weights) = weights {
        for weight in weights {
            if !weight.is_finite() || *weight <= 0.0 {
                return None;
            }
        }
        scale = 0.0_f64;
        for weight in weights {
            scale = scale.max(*weight);
        }
    }
    let mut output = Vec::new();
    for (index, point) in points.iter().enumerate() {
        let weight = weights.map_or(1.0, |weights| weights[index]) / scale;
        let point = point.admit()?;
        let point = point.get();
        if weight == 0.0 {
            return None;
        }
        let result = [weight * point.x, weight * point.y, weight * point.z, weight];
        if result.iter().any(|value| !value.is_finite())
            || [point.x, point.y, point.z]
                .iter()
                .zip(result)
                .any(|(raw, product)| *raw != 0.0 && product == 0.0)
        {
            return None;
        }
        output.push(result);
    }
    Some(output)
}

pub(super) struct BezierWorkingSpline<const DIMENSION: usize> {
    pub(super) knots: Vec<f64>,
    pub(super) controls: Vec<[f64; DIMENSION]>,
}

pub(super) fn knot_multiplicity(knots: &[f64], value: f64) -> usize {
    knots.partition_point(|k| *k <= value) - knots.partition_point(|k| *k < value)
}

pub(super) fn insert_knot<const DIMENSION: usize>(
    degree: usize,
    working: &mut BezierWorkingSpline<DIMENSION>,
    value: f64,
) -> Option<()> {
    let last = working.controls.len().checked_sub(1)?;
    let span = working
        .knots
        .partition_point(|k| *k <= value)
        .checked_sub(1)?;
    let multiplicity = knot_multiplicity(&working.knots, value);
    let first = span.checked_sub(degree)?;
    let tail = span.checked_sub(multiplicity)?;
    if multiplicity > degree || first > last || tail > last {
        return None;
    }
    working.controls.push([0.0; DIMENSION]);
    working.controls.copy_within(tail..=last, tail + 1);
    for index in (first + 1..=tail).rev() {
        let alpha = crate::scalar::parameter_fraction(
            value,
            working.knots[index],
            working.knots[index + degree],
        )
        .map(crate::scalar::FiniteReal::get)?;
        working.controls[index] = std::array::from_fn(|axis| {
            (1.0 - alpha) * working.controls[index - 1][axis]
                + alpha * working.controls[index][axis]
        });
    }

    working.knots.insert(span + 1, value);
    Some(())
}

/// The Bézier spans of `curve`, `None` where a weight is not positive.
#[must_use]
pub fn positive_spans(curve: &NurbsCurve) -> Option<Vec<HomogeneousBezierSpan>> {
    let weights = curve.pole_rows().weights();
    let controls = positive_controls(&curve.control_points(), weights.as_deref())?;
    homogeneous_spans(index_from_u32(curve.degree()), curve.knots(), &controls)
}

/// Extract the active spans, including unclamped endpoints and discontinuities.
/// Knot multiplicity controls the control index of each span. Full internal
/// multiplicity starts a new polygon without a shared endpoint.
pub fn homogeneous_spans<const DIMENSION: usize>(
    degree: usize,
    knots: &[f64],
    controls: &[[f64; DIMENSION]],
) -> Option<Vec<HomogeneousBezierSpan<DIMENSION>>> {
    let count = controls.len();
    let expected_knots = count
        .checked_add(degree)
        .and_then(|value| value.checked_add(1))?;
    if degree >= count || knots.len() != expected_knots {
        return None;
    }
    for knot in knots {
        if !knot.is_finite() {
            return None;
        }
    }
    for pair in knots.windows(2) {
        if pair[0] > pair[1] {
            return None;
        }
    }
    for value in controls.iter().flatten() {
        if !value.is_finite() {
            return None;
        }
    }
    let domain = [knots[degree], knots[count]];
    if domain[0] >= domain[1] {
        return None;
    }
    let mut working = BezierWorkingSpline {
        knots: knots.to_vec(),
        controls: controls.to_vec(),
    };
    for endpoint in domain {
        while knot_multiplicity(&working.knots, endpoint) < degree + 1 {
            insert_knot(degree, &mut working, endpoint)?;
        }
    }
    let source = working;
    let mut working = BezierWorkingSpline {
        knots: Vec::new(),
        controls: Vec::new(),
    };
    let mut fed = 0;
    for run in source.knots.chunk_by(|a, b| a == b) {
        let knot = run[0];
        if knot <= domain[0] || knot >= domain[1] || run.len() >= degree {
            continue;
        }
        let end = source.knots.partition_point(|&k| k <= knot);
        working
            .controls
            .extend_from_slice(&source.controls[fed..end]);
        let start = if fed == 0 { 0 } else { fed + degree };
        working
            .knots
            .extend_from_slice(&source.knots[start..end + degree]);
        fed = end;
        for _ in run.len()..degree {
            insert_knot(degree, &mut working, knot)?;
        }
    }
    if fed == 0 {
        working = source;
    } else {
        working.controls.extend_from_slice(&source.controls[fed..]);
        working
            .knots
            .extend_from_slice(&source.knots[fed + degree..]);
    }
    let mut spans = Vec::new();
    for span in degree..working.controls.len() {
        let interval = [working.knots[span], working.knots[span + 1]];
        if interval[0] < interval[1] && interval[0] >= domain[0] && interval[1] <= domain[1] {
            spans.push(HomogeneousBezierSpan {
                controls: working.controls[span - degree..=span].to_vec(),
                ..HomogeneousBezierSpan::new(interval)
            });
        }
    }
    if spans.is_empty() {
        None
    } else {
        Some(spans)
    }
}

const INLINE_POLES: usize = 16;

/// One level of de Casteljau's scheme: `poles` with one pole less, in place.
pub(super) fn level<const DIMENSION: usize>(poles: &mut [[f64; DIMENSION]], fraction: f64) {
    for index in 1..poles.len() {
        poles[index - 1] = std::array::from_fn(|lane| {
            (1.0 - fraction) * poles[index - 1][lane] + fraction * poles[index][lane]
        });
    }
}

/// The value of the Bezier polygon `poles` at `fraction` of its span, zero for
/// a polygon without a pole.
#[must_use]
pub fn value<const DIMENSION: usize>(
    poles: &[[f64; DIMENSION]],
    fraction: f64,
) -> [f64; DIMENSION] {
    let mut inline = [[0.0; DIMENSION]; INLINE_POLES];
    let mut spilled;
    let work = match inline.get_mut(..poles.len()) {
        Some(work) => {
            work.copy_from_slice(poles);
            work
        }
        None => {
            spilled = poles.to_vec();
            &mut spilled[..]
        }
    };
    for count in (2..=work.len()).rev() {
        level(&mut work[..count], fraction);
    }
    work.first().copied().unwrap_or([0.0; DIMENSION])
}

/// The Bezier poles of the cubic that has `points` at the fractions 0, 1/3,
/// 2/3 and 1 of its span.
#[must_use]
pub fn cubic_through<const DIMENSION: usize>(
    points: [[f64; DIMENSION]; 4],
) -> [[f64; DIMENSION]; 4] {
    let blend = |weights: [f64; 4]| {
        std::array::from_fn(|lane| {
            points
                .iter()
                .zip(weights)
                .map(|(point, weight)| point[lane] * weight)
                .sum()
        })
    };
    [
        points[0],
        blend([-5.0 / 6.0, 3.0, -1.5, 1.0 / 3.0]),
        blend([1.0 / 3.0, -1.5, 3.0, -5.0 / 6.0]),
        points[3],
    ]
}

/// Writes the Bezier polygons of `poles` before and after `fraction` of its
/// span to `before` and `after`, which hold as many poles as `poles`.
pub fn split_into<const DIMENSION: usize>(
    poles: &[[f64; DIMENSION]],
    fraction: f64,
    before: &mut [[f64; DIMENSION]],
    after: &mut [[f64; DIMENSION]],
) {
    after.copy_from_slice(poles);
    for (first, count) in before.iter_mut().zip((1..=poles.len()).rev()) {
        *first = after[0];
        level(&mut after[..count], fraction);
    }
}

/// The Bezier polygons of `poles` before and after `fraction` of its span.
#[must_use]
pub fn split<const DIMENSION: usize>(
    poles: &[[f64; DIMENSION]],
    fraction: f64,
) -> [Vec<[f64; DIMENSION]>; 2] {
    let mut before = poles.to_vec();
    let mut after = poles.to_vec();
    split_into(poles, fraction, &mut before, &mut after);
    [before, after]
}

/// Control-point blends that one Bézier extraction, split, or degree
/// elevation of a curve may perform.
///
/// Splitting or elevating a span of degree `d` blends about `(d + 1)²`
/// controls, so [`bezier_blends`] bounds the work of a curve by its span
/// count. A curve over this limit is not processed, and its caller reports
/// a loss naming this limit.
// resource-cap: MAX_BEZIER_BLENDS = 4
pub const MAX_BEZIER_BLENDS: usize = 1 << 26;

/// The blends that processing `spans` Bézier spans of `degree` costs, or
/// `None` when the count does not fit `usize`.
#[must_use]
pub fn bezier_blends(spans: usize, degree: usize) -> Option<usize> {
    let width = degree.checked_add(1)?;
    spans.checked_mul(width)?.checked_mul(width)
}

/// The Bézier spans of a spline with `knots` inside `domain`, at least one.
#[must_use]
pub fn bezier_span_count(knots: &[f64], domain: [f64; 2]) -> usize {
    let mut previous = None;
    let mut interior = 0_usize;
    for &knot in knots {
        if domain[0] < knot && knot < domain[1] && previous != Some(knot) {
            interior += 1;
        }
        previous = Some(knot);
    }
    interior + 1
}

/// The binomial coefficient of `n` over `k`, `None` where `k` is above `n` or
/// the coefficient is not finite.
#[must_use]
pub fn binomial(n: usize, k: usize) -> Option<f64> {
    let k = k.min(n.checked_sub(k)?);
    (1..=k).try_fold(1.0, |value, factor| {
        let next = value * f64_from_index(n - k + factor)? / f64_from_index(factor)?;
        next.is_finite().then_some(next)
    })
}

/// The highest degree with a stored row of binomial coefficients. Each
/// coefficient up to it is a whole number that `f64` holds exactly.
const STORED_BINOMIAL_DEGREE: usize = 24;

static BINOMIAL_ROWS: [[f64; STORED_BINOMIAL_DEGREE + 1]; STORED_BINOMIAL_DEGREE + 1] = {
    let mut rows = [[0.0; STORED_BINOMIAL_DEGREE + 1]; STORED_BINOMIAL_DEGREE + 1];
    let mut n = 0;
    while n <= STORED_BINOMIAL_DEGREE {
        rows[n][0] = 1.0;
        let mut k = 1;
        while k <= n {
            rows[n][k] = rows[n - 1][k - 1] + rows[n - 1][k];
            k += 1;
        }
        n += 1;
    }
    rows
};

/// The binomial coefficients of `degree`, `None` where one is not finite.
fn binomial_row(degree: usize) -> Option<Cow<'static, [f64]>> {
    if let Some(row) = BINOMIAL_ROWS.get(degree) {
        return row.get(..=degree).map(Cow::Borrowed);
    }
    (0..=degree)
        .map(|index| binomial(degree, index))
        .collect::<Option<Vec<_>>>()
        .map(Cow::Owned)
}

/// The Bernstein coefficients of the product of two polynomials that `first`
/// and `second` state by their Bernstein coefficients on one interval. `None`
/// where a list is empty or a coefficient is not finite.
#[must_use]
pub fn bernstein_product(first: &[f64], second: &[f64]) -> Option<Vec<f64>> {
    let first_degree = first.len().checked_sub(1)?;
    let second_degree = second.len().checked_sub(1)?;
    let first_row = binomial_row(first_degree)?;
    let second_row = binomial_row(second_degree)?;
    let row = binomial_row(first_degree.checked_add(second_degree)?)?;
    let mut product = Vec::new();
    product.try_reserve_exact(row.len()).ok()?;
    for (index, denominator) in row.iter().enumerate() {
        let lower = index - index.min(second_degree);
        let upper = index.min(first_degree);
        let value = (lower..=upper)
            .map(|first_index| {
                let second_index = index - first_index;
                first[first_index]
                    * second[second_index]
                    * first_row[first_index]
                    * second_row[second_index]
                    / denominator
            })
            .sum::<f64>();
        if !value.is_finite() {
            return None;
        }
        product.push(value);
    }
    Some(product)
}

/// Prove equal-degree positive-weight rational Bezier boundaries agree.
///
/// Bernstein cross-products are compared before converting their scale back
/// to `f64`, so a nonzero difference cannot disappear through underflow.
pub fn boundaries_within_resolution(
    first: &[[f64; 4]],
    second: &[[f64; 4]],
    resolution: f64,
) -> Option<bool> {
    macro_rules! value {
        ($expression:expr) => {
            match $expression {
                Some(value) => value,
                None => return None,
            }
        };
    }
    if first.is_empty()
        || first.len() != second.len()
        || !resolution.is_finite()
        || resolution < 0.0
    {
        return None;
    }
    for control in first.iter().chain(second) {
        if control.iter().any(|value| !value.is_finite()) || control[3] <= 0.0 {
            return None;
        }
    }
    let degree = first.len() - 1;
    let product_degree = value!(degree.checked_mul(2));
    let mut first_weight = f64::INFINITY;
    for control in first {
        first_weight = first_weight.min(control[3]);
    }
    let mut second_weight = f64::INFINITY;
    for control in second {
        second_weight = second_weight.min(control[3]);
    }
    let mut threshold = ExactSignedSum::default();
    threshold.add_factors([
        resolution,
        first_weight,
        second_weight,
        1.0 / 3.0_f64.sqrt(),
    ]);
    let threshold = threshold.finish();
    let coefficients = value!((0..=degree)
        .map(|i| binomial(degree, i))
        .collect::<Option<Vec<_>>>());
    for index in 0..=product_degree {
        let divisor = value!(binomial(product_degree, index));
        let mut cross: [ExactSignedSum; 3] = std::array::from_fn(|_| ExactSignedSum::default());
        for (first_index, first_control) in first.iter().enumerate() {
            let Some(second_index) = index.checked_sub(first_index) else {
                break;
            };
            let Some(second_control) = second.get(second_index) else {
                continue;
            };
            let coefficient = coefficients[first_index] * coefficients[second_index] / divisor;
            if !coefficient.is_finite() {
                return None;
            }
            for (axis, component) in cross.iter_mut().enumerate() {
                component.add_factors([coefficient, first_control[axis], second_control[3]]);
                component.add_factors([-coefficient, second_control[axis], first_control[3]]);
            }
        }
        for mut component in cross {
            if let Some(value) = component.finish() {
                let Some(limit) = threshold else {
                    return Some(false);
                };
                let exponent = value.exponent().max(limit.exponent());
                if value!(value.rescale(exponent)).abs() > value!(limit.rescale(exponent)).abs() {
                    return Some(false);
                }
            }
        }
    }
    Some(true)
}

#[cfg(test)]
mod tests {
    use super::{
        bernstein_product, boundaries_within_resolution, cubic_through, homogeneous_spans,
        insert_knot, knot_multiplicity, split, value, BezierWorkingSpline,
    };
    use cadmpeg_core::decode::index_from_u32;

    #[test]
    fn a_cubic_passes_through_its_points() {
        let points = [0.0, 1.0, 2.0, 3.0].map(|t: f64| [t * t * t - 3.0, 100.0 + (1.3 * t).sin()]);
        let poles = cubic_through(points);
        for (step, expected) in (0_u8..).zip(points) {
            let at = value(&poles, f64::from(step) / 3.0);
            for (at, expected) in at.into_iter().zip(expected) {
                assert!((at - expected).abs() < 1.0e-12);
            }
        }
    }

    #[test]
    fn numerical_followup_bezier_spans_preserve_unclamped_and_discontinuous_curves() {
        let spans = homogeneous_spans(
            2,
            &[-1., -1., 0., 1., 2., 2.],
            &[[0., 0., 0., 1.], [1., 1., 0., 1.], [2., 0., 0., 1.]],
        )
        .unwrap();
        let controls = &spans[0].controls;
        let midpoint = (controls[0][1] + 2.0 * controls[1][1] + controls[2][1]) / 4.0;
        assert_eq!(midpoint, 0.75);
        let spans = homogeneous_spans(
            2,
            &[0., 0., 0., 1., 1., 1., 2., 2., 2.],
            &(0..6)
                .map(|i| [f64::from(i), 0., 0., 1.])
                .collect::<Vec<_>>(),
        )
        .unwrap();
        assert_eq!(
            spans[1].controls.iter().map(|p| p[0]).collect::<Vec<_>>(),
            [3., 4., 5.]
        );
        let zero =
            homogeneous_spans(0, &[0., 1., 2.], &[[0., 0., 0., 1.], [1., 0., 0., 1.]]).unwrap();
        assert_eq!(zero.len(), 2);
    }
    #[test]
    fn numerical_followup_boundary_certificate_keeps_small_cross_products() {
        for w in [1.0, 1e-200, 1e200] {
            let a = [[0., 0., 0., w], [w, 0., 0., w]];
            let b = [[0., 2.0 * w, 0., w], [w, 2.0 * w, 0., w]];
            assert_eq!(boundaries_within_resolution(&a, &b, 0.001), Some(false));
            assert_eq!(boundaries_within_resolution(&a, &a, 0.0), Some(true));
        }
    }

    #[test]
    fn numerical_0922b_bezier_insertion_preserves_wide_knot_units() {
        let controls = vec![
            [0., 0., 0., 1.],
            [1., 0., 0., 1.],
            [1., 1., 0., 1.],
            [2., 1., 0., 1.],
        ];
        let expected = homogeneous_spans(2, &[-1., -1., -1., 0., 1., 1., 1.], &controls).unwrap();
        let actual = homogeneous_spans(
            2,
            &[-1e308, -1e308, -1e308, 0., 1e308, 1e308, 1e308],
            &controls,
        )
        .unwrap();
        assert_eq!(actual.len(), expected.len());
        for (actual, expected) in actual.iter().zip(expected.iter()) {
            assert_eq!(actual.controls, expected.controls);
            assert_eq!(actual.domain.map(|t| t / 1e308), expected.domain);
        }
    }

    #[test]
    fn a_halved_polynomial_keeps_its_values() {
        let poles = [[1.0], [-2.0], [4.0], [0.5]];
        let [left, right] = split(&poles, 0.25);
        for fraction in [0.0, 0.5, 1.0] {
            assert!((value(&left, fraction)[0] - value(&poles, 0.25 * fraction)[0]).abs() < 1e-12);
            assert!(
                (value(&right, fraction)[0] - value(&poles, 0.25 + 0.75 * fraction)[0]).abs()
                    < 1e-12
            );
        }
    }

    #[test]
    fn a_split_polygon_holds_the_level_ends_and_meets_at_the_value() {
        for count in [1_u32, 2, 5, 16, 17, 32] {
            let poles = (0..count)
                .map(|index| {
                    let t = f64::from(index);
                    [t.sin(), t.cos(), 0.5 * t, 1.0 + f64::from(index % 5) / 8.0]
                })
                .collect::<Vec<_>>();
            for fraction in [0.0, 0.37, 0.5, 1.0] {
                let mut levels = vec![poles.clone()];
                while levels.last().unwrap().len() > 1 {
                    let next = levels
                        .last()
                        .unwrap()
                        .windows(2)
                        .map(|pair| {
                            std::array::from_fn(|lane| {
                                (1.0 - fraction) * pair[0][lane] + fraction * pair[1][lane]
                            })
                        })
                        .collect();
                    levels.push(next);
                }
                let [before, after] = split(&poles, fraction);
                assert!(before.iter().eq(levels.iter().map(|level| &level[0])));
                assert!(after
                    .iter()
                    .rev()
                    .eq(levels.iter().map(|level| level.last().unwrap())));
                assert_eq!(value(&poles, fraction), after[0]);
            }
        }
        assert_eq!(value::<2>(&[], 0.5), [0.0; 2]);
        assert!(split::<2>(&[], 0.5).iter().all(Vec::is_empty));
    }

    fn spans_one_insertion_at_a_time(
        degree: usize,
        knots: &[f64],
        controls: &[[f64; 4]],
    ) -> Vec<Vec<[f64; 4]>> {
        let mut whole = BezierWorkingSpline {
            knots: knots.to_vec(),
            controls: controls.to_vec(),
        };
        let domain = [knots[degree], knots[controls.len()]];
        let mut targets = vec![(domain[0], degree + 1), (domain[1], degree + 1)];
        for &knot in knots {
            if domain[0] < knot && knot < domain[1] && targets.last() != Some(&(knot, degree)) {
                targets.push((knot, degree));
            }
        }
        for (knot, target) in targets {
            while knot_multiplicity(&whole.knots, knot) < target {
                insert_knot(degree, &mut whole, knot).expect("the knot can be inserted");
            }
        }
        (degree..whole.controls.len())
            .filter(|&span| {
                whole.knots[span] < whole.knots[span + 1]
                    && whole.knots[span] >= domain[0]
                    && whole.knots[span + 1] <= domain[1]
            })
            .map(|span| whole.controls[span - degree..=span].to_vec())
            .collect()
    }

    fn varied_controls(count: u32) -> Vec<[f64; 4]> {
        (0..count)
            .map(|index| {
                let weight = 1.0 + f64::from(index % 7) / 10.0;
                let t = f64::from(index);
                [weight * t.sin(), weight * t.cos(), weight * 0.5 * t, weight]
            })
            .collect()
    }

    #[test]
    fn bezier_extraction_matches_single_insertions_over_random_splines() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut draw = |bound: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            u32::try_from(state % bound).unwrap()
        };
        for _ in 0..400 {
            let degree = 1 + draw(5);
            let count = degree + 1 + draw(12);
            let mut knot = 0.0;
            let knots = (0..=count + degree)
                .map(|_| {
                    knot += f64::from(draw(3)) * 0.375;
                    knot
                })
                .collect::<Vec<_>>();
            let degree = index_from_u32(degree);
            let controls = varied_controls(count);
            let multiplicity = knots.chunk_by(|a, b| a == b).map(<[f64]>::len).max();
            if knots[degree] >= knots[controls.len()] || multiplicity > Some(degree + 1) {
                continue;
            }
            let spans = homogeneous_spans(degree, &knots, &controls).unwrap();
            assert_eq!(
                spans
                    .into_iter()
                    .map(|span| span.controls)
                    .collect::<Vec<_>>(),
                spans_one_insertion_at_a_time(degree, &knots, &controls),
                "degree {degree}, knots {knots:?}"
            );
        }
    }

    #[test]
    fn bezier_extraction_of_a_long_curve_inserts_each_knot_near_its_span() {
        let count = 1_u32 << 18;
        let degree = 2;
        let knots: Vec<f64> = (0..=count + 2).map(f64::from).collect();
        let controls = varied_controls(count);

        let spans = homogeneous_spans(degree, &knots, &controls).unwrap();
        assert_eq!(spans.len(), index_from_u32(count) - degree);
        assert_eq!(spans[0].domain, [2.0, 3.0]);
        assert_eq!(
            spans.last().unwrap().domain,
            [f64::from(count - 1), f64::from(count)]
        );
        let prefix = homogeneous_spans(degree, &knots[..=64 + degree], &controls[..64]).unwrap();
        for (span, expected) in spans.iter().zip(&prefix).take(prefix.len() - 4) {
            assert_eq!(span.controls, expected.controls);
        }
    }

    #[test]
    fn knot_insertion_keeps_the_other_controls_and_blends_homogeneous_values() {
        let mut spline = BezierWorkingSpline {
            knots: vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0],
            controls: vec![
                [0.0, 0.0, 0.0, 1.0],
                [2.0, 4.0, 0.0, 2.0],
                [6.0, 0.0, 0.0, 3.0],
                [8.0, 2.0, 0.0, 4.0],
                [10.0, 0.0, 0.0, 5.0],
            ],
        };
        insert_knot(3, &mut spline, 0.5).unwrap();
        assert_eq!(
            spline.knots,
            [0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0]
        );
        assert_eq!(
            spline.controls,
            [
                [0.0, 0.0, 0.0, 1.0],
                [2.0, 4.0, 0.0, 2.0],
                [4.0, 2.0, 0.0, 2.5],
                [7.0, 1.0, 0.0, 3.5],
                [8.0, 2.0, 0.0, 4.0],
                [10.0, 0.0, 0.0, 5.0],
            ]
        );
    }

    #[test]
    fn a_bernstein_product_is_bit_for_bit_the_sum_over_its_index_pairs() {
        let real = |index: usize| f64::from(u32::try_from(index).unwrap());
        let binomial = |n: usize, k: usize| {
            let k = k.min(n - k);
            (1..=k).fold(1.0, |value, index| {
                value * real(n - k + index) / real(index)
            })
        };
        let controls = |degree: usize, phase: f64| -> Vec<f64> {
            (0..=degree)
                .map(|index| (phase + 1.7 * real(index)).sin() / 3.0)
                .collect()
        };
        for first_degree in [0, 1, 2, 3, 5, 9, 40] {
            for second_degree in [0, 1, 2, 4, 7, 30] {
                let first = controls(first_degree, 0.3);
                let second = controls(second_degree, 1.1);
                let degree = first_degree + second_degree;
                let expected: Vec<u64> = (0..=degree)
                    .map(|index| {
                        (index.saturating_sub(second_degree)..=index.min(first_degree))
                            .map(|at| {
                                first[at]
                                    * second[index - at]
                                    * binomial(first_degree, at)
                                    * binomial(second_degree, index - at)
                                    / binomial(degree, index)
                            })
                            .sum::<f64>()
                            .to_bits()
                    })
                    .collect();
                let product = bernstein_product(&first, &second).unwrap();
                let product: Vec<u64> = product.into_iter().map(f64::to_bits).collect();
                assert_eq!(product, expected, "{first_degree} {second_degree}");
            }
        }
    }
}
