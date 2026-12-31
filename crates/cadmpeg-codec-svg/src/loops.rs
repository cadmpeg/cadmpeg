// SPDX-License-Identifier: Apache-2.0
//! Closed-loop `fill-rule` (`nonzero` vs `evenodd`) outer/hole classification
//! and canonical orientation (outer CCW, holes CW) for CADIR sketch loops.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::TAU;

use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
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
/// clockwise (CW, signed area < 0).
pub(crate) fn classify_and_orient_loops(
    curves: &[LoweredCurve],
    loops: &mut [LoweredLoop],
    fill_rule: FillRule,
) {
    if loops.is_empty() {
        return;
    }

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
        return;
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

    let roles: Vec<LoopRole> = metrics
        .iter()
        .enumerate()
        .map(|(i, m_i)| {
            if m_i.segments.is_empty() || m_i.abs_area <= AREA_EPS {
                return LoopRole::Outer;
            }
            let orient_i: i32 = if m_i.signed_area >= 0.0 { 1 } else { -1 };

            let mut enclosing_parity = 0usize;
            let mut enclosing_winding = 0i32;

            for (j, m_j) in metrics.iter().enumerate() {
                if i == j || m_j.segments.is_empty() || m_j.abs_area <= m_i.abs_area + AREA_EPS {
                    continue;
                }
                if !bbox_contains(m_j.bbox, m_i.bbox) {
                    continue;
                }
                let Some(test_pt) = pick_test_point(&m_i.segments, &m_j.segments) else {
                    continue;
                };
                let w = loop_winding(test_pt, m_j.segments.iter().copied());
                if w != 0 {
                    enclosing_parity = enclosing_parity.checked_add(1).unwrap_or(enclosing_parity);
                    enclosing_winding = enclosing_winding
                        .checked_add(w)
                        .unwrap_or(enclosing_winding);
                }
            }

            match fill_rule {
                FillRule::EvenOdd => {
                    if enclosing_parity % 2 == 1 {
                        LoopRole::Hole
                    } else {
                        LoopRole::Outer
                    }
                }
                FillRule::NonZero => {
                    // In nonzero winding rule:
                    // - Unenclosed loop (enclosing == 0) is an outer boundary.
                    // - Enclosed loop whose winding cancels the enclosing winding to 0
                    //   carves a hole.
                    // - Enclosed loop whose winding reinforces (does not cancel to 0)
                    //   remains filled inside and outside, so keep it as Outer.
                    if enclosing_winding != 0
                        && enclosing_winding
                            .checked_add(orient_i)
                            .unwrap_or(enclosing_winding)
                            == 0
                    {
                        LoopRole::Hole
                    } else {
                        LoopRole::Outer
                    }
                }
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
                *segment = match *segment {
                    PlanarSegment::Line { start, end } => PlanarSegment::Line {
                        start: end,
                        end: start,
                    },
                    PlanarSegment::Arc {
                        center,
                        radius,
                        start_angle,
                        end_angle,
                    } => PlanarSegment::Arc {
                        center,
                        radius,
                        start_angle: end_angle,
                        end_angle: start_angle,
                    },
                };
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
