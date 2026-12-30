// SPDX-License-Identifier: Apache-2.0
//! The side of an open chain of sketch curves that a thin wall's Side1
//! takes (§3.1).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::TAU;

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::options::WallSide;
use cadmpeg_ir::design::regions::chains::{chains, Chain};
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::segment::{counterclockwise_sweep, PlanarSegment};
use cadmpeg_ir::scalar::FinitePoint2;

const ZERO_AREA_TOLERANCE: f64 = 1e-12;

struct Piece {
    start: Point2,
    end: Point2,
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
        start,
        end,
        swept: segment.doubled_area(about),
        length,
    })
}

/// The side that Side1 and Side2 take on `curves`, listed in pick order and
/// joined where their ends lie within `tolerance` millimetres.
pub(in crate::design_v11) fn wall_sides(
    curves: &[&PlanarCurve],
    tolerance: f64,
) -> Option<[WallSide; 2]> {
    let joins = |a: Point2, b: Point2| (a.u - b.u).hypot(a.v - b.v) <= tolerance;
    let first_curve = curves.first()?;
    let about = first_curve.ends()?[0].get();
    let mut pieces = curves.iter().map(|curve| piece(curve, about));
    let first = pieces.next()??;
    let (start, mut end) = (first.start, first.end);
    let (mut swept, mut length) = (first.swept, first.length);
    for piece in pieces {
        let piece = piece?;
        match (joins(piece.start, end), joins(piece.end, end)) {
            (true, false) => {
                swept += piece.swept;
                end = piece.end;
            }
            (false, true) => {
                swept -= piece.swept;
                end = piece.start;
            }
            _ => return None,
        }
        length += piece.length;
    }
    if joins(start, end) {
        return None;
    }
    Some(if swept < -2.0 * ZERO_AREA_TOLERANCE * length * length {
        [WallSide::Right, WallSide::Left]
    } else {
        [WallSide::Left, WallSide::Right]
    })
}

/// Whether `curves` are one chain with two free ends, in any order and sense.
pub(in crate::design_v11) fn is_open(curves: &[&PlanarCurve], tolerance: f64) -> Option<bool> {
    let ends = curves
        .iter()
        .map(|curve| Some(curve.ends()?.map(FinitePoint2::get)))
        .collect::<Option<Vec<_>>>()?;
    let joints = PointGrid::<_, 2>::of(tolerance, ends.into_iter().flatten()).joints();
    let ends = joints.as_chunks::<2>().0;
    Some(matches!(chains(ends)[..], [Chain::Open(_)]))
}

#[cfg(test)]
mod tests;
