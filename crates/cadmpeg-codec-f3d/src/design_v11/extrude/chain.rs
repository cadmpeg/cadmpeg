// SPDX-License-Identifier: Apache-2.0
//! The side of an open chain of sketch curves that a thin wall's Side1
//! takes (§3.1).

use std::f64::consts::TAU;

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::options::WallSide;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::units::FinitePoint2;

const JOIN_TOLERANCE: f64 = 1e-9;

const ZERO_AREA_TOLERANCE: f64 = 1e-12;

struct Piece {
    start: Point2,
    end: Point2,
    /// Twice the signed area that the curve sweeps about the sketch origin,
    /// the integral of `u dv - v du` from its start to its end.
    swept: f64,
    length: f64,
}

fn piece(curve: &PlanarCurve) -> Option<Piece> {
    let [start, end] = curve.ends()?.map(FinitePoint2::get);
    let (swept, length) = match curve {
        PlanarCurve::Line { .. } => (
            start.u * end.v - end.u * start.v,
            (end.u - start.u).hypot(end.v - start.v),
        ),
        PlanarCurve::Arc {
            center,
            radius,
            start: from,
            end: to,
        } => {
            let radius = radius.get();
            let mut sweep = (to.get() - from.get()).rem_euclid(TAU);
            if sweep == 0.0 {
                sweep = TAU;
            }
            (
                radius * radius * sweep + center.u * (end.v - start.v)
                    - center.v * (end.u - start.u),
                radius * sweep,
            )
        }
        _ => return None,
    };
    Some(Piece {
        start,
        end,
        swept,
        length,
    })
}

fn joins(a: Point2, b: Point2) -> bool {
    (a.u - b.u).hypot(a.v - b.v) <= JOIN_TOLERANCE
}

pub(super) fn wall_sides(curves: &[&PlanarCurve]) -> Option<[WallSide; 2]> {
    let mut pieces = curves.iter().map(|curve| piece(curve));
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
    swept += end.u * start.v - start.u * end.v;
    Some(if swept < -2.0 * ZERO_AREA_TOLERANCE * length * length {
        [WallSide::Right, WallSide::Left]
    } else {
        [WallSide::Left, WallSide::Right]
    })
}

#[cfg(test)]
mod tests;
