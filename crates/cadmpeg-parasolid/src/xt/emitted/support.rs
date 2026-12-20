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
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point2, Point3};

use crate::xt::emitted::carrier::Support;
use crate::xt::emitted::evaluate;

/// The model-space point of `pcurve` at `t` on `support`.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
pub(crate) fn support_point(
    ctx: &DecodeContext<'_>,
    support: Support<'_>,
    pcurve: &PcurveGeometry,
    t: f64,
) -> Result<Option<Point3>, CodecError> {
    match support {
        Support::Surface(surface) => point_at(ctx, surface, pcurve, t),
    }
}

/// Whether a fit's span from `low` to `high` on `support` is short enough for
/// its samples to judge it.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
pub(crate) fn support_resolves(
    ctx: &DecodeContext<'_>,
    support: Support<'_>,
    pcurve: &PcurveGeometry,
    low: f64,
    high: f64,
) -> Result<bool, CodecError> {
    match support {
        Support::Surface(surface) => crosses_one_knot_line(ctx, surface, pcurve, low, high),
    }
}

/// The count of distinct knots at or below `value`: the piece it is in.
fn distinct_knots_at_or_below(knots: &[f64], value: f64) -> usize {
    let mut pieces = 0_usize;
    let mut previous = None;
    for knot in knots {
        if previous != Some(*knot) && *knot <= value {
            pieces += 1;
        }
        previous = Some(*knot);
    }
    pieces
}

/// The model-space point of `pcurve` at `t` on `surface`.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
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
        // A B-surface support is evaluated directly, for its point alone.
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
            evaluate::nurbs_surface_point(ctx, nurbs, uv.u, uv.v)?
        }
        _ => evaluate::surface_point(ctx, surface, uv.u, uv.v)?,
    };
    Ok(point.map(cadmpeg_ir::units::FinitePoint3::get))
}

/// Whether `pcurve` over `[low, high]` crosses at most one knot line of a
/// B-surface in each direction (spec §7.6).
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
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
    let mut at = [Point2::new(0.0, 0.0); 3];
    for (slot, t) in at.iter_mut().zip([low, 0.5 * (low + high), high]) {
        let Some(uv) = evaluate::pcurve_uv(ctx, pcurve, t)? else {
            return Ok(true);
        };
        *slot = uv.get();
    }
    // The count of distinct knots at or below a parameter is its piece.
    let piece = distinct_knots_at_or_below;
    let within_two = |pieces: [usize; 3]| {
        let most = pieces.iter().max().copied().map_or(0, |most| most);
        let least = pieces.iter().min().copied().map_or(0, |least| least);
        most - least <= 1
    };
    Ok(
        within_two([0, 1, 2].map(|i| piece(nurbs.u_knots(), at[i].u)))
            && within_two([0, 1, 2].map(|i| piece(nurbs.v_knots(), at[i].v))),
    )
}

#[cfg(test)]
mod tests;
