// SPDX-License-Identifier: Apache-2.0
//! The fitted B-curve of a polar parameter-space curve.
//!
//! A polar-harmonic or polar-NURBS pcurve states the cylinder angle `u(t)` as
//! the `atan2` angle of a radial curve and the axial coordinate `v(t)` as a
//! harmonic or rational function of the same parameter. The point set
//! `(u, v)` is transcendental: a nonconstant axial lane is a sinusoid of the
//! angle, or a rational function of its half-angle tangent. No rational
//! B-curve states it, so one is fitted on the same parameter `t`, which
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

use crate::eval::admission::EvaluationAdmission;
use crate::eval::finite_or_refusal;
use crate::geometry::nurbs::KnotVector;
use crate::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
use crate::math::period::nearest_turn;
use crate::math::portable::Portable;
use crate::math::Point2;
use crate::numeric::solve::solve_dense;
use crate::scalar::FinitePoint2;
use cadmpeg_core::decode::ResourceLimit;

const FIT_DEGREE: usize = 7;

const FIT_DEGREE_STORED: u32 = 7;

const EPS_POLAR_FIT_RELATIVE: f64 = 1.0e-11;

const FIT_TEST_POINTS: u8 = 16;

// resource-cap: MAX_POLAR_FIT_SPANS = N
const MAX_POLAR_FIT_SPANS: u16 = 4096;

const HARMONIC_INITIAL_SPAN: f64 = FRAC_PI_2;

/// How far a point that `fitted` places on a cylinder of `radius` can lie from
/// the one that its polar source places.
pub fn polar_fit_departure(fitted: &PcurveGeometry, radius: f64) -> f64 {
    let PcurveGeometry::Nurbs { nurbs } = fitted else {
        return 0.0;
    };
    let reach = nurbs
        .control_points()
        .into_iter()
        .map(FinitePoint2::get)
        .fold([1.0_f64; 2], |[u, v], point| {
            [u.max(point.u.abs()), v.max(point.v.abs())]
        });
    EPS_POLAR_FIT_RELATIVE * (reach[0] * radius).portable_hypot(reach[1])
}

/// The fitted B-curve of `geometry` over `interval`, or `None` where the
/// curve is not polar, has no value, or needs too many spans.
///
/// # Errors
///
/// Returns the resource refusal of an evaluation.
pub fn fitted_polar_pcurve(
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
            spans = poles.len() / FIT_DEGREE;
            if pending.is_empty() {
                knots.extend([span[1]; FIT_DEGREE + 1]);
            } else {
                knots.extend([span[1]; FIT_DEGREE]);
            }
            continue;
        }
        let middle = 0.5 * (span[0] + span[1]);
        let halved = spans
            .checked_add(pending.len())
            .and_then(|count| count.checked_add(2));
        if fit == SpanFit::NoValue
            || halved.is_none_or(|count| count > usize::from(MAX_POLAR_FIT_SPANS))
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

#[derive(Debug, PartialEq)]
enum SpanFit {
    Fitted([[f64; 2]; FIT_DEGREE + 1]),
    Missed,
    /// The curve has no value or derivative in the span.
    NoValue,
}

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
        let Some(uv) = finite_or_refusal(crate::eval::decode::pcurve_uv(
            EvaluationAdmission::Standard,
            geometry,
            parameter,
        ))?
        else {
            return Ok(SpanFit::NoValue);
        };
        let uv = uv.get();
        let u = angle.map_or(uv.u, |reference| nearest_turn(uv.u, reference, TAU));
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
        let Some(tangent) = finite_or_refusal(crate::eval::pcurve_tangent(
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

fn interior_nodes() -> [f64; FIT_DEGREE - 3] {
    let count = f64::from(FIT_DEGREE_STORED - 2);
    let mut nodes = [0.0; FIT_DEGREE - 3];
    for (node, index) in nodes.iter_mut().zip(1_u32..) {
        *node = 0.5 * (1.0 - (PI * f64::from(index) / count).portable_cos());
    }
    nodes
}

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
    solve_dense(&mut matrix, &mut right, 0.0)?;
    Some(right)
}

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
