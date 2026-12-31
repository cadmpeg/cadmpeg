// SPDX-License-Identifier: Apache-2.0
//! 2D IDF outline loop validation, exact analytic winding-number containment,
//! self- and pairwise-intersection checks, island nesting, and drilled-hole
//! qualification for [`super::extrude_outline`].

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::{PI, TAU};

use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::segment::{on_circle, PlanarSegment};
use cadmpeg_ir::scalar::{is_full_turn, PositiveLength};

use crate::parser::OutlineVertex;

/// Minimum segment length or circle/arc radius in millimeters to emit.
pub(crate) const MIN_GEOMETRY_EXTENT_MM: f64 = 1.0e-9;

/// Minimum included angle magnitude (degrees) treated as a circular arc rather
/// than a straight line segment.
pub(crate) const MIN_ARC_ANGLE_DEG: f64 = 1.0e-9;

/// Tolerance around 360 degrees for full-circle IDF loop records.
pub(crate) const FULL_CIRCLE_ANGLE_TOL_DEG: f64 = 1.0e-6;

/// Endpoint distance tolerance (mm) for detecting whether an IDF loop closes.
pub(crate) const LOOP_CLOSURE_TOL_MM: f64 = 1.0e-4;

/// Relative cross-product tolerance for declaring two 2D line segments parallel.
const PARALLEL_CROSS_TOL: f64 = 1.0e-12;

/// Minimum absolute loop area (mm^2) required to extrude a solid.
const MIN_LOOP_AREA_MM2: f64 = 1.0e-6;

/// Minimum clearance (mm) between disjoint loops or between a drilled hole
/// and any board boundary, cutout, or other drilled hole.
const CLEARANCE_MM: f64 = 1.0e-6;

/// Geometric equality tolerance (mm) for matching endpoints and curve checks.
const GEOM_TOL_MM: f64 = 1.0e-6;

/// Relative tolerance on arc angles (radians).
const ANGLE_TOL_RAD: f64 = 1.0e-9;

#[derive(Debug, Clone, Copy)]
pub(super) enum SegKind {
    Line,
    Arc {
        center: [f64; 2],
        radius: f64,
        /// Start angle in radians along the segment's traversal direction.
        start_angle: f64,
        /// Signed sweep angle in radians (`> 0` CCW, `< 0` CW).
        sweep: f64,
    },
    FullCircle {
        center: [f64; 2],
        radius: f64,
        ccw: bool,
    },
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Seg2D {
    pub(super) p0: [f64; 2],
    pub(super) p1: [f64; 2],
    pub(super) kind: SegKind,
}

impl Seg2D {
    fn planar(&self) -> Option<PlanarSegment> {
        let point = |[u, v]: [f64; 2]| Point2::new(u, v);
        let (center, radius, start_angle, sweep) = match self.kind {
            SegKind::Line => {
                return Some(PlanarSegment::Line {
                    start: point(self.p0),
                    end: point(self.p1),
                })
            }
            SegKind::Arc {
                center,
                radius,
                start_angle,
                sweep,
            } => (center, radius, start_angle, sweep),
            SegKind::FullCircle {
                center,
                radius,
                ccw,
            } => (center, radius, 0.0, if ccw { TAU } else { -TAU }),
        };
        Some(PlanarSegment::Arc {
            center: point(center),
            radius: PositiveLength::new(radius)?,
            start_angle,
            end_angle: start_angle + sweep,
        })
    }

    fn reverse(self) -> Self {
        let kind = match self.kind {
            SegKind::Line => SegKind::Line,
            SegKind::Arc {
                center,
                radius,
                start_angle,
                sweep,
            } => SegKind::Arc {
                center,
                radius,
                start_angle: start_angle + sweep,
                sweep: -sweep,
            },
            SegKind::FullCircle {
                center,
                radius,
                ccw,
            } => SegKind::FullCircle {
                center,
                radius,
                ccw: !ccw,
            },
        };
        Self {
            p0: self.p1,
            p1: self.p0,
            kind,
        }
    }

    fn midpoint(self) -> [f64; 2] {
        match self.kind {
            SegKind::Line => [
                0.5 * (self.p0[0] + self.p1[0]),
                0.5 * (self.p0[1] + self.p1[1]),
            ],
            SegKind::Arc {
                center,
                radius,
                start_angle,
                sweep,
            } => {
                let point = on_circle(
                    Point2::new(center[0], center[1]),
                    radius,
                    start_angle + 0.5 * sweep,
                );
                [point.u, point.v]
            }
            SegKind::FullCircle { center, radius, .. } => [center[0] + radius, center[1]],
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct Loop2D {
    pub(super) segs: Vec<Seg2D>,
    signed_area: f64,
}

impl Loop2D {
    fn full_circle_cw(center: [f64; 2], radius: f64) -> Self {
        let pt = [center[0] + radius, center[1]];
        Self {
            segs: vec![Seg2D {
                p0: pt,
                p1: pt,
                kind: SegKind::FullCircle {
                    center,
                    radius,
                    ccw: false,
                },
            }],
            signed_area: -(PI * radius * radius),
        }
    }

    fn reverse(&mut self) {
        self.segs.reverse();
        for seg in &mut self.segs {
            *seg = seg.reverse();
        }
        self.signed_area = -self.signed_area;
    }

    fn ensure_ccw(&mut self) {
        if self.signed_area < 0.0 {
            self.reverse();
        }
    }

    fn ensure_cw(&mut self) {
        if self.signed_area > 0.0 {
            self.reverse();
        }
    }

    fn sample_point(&self) -> Option<[f64; 2]> {
        self.segs.first().copied().map(Seg2D::midpoint)
    }

    pub(super) fn is_full_circle(&self) -> Option<([f64; 2], f64, bool)> {
        if self.segs.len() == 1 {
            if let SegKind::FullCircle {
                center,
                radius,
                ccw,
            } = self.segs[0].kind
            {
                return Some((center, radius, ccw));
            }
        }
        None
    }
}

pub(super) struct Island2D {
    pub(super) outer: Loop2D,
    pub(super) holes: Vec<Loop2D>,
}

pub(super) fn build_validated_loops(
    vertices: &[OutlineVertex],
    scale: f64,
) -> Result<Vec<Loop2D>, String> {
    if !scale.is_finite() || scale <= 0.0 {
        return Err("non-positive unit scale".to_owned());
    }
    let grouped = group_loops(vertices);
    if grouped.is_empty() {
        return Err("outline contains no vertex loops".to_owned());
    }

    let mut result = Vec::with_capacity(grouped.len());
    for (label, pts) in grouped {
        let count = pts.len();
        if count < 2 {
            return Err(format!("loop {label} has fewer than 2 vertices"));
        }

        // Full-circle two-point encoding: (cx, cy, 0) then (px, py, +/-360).
        if count == 2
            && is_full_turn(
                pts[1].included_angle_deg.to_radians(),
                FULL_CIRCLE_ANGLE_TOL_DEG.to_radians(),
            )
        {
            let cx = pts[0].x * scale;
            let cy = pts[0].y * scale;
            let px = pts[1].x * scale;
            let py = pts[1].y * scale;
            if !cx.is_finite() || !cy.is_finite() || !px.is_finite() || !py.is_finite() {
                return Err(format!("loop {label} has non-finite circle coordinates"));
            }
            let r = (px - cx).portable_hypot(py - cy);
            if !r.is_finite() || r <= MIN_GEOMETRY_EXTENT_MM {
                return Err(format!("loop {label} has degenerate circle radius"));
            }
            let ccw = pts[1].included_angle_deg > 0.0;
            let area = PI * r * r;
            if area <= MIN_LOOP_AREA_MM2 {
                return Err(format!("loop {label} circle area is below minimum"));
            }
            let signed_area = if ccw { area } else { -area };
            result.push(Loop2D {
                segs: vec![Seg2D {
                    p0: [px, py],
                    p1: [px, py],
                    kind: SegKind::FullCircle {
                        center: [cx, cy],
                        radius: r,
                        ccw,
                    },
                }],
                signed_area,
            });
            continue;
        }

        if count < 3 {
            return Err(format!("loop {label} has fewer than 3 vertices"));
        }

        let first = pts[0];
        let Some(&last) = pts.last() else {
            return Err(format!("loop {label} has fewer than 3 vertices"));
        };
        let fx = first.x * scale;
        let fy = first.y * scale;
        let lx = last.x * scale;
        let ly = last.y * scale;
        if !fx.is_finite() || !fy.is_finite() || !lx.is_finite() || !ly.is_finite() {
            return Err(format!("loop {label} has non-finite coordinates"));
        }
        let gap = (lx - fx).portable_hypot(ly - fy);
        if !gap.is_finite() || gap > LOOP_CLOSURE_TOL_MM {
            return Err(format!("loop {label} is not closed (gap {gap} mm)"));
        }

        let seg_count = pts.windows(2).len();
        let mut segs = Vec::with_capacity(seg_count);
        for (idx, pair) in pts.windows(2).enumerate() {
            let p0 = [pair[0].x * scale, pair[0].y * scale];
            let p1 = if idx.checked_add(1) == Some(seg_count) {
                // Snap closing endpoint onto exact starting vertex coordinates.
                [fx, fy]
            } else {
                [pair[1].x * scale, pair[1].y * scale]
            };
            let seg = build_seg_2d(p0, p1, pair[1].included_angle_deg)
                .ok_or_else(|| format!("loop {label} contains a degenerate segment"))?;
            segs.push(seg);
        }

        let signed_area = compute_signed_area(&segs);
        if !signed_area.is_finite() || signed_area.abs() <= MIN_LOOP_AREA_MM2 {
            return Err(format!("loop {label} has zero or negligible area"));
        }

        validate_loop_self_intersections(&segs).map_err(|msg| format!("loop {label}: {msg}"))?;

        result.push(Loop2D { segs, signed_area });
    }

    Ok(result)
}

/// Group consecutive outline vertices by `loop_label`, preserving source order
/// and handling separate non-adjacent loops that reuse a label cleanly.
pub(crate) fn group_loops(vertices: &[OutlineVertex]) -> Vec<(i64, Vec<OutlineVertex>)> {
    let mut loops: Vec<(i64, Vec<OutlineVertex>)> = Vec::new();
    for &v in vertices {
        if let Some((last_label, pts)) = loops.last_mut() {
            if *last_label == v.loop_label {
                pts.push(v);
                continue;
            }
        }
        loops.push((v.loop_label, vec![v]));
    }
    loops
}

fn build_seg_2d(p0: [f64; 2], p1: [f64; 2], included_angle_deg: f64) -> Option<Seg2D> {
    if !p0[0].is_finite()
        || !p0[1].is_finite()
        || !p1[0].is_finite()
        || !p1[1].is_finite()
        || !included_angle_deg.is_finite()
    {
        return None;
    }
    let dx = p1[0] - p0[0];
    let dy = p1[1] - p0[1];
    let chord = dx.portable_hypot(dy);
    if !chord.is_finite() || chord <= MIN_GEOMETRY_EXTENT_MM {
        return None;
    }
    if included_angle_deg.abs() <= MIN_ARC_ANGLE_DEG {
        return Some(Seg2D {
            p0,
            p1,
            kind: SegKind::Line,
        });
    }
    if included_angle_deg.abs() >= 360.0 - FULL_CIRCLE_ANGLE_TOL_DEG {
        return None;
    }
    let theta = included_angle_deg * (PI / 180.0);
    let (sin_half, cos_half) = (0.5 * theta).portable_sin_cos();
    if sin_half.abs() <= MIN_GEOMETRY_EXTENT_MM {
        return Some(Seg2D {
            p0,
            p1,
            kind: SegKind::Line,
        });
    }
    let radius = chord / (2.0 * sin_half.abs());
    if !radius.is_finite() || radius <= MIN_GEOMETRY_EXTENT_MM {
        return None;
    }
    let mx = 0.5 * (p0[0] + p1[0]);
    let my = 0.5 * (p0[1] + p1[1]);
    let nx = -dy / chord;
    let ny = dx / chord;
    let d_center = 0.5 * chord * (cos_half / sin_half);
    let center = [mx + d_center * nx, my + d_center * ny];
    if !center[0].is_finite() || !center[1].is_finite() {
        return None;
    }
    let start_angle = (p0[1] - center[1]).portable_atan2(p0[0] - center[0]);
    Some(Seg2D {
        p0,
        p1,
        kind: SegKind::Arc {
            center,
            radius,
            start_angle,
            sweep: theta,
        },
    })
}

fn compute_signed_area(segs: &[Seg2D]) -> f64 {
    let Some(about) = segs.first().map(|seg| Point2::new(seg.p0[0], seg.p0[1])) else {
        return 0.0;
    };
    0.5 * segs
        .iter()
        .map(|seg| seg.planar().map_or(f64::NAN, |seg| seg.doubled_area(about)))
        .sum::<f64>()
}

fn validate_loop_self_intersections(segs: &[Seg2D]) -> Result<(), String> {
    let n = segs.len();
    for i in 0..n {
        let Some(j_start) = i.checked_add(1) else {
            break;
        };
        for j in j_start..n {
            let share_end_start = j == i.checked_add(1).unwrap_or(n);
            let share_start_end = i == 0 && j.checked_add(1) == Some(n);
            if segments_interfere(segs[i], segs[j], share_end_start, share_start_end) {
                return Err(format!("self-intersecting segments {i} and {j}"));
            }
        }
    }
    Ok(())
}

pub(super) fn validate_loop_disjointness(loops: &[Loop2D]) -> Result<(), String> {
    let n = loops.len();
    for i in 0..n {
        let Some(j_start) = i.checked_add(1) else {
            break;
        };
        for j in j_start..n {
            for &sa in &loops[i].segs {
                for &sb in &loops[j].segs {
                    if segments_interfere(sa, sb, false, false) {
                        return Err(format!("loops {i} and {j} intersect or touch"));
                    }
                }
            }
        }
    }
    Ok(())
}

pub(super) fn build_islands(loops: &mut [Loop2D]) -> Vec<Island2D> {
    let n = loops.len();
    let mut parents: Vec<Option<usize>> = loops.iter().map(|_| None).collect();
    let mut depths: Vec<usize> = loops.iter().map(|_| 0).collect();

    for i in 0..n {
        let Some(sample) = loops[i].sample_point() else {
            continue;
        };
        let mut best_parent: Option<(usize, f64)> = None;
        let mut depth = 0usize;
        for (j, candidate) in loops.iter().enumerate() {
            if i == j {
                continue;
            }
            if point_strictly_inside_loop(sample, candidate) {
                depth = depth.checked_add(1).unwrap_or(depth);
                let cand_area = candidate.signed_area.abs();
                if best_parent.is_none_or(|(_, area)| cand_area < area) {
                    best_parent = Some((j, cand_area));
                }
            }
        }
        depths[i] = depth;
        parents[i] = best_parent.map(|(p, _)| p);
    }

    let mut island_map: Vec<Option<usize>> = loops.iter().map(|_| None).collect();
    let mut islands: Vec<Island2D> = Vec::new();
    for (i, &depth) in depths.iter().enumerate() {
        if depth % 2 == 0 {
            let mut outer = loops[i].clone();
            outer.ensure_ccw();
            island_map[i] = Some(islands.len());
            islands.push(Island2D {
                outer,
                holes: Vec::new(),
            });
        }
    }
    for (i, &depth) in depths.iter().enumerate() {
        if depth % 2 == 1 {
            if let Some(parent_idx) = parents[i] {
                if let Some(island_idx) = island_map[parent_idx] {
                    let mut hole = loops[i].clone();
                    hole.ensure_cw();
                    islands[island_idx].holes.push(hole);
                }
            }
        }
    }
    islands
}

pub(super) fn attach_drilled_hole(islands: &mut [Island2D], center: [f64; 2], radius: f64) -> bool {
    let min_clearance = radius + CLEARANCE_MM;
    for island in islands.iter_mut() {
        if !point_strictly_inside_loop(center, &island.outer) {
            continue;
        }
        if min_dist_point_to_loop(center, &island.outer) <= min_clearance {
            continue;
        }
        let mut clear = true;
        for hole in &island.holes {
            if point_strictly_inside_loop(center, hole) {
                clear = false;
                break;
            }
            if min_dist_point_to_loop(center, hole) <= min_clearance {
                clear = false;
                break;
            }
            if let Some(sample) = hole.sample_point() {
                if dist_2d(sample, center) <= min_clearance {
                    clear = false;
                    break;
                }
            }
        }
        if clear {
            island.holes.push(Loop2D::full_circle_cw(center, radius));
            return true;
        }
    }
    false
}

/// Exact analytic point-in-loop test using signed winding angle for lines,
/// circular arcs, and full circles.
fn point_strictly_inside_loop(q: [f64; 2], lp: &Loop2D) -> bool {
    if let Some((center, radius, _)) = lp.is_full_circle() {
        return dist_2d(q, center) < radius - CLEARANCE_MM;
    }
    if min_dist_point_to_loop(q, lp) <= CLEARANCE_MM {
        return false;
    }
    let mut total_angle = 0.0;
    for &seg in &lp.segs {
        total_angle += seg_signed_angle(q, seg);
    }
    (total_angle / TAU).abs() > 0.5
}

fn seg_signed_angle(q: [f64; 2], seg: Seg2D) -> f64 {
    match seg.kind {
        SegKind::FullCircle {
            center,
            radius,
            ccw,
        } => {
            if dist_2d(q, center) < radius {
                if ccw {
                    TAU
                } else {
                    -TAU
                }
            } else {
                0.0
            }
        }
        SegKind::Line => chord_angle(q, seg.p0, seg.p1),
        SegKind::Arc {
            center,
            radius,
            start_angle,
            sweep,
        } => {
            // Split arc into pieces of sweep <= pi/2 so lens-containment check is exact.
            let pieces = (sweep.abs() / (0.5 * PI)).ceil();
            let count = if pieces < 1.0 {
                1usize
            } else if pieces > 4.0 {
                4usize
            } else {
                // Safe bounded conversion: 1 <= pieces <= 4.
                if pieces > 3.0 {
                    4
                } else if pieces > 2.0 {
                    3
                } else if pieces > 1.0 {
                    2
                } else {
                    1
                }
            };
            let step = sweep
                / match count {
                    1 => 1.0,
                    2 => 2.0,
                    3 => 3.0,
                    _ => 4.0,
                };
            let mut sum = 0.0;
            let mut cur_a = start_angle;
            let mut cur_p = seg.p0;
            for idx in 0..count {
                let next_a = cur_a + step;
                let next_p = if idx.checked_add(1) == Some(count) {
                    seg.p1
                } else {
                    let point = on_circle(Point2::new(center[0], center[1]), radius, next_a);
                    [point.u, point.v]
                };
                let mut piece = chord_angle(q, cur_p, next_p);
                if dist_2d(q, center) < radius {
                    let chord_x = next_p[0] - cur_p[0];
                    let chord_y = next_p[1] - cur_p[1];
                    let cross = chord_x * (q[1] - cur_p[1]) - chord_y * (q[0] - cur_p[0]);
                    if step > 0.0 && cross < 0.0 {
                        piece += TAU;
                    } else if step < 0.0 && cross > 0.0 {
                        piece -= TAU;
                    }
                }
                sum += piece;
                cur_a = next_a;
                cur_p = next_p;
            }
            sum
        }
    }
}

fn chord_angle(q: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let ax = a[0] - q[0];
    let ay = a[1] - q[1];
    let bx = b[0] - q[0];
    let by = b[1] - q[1];
    let cross = ax * by - ay * bx;
    let dot = ax * bx + ay * by;
    cross.portable_atan2(dot)
}

fn min_dist_point_to_loop(q: [f64; 2], lp: &Loop2D) -> f64 {
    let mut best = f64::INFINITY;
    for &seg in &lp.segs {
        let d = dist_point_to_seg(q, seg);
        if d < best {
            best = d;
        }
    }
    best
}

fn dist_point_to_seg(q: [f64; 2], seg: Seg2D) -> f64 {
    match seg.kind {
        SegKind::Line => dist_point_to_line_seg(q, seg.p0, seg.p1),
        SegKind::FullCircle { center, radius, .. } => (dist_2d(q, center) - radius).abs(),
        SegKind::Arc {
            center,
            radius,
            start_angle,
            sweep,
        } => {
            let ang = (q[1] - center[1]).portable_atan2(q[0] - center[0]);
            if angle_on_arc(ang, start_angle, sweep, 0.0) {
                (dist_2d(q, center) - radius).abs()
            } else {
                dist_2d(q, seg.p0).min(dist_2d(q, seg.p1))
            }
        }
    }
}

fn dist_point_to_line_seg(q: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len_sq = dx * dx + dy * dy;
    if len_sq <= 0.0 {
        return dist_2d(q, a);
    }
    let t = (((q[0] - a[0]) * dx + (q[1] - a[1]) * dy) / len_sq).clamp(0.0, 1.0);
    let px = a[0] + t * dx;
    let py = a[1] + t * dy;
    dist_2d(q, [px, py])
}

fn dist_2d(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).portable_hypot(a[1] - b[1])
}

fn normalize_angle_0_tau(a: f64) -> f64 {
    let mut r = a.rem_euclid(TAU);
    if r >= TAU {
        r -= TAU;
    }
    r
}

fn angle_on_arc(angle: f64, start: f64, sweep: f64, tol: f64) -> bool {
    if sweep >= 0.0 {
        let delta = normalize_angle_0_tau(angle - start);
        delta <= sweep + tol || delta >= TAU - tol
    } else {
        let delta = normalize_angle_0_tau(start - angle);
        delta <= (-sweep) + tol || delta >= TAU - tol
    }
}

fn segments_interfere(
    a: Seg2D,
    b: Seg2D,
    share_a_end_b_start: bool,
    share_a_start_b_end: bool,
) -> bool {
    let mut ignored: Vec<[f64; 2]> = Vec::new();
    if share_a_end_b_start {
        ignored.push(a.p1);
    }
    if share_a_start_b_end {
        ignored.push(a.p0);
    }
    let is_ignored = |pt: [f64; 2]| ignored.iter().any(|&ign| dist_2d(pt, ign) <= GEOM_TOL_MM);

    match (a.kind, b.kind) {
        (SegKind::Line, SegKind::Line) => lines_interfere(a.p0, a.p1, b.p0, b.p1, &ignored),
        (
            SegKind::Line,
            SegKind::Arc {
                center,
                radius,
                start_angle,
                sweep,
            },
        ) => line_arc_interfere(
            a.p0,
            a.p1,
            center,
            radius,
            Some((start_angle, sweep)),
            &is_ignored,
        ),
        (SegKind::Line, SegKind::FullCircle { center, radius, .. }) => {
            line_arc_interfere(a.p0, a.p1, center, radius, None, &is_ignored)
        }
        (
            SegKind::Arc {
                center,
                radius,
                start_angle,
                sweep,
            },
            SegKind::Line,
        ) => line_arc_interfere(
            b.p0,
            b.p1,
            center,
            radius,
            Some((start_angle, sweep)),
            &is_ignored,
        ),
        (SegKind::FullCircle { center, radius, .. }, SegKind::Line) => {
            line_arc_interfere(b.p0, b.p1, center, radius, None, &is_ignored)
        }
        (
            SegKind::Arc {
                center: ca,
                radius: ra,
                start_angle: sa,
                sweep: swa,
            },
            SegKind::Arc {
                center: cb,
                radius: rb,
                start_angle: sb,
                sweep: swb,
            },
        ) => circle_arc_interfere(
            ca,
            ra,
            Some((sa, swa)),
            cb,
            rb,
            Some((sb, swb)),
            &is_ignored,
        ),
        (
            SegKind::Arc {
                center: ca,
                radius: ra,
                start_angle: sa,
                sweep: swa,
            },
            SegKind::FullCircle {
                center: cb,
                radius: rb,
                ..
            },
        )
        | (
            SegKind::FullCircle {
                center: cb,
                radius: rb,
                ..
            },
            SegKind::Arc {
                center: ca,
                radius: ra,
                start_angle: sa,
                sweep: swa,
            },
        ) => circle_arc_interfere(ca, ra, Some((sa, swa)), cb, rb, None, &is_ignored),
        (
            SegKind::FullCircle {
                center: ca,
                radius: ra,
                ..
            },
            SegKind::FullCircle {
                center: cb,
                radius: rb,
                ..
            },
        ) => {
            let d = dist_2d(ca, cb);
            d <= ra + rb + CLEARANCE_MM && d + ra.min(rb) >= ra.max(rb) - CLEARANCE_MM
        }
    }
}

fn lines_interfere(
    a0: [f64; 2],
    a1: [f64; 2],
    b0: [f64; 2],
    b1: [f64; 2],
    ignored: &[[f64; 2]],
) -> bool {
    let dax = a1[0] - a0[0];
    let day = a1[1] - a0[1];
    let dbx = b1[0] - b0[0];
    let dby = b1[1] - b0[1];
    let la = dax.portable_hypot(day);
    let lb = dbx.portable_hypot(dby);
    let denom = dax * dby - day * dbx;
    let eps_cross = PARALLEL_CROSS_TOL * la * lb;

    if denom.abs() > eps_cross {
        let rx = b0[0] - a0[0];
        let ry = b0[1] - a0[1];
        let t = (rx * dby - ry * dbx) / denom;
        let u = (rx * day - ry * dax) / denom;
        let tol_t = GEOM_TOL_MM / la.max(1.0);
        let tol_u = GEOM_TOL_MM / lb.max(1.0);
        if t >= -tol_t && t <= 1.0 + tol_t && u >= -tol_u && u <= 1.0 + tol_u {
            let pt = [a0[0] + t * dax, a0[1] + t * day];
            if !ignored.iter().any(|&ign| dist_2d(pt, ign) <= GEOM_TOL_MM) {
                return true;
            }
        }
        return false;
    }

    // Parallel / collinear lines: check perpendicular distance.
    let perp = ((b0[0] - a0[0]) * day - (b0[1] - a0[1]) * dax).abs() / la.max(1.0);
    if perp > GEOM_TOL_MM {
        return false;
    }
    let ux = dax / la;
    let uy = day / la;
    let p_b0 = (b0[0] - a0[0]) * ux + (b0[1] - a0[1]) * uy;
    let p_b1 = (b1[0] - a0[0]) * ux + (b1[1] - a0[1]) * uy;
    let lo = p_b0.min(p_b1);
    let hi = p_b0.max(p_b1);
    let overlap_lo = lo.max(0.0);
    let overlap_hi = hi.min(la);
    if overlap_hi - overlap_lo > GEOM_TOL_MM {
        return true;
    }
    if (overlap_hi - overlap_lo).abs() <= GEOM_TOL_MM
        && overlap_hi >= -GEOM_TOL_MM
        && overlap_lo <= la + GEOM_TOL_MM
    {
        let pt = [a0[0] + overlap_lo * ux, a0[1] + overlap_lo * uy];
        return !ignored.iter().any(|&ign| dist_2d(pt, ign) <= GEOM_TOL_MM);
    }
    false
}

fn line_arc_interfere(
    p0: [f64; 2],
    p1: [f64; 2],
    center: [f64; 2],
    radius: f64,
    arc: Option<(f64, f64)>,
    is_ignored: &dyn Fn([f64; 2]) -> bool,
) -> bool {
    let dx = p1[0] - p0[0];
    let dy = p1[1] - p0[1];
    let len_sq = dx * dx + dy * dy;
    let len = len_sq.sqrt();
    if len <= 0.0 {
        return false;
    }
    let fx = p0[0] - center[0];
    let fy = p0[1] - center[1];
    let b_half = fx * dx + fy * dy;
    let c = fx * fx + fy * fy - radius * radius;
    let disc = b_half * b_half - len_sq * c;
    let tol_t = GEOM_TOL_MM / len;
    if disc < -(GEOM_TOL_MM * len_sq * 2.0 * radius.max(1.0)) {
        return false;
    }
    let sqrt_disc = disc.max(0.0).sqrt();
    for sign in [-1.0, 1.0] {
        let t = (-b_half + sign * sqrt_disc) / len_sq;
        if t < -tol_t || t > 1.0 + tol_t {
            continue;
        }
        let pt = [p0[0] + t * dx, p0[1] + t * dy];
        let on_arc = match arc {
            None => true,
            Some((sa, sw)) => {
                let ang = (pt[1] - center[1]).portable_atan2(pt[0] - center[0]);
                angle_on_arc(ang, sa, sw, ANGLE_TOL_RAD)
            }
        };
        if on_arc && !is_ignored(pt) {
            return true;
        }
    }
    false
}

fn circle_arc_interfere(
    ca: [f64; 2],
    ra: f64,
    arc_a: Option<(f64, f64)>,
    cb: [f64; 2],
    rb: f64,
    arc_b: Option<(f64, f64)>,
    is_ignored: &dyn Fn([f64; 2]) -> bool,
) -> bool {
    let dx = cb[0] - ca[0];
    let dy = cb[1] - ca[1];
    let d = dx.portable_hypot(dy);
    if d <= GEOM_TOL_MM {
        // Concentric.
        if (ra - rb).abs() > GEOM_TOL_MM {
            return false;
        }
        // Same circle: check overlapping angular spans (excluding shared endpoints).
        let (Some((sa, swa)), Some((sb, swb))) = (arc_a, arc_b) else {
            return true;
        };
        let mid_a = sa + 0.5 * swa;
        let mid_b = sb + 0.5 * swb;
        return angle_on_arc(mid_a, sb, swb, -ANGLE_TOL_RAD)
            || angle_on_arc(mid_b, sa, swa, -ANGLE_TOL_RAD);
    }
    if d > ra + rb + GEOM_TOL_MM || d < (ra - rb).abs() - GEOM_TOL_MM {
        return false;
    }
    let a = (ra * ra - rb * rb + d * d) / (2.0 * d);
    let h_sq = (ra * ra - a * a).max(0.0);
    let h = h_sq.sqrt();
    let mx = ca[0] + a * (dx / d);
    let my = ca[1] + a * (dy / d);
    let rx = -dy / d;
    let ry = dx / d;
    for sign in [-1.0, 1.0] {
        let pt = [mx + sign * h * rx, my + sign * h * ry];
        let on_a = match arc_a {
            None => true,
            Some((sa, sw)) => {
                let ang = (pt[1] - ca[1]).portable_atan2(pt[0] - ca[0]);
                angle_on_arc(ang, sa, sw, ANGLE_TOL_RAD)
            }
        };
        let on_b = match arc_b {
            None => true,
            Some((sb, sw)) => {
                let ang = (pt[1] - cb[1]).portable_atan2(pt[0] - cb[0]);
                angle_on_arc(ang, sb, sw, ANGLE_TOL_RAD)
            }
        };
        if on_a && on_b && !is_ignored(pt) {
            return true;
        }
    }
    false
}
