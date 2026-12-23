// SPDX-License-Identifier: Apache-2.0
//! Conic branch selection from the stored display samples of an edge row.

use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point3, Vector3};

use super::{standard_analytic_curve_angle, ANALYTIC_CURVE_ENDPOINT_TOLERANCE};

/// Largest conic parameter step that one display segment can span.
const SAMPLE_STEP_LIMIT_RAD: f64 = std::f64::consts::FRAC_PI_2;

/// The conic, oriented from `endpoints[0]` to `endpoints[1]`, and the interval
/// of the one arc that the stored samples follow.
pub(in crate::families::standard::decode) fn sampled_conic_branch(
    conic: &CurveGeometry,
    endpoints: [Point3; 2],
    samples: &[Point3],
) -> Option<(CurveGeometry, [f64; 2])> {
    if endpoints[0] == endpoints[1] {
        return None;
    }
    let candidates = match conic {
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) => {
            let mut reversed = *circle;
            reversed.reverse_parameterization();
            [*circle, reversed]
                .map(|circle| CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)))
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)) => {
            let mut reversed = *ellipse;
            reversed.reverse_parameterization();
            [*ellipse, reversed]
                .map(|ellipse| CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)))
        }
        _ => return None,
    };
    let mut selected = None;
    for candidate in candidates {
        if let Some(range) = followed_interval(&candidate, endpoints, samples) {
            if selected.is_some() {
                return None;
            }
            selected = Some((candidate, range));
        }
    }
    selected
}

/// The increasing interval from the start point to the end point when the
/// samples advance along it.
fn followed_interval(
    conic: &CurveGeometry,
    [start, end]: [Point3; 2],
    samples: &[Point3],
) -> Option<[f64; 2]> {
    let (center, normal, least_radius): (Point3, Vector3, f64) = match conic {
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) => (
            circle.center().get(),
            *circle.frame().axis().as_raw(),
            circle.radius().get(),
        ),
        CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)) => (
            ellipse.center().get(),
            *ellipse.frame().axis().as_raw(),
            ellipse.minor_radius().get(),
        ),
        _ => return None,
    };
    let slack = ANALYTIC_CURVE_ENDPOINT_TOLERANCE / least_radius;
    if !slack.is_finite() || slack >= SAMPLE_STEP_LIMIT_RAD {
        return None;
    }
    let angle = |point: Point3| {
        (point.vector_from(center).dot(normal).abs() <= ANALYTIC_CURVE_ENDPOINT_TOLERANCE)
            .then(|| standard_analytic_curve_angle(conic, point))
            .flatten()
    };
    let first = angle(start)?;
    let sweep = (angle(end)? - first).rem_euclid(std::f64::consts::TAU);
    let mut previous = 0.0;
    for &sample in samples {
        let offset = (angle(sample)? - first).rem_euclid(std::f64::consts::TAU);
        let offset = if offset <= sweep {
            offset
        } else if offset - sweep <= slack {
            sweep
        } else if std::f64::consts::TAU - offset <= slack {
            0.0
        } else {
            return None;
        };
        if !(-slack..=SAMPLE_STEP_LIMIT_RAD + slack).contains(&(offset - previous)) {
            return None;
        }
        previous = offset;
    }
    if sweep - previous > SAMPLE_STEP_LIMIT_RAD + slack {
        return None;
    }
    crate::nurbs::canonical_periodic_range([first, first + sweep])
}

#[cfg(test)]
mod tests;
