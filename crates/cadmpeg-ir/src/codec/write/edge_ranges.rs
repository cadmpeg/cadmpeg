// SPDX-License-Identifier: Apache-2.0
//! Parameter ranges a writer states for edges that state none.
//!
//! A target that writes an edge over a range of its curve (F3D, IGES, 3DM, USD)
//! writes an edge with no stated range over the range its vertices fix on its
//! curve. [`unstated_edge_ranges`] finds that range and
//! [`EdgeRangePlan::apply`] states it; the writer charges the plan's report
//! entries in its own loss vocabulary. [`state_edge_ranges`] does all of it for
//! a writer that changes nothing else in the plan.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::record_invalid;
use crate::document::{CadIr, Topology};
use crate::eval::admission::EvaluationAdmission;
use crate::eval::edge_range::{
    forward_arc, forward_range, is_full_turn, model_curve_period, seam_allowance, seed_domain,
    whole_range,
};
use crate::eval::EvaluationFailure;
use crate::geometry::legacy_cache::FitTolerance;
use crate::geometry::SolvedCurveGeometry;
use crate::ids::{EdgeId, VertexId};
use crate::index::{ModelIndex, StandardIndex};
use crate::math::Point3;
use crate::report::loss::LossNote;
use crate::scalar::PositiveLength;
use crate::schema::EntityKind;
use crate::topology::{Edge, EdgeCarrier, EdgeEnds, IncreasingParameterInterval};
use crate::units::binding_allowance;

/// The ranges [`unstated_edge_ranges`] states, and what a writer reports for them.
#[derive(Debug, Clone, Default)]
pub struct EdgeRangePlan {
    stated: Vec<(usize, EdgeCarrier)>,
    exchanged: HashSet<EdgeId>,
    /// Each vertex whose tolerance is raised to its distance from the end of
    /// an edge's curve, with the raised tolerance.
    pub widened: BTreeMap<VertexId, PositiveLength>,
    /// Each edge on a line or a conic ranged from the feet of its vertices on the
    /// curve, with each vertex that lies beyond the edge's allowance from the
    /// curve and that distance. The output's validation finds the vertex off
    /// its curve.
    pub off_curve: Vec<(EdgeId, Vec<(VertexId, f64)>)>,
    /// Each edge whose vertices bound two arcs of its curve, with the range of
    /// the shortest arc the writer can state that passes neither vertex between
    /// its ends.
    pub assumed_arcs: Vec<(EdgeId, [f64; 2])>,
}

impl EdgeRangePlan {
    /// States each planned range in `ir`, the document the plan was made
    /// from: the edge takes its range, an edge that runs against its curve has
    /// its ends exchanged and its coedges' senses reversed, and each widened
    /// vertex takes its raised tolerance.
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
                    "its curve joins its vertices on two arcs; the edge runs from \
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

/// How a writer reports what stating the edge ranges changed.
pub struct EdgeRangeNotes {
    /// The entry of a vertex whose tolerance was raised.
    pub widened: fn(String) -> LossNote,
    /// The entry of an edge whose arc was chosen.
    pub assumed: fn(String) -> LossNote,
}

/// `ir` with a range stated for each edge whose curve and vertices fix one
/// (CADIR §3.4), for a writer that stores the range each edge's curve runs
/// over. `losses` receives the report entries of the plan, which `notes` makes.
/// `unit` follows each distance, with its leading space.
///
/// # Errors
///
/// As [`unstated_edge_ranges`].
pub fn state_edge_ranges<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    names_edge_uses: impl Fn(&Edge) -> bool,
    unit: &str,
    notes: &EdgeRangeNotes,
    losses: &mut Vec<LossNote>,
) -> Result<Cow<'ir, CadIr>, CodecError> {
    let index = ModelIndex::new_model_only(ir);
    let Some(plan) = unstated_edge_ranges(ctx, &index, &ir.geometry, names_edge_uses)? else {
        return Ok(Cow::Borrowed(ir));
    };
    losses.extend(
        plan.widened_texts(unit)
            .map(|(vertex, text)| (notes.widened)(format!("vertex {vertex}: {text}"))),
    );
    losses.extend(
        plan.assumed_arc_texts()
            .map(|(edge, text)| (notes.assumed)(format!("edge {edge}: {text}"))),
    );
    losses.extend(plan.off_curve_loss(unit));
    let mut ranged = ir.clone();
    plan.apply(&mut ranged);
    Ok(Cow::Owned(ranged))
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

/// The ranges of the edges of `geometry` that state none, or `None` where the
/// vertices of no such edge fix one.
///
/// `index` is the model whose curves the edges lie on. `geometry` is the
/// topology of that model or a part of it, which can leave out the
/// constructions of its curves: a trimmed curve is known by its construction.
/// A writer that restates a trimmed curve plans the ranges first.
///
/// A closed edge is the [whole](whole_range) of a curve whose two ends lie
/// within the edge's allowance of the vertex. On a circle or an ellipse that
/// is not trimmed it is one full turn from its vertex, or from the foot of a
/// vertex beyond the allowance. Any other closed edge, and one on a point,
/// keeps no range. The rest of this text is about the open edges.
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
/// seam. A trimmed curve does not repeat: an edge on it stays within the trim.
/// A placed curve is a curve of the kind it places. An edge that runs against
/// a curve that does not repeat is written with its ends exchanged, where
/// `names_edge_uses` states that no use curve or native record fixes the
/// edge's direction; on a closed curve the arc across the closure joins the
/// vertices as well. An edge on a line or a conic with a vertex beyond the
/// edge's allowance runs between the vertices' feet on it. Any other edge keeps
/// no range.
///
/// # Errors
///
/// Returns a resource-limit error where curve evaluation exhausts a ceiling
/// of the session `ctx`.
pub fn unstated_edge_ranges(
    ctx: &DecodeContext<'_>,
    index: &ModelIndex<'_>,
    geometry: &Topology,
    names_edge_uses: impl Fn(&Edge) -> bool,
) -> Result<Option<EdgeRangePlan>, CodecError> {
    let linear = index.ir().tolerances.linear;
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
    let mut vertices = vertex_positions(geometry);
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
                index.curves(curve.as_str(), StandardIndex),
            ) else {
                continue;
            };
            let construction = index
                .procedural_curves_for_curve(curve.as_str(), StandardIndex)
                .and_then(|constructions| constructions.last());
            let fit = construction
                .and_then(|construction| construction.cache_fit_tolerance())
                .map(FitTolerance::get);
            let edge_tolerance = edge.tolerance.map(PositiveLength::get);
            let allowance = binding_allowance(
                linear,
                &[edge_tolerance, start_tolerance, end_tolerance, fit],
            );
            // On a bounded curve the start inverts from the domain's start
            // and the end from its end, the ends validation checks an
            // unranged edge at: on a curve shorter than the allowance, or
            // closed, the end would otherwise invert to the start's parameter.
            let domain = seed_domain(index, carrier);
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
                            ctx, index, curve, point, seed, tolerance,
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
                    index,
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
            let solved = carrier.geometry.solved().map(SolvedCurveGeometry::unplaced);
            let period = model_curve_period(index, curve);
            // A curve with neither a solved form nor a domain can repeat unseen.
            let one_way = period.is_none() && (solved.is_some() || domain.is_some());
            let conic = matches!(
                solved,
                Some(SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_))
            );
            let single_point = matches!(solved, Some(SolvedCurveGeometry::Degenerate(_)));
            let analytic = conic
                || matches!(
                    solved,
                    Some(
                        SolvedCurveGeometry::Line(_)
                            | SolvedCurveGeometry::Parabola(_)
                            | SolvedCurveGeometry::Hyperbola(_)
                    )
                );
            let near = |point: Point3, parameter| -> Result<bool, CodecError> {
                Ok(gap(point, parameter)?.is_some_and(|distance| distance <= allowance))
            };
            if ends.start == ends.end {
                let turns = conic
                    && period.is_some()
                    && domain.is_none_or(|[low, high]| is_full_turn(high - low));
                let whole = if single_point || (turns && domain.is_none()) {
                    None
                } else {
                    whole_range(index, carrier)
                };
                let range = match whole {
                    Some([low, high]) if near(start, low)? && near(start, high)? => whole,
                    _ if turns => {
                        let angle = match invert(start, 0.0, allowance)? {
                            Some(angle) => Some(angle),
                            None => invert(start, 0.0, f64::MAX)?,
                        };
                        angle.and_then(|angle| forward_arc([angle; 2]))
                    }
                    _ => None,
                };
                let Some(range) = range else {
                    continue;
                };
                if let Ok(carrier) = EdgeCarrier::new(Some(curve.clone()), Some(range)) {
                    stated.push((edge_index, carrier));
                    if let Some(distance) = gap(start, range[0])?.filter(|gap| *gap > allowance) {
                        off_curve.push((edge.id.clone(), vec![(ends.start.clone(), distance)]));
                    }
                }
                continue;
            }
            let (within, [mut first, mut last]) = match parameters(allowance)? {
                Some(range) => (true, range),
                None if analytic => match parameters(f64::MAX)? {
                    Some(range) => (false, range),
                    None => continue,
                },
                None => continue,
            };
            // Whether the curve ends where it starts over an interval.
            let closes = |[low, high]: [f64; 2]| -> Result<bool, CodecError> {
                match point_at(low)? {
                    Some(closure) => near(closure, high),
                    None => Ok(false),
                }
            };
            let mut assumed = None;
            if !analytic && !single_point {
                // A freeform curve can pass a point on two arcs, and the
                // seed picks the witness: each end inverts from the other
                // end's seed as well. On a closed curve, periodic or not,
                // the witnesses split the loop into two arcs, and the
                // closure's two witnesses bound a short one across it.
                let bounds = period
                    .map(IncreasingParameterInterval::endpoints)
                    .or(domain);
                let mut other_place =
                    |point: Point3, seed: f64, witness: f64| -> Result<Option<f64>, CodecError> {
                        let Some(other) = invert(point, seed, allowance)? else {
                            return Ok(None);
                        };
                        let middle = 0.5 * witness + 0.5 * other;
                        if near(point, middle)? {
                            return Ok(None);
                        }
                        let Some([low, high]) = bounds else {
                            return Ok(Some(other));
                        };
                        if !closes([low, high])? {
                            return Ok(Some(other));
                        }
                        let half = 0.5 * (high - low);
                        let opposite = if middle + half <= high {
                            middle + half
                        } else {
                            middle - half
                        };
                        Ok((!near(point, opposite)?).then_some(other))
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
                    let reversible = one_way && !names_edge_uses(edge);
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
            if let Some(period) = period.filter(|_| conic || last < first) {
                let Some(arc) = forward_range(range, period, seam_allowance(period)) else {
                    continue;
                };
                range = arc;
            }
            let exchange = one_way && last < first;
            if exchange {
                if names_edge_uses(edge) {
                    continue;
                }
                range = [last, first];
                // Across the closure the curve runs from the start to the end.
                if let (None, Some(whole)) = (&assumed, whole_range(index, carrier)) {
                    if closes(whole)? {
                        assumed = Some((edge.id.clone(), [first, last]));
                    }
                }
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
