// SPDX-License-Identifier: Apache-2.0
//! Conic branch selection from the stored display samples of an edge row.

use cadmpeg_ir::eval::edge_range::{conic_angle_within, sampled_arc_runs_forward};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::Point3;

use super::{
    standard_analytic_curve_angle, ANALYTIC_CURVE_ENDPOINT_TOLERANCE, EDGE_TOLERANCE_LIMIT_MM,
};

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
    let CurveGeometry::Solved(solved) = conic else {
        return None;
    };
    let least_radius = match solved {
        SolvedCurveGeometry::Circle(circle) => circle.radius().get(),
        SolvedCurveGeometry::Ellipse(ellipse) => ellipse.minor_radius().get(),
        _ => return None,
    };
    let slack = ANALYTIC_CURVE_ENDPOINT_TOLERANCE / least_radius;
    if !slack.is_finite() || slack >= SAMPLE_STEP_LIMIT_RAD {
        return None;
    }
    let ends = [
        conic_angle_within(solved, endpoints[0], EDGE_TOLERANCE_LIMIT_MM)?,
        conic_angle_within(solved, endpoints[1], EDGE_TOLERANCE_LIMIT_MM)?,
    ];
    if ends[0] == ends[1] {
        return None;
    }
    let angles = samples
        .iter()
        .map(|&sample| standard_analytic_curve_angle(conic, sample))
        .collect::<Option<Vec<_>>>()?;
    let mut oriented = solved.clone();
    let mut directed = ends;
    if !sampled_arc_runs_forward(ends, &angles, SAMPLE_STEP_LIMIT_RAD, slack)? {
        oriented.reverse_parameterization()?;
        directed = ends.map(|angle| -angle);
    }
    let [first, last] = directed;
    let sweep = (last - first).rem_euclid(std::f64::consts::TAU);
    let range = crate::nurbs::canonical_periodic_range([first, first + sweep])?;
    Some((CurveGeometry::Solved(oriented), range))
}

#[cfg(test)]
mod tests;
