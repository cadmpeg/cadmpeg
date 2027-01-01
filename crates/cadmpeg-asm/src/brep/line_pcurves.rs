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

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::decode::{pcurve_uv, surface_point};
use cadmpeg_ir::eval::end_order::EndOrder;
use cadmpeg_ir::eval::EvaluationFailure;
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::{CoedgeId, PcurveId};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::Sense;
use cadmpeg_ir::units::{binding_allowance, COINCIDENCE_TOLERANCE};

use super::AsmBrep;
use crate::fast_hash::{FastMap, FastSet};

pub(super) const EPS_KNOT_SPAN: f64 = 1.0e-9;
/// Share of the largest coordinate that binary64 evaluation can leave on a
/// position: 2^-44, as the document checks take it.
pub(super) const EVALUATION_ROUNDING: f64 = 5.684_341_886_080_802e-14;

struct Candidate {
    coedge: usize,
    pcurve: usize,
    stated: [f64; 2],
    held: [f64; 2],
    outside: bool,
}

pub(super) fn eval_pcurve_on_surface(
    ctx: &DecodeContext<'_>,
    pcurve: &PcurveGeometry,
    surface: &cadmpeg_ir::geometry::SurfaceGeometry,
    parameter: f64,
) -> Result<Option<Point3>, CodecError> {
    let uv = match pcurve_uv(ctx, pcurve, parameter) {
        Ok(uv) => uv.get(),
        Err(EvaluationFailure::ResourceLimit(limit)) => {
            return Err(CodecError::ResourceLimit(limit))
        }
        Err(_) => return Ok(None),
    };
    match surface_point(ctx, surface, uv.u, uv.v) {
        Ok(point) => Ok(Some(point.get())),
        Err(EvaluationFailure::ResourceLimit(limit)) => Err(CodecError::ResourceLimit(limit)),
        Err(_) => Ok(None),
    }
}

pub(super) fn verify_restated_pcurve_range(
    ctx: &DecodeContext<'_>,
    pcurve: &PcurveGeometry,
    surface: &cadmpeg_ir::geometry::SurfaceGeometry,
    (start, end): (Point3, Point3),
    (held, held_base): ([f64; 2], f64),
    (stated, stated_base): ([f64; 2], f64),
) -> Result<Option<[f64; 2]>, CodecError> {
    let order =
        |range: [f64; 2], base: f64, rounding: f64| -> Result<Option<EndOrder>, CodecError> {
            let (Some(a), Some(b)) = (
                eval_pcurve_on_surface(ctx, pcurve, surface, range[0])?,
                eval_pcurve_on_surface(ctx, pcurve, surface, range[1])?,
            ) else {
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
    if order(held, held_base, EVALUATION_ROUNDING)?.is_some() {
        return Ok(None);
    }
    let [first, last] = stated;
    Ok(
        match order(stated, stated_base, 0.0)?.and_then(EndOrder::sense) {
            Some(Sense::Forward) => Some([first, last]),
            Some(Sense::Reversed) => Some([last, first]),
            None => None,
        },
    )
}

/// Extend each line pcurve whose stated interval passes its knot span, and
/// return the pcurves that it extends.
pub(super) fn restate_line_pcurves(
    ctx: &DecodeContext<'_>,
    out: &mut AsmBrep,
    stated: &[(CoedgeId, [f64; 2])],
    resabs: Option<PositiveLength>,
) -> Result<FastSet<PcurveId>, CodecError> {
    let mut extended = FastSet::default();
    let candidates = candidates(out, stated);
    if candidates.is_empty() {
        return Ok(extended);
    }
    let Some(floor) = PositiveLength::new(COINCIDENCE_TOLERANCE) else {
        return Ok(extended);
    };
    let linear = resabs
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
            let (start, end) = ends.along(coedge.sense);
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
            let fits = pcurve_fit.unwrap_or(0.0) + surface_fit.unwrap_or(0.0);
            let held_base = bound(linear) + fits;
            let stated_base = bound(floor);
            let start = start_point.position().get();
            let end = end_point.position().get();
            let Some(range) = verify_restated_pcurve_range(
                ctx,
                &pcurve.geometry,
                &surface.geometry,
                (start, end),
                (candidate.held, held_base),
                (candidate.stated, stated_base),
            )?
            else {
                continue;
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
        extended.insert(out.pcurves[pcurve].id.clone());
    }
    Ok(extended)
}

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

pub(super) fn same_values(left: [f64; 2], right: [f64; 2]) -> bool {
    let ordered = |[a, b]: [f64; 2]| [a.min(b), a.max(b)];
    ordered(left)
        .into_iter()
        .zip(ordered(right))
        .all(|(a, b)| (a - b).abs() <= EPS_KNOT_SPAN * a.abs().max(1.0))
}

pub(super) fn line_of(pcurve: &Pcurve) -> Option<Line> {
    match &pcurve.geometry {
        PcurveGeometry::Nurbs { nurbs } => Line::of(nurbs),
        _ => None,
    }
}

pub(crate) struct Line {
    pub(crate) first: f64,
    pub(crate) last: f64,
    start: Point2,
    end: Point2,
}

impl Line {
    pub(crate) fn of(nurbs: &PcurveNurbs) -> Option<Self> {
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

    pub(crate) fn holds(&self, parameter: f64) -> bool {
        cadmpeg_ir::scalar::parameter_in_domain(parameter, [self.first, self.last], EPS_KNOT_SPAN)
    }

    pub(crate) fn at(&self, parameter: f64) -> Point2 {
        let fraction = (parameter - self.first) / (self.last - self.first);
        Point2::new(
            self.start.u + fraction * (self.end.u - self.start.u),
            self.start.v + fraction * (self.end.v - self.start.v),
        )
    }
}

#[cfg(test)]
mod tests;
