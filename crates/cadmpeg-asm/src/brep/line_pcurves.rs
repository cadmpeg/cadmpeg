// SPDX-License-Identifier: Apache-2.0
//! Give a use of a straight pcurve the interval its tolerant coedge states,
//! past the knot span where the interval leaves it.
//!
//! A one-span, non-rational, non-periodic pcurve of degree 1 is a line: its two
//! poles give its point at every parameter. The pass runs on the emitted graph,
//! where the face surface and the edge vertices of each use are at hand. One
//! pcurve record can serve several coedges, so the pass decides every use before
//! it changes a carrier, and the carrier then spans all of them.
//!
//! The pass charges no loss. The interval is the one the record states and the
//! line is the one the pcurve stores, so nothing is assumed, approximated or
//! left out, as with the choice between the two signs of an edge interval.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::decode::{pcurve_uv, surface_point};
use cadmpeg_ir::eval::end_order::EndOrder;
use cadmpeg_ir::eval::EvaluationFailure;
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::CoedgeId;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::Sense;
use cadmpeg_ir::units::{binding_allowance, COINCIDENCE_TOLERANCE};

use super::{AsmBrep, FastMap};

/// Round-off by which two parameters count as one.
const EPS_KNOT_SPAN: f64 = 1.0e-9;
/// Share of the largest coordinate that binary64 evaluation can leave on a
/// position: 2^-44, as the document checks take it.
const EVALUATION_ROUNDING: f64 = 5.684_341_886_080_802e-14;

/// A tolerant coedge whose stated pcurve interval can replace its held one.
struct Candidate {
    coedge: usize,
    pcurve: usize,
    /// The stated values with the wrapper sign, in coedge order.
    stated: [f64; 2],
    /// The interval the use holds.
    held: [f64; 2],
    /// Whether the stated interval leaves the knot span.
    outside: bool,
}

/// Restate the line pcurves of the tolerant coedges in `stated`. Each entry
/// holds a coedge and the interval its record states, in coedge order.
/// `resabs` is the stream's distance tolerance in centimetres.
///
/// A use changes only when the line at its stated interval, negated under a
/// reversed wrapper, meets the edge vertices through the face surface in one
/// order, and the interval the use already holds meets them in neither. A
/// stated interval inside the knot span changes the use alone; this is how a
/// carrier written over a longer span reads back. A carrier that a use without a
/// range shares keeps its span, because that use takes the whole domain.
///
/// The two vertex tests bound the allowance formula of the document checks from
/// the side that keeps the decoded use: the held interval gets at least the
/// allowance of that formula, and the stated interval at most. The checks also
/// try other candidate intervals for a use, which this pass does not.
pub(super) fn restate_line_pcurves(
    ctx: &DecodeContext<'_>,
    out: &mut AsmBrep,
    stated: &[(CoedgeId, [f64; 2])],
    resabs: Option<f64>,
) -> Result<(), CodecError> {
    let candidates = candidates(out, stated);
    if candidates.is_empty() {
        return Ok(());
    }
    let Some(floor) = PositiveLength::new(COINCIDENCE_TOLERANCE) else {
        return Ok(());
    };
    let linear = resabs
        .and_then(|value| PositiveLength::new(value * 10.0))
        .filter(|linear| linear.get() > COINCIDENCE_TOLERANCE)
        .unwrap_or(floor);
    let mut accepted = BTreeMap::new();
    let mut spans: BTreeMap<usize, [f64; 2]> = BTreeMap::new();
    {
        let loops: FastMap<&str, _> = out.loops.iter().map(|lp| (lp.id.as_str(), lp)).collect();
        let faces: FastMap<&str, _> = out.faces.iter().map(|f| (f.id.as_str(), f)).collect();
        let surfaces: FastMap<&str, _> = out.surfaces.iter().map(|s| (s.id.as_str(), s)).collect();
        let edges: FastMap<&str, _> = out.edges.iter().map(|e| (e.id.as_str(), e)).collect();
        let vertices: FastMap<&str, _> = out.vertices.iter().map(|v| (v.id.as_str(), v)).collect();
        let points: FastMap<&str, _> = out.points.iter().map(|p| (p.id.as_str(), p)).collect();

        for candidate in candidates {
            let coedge = &out.coedges[candidate.coedge];
            let pcurve = &out.pcurves[candidate.pcurve];
            let Some(face) = loops
                .get(coedge.owner_loop.as_str())
                .and_then(|lp| faces.get(lp.face.as_str()))
            else {
                continue;
            };
            let Some(surface) = surfaces
                .get(face.surface.as_str())
                .filter(|surface| surface.geometry.procedural_construction().is_none())
            else {
                continue;
            };
            let Some(edge) = edges.get(coedge.edge.as_str()) else {
                continue;
            };
            let Some(ends) = &edge.ends else {
                continue;
            };
            let [start, end] = match coedge.sense {
                Sense::Forward => [&ends.start, &ends.end],
                Sense::Reversed => [&ends.end, &ends.start],
            };
            let (Some(start), Some(end)) =
                (vertices.get(start.as_str()), vertices.get(end.as_str()))
            else {
                continue;
            };
            let (Some(start_point), Some(end_point)) = (
                points.get(start.point.as_str()),
                points.get(end.point.as_str()),
            ) else {
                continue;
            };
            let topology = [
                edge.tolerance.map(PositiveLength::get),
                start.tolerance.map(PositiveLength::get),
                end.tolerance.map(PositiveLength::get),
                face.tolerance.map(PositiveLength::get),
            ];
            let pcurve_fit = pcurve.fit_tolerance().map(FitTolerance::get);
            let surface_fit = match surface.geometry.solved() {
                Some(SolvedSurfaceGeometry::Nurbs(surface)) => {
                    surface.cache_fit_tolerance().map(FitTolerance::get)
                }
                _ => None,
            };
            let bound = |linear| {
                binding_allowance(
                    linear,
                    &[
                        topology[0],
                        topology[1],
                        topology[2],
                        topology[3],
                        pcurve_fit,
                    ],
                )
            };
            // The checks take the larger of the binding allowance and the
            // tolerance in force plus the fits and the evaluation rounding. The
            // binding allowance covers the tolerance in force, so the sum of the
            // three is never below either.
            let fits = pcurve_fit.unwrap_or(0.0) + surface_fit.unwrap_or(0.0);
            let held_base = bound(linear) + fits;
            let stated_base = bound(floor);
            let start = start_point.position().get();
            let end = end_point.position().get();
            let image = |parameter: f64| -> Result<Option<Point3>, CodecError> {
                let uv = match pcurve_uv(ctx, &pcurve.geometry, parameter) {
                    Ok(uv) => uv.get(),
                    Err(EvaluationFailure::ResourceLimit(limit)) => {
                        return Err(CodecError::ResourceLimit(limit))
                    }
                    Err(_) => return Ok(None),
                };
                match surface_point(ctx, &surface.geometry, uv.u, uv.v) {
                    Ok(point) => Ok(Some(point.get())),
                    Err(EvaluationFailure::ResourceLimit(limit)) => {
                        Err(CodecError::ResourceLimit(limit))
                    }
                    Err(_) => Ok(None),
                }
            };
            // The orders in which the images at `range` meet the vertices of the
            // coedge.
            let order = |range: [f64; 2],
                         base: f64,
                         rounding: f64|
             -> Result<Option<EndOrder>, CodecError> {
                let (Some(a), Some(b)) = (image(range[0])?, image(range[1])?) else {
                    return Ok(None);
                };
                let meets = |image: Point3, vertex: Point3| {
                    let magnitude = [image.x, image.y, image.z, vertex.x, vertex.y, vertex.z]
                        .into_iter()
                        .fold(0.0_f64, |largest, value| largest.max(value.abs()));
                    Point3::distance(image, vertex) <= base + rounding * magnitude
                };
                Ok(EndOrder::of(
                    meets(a, start) && meets(b, end),
                    meets(a, end) && meets(b, start),
                ))
            };
            if order(candidate.held, held_base, EVALUATION_ROUNDING)?.is_some() {
                continue;
            }
            // The stated values, ordered by the vertex each one reaches. Where
            // both orders meet, as on a closed edge, the direction is unknown.
            let [first, last] = candidate.stated;
            let range = match order(candidate.stated, stated_base, 0.0)?.and_then(EndOrder::sense) {
                Some(Sense::Forward) => [first, last],
                Some(Sense::Reversed) => [last, first],
                None => continue,
            };
            accepted.insert(candidate.coedge, range);
            if !candidate.outside {
                continue;
            }
            let Some(line) = line_of(pcurve) else {
                continue;
            };
            let span = spans
                .entry(candidate.pcurve)
                .or_insert([line.first, line.last]);
            *span = [
                span[0].min(range[0]).min(range[1]),
                span[1].max(range[0]).max(range[1]),
            ];
        }
    }
    for (coedge, range) in accepted {
        let range = DirectedParameterRange::new(range).map_err(CodecError::malformed)?;
        if let Some(use_) = out.coedges[coedge].pcurves.first_mut() {
            use_.parameter_range = Some(range);
        }
    }
    for (pcurve, [low, high]) in spans {
        let Some(line) = line_of(&out.pcurves[pcurve]) else {
            continue;
        };
        let PcurveGeometry::Nurbs { nurbs } = &mut out.pcurves[pcurve].geometry else {
            continue;
        };
        *nurbs = PcurveNurbs::from_lanes(
            1,
            vec![low, low, high, high],
            vec![line.at(low), line.at(high)],
            None,
            false,
        )
        .map_err(CodecError::malformed)?;
    }
    Ok(())
}

/// The stated uses that can change. This reads only coedges and pcurves, so a
/// graph without such a use builds no further index.
fn candidates(out: &AsmBrep, stated: &[(CoedgeId, [f64; 2])]) -> Vec<Candidate> {
    if stated.is_empty() {
        return Vec::new();
    }
    let coedges: FastMap<&str, usize> = out
        .coedges
        .iter()
        .enumerate()
        .map(|(index, coedge)| (coedge.id.as_str(), index))
        .collect();
    let pcurves: FastMap<&str, usize> = out
        .pcurves
        .iter()
        .enumerate()
        .map(|(index, pcurve)| (pcurve.id.as_str(), index))
        .collect();
    let mut candidates: Vec<Candidate> = stated
        .iter()
        .filter_map(|(id, interval)| {
            let coedge = *coedges.get(id.as_str())?;
            let [use_] = out.coedges[coedge].pcurves.as_slice() else {
                return None;
            };
            let pcurve = *pcurves.get(use_.pcurve.as_str())?;
            let held = use_.parameter_range?.endpoints();
            let line = line_of(&out.pcurves[pcurve])?;
            let sign = if out.pcurves[pcurve].wrapper_reversed()? {
                -1.0
            } else {
                1.0
            };
            let [first, last] = interval.map(|value| sign * value);
            let outside = !(line.holds(first) && line.holds(last));
            (first != last && (outside || !same_values([first, last], held))).then_some(Candidate {
                coedge,
                pcurve,
                stated: [first, last],
                held,
                outside,
            })
        })
        .collect();
    if candidates.is_empty() {
        return candidates;
    }
    // A use without a range takes the whole domain of its carrier.
    let whole_domain: BTreeSet<usize> = out
        .coedges
        .iter()
        .flat_map(|coedge| &coedge.pcurves)
        .filter(|use_| use_.parameter_range.is_none())
        .filter_map(|use_| pcurves.get(use_.pcurve.as_str()).copied())
        .collect();
    candidates.retain(|candidate| !candidate.outside || !whole_domain.contains(&candidate.pcurve));
    candidates
}

/// Whether two intervals hold the same two values, in either order.
fn same_values(left: [f64; 2], right: [f64; 2]) -> bool {
    let ordered = |[a, b]: [f64; 2]| [a.min(b), a.max(b)];
    ordered(left)
        .into_iter()
        .zip(ordered(right))
        .all(|(a, b)| (a - b).abs() <= EPS_KNOT_SPAN * a.abs().max(1.0))
}

fn line_of(pcurve: &Pcurve) -> Option<Line> {
    match &pcurve.geometry {
        PcurveGeometry::Nurbs { nurbs } => Line::of(nurbs),
        _ => None,
    }
}

/// The two knots and poles of a straight pcurve.
struct Line {
    first: f64,
    last: f64,
    start: Point2,
    end: Point2,
}

impl Line {
    fn of(nurbs: &PcurveNurbs) -> Option<Self> {
        if nurbs.degree() != 1 || nurbs.weights().is_some() || nurbs.periodic() {
            return None;
        }
        let [start, end] = <[_; 2]>::try_from(nurbs.control_points()).ok()?;
        let first = *nurbs.knots().get(1)?;
        let last = *nurbs.knots().get(2)?;
        (first < last).then_some(Self {
            first,
            last,
            start: start.get(),
            end: end.get(),
        })
    }

    fn holds(&self, parameter: f64) -> bool {
        cadmpeg_ir::math::parameter_in_domain(parameter, [self.first, self.last], EPS_KNOT_SPAN)
    }

    fn at(&self, parameter: f64) -> Point2 {
        let fraction = (parameter - self.first) / (self.last - self.first);
        Point2::new(
            self.start.u + fraction * (self.end.u - self.start.u),
            self.start.v + fraction * (self.end.v - self.start.v),
        )
    }
}

#[cfg(test)]
mod tests;
