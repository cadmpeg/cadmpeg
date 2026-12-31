// SPDX-License-Identifier: Apache-2.0
//! 2D IDF outline loop validation, exact analytic winding-number containment,
//! self- and pairwise-intersection checks, island nesting, and drilled-hole
//! qualification for [`super::extrude_outline`].

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::{PI, TAU};

use cadmpeg_ir::design::regions::nesting::Nesting;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::rings::{loop_is_simple, loops_meet};
use cadmpeg_ir::numeric::planar::segment::{loop_winding, PlanarSegment};
use cadmpeg_ir::scalar::PositiveLength;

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

    /// The side of a planar loop that the segment is. `None` for an arc
    /// without a radius.
    fn side(self) -> Option<PlanarSegment> {
        let arc = |center: [f64; 2], radius, start_angle, sweep: f64| {
            Some(PlanarSegment::Arc {
                center: Point2::from(center),
                radius: PositiveLength::new(radius)?,
                start_angle,
                end_angle: start_angle + sweep,
            })
        };
        match self.kind {
            SegKind::Line => Some(PlanarSegment::Line {
                start: Point2::from(self.p0),
                end: Point2::from(self.p1),
            }),
            SegKind::Arc {
                center,
                radius,
                start_angle,
                sweep,
            } => arc(center, radius, start_angle, sweep),
            SegKind::FullCircle {
                center,
                radius,
                ccw,
            } => arc(center, radius, 0.0, if ccw { TAU } else { -TAU }),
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
                let (sin_m, cos_m) = (start_angle + 0.5 * sweep).portable_sin_cos();
                [center[0] + radius * cos_m, center[1] + radius * sin_m]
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
            && (pts[1].included_angle_deg.abs() - 360.0).abs() <= FULL_CIRCLE_ANGLE_TOL_DEG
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
    let mut area = 0.0;
    for seg in segs {
        match seg.kind {
            SegKind::FullCircle { radius, ccw, .. } => {
                let circle_area = PI * radius * radius;
                area += if ccw { circle_area } else { -circle_area };
            }
            SegKind::Line => {
                area += 0.5 * (seg.p0[0] * seg.p1[1] - seg.p1[0] * seg.p0[1]);
            }
            SegKind::Arc { radius, sweep, .. } => {
                let shoelace = 0.5 * (seg.p0[0] * seg.p1[1] - seg.p1[0] * seg.p0[1]);
                let segment = 0.5 * radius * radius * (sweep - sweep.portable_sin());
                area += shoelace + segment;
            }
        }
    }
    area
}

fn sides_of(segs: &[Seg2D]) -> Vec<PlanarSegment> {
    segs.iter().filter_map(|seg| seg.side()).collect()
}

fn validate_loop_self_intersections(segs: &[Seg2D]) -> Result<(), String> {
    if loop_is_simple(&sides_of(segs), GEOM_TOL_MM) {
        Ok(())
    } else {
        Err("self-intersecting segments".to_owned())
    }
}

pub(super) fn validate_loop_disjointness(loops: &[Loop2D]) -> Result<(), String> {
    let sides: Vec<_> = loops.iter().map(|lp| sides_of(&lp.segs)).collect();
    for (i, first) in sides.iter().enumerate() {
        for (j, second) in sides.iter().enumerate().skip(i.saturating_add(1)) {
            if loops_meet(first, second, GEOM_TOL_MM) {
                return Err(format!("loops {i} and {j} intersect or touch"));
            }
        }
    }
    Ok(())
}

pub(super) fn build_islands(loops: &[Loop2D]) -> Vec<Island2D> {
    let samples: Vec<_> = loops.iter().map(Loop2D::sample_point).collect();
    let nesting = Nesting::new(loops.len(), |outer, inner| {
        samples[inner].is_some_and(|sample| point_strictly_inside_loop(sample, &loops[outer]))
    });
    nesting
        .alternating()
        .map(|(outer, holes)| {
            let mut outer = loops[outer].clone();
            outer.ensure_ccw();
            Island2D {
                outer,
                holes: holes
                    .iter()
                    .map(|&hole| {
                        let mut hole = loops[hole].clone();
                        hole.ensure_cw();
                        hole
                    })
                    .collect(),
            }
        })
        .collect()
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

/// Whether `q` lies inside the loop, more than [`CLEARANCE_MM`] from it.
fn point_strictly_inside_loop(q: [f64; 2], lp: &Loop2D) -> bool {
    min_dist_point_to_loop(q, lp) > CLEARANCE_MM
        && loop_winding(Point2::from(q), sides_of(&lp.segs)) != 0
}

fn min_dist_point_to_loop(q: [f64; 2], lp: &Loop2D) -> f64 {
    sides_of(&lp.segs)
        .iter()
        .map(|side| side.distance(Point2::from(q)))
        .fold(f64::INFINITY, f64::min)
}

fn dist_2d(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).portable_hypot(a[1] - b[1])
}
