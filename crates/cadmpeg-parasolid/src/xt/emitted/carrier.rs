// SPDX-License-Identifier: Apache-2.0
//! Neutral emitted carrier wrapper records shared by the emitted readers.
//!
//! These records carry parsed geometry and record extents only. The host keeps
//! carrier collection, identity, and refinement policy.

use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SurfaceGeometry};
use cadmpeg_ir::math::Point3;

/// The native linear resolution in millimetres.
pub const LINEAR_RESOLUTION_MM: f64 = 1.0e-5;

#[derive(Debug, Clone)]
/// One exact curve carrier and its record extent.
pub struct CurveCarrier {
    /// Field value.
    pub(crate) geometry: CurveGeometry,
    /// Field value.
    pub(crate) parameter_range: Option<cadmpeg_ir::units::FiniteVector<2>>,
}

/// The polyline point at `parameter` between the stored nodes.
fn chart_point(nodes: &[(f64, Point3)], parameter: f64) -> Option<Point3> {
    let segment = nodes
        .windows(2)
        .find(|pair| pair[0].0 <= parameter && parameter <= pair[1].0)?;
    let [(a, from), (b, to)] = [segment[0], segment[1]];
    let fraction = if b > a {
        (parameter - a) / (b - a)
    } else {
        0.0
    };
    Some(Point3::new(
        from.x + (to.x - from.x) * fraction,
        from.y + (to.y - from.y) * fraction,
        from.z + (to.z - from.z) * fraction,
    ))
}

/// The parameters and points of a degree-one polynomial chart.
fn chart_nodes(chart: &NurbsCurve) -> Option<Vec<(f64, Point3)>> {
    let NurbsPoles3::Polynomial { points: poles } = chart.pole_rows() else {
        return None;
    };
    let knots = chart.knots().as_slice();
    if chart.degree() != 1 || chart.periodic() || knots.len() != poles.len() + 2 {
        return None;
    }
    Some(
        poles
            .iter()
            .zip(&knots[1..=poles.len()])
            .map(|(pole, knot)| (*knot, pole.get()))
            .collect(),
    )
}

/// The parameter width over which the chart `nodes` runs the linear
/// resolution, by its mean rate. Parameters closer than this name one point.
fn parameter_resolution(nodes: &[(f64, Point3)]) -> Option<f64> {
    let span = nodes.last()?.0 - nodes.first()?.0;
    let length: f64 = nodes
        .windows(2)
        .map(|pair| pair[0].1.distance(pair[1].1))
        .sum();
    Some(LINEAR_RESOLUTION_MM * span / length).filter(|width| width.is_finite())
}

/// Whether a trim of the degree-one `chart` with `parameters` is a part of it:
/// each lies in the domain of the chart or passes an end by at most the linear
/// resolution, and they do not name one end twice.
pub(crate) fn ends_on_chart(chart: &NurbsCurve, parameters: [f64; 2]) -> bool {
    let Some(nodes) = chart_nodes(chart) else {
        return false;
    };
    let [(low, _), .., (high, _)] = &*nodes else {
        return false;
    };
    let ends = parameters.map(|parameter| parameter.clamp(*low, *high));
    let near = |resolution: f64| {
        let mut pairs = ends.iter().zip(parameters);
        pairs.all(|(end, parameter)| (end - parameter).abs() <= resolution)
    };
    ends == parameters || (ends[0] != ends[1] && parameter_resolution(&nodes).is_some_and(near))
}

/// Ordered supports and optional UV lanes for the model-space chart curve.
#[derive(Clone)]
/// Ordered supports and optional UV lanes for the model-space chart curve.
pub struct IntersectionSupportData {
    /// Field value.
    pub(crate) supports: [u32; 2],
    /// `None` when the chart's chordal error is null.
    pub(crate) fit_tolerance_mm: Option<f64>,
}

impl IntersectionCarrier {
    /// The chart between the stored parameters of a `00 85` wrapper (spec
    /// §7.3): a degree-one curve with the stored points as its end poles.
    /// `points` and `parameters` are in stored order. A parameter past an end
    /// of the chart names that end, or, on a closed chart, the point that the
    /// chart has there when its parameter repeats with the period of its
    /// domain. `None` when the wrapper bounds no curve or spans more than one
    /// period, or when a stored point lies off the chart.
    pub(crate) fn bounded(&self, points: [Point3; 2], parameters: [f64; 2]) -> Option<Self> {
        let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(chart)) = &self.carrier.geometry
        else {
            return None;
        };
        let nodes = chart_nodes(chart)?;
        let (&(low, seam), &(high, last)) = (nodes.first()?, nodes.last()?);
        let tolerance = self.support_data.fit_tolerance_mm?;
        // A stored point within model resolution of the chart lies on it.
        let admission = tolerance.max(LINEAR_RESOLUTION_MM);
        let ascending = parameters[0] < parameters[1];
        let ([from, mut to], [from_point, mut to_point]) = if ascending {
            (parameters, points)
        } else if parameters[0] > parameters[1] {
            ([parameters[1], parameters[0]], [points[1], points[0]])
        } else {
            return None;
        };
        let closed = seam.distance(last) <= LINEAR_RESOLUTION_MM;
        let ring = closed && points[0].distance(points[1]) <= LINEAR_RESOLUTION_MM;
        let near = |parameter: f64, point: Point3| {
            chart_point(&nodes, parameter).is_some_and(|on| on.distance(point) <= admission)
        };
        let within = |parameter: f64| parameter.clamp(low, high);
        let period = high - low;
        let turn = |parameter: f64| ((parameter - low) / period).floor();
        let repeated = |parameter: f64| parameter - turn(parameter) * period;
        let crosses_seam = closed
            && period > 0.0
            && (from < low || to > high)
            && to - from <= period + parameter_resolution(&nodes)?
            && near(repeated(from), from_point)
            && near(repeated(to), to_point);
        let on_chart = !crosses_seam
            && to > low
            && from < high
            && near(within(from), from_point)
            && near(within(to), to_point)
            && (!ring || near(within(from), seam));
        if !on_chart && !crosses_seam {
            return None;
        }
        // A ring wrapper ends at the seam.
        if on_chart && ring {
            to = high;
            to_point = seam;
        }
        let (first_turn, last_turn) = if crosses_seam {
            (turn(from), turn(to))
        } else {
            (0.0, 0.0)
        };
        let mut sub_knots = vec![from, from];
        let mut sub_poles = vec![from_point];
        let mut turns = first_turn;
        while turns <= last_turn {
            // The last node of one turn is the first node of the next.
            for &(knot, pole) in nodes.iter().skip(usize::from(turns > first_turn)) {
                let at = knot + turns * period;
                if (crosses_seam || (knot > low && knot < high))
                    && at > from
                    && at < to
                    && pole.distance(from_point) > LINEAR_RESOLUTION_MM
                    && pole.distance(to_point) > LINEAR_RESOLUTION_MM
                {
                    sub_knots.push(at);
                    sub_poles.push(pole);
                }
            }
            turns += 1.0;
        }
        sub_knots.extend([to, to]);
        sub_poles.push(to_point);
        let curve = NurbsCurve::from_lanes(1, sub_knots, sub_poles, None, false).ok()?;
        let range = if ascending { [from, to] } else { [to, from] };
        Some(Self {
            carrier: CurveCarrier {
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
                parameter_range: Some(cadmpeg_ir::units::FiniteVector::new(range)?),
            },
            support_data: IntersectionSupportData {
                supports: self.support_data.supports,
                fit_tolerance_mm: Some(tolerance),
            },
        })
    }
}

/// One validated intersection curve and its solved chart.
#[derive(Clone)]
/// One validated intersection curve and its solved chart.
pub struct IntersectionCarrier {
    /// Field value.
    pub(crate) carrier: CurveCarrier,
    /// Field value.
    pub(crate) support_data: IntersectionSupportData,
}

/// What an `SP_CURVE`'s pcurve is evaluated on.
#[derive(Clone, Copy)]
pub(crate) enum Support<'a> {
    /// A surface carrier; the pcurve is in the IR's parameters of it.
    Surface(&'a SurfaceGeometry),
}

#[cfg(test)]
mod tests;
