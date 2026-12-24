// SPDX-License-Identifier: Apache-2.0
//! Parameter ranges a writer states for edges that state none.
//!
//! A target that writes an edge over a range of its curve (F3D, IGES, 3DM, USD)
//! writes an edge with no stated range over the range its vertices fix on its
//! curve. [`unstated_edge_ranges`] finds that range and
//! [`EdgeRangePlan::apply`] states it; the writer charges the plan's report
//! entries in its own loss vocabulary.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::record_invalid;
use crate::document::{CadIr, Topology};
use crate::eval::admission::EvaluationAdmission;
use crate::eval::edge_range::forward_range;
use crate::eval::EvaluationFailure;
use crate::geometry::legacy_cache::FitTolerance;
use crate::geometry::procedural_curves::ProceduralCurveDefinition;
use crate::geometry::SolvedCurveGeometry;
use crate::ids::{EdgeId, VertexId};
use crate::index::StandardIndex;
use crate::math::Point3;
use crate::report::loss::LossNote;
use crate::scalar::PositiveLength;
use crate::schema::EntityKind;
use crate::topology::{Edge, EdgeCarrier, EdgeEnds, IncreasingParameterInterval};
use crate::units::binding_allowance;

/// Angle in radians below one turn within which the vertex of a closed edge is
/// at the angle 0.
const EPS_EDGE_RANGES_SEAM_ANGLE: f64 = 1.0e-9;

/// The ranges [`unstated_edge_ranges`] states, and what a writer reports for them.
#[derive(Debug, Clone, Default)]
pub struct EdgeRangePlan {
    stated: Vec<(usize, EdgeCarrier)>,
    exchanged: HashSet<EdgeId>,
    /// Each vertex whose tolerance is raised to its distance from the end of
    /// an edge's curve, with the raised tolerance.
    pub widened: BTreeMap<VertexId, PositiveLength>,
    /// Each line or conic edge ranged from the feet of its vertices on the
    /// curve, with each vertex that lies beyond the edge's allowance from the
    /// curve and that distance. The output's validation finds the vertex off
    /// its curve.
    pub off_curve: Vec<(EdgeId, Vec<(VertexId, f64)>)>,
    /// Each edge whose curve passes a vertex of the edge on two arcs, with
    /// the range of the shortest arc the writer can state that passes neither
    /// vertex between its ends.
    pub assumed_arcs: Vec<(EdgeId, [f64; 2])>,
}

impl EdgeRangePlan {
    /// States each planned range in `ir`, the document the plan was made
    /// from: the edge takes its range, an edge that runs against its line or
    /// aperiodic NURBS curve has its ends exchanged and its coedges' senses
    /// reversed, and each widened vertex takes its raised tolerance.
    pub fn apply(&self, ir: &mut CadIr) {
        let geometry = &mut ir.geometry;
        for (edge_index, carrier) in &self.stated {
            let edge = &mut geometry.edges[*edge_index];
            edge.carrier = carrier.clone();
            if self.exchanged.contains(&edge.id) {
                edge.ends = edge
                    .ends
                    .take()
                    .map(|ends| EdgeEnds::new(ends.end, ends.start));
            }
        }
        for coedge in &mut geometry.coedges {
            if self.exchanged.contains(&coedge.edge) {
                coedge.sense = coedge.sense.reversed();
            }
        }
        for vertex in &mut geometry.vertices {
            if let Some(tolerance) = self.widened.get(&vertex.id) {
                vertex.tolerance = Some(*tolerance);
            }
        }
    }

    /// What the plan does to each vertex it widens. `unit` follows the
    /// distance, with its leading space.
    pub fn widened_texts<'a>(
        &'a self,
        unit: &'a str,
    ) -> impl Iterator<Item = (&'a VertexId, String)> + 'a {
        self.widened.iter().map(move |(vertex, tolerance)| {
            (
                vertex,
                format!(
                    "tolerance raised to {:.6}{unit}, its distance from the end of an edge's curve",
                    tolerance.get()
                ),
            )
        })
    }

    /// What the plan assumes for each edge that runs over one of two arcs.
    pub fn assumed_arc_texts(&self) -> impl Iterator<Item = (&EdgeId, String)> + '_ {
        self.assumed_arcs.iter().map(|(edge, [first, last])| {
            (
                edge,
                format!(
                    "its curve passes a vertex of the edge on two arcs; the edge runs from \
                     {first:.6} to {last:.6} on it, the shortest arc the writer can state that \
                     passes neither vertex between its ends"
                ),
            )
        })
    }

    /// The distance of each vertex of an edge from its curve, for each edge
    /// that runs between its vertices' feet. `unit` follows the distance, with
    /// its leading space.
    pub fn off_curve_texts<'a>(
        &'a self,
        unit: &'a str,
    ) -> impl Iterator<Item = (&'a EdgeId, String)> + 'a {
        self.off_curve.iter().map(move |(edge, off)| {
            let distances = off
                .iter()
                .map(|(vertex, distance)| {
                    format!("vertex {vertex} lies {distance:.6}{unit} off its curve")
                })
                .collect::<Vec<_>>();
            (edge, distances.join(", "))
        })
    }

    /// The report entry for the edges that run between their vertices' feet:
    /// the output's validation finds each such vertex off its curve. `unit`
    /// follows each distance, with its leading space.
    #[must_use]
    pub fn off_curve_loss(&self, unit: &str) -> Option<LossNote> {
        (!self.off_curve.is_empty()).then(|| {
            record_invalid(
                EntityKind::Edge,
                format!(
                    "{} edge(s) are written with a vertex off their curve, ranged between \
                     the vertices' feet: {}",
                    self.off_curve.len(),
                    self.off_curve_texts(unit)
                        .map(|(edge, text)| format!("edge {edge} ({text})"))
                        .collect::<Vec<_>>()
                        .join("; ")
                ),
            )
        })
    }
}

/// The edges whose direction a coedge fixes: it states a use curve, or the
/// edge in a parameter plane.
#[must_use]
pub fn edges_with_directed_uses(geometry: &Topology) -> HashSet<&EdgeId> {
    geometry
        .coedges
        .iter()
        .filter(|coedge| coedge.use_curve.is_some() || !coedge.pcurves.is_empty())
        .map(|coedge| &coedge.edge)
        .collect()
}

/// Each vertex's position and stated tolerance, by vertex id.
#[must_use]
pub fn vertex_positions(geometry: &Topology) -> HashMap<&str, (Point3, Option<f64>)> {
    let points = geometry
        .points
        .iter()
        .map(|point| (point.id.as_str(), point.position().get()))
        .collect::<HashMap<_, _>>();
    geometry
        .vertices
        .iter()
        .filter_map(|vertex| {
            Some((
                vertex.id.as_str(),
                (
                    *points.get(vertex.point.as_str())?,
                    vertex.tolerance.map(PositiveLength::get),
                ),
            ))
        })
        .collect()
}

/// The ranges of the edges of `ir` that state none, or `None` where the
/// vertices of no such edge fix one.
///
/// A closed edge states its range where it is a full turn of a circle or an
/// ellipse from a vertex that is not at the angle 0, or from the foot of a
/// vertex that lies beyond the edge's allowance from the curve. Any other
/// closed edge runs over the
/// [closed traversal](SolvedCurveGeometry::closed_traversal_range) with no
/// range. The rest of this text is about the open edges.
///
/// The vertices invert within the edge's coincidence allowance, the bound
/// validation checks the edge's ends against: the edge's, the vertex's own,
/// and the cache-fit tolerance of the curve's construction. A vertex
/// farther from its carrier than its own allowance is raised to that
/// distance. On a curve other than a line, conic or point, each end also
/// inverts from the other end's seed. Where a self-crossing curve passes a
/// vertex on two arcs, the edge takes the shortest range the writer can state
/// between a witness of each end that passes no other witness of its
/// vertices. The two ends of a closed curve's domain are one place. An arc of
/// a circle or an ellipse runs forward from the start vertex and starts within
/// the first turn, and an edge on a periodic NURBS curve can run across the
/// seam. A placed curve is a curve of the kind it places. An edge
/// that runs against its line, or against an aperiodic NURBS curve, is
/// written with its ends exchanged, where `names_edge_uses` states that no
/// use curve or native record fixes the edge's direction. A line or conic
/// carrier that a vertex lies beyond the edge's allowance from is ranged
/// between the vertices' feet on it. Any other edge keeps no range.
///
/// # Errors
///
/// Returns a resource-limit error where curve evaluation exhausts a ceiling
/// of the session `ctx`.
pub fn unstated_edge_ranges(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    names_edge_uses: impl Fn(&Edge) -> bool,
) -> Result<Option<EdgeRangePlan>, CodecError> {
    let linear = ir.tolerances.linear;
    let geometry = &ir.geometry;
    let unstated = geometry
        .edges
        .iter()
        .enumerate()
        .filter(|(_, edge)| {
            edge.param_range().is_none() && edge.curve().is_some() && edge.ends.is_some()
        })
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    if unstated.is_empty() {
        return Ok(None);
    }
    let index = crate::index::ModelIndex::new_model_only(ir);
    let mut vertices = vertex_positions(geometry);
    let curves = geometry
        .curves
        .iter()
        .map(|curve| (curve.id.as_str(), curve))
        .collect::<HashMap<_, _>>();
    let mut tolerant = HashMap::<&VertexId, f64>::new();
    // Raising a vertex tolerance can change an edge's allowance, but never
    // its carrier or endpoint positions. Bound each cache to four probes.
    let mut inversions = vec![Vec::new(); unstated.len()];
    let (stated, exchanged, off_curve, assumed_arcs) = loop {
        let mut stated = Vec::new();
        let mut exchanged = HashSet::new();
        let mut off_curve = Vec::new();
        let mut assumed_arcs = Vec::new();
        let mut raised_any = false;
        for (&edge_index, cache) in unstated.iter().zip(&mut inversions) {
            let edge = &geometry.edges[edge_index];
            let (Some(curve), Some(ends)) = (edge.curve(), edge.ends.as_ref()) else {
                continue;
            };
            let (Some(&(start, start_tolerance)), Some(&(end, end_tolerance)), Some(carrier)) = (
                vertices.get(ends.start.as_str()),
                vertices.get(ends.end.as_str()),
                curves.get(curve.as_str()),
            ) else {
                continue;
            };
            let construction = index
                .procedural_curves_for_curve(curve.as_str(), StandardIndex)
                .and_then(|constructions| constructions.last());
            let fit = construction
                .and_then(|construction| construction.cache_fit_tolerance())
                .map(FitTolerance::get);
            let trimmed = construction.is_some_and(|construction| {
                matches!(
                    construction.definition(),
                    ProceduralCurveDefinition::Subset(_)
                )
            });
            let edge_tolerance = edge.tolerance.map(PositiveLength::get);
            let allowance = binding_allowance(
                linear,
                &[edge_tolerance, start_tolerance, end_tolerance, fit],
            );
            // On a bounded curve the start inverts from the domain's start
            // and the end from its end, the ends validation checks an
            // unranged edge at: on a curve shorter than the allowance, or
            // closed, the end would otherwise invert to the start's parameter.
            let domain = crate::eval::edge_range::bounded_domain(carrier);
            let mut invert =
                |point: Point3, seed: f64, tolerance: f64| -> Result<Option<f64>, CodecError> {
                    let key = (
                        [point.x, point.y, point.z].map(f64::to_bits),
                        seed.to_bits(),
                        tolerance.to_bits(),
                    );
                    if let Some((_, value)) = cache.iter().find(|(saved, _)| *saved == key) {
                        return Ok(*value);
                    }
                    let value =
                        crate::eval::model_curve_parameter_near_point_in_index_with_tolerance(
                            ctx, &index, curve, point, seed, tolerance,
                        )?
                        .map(crate::scalar::FiniteReal::get);
                    if cache.len() == 4 {
                        cache.clear();
                    }
                    cache.push((key, value));
                    Ok(value)
                };
            let mut parameters = |tolerance| -> Result<Option<[f64; 2]>, CodecError> {
                let Some(first) = invert(start, domain.map_or(0.0, |[low, _]| low), tolerance)?
                else {
                    return Ok(None);
                };
                Ok(
                    invert(end, domain.map_or(first, |[_, high]| high), tolerance)?
                        .map(|last| [first, last]),
                )
            };
            let point_at = |parameter| -> Result<Option<Point3>, CodecError> {
                match crate::eval::model_curve_point_by_id(
                    EvaluationAdmission::Write(ctx),
                    &index,
                    curve,
                    parameter,
                ) {
                    Ok(foot) => Ok(Some(foot.get())),
                    Err(EvaluationFailure::ResourceLimit(limit)) => {
                        Err(CodecError::ResourceLimit(limit))
                    }
                    Err(
                        EvaluationFailure::NoValue
                        | EvaluationFailure::NonFinite(_)
                        | EvaluationFailure::WorkExhausted,
                    ) => Ok(None),
                }
            };
            let gap = |point: Point3, parameter| -> Result<Option<f64>, CodecError> {
                Ok(point_at(parameter)?.map(|foot| foot.distance(point)))
            };
            let mut solved = carrier.geometry.solved();
            let period = solved.and_then(SolvedCurveGeometry::period);
            while let Some(SolvedCurveGeometry::Transformed(placed)) = solved {
                solved = Some(placed.basis());
            }
            let line = matches!(solved, Some(SolvedCurveGeometry::Line(_)));
            let aperiodic_nurbs =
                matches!(solved, Some(SolvedCurveGeometry::Nurbs(nurbs)) if !nurbs.periodic());
            let conic = matches!(
                solved,
                Some(SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_))
            );
            let freeform = !matches!(
                solved,
                Some(
                    SolvedCurveGeometry::Line(_)
                        | SolvedCurveGeometry::Circle(_)
                        | SolvedCurveGeometry::Ellipse(_)
                        | SolvedCurveGeometry::Parabola(_)
                        | SolvedCurveGeometry::Hyperbola(_)
                        | SolvedCurveGeometry::Degenerate(_)
                )
            );
            if ends.start == ends.end {
                if !conic || trimmed || domain.is_some() {
                    continue;
                }
                let within = invert(start, 0.0, allowance)?;
                let angle = match within {
                    Some(_) => within,
                    None => invert(start, 0.0, f64::MAX)?,
                };
                let Some(turn) = angle.and_then(|angle| {
                    let seam = EPS_EDGE_RANGES_SEAM_ANGLE;
                    forward_range([angle; 2], IncreasingParameterInterval::TURN, seam)
                }) else {
                    continue;
                };
                if within.is_some() && turn[0] == 0.0 {
                    continue;
                }
                if let Ok(carrier) = EdgeCarrier::new(Some(curve.clone()), Some(turn)) {
                    stated.push((edge_index, carrier));
                    if within.is_none() {
                        if let Some(distance) = gap(start, turn[0])? {
                            off_curve.push((edge.id.clone(), vec![(ends.start.clone(), distance)]));
                        }
                    }
                }
                continue;
            }
            let (within, [mut first, mut last]) = match parameters(allowance)? {
                Some(range) => (true, range),
                None if line || conic => match parameters(f64::MAX)? {
                    Some(range) => (false, range),
                    None => continue,
                },
                None => continue,
            };
            let mut assumed = None;
            if freeform {
                // A freeform curve can pass a point on two arcs, and the
                // seed picks the witness: each end inverts from the other
                // end's seed as well. On a closed curve, periodic or not,
                // the witnesses split the loop into two arcs, and the
                // closure's two witnesses bound a short one across it.
                let bounds = period
                    .map(IncreasingParameterInterval::endpoints)
                    .or(domain);
                let mut other_place = |point: Point3,
                                       seed: f64,
                                       witness: f64|
                 -> Result<Option<f64>, CodecError> {
                    let near = |parameter| -> Result<bool, CodecError> {
                        Ok(gap(point, parameter)?.is_some_and(|distance| distance <= allowance))
                    };
                    let Some(other) = invert(point, seed, allowance)? else {
                        return Ok(None);
                    };
                    let middle = 0.5 * witness + 0.5 * other;
                    if near(middle)? {
                        return Ok(None);
                    }
                    let Some([low, high]) = bounds else {
                        return Ok(Some(other));
                    };
                    let Some(closure) = point_at(low)? else {
                        return Ok(Some(other));
                    };
                    if !gap(closure, high)?.is_some_and(|distance| distance <= allowance) {
                        return Ok(Some(other));
                    }
                    let half = 0.5 * (high - low);
                    let opposite = if middle + half <= high {
                        middle + half
                    } else {
                        middle - half
                    };
                    Ok((!near(opposite)?).then_some(other))
                };
                let starts = [
                    Some(first),
                    other_place(start, domain.map_or(last, |[_, high]| high), first)?,
                ];
                let finishes = [
                    Some(last),
                    other_place(end, domain.map_or(0.0, |[low, _]| low), last)?,
                ];
                if starts[1].is_some() || finishes[1].is_some() {
                    let reversible = aperiodic_nurbs && !names_edge_uses(edge);
                    let witnesses = starts.iter().chain(&finishes).flatten();
                    let Some(arc) = starts
                        .iter()
                        .flatten()
                        .flat_map(|&from| finishes.iter().flatten().map(move |&to| [from, to]))
                        .filter(|&[from, to]| {
                            let (low, high) = (from.min(to), from.max(to));
                            low < high
                                && (from < to || reversible)
                                && !witnesses
                                    .clone()
                                    .any(|&witness| low < witness && witness < high)
                        })
                        .min_by(|a, b| (a[1] - a[0]).abs().total_cmp(&(b[1] - b[0]).abs()))
                    else {
                        continue;
                    };
                    [first, last] = arc;
                    assumed = Some((edge.id.clone(), [first, last]));
                }
            }
            let reach = [
                (&ends.start, start, start_tolerance, first),
                (&ends.end, end, end_tolerance, last),
            ];
            let mut range = [first, last];
            if let Some(period) = period.filter(|_| conic || (last < first && !trimmed)) {
                let Some(arc) = forward_range(range, period, 0.0) else {
                    continue;
                };
                range = arc;
            }
            let exchange = (line || aperiodic_nurbs) && last < first;
            if exchange {
                if names_edge_uses(edge) {
                    continue;
                }
                range = [last, first];
            }
            if range[1] <= range[0] {
                continue;
            }
            let Ok(carrier) = EdgeCarrier::new(Some(curve.clone()), Some(range)) else {
                continue;
            };
            let mut off = Vec::new();
            for (vertex, point, own, parameter) in reach {
                let Some(distance) = gap(point, parameter)? else {
                    continue;
                };
                if !within && distance > allowance {
                    off.push((vertex.clone(), distance));
                } else if within
                    && distance > binding_allowance(linear, &[edge_tolerance, own, fit])
                {
                    let raised = tolerant.entry(vertex).or_insert(distance);
                    if distance > *raised {
                        *raised = distance;
                    }
                    if own.is_none_or(|current| distance > current) {
                        if let Some((_, entry)) = vertices.get_mut(vertex.as_str()) {
                            *entry = Some(distance);
                            raised_any = true;
                        }
                    }
                }
            }
            if !off.is_empty() {
                off_curve.push((edge.id.clone(), off));
            }
            if exchange {
                exchanged.insert(edge.id.clone());
            }
            assumed_arcs.extend(assumed);
            stated.push((edge_index, carrier));
        }
        if !raised_any {
            break (stated, exchanged, off_curve, assumed_arcs);
        }
    };
    if stated.is_empty() {
        return Ok(None);
    }
    let widened = tolerant
        .into_iter()
        .filter_map(|(vertex, distance)| Some((vertex.clone(), PositiveLength::new(distance)?)))
        .collect();
    Ok(Some(EdgeRangePlan {
        stated,
        exchanged,
        widened,
        off_curve,
        assumed_arcs,
    }))
}

#[cfg(test)]
mod tests;
