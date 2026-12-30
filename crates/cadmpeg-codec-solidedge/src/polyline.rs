// SPDX-License-Identifier: Apache-2.0
//! Refinement of a polyline by halving its spans.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Point3;

// resource-cap: MAX_POINTS = 4
pub(crate) const MAX_POINTS: usize = 16_384;

/// A part of a polyline between two parameters.
pub(crate) struct Span {
    pub(crate) start: f64,
    pub(crate) from: Point3,
    pub(crate) end: f64,
    pub(crate) to: Point3,
    gaps: [f64; 2],
    depth: u32,
}

impl Span {
    pub(crate) fn middle(&self) -> f64 {
        0.5 * (self.start + self.end)
    }

    /// Whether the middle parameter differs from both end parameters.
    pub(crate) fn divides(&self) -> bool {
        self.start < self.middle() && self.middle() < self.end
    }

    pub(crate) fn chord_middle(&self) -> Point3 {
        midpoint(self.from, self.to)
    }

    /// The distance from the curve that the span may have at its middle.
    pub(crate) fn limit(&self, target: f64) -> f64 {
        self.gaps.into_iter().fold(target, f64::max)
    }
}

pub(crate) fn midpoint(from: Point3, to: Point3) -> Point3 {
    Point3::new(
        0.5 * (from.x + to.x),
        0.5 * (from.y + to.y),
        0.5 * (from.z + to.z),
    )
}

/// What the curve states at the middle of a span.
pub(crate) enum Middle {
    At(Point3),
    /// No point: the span stays as it is.
    Keep,
    /// The curve has no polyline.
    Refuse,
}

pub(crate) struct Halved {
    pub(crate) parameters: Vec<f64>,
    pub(crate) points: Vec<Point3>,
    /// The largest distance from a middle of the curve to its chord.
    pub(crate) departure: f64,
    /// The largest distance in the spans that a limit stopped.
    pub(crate) stopped: f64,
}

/// Halves each span while the curve at its middle is farther than `target`
/// from the middle of the chord. `gap` is the distance from the curve of the
/// given point at an index. A span that ends there is not halved below it.
/// `max_depth` and [`MAX_POINTS`] end the halving.
pub(crate) fn halve(
    parameters: &[f64],
    points: &[Point3],
    gap: impl Fn(usize) -> f64,
    target: f64,
    max_depth: u32,
    mut middle: impl FnMut(&Span) -> Result<Middle, CodecError>,
) -> Result<Option<Halved>, CodecError> {
    let mut halved = Halved {
        parameters: parameters.first().copied().into_iter().collect(),
        points: points.first().copied().into_iter().collect(),
        departure: 0.0,
        stopped: 0.0,
    };
    let mut pending = Vec::new();
    let spans = parameters.windows(2).zip(points.windows(2));
    let count = spans.len();
    for (index, (range, ends)) in spans.enumerate() {
        let Some(next_index) = index.checked_add(1) else {
            return Ok(None);
        };
        pending.push(Span {
            start: range[0],
            from: ends[0],
            end: range[1],
            to: ends[1],
            gaps: [gap(index), gap(next_index)],
            depth: 0,
        });
        while let Some(span) = pending.pop() {
            match middle(&span)? {
                Middle::Refuse => return Ok(None),
                Middle::Keep => {}
                Middle::At(point) => {
                    let distance = point.distance(span.chord_middle());
                    if distance > span.limit(target) {
                        let total = count
                            .checked_sub(index)
                            .and_then(|n| n.checked_sub(1))
                            .and_then(|remaining| {
                                halved
                                    .points
                                    .len()
                                    .checked_add(pending.len())?
                                    .checked_add(remaining)?
                                    .checked_add(2)
                            });
                        if span.depth < max_depth && total.is_some_and(|t| t <= MAX_POINTS) {
                            let Some(depth) = span.depth.checked_add(1) else {
                                return Ok(None);
                            };
                            let at = span.middle();
                            pending.push(Span {
                                start: at,
                                from: point,
                                gaps: [0.0, span.gaps[1]],
                                depth,
                                ..span
                            });
                            pending.push(Span {
                                end: at,
                                to: point,
                                gaps: [span.gaps[0], 0.0],
                                depth,
                                ..span
                            });
                            continue;
                        }
                        halved.stopped = halved.stopped.max(distance);
                    }
                    halved.departure = halved.departure.max(distance);
                }
            }
            halved.parameters.push(span.end);
            halved.points.push(span.to);
        }
    }
    Ok(Some(halved))
}

#[cfg(test)]
mod tests {
    use super::{halve, Middle, Span, MAX_POINTS};
    use cadmpeg_ir::math::Point3;

    fn parabola(at: f64) -> Point3 {
        Point3::new(at, at * at, 0.0)
    }

    fn on_parabola(span: &Span) -> Middle {
        Middle::At(parabola(span.middle()))
    }

    /// The middle of a chord of `y = x²` over a width `w` is `w²/4` from the
    /// curve.
    #[test]
    fn spans_are_halved_to_the_target() {
        let ends = [0.0, 1.0];
        let halved = halve(
            &ends,
            &ends.map(parabola),
            |_| 0.0,
            0.02,
            10,
            |span| Ok(on_parabola(span)),
        )
        .unwrap()
        .unwrap();
        assert_eq!(halved.parameters, [0.0, 0.25, 0.5, 0.75, 1.0]);
        assert_eq!(
            halved.points,
            halved
                .parameters
                .iter()
                .map(|at| parabola(*at))
                .collect::<Vec<_>>()
        );
        assert_eq!((halved.departure, halved.stopped), (0.015_625, 0.0));
    }

    #[test]
    fn a_limit_that_stops_a_span_states_the_distance() {
        let ends = [0.0, 1.0];
        let halved = halve(
            &ends,
            &ends.map(parabola),
            |_| 0.0,
            0.02,
            1,
            |span| Ok(on_parabola(span)),
        )
        .unwrap()
        .unwrap();
        assert_eq!(halved.parameters, [0.0, 0.5, 1.0]);
        assert_eq!((halved.departure, halved.stopped), (0.0625, 0.0625));

        let halved = halve(
            &ends,
            &ends.map(parabola),
            |_| 0.0,
            0.0,
            u32::MAX,
            |span| Ok(on_parabola(span)),
        )
        .unwrap()
        .unwrap();
        assert_eq!(halved.points.len(), MAX_POINTS);
    }

    #[test]
    fn a_span_is_not_halved_below_the_gap_of_its_end() {
        let ends = [0.0, 1.0];
        let gap = |index| [0.1, 0.0][index];
        let halved = halve(&ends, &ends.map(parabola), gap, 0.02, 10, |span| {
            Ok(on_parabola(span))
        })
        .unwrap()
        .unwrap();
        assert_eq!(halved.parameters, [0.0, 0.5, 0.75, 1.0]);
        assert_eq!((halved.departure, halved.stopped), (0.0625, 0.0));
    }

    #[test]
    fn a_middle_without_a_point_keeps_or_refuses_the_span() {
        let ends = [0.0, 1.0];
        let points = ends.map(parabola);
        let kept = halve(&ends, &points, |_| 0.0, 0.0, 4, |_| Ok(Middle::Keep)).unwrap();
        assert_eq!(kept.unwrap().parameters, ends);
        let refused = halve(&ends, &points, |_| 0.0, 0.0, 4, |_| Ok(Middle::Refuse)).unwrap();
        assert!(refused.is_none());
    }
}
