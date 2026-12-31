// SPDX-License-Identifier: Apache-2.0
//! Closed-loop `fill-rule` (`nonzero` vs `evenodd`) outer/hole classification
//! and canonical orientation (outer CCW, holes CW) for CADIR sketch loops.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::TAU;

use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::segment::on_circle;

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
            let poly = flatten_loop(curves, lp);
            let area = signed_polygon_area(&poly);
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

    let roles: Vec<LoopRole> = metrics
        .iter()
        .enumerate()
        .map(|(i, m_i)| {
            if m_i.polygon.is_empty() || m_i.abs_area <= AREA_EPS {
                return LoopRole::Outer;
            }
            let orient_i: i32 = if m_i.signed_area >= 0.0 { 1 } else { -1 };

            let mut enclosing_parity = 0usize;
            let mut enclosing_winding = 0i32;

            for (j, m_j) in metrics.iter().enumerate() {
                if i == j || m_j.polygon.len() < 3 || m_j.abs_area <= m_i.abs_area + AREA_EPS {
                    continue;
                }
                if !bbox_contains(m_j.bbox, m_i.bbox) {
                    continue;
                }
                let Some(test_pt) = pick_test_point(&m_i.polygon, &m_j.polygon) else {
                    continue;
                };
                let w = winding_number(test_pt, &m_j.polygon);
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
                let point = on_circle(Point2::new(center[0], center[1]), radius, theta);
                push_distinct(out, [point.u, point.v]);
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
                let point = on_circle(Point2::new(center[0], center[1]), radius, theta);
                push_distinct(out, [point.u, point.v]);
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
    let n = inner.len();
    for (idx, p) in inner.iter().enumerate() {
        let next_idx = idx.checked_add(1).map_or(0, |v| if v == n { 0 } else { v });
        let q = inner[next_idx];
        let mid = [0.5 * (p[0] + q[0]), 0.5 * (p[1] + q[1])];
        if !point_on_polygon(mid, outer) {
            return Some(mid);
        }
    }
    inner.first().copied()
}

fn point_on_polygon(pt: [f64; 2], poly: &[[f64; 2]]) -> bool {
    const EPS: f64 = 1e-9;
    let n = poly.len();
    for (idx, a) in poly.iter().enumerate() {
        let next_idx = idx.checked_add(1).map_or(0, |v| if v == n { 0 } else { v });
        let b = poly[next_idx];
        let abx = b[0] - a[0];
        let aby = b[1] - a[1];
        let len_sq = abx * abx + aby * aby;
        if len_sq <= EPS * EPS {
            continue;
        }
        let cross = (pt[0] - a[0]) * aby - (pt[1] - a[1]) * abx;
        if cross.abs() > EPS * len_sq.sqrt() {
            continue;
        }
        let dot = (pt[0] - a[0]) * abx + (pt[1] - a[1]) * aby;
        if dot >= -EPS && dot <= len_sq + EPS {
            return true;
        }
    }
    false
}

/// Computes the exact winding number of `pt` relative to closed polygon `poly`
/// using the crossing-direction algorithm (Dan Sunday).
pub(crate) fn winding_number(pt: [f64; 2], poly: &[[f64; 2]]) -> i32 {
    let n = poly.len();
    if n < 3 {
        return 0;
    }
    let mut wn = 0i32;
    for (idx, a) in poly.iter().enumerate() {
        let next_idx = idx.checked_add(1).map_or(0, |v| if v == n { 0 } else { v });
        let b = poly[next_idx];
        if a[1] <= pt[1] {
            if b[1] > pt[1] && is_left(*a, b, pt) > 0.0 {
                wn = wn.checked_add(1).unwrap_or(wn);
            }
        } else if b[1] <= pt[1] && is_left(*a, b, pt) < 0.0 {
            wn = wn.checked_sub(1).unwrap_or(wn);
        }
    }
    wn
}

fn is_left(a: [f64; 2], b: [f64; 2], p: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (p[1] - a[1]) - (p[0] - a[0]) * (b[1] - a[1])
}

/// Builds a closed loop helper with default `Outer` role.
pub(crate) fn make_loop(edges: Vec<LoopEdge>) -> LoweredLoop {
    LoweredLoop {
        edges,
        role: LoopRole::Outer,
    }
}
