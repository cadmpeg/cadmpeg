// SPDX-License-Identifier: Apache-2.0
//! The curves of a sketch text's stored glyph outline (§2.3).

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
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

/// The natural cubic spline through `points` over their chord lengths. `None`
/// for two equal neighbors.
fn natural_spline(points: &[Point2]) -> Option<PcurveNurbs> {
    let chords: Vec<_> = points
        .windows(2)
        .map(|pair| (pair[1].u - pair[0].u).hypot(pair[1].v - pair[0].v))
        .collect();
    PcurveNurbs::natural_cubic(points, &chords)
}

#[cfg(test)]
mod tests;
