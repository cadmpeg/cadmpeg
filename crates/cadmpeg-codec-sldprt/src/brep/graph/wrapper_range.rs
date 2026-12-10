// SPDX-License-Identifier: Apache-2.0
//! Edges on a bounded-curve wrapper whose range ends match the edge vertices
//! in neither order (open item GC-12).

use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

use super::{carrier_angle, looser_tolerance, periodic_phase, LINEAR_RESOLUTION_MM};
use crate::brep::{CurveCarrier, LEN_TO_MM};

/// The range of an edge on a bounded-curve wrapper whose range ends match
/// the edge vertices in neither order, and whether the edge runs against the
/// curve parameter. The edge runs on the part of the curve between its
/// vertices that lies in the wrapper range (open item GC-12). A line edge
/// takes its direction from its vertex parameters. A circle or ellipse edge
/// takes the one of its two arcs that the range holds. `None` when a vertex
/// is off the curve or outside the range, or when the range holds both arcs
/// or neither.
pub(super) fn wrapper_contained_range(
    carrier: &CurveCarrier,
    endpoints: Option<[cadmpeg_ir::math::Point3; 2]>,
    vertex_tolerances: [Option<f64>; 2],
) -> Option<([f64; 2], bool)> {
    const ANGLE_EPSILON: f64 = 1.0e-9;
    let tau = std::f64::consts::TAU;
    let range = carrier.parameter_range?.get();
    let endpoints = endpoints?;
    if endpoints[0].distance(endpoints[1]) <= LINEAR_RESOLUTION_MM {
        return None;
    }
    let allowances = vertex_tolerances.map(|tolerance| {
        tolerance.map_or(LINEAR_RESOLUTION_MM, |tolerance| {
            looser_tolerance(LINEAR_RESOLUTION_MM, tolerance)
        })
    });
    let ordered = |[first, second]: [f64; 2]| {
        if first <= second {
            [first, second]
        } else {
            [second, first]
        }
    };
    match &carrier.geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) => {
            let [low, high] = ordered(range.map(|parameter| parameter * LEN_TO_MM));
            let origin = line.origin().get();
            let direction = *line.direction().as_raw();
            let mut parameters = [0.0; 2];
            for ((parameter, point), allowance) in
                parameters.iter_mut().zip(endpoints).zip(allowances)
            {
                *parameter = point.vector_from(origin).dot(direction);
                let inside =
                    (low - LINEAR_RESOLUTION_MM..=high + LINEAR_RESOLUTION_MM).contains(parameter);
                if !inside || point.distance(origin.translated(direction, *parameter)) > allowance {
                    return None;
                }
            }
            let [start, end] = parameters;
            Some((ordered(parameters), start > end))
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_)) => {
            let [low, high] = periodic_phase(ordered(range));
            let start = carrier_angle(&carrier.geometry, endpoints[0], allowances[0])?;
            let end = carrier_angle(&carrier.geometry, endpoints[1], allowances[1])?;
            let arc = |from: f64, to: f64| {
                let mut phase = (from - low).rem_euclid(tau);
                if phase >= tau - ANGLE_EPSILON {
                    phase = 0.0;
                }
                let first = low + phase;
                [first, first + (to - from).rem_euclid(tau)]
            };
            // A range of a whole turn or more holds both arcs.
            if high - low >= tau - ANGLE_EPSILON {
                return None;
            }
            // An arc starts at or above `low` by construction, so the range
            // holds it when it ends at or below `high`.
            let held = |[_, last]: [f64; 2]| last <= high + ANGLE_EPSILON;
            let (forward, backward) = (arc(start, end), arc(end, start));
            match (held(forward), held(backward)) {
                (true, false) => Some((forward, false)),
                (false, true) => Some((backward, true)),
                _ => None,
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
