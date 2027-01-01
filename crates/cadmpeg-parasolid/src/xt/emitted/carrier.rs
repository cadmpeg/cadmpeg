// SPDX-License-Identifier: Apache-2.0
//! Neutral emitted carrier wrapper records shared by the emitted readers.
//!
//! These records carry parsed geometry and record extents only. The host keeps
//! carrier collection, identity, and refinement policy.

use cadmpeg_ir::index::records::TopologyRecords;
use std::collections::BTreeMap;

use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::{Point3, Vector3};

/// The native linear resolution in millimetres.
pub const LINEAR_RESOLUTION_MM: f64 = 1.0e-5;

#[derive(Debug, Clone)]
/// One exact curve carrier and its record extent.
pub struct CurveCarrier {
    pub(crate) geometry: CurveGeometry,
    pub(crate) parameter_range: Option<cadmpeg_ir::scalar::FiniteVector<2>>,
}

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

/// How far the foot of a vertex on its chord may lie from the parameter where
/// the edge ends, in parts of the distance of the vertex from the chart: the
/// vertex of a tolerant edge is not exactly the point of the curve.
const VERTEX_LEAN: f64 = 0.01;

/// The degree-one `chart` with a node at each of `points` that it misses. A
/// stored chart runs along chords, and a vertex on the curve lies beside the
/// chord by what the chord cuts off the curve. The point is a node where the
/// parameter of its foot on the chord is the parameter it is stated with, and
/// it lies within `tolerance` of the chord. `None` when no point is one.
fn through_vertices(
    chart: &NurbsCurve,
    points: &[(f64, Point3)],
    tolerance: f64,
) -> Option<NurbsCurve> {
    let mut nodes = chart_nodes(chart)?;
    let mut added = Vec::<(f64, Point3)>::new();
    for &(parameter, point) in points {
        let after = nodes.partition_point(|node| node.0 <= parameter);
        let (Some(from), Some(to)) = (
            after.checked_sub(1).and_then(|before| nodes.get(before)),
            nodes.get(after),
        ) else {
            continue;
        };
        let chord = to.1.vector_from(from.1);
        let length = from.1.distance(to.1);
        let along = |parameter: f64| (parameter - from.0) / (to.0 - from.0) * length;
        let stated = along(parameter);
        let foot = point.vector_from(from.1).dot(chord) / length;
        let miss = chart_point(&nodes, parameter)?.distance(point);
        let inside = LINEAR_RESOLUTION_MM..=length - LINEAR_RESOLUTION_MM;
        if inside.contains(&stated)
            && (foot - stated).abs() <= (miss * VERTEX_LEAN).max(LINEAR_RESOLUTION_MM)
            && miss > LINEAR_RESOLUTION_MM
            && miss <= tolerance
            // Vertices that disagree about a parameter state no node there.
            && points.iter().all(|&(other, beside)| {
                (along(other) - stated).abs() > LINEAR_RESOLUTION_MM
                    || beside.distance(point) <= LINEAR_RESOLUTION_MM
            })
            && added
                .iter()
                .all(|node| (along(node.0) - stated).abs() > LINEAR_RESOLUTION_MM)
        {
            added.push((parameter, point));
        }
    }
    if added.is_empty() {
        return None;
    }
    nodes.extend(added);
    nodes.sort_by(|a, b| a.0.total_cmp(&b.0));
    polyline_chart(&nodes)
}

/// The charts that [`through_vertices`] runs through vertices at some of the
/// parameters `ends` to give the degree-one `chart`: the one without any of
/// these points, then those without all but one of them and those without one
/// of them. An edge can also end at a point of the stored chart, so the caller
/// tells which chart was stored.
pub(crate) fn without_vertices(
    chart: &NurbsCurve,
    ends: &[f64],
    tolerance: f64,
) -> Vec<NurbsCurve> {
    let nodes = chart_nodes(chart).unwrap_or_default();
    let [_, inner @ .., _] = nodes.as_slice() else {
        return Vec::new();
    };
    let on_end = |node: &&(f64, Point3)| ends.contains(&node.0);
    let vertices: Vec<_> = inner.iter().filter(on_end).copied().collect();
    let all_but_one = (0..vertices.len())
        .filter(|_| vertices.len() > 2)
        .map(|kept| [&vertices[..kept], &vertices[kept + 1..]].concat());
    let single = vertices
        .chunks(1)
        .filter(|_| vertices.len() > 1)
        .map(<[_]>::to_vec);
    std::iter::once(vertices.clone())
        .chain(all_but_one)
        .chain(single)
        .filter_map(|vertices| {
            let stored: Vec<_> = nodes
                .iter()
                .filter(|node| !vertices.contains(node))
                .copied()
                .collect();
            let stored = polyline_chart(&stored)?;
            let passed = through_vertices(&stored, &vertices, tolerance)?;
            (passed == *chart).then_some(stored)
        })
        .collect()
}

/// The part of a degree-one `chart` over `range`, from the first of `ends` to
/// the second. `None` when an end is farther than `bound` from the chart at its
/// parameter.
pub(crate) fn chart_between(
    chart: &NurbsCurve,
    [low, high]: [f64; 2],
    ends: [Point3; 2],
    bound: f64,
) -> Option<NurbsCurve> {
    let nodes = chart_nodes(chart)?;
    let resolution = parameter_resolution(&nodes)?;
    let near =
        |parameter, end: Point3| Some(chart_point(&nodes, parameter)?.distance(end) <= bound);
    if !(near(low, ends[0])? && near(high, ends[1])?) {
        return None;
    }
    let inner = nodes
        .iter()
        .filter(|node| node.0 > low + resolution && node.0 < high - resolution);
    let part: Vec<_> = std::iter::once((low, ends[0]))
        .chain(inner.copied())
        .chain([(high, ends[1])])
        .collect();
    polyline_chart(&part)
}

/// The degree-one chart through `nodes`.
pub(crate) fn polyline_chart(nodes: &[(f64, Point3)]) -> Option<NurbsCurve> {
    let knots: Vec<f64> = std::iter::once(nodes.first()?.0)
        .chain(nodes.iter().map(|node| node.0))
        .chain([nodes.last()?.0])
        .collect();
    let poles = nodes.iter().map(|node| node.1).collect();
    NurbsCurve::from_lanes(1, knots, poles, None, false).ok()
}

/// The cache fit tolerance of each procedural record that states one.
pub(super) fn cache_fit_tolerances<'a, K: 'a, M: FromIterator<(&'a K, f64)>>(
    records: impl IntoIterator<
        Item = (
            &'a K,
            Option<cadmpeg_ir::geometry::legacy_cache::FitTolerance>,
        ),
    >,
) -> M {
    records
        .into_iter()
        .filter_map(|(id, tolerance)| Some((id, tolerance?.get())))
        .collect()
}

/// Runs each chart that `model` still holds as stored through the vertices of
/// the edges on it, by [`through_vertices`] within the fit tolerance of its
/// construction. The parameters of the chart, and with them its edges and
/// pcurves, stay as they are.
pub(crate) fn run_charts_through_vertices(model: &mut Topology) {
    let records = TopologyRecords::new(model);
    let vertices: BTreeMap<_, _> = model
        .vertices
        .iter()
        .filter_map(|vertex| {
            Some((
                &vertex.id,
                records
                    .points(vertex.point.as_str())
                    .map(|point| point.position().get())?,
            ))
        })
        .collect();
    let mut ends = BTreeMap::<&CurveId, Vec<(f64, Point3)>>::new();
    for edge in &model.edges {
        let (Some(curve), Some(range)) = (edge.curve(), edge.param_range()) else {
            continue;
        };
        for (parameter, vertex) in range.get().into_iter().zip([edge.start(), edge.end()]) {
            if let Some(point) = vertex.and_then(|vertex| vertices.get(vertex)) {
                ends.entry(curve).or_default().push((parameter, *point));
            }
        }
    }
    let tolerances: BTreeMap<_, _> = cache_fit_tolerances(
        model
            .procedural_curves
            .iter()
            .map(|procedural| (&procedural.id, procedural.cache_fit_tolerance())),
    );
    for curve in &mut model.curves {
        let CurveGeometry::Procedural {
            construction,
            cache: Some(SolvedCurveGeometry::Nurbs(chart)),
        } = &mut curve.geometry
        else {
            continue;
        };
        let (Some(ends), Some(&tolerance)) = (ends.get(&curve.id), tolerances.get(construction))
        else {
            continue;
        };
        if let Some(passed) = through_vertices(chart, ends, tolerance) {
            *chart = passed;
        }
    }
}

/// Ordered supports and optional UV lanes for the model-space chart curve.
#[derive(Clone)]
/// Ordered supports and optional UV lanes for the model-space chart curve.
pub struct IntersectionSupportData {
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
                parameter_range: Some(cadmpeg_ir::scalar::FiniteVector::new(range)?),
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
    pub(crate) carrier: CurveCarrier,
    pub(crate) support_data: IntersectionSupportData,
}

#[derive(Clone, Copy)]
pub(crate) enum Support<'a> {
    Surface(&'a SurfaceGeometry),
    /// The surface `directrix(u) + v * direction`.
    LinearSweep {
        directrix: &'a SolvedCurveGeometry,
        direction: Vector3,
    },
}

#[cfg(test)]
mod tests;
