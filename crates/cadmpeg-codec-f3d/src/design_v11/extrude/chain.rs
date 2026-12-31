// SPDX-License-Identifier: Apache-2.0
//! The side of an open chain of sketch curves that a thin wall's Side1
//! takes (§3.1).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::TAU;

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::options::WallSide;
use cadmpeg_ir::design::regions::chains::{chains, turn, Chain};
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::segment::{counterclockwise_sweep, PlanarSegment};
use cadmpeg_ir::scalar::FinitePoint2;

const ZERO_AREA_TOLERANCE: f64 = 1e-12;

struct Piece {
    /// Twice the signed area that the curve sweeps about the start of the
    /// chain, the integral of `(u - u0) dv - (v - v0) du`.
    swept: f64,
    length: f64,
}

fn piece(curve: &PlanarCurve, about: Point2) -> Option<Piece> {
    let [start, end] = curve.ends()?.map(FinitePoint2::get);
    let (segment, length) = match curve {
        PlanarCurve::Line { .. } => (
            PlanarSegment::Line { start, end },
            (end.u - start.u).hypot(end.v - start.v),
        ),
        PlanarCurve::Arc {
            center,
            radius,
            start: from,
            end: to,
        } => {
            let mut sweep = counterclockwise_sweep(from.get(), to.get());
            if sweep == 0.0 {
                sweep = TAU;
            }
            let segment = PlanarSegment::Arc {
                center: center.get(),
                radius: *radius,
                start_angle: from.get(),
                end_angle: from.get() + sweep,
            };
            (segment, radius.get() * sweep)
        }
        _ => return None,
    };
    Some(Piece {
        swept: segment.doubled_area(about),
        length,
    })
}

/// The side that Side1 and Side2 take on `curves`, listed in pick order: one
/// open chain, joined where their ends lie within `tolerance` millimetres, that
/// the first curve begins and runs along. No other chain states a side.
pub(in crate::design_v11) fn wall_sides(
    curves: &[&PlanarCurve],
    tolerance: f64,
) -> Option<[WallSide; 2]> {
    let mut parts = parts(curves, tolerance)?;
    let (Some(Chain::Open(mut links)), true) = (parts.pop(), parts.is_empty()) else {
        return None;
    };
    if links.iter().any(|link| link.curve == 0 && link.reversed) {
        turn(&mut links);
    }
    links.first().filter(|link| link.curve == 0)?;
    let about = curves.first()?.ends()?[0].get();
    let (mut swept, mut length) = (0.0, 0.0);
    for link in links {
        let piece = piece(curves[link.curve], about)?;
        swept += if link.reversed {
            -piece.swept
        } else {
            piece.swept
        };
        length += piece.length;
    }
    Some(if swept < -2.0 * ZERO_AREA_TOLERANCE * length * length {
        [WallSide::Right, WallSide::Left]
    } else {
        [WallSide::Left, WallSide::Right]
    })
}

/// Whether `curves` are one chain with two free ends, in any order and sense.
pub(in crate::design_v11) fn is_open(curves: &[&PlanarCurve], tolerance: f64) -> Option<bool> {
    Some(matches!(parts(curves, tolerance)?[..], [Chain::Open(_)]))
}

/// The connected parts of `curves`, whose ends join within `tolerance`.
fn parts(curves: &[&PlanarCurve], tolerance: f64) -> Option<Vec<Chain>> {
    let ends = curves
        .iter()
        .map(|curve| Some(curve.ends()?.map(FinitePoint2::get)))
        .collect::<Option<Vec<_>>>()?;
    let joints = PointGrid::<_, 2>::of(tolerance, ends.into_iter().flatten()).joints();
    Some(chains(joints.as_chunks::<2>().0))
}

#[cfg(test)]
mod tests;
