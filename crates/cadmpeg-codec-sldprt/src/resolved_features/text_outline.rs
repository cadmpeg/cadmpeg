// SPDX-License-Identifier: Apache-2.0
//! The curves of a sketch text's stored glyph outline (§2.3).

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::units::FinitePoint2;

use crate::carchive::reader::WalkedText;

/// The segment kind of a line between two points.
const LINE: u32 = 1;

/// The segment kind of a natural cubic spline through its points.
const SPLINE: u32 = 2;

/// The curves of each closed loop of `text`'s outline, in stored order, its
/// points moved to their character and mapped by `project`. `None` for a text
/// that is not on a path, whose outline has no known placement, and where the
/// record leaves a loop's owner, plane, closure or curve open. `walked` holds
/// the texts of the same stream: a character format holds the glyphs of one
/// content, so a format that texts of different content share states no
/// outline for them.
pub(super) fn curves(
    text: &WalkedText,
    walked: &[WalkedText],
    project: &dyn Fn([f64; 2]) -> Option<Point2>,
) -> Option<Vec<Vec<PlanarCurve>>> {
    if !text.on_path {
        return None;
    }
    let outline = text.outline.as_ref();
    let shared = |other: &WalkedText| match (&text.format, &other.format) {
        (Some(own), Some(format)) => own.at == format.at,
        _ => false,
    };
    if outline.loop_segment_counts.is_empty()
        || outline.closed_loop_count()? != outline.loop_segment_counts.len()
        || walked
            .iter()
            .any(|other| other.content != text.content && shared(other))
    {
        return None;
    }
    let mut segments = outline
        .segment_kinds
        .iter()
        .zip(&outline.segment_point_counts);
    let mut points = outline.points.as_slice();
    let mut loop_counts = outline.loop_segment_counts.iter();
    let mut loops = Vec::new();
    for character in &text.characters {
        for _ in 0..character.loops {
            let mut curves = Vec::new();
            for _ in 0..*loop_counts.next()? {
                let (&kind, &count) = segments.next()?;
                let (own, rest) = points.split_at_checked(usize::try_from(count).ok()?)?;
                points = rest;
                let [left, down, height] = character.position;
                let placed = own
                    .iter()
                    .map(|&[x, y, z]| {
                        if z != 0.0 || height != 0.0 {
                            return None;
                        }
                        project([left + x, down + y])
                    })
                    .collect::<Option<Vec<_>>>()?;
                curves.push(match (kind, placed.as_slice()) {
                    (LINE, &[start, end]) if start != end => PlanarCurve::Line {
                        start: FinitePoint2::new(start)?,
                        end: FinitePoint2::new(end)?,
                    },
                    (SPLINE, [_, _, _, ..]) => PlanarCurve::Nurbs(natural_spline(&placed)?),
                    _ => return None,
                });
            }
            loops.push(curves);
        }
    }
    loop_counts.next().is_none().then_some(loops)
}

/// The cubic spline through `points` with zero second derivative at both
/// ends, whose knots are the chord lengths from the first point. `None` for
/// fewer than three points or two equal neighbors.
fn natural_spline(points: &[Point2]) -> Option<PcurveNurbs> {
    let spans = points
        .windows(2)
        .map(|pair| {
            let chord = (pair[1].u - pair[0].u).hypot(pair[1].v - pair[0].v);
            (chord > 0.0).then_some(chord)
        })
        .collect::<Option<Vec<_>>>()?;
    if spans.len() < 2 {
        return None;
    }
    let slopes = natural_slopes(points, &spans);
    let last = points.len() - 1;
    // The Bezier points of span `i` next to its start and its end.
    let inner = |i: usize| {
        let third = spans[i] / 3.0;
        [
            offset(points[i], slopes[i], third),
            offset(points[i + 1], slopes[i + 1], -third),
        ]
    };
    let mut poles = vec![points[0], inner(0)[0]];
    for i in 1..last {
        let [near, far] = inner(i);
        let ratio = spans[i - 1] / spans[i];
        poles.push(offset(near, [far.u - near.u, far.v - near.v], -ratio));
    }
    poles.extend([inner(last - 1)[1], points[last]]);
    let mut knots = vec![0.0; 4];
    let mut length = 0.0;
    for span in &spans {
        length += span;
        knots.push(length);
    }
    knots.extend([length; 3]);
    PcurveNurbs::new(
        3,
        knots,
        PcurveNurbsPoles::Polynomial { points: poles },
        false,
    )
    .ok()
}

/// `point` moved by `factor` times `direction`.
fn offset(point: Point2, direction: [f64; 2], factor: f64) -> Point2 {
    Point2::new(
        point.u + factor * direction[0],
        point.v + factor * direction[1],
    )
}

/// The first derivative at each of `points` of the natural cubic spline over
/// `spans`, by elimination on its tridiagonal system.
fn natural_slopes(points: &[Point2], spans: &[f64]) -> Vec<[f64; 2]> {
    let last = points.len() - 1;
    let chord = |i: usize| {
        [
            (points[i + 1].u - points[i].u) / spans[i],
            (points[i + 1].v - points[i].v) / spans[i],
        ]
    };
    // Each eliminated row: the factor of the next slope and the right side.
    let mut rows = Vec::<(f64, [f64; 2])>::with_capacity(points.len());
    for i in 0..=last {
        let (before, own, after, right) = if i == 0 {
            (0.0, 2.0, 1.0, chord(0).map(|value| 3.0 * value))
        } else if i == last {
            (1.0, 2.0, 0.0, chord(last - 1).map(|value| 3.0 * value))
        } else {
            let (left, next) = (spans[i - 1], spans[i]);
            let (a, b) = (chord(i - 1), chord(i));
            (
                next,
                2.0 * (left + next),
                left,
                std::array::from_fn(|axis| 3.0 * (next * a[axis] + left * b[axis])),
            )
        };
        let (factor, known) = rows.last().copied().unwrap_or((0.0, [0.0; 2]));
        let pivot = own - before * factor;
        rows.push((
            after / pivot,
            std::array::from_fn(|axis| (right[axis] - before * known[axis]) / pivot),
        ));
    }
    let mut slopes = vec![[0.0; 2]; points.len()];
    let mut next = [0.0; 2];
    for (slope, (factor, known)) in slopes.iter_mut().zip(&rows).rev() {
        next = std::array::from_fn(|axis| known[axis] - factor * next[axis]);
        *slope = next;
    }
    slopes
}

#[cfg(test)]
mod tests;
