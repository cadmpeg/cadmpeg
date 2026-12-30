// SPDX-License-Identifier: Apache-2.0
//! The side of an open chain of sketch curves that a thin wall's Side1
//! takes (§3.1).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::TAU;

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::options::WallSide;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::segment::{counterclockwise_sweep, PlanarSegment};
use cadmpeg_ir::scalar::FinitePoint2;

const JOIN_TOLERANCE: f64 = 1e-9;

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

fn joins(a: Point2, b: Point2) -> bool {
    (a.u - b.u).hypot(a.v - b.v) <= JOIN_TOLERANCE
}

pub(in crate::design_v11) fn wall_sides(curves: &[&PlanarCurve]) -> Option<[WallSide; 2]> {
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

pub(in crate::design_v11) fn is_open(curves: &[&PlanarCurve]) -> Option<bool> {
    let mut rest = curves
        .iter()
        .map(|curve| Some(curve.ends()?.map(FinitePoint2::get)))
        .collect::<Option<Vec<_>>>()?;
    if rest.iter().any(|[start, end]| joins(*start, *end)) {
        return Some(false);
    }
    let ends = rest.concat();
    let mut alone = 0_usize;
    for end in &ends {
        match ends.iter().filter(|other| joins(**other, *end)).count() {
            1 => alone = alone.checked_add(1)?,
            2 => {}
            _ => return Some(false),
        }
    }
    if alone != 2 {
        return Some(false);
    }
    let Some([mut low, mut high]) = rest.pop() else {
        return Some(false);
    };
    while let Some(at) = rest
        .iter()
        .position(|ends| ends.iter().any(|end| joins(*end, low) || joins(*end, high)))
    {
        let [start, end] = rest.swap_remove(at);
        if joins(start, high) {
            high = end;
        } else if joins(end, high) {
            high = start;
        } else if joins(start, low) {
            low = end;
        } else {
            low = start;
        }
    }
    Some(rest.is_empty())
}

#[cfg(test)]
mod tests;
