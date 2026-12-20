// SPDX-License-Identifier: Apache-2.0
//! The fitted B-curve of a polar parameter-space curve.
//!
//! A polar-harmonic or polar-NURBS pcurve states the cylinder angle `u(t)` as
//! the `atan2` angle of a radial curve and the axial coordinate `v(t)` as a
//! harmonic or rational function of the same parameter. The point set
//! `(u, v)` is transcendental: a nonconstant axial lane is a sinusoid of the
//! angle, or a rational function of its half-angle tangent. No rational
//! B-curve states it, so the writer fits one on the same parameter `t`, which
//! keeps every use interval.
//!
//! The fit is a clamped non-rational B-curve of degree [`FIT_DEGREE`] whose
//! interior knots have full multiplicity, so each knot span is one Bézier
//! segment. A segment interpolates the curve point and the first derivative
//! at both span ends and the curve point at the interior Chebyshev–Lobatto
//! nodes. The angle lane is continuous: each value takes the `2π` lift
//! nearest the previous value in parameter order. Spans start at the knots of
//! a polar NURBS, where the source has its own breaks, and halve until each
//! lane is within [`EPS_POLAR_FIT_RELATIVE`] of the source at
//! [`FIT_TEST_POINTS`] points of each span.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::nurbs::KnotVector;
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::units::FinitePoint2;

/// The degree of each Bézier segment of a fitted polar pcurve.
const FIT_DEGREE: usize = 7;

/// [`FIT_DEGREE`] as the stored degree of a B-curve.
const FIT_DEGREE_STORED: u32 = 7;

/// The residual of a fitted lane, relative to the larger of one and the lane
/// value, within which the fit matches the polar curve.
const EPS_POLAR_FIT_RELATIVE: f64 = 1.0e-11;

/// The test points of each span, at the middles of equal sub-spans.
const FIT_TEST_POINTS: u8 = 16;

/// The most spans a fitted polar pcurve has.
// resource-cap: MAX_POLAR_FIT_SPANS = N
const MAX_POLAR_FIT_SPANS: u16 = 4096;

/// The longest initial span of a polar harmonic, a quarter of its period.
const HARMONIC_INITIAL_SPAN: f64 = FRAC_PI_2;

/// The fitted B-curve of a polar-harmonic or polar-NURBS `geometry` over the
/// ascending `interval`, on the same parameter. `None` for another curve, a
/// periodic polar NURBS, an empty interval, a parameter where the curve has
/// no value, or a curve that needs more than [`MAX_POLAR_FIT_SPANS`] spans.
///
/// # Errors
///
/// Returns [`ResourceLimit`] when an evaluation refuses to continue.
pub(super) fn fitted_polar_pcurve(
    geometry: &PcurveGeometry,
    interval: [f64; 2],
) -> Result<Option<PcurveGeometry>, ResourceLimit> {
    let [low, high] = interval;
    if !(low.is_finite() && high.is_finite() && low < high) {
        return Ok(None);
    }
    let Some(breaks) = initial_breaks(geometry, interval) else {
        return Ok(None);
    };
    let mut pending: Vec<[f64; 2]> = breaks
        .windows(2)
        .rev()
        .map(|pair| [pair[0], pair[1]])
        .collect();
    let mut previous_angle: Option<f64> = None;
    let mut knots = Vec::from([low; FIT_DEGREE + 1]);
    let mut poles: Vec<[f64; 2]> = Vec::new();
    let mut spans = 0_usize;
    while let Some(span) = pending.pop() {
        let fit = fit_span(geometry, span, previous_angle)?;
        if let SpanFit::Fitted(segment) = fit {
            let first = usize::from(!poles.is_empty());
            poles.extend_from_slice(&segment[first..]);
            previous_angle = Some(segment[FIT_DEGREE][0]);
            spans += 1;
            if pending.is_empty() {
                knots.extend([span[1]; FIT_DEGREE + 1]);
            } else {
                knots.extend([span[1]; FIT_DEGREE]);
            }
            continue;
        }
        let middle = 0.5 * (span[0] + span[1]);
        if fit == SpanFit::NoValue
            || spans + pending.len() + 2 > usize::from(MAX_POLAR_FIT_SPANS)
            || !(span[0] < middle && middle < span[1])
        {
            return Ok(None);
        }
        pending.push([middle, span[1]]);
        pending.push([span[0], middle]);
    }
    let Some(points) = poles
        .into_iter()
        .map(|[u, v]| FinitePoint2::new(Point2::new(u, v)))
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(None);
    };
    let Ok(knots) = KnotVector::new(knots) else {
        return Ok(None);
    };
    Ok(PcurveNurbs::new(
        FIT_DEGREE_STORED,
        knots,
        PcurveNurbsPoles::Polynomial { points },
        false,
    )
    .ok()
    .map(|nurbs| PcurveGeometry::Nurbs { nurbs }))
}

/// The ascending span ends that start the fit: the interval ends, every
/// distinct knot of a polar NURBS inside the interval, and, for a polar
/// harmonic, equal steps of at most [`HARMONIC_INITIAL_SPAN`].
fn initial_breaks(geometry: &PcurveGeometry, [low, high]: [f64; 2]) -> Option<Vec<f64>> {
    let mut breaks = vec![low];
    match geometry {
        PcurveGeometry::PolarHarmonic(_) => {
            let steps = (1..=MAX_POLAR_FIT_SPANS)
                .find(|steps| (high - low) / f64::from(*steps) <= HARMONIC_INITIAL_SPAN)?;
            breaks.extend(
                (1..steps).map(|index| low + (high - low) * f64::from(index) / f64::from(steps)),
            );
        }
        PcurveGeometry::PolarNurbs { nurbs } => {
            if nurbs.periodic() {
                return None;
            }
            for &knot in nurbs.knots().as_slice() {
                if knot > low && knot < high && breaks.last().is_some_and(|last| knot > *last) {
                    breaks.push(knot);
                }
            }
        }
        _ => return None,
    }
    breaks.push(high);
    Some(breaks)
}

/// The fit of one span.
#[derive(Debug, PartialEq)]
enum SpanFit {
    /// The Bézier poles of a segment within the fit tolerance.
    Fitted([[f64; 2]; FIT_DEGREE + 1]),
    /// The segment misses the curve beyond the fit tolerance.
    Missed,
    /// The curve has no value or derivative in the span.
    NoValue,
}

/// The fit of the span `[start, end]`, whose angle lane continues
/// `previous_angle`.
///
/// # Errors
///
/// Returns [`ResourceLimit`] when an evaluation refuses to continue.
fn fit_span(
    geometry: &PcurveGeometry,
    [start, end]: [f64; 2],
    previous_angle: Option<f64>,
) -> Result<SpanFit, ResourceLimit> {
    let width = end - start;
    let interior = interior_nodes();
    let mut fractions: Vec<f64> =
        Vec::with_capacity(interior.len() + usize::from(FIT_TEST_POINTS) + 2);
    fractions.push(0.0);
    fractions.extend(interior);
    fractions.extend(
        (0..FIT_TEST_POINTS).map(|index| (f64::from(index) + 0.5) / f64::from(FIT_TEST_POINTS)),
    );
    fractions.push(1.0);
    fractions.sort_by(f64::total_cmp);
    let mut values = Vec::with_capacity(fractions.len());
    let mut angle = previous_angle;
    for &fraction in &fractions {
        let parameter = if fraction == 1.0 {
            end
        } else {
            start + width * fraction
        };
        let Some(uv) = finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
            EvaluationAdmission::Standard,
            geometry,
            parameter,
        ))?
        else {
            return Ok(SpanFit::NoValue);
        };
        let uv = uv.get();
        let u = angle.map_or(uv.u, |reference| lift(uv.u, reference));
        angle = Some(u);
        values.push((fraction, [u, uv.v]));
    }
    let value_at = |fraction: f64| {
        values
            .iter()
            .find(|(at, _)| *at == fraction)
            .map(|(_, value)| *value)
    };
    let (Some(first), Some(last)) = (value_at(0.0), value_at(1.0)) else {
        return Ok(SpanFit::NoValue);
    };
    let mut derivatives = [[0.0; 2]; 2];
    for (slot, parameter) in derivatives.iter_mut().zip([start, end]) {
        let Some(tangent) = finite_or_refusal(cadmpeg_ir::eval::pcurve_tangent(
            EvaluationAdmission::Standard,
            geometry,
            parameter,
        ))?
        else {
            return Ok(SpanFit::NoValue);
        };
        let tangent = tangent.get();
        *slot = [tangent.u, tangent.v];
    }
    let degree = f64::from(FIT_DEGREE_STORED);
    let mut poles = [[0.0; 2]; FIT_DEGREE + 1];
    poles[0] = first;
    poles[FIT_DEGREE] = last;
    for lane in 0..2 {
        poles[1][lane] = first[lane] + width * derivatives[0][lane] / degree;
        poles[FIT_DEGREE - 1][lane] = last[lane] - width * derivatives[1][lane] / degree;
    }
    let mut targets = Vec::with_capacity(interior.len());
    for &node in &interior {
        let Some(value) = value_at(node) else {
            return Ok(SpanFit::NoValue);
        };
        targets.push((node, value));
    }
    let Some(inner) = interior_poles(&poles, &targets) else {
        return Ok(SpanFit::NoValue);
    };
    poles[2..FIT_DEGREE - 1].copy_from_slice(&inner);
    let fits = values.iter().all(|(fraction, value)| {
        let fitted = bezier_point(&poles, *fraction);
        (0..2).all(|lane| {
            let scale = value[lane].abs().max(fitted[lane].abs()).max(1.0);
            (fitted[lane] - value[lane]).abs() <= EPS_POLAR_FIT_RELATIVE * scale
        })
    });
    Ok(if fits {
        SpanFit::Fitted(poles)
    } else {
        SpanFit::Missed
    })
}

/// The value congruent to `angle` modulo `2π` nearest `reference`.
fn lift(angle: f64, reference: f64) -> f64 {
    angle + TAU * ((reference - angle) / TAU).round()
}

/// The interior Chebyshev–Lobatto nodes of one span, as span fractions.
fn interior_nodes() -> [f64; FIT_DEGREE - 3] {
    let count = f64::from(FIT_DEGREE_STORED - 2);
    let mut nodes = [0.0; FIT_DEGREE - 3];
    for (node, index) in nodes.iter_mut().zip(1_u32..) {
        *node = 0.5 * (1.0 - (PI * f64::from(index) / count).cos());
    }
    nodes
}

/// The poles `2 ..= FIT_DEGREE - 2` that make the segment with the four end
/// poles of `poles` pass through each target `(fraction, value)`. `None` for a
/// singular system.
fn interior_poles(
    poles: &[[f64; 2]; FIT_DEGREE + 1],
    targets: &[(f64, [f64; 2])],
) -> Option<[[f64; 2]; FIT_DEGREE - 3]> {
    const UNKNOWNS: usize = FIT_DEGREE - 3;
    if targets.len() != UNKNOWNS {
        return None;
    }
    let mut matrix = [[0.0; UNKNOWNS]; UNKNOWNS];
    let mut right = [[0.0; 2]; UNKNOWNS];
    for (row, (fraction, value)) in targets.iter().enumerate() {
        let basis = bernstein(*fraction);
        matrix[row].copy_from_slice(&basis[2..FIT_DEGREE - 1]);
        for lane in 0..2 {
            right[row][lane] = value[lane]
                - [0, 1, FIT_DEGREE - 1, FIT_DEGREE]
                    .iter()
                    .map(|&index| basis[index] * poles[index][lane])
                    .sum::<f64>();
        }
    }
    for column in 0..UNKNOWNS {
        let pivot = (column..UNKNOWNS)
            .max_by(|&a, &b| matrix[a][column].abs().total_cmp(&matrix[b][column].abs()))?;
        if matrix[pivot][column] == 0.0 {
            return None;
        }
        matrix.swap(column, pivot);
        right.swap(column, pivot);
        let (upper, lower) = matrix.split_at_mut(column + 1);
        let (upper_right, lower_right) = right.split_at_mut(column + 1);
        let pivot_row = &upper[column];
        let pivot_right = upper_right[column];
        for (row, row_right) in lower.iter_mut().zip(lower_right.iter_mut()) {
            let factor = row[column] / pivot_row[column];
            for (value, pivot_value) in row.iter_mut().zip(pivot_row).skip(column) {
                *value -= factor * pivot_value;
            }
            for (value, pivot_value) in row_right.iter_mut().zip(pivot_right) {
                *value -= factor * pivot_value;
            }
        }
    }
    let mut solution = [[0.0; 2]; UNKNOWNS];
    for row in (0..UNKNOWNS).rev() {
        for lane in 0..2 {
            let known: f64 = (row + 1..UNKNOWNS)
                .map(|inner| matrix[row][inner] * solution[inner][lane])
                .sum();
            solution[row][lane] = (right[row][lane] - known) / matrix[row][row];
        }
    }
    solution
        .iter()
        .flatten()
        .all(|value| value.is_finite())
        .then_some(solution)
}

/// The Bernstein basis of degree [`FIT_DEGREE`] at `fraction`.
fn bernstein(fraction: f64) -> [f64; FIT_DEGREE + 1] {
    let mut basis = [0.0; FIT_DEGREE + 1];
    basis[0] = 1.0;
    let complement = 1.0 - fraction;
    for degree in 1..=FIT_DEGREE {
        let mut carried = 0.0;
        for slot in basis.iter_mut().take(degree + 1) {
            let value = *slot;
            *slot = carried + complement * value;
            carried = fraction * value;
        }
    }
    basis
}

/// The point of the Bézier segment with `poles` at `fraction`.
fn bezier_point(poles: &[[f64; 2]; FIT_DEGREE + 1], fraction: f64) -> [f64; 2] {
    let mut points = *poles;
    for level in 1..=FIT_DEGREE {
        for index in 0..=FIT_DEGREE - level {
            let next = points[index + 1];
            for (value, next) in points[index].iter_mut().zip(next) {
                *value = (1.0 - fraction) * *value + fraction * next;
            }
        }
    }
    points[0]
}

#[cfg(test)]
mod tests;
