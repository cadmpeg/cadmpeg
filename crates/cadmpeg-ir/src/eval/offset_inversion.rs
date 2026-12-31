// SPDX-License-Identifier: Apache-2.0
//! The parameter of a point on an oriented planar offset.
//!
//! The offset is searched itself. A place near the point on the source tells
//! nothing certain: the angle or the nearest place of an offset point on its
//! source is not the parameter that the offset gives it.

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_core::CodecError;

use super::admission::EvaluationAdmission;
use super::approximation::distinct_knots;
use super::edge_range::seed_domain;
use super::foot::{curve_foot, FootAxis, FootJet, FootSearch};
use super::{
    direct_curve_parameter_near_point, finite_or_refusal, inverse_affine_point,
    model_curve_differential_by_id, model_curve_point_by_id, polyline_samples, scaled_tolerance,
    MODEL_CURVE_PARAMETER_SEARCH_MAX_NEWTON_ITERATIONS,
};
use crate::geometry::curve_offsets::PlaneOffset;
use crate::geometry::SolvedCurveGeometry;
use crate::ids::CurveId;
use crate::index::{ModelIndex, StandardIndex};
use crate::math::portable::Portable;
use crate::math::{Point3, Vector3};
use crate::scalar::{FinitePoint3, FiniteVector3};
use crate::scalar::{FiniteReal, NonNegativeLength};

/// Samples of the offset between two breaks of its source.
const SAMPLES_PER_SPAN: usize = 16;
/// Spans of a source that states a bounded range and no solved form, and of a
/// period or an arc of a conic.
const EVEN_SPANS: usize = 8;
/// Step of a difference quotient, as a share of the search interval.
const DIFFERENCE: f64 = 1.0e-7;

/// The parameter nearest `seed` where the curve `curve`, which `offset`
/// states, comes as near to `point` as anywhere and within `tolerance`. `None`
/// where the search meets no such place.
pub(super) fn offset_parameter_near_point(
    ctx: &DecodeContext<'_>,
    index: &ModelIndex<'_>,
    curve: &CurveId,
    offset: PlaneOffset<'_>,
    point: Point3,
    seed: FiniteReal,
    tolerance: NonNegativeLength,
) -> Result<Option<FiniteReal>, CodecError> {
    let Some(source) = index.curves(offset.source.as_str(), StandardIndex) else {
        return Ok(None);
    };
    let constructed = index
        .procedural_curves_for_curve(offset.source.as_str(), StandardIndex)
        .is_some_and(|constructions| !constructions.is_empty());
    let solved = source.geometry.solved().filter(|_| !constructed);
    if let Some(form) = solved.and_then(|source| offset.solve(source)) {
        return Ok(direct_curve_parameter_near_point(
            ctx, &form, point, seed, tolerance,
        )?);
    }
    let distance_at = |parameter: f64| -> Result<Option<f64>, ResourceLimit> {
        let at = finite_or_refusal(model_curve_point_by_id(
            EvaluationAdmission::Decode(ctx),
            index,
            curve,
            parameter,
        ))?;
        Ok(at.map(|at| at.distance(point)))
    };
    let breaks = match solved {
        Some(source) => {
            // The nearest place is no farther than the one at the seed.
            let within =
                distance_at(seed.get())?.map_or(tolerance.get(), |gap| gap.min(tolerance.get()));
            NonNegativeLength::new((within + offset.distance.abs()).min(f64::MAX))
                .and_then(|reach| breaks_near(source, point, reach, seed.get()))
        }
        None => seed_domain(index, source).map(|domain| {
            let mut breaks = evenly(domain);
            if let Some(cache) = source.geometry.solved() {
                breaks.extend(distinct_knots(cache));
            }
            breaks.retain(|value| (domain[0]..=domain[1]).contains(value));
            breaks.sort_by(f64::total_cmp);
            breaks
        }),
    };
    let Some(breaks) = breaks else {
        return Ok(None);
    };
    let mut samples = Vec::new();
    for span in breaks.windows(2).filter(|span| span[0] < span[1]) {
        for step in 0..SAMPLES_PER_SPAN {
            samples.push(between(span, step, SAMPLES_PER_SPAN));
        }
    }
    samples.extend(breaks.last());
    let mut placed = Vec::with_capacity(samples.len());
    for parameter in samples {
        let at = finite_or_refusal(model_curve_point_by_id(
            EvaluationAdmission::Decode(ctx),
            index,
            curve,
            parameter,
        ))?;
        if let Some(at) = at {
            placed.push((parameter, at.get(), at.distance(point)));
        }
    }
    let mut feet: Vec<(FiniteReal, f64)> = Vec::new();
    for (slot, &(parameter, at, distance)) in placed.iter().enumerate() {
        let before = slot.checked_sub(1).map(|slot| placed[slot]);
        let after = placed.get(slot + 1).copied();
        let beside = [before, after].into_iter().flatten();
        let lowest = beside.clone().all(|(.., other)| distance <= other);
        let passed = beside.map(|(_, other, _)| other.distance(at)).sum::<f64>() >= distance;
        if !lowest && !passed {
            continue;
        }
        let bracket = [
            before.map_or(parameter, |(parameter, ..)| parameter),
            after.map_or(parameter, |(parameter, ..)| parameter),
        ];
        let Some(parameter) = FiniteReal::new(parameter) else {
            continue;
        };
        let search = FootSearch {
            axes: [FootAxis::between(bracket)],
            steps: MODEL_CURVE_PARAMETER_SEARCH_MAX_NEWTON_ITERATIONS,
            trials: MODEL_CURVE_PARAMETER_SEARCH_MAX_NEWTON_ITERATIONS,
            reach: 0.0,
        };
        let foot = curve_foot(&search, point, parameter, |parameter| {
            jet(ctx, index, curve, parameter.get(), bracket)
        })?;
        feet.extend(
            foot.filter(|foot| foot.distance <= tolerance.get())
                .map(|foot| (foot.parameters[0], foot.distance)),
        );
    }
    let nearest = feet
        .iter()
        .map(|&(_, distance)| distance)
        .fold(f64::INFINITY, f64::min);
    let slack = index.ir().tolerances.linear.get();
    Ok(feet
        .into_iter()
        .filter(|&(_, distance)| distance <= nearest + slack)
        .map(|(parameter, _)| parameter)
        .min_by(|a, b| {
            let away = |parameter: &FiniteReal| (parameter.get() - seed.get()).abs();
            away(a).total_cmp(&away(b))
        }))
}

/// The offset at `parameter`. Where its own tangent needs a second derivative
/// that the source does not have, a difference quotient within `bracket`
/// stands for it.
fn jet(
    ctx: &DecodeContext<'_>,
    index: &ModelIndex<'_>,
    curve: &CurveId,
    parameter: f64,
    bracket: [f64; 2],
) -> Result<Option<FootJet<1>>, ResourceLimit> {
    let admission = EvaluationAdmission::Decode(ctx);
    let Some(at) = finite_or_refusal(model_curve_differential_by_id(
        admission, index, curve, parameter,
    ))?
    else {
        return Ok(None);
    };
    let tangent = match finite_or_refusal(at.tangent)? {
        Some(tangent) => Some(tangent),
        None => {
            let step = (bracket[1] - bracket[0]) * DIFFERENCE;
            let ends = [
                (parameter - step).max(bracket[0]),
                (parameter + step).min(bracket[1]),
            ];
            let mut points: [Option<FinitePoint3>; 2] = [None; 2];
            for (point, end) in points.iter_mut().zip(ends) {
                *point = finite_or_refusal(model_curve_point_by_id(admission, index, curve, end))?;
            }
            let [before, after] = points;
            before.zip(after).and_then(|(before, after)| {
                let along: Vector3 = after.get().vector_from(before.get());
                FiniteVector3::new(along.scale(1.0 / (ends[1] - ends[0])))
            })
        }
    };
    Ok(Some(FootJet {
        partials: tangent.map(|tangent| [tangent]),
        ..FootJet::new(at.point)
    }))
}

fn between(span: &[f64], step: usize, steps: usize) -> f64 {
    let share = cadmpeg_core::convert::f64_from_index(step).unwrap_or(0.0)
        / cadmpeg_core::convert::f64_from_index(steps).unwrap_or(1.0);
    span[0] * (1.0 - share) + span[1] * share
}

fn evenly(ends: [f64; 2]) -> Vec<f64> {
    (0..=EVEN_SPANS)
        .map(|step| between(&ends, step, EVEN_SPANS))
        .collect()
}

/// The parameters that bound the pieces of `source` which can come within
/// `reach` of `point`, in order. The turn of a closed conic is the one about
/// `seed`. The place along a line fixes its parameter, and the ordinate of an open conic
/// along its transverse axis fixes that of the conic, so `reach` bounds both. `None` for a curve without a parameter
/// interval to search.
fn breaks_near(
    source: &SolvedCurveGeometry,
    point: Point3,
    reach: NonNegativeLength,
    seed: f64,
) -> Option<Vec<f64>> {
    match source {
        SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_) => {
            let half = std::f64::consts::PI;
            Some(evenly([seed - half, seed + half]))
        }
        SolvedCurveGeometry::Line(line) => {
            let along = point
                .vector_from(line.origin().get())
                .dot(*line.direction().as_raw());
            Some(evenly([along - reach.get(), along + reach.get()]))
        }
        SolvedCurveGeometry::Parabola(parabola) => {
            let frame = parabola.frame();
            let across = frame.axis().as_raw().cross(*frame.reference().as_raw());
            let ordinate = point.vector_from(parabola.vertex().get()).dot(across);
            let width = 2.0 * parabola.focal_distance().magnitude().get();
            Some(evenly(
                [ordinate - reach.get(), ordinate + reach.get()].map(|end| end / width),
            ))
        }
        SolvedCurveGeometry::Hyperbola(hyperbola) => {
            let frame = hyperbola.frame();
            let across = frame.axis().as_raw().cross(*frame.reference().as_raw());
            let ordinate = point.vector_from(hyperbola.center().get()).dot(across);
            let minor = hyperbola.minor_radius().get();
            Some(evenly(
                [ordinate - reach.get(), ordinate + reach.get()]
                    .map(|end| (end / minor).portable_asinh()),
            ))
        }
        SolvedCurveGeometry::Nurbs(curve) => {
            let [low, high] =
                crate::geometry::nurbs::nurbs_curve_parameter_domain(curve)?.endpoints();
            let mut breaks = distinct_knots(source);
            breaks.retain(|knot| (low..=high).contains(knot));
            Some(breaks)
        }
        SolvedCurveGeometry::Polyline(polyline) => Some(
            polyline_samples(polyline)?
                .parameters
                .iter()
                .map(|parameter| parameter.get())
                .collect(),
        ),
        SolvedCurveGeometry::Transformed(placed) => {
            let (point, scale) = inverse_affine_point(*placed.transform(), point)?;
            breaks_near(placed.basis(), point, scaled_tolerance(reach, scale)?, seed)
        }
        SolvedCurveGeometry::Degenerate(_)
        | SolvedCurveGeometry::Composite { .. }
        | SolvedCurveGeometry::Unknown { .. } => None,
    }
}

#[cfg(test)]
mod tests;
