// SPDX-License-Identifier: Apache-2.0
//! Evaluation of an `SP_CURVE` support: a surface carrier, a swept or spun
//! construction, or an offset of a surface carrier (spec §7.5, §7.6).
//!
//! The support data types live in [`crate::xt::emitted::carrier`]. This module
//! evaluates a support through the shared [`crate::xt::emitted::evaluate`]
//! admission and the IR length scale.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point2, Point3};

use crate::xt::emitted::carrier::Support;
use crate::xt::emitted::evaluate;

pub(crate) fn support_point(
    ctx: &DecodeContext<'_>,
    support: Support<'_>,
    pcurve: &PcurveGeometry,
    t: f64,
) -> Result<Option<Point3>, CodecError> {
    match support {
        Support::Surface(surface) => point_at(ctx, surface, pcurve, t),
        Support::LinearSweep {
            directrix,
            direction,
        } => {
            let Some(uv) = evaluate::pcurve_uv(ctx, pcurve, t)? else {
                return Ok(None);
            };
            let uv = uv.get();
            let Some(u) = on_directrix(directrix, uv.u) else {
                return Ok(None);
            };
            let foot = cadmpeg_ir::eval::finite_or_refusal(
                cadmpeg_ir::eval::decode::curve_point_solved(ctx, directrix, u),
            )?;
            Ok(foot
                .map(|foot| foot.get().translated(direction, uv.v))
                .filter(Point3::is_finite))
        }
    }
}

/// Rounding of a parameter at an end of a knot domain, as a share of its width.
const DOMAIN_ROUNDING: f64 = 1.0e-9;

/// `u` on `directrix`. A B-spline that is not periodic has no section point past
/// its ends, where the polynomials of its end spans would go on.
fn on_directrix(directrix: &SolvedCurveGeometry, u: f64) -> Option<f64> {
    let SolvedCurveGeometry::Nurbs(nurbs) = directrix else {
        return Some(u);
    };
    if nurbs.periodic() {
        return Some(u);
    }
    let [low, high] = cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs)?.endpoints();
    let inside = u.clamp(low, high);
    ((u - inside).abs() <= DOMAIN_ROUNDING * (high - low)).then_some(inside)
}

pub(crate) fn support_resolves(
    ctx: &DecodeContext<'_>,
    support: Support<'_>,
    pcurve: &PcurveGeometry,
    low: f64,
    high: f64,
) -> Result<bool, CodecError> {
    match support {
        Support::Surface(surface) => crosses_one_knot_line(ctx, surface, pcurve, low, high),
        Support::LinearSweep { directrix, .. } => {
            let SolvedCurveGeometry::Nurbs(nurbs) = directrix else {
                return Ok(true);
            };
            let at = uv_at_ends_and_middle(ctx, pcurve, low, high)?;
            let turn = nurbs
                .periodic()
                .then(|| cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs))
                .flatten()
                .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints);
            Ok(at.is_none_or(|at| {
                let u = at.map(|uv| uv.u);
                match turn {
                    Some(turn) => within_two_pieces_of_turns(nurbs.knots(), turn, u),
                    None => within_two_pieces(nurbs.knots(), u),
                }
            }))
        }
    }
}

/// The count of distinct `knots` above `after` and up to `upto`, where 2 stands
/// for any larger count. The knots do not decrease.
fn knots_passed(knots: &[f64], after: f64, upto: f64) -> usize {
    let from = knots.partition_point(|knot| *knot <= after);
    let to = knots.partition_point(|knot| *knot <= upto);
    match knots.get(from..to) {
        Some([]) => 0,
        Some([first, .., last]) if first != last => 2,
        Some(_) => 1,
        None => 2,
    }
}

pub(crate) fn point_at(
    ctx: &DecodeContext<'_>,
    surface: &SurfaceGeometry,
    pcurve: &PcurveGeometry,
    t: f64,
) -> Result<Option<Point3>, CodecError> {
    let Some(uv) = evaluate::pcurve_uv(ctx, pcurve, t)? else {
        return Ok(None);
    };
    let uv = uv.get();
    let point = match surface {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
            evaluate::nurbs_surface_point(ctx, nurbs, uv.u, uv.v)?
        }
        _ => evaluate::surface_point(ctx, surface, uv.u, uv.v)?,
    };
    Ok(point.map(cadmpeg_ir::scalar::FinitePoint3::get))
}

/// Whether `pcurve` over `[low, high]` crosses at most one knot line of a
/// B-surface in each direction (spec §7.6).
pub(crate) fn crosses_one_knot_line(
    ctx: &DecodeContext<'_>,
    surface: &SurfaceGeometry,
    pcurve: &PcurveGeometry,
    low: f64,
    high: f64,
) -> Result<bool, CodecError> {
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) = surface else {
        return Ok(true);
    };
    let at = uv_at_ends_and_middle(ctx, pcurve, low, high)?;
    Ok(at.is_none_or(|at| {
        within_two_pieces(nurbs.u_knots(), at.map(|uv| uv.u))
            && within_two_pieces(nurbs.v_knots(), at.map(|uv| uv.v))
    }))
}

/// The points of `pcurve` at both ends and the middle of `[low, high]`.
fn uv_at_ends_and_middle(
    ctx: &DecodeContext<'_>,
    pcurve: &PcurveGeometry,
    low: f64,
    high: f64,
) -> Result<Option<[Point2; 3]>, CodecError> {
    let mut at = [Point2::new(0.0, 0.0); 3];
    for (slot, t) in at.iter_mut().zip([low, 0.5 * (low + high), high]) {
        let Some(uv) = evaluate::pcurve_uv(ctx, pcurve, t)? else {
            return Ok(None);
        };
        *slot = uv.get();
    }
    Ok(Some(at))
}

/// [`within_two_pieces`] of `values` on a periodic curve, whose `knots` come
/// again after each turn of its domain `[low, high]`.
fn within_two_pieces_of_turns(knots: &[f64], [low, high]: [f64; 2], values: [f64; 3]) -> bool {
    let turn = |value: f64| ((value - low) / (high - low)).floor();
    let [least, most] = ends(values);
    let [first, last] = [turn(least), turn(most)];
    let [least, most] = [least - first * (high - low), most - last * (high - low)];
    if first == last {
        return knots_passed(knots, least, most) <= 1;
    }
    last - first <= 1.0 && knots_passed(knots, least, high) + knots_passed(knots, low, most) <= 1
}

/// Whether the values lie in one piece between `knots` or in two adjacent ones.
fn within_two_pieces(knots: &[f64], values: [f64; 3]) -> bool {
    let [least, most] = ends(values);
    knots_passed(knots, least, most) <= 1
}

fn ends(values: [f64; 3]) -> [f64; 2] {
    [
        values.into_iter().fold(f64::INFINITY, f64::min),
        values.into_iter().fold(f64::NEG_INFINITY, f64::max),
    ]
}

#[cfg(test)]
mod tests;
