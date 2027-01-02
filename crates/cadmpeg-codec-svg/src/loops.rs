// SPDX-License-Identifier: Apache-2.0
//! Closed-loop `fill-rule` (`nonzero` vs `evenodd`) outer/hole classification
//! and canonical orientation (outer CCW, holes CW) for CADIR sketch loops.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::TAU;

use cadmpeg_ir::design::regions::nesting::Nesting;
use cadmpeg_ir::geometry::nurbs::crossings::PlanarSpans;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::rings::ChordLoop;
use cadmpeg_ir::numeric::planar::segment::{loop_winding, PlanarSegment};
use cadmpeg_ir::scalar::PositiveLength;

use crate::css::FillRule;

/// One lowered 2D curve in CAD XY millimeters.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LoweredCurve {
    Line {
        start: [f64; 2],
        end: [f64; 2],
    },
    Circle {
        center: [f64; 2],
        radius: f64,
    },
    Arc {
        center: [f64; 2],
        radius: f64,
        start: f64,
        end: f64,
    },
    Ellipse {
        center: [f64; 2],
        major: [f64; 2],
        radii: [f64; 2],
        range: Option<[f64; 2]>,
    },
    QuadraticBezier {
        poles: [[f64; 2]; 3],
    },
    CubicBezier {
        poles: [[f64; 2]; 4],
    },
}

/// One directed curve reference inside a closed [`LoweredLoop`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LoopEdge {
    pub(crate) curve_index: usize,
    pub(crate) reversed: bool,
}

/// A closed 2D loop referencing curves within its owning group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LoweredLoop {
    pub(crate) edges: Vec<LoopEdge>,
    pub(crate) role: LoopRole,
}

/// Maximum number of loops classified together via pairwise containment.
// resource-cap: MAX_CLASSIFIED_LOOPS = 2
const MAX_CLASSIFIED_LOOPS: usize = 4_096;

/// Fixed polyline subdivision count used to flatten analytic/NURBS curves
/// exclusively for winding-number and signed-area classification.
const CURVE_FLATTEN_SEGMENTS: u32 = 32;

/// Fixed polyline subdivision count for partial arcs and elliptical arcs.
const ARC_FLATTEN_SEGMENTS: u32 = 16;

/// The chords by which an outline is tested for a crossing leave their curve by
/// at most this part of the extent of the outline.
const CROSSING_CHORD_RELATIVE_ERROR: f64 = 1e-4;

/// Most chords of one outline that is tested for a crossing.
// resource-cap: MAX_CROSSING_CHORDS = 4
const MAX_CROSSING_CHORDS: usize = 4_096;

/// Tolerance for degenerate loop area tests.
const AREA_EPS: f64 = 1e-12;

/// Topological role assigned to a closed loop after `fill-rule` classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum LoopRole {
    #[default]
    Outer,
    Hole,
}

struct LoopMetrics {
    segments: Vec<PlanarSegment>,
    bbox: [f64; 4], // [min_x, min_y, max_x, max_y]
    signed_area: f64,
    abs_area: f64,
}

/// Classifies a batch of closed loops from one compound `<path>` (or shape)
/// under `fill_rule`, assigning each loop a [`LoopRole`] and orienting every
/// `Outer` loop counterclockwise (CCW, signed area > 0) and every `Hole` loop
/// clockwise (CW, signed area < 0). Returns whether the outline crosses itself,
/// which changes no role: the fill rule says what is inside.
pub(crate) fn classify_and_orient_loops(
    curves: &[LoweredCurve],
    loops: &mut [LoweredLoop],
    fill_rule: FillRule,
) -> bool {
    if loops.is_empty() {
        return false;
    }
    let crosses = outline_crosses(curves, loops);

    // Single closed loop (e.g., <rect>, <circle>, <ellipse>, <polygon>, single-subpath <path>):
    // always an outer contour oriented CCW.
    if loops.len() == 1 || loops.len() > MAX_CLASSIFIED_LOOPS {
        for lp in loops.iter_mut() {
            let area = signed_area(&loop_segments(curves, lp));
            lp.role = LoopRole::Outer;
            if area < -AREA_EPS {
                reverse_loop(lp);
            }
        }
        return crosses;
    }

    let metrics: Vec<LoopMetrics> = loops
        .iter()
        .map(|lp| {
            let segments = loop_segments(curves, lp);
            let bbox = segments_bbox(&segments);
            let signed_area = signed_area(&segments);
            LoopMetrics {
                segments,
                bbox,
                signed_area,
                abs_area: signed_area.abs(),
            }
        })
        .collect();

    // The winding of loop `outer` about a point of the smaller loop `inner`,
    // zero where it does not hold it.
    let winding_about = |outer: usize, inner: usize| {
        let (holder, held) = (&metrics[outer], &metrics[inner]);
        if held.segments.is_empty()
            || held.abs_area <= AREA_EPS
            || holder.segments.is_empty()
            || holder.abs_area <= held.abs_area + AREA_EPS
            || !bbox_contains(holder.bbox, held.bbox)
        {
            return 0;
        }
        pick_test_point(&held.segments, &holder.segments).map_or(0, |point| {
            loop_winding(point, holder.segments.iter().copied())
        })
    };
    let nesting = Nesting::new(metrics.len(), |outer, inner| {
        winding_about(outer, inner) != 0
    });

    let roles: Vec<LoopRole> = metrics
        .iter()
        .enumerate()
        .map(|(inner, metric)| {
            let around = nesting.around(inner);
            let hole = match fill_rule {
                FillRule::EvenOdd => !around.len().is_multiple_of(2),
                // A loop whose winding cancels that of the loops around it
                // carves a hole; one that reinforces it stays filled.
                FillRule::NonZero => {
                    let enclosing: i32 = around
                        .iter()
                        .map(|&outer| winding_about(outer, inner))
                        .sum();
                    enclosing == if metric.signed_area >= 0.0 { -1 } else { 1 }
                }
            };
            if hole {
                LoopRole::Hole
            } else {
                LoopRole::Outer
            }
        })
        .collect();

    for ((lp, role), m) in loops.iter_mut().zip(roles).zip(&metrics) {
        lp.role = role;
        match role {
            LoopRole::Outer if m.signed_area < -AREA_EPS => reverse_loop(lp),
            LoopRole::Hole if m.signed_area > AREA_EPS => reverse_loop(lp),
            _ => {}
        }
    }
    crosses
}

/// Whether a curve of `loops` passes through one of the same or another loop.
/// An outline of more than [`MAX_CROSSING_CHORDS`] chords is not tested.
fn outline_crosses(curves: &[LoweredCurve], loops: &[LoweredLoop]) -> bool {
    let segments: Vec<_> = loops
        .iter()
        .flat_map(|lp| loop_segments(curves, lp))
        .collect();
    let [min_x, min_y, max_x, max_y] = segments_bbox(&segments);
    let extent = (max_x - min_x).max(max_y - min_y);
    let mut budget = MAX_CROSSING_CHORDS;
    let Some(outlines) = loops
        .iter()
        .map(|lp| {
            let runs = lp
                .edges
                .iter()
                .map(|edge| {
                    let run = chord_run(
                        curves.get(edge.curve_index)?,
                        edge.reversed,
                        extent * CROSSING_CHORD_RELATIVE_ERROR,
                        budget,
                    )?;
                    budget = budget.checked_sub(run.0.len().checked_sub(1)?)?;
                    Some(run)
                })
                .collect::<Option<Vec<_>>>()?;
            Some(ChordLoop::new(&runs))
        })
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    let contact = extent * AREA_EPS;
    outlines.iter().enumerate().any(|(at, first)| {
        first.crosses_itself(contact)
            || outlines
                .iter()
                .skip(at)
                .skip(1)
                .any(|second| first.crosses(second, contact))
    })
}

/// The chords of `curve` with their distance from it, in at most `limit` chords.
fn chord_run(
    curve: &LoweredCurve,
    reversed: bool,
    error: f64,
    limit: usize,
) -> Option<(Vec<Point2>, f64)> {
    let point = |[u, v]: [f64; 2]| Point2::new(u, v);
    let round = |center: [f64; 2], major: [f64; 2], radii: [f64; 2], range: Option<[f64; 2]>| {
        let [from, to] = range.map_or([0.0, TAU], |[start, end]| {
            let from = f64::rem_euclid(start, TAU);
            let span = f64::rem_euclid(end - start, TAU);
            [from, from + if span > 0.0 { span } else { TAU }]
        });
        PlanarSpans::of_ellipse(point(center), [from, to], |angle| {
            let (sin, cos) = angle.portable_sin_cos();
            Point2::new(
                center[0] + radii[0] * cos * major[0] - radii[1] * sin * major[1],
                center[1] + radii[0] * cos * major[1] + radii[1] * sin * major[0],
            )
        })
    };
    let bezier = |poles: &[[f64; 2]]| {
        let degree = u32::try_from(poles.len().checked_sub(1)?).ok()?;
        let knots: Vec<f64> = std::iter::repeat_n(0.0, poles.len())
            .chain(std::iter::repeat_n(1.0, poles.len()))
            .collect();
        let poles = poles.iter().map(|&pole| point(pole)).collect();
        PlanarSpans::build(&PcurveNurbs::from_lanes(degree, knots, poles, None, false).ok()?)
    };
    let spans = match *curve {
        LoweredCurve::Line { start, end } => PlanarSpans::of_line(point(start), point(end)),
        LoweredCurve::Circle { center, radius } => {
            round(center, [1.0, 0.0], [radius, radius], None)
        }
        LoweredCurve::Arc {
            center,
            radius,
            start,
            end,
        } => round(center, [1.0, 0.0], [radius, radius], Some([start, end])),
        LoweredCurve::Ellipse {
            center,
            major,
            radii,
            range,
        } => round(center, major, radii, range),
        LoweredCurve::QuadraticBezier { poles } => bezier(&poles),
        LoweredCurve::CubicBezier { poles } => bezier(&poles),
    }?;
    spans.chord_run(None, error, limit, reversed)
}

/// The signed area that a closed loop bounds, in CAD XY coordinates.
/// Positive means counterclockwise (CCW); negative means clockwise (CW).
pub(crate) fn signed_area(segments: &[PlanarSegment]) -> f64 {
    let Some(first) = segments.first() else {
        return 0.0;
    };
    let about = first.ends().0;
    0.5 * segments
        .iter()
        .map(|segment| segment.doubled_area(about))
        .sum::<f64>()
}

/// Reverses a closed loop's edge order and toggles each edge's `reversed` flag.
fn reverse_loop(lp: &mut LoweredLoop) {
    lp.edges.reverse();
    for edge in &mut lp.edges {
        edge.reversed = !edge.reversed;
    }
}

/// The segments of a loop in traversal order: lines and circular arcs as they
/// are, and chords for the other curves.
pub(crate) fn loop_segments(curves: &[LoweredCurve], lp: &LoweredLoop) -> Vec<PlanarSegment> {
    let mut segments = Vec::new();
    for edge in &lp.edges {
        let Some(curve) = curves.get(edge.curve_index) else {
            continue;
        };
        let from = segments.len();
        append_curve_segments(curve, &mut segments);
        if edge.reversed {
            segments[from..].reverse();
            for segment in &mut segments[from..] {
                *segment = segment.reversed();
            }
        }
    }
    segments
}

fn append_curve_segments(curve: &LoweredCurve, out: &mut Vec<PlanarSegment>) {
    let point = |[u, v]: [f64; 2]| Point2::new(u, v);
    let mut arc = |center, radius, [start_angle, end_angle]: [f64; 2]| {
        if let Some(radius) = PositiveLength::new(radius) {
            out.push(PlanarSegment::Arc {
                center: point(center),
                radius,
                start_angle,
                end_angle,
            });
        }
    };
    match *curve {
        LoweredCurve::Line { start, end } => out.push(PlanarSegment::Line {
            start: point(start),
            end: point(end),
        }),
        LoweredCurve::Circle { center, radius } => arc(center, radius, [0.0, TAU]),
        LoweredCurve::Arc {
            center,
            radius,
            start,
            end,
        } => {
            let t0 = f64::rem_euclid(start, TAU);
            let span = f64::rem_euclid(end - start, TAU);
            let span = if span > 0.0 { span } else { TAU };
            arc(center, radius, [t0, t0 + span]);
        }
        LoweredCurve::Ellipse {
            center,
            major,
            radii,
            range,
        } => {
            let minor = [-major[1], major[0]];
            let (t0, span, steps) = match range {
                None => (0.0, TAU, CURVE_FLATTEN_SEGMENTS),
                Some([a, b]) => {
                    let s0 = f64::rem_euclid(a, TAU);
                    let sp = f64::rem_euclid(b - a, TAU);
                    (s0, if sp > 0.0 { sp } else { TAU }, ARC_FLATTEN_SEGMENTS)
                }
            };
            append_chords(out, steps, |frac| {
                let (s, c) = (t0 + frac * span).portable_sin_cos();
                [
                    center[0] + radii[0] * c * major[0] + radii[1] * s * minor[0],
                    center[1] + radii[0] * c * major[1] + radii[1] * s * minor[1],
                ]
            });
        }
        LoweredCurve::QuadraticBezier { poles } => append_chords(out, 8, |t| {
            let mt = 1.0 - t;
            [0, 1].map(|axis| {
                mt * mt * poles[0][axis] + 2.0 * mt * t * poles[1][axis] + t * t * poles[2][axis]
            })
        }),
        LoweredCurve::CubicBezier { poles } => append_chords(out, 10, |t| {
            let mt = 1.0 - t;
            let mt2 = mt * mt;
            let t2 = t * t;
            [0, 1].map(|axis| {
                mt2 * mt * poles[0][axis]
                    + 3.0 * mt2 * t * poles[1][axis]
                    + 3.0 * mt * t2 * poles[2][axis]
                    + t2 * t * poles[3][axis]
            })
        }),
    }
}

fn append_chords(out: &mut Vec<PlanarSegment>, steps: u32, at: impl Fn(f64) -> [f64; 2]) {
    let points = (0..=steps)
        .map(|step| {
            let [u, v] = at(f64::from(step) / f64::from(steps));
            Point2::new(u, v)
        })
        .collect::<Vec<_>>();
    out.extend(points.windows(2).map(|ends| PlanarSegment::Line {
        start: ends[0],
        end: ends[1],
    }));
}

fn segments_bbox(segments: &[PlanarSegment]) -> [f64; 4] {
    segments.iter().map(PlanarSegment::bounds).fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |[min_u, min_v, max_u, max_v], [low, high]| {
            [
                min_u.min(low.u),
                min_v.min(low.v),
                max_u.max(high.u),
                max_v.max(high.v),
            ]
        },
    )
}

fn bbox_contains(outer: [f64; 4], inner: [f64; 4]) -> bool {
    const EPS: f64 = 1e-9;
    outer[0] <= inner[0] + EPS
        && outer[1] <= inner[1] + EPS
        && outer[2] >= inner[2] - EPS
        && outer[3] >= inner[3] - EPS
}

/// A point of `inner` that does not lie on `outer`, a middle of a segment
/// where one does not.
fn pick_test_point(inner: &[PlanarSegment], outer: &[PlanarSegment]) -> Option<Point2> {
    const EPS: f64 = 1e-9;
    let off = |point: &Point2| outer.iter().all(|segment| segment.distance(*point) > EPS);
    inner
        .iter()
        .map(PlanarSegment::middle)
        .find(off)
        .or_else(|| inner.first().map(|segment| segment.ends().0))
}

/// Builds a closed loop helper with default `Outer` role.
pub(crate) fn make_loop(edges: Vec<LoopEdge>) -> LoweredLoop {
    LoweredLoop {
        edges,
        role: LoopRole::Outer,
    }
}
