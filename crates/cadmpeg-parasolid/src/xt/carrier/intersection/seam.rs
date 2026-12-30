// SPDX-License-Identifier: Apache-2.0
//! Move the seam of a closed chart out of the edges that lie on it.
//!
//! A chart is a degree-one curve over one parameter interval, so an edge
//! range on it cannot run from the end of the interval into its start. The
//! seam of a closed chart is free: the same chart read from another of its
//! points is the same curve.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector};

use super::{IntersectionCurve, SupportUv, SupportUvLane};
use crate::xt::emitted::carrier::LINEAR_RESOLUTION_MM;
use crate::xt::node_kind::NodeKind;
use crate::xt::project::{curve_sense, decoded_tolerance, ends_along_curve};
use crate::xt::topology::Graph;

#[derive(Debug, Clone, Copy)]
pub(crate) struct ArcEnd {
    pub(crate) position: Point3,
    pub(crate) allowance: f64,
}

/// One end of a trimmed curve on a chart, and the chart parameter it states.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TrimLimit {
    pub(crate) end: ArcEnd,
    pub(crate) parameter: f64,
}

pub(crate) fn curve_arcs(
    graph: &Graph,
    reversed_curves: &BTreeSet<u32>,
    curves: &BTreeSet<u32>,
    point: impl Fn(u32) -> Option<Point3>,
) -> BTreeMap<u32, Vec<[ArcEnd; 2]>> {
    let mut arcs = BTreeMap::<u32, Vec<[ArcEnd; 2]>>::new();
    for edge in graph.of_kind(NodeKind::Edge) {
        let Some(fields) = edge.edge_fields() else {
            continue;
        };
        let Some(curve) = fields.curve.map(u32::from) else {
            continue;
        };
        if !curves.contains(&curve) {
            continue;
        }
        let Some(fin) = graph.get_target(NodeKind::Fin, fields.fin) else {
            continue;
        };
        let Some(fin_fields) = graph.fin_fields_of(fin.xmt()) else {
            continue;
        };
        let Some(other) = graph.opening_fin_fields(&fin_fields) else {
            continue;
        };
        let edge_tolerance = decoded_tolerance(fields.tolerance());
        let end = |vertex: Option<crate::xmt::XmtTarget>| {
            let node = graph.get_target(NodeKind::Vertex, vertex)?;
            let vertex = node.vertex_fields()?;
            let position = point(u32::from(vertex.point?))?;
            let allowance = [edge_tolerance, decoded_tolerance(vertex.tolerance())]
                .into_iter()
                .flatten()
                .map(cadmpeg_ir::scalar::PositiveLength::get)
                .fold(LINEAR_RESOLUTION_MM, f64::max);
            Some(ArcEnd {
                position,
                allowance,
            })
        };
        let (Some(at_fin), Some(at_other)) = (end(fin_fields.vertex), end(other.vertex)) else {
            continue;
        };
        let sense = curve_sense(graph, reversed_curves, curve);
        let arc = ends_along_curve(fin_fields.sense, sense, at_fin, at_other);
        arcs.entry(curve).or_default().push(arc);
    }
    arcs
}

pub(crate) fn is_closed(curve: &IntersectionCurve) -> bool {
    let [first, last] = curve.samples.endpoints();
    curve.samples.len() > 2 && first.distance(last) <= LINEAR_RESOLUTION_MM
}

fn parameter_on(points: &[Point3], parameters: &[f64], end: ArcEnd, fit: f64) -> Option<f64> {
    points
        .windows(2)
        .zip(parameters.windows(2))
        .map(|(chord, span)| {
            let direction = chord[1].vector_from(chord[0]);
            let length_squared = direction.dot(direction);
            let fraction = if length_squared > 0.0 {
                (end.position.vector_from(chord[0]).dot(direction) / length_squared).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let foot = chord[0].translated(direction, fraction);
            (
                foot.distance(end.position),
                span[0] + (span[1] - span[0]) * fraction,
            )
        })
        .min_by(|left, right| left.0.total_cmp(&right.0))
        .filter(|(distance, _)| *distance <= end.allowance.max(fit))
        .map(|(_, parameter)| parameter)
}

struct ClosedChart {
    points: Vec<Point3>,
    parameters: Vec<f64>,
    fit: f64,
    low: f64,
    high: f64,
    period: f64,
}

fn closed_chart(curve: &IntersectionCurve) -> Option<ClosedChart> {
    if !is_closed(curve) {
        return None;
    }
    let points = curve.samples.points();
    let parameters = curve.samples.parameters();
    let fit = curve.fit_tolerance.map_or(0.0, FitTolerance::get);
    let [low, high] = curve.samples.parameter_range();
    let period = high - low;
    (period > 0.0).then_some(ClosedChart {
        points,
        parameters,
        fit,
        low,
        high,
        period,
    })
}

pub(crate) fn move_seam(
    curve: &IntersectionCurve,
    arcs: &[[ArcEnd; 2]],
) -> Option<IntersectionCurve> {
    let ClosedChart {
        points,
        parameters,
        fit,
        low,
        high,
        ..
    } = closed_chart(curve)?;
    let arcs = arcs
        .iter()
        .map(|arc| {
            let [start, end] = arc.map(|end| parameter_on(&points, &parameters, end, fit));
            Some([start?, end?])
        })
        .collect::<Option<Vec<_>>>()?;
    let on_seam = |parameter: f64| parameter == low || parameter == high;
    if !arcs
        .iter()
        .any(|&[start, end]| start > end && !on_seam(start) && !on_seam(end))
    {
        return None;
    }
    let covers = |&[start, end]: &[f64; 2], parameter: f64| {
        if start <= end {
            (start..=end).contains(&parameter)
        } else {
            parameter >= start || parameter <= end
        }
    };
    let limits = arcs.iter().flatten().copied().collect::<Vec<_>>();
    let seam = clearest_node(&parameters, &limits, |parameter| {
        !arcs.iter().any(|arc| covers(arc, parameter))
    })?;
    rotated(curve, seam)
}

/// The inner node of a closed chart that `admits` holds for and that is
/// farthest in parameter from each of `limits`.
fn clearest_node(
    parameters: &[f64],
    limits: &[f64],
    admits: impl Fn(f64) -> bool,
) -> Option<usize> {
    let period = parameters.last()? - parameters.first()?;
    let clearance = |node: usize| {
        limits
            .iter()
            .map(|&limit| {
                let apart = (parameters[node] - limit).rem_euclid(period);
                apart.min(period - apart)
            })
            .fold(period, f64::min)
    };
    (1..parameters.len() - 1)
        .filter(|&node| admits(parameters[node]))
        .max_by(|&left, &right| clearance(left).total_cmp(&clearance(right)))
}

/// `curve` from a start at which the parameters that its trimmed curves state
/// all lie in its interval, when one of them lies past its end. `limits` holds
/// the ends of the trimmed curves, and `arcs` the edges without one. `None` when
/// no chart point is such a start, or when one of those edges ends at the start
/// that the chart has: it can read the whole chart.
///
/// The chart can still have chord lengths as its parameters here, so the point
/// of an end gives its place, and its parameter only the turn.
pub(crate) fn move_seam_to_trims(
    curve: &IntersectionCurve,
    limits: &[TrimLimit],
    arcs: &[[ArcEnd; 2]],
) -> Option<IntersectionCurve> {
    let ClosedChart {
        points,
        parameters,
        fit,
        low,
        high,
        period,
    } = closed_chart(curve)?;
    let [start, _] = curve.samples.endpoints();
    if arcs
        .iter()
        .flatten()
        .any(|end| start.distance(end.position) <= end.allowance.max(fit))
    {
        return None;
    }
    let (mut first_turn, mut second_turn) = (Vec::new(), Vec::new());
    for limit in limits {
        let place = parameter_on(&points, &parameters, limit.end, fit)?;
        let turn = ((limit.parameter - place) / period).round();
        if turn == 0.0 {
            first_turn.push(place);
        } else if turn == 1.0 && place == low {
            first_turn.push(high);
        } else if turn == 1.0 {
            second_turn.push(place);
        } else {
            return None;
        }
    }
    if second_turn.is_empty() {
        return None;
    }
    let places = [&first_turn[..], &second_turn].concat();
    let seam = clearest_node(&parameters, &places, |parameter| {
        first_turn.iter().all(|&place| parameter <= place)
            && second_turn.iter().all(|&place| parameter >= place)
    })?;
    rotated(curve, seam)
}

fn rotated(curve: &IntersectionCurve, seam: usize) -> Option<IntersectionCurve> {
    let samples = curve.samples.rotated(seam)?;
    let rotate = |lanes: &SupportUv| -> SupportUv {
        lanes.each_ref().map(|lane| {
            lane.as_ref()
                .filter(|lane| lane.len() == curve.samples.len())
                .and_then(|lane| lane.rotated(seam))
        })
    };
    Some(IntersectionCurve {
        samples,
        point_chart: curve.point_chart.clone().map(|chart| chart.read_from(seam)),
        support_uv: rotate(&curve.support_uv),
        ext_support_uv: rotate(&curve.ext_support_uv),
        ..curve.clone()
    })
}

impl SupportUvLane {
    fn rotated(&self, seam: usize) -> Option<Self> {
        let first = self.0.first()?.get();
        let last = self.0.last()?.get();
        let turn = [last[0] - first[0], last[1] - first[1]];
        let mut rows = self.0.get(seam..)?.to_vec();
        for row in self.0.get(1..=seam)? {
            let [u, v] = row.get();
            rows.push(FiniteVector::new([u + turn[0], v + turn[1]])?);
        }
        Some(Self(rows))
    }
}

impl super::chart_samples::ChartSamples {
    fn rotated(&self, seam: usize) -> Option<Self> {
        let points = self.points();
        let parameters = self.parameters();
        let period = parameters.last()? - parameters.first()?;
        let turned = |index: usize, turns: f64| {
            Some((
                FinitePoint3::new(*points.get(index)?)?,
                FiniteReal::new(parameters.get(index)? + turns * period)?,
            ))
        };
        let samples = (seam..points.len())
            .map(|index| turned(index, 0.0))
            .chain((1..=seam).map(|index| turned(index, 1.0)))
            .collect::<Option<Vec<_>>>()?;
        Self::from_pairs(samples)
    }
}

#[cfg(test)]
mod tests;
