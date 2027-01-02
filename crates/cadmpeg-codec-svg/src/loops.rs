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
use cadmpeg_ir::numeric::planar::rings::{polygon_sides, ChordLoop};
use cadmpeg_ir::numeric::planar::segment::{loop_winding, PlanarSegment};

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

/// Tolerance for degenerate loop area or point-on-edge tests.
const AREA_EPS: f64 = 1e-12;

/// Minimum spacing between consecutive flattened polyline vertices.
const DISTINCT_PT_EPS: f64 = 1e-12;

/// Topological role assigned to a closed loop after `fill-rule` classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum LoopRole {
    #[default]
    Outer,
    Hole,
}

#[derive(Debug, Clone)]
struct LoopMetrics {
    polygon: Vec<[f64; 2]>,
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
            let poly = flatten_loop(curves, lp);
            let area = signed_polygon_area(&poly);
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
            let polygon = flatten_loop(curves, lp);
            let bbox = polygon_bbox(&polygon);
            let signed_area = signed_polygon_area(&polygon);
            LoopMetrics {
                polygon,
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
        if held.polygon.is_empty()
            || held.abs_area <= AREA_EPS
            || holder.polygon.len() < 3
            || holder.abs_area <= held.abs_area + AREA_EPS
            || !bbox_contains(holder.bbox, held.bbox)
        {
            return 0;
        }
        pick_test_point(&held.polygon, &holder.polygon)
            .map_or(0, |point| winding_number(point, &holder.polygon))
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
    let corners: Vec<[f64; 2]> = loops
        .iter()
        .flat_map(|lp| flatten_loop(curves, lp))
        .collect();
    let [min_x, min_y, max_x, max_y] = polygon_bbox(&corners);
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

/// Computes the signed shoelace area of a closed polygon in CAD XY coordinates.
/// Positive means counterclockwise (CCW); negative means clockwise (CW).
pub(crate) fn signed_polygon_area(poly: &[[f64; 2]]) -> f64 {
    let n = poly.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for (idx, p) in poly.iter().enumerate() {
        let next_idx = idx.checked_add(1).map_or(0, |v| if v == n { 0 } else { v });
        let q = poly[next_idx];
        sum += p[0] * q[1] - q[0] * p[1];
    }
    0.5 * sum
}

/// Reverses a closed loop's edge order and toggles each edge's `reversed` flag.
fn reverse_loop(lp: &mut LoweredLoop) {
    lp.edges.reverse();
    for edge in &mut lp.edges {
        edge.reversed = !edge.reversed;
    }
}

/// Flattens a loop's referenced curves in traversal order into a closed polygon.
pub(crate) fn flatten_loop(curves: &[LoweredCurve], lp: &LoweredLoop) -> Vec<[f64; 2]> {
    let mut pts = Vec::new();
    for edge in &lp.edges {
        let Some(curve) = curves.get(edge.curve_index) else {
            continue;
        };
        append_curve_points(curve, edge.reversed, &mut pts);
    }
    pts
}

fn append_curve_points(curve: &LoweredCurve, reversed: bool, out: &mut Vec<[f64; 2]>) {
    match *curve {
        LoweredCurve::Line { start, end } => {
            let p0 = if reversed { end } else { start };
            push_distinct(out, p0);
        }
        LoweredCurve::Circle { center, radius } => {
            for k in 0..CURVE_FLATTEN_SEGMENTS {
                let frac = f64::from(k) / f64::from(CURVE_FLATTEN_SEGMENTS);
                let theta = if reversed { -frac * TAU } else { frac * TAU };
                let (s, c) = theta.portable_sin_cos();
                push_distinct(out, [center[0] + radius * c, center[1] + radius * s]);
            }
        }
        LoweredCurve::Arc {
            center,
            radius,
            start,
            end,
        } => {
            let t0 = f64::rem_euclid(start, TAU);
            let span = f64::rem_euclid(end - start, TAU);
            let span = if span > 0.0 { span } else { TAU };
            let steps = ARC_FLATTEN_SEGMENTS;
            for k in 0..steps {
                let frac = f64::from(k) / f64::from(steps);
                let u = if reversed { 1.0 - frac } else { frac };
                let theta = t0 + u * span;
                let (s, c) = theta.portable_sin_cos();
                push_distinct(out, [center[0] + radius * c, center[1] + radius * s]);
            }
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
            for k in 0..steps {
                let frac = f64::from(k) / f64::from(steps);
                let u = if reversed { 1.0 - frac } else { frac };
                let theta = t0 + u * span;
                let (s, c) = theta.portable_sin_cos();
                let pt = [
                    center[0] + radii[0] * c * major[0] + radii[1] * s * minor[0],
                    center[1] + radii[0] * c * major[1] + radii[1] * s * minor[1],
                ];
                push_distinct(out, pt);
            }
        }
        LoweredCurve::QuadraticBezier { poles } => {
            let steps = 8u32;
            for k in 0..steps {
                let frac = f64::from(k) / f64::from(steps);
                let t = if reversed { 1.0 - frac } else { frac };
                let mt = 1.0 - t;
                let x = mt * mt * poles[0][0] + 2.0 * mt * t * poles[1][0] + t * t * poles[2][0];
                let y = mt * mt * poles[0][1] + 2.0 * mt * t * poles[1][1] + t * t * poles[2][1];
                push_distinct(out, [x, y]);
            }
        }
        LoweredCurve::CubicBezier { poles } => {
            let steps = 10u32;
            for k in 0..steps {
                let frac = f64::from(k) / f64::from(steps);
                let t = if reversed { 1.0 - frac } else { frac };
                let mt = 1.0 - t;
                let mt2 = mt * mt;
                let t2 = t * t;
                let x = mt2 * mt * poles[0][0]
                    + 3.0 * mt2 * t * poles[1][0]
                    + 3.0 * mt * t2 * poles[2][0]
                    + t2 * t * poles[3][0];
                let y = mt2 * mt * poles[0][1]
                    + 3.0 * mt2 * t * poles[1][1]
                    + 3.0 * mt * t2 * poles[2][1]
                    + t2 * t * poles[3][1];
                push_distinct(out, [x, y]);
            }
        }
    }
}

fn push_distinct(out: &mut Vec<[f64; 2]>, pt: [f64; 2]) {
    if let Some(last) = out.last() {
        let d = (pt[0] - last[0]).portable_hypot(pt[1] - last[1]);
        if d <= DISTINCT_PT_EPS {
            return;
        }
    }
    out.push(pt);
}

fn polygon_bbox(poly: &[[f64; 2]]) -> [f64; 4] {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for p in poly {
        min_x = min_x.min(p[0]);
        min_y = min_y.min(p[1]);
        max_x = max_x.max(p[0]);
        max_y = max_y.max(p[1]);
    }
    [min_x, min_y, max_x, max_y]
}

fn bbox_contains(outer: [f64; 4], inner: [f64; 4]) -> bool {
    const EPS: f64 = 1e-9;
    outer[0] <= inner[0] + EPS
        && outer[1] <= inner[1] + EPS
        && outer[2] >= inner[2] - EPS
        && outer[3] >= inner[3] - EPS
}

fn pick_test_point(inner: &[[f64; 2]], outer: &[[f64; 2]]) -> Option<[f64; 2]> {
    // Prefer an edge midpoint of `inner` not lying on `outer`'s boundary.
    const EPS: f64 = 1e-9;
    let boundary = sides(outer);
    let n = inner.len();
    for (idx, p) in inner.iter().enumerate() {
        let next_idx = idx.checked_add(1).map_or(0, |v| if v == n { 0 } else { v });
        let q = inner[next_idx];
        let mid = [0.5 * (p[0] + q[0]), 0.5 * (p[1] + q[1])];
        if boundary
            .iter()
            .all(|side| side.distance(Point2::from(mid)) > EPS)
        {
            return Some(mid);
        }
    }
    inner.first().copied()
}

/// The winding number of the closed polygon `poly` about `pt`.
pub(crate) fn winding_number(pt: [f64; 2], poly: &[[f64; 2]]) -> i32 {
    loop_winding(Point2::from(pt), sides(poly))
}

fn sides(poly: &[[f64; 2]]) -> Vec<PlanarSegment> {
    polygon_sides(&poly.iter().copied().map(Point2::from).collect::<Vec<_>>())
}

/// Builds a closed loop helper with default `Outer` role.
pub(crate) fn make_loop(edges: Vec<LoopEdge>) -> LoweredLoop {
    LoweredLoop {
        edges,
        role: LoopRole::Outer,
    }
}
