// SPDX-License-Identifier: Apache-2.0
//! The side of an open chain of sketch curves that a thin wall's Side1
//! takes (§3.1).

use std::f64::consts::TAU;

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::options::WallSide;
use cadmpeg_ir::math::planar::segment::{counterclockwise_sweep, PlanarSegment};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::units::FinitePoint2;

/// The distance in sketch units within which two solved curve ends join.
const JOIN_TOLERANCE: f64 = 1e-9;

/// The signed area, relative to the squared chain length, at or below which
/// a chain closed by its chord bounds no area.
const ZERO_AREA_TOLERANCE: f64 = 1e-12;

/// One curve of a chain in its own sense.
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
        swept: segment.doubled_area(Point2::new(0.0, 0.0)),
        length,
    })
}

fn joins(a: Point2, b: Point2) -> bool {
    (a.u - b.u).hypot(a.v - b.v) <= JOIN_TOLERANCE
}

/// The sides of the chain `curves` that wall locations Side1 and Side2
/// take, or `None` when the curves do not form one open chain of lines and
/// circular arcs that runs from the first curve's start along its own sense.
///
/// The chain runs in pick order. Each later curve joins the previous one at
/// its start or at its end, and runs in its own sense or against it. The
/// chain, closed by the chord from its last end back to its first start,
/// bounds a signed area. Side1 is on the left of the chain and Side2 on its
/// right where that area is zero or positive, and the reverse where it is
/// negative.
pub(in crate::design_v11) fn wall_sides(curves: &[&PlanarCurve]) -> Option<[WallSide; 2]> {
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

/// Whether `curves` form one open chain in any order and in any sense. `None`
/// where a curve is no line and no circular arc.
pub(in crate::design_v11) fn is_open(curves: &[&PlanarCurve]) -> Option<bool> {
    let mut rest = curves
        .iter()
        .map(|curve| piece(curve).map(|piece| [piece.start, piece.end]))
        .collect::<Option<Vec<_>>>()?;
    if rest.iter().any(|[start, end]| joins(*start, *end)) {
        return Some(false);
    }
    // One or two ends meet at each point, and one end lies alone at two points.
    let ends = rest.concat();
    let mut alone = 0;
    for end in &ends {
        match ends.iter().filter(|other| joins(**other, *end)).count() {
            1 => alone += 1,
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
