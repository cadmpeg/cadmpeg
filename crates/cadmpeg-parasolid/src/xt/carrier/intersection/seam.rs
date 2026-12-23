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
use cadmpeg_ir::units::{FinitePoint3, FiniteVector};

use super::{IntersectionCurve, SupportUv, SupportUvLane};
use crate::xt::emitted::carrier::LINEAR_RESOLUTION_MM;
use crate::xt::node_kind::NodeKind;
use crate::xt::project::{curve_sense, decoded_tolerance};
use crate::xt::topology::Graph;

/// One end of an edge: its vertex position and the vertex's allowance, both in
/// millimetres.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ArcEnd {
    pub(crate) position: Point3,
    pub(crate) allowance: f64,
}

/// The start and end of each edge of each curve in `curves`, in the direction
/// the stored FIN and curve senses give the edge along its curve. A ring edge
/// and an edge whose ends do not resolve state no arc.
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
        let Some(other) = fin_fields
            .other
            .filter(|target| u32::from(*target) > 1)
            .or(fin_fields.backward)
            .and_then(|target| graph.fin_fields_of(u32::from(target)))
        else {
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
        // FIN.vertex closes its FIN (§5.3).
        let curve_forward = curve_sense(graph, reversed_curves, curve)
            != Some(cadmpeg_ir::topology::Sense::Reversed);
        let arc = if (fin_fields.sense == cadmpeg_ir::topology::Sense::Forward) == curve_forward {
            [at_other, at_fin]
        } else {
            [at_fin, at_other]
        };
        arcs.entry(curve).or_default().push(arc);
    }
    arcs
}

/// Whether the chart ends where it starts.
pub(crate) fn is_closed(curve: &IntersectionCurve) -> bool {
    let [first, last] = curve.samples.endpoints();
    curve.samples.len() > 2 && first.distance(last) <= LINEAR_RESOLUTION_MM
}

/// The chart parameter nearest `end`, or `None` when the chart passes no
/// closer than the end's allowance.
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

/// `curve` with its seam outside every arc of `arcs`, when the stored
/// direction of one of them runs through the seam. `None` when no arc does, or
/// when no chart point lies outside every arc.
pub(crate) fn move_seam(
    curve: &IntersectionCurve,
    arcs: &[[ArcEnd; 2]],
) -> Option<IntersectionCurve> {
    if !is_closed(curve) {
        return None;
    }
    let points = curve.samples.points();
    let parameters = curve.samples.parameters();
    let fit = curve.fit_tolerance.map_or(0.0, FitTolerance::get);
    let [low, high] = curve.samples.parameter_range();
    let period = high - low;
    if period <= 0.0 {
        return None;
    }
    let arcs = arcs
        .iter()
        .map(|arc| {
            let [start, end] = arc.map(|end| parameter_on(&points, &parameters, end, fit));
            Some([start?, end?])
        })
        .collect::<Option<Vec<_>>>()?;
    // A start above its end runs through the seam. A start or an end on the
    // seam reads as the domain end that the other one gives it.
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
    let clearance = |parameter: f64| {
        arcs.iter()
            .flatten()
            .map(|&limit| {
                let apart = (parameter - limit).rem_euclid(period);
                apart.min(period - apart)
            })
            .fold(period, f64::min)
    };
    let seam = (1..points.len() - 1)
        .filter(|&node| !arcs.iter().any(|arc| covers(arc, parameters[node])))
        .max_by(|&left, &right| {
            clearance(parameters[left]).total_cmp(&clearance(parameters[right]))
        })?;
    rotated(curve, seam)
}

/// `curve` read from its chart point `seam` around to that point again. The
/// points before `seam` follow the last point one period higher.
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
        support_uv: rotate(&curve.support_uv),
        ext_support_uv: rotate(&curve.ext_support_uv),
        ..curve.clone()
    })
}

impl SupportUvLane {
    /// The lane of a closed chart read from row `seam`. The rows before `seam`
    /// follow the last row by the lane's own change over one turn, which is a
    /// whole number of support periods.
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
    /// The samples of a closed chart read from sample `seam`.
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
